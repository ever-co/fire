// SPDX-License-Identifier: Apache-2.0
//! Bind the one-use launch to the local account opening the browser (D-F12-147).
//! Only the Linux handoff relies on the kernel's TCP tables. Other platforms
//! protect the handoff itself and retain the same one-use token protocol.

use std::net::TcpStream;
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Account {
    #[cfg(target_os = "linux")]
    uid: u32,
}

#[cfg(not(target_os = "linux"))]
impl Account {
    // The shared caller must reject a failed UID lookup on Linux.
    #[expect(clippy::unnecessary_wraps)]
    pub(crate) fn server() -> Option<Self> {
        Some(Self {})
    }

    pub(crate) fn requester(_stream: &TcpStream, _root: &Path) -> Option<Self> {
        Self::server()
    }

    pub(crate) fn peer(_stream: &TcpStream) -> Option<Self> {
        Self::server()
    }
}

#[cfg(target_os = "linux")]
mod linux;
