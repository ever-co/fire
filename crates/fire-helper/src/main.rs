// SPDX-License-Identifier: Apache-2.0
//! `fire-helper`: one request, one verified action, one exit (spec F04, D-F04-72 … D-F04-76).
//!
//! It is started by Fire the system's way — the elevation prompt, `pkexec` or `sudo` — with one
//! argument, the absolute path of a request file. It exits 0 when its lines are in the ledger,
//! whatever they say; 2 when the request could not be read, having written nothing; and with
//! anything else only when it ended abnormally. Fire reads the outcome from the ledger.
//!
//! `fire-helper --open` is the one other form (spec F17, D-F17-18): it reads the ledger, which
//! everyone may read, prints each effect that may still be on the machine, and exits 0 when
//! there is none and 3 when there is. It needs no administrator and changes nothing; an
//! uninstaller asks it before it takes the helper away.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use fire_helper::{Handled, Helper, HelperLimits, Ledger, Native};
use fire_kb::TrustedKeys;

#[cfg(windows)]
#[path = "sys/libraries.rs"]
mod libraries;

fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "fire-helper: {text}");
}

fn main() -> ExitCode {
    #[cfg(windows)]
    libraries::from_the_system_folder_only();
    // Before anything is started: a tool named alone comes from the system's own folders
    // (spec F04, D-F04-187).
    fire_helper::system_tools_only();
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let [request] = arguments.as_slice() else {
        say("one argument is expected: the path of a request file, or `--open`");
        return ExitCode::from(2);
    };
    let folder = match fire_helper::helper_folder() {
        Ok(folder) => folder,
        Err(why) => {
            say(&format!("cannot locate the helper's ledger: {why}"));
            return ExitCode::from(2);
        }
    };
    if request == "--open" {
        return open(&Ledger::at(&folder));
    }
    if let Err(why) = fire_helper::secure_folder(&folder) {
        say(&format!(
            "the helper's own folder is not safe to use: {why}"
        ));
        return ExitCode::from(2);
    }
    let ledger = Ledger::at(&folder);
    let mut system = Native;
    let keys = TrustedKeys::compiled_in;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
        .unwrap_or_default();
    let mut helper = Helper {
        keys: &keys,
        system: &mut system,
        ledger: &ledger,
        user: fire_helper::invoking_account(),
        now,
        fire_version: env!("CARGO_PKG_VERSION"),
        limits: HelperLimits::default(),
        // Only a release signed with a key compiled into this binary reaches an elevated step
        // (D-F04-76, D-F04-113): never anything less.
        accept: fire_types::kb::TrustLevel::BuiltIn,
    };
    match helper.handle(Path::new(request)) {
        Handled::Written(line) => {
            say(&format!(
                "{:?} for step `{}` of `{}`",
                line.line,
                line.step.id.as_deref().unwrap_or_default(),
                line.step.recipe
            ));
            ExitCode::SUCCESS
        }
        Handled::Unreadable(why) => {
            say(&why);
            ExitCode::from(2)
        }
    }
}

/// Prints every effect the ledger says may still be on the machine (D-F17-18): one line each,
/// the account, the state root, the run, the action's journal line and the ledger's last word.
fn open(ledger: &Ledger) -> ExitCode {
    let open = match ledger.open() {
        Ok(open) => open,
        Err(error) => {
            say(&format!("the ledger could not be read: {error}"));
            return ExitCode::from(2);
        }
    };
    let mut out = std::io::stdout().lock();
    for line in &open {
        let _ = writeln!(
            out,
            "open: account {} | state root {} | run {} | journal line {} | {:?} | step `{}` of `{}`",
            line.user,
            line.root,
            line.run_id,
            line.journal_seq,
            line.line,
            line.step.id.as_deref().unwrap_or_default(),
            line.step.recipe
        );
    }
    if open.is_empty() {
        let _ = writeln!(out, "nothing the helper did is open");
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}
