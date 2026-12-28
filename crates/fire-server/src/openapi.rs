// SPDX-License-Identifier: Apache-2.0
//! The OpenAPI document, generated from the types that serve the responses (spec F12, D-F12-23).
//!
//! A description of an API that is written by hand is right on the day it is written. This one
//! is built from the same two things the dispatcher uses: the route table gives the paths and
//! the methods, and the Rust type each route returns gives its schema, through the generator
//! that produces the files under `schemas/` (D-F01-9). So a route cannot be served without being
//! described, and a field cannot be described without being served.
//!
//! The document is served at `GET /fire/v1/openapi.json` and checked in as
//! `openapi/fire-v1.json` in this crate; a test fails when the two differ.

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, SchemaGenerator};
use serde_json::{Map, Value, json};

use crate::auth::{LAUNCH_TOKENS_PATH, LaunchToken, SESSIONS_PATH, Session};
use crate::documents::API_VERSION;
use crate::documents::{Services, Status};
use crate::error::{ErrorClass, ErrorDocument, Reason};
use crate::events::{HELLO, Hello, OPERATION, SAMPLE, SERVICES, SETUP, STATUS};
use crate::host::{Ending, Operation, SetupState, SignedOut};
use crate::limits::Limits;
use crate::route::{Answer, KEY_ID, MODEL, RUN_ID, Routes, SERVICE_ID};
use crate::server::{ASSET_PATH, HEALTH_PATH, PAGE_PATH, READY_PATH, SHUTDOWN_PATH};
use crate::writers::{Answers, Writer};
use fire_brain::BrainSelection;
use fire_types::kb::Slot;
use fire_types::{Intent, KeyShown, NewKey, Ranking, RunEvent, RunRecord};

/// The OpenAPI document of the server as `fire serve` builds it: with a `Host`, so with the
/// writing routes of D-F12-63 (D-F12-71). This is the document that is checked in.
pub fn document() -> Value {
    describe(&Routes::milestone_5(), &Limits::default())
}

/// The OpenAPI document of a server built without a `Host`: M4's, unchanged (D-F12-73).
pub fn read_only() -> Value {
    describe(&Routes::milestone_2(), &Limits::default())
}

/// The canonical JSON of `value`: every object's keys sorted, no space between tokens. A
/// request's digest is taken over it (D-F12-61).
pub(crate) fn canonical(value: &Value) -> String {
    serde_json::to_string(&sorted(value)).unwrap_or_default()
}

/// The bytes of the checked-in file: pretty JSON with sorted keys and one trailing newline.
pub fn render(document: &Value) -> String {
    let mut text = serde_json::to_string_pretty(&sorted(document)).unwrap_or_default();
    text.push('\n');
    text
}

/// Describes `routes`.
pub(crate) fn describe(routes: &Routes, limits: &Limits) -> Value {
    // Schemas of what is *sent*: a field that is left out when empty is optional here.
    let mut generator = SchemaSettings::draft2020_12()
        .with(|settings| {
            settings.definitions_path = "/components/schemas".into();
            settings.meta_schema = None;
        })
        .for_serialize()
        .into_generator();

    let writes = routes
        .iter()
        .any(|resource| matches!(resource.answer, Answer::Write(_)));
    let refusal = schema::<ErrorDocument>(&mut generator);
    let mut paths = paths(routes, &mut generator);
    // The model endpoint is mounted on the server `fire serve` builds, the one with a `Host`
    // (spec F11 §11.1; `AR-F12-M6-5`).
    let endpoint_refusal = writes.then(|| {
        data_plane(&mut paths, &mut generator);
        schema::<fire_types::endpoint::EndpointErrorDocument>(&mut generator)
    });
    let mut schemas = generator.take_definitions(true);
    for (name, schema) in &mut schemas {
        point_at_itself(name, schema);
    }
    let schemas = Value::Object(schemas);

    let mut document = json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Ever Fire local API",
            "version": API_VERSION,
            "description": if writes {
                "The control plane of Ever Fire, on the loopback address of the machine Fire \
                 runs on. Every request carries a token; a request addressed to another host \
                 name, made by a page of another origin, or carrying a credential in its \
                 address is refused before the token is looked at. A writing route takes a \
                 JSON body of at most `max_command_bytes` and hands one command to the Fire \
                 that serves it; a long one is accepted with `202` and followed on the event \
                 stream."
            } else {
                "The control plane of Ever Fire, on the loopback address of the machine Fire \
                 runs on. Read-only in this milestone. Every request carries a token; a \
                 request addressed to another host name, made by a page of another origin, or \
                 carrying a credential in its address is refused before the token is looked at."
            },
        },
        "servers": [{ "url": "http://127.0.0.1:3473" }],
        "security": [{ "token": [] }],
        "paths": paths,
        "components": {
            "securitySchemes": {
                "token": {
                    "type": "http",
                    "scheme": "bearer",
                    "description": "The admin token from the state root, or a session token. \
                                    In the `Authorization` header only: never in the address.",
                },
            },
            "responses": {
                "Refusal": {
                    "description": "Why the request was not served.",
                    "content": { "application/json": { "schema": refusal } },
                },
            },
            "schemas": schemas,
        },
        "x-fire-errors": errors(writes),
        "x-fire-tokenless": tokenless(writes),
        "x-fire-limits": limits_of(limits, writes),
        // Paths no route may take: kept for pairing machines later (spec F20, PAIR-4,
        // AR-F12-F20-1). Not served: a request to one is answered as any unknown path is.
        "x-fire-reserved": ["/fire/v1/peers"],
    });
    if let Some(refusal) = endpoint_refusal {
        document["components"]["securitySchemes"]["key"] = json!({
            "type": "http",
            "scheme": "bearer",
            "description": "A key of the model endpoint, `fire_key_…`, made by `fire keys create`. It                             opens `/v1` and nothing else; no token of this plane opens `/v1`.",
        });
        document["components"]["responses"]["EndpointRefusal"] = json!({
            "description": "Fire's own answer when no engine can serve the request: its class, its                             reason, and `type` and `param` as clients of this shape read them                             (`Fire-Source: router`).",
            "content": { "application/json": { "schema": refusal } },
        });
    }
    document
}

