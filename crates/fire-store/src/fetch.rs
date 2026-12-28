// SPDX-License-Identifier: Apache-2.0
//! One download, by artifact id (spec F05, §10.4).
//!
//! A fetch names an artifact and nothing else. The pin is read from the signed release; the
//! address is asked of the release's host policy before the first request and before every
//! redirect; the bytes are compared with the pin while they arrive and again, from the disk,
//! before the file is given its stored name. What a failure leaves behind is decided here
//! and written down in spec F05, D-F05-24: a partial is kept when trying again may work, and
//! removed when its bytes are wrong.

use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

use fire_kb::{Release, host_allowed};
use fire_net::NetError;
use fire_net::download::{
    HttpsTransport, Opened, Pace, Request, Sink, StreamError, Transport, stream,
};
use fire_types::action::{DownloadFacts, Grants};
use fire_types::kb::{ArtifactPin, Sha256Hex};
use fire_types::{ActionCode, ArtifactSource, KbRef, PartialRecord, SCHEMA_VERSION, SafetyClass};

use crate::limits::Limits;
use crate::store::{
    BLOBS, DOCUMENT, DOWNLOADS, PART, Store, StoreError, Stored, at, check_file, digest_of,
    partial_record, reference, rel, remove_file,
};

/// What was agreed for one download.
///
/// The store does not read a pin for consent itself: what a download needs agreed is
/// [`DownloadFacts`], the answer of the one function that reads a pin for that
/// (`fire_recipe::download_facts`), and what was agreed is [`Grants`]. The store compares
/// the two before anything else.
#[derive(Debug, Clone, Copy)]
pub struct Consent<'a> {
    /// What this download needs agreed.
    pub facts: &'a DownloadFacts,
    /// What the user, or a policy, agreed to for the plan. An absent `approval` means the
    /// plan is not approved, and nothing is fetched.
    pub grants: &'a Grants,
}

/// How one fetch is carried out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FetchOptions {
    /// The free space of the state root's volume, in bytes, as the probe reads it now.
    /// Absent: not known. Nothing is then refused before the request; a write the system
    /// refuses for want of space is `DISK_FULL` all the same.
    pub free_bytes: Option<u64>,
    /// The most that may arrive per second, in bytes. Absent: no cap.
    pub rate: Option<u64>,
    /// The bounds of the mechanism.
    pub limits: Limits,
}

/// How far a download is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress<'a> {
    /// The artifact.
    pub artifact: &'a KbRef,
    /// How much of it is on the disk, in bytes.
    pub done: u64,
    /// How much it is, in bytes: the pin's size.
    pub total: u64,
}

/// What a fetch reports to, and what can stop it.
pub struct Watch<'a> {
    /// Called after every block that was written.
    pub progress: &'a mut dyn FnMut(Progress<'_>),
    /// Read between blocks and while nothing arrives. Set: the fetch ends `CANCELLED`, with
    /// its partial kept.
    pub cancel: &'a AtomicBool,
}

/// Where the bytes of a fetch come from.
#[derive(Clone, Copy)]
pub struct Via<'a> {
    pub(crate) transport: &'a dyn Transport,
    pub(crate) source: ArtifactSource,
    pub(crate) media: Option<&'a crate::LiveMedia>,
}

impl<'a> Via<'a> {
    /// The network: any transport that asks a host. The development source is not made
    /// here; see [`crate::development_source`].
    pub fn network(transport: &'a dyn Transport) -> Self {
        Self {
            transport,
            source: ArtifactSource::Network,
            media: None,
        }
    }

    /// Ask the content-addressed image first, under the same consent as the transport.
    #[must_use]
    pub const fn with_media(mut self, media: Option<&'a crate::LiveMedia>) -> Self {
        self.media = media;
        self
    }
}

/// The transport a download goes through when nothing stands in for the network: Fire's own
/// HTTPS client, held to `limits` — a connection made within [`Limits::connect`], an answer
/// begun within [`Limits::idle`]. It follows no redirect and reads no proxy from the
/// environment. `user_agent` is Fire's own name and version and nothing else.
///
/// It is made here so that the two bounds of [`Limits`] that a transport keeps are applied in
/// one place, by the crate that states them.
pub fn https(user_agent: &str, limits: &Limits) -> HttpsTransport {
    HttpsTransport::new(user_agent, limits.connect, limits.idle)
}

