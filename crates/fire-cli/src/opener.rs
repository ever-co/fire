// SPDX-License-Identifier: Apache-2.0
//! Opening the setup page in the person's browser (spec F12, D-F12-54, D-F12-76).
//!
//! The address carries a launch token in its fragment: it opens one session, once, within a
//! minute. On macOS the system opener receives only a private redirect file's name.
//! Other systems receive the address as a single argument. Tests never start a program:
//! a debug build reads `FIRE_TEST_OPENER` (a file the address is appended to, or `fail`); a
//! release build does not read it.

use std::path::PathBuf;

/// Something that can show an address to the person.
pub(crate) trait Opener {
    /// Hands `address` on. `false`: nothing could take it, and the caller prints it instead.
    fn open(&self, address: &str) -> bool;
}

/// The opener of this system: the one the sign-in uses, `fire_auth::loopback::open_browser` —
/// `rundll32.exe url.dll,FileProtocolHandler` on Windows, `open` on macOS, `xdg-open` elsewhere,
/// with one argument and no shell. On macOS that argument is a private file's name.
/// The other systems receive the loopback address.
pub(crate) struct SystemOpener;

impl Opener for SystemOpener {
    fn open(&self, address: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            private_redirect(address, &std::env::temp_dir(), |file| {
                fire_auth::loopback::open_browser(file).is_ok()
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            fire_auth::loopback::open_browser(address).is_ok()
        }
    }
}

/// The browser opens asynchronously, so the file must survive this command.
/// The token itself lives for one minute at most (D-F12-148).
#[cfg(all(unix, any(target_os = "macos", test)))]
fn private_redirect(
    address: &str,
    folder: &std::path::Path,
    open: impl FnOnce(&str) -> bool,
) -> bool {
    use std::io::Write as _;

    // Accept only the address format we generate, including after a server reply.
    // No untrusted markup can become part of the page.
    let Some((port, token)) = address
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.split_once("/#launch=fire_lch_"))
    else {
        return false;
    };
    if !folder.is_absolute()
        || !port.parse::<u16>().is_ok_and(|value| value != 0)
        || token.len() != 64
        || !token.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return false;
    }

    // Named temporary files on Unix are created exclusively with mode 0600.
    let Ok(mut file) = tempfile::Builder::new()
        .prefix("ever-fire-")
        .suffix(".html")
        .tempfile_in(folder)
    else {
        return false;
    };
    if writeln!(
        file,
        r#"<!doctype html><meta name="referrer" content="no-referrer"><meta http-equiv="refresh" content="0;url={address}"><title>Ever Fire</title>"#
    ).is_err() {
        return false;
    }
    let path = file.into_temp_path();
    if !path.to_str().is_some_and(open) {
        return false;
    }
    path.keep().is_ok()
}

/// An opener that records instead of opening: the tests' (D-F12-76).
pub(crate) struct Recording {
    /// Where the address is appended. `None`: it cannot be opened.
    file: Option<PathBuf>,
}

impl Opener for Recording {
    fn open(&self, address: &str) -> bool {
        use std::io::Write as _;
        let Some(file) = &self.file else {
            return false;
        };
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut file| writeln!(file, "{address}"))
            .is_ok()
    }
}

/// The opener this process uses: the system's, or — in a debug build, when `FIRE_TEST_OPENER`
/// is set — the tests' recording one.
pub(crate) fn this_process() -> Box<dyn Opener> {
    if cfg!(debug_assertions)
        && let Some(value) = std::env::var_os("FIRE_TEST_OPENER")
    {
        let file = (value != "fail").then(|| PathBuf::from(value));
        return Box::new(Recording { file });
    }
    Box::new(SystemOpener)
}

/// The address of the page of the server on `port`, with a launch token in its fragment.
pub(crate) fn address(port: u16, launch_token: &str) -> String {
    format!("http://127.0.0.1:{port}/#launch={launch_token}")
}

/// What is printed when no opener could take the address: the address on a line of its own,
/// and what it is good for.
pub(crate) fn by_hand(address: &str) -> String {
    format!(
        "No browser could be started. Open this address in a browser on this machine; it works \
         once, and for one minute:\n{address}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_private_redirect_keeps_the_token_out_of_the_argument() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let token = format!("fire_lch_{}", "ab".repeat(32));
        let url = address(8123, &token);
        let mut opened = PathBuf::new();
        assert!(private_redirect(&url, dir.path(), |path| {
            assert!(!path.contains(&token));
            opened = PathBuf::from(path);
            true
        }));
        assert_eq!(opened.parent(), Some(dir.path()));
        let mode = opened.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let html = std::fs::read_to_string(&opened).unwrap();
        assert!(html.contains(&format!("0;url={url}\"")));
        assert!(!private_redirect(&url, dir.path(), |_| false));
        assert!(!private_redirect(&url, &opened, |_| panic!()));
        let malformed = url.replace("abab", "<\">x");
        assert!(!private_redirect(&malformed, dir.path(), |_| panic!()));
        assert_eq!(dir.path().read_dir().unwrap().count(), 1);
    }

    #[test]
    fn a_recording_opener_records_or_cannot_open() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("opened");
        let recording = Recording {
            file: Some(file.clone()),
        };
        assert!(recording.open("http://127.0.0.1:1/#launch=a"));
        assert!(recording.open("http://127.0.0.1:1/#launch=b"));
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(!Recording { file: None }.open("x"));
    }
}