/// The answer of a resource that takes a query (spec F18): its document, of its media type.
fn queried(media: &str, schema: &schemars::Schema) -> Value {
    let mut content = Map::new();
    content.insert(media.to_owned(), json!({ "schema": schema }));
    json!({
        "description": "The document, read with the query's parameters; a parameter that is not \
                        declared, named twice, or not a value of its schema is `QUERY_INVALID`.",
        "content": content,
    })
}

/// Every path: the resources of the table, then the two routes that hand out tokens.
fn paths(routes: &Routes, generator: &mut SchemaGenerator) -> Map<String, Value> {
    let writes = routes
        .iter()
        .any(|resource| matches!(resource.answer, Answer::Write(_)));
    let mut paths = Map::new();
    for resource in routes.iter() {
        if let Answer::Write(writer) = &resource.answer {
            let operation = writing(resource.path, resource.summary, writer, generator);
            add(&mut paths, resource.path, "post", operation);
            continue;
        }
        let success = match &resource.answer {
            Answer::Document { schema, .. }
            | Answer::RunDocument { schema, .. }
            | Answer::ServiceDocument { schema, .. } => json!({
                "description": "The document.",
                "content": { "application/json": { "schema": schema(generator) } },
            }),
            Answer::Judged => json!({
                "description": "The estimator's ranking for the slot and the intent on this \
                                machine, asked for as a run asks. An intent that ranks nothing \
                                is this document with nothing ranked and every candidate kept \
                                out with its reasons. With `model`, only that model: its \
                                best-ranked file, and its files that were kept out.",
                "content": { "application/json": { "schema": schema::<Ranking>(generator) } },
            }),
            Answer::Queried { schema, media, .. } => queried(media, &schema(generator)),
            Answer::Description => json!({
                "description": "This document.",
                "content": { "application/json": { "schema": { "type": "object" } } },
            }),
            Answer::Stream => json!({
                "description": format!(
                    "A server-sent event stream. Each frame is `id: <n>`, `event: <type>` and \
                     `data: <one JSON document on one line>`, then a blank line; `{HELLO}` is \
                     the first frame and carries no `id`. A line that starts with `:` is a \
                     comment: `: keep-alive` after a silence, `: lifetime reached` before the \
                     server ends the stream. Read it with `fetch`, not `EventSource`, which \
                     cannot send the `Authorization` header."
                ),
                "content": { "text/event-stream": { "schema": { "type": "string" } } },
                "x-fire-events": events_of(generator, writes),
            }),
            // Described above, and never reached here.
            Answer::Write(_) => continue,
        };
        let method = resource.method.as_str().to_ascii_lowercase();
        let id = operation_id(resource.path);
        let mut operation = operation(&id, resource.summary, "200", &success);
        if let Some(parameter) = path_parameter(resource.path) {
            operation["parameters"] = json!([parameter]);
        }
        if matches!(resource.answer, Answer::Judged) {
            operation["parameters"] = query_of_the_judged_catalog(generator);
        }
        if let Answer::Queried { parameters, .. } = &resource.answer
            && let listed = parameters(generator)
            && listed.as_array().is_some_and(|listed| !listed.is_empty())
        {
            operation["parameters"] = listed;
        }
        add(&mut paths, resource.path, &method, operation);
    }

    let launch = json!({
        "description": "A launch token: it opens one session, once, within its lifetime.",
        "content": { "application/json": { "schema": schema::<LaunchToken>(generator) } },
    });
    let mint = operation(
        "launch_tokens",
        "Mints a launch token. Accepts the admin token only. Takes no body.",
        "201",
        &launch,
    );
    paths.insert(LAUNCH_TOKENS_PATH.to_owned(), json!({ "post": mint }));

    let session = json!({
        "description": "A session token, for `Authorization: Bearer` from now on.",
        "content": { "application/json": { "schema": schema::<Session>(generator) } },
    });
    let open = operation(
        "sessions",
        "Opens a session. Accepts a launch token only, and spends it. Takes no body.",
        "201",
        &session,
    );
    paths.insert(SESSIONS_PATH.to_owned(), json!({ "post": open }));

    // The server `fire serve` builds can be asked to end (`AR-F12-F16-1`): the one with a `Host`.
    if writes {
        let ending = json!({
            "description": "Which server ends. It begins to end once this answer is sent, in the \
                            order an interrupt ends it: the run in hand is cancelled and waited \
                            for, the streams end, every engine is stopped.",
            "content": { "application/json": { "schema": schema::<Ending>(generator) } },
        });
        let end = operation(
            "shutdown",
            "Asks the server to end in order. Accepts the admin token only, never a session. \
             Takes no body. Served where `api_features` names `shutdown`.",
            "202",
            &ending,
        );
        paths.insert(SHUTDOWN_PATH.to_owned(), json!({ "post": end }));
    }

    paths
}

