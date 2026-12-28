// SPDX-License-Identifier: Apache-2.0
//! Who is asking: the admin token, launch tokens and sessions (spec F12, D-F12-9 … D-F12-15).
//!
//! Every request to this server carries a token in its `Authorization` header, and there are
//! four kinds:
//!
//! - the **admin token**, which F01 created in the state root and only the file's owner can read;
//! - the **controller token** of an attached machine (spec F19, D-F19-5, D-F19-6), whose digest
//!   `attachment.json` holds: accepted where the admin token is, except where a launch token or a
//!   session is minted, so that a controller's requests are told apart from the person's;
//! - a **launch token**, minted for the admin token's holder, good for sixty seconds and for
//!   exactly one thing: opening a session;
//! - a **session token**, which is what a page holds, lives in this process's memory and nowhere
//!   else, and can read but cannot mint.
//!
//! # How a token is compared
//!
//! The presented token is hashed, and the digest is compared in constant time with the digest of
//! **every** token that is live, never stopping at a match. Hashing first means every comparison
//! is over the same number of bytes whatever was sent; comparing against all of them means the
//! time taken says nothing about which one matched, or whether one did. The server keeps digests
//! only: the admin token itself is dropped as soon as it has been hashed.
//!
//! # One answer
//!
//! Nothing in this module says *why* a token was not accepted. A caller learns that the route's
//! door did not open, and the server answers every such caller with the same bytes (D-F12-11).

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use fire_state::SecretValue;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::{Choice, ConditionallySelectable, ConstantTimeEq};

use crate::account::Account;
use crate::error::ApiError;
use crate::limits::Limits;

/// What every admin token starts with (spec F01, D-F01-21).
const ADMIN_PREFIX: &str = "fire_adm_";
/// What every launch token starts with.
const LAUNCH_PREFIX: &str = "fire_lch_";
/// What every session token starts with.
const SESSION_PREFIX: &str = "fire_ses_";
/// Random bytes in a launch or session token: as many as in the admin token.
const TOKEN_BYTES: usize = 32;

/// The path that mints a launch token.
pub(crate) const LAUNCH_TOKENS_PATH: &str = "/fire/v1/launch-tokens";
/// The path that opens a session.
pub(crate) const SESSIONS_PATH: &str = "/fire/v1/sessions";

/// Whether `text` holds the beginning of a Fire token, in any letter case and with or without
/// its underscores percent-encoded. Used to refuse a credential in a URL (D-F12-12).
pub(crate) fn holds_token_prefix(text: &str) -> bool {
    let plain = text.to_ascii_lowercase().replace("%5f", "_");
    // A data-plane key is a credential like the others, and as little a thing for an address.
    [
        ADMIN_PREFIX,
        LAUNCH_PREFIX,
        SESSION_PREFIX,
        fire_types::attachment::CONTROLLER_TOKEN_PREFIX,
        fire_router::keys::PREFIX,
    ]
    .iter()
    .any(|prefix| plain.contains(prefix))
}

/// What a launch token is handed over as: the body of `POST /fire/v1/launch-tokens`.
///
/// This and [`Session`] are the only two documents of the server that hold a token, because
/// handing one over is what they are for.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LaunchToken {
    /// The token. It opens one session, once.
    pub launch_token: String,
    /// How long it can be used, in seconds.
    pub expires_in_s: u64,
    /// The server the token opens a session on (`AR-F12-F16-2`): `Status.server_id` of the
    /// server that minted it. Absent in an answer of a server older than M7.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<fire_types::ServerId>,
}

/// What a session is handed over as: the body of `POST /fire/v1/sessions`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Session {
    /// The token a page sends in `Authorization: Bearer` from now on.
    pub session_token: String,
    /// How long it lasts, in seconds, unless the server stops first.
    pub expires_in_s: u64,
}

impl std::fmt::Debug for LaunchToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LaunchToken([redacted])")
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session([redacted])")
    }
}

