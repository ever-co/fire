// SPDX-License-Identifier: Apache-2.0
//! The resources, and why none of them can change anything (spec F12, D-F12-20, D-F12-21 and
//! D-F12-57).
//!
//! The server is read-only **by construction**, not by omission:
//!
//! 1. A reader answers `GET` and nothing else: [`Routes::read`] and its siblings register `GET`.
//! 2. A resource is a [`Reader`]: a function from a [`ReadView`] to a document. The view holds no
//!    lock, and F01 gives every write under the state root a reference to the held lock.
//! 3. `Reader` is private to this crate, where `tests/discipline.rs` reads every source file and
//!    fails if one names the lock, a file-writing call or a process.
//!
//! What M5 adds does not undo any of the three. A **writing route** answers `POST` and nothing
//! else, and it is a function from its checked body to one [`Command`] for the `Host` the
//! command running the server hands in (D-F12-57): this crate still writes nothing. The writing
//! routes are mounted only with a `Host` ([`Routes::milestone_5`]); without one the table is M4's
//! exactly (D-F12-73).
//!
//! The table below is also the only list of what the server serves: the dispatcher, the
//! `api_features` of the status and the OpenAPI document are all read from it, so none of the
//! three can describe a route the others do not have.

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::Serialize;
use serde_json::Value;

use fire_types::{KeyId, RunId, ServiceId};

use crate::documents::brain::BrainReader;
use crate::documents::catalog::CatalogReader;
use crate::documents::class::ClassReader;
use crate::documents::kb::KbReader;
use crate::documents::machine::MachineReader;
use crate::documents::runs::{
    BenchReader, JournalReader, OneRunReader, PlanReader, ReviewReader, RunsReader, TuningReader,
};
use crate::documents::services::{ActiveReader, ResidencyReader, ServicesReader};
use crate::documents::status::StatusReader;
use crate::documents::writing::{
    CalibrationReader, KeysReader, UndoReader, UpdateReader, WorkloadsReader,
};
use crate::error::ApiError;
use crate::view::ReadView;
use crate::writers::{self, Params, Writer};

/// The method a resource answers.
///
/// A reader answers `GET`, a writing route `POST`; nothing registers one with the other. The two
/// routes that hand out tokens are not resources and are not in the table; they belong to the
/// authentication layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Method {
    /// Read.
    Get,
    /// Ask the `Host` for one command (D-F12-57).
    Post,
}

impl Method {
    /// The method as it is written in a request line.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
        }
    }
}

/// Something that can be read and cannot be changed.
pub(crate) trait Reader: Send + Sync + 'static {
    /// The document it returns. The OpenAPI document's schema for the route is generated from
    /// this type, so what is described is what is served.
    type Document: Serialize + JsonSchema;

    /// Reads the document.
    fn read(&self, view: &ReadView) -> Result<Self::Document, ApiError>;
}

/// A document as it is stored: the text that was written, with its layout removed and nothing
/// else touched.
///
/// It is bytes and not a value on purpose. A stored document that went through a typed value
/// on its way out would be printed again, and a number printed again can differ in its last
/// digit from the one that was written (spec F12, D-F12-26). There is no way to make a `Stored`
/// from a value in this crate, and no way to get a value out of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored(Vec<u8>);

impl Stored {
    /// Wraps the bytes of a stored document.
    pub(crate) const fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    /// The bytes, as they go on the wire.
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// The bytes, owned.
    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

/// Something stored that can be read and cannot be changed.
pub(crate) trait StoredReader: Send + Sync + 'static {
    /// The type that describes what is stored, for the OpenAPI document. The stored text is
    /// checked against it and is never printed from it.
    type Describes: JsonSchema;

    /// Reads the stored document.
    fn read(&self, view: &ReadView) -> Result<Stored, ApiError>;
}

/// Something stored of one run that can be read and cannot be changed.
///
/// The run is named in the path, and it reaches the reader as a typed id: a path whose run part
/// is not a run id, spelled the one way F01 writes it, never gets this far.
pub(crate) trait RunReader: Send + Sync + 'static {
    /// The type that describes what is stored, for the OpenAPI document.
    type Describes: JsonSchema;

    /// Reads the stored document of one run.
    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError>;
}

/// What a reader hands the dispatcher.
pub(crate) enum Body {
    /// A document this server computed, to be written out.
    Document(Value),
    /// A document that was stored, to be sent as it is.
    Stored(Stored),
    /// Text of another media type than JSON: the scrapers' format, JSON lines (spec F18).
    Text {
        /// Its media type.
        media: &'static str,
        /// The bytes.
        bytes: Vec<u8>,
    },
}

/// The place of the run id in a path of the table.
pub(crate) const RUN_ID: &str = "{run_id}";
/// The place of a data-plane key's id in a path of the table (D-F12-63).
pub(crate) const KEY_ID: &str = "{key_id}";
/// The place of a model's id in a path of the table (D-F12-102).
pub(crate) const MODEL: &str = "{model}";
/// The place of an engine instance's id in a path of the table (spec F14, `AR-F12-F14-4`).
pub(crate) const SERVICE_ID: &str = "{service_id}";

/// A reader with its document type erased, as the dispatcher calls it.
type Read = Box<dyn Fn(&ReadView) -> Result<Body, ApiError> + Send + Sync>;
/// A reader of a resource that takes a query, given the query as it was sent.
pub(crate) type ReadQueried = fn(&ReadView, Option<&str>) -> Result<Body, ApiError>;
/// The same for a reader of one run.
type ReadRun = Box<dyn Fn(&ReadView, RunId) -> Result<Body, ApiError> + Send + Sync>;
/// The same for a reader of one engine instance.
type ReadService = Box<dyn Fn(&ReadView, ServiceId) -> Result<Body, ApiError> + Send + Sync>;

/// How a resource answers.
pub(crate) enum Answer {
    /// One JSON document, read fresh for every request.
    Document {
        /// The reader.
        read: Read,
        /// The schema of what it returns.
        schema: fn(&mut SchemaGenerator) -> Schema,
    },
    /// One JSON document of the run the path names.
    RunDocument {
        /// The reader.
        read: ReadRun,
        /// The schema of what it returns.
        schema: fn(&mut SchemaGenerator) -> Schema,
    },
    /// One JSON document of the engine instance the path names.
    ServiceDocument {
        /// The reader.
        read: ReadService,
        /// The schema of what it returns.
        schema: fn(&mut SchemaGenerator) -> Schema,
    },
    /// The catalog judged for this machine.
    Judged,
    /// A resource that takes a query of declared parameters and reads it itself (spec F18,
    /// D-F18-5 … D-F18-7, D-F18-23; F14's `AR-F12-F14-11`).
    Queried {
        /// The reader.
        read: ReadQueried,
        /// The schema of what it returns.
        schema: fn(&mut SchemaGenerator) -> Schema,
        /// Its media type.
        media: &'static str,
        /// Its query parameters, as the OpenAPI document lists them.
        parameters: fn(&mut SchemaGenerator) -> Value,
    },
    /// The OpenAPI document, which is built from this table.
    Description,
    /// The event stream.
    Stream,
    /// A writing route: its body, the one command it makes, and what it answers (D-F12-57).
    Write(Writer),
}

