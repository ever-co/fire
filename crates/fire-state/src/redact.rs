// SPDX-License-Identifier: Apache-2.0
//! The redactor every write passes through (spec F01, D-F01-20).
//!
//! Two levels. [`Scrub::Secrets`] removes credentials and is applied to every JSON and JSONL
//! write. [`Scrub::SecretsAndIdentity`] also replaces the user's home folder and the machine's
//! host name, and is applied to run records, journals, logs and everything meant to leave the
//! machine.
//!
//! The scanners are written by hand and err on the side of removing too much: a redacted word in
//! a journal costs little, a leaked key costs a lot.

use serde_json::Value;

/// What replaces a credential.
pub const MASK: &str = "[redacted]";
/// What replaces the user's home folder.
pub const HOME_MASK: &str = "~";
/// What replaces the machine's host name.
pub const HOST_MASK: &str = "<host>";

/// How much is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scrub {
    /// Credentials only. For files that need real paths to work: settings, the install record,
    /// undo records, the ownership manifest.
    Secrets,
    /// Credentials, the home folder and the host name. For run records, journals and logs.
    SecretsAndIdentity,
}

/// The prefixes of Fire's own credentials (spec F01, D-F01-53): the admin token (D-F01-21), the
/// launch and session tokens (spec F12), a data-plane key (spec F11) and the controller token
/// (spec F19, D-F19-5). Each is followed by 64 hexadecimal characters. A crate that makes one
/// tests that its prefix is here.
pub const FIRE_TOKEN_PREFIXES: [&str; 5] = [
    "fire_adm_",
    "fire_lch_",
    "fire_ses_",
    "fire_key_",
    "fire_ctl_",
];

