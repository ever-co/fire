// SPDX-License-Identifier: Apache-2.0
//! The router (spec F11, D-F11-11, D-F11-12, D-F11-20, D-F11-25, D-F11-39): every route of the
//! table, and one request at a time handed to it by the server.
//!
//! The server has done everything that comes before: its own checks, the key, the path and
//! the method, and — last, and only for a route that takes one — the body (spec F12,
//! D-F12-34). The router is given what is left: which route, whose key, the two headers that
//! cross, the body's bytes, and a writer for the answer.

use std::io;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Instant;

use fire_net::loopback;
use fire_state::SecretValue;
use fire_types::endpoint::{
    ActiveConfig, ActiveSlot, AnswerSource, BodyKind, RefusalReason, RequestTiming, ResidencyView,
    RouteMethod,
};
use fire_types::ids::KbRef;
use fire_types::service::{ResponseFill, Route, UpstreamAuth};
use fire_types::{JobId, KeyId, Timestamp};

use crate::adapter::Plan;
use crate::admit::{Admission, NotAdmitted};
use crate::forward::{Forward, Outcome, Shape, forward};
use crate::jobs::{Jobs, PendingJob};
use crate::limits::Limits;
use crate::peek::Peeked;
use crate::registry::{Backend, Backends};
use crate::residency::{NotReady, Residency, Using};
use crate::routes::{self, Routed};
use crate::shaping::Shaper;
use crate::timing::{Ring, TimingSink};
use crate::{adapter, answers, fill, form, media, models, peek, rewrite, shape, ws};

/// A request the server has authenticated, routed and read.
#[derive(Debug, Clone, Copy)]
pub struct DataRequest<'a> {
    /// The route, as [`Router::route_of`] named it.
    pub route: Route,
    /// Its method, as [`Router::route_of`] named it.
    pub method: RouteMethod,
    /// The job the path names, as the path holds it. `None`: the path names none.
    pub job: Option<&'a str>,
    /// Whether the path is the job's output rather than its document.
    pub content: bool,
    /// The stored key that opened the request. `None`: a run's own key, which is never
    /// stored.
    pub key_id: Option<KeyId>,
    /// The body's media type, as the client stated it. `None`: it stated none.
    pub content_type: Option<&'a str>,
    /// What the client accepts, as it stated it. `None`: it stated nothing.
    pub accept: Option<&'a str>,
    /// The body's bytes, as they came. Empty for a route that takes none.
    pub body: &'a [u8],
}

/// A realtime session's opening, as the server read it (spec F11, D-F11-108).
#[derive(Debug, Clone, Copy)]
pub struct RealtimeRequest<'a> {
    /// The stored key that opened the request. `None`: a run's own key.
    pub key_id: Option<KeyId>,
    /// The model, the query's one parameter.
    pub model: &'a str,
    /// The client's `Sec-WebSocket-Key`.
    pub key: &'a str,
    /// The sub-protocols the client offered, as it wrote them. `None`: it offered none.
    pub protocols: Option<&'a str>,
}

/// The client's side of a realtime session: the server's writer for a refusal, a `101` of the
/// server's own making, and then the connection's bytes each way.
pub trait RealtimeClient: ClientStream + crate::ws::ClientSocket {
    /// Answers the opening `101` with `accept` and the sub-protocol the engine chose.
    fn open(&mut self, accept: &str, protocol: Option<&str>) -> io::Result<()>;
}

/// Where an answer is written: the server's writer (spec F12, D-F12-35). The server adds its
/// fixed headers and closes the connection after the answer.
pub trait ClientStream {
    /// Writes the status and the headers. With a `content_length` the body follows whole;
    /// without one it is written piece by piece and the connection's close is its end.
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        content_length: Option<u64>,
    ) -> io::Result<()>;

    /// Writes one piece of the body and flushes it.
    fn write(&mut self, bytes: &[u8]) -> io::Result<()>;

    /// Whether the client has gone away.
    fn is_gone(&mut self) -> bool;
}

