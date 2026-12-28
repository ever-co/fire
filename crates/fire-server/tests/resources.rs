// SPDX-License-Identifier: Apache-2.0
//! The four resources, against what the crates behind them say (spec F12, D-F12-22).
//!
//! A resource returns the document the matching command prints, so each test here compares what
//! came over the socket with what the owning crate returns when it is called directly, on the
//! same state root. No expected document is written by hand: the state root is `fire-state`'s,
//! the knowledge base is a bundle the knowledge-base client's builder made and its `sync`
//! accepted, and the machine is whatever machine the test runs on.
//!
//! The comparison with the *commands* — the binary's JSON against the resource's — is in
//! `fire-cli`'s tests, because it needs the binary.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use fire_server::ErrorDocument;
use fire_server::documents::{BrainList, Status};
use fire_state::StateDir;
use fire_types::MachineProfile;
use serde_json::Value;
use support::{admin_token, get, quick, serve, snapshot, state_root, sync_knowledge_base};

fn now() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    i64::try_from(since.as_secs()).unwrap()
}

#[test]
fn status_is_the_install_and_the_build_and_lists_what_is_served() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());

    let reply = get(server.port(), "/fire/v1/status", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        reply.header("content-type"),
        Some("application/json; charset=utf-8")
    );
    let status: Status = serde_json::from_str(&reply.body).unwrap();

    // The install's half is what `fire-state` reads from the root.
    let install = fire_state::inspect(root.path()).unwrap().install.unwrap();
    assert_eq!(status.machine_id, install.machine_id);
    assert_eq!(status.scope, install.scope);
    // The build's half is what the binary handed in.
    let build = support::build();
    assert_eq!(status.version, build.version);
    assert_eq!(status.commit, build.commit);
    assert_eq!(status.target, build.target);
    assert_eq!(status.profile, build.profile);
    assert_eq!(status.channel, build.channel);
    assert_eq!(status.schema_version, fire_types::SCHEMA_VERSION);
    assert_eq!(status.layout_version, fire_state::LAYOUT_VERSION);

    assert_eq!(status.api_version, "v1");
    assert!(status.read_only);
    assert_eq!(reply.json()["state"], "new");
    assert_eq!(
        status.api_features,
        [
            "active",
            "alerts",
            "benchmarks",
            "brain",
            "capabilities",
            "catalog",
            "catalog_models",
            "catalog_untested",
            "events",
            "health",
            "kb",
            "launch_tokens",
            "machine",
            "machine_class",
            "metrics",
            "models",
            "openapi",
            "ready",
            "run_bench",
            "run_tuning",
            "runs",
            "service_logs",
            "services",
            "sessions",
            "settings",
            "sharing",
            "status",
            "status_events",
            "telemetry",
            "telemetry_series",
            "usage",
        ]
    );
    server.stop();
}

#[test]
fn machine_is_the_profile_the_probe_returns_for_this_root() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());

    let reply = get(server.port(), "/fire/v1/machine", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let profile: MachineProfile = serde_json::from_str(&reply.body).unwrap();

    // The same call the resource makes, and the one `fire probe` makes.
    let install = fire_state::inspect(root.path()).unwrap().install.unwrap();
    let options = fire_probe::ProbeOptions::new(support::VERSION)
        .with_depth(fire_types::ProbeDepth::Fast)
        .with_folders(Some(root.path().to_path_buf()), None)
        .with_machine_id(Some(install.machine_id));
    let probed = fire_probe::probe(&options).unwrap();

    assert_eq!(profile.profile_hash, probed.profile_hash);
    assert_eq!(profile.machine_id, probed.machine_id);
    assert_eq!(profile.machine_id, Some(install.machine_id));
    assert_eq!(profile.os, probed.os);
    assert_eq!(profile.cpu, probed.cpu);
    assert_eq!(profile.gpus.len(), probed.gpus.len());
    // A fast probe measures nothing.
    assert!(profile.measurements.is_none());
    server.stop();
}