/// Prefixes of widely used API-key formats, with the least number of key characters that must
/// follow. Fire's own are [`FIRE_TOKEN_PREFIXES`]. The brain catalogue adds provider patterns at
/// run time (spec F01, Q-F01-7).
const KEY_PREFIXES: &[(&str, usize)] = &[
    ("github_pat_", 16),
    ("glpat-", 16),
    ("ghp_", 16),
    ("gho_", 16),
    ("ghs_", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("AKIA", 16),
    ("AIza", 30),
    ("sk-", 16),
    ("sk_", 16),
    ("pk_", 16),
    ("rk_", 16),
    ("hf_", 16),
];

/// Names whose value is a credential, in `name=value`, `name: value` and JSON fields.
const CREDENTIAL_NAMES: &[&str] = &[
    "authorization",
    "access_token",
    "refresh_token",
    "client_secret",
    "auth_token",
    "id_token",
    "api_key",
    "api-key",
    "apikey",
    "password",
    "passwd",
    "secret",
    "token",
];

/// JSON field names ending in one of these hold a credential too.
const CREDENTIAL_SUFFIXES: &[&str] = &["_token", "_secret", "_password"];

/// What a [`Redactor`] knows about this machine and its secrets.
#[derive(Debug, Clone, Default)]
pub struct RedactorConfig {
    /// The user's home folder.
    pub home: Option<String>,
    /// The machine's host name.
    pub host: Option<String>,
    /// Whether paths compare without regard to case (Windows).
    pub ignore_case_paths: bool,
    /// Exact values that must never be written.
    pub secrets: Vec<String>,
    /// Further key prefixes, each followed by at least 16 key characters.
    pub extra_key_prefixes: Vec<String>,
}

/// Removes credentials, and on request identity, from text and JSON.
#[derive(Debug, Clone, Default)]
pub struct Redactor {
    homes: Vec<String>,
    host: Option<String>,
    ignore_case_paths: bool,
    secrets: Vec<String>,
    extra_key_prefixes: Vec<String>,
}

impl Redactor {
    /// A redactor for an explicit configuration.
    pub fn new(config: RedactorConfig) -> Self {
        let mut redactor = Self {
            homes: config
                .home
                .as_deref()
                .map(home_variants)
                .unwrap_or_default(),
            host: config
                .host
                .filter(|host| host.len() >= 3 && !host.eq_ignore_ascii_case("localhost")),
            ignore_case_paths: config.ignore_case_paths,
            secrets: Vec::new(),
            extra_key_prefixes: config.extra_key_prefixes,
        };
        for secret in &config.secrets {
            redactor.add_secret(secret);
        }
        redactor
    }

    /// A redactor that knows this machine's home folder and host name.
    pub fn for_this_machine() -> Self {
        Self::new(RedactorConfig {
            home: std::env::home_dir().map(|home| home.to_string_lossy().into_owned()),
            host: Some(gethostname::gethostname().to_string_lossy().into_owned()),
            ignore_case_paths: cfg!(windows),
            ..RedactorConfig::default()
        })
    }

    /// Registers an exact value that must never be written. Call it for every secret that is
    /// read from a secret store.
    pub fn add_secret(&mut self, secret: &str) {
        // A very short value would shred ordinary text, and is no secret worth the name.
        if secret.len() >= 6 && !self.secrets.iter().any(|known| known == secret) {
            self.secrets.push(secret.to_owned());
            // Longest first, so a secret that contains another is removed whole.
            self.secrets
                .sort_by_key(|known| std::cmp::Reverse(known.len()));
        }
    }

    /// Returns `input` with everything of the given level removed.
    pub fn redact_str(&self, input: &str, scrub: Scrub) -> String {
        let mut text = input.to_owned();
        for secret in &self.secrets {
            if text.contains(secret.as_str()) {
                text = text.replace(secret.as_str(), MASK);
            }
        }
        text = rewrite(&text, match_authorization);
        text = rewrite(&text, match_bearer);
        text = rewrite(&text, match_url_credentials);
        text = rewrite(&text, |input, at| self.match_key(input, at));
        text = rewrite(&text, match_signed_token);
        text = rewrite(&text, match_named_value);
        if scrub == Scrub::SecretsAndIdentity {
            text = self.redact_identity(&text);
        }
        text
    }

    /// Scrubs every string in a JSON value, and the whole value of a field whose name says it
    /// holds a credential.
    pub fn redact_json(&self, value: &mut Value, scrub: Scrub) {
        match value {
            Value::String(text) => {
                *text = self.redact_str(text, scrub);
            }
            Value::Array(items) => {
                for item in items {
                    self.redact_json(item, scrub);
                }
            }
            Value::Object(fields) => {
                for (name, field) in fields {
                    if field.is_string() && is_credential_name(name) {
                        *field = Value::String(MASK.to_owned());
                    } else {
                        self.redact_json(field, scrub);
                    }
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) => {}
        }
    }

    fn match_key(&self, input: &str, at: usize) -> Option<Span> {
        if !at_word_start(input, at) {
            return None;
        }
        let rest = &input[at..];
        let builtin = FIRE_TOKEN_PREFIXES
            .iter()
            .map(|prefix| (*prefix, 16))
            .chain(KEY_PREFIXES.iter().map(|(prefix, least)| (*prefix, *least)));
        let extra = self
            .extra_key_prefixes
            .iter()
            .map(|prefix| (prefix.as_str(), 16));
        builtin.chain(extra).find_map(|(prefix, least)| {
            let tail = rest.strip_prefix(prefix)?;
            let key_len = run_len(tail, is_key_char);
            (key_len >= least).then_some(Span {
                keep: 0,
                drop: prefix.len() + key_len,
                mask: MASK,
            })
        })
    }

    fn redact_identity(&self, input: &str) -> String {
        let mut text = input.to_owned();
        for home in &self.homes {
            text = rewrite(&text, |input, at| {
                let rest = &input[at..];
                if !starts_with(rest, home, self.ignore_case_paths) {
                    return None;
                }
                // `/home/sam` must not match inside `/home/samantha`.
                let after = rest[home.len()..].chars().next();
                (!after.is_some_and(is_word_char)).then_some(Span {
                    keep: 0,
                    drop: home.len(),
                    mask: HOME_MASK,
                })
            });
        }
        if let Some(host) = &self.host {
            text = rewrite(&text, |input, at| {
                let rest = &input[at..];
                if !at_word_start(input, at) || !starts_with(rest, host, true) {
                    return None;
                }
                let after = rest[host.len()..].chars().next();
                (!after.is_some_and(is_word_char)).then_some(Span {
                    keep: 0,
                    drop: host.len(),
                    mask: HOST_MASK,
                })
            });
        }
        text
    }
}

/// A match at one position: copy `keep` bytes, write `mask`, skip `drop` bytes.
struct Span {
    keep: usize,
    drop: usize,
    mask: &'static str,
}

/// Rebuilds `input`, asking `matcher` at every character.
fn rewrite(input: &str, matcher: impl Fn(&str, usize) -> Option<Span>) -> String {
    let mut output = String::with_capacity(input.len());
    let mut at = 0;
    while at < input.len() {
        if let Some(span) = matcher(input, at) {
            output.push_str(&input[at..at + span.keep]);
            output.push_str(span.mask);
            at += span.keep + span.drop;
        } else {
            let character = input[at..].chars().next().unwrap_or(' ');
            output.push(character);
            at += character.len_utf8();
        }
    }
    output
}

/// `Authorization: <anything up to the end of the line or the closing quote>`.
fn match_authorization(input: &str, at: usize) -> Option<Span> {
    let rest = &input[at..];
    if !at_word_start(input, at) || !starts_with(rest, "authorization", true) {
        return None;
    }
    let (value_start, quote) = value_start(rest, "authorization".len())?;
    let value = &rest[value_start..];
    let drop = match quote {
        Some(quote) => value.find(quote).unwrap_or(value.len()),
        None => value.find(['\r', '\n']).unwrap_or(value.len()),
    };
    (drop > 0 && !value.starts_with(MASK)).then_some(Span {
        keep: value_start,
        drop,
        mask: MASK,
    })
}

/// `Bearer <token>`.
fn match_bearer(input: &str, at: usize) -> Option<Span> {
    const WORD: &str = "bearer ";
    let rest = &input[at..];
    if !at_word_start(input, at) || !starts_with(rest, WORD, true) {
        return None;
    }
    let token = run_len(&rest[WORD.len()..], |c| {
        is_key_char(c) || matches!(c, '.' | '~' | '+' | '/' | '=')
    });
    (token >= 8).then_some(Span {
        keep: WORD.len(),
        drop: token,
        mask: MASK,
    })
}

/// `scheme://user:password@host` — everything between `://` and `@`.
fn match_url_credentials(input: &str, at: usize) -> Option<Span> {
    const MARK: &str = "://";
    let rest = &input[at..];
    if !rest.starts_with(MARK) {
        return None;
    }
    let authority = &rest[MARK.len()..];
    let end = authority
        .find(|c: char| c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | '<' | '>'))
        .unwrap_or(authority.len());
    let user_info = authority[..end].rfind('@')?;
    (user_info > 0 && !authority.starts_with(MASK)).then_some(Span {
        keep: MARK.len(),
        drop: user_info,
        mask: MASK,
    })
}

/// Three base64url parts joined by dots, the first two starting like an encoded JSON object.
fn match_signed_token(input: &str, at: usize) -> Option<Span> {
    const START: &str = "eyJ";
    if !at_word_start(input, at) {
        return None;
    }
    let rest = &input[at..];
    let mut len = 0;
    for part in 0..3 {
        let tail = &rest[len..];
        if part < 2 && !tail.starts_with(START) {
            return None;
        }
        let part_len = run_len(tail, is_key_char);
        if part_len < 10 {
            return None;
        }
        len += part_len;
        if part < 2 {
            if !rest[len..].starts_with('.') {
                return None;
            }
            len += 1;
        }
    }
    Some(Span {
        keep: 0,
        drop: len,
        mask: MASK,
    })
}

/// `name=value` and `name: value` where the name says the value is a credential.
fn match_named_value(input: &str, at: usize) -> Option<Span> {
    if !at_word_start(input, at) {
        return None;
    }
    let rest = &input[at..];
    let name = CREDENTIAL_NAMES
        .iter()
        .find(|name| starts_with(rest, name, true))?;
    let (value_start, quote) = value_start(rest, name.len())?;
    let value = &rest[value_start..];
    let drop = match quote {
        Some(quote) => value.find(quote).unwrap_or(value.len()),
        None => value
            .find(|c: char| c.is_whitespace() || matches!(c, '&' | ',' | ';' | '}' | ')' | '"'))
            .unwrap_or(value.len()),
    };
    (drop > 0 && !value.starts_with(MASK)).then_some(Span {
        keep: value_start,
        drop,
        mask: MASK,
    })
}

/// After a name of `name_len` bytes: an optional closing quote, spaces, `=` or `:`, spaces and
/// an optional opening quote. Returns where the value starts and the quote that ends it.
fn value_start(rest: &str, name_len: usize) -> Option<(usize, Option<char>)> {
    let mut chars = rest[name_len..].char_indices().peekable();
    if matches!(chars.peek(), Some((_, '"' | '\''))) {
        chars.next();
    }
    while matches!(chars.peek(), Some((_, ' ' | '\t'))) {
        chars.next();
    }
    if !matches!(chars.next(), Some((_, '=' | ':'))) {
        return None;
    }
    while matches!(chars.peek(), Some((_, ' ' | '\t'))) {
        chars.next();
    }
    let quote = match chars.peek() {
        Some((_, quote @ ('"' | '\''))) => Some(*quote),
        _ => None,
    };
    if quote.is_some() {
        chars.next();
    }
    let offset = chars
        .peek()
        .map_or(rest.len() - name_len, |(offset, _)| *offset);
    Some((name_len + offset, quote))
}

fn is_credential_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    CREDENTIAL_NAMES.contains(&name.as_str())
        || CREDENTIAL_SUFFIXES
            .iter()
            .any(|suffix| name.ends_with(suffix))
}

