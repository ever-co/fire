// SPDX-License-Identifier: Apache-2.0
//! The shell's own sign-in entry (spec F16, D-F16-15).
//!
//! Two switches, two owners: the service starting at sign-in is F17's registration, shown on the
//! dashboard's Settings; the shell starting at sign-in — so that the tray icon is there — is this
//! entry, shown by **Open at sign-in** in the tray's menu. The entry's presence is the setting:
//! the shell keeps no file saying whether it is on. Turning it on writes it from the shell's own
//! path; off removes it; at each start, when it is on, it is written again, so a moved
//! application still starts. Development mode writes none.
//!
//! The three forms are written here as text and tested against fixtures; the program puts the
//! text where it goes.

use std::path::Path;

use crate::fire::Os;

/// The name of the Windows `Run` value.
pub const WINDOWS_VALUE: &str = "EverFireApp";
/// The key the Windows value is under, in the person's own hive.
pub const WINDOWS_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// The Linux autostart file's name, under `$XDG_CONFIG_HOME/autostart/`.
pub const LINUX_FILE: &str = "co.ever.fire.app.desktop";
/// The macOS launch agent's label and file name, under `~/Library/LaunchAgents/`.
pub const MACOS_LABEL: &str = "co.ever.fire.app";
/// The argument the entry starts the shell with: no window.
pub const BACKGROUND: &str = "--background";

/// The entry's text for the shell at `shell` on `os`.
pub fn text(os: Os, shell: &Path) -> String {
    let path = shell.to_string_lossy();
    match os {
        Os::Windows => format!("\"{path}\" {BACKGROUND}"),
        Os::Linux => format!(
            "[Desktop Entry]\nType=Application\nName=Ever Fire\nExec={} {BACKGROUND}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
            desktop_quoted(&path)
        ),
        Os::MacOs => format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
             <plist version=\"1.0\">\n\
             <dict>\n\
             \t<key>Label</key>\n\
             \t<string>{MACOS_LABEL}</string>\n\
             \t<key>ProgramArguments</key>\n\
             \t<array>\n\
             \t\t<string>{}</string>\n\
             \t\t<string>{BACKGROUND}</string>\n\
             \t</array>\n\
             \t<key>RunAtLoad</key>\n\
             \t<true/>\n\
             \t<key>LimitLoadToSessionType</key>\n\
             \t<string>Aqua</string>\n\
             </dict>\n\
             </plist>\n",
            xml_escaped(&path)
        ),
    }
}

/// An argument of a desktop entry's `Exec`, quoted so that no field is expanded: in double
/// quotes, with `"`, `` ` ``, `$` and `\` escaped, and `%` doubled.
fn desktop_quoted(argument: &str) -> String {
    let mut quoted = String::from("\"");
    for c in argument.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            _ => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

fn xml_escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Where the entry is kept. The program's writes the registry value or the file; a test's is a
/// map in memory.
pub trait Entry {
    /// The entry's text, where it is there.
    fn read(&self) -> Option<String>;
    /// Writes the entry.
    fn write(&self, text: &str) -> std::io::Result<()>;
    /// Removes the entry, where it is there.
    fn remove(&self) -> std::io::Result<()>;
}

/// Whether the shell writes entries at all: never in development mode (D-F16-24).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writes {
    /// The installed shell.
    Yes,
    /// Development mode: nothing outside the named folder changes.
    Never,
}

/// Whether the entry is on: its presence.
pub fn is_on(entry: &dyn Entry) -> bool {
    entry.read().is_some()
}

/// Turns the entry on or off, as the menu or `--open-at-sign-in on|off` asks.
pub fn turn(
    entry: &dyn Entry,
    on: bool,
    os: Os,
    shell: &Path,
    writes: Writes,
) -> std::io::Result<()> {
    if writes == Writes::Never {
        return Ok(());
    }
    if on {
        entry.write(&text(os, shell))
    } else {
        entry.remove()
    }
}