#[test]
fn kb_is_the_clients_own_status_and_a_refusal_before_the_first_sync() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    // Nothing synced: the command's refusal, with the command's class, number and sentence.
    let reply = get(port, "/fire/v1/kb", &admin);
    assert_eq!(reply.status, 409, "{}", reply.body);
    let refusal: ErrorDocument = serde_json::from_str(&reply.body).unwrap();
    assert_eq!(refusal.error.code, "kb_not_synced");
    assert_eq!(refusal.error.exit_code, 20);
    assert_eq!(
        refusal.error.message,
        fire_kb::KbError::NotSynced.to_string()
    );

    // Synced while the server runs: the server holds no lock, so the sync can take it, and the
    // next request reads what the sync wrote.
    sync_knowledge_base(root.path());
    let reply = get(port, "/fire/v1/kb", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let expected = fire_kb::Kb::open(root.path()).unwrap().status(now());
    assert_eq!(reply.json(), serde_json::to_value(&expected).unwrap());
    assert_eq!(reply.json()["posture"], "fresh");
    assert_eq!(reply.json()["release"], 7);
    server.stop();
}

#[test]
fn brain_is_the_releases_catalogue_and_the_stored_selection() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    // Before a sync it is the command's refusal.
    let reply = get(port, "/fire/v1/brain", &admin);
    assert_eq!(reply.status, 409, "{}", reply.body);
    assert_eq!(reply.code(), "kb_not_synced");
    assert!(
        reply.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("fire kb sync")
    );

    sync_knowledge_base(root.path());
    let reply = get(port, "/fire/v1/brain", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let list: BrainList = serde_json::from_str(&reply.body).unwrap();

    // One row per entry of the release's own brain index, in its order.
    let kb = fire_kb::Kb::open(root.path()).unwrap();
    let release = kb.release().unwrap();
    let index = serde_json::to_value(release.brains()).unwrap();
    let catalogue = fire_brain::catalogue::BrainCatalogue::from_json(
        &fire_brain::knowledge::compiled::brains(&index),
    )
    .unwrap();
    assert_eq!(
        list.source,
        format!("release {} of the knowledge base", release.release())
    );
    let rows: Vec<&str> = list.brains.iter().map(|row| row.id.as_str()).collect();
    let offered: Vec<&str> = catalogue
        .brains
        .iter()
        .map(|entry| entry.id.as_str())
        .collect();
    assert_eq!(rows, offered);
    for (row, entry) in list.brains.iter().zip(&catalogue.brains) {
        assert_eq!(row.title, entry.title);
        assert_eq!(row.kind, entry.kind);
        assert_eq!(row.licence, entry.licence.summary());
        assert_eq!(row.commercial, entry.licence.allows_commercial());
        assert_eq!(row.evaluated, entry.is_evaluated());
        assert_eq!(
            row.minimum,
            entry.minimum.as_ref().map(fire_brain::Minimum::summary)
        );
    }
    // Every brain named as below its minimum is a row that says so.
    for id in &list.below_minimum {
        let row = list.brains.iter().find(|row| &row.id == id).unwrap();
        assert_eq!(row.meets_minimum, Some(false));
    }

    // Spec F12 A-F12-50 (D-F12-96): nothing is chosen on a root `fire state init` made, so
    // nothing is selected — Fire plans with no brain, and the document does not say a person
    // chose that.
    let config: fire_types::Config = StateDir::new(root.path())
        .read_json(&fire_state::RelPath::new("config.json").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        fire_brain::selection::BrainSelection::read(&config),
        Ok(None)
    );
    assert_eq!(list.selected, None);
    assert!(reply.json().get("selected").is_none(), "{}", reply.body);
    server.stop();
}

#[test]
fn every_document_validates_against_the_schema_the_description_gives_its_route() {
    let root = state_root();
    sync_knowledge_base(root.path());
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    let description = get(port, "/fire/v1/openapi.json", &admin).json();
    for path in [
        "/fire/v1/status",
        "/fire/v1/machine",
        "/fire/v1/kb",
        "/fire/v1/brain",
        "/fire/v1/catalog",
        "/fire/v1/runs",
    ] {
        let document = get(port, path, &admin).json();
        let schema = &description["paths"][path]["get"]["responses"]["200"]["content"]["application/json"]
            ["schema"];
        let mut problems = Vec::new();
        check(&description, schema, &document, path, &mut problems);
        assert!(
            problems.is_empty(),
            "{path} does not match its schema: {problems:#?}"
        );
    }
    server.stop();
}