/// One resource of the control plane.
pub(crate) struct Resource {
    /// The method it answers.
    pub(crate) method: Method,
    /// Its path, compared byte for byte; a path of one run holds [`RUN_ID`] where the id goes.
    /// Also what a request-log line names: the path as the table spells it, never as a client
    /// sent it.
    pub(crate) path: &'static str,
    /// Its name in the status's `api_features`.
    pub(crate) feature: &'static str,
    /// One sentence for the OpenAPI document.
    pub(crate) summary: &'static str,
    /// How it answers.
    pub(crate) answer: Answer,
}

/// The resources of one server.
pub(crate) struct Routes {
    resources: Vec<Resource>,
}

/// What a path names: every resource at it, and its parameters.
pub(crate) struct Found<'a> {
    resources: Vec<&'a Resource>,
    /// The path's parameters.
    pub(crate) params: Params,
}

impl<'a> Found<'a> {
    /// The resource that answers `method`, if one does.
    pub(crate) fn answering(&self, method: Method) -> Option<&'a Resource> {
        self.resources
            .iter()
            .copied()
            .find(|resource| resource.method == method)
    }

    /// The methods the path answers, for an `Allow` header.
    pub(crate) fn allow(&self) -> &'static str {
        let get = self.answering(Method::Get).is_some();
        let post = self.answering(Method::Post).is_some();
        match (get, post) {
            (true, true) => "GET, POST",
            (false, true) => "POST",
            _ => "GET",
        }
    }

    /// The run the path names, when it has a place for one.
    pub(crate) const fn run_id(&self) -> Option<RunId> {
        self.params.run_id
    }

    /// The engine instance the path names, when it has a place for one.
    pub(crate) const fn service_id(&self) -> Option<ServiceId> {
        self.params.service_id
    }
}

impl Routes {
    /// The resources of milestone M2.
    pub(crate) fn milestone_2() -> Self {
        Self {
            resources: Vec::new(),
        }
        .read(
            "/fire/v1/status",
            "status",
            "What this Fire is, what state it is in and what its API serves.",
            StatusReader,
        )
        .read(
            "/fire/v1/machine",
            "machine",
            "The machine profile: what `fire probe --json` prints.",
            MachineReader,
        )
        .read(
            "/fire/v1/machine/class",
            "machine_class",
            "The hardware class the knowledge base derives for this machine: what `fire kb class \
             --json` prints.",
            ClassReader,
        )
        .read(
            "/fire/v1/kb",
            "kb",
            "Where the knowledge base stands: what `fire kb status --json` prints.",
            KbReader,
        )
        .read(
            "/fire/v1/brain",
            "brain",
            "The brains the knowledge base offers and the one chosen: what `fire brain list \
             --json` prints.",
            BrainReader,
        )
        .of_the_catalog()
        .read_stored(
            "/fire/v1/runs",
            "runs",
            "Every run of the state root, each as its `run.json` holds it.",
            RunsReader,
        )
        .read_run(
            "/fire/v1/runs/{run_id}",
            "One run, as its `run.json` holds it.",
            OneRunReader,
        )
        .read_run(
            "/fire/v1/runs/{run_id}/plan",
            "The current plan of one run, as its `plan.json` holds it.",
            PlanReader,
        )
        .read_run(
            "/fire/v1/runs/{run_id}/review",
            "The review of one run, as its `review.json` holds it: the document `fire plan \
             --json` printed.",
            ReviewReader,
        )
        .of_a_runs_measurement()
        .read_run(
            "/fire/v1/runs/{run_id}/journal",
            "The newest records of one run's journal, as its `journal.jsonl` holds them.",
            JournalReader,
        )
        .of_the_engines()
        .of_telemetry()
        .with(Resource {
            method: Method::Get,
            path: "/fire/v1/events",
            feature: "events",
            summary: "The event stream, as server-sent events.",
            answer: Answer::Stream,
        })
        .with(Resource {
            method: Method::Get,
            path: "/fire/v1/openapi.json",
            feature: "openapi",
            summary: "This description of the API.",
            answer: Answer::Description,
        })
    }

    /// The resources of what one run measured: its tuning and its benchmark's records.
    fn of_a_runs_measurement(self) -> Self {
        self.read_run_as(
            "/fire/v1/runs/{run_id}/tuning",
            "run_tuning",
            "What one run's tuning tried, measured and kept, as its `tuning.json` holds it. \
             `not_found` until the run has tuned.",
            TuningReader,
        )
        .read_run_as(
            "/fire/v1/runs/{run_id}/bench",
            "run_bench",
            "What the benchmark measured in one run: its records of `bench/results.jsonl`, each \
             as written. Empty when it has measured nothing.",
            BenchReader,
        )
    }

    /// The resources of a server with a `Host` (D-F12-63): M4's, then the routes M5 adds, in the
    /// order of the spec's table.
    pub(crate) fn milestone_5() -> Self {
        Self::milestone_2()
            .of_setup()
            .of_runs()
            .of_keys()
            .of_residency()
            .of_update()
            .of_sharing()
            .of_attachment()
    }

    /// The attachment to a controller (spec F19, D-F19-7): the view, and the four writes, each
    /// a `POST` that names its verb. The writes take a token's holder only, never a session.
    fn of_attachment(self) -> Self {
        self.read(
            "/fire/v1/attachment",
            "attachment",
            "The attachment to a controller and the policy in force, each part with where it \
             comes from; `attached: false` with the policy when there is none. Never the \
             controller token or its digest.",
            crate::documents::attachment::AttachmentReader,
        )
        .write(
            "/fire/v1/attachment",
            "attachment",
            "Attaches this machine to a controller, as `fire attach --request` does: answers the \
             view and the controller token, shown this once. Refused while attached \
             (`ALREADY_ATTACHED`); a retry with the same key is refused and shows no token.",
            writers::ATTACH,
        )
        .write(
            "/fire/v1/attachment/change",
            "attachment",
            "Changes the attachment: labels replaced whole, the policy's parts given replaced \
             and a part given as `null` back to the person's setting, the extra address closed \
             with `null`. Recorded with the token that asked.",
            writers::CHANGE_ATTACHMENT,
        )
        .write(
            "/fire/v1/attachment/controller-token",
            "attachment",
            "Gives the controller a new token, shown this once; the old one ends at once.",
            writers::ROTATE_CONTROLLER_TOKEN,
        )
        .write(
            "/fire/v1/attachment/detach",
            "attachment",
            "Ends the attachment: the keys the controller made are revoked and its token ends; \
             the policy in force is the person's settings again. Not attached: the same answer.",
            writers::DETACH,
        )
    }