/// Who a token turned out to belong to.
///
/// The two members that let something be minted carry a proof that only [`Tokens::present`] can
/// make, so the functions that mint cannot be called for a caller who was not checked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Presented {
    /// The admin token.
    Admin(AdminProof),
    /// The controller token of the attachment (spec F19, D-F19-5).
    Controller,
    /// A live session.
    Session,
    /// A live launch token. It has been spent by being looked at.
    Launch(LaunchProof),
    /// Nothing this server knows.
    Nothing,
}

impl Presented {
    /// Whether this caller may read a resource: the admin token, the controller token or a live
    /// session.
    pub(crate) const fn may_read(&self) -> bool {
        matches!(self, Self::Admin(_) | Self::Controller | Self::Session)
    }

    /// Which token holder this is, for a route that records who acted (spec F19, D-F19-40): the
    /// admin token's or the controller's. A session, a launch token and nothing are no holder.
    pub(crate) const fn holder(&self) -> Option<fire_types::ActedBy> {
        match self {
            Self::Admin(_) => Some(fire_types::ActedBy::Admin),
            Self::Controller => Some(fire_types::ActedBy::Controller),
            _ => None,
        }
    }
}

/// Proof that the admin token was presented.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct AdminProof(());

/// Proof that a live launch token was presented, and spent.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LaunchProof(Account);

impl LaunchProof {
    /// Consume the proof even if the opening account cannot be established.
    fn redeem(self, client: Option<Account>) -> Result<(), ApiError> {
        if client == Some(self.0) {
            Ok(())
        } else {
            Err(ApiError::unauthorised())
        }
    }
}

/// The digest a token is compared by.
type TokenDigest = [u8; 32];

/// One live launch token or session.
struct Live {
    digest: TokenDigest,
    expires: Instant,
}

#[derive(Default)]
struct Minted {
    launch: VecDeque<(Live, Account)>,
    sessions: VecDeque<Live>,
}

/// The controller token's digest as `attachment.json` held it, and what the file was when it
/// was read (spec F19, D-F19-37).
#[derive(Default)]
struct ControllerDigest {
    /// The file's length, modification and creation times when it was read; `None`: absent.
    stamp: Option<(u64, Option<SystemTime>, Option<SystemTime>)>,
    /// Whether it was read at all yet.
    read: bool,
    /// The digest. `None`: not attached.
    digest: Option<TokenDigest>,
    /// Whether the attachment gives the controller the metrics and the telemetry (D-F19-24).
    telemetry: bool,
}

/// Every token this server accepts.
pub(crate) struct Tokens {
    admin: TokenDigest,
    /// `attachment.json` of the state root, when the server has one.
    attachment: Option<PathBuf>,
    controller: Mutex<ControllerDigest>,
    minted: Mutex<Minted>,
    limits: Limits,
}

impl std::fmt::Debug for Tokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Tokens([redacted])")
    }
}

impl Tokens {
    /// Starts with the admin token and nothing minted.
    pub(crate) fn new(admin: &SecretValue, limits: &Limits) -> Self {
        Self {
            admin: digest(admin.expose().as_bytes()),
            attachment: None,
            controller: Mutex::new(ControllerDigest::default()),
            minted: Mutex::new(Minted::default()),
            limits: limits.clone(),
        }
    }

    /// The same, reading the controller token's digest from the root's `attachment.json` (spec
    /// F19, D-F19-37).
    pub(crate) fn of_root(admin: &SecretValue, limits: &Limits, root: &std::path::Path) -> Self {
        Self {
            attachment: Some(root.join(fire_state::layout::files::ATTACHMENT)),
            ..Self::new(admin, limits)
        }
    }