/// A small structural check of `value` against `schema`: types, required properties, and that
/// every property that is present is one the schema names. Enough to catch a field the type
/// serves and the description does not know, or the other way round.
fn check(root: &Value, schema: &Value, value: &Value, at: &str, problems: &mut Vec<String>) {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let target = root
            .pointer(reference.trim_start_matches('#'))
            .unwrap_or_else(|| {
                panic!("{reference} is not in the description");
            });
        return check(root, target, value, at, problems);
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema.get(key).and_then(Value::as_array) {
            let fits = options.iter().any(|option| {
                let mut inner = Vec::new();
                check(root, option, value, at, &mut inner);
                inner.is_empty()
            });
            if !fits {
                problems.push(format!("{at}: fits no alternative of {key}"));
            }
            return;
        }
    }
    if let Some(expected) = schema.get("type") {
        let allowed: Vec<&str> = match expected {
            Value::String(one) => vec![one.as_str()],
            Value::Array(many) => many.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        let actual = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(number) if number.is_f64() => "number",
            Value::Number(_) => "integer",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        let fits =
            allowed.contains(&actual) || (actual == "integer" && allowed.contains(&"number"));
        if !fits {
            problems.push(format!("{at}: is {actual}, the schema says {expected}"));
            return;
        }
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array)
        && !choices.contains(value)
    {
        problems.push(format!("{at}: {value} is not one of {choices:?}"));
    }
    if let Value::Object(fields) = value {
        let properties = schema.get("properties").and_then(Value::as_object);
        for required in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(name) = required.as_str()
                && !fields.contains_key(name)
            {
                problems.push(format!("{at}: `{name}` is required and missing"));
            }
        }
        for (name, inner) in fields {
            let here = format!("{at}.{name}");
            match properties.and_then(|properties| properties.get(name)) {
                Some(property) => check(root, property, inner, &here, problems),
                None => match schema.get("additionalProperties") {
                    Some(Value::Bool(false)) => {
                        problems.push(format!("{here}: not a property the schema names"));
                    }
                    Some(extra @ Value::Object(_)) => check(root, extra, inner, &here, problems),
                    // An open object: the type keeps fields it does not know.
                    _ if properties.is_none() => {}
                    _ => problems.push(format!("{here}: not a property the schema names")),
                },
            }
        }
    }
    if let (Value::Array(items), Some(item)) = (value, schema.get("items")) {
        for (index, inner) in items.iter().enumerate() {
            check(root, item, inner, &format!("{at}[{index}]"), problems);
        }
    }
}

#[test]
fn reading_every_resource_leaves_the_state_root_as_it_was() {
    let root = state_root();
    sync_knowledge_base(root.path());
    let admin = admin_token(root.path());
    let before = snapshot(root.path());

    let server = serve(root.path(), quick());
    for _ in 0..3 {
        for path in [
            "/fire/v1/status",
            "/fire/v1/machine",
            "/fire/v1/kb",
            "/fire/v1/brain",
            "/fire/v1/openapi.json",
        ] {
            assert_eq!(get(server.port(), path, &admin).status, 200, "{path}");
        }
    }
    server.stop();

    let after = snapshot(root.path());
    let names = |files: &std::collections::BTreeMap<String, Vec<u8>>| {
        files.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(names(&after), names(&before), "a file appeared or went");
    assert_eq!(after, before, "a file changed");
    // In particular the server left no lock behind, and held none.
    assert!(!root.path().join("lock.json").exists());
}

/// A line of a tier of model candidates, as the knowledge base's generator writes one.
fn candidate(repo: &str, base: Option<&str>, popularity: u8, digest: char) -> Value {
    let mut line = serde_json::json!({
        "repo": repo,
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "slot": "text",
        "licence": { "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                     "commercial": "yes", "restricted": "none" },
        "gated": false,
        "popularity": popularity,
        "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "model-Q4_K_M.gguf",
                     "bytes": 4_000_000_000_u64, "sha256": digest.to_string().repeat(64) }],
        "params": 7_000_000_000_u64,
        "context": 8192
    });
    if let Some(base) = base {
        line["base"] = serde_json::json!(base);
    }
    line
}

