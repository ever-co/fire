// SPDX-License-Identifier: Apache-2.0
//! Where a release is read from (spec F17, D-F17-24, D-F17-26 and D-F17-36): the release host,
//! or a folder given with `--from`. The folder skips the network, never the trust.

use std::path::{Path, PathBuf};

use fire_types::Channel;
use fire_types::release::rolling_tag;

use crate::error::{Reason, Result, UpdateError, net_reason};

/// The address releases are fetched from: `<base>/<tag>/<file>` (D-F17-24).
pub const DEFAULT_BASE: &str = "https://github.com/ever-co/fire/releases/download";

/// The one `User-Agent` a check sends: no version, no identifier (D-F17-36).
pub const USER_AGENT: &str = "ever-fire";

/// Where releases are read from.
pub trait ReleaseSource {
    /// The channel's pointer, `latest.json`. `None`: this source has none, and the release is
    /// read from its `release.json` alone (a folder of one release).
    fn pointer(&self, channel: Channel) -> Result<Option<Vec<u8>>>;

    /// One file of the release `tag`, at most `max_bytes`.
    fn fetch(&self, tag: &str, name: &str, max_bytes: u64) -> Result<Vec<u8>>;

    /// Whether this is a folder given on the command line (D-F17-26): a development source.
    fn is_folder(&self) -> bool;
}

/// A folder holding one release's files: a pipeline's `dist/`, a downloaded release.
#[derive(Debug, Clone)]
pub struct FolderSource {
    dir: PathBuf,
}

impl FolderSource {
    /// The folder.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The folder's path.
    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

impl ReleaseSource for FolderSource {
    fn pointer(&self, _channel: Channel) -> Result<Option<Vec<u8>>> {
        let path = self.dir.join("latest.json");
        match std::fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(unreadable(&path, &error)),
        }
    }

    fn fetch(&self, _tag: &str, name: &str, max_bytes: u64) -> Result<Vec<u8>> {
        // A name is a file of the release, never a path.
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(UpdateError::refused(
                Reason::NoReleaseForTarget,
                format!("{name} is not a file of a release"),
            ));
        }
        let path = self.dir.join(name);
        let size = std::fs::metadata(&path)
            .map_err(|error| {
                if error.kind() == std::io::ErrorKind::NotFound {
                    UpdateError::refused(
                        Reason::NoReleaseForTarget,
                        format!("{} has no {name}", self.dir.display()),
                    )
                } else {
                    unreadable(&path, &error)
                }
            })?
            .len();
        if size > max_bytes {
            return Err(UpdateError::refused(
                Reason::SizeMismatch,
                format!(
                    "{} is larger than the {max_bytes} bytes listed",
                    path.display()
                ),
            ));
        }
        std::fs::read(&path).map_err(|error| unreadable(&path, &error))
    }

    fn is_folder(&self) -> bool {
        true
    }
}

fn unreadable(path: &Path, error: &std::io::Error) -> UpdateError {
    UpdateError::refused(
        Reason::Offline,
        format!("{} cannot be read: {error}", path.display()),
    )
}

/// How a fetch over the network is made: the HTTPS client, or a recording one in a test.
pub trait Fetcher: Send + Sync {
    /// The bytes at `url`, at most `max_bytes`.
    fn get(&self, url: &str, max_bytes: u64) -> std::result::Result<Vec<u8>, fire_net::NetError>;
}

impl Fetcher for fire_net::HttpClient {
    fn get(&self, url: &str, max_bytes: u64) -> std::result::Result<Vec<u8>, fire_net::NetError> {
        // No token: a repository whose assets need one is reached by F03's address form, and the
        // network path is proven with `--from` (plan.md, Risks).
        fire_net::HttpClient::get(
            self,
            &fire_net::Fetch {
                url,
                max_bytes,
                token: None,
            },
        )
    }
}

/// The release host.
pub struct HostSource {
    fetcher: Box<dyn Fetcher>,
    base: String,
}

impl HostSource {
    /// The release host at `base`, through Fire's HTTPS client with the fixed `User-Agent` and
    /// no proxy (D-F17-36).
    pub fn new(base: impl Into<String>) -> Self {
        Self::with_fetcher(base, Box::new(fire_net::HttpClient::new(USER_AGENT)))
    }

    /// The release host at `base`, through `fetcher`.
    pub fn with_fetcher(base: impl Into<String>, fetcher: Box<dyn Fetcher>) -> Self {
        Self {
            fetcher,
            base: base.into().trim_end_matches('/').to_owned(),
        }
    }