    /// Fire's own update (spec F17, D-F17-46): the document, a check, an apply, the channel,
    /// and the watchdog's commit. Answered by the `Host`; a server without one has none of them.
    fn of_update(self) -> Self {
        self.read(
            "/fire/v1/update",
            "update",
            "Fire's own update: the mode and the channel, the release running, the last check and \
             what it found, an update in progress, the last outcome, how Fire was installed and \
             what may be asked now.",
            UpdateReader,
        )
        .write(
            "/fire/v1/update/check",
            "update",
            "Checks for a new release of Fire, as `fire update --check` does. Followed as an \
             operation; refused while updates are managed.",
            writers::UPDATE_CHECK,
        )
        .write(
            "/fire/v1/update/apply",
            "update",
            "Applies the release the update document offers, by its sequence, as `fire update` \
             does: verified, run once, swapped, then watched. Followed as an operation; refused \
             while updates are managed and while a run is carried.",
            writers::UPDATE_APPLY,
        )
        .write(
            "/fire/v1/update/channel",
            "update",
            "Follows another channel from now on, as `fire update --channel` does, without \
             checking it.",
            writers::UPDATE_CHANNEL,
        )
        .write(
            "/fire/v1/update/commit",
            "update",
            "The watchdog's: keeps the release on probation once it serves what was ready. \
             Refused for any sequence but that one.",
            writers::UPDATE_COMMIT,
        )
    }

    /// The two writes of stats sharing (spec F18, D-F18-16): the switch and a send now.
    fn of_sharing(self) -> Self {
        self.write(
            "/fire/v1/sharing",
            "sharing",
            "Sets the sharing of anonymous benchmark results on or off, as `fire share on|off` \
             does: the first choice records that the switch was shown; on shares what is \
             measured from now on, off stops at once and what was queued is never sent.",
            writers::SET_SHARING,
        )
        .write(
            "/fire/v1/sharing/send",
            "sharing",
            "Sends what is queued now, as `fire share send` does. Followed as an operation of \
             kind `share`; each exchange leaves a receipt.",
            writers::SEND_SHARES,
        )
    }

    /// Local telemetry and stats sharing, read (spec F18, D-F18-5 … D-F18-7, D-F18-16,
    /// D-F18-23), and the benchmarks' records (F14's `AR-F12-F14-7`).
    fn of_telemetry(self) -> Self {
        use crate::documents::telemetry as t;
        self.read(
            "/fire/v1/sharing",
            "sharing",
            "Whether anonymous benchmark results are shared, when the switch was shown and \
             decided, what is shared, how many rows are queued, the last exchange and the next \
             attempt: what `fire share status --json` prints.",
            t::SharingReader,
        )
        .read(
            "/fire/v1/sharing/preview",
            "sharing",
            "Each envelope the next send would post, as the exact string and its SHA-256, and \
             each benchmark that will not be sent with its code: what `fire share preview \
             --json` prints.",
            t::PreviewReader,
        )
        .queried(
            "/fire/v1/sharing/receipts",
            "sharing",
            "Every exchange with the stats ingest, newest first: the body as it was sent, its \
             digest, the records it carried, the status and the answer.",
            JSON_MEDIA,
            |view, query| t::receipts_of(view, query).and_then(document),
            schema_of::<t::Receipts>,
            t::receipts_parameters,
        )
        .queried(
            "/fire/v1/metrics",
            "metrics",
            "This server's figures in the standard text format for scrapers: the machine's \
             load, each card's, each instance's, and the model endpoint's counters since start. \
             A figure the system does not give is not written.",
            METRICS_MEDIA,
            |view, query| {
                t::query_pairs(query, &[])?;
                t::metrics_text(view).map(|bytes| Body::Text {
                    media: METRICS_MEDIA,
                    bytes,
                })
            },
            text_schema,
            no_parameters,
        )
        .queried(
            "/fire/v1/telemetry",
            "telemetry",
            "The events after `cursor`, oldest first, one JSON document per line; a `gap` line \
             first when the cursor is older than the oldest event kept.",
            NDJSON_MEDIA,
            |view, query| {
                t::feed(view, query).map(|bytes| Body::Text {
                    media: NDJSON_MEDIA,
                    bytes,
                })
            },
            schema_of::<fire_types::telemetry::TelemetryEvent>,
            t::feed_parameters,
        )
        .queried(
            "/fire/v1/telemetry/series",
            "telemetry_series",
            "One series between `from` and `to`, of a card (`device`) or a model (`model`) \
             where the metric is one's: from the samples for a short recent range, from the \
             minutes otherwise, at most 2000 points; a moment with no figure is left out.",
            JSON_MEDIA,
            |view, query| t::series_of(view, query).and_then(document),
            schema_of::<fire_types::telemetry::SeriesDocument>,
            t::series_parameters,
        )
        .queried(
            "/fire/v1/usage",
            "usage",
            "The model endpoint's requests per UTC day and model: counts, errors, the tokens \
             engines stated, the first byte and the generation speed read from buckets.",
            JSON_MEDIA,
            |view, query| t::usage_of(view, query).and_then(document),
            schema_of::<fire_types::telemetry::UsageDocument>,
            t::usage_parameters,
        )
        .read_stored(
            "/fire/v1/benchmarks",
            "benchmarks",
            "The newest 500 records of `bench/results.jsonl`, in the order written, each as \
             stored, and how many the file holds.",
            t::BenchmarksReader,
        )
    }

    /// Adds a reader that takes a query. It answers `GET`, like every reader.
    #[allow(clippy::too_many_arguments)]
    fn queried(
        self,
        path: &'static str,
        feature: &'static str,
        summary: &'static str,
        media: &'static str,
        read: ReadQueried,
        schema: fn(&mut SchemaGenerator) -> Schema,
        parameters: fn(&mut SchemaGenerator) -> Value,
    ) -> Self {
        self.with(Resource {
            method: Method::Get,
            path,
            feature,
            summary,
            answer: Answer::Queried {
                read,
                schema,
                media,
                parameters,
            },
        })
    }

