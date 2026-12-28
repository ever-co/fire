// SPDX-License-Identifier: Apache-2.0
//! Starting the helper the system's way, from Fire as the user (spec F04, D-F04-73), saying
//! first how the person will be asked (D-F04-148).
//!
//! Fire never sees a password and never stores one. What this answers is only how the helper's
//! process ended; how the **action** ended is read from the ledger (D-F04-74).

#[cfg(unix)]
use std::io::IsTerminal;
use std::path::Path;

use fire_types::ElevationPrompt;

/// How starting the helper ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The helper ran and exited with this code. A code with no line in the ledger for the
    /// request is a prompt the person declined (`sudo` says so with 1).
    Ran(i32),
    /// The person declined the system's prompt.
    Declined,
    /// No prompt could be shown here, or the helper could not be started; why.
    Unavailable(String),
}

/// Whether this process is already an administrator: then the helper is started directly,
/// with no prompt, and passes the same checks (D-F04-73). It is also what decides whether
/// `fire state init --scope system` may make a system root on Windows (spec F01, D-F01-40).
#[cfg(unix)]
pub fn administrator() -> bool {
    crate::sys::command("id")
        .arg("-u")
        .output()
        .is_ok_and(|done| String::from_utf8_lossy(&done.stdout).trim() == "0")
}

/// The account this process runs as, by its number: the one owner a system root may have
/// besides root (spec F01, D-F01-54). Linux reads the effective id from `/proc/self/status`;
/// elsewhere the system's `id -u` says it. `None` when neither can be read.
#[cfg(unix)]
pub fn account_id() -> Option<u32> {
    if let Some(id) = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| effective_uid_in(&status))
    {
        return Some(id);
    }
    crate::sys::command("id")
        .arg("-u")
        .output()
        .ok()
        .and_then(|done| String::from_utf8_lossy(&done.stdout).trim().parse().ok())
}

/// The effective user id in the text of `/proc/<pid>/status`: the second number of its `Uid:`
/// line (real, effective, saved, file system). A parser, tested on text on every system.
pub fn effective_uid_in(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Uid:"))
        .and_then(|ids| ids.split_whitespace().nth(1))
        .and_then(|id| id.parse().ok())
}

/// Whether this process is already an administrator: it runs elevated, at the high mandatory
/// level or above, as the system's own tool lists its groups (spec F01, D-F01-40). A list that
/// cannot be read is no administrator.
#[cfg(windows)]
pub fn administrator() -> bool {
    crate::sys::groups().is_some_and(|listed| elevated_in(&listed))
}

/// The mandatory level of an elevated process: `S-1-16-12288`, "high". System is above it.
const HIGH_MANDATORY_LEVEL: u32 = 12_288;

/// Whether the groups `whoami /groups /fo csv /nh` listed hold a mandatory label at the high
/// level or above: the token of an elevated process. Read by the label's identifier, never by
/// its name, so a translated system reads the same. Any system's text may be handed in: it is a
/// parser, tested on text.
pub fn elevated_in(listed: &str) -> bool {
    listed.lines().any(|line| {
        line.split(',')
            .map(|field| field.trim().trim_matches('"'))
            .filter_map(|field| field.strip_prefix("S-1-16-"))
            .filter_map(|level| level.parse::<u32>().ok())
            .any(|level| level >= HIGH_MANDATORY_LEVEL)
    })
}

/// What the launcher observes before it asks (D-F04-148).
// Four facts it reads independently of one another, not the states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    /// This process is an administrator already.
    pub administrator: bool,
    /// The system is Windows.
    pub windows: bool,
    /// `pkexec` is at its place, on Linux.
    pub pkexec: bool,
    /// Standard input is a terminal.
    pub terminal: bool,
}

/// One way of starting the helper (D-F04-73).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Nobody is asked: the process is an administrator already. On Windows the shell's verb is
    /// still used, and shows an elevated process no prompt.
    Directly,
    /// The system's prompt: the shell's `runas` verb on Windows, `pkexec` on Linux.
    System,
    /// `sudo`, on the terminal.
    Terminal,
}

impl Way {
    /// The word the launcher says before it starts this way. `None`: nobody is asked.
    pub const fn prompt(self) -> Option<ElevationPrompt> {
        match self {
            Self::Directly => None,
            Self::System => Some(ElevationPrompt::System),
            Self::Terminal => Some(ElevationPrompt::Terminal),
        }
    }
}

/// The ways the launcher tries, in order (D-F04-73, D-F04-148): directly for an administrator;
/// the system's prompt on Windows; on Linux `pkexec` where it is at its place, then `sudo` where
/// there is a terminal; on macOS `sudo` where there is a terminal. None: nobody can be asked.
pub fn ways(seen: Seen) -> Vec<Way> {
    if seen.administrator {
        return vec![Way::Directly];
    }
    if seen.windows {
        return vec![Way::System];
    }
    let mut ways = Vec::new();
    if seen.pkexec {
        ways.push(Way::System);
    }
    if seen.terminal {
        ways.push(Way::Terminal);
    }
    ways
}

