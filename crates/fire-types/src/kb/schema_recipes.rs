// SPDX-License-Identifier: Apache-2.0
//! The contract points of the shapes the first path is carried out from: the recipe, the
//! service definition and the adapter (spec F04, D-F04-5; spec F10, D-F10-9).
//!
//! These types are **closed**: an object refuses a field it does not name. So beside the
//! enumerations, the required lists and the patterns, each object's whole set of properties is
//! a contract point, compared for equality in both directions. A property the knowledge base
//! adds and this crate does not name would make this Fire refuse a valid recipe; one this crate
//! names and the knowledge base does not state would never be written. Either is a failure
//! here before it is a failure on a machine.
//!
//! [`super::schema::contract_points`] chains these tables after its own.

/// Enumerations: the name in this crate, the file in `schema/1/`, the JSON pointer, the members.
pub(super) const ENUMERATIONS: [(&str, &str, &str, &[&str]); 44] = [
    // -- the recipe --
    (
        "Verb",
        "common.schema.json",
        "/$defs/verb/enum",
        &[
            "install",
            "adopt",
            "configure",
            "serve",
            "verify",
            "benchmark",
            "tune",
            "update",
            "uninstall",
            "rollback",
        ],
    ),
    (
        "ParamType",
        "recipe.schema.json",
        "/$defs/param/properties/type/enum",
        &["enum", "int", "bool", "ref"],
    ),
    (
        "RefKind",
        "recipe.schema.json",
        "/$defs/param/properties/ref/enum",
        &[
            "fire_path",
            "artifact",
            "service",
            "model",
            "model_id",
            "port",
            "model_part",
            "model_folder",
        ],
    ),
    (
        "ParamSource",
        "recipe.schema.json",
        "/$defs/param/properties/from/enum",
        &["plan", "profile", "brain", "user"],
    ),
    (
        "BuiltinRef",
        "recipe.schema.json",
        "/$defs/builtin_ref/enum",
        &["{pin.build}", "{pin.version}"],
    ),
    (
        "ProvenanceStatus",
        "recipe.schema.json",
        "/$defs/provenance/properties/status/enum",
        &["verified", "derived"],
    ),
    (
        "AltDo",
        "recipe.schema.json",
        "/$defs/alternative/properties/do/enum",
        &["retry", "switch_variant", "skip", "amend_plan", "abort"],
    ),
    (
        "StepKind",
        "recipe.schema.json",
        "/$defs/step_kind/enum",
        &[
            "fetch",
            "unpack",
            "link",
            "py_env",
            "container",
            "run",
            "write_file",
            "os_setting",
            "pkg",
            "installer",
            "service",
            "probe",
            "http_check",
            "benchmark",
            "ask",
            "wait",
            "reboot",
        ],
    ),
    (
        "ContainerGpus",
        "recipe.schema.json",
        "/$defs/step_container/properties/run/properties/gpus/enum",
        &["none", "all"],
    ),
    (
        "ContainerDevice",
        "recipe.schema.json",
        "/$defs/step_container/properties/run/properties/devices/items/enum",
        &["dri", "kfd"],
    ),
    (
        "FileFormat",
        "recipe.schema.json",
        "/$defs/step_write_file/properties/format/enum",
        &["json", "yaml", "toml", "ini", "env", "text"],
    ),
    (
        "OsSetting",
        "recipe.schema.json",
        "/$defs/step_os_setting/properties/setting/enum",
        &[
            "user_env",
            "systemd_dropin",
            "sysctl",
            "kernel_module_option",
            "boot_param",
            "group_member",
            "registry_value",
            "launchd_env",
            "power_plan",
            "linger",
        ],
    ),
    (
        "RebootUntil",
        "recipe.schema.json",
        "/$defs/step_reboot/properties/until/enum",
        &["boot", "sign_in"],
    ),
    (
        "RegistryHive",
        "recipe.schema.json",
        "/$defs/step_os_setting/properties/hive/enum",
        &["hkcu", "hklm"],
    ),
    (
        "PkgManager",
        "recipe.schema.json",
        "/$defs/step_pkg/properties/manager/enum",
        &["apt", "dnf", "pacman", "zypper", "brew", "winget"],
    ),
    (
        "ServiceOp",
        "recipe.schema.json",
        "/$defs/step_service/properties/op/enum",
        &["register", "start", "stop", "restart", "unregister"],
    ),
    (
        "ProbeFacet",
        "recipe.schema.json",
        "/$defs/step_probe/properties/facet/enum",
        &[
            "os",
            "cpu",
            "memory",
            "gpus",
            "storage",
            "power",
            "network",
            "engines",
            "model_stores",
            "measurements",
        ],
    ),
    (
        "CaptureType",
        "recipe.schema.json",
        "/$defs/run_expect/properties/capture/additionalProperties/properties/type/enum",
        &["count", "first", "present"],
    ),
    (
        "HttpMethod",
        "recipe.schema.json",
        "/$defs/http_request/properties/method/enum",
        &["GET", "HEAD", "POST"],
    ),
    // -- the service definition --
    (
        "HttpMethod (a service's probe)",
        "service.schema.json",
        "/$defs/probe/properties/http/properties/method/enum",
        &["GET", "HEAD", "POST"],
    ),
    (
        "Lifecycle",
        "service.schema.json",
        "/properties/service/properties/lifecycle/enum",
        &["managed", "external"],
    ),
    (
        "ServiceScope",
        "service.schema.json",
        "/properties/service/properties/scope/enum",
        &["user", "system"],
    ),
    (
        "StopSignal",
        "service.schema.json",
        "/properties/service/properties/stop/properties/signal/enum",
        &["term", "int", "kill"],
    ),
    (
        "RestartMode",
        "service.schema.json",
        "/properties/service/properties/restart/properties/policy/enum",
        &["never", "on-failure"],
    ),
    (
        "MemoryClaimMode",
        "service.schema.json",
        "/properties/service/properties/memory_claim/enum",
        &["planner", "none"],
    ),
    (
        "UpstreamAuth",
        "service.schema.json",
        "/properties/service/properties/api/properties/auth/enum",
        &["none", "bearer"],
    ),
    (
        "DeviceOrder",
        "service.schema.json",
        "/$defs/device_select/properties/order/enum",
        &["loader", "runtime", "platform", "single"],
    ),
    (
        "DeviceIdentifier",
        "service.schema.json",
        "/$defs/device_select/properties/identifier/enum",
        &["uuid", "vulkan_index", "none"],
    ),
    (
        "ServiceRef",
        "service.schema.json",
        "/$defs/service_ref/enum",
        &[
            "{port}",
            "{upstream_key}",
            "{upstream_key_file}",
            "{state_dir}",
        ],
    ),
    (
        "Switch",
        "article-engine.schema.json",
        "/$defs/hardening/properties/self_update/enum",
        &["on", "off"],
    ),
    (
        "Switch (usage statistics)",
        "article-engine.schema.json",
        "/$defs/hardening/properties/usage_stats/enum",
        &["on", "off"],
    ),
    (
        "Switch (cloud features)",
        "article-engine.schema.json",
        "/$defs/hardening/properties/cloud_features/enum",
        &["on", "off"],
    ),
    (
        "NetworkUse",
        "article-engine.schema.json",
        "/$defs/hardening/properties/network/enum",
        &["none", "loopback", "any"],
    ),
    // -- the adapter --
    (
        "AdapterKind",
        "adapter.schema.json",
        "/$defs/adapter_kind/enum",
        &["passthrough", "rewrite", "submit_poll_fetch", "ws_proxy"],
    ),
    (
        "Route",
        "adapter.schema.json",
        "/$defs/route/enum",
        &[
            "chat",
            "completions",
            "responses",
            "messages",
            "embeddings",
            "rerank",
            "audio_transcriptions",
            "audio_translations",
            "audio_speech",
            "images_generations",
            "images_edits",
            "videos",
            "realtime",
            "models",
        ],
    ),
    (
        "RequestPre",
        "adapter.schema.json",
        "/properties/adapter/properties/request_pre/items/enum",
        &["audio_to_wav_16k", "image_to_png", "strip_unknown_fields"],
    ),
    (
        "ResponseFill",
        "adapter.schema.json",
        "/properties/adapter/properties/response_fill/items/enum",
        &["srt", "vtt", "text", "verbose_json", "b64_json", "usage"],
    ),
    // -- the benchmark profile and the result row (spec F06, D-F06-33) --
    (
        "TestKind",
        "result-row.schema.json",
        "/$defs/test_kind/enum",
        &[
            "pp",
            "tg",
            "ttft",
            "load",
            "asr_rtf",
            "tts_rtf",
            "tts_ttfa_ms",
            "img_s",
            "vid_s",
            "emb_tps",
            "tg_streams",
        ],
    ),
    (
        "RowSource",
        "result-row.schema.json",
        "/properties/source/enum",
        &["ours", "user-shared", "public"],
    ),
    (
        "RowMemoryType",
        "machine-profile.schema.json",
        "/$defs/memory_type/enum",
        &[
            "ddr4", "ddr5", "lpddr4x", "lpddr5", "lpddr5x", "gddr6", "hbm", "unified", "unknown",
        ],
    ),
    (
        "RowStorageBus",
        "machine-profile.schema.json",
        "/$defs/storage_bus/enum",
        &["nvme", "sata", "usb", "network", "emmc", "unknown"],
    ),
    (
        "PromptSizing",
        "result-row.schema.json",
        "/properties/measurements/items/properties/prompt_sizing/enum",
        &["estimate", "engine"],
    ),
    (
        "EstimateLevel",
        "result-row.schema.json",
        "/properties/estimate_at_time/properties/level/enum",
        &["prior", "class", "exact", "calibrated"],
    ),
    (
        "MemoryPool",
        "result-row.schema.json",
        "/properties/coefficients/properties/pool/enum",
        &["vram", "unified", "ram"],
    ),
];

