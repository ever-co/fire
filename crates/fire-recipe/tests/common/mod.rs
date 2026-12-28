// SPDX-License-Identifier: Apache-2.0
//! What the tests of this crate share: a real compiled release, a recorded machine, and a
//! release made up inside the test.
//!
//! Two kinds of fixture, and they are never mixed up. The **compiled** release is the
//! knowledge base's own output, checked in byte for byte beside the shared types; nothing of
//! its content is written here. The **made-up** release is about a subject that does not
//! exist, `engine.example`, written in the shape the signed schema allows.

// The helpers are `pub` so that each test file reads them the same way; none leaves the test.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::missing_panics_doc,
    clippy::needless_pass_by_value
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fire_kb::test_support::BundleBuilder;
use fire_kb::{FactValue, Facts, JsonFacts, Release, profile_facts, summarise};
use fire_recipe::{ModelSource, Sources, read};
use fire_types::kb::{BundleManifest, FactPath, IndexName, RecipeEntry};
use fire_types::recipe::Recipe;
use fire_types::{KbRef, MachineProfile, ServeFacts};
use serde_json::{Value, json};

/// The `index/` folder of the compiled release the tests read: the one checked in beside the
/// shared types, or the one `FIRE_KB_INDEX_DIR` names.
pub fn index_dir() -> PathBuf {
    std::env::var_os("FIRE_KB_INDEX_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fire-types/tests/kb/edge-75/index"),
        PathBuf::from,
    )
}

/// Every string under `value` that names a file of the bundle.
fn bundle_files(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("files/") => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| bundle_files(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| bundle_files(item, out)),
        _ => {}
    }
}

/// The files of the compiled release: its fourteen indices as they were written, and a
/// stand-in for every file of the bundle they name. The folder holds the indices alone, so
/// what a `body_ref` points at is not there to read; that it is **listed** is what the check
/// asks, and the stand-in is what lists it.
pub fn compiled_files() -> BTreeMap<String, Vec<u8>> {
    compiled_files_in(&index_dir())
}

/// The files of the compiled release whose `index/` folder is `dir`, as [`compiled_files`]
/// gives them.
pub fn compiled_files_in(dir: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    let dir = dir.to_path_buf();
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in
        std::fs::read_dir(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()))
    {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let bytes = std::fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            bundle_files(&serde_json::from_slice(&bytes).unwrap(), &mut named);
            files.insert(format!("index/{name}"), bytes);
        }
    }
    for path in named {
        files.insert(path, b"{}".to_vec());
    }
    files
}

/// A release over `files`, with a manifest from the knowledge-base client's own builder.
pub fn release_of(files: &BTreeMap<String, Vec<u8>>) -> Arc<Release> {
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, files).unwrap()
}

/// The compiled release.
pub fn compiled() -> Arc<Release> {
    release_of(&compiled_files())
}

/// A machine as a condition of the knowledge base sees it: what the class rules decided, then
/// the profile with the best device chosen, then whatever else the test states.
pub struct Machine {
    derived: JsonFacts,
    probed: JsonFacts,
    best: Option<String>,
    stated: JsonFacts,
}

impl Machine {
    /// The same machine, with `document` read after the profile: a plan, an installed set.
    #[must_use]
    pub fn with(mut self, document: Value) -> Self {
        self.stated = JsonFacts::new(document);
        self
    }
}

impl Facts for Machine {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        if let Some(found) = self.derived.fact(path) {
            return Some(found);
        }
        let bound = self
            .best
            .as_deref()
            .and_then(|device| self.probed.with_device(device));
        let profile: &dyn Facts = bound.as_deref().unwrap_or(&self.probed);
        profile.fact(path).or_else(|| self.stated.fact(path))
    }
}

/// The recorded profile of the reference machine of the first path — Windows on x86-64, the
/// processor alone — under the class rules of `release`.
pub fn recorded_windows(release: &Release) -> Machine {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fire-probe/tests/profiles/this-machine.json");
    let profile: MachineProfile =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).expect("the recorded profile reads");
    let probed = profile_facts(&profile);
    let summary = summarise(
        release.class_rules().expect("the release has class rules"),
        &probed,
    );
    Machine {
        derived: summary.as_facts(),
        best: summary.best_device_id,
        probed,
        stated: JsonFacts::new(json!({})),
    }
}