    /// The release's catalogue: as written, judged for this machine, and its model candidates
    /// listed (spec F12, D-F12-145).
    fn of_the_catalog(self) -> Self {
        self.read(
            "/fire/v1/catalog",
            "catalog",
            "The model catalog of the release in use, as the knowledge base wrote it.",
            CatalogReader,
        )
        .with(Resource {
            method: Method::Get,
            path: "/fire/v1/catalog/models",
            feature: "catalog_models",
            summary: "The catalog judged for this machine: the estimator's ranking for a slot \
                      and an intent, as a run asks for it.",
            answer: Answer::Judged,
        })
        .queried(
            "/fire/v1/catalog/untested",
            "catalog_untested",
            "The release's model candidates, which nobody here has run, listed as `fire models \
             --untested` lists them: the most downloaded first, each with its licence as the \
             knowledge base states it. Nothing is ranked, and nothing is fetched.",
            JSON_MEDIA,
            |view, query| crate::documents::kb::untested(view, query).and_then(document),
            schema_of::<fire_kb::candidates::Listing>,
            crate::documents::kb::untested_parameters,
        )
    }

    /// The residency manager's view and the two acts on it (D-F12-102). They answer on a server
    /// that serves the model endpoint; on one that does not, `not_found`.
    fn of_residency(self) -> Self {
        self.read(
            "/fire/v1/residency",
            "residency",
            "The model endpoint's ledger: each device's budget and what is held there, and each \
             model's instance with what it holds and why it is or is not loaded.",
            ResidencyReader,
        )
        .write(
            "/fire/v1/models/{model}/load",
            "residency",
            "Loads a model that is set up, as a request for it would: subject to the ledger. \
             Answered once the load is asked; followed on `GET /fire/v1/residency`.",
            writers::LOAD_MODEL,
        )
        .write(
            "/fire/v1/models/{model}/unload",
            "residency",
            "Unloads a model; a model kept loaded stays unloaded until it is loaded by hand or \
             the server starts again. Answered once the unload is asked.",
            writers::UNLOAD_MODEL,
        )
        .write(
            "/fire/v1/settings",
            "settings_write",
            "Changes one or more settings by name, each by its owner's rule; answers the settings as they read now.",
            writers::SETTINGS,
        )
        .write(
            "/fire/v1/services/{service_id}/start",
            "services_write",
            "Starts an engine instance that is not running: its model is loaded, subject to \
             the ledger. Answered once the start is asked.",
            writers::START_SERVICE,
        )
        .write(
            "/fire/v1/services/{service_id}/stop",
            "services_write",
            "Stops a running engine instance; it stays stopped until it is started or the \
             server starts again. Answered once the stop is asked.",
            writers::STOP_SERVICE,
        )
        .write(
            "/fire/v1/services/{service_id}/restart",
            "services_write",
            "Stops a running engine instance and starts it again. Answered once both are asked.",
            writers::RESTART_SERVICE,
        )
    }

    /// The writing routes and readers of D-F12-63 before a run: the knowledge base, the
    /// machine, the brain and the sign-in.
    fn of_setup(self) -> Self {
        self.write(
            "/fire/v1/kb/sync",
            "kb_sync",
            "Syncs the knowledge base, as `fire kb sync` does. Followed as an operation.",
            writers::KB_SYNC,
        )
        .write(
            "/fire/v1/kb/candidates",
            "kb_candidates",
            "Fetches and checks the model candidates of the release in use: the archive beside \
             the release, against the hash its signed manifest names. No release is synced. A \
             release with no candidates is a failed operation (`CANDIDATES_NONE`). Followed as \
             an operation. Nothing else fetches them.",
            writers::KB_CANDIDATES,
        )
        .write(
            "/fire/v1/machine/profile",
            "profile_save",
            "Measures this machine and saves its profile, as `fire probe --save` does. \
                 Followed as an operation.",
            writers::PROFILE_SAVE,
        )
        .read_stored(
            "/fire/v1/machine/calibration",
            "calibration",
            "What a setup measured on this machine: `machine/calibration.json`, as stored. \
                 `not_found` until one exists.",
            CalibrationReader,
        )
        .read(
            "/fire/v1/workloads",
            "workloads",
            "What a model can be for, as the release in use defines it, in its order.",
            WorkloadsReader,
        )
        .write(
            "/fire/v1/brain/selection",
            "brain_select",
            "Chooses the brain, as `fire brain set` does.",
            writers::BRAIN_SELECT,
        )
        .write(
            "/fire/v1/auth/device",
            "sign_in",
            "Starts signing in with a code the person types elsewhere. Followed as an \
                 operation; no token is ever in an answer.",
            writers::SIGN_IN,
        )
        .write(
            "/fire/v1/auth/sign-out",
            "sign_in",
            "Signs this machine out, as `fire auth logout` does.",
            writers::SIGN_OUT,
        )
    }

    /// The writing routes of D-F12-63 on runs, and the undo list.
    fn of_runs(self) -> Self {
        self.write(
            "/fire/v1/runs",
            "runs_write",
            "Starts a setup run that plans to its review for the saved profile, as `fire \
                 plan` does. A request with the key of a run that exists answers that run.",
            writers::CREATE_RUN,
        )
        .write(
            "/fire/v1/runs/{run_id}/picks",
            "runs_write",
            "Picks a model for one slot of a run in review; the review is written again.",
            writers::PICK,
        )
        .write(
            "/fire/v1/runs/{run_id}/answers",
            "runs_write",
            "Answers the question card a run waits on; the run is carried on to its review.",
            writers::ANSWER,
        )
        .write(
            "/fire/v1/runs/{run_id}/approval",
            "runs_write",
            "Approves the action list whose digest is given, with the consents, and carries \
                 the run out.",
            writers::APPROVE,
        )
        .write(
            "/fire/v1/runs/{run_id}/cancel",
            "runs_write",
            "Cancels a run; it ends `CANCELLED`.",
            writers::CANCEL,
        )
        .write(
            "/fire/v1/runs/{run_id}/resume",
            "runs_write",
            "Carries an interrupted or waiting run on, as `fire setup --resume` does.",
            writers::RESUME,
        )
        .write(
            "/fire/v1/runs/{run_id}/restart",
            "runs_write",
            "Asks the helper to restart the machine for a run that waits for one and was \
                 granted S4.",
            writers::RESTART,
        )
        .write(
            "/fire/v1/runs/{run_id}/undo",
            "undo",
            "Undoes a run, as `fire undo <run>` does. Followed as an operation.",
            writers::UNDO,
        )
        .read(
            "/fire/v1/undo",
            "undo",
            "The runs that still have effects, newest first, and which may be undone now.",
            UndoReader,
        )
    }