/// One closed object: the name in this crate, the file in `schema/1/`, the JSON pointer to the
/// object, what it requires, and every property it has.
pub(super) type ObjectRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

/// Closed objects: the name in this crate, the file, the pointer to the object, what it
/// requires, and every property it has. The pointer is to the object itself; its `required`
/// and its `properties` are read under it.
///
/// A step's own object (`step_<kind>`) does not list `id` and `kind` as required — the schema
/// requires those two of every step in one place, `/$defs/step` — so they are in the required
/// list of `RecipeStep` here and not in the seventeen below.
pub(super) const OBJECTS: [ObjectRow; 54] = [
    // -- the recipe --
    (
        "Recipe",
        "recipe.schema.json",
        "",
        &["schema", "id", "subject", "verb", "summary", "variants"],
        &[
            "schema",
            "id",
            "subject",
            "verb",
            "summary",
            "params",
            "requires",
            "conflicts",
            "variants",
        ],
    ),
    (
        "RecipeParam",
        "recipe.schema.json",
        "/$defs/param",
        &["type", "from"],
        &[
            "type", "values", "range", "ref", "part", "default", "from", "fact", "describe",
        ],
    ),
    (
        "ParamRange",
        "recipe.schema.json",
        "/$defs/param/properties/range",
        &["min", "max"],
        &["min", "max"],
    ),
    (
        "RecipeVariant",
        "recipe.schema.json",
        "/$defs/variant",
        &["id", "when", "priority", "provenance", "steps", "rollback"],
        &[
            "id",
            "when",
            "priority",
            "backend",
            "guards",
            "provenance",
            "steps",
            "verify",
            "on_failure",
            "rollback",
        ],
    ),
    (
        "Provenance",
        "recipe.schema.json",
        "/$defs/provenance",
        &["status"],
        &["status", "verified_on", "derived_from"],
    ),
    (
        "VerifiedOn",
        "recipe.schema.json",
        "/$defs/provenance/properties/verified_on/items",
        &["class", "os", "date", "evidence"],
        &["class", "os", "date", "evidence"],
    ),
    (
        "Alternative",
        "recipe.schema.json",
        "/$defs/alternative",
        &["alt", "do"],
        &["alt", "do", "to", "when", "with"],
    ),
    (
        "RecipeStep",
        "recipe.schema.json",
        "/$defs/step",
        &["id", "kind"],
        &["id", "kind"],
    ),
    (
        "ArgvIf",
        "recipe.schema.json",
        "/$defs/argv/items/anyOf/1",
        &["if", "then"],
        &["if", "then"],
    ),
    // A literal followed by one reference (spec F04, D-F04-172): one definition, named by an
    // argument array and by an environment.
    (
        "Prefixed",
        "recipe.schema.json",
        "/$defs/prefixed",
        &["prefix", "ref"],
        &["prefix", "ref"],
    ),
    // -- one object per step kind --
    (
        "FetchStep",
        "recipe.schema.json",
        "/$defs/step_fetch",
        &["artifact"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "artifact",
        ],
    ),
    (
        "UnpackStep",
        "recipe.schema.json",
        "/$defs/step_unpack",
        &["artifact", "dest"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "artifact",
            "also",
            "also_into",
            "over",
            "drop_top_folder",
            "dest",
        ],
    ),
    (
        "LinkStep",
        "recipe.schema.json",
        "/$defs/step_link",
        &["source", "into"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "source",
            "into",
        ],
    ),
    (
        "PyEnvStep",
        "recipe.schema.json",
        "/$defs/step_py_env",
        &["env", "python", "lock", "tool"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "env",
            "python",
            "lock",
            "tool",
            "interpreter",
            "interpreter_bin",
            "dest",
        ],
    ),
    (
        "ContainerStep",
        "recipe.schema.json",
        "/$defs/step_container",
        &["image", "run"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "image",
            "run",
            "expect",
        ],
    ),
    (
        "RunStep",
        "recipe.schema.json",
        "/$defs/step_run",
        &["bin"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "bin",
            "args",
            "env",
            "timeout_s",
            "expect",
            "keep_as",
        ],
    ),
    (
        "WriteFileStep",
        "recipe.schema.json",
        "/$defs/step_write_file",
        &["template", "format", "dest"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "template",
            "format",
            "params",
            "dest",
        ],
    ),
    (
        "OsSettingStep",
        "recipe.schema.json",
        "/$defs/step_os_setting",
        &["setting", "key"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "setting",
            "key",
            "value",
            "hive",
        ],
    ),
    (
        "PkgStep",
        "recipe.schema.json",
        "/$defs/step_pkg",
        &["manager", "packages"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "manager",
            "packages",
            "repo",
        ],
    ),
    (
        "InstallerStep",
        "recipe.schema.json",
        "/$defs/step_installer",
        &["artifact", "exit_codes"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "artifact",
            "args",
            "exit_codes",
        ],
    ),
    (
        "ServiceStep",
        "recipe.schema.json",
        "/$defs/step_service",
        &["op", "service"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "op",
            "service",
        ],
    ),
    (
        "ProbeStep",
        "recipe.schema.json",
        "/$defs/step_probe",
        &["facet", "expect"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "facet",
            "expect",
        ],
    ),
    (
        "HttpCheckStep",
        "recipe.schema.json",
        "/$defs/step_http_check",
        &["service", "request", "expect"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "service",
            "request",
            "expect",
        ],
    ),
    (
        "BenchmarkStep",
        "recipe.schema.json",
        "/$defs/step_benchmark",
        &["service", "profile"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "service",
            "profile",
            "expect",
        ],
    ),
    (
        "AskStep",
        "recipe.schema.json",
        "/$defs/step_ask",
        &["question"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "question",
            "options",
        ],
    ),
    (
        "WaitStep",
        "recipe.schema.json",
        "/$defs/step_wait",
        &["until", "timeout_s"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "until",
            "timeout_s",
        ],
    ),
    (
        "RebootStep",
        "recipe.schema.json",
        "/$defs/step_reboot",
        &["reason"],
        &[
            "id",
            "kind",
            "irreversible",
            "note",
            "why_elevated",
            "reason",
            "until",
        ],
    ),
    // -- the parts of a step --
    (
        "ContainerRun",
        "recipe.schema.json",
        "/$defs/step_container/properties/run",
        &[],
        &[
            "args", "gpus", "remove", "ports", "volumes", "devices", "env",
        ],
    ),
    (
        "ContainerPort",
        "recipe.schema.json",
        "/$defs/step_container/properties/run/properties/ports/items",
        &["host", "container"],
        &["host", "container"],
    ),
    (
        "ContainerVolume",
        "recipe.schema.json",
        "/$defs/step_container/properties/run/properties/volumes/items",
        &["source", "target"],
        &["source", "target", "read_only"],
    ),
    (
        "ConfigDest",
        "recipe.schema.json",
        "/$defs/step_write_file/properties/dest/anyOf/1",
        &["config"],
        &["config"],
    ),
    (
        "Package",
        "recipe.schema.json",
        "/$defs/step_pkg/properties/packages/items",
        &["name", "version"],
        &["name", "version"],
    ),
    (
        "ExitCodes",
        "article-driver.schema.json",
        "/$defs/exit_codes",
        &["ok"],
        &["ok", "reboot_required", "retry"],
    ),
    (
        "BenchExpect",
        "recipe.schema.json",
        "/$defs/step_benchmark/properties/expect",
        &["metric"],
        &["metric", "gte", "lte"],
    ),
    (
        "RunExpect",
        "recipe.schema.json",
        "/$defs/run_expect",
        &["exit"],
        &["exit", "capture", "assert"],
    ),
    (
        "Capture",
        "recipe.schema.json",
        "/$defs/run_expect/properties/capture/additionalProperties",
        &["matches", "type"],
        &["matches", "type"],
    ),
    (
        "RunAssert",
        "recipe.schema.json",
        "/$defs/run_expect/properties/assert",
        &["captured"],
        &["captured", "eq", "gte", "gt", "lte", "lt"],
    ),
    (
        "HttpRequest",
        "recipe.schema.json",
        "/$defs/http_request",
        &["method", "path"],
        &["method", "path", "body_ref", "multipart"],
    ),
    (
        "MultipartArtifact",
        "recipe.schema.json",
        "/$defs/http_request/properties/multipart/additionalProperties/anyOf/1",
        &["artifact"],
        &["artifact"],
    ),
    (
        "MultipartText",
        "recipe.schema.json",
        "/$defs/http_request/properties/multipart/additionalProperties/anyOf/2",
        &["text_ref"],
        &["text_ref"],
    ),
    (
        "HttpExpect",
        "recipe.schema.json",
        "/$defs/http_expect",
        &["status"],
        &["status", "json", "body"],
    ),
    (
        "BodyExpect",
        "recipe.schema.json",
        "/$defs/http_expect/properties/body",
        &["content_type", "min_bytes"],
        &["content_type", "min_bytes"],
    ),
    (
        "JsonExpect",
        "recipe.schema.json",
        "/$defs/http_expect/properties/json",
        &["path"],
        &[
            "path",
            "non_empty",
            "eq",
            "gte",
            "lte",
            "contains_any",
            "or_paths",
        ],
    ),
    // -- the service definition --
    (
        "ServiceDefinition",
        "service.schema.json",
        "/properties/service",
        &["id", "lifecycle", "ready"],
        &[
            "id",
            "lifecycle",
            "scope",
            "exec",
            "ready",
            "proof",
            "stop",
            "restart",
            "memory_claim",
            "hardening",
            "api",
            "devices",
        ],
    ),
    (
        "DeviceSelect",
        "service.schema.json",
        "/$defs/device_select",
        &["order"],
        &["order", "identifier", "env"],
    ),
    (
        "ServiceExec",
        "service.schema.json",
        "/properties/service/properties/exec",
        // Exactly one of `bin` and `container`: a `oneOf`, so the object itself requires none.
        &[],
        &["bin", "container", "args", "env", "key_file"],
    ),
    (
        "KeyFile",
        "service.schema.json",
        "/properties/service/properties/exec/properties/key_file",
        &["text_before", "name_ends"],
        &["text_before", "name_ends"],
    ),
    (
        "ContainerExec",
        "service.schema.json",
        "/properties/service/properties/exec/properties/container",
        &["image", "port"],
        &["image", "port", "gpus", "shm_mib"],
    ),
    (
        "PerSystem",
        "service.schema.json",
        "/properties/service/properties/exec/properties/bin/oneOf/1",
        &[],
        &["windows", "linux", "macos"],
    ),
    (
        "StopPolicy",
        "service.schema.json",
        "/properties/service/properties/stop",
        &["signal", "grace_s"],
        &["signal", "grace_s"],
    ),
    (
        "RestartPolicy",
        "service.schema.json",
        "/properties/service/properties/restart",
        &["policy"],
        &["policy", "max_in_10_min"],
    ),
    (
        "ServiceApi",
        "service.schema.json",
        "/properties/service/properties/api",
        &["adapter", "routes", "auth"],
        &["adapter", "routes", "auth"],
    ),
    (
        "ServiceProbe",
        "service.schema.json",
        "/$defs/probe",
        &["http", "expect", "timeout_s"],
        &["http", "expect", "timeout_s"],
    ),
    (
        "ProbeHttp",
        "service.schema.json",
        "/$defs/probe/properties/http",
        &["method", "path"],
        &["method", "path", "body_ref", "multipart"],
    ),
];

