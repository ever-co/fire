// SPDX-License-Identifier: Apache-2.0
//! Signing in to Ever (spec F08): with Ever ID by default, or with Rauthy (D-F08-19, D-F08-20).
//!
//! Being signed in buys exactly one thing: the free hosted brain. Nothing else in Fire needs an
//! account, the local and `none` paths never ask for one, and no other crate depends on this one —
//! the `ever` brain reads a [`TokenProvider`](fire_brain::transport::TokenProvider), which
//! [`Session`] implements.
//!
//! # What is kept, and what is not
//!
//! The refresh token and the per-device key go to `fire-state`'s secret store. The access token
//! lives in memory and is never written down. No token, no code and no key appears in a file, a
//! debug line or an error message; the device user code is shown in Fire's own output, to the
//! person, and nowhere else.
//!
//! # What is built, and what is not
//!
//! Both flows, the proof key, the metadata rules, the polling, the refresh and the revocation are
//! built and tested here against a recorded transport; no test of this crate opens a socket out of
//! the machine. The outbound calls go through whatever [`Transport`](fire_brain::transport::Transport)
//! the caller hands in: the command line's is Fire's one HTTPS client (spec F07, D-F07-28). The
//! loopback listener is a real socket, because it has to be.

#![forbid(unsafe_code)]

pub mod device;
pub mod error;
pub mod flow;
pub mod issuer;
pub mod loopback;
pub mod pkce;
pub mod provider;
pub mod session;
pub mod store;
pub mod token;

pub use device::DeviceFlow;
pub use error::AuthError;
pub use flow::{Account, BROWSER_DEADLINE};
pub use issuer::{ISSUER_ENV, Issuer, Metadata, SCOPE};
pub use loopback::{Loopback, open_browser};
pub use pkce::Verifier;
pub use provider::{
    AuthConfig, CLIENT_ID_ENV, Client, EVER_ID_CLIENT_ID, EVER_ID_ISSUER, EVER_ID_SCOPE,
    EVER_ID_STAGE_CLIENT_ID, EVER_ID_STAGE_ISSUER, PROVIDER_ENV, Provider, RAUTHY_CLIENT_ID,
    RAUTHY_ISSUER,
};
pub use session::{Session, Status, sign_out};
pub use store::{StoredAuth, ensure_device_key, load_refresh, read_auth};
pub use token::TokenSet;

#[cfg(test)]
mod tests {
    /// Fire is a public client: there is no client secret in the binary, the installers or the
    /// repository (spec F08, D-F08-1). This test reads this crate's own sources and says so.
    #[test]
    fn the_client_is_public_and_carries_no_secret() {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut checked = 0;
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().and_then(|it| it.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            checked += 1;
            for line in text.lines() {
                // The field name appears in two tests that assert it is *absent* from a request.
                assert!(
                    !line.contains("client_secret") || line.contains("assert"),
                    "{}: {line}",
                    path.display()
                );
            }
        }
        assert!(checked >= 8, "the sweep read {checked} files");
    }
}
