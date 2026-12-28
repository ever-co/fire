// SPDX-License-Identifier: Apache-2.0
use std::{collections::BTreeSet, fs::File, io::Read, path::Path};

use ed25519_dalek::{Signature, VerifyingKey};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{BASE, Error, LIMIT, Result};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: String,
    pub version: String,
    pub image: Asset,
    pub extras: Vec<Extra>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Extra {
    pub id: String,
    pub title: String,
    pub kind: Kind,
    pub url: String,
    pub bytes: u64,
    pub sha256: String,
}

impl Extra {
    pub(crate) fn asset(&self) -> Asset {
        Asset {
            url: self.url.clone(),
            bytes: self.bytes,
            sha256: self.sha256.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Model,
    Engine,
}

pub(crate) fn https(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| Error::other("Invalid download address"))?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::other(
            "A download requires an HTTPS address without credentials",
        ));
    }
    Ok(url)
}

fn hex<const N: usize>(value: &str) -> Result<[u8; N]> {
    if value.len() != 2 * N || !value.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(Error::other("Invalid key, signature or digest"));
    }
    let mut result = [0; N];
    for (i, pair) in result.iter_mut().enumerate() {
        *pair = u8::from_str_radix(&value[2 * i..2 * i + 2], 16).map_err(Error::other)?;
    }
    Ok(result)
}

fn bounded(path: &Path, cap: u64) -> Result<Vec<u8>> {
    if !path.metadata()?.is_file() {
        return Err(Error::other("Select a regular manifest file"));
    }
    let f = File::open(path)?;
    if !f.metadata()?.is_file() {
        return Err(Error::other("Select a regular manifest file"));
    }
    let mut bytes = Vec::new();
    f.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err(Error::other("Release metadata is too large"));
    }
    Ok(bytes)
}

impl Manifest {
    pub(crate) fn load(path: &Path) -> Result<Self> {
        let key = option_env!("FIRE_LIVE_PUBLIC_KEY")
            .ok_or_else(|| Error::other("This creator build has no trusted release key"))?;
        let mut signature = path.as_os_str().to_os_string();
        signature.push(".sig");
        let bytes = bounded(path, 1024 * 1024)?;
        let sig = bounded(Path::new(&signature), 256)?;
        Self::verify(
            &bytes,
            std::str::from_utf8(&sig).map_err(Error::other)?.trim(),
            key.trim(),
        )
    }

    pub(crate) fn verify(bytes: &[u8], sig: &str, key: &str) -> Result<Self> {
        let key = VerifyingKey::from_bytes(&hex(key)?).map_err(Error::other)?;
        key.verify_strict(bytes, &Signature::from_bytes(&hex(sig)?))
            .map_err(|_| Error::other("Fire Live signature verification failed"))?;
        let release: Self = serde_json::from_slice(bytes).map_err(Error::other)?;
        if release.schema != "ever-fire/live@1"
            || release.image.bytes != BASE
            || release.extras.len() > 4096
            || release.version.is_empty()
            || release.version.len() > 100
            || release.version.contains(char::is_control)
        {
            return Err(Error::other("Unsupported Fire Live release"));
        }
        let mut ids = BTreeSet::new();
        let mut hashes = BTreeSet::new();
        let mut check = |a: &Asset| -> Result<()> {
            let _ = https(&a.url)?;
            let _ = hex::<32>(&a.sha256)?;
            if a.sha256.contains(|c: char| c.is_ascii_uppercase())
                || a.bytes == 0
                || a.bytes >= LIMIT
                || !hashes.insert(a.sha256.clone())
            {
                return Err(Error::other("Invalid size or duplicate release asset"));
            }
            Ok(())
        };
        check(&release.image)?;
        for extra in &release.extras {
            if extra.id.is_empty()
                || extra.id.len() > 128
                || !extra
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || !ids.insert(&extra.id)
                || extra.title.trim().is_empty()
                || extra.title.len() > 256
                || extra.title.contains(char::is_control)
            {
                return Err(Error::other(
                    "Invalid or repeated optional content identifier",
                ));
            }
            check(&extra.asset())?;
        }
        Ok(release)
    }
}