/// How starting one way went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tried {
    /// It is over: how.
    Ended(Ended),
    /// `pkexec` found nobody to ask for the session (127): the next way may.
    NobodyAsked,
}

/// Tries `ways` in order with `start`, telling `asking` the word of each before it is started
/// (D-F04-148). An `Err` from `asking` — the run could not write down how the person is asked —
/// stops before anything is started: nobody is asked by a run whose journal cannot say so.
pub fn drive(
    ways: &[Way],
    asking: &mut dyn FnMut(ElevationPrompt) -> Result<(), String>,
    start: &mut dyn FnMut(Way) -> Tried,
) -> Ended {
    for way in ways {
        if let Some(prompt) = way.prompt()
            && let Err(why) = asking(prompt)
        {
            return Ended::Unavailable(format!(
                "nobody was asked, because the run could not write down how: {why}"
            ));
        }
        match start(*way) {
            Tried::Ended(ended) => return ended,
            Tried::NobodyAsked => {}
        }
    }
    Ended::Unavailable(if ways.contains(&Way::System) {
        "no prompt for an administrator could be shown in this session".to_owned()
    } else {
        "an administrator is asked for on a terminal, and there is none".to_owned()
    })
}

/// Starts `helper` with the request at `request`, behind the system's own prompt, telling
/// `asking` first how the person is asked (D-F04-148).
#[cfg(unix)]
pub fn elevate(
    helper: &Path,
    request: &Path,
    asking: &mut dyn FnMut(ElevationPrompt) -> Result<(), String>,
) -> Ended {
    let code = |status: std::io::Result<std::process::ExitStatus>| match status {
        Ok(status) => status.code().map_or_else(
            || Ended::Unavailable("the helper was ended by a signal".to_owned()),
            Ended::Ran,
        ),
        Err(error) => Ended::Unavailable(error.to_string()),
    };
    let pkexec = Path::new("/usr/bin/pkexec");
    let seen = Seen {
        administrator: administrator(),
        windows: false,
        pkexec: cfg!(target_os = "linux") && pkexec.exists(),
        terminal: std::io::stdin().is_terminal(),
    };
    drive(&ways(seen), asking, &mut |way| match way {
        Way::Directly => Tried::Ended(code(crate::sys::command(helper).arg(request).status())),
        Way::System => match crate::sys::command(pkexec)
            .arg(helper)
            .arg(request)
            .status()
        {
            // Dismissed by the person.
            Ok(status) if status.code() == Some(126) => Tried::Ended(Ended::Declined),
            // Not authorised, or no agent to ask: the terminal may still ask.
            Ok(status) if status.code() == Some(127) => Tried::NobodyAsked,
            other => Tried::Ended(code(other)),
        },
        Way::Terminal => Tried::Ended(code(
            crate::sys::command("/usr/bin/sudo")
                .arg("--")
                .arg(helper)
                .arg(request)
                .status(),
        )),
    })
}

/// Starts `helper` with the request at `request`, behind the system's elevation prompt,
/// telling `asking` first how the person is asked (D-F04-148).
#[cfg(windows)]
pub fn elevate(
    helper: &Path,
    request: &Path,
    asking: &mut dyn FnMut(ElevationPrompt) -> Result<(), String>,
) -> Ended {
    let seen = Seen {
        administrator: administrator(),
        windows: true,
        pkexec: false,
        terminal: false,
    };
    drive(&ways(seen), asking, &mut |_| {
        Tried::Ended(crate::sys::run_elevated(helper, request))
    })
}

#[cfg(test)]
mod tests {
    use fire_types::ElevationPrompt;

    use super::{Ended, Seen, Tried, Way, drive, effective_uid_in, elevated_in, ways};

    /// Spec F04, D-F04-148 (A-F04-67): the ways the launcher tries, for every combination of
    /// what it observes.
    #[test]
    fn the_ways_tried_follow_from_what_the_launcher_observes() {
        for administrator in [false, true] {
            for windows in [false, true] {
                for pkexec in [false, true] {
                    for terminal in [false, true] {
                        let seen = Seen {
                            administrator,
                            windows,
                            pkexec,
                            terminal,
                        };
                        let want = if administrator {
                            vec![Way::Directly]
                        } else if windows {
                            vec![Way::System]
                        } else {
                            [
                                pkexec.then_some(Way::System),
                                terminal.then_some(Way::Terminal),
                            ]
                            .into_iter()
                            .flatten()
                            .collect()
                        };
                        assert_eq!(ways(seen), want, "{seen:?}");
                    }
                }
            }
        }
    }

