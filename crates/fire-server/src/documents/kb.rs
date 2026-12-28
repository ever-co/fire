// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/kb`: where the knowledge base stands (spec F12, D-F12-22).
//!
//! The document `fire kb status --json` prints: the knowledge-base client's own `Status`, from
//! the same call. Like the command, it is a refusal — `kb_not_synced` — when nothing has ever
//! been accepted, because a status of nothing is not a status a client can plan with.

use fire_kb::{Kb, KbError, KbPosture};

use crate::error::{ApiError, Reason};
use crate::route::Reader;
use crate::view::{ReadView, unix_now};

/// A failure of the knowledge-base client, as the command line reports it on this build.
///
/// The class and the reason are the error's; the sentence is the knowledge-base client's own for
/// the channel this build was made for (`KbError::sentence_on`), which is where the command line
/// takes it from too. One place writes it, so a refusal reads the same in a terminal and here.
pub(crate) fn kb_error(view: &ReadView, error: KbError) -> ApiError {
    let sentence = error.sentence_on(view.build().channel);
    ApiError::from(error).with_message(sentence)
}

/// Reads the status of the knowledge base in the state root. Never writes.
pub fn kb(view: &ReadView) -> Result<fire_kb::Status, ApiError> {
    let kb = Kb::open(view.root()).map_err(|error| kb_error(view, error))?;
    let status = kb.status(unix_now());
    if status.posture == KbPosture::None {
        return Err(kb_error(view, KbError::NotSynced));
    }
    Ok(status)
}

/// The most characters `?search=` may hold.
const SEARCH_MAX: usize = 200;
/// The most lines `?limit=` may ask for.
const LIMIT_MAX: usize = 1000;

/// `GET /fire/v1/catalog/untested?search=&limit=` (spec F12, D-F12-145): the release's tier of
/// model candidates listed as `fire models --untested` lists it, from the disk. A reading route
/// fetches nothing: a tier not on this machine is `kb_not_synced` with `CANDIDATES_NOT_FETCHED`.
///
/// `search` is words of a hub repository's name, separated by `+` or `%20`; `/` may be sent as
/// `%2F`. Nothing else is decoded.
pub(crate) fn untested(
    view: &ReadView,
    query: Option<&str>,
) -> Result<fire_kb::candidates::Listing, ApiError> {
    let query = query.map(|query| {
        query
            .replace("%20", "+")
            .replace("%2F", "/")
            .replace("%2f", "/")
    });
    let pairs = crate::documents::telemetry::query_pairs(query.as_deref(), &["search", "limit"])?;
    let search = pairs
        .get("search")
        .map(|words| words.replace('+', " "))
        .unwrap_or_default();
    if search.len() > SEARCH_MAX
        || !search.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '/' | ' ')
        })
    {
        return Err(ApiError::refused(Reason::QueryInvalid));
    }
    let limit = match pairs.get("limit") {
        None => fire_kb::candidates::LISTED,
        Some(limit) => {
            // Digits only, no leading zero: `+5` and `0005` are not how the pattern writes one.
            let written = !limit.is_empty()
                && !limit.starts_with('0')
                && limit.bytes().all(|byte| byte.is_ascii_digit());
            written
                .then(|| limit.parse::<usize>().ok())
                .flatten()
                .filter(|limit| (1..=LIMIT_MAX).contains(limit))
                .ok_or_else(|| ApiError::refused(Reason::QueryInvalid))?
        }
    };
    let kb = Kb::open(view.root()).map_err(|error| kb_error(view, error))?;
    kb.candidates()
        .and_then(|tier| tier.list(&search, limit))
        .map_err(|error| kb_error(view, error))
}

/// The query of `GET /fire/v1/catalog/untested`, as the OpenAPI document lists it.
pub(crate) fn untested_parameters(_: &mut schemars::SchemaGenerator) -> serde_json::Value {
    serde_json::json!([
        {
            "name": "search",
            "in": "query",
            "required": false,
            "description": "Words a candidate's repository, or the one it was made from, holds \
                            every one of, in any letter case; separated by `+` or `%20`. Absent: \
                            every candidate.",
            "schema": { "type": "string", "pattern": "^([A-Za-z0-9._/-]|%2[Ff]|%20|[+]){1,200}$" }
        },
        {
            "name": "limit",
            "in": "query",
            "required": false,
            "description": "How many candidates, the most downloaded first: 1 to 1000. Absent: 20.",
            "schema": { "type": "string", "pattern": "^([1-9][0-9]{0,2}|1000)$" }
        }
    ])
}

/// The reader behind `GET /fire/v1/kb`.
pub(crate) struct KbReader;

impl Reader for KbReader {
    type Document = fire_kb::Status;

    fn read(&self, view: &ReadView) -> Result<fire_kb::Status, ApiError> {
        kb(view)
    }
}
