// SPDX-License-Identifier: Apache-2.0
//! The one-shot resume of a run that waits for a restart (spec F04, D-F04-84).
//!
//! A hook is set in the person's own profile — never for the whole machine — and runs `fire
//! setup --resume <run_id>` once at the next sign-in. It is a convenience: the resume itself
//! reads the run's files alone, so `fire setup` carries the run on whether a hook ran or not.
//! Its place follows from the run's id on each system and is never written down as a path.
//!
//! The real hooks write into the person's profile; **no test sets one there**: the tests
//! check the text a hook holds, and the executor's tests use a hook kept in memory.

use std::path::{Path, PathBuf};

use fire_types::RunId;

/// The words a hook runs, after the program: an array, never a command line.
pub fn arguments(run: RunId) -> [String; 3] {
    ["setup".to_owned(), "--resume".to_owned(), run.to_string()]
}

/// A hook's file on Linux: an autostart entry of the desktop session, in `config` — the
/// person's `$XDG_CONFIG_HOME`, or `~/.config`.
pub fn autostart_file(config: &Path, run: RunId) -> PathBuf {
    config
        .join("autostart")
        .join(format!("co.ever.fire.resume-{run}.desktop"))
}

/// A hook's file on macOS: a login item, in `home`'s `Library/LaunchAgents`.
pub fn launch_agent_file(home: &Path, run: RunId) -> PathBuf {
    home.join("Library")
        .join("LaunchAgents")
        .join(format!("co.ever.fire.resume.{run}.plist"))
}

/// The value a hook is on Windows: under the person's `RunOnce` key, which the system removes
/// before it runs it.
pub fn run_once_value(run: RunId) -> String {
    format!("EverFireResume_{run}")
}

/// Text quoted for an XML document.
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// The login item's document: the program and its arguments as an array, run once at load.
pub fn launch_agent(program: &Path, run: RunId) -> String {
    let mut words = vec![program.to_string_lossy().into_owned()];
    words.extend(arguments(run));
    let array = words.iter().fold(String::new(), |mut array, word| {
        use std::fmt::Write;
        let _ = writeln!(array, "    <string>{}</string>", xml(word));
        array
    });
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n  <key>Label</key>\n  <string>co.ever.fire.resume.{run}</string>\n\
         \x20 <key>ProgramArguments</key>\n  <array>\n{array}  </array>\n\
         \x20 <key>RunAtLoad</key>\n  <true/>\n</dict>\n</plist>\n"
    )
}

/// The autostart entry: its `Exec` key holds the program and the arguments, each quoted as
/// the desktop-entry format quotes an argument, so no word can become two.
pub fn autostart_entry(program: &Path, run: RunId) -> String {
    let quote = |word: &str| {
        let escaped: String = word
            .chars()
            .flat_map(|found| match found {
                '"' | '`' | '$' | '\\' => vec!['\\', found],
                other => vec![other],
            })
            .collect();
        format!("\"{escaped}\"")
    };
    let mut words = vec![quote(&program.to_string_lossy())];
    words.extend(arguments(run).iter().map(|word| quote(word)));
    format!(
        "[Desktop Entry]\nType=Application\nName=Ever Fire: carry on the setup\n\
         Exec={}\nX-GNOME-Autostart-enabled=true\nNoDisplay=true\n",
        words.join(" ")
    )
}

/// The real resume hooks and the boot's identity, for `fire` as the person (spec F04,
/// D-F04-84). The command line hands it to the executor; **no test uses it**.
#[derive(Debug, Clone)]
pub struct ResumeHooks {
    /// The `fire` program a hook starts.
    pub program: PathBuf,
}

impl ResumeHooks {
    /// The folder of the person's own settings, where a hook goes on Linux.
    #[cfg(target_os = "linux")]
    fn config() -> Option<PathBuf> {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    }