/// What a request is known to be before it is answered: the part of its timing that does
/// not depend on the answer.
pub(crate) struct Asked {
    began: Instant,
    route: Option<Route>,
    model: Option<KbRef>,
    key_id: Option<KeyId>,
    stream: bool,
    in_flight: u32,
    queued_ms: u64,
    request_bytes: u64,
    /// How long the media helpers took. `None`: nothing was converted.
    convert_ms: Option<u64>,
    load_wait_ms: Option<u64>,
    /// The job the request made or read. `None`: it is not about a job.
    job: Option<JobId>,
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The model endpoint. One per listener; it holds no thread and no connection of its own.
pub struct Router {
    active: RwLock<Option<ActiveConfig>>,
    backends: Arc<dyn Backends>,
    limits: Limits,
    admission: Admission,
    residency: Arc<Residency>,
    ring: Ring,
    sink: Option<Arc<dyn TimingSink>>,
    /// The jobs of the state root. `None`: this router keeps none.
    jobs: Option<Jobs>,
    /// The realtime sessions each instance holds.
    sessions: crate::ws::Sessions,
}

impl Router {
    /// A router over `active` — what is configured now, or what a run is proving; `None`
    /// when nothing is set up — reaching instances through `backends`.
    pub fn new(active: Option<ActiveConfig>, backends: Arc<dyn Backends>, limits: Limits) -> Self {
        let residency = Arc::new(Residency::default());
        residency.configure(active.as_ref());
        Self {
            active: RwLock::new(active),
            backends,
            admission: Admission::default(),
            residency,
            ring: Ring::new(limits.timing_ring),
            sink: None,
            jobs: None,
            sessions: crate::ws::Sessions::default(),
            limits,
        }
    }

    /// Hands every timing to `sink` as well as keeping the last few here.
    #[must_use]
    pub fn with_sink(mut self, sink: Arc<dyn TimingSink>) -> Self {
        self.sink = Some(sink);
        self
    }

    /// The bounds this router keeps. Two of them are the server's to keep: the size and the
    /// deadline of a body.
    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Replaces what is configured, for the next request.
    pub fn set_active(&self, active: Option<ActiveConfig>) {
        self.residency.configure(active.as_ref());
        *self.active.write().unwrap_or_else(PoisonError::into_inner) = active;
    }

    // ── residency (spec F11, D-F11-50 … D-F11-58, D-F11-70 … D-F11-79) ────────────────

    /// The administrator's view of the ledger (D-F11-58, D-F11-77).
    pub fn residency(&self) -> ResidencyView {
        self.residency.view(self.backends.as_ref())
    }

    /// The configured slot of `model`, or why there is none.
    fn slot_of(&self, model: &str) -> Result<ActiveSlot, RefusalReason> {
        let active = self.active.read().unwrap_or_else(PoisonError::into_inner);
        match active.as_ref().filter(|active| !active.slots.is_empty()) {
            None => Err(RefusalReason::NotConfigured),
            Some(active) => active
                .slots
                .iter()
                .find(|slot| slot.model.as_str() == model)
                .cloned()
                .ok_or(RefusalReason::ModelNotConfigured),
        }
    }

    /// Whether `model` is configured here: the admin's routes refuse one that is not before
    /// anything is asked.
    pub fn serves(&self, model: &str) -> Result<(), RefusalReason> {
        self.slot_of(model).map(|_| ())
    }

    /// Readies the admin's load of `model` (D-F11-74), at once: a resident model held down is let
    /// up, and the last refusal and the start's code are forgotten, so that what the view says
    /// from now on is this load's. [`Router::load`] then carries it.
    pub fn begin_load(&self, model: &str) -> Result<(), RefusalReason> {
        let slot = self.slot_of(model)?;
        self.residency.begin_by_hand(slot.service_id);
        Ok(())
    }

    /// The admin's load of `model` (D-F11-74): as a request's — the one token, the fit, the room,
    /// the ticket — on this thread, until the load has ended or `cold_wait` has passed. Its end
    /// is in the view either way.
    pub fn load(&self, model: &str) -> Result<(), RefusalReason> {
        let slot = self.slot_of(model)?;
        self.residency
            .load_by_hand(slot.service_id, self.backends.as_ref(), &self.limits)
    }

    /// The admin's unload of `model` (D-F11-58, D-F11-74): asked, and not waited for. A
    /// resident model unloaded by hand stays unloaded until it is loaded by hand.
    pub fn unload(&self, model: &str) -> Result<(), RefusalReason> {
        let slot = self.slot_of(model)?;
        self.residency
            .unload_by_hand(slot.service_id, self.backends.as_ref());
        Ok(())
    }

    /// The timer of whoever owns the engines (D-F11-55, D-F11-76): the on-demand instances idle
    /// longer than `idle_unload_s` at `now` are unloaded. Asks, and does not wait.
    pub fn tick(&self, now: Instant) {
        self.residency.tick(now, self.backends.as_ref());
        // Ended jobs past `job_ttl`, once an hour (D-F11-47).
        if let Some(jobs) = &self.jobs
            && jobs.sweep_due(now)
        {
            jobs.sweep(&self.limits, Timestamp::now());
        }
    }