    /// Spec F04, D-F04-148 (A-F04-67): the word of each way is said before it is started, and
    /// only then; `pkexec` that finds nobody to ask hands over to `sudo`, which is said again.
    #[test]
    fn the_launcher_says_how_the_person_is_asked_before_it_asks() {
        fn run(tried: &[Way], answers: Vec<Tried>) -> (Vec<String>, Ended) {
            let order = std::cell::RefCell::new(Vec::new());
            let mut answers = answers.into_iter();
            let ended = drive(
                tried,
                &mut |prompt| {
                    order.borrow_mut().push(format!("say {}", prompt.as_str()));
                    Ok(())
                },
                &mut |way| {
                    order.borrow_mut().push(format!("start {way:?}"));
                    answers.next().unwrap()
                },
            );
            (order.into_inner(), ended)
        }
        assert_eq!(
            run(&[Way::Directly], vec![Tried::Ended(Ended::Ran(0))]),
            (vec!["start Directly".to_owned()], Ended::Ran(0))
        );
        assert_eq!(
            run(&[Way::System], vec![Tried::Ended(Ended::Declined)]),
            (
                vec!["say system".to_owned(), "start System".to_owned()],
                Ended::Declined
            )
        );
        assert_eq!(
            run(
                &[Way::System, Way::Terminal],
                vec![Tried::NobodyAsked, Tried::Ended(Ended::Ran(0))]
            ),
            (
                vec![
                    "say system".to_owned(),
                    "start System".to_owned(),
                    "say terminal".to_owned(),
                    "start Terminal".to_owned()
                ],
                Ended::Ran(0)
            )
        );
        assert_eq!(
            run(&[Way::System], vec![Tried::NobodyAsked]).1,
            Ended::Unavailable(
                "no prompt for an administrator could be shown in this session".to_owned()
            )
        );
        assert_eq!(
            run(&[], vec![]),
            (
                Vec::new(),
                Ended::Unavailable(
                    "an administrator is asked for on a terminal, and there is none".to_owned()
                )
            )
        );
    }

    /// Spec F04, D-F04-148 (A-F04-67): a word the run cannot write down starts nothing.
    #[test]
    fn nothing_is_started_when_the_word_cannot_be_written_down() {
        let mut started = Vec::new();
        let ended = drive(
            &[Way::System, Way::Terminal],
            &mut |_: ElevationPrompt| Err("the journal could not be written".to_owned()),
            &mut |way| {
                started.push(way);
                Tried::Ended(Ended::Ran(0))
            },
        );
        assert_eq!(started, Vec::<Way>::new());
        assert!(
            matches!(&ended, Ended::Unavailable(why) if why.contains("could not be written")),
            "{ended:?}"
        );
    }

    /// What `whoami /groups /fo csv /nh` lists, with the names made up: the mandatory label is
    /// read by its identifier, so the names and their language do not matter.
    fn listed(label: &str, level: &str) -> String {
        [
            r#""Everyone","Well-known group","S-1-1-0","Mandatory group, Enabled by default, Enabled group""#.to_owned(),
            r#""BUILTIN\Administrators","Alias","S-1-5-32-544","Group used for deny only""#.to_owned(),
            r#""NT AUTHORITY\Authenticated Users","Well-known group","S-1-5-11","Mandatory group, Enabled by default, Enabled group""#.to_owned(),
            format!(r#""Mandatory Label\{label}","Label","{level}","""#),
        ]
        .join("\r\n")
    }

    /// Spec F01, D-F01-40: a process at the high level or above is an administrator; one at the
    /// medium level is not, even when its account is a member of the Administrators group
    /// (whose entry is then for deny only); a list with no label, or nothing, is not.
    #[test]
    fn an_elevated_token_is_told_by_its_mandatory_label() {
        assert!(elevated_in(&listed("High Mandatory Level", "S-1-16-12288")));
        assert!(elevated_in(&listed(
            "System Mandatory Level",
            "S-1-16-16384"
        )));
        assert!(elevated_in(&listed(
            "Hohe Verbindlichkeitsstufe",
            "S-1-16-12288"
        )));
        assert!(!elevated_in(&listed(
            "Medium Mandatory Level",
            "S-1-16-8192"
        )));
        assert!(!elevated_in(&listed(
            "Medium Plus Mandatory Level",
            "S-1-16-8448"
        )));
        assert!(!elevated_in(&listed("Low Mandatory Level", "S-1-16-4096")));
        assert!(!elevated_in(""));
        assert!(!elevated_in("not a list"));
        assert!(!elevated_in(
            r#""Mandatory Label\High","Label","S-1-16-high","""#
        ));
    }

    /// Spec F01, D-F01-54: the effective id is the second number of `Uid:`, whatever the others.
    #[test]
    fn the_effective_account_is_read_from_the_status_text() {
        let status = "Name:\tfire\nUmask:\t0022\nState:\tR (running)\nUid:\t1000\t0\t0\t0\nGid:\t1000\t1000\t1000\t1000\n";
        assert_eq!(effective_uid_in(status), Some(0));
        assert_eq!(
            effective_uid_in("Uid:\t1000\t1000\t1000\t1000\n"),
            Some(1000)
        );
        assert_eq!(effective_uid_in("Name:\tfire\n"), None);
        assert_eq!(effective_uid_in("Uid:\tx\ty\n"), None);
    }
}