/// What a plan's memory rests on with both of its facts stated, for a check that asks only
/// which facts a recipe hands on. The figures are the made-up machine's.
#[allow(dead_code)]
pub fn serve_facts() -> ServeFacts {
    ServeFacts {
        context: Some(8192),
        sequences: Some(1),
        ..ServeFacts::default()
    }
}

/// What a plan's memory rests on, read from the facts a test states under `plan`: the typed
/// form of the very figures a recipe's parameters read by name.
#[allow(dead_code)]
pub fn serve_of(facts: &dyn Facts) -> ServeFacts {
    let stated = |name: &str| -> Option<u64> {
        let number = facts.fact(&name.parse().unwrap())?.number()?;
        format!("{number:.0}").parse().ok()
    };
    ServeFacts {
        context: stated(ServeFacts::CONTEXT),
        sequences: stated(ServeFacts::SEQUENCES).and_then(|count| u32::try_from(count).ok()),
        layers_on_device: stated(ServeFacts::LAYERS_ON_DEVICE)
            .and_then(|count| u32::try_from(count).ok()),
        split: match facts.fact(&ServeFacts::SPLIT.parse().unwrap()) {
            Some(FactValue::Bool(split)) => Some(split),
            _ => None,
        },
    }
}

/// Sources for a recipe run for the `text` slot and one model. What the plan's memory rests
/// on is read from `facts`, so that it is the figure the recipe's parameters read too.
pub fn sources<'a>(
    facts: &'a dyn Facts,
    _both_stated: &ServeFacts,
    model: &str,
    artifact: &str,
) -> Sources<'a> {
    let mut sources = Sources::of(facts);
    sources.slot = Some("text");
    sources.model = Some(ModelSource {
        id: KbRef::from(model),
        artifact: KbRef::from(artifact),
        parts: std::collections::BTreeMap::new(),
        folder: false,
    });
    sources.serve = Some(serve_of(facts));
    sources
}

// ── the made-up release ──────────────────────────────────────────────────────

pub mod example {
    use super::*;

    pub const SHA: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    pub const ARCHIVE: &str = "example.b1.win-x64";
    pub const MODEL_FILE: &str = "example-9b.q4";
    pub const MODEL: &str = "model.example-9b";

    fn pin(id: &str, kind: &str, bytes: u64, more: Value) -> Value {
        let mut pin = json!({
            "id": id, "kind": kind, "urls": [format!("https://example.org/{id}")],
            "bytes": bytes, "sha256": SHA, "licence": "MIT", "supply_chain": "hashed-archive",
            "restricted": "none", "requires_acceptance": false, "gated": false
        });
        for (key, value) in more.as_object().unwrap() {
            if value.is_null() {
                pin.as_object_mut().unwrap().remove(key);
            } else {
                pin[key] = value.clone();
            }
        }
        json!({ "group": "example", "pin": pin, "bundle_path": null })
    }

    /// The pins of the made-up release. `large` is a size at or above which the release's own
    /// policy calls a download large; it is read from the release, never written here.
    pub fn pins(large: u64) -> Value {
        json!([
            pin(ARCHIVE, "engine-archive", 10, json!({ "format": "zip" })),
            pin(MODEL_FILE, "model-file", large, json!({})),
            pin(
                "example.unstated",
                "engine-archive",
                10,
                json!({
                    "format": "zip", "restricted": null, "requires_acceptance": null, "gated": null
                })
            ),
            pin(
                "example.licensed",
                "model-file",
                10,
                json!({
                    "restricted": "non-commercial", "requires_acceptance": true, "gated": true
                })
            ),
            pin(
                "example.other-format",
                "engine-archive",
                10,
                json!({ "format": "binary" })
            ),
            pin("example.no-format", "engine-archive", 10, json!({})),
            pin(
                "example.setup",
                "driver-installer",
                10,
                json!({ "format": "exe" })
            ),
            pin(
                "example.image",
                "container-image",
                10,
                json!({
                    "urls": null, "image": "registry.example.org/example@sha256:0"
                })
            ),
        ])
    }