    /// The controller token's digest in force: read again when the file changed since it was
    /// last read, or when `again` says the attachment was just changed (D-F19-37). A file that
    /// cannot be read as an attachment holds no token.
    pub(crate) fn controller_digest(&self, again: bool) -> Option<TokenDigest> {
        let path = self.attachment.as_ref()?;
        let stamp = std::fs::metadata(path)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok(), meta.created().ok()));
        let mut cached = self
            .controller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if again || !cached.read || cached.stamp != stamp {
            cached.read = true;
            cached.stamp = stamp;
            let attachment = std::fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<fire_types::Attachment>(&bytes).ok());
            cached.telemetry = attachment
                .as_ref()
                .is_some_and(|attachment| attachment.telemetry_to_controller);
            cached.digest = attachment
                .and_then(|attachment| hex_digest(attachment.controller_token_sha256.as_str()));
        }
        cached.digest
    }

    /// Whether the attachment gives the controller the metrics and the telemetry feed (spec F19,
    /// D-F19-24), as the file said when the digest was last read.
    pub(crate) fn controller_reads_telemetry(&self) -> bool {
        let _ = self.controller_digest(false);
        self.controller
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .telemetry
    }

    /// Mints a launch token, for the holder of the admin token.
    pub(crate) fn mint_launch(
        &self,
        _admin: &AdminProof,
        account: Account,
        now: Instant,
        server_id: fire_types::ServerId,
    ) -> Result<LaunchToken, ApiError> {
        let token = generate(LAUNCH_PREFIX)?;
        let mut minted = self.lock();
        minted.launch.push_back((
            Live {
                digest: digest(token.as_bytes()),
                expires: now + self.limits.launch_ttl,
            },
            account,
        ));
        while minted.launch.len() > self.limits.max_launch_tokens {
            minted.launch.pop_front();
        }
        Ok(LaunchToken {
            launch_token: token,
            expires_in_s: self.limits.launch_ttl.as_secs(),
            server_id: Some(server_id),
        })
    }

    /// Mints a launch token for the process that read the admin token itself, to start this
    /// server (D-F12-76): it is the admin token's holder, as a request that presents it is.
    pub(crate) fn mint_launch_as_owner(
        &self,
        now: Instant,
        server_id: fire_types::ServerId,
    ) -> Result<LaunchToken, ApiError> {
        let account = Account::server().ok_or_else(ApiError::unauthorised)?;
        self.mint_launch(&AdminProof(()), account, now, server_id)
    }

    /// Opens a session, for the presenter of a launch token. The proof is taken by value: one
    /// launch token, one session.
    pub(crate) fn open_session(
        &self,
        launch: LaunchProof,
        client: Option<Account>,
        now: Instant,
    ) -> Result<Session, ApiError> {
        launch.redeem(client)?;
        let token = generate(SESSION_PREFIX)?;
        let mut minted = self.lock();
        minted.sessions.push_back(Live {
            digest: digest(token.as_bytes()),
            expires: now + self.limits.session_ttl,
        });
        while minted.sessions.len() > self.limits.max_sessions {
            minted.sessions.pop_front();
        }
        Ok(Session {
            session_token: token,
            expires_in_s: self.limits.session_ttl.as_secs(),
        })
    }

    /// Works out whose token was presented, in constant time over everything that is live.
    ///
    /// A launch token is spent here, by its first presentation and wherever that is: a launch
    /// token that turns up at a resource has been seen by something that was not meant to have
    /// it, and must not open a session afterwards (D-F12-14).
    pub(crate) fn present(&self, authorization: &[String], now: Instant) -> Presented {
        // A request without a usable header is compared all the same, as the empty token, which
        // matches nothing: the work done does not depend on what was wrong with the header.
        let presented = digest(bearer(authorization).unwrap_or_default().as_bytes());

        let mut minted = self.lock();
        // Expiry depends on the clock and on nothing the caller sent.
        minted.launch.retain(|(live, _)| live.expires > now);
        minted.sessions.retain(|live| live.expires > now);

        let admin = self.admin.ct_eq(&presented);
        // A machine that is not attached is compared with a digest nobody holds all the same, and
        // the answer is then discarded by a value that does not depend on what was presented.
        let controller_digest = self.controller_digest(false);
        let attached = Choice::from(u8::from(controller_digest.is_some()));
        let controller = controller_digest.unwrap_or([0xff; 32]).ct_eq(&presented) & attached;
        let mut session = Choice::from(0);
        for live in &minted.sessions {
            session |= live.digest.ct_eq(&presented);
        }
        // Which launch token matched, picked without a branch on the comparison; `u64::MAX` is
        // "none", which no queue of eight reaches.
        let mut spent = u64::MAX;
        for (index, (live, _)) in (0_u64..).zip(&minted.launch) {
            let hit = live.digest.ct_eq(&presented);
            spent = u64::conditional_select(&spent, &index, hit);
        }
        // Out of range for "none", so nothing is removed then.
        let launch = usize::try_from(spent)
            .ok()
            .and_then(|index| minted.launch.remove(index));

        if bool::from(admin) {
            Presented::Admin(AdminProof(()))
        } else if bool::from(controller) {
            Presented::Controller
        } else if bool::from(session) {
            Presented::Session
        } else if let Some((_, account)) = launch {
            Presented::Launch(LaunchProof(account))
        } else {
            Presented::Nothing
        }
    }

    /// The minted tokens. A panic while the lock was held cannot have left them half-changed in
    /// a way that matters — every change is a push or a removal — so a poisoned lock is used.
    fn lock(&self) -> std::sync::MutexGuard<'_, Minted> {
        self.minted
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// How many launch tokens and sessions are live. For tests of the caps.
    #[cfg(test)]
    fn live(&self) -> (usize, usize) {
        let minted = self.lock();
        (minted.launch.len(), minted.sessions.len())
    }
}

