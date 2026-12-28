// SPDX-License-Identifier: Apache-2.0
//! The update document, `GET /fire/v1/update` and `fire update --check --json` (spec F17,
//! D-F17-46): one function, so the route and the command agree on one state root
//! (A-F17-30).

use fire_state::{RelPath, StateDir};
use fire_types::{
    Channel, HelperSummary, InstallManifest, RunningRelease, Timestamp, UpdateApplies, UpdateMode,
    UpdateOffer, UpdateProgress, UpdateStatus,
};

use crate::error::Result;
use crate::install::Found;
use crate::records;

/// What the document is made of besides the state root.
#[derive(Debug, Clone)]
pub struct StatusInputs<'a> {
    /// `updates.mode`.
    pub mode: UpdateMode,
    /// The channel followed.
    pub channel: Channel,
    /// `updates.check`.
    pub checks: bool,
    /// The version running, as `fire --version` prints it.
    pub version: &'a str,
    /// The install, as it was found.
    pub install: &'a Found,
    /// The helper, against this release's.
    pub helper: HelperSummary,
    /// An update being carried out, by the server.
    pub in_progress: Option<UpdateProgress>,
    /// When the server checks next, when it checks by itself.
    pub next_check: Option<Timestamp>,
}

/// The update document.
pub fn status(dir: &StateDir, inputs: &StatusInputs<'_>) -> Result<UpdateStatus> {
    let running = running_manifest(dir, inputs.install.manifest.as_ref(), inputs.version);
    let last = records::last_check(dir)?;
    let available = records::available(dir)?;
    let last_outcome = records::history(dir)?.pop();
    let managed = inputs.mode == UpdateMode::Managed;
    let mut offers = Vec::new();
    if !managed {
        offers.push(UpdateOffer::Check);
        if inputs.in_progress.is_none()
            && available
                .as_ref()
                .is_some_and(|a| matches!(a.applies, UpdateApplies::Ask | UpdateApplies::Auto))
        {
            offers.push(UpdateOffer::Apply);
        }
        offers.push(UpdateOffer::Channel);
    }
    Ok(UpdateStatus {
        mode: inputs.mode,
        channel: inputs.channel,
        checks: inputs.checks && !managed,
        running: RunningRelease {
            version: inputs.version.to_owned(),
            sequence: running.as_ref().map(|m| m.sequence),
            trust: running.as_ref().map(|m| m.trust),
        },
        last_check: last.as_ref().map(|record| record.at),
        next_check: inputs.next_check,
        last_error: last.and_then(|record| record.error),
        available,
        in_progress: inputs.in_progress.clone(),
        last_outcome,
        install: inputs.install.summary(),
        helper: inputs.helper.clone(),
        offers,
    })
}