    fn definition(id: &str, more: Value) -> Value {
        let mut service = json!({
            "id": id,
            "lifecycle": "managed",
            "exec": {
                "bin": "{engine_dir}/example-server.exe",
                "args": [
                    "--listen-on", "{port}", "--weights", "{model_path}", "--name", "{model_name}",
                    "--window", "{context}", "--lanes", "{sequences}", "--workers", "{threads}",
                    "--manner", "{mode}", { "if": "verbose", "then": "--chatty" }
                ],
                "env": { "EXAMPLE_KEY": "{upstream_key}", "EXAMPLE_DIR": "{engine_dir}" }
            },
            "ready": [{ "http": { "method": "GET", "path": "/ready" },
                        "expect": { "status": 200 }, "timeout_s": 900 }],
            "proof": [{ "http": { "method": "POST", "path": "/turn",
                                  "body_ref": "files/engines/example/proof.json" },
                        "expect": { "status": 200 }, "timeout_s": 600 }],
            "stop": { "signal": "term", "grace_s": 10 },
            "restart": { "policy": "on-failure", "max_in_10_min": 3 },
            "memory_claim": "planner",
            "hardening": { "self_update": "off" },
            "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
        });
        for (key, value) in more.as_object().unwrap() {
            if value.is_null() {
                service.as_object_mut().unwrap().remove(key);
            } else {
                service[key] = value.clone();
            }
        }
        json!({ "engine": "engine.example", "service": service })
    }

    /// An `exec` told its settings file as `file`, with `text` before the secret in it.
    fn settings_file(file: &str, text: &str) -> Value {
        json!({
            "bin": "{engine_dir}/example-server.exe",
            "args": ["--listen-on", "{port}", "--window", "{context}", "--lanes", "{sequences}",
                     "--settings", file],
            "key_file": { "text_before": text, "name_ends": ".yaml" }
        })
    }

