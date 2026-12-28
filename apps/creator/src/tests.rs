// SPDX-License-Identifier: Apache-2.0
use crate::*;
use fire_net::download::{Opened, Request, Transport};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

fn asset(bytes: &[u8]) -> Asset {
    Asset {
        url: "https://example.invalid/signed".into(),
        bytes: bytes.len() as u64,
        sha256: lower_hex(&Sha256::digest(bytes)),
    }
}

fn release() -> Manifest {
    let extra = |n: usize| Extra {
        id: n.to_string(),
        title: format!("Test {n}"),
        kind: Kind::Model,
        bytes: n as u64,
        sha256: lower_hex(&Sha256::digest(n.to_le_bytes())),
        url: "https://example.invalid/model".into(),
    };
    Manifest {
        schema: "ever-fire/live@1".into(),
        version: "fixture".into(),
        image: Asset {
            bytes: BASE,
            ..asset(b"image")
        },
        extras: vec![extra(1), extra(4097)],
    }
}

#[test]
fn empty_pack_and_ordered_selection() {
    let r = release();
    let empty = r.plan(MIN, &[]).unwrap();
    assert_eq!(empty.data_start, BASE + MIB);
    assert_eq!(empty.data_bytes, MIN - BASE - MIB);
    let bytes = empty.header().unwrap();
    let header = b"FIREPACK1\n{\"blobs\":[]}\n";
    assert!(bytes.starts_with(header));
    assert!(bytes[header.len()..].iter().all(|b| *b == 0));
    let p = r.plan(MIN, &["4097".into(), "1".into()]).unwrap();
    assert_eq!(p.blobs[0].offset, MIB);
    assert_eq!(p.blobs[1].offset, MIB + 4096);
    assert_eq!(p.data_start, BASE + 2 * MIB);
    assert_eq!(p.data_bytes + p.data_start, MIN);
    assert_eq!(p.transfer_bytes, BASE + 4098);
}

#[test]
fn capacity_and_ambiguous_selection_are_rejected() {
    let mut r = release();
    for capacity in [MIN - 512, MIN + 1, LIMIT, u64::MAX] {
        assert!(r.plan(capacity, &[]).is_err());
    }
    assert!(r.plan(MIN, &["missing".into()]).is_err());
    assert!(r.plan(MIN, &["1".into(), "1".into()]).is_err());
    for bytes in [MIN - BASE - RESERVE, u64::MAX] {
        r.extras[0].bytes = bytes;
        assert!(r.plan(MIN, &["1".into()]).is_err());
    }
}

#[test]
fn mbr_rejects_bad_base_and_occupied_slots() {
    let p = release().plan(MIN, &[]).unwrap();
    let mut block = [0; 512];
    assert!(p.mbr(block).is_err());
    block[510..].copy_from_slice(&[0x55, 0xaa]);
    for (n, kind, start) in [(446, 0xef, 1u32), (462, 0x83, 3u32)] {
        block[n + 4] = kind;
        block[n + 8..n + 12].copy_from_slice(&start.to_le_bytes());
        block[n + 12] = 2;
    }
    let valid = p.mbr(block).unwrap();
    assert_eq!(valid[..478], block[..478]);
    assert_eq!(valid[510..], block[510..]);
    assert!(p.mbr(valid).is_err());
    block[470] = 2;
    assert!(p.mbr(block).is_err());
}

struct Server {
    expected_offset: u64,
    from: u64,
    body: &'static [u8],
}
impl Transport for Server {
    fn open(&self, req: &Request<'_>) -> fire_net::Result<Opened> {
        assert_eq!(req.offset, self.expected_offset);
        Ok(Opened::Body {
            from: self.from,
            total: None,
            validator: None,
            body: Box::new(Cursor::new(self.body)),
        })
    }
}

#[test]
fn incomplete_and_resumed_content_is_pinned() {
    for from in [0, 3] {
        let temp = tempfile::tempdir().unwrap();
        let data = b"payload";
        let a = asset(data);
        let chunk = Server {
            expected_offset: 0,
            from: 0,
            body: &data[..3],
        };
        assert!(cache::fetch(temp.path(), &a, &chunk, &mut |_| {}).is_err());
        assert!(!temp.path().join(&a.sha256).exists());
        let next = Server {
            expected_offset: 3,
            from,
            body: &data[from as usize..],
        };
        let mut f = cache::fetch(temp.path(), &a, &next, &mut |_| {}).unwrap();
        let mut body = Vec::new();
        f.read_to_end(&mut body).unwrap();
        assert_eq!(body, data);
    }
}

#[test]
fn wrong_digest_range_or_length_never_publishes() {
    for (from, body) in [(0, &b"bad"[..]), (3, &b"yes"[..]), (0, &b"yes!"[..])] {
        let temp = tempfile::tempdir().unwrap();
        let a = asset(b"yes");
        let bad = Server {
            expected_offset: 0,
            from,
            body,
        };
        assert!(cache::fetch(temp.path(), &a, &bad, &mut |_| {}).is_err());
        assert!(!temp.path().join(&a.sha256).exists());
    }
}

#[test]
fn release_folder_is_read_only_and_checked_first() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path();
    let missing = folder.join("no-cache");
    let a = asset(b"yes");
    assert!(cache::cached(folder, &missing, &a, true, &mut |_| {}).is_err());
    let local = folder.join(&a.sha256);
    std::fs::write(&local, b"bad").unwrap();
    assert!(cache::cached(folder, &missing, &a, true, &mut |_| {}).is_err());
    std::fs::write(&local, b"yes").unwrap();
    assert!(cache::cached(folder, &missing, &a, true, &mut |_| {}).is_ok());
    assert!(!missing.exists());
}

#[test]
fn host_and_redirect_boundaries() {
    for url in [
        "file:///tmp/no",
        "http://example.org",
        "https://name:secret@example.org/",
        "https://example.org/#a",
    ] {
        assert!(manifest::https(url).is_err());
    }
    struct Redirect;
    impl Transport for Redirect {
        fn open(&self, req: &Request<'_>) -> fire_net::Result<Opened> {
            assert_eq!(req.url, "https://example.invalid/signed");
            Ok(Opened::Redirect {
                to: "https://other.invalid/unsolicited".into(),
            })
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let err = cache::fetch(temp.path(), &asset(b"yes"), &Redirect, &mut |_| {}).unwrap_err();
    assert!(err.to_string().contains("Untrusted download redirect"));
}