    /// Keeps the jobs of the state root `root` (D-F11-47): without it, a route whose engine
    /// works as a job is `ADAPTER_NOT_BUILT`. Every job that was queued or running when the
    /// server last ended is failed now, and the ended jobs past `job_ttl` are removed.
    #[must_use]
    pub fn with_jobs(mut self, root: &std::path::Path) -> Self {
        self.jobs = Some(Jobs::open(root, &self.limits, Timestamp::now()));
        self
    }

    /// The next job a request made, for the server to run on a thread of its own with
    /// [`Router::run_job`]: this crate starts no thread (D-F11-25).
    pub fn take_job(&self) -> Option<PendingJob> {
        self.jobs.as_ref().and_then(Jobs::take)
    }

    /// Runs `job` to its end: a sequence of its instance, the submit, the polls, the fetch
    /// (D-F11-47). It blocks for as long as the job runs.
    pub fn run_job(&self, job: &PendingJob) {
        let Some(jobs) = &self.jobs else {
            return;
        };
        // Its instance is busy for the residency manager the whole time (D-F11-53).
        let _using = self.using(job.service);
        let began = Instant::now();
        // A job deleted while it waits gives its place up.
        let admitted = loop {
            match self
                .admission
                .admit(job.service, job.sequences, &self.limits, &mut || {
                    jobs.read(job.job).is_none()
                }) {
                Ok(admitted) => break Some(admitted),
                Err(NotAdmitted::QueueFull(_)) if began.elapsed() < self.limits.job_deadline => {}
                Err(_) => break None,
            }
        };
        let backend = self
            .backends
            .lookup(job.service)
            .filter(|backend| backend.state == crate::registry::BackendState::Ready);
        let planned = backend
            .as_ref()
            .and_then(|backend| adapter::job_plan(backend, Route::Videos).ok());
        let target = backend.as_ref().and_then(|backend| backend.target.as_ref());
        match (admitted, &backend, target, planned) {
            (Some(_admitted), Some(backend), Some(target), Some((plan, _))) => {
                let engine = crate::jobs::Engine {
                    target,
                    auth: backend.api.auth,
                    jobs: &plan,
                };
                jobs.run(job, &engine, &self.limits);
            }
            _ => jobs.fail(job.job, fire_types::endpoint::JobError::EngineFailed),
        }
    }

    /// Removes the ended jobs past `job_ttl` at `now`: what the tick does once an hour, with a
    /// clock a test may set.
    pub fn sweep_jobs(&self, now: Timestamp) {
        if let Some(jobs) = &self.jobs {
            jobs.sweep(&self.limits, now);
        }
    }

    /// Counts a use of `service` — a request, a realtime session, a job — until the guard is
    /// dropped, so that it is not unloaded under it (D-F11-73).
    pub fn using(&self, service: fire_types::ServiceId) -> Using {
        self.residency.using(service)
    }

    /// The instance of `slot`, ready: loaded and waited for when it is on demand (D-F11-78).
    /// Every route that forwards meets residency here. The caller already counts as using it.
    pub(crate) fn ready_instance(
        &self,
        slot: &ActiveSlot,
        using: &Using,
        client: &mut dyn ClientStream,
        asked: &mut Asked,
    ) -> Result<Backend, Option<RefusalReason>> {
        match self.residency.ready_instance(
            slot,
            using,
            self.backends.as_ref(),
            &self.limits,
            &mut || client.is_gone(),
        ) {
            Ok((backend, waited)) => {
                asked.load_wait_ms =
                    waited.map(|waited| u64::try_from(waited.as_millis()).unwrap_or(u64::MAX));
                Ok(backend)
            }
            Err(NotReady::Refused(reason)) => Err(Some(reason)),
            Err(NotReady::Gone) => Err(None),
        }
    }

    /// The last timings, oldest first: what a benchmark's client reads after each request.
    pub fn timings(&self) -> Vec<RequestTiming> {
        self.ring.timings()
    }

    /// How many timings were ever recorded: a mark a client takes before its request, to read
    /// the request's own timing by with [`Router::timings_after`].
    pub fn timings_recorded(&self) -> u64 {
        self.ring.count()
    }

    /// The timings recorded after `mark`, oldest first, once there is one, waiting for it until
    /// `until`: a request's timing is recorded once its answer was written, a moment after its
    /// client may have seen the answer end. Empty: none came in time.
    pub fn timings_after(&self, mark: u64, until: std::time::Instant) -> Vec<RequestTiming> {
        self.ring.after(mark, until)
    }

