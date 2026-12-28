// SPDX-License-Identifier: Apache-2.0
//! The pinning verifier (spec F19, D-F19-23, D-F19-30): the fake controller's own code, so the
//! pin it checks is not Fire's. A certificate is accepted when, and only when, the SHA-256 of
//! its public-key information is the pin the controller read over loopback.

use std::sync::Arc;

use base64::Engine as _;
use rustls::DigitallySignedStruct;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::{CryptoProvider, verify_tls13_signature};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use sha2::{Digest as _, Sha256};

/// One DER element at the start of `bytes`: its whole encoding and what follows it.
fn next(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let first = *bytes.get(1)?;
    let (length, head) = if first < 0x80 {
        (usize::from(first), 2)
    } else {
        let count = usize::from(first & 0x7f);
        let mut length = 0_usize;
        for byte in bytes.get(2..2 + count)? {
            length = length.checked_mul(256)? + usize::from(*byte);
        }
        (length, 2 + count)
    };
    let end = head.checked_add(length)?;
    Some((bytes.get(..end)?, bytes.get(end..)?))
}

/// The content of the DER element at the start of `bytes`.
fn inside(bytes: &[u8]) -> Option<&[u8]> {
    let (whole, _) = next(bytes)?;
    let head = if whole.get(1)? & 0x80 == 0 {
        2
    } else {
        2 + usize::from(whole[1] & 0x7f)
    };
    whole.get(head..)
}

/// The public-key information of a certificate: the seventh element of the signed part, after
/// the version, the serial, the algorithm, the issuer, the validity and the subject.
pub fn spki_of(certificate: &[u8]) -> Option<&[u8]> {
    let tbs = inside(inside(certificate)?)?;
    let mut rest = tbs;
    // A version is the context tag [0]; it is present in a v3 certificate.
    if rest.first() == Some(&0xa0) {
        rest = next(rest)?.1;
    }
    for _ in 0..5 {
        rest = next(rest)?.1;
    }
    Some(next(rest)?.0)
}

/// The base64 SHA-256 of a certificate's public-key information.
pub fn pin_of(certificate: &[u8]) -> Option<String> {
    Some(base64::engine::general_purpose::STANDARD.encode(Sha256::digest(spki_of(certificate)?)))
}

/// Accepts exactly the certificate whose public key is pinned.
#[derive(Debug)]
pub struct Pinned {
    pin: String,
    provider: Arc<CryptoProvider>,
}

impl Pinned {
    /// A verifier that accepts exactly the key whose pin is `pin`.
    pub fn new(pin: &str) -> Self {
        Self {
            pin: pin.to_owned(),
            provider: Arc::new(rustls::crypto::ring::default_provider()),
        }
    }
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if pin_of(end_entity).as_deref() == Some(self.pin.as_str()) {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "the certificate's key is not the pinned one".to_owned(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General(
            "TLS 1.2 is not spoken here".to_owned(),
        ))
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