/// Two more closed objects, in files of their own: the name, the file, the pointer, what it
/// requires, every property.
pub(super) const OBJECTS_ELSEWHERE: [ObjectRow; 24] = [
    (
        "Hardening",
        "article-engine.schema.json",
        "/$defs/hardening",
        &[],
        &["self_update", "usage_stats", "cloud_features", "network"],
    ),
    (
        "AdapterDefinition",
        "adapter.schema.json",
        "/properties/adapter",
        &["kind", "routes"],
        &[
            "kind",
            "routes",
            "path_prefix",
            "request_pre",
            "response_fill",
            "request_map",
            "response_map",
            "workflow",
            "max_sessions",
            "one_model_per_process",
            "why",
            "accepted_fields",
            "media_parts",
            "jobs",
        ],
    ),
    (
        "AdapterJobs",
        "adapter.schema.json",
        "/properties/adapter/properties/jobs",
        &[
            "submit",
            "status",
            "result",
            "id_at",
            "done_when",
            "failed_when",
        ],
        &[
            "submit",
            "status",
            "result",
            "cancel",
            "id_at",
            "result_at",
            "result_param",
            "status_id_at",
            "done_when",
            "failed_when",
            "cancelled_when",
        ],
    ),
    (
        "JobCondition",
        "adapter.schema.json",
        "/$defs/job_condition",
        &["path", "eq"],
        &["path", "eq"],
    ),
    // -- the benchmark profile and the result row (spec F06, D-F06-33) --
    (
        "BenchProfile",
        "bench-profile.schema.json",
        "",
        &[
            "id",
            "slot",
            "tests",
            "repetitions",
            "warmup",
            "sources",
            "reviewed",
        ],
        &[
            "id",
            "slot",
            "inputs",
            "tests",
            "repetitions",
            "warmup",
            "require",
            "request",
            "sources",
            "reviewed",
        ],
    ),
    (
        "BenchInputs",
        "bench-profile.schema.json",
        "/properties/inputs",
        &[],
        &["prompts", "clips"],
    ),
    (
        "BenchTest",
        "bench-profile.schema.json",
        "/properties/tests/items",
        &["test"],
        &["test", "tokens", "depth", "prompt_tokens", "streams"],
    ),
    (
        "ResultRow",
        "result-row.schema.json",
        "",
        &[
            "schema",
            "row_id",
            "submitted",
            "source",
            "licence",
            "hardware",
            "engine",
            "model",
            "measurements",
            "conditions",
            "profile",
        ],
        &[
            "schema",
            "row_id",
            "submitted",
            "source",
            "source_url",
            "licence",
            "hardware",
            "engine",
            "model",
            "placement",
            "measurements",
            "process",
            "estimate_at_time",
            "coefficients",
            "conditions",
            "profile",
        ],
    ),
    (
        "RowHardware",
        "result-row.schema.json",
        "/properties/hardware",
        &["fingerprint", "class", "os", "cpu", "memory", "gpus"],
        &[
            "fingerprint",
            "class",
            "os",
            "cpu",
            "memory",
            "gpus",
            "unified_memory",
            "storage",
        ],
    ),
    (
        "RowOs",
        "result-row.schema.json",
        "/properties/hardware/properties/os",
        &["family", "version"],
        &["family", "version"],
    ),
    (
        "RowCpu",
        "result-row.schema.json",
        "/properties/hardware/properties/cpu",
        &["model", "cores_performance", "cores_efficiency"],
        &["model", "cores_performance", "cores_efficiency", "isa"],
    ),
    (
        "RowMemory",
        "result-row.schema.json",
        "/properties/hardware/properties/memory",
        &["total_gib", "type"],
        &[
            "total_gib",
            "type",
            "configured_mts",
            "measured_bandwidth_gbps",
        ],
    ),
    (
        "RowGpu",
        "result-row.schema.json",
        "/properties/hardware/properties/gpus/items",
        &["vendor", "model", "vram_gib", "driver"],
        &["vendor", "model", "vram_gib", "driver", "pcie"],
    ),
    (
        "RowStorage",
        "result-row.schema.json",
        "/properties/hardware/properties/storage",
        &["bus"],
        &["bus", "seq_read_mbps"],
    ),
    (
        "RowEngine",
        "result-row.schema.json",
        "/properties/engine",
        &["id", "build", "backend"],
        &["id", "build", "backend", "context", "sequences", "flags"],
    ),
    (
        "RowModel",
        "result-row.schema.json",
        "/properties/model",
        &["sha256"],
        &["id", "artifact", "sha256", "hub"],
    ),
    (
        "RowHub",
        "result-row.schema.json",
        "/properties/model/properties/hub",
        &["repo", "revision", "file", "sha256"],
        &["repo", "revision", "file", "sha256"],
    ),
    (
        "RowPlacement",
        "result-row.schema.json",
        "/properties/placement",
        &[],
        &["gpu_bytes", "cpu_bytes", "kv_bytes"],
    ),
    (
        "RowMeasurement",
        "result-row.schema.json",
        "/properties/measurements/items",
        &["test"],
        &[
            "test",
            "tokens",
            "depth",
            "prompt_tokens",
            "tps",
            "std",
            "ms",
            "value",
            "engine_prompt_tokens",
            "engine_completion_tokens",
            "prompt_sizing",
            "in_flight",
            "queued_ms",
            "streams",
        ],
    ),
    (
        "RowProcess",
        "result-row.schema.json",
        "/properties/process",
        &["scope", "source"],
        &[
            "scope",
            "resident_bytes",
            "resident_peak_bytes",
            "private_bytes",
            "source",
        ],
    ),
    (
        "RowEstimate",
        "result-row.schema.json",
        "/properties/estimate_at_time",
        &[],
        &[
            "tg_d0",
            "pp_d0",
            "level",
            "estimator_version",
            "ttft_ms",
            "load_ms",
        ],
    ),
    (
        "RowCoefficients",
        "result-row.schema.json",
        "/properties/coefficients",
        &["estimator_version", "pool"],
        &[
            "estimator_version",
            "pool",
            "achieved_gbps",
            "bandwidth_fraction",
            "pp_reference_tps",
            "priors",
        ],
    ),
    (
        "RowCoefficientPriors",
        "result-row.schema.json",
        "/properties/coefficients/properties/priors",
        &[],
        &["achieved_gbps", "bandwidth_fraction", "pp_reference_tps"],
    ),
    (
        "RowConditions",
        "result-row.schema.json",
        "/properties/conditions",
        &["on_ac", "thermal_throttle"],
        &[
            "on_ac",
            "thermal_throttle",
            "other_gpu_load_percent",
            "cpu_other_percent",
            "memory_available_gib",
            "cpu_busy_percent",
            "logical_processors",
            "load_window_ms",
            "require_held",
            "engines_beside",
            "knobs",
        ],
    ),
];

