// SPDX-License-Identifier: Apache-2.0
//! Jobs Fire keeps for a model that answers later (spec F11, D-F11-47, D-F11-98 … D-F11-107).
//!
//! A job is made by a request and answered at once; a thread the server gives it then submits
//! it to the engine, polls the engine's status and fetches the output into the job's folder,
//! hashing it as it is written. `jobs/<job_id>/job.json` says where it stands, and holds no field
//! of the request. The output is the person's own, readable by the key that made it, until it
//! is deleted, `job_ttl` after the job ended, or when `max_jobs` would be passed. This module and
//! `keys` are the crate's two writers of files.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fire_net::loopback::{self, BodyRead, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_state::SecretValue;
use fire_state::atomic::{AtomicOptions, remove_folder, write_atomic};
use fire_types::endpoint::{
    JobDocument, JobError, JobFailure, JobObject, JobOutput, JobRecord, JobState,
};
use fire_types::service::{AdapterJobs, JobCondition, JobValue, Route, UpstreamAuth};
use fire_types::{JobId, KbRef, KeyId, ServiceId, Timestamp};
use sha2::{Digest, Sha256};

use crate::limits::Limits;
use crate::registry::Target;
use crate::rewrite::{self, Node, Path as DottedPath};

/// A job's record, in its folder.
const RECORD: &str = "job.json";
/// A job's output, once it is whole.
const OUTPUT: &str = "output";
/// A job's output while it is written.
const PART: &str = "output.part";
/// The most of an answer of the engine's that is read to learn a job's id or its status.
const STATUS_BYTES: usize = 1 << 20;
/// The engine's id of the job, known after submission.
const ENGINE_ID: &str = "{id}";
/// A filename taken only from the completed status (D-F11-119).
const RESULT: &str = "{result}";
/// How often the ended jobs are looked at by the tick (D-F11-47: when the server starts and
/// once an hour).
const SWEEP_EVERY: Duration = Duration::from_secs(3_600);

/// A job made and not yet taken by a thread: what its thread needs, in memory only. Nothing of
/// it is written anywhere.
pub struct PendingJob {
    pub(crate) job: JobId,
    pub(crate) service: ServiceId,
    pub(crate) sequences: u32,
    pub(crate) content_type: Option<String>,
    pub(crate) body: Vec<u8>,
}

impl std::fmt::Debug for PendingJob {
    // The body is the client's request: it is in no debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingJob")
            .field("job", &self.job)
            .finish_non_exhaustive()
    }
}

/// What lets a running job be stopped: a flag, and a wait it wakes.
#[derive(Default)]
struct Control {
    cancelled: AtomicBool,
    lock: Mutex<()>,
    wake: Condvar,
}

impl Control {
    fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let _held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.wake.notify_all();
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    /// Waits `pause`, or less when the job is cancelled meanwhile.
    fn pause(&self, pause: Duration) {
        let held = self.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if self.is_cancelled() {
            return;
        }
        let _ = self
            .wake
            .wait_timeout(held, pause)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

/// The jobs of one state root.
pub(crate) struct Jobs {
    dir: PathBuf,
    pending: Mutex<VecDeque<PendingJob>>,
    controls: Mutex<BTreeMap<JobId, Arc<Control>>>,
    swept: Mutex<Option<Instant>>,
}

/// How the job thread asks the engine.
pub(crate) struct Engine<'a> {
    pub(crate) target: &'a Target,
    pub(crate) auth: UpstreamAuth,
    pub(crate) jobs: &'a AdapterJobs,
}

impl Jobs {
    /// The jobs under `root`'s `jobs/` (spec F01's layout). Every job that was queued or
    /// running when the server ended is failed: its engine ended with the server (D-F11-47).
    pub(crate) fn open(root: &Path, limits: &Limits, now: Timestamp) -> Self {
        let jobs = Self {
            dir: root.join(fire_state::layout::files::JOBS),
            pending: Mutex::new(VecDeque::new()),
            controls: Mutex::new(BTreeMap::new()),
            swept: Mutex::new(None),
        };
        for mut record in jobs.records() {
            if !record.state.is_ended() {
                record.state = JobState::Failed;
                record.error = Some(JobError::EngineRestarted);
                record.finished = Some(now);
                record.updated = now;
                jobs.write(&record);
            }
        }
        jobs.sweep(limits, now);
        jobs
    }

    fn folder(&self, job: JobId) -> PathBuf {
        self.dir.join(job.to_string())
    }

    /// Every job on disk whose record reads.
    fn records(&self) -> Vec<JobRecord> {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<JobId>().ok())
            .filter_map(|job| self.read(job))
            .collect()
    }