    /// Which route `method` and `path` are, compared byte for byte with the table (D-F11-80).
    /// Asked before a byte of the body is read: it says how much of one the route takes.
    pub fn route_of(&self, method: &str, path: &str) -> Routed {
        routes::route_of(&self.limits, method, path)
    }

    /// Answers a request with one of the reasons of the table, as Fire's own document. For
    /// the refusals the server makes on this plane before a request can be handed over — no
    /// stated length, a body too large, a path that is not served — and it leaves a timing
    /// like any other.
    pub fn refuse(
        &self,
        reason: RefusalReason,
        key_id: Option<KeyId>,
        client: &mut dyn ClientStream,
    ) {
        let asked = Asked {
            began: Instant::now(),
            route: None,
            model: None,
            key_id,
            stream: false,
            in_flight: 0,
            queued_ms: 0,
            request_bytes: 0,
            convert_ms: None,
            load_wait_ms: None,
            job: None,
        };
        self.refused(reason, &asked, client);
    }

    /// Answers one request. Whatever happens, the client gets an answer of the engine's or
    /// one of Fire's own, unless it has gone away.
    pub fn handle(&self, request: &DataRequest<'_>, client: &mut dyn ClientStream) {
        let mut asked = Asked {
            began: Instant::now(),
            route: Some(request.route),
            model: None,
            key_id: request.key_id,
            stream: false,
            in_flight: 0,
            queued_ms: 0,
            request_bytes: request.body.len() as u64,
            convert_ms: None,
            load_wait_ms: None,
            job: None,
        };
        match (request.route, request.job) {
            (Route::Models, _) => self.models(&asked, client),
            (Route::Videos, None) => self.submit(request, &mut asked, client),
            (Route::Videos, Some(job)) => self.job(request, job, &mut asked, client),
            (Route::Realtime, _) => {
                asked.route = None;
                self.refused(RefusalReason::RouteNotServed, &asked, client);
            }
            (route, _) => self.forwarded(route, request, &mut asked, client),
        }
    }

    /// The list of models: Fire's own answer, in every state.
    fn models(&self, asked: &Asked, client: &mut dyn ClientStream) {
        let cards = {
            let active = self.active.read().unwrap_or_else(PoisonError::into_inner);
            models::cards(active.as_ref(), self.backends.as_ref(), &self.residency)
        };
        let body = models::body(&cards);
        let headers = [
            ("fire-source", "router"),
            ("content-type", "application/json"),
        ];
        if client.begin(200, &headers, Some(body.len() as u64)).is_ok() {
            let _ = client.write(&body);
        }
        self.leave(
            asked,
            200,
            AnswerSource::Router,
            None,
            body.len() as u64,
            (None, None),
        );
    }

    /// What a request names and asks, read from a copy of its body as its route's kind says
    /// (D-F11-40): `model` and `stream`, and `response_format` where it is read.
    fn read(&self, route: Route, request: &DataRequest<'_>) -> Result<Peeked, RefusalReason> {
        let peeked = match route.body_kind() {
            BodyKind::Multipart => {
                let boundary = form::boundary(request.content_type)?;
                let form = form::read(request.body, &boundary, self.limits.form_bounds())?;
                Peeked {
                    model: form
                        .model
                        .filter(|model| !model.is_empty())
                        .ok_or(RefusalReason::ModelMissing)?,
                    stream: form.stream,
                    response_format: form.response_format,
                }
            }
            // One leading byte order mark is no part of the JSON text (D-F12-94).
            _ => peek::peek(
                peek::without_byte_order_mark(request.body),
                self.limits.json_depth,
            )
            .map_err(|(reason, _)| reason)?,
        };
        // An image is handed as bytes, never by an address (D-F11-45, D-F11-85).
        let images = matches!(route, Route::ImagesGenerations | Route::ImagesEdits);
        if images && peeked.response_format.as_deref() == Some(shape::URL) {
            return Err(RefusalReason::FieldNotSupported);
        }
        Ok(peeked)
    }