    pub fn services() -> Value {
        json!([
            definition("example-server", json!({})),
            definition(
                "example-external",
                json!({
                    "lifecycle": "external", "scope": "user", "exec": null
                })
            ),
            definition(
                "example-system",
                json!({
                    "lifecycle": "external", "scope": "system", "exec": null
                })
            ),
            definition(
                "example-unscoped",
                json!({ "lifecycle": "external", "exec": null })
            ),
            // Started without being told how many sequences the plan is for.
            definition(
                "example-quiet",
                json!({
                    "exec": { "bin": "{engine_dir}/example-server.exe",
                              "args": ["--listen-on", "{port}", "--window", "{context}"] },
                    "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
                })
            ),
            // Started without being told anything the plan was computed for.
            definition(
                "example-blind",
                json!({
                    "exec": { "bin": "{engine_dir}/example-server.exe",
                              "args": ["--listen-on", "{port}"] },
                    "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
                })
            ),
            // Told its address as one value: a literal followed by the port (spec F04,
            // D-F04-172).
            definition(
                "example-joined",
                json!({
                    "exec": { "bin": "{engine_dir}/example-server.exe",
                              "args": [{ "prefix": "--listen=127.0.0.1:", "ref": "{port}" },
                                       "--window", "{context}", "--lanes", "{sequences}"],
                              "env": { "EXAMPLE_ADDRESS": { "prefix": "127.0.0.1:", "ref": "{port}" } } },
                    "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
                })
            ),
            // Told a folder of its own that it may write (spec F10, D-F10-122).
            definition(
                "example-keeps-state",
                json!({
                    "exec": { "bin": "{engine_dir}/example-server.exe",
                              "args": ["--listen-on", "{port}", "--window", "{context}",
                                       "--lanes", "{sequences}"],
                              "env": { "EXAMPLE_HOME": "{state_dir}" } },
                    "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
                })
            ),
            // Handed its secret after a prefix, which no definition may do (D-F04-172).
            definition(
                "example-leaky",
                json!({
                    "exec": { "bin": "{engine_dir}/example-server.exe",
                              "args": ["--listen-on", "{port}", "--window", "{context}",
                                       "--lanes", "{sequences}"],
                              "env": { "EXAMPLE_KEY": { "prefix": "key=", "ref": "{upstream_key}" } } }
                })
            ),
            // A container whose shared memory is no size the schema allows (D-F10-124).
            definition(
                "example-no-shared-memory",
                json!({
                    "exec": { "container": { "image": "example.image", "port": 8080, "shm_mib": 0 },
                              "args": ["--window", "{context}", "--lanes", "{sequences}"] },
                    "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
                })
            ),
            // Handed the secret in a settings file (spec F10, D-F10-142), by its path; with a
            // form nothing is told the place of; and with a text of two lines, which is none.
            definition(
                "example-settings-file",
                json!({ "exec": settings_file("{upstream_key_file}", "api-key: ") })
            ),
            definition(
                "example-settings-unnamed",
                json!({ "exec": settings_file("settings.yaml", "api-key: "),
                        "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" } })
            ),
            definition(
                "example-settings-of-two-lines",
                json!({ "exec": settings_file("{upstream_key_file}", "port: 1\napi-key: ") })
            ),
            // A container that states its shared memory (D-F10-124).
            definition(
                "example-shared-memory",
                json!({
                    "exec": { "container": { "image": "example.image", "port": 8080, "shm_mib": 2048 },
                              "args": ["--window", "{context}", "--lanes", "{sequences}"] },
                    "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
                })
            ),
        ])
    }

    pub fn article(batching: &str) -> Value {
        json!({
            "id": "engine.example", "type": "engine", "path": "engines/example/README.md",
            "meta": {
                "id": "engine.example", "type": "engine", "title": "Example",
                "pin": { "build": "b1", "pinned": "2026-11-14" },
                "capabilities": { "batching": batching },
                "config_paths": [
                    { "id": "main", "os": "windows", "path": "~/.example/config.json" }
                ]
            },
            "brief_tokens": 0, "sections": []
        })
    }

    fn provenance() -> Value {
        json!({ "status": "derived",
                "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-14" }] })
    }

    /// `engine.example/install`: fetch, unpack, and prove the program starts.
    pub fn install() -> Value {
        json!({
            "schema": "ever-fire/recipe@1",
            "id": "engine.example/install", "subject": "engine.example", "verb": "install",
            "summary": "Unpack the pinned build and prove it starts.",
            "params": {
                "engine_dir": { "type": "ref", "ref": "fire_path",
                                "default": "engines/example/{pin.build}", "from": "plan" }
            },
            "variants": [{
                "id": "windows", "when": { "fact": "os.family", "eq": "windows" },
                "priority": 50, "provenance": provenance(),
                "steps": [
                    { "id": "get", "kind": "fetch", "artifact": ARCHIVE },
                    { "id": "unpack", "kind": "unpack", "artifact": ARCHIVE, "dest": "{engine_dir}",
                      "note": "Everything goes into one folder." }
                ],
                "verify": [
                    { "id": "about", "kind": "run", "bin": "{engine_dir}/example.exe",
                      "args": ["--about"], "expect": { "exit": 0 } }
                ],
                "on_failure": { "about": [{ "alt": "stop", "do": "abort" }] },
                "rollback": "auto"
            }]
        })
    }

    /// `engine.example/serve`: register and start the service, then ask it.
    pub fn serve() -> Value {
        json!({
            "schema": "ever-fire/recipe@1",
            "id": "engine.example/serve", "subject": "engine.example", "verb": "serve",
            "summary": "Start the server for the planned model.",
            "params": {
                "engine_dir": { "type": "ref", "ref": "fire_path",
                                "default": "engines/example/{pin.build}", "from": "plan" },
                "model_path": { "type": "ref", "ref": "model", "from": "plan" },
                "model_name": { "type": "ref", "ref": "model_id", "from": "plan" },
                "context": { "type": "int", "range": { "min": 256, "max": 1_048_576 },
                             "from": "plan", "fact": "plan.context" },
                "sequences": { "type": "int", "range": { "min": 1, "max": 4 },
                               "from": "plan", "fact": "plan.sequences" },
                "threads": { "type": "int", "range": { "min": 1, "max": 512 },
                             "from": "profile", "fact": "cpu.cores.performance" },
                "verbose": { "type": "bool", "default": false, "from": "user" },
                "mode": { "type": "enum", "values": ["plain", "careful"], "default": "plain",
                          "from": "brain" }
            },
            "variants": [{
                "id": "windows", "when": { "fact": "os.family", "eq": "windows" },
                "priority": 50, "provenance": provenance(),
                "steps": [
                    { "id": "register", "kind": "service", "op": "register",
                      "service": "example-server" },
                    { "id": "start", "kind": "service", "op": "start",
                      "service": "example-server" }
                ],
                "verify": [
                    { "id": "applied", "kind": "http_check", "service": "example-server",
                      "request": { "method": "GET", "path": "/settings" },
                      "expect": { "status": 200, "json": { "path": "window", "gte": "{context}" } } }
                ],
                "on_failure": {
                    "start": [
                        { "alt": "fewer", "do": "retry", "with": { "threads": "half" } },
                        { "alt": "one-less", "do": "retry", "with": { "threads": "minus_1" },
                          "when": { "fact": "cpu.cores.logical", "gt": 2 } },
                        { "alt": "stop", "do": "abort" }
                    ],
                    "applied": [{ "alt": "pass", "do": "skip" }]
                },
                "rollback": "auto"
            }]
        })
    }

    /// The index entry of a recipe, with `class` stated for the recipe and for every variant
    /// but those `stated` names with a class of their own.
    pub fn entry_stating(recipe: &Value, class: &str, stated: &[(&str, &str)]) -> Value {
        let variants: Vec<Value> = recipe["variants"]
            .as_array()
            .unwrap()
            .iter()
            .map(|variant| {
                let own = stated
                    .iter()
                    .find(|(id, _)| variant["id"] == *id)
                    .map_or(class, |(_, class)| class);
                json!({ "id": variant["id"], "safety": own, "consent": [],
                        "second_reviewer": false, "downloads": [], "download_bytes": 0 })
            })
            .collect();
        json!({ "path": "engines/example/recipes/x.yaml", "recipe": recipe, "safety": class,
                "consent": [], "variants": variants })
    }

    /// The index entry of a recipe, with `class` stated for the recipe and for every variant.
    pub fn entry(recipe: &Value, class: &str) -> Value {
        entry_stating(recipe, class, &[])
    }

    /// The recipe as Fire reads it out of an index entry.
    pub fn typed(recipe: &Value) -> Recipe {
        let entry: RecipeEntry = serde_json::from_value(entry(recipe, "S1")).unwrap();
        read(&entry).unwrap_or_else(|finding| panic!("the made-up recipe reads: {finding}"))
    }

    fn index(name: IndexName, items: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "schema": "ever-fire/kb@1", "index": name.as_str(), "items": items
        }))
        .unwrap()
    }

    /// The size at or above which the compiled release's own policy calls a download large.
    pub fn large_download(release: &Release) -> u64 {
        fire_types::kb::ThresholdsPolicy::from_open(release.policy().thresholds.as_ref().unwrap())
            .unwrap()
            .large_download_bytes
            .expect("the compiled release states the size")
    }

    /// The files of a release that carries the made-up subject and the recipes of `entries`.
    /// Every other index is the compiled release's own.
    pub fn files(entries: Vec<Value>, batching: &str) -> BTreeMap<String, Vec<u8>> {
        let mut files = compiled_files();
        let large = large_download(&release_of(&files));
        files.insert(
            IndexName::Recipes.bundle_path(),
            index(IndexName::Recipes, Value::Array(entries)),
        );
        files.insert(
            IndexName::Artifacts.bundle_path(),
            index(IndexName::Artifacts, pins(large)),
        );
        files.insert(
            IndexName::Services.bundle_path(),
            index(IndexName::Services, services()),
        );
        files.insert(
            IndexName::Articles.bundle_path(),
            serde_json::to_vec(&json!({
                "schema": "ever-fire/kb@1", "index": "articles",
                "token_estimator": "chars-div-4", "items": [article(batching)]
            }))
            .unwrap(),
        );
        files.insert(
            "files/engines/example/proof.json".to_owned(),
            b"{}".to_vec(),
        );
        files.insert(
            "files/engines/example/config.tmpl".to_owned(),
            b"{{ \"dir\": \"{engine_dir}\", \"workers\": {threads} }}".to_vec(),
        );
        // A form's field read from a file (D-F04-167): text with braces, and bytes that are not.
        files.insert(PROMPT_FILE.to_owned(), PROMPT.as_bytes().to_vec());
        files.insert(NOT_TEXT_FILE.to_owned(), NOT_TEXT.to_vec());
        files
    }

    /// A file of the release a form sends as a plain field, and its text: braces, quotes and a
    /// line break, all lower case, which no literal of a recipe may hold (D-F04-167).
    pub const PROMPT_FILE: &str = "files/engines/example/proof/prompt.txt";
    pub const PROMPT: &str = "make the square green <args>{\"steps\":{\"n\":1}}</args>
{context}";
    /// A file of the release that is not UTF-8 text.
    pub const NOT_TEXT_FILE: &str = "files/engines/example/proof/not-text.txt";
    pub const NOT_TEXT: &[u8] = &[0x66, 0xff, 0xfe, 0x67];

    /// A release that carries the made-up subject and `recipes`, each with the class its
    /// index states.
    pub fn release(recipes: &[(Value, &str)]) -> Arc<Release> {
        let entries = recipes
            .iter()
            .map(|(recipe, class)| entry(recipe, class))
            .collect();
        release_of(&files(entries, "slots"))
    }

    /// A machine nobody recorded: the facts the made-up recipes read, and no others.
    pub fn machine() -> JsonFacts {
        JsonFacts::new(json!({
            "os": { "family": "windows", "arch": "x86_64" },
            "cpu": { "cores": { "performance": 4, "logical": 8 } },
            "network": { "metered": false },
            "plan": { "context": 8192, "sequences": 1 }
        }))
    }
}