    /// The record of `job`. `None`: there is none, or it does not read.
    pub(crate) fn read(&self, job: JobId) -> Option<JobRecord> {
        let text = fs::read(self.folder(job).join(RECORD)).ok()?;
        serde_json::from_slice(&text).ok()
    }

    /// Writes `record` whole, if its folder is still there: a job deleted while it ran is not
    /// written again.
    fn write(&self, record: &JobRecord) {
        let folder = self.folder(record.job_id);
        if !folder.is_dir() {
            return;
        }
        if let Ok(text) = serde_json::to_vec_pretty(record) {
            let _ = write_atomic(
                &folder.join(RECORD),
                &text,
                AtomicOptions { owner_only: true },
            );
        }
    }

    /// Makes the folder of a new job, readable by its owner only, and its first record.
    pub(crate) fn create(&self, record: &JobRecord) -> bool {
        let folder = self.folder(record.job_id);
        if private_dir(&self.dir).is_err() || private_dir(&folder).is_err() {
            return false;
        }
        self.write(record);
        self.read(record.job_id).is_some()
    }

    /// Hands `job` to the next thread the server gives.
    pub(crate) fn queue(&self, job: PendingJob) {
        self.controls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(job.job, Arc::new(Control::default()));
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(job);
    }

    /// The next job made and not yet taken.
    pub(crate) fn take(&self) -> Option<PendingJob> {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop_front()
    }

    fn control(&self, job: JobId) -> Arc<Control> {
        self.controls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(job)
            .or_default()
            .clone()
    }