    /// A route whose request is forwarded to an engine.
    fn forwarded(
        &self,
        route: Route,
        request: &DataRequest<'_>,
        asked: &mut Asked,
        client: &mut dyn ClientStream,
    ) {
        let peeked = match self.read(route, request) {
            Ok(peeked) => peeked,
            Err(reason) => return self.refused(reason, asked, client),
        };
        asked.stream = peeked.stream;

        // The registry: the configuration, joined with the instance's state now.
        let slot = match self.slot_of(&peeked.model) {
            Ok(slot) => slot,
            Err(reason) => return self.refused(reason, asked, client),
        };
        // Only a model that is configured is recorded: what a client sent stays out.
        asked.model = Some(slot.model.clone());
        // A route belongs to one slot: said from the configuration, whatever the state.
        if route.slot().map(fire_types::kb::Slot::as_str) != Some(slot.slot.as_str()) {
            return self.refused(RefusalReason::ModelDoesNotServeRoute, asked, client);
        }

        // In flight from here until its answer has been written (D-F11-73); a cold model is
        // loaded and waited for (D-F11-54, D-F11-78).
        let using = self.using(slot.service_id);
        let backend = match self.ready_instance(&slot, &using, client, asked) {
            Ok(backend) => backend,
            Err(Some(reason)) => return self.refused(reason, asked, client),
            // Nothing was answered, so there is no status to record.
            Err(None) => return,
        };
        let Some(target) = &backend.target else {
            return self.refused(RefusalReason::NotRunning, asked, client);
        };
        let own_path = route.paths()[0].path;
        let plan = match adapter::plan(&backend, route, own_path) {
            Ok(plan) => plan,
            Err(reason) => return self.refused(reason, asked, client),
        };
        // The body the engine gets: the client's, or its form with a file converted, or its
        // JSON with the adapter's members moved. Made before a sequence is taken: a conversion
        // holds no engine.
        let body = match self.body_for(route, request, &plan, asked) {
            Ok(body) => body,
            Err(reason) => return self.refused(reason, asked, client),
        };
        let shaper = Shaper {
            response_map: plan.response_map.clone(),
            timed: matches!(route, Route::AudioTranscriptions | Route::AudioTranslations)
                .then(|| fill::timed_text(peeked.response_format.as_deref(), &plan.fills))
                .flatten(),
            image_b64: matches!(route, Route::ImagesGenerations | Route::ImagesEdits)
                && plan.fills.contains(&ResponseFill::B64Json),
        };

        // As many requests reach the engine as its plan has sequences.
        let admitted =
            self.admission
                .admit(slot.service_id, slot.sequences, &self.limits, &mut || {
                    client.is_gone()
                });
        let admitted = match admitted {
            Ok(admitted) => admitted,
            Err(NotAdmitted::QueueFull(in_flight)) => {
                asked.in_flight = in_flight;
                asked.queued_ms = millis(asked.began);
                return self.refused(RefusalReason::QueueFull, asked, client);
            }
            // Nothing was answered, so there is no status to record.
            Err(NotAdmitted::ClientGone) => return,
        };
        asked.in_flight = admitted.in_flight;
        asked.queued_ms = millis(asked.began);

        let outcome = forward(
            &Forward {
                target,
                auth: backend.api.auth,
                path: &plan.path,
                content_type: request.content_type,
                accept: request.accept,
                body: &body,
                shape: shaper.is_needed().then_some(&shaper as &dyn Shape),
            },
            &self.limits,
            client,
        );
        drop(admitted);
        match outcome {
            Outcome::Refused(reason) => self.refused(reason, asked, client),
            Outcome::ClientGone => {}
            Outcome::Relayed(relayed) => self.leave(
                asked,
                relayed.status,
                AnswerSource::Engine,
                relayed
                    .first_byte
                    .map(|after| u64::try_from(after.as_millis()).unwrap_or(u64::MAX)),
                relayed.bytes,
                (relayed.prompt_tokens, relayed.completion_tokens),
            ),
        }
    }

    /// The body the engine is sent for `request` under `plan` (D-F11-44, D-F11-46).
    fn body_for(
        &self,
        route: Route,
        request: &DataRequest<'_>,
        plan: &Plan,
        asked: &mut Asked,
    ) -> Result<Vec<u8>, RefusalReason> {
        match route.body_kind() {
            BodyKind::Multipart if !plan.helpers.is_empty() => {
                let began = Instant::now();
                let converted = self.converted(request, plan);
                asked.convert_ms = Some(millis(began));
                converted
            }
            BodyKind::Json if plan.rewrite => {
                let body = peek::without_byte_order_mark(request.body);
                let mut tree = rewrite::parse(body)?;
                rewrite::apply(&mut tree, &plan.request_map);
                if let Some(accepted) = &plan.accepted {
                    rewrite::strip(&mut tree, accepted);
                }
                Ok(tree.text().into_bytes())
            }
            // One leading byte order mark is no part of the JSON text (D-F12-94).
            BodyKind::Json => Ok(peek::without_byte_order_mark(request.body).to_vec()),
            _ => Ok(request.body.to_vec()),
        }
    }