/// What a route of the model endpoint answers when it serves: Fire's own document, or the
/// engine's answer, undescribed.
fn endpoint_answer(
    route: fire_types::endpoint::Route,
    path: &str,
    job: &Value,
    card: &Value,
) -> (&'static str, Value) {
    use fire_types::endpoint::Route;
    let engines = |what: &str| {
        json!({
            "description": format!(
                "{what}: the engine's answer, its status, its media type and its bytes as \
                 it sent them (`Fire-Source: engine`)."
            ),
        })
    };
    match (route, path) {
        (Route::Models, _) => (
            "200",
            json!({
                "description": "Every configured model with its state, its routes and its \
                                residency (`Fire-Source: router`).",
                "content": { "application/json": { "schema": {
                    "type": "object",
                    "required": ["object", "data"],
                    "properties": {
                        "object": { "const": "list" },
                        "data": { "type": "array", "items": card },
                    },
                } } },
            }),
        ),
        (Route::Videos, path) if path.ends_with("/content") => (
            "200",
            json!({
                "description": "The job's output once it is `done`, with the media type \
                                the engine gave it (`Fire-Source: engine`).",
                "content": { "application/octet-stream": {} },
            }),
        ),
        (Route::Videos, _) => (
            "200",
            json!({
                "description": "The job's document, Fire's own (`Fire-Source: router`).",
                "content": { "application/json": { "schema": job } },
            }),
        ),
        (Route::Realtime, _) => (
            "101",
            json!({
                "description": "The WebSocket session, the engine's opened first; frames \
                                then cross as the two sides send them.",
            }),
        ),
        _ => ("200", engines("The answer")),
    }
}

/// The model endpoint's paths (spec F11 §11.1; F12, `AR-F12-M6-5`): every route of the table,
/// with Fire's own documents described — the list of models, a job's document, the refusal —
/// and the engines' bodies not: what a request carries and what an engine answers are the
/// engine's shapes, which Fire forwards and does not define.
fn data_plane(paths: &mut Map<String, Value>, generator: &mut SchemaGenerator) {
    use fire_types::endpoint::{BodyKind, JobDocument, ModelCard, Route};
    let job = schema::<JobDocument>(generator);
    let card = schema::<ModelCard>(generator);
    for route in Route::ALL {
        for row in route.paths() {
            let (status, success) = endpoint_answer(route, row.path, &job, &card);
            let method = row.method.as_str().to_ascii_lowercase();
            let id = format!(
                "v1_{}{}",
                route.as_str(),
                match (row.method.as_str(), row.path.ends_with("/content")) {
                    ("GET", true) => "_content",
                    ("GET", false) if row.path.contains("{job_id}") => "_read",
                    ("DELETE", _) => "_delete",
                    _ => "",
                }
            );
            let mut operation = json!({
                "operationId": id,
                "summary": format!("The `{}` route.", route.as_str()),
                "security": [{ "key": [] }],
                "responses": {
                    status: success,
                    "default": { "$ref": "#/components/responses/EndpointRefusal" },
                },
            });
            match row.body {
                BodyKind::Json => {
                    operation["requestBody"] = json!({
                        "required": true,
                        "description": "A JSON object in the shape the engine reads; Fire reads its \
                                        `model`, `stream` and, on the image and audio routes, \
                                        `response_format`.",
                        "content": { "application/json": {} },
                    });
                }
                BodyKind::Multipart => {
                    operation["requestBody"] = json!({
                        "required": true,
                        "description": "A form; Fire reads its fields `model`, `stream` and \
                                        `response_format`, and converts a file where the engine's \
                                        adapter asks for it.",
                        "content": { "multipart/form-data": {} },
                    });
                }
                BodyKind::None => {}
                BodyKind::Upgrade => {
                    operation["parameters"] = json!([{
                        "name": "model",
                        "in": "query",
                        "required": true,
                        "schema": { "type": "string" },
                        "description": "The model, the one parameter the route takes.",
                    }]);
                }
            }
            if row.path.contains("{job_id}") {
                operation["parameters"] = json!([{
                    "name": "job_id",
                    "in": "path",
                    "required": true,
                    "schema": { "type": "string" },
                }]);
            }
            add(paths, row.path, &method, operation);
        }
    }
}