    /// Removes `job`: its run is stopped, its folder deleted (D-F11-47).
    pub(crate) fn remove(&self, job: JobId) {
        if let Some(control) = self
            .controls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&job)
        {
            control.cancel();
        }
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|pending| pending.job != job);
        // Retried for a moment on Windows while another process holds a file of it open: a
        // job deleted must not leave its folder behind.
        let _ = remove_folder(&self.folder(job));
    }

    /// Makes room for one more job: the oldest ended jobs are removed while `max_jobs` would be
    /// passed. `false`: too many jobs still run, and none of them is removed.
    pub(crate) fn room(&self, limits: &Limits) -> bool {
        let records = self.records();
        let mut over = (records.len() + 1).saturating_sub(limits.max_jobs);
        let mut ended: Vec<JobRecord> = records
            .into_iter()
            .filter(|record| record.state.is_ended())
            .collect();
        ended.sort_by_key(|record| record.finished.map(|at| at.unix_millis()));
        for record in ended {
            if over == 0 {
                break;
            }
            self.remove(record.job_id);
            over -= 1;
        }
        over == 0
    }

    /// Removes every job that ended `job_ttl` or longer before `now`.
    pub(crate) fn sweep(&self, limits: &Limits, now: Timestamp) {
        let ttl = i128::try_from(limits.job_ttl.as_millis()).unwrap_or(i128::MAX);
        for record in self.records() {
            let expired = record
                .finished
                .is_some_and(|finished| now.unix_millis() - finished.unix_millis() >= ttl);
            if record.state.is_ended() && expired {
                self.remove(record.job_id);
            }
        }
    }

    /// Whether an hour has passed since the last sweep; it is noted as done.
    pub(crate) fn sweep_due(&self, now: Instant) -> bool {
        let mut swept = self.swept.lock().unwrap_or_else(PoisonError::into_inner);
        let due = swept.is_none_or(|last| now.duration_since(last) >= SWEEP_EVERY);
        if due {
            *swept = Some(now);
        }
        due
    }

    /// Ends `job` as failed with `error`, before it was ever asked of its engine.
    pub(crate) fn fail(&self, job: JobId, error: JobError) {
        if let Some(mut record) = self.read(job) {
            let now = Timestamp::now();
            record.state = JobState::Failed;
            record.error = Some(error);
            record.finished = Some(now);
            record.updated = now;
            self.write(&record);
        }
        self.controls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&job);
    }

    /// The output of a done job: its file.
    pub(crate) fn output(&self, job: JobId) -> PathBuf {
        self.folder(job).join(OUTPUT)
    }

    /// Runs `pending` to its end: submit, poll, fetch (D-F11-47). Every way out writes the
    /// record — unless the job was deleted meanwhile, when nothing is written again.
    pub(crate) fn run(&self, pending: &PendingJob, engine: &Engine<'_>, limits: &Limits) {
        let Some(mut record) = self.read(pending.job) else {
            return;
        };
        let control = self.control(pending.job);
        let ended = |record: &mut JobRecord, error: Option<JobError>, output| {
            let now = Timestamp::now();
            record.state = match error {
                None => JobState::Done,
                Some(JobError::Cancelled) => JobState::Cancelled,
                Some(_) => JobState::Failed,
            };
            record.error = error;
            record.output = output;
            record.finished = Some(now);
            record.updated = now;
        };
        record.state = JobState::Running;
        record.updated = Timestamp::now();
        self.write(&record);
        let outcome = self.steps(pending, engine, limits, &control);
        match outcome {
            _ if control.is_cancelled() => return,
            Ok(output) => ended(&mut record, None, Some(output)),
            Err(error) => ended(&mut record, Some(error), None),
        }
        self.write(&record);
        self.controls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&pending.job);
    }

    fn steps(
        &self,
        pending: &PendingJob,
        engine: &Engine<'_>,
        limits: &Limits,
        control: &Control,
    ) -> Result<JobOutput, JobError> {
        let began = Instant::now();
        // Submit, with the client's body.
        let submitted = ask(
            engine,
            LoopbackMethod::Post,
            &engine.jobs.submit,
            (pending.content_type.as_deref(), &pending.body),
            limits,
        )?;
        let id = engine_id(&submitted, &engine.jobs.id_at)?;
        let path = |template: &str| template.replace(ENGINE_ID, &id);
        // Poll, the pause doubling to its bound, until a condition holds or the deadline.
        let mut pause = limits.job_poll;
        let result = loop {
            if control.is_cancelled() {
                Self::cancel_at_engine(engine, &id, limits);
                return Err(JobError::Cancelled);
            }
            if began.elapsed() >= limits.job_deadline {
                Self::cancel_at_engine(engine, &id, limits);
                return Err(JobError::JobTimeout);
            }
            let status = ask(
                engine,
                LoopbackMethod::Get,
                &path(&engine.jobs.status),
                (None, &[]),
                limits,
            )?;
            if let Some(at) = engine.jobs.status_id_at.as_deref()
                && engine_id(&status, at)? != id
            {
                return Err(JobError::UpstreamInvalid);
            }
            if holds(&status, &engine.jobs.failed_when) {
                return Err(JobError::EngineFailed);
            }
            if engine
                .jobs
                .cancelled_when
                .as_ref()
                .is_some_and(|condition| holds(&status, condition))
            {
                return Err(JobError::Cancelled);
            }
            if holds(&status, &engine.jobs.done_when) {
                let result = path(&engine.jobs.result);
                let Some(at) = &engine.jobs.result_at else {
                    break result;
                };
                let name = result_name(&status, at)?;
                break match &engine.jobs.result_param {
                    Some(param) => format!("{result}?{param}={name}"),
                    None => result.replace(RESULT, &name),
                };
            }
            control.pause(pause);
            pause = (pause * 2).min(limits.job_poll_max);
        };
        // Fetch, into the job's folder, hashed while it is written.
        self.fetch(pending.job, engine, &result, limits, control)
    }

    /// Asks the engine's cancel, where it states one.
    fn cancel_at_engine(engine: &Engine<'_>, id: &str, limits: &Limits) {
        if let Some(cancel) = &engine.jobs.cancel {
            let path = cancel.replace(ENGINE_ID, id);
            let _ = ask(engine, LoopbackMethod::Post, &path, (None, &[]), limits);
        }
    }

    fn fetch(
        &self,
        job: JobId,
        engine: &Engine<'_>,
        path: &str,
        limits: &Limits,
        control: &Control,
    ) -> Result<JobOutput, JobError> {
        let folder = self.folder(job);
        let part = folder.join(PART);
        let request = LoopbackRequest {
            method: LoopbackMethod::Get,
            path,
            bearer: bearer(engine),
            content_type: None,
            accept: None,
            body: &[],
        };
        let failed = |part: &Path, error: JobError| {
            let _ = fs::remove_file(part);
            Err(error)
        };
        let Ok(mut exchange) = loopback::begin(
            engine.target.port,
            &request,
            limits.upstream_connect,
            limits.body_deadline,
        ) else {
            return Err(JobError::EngineFailed);
        };
        let sent = Instant::now();
        let head = loop {
            match exchange.head(limits.client_poll) {
                Ok(Some(head)) => break head,
                Ok(None) if sent.elapsed() < limits.upstream_first_byte => {}
                _ => return Err(JobError::EngineFailed),
            }
        };
        if !(200..300).contains(&head.status) {
            return Err(JobError::EngineFailed);
        }
        if head
            .content_length
            .is_some_and(|length| length > limits.max_job_output_bytes)
        {
            return Err(JobError::OutputTooLarge);
        }
        let Ok(mut file) = private_file(&part) else {
            return Err(JobError::EngineFailed);
        };
        let mut hash = Sha256::new();
        let mut written = 0_u64;
        let mut buffer = vec![0_u8; 64 << 10];
        let mut last = Instant::now();
        loop {
            if control.is_cancelled() {
                return failed(&part, JobError::Cancelled);
            }
            match exchange.read(&mut buffer, limits.client_poll) {
                Ok(BodyRead::Bytes(read)) => {
                    last = Instant::now();
                    written += read as u64;
                    if written > limits.max_job_output_bytes {
                        drop(file);
                        return failed(&part, JobError::OutputTooLarge);
                    }
                    hash.update(&buffer[..read]);
                    if file.write_all(&buffer[..read]).is_err() {
                        drop(file);
                        return failed(&part, JobError::EngineFailed);
                    }
                }
                Ok(BodyRead::End) => break,
                Ok(BodyRead::NotYet) if last.elapsed() < limits.upstream_idle => {}
                _ => {
                    drop(file);
                    return failed(&part, JobError::EngineFailed);
                }
            }
        }
        if file.sync_all().is_err() {
            drop(file);
            return failed(&part, JobError::EngineFailed);
        }
        drop(file);
        if fs::rename(&part, folder.join(OUTPUT)).is_err() {
            return failed(&part, JobError::EngineFailed);
        }
        let digest = hash
            .finalize()
            .iter()
            .fold(String::new(), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            });
        Ok(JobOutput {
            bytes: written,
            content_type: head
                .content_type
                .unwrap_or_else(|| "application/octet-stream".to_owned()),
            sha256: digest.parse().map_err(|_| JobError::EngineFailed)?,
        })
    }
}