/// Proof that a live data-plane key was presented (spec F11, D-F11-5; D-F12-33).
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KeyProof {
    /// The stored key that matched. `None`: the key a run made in memory for itself, which
    /// has no id because it is never stored.
    pub(crate) key_id: Option<fire_types::KeyId>,
}

/// Works out whether the presented credential is a live data-plane key, in constant time over
/// every live key (D-F12-10).
///
/// The presented text is hashed first, so every comparison is of thirty-two bytes whatever was
/// sent — nothing, a token of another kind, a key that was revoked, a key of the right shape
/// that is not one. It is then compared with **every** live digest and with the run's own:
/// no comparison is skipped after a match, none is skipped for a credential of the wrong
/// shape, and which key matched is picked without a branch on any comparison. The one branch
/// on the outcome is the last line. Nothing here is logged, and nothing is returned that says
/// why a credential did not match.
pub(crate) fn present_key(
    authorization: &[String],
    live: &[fire_router::keys::LiveKey],
    run: Option<[u8; 32]>,
) -> Option<KeyProof> {
    let presented = digest(bearer(authorization).unwrap_or_default().as_bytes());

    let mut stored = Choice::from(0);
    // Which stored key matched; `u64::MAX` is "none", which no list of keys reaches.
    let mut which = u64::MAX;
    for (index, key) in (0_u64..).zip(live) {
        let hit = key.sha256.ct_eq(&presented);
        stored |= hit;
        which = u64::conditional_select(&which, &index, hit);
    }
    // A server with no run's key compares with a digest of nothing all the same, and the
    // result is then discarded by a value that does not depend on what was presented.
    let has_run = Choice::from(u8::from(run.is_some()));
    let run = run.unwrap_or([0; 32]).ct_eq(&presented) & has_run;

    if !bool::from(stored | run) {
        return None;
    }
    Some(KeyProof {
        key_id: usize::try_from(which)
            .ok()
            .and_then(|index| live.get(index))
            .map(|key| key.key_id),
    })
}

/// The token of `Authorization: Bearer <token>`, when there is exactly one such header.
fn bearer(authorization: &[String]) -> Option<&str> {
    let [header] = authorization else {
        return None;
    };
    let (scheme, token) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    Some(token.trim())
}

fn digest(token: &[u8]) -> TokenDigest {
    Sha256::digest(token).into()
}

/// 64 hexadecimal characters as the 32 bytes they spell.
fn hex_digest(text: &str) -> Option<TokenDigest> {
    let bytes = text.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0_u8; 32];
    let (pairs, _) = bytes.as_chunks::<2>();
    for (slot, pair) in out.iter_mut().zip(pairs) {
        let text = std::str::from_utf8(pair).ok()?;
        *slot = u8::from_str_radix(text, 16).ok()?;
    }
    Some(out)
}