/// The string shapes both repositories must use the same pattern for.
pub(super) const PATTERNS: [(&str, &str, &str, &str); 10] = [
    (
        "FirePath",
        "recipe.schema.json",
        "/$defs/fire_path/pattern",
        crate::recipe::FIRE_PATH_PATTERN,
    ),
    (
        "Literal",
        "recipe.schema.json",
        "/$defs/literal/pattern",
        crate::recipe::LITERAL_PATTERN,
    ),
    (
        "a parameter's name",
        "recipe.schema.json",
        "/$defs/param_name/pattern",
        crate::recipe::PARAM_NAME_PATTERN,
    ),
    (
        "ParamRef",
        "common.schema.json",
        "/$defs/param_ref/pattern",
        crate::recipe::PARAM_REF_PATTERN,
    ),
    (
        "RowId",
        "result-row.schema.json",
        "/properties/row_id/pattern",
        crate::kb::bench::ROW_ID_PATTERN,
    ),
    (
        "a prior's id",
        "result-row.schema.json",
        "/$defs/prior_id/pattern",
        crate::kb::bench::PRIOR_ID_PATTERN,
    ),
    (
        "FolderPath",
        "recipe.schema.json",
        "/$defs/folder_path/pattern",
        crate::recipe::FOLDER_PATH_PATTERN,
    ),
    (
        "Prefix",
        "recipe.schema.json",
        "/$defs/prefixed/properties/prefix/pattern",
        crate::recipe::PREFIX_PATTERN,
    ),
    (
        "KeyText",
        "service.schema.json",
        "/properties/service/properties/exec/properties/key_file/properties/text_before/pattern",
        crate::recipe::KEY_TEXT_PATTERN,
    ),
    (
        "NameEnding",
        "service.schema.json",
        "/properties/service/properties/exec/properties/key_file/properties/name_ends/pattern",
        crate::recipe::NAME_ENDING_PATTERN,
    ),
];

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::BTreeSet;

    use schemars::{JsonSchema, Schema, schema_for};
    use serde_json::Value;

    use super::*;
    use crate::StepKind;
    use crate::recipe::{
        AltDo, Alternative, ArgvIf, AskStep, BenchExpect, BenchmarkStep, BuiltinRef, Capture,
        CaptureType, ConfigDest, ContainerDevice, ContainerGpus, ContainerPort, ContainerRun,
        ContainerStep, ContainerVolume, ExitCodes, FetchStep, FileFormat, FirePath, FolderPath,
        HttpCheckStep, HttpExpect, HttpMethod, HttpRequest, InstallerStep, JsonExpect, KeyText,
        LinkStep, Literal, MultipartArtifact, MultipartText, NameEnding, OsSetting, OsSettingStep,
        Package, ParamRange, ParamRef, ParamSource, ParamType, PkgManager, PkgStep, Prefix,
        Prefixed, ProbeFacet, ProbeStep, Provenance, ProvenanceStatus, PyEnvStep, RebootStep,
        RebootUntil, Recipe, RecipeParam, RecipeVariant, RefKind, RegistryHive, RunAssert,
        RunExpect, RunStep, ServiceOp, ServiceStep, UnpackStep, Verb, VerifiedOn, WaitStep,
        WriteFileStep,
    };
    use crate::service::{
        AdapterDefinition, AdapterKind, DeviceIdentifier, DeviceOrder, DeviceSelect, Hardening,
        Lifecycle, MemoryClaimMode, NetworkUse, PerSystem, ProbeHttp, RequestPre, ResponseFill,
        RestartMode, RestartPolicy, Route, ServiceApi, ServiceDefinition, ServiceExec,
        ServiceProbe, ServiceRef, ServiceScope, StopPolicy, StopSignal, Switch, UpstreamAuth,
    };

    fn sorted(values: &[&str]) -> Vec<String> {
        let mut out: Vec<String> = values.iter().map(|value| (*value).to_owned()).collect();
        out.sort_unstable();
        out
    }

    /// Every string a generated schema allows for an enumeration.
    fn members_of(schema: &Schema) -> Vec<String> {
        fn walk(value: &Value, out: &mut BTreeSet<String>) {
            match value {
                Value::Object(fields) => {
                    for (key, inner) in fields {
                        match (key.as_str(), inner) {
                            ("const", Value::String(member)) => {
                                out.insert(member.clone());
                            }
                            ("enum", Value::Array(members)) => out.extend(
                                members
                                    .iter()
                                    .filter_map(|member| member.as_str().map(str::to_owned)),
                            ),
                            _ => walk(inner, out),
                        }
                    }
                }
                Value::Array(items) => {
                    for item in items {
                        walk(item, out);
                    }
                }
                _ => {}
            }
        }
        let mut out = BTreeSet::new();
        walk(schema.as_value(), &mut out);
        out.into_iter().collect()
    }

    fn strings_at(schema: &Schema, key: &str) -> Vec<String> {
        let mut out: Vec<String> = match schema.as_value().get(key) {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect(),
            Some(Value::Object(fields)) => fields.keys().cloned().collect(),
            _ => Vec::new(),
        };
        out.sort();
        out
    }

    /// The pattern a string type's generated schema states.
    fn pattern_of<T: JsonSchema>() -> String {
        schema_for!(T).as_value()["pattern"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn enumeration(name: &str) -> Vec<String> {
        ENUMERATIONS
            .iter()
            .find(|(found, ..)| *found == name)
            .map_or_else(
                || panic!("{name} is not in the table"),
                |(.., members)| sorted(members),
            )
    }

    fn object(name: &str) -> (Vec<String>, Vec<String>) {
        OBJECTS
            .iter()
            .chain(OBJECTS_ELSEWHERE.iter())
            .find(|(found, ..)| *found == name)
            .map_or_else(
                || panic!("{name} is not in the table"),
                |(.., required, properties)| (sorted(required), sorted(properties)),
            )
    }

    #[test]
    fn recipe_contract_points_match_generated_schema() {
        // The enumerations: the table and the types cannot drift apart, so a member added to
        // one and not the other fails here before it fails against the knowledge base.
        let enumerations: [(&str, Schema); 35] = [
            ("Verb", schema_for!(Verb)),
            ("ParamType", schema_for!(ParamType)),
            ("RefKind", schema_for!(RefKind)),
            ("ParamSource", schema_for!(ParamSource)),
            ("BuiltinRef", schema_for!(BuiltinRef)),
            ("ProvenanceStatus", schema_for!(ProvenanceStatus)),
            ("AltDo", schema_for!(AltDo)),
            ("StepKind", schema_for!(StepKind)),
            ("ContainerGpus", schema_for!(ContainerGpus)),
            ("ContainerDevice", schema_for!(ContainerDevice)),
            ("FileFormat", schema_for!(FileFormat)),
            ("OsSetting", schema_for!(OsSetting)),
            ("RebootUntil", schema_for!(RebootUntil)),
            ("RegistryHive", schema_for!(RegistryHive)),
            ("PkgManager", schema_for!(PkgManager)),
            ("ServiceOp", schema_for!(ServiceOp)),
            ("ProbeFacet", schema_for!(ProbeFacet)),
            ("CaptureType", schema_for!(CaptureType)),
            ("HttpMethod", schema_for!(HttpMethod)),
            ("HttpMethod (a service's probe)", schema_for!(HttpMethod)),
            ("Lifecycle", schema_for!(Lifecycle)),
            ("ServiceScope", schema_for!(ServiceScope)),
            ("StopSignal", schema_for!(StopSignal)),
            ("RestartMode", schema_for!(RestartMode)),
            ("MemoryClaimMode", schema_for!(MemoryClaimMode)),
            ("UpstreamAuth", schema_for!(UpstreamAuth)),
            ("ServiceRef", schema_for!(ServiceRef)),
            ("DeviceOrder", schema_for!(DeviceOrder)),
            ("DeviceIdentifier", schema_for!(DeviceIdentifier)),
            ("Switch", schema_for!(Switch)),
            ("NetworkUse", schema_for!(NetworkUse)),
            ("AdapterKind", schema_for!(AdapterKind)),
            ("Route", schema_for!(Route)),
            ("RequestPre", schema_for!(RequestPre)),
            ("ResponseFill", schema_for!(ResponseFill)),
        ];
        for (name, schema) in &enumerations {
            assert_eq!(members_of(schema), enumeration(name), "{name}");
        }
        for same in ["Switch (usage statistics)", "Switch (cloud features)"] {
            assert_eq!(
                members_of(&schema_for!(Switch)),
                enumeration(same),
                "{same}"
            );
        }
        // Every enumeration of the table was compared with a type: here, or for the
        // benchmark's three in their own test.
        assert_eq!(
            enumerations.len() + 2 + BENCH_ENUMERATIONS,
            ENUMERATIONS.len()
        );

        // The patterns: each constant is the one its type's schema states.
        assert_eq!(pattern_of::<FirePath>(), PATTERNS[0].3);
        assert_eq!(pattern_of::<Literal>(), PATTERNS[1].3);
        assert_eq!(pattern_of::<ParamRef>(), PATTERNS[3].3);
        assert_eq!(pattern_of::<FolderPath>(), PATTERNS[6].3);
        assert_eq!(pattern_of::<Prefix>(), PATTERNS[7].3);
        assert_eq!(pattern_of::<KeyText>(), PATTERNS[8].3);
        assert_eq!(pattern_of::<NameEnding>(), PATTERNS[9].3);
        // A parameter's name is a map's key and has no type of its own: the reference's
        // pattern is the name's, in braces.
        assert_eq!(
            PATTERNS[3].3,
            format!(r"^\{{{}\}}$", PATTERNS[2].3.trim_matches(['^', '$']))
        );
    }

    /// Each type requires and names exactly what the table says of its object, and is closed.
    fn objects_are_as_tabled(objects: &[(&str, Schema)]) {
        for (name, schema) in objects {
            let (required, properties) = object(name);
            assert_eq!(strings_at(schema, "required"), required, "{name} requires");
            assert_eq!(strings_at(schema, "properties"), properties, "{name} names");
            // Closed: a field the type does not name is refused.
            assert_eq!(
                schema.as_value().get("additionalProperties"),
                Some(&Value::Bool(false)),
                "{name} is not closed"
            );
        }
    }

    /// How many closed objects the recipe's half and the service's half compare.
    const RECIPE_OBJECTS: usize = 25;
    const SERVICE_OBJECTS: usize = 15;
    const STEP_OBJECTS: usize = 17;

    #[test]
    fn service_contract_points_match_generated_schema() {
        let objects: [(&str, Schema); SERVICE_OBJECTS] = [
            ("ServiceDefinition", schema_for!(ServiceDefinition)),
            ("ServiceExec", schema_for!(ServiceExec)),
            ("DeviceSelect", schema_for!(DeviceSelect)),
            ("PerSystem", schema_for!(PerSystem)),
            ("StopPolicy", schema_for!(StopPolicy)),
            ("RestartPolicy", schema_for!(RestartPolicy)),
            ("ServiceApi", schema_for!(ServiceApi)),
            ("ServiceProbe", schema_for!(ServiceProbe)),
            ("ProbeHttp", schema_for!(ProbeHttp)),
            ("Hardening", schema_for!(Hardening)),
            ("AdapterDefinition", schema_for!(AdapterDefinition)),
            ("ContainerExec", schema_for!(crate::service::ContainerExec)),
            ("KeyFile", schema_for!(crate::service::KeyFile)),
            ("AdapterJobs", schema_for!(crate::service::AdapterJobs)),
            ("JobCondition", schema_for!(crate::service::JobCondition)),
        ];
        objects_are_as_tabled(&objects);
        // Every object of the tables is compared with a type by one of the two tests; the one
        // left is the object every step shares, which the steps' test reads.
        assert_eq!(
            RECIPE_OBJECTS + SERVICE_OBJECTS + STEP_OBJECTS + 1 + BENCH_OBJECTS,
            OBJECTS.len() + OBJECTS_ELSEWHERE.len()
        );
    }

    /// How many enumerations and closed objects the benchmark profile and the result row
    /// add to the tables (spec F06, D-F06-33).
    const BENCH_ENUMERATIONS: usize = 7;
    const BENCH_OBJECTS: usize = 20;

    #[test]
    fn bench_contract_points_match_generated_schema() {
        use crate::kb::bench::{
            BenchInputs, BenchProfile, BenchTest, EstimateLevel, PRIOR_ID_PATTERN, PromptSizing,
            ROW_ID_PATTERN, ResultRow, RowCoefficientPriors, RowCoefficients, RowConditions,
            RowCpu, RowEngine, RowEstimate, RowGpu, RowHardware, RowHub, RowMeasurement, RowMemory,
            RowMemoryType, RowModel, RowOs, RowPlacement, RowProcess, RowSource, RowStorage,
            RowStorageBus, TestKind,
        };
        use crate::kb::priors::MemoryPool;
        let enumerations: [(&str, Schema); BENCH_ENUMERATIONS] = [
            ("TestKind", schema_for!(TestKind)),
            ("RowSource", schema_for!(RowSource)),
            ("EstimateLevel", schema_for!(EstimateLevel)),
            ("PromptSizing", schema_for!(PromptSizing)),
            ("RowMemoryType", schema_for!(RowMemoryType)),
            ("RowStorageBus", schema_for!(RowStorageBus)),
            ("MemoryPool", schema_for!(MemoryPool)),
        ];
        for (name, schema) in &enumerations {
            assert_eq!(members_of(schema), enumeration(name), "{name}");
        }
        let objects: [(&str, Schema); BENCH_OBJECTS] = [
            ("BenchProfile", schema_for!(BenchProfile)),
            ("BenchInputs", schema_for!(BenchInputs)),
            ("BenchTest", schema_for!(BenchTest)),
            ("ResultRow", schema_for!(ResultRow)),
            ("RowHardware", schema_for!(RowHardware)),
            ("RowOs", schema_for!(RowOs)),
            ("RowCpu", schema_for!(RowCpu)),
            ("RowMemory", schema_for!(RowMemory)),
            ("RowGpu", schema_for!(RowGpu)),
            ("RowStorage", schema_for!(RowStorage)),
            ("RowEngine", schema_for!(RowEngine)),
            ("RowModel", schema_for!(RowModel)),
            ("RowHub", schema_for!(RowHub)),
            ("RowPlacement", schema_for!(RowPlacement)),
            ("RowMeasurement", schema_for!(RowMeasurement)),
            ("RowProcess", schema_for!(RowProcess)),
            ("RowEstimate", schema_for!(RowEstimate)),
            ("RowCoefficients", schema_for!(RowCoefficients)),
            ("RowCoefficientPriors", schema_for!(RowCoefficientPriors)),
            ("RowConditions", schema_for!(RowConditions)),
        ];
        objects_are_as_tabled(&objects);
        // A row's id and a prior's are strings with no type of their own: their patterns are
        // the table's.
        assert_eq!(PATTERNS[4].3, ROW_ID_PATTERN);
        assert_eq!(PATTERNS[5].3, PRIOR_ID_PATTERN);
    }

    #[test]
    fn every_closed_object_of_a_recipe_requires_and_names_what_the_table_says() {
        let objects: [(&str, Schema); RECIPE_OBJECTS] = [
            ("Recipe", schema_for!(Recipe)),
            ("RecipeParam", schema_for!(RecipeParam)),
            ("ParamRange", schema_for!(ParamRange)),
            ("RecipeVariant", schema_for!(RecipeVariant)),
            ("Provenance", schema_for!(Provenance)),
            ("VerifiedOn", schema_for!(VerifiedOn)),
            ("Alternative", schema_for!(Alternative)),
            ("ArgvIf", schema_for!(ArgvIf)),
            ("Prefixed", schema_for!(Prefixed)),
            ("ContainerRun", schema_for!(ContainerRun)),
            ("ContainerPort", schema_for!(ContainerPort)),
            ("ContainerVolume", schema_for!(ContainerVolume)),
            ("ConfigDest", schema_for!(ConfigDest)),
            ("Package", schema_for!(Package)),
            ("ExitCodes", schema_for!(ExitCodes)),
            ("BenchExpect", schema_for!(BenchExpect)),
            ("RunExpect", schema_for!(RunExpect)),
            ("Capture", schema_for!(Capture)),
            ("RunAssert", schema_for!(RunAssert)),
            ("HttpRequest", schema_for!(HttpRequest)),
            ("MultipartArtifact", schema_for!(MultipartArtifact)),
            ("MultipartText", schema_for!(MultipartText)),
            ("HttpExpect", schema_for!(HttpExpect)),
            ("BodyExpect", schema_for!(crate::recipe::BodyExpect)),
            ("JsonExpect", schema_for!(JsonExpect)),
        ];
        objects_are_as_tabled(&objects);

        // One object per step kind. A step's own object does not carry `kind` — the
        // enumeration's tag does — and requires `id` of itself, where the schema requires
        // `id` and `kind` of every step in one place.
        let steps: [(&str, Schema); STEP_OBJECTS] = [
            ("FetchStep", schema_for!(FetchStep)),
            ("UnpackStep", schema_for!(UnpackStep)),
            ("LinkStep", schema_for!(LinkStep)),
            ("PyEnvStep", schema_for!(PyEnvStep)),
            ("ContainerStep", schema_for!(ContainerStep)),
            ("RunStep", schema_for!(RunStep)),
            ("WriteFileStep", schema_for!(WriteFileStep)),
            ("OsSettingStep", schema_for!(OsSettingStep)),
            ("PkgStep", schema_for!(PkgStep)),
            ("InstallerStep", schema_for!(InstallerStep)),
            ("ServiceStep", schema_for!(ServiceStep)),
            ("ProbeStep", schema_for!(ProbeStep)),
            ("HttpCheckStep", schema_for!(HttpCheckStep)),
            ("BenchmarkStep", schema_for!(BenchmarkStep)),
            ("AskStep", schema_for!(AskStep)),
            ("WaitStep", schema_for!(WaitStep)),
            ("RebootStep", schema_for!(RebootStep)),
        ];
        let (of_every_step, _) = object("RecipeStep");
        assert_eq!(of_every_step, ["id", "kind"]);
        for (name, schema) in &steps {
            let (required, properties) = object(name);
            let mut ours_required = strings_at(schema, "required");
            ours_required.retain(|field| field != "id");
            assert_eq!(ours_required, required, "{name} requires");
            let mut ours_properties = strings_at(schema, "properties");
            ours_properties.push("kind".to_owned());
            ours_properties.sort();
            assert_eq!(ours_properties, properties, "{name} names");
            assert_eq!(
                schema.as_value().get("additionalProperties"),
                Some(&Value::Bool(false)),
                "{name} is not closed"
            );
        }
    }
}
