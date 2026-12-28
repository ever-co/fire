// SPDX-License-Identifier: Apache-2.0
//! Why a fetch did not produce bytes.
//!
//! The variants are split the way a caller needs them rather than the way the client reports
//! them: a reply that is over the cap is its own thing, because to the knowledge base that is a
//! refusal of the content and not a network problem, and everything else is "it could not be
//! fetched" with a sentence a user can act on.
//!
//! No variant carries a token, a header or a response body. A message from here can go into the
//! journal, and the journal is not a place for a credential.

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, NetError>;

/// Why a fetch did not produce bytes.
#[derive(Debug, thiserror::Error)]
pub enum NetError {
    /// The address is not one this client will open: not `https`, or not an address at all.
    ///
    /// Plain `http` is refused rather than upgraded. An address Fire fetches from is pinned in
    /// signed data, so one that arrives without TLS is a mistake worth stopping for.
    #[error("{0} is not an https address this client will open")]
    NotHttps(String),

    /// The reply was larger than the caller said it could be.
    ///
    /// This is an error and never a truncation: the caller asked for a whole file, and half of
    /// one would fail its hash check later in a way that says nothing useful.
    #[error("{url} is larger than the {max_bytes} bytes allowed for it")]
    TooLarge {
        /// The address.
        url: String,
        /// The cap the caller set.
        max_bytes: u64,
    },

    /// The server answered, but not with a success.
    #[error("{url} answered {status}")]
    Status {
        /// The address.
        url: String,
        /// The status code.
        status: u16,
    },

    /// The fetch ran out of time.
    #[error("{url} did not answer in time")]
    Timeout {
        /// The address.
        url: String,
    },

    /// The address could not be reached.
    #[error("{url} could not be reached: {detail}")]
    Unreachable {
        /// The address.
        url: String,
        /// What the client reported, in one line.
        detail: String,
    },

    /// The connection was made but could not be secured.
    ///
    /// Its own variant, and never retried: an untrusted certificate is the one failure here that
    /// might be an attempt to interpose, and it must read as that rather than as a flaky line.
    #[error("{url} could not be secured: {detail}")]
    Tls {
        /// The address.
        url: String,
        /// What the client reported, in one line.
        detail: String,
    },
}

impl NetError {
    /// A stable short name, for a journal entry and for a test to assert on.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::NotHttps(_) => "not-https",
            Self::TooLarge { .. } => "too-large",
            Self::Status { .. } => "status",
            Self::Timeout { .. } => "timeout",
            Self::Unreachable { .. } => "unreachable",
            Self::Tls { .. } => "tls",
        }
    }

    /// Whether a second attempt could plausibly do better.
    ///
    /// Only a failure to reach the other end qualifies. A status came from a server that is
    /// answering and has made up its mind; a reply over the cap and an address that is not
    /// `https` are decisions of ours and will be the same next time. Retrying those would
    /// double the wait before a user is told what is actually wrong.
    pub const fn is_worth_retrying(&self) -> bool {
        match self {
            Self::Timeout { .. } | Self::Unreachable { .. } => true,
            Self::NotHttps(_) | Self::TooLarge { .. } | Self::Status { .. } | Self::Tls { .. } => {
                false
            }
        }
    }

    /// The address the fetch was for.
    pub fn url(&self) -> &str {
        match self {
            Self::NotHttps(url)
            | Self::TooLarge { url, .. }
            | Self::Status { url, .. }
            | Self::Timeout { url }
            | Self::Unreachable { url, .. }
            | Self::Tls { url, .. } => url,
        }
    }
}

/// A one-line description of a client error, with nothing in it that could be a credential.
///
/// The client's own `Display` is already short, but it is written for a developer; this keeps
/// the shape a user sees stable even when the client's wording changes under us.
pub(crate) fn one_line(error: &ureq::Error) -> String {
    let text = error.to_string();
    let first = text.lines().next().unwrap_or("the connection failed");
    // A long line in the journal helps nobody, and a borrowed message could in principle carry
    // something from the server.
    if first.len() > 200 {
        let mut cut = 200;
        while !first.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}…", &first[..cut])
    } else {
        first.to_owned()
    }
}
