// SPDX-License-Identifier: Apache-2.0
//! The contract points of the unverified tier (spec F01, §8; spec F03, §12.4): the manifest's
//! `candidates` block and a line of `candidates/hub/<xx>.jsonl`, as the knowledge base's
//! `manifest.schema.json` and `candidate.schema.json` state them.
//!
//! Both shapes are closed there, so each object is compared whole, in both directions.

use super::schema_recipes::ObjectRow;

/// The enumerations: the name here, the file, the pointer, the members.
pub(super) const ENUMERATIONS: [(&str, &str, &str, &[&str]); 6] = [
    // The words the tier writes, which `CandidateLine::check` holds a line to (spec F01,
    // D-F01-61): the type of each is the knowledge base's wider vocabulary.
    (
        "a candidate's slot",
        "candidate.schema.json",
        "/properties/slot/enum",
        &["text", "embeddings"],
    ),
    (
        "a candidate build's format",
        "candidate.schema.json",
        "/properties/builds/items/properties/format/enum",
        &["gguf", "safetensors", "mlx"],
    ),
    (
        "ArchiveKind",
        "manifest.schema.json",
        "/properties/candidates/properties/archives/items/properties/kind/enum",
        &["file", "folder"],
    ),
    (
        "LicenceBy",
        "candidate.schema.json",
        "/properties/licence/properties/by/enum",
        &["base", "architecture"],
    ),
    (
        "Commercial (a candidate's licence)",
        "candidate.schema.json",
        "/properties/licence/properties/commercial/enum",
        &["yes", "no", "limited"],
    ),
    // `false` is the third member, and is no word: the comparison reads the words.
    (
        "Gated (its words)",
        "candidate.schema.json",
        "/properties/gated/enum",
        &["auto", "manual"],
    ),
];

/// The closed objects: the name here, the file, the pointer, what is required, every property.
pub(super) const OBJECTS: [ObjectRow; 7] = [
    (
        "CandidatesBlock",
        "manifest.schema.json",
        "/properties/candidates",
        &["schema", "read", "count", "builds", "url", "archives"],
        &[
            "schema", "read", "count", "builds", "url", "claim", "archives",
        ],
    ),
    (
        "CandidatesArchive",
        "manifest.schema.json",
        "/properties/candidates/properties/archives/items",
        &["name", "sha256", "bytes", "unpacked_bytes", "from", "to"],
        &[
            "name",
            "sha256",
            "bytes",
            "unpacked_bytes",
            "from",
            "to",
            "kind",
        ],
    ),
    (
        "CandidateLine",
        "candidate.schema.json",
        "",
        &[
            "repo",
            "revision",
            "slot",
            "licence",
            "gated",
            "popularity",
            "builds",
        ],
        &[
            "repo",
            "revision",
            "slot",
            "licence",
            "gated",
            "popularity",
            "builds",
            "base",
            "like",
            "architecture",
            "params",
            "context",
            "arch",
        ],
    ),
    (
        "CandidateLicence",
        "candidate.schema.json",
        "/properties/licence",
        &["tag", "spdx", "class", "commercial", "restricted"],
        &[
            "tag",
            "name",
            "spdx",
            "class",
            "commercial",
            "restricted",
            "says",
            "by",
            "model_licence",
        ],
    ),
    (
        "CandidateBuild",
        "candidate.schema.json",
        "/properties/builds/items",
        &["format", "quant", "file", "bytes", "sha256"],
        &["format", "quant", "file", "bytes", "sha256", "folder"],
    ),
    (
        "CandidateFolderFile",
        "candidate.schema.json",
        "/properties/builds/items/properties/folder/items",
        &["path", "bytes", "sha256"],
        &["path", "bytes", "sha256"],
    ),
    (
        "CandidateArch",
        "candidate.schema.json",
        "/properties/arch",
        &["layers"],
        &["layers", "kv_heads", "head_dim", "vocab"],
    ),
];

/// The patterns: the name here, the file, the pointer, the pattern.
pub(super) const PATTERNS: [(&str, &str, &str, &str); 6] = [
    (
        "a candidate's repository",
        "candidate.schema.json",
        "/properties/repo/pattern",
        crate::kb::candidate::REPO_PATTERN,
    ),
    (
        "a candidate's revision",
        "candidate.schema.json",
        "/properties/revision/pattern",
        crate::kb::candidate::REVISION_PATTERN,
    ),
    (
        "a build's file",
        "candidate.schema.json",
        "/properties/builds/items/properties/file/pattern",
        crate::kb::candidate::FILE_PATTERN,
    ),
    (
        "a build's label",
        "candidate.schema.json",
        "/properties/builds/items/properties/quant/pattern",
        crate::kb::candidate::QUANT_PATTERN,
    ),
    (
        "a licence tag of the hub",
        "candidate.schema.json",
        "/$defs/licence_tag/pattern",
        crate::kb::candidate::LICENCE_TAG_PATTERN,
    ),
    (
        "a candidates archive's name",
        "manifest.schema.json",
        "/properties/candidates/properties/archives/items/properties/name/pattern",
        crate::kb::candidate::ARCHIVE_NAME_PATTERN,
    ),
];