/// The pin of an artifact, when the release pins it and it is a download.
fn pin_of<'r>(release: &'r Release, artifact: &KbRef) -> Result<&'r ArtifactPin, StoreError> {
    let pin = release
        .artifact(artifact.as_str())
        .map(|entry| &entry.pin)
        .ok_or_else(|| {
            StoreError::new(
                ActionCode::RecipeInvalid,
                format!("`{artifact}` is not a pin of the release"),
            )
        })?;
    if pin.urls.is_empty() {
        return Err(StoreError::new(
            ActionCode::StepKindNotBuilt,
            format!("the pin `{artifact}` is not a download"),
        ));
    }
    Ok(pin)
}

/// Compares what a download needs agreed with what was agreed (D-F05-19).
fn agreed(pin: &ArtifactPin, consent: &Consent<'_>) -> Result<(), StoreError> {
    let missing = |why: String| StoreError::new(ActionCode::ConsentMissing, why);
    if consent.grants.approval.is_none() {
        return Err(missing("the plan is not approved".to_owned()));
    }
    if consent.facts.artifact.as_str() != pin.id {
        return Err(missing(format!(
            "the consent that was handed over is for `{}`, not for `{}`",
            consent.facts.artifact, pin.id
        )));
    }
    if consent.grants.max_class < SafetyClass::S1 {
        return Err(StoreError::new(
            ActionCode::ClassNotAllowed,
            "what was approved allows no write under the state root",
        ));
    }
    for flag in &consent.facts.flags {
        if !consent.grants.consent.contains(flag) {
            return Err(missing(format!(
                "the download needs `{}`, which was not given",
                flag.as_str()
            )));
        }
    }
    Ok(())
}

/// The first address of a pin that the host policy allows as a first request (D-F05-21).
fn first_allowed<'p>(pin: &'p ArtifactPin, release: &Release) -> Result<&'p str, StoreError> {
    let mut why = String::new();
    for url in &pin.urls {
        let decision = host_allowed(url, release.allowed_hosts(), release.host_policy(), false);
        if decision.is_allowed() {
            return Ok(url);
        }
        if let fire_kb::HostDecision::Refused { detail, .. } = decision {
            why = detail;
        }
    }
    Err(StoreError::new(ActionCode::HostNotAllowed, why))
}

/// What a failed request means for the run.
///
/// The sentence is the store's own, never the transport's: what a transport says about a
/// failure may repeat the address it was asking, and the address of a redirect may carry a
/// signature that belongs in no journal.
fn net_error(error: &NetError, pin: &ArtifactPin) -> StoreError {
    let (code, detail) = match error {
        NetError::Status {
            status: status @ (401 | 403),
            ..
        } if pin.gated == Some(true) => (
            ActionCode::Gated,
            format!("the host answered {status} for a file it gives only to a granted account"),
        ),
        NetError::Status { status, .. } => (
            ActionCode::HttpStatus,
            format!("the host answered {status}"),
        ),
        NetError::Timeout { .. } => (ActionCode::Timeout, "nothing arrived in time".to_owned()),
        NetError::Unreachable { .. } => (
            ActionCode::Offline,
            "the host could not be reached, or the line went away".to_owned(),
        ),
        NetError::Tls { .. } => (
            ActionCode::ConnectionNotSecured,
            "the connection was made and its certificate or its handshake was not accepted"
                .to_owned(),
        ),
        NetError::NotHttps(_) => (
            ActionCode::HostNotAllowed,
            "the address is not an https address".to_owned(),
        ),
        NetError::TooLarge { .. } => (
            ActionCode::SizeMismatch,
            "the host sent more than the pin states".to_owned(),
        ),
    };
    StoreError::new(code, detail)
}

/// The partial file as a sink: every block is counted against the pin before it is written.
struct PartialSink<'p> {
    writer: Box<dyn Write>,
    written: u64,
    limit: u64,
    exceeded: bool,
    artifact: &'p KbRef,
    progress: &'p mut dyn FnMut(Progress<'_>),
}

impl Sink for PartialSink<'_> {
    fn write(&mut self, block: &[u8]) -> std::io::Result<()> {
        let after = self.written.saturating_add(block.len() as u64);
        if after > self.limit {
            // The block is not written: the file never grows past its pin.
            self.exceeded = true;
            return Err(std::io::Error::other("more bytes than the pin states"));
        }
        self.writer.write_all(block)?;
        self.written = after;
        (self.progress)(Progress {
            artifact: self.artifact,
            done: after,
            total: self.limit,
        });
        Ok(())
    }
}

