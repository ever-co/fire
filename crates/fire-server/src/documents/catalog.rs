// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/catalog`: the model catalog of the release in use (spec F12, D-F12-22).
//!
//! The catalog is F05's: `fire_store::catalog` over the release's model entries and artifact
//! pins, which is the call a run makes to read it. This crate adds nothing to it and takes
//! nothing away.
//!
//! After the release's own entries come the builds of the tier a person took on this machine,
//! each file with `untested`: where it is from on the hub and its licence as the tier states it
//! (spec F12, D-F12-144). A curated file never carries it.
//!
//! What it is **not** is the catalog judged for this machine — which model fits, how fast it would
//! be. That is a ranking, it depends on how a run fills in its question to the estimator, and it is
//! served when one function answers that question for the run and for this server alike.

use fire_kb::Kb;
use fire_types::Catalog;

use crate::documents::kb::kb_error;
use crate::error::ApiError;
use crate::route::Reader;
use crate::view::ReadView;

/// Reads the catalog of the release in the state root. `kb_not_synced` when there is none.
pub fn catalog(view: &ReadView) -> Result<Catalog, ApiError> {
    let kb = Kb::open(view.root()).map_err(|error| kb_error(view, error))?;
    let release = kb.release().map_err(|error| kb_error(view, error))?;
    let mut catalog = fire_store::catalog(release.models(), release.artifacts());
    let tier = fire_store::untested_catalog(
        release.taken(),
        release.untested_pins(),
        &catalog,
        release.articles(),
    );
    for mut entry in tier.entries {
        for file in &mut entry.artifacts {
            file.untested = release.untested(file.artifact.as_str());
        }
        catalog.entries.push(entry);
    }
    catalog.problems.extend(tier.problems);
    Ok(catalog)
}

/// The reader behind `GET /fire/v1/catalog`.
pub(crate) struct CatalogReader;

impl Reader for CatalogReader {
    type Document = Catalog;

    fn read(&self, view: &ReadView) -> Result<Catalog, ApiError> {
        catalog(view)
    }
}