/// A new token: the prefix and 64 hexadecimal characters from the operating system's random
/// source. A machine that gives no random bytes gets no token.
fn generate(prefix: &str) -> Result<String, ApiError> {
    let mut bytes = [0_u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|_| ApiError::failed())?;
    let mut token = String::with_capacity(prefix.len() + TOKEN_BYTES * 2);
    token.push_str(prefix);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const ADMIN: &str = "fire_adm_00000000000000000000000000000000000000000000000000000000000000ab";

    /// Every kind of token the server knows is one the redactor removes by its shape (spec F01,
    /// D-F01-53), and the two lists are the same five.
    #[test]
    fn every_token_the_server_knows_is_one_the_redactor_knows() {
        let known = [
            ADMIN_PREFIX,
            LAUNCH_PREFIX,
            SESSION_PREFIX,
            fire_types::attachment::CONTROLLER_TOKEN_PREFIX,
            fire_router::keys::PREFIX,
        ];
        for prefix in known {
            assert!(
                fire_state::redact::FIRE_TOKEN_PREFIXES.contains(&prefix),
                "{prefix}"
            );
            assert!(holds_token_prefix(prefix), "{prefix}");
        }
        for prefix in fire_state::redact::FIRE_TOKEN_PREFIXES {
            assert!(known.contains(&prefix), "{prefix}");
        }
    }

    fn tokens() -> Tokens {
        Tokens::new(&SecretValue::new(ADMIN), &Limits::default())
    }

    fn header(token: &str) -> Vec<String> {
        vec![format!("Bearer {token}")]
    }

    /// Mints a launch token as the admin token's holder would.
    fn mint(tokens: &Tokens, now: Instant) -> LaunchToken {
        match tokens.present(&header(ADMIN), now) {
            Presented::Admin(proof) => tokens
                .mint_launch(
                    &proof,
                    Account::server().unwrap(),
                    now,
                    fire_types::ServerId::generate(),
                )
                .unwrap(),
            other => panic!("the admin token was not recognised: {other:?}"),
        }
    }

    /// Exchanges a launch token for a session, or says that the door did not open.
    fn open(tokens: &Tokens, launch: &str, now: Instant) -> Option<Session> {
        match tokens.present(&header(launch), now) {
            Presented::Launch(proof) => {
                Some(tokens.open_session(proof, Account::server(), now).unwrap())
            }
            _ => None,
        }
    }

    fn reads(tokens: &Tokens, authorization: &[String], now: Instant) -> bool {
        tokens.present(authorization, now).may_read()
    }

    #[test]
    fn the_admin_token_reads_and_nothing_else_does() {
        let tokens = tokens();
        let now = Instant::now();
        assert!(reads(&tokens, &header(ADMIN), now));
        assert!(reads(&tokens, &[format!("bearer  {ADMIN} ")], now));

        let first_differs = ADMIN.replacen('f', "g", 1);
        let last_differs = format!("{}c", &ADMIN[..ADMIN.len() - 1]);
        for wrong in [
            Vec::new(),
            vec![String::new()],
            vec![ADMIN.to_owned()],
            vec![format!("Basic {ADMIN}")],
            vec![format!("Bearer{ADMIN}")],
            header(""),
            header(&first_differs),
            header(&last_differs),
            header(&ADMIN[..ADMIN.len() - 1]),
            header(&format!("{ADMIN}0")),
            // Two headers are no header: the server does not choose between them.
            vec![format!("Bearer {ADMIN}"), format!("Bearer {ADMIN}")],
        ] {
            assert_eq!(tokens.present(&wrong, now), Presented::Nothing, "{wrong:?}");
        }
    }

    #[test]
    fn an_unknown_or_different_account_spends_the_launch_without_getting_a_session() {
        let tokens = tokens();
        let now = Instant::now();
        let check_rejection = |client| {
            let launch = mint(&tokens, now).launch_token;
            let Presented::Launch(proof) = tokens.present(&header(&launch), now) else {
                panic!("expected the new launch token")
            };
            assert!(tokens.open_session(proof, client, now).is_err());
            assert!(open(&tokens, &launch, now).is_none());
        };
        check_rejection(None);
        #[cfg(target_os = "linux")]
        check_rejection(Some(Account::other_for_test()));
    }

    #[test]
    fn a_launch_token_opens_one_session_once() {
        let tokens = tokens();
        let now = Instant::now();
        let launch = mint(&tokens, now);
        assert!(launch.launch_token.starts_with(LAUNCH_PREFIX));
        assert_eq!(launch.launch_token.len(), LAUNCH_PREFIX.len() + 64);
        assert_eq!(launch.expires_in_s, 60);

        let session = open(&tokens, &launch.launch_token, now).unwrap();
        assert!(session.session_token.starts_with(SESSION_PREFIX));
        assert_eq!(session.session_token.len(), SESSION_PREFIX.len() + 64);
        assert!(reads(&tokens, &header(&session.session_token), now));

        // Spent.
        assert!(open(&tokens, &launch.launch_token, now).is_none());
        assert_eq!(tokens.live(), (0, 1));
    }

    #[test]
    fn a_launch_token_shown_at_the_wrong_door_is_spent() {
        let tokens = tokens();
        let now = Instant::now();
        let launch = mint(&tokens, now);
        // It reads nothing …
        assert!(!reads(&tokens, &header(&launch.launch_token), now));
        // … and it opens nothing afterwards.
        assert!(open(&tokens, &launch.launch_token, now).is_none());
        assert_eq!(tokens.live(), (0, 0));
    }

    #[test]
    fn a_session_is_not_the_admin_token_and_not_a_launch_token() {
        let tokens = tokens();
        let now = Instant::now();
        let launch = mint(&tokens, now);
        let session = open(&tokens, &launch.launch_token, now).unwrap();
        // The only member a session can be is the one that mints nothing.
        assert_eq!(
            tokens.present(&header(&session.session_token), now),
            Presented::Session
        );
        // And the admin token is not a launch token: it opens no session.
        assert!(open(&tokens, ADMIN, now).is_none());
    }

    #[test]
    fn launch_tokens_and_sessions_expire() {
        let tokens = tokens();
        let now = Instant::now();
        let launch = mint(&tokens, now);
        assert!(open(&tokens, &launch.launch_token, now + Duration::from_secs(61)).is_none());

        let launch = mint(&tokens, now);
        let opened = now + Duration::from_secs(59);
        let session = open(&tokens, &launch.launch_token, opened).unwrap();
        let before = opened + Duration::from_secs(12 * 3600 - 1);
        let after = opened + Duration::from_secs(12 * 3600 + 1);
        assert!(reads(&tokens, &header(&session.session_token), before));
        assert!(!reads(&tokens, &header(&session.session_token), after));
        // The admin token does not expire.
        assert!(reads(&tokens, &header(ADMIN), after));
    }

    #[test]
    fn one_more_than_the_cap_drops_the_oldest() {
        let tokens = tokens();
        let now = Instant::now();
        let limits = Limits::default();

        let launches: Vec<_> = (0..=limits.max_launch_tokens)
            .map(|_| mint(&tokens, now))
            .collect();
        assert_eq!(tokens.live().0, limits.max_launch_tokens);
        // The first one minted is the one that went.
        assert!(open(&tokens, &launches[0].launch_token, now).is_none());
        assert!(open(&tokens, &launches[1].launch_token, now).is_some());

        let sessions: Vec<_> = (0..=limits.max_sessions)
            .map(|_| {
                let launch = mint(&tokens, now);
                open(&tokens, &launch.launch_token, now).unwrap()
            })
            .collect();
        assert_eq!(tokens.live().1, limits.max_sessions);
        assert!(!reads(&tokens, &header(&sessions[0].session_token), now));
        assert!(reads(&tokens, &header(&sessions[1].session_token), now));
        assert!(reads(
            &tokens,
            &header(&sessions[limits.max_sessions].session_token),
            now
        ));
    }

    #[test]
    fn the_match_is_found_wherever_it_sits_among_the_live_tokens() {
        let tokens = tokens();
        let now = Instant::now();
        let sessions: Vec<_> = (0..5)
            .map(|_| {
                let launch = mint(&tokens, now);
                open(&tokens, &launch.launch_token, now).unwrap()
            })
            .collect();
        let launches: Vec<_> = (0..5).map(|_| mint(&tokens, now)).collect();
        // First, middle and last of each queue: the answer does not depend on the position.
        for index in [0, 2, 4] {
            assert!(reads(&tokens, &header(&sessions[index].session_token), now));
        }
        for index in [4, 2, 0] {
            assert!(open(&tokens, &launches[index].launch_token, now).is_some());
        }
        // Reading with one session disturbs no other, and each launch token went alone.
        assert_eq!(tokens.live(), (2, 8));
    }

    #[test]
    fn two_tokens_differ_and_debug_output_shows_none() {
        let (a, b) = (
            generate(SESSION_PREFIX).unwrap(),
            generate(SESSION_PREFIX).unwrap(),
        );
        assert_ne!(a, b);
        let session = Session {
            session_token: a.clone(),
            expires_in_s: 1,
        };
        assert!(!format!("{session:?}").contains(&a));
        let launch = LaunchToken {
            launch_token: b.clone(),
            expires_in_s: 1,
            server_id: None,
        };
        assert!(!format!("{launch:?}").contains(&b));
        assert!(!format!("{:?}", tokens()).contains("fire_adm_"));
    }

    /// D-F19-5, D-F19-37: the controller token is the one whose digest `attachment.json` holds,
    /// read again when the file changes; a rotation ends the old one and a detach ends it.
    #[test]
    fn the_controller_token_is_the_attachments_and_ends_with_it() {
        let root = tempfile::tempdir().unwrap();
        let tokens = Tokens::of_root(&SecretValue::new(ADMIN), &Limits::default(), root.path());
        let now = Instant::now();
        let first = format!("fire_ctl_{}", "1".repeat(64));
        let second = format!("fire_ctl_{}", "2".repeat(64));
        assert_eq!(tokens.present(&header(&first), now), Presented::Nothing);

        let write = |token: &str, revision: u64| {
            let mut hex = String::new();
            for byte in digest(token.as_bytes()) {
                let _ = write!(hex, "{byte:02x}");
            }
            let document = serde_json::json!({
                "attachment_id": "att_01JD3W5N8Q0000000000000000",
                "machine_id": "mch_01JD3W5N8Q0000000000000000",
                "controller": { "name": "c" },
                "controller_token_sha256": hex,
                "attached_at": "2026-11-18T10:00:00.000Z",
                "changed_at": "2026-11-18T10:00:00.000Z",
                "changed_by": "admin",
                "revision": revision
            });
            std::fs::write(
                root.path().join("attachment.json"),
                serde_json::to_vec(&document).unwrap(),
            )
            .unwrap();
        };
        write(&first, 1);
        tokens.controller_digest(true);
        assert_eq!(tokens.present(&header(&first), now), Presented::Controller);
        assert!(tokens.present(&header(&first), now).may_read());
        assert_eq!(
            tokens.present(&header(&first), now).holder(),
            Some(fire_types::ActedBy::Controller)
        );
        // The admin token is still the admin token.
        assert!(matches!(
            tokens.present(&header(ADMIN), now),
            Presented::Admin(_)
        ));

        write(&second, 2);
        tokens.controller_digest(true);
        assert_eq!(tokens.present(&header(&first), now), Presented::Nothing);
        assert_eq!(tokens.present(&header(&second), now), Presented::Controller);

        std::fs::remove_file(root.path().join("attachment.json")).unwrap();
        assert_eq!(tokens.present(&header(&second), now), Presented::Nothing);
        // A controller token opens no session.
        assert!(open(&tokens, &second, now).is_none());
    }

    #[test]
    fn a_token_prefix_is_recognised_in_a_url_however_it_is_spelled() {
        for text in [
            "fire_ctl_00",
            "x=fire_adm_00",
            "FIRE_SES_",
            "fire%5Flch%5f00",
            "/a/fire_lch_/b",
        ] {
            assert!(holds_token_prefix(text), "{text}");
        }
        for text in ["", "fire", "fire_", "campfire_admin", "slot=chat"] {
            assert!(!holds_token_prefix(text), "{text}");
        }
    }
}