    /// The client's form with each file a helper names converted, every other byte as it came:
    /// the same parts in the same order (D-F11-46). A part the form does not hold is not
    /// converted; the engine says what it lacks.
    fn converted(&self, request: &DataRequest<'_>, plan: &Plan) -> Result<Vec<u8>, RefusalReason> {
        let boundary = form::boundary(request.content_type)?;
        let mut body = request.body.to_vec();
        for (helper, part) in &plan.helpers {
            let read = form::read(&body, &boundary, self.limits.form_bounds())?;
            let Some(which) = read.parts.iter().position(|found| found.name == *part) else {
                continue;
            };
            let file = &body[read.parts[which].content.clone()];
            let converted = media::convert(*helper, file, self.limits.media_bounds())?;
            body = form::with_part_replaced(
                &body,
                &read,
                which,
                converted.content_type,
                &converted.bytes,
            );
        }
        Ok(body)
    }

    /// `GET /v1/realtime?model=…` upgraded to a WebSocket (D-F11-48): the engine's opened first,
    /// then the client's answered `101`, then frames relayed until the session ends. Every
    /// refusal before the `101` is one of Fire's own answers, as on every route.
    pub fn realtime(&self, request: &RealtimeRequest<'_>, client: &mut dyn RealtimeClient) {
        let mut asked = Asked {
            began: Instant::now(),
            route: Some(Route::Realtime),
            model: None,
            key_id: request.key_id,
            stream: true,
            in_flight: 0,
            queued_ms: 0,
            request_bytes: 0,
            convert_ms: None,
            load_wait_ms: None,
            job: None,
        };
        let asked = &mut asked;
        let slot = match self.slot_of(request.model) {
            Ok(slot) => slot,
            Err(reason) => return self.refused(reason, asked, client),
        };
        asked.model = Some(slot.model.clone());
        if Route::Realtime.slot().map(fire_types::kb::Slot::as_str) != Some(slot.slot.as_str()) {
            return self.refused(RefusalReason::ModelDoesNotServeRoute, asked, client);
        }
        let using = self.using(slot.service_id);
        let backend = match self.ready_instance(&slot, &using, client, asked) {
            Ok(backend) => backend,
            Err(Some(reason)) => return self.refused(reason, asked, client),
            Err(None) => return,
        };
        let Some(target) = &backend.target else {
            return self.refused(RefusalReason::NotRunning, asked, client);
        };
        let (path, most) = match adapter::ws_plan(&backend, Route::Realtime.paths()[0].path) {
            Ok(plan) => plan,
            Err(reason) => return self.refused(reason, asked, client),
        };
        // A session counts against its instance's `max_sessions` (D-F11-48).
        let Some(_session) = self.sessions.take(slot.service_id, most) else {
            return self.refused(RefusalReason::TooManySessions, asked, client);
        };

        // The engine's WebSocket first (D-F11-109).
        let (mut engine, mask) = match self.open_engine(&backend, target, &path, request.protocols)
        {
            Ok(opened) => opened,
            Err(reason) => return self.refused(reason, asked, client),
        };
        let protocol = engine.header("sec-websocket-protocol").map(str::to_owned);
        if client
            .open(&loopback::accept_key(request.key), protocol.as_deref())
            .is_err()
        {
            return;
        }
        asked.queued_ms = millis(asked.began);
        let (_, crossed) = ws::relay(
            client,
            &mut engine.stream,
            &ws::Bounds {
                idle: self.limits.ws_idle,
                longest: self.limits.ws_max_session,
                frame: self.limits.max_frame_bytes,
                write: self.limits.upstream_idle,
            },
            mask,
        );
        asked.request_bytes = crossed.to_engine;
        // A session leaves one timing, with its length and its bytes, and no token count.
        self.leave(
            asked,
            101,
            AnswerSource::Engine,
            None,
            crossed.to_client,
            (None, None),
        );
    }