    fn url(&self, tag: &str, name: &str) -> String {
        format!("{}/{tag}/{name}", self.base)
    }
}

impl ReleaseSource for HostSource {
    fn pointer(&self, channel: Channel) -> Result<Option<Vec<u8>>> {
        let url = self.url(&rolling_tag(channel), "latest.json");
        match self.fetcher.get(&url, crate::release::POINTER_MAX_BYTES) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(fire_net::NetError::Status { status: 404, .. }) => Err(UpdateError::refused(
                Reason::NoReleaseOnChannel,
                format!("`{}` has no release yet", channel.as_str()),
            )),
            Err(error) => Err(UpdateError::refused(net_reason(&error), error.to_string())),
        }
    }

    fn fetch(&self, tag: &str, name: &str, max_bytes: u64) -> Result<Vec<u8>> {
        self.fetcher
            .get(&self.url(tag, name), max_bytes)
            .map_err(|error| UpdateError::refused(net_reason(&error), error.to_string()))
    }

    fn is_folder(&self) -> bool {
        false
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// The answers of a [`Recording`], as `(the end of an address, its bytes)`.
    type Answers = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    /// A fetcher that answers from a table and records every address asked for.
    #[derive(Clone, Default)]
    pub(crate) struct Recording {
        pub(crate) answers: Answers,
        pub(crate) asked: Arc<Mutex<Vec<String>>>,
    }

    impl Fetcher for Recording {
        fn get(
            &self,
            url: &str,
            max_bytes: u64,
        ) -> std::result::Result<Vec<u8>, fire_net::NetError> {
            self.asked.lock().unwrap().push(url.to_owned());
            let answers = self.answers.lock().unwrap();
            match answers
                .iter()
                .find(|(suffix, _)| url.ends_with(suffix.as_str()))
            {
                Some((_, bytes)) if bytes.len() as u64 > max_bytes => {
                    Err(fire_net::NetError::TooLarge {
                        url: url.to_owned(),
                        max_bytes,
                    })
                }
                Some((_, bytes)) => Ok(bytes.clone()),
                None => Err(fire_net::NetError::Status {
                    url: url.to_owned(),
                    status: 404,
                }),
            }
        }
    }

    #[test]
    fn a_check_asks_for_the_pointer_and_documents_and_names_nothing_of_the_machine() {
        let recording = Recording::default();
        recording
            .answers
            .lock()
            .unwrap()
            .push(("fire-edge/latest.json".to_owned(), b"{}".to_vec()));
        let source = HostSource::with_fetcher(DEFAULT_BASE, Box::new(recording.clone()));
        assert_eq!(source.pointer(Channel::Edge).unwrap(), Some(b"{}".to_vec()));
        let error = source
            .fetch("fire-edge-12", "release.json", 10)
            .unwrap_err();
        assert_eq!(error.reason(), Some(Reason::HttpStatus));
        assert_eq!(
            *recording.asked.lock().unwrap(),
            [
                "https://github.com/ever-co/fire/releases/download/fire-edge/latest.json",
                "https://github.com/ever-co/fire/releases/download/fire-edge-12/release.json",
            ]
        );
        // No release on a channel is its own reason.
        let empty = HostSource::with_fetcher(DEFAULT_BASE, Box::new(Recording::default()));
        assert_eq!(
            empty.pointer(Channel::Beta).unwrap_err().reason(),
            Some(Reason::NoReleaseOnChannel)
        );
        assert_eq!(USER_AGENT, "ever-fire");
    }

    #[test]
    fn a_folder_has_a_pointer_or_not_and_holds_files_by_name_only() {
        let dir = tempfile::tempdir().unwrap();
        let source = FolderSource::new(dir.path());
        assert_eq!(source.pointer(Channel::Edge).unwrap(), None);
        std::fs::write(dir.path().join("latest.json"), b"{}").unwrap();
        std::fs::write(dir.path().join("release.json"), b"12345").unwrap();
        assert_eq!(source.pointer(Channel::Edge).unwrap(), Some(b"{}".to_vec()));
        assert_eq!(source.fetch("any", "release.json", 5).unwrap(), b"12345");
        assert_eq!(
            source.fetch("any", "release.json", 4).unwrap_err().reason(),
            Some(Reason::SizeMismatch)
        );
        assert_eq!(
            source.fetch("any", "../x", 4).unwrap_err().reason(),
            Some(Reason::NoReleaseForTarget)
        );
        assert!(source.is_folder());
    }
}