/// The credential the engine is asked with.
fn bearer<'a>(engine: &'a Engine<'_>) -> Option<&'a str> {
    match engine.auth {
        UpstreamAuth::Bearer => engine.target.secret.as_ref().map(SecretValue::expose),
        UpstreamAuth::None => None,
    }
}

/// One whole, bounded exchange with the engine; its answer read as a tree. A connection that
/// fails, or an answer outside 2xx, is the engine's failure; one that is not JSON, the
/// adapter's statement not holding.
fn ask(
    engine: &Engine<'_>,
    method: LoopbackMethod,
    path: &str,
    (content_type, body): (Option<&str>, &[u8]),
    limits: &Limits,
) -> Result<Node, JobError> {
    let request = LoopbackRequest {
        method,
        path,
        bearer: bearer(engine),
        content_type,
        accept: Some("application/json"),
        body,
    };
    let answer = loopback::ask(
        engine.target.port,
        &request,
        &LoopbackLimits {
            connect: limits.upstream_connect,
            total: limits.upstream_first_byte,
            body_bytes: STATUS_BYTES,
        },
    )
    .map_err(|_| JobError::EngineFailed)?;
    if !(200..300).contains(&answer.status) {
        return Err(JobError::EngineFailed);
    }
    rewrite::parse(&answer.body).map_err(|_| JobError::UpstreamInvalid)
}

/// Check the release's placeholders before submitting a request. A named result must
/// come from this job's status and occupy one segment or one query value.
pub(crate) fn valid_paths(jobs: &AdapterJobs) -> bool {
    let plain = |path: &str| {
        path.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~/".contains(&b))
    };
    let after_submit = |path: &str| plain(&path.replacen(ENGINE_ID, "", 1));
    let dotted = |s: &str| s.len() <= 128 && DottedPath::parse(s).is_some();
    if !plain(&jobs.submit)
        || !after_submit(&jobs.status)
        || !jobs.cancel.as_deref().is_none_or(after_submit)
        || !jobs.status_id_at.as_deref().is_none_or(dotted)
        || !jobs.cancelled_when.as_ref().is_none_or(|c| dotted(&c.path))
        || [&jobs.submit, &jobs.status, &jobs.result]
            .into_iter()
            .chain(&jobs.cancel)
            .any(|path| !path.starts_with('/') || path.len() > 256)
    {
        return false;
    }
    let Some(at) = &jobs.result_at else {
        return jobs.result_param.is_none() && after_submit(&jobs.result);
    };
    if !dotted(at) || !jobs.status.contains(ENGINE_ID) {
        return false;
    }
    match &jobs.result_param {
        Some(param) => {
            jobs.status_id_at.is_some()
                && param.len() <= 64
                && param
                    .as_bytes()
                    .first()
                    .is_some_and(u8::is_ascii_alphabetic)
                && param
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
                && after_submit(&jobs.result)
        }
        None => {
            jobs.result.split('/').any(|part| part == RESULT)
                && after_submit(&jobs.result.replacen(RESULT, "", 1))
        }
    }
}