    /// Opens the engine's WebSocket with a key of Fire's own, its secret and the client's offer
    /// of sub-protocols — no extension — and checks its answer (D-F11-109). With it, the mask
    /// Fire's own frames to the engine are masked with.
    fn open_engine(
        &self,
        backend: &Backend,
        target: &crate::registry::Target,
        path: &str,
        protocols: Option<&str>,
    ) -> Result<(loopback::Upgraded, [u8; 4]), RefusalReason> {
        let mut random = [0_u8; 20];
        getrandom::fill(&mut random).map_err(|_| RefusalReason::UpstreamClosed)?;
        let mut key_bytes = [0_u8; 16];
        key_bytes.copy_from_slice(&random[..16]);
        let key = loopback::opening_key(|bytes| *bytes = key_bytes);
        let mask = [random[16], random[17], random[18], random[19]];
        let bearer = match backend.api.auth {
            UpstreamAuth::Bearer => target.secret.as_ref().map(SecretValue::expose),
            UpstreamAuth::None => None,
        };
        let offered: Vec<(&str, &str)> = protocols
            .map(|protocols| vec![("sec-websocket-protocol", protocols)])
            .unwrap_or_default();
        let opened = loopback::upgrade(
            target.port,
            path,
            bearer,
            &key,
            &offered,
            (
                self.limits.upstream_connect,
                self.limits.upstream_first_byte,
            ),
        );
        match opened {
            // An engine whose accept is not its key's answered something else.
            Ok(opened)
                if opened.status == 101
                    && opened.header("sec-websocket-accept")
                        == Some(loopback::accept_key(&key).as_str()) =>
            {
                Ok((opened, mask))
            }
            Ok(_) => Err(RefusalReason::UpstreamInvalid),
            Err(loopback::LoopbackError::TimedOut) => Err(RefusalReason::UpstreamTimeout),
            Err(_) => Err(RefusalReason::UpstreamClosed),
        }
    }

    /// `POST /v1/videos`: a job made, and answered at once with its document (D-F11-47).
    fn submit(&self, request: &DataRequest<'_>, asked: &mut Asked, client: &mut dyn ClientStream) {
        let Some(jobs) = &self.jobs else {
            return self.refused(RefusalReason::AdapterNotBuilt, asked, client);
        };
        let peeked = match self.read(Route::Videos, request) {
            Ok(peeked) => peeked,
            Err(reason) => return self.refused(reason, asked, client),
        };
        let slot = match self.slot_of(&peeked.model) {
            Ok(slot) => slot,
            Err(reason) => return self.refused(reason, asked, client),
        };
        asked.model = Some(slot.model.clone());
        if Route::Videos.slot().map(fire_types::kb::Slot::as_str) != Some(slot.slot.as_str()) {
            return self.refused(RefusalReason::ModelDoesNotServeRoute, asked, client);
        }
        let using = self.using(slot.service_id);
        let backend = match self.ready_instance(&slot, &using, client, asked) {
            Ok(backend) => backend,
            Err(Some(reason)) => return self.refused(reason, asked, client),
            Err(None) => return,
        };
        let map = match adapter::job_plan(&backend, Route::Videos) {
            Ok((_, map)) => map,
            Err(reason) => return self.refused(reason, asked, client),
        };
        let body = peek::without_byte_order_mark(request.body);
        let workflow = backend
            .adapter
            .as_ref()
            .and_then(|adapter| adapter.workflow.as_deref());
        let body = if let Some(path) = workflow {
            let Some(document) = self.backends.workflow(slot.service_id, path) else {
                return self.refused(RefusalReason::AdapterInvalid, asked, client);
            };
            match rewrite::workflow(&document, body, &map, self.limits.max_body_bytes) {
                Ok(prepared) => prepared,
                Err(reason) => return self.refused(reason, asked, client),
            }
        } else if map.is_empty() {
            body.to_vec()
        } else {
            match rewrite::parse(body) {
                Ok(mut tree) => {
                    rewrite::apply(&mut tree, &map);
                    tree.text().into_bytes()
                }
                Err(reason) => return self.refused(reason, asked, client),
            }
        };
        // Room for one more: the oldest ended job goes; with every job still running, none
        // can be kept now (D-F11-102).
        if !jobs.room(&self.limits) {
            return self.refused(RefusalReason::QueueFull, asked, client);
        }
        let job = JobId::generate();
        let record =
            crate::jobs::queued(job, slot.model.clone(), slot.slot.clone(), request.key_id);
        if !jobs.create(&record) {
            return self.refused(RefusalReason::QueueFull, asked, client);
        }
        jobs.queue(PendingJob {
            job,
            service: slot.service_id,
            sequences: slot.sequences,
            content_type: if workflow.is_some() {
                Some(shape::JSON.to_owned())
            } else {
                request.content_type.map(str::to_owned)
            },
            body,
        });
        asked.job = Some(job);
        self.document(&record, asked, client);
    }