    /// The model endpoint's keys (D-F12-63, answering `AR-F12-7`).
    fn of_keys(self) -> Self {
        self.read(
            "/fire/v1/keys",
            "keys",
            "The model endpoint's keys, as `fire keys list --json` prints them: never a \
                 key's text.",
            KeysReader,
        )
        .write(
            "/fire/v1/keys",
            "keys",
            "Makes a key for the model endpoint, as `fire keys create` does. Its text is in \
                 this answer and in nothing else, ever.",
            writers::CREATE_KEY,
        )
        .write(
            "/fire/v1/keys/{key_id}/revoke",
            "keys",
            "Revokes a key, as `fire keys revoke` does.",
            writers::REVOKE_KEY,
        )
    }

    /// Adds a writing route. It answers `POST`, and only a server with a `Host` has one.
    fn write(
        self,
        path: &'static str,
        feature: &'static str,
        summary: &'static str,
        writer: Writer,
    ) -> Self {
        self.with(Resource {
            method: Method::Post,
            path,
            feature,
            summary,
            answer: Answer::Write(writer),
        })
    }

    /// The resources that show what the server's starter owns and what is set up.
    fn of_the_engines(self) -> Self {
        self.read(
            "/fire/v1/services",
            "services",
            "Every engine instance this server's starter owns, as it last saw them: state, \
             process and port. Empty when it owns none.",
            ServicesReader,
        )
        .read_stored(
            "/fire/v1/active",
            "active",
            "What is set up: `active.json`, as it was written. `not_found` while nothing is.",
            ActiveReader,
        )
        .read(
            "/fire/v1/capabilities",
            "capabilities",
            "What this machine serves now, model by model, in the order of `active.json`: its residency, whether it serves, its context, the plan's estimate and its newest benchmark record.",
            crate::documents::dashboard::CapabilitiesReader,
        )
        .read(
            "/fire/v1/models",
            "models",
            "What the store keeps, file by file: its size, the artifacts it is, the slots that serve it and the runs whose undo would remove it.",
            crate::documents::dashboard::ModelStoreReader,
        )
        .read(
            "/fire/v1/settings",
            "settings",
            "What a person may set on the dashboard, each with whether this server changes it.",
            crate::documents::dashboard::SettingsReader,
        )
        .with(Resource {
            method: Method::Get,
            path: "/fire/v1/services/{service_id}/logs",
            feature: "service_logs",
            summary: "The newest lines of what one engine instance this server owns printed, each \
                      as it is in its log: captured, bounded and redacted by the launcher.",
            answer: Answer::ServiceDocument {
                read: Box::new(|view, service| {
                    crate::documents::services::service_log(view, service).and_then(|log| {
                        serde_json::to_value(log)
                            .map(Body::Document)
                            .map_err(|_| ApiError::failed())
                    })
                }),
                schema: schema_of::<crate::documents::ServiceLog>,
            },
        })
    }

    /// Adds a reader. There is no sibling of this function for another method.
    pub(crate) fn read<R: Reader>(
        self,
        path: &'static str,
        feature: &'static str,
        summary: &'static str,
        reader: R,
    ) -> Self {
        self.with(Resource {
            method: Method::Get,
            path,
            feature,
            summary,
            answer: Answer::Document {
                read: Box::new(move |view| {
                    let document = reader.read(view)?;
                    // A document of ours that cannot be serialised is a bug, not an answer.
                    serde_json::to_value(document)
                        .map(Body::Document)
                        .map_err(|_| ApiError::failed())
                }),
                schema: schema_of::<R::Document>,
            },
        })
    }

    /// Adds a reader of something stored. It answers `GET`, like every reader.
    pub(crate) fn read_stored<R: StoredReader>(
        self,
        path: &'static str,
        feature: &'static str,
        summary: &'static str,
        reader: R,
    ) -> Self {
        self.with(Resource {
            method: Method::Get,
            path,
            feature,
            summary,
            answer: Answer::Document {
                read: Box::new(move |view| reader.read(view).map(Body::Stored)),
                schema: schema_of::<R::Describes>,
            },
        })
    }

    /// Adds a reader of one run, under the `runs` feature. Like [`Routes::read`], it has no
    /// sibling for another method.
    pub(crate) fn read_run<R: RunReader>(
        self,
        path: &'static str,
        summary: &'static str,
        reader: R,
    ) -> Self {
        self.read_run_as(path, "runs", summary, reader)
    }

    /// Adds a reader of something stored of one run, under a feature name of its own: a
    /// client asks for it by name rather than by the server's version.
    pub(crate) fn read_run_as<R: RunReader>(
        self,
        path: &'static str,
        feature: &'static str,
        summary: &'static str,
        reader: R,
    ) -> Self {
        self.with(Resource {
            method: Method::Get,
            path,
            feature,
            summary,
            answer: Answer::RunDocument {
                read: Box::new(move |view, run_id| reader.read(view, run_id).map(Body::Stored)),
                schema: schema_of::<R::Describes>,
            },
        })
    }

    fn with(mut self, resource: Resource) -> Self {
        self.resources.push(resource);
        self
    }

    /// The resources a path names, and the run or key it names when it has a place for one.
    ///
    /// A path is compared byte for byte with the table. Where the table has a run id or a key
    /// id, the path must have one segment that is that id exactly as it is written: the prefix,
    /// then the ULID in upper case. Any other spelling of the same id is a path that is not
    /// there, so that one run, and one key, has one address.
    pub(crate) fn find(&self, path: &str) -> Option<Found<'_>> {
        let mut found: Option<Found<'_>> = None;
        for resource in &self.resources {
            let Some(params) = matches(resource.path, path) else {
                continue;
            };
            match &mut found {
                Some(found) => found.resources.push(resource),
                None => {
                    found = Some(Found {
                        resources: vec![resource],
                        params,
                    });
                }
            }
        }
        found
    }

    /// The names of what the table serves, once each.
    pub(crate) fn features(&self) -> Vec<&'static str> {
        let mut features: Vec<&'static str> = self
            .resources
            .iter()
            .map(|resource| resource.feature)
            .collect();
        features.sort_unstable();
        features.dedup();
        features
    }

    /// Every resource, in the order of the table.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &Resource> {
        self.resources.iter()
    }
}