/// A zip archive of `entries`, each stored as it is, made as a system without file modes
/// makes one: nothing in it says which file is a program.
pub fn zip_stored(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let short = |number: usize| u16::try_from(number).unwrap().to_le_bytes();
    let long = |number: usize| u32::try_from(number).unwrap().to_le_bytes();
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, bytes) in entries {
        let mut checksum = flate2::Crc::new();
        checksum.update(bytes);
        let (checksum, offset) = (checksum.sum().to_le_bytes(), long(out.len()));
        // The record before the entry's bytes.
        out.extend(0x0403_4b50_u32.to_le_bytes());
        out.extend(short(20)); // the version needed to read it
        out.extend(short(0)); // no flags
        out.extend(short(0)); // stored
        out.extend(long(0)); // no time, no date
        out.extend(checksum);
        out.extend(long(bytes.len()));
        out.extend(long(bytes.len()));
        out.extend(short(name.len()));
        out.extend(short(0)); // nothing extra
        out.extend(name.as_bytes());
        out.extend(*bytes);
        // Its entry in the directory.
        directory.extend(0x0201_4b50_u32.to_le_bytes());
        directory.extend(short(20)); // made by: a system that states no mode
        directory.extend(short(20));
        directory.extend(short(0));
        directory.extend(short(0));
        directory.extend(long(0));
        directory.extend(checksum);
        directory.extend(long(bytes.len()));
        directory.extend(long(bytes.len()));
        directory.extend(short(name.len()));
        directory.extend(short(0)); // nothing extra
        directory.extend(short(0)); // no comment
        directory.extend(short(0)); // one part
        directory.extend(short(0)); // nothing said about the file
        directory.extend(long(0)); // no mode
        directory.extend(offset);
        directory.extend(name.as_bytes());
    }
    let (start, length) = (long(out.len()), long(directory.len()));
    out.extend(directory);
    // The record that ends the archive.
    out.extend(0x0605_4b50_u32.to_le_bytes());
    out.extend(short(0));
    out.extend(short(0));
    out.extend(short(entries.len()));
    out.extend(short(entries.len()));
    out.extend(length);
    out.extend(start);
    out.extend(short(0));
    out
}

/// Where a test writes a report for a person, when a variable names a file for it: only a
/// path stated in full, in a folder that exists. A variable that is set and empty, or that
/// names a file by itself, would write beside the crate, where a report is taken for a file
/// of the repository.
#[allow(dead_code)]
pub fn report_to(variable: &str) -> Option<PathBuf> {
    std::env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.parent().is_some_and(std::path::Path::is_dir))
}
