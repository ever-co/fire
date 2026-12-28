// SPDX-License-Identifier: Apache-2.0
//! Updates are F17's; the shell starts itself again once (spec F16, D-F16-16, W8).
//!
//! The shell has no updater. F17's updater replaces it with `fire` in one swap; the service then
//! runs the new `fire`. When the shell sees `Status.version` differ from its own, it asks its own
//! program file for its version: a file that now says the server's version is started with
//! `--relaunched-for <version>` and this shell ends; the started one does not do so again for the
//! same version. A file that still says the old version — a bundle F17 does not replace — is left
//! running, and the about page says the window is from an older version than Fire.

/// The argument a shell started again is given.
pub const RELAUNCHED_FOR: &str = "--relaunched-for";

/// What the shell does after reading a status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Relaunch {
    /// Nothing: the versions agree, or this shell was started for this version already.
    Stay,
    /// Start the program file with `--relaunched-for <version>`, and end.
    Start {
        /// The server's version.
        version: String,
    },
    /// Carry on; the window is from an older version than Fire (said on the about page).
    Older,
}

/// Decides. `own`: this shell's version; `server`: `Status.version`; `relaunched_for`: the
/// version this shell was started for, if it was; `file_says`: asks the shell's own program file
/// for its version (`--version`), only when the versions differ.
pub fn decide(
    own: &str,
    server: &str,
    relaunched_for: Option<&str>,
    file_says: &mut dyn FnMut() -> Option<String>,
) -> Relaunch {
    if own == server || relaunched_for == Some(server) {
        return Relaunch::Stay;
    }
    match file_says() {
        Some(file) if file == server => Relaunch::Start {
            version: server.to_owned(),
        },
        _ => Relaunch::Older,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_server_and_a_replaced_file_relaunch_once() {
        let mut asked = 0;
        let decided = decide("0.1.0", "0.2.0", None, &mut || {
            asked += 1;
            Some("0.2.0".to_owned())
        });
        assert_eq!(
            decided,
            Relaunch::Start {
                version: "0.2.0".to_owned()
            }
        );
        assert_eq!(asked, 1);
        // The same versions: the file is not even asked.
        assert_eq!(
            decide("0.2.0", "0.2.0", None, &mut || panic!("asked")),
            Relaunch::Stay
        );
    }

    #[test]
    fn the_relaunched_shell_does_not_relaunch_again() {
        // A shell started for 0.2.0 that still reports 0.1.0 (its version is read from its own
        // build) is not started again for the same version.
        assert_eq!(
            decide("0.1.0", "0.2.0", Some("0.2.0"), &mut || Some(
                "0.2.0".to_owned()
            )),
            Relaunch::Stay
        );
        // For a later version it may be.
        assert_eq!(
            decide("0.1.0", "0.3.0", Some("0.2.0"), &mut || Some(
                "0.3.0".to_owned()
            )),
            Relaunch::Start {
                version: "0.3.0".to_owned()
            }
        );
    }

    #[test]
    fn an_unreplaced_file_carries_on_and_says_so() {
        assert_eq!(
            decide("0.1.0", "0.2.0", None, &mut || Some("0.1.0".to_owned())),
            Relaunch::Older
        );
        assert_eq!(
            decide("0.1.0", "0.2.0", None, &mut || None),
            Relaunch::Older
        );
    }
}