/// The install manifest of the release this process is (D-F17-66), so the running release's
/// version, sequence and trust are one release's: the install's own manifest when it names this
/// version; after a swap, while the process that made it still runs, the one kept for it in
/// `update/previous/<version>/`; else none, and the document names no sequence or trust rather
/// than another release's. The release placed beside it is the last outcome's `to`.
fn running_manifest(
    dir: &StateDir,
    install: Option<&InstallManifest>,
    version: &str,
) -> Option<InstallManifest> {
    let manifest = install?;
    if manifest.version == version {
        return Some(manifest.clone());
    }
    let kept = RelPath::new(&format!(
        "{}/{version}/{}",
        records::PREVIOUS,
        crate::install::MANIFEST
    ))
    .ok()?;
    dir.read_json::<InstallManifest>(&kept)
        .ok()
        .flatten()
        .filter(|kept| kept.version == version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_state::StateLock;
    use fire_types::{AvailableRelease, InstallMethod, ReleaseTrust};

    #[test]
    fn the_offers_follow_the_mode_and_what_is_available() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path());
        let lock = StateLock::acquire(tmp.path(), "test", "0").unwrap();
        let install = Found {
            manifest: None,
            path: None,
        };
        let mut inputs = StatusInputs {
            mode: UpdateMode::Ask,
            channel: Channel::Edge,
            checks: true,
            version: "0.7.0-dev",
            install: &install,
            helper: HelperSummary::default(),
            in_progress: None,
            next_check: None,
        };
        let empty = status(&dir, &inputs).unwrap();
        assert_eq!(empty.offers, [UpdateOffer::Check, UpdateOffer::Channel]);
        assert_eq!(empty.install.method, InstallMethod::Unmanaged);
        assert_eq!(empty.running.sequence, None);

        let available = AvailableRelease {
            schema_version: 1,
            channel: Channel::Edge,
            sequence: 12,
            version: "0.7.0-edge.12".to_owned(),
            layout_version: 1,
            trust: ReleaseTrust::Verified,
            checked_at: Timestamp::now(),
            applies: UpdateApplies::Ask,
            reason: None,
        };
        records::set_available(&dir, &lock, Some(&available)).unwrap();
        let offered = status(&dir, &inputs).unwrap();
        assert_eq!(
            offered.offers,
            [UpdateOffer::Check, UpdateOffer::Apply, UpdateOffer::Channel]
        );
        assert_eq!(offered.available, Some(available));

        inputs.mode = UpdateMode::Managed;
        let managed = status(&dir, &inputs).unwrap();
        assert_eq!(managed.offers, []);
        assert!(!managed.checks);
    }

    fn installed(version: &str, sequence: u64, trust: ReleaseTrust) -> InstallManifest {
        InstallManifest {
            schema_version: 1,
            method: InstallMethod::Script,
            scope: fire_types::InstallScope::User,
            channel: Channel::Edge,
            version: version.to_owned(),
            sequence,
            trust,
            installed_at: Timestamp::now(),
            dir: "/home/you/.local/bin".to_owned(),
            files: Vec::new(),
            helper: None,
            service: None,
            extra: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn the_running_release_is_this_process_and_not_the_one_a_swap_placed_beside_it() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path());
        let lock = StateLock::acquire(tmp.path(), "test", "0").unwrap();
        // This process is release 10; its swap placed release 11 and wrote 11's manifest.
        let install = Found {
            manifest: Some(installed("0.7.0-edge.11", 11, ReleaseTrust::Development)),
            path: None,
        };
        let mut inputs = StatusInputs {
            mode: UpdateMode::Ask,
            channel: Channel::Edge,
            checks: true,
            version: "0.7.0-edge.10",
            install: &install,
            helper: HelperSummary::default(),
            in_progress: None,
            next_check: None,
        };
        let running =
            |version: &str, sequence: Option<u64>, trust: Option<ReleaseTrust>| RunningRelease {
                version: version.to_owned(),
                sequence,
                trust,
            };

        // Nothing kept for release 10: no sequence or trust, rather than release 11's.
        assert_eq!(
            status(&dir, &inputs).unwrap().running,
            running("0.7.0-edge.10", None, None)
        );

        // The manifest the swap kept for release 10: its own sequence and trust.
        let kept = dir
            .ensure_dir(
                &lock,
                &RelPath::new("update/previous/0.7.0-edge.10").unwrap(),
            )
            .unwrap();
        std::fs::write(
            kept.join(crate::install::MANIFEST),
            serde_json::to_vec(&installed("0.7.0-edge.10", 10, ReleaseTrust::Unsigned)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            status(&dir, &inputs).unwrap().running,
            running("0.7.0-edge.10", Some(10), Some(ReleaseTrust::Unsigned))
        );

        // Release 11 running: the install's own manifest.
        inputs.version = "0.7.0-edge.11";
        assert_eq!(
            status(&dir, &inputs).unwrap().running,
            running("0.7.0-edge.11", Some(11), Some(ReleaseTrust::Development))
        );

        // A build that is neither (`-dev`): no sequence or trust.
        inputs.version = "0.7.0-dev";
        assert_eq!(
            status(&dir, &inputs).unwrap().running,
            running("0.7.0-dev", None, None)
        );
    }
}