    /// Whether this session is a desktop's, whose sign-in runs autostart entries.
    #[cfg(target_os = "linux")]
    fn desktop() -> bool {
        ["WAYLAND_DISPLAY", "DISPLAY", "XDG_CURRENT_DESKTOP"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
    }

    /// The person's `RunOnce` key, whose values the system removes before it runs them.
    #[cfg(windows)]
    const RUN_ONCE: &'static str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce";
}

impl fire_recipe::Waiting for ResumeHooks {
    fn boot(&self) -> Result<String, String> {
        use crate::System;
        crate::Native.boot().map_err(|error| error.to_string())
    }

    #[cfg(target_os = "linux")]
    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        let (Some(config), true) = (Self::config(), Self::desktop()) else {
            return Ok(false);
        };
        let file = autostart_file(&config, run);
        crate::sys::write_text(&file, &autostart_entry(&self.program, run))
            .map(|()| true)
            .map_err(|error| error.to_string())
    }

    #[cfg(target_os = "linux")]
    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        match Self::config() {
            Some(config) => crate::sys::write_text(&autostart_file(&config, run), "")
                .map_err(|error| error.to_string()),
            None => Ok(()),
        }
    }

    #[cfg(target_os = "macos")]
    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        let home = std::env::var_os("HOME").ok_or("the home folder is not known")?;
        let file = launch_agent_file(Path::new(&home), run);
        if let Some(parent) = file.parent() {
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
        }
        std::fs::write(&file, launch_agent(&self.program, run))
            .map(|()| true)
            .map_err(|error| error.to_string())
    }

    #[cfg(target_os = "macos")]
    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        let Some(home) = std::env::var_os("HOME") else {
            return Ok(());
        };
        match std::fs::remove_file(launch_agent_file(Path::new(&home), run)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    #[cfg(windows)]
    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        // The value is the one place the system takes a command line; the program's path is
        // quoted, and a path on Windows cannot hold a quote, so it stays one word.
        let mut line = format!("\"{}\"", self.program.display());
        for word in arguments(run) {
            line.push(' ');
            line.push_str(&word);
        }
        crate::sys::reg(&[
            "add",
            Self::RUN_ONCE,
            "/v",
            &run_once_value(run),
            "/t",
            "REG_SZ",
            "/d",
            &line,
            "/f",
        ])
        .map(|()| true)
        .map_err(|error| error.to_string())
    }

    #[cfg(windows)]
    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        // The system removed the value when it ran it; one that is gone is no failure.
        let _ = crate::sys::reg(&["delete", Self::RUN_ONCE, "/v", &run_once_value(run), "/f"]);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn run() -> RunId {
        "run_01JD3W5N8Q0000000000000002".parse().unwrap()
    }

    /// Text alone: no hook is set anywhere.
    #[test]
    fn a_hook_runs_the_program_and_three_words_and_no_word_becomes_two() {
        let program = Path::new("/opt/Ever Fire/bin/fire");
        let entry = autostart_entry(program, run());
        assert!(entry.contains(&format!(
            "Exec=\"/opt/Ever Fire/bin/fire\" \"setup\" \"--resume\" \"{}\"",
            run()
        )));
        let hostile = autostart_entry(Path::new("/tmp/a\"b$c`d"), run());
        assert!(hostile.contains(r#""/tmp/a\"b\$c\`d""#), "{hostile}");
        let agent = launch_agent(Path::new("/Users/you/fire & co"), run());
        assert!(agent.contains("<string>/Users/you/fire &amp; co</string>"));
        assert!(agent.contains("<string>--resume</string>"));
        assert!(agent.contains("<key>RunAtLoad</key>"));
        assert_eq!(
            autostart_file(Path::new("/home/you/.config"), run()),
            PathBuf::from(format!(
                "/home/you/.config/autostart/co.ever.fire.resume-{}.desktop",
                run()
            ))
        );
        assert!(run_once_value(run()).starts_with("EverFireResume_run_"));
    }
}