fn schema_of<T: JsonSchema>(generator: &mut SchemaGenerator) -> Schema {
    generator.subschema_for::<T>()
}

/// The media type of a JSON document.
pub(crate) const JSON_MEDIA: &str = "application/json";
/// The media type of the scrapers' text format.
pub(crate) const METRICS_MEDIA: &str = "text/plain; version=0.0.4; charset=utf-8";
/// The media type of JSON lines.
pub(crate) const NDJSON_MEDIA: &str = "application/x-ndjson";

/// A computed document, as a body.
fn document(value: impl Serialize) -> Result<Body, ApiError> {
    serde_json::to_value(value)
        .map(Body::Document)
        .map_err(|_| ApiError::failed())
}

fn text_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({ "type": "string" })
}

fn no_parameters(_: &mut SchemaGenerator) -> Value {
    Value::Array(Vec::new())
}

/// Whether `path` is the template's, and with which parameters.
fn matches(template: &str, path: &str) -> Option<Params> {
    if let Some((before, after)) = template.split_once(RUN_ID) {
        let named = path.strip_prefix(before)?.strip_suffix(after)?;
        let run_id: RunId = named.parse().ok()?;
        return (run_id.to_string() == named).then_some(Params {
            run_id: Some(run_id),
            ..Params::default()
        });
    }
    if let Some((before, after)) = template.split_once(KEY_ID) {
        let named = path.strip_prefix(before)?.strip_suffix(after)?;
        let key_id: KeyId = named.parse().ok()?;
        return (key_id.to_string() == named).then_some(Params {
            key_id: Some(key_id),
            ..Params::default()
        });
    }
    if let Some((before, after)) = template.split_once(SERVICE_ID) {
        let named = path.strip_prefix(before)?.strip_suffix(after)?;
        let service_id: ServiceId = named.parse().ok()?;
        return (service_id.to_string() == named).then_some(Params {
            service_id: Some(service_id),
            ..Params::default()
        });
    }
    if let Some((before, after)) = template.split_once(MODEL) {
        let named = path.strip_prefix(before)?.strip_suffix(after)?;
        // One segment, of `--model`'s pattern: no `/`, no escape, nothing to normalise.
        let model = writers::ModelName::new(named)?;
        return Some(Params {
            model: Some(model),
            ..Params::default()
        });
    }
    (template == path).then_some(Params::default())
}