/// One fetch, once the pin, the consent and the host were accepted.
struct Job<'j> {
    store: &'j Store<'j>,
    artifact: &'j KbRef,
    pin: &'j ArtifactPin,
    sha256: Sha256Hex,
    release: &'j Release,
    via: Via<'j>,
    options: &'j FetchOptions,
}

impl Job<'_> {
    fn part(&self) -> std::path::PathBuf {
        at(self.store.dir, &rel(DOWNLOADS, &self.sha256, PART))
    }

    /// How much of an unfinished download is on the disk.
    fn partial_bytes(&self) -> Option<u64> {
        fs::metadata(self.part()).ok().map(|found| found.len())
    }

    /// Removes the partial and its record: its bytes are wrong, or cannot be resumed.
    fn discard(&self) -> Result<(), StoreError> {
        for suffix in [PART, DOCUMENT] {
            let path = at(self.store.dir, &rel(DOWNLOADS, &self.sha256, suffix));
            remove_file(&path).map_err(|error| {
                StoreError::new(ActionCode::WriteFailed, error.kind().to_string())
            })?;
        }
        Ok(())
    }

    /// Where a download goes on from, and against what: the length of a partial that can be
    /// resumed and the validator it was started with, or nought (D-F05-22).
    fn resumable(&self) -> Result<(u64, Option<String>), StoreError> {
        let record = partial_record(self.store.dir, &self.sha256)
            .filter(|found| found.bytes == self.pin.bytes && found.source == self.via.source);
        match (record, self.partial_bytes()) {
            // It already has the pin's length: it is not asked for again, it is verified.
            (Some(record), Some(length)) if length == self.pin.bytes => {
                Ok((length, record.validator))
            }
            (Some(record), Some(length))
                if length < self.pin.bytes && record.validator.is_some() =>
            {
                Ok((length, record.validator))
            }
            _ => {
                self.discard()?;
                Ok((0, None))
            }
        }
    }

    /// Asks for the file, through every redirect the policy allows, and writes what arrives
    /// to the partial. `Ok`: the partial has the pin's length.
    fn download(&self, first: &str, watch: &mut Watch<'_>) -> Result<(), StoreError> {
        let (mut offset, mut validator) = self.resumable()?;
        if offset == self.pin.bytes {
            return Ok(());
        }
        let wanted = self.pin.bytes - offset;
        if self.options.free_bytes.is_some_and(|free| free < wanted) {
            return Err(StoreError::new(
                ActionCode::DiskFull,
                format!("{wanted} bytes are still to arrive and the volume has less free"),
            )
            .keeping(self.partial_bytes()));
        }
        let mut url = first.to_owned();
        let mut redirects = 0;
        let mut asked_whole = false;
        loop {
            if watch.cancel.load(Ordering::SeqCst) {
                return Err(
                    StoreError::new(ActionCode::Cancelled, "stopped before a request")
                        .keeping(self.partial_bytes()),
                );
            }
            let opened = self.via.transport.open(&Request {
                url: &url,
                offset,
                if_range: validator.as_deref(),
            });
            match opened {
                // The server will not serve the rest of a partial: it is asked once for the
                // whole file, and the partial starts again.
                Err(NetError::Status { status: 416, .. }) if offset > 0 && !asked_whole => {
                    self.discard()?;
                    (offset, validator, asked_whole) = (0, None, true);
                }
                Err(error) => return Err(net_error(&error, self.pin).keeping(self.partial_bytes())),
                Ok(Opened::Redirect { to }) => {
                    redirects += 1;
                    let allowed = redirects <= self.options.limits.redirects
                        && host_allowed(
                            &to,
                            self.release.allowed_hosts(),
                            self.release.host_policy(),
                            true,
                        )
                        .is_allowed();
                    if !allowed {
                        // The address is not written down: it may carry a signature.
                        return Err(StoreError::new(
                            ActionCode::RedirectNotAllowed,
                            "the download was sent on to an address the release does not allow",
                        )
                        .keeping(self.partial_bytes()));
                    }
                    url = to;
                }
                Ok(Opened::Body {
                    from,
                    total,
                    validator: served,
                    body,
                }) => return self.receive(offset, from, total, served, body, watch),
            }
        }
    }

    /// Writes one body to the partial, counting it against the pin (D-F05-23).
    fn receive(
        &self,
        offset: u64,
        from: u64,
        total: Option<u64>,
        served: Option<String>,
        body: Box<dyn std::io::Read + Send>,
        watch: &mut Watch<'_>,
    ) -> Result<(), StoreError> {
        let wrong_size = |why: String| StoreError::new(ActionCode::SizeMismatch, why);
        let refused = |error: &std::io::Error| {
            StoreError::new(ActionCode::WriteFailed, error.kind().to_string())
        };
        if total.is_some_and(|total| total != self.pin.bytes) {
            self.discard()?;
            return Err(wrong_size(format!(
                "the host declares another size than the {} bytes the pin states",
                self.pin.bytes
            )));
        }
        if from != offset && from != 0 {
            return Err(StoreError::new(
                ActionCode::HttpStatus,
                "the host answered with a part of the file that was not asked for",
            )
            .keeping(self.partial_bytes()));
        }
        let part = self.part();
        let mut open = fs::OpenOptions::new();
        if from == 0 {
            // The whole file is coming — a first attempt, or a file that changed, or a server
            // that serves no ranges. The partial starts again; two parts are never joined.
            self.store.write_document(
                &rel(DOWNLOADS, &self.sha256, DOCUMENT),
                &PartialRecord {
                    schema_version: SCHEMA_VERSION,
                    artifact: self.artifact.clone(),
                    sha256: self.sha256.clone(),
                    bytes: self.pin.bytes,
                    validator: served,
                    source: self.via.source,
                },
            )?;
            open.write(true).create(true).truncate(true);
        } else {
            open.append(true);
        }
        let file = open.open(&part).map_err(|error| refused(&error))?;
        let flushed = file.try_clone().map_err(|error| refused(&error))?;
        let mut sink = PartialSink {
            writer: (self.store.wrap)(Box::new(file)),
            written: from,
            limit: self.pin.bytes,
            exceeded: false,
            artifact: self.artifact,
            progress: &mut *watch.progress,
        };
        let pace = Pace {
            idle: self.options.limits.idle,
            rate: self.options.rate,
            block_bytes: self.options.limits.block_bytes,
        };
        // The address is not handed on: an error must not be able to repeat it.
        let ended = stream("the download", body, &mut sink, &pace, watch.cancel);
        let _ = sink.writer.flush();
        let (written, exceeded) = (sink.written, sink.exceeded);
        drop(sink);
        let _ = flushed.sync_data();
        match ended {
            Ok(_) if written == self.pin.bytes => Ok(()),
            // The host had declared the pin's size and the body ended before it: the line
            // dropped, and what arrived is kept.
            Ok(_) if total.is_some() => Err(StoreError::new(
                ActionCode::Timeout,
                "the download stopped arriving before its end",
            )
            .keeping(self.partial_bytes())),
            // The host declared nothing, so this was the whole file, and it is too short.
            Ok(_) => {
                self.discard()?;
                Err(wrong_size(format!(
                    "the host sent {written} bytes and the pin states {}",
                    self.pin.bytes
                )))
            }
            Err(StreamError::Sink(_)) if exceeded => {
                self.discard()?;
                Err(wrong_size(format!(
                    "the host sent more than the {} bytes the pin states",
                    self.pin.bytes
                )))
            }
            Err(StreamError::Sink(error)) => {
                let full = matches!(
                    error.kind(),
                    std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
                );
                let code = if full {
                    ActionCode::DiskFull
                } else {
                    ActionCode::WriteFailed
                };
                Err(StoreError::new(code, error.kind().to_string()).keeping(self.partial_bytes()))
            }
            Err(StreamError::Net(error)) => {
                Err(net_error(&error, self.pin).keeping(self.partial_bytes()))
            }
            Err(StreamError::Cancelled) => Err(StoreError::new(
                ActionCode::Cancelled,
                "stopped while downloading",
            )
            .keeping(self.partial_bytes())),
        }
    }

    /// Verifies the partial from the disk and gives it its stored name (D-F05-16).
    fn finish(&self, cancel: &AtomicBool) -> Result<Stored, StoreError> {
        let part = self.part();
        match check_file(&part, self.pin.bytes, &self.sha256, cancel) {
            Ok(()) => {}
            Err(stopped) if stopped.code == ActionCode::Cancelled => {
                return Err(stopped.keeping(self.partial_bytes()));
            }
            Err(wrong) => {
                self.discard()?;
                return Err(wrong);
            }
        }
        let refused = |error: &std::io::Error| {
            StoreError::new(ActionCode::WriteFailed, error.kind().to_string())
                .keeping(self.partial_bytes())
        };
        let path = rel(BLOBS, &self.sha256, "");
        let blob = at(self.store.dir, &path);
        if let Some(folder) = blob.parent() {
            fs::create_dir_all(folder).map_err(|error| refused(&error))?;
        }
        fs::rename(&part, &blob).map_err(|error| refused(&error))?;
        // On the systems that can flush a folder, the rename is made durable; where a folder
        // cannot be opened this does nothing.
        if let Some(folder) = blob.parent().and_then(|folder| fs::File::open(folder).ok()) {
            let _ = folder.sync_all();
        }
        let source =
            self.store
                .downloaded(self.artifact, &self.sha256, self.pin.bytes, self.via.source)?;
        self.discard()?;
        Ok(Stored {
            artifact: self.artifact.clone(),
            sha256: self.sha256.clone(),
            bytes: self.pin.bytes,
            path,
            fetched: true,
            source,
        })
    }

    /// What is already stored for the pin, verified again; a file that no longer verifies is
    /// removed, and the fetch goes on (D-F05-17).
    fn already(&self, cancel: &AtomicBool, live: bool) -> Result<Option<Stored>, StoreError> {
        let path = rel(BLOBS, &self.sha256, "");
        let blob = at(self.store.dir, &path);
        if live {
            if crate::live::regular(&blob)?.is_none() {
                return Ok(None);
            }
        } else if !blob.is_file() {
            return Ok(None);
        }
        match check_file(&blob, self.pin.bytes, &self.sha256, cancel) {
            Ok(()) => {}
            // A corrupt lower layer must not be hidden with a whiteout or replaced online.
            Err(stopped) if live || stopped.code == ActionCode::Cancelled => return Err(stopped),
            Err(_) => {
                remove_file(&blob).map_err(|error| {
                    StoreError::new(ActionCode::WriteFailed, error.kind().to_string())
                })?;
                return Ok(None);
            }
        }
        // A file with no reference was placed by a process that ended before it could write
        // one; where its bytes came from is then what its partial's record still says.
        let source = reference(self.store.dir, &self.sha256)
            .map(|found| found.source)
            .or_else(|| partial_record(self.store.dir, &self.sha256).map(|found| found.source))
            .unwrap_or(if live {
                ArtifactSource::Found
            } else {
                self.via.source
            });
        let source = self
            .store
            .refer(self.artifact, &self.sha256, self.pin.bytes, source)?;
        self.discard()?;
        Ok(Some(Stored {
            artifact: self.artifact.clone(),
            sha256: self.sha256.clone(),
            bytes: self.pin.bytes,
            path,
            fetched: false,
            source,
        }))
    }
}

