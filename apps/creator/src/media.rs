// SPDX-License-Identifier: Apache-2.0
use crate::{BASE, Error, MIB, Plan, Progress, Result, cache::digest};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};

fn copy(
    source: &mut File,
    out: &mut File,
    bytes: u64,
    sparse: bool,
    update: &mut dyn FnMut(Progress),
) -> Result<()> {
    let mut block = vec![0u8; MIB as usize];
    let mut count = 0;
    while count < bytes {
        let n = (bytes - count).min(MIB) as usize;
        source.read_exact(&mut block[..n])?;
        let padded = n.next_multiple_of(512);
        block[n..padded].fill(0);
        if sparse && block[..padded].iter().all(|b| *b == 0) {
            out.seek_relative(padded as i64)?;
        } else {
            out.write_all(&block[..padded])?;
        }
        count += n as u64;
        update(Progress::new("Writing", count, bytes));
    }
    Ok(())
}

pub(crate) fn inspect_base(plan: &Plan, base: &mut File) -> Result<[u8; 512]> {
    base.rewind()?;
    let mut first = [0; 512];
    base.read_exact(&mut first)?;
    plan.mbr(first)
}

fn marker() -> [u8; 4096] {
    let mut marker = [0; 4096];
    let text = b"FIRE-DATA-INIT-1\n";
    marker[..text.len()].copy_from_slice(text);
    marker
}

fn verify_at(out: &mut File, offset: u64, expected: &[u8]) -> Result<()> {
    let mut data = vec![0; expected.len()];
    out.seek(SeekFrom::Start(offset))?;
    out.read_exact(&mut data)?;
    if data != expected {
        return Err(Error::other("Partition metadata failed readback"));
    }
    Ok(())
}

impl Plan {
    pub(crate) fn write_to(
        &self,
        out: &mut File,
        sources: &mut [File],
        sparse: bool,
        update: &mut dyn FnMut(Progress),
    ) -> Result<()> {
        let mbr = inspect_base(self, &mut sources[0])?;
        let header = self.header()?;
        // Never expose the new boot table or initialization marker before the data verifies.
        out.rewind()?;
        out.write_all(&[0; 512])?;
        out.seek(SeekFrom::Start(self.data_start))?;
        out.write_all(&[0; 4096])?;
        if !sparse {
            // Clear any backup GPT header left at the old end of a removable drive.
            out.seek(SeekFrom::Start(self.capacity - 512))?;
            out.write_all(&[0; 512])?;
        }
        out.seek(SeekFrom::Start(512))?;
        copy(&mut sources[0], out, BASE - 512, sparse, update)?;
        out.seek(SeekFrom::Start(BASE))?;
        out.write_all(&header)?;
        for (blob, input) in self.blobs.iter().zip(sources.iter_mut().skip(1)) {
            out.seek(SeekFrom::Start(BASE + blob.offset))?;
            copy(input, out, blob.bytes, sparse, update)?;
        }
        out.sync_all()?;
        #[cfg(target_os = "linux")]
        if !sparse {
            // Ask the kernel to evict the just-written pages before the readback pass.
            rustix::fs::fadvise(&*out, 0, None, rustix::fs::Advice::DontNeed)?;
        }
        // Verify sector zero against the signed input using the unmodified slot bytes.
        // Hash the remaining signed base from the target and compare the final MBR separately.
        use sha2::{Digest, Sha256};
        let mut original = mbr;
        original[478..510].fill(0);
        let mut hash = Sha256::new();
        hash.update(original);
        out.seek(SeekFrom::Start(512))?;
        let mut buf = vec![0u8; MIB as usize];
        let mut at = 512;
        while at < BASE {
            let n = (BASE - at).min(MIB) as usize;
            out.read_exact(&mut buf[..n])?;
            hash.update(&buf[..n]);
            at += n as u64;
            update(Progress::new("Verifying image", at, BASE));
        }
        if crate::lower_hex(&hash.finalize()) != self.assets[0].sha256 {
            return Err(Error::other(
                "Image readback failed. Do not boot this drive",
            ));
        }
        verify_at(out, BASE, &header)?;
        if !sparse {
            verify_at(out, self.capacity - 512, &[0; 512])?;
        }
        for blob in &self.blobs {
            out.seek(SeekFrom::Start(BASE + blob.offset))?;
            if digest(out, blob.bytes, 512, &mut |n| {
                update(Progress::new("Verifying downloads", n, blob.bytes))
            })? != blob.sha256
            {
                return Err(Error::other("Optional content failed readback"));
            }
        }
        out.seek(SeekFrom::Start(self.data_start))?;
        out.write_all(&marker())?;
        out.sync_all()?;
        verify_at(out, self.data_start, &marker())?;
        out.rewind()?;
        out.write_all(&mbr)?;
        out.sync_all()?;
        verify_at(out, 0, &mbr)?;
        Ok(())
    }
}

#[test]
fn damaged_marker_fails_readback() {
    let mut file = tempfile::tempfile().unwrap();
    let mut bytes = marker();
    bytes[4095] ^= 1;
    file.write_all(&bytes).unwrap();
    assert!(verify_at(&mut file, 0, &marker()).is_err());
}
