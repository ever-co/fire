// SPDX-License-Identifier: Apache-2.0
//! The shell's view of the documents it reads from the local API (spec F16, D-F16-1): `Status`
//! and the stream's own events. They are `fire-server`'s, which the shell does not link; it
//! reads the few fields it uses, keeps a word it does not know as text, and a test holds every
//! field and word here to the server's checked-in OpenAPI document.

use serde::Deserialize;

/// The words of `Status.state` the shell names (the server's `FireState`).
pub const FIRE_STATES: [&str; 7] = [
    "new",
    "setting_up",
    "ready",
    "degraded",
    "tuning",
    "updating",
    "error",
];

/// The words of `Status.setup.waiting` the shell names (the server's `Waiting`).
pub const WAITING: [&str; 4] = ["approval", "question", "reboot", "brain"];

/// The words of a run's state the shell names: how a setup run ends (F09's `RunState`).
pub const RUN_ENDS: [&str; 2] = ["DONE", "FAILED"];

/// What the shell reads of `GET /fire/v1/status` (and of a `status` event, `AR-F12-F14-3`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct StatusView {
    /// The state, as the server says it; a word the shell does not know is kept as it is.
    pub state: String,
    /// The version of the running Fire.
    pub version: String,
    /// The start of the server this document came from (`AR-F12-F16-2`). Absent: older than M7.
    #[serde(default)]
    pub server_id: Option<String>,
    /// What the setup waits for, where the server has a `Host`.
    #[serde(default)]
    pub setup: Option<SetupView>,
}

/// What the shell reads of `Status.setup`, and of a `setup` event.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
pub struct SetupView {
    /// The setup run the page is about.
    #[serde(default)]
    pub run_id: Option<String>,
    /// What that run waits for.
    #[serde(default)]
    pub waiting: Option<String>,
}

/// What the shell reads of the stream's `hello`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct HelloView {
    /// After how many seconds of silence a comment line comes.
    pub heartbeat_s: u64,
    /// After how many seconds the server ends the stream.
    pub lifetime_s: u64,
}

/// What the shell reads of a run's event (`fire_types::RunEvent`, F09 D-F09-38): its run, its
/// type, and the two members a notification turns on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEventView {
    /// The run.
    pub run_id: String,
    /// The event's type.
    pub kind: &'static str,
    /// With `state_entered`: the state the run entered.
    pub state: Option<fire_types::RunState>,
    /// With `elevation_requested`: where the person is asked.
    pub prompt: Option<fire_types::ElevationPrompt>,
}

impl From<fire_types::RunEvent> for RunEventView {
    fn from(event: fire_types::RunEvent) -> Self {
        use fire_types::RunEventKind;
        let (state, prompt) = match &event.what {
            RunEventKind::StateEntered { state, .. } => (Some(*state), None),
            RunEventKind::ElevationRequested { prompt, .. } => (None, Some(*prompt)),
            _ => (None, None),
        };
        Self {
            run_id: event.run_id.to_string(),
            kind: event.what.name(),
            state,
            prompt,
        }
    }
}

/// One event of the stream, as the shell understands it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The stream is open.
    Hello(HelloView),
    /// The whole status (`AR-F12-F14-3`), where the server sends it.
    Status(StatusView),
    /// What the setup may do now.
    Setup(SetupView),
    /// A long operation began or ended: the status is read again.
    Operation,
    /// A run's event.
    Run(RunEventView),
    /// Any other event: kept by its name, and nothing is made of it.
    Other(String),
}

/// The run events the shell reads (the server's `x-fire-events` names them).
const RUN_EVENTS: [&str; 2] = ["state_entered", "elevation_requested"];

