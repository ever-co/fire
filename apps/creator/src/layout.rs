// SPDX-License-Identifier: Apache-2.0
use crate::{Asset, BASE, Error, LIMIT, MIB, MIN, Manifest, RESERVE, Result};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Blob {
    pub sha256: String,
    pub offset: u64,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub capacity: u64,
    pub data_start: u64,
    pub data_bytes: u64,
    pub transfer_bytes: u64,
    pub blobs: Vec<Blob>,
    #[serde(skip)]
    pub(crate) assets: Vec<Asset>,
}

fn align(value: u64, alignment: u64) -> Result<u64> {
    value
        .checked_next_multiple_of(alignment)
        .ok_or_else(|| Error::other("Size overflow"))
}

impl Manifest {
    pub fn plan(&self, capacity: u64, ids: &[String]) -> Result<Plan> {
        if !(MIN..LIMIT).contains(&capacity) || !capacity.is_multiple_of(512) {
            return Err(Error::other(
                "Choose a 512-byte-sector target of at least 16 GB and under 2 TiB",
            ));
        }
        let mut offset = MIB;
        let mut transfer_bytes = BASE;
        let mut assets = vec![self.image.clone()];
        let mut blobs = Vec::new();
        for entry in &self.extras {
            if ids.contains(&entry.id) {
                blobs.push(Blob {
                    sha256: entry.sha256.clone(),
                    offset,
                    bytes: entry.bytes,
                });
                assets.push(entry.asset());
                offset = align(
                    offset
                        .checked_add(entry.bytes)
                        .ok_or_else(|| Error::other("Content size overflow"))?,
                    4096,
                )?;
                transfer_bytes = transfer_bytes
                    .checked_add(entry.bytes)
                    .ok_or_else(|| Error::other("Release size overflow"))?;
            }
        }
        if blobs.len() != ids.len() {
            return Err(Error::other("Unknown or repeated optional download"));
        }
        let data_start = BASE
            .checked_add(align(offset, MIB)?)
            .ok_or_else(|| Error::other("Image size overflow"))?;
        let data_bytes = capacity
            .checked_sub(data_start)
            .filter(|n| *n >= RESERVE)
            .ok_or_else(|| {
                Error::other("Choose fewer downloads or a larger drive to keep 4 GiB free")
            })?;
        let plan = Plan {
            capacity,
            data_start,
            data_bytes,
            transfer_bytes,
            blobs,
            assets,
        };
        plan.header()?;
        Ok(plan)
    }
}

impl Plan {
    pub(crate) fn header(&self) -> Result<Vec<u8>> {
        let mut header = b"FIREPACK1\n".to_vec();
        #[derive(Serialize)]
        struct Pack<'a> {
            blobs: &'a [Blob],
        }
        serde_json::to_writer(&mut header, &Pack { blobs: &self.blobs }).map_err(Error::other)?;
        header.push(b'\n');
        if header.len() > MIB as usize {
            return Err(Error::other("Too many optional downloads"));
        }
        header.resize(MIB as usize, 0);
        Ok(header)
    }
    pub(crate) fn mbr(&self, mut sector: [u8; 512]) -> Result<[u8; 512]> {
        if sector[510..] != [0x55, 0xaa] || sector[478..510] != [0; 32] {
            return Err(Error::other(
                "The base image has no free pack and data partition slots",
            ));
        }
        let mut last = 1;
        for start in [446, 462] {
            let p = &sector[start..start + 16];
            let first = u64::from(u32::from_le_bytes([p[8], p[9], p[10], p[11]]));
            let sectors = u64::from(u32::from_le_bytes([p[12], p[13], p[14], p[15]]));
            if p[4] == 0 || first < last || sectors == 0 || first + sectors > BASE / 512 {
                return Err(Error::other("Invalid system partitions in base image"));
            }
            last = first + sectors;
        }
        for (start, kind, at, bytes) in [
            (478, 0xda, BASE, self.data_start - BASE),
            (494, 0x83, self.data_start, self.data_bytes),
        ] {
            let slot = &mut sector[start..start + 16];
            slot[1..4].copy_from_slice(&[0xfe, 0xff, 0xff]);
            slot[4] = kind;
            slot[5..8].copy_from_slice(&[0xfe, 0xff, 0xff]);
            slot[8..12]
                .copy_from_slice(&u32::try_from(at / 512).map_err(Error::other)?.to_le_bytes());
            slot[12..16].copy_from_slice(
                &u32::try_from(bytes / 512)
                    .map_err(Error::other)?
                    .to_le_bytes(),
            );
        }
        Ok(sector)
    }
}