fn component(text: &str, max: usize) -> bool {
    !matches!(text, "" | "." | "..")
        && text.len() <= max
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte))
}

fn result_name(status: &Node, at: &str) -> Result<String, JobError> {
    DottedPath::parse(at)
        .and_then(|path| status.at(&path))
        .and_then(Node::as_text)
        .filter(|name| component(name, 255))
        .ok_or(JobError::ResultNameRefused)
}

/// The engine's id of the job, at `id_at` in its answer to the submit: a string or a whole
/// number, of the characters a path may hold as they are.
fn engine_id(answer: &Node, id_at: &str) -> Result<String, JobError> {
    let path = DottedPath::parse(id_at).ok_or(JobError::UpstreamInvalid)?;
    let value = answer.at(&path).ok_or(JobError::UpstreamInvalid)?;
    value
        .as_text()
        .or_else(|| value.as_number().map(|_| value.text()))
        .filter(|id| component(id, 128))
        .ok_or(JobError::UpstreamInvalid)
}

/// Whether `condition` holds of a status answer: the value at its path equals its value.
fn holds(answer: &Node, condition: &JobCondition) -> bool {
    let Some(found) = DottedPath::parse(&condition.path).and_then(|path| answer.at(&path)) else {
        return false;
    };
    match &condition.eq {
        JobValue::Text(text) => found.as_text().as_deref() == Some(text.as_str()),
        JobValue::Bool(value) => found.text() == value.to_string(),
        JobValue::Number(number) => {
            found.as_number().is_some() && found.as_number() == number.as_f64()
        }
    }
}

/// A folder readable by its owner only (mode `0700` on Linux and macOS; on Windows it takes
/// the state root's access list, as `keys.json` does).
fn private_dir(path: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// A new file readable by its owner only, from its creation.
fn private_file(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// A new job's first record: what it is, whose it is, and nothing of what was asked.
pub(crate) fn queued(job: JobId, model: KbRef, slot: String, key_id: Option<KeyId>) -> JobRecord {
    let now = Timestamp::now();
    JobRecord {
        schema_version: fire_types::SCHEMA_VERSION,
        job_id: job,
        route: Route::Videos,
        model,
        slot,
        key_id,
        state: JobState::Queued,
        created: now,
        updated: now,
        finished: None,
        output: None,
        error: None,
    }
}

/// Fire's own document of a job (D-F11-47).
pub(crate) fn document(record: &JobRecord) -> JobDocument {
    let seconds = |at: Timestamp| i64::try_from(at.unix_millis() / 1000).unwrap_or(0);
    JobDocument {
        id: record.job_id,
        object: JobObject::Video,
        model: record.model.clone(),
        status: record.state,
        created_at: seconds(record.created),
        completed_at: record.finished.map(seconds),
        error: record.error.map(JobFailure::from),
    }
}

/// Fire's own document of a job, as it is written to a client.
pub(crate) fn document_body(record: &JobRecord) -> Vec<u8> {
    // A document of an id, a word, a model's id and three numbers always serialises.
    serde_json::to_vec(&document(record)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_name_is_one_bounded_component_from_a_json_string() {
        let name = |value: &str| {
            let json = serde_json::json!({"output": value});
            result_name(
                &rewrite::parse(json.to_string().as_bytes()).unwrap(),
                "output",
            )
        };
        for value in ["clip_01-2~.mp4", &"a".repeat(255)] {
            assert_eq!(name(value).unwrap(), value);
        }
        for value in [
            "",
            ".",
            "..",
            "a/b",
            r"a\b",
            "a b",
            "a?b",
            "a#b",
            "a%b",
            "é",
            &"a".repeat(256),
        ] {
            assert_eq!(name(value), Err(JobError::ResultNameRefused));
        }
    }

    #[test]
    fn job_ids_keep_the_spelling_of_numbers_and_exclude_missing_or_non_scalar_values() {
        let answer = rewrite::parse(
            br#"{"id":12345678901234567890,"flag":true,"empty":null,"list":[],"dot":"."}"#,
        )
        .unwrap();
        assert_eq!(engine_id(&answer, "id").unwrap(), "12345678901234567890");
        for field in ["flag", "empty", "list", "absent", "dot"] {
            assert_eq!(engine_id(&answer, field), Err(JobError::UpstreamInvalid));
        }
    }
}