impl Event {
    /// The event named `name` carrying `data`. A body that does not read is [`Event::Other`].
    pub fn read(name: &str, data: &str) -> Self {
        let other = || Self::Other(name.to_owned());
        match name {
            "hello" => serde_json::from_str(data).map_or_else(|_| other(), Self::Hello),
            "status" => serde_json::from_str(data).map_or_else(|_| other(), Self::Status),
            "setup" => serde_json::from_str(data).map_or_else(|_| other(), Self::Setup),
            "operation" => Self::Operation,
            run if RUN_EVENTS.contains(&run) => serde_json::from_str::<fire_types::RunEvent>(data)
                .ok()
                .map(RunEventView::from)
                .filter(|event| event.kind == run)
                .map_or_else(other, Self::Run),
            _ => other(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use serde_json::Value;

    fn openapi() -> Value {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../crates/fire-server/openapi/fire-v1.json"
        );
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// The words of a closed vocabulary of the document.
    fn words(document: &Value, name: &str) -> Vec<String> {
        document["components"]["schemas"][name]["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| one["const"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The type a property of a schema names: its own `type`, or the schema it refers to.
    fn typed(document: &Value, schema: &str, property: &str) -> String {
        let property = &document["components"]["schemas"][schema]["properties"][property];
        assert!(
            !property.is_null(),
            "{schema}.{property} is not in the document"
        );
        let reference = |value: &Value| {
            value["$ref"]
                .as_str()
                .map(|r| r.rsplit('/').next().unwrap_or_default().to_owned())
        };
        reference(property)
            .or_else(|| {
                property["anyOf"]
                    .as_array()
                    .and_then(|any| any.iter().find_map(reference))
            })
            .or_else(|| property["type"].as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    #[test]
    fn the_view_of_status_and_events_agrees_with_the_openapi_document() {
        let document = openapi();
        assert_eq!(typed(&document, "Status", "state"), "FireState");
        assert_eq!(typed(&document, "Status", "version"), "string");
        assert_eq!(typed(&document, "Status", "server_id"), "ServerId");
        assert_eq!(typed(&document, "Status", "setup"), "SetupState");
        assert_eq!(typed(&document, "SetupState", "run_id"), "RunId");
        assert_eq!(typed(&document, "SetupState", "waiting"), "Waiting");
        assert_eq!(typed(&document, "Hello", "heartbeat_s"), "integer");
        assert_eq!(typed(&document, "Hello", "lifetime_s"), "integer");
        assert_eq!(words(&document, "FireState"), FIRE_STATES);
        assert_eq!(words(&document, "Waiting"), WAITING);
        let events =
            &document["paths"]["/fire/v1/events"]["get"]["responses"]["200"]["x-fire-events"];
        for name in ["hello", "setup", "operation"]
            .iter()
            .chain(RUN_EVENTS.iter())
        {
            assert!(!events[name].is_null(), "the stream has no event {name}");
        }
        assert_eq!(events["hello"]["$ref"], "#/components/schemas/Hello");
        assert_eq!(events["setup"]["$ref"], "#/components/schemas/SetupState");
        // A run's event: the members a notification reads are its own.
        let run = serde_json::to_string(&document["components"]["schemas"]["RunEvent"]).unwrap();
        for member in [
            "run_id",
            "\"state\"",
            "prompt",
            "elevation_requested",
            "state_entered",
        ] {
            assert!(run.contains(member), "RunEvent has no {member}");
        }
        for state in RUN_ENDS {
            assert!(
                words(&document, "RunState").contains(&state.to_owned()),
                "{state}"
            );
        }
    }

    #[test]
    fn an_unknown_state_word_is_kept_as_text() {
        let status: StatusView =
            serde_json::from_str(r#"{"state":"resting","version":"9.9.9","api_features":[]}"#)
                .unwrap();
        assert_eq!(status.state, "resting");
        assert_eq!(status.server_id, None);
        assert_eq!(
            Event::read("setup", r#"{"waiting":"lunch","offers":[]}"#),
            Event::Setup(SetupView {
                run_id: None,
                waiting: Some("lunch".to_owned())
            })
        );
        assert_eq!(
            Event::read("pondering", "{}"),
            Event::Other("pondering".to_owned())
        );
        assert_eq!(
            Event::read("hello", "not json"),
            Event::Other("hello".to_owned())
        );
    }

    #[test]
    fn a_run_event_is_read_for_its_run_its_type_and_its_two_members() {
        let entered = Event::read(
            "state_entered",
            r#"{"run_id":"run_01JD3W5N8Q0000000000000001","seq":4,"at":"2026-11-18T00:00:00Z","type":"state_entered","from":"EXECUTE","state":"DONE"}"#,
        );
        let Event::Run(run) = entered else {
            panic!("not a run event")
        };
        assert_eq!(run.state, Some(fire_types::RunState::Done));
        let asked = Event::read(
            "elevation_requested",
            r#"{"run_id":"run_01JD3W5N8Q0000000000000001","seq":5,"at":"2026-11-18T00:00:00Z","type":"elevation_requested","n":2,"prompt":"system"}"#,
        );
        assert!(matches!(
            asked,
            Event::Run(RunEventView {
                prompt: Some(fire_types::ElevationPrompt::System),
                ..
            })
        ));
        // The name and the type disagree, or the body is not a run's event: not one the shell reads.
        assert!(matches!(
            Event::read(
                "state_entered",
                r#"{"run_id":"run_01JD3W5N8Q0000000000000001","seq":5,"at":"2026-11-18T00:00:00Z","type":"progress","n":1,"done":1,"total":2}"#
            ),
            Event::Other(_)
        ));
        assert!(matches!(
            Event::read("state_entered", r#"{"run_id":"r"}"#),
            Event::Other(_)
        ));
    }
}