/// The home folder as it can appear in text: as given, with the other slash style, and with
/// backslashes doubled (inside JSON text).
fn home_variants(home: &str) -> Vec<String> {
    let home = home.trim_end_matches(['/', '\\']);
    if home.len() < 3 {
        return Vec::new();
    }
    let mut variants = vec![
        home.replace('\\', "\\\\"),
        home.to_owned(),
        home.replace('\\', "/"),
        home.replace('/', "\\"),
    ];
    // Longest first, equal spellings side by side so `dedup` removes them.
    variants.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    variants.dedup();
    variants
}

fn starts_with(text: &str, prefix: &str, ignore_case: bool) -> bool {
    let (text, prefix) = (text.as_bytes(), prefix.as_bytes());
    text.len() >= prefix.len()
        && if ignore_case {
            text[..prefix.len()].eq_ignore_ascii_case(prefix)
        } else {
            &text[..prefix.len()] == prefix
        }
}

/// Whether the character before `at` could not belong to the same word.
fn at_word_start(input: &str, at: usize) -> bool {
    !input[..at].chars().next_back().is_some_and(is_word_char)
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-')
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

/// Length in bytes of the leading run of characters that satisfy `accept`.
fn run_len(text: &str, accept: impl Fn(char) -> bool) -> usize {
    text.find(|c: char| !accept(c)).unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Builds a key-shaped string at run time, so no test file holds something a scanner would
    /// flag.
    fn fake(prefix: &str, len: usize) -> String {
        let body: String = "Ab3dEf6hIj9kLm2nOp5qRs8tUv1wXy4z"
            .chars()
            .cycle()
            .take(len)
            .collect();
        format!("{prefix}{body}")
    }

    fn redactor() -> Redactor {
        Redactor::new(RedactorConfig {
            home: Some("/home/sam".to_owned()),
            host: Some("sams-laptop".to_owned()),
            ..RedactorConfig::default()
        })
    }

    fn secrets(input: &str) -> String {
        redactor().redact_str(input, Scrub::Secrets)
    }

    #[test]
    fn ordinary_text_and_numbers_are_left_alone() {
        for text in [
            "Largest model that fits fully in GPU memory at 16384 tokens.",
            "tokens_per_s=41.5 max_tokens=512 token_count: 9",
            "the task-runner finished 3 steps; risk-free",
            "see https://example.com/docs?page=2#top",
            "sha256 9c1e4d0a77aa",
            "",
        ] {
            assert_eq!(secrets(text), text);
        }
    }

    #[test]
    fn api_key_shapes_are_removed() {
        let shapes = ["sk-", "sk_", "hf_", "ghp_", "github_pat_", "AKIA"];
        for prefix in shapes.into_iter().chain(FIRE_TOKEN_PREFIXES) {
            let key = fake(prefix, 40);
            let line = format!("calling with {key} now");
            assert_eq!(
                secrets(&line),
                format!("calling with {MASK} now"),
                "{prefix}"
            );
        }
        // Too short to be a key, or in the middle of a word.
        assert_eq!(secrets("sk-short"), "sk-short");
        let inside = format!("task-{}", fake("", 30));
        assert_eq!(secrets(&inside), inside);
    }

    /// The two prefixes `fire-state` itself knows are in the table (D-F01-53); the crates that
    /// make the other three test theirs.
    #[test]
    fn fire_states_own_token_prefixes_are_in_the_table() {
        for prefix in [
            crate::token::TOKEN_PREFIX,
            fire_types::attachment::CONTROLLER_TOKEN_PREFIX,
        ] {
            assert!(FIRE_TOKEN_PREFIXES.contains(&prefix), "{prefix}");
        }
        // Each is `fire_` and three letters and `_`: a shape the secret scan knows too.
        for prefix in FIRE_TOKEN_PREFIXES {
            assert!(prefix.len() == 9 && prefix.starts_with("fire_") && prefix.ends_with('_'));
        }
    }

    #[test]
    fn extra_prefixes_and_registered_secrets_are_removed() {
        let mut redactor = Redactor::new(RedactorConfig {
            extra_key_prefixes: vec!["zz_live_".to_owned()],
            ..RedactorConfig::default()
        });
        let key = fake("zz_live_", 24);
        assert_eq!(redactor.redact_str(&key, Scrub::Secrets), MASK);

        redactor.add_secret("correct horse battery");
        redactor.add_secret("abc");
        assert_eq!(
            redactor.redact_str("pass: correct horse battery, abc", Scrub::Secrets),
            format!("pass: {MASK}, abc")
        );
    }

    #[test]
    fn bearer_tokens_and_authorization_values_are_removed() {
        let token = fake("", 32);
        assert_eq!(
            secrets(&format!("Authorization: Bearer {token}\nAccept: */*")),
            format!("Authorization: {MASK}\nAccept: */*")
        );
        assert_eq!(
            secrets(&format!("sent header bearer {token}.")),
            format!("sent header bearer {MASK}")
        );
        assert_eq!(
            secrets(&format!(
                "{{\"authorization\": \"Basic {token}\", \"n\": 1}}"
            )),
            format!("{{\"authorization\": \"{MASK}\", \"n\": 1}}")
        );
    }

    #[test]
    fn url_credentials_are_removed() {
        assert_eq!(
            secrets("fetch https://sam:hunter2hunter2@mirror.example/models?x=1"),
            format!("fetch https://{MASK}@mirror.example/models?x=1")
        );
        assert_eq!(
            secrets("mail sam@example.com about https://example.com/a@b"),
            "mail sam@example.com about https://example.com/a@b"
        );
    }

    #[test]
    fn signed_tokens_are_removed() {
        let token = format!("{}.{}.{}", fake("eyJ", 20), fake("eyJ", 30), fake("", 43));
        assert_eq!(secrets(&format!("id {token} ok")), format!("id {MASK} ok"));
        assert_eq!(secrets("eyJhbGciOi.short.x"), "eyJhbGciOi.short.x");
    }

    #[test]
    fn named_values_are_removed() {
        let value = fake("", 20);
        assert_eq!(
            secrets(&format!("GET /v1?api_key={value}&page=2")),
            format!("GET /v1?api_key={MASK}&page=2")
        );
        assert_eq!(
            secrets(&format!("password: \"{value} with spaces\" next")),
            format!("password: \"{MASK}\" next")
        );
        assert_eq!(
            secrets(&format!("REFRESH_TOKEN = {value}")),
            format!("REFRESH_TOKEN = {MASK}")
        );
        // Already redacted text is stable.
        let once = secrets(&format!("token={value}"));
        assert_eq!(secrets(&once), once);
    }

    #[test]
    fn json_is_walked_and_credential_fields_lose_their_whole_value() {
        let key = fake("sk-", 40);
        let mut value = json!({
            "listen": "127.0.0.1:3473",
            "attempts": 3,
            "hub_token": "anything at all",
            "nested": [{ "note": format!("used {key}") }, { "api_key": "x" }],
            "idempotency_key": "setup-2026-11-13",
            "token": 5
        });
        redactor().redact_json(&mut value, Scrub::Secrets);
        assert_eq!(
            value,
            json!({
                "listen": "127.0.0.1:3473",
                "attempts": 3,
                "hub_token": MASK,
                "nested": [{ "note": format!("used {MASK}") }, { "api_key": MASK }],
                "idempotency_key": "setup-2026-11-13",
                "token": 5
            })
        );
    }

    #[test]
    fn identity_is_removed_only_at_the_second_level() {
        let line = "wrote /home/sam/.cache/x on sams-laptop (sams-laptop.lan)";
        assert_eq!(secrets(line), line);
        assert_eq!(
            redactor().redact_str(line, Scrub::SecretsAndIdentity),
            format!("wrote {HOME_MASK}/.cache/x on {HOST_MASK} ({HOST_MASK}.lan)")
        );
        // Longer names that merely start the same way are other people and other machines.
        let other = "/home/samantha/x on sams-laptop-2";
        assert_eq!(
            redactor().redact_str(other, Scrub::SecretsAndIdentity),
            other
        );
    }

    #[test]
    fn a_windows_home_matches_in_every_spelling() {
        let redactor = Redactor::new(RedactorConfig {
            home: Some("C:\\Users\\Sam".to_owned()),
            host: Some("DESKTOP-SAM".to_owned()),
            ignore_case_paths: true,
            ..RedactorConfig::default()
        });
        let scrub = Scrub::SecretsAndIdentity;
        assert_eq!(
            redactor.redact_str("C:\\Users\\Sam\\models\\a.bin", scrub),
            "~\\models\\a.bin"
        );
        assert_eq!(
            redactor.redact_str("c:/users/sam/models", scrub),
            "~/models"
        );
        assert_eq!(
            redactor.redact_str("{\"p\":\"C:\\\\Users\\\\Sam\\\\x\"}", scrub),
            "{\"p\":\"~\\\\x\"}"
        );
        assert_eq!(
            redactor.redact_str("host desktop-sam up", scrub),
            "host <host> up"
        );
    }

    #[test]
    fn short_or_generic_host_names_are_ignored() {
        for host in ["pc", "localhost"] {
            let redactor = Redactor::new(RedactorConfig {
                host: Some(host.to_owned()),
                ..RedactorConfig::default()
            });
            let line = format!("{host} is up; a pc on localhost");
            assert_eq!(redactor.redact_str(&line, Scrub::SecretsAndIdentity), line);
        }
    }

    #[test]
    fn this_machines_redactor_hides_this_machines_home() {
        let Some(home) = std::env::home_dir() else {
            return;
        };
        // A home folder such as `/` (a build container without a real user) is too short to be
        // told apart from ordinary paths, and the redactor ignores it on purpose.
        if home.to_string_lossy().trim_end_matches(['/', '\\']).len() < 3 {
            return;
        }
        let inside = home.join("models").join("a.bin");
        let redacted = Redactor::for_this_machine()
            .redact_str(&inside.to_string_lossy(), Scrub::SecretsAndIdentity);
        assert!(redacted.starts_with(HOME_MASK), "{redacted}");
        assert!(!redacted.contains(&*home.to_string_lossy()));
    }
}
