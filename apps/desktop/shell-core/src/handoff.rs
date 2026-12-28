// SPDX-License-Identifier: Apache-2.0
//! The window is handed its session in a launch address that only `fire` makes (spec F16,
//! D-F16-5, W1, W4).
//!
//! The shell sends the window to the address `fire open` printed and keeps nothing of it: not
//! the address, not the token. What it keeps is which server the window's page opened its
//! session on, and when — so that, when the person next shows the window and that server has
//! been replaced or the session is near its end, the window is sent to a new address first. It
//! is never sent anywhere while it is shown: a person in the middle of a review keeps their page.

/// The clock, in seconds. The program's is the system's; a test's is moved by the test.
pub trait Clock: Send + Sync {
    /// Now, in seconds from any fixed point.
    fn now_s(&self) -> u64;
}

/// A session is twelve hours (F12 D-F12-15): the window is renewed after eleven.
pub const RENEW_AFTER_S: u64 = 11 * 60 * 60;

/// What the shell remembers of the page it handed the window: never the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Handed {
    /// The server the page's session is on.
    pub server_id: Option<String>,
    /// When the window was sent there.
    pub at_s: u64,
}

/// When the window is shown, whether it needs a new address first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnShow {
    /// It shows what it has.
    Keep,
    /// It is sent to a new launch address first.
    Renew,
}

/// Decides, as the window is about to be shown, whether it needs a new address: when it has none,
/// when the server it was handed is not the one that answers now, or when eleven hours have
/// passed. `shown`: the window is already shown, and is never renewed then.
pub fn on_show(
    handed: Option<&Handed>,
    server_now: Option<&str>,
    clock: &dyn Clock,
    shown: bool,
) -> OnShow {
    if shown {
        return OnShow::Keep;
    }
    let Some(handed) = handed else {
        return OnShow::Renew;
    };
    let other_server = server_now.is_some() && handed.server_id.as_deref() != server_now;
    let old = clock.now_s().saturating_sub(handed.at_s) >= RENEW_AFTER_S;
    if other_server || old {
        OnShow::Renew
    } else {
        OnShow::Keep
    }
}

/// The window, as the hand-off sees it. The program's navigates its web view.
pub trait Window {
    /// Sends the window to `address`. The address leaves the shell here and nowhere else.
    fn navigate(&self, address: &str);
}

/// Hands the window the address `fire open` printed, and returns what is kept of it.
pub fn hand(window: &dyn Window, opened: crate::fire::Opened, clock: &dyn Clock) -> Handed {
    window.navigate(&opened.address);
    Handed {
        server_id: opened.server_id,
        at_s: clock.now_s(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Mutex;

    use super::*;
    use crate::fakes::{FakeClock, FakeFire, printed};
    use crate::fire::Opened;
    use crate::log::Log;
    use crate::state::{self, Mode, ShellState};

    #[derive(Default)]
    struct Recording(Mutex<Vec<String>>);

    impl Window for Recording {
        fn navigate(&self, address: &str) {
            self.0.lock().unwrap().push(address.to_owned());
        }
    }

    const SERVER: &str = "srv_01JD3W5N8Q0000000000000001";
    const OTHER: &str = "srv_01JD3W5N8Q0000000000000002";

    fn opened(n: u32, server: &str) -> Opened {
        serde_json::from_str(&printed::opened(n, server)).unwrap()
    }

    #[test]
    fn the_window_goes_only_to_the_address_fire_open_printed() {
        let fire = FakeFire::new();
        fire.answer("open --no-browser --json", 0, &printed::opened(7, SERVER));
        let ShellState::Connected(opened) = state::open(&fire, &Mode::Service, 0) else {
            panic!("not connected")
        };
        let window = Recording::default();
        let clock = FakeClock::default();
        let handed = hand(&window, opened, &clock);
        let expected: Opened = serde_json::from_str(&printed::opened(7, SERVER)).unwrap();
        assert_eq!(*window.0.lock().unwrap(), [expected.address]);
        assert_eq!(handed.server_id.as_deref(), Some(SERVER));
    }

    #[test]
    fn no_log_error_or_notification_holds_an_address_or_token_after_ten_mints() {
        let window = Recording::default();
        let clock = FakeClock::default();
        let log = Log::default();
        let mut kept = Vec::new();
        for n in 1..=10 {
            let opened = opened(n, SERVER);
            log.ran("open", Some(0));
            kept.push(format!("{opened:?}"));
            let handed = hand(&window, opened, &clock);
            kept.push(format!("{handed:?}"));
            log.state(&ShellState::Connected(
                serde_json::from_str(&printed::opened(n, SERVER)).unwrap(),
            ));
        }
        kept.extend(log.lines());
        kept.extend(
            [
                crate::words::notification::APPROVAL,
                crate::words::notification::ELEVATION,
            ]
            .map(str::to_owned),
        );
        for text in &kept {
            assert!(!text.contains("launch"), "{text}");
            assert!(!text.contains("fire_lch_"), "{text}");
            assert!(!text.contains('#'), "{text}");
        }
        assert_eq!(window.0.lock().unwrap().len(), 10);
    }

    #[test]
    fn a_window_of_another_server_or_older_than_eleven_hours_is_renewed_when_next_shown() {
        let clock = FakeClock::default();
        assert_eq!(on_show(None, Some(SERVER), &clock, false), OnShow::Renew);
        let handed = hand(&Recording::default(), opened(1, SERVER), &clock);
        assert_eq!(
            on_show(Some(&handed), Some(SERVER), &clock, false),
            OnShow::Keep
        );
        assert_eq!(
            on_show(Some(&handed), Some(OTHER), &clock, false),
            OnShow::Renew
        );
        clock.advance(RENEW_AFTER_S - 1);
        assert_eq!(
            on_show(Some(&handed), Some(SERVER), &clock, false),
            OnShow::Keep
        );
        clock.advance(1);
        assert_eq!(
            on_show(Some(&handed), Some(SERVER), &clock, false),
            OnShow::Renew
        );
    }

    #[test]
    fn a_shown_window_is_never_renewed() {
        let clock = FakeClock::default();
        let handed = hand(&Recording::default(), opened(1, SERVER), &clock);
        clock.advance(RENEW_AFTER_S * 2);
        assert_eq!(
            on_show(Some(&handed), Some(OTHER), &clock, true),
            OnShow::Keep
        );
        assert_eq!(on_show(None, Some(OTHER), &clock, true), OnShow::Keep);
    }
}
