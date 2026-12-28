// SPDX-License-Identifier: Apache-2.0
//! The extra listener's TLS (spec F19, D-F19-23): a certificate self-signed with the machine
//! key, made each time the listener opens, valid for 397 days, naming the address and the
//! hostnames; TLS 1.3 only, ALPN `http/1.1`.
//!
//! One fixed certificate shape is written here rather than by a certificate library (F19's plan,
//! "Risks"): version 3, issuer and subject `CN=Ever Fire`, an Ed25519 key and signature, and one
//! extension, the subject's other names. What a client pins is the base64 SHA-256 of the
//! public-key information ([`spki_sha256`]): the same for every certificate one key makes, so a
//! certificate made again at the next start keeps the pin good.
//!
//! The key is read, never written, here: the command line makes it (D-F19-53).

use std::net::IpAddr;
use std::sync::Arc;

use base64::Engine as _;
use ed25519_dalek::{Signer as _, SigningKey};
use fire_state::{FileSecretStore, SecretName, SecretStore, StateDir};
use sha2::{Digest as _, Sha256};

/// The name the private half of the machine key is kept under in the secret store.
pub const MACHINE_KEY_SECRET: &str = "machine.key";

/// How long a certificate is valid, in days.
pub const VALID_DAYS: i64 = 397;

/// The object identifier of Ed25519 (RFC 8410), as DER content.
const ED25519: [u8; 3] = [0x2b, 0x65, 0x70];
/// `commonName`.
const COMMON_NAME: [u8; 3] = [0x55, 0x04, 0x03];
/// `subjectAltName`.
const SUBJECT_ALT_NAME: [u8; 3] = [0x55, 0x1d, 0x11];
/// What the certificate is issued to and by.
const NAME: &str = "Ever Fire";

/// The machine key, both halves, read from the secret store.
pub struct MachineKeyPair {
    secret: [u8; 32],
    public: [u8; 32],
}

impl std::fmt::Debug for MachineKeyPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MachineKeyPair").finish_non_exhaustive()
    }
}

impl MachineKeyPair {
    /// The root's machine key. `None`: it holds none yet, or what it holds does not read.
    pub fn read(dir: &StateDir) -> Option<Self> {
        let store = FileSecretStore::open(dir).ok()?;
        let held = store
            .get(&SecretName::new(MACHINE_KEY_SECRET).ok()?)
            .ok()??;
        let text = held.expose();
        if text.len() != 64 {
            return None;
        }
        let mut secret = [0_u8; 32];
        for (index, byte) in secret.iter_mut().enumerate() {
            *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
        }
        Some(Self::of(secret))
    }

    /// The pair whose private half is `secret`.
    pub fn of(secret: [u8; 32]) -> Self {
        let public = SigningKey::from_bytes(&secret).verifying_key().to_bytes();
        Self { secret, public }
    }

    /// The public half.
    pub const fn public(&self) -> &[u8; 32] {
        &self.public
    }

    /// The private half as the secret store keeps it: for a test that greps for it.
    pub fn secret_hex(&self) -> String {
        use std::fmt::Write as _;
        self.secret
            .iter()
            .fold(String::with_capacity(64), |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            })
    }
}

/// Content too long for the one certificate shape written here: never with the names
/// `check_listen_extra` allows, and an error rather than a length that is not the content's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooLong;

impl std::fmt::Display for TooLong {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a part of the certificate is longer than 65535 bytes")
    }
}

/// One DER element: the tag, the length, the content. `Err`: the content is longer than the
/// two length bytes this shape writes.
fn element(tag: u8, content: &[u8]) -> Result<Vec<u8>, TooLong> {
    let length = content.len();
    let mut out = vec![tag];
    if let Ok(short) = u8::try_from(length)
        && short < 0x80
    {
        out.push(short);
    } else if let Ok(one) = u8::try_from(length) {
        out.extend_from_slice(&[0x81, one]);
    } else {
        let [high, low] = u16::try_from(length).map_err(|_| TooLong)?.to_be_bytes();
        out.extend_from_slice(&[0x82, high, low]);
    }
    out.extend_from_slice(content);
    Ok(out)
}

