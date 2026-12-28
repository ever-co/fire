// SPDX-License-Identifier: Apache-2.0
//! The development source: a folder that stands in for the hosts (spec F05, D-F05-29).
//!
//! A test of the whole path cannot download a real engine and a real model on every pull
//! request, so a developer may name a folder that holds the files instead. It replaces the
//! transport and nothing else: the host policy is still asked about the pin's address, the
//! size is still counted against the pin, and the SHA-256 of the bytes on the disk is still
//! compared with the pin's before the file is stored. And it can be made only for a release
//! that was itself trusted as `development` — a release signed with the keys compiled into
//! Fire never reads its artifacts from a folder.

use std::fs;
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use fire_net::download::{Opened, Request, Transport};
use fire_net::{NetError, Result};
use fire_types::kb::TrustLevel;
use fire_types::{ActionCode, ArtifactSource};

use crate::fetch::Via;
use crate::store::StoreError;

/// A transport that reads `<folder>/<the last segment of the address>` instead of opening a
/// connection. Made by [`development_source`], and by nothing else.
#[derive(Debug, Clone)]
pub struct DirTransport {
    dir: PathBuf,
}

/// A source that reads artifacts from `dir`, for a release whose trust is `trust`.
///
/// Refused with `HOST_NOT_ALLOWED` unless the release was trusted as
/// [`TrustLevel::Development`]: the caller hands over the trust of the release it holds, as
/// the knowledge-base client recorded it, and a release trusted against the keys compiled
/// into Fire has no development source.
pub fn development_source(
    dir: &Path,
    trust: TrustLevel,
) -> std::result::Result<DirTransport, StoreError> {
    if trust != TrustLevel::Development {
        return Err(StoreError::new(
            ActionCode::HostNotAllowed,
            "artifacts are read from a folder only for a release trusted as development",
        ));
    }
    Ok(DirTransport {
        dir: dir.to_path_buf(),
    })
}

impl DirTransport {
    /// This source, as where a fetch's bytes come from. What is stored through it says
    /// `development`.
    pub fn via(&self) -> Via<'_> {
        Via {
            transport: self,
            source: ArtifactSource::Development,
            media: None,
        }
    }
}

/// The name of the file an address stands for: its last segment, when that is a plain name.
fn file_name(url: &str) -> Option<&str> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next()?;
    let plain = !name.is_empty()
        && !name.starts_with('.')
        && name
            .chars()
            .all(|found| found.is_ascii_alphanumeric() || "._-".contains(found));
    plain.then_some(name)
}

impl Transport for DirTransport {
    fn open(&self, request: &Request<'_>) -> Result<Opened> {
        let url = request.url;
        let unreadable = |error: &std::io::Error| NetError::Unreachable {
            url: url.to_owned(),
            detail: format!(
                "the file of the development source could not be read: {}",
                error.kind()
            ),
        };
        let name = file_name(url).ok_or_else(|| NetError::Status {
            url: url.to_owned(),
            status: 404,
        })?;
        let mut file = match fs::File::open(self.dir.join(name)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(NetError::Status {
                    url: url.to_owned(),
                    status: 404,
                });
            }
            Err(error) => return Err(unreadable(&error)),
        };
        let found = file.metadata().map_err(|error| unreadable(&error))?;
        let total = found.len();
        // What a resume is held to: the file's length and when it was last written. A file
        // that was replaced between two attempts is then read again from its first byte.
        let validator = found
            .modified()
            .ok()
            .and_then(|at| at.duration_since(UNIX_EPOCH).ok())
            .map(|since| format!("\"{total:x}-{:x}\"", since.as_nanos()));
        let same = validator.is_some() && request.if_range == validator.as_deref();
        let from = if request.offset > 0 && request.offset < total && same {
            request.offset
        } else {
            0
        };
        file.seek(SeekFrom::Start(from))
            .map_err(|error| unreadable(&error))?;
        Ok(Opened::Body {
            from,
            total: Some(total),
            validator,
            body: Box::new(file),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_stands_for_its_last_segment_and_for_nothing_else() {
        assert_eq!(
            file_name("https://example.org/files/archive.bin"),
            Some("archive.bin")
        );
        assert_eq!(
            file_name("https://example.org/files/a-1_b.tar.gz?x=1#y"),
            Some("a-1_b.tar.gz")
        );
        for refused in [
            "https://example.org/files/",
            "https://example.org/files/..",
            "https://example.org/files/.hidden",
            "https://example.org/files/a%2Fb",
            "https://example.org/files/a b",
        ] {
            assert_eq!(file_name(refused), None, "{refused}");
        }
    }
}