/// Adds one operation to a path, beside any other method the path has.
fn add(paths: &mut Map<String, Value>, path: &str, method: &str, operation: Value) {
    let item = paths
        .entry(path.to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(item) = item {
        item.insert(method.to_owned(), operation);
    }
}

/// The parameter of a path that names a run or a key, when it has one.
fn path_parameter(path: &str) -> Option<Value> {
    if path.contains(RUN_ID) {
        return Some(json!({
            "name": "run_id",
            "in": "path",
            "required": true,
            "description": "The run's id, exactly as it is written: `run_` and 26 characters \
                            of Crockford base 32 in upper case.",
            "schema": { "type": "string", "pattern": "^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$" },
        }));
    }
    if path.contains(KEY_ID) {
        return Some(json!({
            "name": "key_id",
            "in": "path",
            "required": true,
            "description": "The key's id, exactly as it is written: `key_` and 26 characters \
                            of Crockford base 32 in upper case.",
            "schema": { "type": "string", "pattern": "^key_[0-7][0-9A-HJKMNP-TV-Z]{25}$" },
        }));
    }
    if path.contains(SERVICE_ID) {
        return Some(json!({
            "name": "service_id",
            "in": "path",
            "required": true,
            "description": "The engine instance's id, exactly as it is written: `svc_` and 26 \
                            characters of Crockford base 32 in upper case.",
            "schema": { "type": "string", "pattern": "^svc_[0-7][0-9A-HJKMNP-TV-Z]{25}$" },
        }));
    }
    if path.contains(MODEL) {
        return Some(json!({
            "name": "model",
            "in": "path",
            "required": true,
            "description": "The model's id, as the knowledge base writes it and a client sends it \
                            as `model`.",
            "schema": { "type": "string", "pattern": "^[A-Za-z0-9._-]{1,128}$" },
        }));
    }
    None
}

/// A writing route (D-F12-71): its body, its `Idempotency-Key` where it takes one, and each of
/// its answers. Every refusal is the one error document.
fn writing(path: &str, summary: &str, writer: &Writer, generator: &mut SchemaGenerator) -> Value {
    let mut responses = Map::new();
    for (status, answer) in answers_of(writer.answers, generator) {
        responses.insert(status, answer);
    }
    responses.insert(
        "default".to_owned(),
        json!({ "$ref": "#/components/responses/Refusal" }),
    );
    let mut operation = json!({
        "operationId": format!("post_{}", operation_id(path)),
        "summary": summary,
        "responses": responses,
    });
    let mut parameters = Vec::new();
    if let Some(parameter) = path_parameter(path) {
        parameters.push(parameter);
    }
    if writer.keyed {
        parameters.push(json!({
            "name": "Idempotency-Key",
            "in": "header",
            "required": true,
            "description": "The caller's key for this request: a request sent again with the \
                            same key and the same body answers what the first made, and with \
                            another body is refused `IDEMPOTENCY_KEY_REUSED`.",
            "schema": { "type": "string", "pattern": "^[A-Za-z0-9_-]{16,64}$" },
        }));
    }
    if !parameters.is_empty() {
        operation["parameters"] = Value::Array(parameters);
    }
    if let Some(body) = &writer.body {
        operation["requestBody"] = json!({
            "required": true,
            "description": body.sentence,
            "content": { "application/json": { "schema": (body.schema)(generator).to_value() } },
        });
    } else {
        operation["x-fire-body"] = json!("none: `Content-Length: 0`");
    }
    operation
}

/// The answers of a writing route that succeed, by status.
fn answers_of(answers: Answers, generator: &mut SchemaGenerator) -> Vec<(String, Value)> {
    let answered = |status: &str, description: &str, schema: Value| {
        (
            status.to_owned(),
            json!({
                "description": description,
                "content": { "application/json": { "schema": schema } },
            }),
        )
    };
    match answers {
        Answers::Run => {
            let record = schema::<RunRecord>(generator);
            vec![
                answered(
                    "202",
                    "Accepted: the run's record as it is stored now; the work goes on and is \
                     followed on the event stream.",
                    record.clone(),
                ),
                answered(
                    "200",
                    "The run's record as it is stored now: it was already as the request asks, \
                     and nothing was started.",
                    record,
                ),
            ]
        }
        Answers::Operation => {
            let operation = schema::<Operation>(generator);
            vec![
                answered(
                    "202",
                    "Accepted: the operation, running; it is followed on the event stream.",
                    operation.clone(),
                ),
                answered("200", "The operation, which had ended already.", operation),
            ]
        }
        Answers::Update => vec![answered(
            "200",
            "The update document as it is now (spec F17, D-F17-46).",
            schema::<fire_types::UpdateStatus>(generator),
        )],
        Answers::Residency => vec![answered(
            "202",
            "Accepted: the residency manager's view once the load or the unload was asked; it \
             is followed on `GET /fire/v1/residency`.",
            schema::<fire_types::endpoint::ResidencyView>(generator),
        )],
        Answers::Brain => vec![answered(
            "200",
            "The brain as it is stored now.",
            schema::<BrainSelection>(generator),
        )],
        Answers::SignedOut => vec![answered(
            "200",
            "This machine is signed out.",
            schema::<SignedOut>(generator),
        )],
        Answers::Key => vec![answered(
            "201",
            "The key, with its text: the only time the text is ever shown.",
            schema::<NewKey>(generator),
        )],
        Answers::KeyRow => vec![answered(
            "200",
            "The key as the list shows it.",
            schema::<KeyShown>(generator),
        )],
        Answers::Settings => vec![answered(
            "200",
            "The settings as they read now.",
            schema::<crate::documents::Settings>(generator),
        )],
        Answers::Sharing => vec![answered(
            "200",
            "The sharing switch as it is now: what `GET /fire/v1/sharing` answers.",
            schema::<fire_types::telemetry::SharingStatus>(generator),
        )],
        Answers::Attached => vec![answered(
            "201",
            "Attached: the attachment's view and the controller token, the only time the token \
             is ever shown (spec F19, D-F19-7).",
            schema::<fire_types::Attached>(generator),
        )],
        Answers::Attachment => vec![answered(
            "200",
            "The attachment's view as it is now: what `GET /fire/v1/attachment` answers.",
            schema::<fire_types::AttachmentView>(generator),
        )],
        Answers::ControllerToken => vec![answered(
            "201",
            "The new controller token, the only time it is ever shown; the old one has ended.",
            schema::<fire_types::ControllerToken>(generator),
        )],
    }
}

/// The two paths that need no token (Q-F12-2). Each answers `GET` with a status and no body,
/// so they are not operations a typed client is generated for: they are listed beside the
/// paths, under a name of this document's own, with what each status means.
fn tokenless(writes: bool) -> Value {
    let mut apart = json!([
        {
            "path": HEALTH_PATH,
            "summary": "Whether a server is there. Needs no token and says nothing else.",
            "responses": { "200": "A server is there." },
        },
        {
            "path": READY_PATH,
            "summary": "Whether every model that is set up and kept loaded is served. Needs                         no token.",
            "responses": {
                "200": "Every such model is served, or none is set up.",
                "503": "One is not. `GET /fire/v1/status` says which, and why.",
            },
        },
    ]);
    // The page of a server with a `Host` (D-F12-53, D-F12-77), and the proof any server gives
    // when it is asked for one (D-F12-75).
    if writes && let Value::Array(entries) = &mut apart {
        entries[0]["x-fire-proof"] = json!(
            "Sent `Fire-Challenge: <64 lower-case hexadecimal characters>`, the answer carries \
             `Fire-Proof`: HMAC-SHA256, keyed by the SHA-256 of the admin token, over \
             `ever-fire identity v1\\n127.0.0.1:<port>\\n<challenge>`, for the port the server \
             is bound to. A client checks it before it sends the admin token."
        );
        entries.push(json!({
            "path": PAGE_PATH,
            "summary": "The setup page, compiled into the binary. Needs no token; `GET` only, with \
                        no query and no body.",
            "responses": { "200": "The page's `index.html`." },
        }));
        entries.push(json!({
            "path": ASSET_PATH,
            "summary": "One file of the page, by the exact name the page's manifest gives it. Needs \
                        no token; any other name is the one `401`.",
            "responses": { "200": "The file, with the manifest's media type." },
        }));
    }
    apart
}

/// Every event the stream carries, by the name it has there, with the type its data is.
///
/// `hello` is this server's own, and `operation` and `setup` a `Host`'s. Each of a run is F09's
/// `RunEvent`, named by its `type`: every member of `RunEventKind` (a test holds the list to the
/// type's schema). The stream adds nothing to them.
fn events_of(generator: &mut SchemaGenerator, writes: bool) -> Value {
    let mut events = Map::new();
    events.insert(HELLO.to_owned(), schema::<Hello>(generator));
    // The server's own documents, each time they say something new (spec F14, `AR-F12-F14-3`).
    events.insert(STATUS.to_owned(), schema::<Status>(generator));
    events.insert(SERVICES.to_owned(), schema::<Services>(generator));
    // Each sampling period of a server that keeps telemetry (spec F18, D-F18-23): the newest
    // sample, from which each live series' newest point is read.
    events.insert(
        SAMPLE.to_owned(),
        schema::<fire_types::telemetry::Sample>(generator),
    );
    // The two of a server with a `Host` (D-F12-64).
    if writes {
        events.insert(OPERATION.to_owned(), schema::<Operation>(generator));
        events.insert(SETUP.to_owned(), schema::<SetupState>(generator));
    }
    for name in RUN_EVENTS {
        events.insert(name.to_owned(), schema::<RunEvent>(generator));
    }
    Value::Object(events)
}

/// The names a run's events have on the stream: every `type` of F09's `RunEventKind`.
const RUN_EVENTS: [&str; 14] = [
    "state_entered",
    "question_asked",
    "candidate_chosen",
    "choice_refused",
    "slot_undecided",
    "review_ready",
    "step_started",
    "step_finished",
    "service_state",
    "undo_applied",
    "elevation_requested",
    "progress",
    "waiting_reboot",
    "approved",
];

/// The five query parameters of the catalog judged for this machine.
fn query_of_the_judged_catalog(generator: &mut SchemaGenerator) -> Value {
    json!([
        {
            "name": "slot",
            "in": "query",
            "required": true,
            "description": "The slot to fill.",
            "schema": schema::<Slot>(generator),
        },
        {
            "name": "intent",
            "in": "query",
            "required": true,
            "description": "The intent to rank for.",
            "schema": schema::<Intent>(generator),
        },
        {
            "name": "model",
            "in": "query",
            "required": false,
            "description": "Only this model, by the knowledge base's id. Looked up in the \
                            ranking, not asked of the estimator.",
            "schema": { "type": "string", "pattern": "^[A-Za-z0-9._-]{1,128}$" },
        },
        {
            "name": "workload",
            "in": "query",
            "required": false,
            "description": "What the model is for, by the id of one of the release's workloads. \
                            Absent: the release's default. One the release does not define \
                            ranks nothing, every candidate kept out with \
                            `WORKLOAD_NOT_IN_POLICY`.",
            "schema": { "type": "string", "pattern": "^[a-z0-9-]{1,48}$" },
        },
        {
            "name": "device",
            "in": "query",
            "required": false,
            "description": "Rank for this device of the saved profile, by Fire's stable id (a \
                            card's `gpu:…`, or `cpu`), as a plan pinned to it is made \
                            (D-F12-80). `:` and `#` may be sent as `%3A` and `%23`; nothing else \
                            is decoded. One the profile lacks, or no rule claims, is \
                            `DEVICE_REFUSED`.",
            "schema": { "type": "string", "pattern": "^[a-z0-9:.#-]{1,128}$" },
        },
    ])
}

/// The limits a client can run into, by the names the spec gives them.
fn limits_of(limits: &Limits, writes: bool) -> Value {
    let mut described = json!({
        "max_connections": limits.max_connections,
        "max_header_bytes": limits.max_header_bytes,
        "max_headers": limits.max_headers,
        "max_body_bytes": limits.max_body_bytes,
        "header_deadline_s": limits.header_deadline.as_secs(),
        "max_streams": limits.max_streams,
        "stream_lifetime_s": limits.stream_lifetime.as_secs(),
        "heartbeat_s": limits.heartbeat.as_secs(),
        "launch_ttl_s": limits.launch_ttl.as_secs(),
        "max_launch_tokens": limits.max_launch_tokens,
        "session_ttl_s": limits.session_ttl.as_secs(),
        "max_sessions": limits.max_sessions,
    });
    if writes {
        described["max_command_bytes"] = json!(limits.max_command_bytes);
        described["body_deadline_s"] = json!(limits.body_deadline.as_secs());
    }
    described
}

/// An operation's id: its path under `/fire/v1`, with what is not a letter turned into `_`.
fn operation_id(path: &str) -> String {
    path.trim_start_matches("/fire/v1/")
        .replace(RUN_ID, "run")
        .replace(KEY_ID, "key")
        .replace(['/', '.', '-'], "_")
}

/// Rewrites a schema's references to "the document it is the root of" into references to itself.
///
/// A type that contains itself writes that as `#` when its schema stands alone, which is right
/// in a file of its own and wrong here: inside this document `#` is the whole description, and a
/// reader that followed it would loop or read nonsense.
fn point_at_itself(name: &str, schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            if map.get("$ref").and_then(Value::as_str) == Some("#") {
                map.insert(
                    "$ref".to_owned(),
                    Value::String(format!("#/components/schemas/{name}")),
                );
            }
            for inner in map.values_mut() {
                point_at_itself(name, inner);
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| point_at_itself(name, item)),
        _ => {}
    }
}