impl Store<'_> {
    /// Fetches one artifact of `release` into the store, and returns it once the bytes on the
    /// disk were compared with its pin. It never returns a path to bytes it has not verified.
    ///
    /// Before a byte is written, in this order: the artifact is a pin of the release and a
    /// download; `consent` covers it; what is already stored is verified and returned with
    /// `fetched: false`; the host policy allows the pin's address; a partial an earlier
    /// attempt left is resumed against its validator or discarded; the free space is enough.
    /// Every redirect is asked of the host policy before it is followed.
    ///
    /// What each failure leaves on the disk is the table of spec F05, D-F05-24;
    /// [`StoreError::partial_bytes`] says it for this call.
    pub fn fetch(
        &self,
        artifact: &KbRef,
        release: &Release,
        consent: &Consent<'_>,
        via: &Via<'_>,
        options: &FetchOptions,
        watch: &mut Watch<'_>,
    ) -> Result<Stored, StoreError> {
        let pin = pin_of(release, artifact)?;
        let sha256 = digest_of(pin)?;
        agreed(pin, consent)?;
        self.locked()?;
        let job = Job {
            store: self,
            artifact,
            pin,
            sha256,
            release,
            via: *via,
            options,
        };
        let media = via.media;
        if let Some(stored) = job.already(watch.cancel, media.is_some())? {
            return Ok(stored);
        }
        if let Some(media) = media
            && release.signed_artifact(artifact.as_str()).is_some()
            && let Some(candidate) = media.find(pin)?
        {
            // The overlay normally avoids this copy. Never hard-link mutable preloads.
            let stored = self.adopt(pin, &candidate, crate::Bring::Copy, watch.cancel)?;
            job.discard()?;
            return Ok(stored);
        }
        let first = first_allowed(pin, release)?;
        job.download(first, watch)?;
        job.finish(watch.cancel)
    }
}