fn sequence(parts: &[&[u8]]) -> Result<Vec<u8>, TooLong> {
    element(0x30, &parts.concat())
}

fn algorithm() -> Result<Vec<u8>, TooLong> {
    sequence(&[&element(0x06, &ED25519)?])
}

/// The subject's public-key information of an Ed25519 key (RFC 8410): 44 bytes.
pub fn spki(public: &[u8; 32]) -> Vec<u8> {
    let mut bits = vec![0];
    bits.extend_from_slice(public);
    // Fixed sizes far below the limit of one length byte.
    algorithm()
        .and_then(|algorithm| sequence(&[&algorithm, &element(0x03, &bits)?]))
        .unwrap_or_default()
}

/// What a client pins: the base64 SHA-256 of the public-key information.
pub fn spki_sha256(public: &[u8; 32]) -> String {
    base64::engine::general_purpose::STANDARD.encode(Sha256::digest(spki(public)))
}

/// The private key as PKCS #8 (RFC 8410), as the TLS stack reads one.
fn pkcs8(secret: &[u8; 32]) -> Result<Vec<u8>, TooLong> {
    let key = element(0x04, &element(0x04, secret)?)?;
    sequence(&[&element(0x02, &[0])?, &algorithm()?, &key])
}

fn name() -> Result<Vec<u8>, TooLong> {
    let attribute = sequence(&[
        &element(0x06, &COMMON_NAME)?,
        &element(0x0c, NAME.as_bytes())?,
    ])?;
    sequence(&[&element(0x31, &attribute)?])
}

/// `UTCTime` before 2050, `GeneralizedTime` from then on (RFC 5280, 4.1.2.5).
fn time(unix_seconds: i64) -> Result<Vec<u8>, TooLong> {
    let days = unix_seconds.div_euclid(86_400);
    let seconds = unix_seconds.rem_euclid(86_400);
    let (year, month, day) = civil(days);
    let clock = format!(
        "{month:02}{day:02}{:02}{:02}{:02}Z",
        seconds / 3600,
        seconds % 3600 / 60,
        seconds % 60
    );
    if (1950..2050).contains(&year) {
        element(0x17, format!("{:02}{clock}", year % 100).as_bytes())
    } else {
        element(0x18, format!("{year:04}{clock}").as_bytes())
    }
}

