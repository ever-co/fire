// SPDX-License-Identifier: Apache-2.0
//! Where the window may go (spec F16, D-F16-8, W1, W3).
//!
//! One function decides every navigation and every request for a new window, from the address
//! alone: Fire's exact origin and the shell's own pages are shown; an `https` address the person
//! followed is handed to the system's browser; everything else is refused, and counted in the
//! log by its scheme alone. A new window is a link.

/// What is done with an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Shown in the window.
    Show,
    /// Handed to the system's browser, never shown in the window.
    Browser,
    /// Refused. The scheme alone is kept, for the log (D-F16-18): never the address.
    Refuse {
        /// The address's scheme, in lower case, or `none`.
        scheme: String,
    },
}

/// Whether the address is a navigation of the window or a request for a new one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    /// The window goes to it.
    Navigation,
    /// A link, a script or a page asked for a new window.
    NewWindow,
}

/// The schemes the shell's own pages are served on (Tauri's custom protocol: `tauri://localhost`
/// on macOS and Linux, `http://tauri.localhost` on Windows).
const OWN_PAGES: [(&str, &str); 2] = [("tauri", "localhost"), ("http", "tauri.localhost")];

/// An address cut into what the rule reads. Nothing is decoded: a host with an escape is not
/// one of the hosts the rule allows.
struct Parts<'a> {
    scheme: String,
    host: &'a str,
    port: Option<&'a str>,
    has_authority: bool,
    has_userinfo: bool,
}

fn parts(address: &str) -> Option<Parts<'_>> {
    let (scheme, rest) = address.split_once(':')?;
    if scheme.is_empty()
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return None;
    }
    let scheme = scheme.to_ascii_lowercase();
    let Some(after) = rest.strip_prefix("//") else {
        return Some(Parts {
            scheme,
            host: "",
            port: None,
            has_authority: false,
            has_userinfo: false,
        });
    };
    let authority = after.split(['/', '?', '#']).next().unwrap_or_default();
    let has_userinfo = authority.contains('@');
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(']') || authority.starts_with('[') => {
            (host, Some(port))
        }
        _ => (authority, None),
    };
    Some(Parts {
        scheme,
        host,
        port,
        has_authority: true,
        has_userinfo,
    })
}

/// Decides one address. `port` is the connected server's, or `None` while there is none — then
/// no address of Fire's is shown, only the shell's own pages (W1).
pub fn decide(address: &str, port: Option<u16>, asked: Asked) -> Verdict {
    let Some(parts) = parts(address) else {
        return Verdict::Refuse {
            scheme: "none".to_owned(),
        };
    };
    let refuse = || Verdict::Refuse {
        scheme: parts.scheme.clone(),
    };
    if parts.has_userinfo {
        return refuse();
    }
    if parts.scheme == "https" && parts.has_authority && !parts.host.is_empty() {
        return Verdict::Browser;
    }
    if asked == Asked::NewWindow {
        return refuse();
    }
    let own = OWN_PAGES.iter().any(|(scheme, host)| {
        parts.scheme == *scheme && parts.host == *host && parts.port.is_none()
    });
    if own {
        return Verdict::Show;
    }
    let fire = port.is_some_and(|port| {
        parts.scheme == "http"
            && parts.host == "127.0.0.1"
            && parts.port == Some(port.to_string().as_str())
    });
    if fire { Verdict::Show } else { refuse() }
}

/// Whether a download may start: never (D-F16-8).
pub const fn download_allowed() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: Option<u16> = Some(3473);

    fn refused(scheme: &str) -> Verdict {
        Verdict::Refuse {
            scheme: scheme.to_owned(),
        }
    }

    #[test]
    fn fire_s_exact_origin_and_the_shell_s_pages_are_shown() {
        for address in [
            "http://127.0.0.1:3473/",
            "http://127.0.0.1:3473/#launch=fire_lch_0",
            "http://127.0.0.1:3473/assets/index.js",
            "http://127.0.0.1:3473",
            "tauri://localhost/index.html",
            "http://tauri.localhost/index.html",
        ] {
            assert_eq!(
                decide(address, PORT, Asked::Navigation),
                Verdict::Show,
                "{address}"
            );
        }
        // With no server connected, only the shell's own pages.
        assert_eq!(
            decide("http://127.0.0.1:3473/", None, Asked::Navigation),
            refused("http")
        );
        assert_eq!(
            decide("tauri://localhost/", None, Asked::Navigation),
            Verdict::Show
        );
    }

    #[test]
    fn https_goes_to_the_system_s_browser() {
        assert_eq!(
            decide("https://huggingface.co/licence", PORT, Asked::Navigation),
            Verdict::Browser
        );
        assert_eq!(
            decide("HTTPS://ever.co/device", PORT, Asked::Navigation),
            Verdict::Browser
        );
        assert_eq!(
            decide("https://user@ever.co/", PORT, Asked::Navigation),
            refused("https")
        );
        assert_eq!(
            decide("https:relative", PORT, Asked::Navigation),
            refused("https")
        );
    }

    #[test]
    fn every_other_scheme_host_and_port_is_refused() {
        for (address, scheme) in [
            ("http://127.0.0.1:3474/", "http"),
            ("http://127.0.0.1/", "http"),
            ("http://localhost:3473/", "http"),
            ("http://127.0.0.2:3473/", "http"),
            ("http://127.0.0.1:3473@evil.example/", "http"),
            ("http://evil.example/", "http"),
            ("http://tauri.localhost:8080/", "http"),
            ("file:///C:/Windows/win.ini", "file"),
            ("data:text/html,hi", "data"),
            ("javascript:alert(1)", "javascript"),
            ("ms-settings:privacy", "ms-settings"),
            ("ftp://example.com/", "ftp"),
            ("about:blank", "about"),
        ] {
            assert_eq!(
                decide(address, PORT, Asked::Navigation),
                refused(scheme),
                "{address}"
            );
        }
        assert_eq!(
            decide("no scheme here", PORT, Asked::Navigation),
            refused("none")
        );
        assert!(!download_allowed());
    }

    #[test]
    fn a_new_window_is_treated_as_a_link() {
        assert_eq!(
            decide("https://ever.co/", PORT, Asked::NewWindow),
            Verdict::Browser
        );
        assert_eq!(
            decide("http://127.0.0.1:3473/", PORT, Asked::NewWindow),
            refused("http")
        );
        assert_eq!(
            decide("tauri://localhost/", PORT, Asked::NewWindow),
            refused("tauri")
        );
    }
}
