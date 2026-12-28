# SPDX-License-Identifier: Apache-2.0
"""The OS must refuse unsafe layouts before invoking mount or mkfs."""
import json
import unittest
from unittest.mock import patch

import disk
import media


class Media(unittest.TestCase):
    capacity = 16_000_000_000

    def disk(self):
        sector = disk.mbr(0xc0ffee)
        end = media.BASE + media.MIB
        sector[478:494] = disk.partition(0xda, media.BASE, media.MIB)
        sector[494:510] = disk.partition(0x83, end, self.capacity - end)
        return sector

    def test_exact_capacity(self):
        layout = media.table(self.disk(), self.capacity // 512)
        self.assertEqual(layout[2], (10485760, 2048))

    def test_refuse_mutated_table(self):
        for byte in (450, 454, 458, 466, 470, 474, 482, 486, 490, 498, 502, 506, 511):
            with self.subTest(byte=byte):
                sector = self.disk()
                sector[byte] ^= 1
                with self.assertRaises(ValueError):
                    media.table(sector, self.capacity // 512)
        for size in (2**32+1, 15000, self.capacity//512 + 1):
            with self.assertRaises(ValueError):
                media.table(self.disk(), size)

    def test_uninitialized_or_ambiguous(self):
        for bad in (disk.mbr(0), disk.mbr(1), self.disk()[:500]):
            with self.assertRaises(ValueError):
                media.table(bad, self.capacity // 512)
        with patch.object(media, "boot_parts", side_effect=ValueError("ambiguous")), \
                patch.object(media, "run") as run, patch.object(media.os, "geteuid", return_value=0):
            with self.assertRaises(ValueError):
                media.main()
            run.assert_not_called()

    def test_initialization_requires_exact_marker_without_recognized_filesystem(self):
        self.assertFalse(media.existing(media.MARKER, 2, {}))
        self.assertFalse(media.existing(media.MARKER, 0, {"DEVNAME": "/dev/sda4", "PART_ENTRY_NUMBER": "4"}))
        self.assertTrue(media.existing(b"", 0, {"TYPE": "ext4", "LABEL": "FIRE-DATA"}))
        for marker, code, tags in [(b"", 2, {}), (media.MARKER, 4, {}), (media.MARKER, 8, {}),
                                  (media.MARKER, 0, {"TYPE": "ntfs"}),
                                  (media.MARKER, 0, {"TYPE": "ext4", "LABEL": "host"}),
                                  (media.MARKER[:-1] + b"X", 2, {})]:
            with self.assertRaises(ValueError):
                media.existing(marker, code, tags)

    def header(self, entries):
        return (b"FIREPACK1\n" + json.dumps({"blobs": entries}).encode() + b"\n").ljust(media.MIB, b"\0")

    def test_empty_and_valid_pack(self):
        self.assertEqual(media.index(self.header([]), media.MIB), [])
        a = dict(offset=media.MIB, bytes=7, sha256="a"*64)
        self.assertEqual(media.index(self.header([a]), media.MIB+7), [(media.MIB, 7, "a"*64)])

    def test_bad_pack(self):
        a = dict(offset=media.MIB, bytes=4097, sha256="a"*64)
        b = dict(offset=media.MIB + 4096, bytes=2, sha256="b"*64)
        for items in ([a, b], [a, a], [dict(a, offset=True)], [dict(a, bytes=False)],
                      [dict(a, bytes=0)], [dict(a, offset=0)], [dict(a, offset=media.MIB+1)],
                      [dict(a, bytes=media.MIB+1)], [dict(a, sha256="../escape")],
                      [dict(a, extra="a")], [dict(a, sha256="A"*64)]):
            with self.assertRaises(ValueError):
                media.index(self.header(items), 2*media.MIB)
        for raw in (b"", self.header([])[:-1] + b"x",
                    b'FIREPACK1\n{"blobs":[],"blobs":[]}\n'.ljust(media.MIB, b"\0")):
            with self.assertRaises(ValueError):
                media.index(raw, media.MIB)