/// One operation: what succeeds, and the one shape every refusal has.
fn operation(id: &str, summary: &str, success_status: &str, success: &Value) -> Value {
    json!({
        "operationId": id,
        "summary": summary,
        "responses": {
            success_status: success,
            "default": { "$ref": "#/components/responses/Refusal" },
        },
    })
}

/// The schema of `T` as a value, with `T` itself among the components.
fn schema<T: JsonSchema>(generator: &mut SchemaGenerator) -> Value {
    generator.subschema_for::<T>().to_value()
}

/// Every class and reason a refusal can carry, so a client can be written against the list. A
/// server without a `Host` lists M4's, which are all it can give (D-F12-73).
fn errors(writes: bool) -> Value {
    let classes: Vec<Value> = ErrorClass::ALL
        .iter()
        .filter(|class| {
            writes || !matches!(class, ErrorClass::Conflict | ErrorClass::ApprovalNeeded)
        })
        .map(|class| json!({ "code": class.name(), "exit_code": class.number() }))
        .collect();
    let reasons: Vec<Value> = Reason::ALL
        .iter()
        .filter(|reason| writes || !reason.of_writing())
        .map(|reason| json!({ "reason": reason.code(), "code": reason.class().name() }))
        .collect();
    json!({ "classes": classes, "reasons": reasons })
}