    /// `GET`, `GET …/content` and `DELETE` of a job's path: for the key that made it, and
    /// for no other — another key gets the answer an id that was never made gets (D-F11-47).
    fn job(
        &self,
        request: &DataRequest<'_>,
        job: &str,
        asked: &mut Asked,
        client: &mut dyn ClientStream,
    ) {
        let record = self.jobs.as_ref().and_then(|jobs| {
            jobs.read(job.parse().ok()?)
                .filter(|record| record.key_id == request.key_id)
        });
        let (Some(jobs), Some(mut record)) = (&self.jobs, record) else {
            return self.refused(RefusalReason::JobNotFound, asked, client);
        };
        asked.job = Some(record.job_id);
        asked.model = Some(record.model.clone());
        match (request.method, request.content) {
            (RouteMethod::Delete, _) => {
                jobs.remove(record.job_id);
                if !record.state.is_ended() {
                    record.state = fire_types::endpoint::JobState::Cancelled;
                    record.error = Some(fire_types::endpoint::JobError::Cancelled);
                }
                self.document(&record, asked, client);
            }
            (_, false) => self.document(&record, asked, client),
            (_, true) => match &record.output {
                Some(output) if record.state == fire_types::endpoint::JobState::Done => {
                    self.output(jobs.output(record.job_id), output, asked, client);
                }
                // Not there: it has not been made yet, or never will be; the document says
                // which (D-F11-103).
                _ => self.refused(RefusalReason::JobNotDone, asked, client),
            },
        }
    }

    /// A job's document, Fire's own.
    fn document(
        &self,
        record: &fire_types::endpoint::JobRecord,
        asked: &Asked,
        client: &mut dyn ClientStream,
    ) {
        let body = crate::jobs::document_body(record);
        let headers = [
            ("fire-source", "router"),
            ("content-type", "application/json"),
        ];
        if client.begin(200, &headers, Some(body.len() as u64)).is_ok() {
            let _ = client.write(&body);
        }
        self.leave(
            asked,
            200,
            AnswerSource::Router,
            None,
            body.len() as u64,
            (None, None),
        );
    }

    /// A done job's output: the engine's bytes, as they were fetched.
    fn output(
        &self,
        path: std::path::PathBuf,
        output: &fire_types::endpoint::JobOutput,
        asked: &Asked,
        client: &mut dyn ClientStream,
    ) {
        use std::io::Read as _;
        let Ok(mut file) = std::fs::File::open(path) else {
            return self.refused(RefusalReason::JobNotFound, asked, client);
        };
        let headers = [
            ("fire-source", "engine"),
            ("content-type", output.content_type.as_str()),
        ];
        if client.begin(200, &headers, Some(output.bytes)).is_err() {
            return;
        }
        let mut sent = 0_u64;
        let mut buffer = vec![0_u8; 64 << 10];
        while let Ok(read @ 1..) = file.read(&mut buffer) {
            if client.write(&buffer[..read]).is_err() {
                break;
            }
            sent += read as u64;
        }
        self.leave(asked, 200, AnswerSource::Engine, None, sent, (None, None));
    }

    /// Writes one of Fire's own answers and leaves its timing.
    fn refused(&self, reason: RefusalReason, asked: &Asked, client: &mut dyn ClientStream) {
        let refusal = answers::refusal(reason);
        let body = refusal.body();
        let wait = self.limits.retry_after.as_secs().max(1).to_string();
        let mut headers = vec![
            ("fire-source", "router"),
            ("content-type", "application/json"),
        ];
        if refusal.retry_after {
            headers.push(("retry-after", wait.as_str()));
        }
        if client
            .begin(refusal.status, &headers, Some(body.len() as u64))
            .is_ok()
        {
            let _ = client.write(&body);
        }
        self.leave(
            asked,
            refusal.status,
            AnswerSource::Router,
            None,
            body.len() as u64,
            (None, None),
        );
    }

    /// Leaves the request's timing: its times, its sizes and the engine's own counts, and no
    /// word of what was asked or answered.
    fn leave(
        &self,
        asked: &Asked,
        status: u16,
        source: AnswerSource,
        upstream_first_byte_ms: Option<u64>,
        response_bytes: u64,
        tokens: (Option<u64>, Option<u64>),
    ) {
        let timing = RequestTiming {
            at: Timestamp::now(),
            route: asked.route,
            model: asked.model.clone(),
            key_id: asked.key_id,
            status,
            stream: asked.stream,
            source,
            in_flight: asked.in_flight,
            queued_ms: asked.queued_ms,
            upstream_first_byte_ms,
            total_ms: millis(asked.began),
            request_bytes: asked.request_bytes,
            response_bytes,
            prompt_tokens: tokens.0,
            completion_tokens: tokens.1,
            load_wait_ms: asked.load_wait_ms,
            convert_ms: asked.convert_ms,
            job: asked.job,
        };
        if let Some(sink) = &self.sink {
            sink.record(timing.clone());
        }
        self.ring.record(timing);
    }
}