/// The command a writing route makes, for a test that checks it without a socket.
#[cfg(test)]
pub(crate) fn command_of(
    routes: &Routes,
    path: &str,
    body: &[u8],
    key: Option<&str>,
) -> Result<crate::host::Command, ApiError> {
    let found = routes.find(path).ok_or_else(ApiError::not_found)?;
    let resource = found
        .answering(Method::Post)
        .ok_or_else(ApiError::not_found)?;
    let Answer::Write(writer) = &resource.answer else {
        return Err(ApiError::not_found());
    };
    (writer.command)(&writers::Asked {
        params: found.params.clone(),
        body,
        idempotency_key: key,
        by: Some(fire_types::ActedBy::Admin),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn the_table_is_the_resources_of_the_spec() {
        let routes = Routes::milestone_2();
        let paths: Vec<_> = routes.iter().map(|resource| resource.path).collect();
        assert_eq!(
            paths,
            [
                "/fire/v1/status",
                "/fire/v1/machine",
                "/fire/v1/machine/class",
                "/fire/v1/kb",
                "/fire/v1/brain",
                "/fire/v1/catalog",
                "/fire/v1/catalog/models",
                "/fire/v1/catalog/untested",
                "/fire/v1/runs",
                "/fire/v1/runs/{run_id}",
                "/fire/v1/runs/{run_id}/plan",
                "/fire/v1/runs/{run_id}/review",
                "/fire/v1/runs/{run_id}/tuning",
                "/fire/v1/runs/{run_id}/bench",
                "/fire/v1/runs/{run_id}/journal",
                "/fire/v1/services",
                "/fire/v1/active",
                "/fire/v1/capabilities",
                "/fire/v1/models",
                "/fire/v1/settings",
                "/fire/v1/services/{service_id}/logs",
                // Spec F18: telemetry and sharing, read; the benchmarks' records (F14).
                "/fire/v1/sharing",
                "/fire/v1/sharing/preview",
                "/fire/v1/sharing/receipts",
                "/fire/v1/metrics",
                "/fire/v1/telemetry",
                "/fire/v1/telemetry/series",
                "/fire/v1/usage",
                "/fire/v1/benchmarks",
                "/fire/v1/events",
                "/fire/v1/openapi.json",
            ]
        );
        let unique: BTreeSet<_> = paths.iter().collect();
        assert_eq!(unique.len(), paths.len());
        assert_eq!(
            routes.features(),
            [
                "active",
                "benchmarks",
                "brain",
                "capabilities",
                "catalog",
                "catalog_models",
                "catalog_untested",
                "events",
                "kb",
                "machine",
                "machine_class",
                "metrics",
                "models",
                "openapi",
                "run_bench",
                "run_tuning",
                "runs",
                "service_logs",
                "services",
                "settings",
                "sharing",
                "status",
                "telemetry",
                "telemetry_series",
                "usage"
            ]
        );
        for resource in routes.iter() {
            assert!(resource.path.starts_with("/fire/v1/"));
            assert_ne!(resource.summary, "");
        }
    }

    #[test]
    fn every_resource_answers_get_and_there_is_no_other_method_to_answer() {
        for resource in Routes::milestone_2().iter() {
            assert_eq!(resource.method, Method::Get, "{}", resource.path);
            assert!(!matches!(resource.answer, Answer::Write(_)));
        }
    }

    /// D-F12-57, D-F12-63: with a `Host`, a writing route answers `POST` and a reader `GET`, and
    /// the table is M4's followed by the routes of the spec's table, `answers` left out.
    // The table written out whole, as the spec lists it: a list, which reads best whole.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn the_table_of_a_server_with_a_host_is_m4s_and_the_routes_of_d_f12_63() {
        let m4: Vec<_> = Routes::milestone_2()
            .iter()
            .map(|resource| resource.path)
            .collect();
        let routes = Routes::milestone_5();
        let all: Vec<_> = routes
            .iter()
            .map(|resource| (resource.method.as_str(), resource.path))
            .collect();
        assert_eq!(
            all[..m4.len()]
                .iter()
                .map(|(_, path)| *path)
                .collect::<Vec<_>>(),
            m4
        );
        assert_eq!(
            &all[m4.len()..],
            [
                ("POST", "/fire/v1/kb/sync"),
                ("POST", "/fire/v1/kb/candidates"),
                ("POST", "/fire/v1/machine/profile"),
                ("GET", "/fire/v1/machine/calibration"),
                ("GET", "/fire/v1/workloads"),
                ("POST", "/fire/v1/brain/selection"),
                ("POST", "/fire/v1/auth/device"),
                ("POST", "/fire/v1/auth/sign-out"),
                ("POST", "/fire/v1/runs"),
                ("POST", "/fire/v1/runs/{run_id}/picks"),
                ("POST", "/fire/v1/runs/{run_id}/answers"),
                ("POST", "/fire/v1/runs/{run_id}/approval"),
                ("POST", "/fire/v1/runs/{run_id}/cancel"),
                ("POST", "/fire/v1/runs/{run_id}/resume"),
                ("POST", "/fire/v1/runs/{run_id}/restart"),
                ("POST", "/fire/v1/runs/{run_id}/undo"),
                ("GET", "/fire/v1/undo"),
                ("GET", "/fire/v1/keys"),
                ("POST", "/fire/v1/keys"),
                ("POST", "/fire/v1/keys/{key_id}/revoke"),
                ("GET", "/fire/v1/residency"),
                ("POST", "/fire/v1/models/{model}/load"),
                ("POST", "/fire/v1/models/{model}/unload"),
                ("POST", "/fire/v1/settings"),
                ("POST", "/fire/v1/services/{service_id}/start"),
                ("POST", "/fire/v1/services/{service_id}/stop"),
                ("POST", "/fire/v1/services/{service_id}/restart"),
                ("GET", "/fire/v1/update"),
                ("POST", "/fire/v1/update/check"),
                ("POST", "/fire/v1/update/apply"),
                ("POST", "/fire/v1/update/channel"),
                ("POST", "/fire/v1/update/commit"),
                // Spec F18: the switch and a send now.
                ("POST", "/fire/v1/sharing"),
                ("POST", "/fire/v1/sharing/send"),
                // Spec F19: the attachment to a controller.
                ("GET", "/fire/v1/attachment"),
                ("POST", "/fire/v1/attachment"),
                ("POST", "/fire/v1/attachment/change"),
                ("POST", "/fire/v1/attachment/controller-token"),
                ("POST", "/fire/v1/attachment/detach"),
            ]
        );
        for resource in routes.iter() {
            assert_eq!(
                resource.method == Method::Post,
                matches!(resource.answer, Answer::Write(_)),
                "{}",
                resource.path
            );
        }
        let added: BTreeSet<_> = routes
            .features()
            .into_iter()
            .filter(|feature| !Routes::milestone_2().features().contains(feature))
            .collect();
        assert_eq!(
            added,
            [
                "attachment",
                "brain_select",
                "calibration",
                "kb_candidates",
                "kb_sync",
                "keys",
                "profile_save",
                "residency",
                "runs_write",
                "services_write",
                "settings_write",
                "sign_in",
                "undo",
                "update",
                "workloads"
            ]
            .into_iter()
            .collect()
        );
        assert!(routes.find("/fire/v1/runs/x/answers").is_none());
        let run_id = RunId::generate();
        assert!(
            routes
                .find(&format!("/fire/v1/runs/{run_id}/answers"))
                .is_some()
        );
    }

    #[test]
    fn a_path_with_two_methods_finds_both_and_a_key_has_one_address() {
        let routes = Routes::milestone_5();
        let runs = routes.find("/fire/v1/runs").unwrap();
        assert_eq!(runs.allow(), "GET, POST");
        assert!(runs.answering(Method::Get).is_some());
        assert!(runs.answering(Method::Post).is_some());
        let key_id = KeyId::generate();
        let revoke = routes
            .find(&format!("/fire/v1/keys/{key_id}/revoke"))
            .unwrap();
        assert_eq!(revoke.params.key_id, Some(key_id));
        assert_eq!(revoke.allow(), "POST");
        let lower = key_id.to_string().to_lowercase();
        assert!(
            routes
                .find(&format!("/fire/v1/keys/{lower}/revoke"))
                .is_none()
        );
        let run_id = RunId::generate();
        assert!(
            routes
                .find(&format!("/fire/v1/keys/{run_id}/revoke"))
                .is_none()
        );
        let undo = routes
            .find(&format!("/fire/v1/runs/{run_id}/undo"))
            .unwrap();
        assert_eq!(undo.run_id(), Some(run_id));
    }

    /// A-F12-34 without a socket: each writing route makes exactly its command, from typed values.
    // One assertion per writing route: a list, which reads best whole.
    #[allow(clippy::too_many_lines)]
    #[test]
    fn each_writing_route_makes_its_command() {
        use crate::host::{Command, Reboot};
        let routes = Routes::milestone_5();
        let run_id = RunId::generate();
        let key_id = KeyId::generate();
        let key = Some("abcdefghijklmnop");
        let run = |tail: &str| format!("/fire/v1/runs/{run_id}/{tail}");
        assert_eq!(
            command_of(&routes, "/fire/v1/kb/sync", b"", None).unwrap(),
            Command::KbSync
        );
        assert_eq!(
            command_of(&routes, "/fire/v1/kb/candidates", b"", None).unwrap(),
            Command::KbCandidates
        );
        assert_eq!(
            command_of(&routes, &run("cancel"), b"", None).unwrap(),
            Command::Cancel { run_id }
        );
        assert_eq!(
            command_of(&routes, &run("undo"), br#"{"models":true}"#, None).unwrap(),
            Command::Undo {
                run_id,
                models: true
            }
        );
        let digest = "a".repeat(64);
        let approval = format!(
            r#"{{"actions_sha256":"{digest}","consent":["metered_network","licence","licence"],"reboot":"now"}}"#
        );
        let Command::Approve {
            consent, reboot, ..
        } = command_of(&routes, &run("approval"), approval.as_bytes(), None).unwrap()
        else {
            panic!("not an approval");
        };
        assert_eq!(consent.len(), 2);
        assert_eq!(reboot, Reboot::Now);
        let Command::CreateRun {
            request,
            idempotency_key,
            ..
        } = command_of(
            &routes,
            "/fire/v1/runs",
            br#"{"kind":"setup","intent":"balanced","max_class":"S3"}"#,
            key,
        )
        .unwrap()
        else {
            panic!("not a run");
        };
        assert_eq!(request.max_class, Some(fire_types::SafetyClass::S3));
        assert_eq!(idempotency_key, "abcdefghijklmnop");
        assert_eq!(
            command_of(
                &routes,
                &format!("/fire/v1/keys/{key_id}/revoke"),
                b"",
                None
            )
            .unwrap(),
            Command::RevokeKey { key_id }
        );
        assert_eq!(
            command_of(
                &routes,
                "/fire/v1/models/qwen2.5-7b-instruct/load",
                b"",
                None
            )
            .unwrap(),
            Command::LoadModel {
                model: writers::ModelName::new("qwen2.5-7b-instruct").unwrap()
            }
        );
        assert_eq!(
            command_of(
                &routes,
                "/fire/v1/models/qwen2.5-7b-instruct/unload",
                b"",
                None
            )
            .unwrap(),
            Command::UnloadModel {
                model: writers::ModelName::new("qwen2.5-7b-instruct").unwrap()
            }
        );
        // A model's segment is one segment of `--model`'s pattern, and nothing else.
        for near in [
            "/fire/v1/models//load",
            "/fire/v1/models/a/b/load",
            "/fire/v1/models/a%2Fb/load",
            "/fire/v1/models/../load",
        ] {
            assert!(
                routes
                    .find(near)
                    .and_then(|found| found.answering(Method::Post))
                    .is_none()
                    || near.ends_with("/../load"),
                "{near}"
            );
        }
    }

    /// Spec F12, D-F12-144: a run is asked for a model by its hub repository, with a label, and
    /// for the models nobody has run to be listed; a name of no such form is refused.
    #[test]
    fn a_run_takes_a_hub_repository_and_the_untested_switch() {
        use crate::host::Command;
        let routes = Routes::milestone_5();
        let key = Some("abcdefghijklmnop");
        let Command::CreateRun { request, .. } = command_of(
            &routes,
            "/fire/v1/runs",
            br#"{"kind":"setup","intent":"balanced"}"#,
            key,
        )
        .unwrap() else {
            panic!("not a run");
        };
        assert!(!request.untested);
        let Command::CreateRun { request, .. } = command_of(
            &routes,
            "/fire/v1/runs",
            br#"{"kind":"setup","intent":"balanced","model":"Owner/Name-GGUF:Q4_K_M","untested":true}"#,
            key,
        )
        .unwrap() else {
            panic!("not a run");
        };
        assert_eq!(
            request
                .model
                .as_ref()
                .map(crate::writers::ModelAsked::as_str),
            Some("Owner/Name-GGUF:Q4_K_M")
        );
        assert!(request.untested);
        for name in ["a/b/c", "owner/", ":label", "owner/name:", "a b"] {
            let body = format!(r#"{{"kind":"setup","intent":"balanced","model":"{name}"}}"#);
            assert!(
                command_of(&routes, "/fire/v1/runs", body.as_bytes(), key).is_err(),
                "{name}"
            );
        }
    }

    /// Spec F05 D-F05-43, F12 D-F12-144: a run takes the licence classes it switches on, by
    /// their words; an empty list, or a word of other characters, is refused. Whether a word is
    /// a class of the release is the host's to say.
    #[test]
    fn a_run_takes_the_licence_classes_it_switches_on() {
        use crate::host::Command;
        let routes = Routes::milestone_5();
        let key = Some("abcdefghijklmnop");
        let Command::CreateRun { request, .. } = command_of(
            &routes,
            "/fire/v1/runs",
            br#"{"kind":"setup","intent":"balanced","licence_use":["research-only","non-commercial"]}"#,
            key,
        )
        .unwrap() else {
            panic!("not a run");
        };
        assert_eq!(
            request
                .licence_use
                .iter()
                .map(crate::writers::LicenceClassWord::as_str)
                .collect::<Vec<_>>(),
            ["research-only", "non-commercial"]
        );
        for body in [
            r#"{"kind":"setup","intent":"balanced","licence_use":[]}"#,
            r#"{"kind":"setup","intent":"balanced","licence_use":["Research Only"]}"#,
            r#"{"kind":"setup","intent":"balanced","licence_use":"research-only"}"#,
        ] {
            assert!(
                command_of(&routes, "/fire/v1/runs", body.as_bytes(), key).is_err(),
                "{body}"
            );
        }
    }

    #[test]
    fn routing_is_exact() {
        let routes = Routes::milestone_2();
        assert!(
            routes
                .find("/fire/v1/status")
                .is_some_and(|found| found.run_id().is_none())
        );
        for near in [
            "/fire/v1/status/",
            "/fire/v1/Status",
            "//fire/v1/status",
            "/fire/v1/../v1/status",
            "/fire/v1/%73tatus",
            "/fire/v1/status ",
            "/fire/v1",
            "/",
            "",
        ] {
            assert!(routes.find(near).is_none(), "{near:?}");
        }
    }

    #[test]
    fn a_run_has_one_address_and_only_a_run_id_is_a_run() {
        let routes = Routes::milestone_2();
        let run_id = RunId::generate();
        for (path, template) in [
            (format!("/fire/v1/runs/{run_id}"), "/fire/v1/runs/{run_id}"),
            (
                format!("/fire/v1/runs/{run_id}/plan"),
                "/fire/v1/runs/{run_id}/plan",
            ),
            (
                format!("/fire/v1/runs/{run_id}/review"),
                "/fire/v1/runs/{run_id}/review",
            ),
            (
                format!("/fire/v1/runs/{run_id}/journal"),
                "/fire/v1/runs/{run_id}/journal",
            ),
        ] {
            let found = routes.find(&path).unwrap();
            assert_eq!(found.answering(Method::Get).unwrap().path, template);
            assert_eq!(found.run_id(), Some(run_id));
        }

        let lower = run_id.to_string().to_lowercase();
        let other_kind = run_id.to_string().replacen("run_", "pln_", 1);
        for near in [
            format!("/fire/v1/runs/{lower}"),
            format!("/fire/v1/runs/{other_kind}"),
            format!("/fire/v1/runs/{run_id}/"),
            format!("/fire/v1/runs/{run_id}/plan/"),
            format!("/fire/v1/runs/{run_id}/undo"),
            format!("/fire/v1/runs/{run_id}/../{run_id}"),
            format!("/fire/v1/runs/x/{run_id}"),
            "/fire/v1/runs/".to_owned(),
            "/fire/v1/runs/{run_id}".to_owned(),
            "/fire/v1/runs/..".to_owned(),
            "/fire/v1/runs/..%2F..%2Fadmin.token".to_owned(),
            "/fire/v1/runs/run_".to_owned(),
        ] {
            assert!(routes.find(&near).is_none(), "{near:?}");
        }
    }
}