/// The calendar date of a day counted from 1970-01-01, in the proleptic Gregorian calendar.
fn civil(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// The other names of the subject: the address, then each host name.
fn alt_names(address: IpAddr, hostnames: &[String]) -> Result<Vec<u8>, TooLong> {
    let octets = match address {
        IpAddr::V4(v4) => v4.octets().to_vec(),
        IpAddr::V6(v6) => v6.octets().to_vec(),
    };
    let mut names = element(0x87, &octets)?;
    for hostname in hostnames {
        names.extend(element(0x82, hostname.as_bytes())?);
    }
    let value = element(0x30, &names)?;
    let extension = sequence(&[&element(0x06, &SUBJECT_ALT_NAME)?, &element(0x04, &value)?])?;
    element(0xa3, &sequence(&[&extension])?)
}

/// A certificate for `address` and `hostnames`, signed by `key`, valid from a minute before
/// `now` (unix seconds) for [`VALID_DAYS`]. `serial` is 16 bytes of the caller's randomness.
/// `Err`: the names make a part longer than this shape writes, which the names
/// `check_listen_extra` allows never do.
pub fn certificate(
    key: &MachineKeyPair,
    address: IpAddr,
    hostnames: &[String],
    now: i64,
    serial: [u8; 16],
) -> Result<Vec<u8>, TooLong> {
    let signing = SigningKey::from_bytes(&key.secret);
    let mut serial = serial.to_vec();
    // A positive integer with no leading zero byte.
    serial[0] = (serial[0] & 0x7f) | 0x01;
    let validity = sequence(&[&time(now - 60)?, &time(now + VALID_DAYS * 86_400)?])?;
    let tbs = sequence(&[
        &element(0xa0, &element(0x02, &[2])?)?,
        &element(0x02, &serial)?,
        &algorithm()?,
        &name()?,
        &validity,
        &name()?,
        &spki(&key.public),
        &alt_names(address, hostnames)?,
    ])?;
    let signature = signing.sign(&tbs).to_bytes();
    let mut bits = vec![0];
    bits.extend_from_slice(&signature);
    sequence(&[&tbs, &algorithm()?, &element(0x03, &bits)?])
}

/// The TLS server the extra listener speaks: TLS 1.3 only, ALPN `http/1.1`, the certificate
/// made now from `key`. `Err`: why the TLS stack refused it (`TLS_FAILED`).
pub fn server_config(
    key: &MachineKeyPair,
    address: IpAddr,
    hostnames: &[String],
) -> Result<Arc<rustls::ServerConfig>, String> {
    use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| error.to_string())?
        .as_secs();
    let mut serial = [0_u8; 16];
    getrandom::fill(&mut serial).map_err(|error| error.to_string())?;
    let certificate = certificate(
        key,
        address,
        hostnames,
        i64::try_from(now).unwrap_or(i64::MAX),
        serial,
    )
    .map_err(|error| error.to_string())?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|error| error.to_string())?
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(certificate)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
                pkcs8(&key.secret).map_err(|error| error.to_string())?,
            )),
        )
        .map_err(|error| error.to_string())?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_calendar_is_the_gregorian_one() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(11_016), (2000, 2, 29));
        assert_eq!(civil(20_775), (2026, 11, 18));
        assert_eq!(time(0), element(0x17, b"700101000000Z"));
        assert_eq!(
            time(2_524_608_000),
            element(0x18, b"20500101000000Z"),
            "from 2050 a time is generalised"
        );
    }

    #[test]
    fn the_pin_is_the_keys_and_not_the_certificates() {
        let key = MachineKeyPair::of([7; 32]);
        let address: IpAddr = "127.0.0.2".parse().unwrap();
        let one = certificate(&key, address, &[], 1_700_000_000, [1; 16]).unwrap();
        let two = certificate(
            &key,
            address,
            &["node.lab".to_owned()],
            1_800_000_000,
            [2; 16],
        )
        .unwrap();
        assert_ne!(one, two);
        let spki = spki(key.public());
        let found = |certificate: &[u8]| {
            certificate
                .windows(spki.len())
                .any(|window| window == spki.as_slice())
        };
        assert!(found(&one) && found(&two));
        assert_eq!(spki_sha256(key.public()).len(), 44);
        // The TLS stack takes the certificate and the key.
        assert!(server_config(&key, address, &["node.lab".to_owned()]).is_ok());
    }

    /// A length this shape cannot write is an error, never a length that is not the content's.
    #[test]
    fn no_length_is_clamped() {
        assert_eq!(element(0x04, &[0; 0x7f]).unwrap()[..2], [0x04, 0x7f]);
        assert_eq!(element(0x04, &[0; 0x80]).unwrap()[..3], [0x04, 0x81, 0x80]);
        assert_eq!(
            element(0x04, &vec![0; 0xffff]).unwrap()[..4],
            [0x04, 0x82, 0xff, 0xff]
        );
        assert_eq!(element(0x04, &vec![0; 0x1_0000]), Err(TooLong));
        let key = MachineKeyPair::of([7; 32]);
        let address: IpAddr = "127.0.0.2".parse().unwrap();
        let huge = vec!["a".repeat(0x1_0000)];
        assert_eq!(
            certificate(&key, address, &huge, 1_700_000_000, [1; 16]),
            Err(TooLong)
        );
    }
}
