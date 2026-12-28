// SPDX-License-Identifier: Apache-2.0
//! The cache is untrusted. Keep verified files open through writing and check the target again.
use crate::{Asset, Error, MIB, Progress, Result, manifest::https};
use fire_net::download::{self, HttpsTransport, Opened, Pace, Request, Sink, Transport};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

pub(crate) fn digest(
    file: &mut File,
    bytes: u64,
    alignment: usize,
    update: &mut dyn FnMut(u64),
) -> Result<String> {
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut block = vec![0; MIB as usize];
    while total < bytes {
        let n = (bytes - total).min(MIB) as usize;
        file.read_exact(&mut block[..n.next_multiple_of(alignment)])?;
        hash.update(&block[..n]);
        total += n as u64;
        update(total);
    }
    Ok(crate::lower_hex(&hash.finalize()))
}

struct Writer<'a> {
    file: &'a mut File,
    size: u64,
    used: u64,
    update: &'a mut dyn FnMut(Progress),
}
impl Sink for Writer<'_> {
    fn write(&mut self, data: &[u8]) -> Result<()> {
        if data.len() as u64 > self.size - self.used {
            return Err(Error::other("Download exceeded the signed size"));
        }
        self.file.write_all(data)?;
        self.used += data.len() as u64;
        (self.update)(Progress::new("Downloading", self.used, self.size));
        Ok(())
    }
}

fn approved_redirect(origin: &str, next: &str) -> Result<()> {
    let source = https(origin)?;
    let dest = https(next)?;
    if source.origin() == dest.origin() {
        return Ok(());
    }
    let allowed = match source.host_str().unwrap_or_default() {
        "github.com" | "api.github.com" => matches!(
            dest.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        ),
        "huggingface.co" | "hf.co" => dest
            .host_str()
            .is_some_and(|host| host.ends_with(".hf.co") || host.ends_with(".huggingface.co")),
        _ => false,
    };
    if allowed && dest.port().is_none() {
        Ok(())
    } else {
        Err(Error::other("Untrusted download redirect"))
    }
}

fn verify(f: &mut File, asset: &Asset, update: &mut dyn FnMut(Progress)) -> Result<()> {
    if !f.metadata()?.is_file() || f.metadata()?.len() != asset.bytes {
        return Err(Error::other("Cache file size does not match the release"));
    }
    f.rewind()?;
    if digest(f, asset.bytes, 1, &mut |n| {
        update(Progress::new("Checking download", n, asset.bytes))
    })? != asset.sha256
    {
        return Err(Error::other(format!(
            "Checksum mismatch. Move the invalid cache entry aside and retry ({})",
            &asset.sha256[..12]
        )));
    }
    f.rewind()?;
    Ok(())
}

pub(crate) fn cached(
    release: &Path,
    dir: &Path,
    asset: &Asset,
    offline: bool,
    update: &mut dyn FnMut(Progress),
) -> Result<File> {
    for source in [release, dir] {
        let path = source.join(&asset.sha256);
        if path.try_exists()? {
            if !path.metadata()?.is_file() {
                return Err(Error::other("Expected a regular release file"));
            }
            let mut f = File::open(path)?;
            verify(&mut f, asset, update)?;
            return Ok(f);
        }
    }
    if offline {
        return Err(Error::other(format!(
            "Missing offline file {}",
            asset.sha256
        )));
    }
    fetch(
        dir,
        asset,
        &HttpsTransport::new(
            "Ever-Fire-USB/0.3",
            Duration::from_secs(30),
            Duration::from_secs(60),
        ),
        update,
    )
}

pub(crate) fn fetch(
    dir: &Path,
    asset: &Asset,
    transport: &dyn Transport,
    update: &mut dyn FnMut(Progress),
) -> Result<File> {
    let complete = dir.join(&asset.sha256);
    let partial = dir.join(format!("{}.partial", asset.sha256));
    let exists = complete.try_exists()?;
    let mut f = if exists {
        File::open(&complete)?
    } else {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(0).custom_flags(0x0020_0000);
        }
        let mut part = opts.open(&partial)?;
        let meta = part.metadata()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if meta.nlink() != 1 {
                return Err(Error::other("Invalid shared partial file"));
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if meta.file_attributes() & 0x400 != 0 {
                return Err(Error::other("Invalid partial link"));
            }
        }
        if !meta.is_file() || meta.len() > asset.bytes {
            return Err(Error::other("Invalid partial download"));
        }
        part.try_lock()
            .map_err(|_| Error::other("Another creator is using this cache"))?;
        let offset = part.metadata()?.len();
        if offset < asset.bytes {
            let mut url = asset.url.clone();
            let mut redirects = 0;
            let response = loop {
                match transport
                    .open(&Request {
                        url: &url,
                        offset,
                        if_range: None,
                    })
                    .map_err(|_| {
                        Error::other(
                            "Could not fetch the signed file. Check your connection and retry.",
                        )
                    })? {
                    Opened::Redirect { to } if redirects < 8 => {
                        approved_redirect(&asset.url, &to)?;
                        url = to;
                        redirects += 1;
                    }
                    Opened::Redirect { .. } => {
                        return Err(Error::other("Too many download redirects"));
                    }
                    Opened::Body {
                        from, total, body, ..
                    } => break (from, total, body),
                }
            };
            let (from, total, body) = response;
            if (from != 0 && from != offset) || total.is_some_and(|n| n != asset.bytes) {
                return Err(Error::other("Invalid download range"));
            }
            // A host ignoring Range sends the complete, pinned file. Recheck it below.
            part.seek(SeekFrom::Start(from))?;
            let mut writer = Writer {
                file: &mut part,
                size: asset.bytes,
                used: from,
                update,
            };
            let pace = Pace {
                idle: Duration::from_secs(60),
                rate: None,
                block_bytes: 256 * 1024,
            };
            download::stream(&url, body, &mut writer, &pace, &AtomicBool::new(false))
                .map_err(|_| Error::other("Download interrupted. Retry to resume."))?;
            if writer.used != asset.bytes {
                return Err(Error::other("Download incomplete. Retry to resume."));
            }
            part.sync_all()?;
        }
        part
    };
    verify(&mut f, asset, update)?;
    if !exists {
        // Use an atomic create, never replace a file another process has published.
        // On Windows a deny-share handle must be closed before publication.
        #[cfg(windows)]
        drop(f);
        if complete.try_exists()? {
            return Err(Error::other("Another creator filled the cache. Try again"));
        }
        #[cfg(target_os = "linux")]
        {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            renameat_with(CWD, &partial, CWD, &complete, RenameFlags::NOREPLACE)?;
        }
        #[cfg(not(target_os = "linux"))]
        std::fs::rename(&partial, &complete)?;
        #[cfg(windows)]
        {
            let mut reopened = File::open(&complete)?;
            if reopened.metadata()?.len() != asset.bytes
                || digest(&mut reopened, asset.bytes, 1, &mut |_| {})? != asset.sha256
            {
                return Err(Error::other("The published cache file changed"));
            }
            reopened.rewind()?;
            return Ok(reopened);
        }
    }
    Ok(f)
}