/// Spec F12 D-F12-145: `GET /fire/v1/catalog/untested` reads the release's tier from the disk and
/// fetches nothing — a tier not there is `409 kb_not_synced` with `CANDIDATES_NOT_FETCHED`;
/// `search` is words, `+` or `%20` between them and `/` as `%2F`; `limit` is 1 to 1000 written as a
/// number is; anything else in the query is `QUERY_INVALID`.
#[test]
fn the_list_of_candidates_is_read_from_the_disk_and_its_query_is_held_to_its_form() {
    use fire_state::StateLock;

    let root = state_root();
    let admin = admin_token(root.path());
    let bundle = fire_kb::test_support::BundleBuilder::in_date()
        .with_candidates(vec![
            candidate("Maker/Seven-B-GGUF", Some("Origin/Seven-B"), 5, 'a'),
            candidate("Solo/Eight-B-GGUF", None, 4, 'c'),
        ])
        .build();
    let source = tempfile::tempdir().unwrap();
    bundle.write_to(source.path()).unwrap();
    let dir = fire_kb::DirSource::open(source.path()).unwrap();
    let mut kb = fire_kb::Kb::open(root.path()).unwrap();
    let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
    let options = fire_kb::SyncOptions::new(fire_types::Channel::Edge, now(), &bundle.keys);
    kb.sync(&lock, &dir, &options).unwrap();
    drop(lock);
    let server = serve(root.path(), quick());
    let port = server.port();
    let repos = |reply: &support::Reply| -> Vec<String> {
        reply.json()["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| line["repo"].as_str().unwrap().to_owned())
            .collect()
    };

    // Synced, the tier not fetched: named, and nothing fetched by the reading.
    let reply = get(port, "/fire/v1/catalog/untested", &admin);
    assert_eq!(reply.status, 409, "{}", reply.body);
    assert_eq!(reply.json()["error"]["code"], "kb_not_synced");
    assert_eq!(reply.json()["error"]["reason"], "CANDIDATES_NOT_FETCHED");
    assert!(kb.candidates().is_err(), "the reading fetched the tier");

    let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
    kb.fetch_candidates(&lock, &dir).unwrap();
    drop(lock);

    let reply = get(port, "/fire/v1/catalog/untested", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["matched"], 2);
    assert_eq!(repos(&reply), ["Maker/Seven-B-GGUF", "Solo/Eight-B-GGUF"]);

    // `%2F` is `/` and `+` a space: the words `r/seven` and `gguf`.
    let reply = get(
        port,
        "/fire/v1/catalog/untested?search=r%2Fseven+gguf",
        &admin,
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(repos(&reply), ["Maker/Seven-B-GGUF"]);
    // `%20` is a space too, and a limit keeps the first and counts every match.
    let reply = get(
        port,
        "/fire/v1/catalog/untested?search=B%20gguf&limit=1",
        &admin,
    );
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(reply.json()["matched"], 2);
    assert_eq!(repos(&reply), ["Maker/Seven-B-GGUF"]);

    for query in [
        "limit=0",
        "limit=1001",
        "limit=+5",
        "limit=0005",
        "limit=%2B5",
        "search=%41",
        "search=a&search=b",
        "other=1",
    ] {
        let reply = get(port, &format!("/fire/v1/catalog/untested?{query}"), &admin);
        assert_eq!(reply.status, 400, "{query}: {}", reply.body);
        assert_eq!(reply.json()["error"]["reason"], "QUERY_INVALID", "{query}");
    }
    server.stop();
}