/// At each start: an entry that is on is written again from the shell's path, so a moved
/// application still starts.
pub fn refresh(entry: &dyn Entry, os: Os, shell: &Path, writes: Writes) -> std::io::Result<()> {
    let wanted = text(os, shell);
    match entry.read() {
        Some(now) if writes == Writes::Yes && now != wanted => entry.write(&wanted),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Memory(Mutex<Option<String>>);

    impl Entry for Memory {
        fn read(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
        fn write(&self, text: &str) -> std::io::Result<()> {
            *self.0.lock().unwrap() = Some(text.to_owned());
            Ok(())
        }
        fn remove(&self) -> std::io::Result<()> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!(
            "{}/tests/fixtures/sign-in/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
        .replace("\r\n", "\n")
    }

    #[test]
    fn each_entry_is_written_exactly_as_its_fixture() {
        assert_eq!(
            text(
                Os::Windows,
                Path::new(r"D:\Apps\Ever Fire\ever-fire-desktop.exe")
            ),
            fixture("windows.txt").trim_end()
        );
        assert_eq!(
            text(Os::Linux, Path::new("/opt/Ever Fire/ever-fire-desktop")),
            fixture("linux.desktop")
        );
        assert_eq!(
            text(
                Os::MacOs,
                Path::new("/Applications/Ever Fire.app/Contents/MacOS/ever-fire-desktop")
            ),
            fixture("macos.plist")
        );
        // Nothing a shell would expand reaches the Exec line.
        let odd = text(
            Os::Linux,
            Path::new("/opt/a/$HOME `x` 100%/ever-fire-desktop"),
        );
        assert!(
            odd.contains(r#"Exec="/opt/a/\$HOME \`x\` 100%%/ever-fire-desktop" --background"#),
            "{odd}"
        );
        assert!(text(Os::MacOs, Path::new("/A & B/<x>")).contains("/A &amp; B/&lt;x&gt;"));
    }

    #[test]
    fn off_removes_the_entry() {
        let entry = Memory::default();
        let shell = Path::new("/opt/ever-fire/ever-fire-desktop");
        turn(&entry, true, Os::Linux, shell, Writes::Yes).unwrap();
        assert!(is_on(&entry));
        turn(&entry, false, Os::Linux, shell, Writes::Yes).unwrap();
        assert!(!is_on(&entry));
    }

    #[test]
    fn on_at_a_new_path_rewrites_it() {
        let entry = Memory::default();
        turn(
            &entry,
            true,
            Os::Windows,
            Path::new(r"C:\old\ever-fire-desktop.exe"),
            Writes::Yes,
        )
        .unwrap();
        refresh(
            &entry,
            Os::Windows,
            Path::new(r"D:\new\ever-fire-desktop.exe"),
            Writes::Yes,
        )
        .unwrap();
        assert_eq!(
            entry.read().unwrap(),
            r#""D:\new\ever-fire-desktop.exe" --background"#
        );
        // An entry that is off stays off.
        let off = Memory::default();
        refresh(
            &off,
            Os::Windows,
            Path::new(r"D:\new\ever-fire-desktop.exe"),
            Writes::Yes,
        )
        .unwrap();
        assert!(!is_on(&off));
    }

    #[test]
    fn development_mode_writes_none() {
        let entry = Memory::default();
        turn(
            &entry,
            true,
            Os::Windows,
            Path::new(r"C:\dev\ever-fire-desktop.exe"),
            Writes::Never,
        )
        .unwrap();
        assert!(!is_on(&entry));
        entry.write("\"C:\\old\" --background").unwrap();
        refresh(
            &entry,
            Os::Windows,
            Path::new(r"C:\dev\ever-fire-desktop.exe"),
            Writes::Never,
        )
        .unwrap();
        assert_eq!(entry.read().unwrap(), "\"C:\\old\" --background");
    }
}