/// The same value with every object's keys in order, whatever order they were built in.
///
/// Whether `serde_json` keeps insertion order is a feature another crate of a build can turn
/// on, and the checked-in file must not depend on which crates were built alongside this one.
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut ordered = Map::new();
            for key in keys {
                if let Some(inner) = map.get(key) {
                    ordered.insert(key.clone(), sorted(inner));
                }
            }
            Value::Object(ordered)
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route::Method;

    #[test]
    fn every_route_of_the_model_endpoint_is_described_with_fires_documents_alone() {
        use fire_types::endpoint::Route;
        let document = document();
        let paths = document["paths"].as_object().unwrap();
        for route in Route::ALL {
            for row in route.paths() {
                let method = row.method.as_str().to_ascii_lowercase();
                let operation = &paths[row.path][&method];
                assert_eq!(
                    operation["security"],
                    json!([{ "key": [] }]),
                    "{}",
                    row.path
                );
                assert_eq!(
                    operation["responses"]["default"]["$ref"],
                    "#/components/responses/EndpointRefusal"
                );
            }
        }
        // Fire's own documents are described; an engine's body is not.
        let chat = &paths["/v1/chat/completions"]["post"];
        assert!(
            chat["requestBody"]["content"]["application/json"]
                .get("schema")
                .is_none()
        );
        assert!(chat["responses"]["200"].get("content").is_none());
        let job = &paths["/v1/videos/{job_id}"]["get"]["responses"]["200"];
        assert_eq!(
            job["content"]["application/json"]["schema"]["$ref"],
            "#/components/schemas/JobDocument"
        );
        assert_eq!(
            paths["/v1/realtime"]["get"]["parameters"][0]["name"],
            "model"
        );
        // The read-only document of M4 is unchanged: no model endpoint in it.
        assert!(read_only()["paths"].get("/v1/models").is_none());
    }

    #[test]
    fn every_route_of_the_table_is_described_and_nothing_else_is() {
        let routes = Routes::milestone_2();
        let document = describe(&routes, &Limits::default());
        let paths = document["paths"].as_object().unwrap();
        let mut expected: Vec<&str> = routes.iter().map(|resource| resource.path).collect();
        expected.extend([LAUNCH_TOKENS_PATH, SESSIONS_PATH]);
        expected.sort_unstable();
        let mut described: Vec<&str> = paths.keys().map(String::as_str).collect();
        described.sort_unstable();
        assert_eq!(described, expected);

        for resource in routes.iter() {
            let methods: Vec<_> = paths[resource.path].as_object().unwrap().keys().collect();
            assert_eq!(methods, ["get"], "{}", resource.path);
        }
        assert_eq!(read_only()["paths"].as_object().unwrap().len(), paths.len());
        for path in [LAUNCH_TOKENS_PATH, SESSIONS_PATH] {
            let methods: Vec<_> = paths[path].as_object().unwrap().keys().collect();
            assert_eq!(methods, ["post"], "{path}");
        }
    }

    #[test]
    fn a_schema_is_the_schema_of_the_type_that_serves() {
        let document = document();
        let schemas = document["components"]["schemas"].as_object().unwrap();
        for name in [
            "Status",
            "MachineProfile",
            "BrainList",
            "ErrorDocument",
            "Hello",
            "Review",
            "HardwareClass",
            "Ranking",
            "RunEvent",
            "MinimumTerm",
        ] {
            assert!(schemas.contains_key(name), "no schema for {name}");
        }
        // The knowledge-base client's own status type, under the name that crate gives its schema.
        let kb = &document["paths"]["/fire/v1/kb"]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"]["$ref"];
        assert_eq!(kb, "#/components/schemas/KbStatus");
        // The review is the run machine's own type, described from that type.
        let review = &document["paths"]["/fire/v1/runs/{run_id}/review"]["get"]["responses"]["200"]
            ["content"]["application/json"]["schema"]["$ref"];
        assert_eq!(review, "#/components/schemas/Review");
        for field in ["outcome", "slots", "plan", "profile_hash", "kb_release"] {
            assert!(
                schemas["Review"]["properties"].get(field).is_some(),
                "{field}"
            );
        }
        let status = &schemas["Status"]["properties"];
        for field in [
            "api_version",
            "api_features",
            "state",
            "read_only",
            "machine_id",
        ] {
            assert!(status.get(field).is_some(), "{field}");
        }
    }

    #[test]
    fn every_reference_points_at_a_schema_that_is_there() {
        fn references(value: &Value, found: &mut Vec<String>) {
            match value {
                Value::Object(map) => {
                    for (key, inner) in map {
                        if key == "$ref" {
                            if let Some(target) = inner.as_str() {
                                found.push(target.to_owned());
                            }
                        } else {
                            references(inner, found);
                        }
                    }
                }
                Value::Array(items) => items.iter().for_each(|item| references(item, found)),
                _ => {}
            }
        }
        let document = document();
        let mut found = Vec::new();
        references(&document, &mut found);
        assert_ne!(found.len(), 0);
        for target in found {
            // Never the document itself: a schema that contains itself names itself.
            assert!(
                target.starts_with("#/components/"),
                "`{target}` does not point at a component"
            );
            let pointer = target.strip_prefix('#').unwrap();
            assert!(document.pointer(pointer).is_some(), "dangling {target}");
        }
    }

    #[test]
    fn every_operation_needs_a_token_and_names_the_refusal() {
        let document = document();
        // The two paths that need no token are not operations: they are listed apart.
        let apart: Vec<&str> = document["x-fire-tokenless"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["path"].as_str().unwrap())
            .collect();
        assert_eq!(apart, [HEALTH_PATH, READY_PATH, PAGE_PATH, ASSET_PATH]);
        assert!(document["paths"].get(HEALTH_PATH).is_none());
        assert_eq!(document["security"][0]["token"], json!([]));
        assert_eq!(
            document["components"]["securitySchemes"]["token"]["scheme"],
            "bearer"
        );
        for (path, methods) in document["paths"].as_object().unwrap() {
            // The model endpoint's are opened by a key and refused in its own document: they
            // are tested apart (spec F11 §11.1).
            if path.starts_with("/v1/") {
                continue;
            }
            for (method, operation) in methods.as_object().unwrap() {
                assert!(
                    operation.get("security").is_none(),
                    "{method} {path} overrides the document's security"
                );
                assert_eq!(
                    operation["responses"]["default"]["$ref"],
                    "#/components/responses/Refusal"
                );
            }
        }
    }

    /// A-F12-39, D-F12-71: every writing route states its body, its key and its answers.
    #[test]
    fn every_writing_route_states_its_body_its_key_and_its_answers() {
        let document = document();
        let paths = document["paths"].as_object().unwrap();
        let routes = Routes::milestone_5();
        let mut writing = 0;
        for resource in routes.iter() {
            let method = resource.method.as_str().to_ascii_lowercase();
            let operation = &paths[resource.path][&method];
            assert!(operation.is_object(), "{method} {}", resource.path);
            let Answer::Write(writer) = &resource.answer else {
                assert_eq!(resource.method, Method::Get);
                continue;
            };
            writing += 1;
            let responses = operation["responses"].as_object().unwrap();
            assert!(
                responses
                    .keys()
                    .any(|status| ["200", "201", "202"].contains(&status.as_str())),
                "{}",
                resource.path
            );
            let headers: Vec<_> = operation["parameters"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter(|one| one["in"] == "header")
                        .map(|one| one["name"].as_str().unwrap())
                        .collect()
                })
                .unwrap_or_default();
            assert_eq!(
                headers == ["Idempotency-Key"],
                writer.keyed,
                "{}",
                resource.path
            );
            match &writer.body {
                Some(_) => {
                    let schema = &operation["requestBody"]["content"]["application/json"]["schema"];
                    let name = schema["$ref"].as_str().unwrap().rsplit('/').next().unwrap();
                    let closed = &document["components"]["schemas"][name];
                    assert_eq!(closed["additionalProperties"], false, "{name}");
                }
                None => assert!(operation.get("requestBody").is_none()),
            }
        }
        // D-F12-63's fifteen, the residency manager's two (D-F12-102), sharing's two (spec
        // F18, D-F18-16), Fire's own update's four (spec F17, D-F17-46), the settings and an
        // engine instance's three (spec F14, `AR-F12-F14-4`, `AR-F12-F14-8`), and the
        // attachment's four (spec F19, D-F19-7), and the tier's fetch (D-F12-145).
        assert_eq!(writing, 32);
        // Both methods of a path that has two.
        let runs: Vec<_> = paths["/fire/v1/runs"].as_object().unwrap().keys().collect();
        assert_eq!(runs, ["get", "post"]);
        assert_eq!(
            paths["/fire/v1/keys/{key_id}/revoke"]["post"]["parameters"][0]["name"],
            "key_id"
        );
        let events = &paths["/fire/v1/events"]["get"]["responses"]["200"]["x-fire-events"];
        assert!(events.get("operation").is_some() && events.get("setup").is_some());
        assert_eq!(document["x-fire-limits"]["max_command_bytes"], 16_384);
    }

    /// D-F12-73: the description of a server without a `Host` is M4's — no writing route, no
    /// class or reason only a writer gives, no limit of a body.
    #[test]
    fn the_description_of_a_server_without_a_host_is_m4s() {
        let document = read_only();
        let text = render(&document);
        for absent in [
            "\"post\": {\n        \"operationId\": \"post_",
            "\"conflict\"",
            "BODY_INVALID",
            "max_command_bytes",
        ] {
            assert!(!text.contains(absent), "{absent}");
        }
        assert!(text.contains("Read-only in this milestone"));
        let events =
            &document["paths"]["/fire/v1/events"]["get"]["responses"]["200"]["x-fire-events"];
        assert!(events.get("operation").is_none() && events.get("setup").is_none());
    }

    /// Every `type` a run's event can have is a name on the stream, and no other.
    #[test]
    fn the_stream_names_every_kind_of_run_event() {
        let schema = serde_json::to_value(schemars::schema_for!(fire_types::RunEventKind)).unwrap();
        let mut kinds: Vec<String> = schema["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .map(|kind| {
                kind["properties"]["type"]["const"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        kinds.sort();
        let mut named: Vec<String> = RUN_EVENTS.iter().map(|name| (*name).to_owned()).collect();
        named.sort();
        assert_eq!(named, kinds);
    }

    #[test]
    fn rendering_does_not_depend_on_the_order_things_were_built_in() {
        let a = json!({"b": 1, "a": {"d": [{"z": 1, "y": 2}], "c": 2}});
        let b = json!({"a": {"c": 2, "d": [{"y": 2, "z": 1}]}, "b": 1});
        assert_eq!(render(&a), render(&b));
        assert!(render(&a).ends_with("}\n"));
    }
}
