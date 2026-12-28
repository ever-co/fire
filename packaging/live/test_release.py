# SPDX-License-Identifier: Apache-2.0
"""Signed boot binding, production separation and post-install evidence."""
import gzip
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

import audit
import bundle
import catalog
import disk
import proof
import writer_vm


class ImageChecks(unittest.TestCase):
    def test_guest_projection_keeps_failed_attempts_and_omits_private_fields(self):
        run = "run_" + "X" * 26
        step = {"recipe": "engine.fixture/verify", "variant": "linux-x64-cpu",
                "id": "answers", "path": "/private"}
        event = {"kind": "result", "run_id": run, "step": step,
                 "outputs": {"prompt": "private text"}, "duration_ms": 81}
        records = list(proof.recipe_records([
            {"kind": "note", "outputs": {"code": "release_recorded", "kb_release": 258}},
            {"kind": "note", "outputs": {"code": "profile_recorded", "hardware_class": "cpu.s"}},
            {"kind": "note", "outputs": {"code": "brain_recorded", "key": "private"}},
            {**event, "result": "failed"}, {**event, "result": "ok"}]))
        self.assertEqual(len(records), 4)
        self.assertEqual([r["result"] for r in records[2:]], ["failed", "ok"])
        self.assertNotIn("private", str(records))
        self.assertEqual(records[2]["duration_ms"], 81)
        with self.assertRaises(RuntimeError):
            list(proof.recipe_records([{**event, "run_id": "/private"}]))
        with self.assertRaises(RuntimeError):
            list(proof.recipe_records([{**event, "step": {**step, "id": "answer\nforged"}}]))

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for folder in ("kb", "blobs", "kb-keys"):
            (self.root / folder).mkdir()

    @patch("proof.subprocess.run")
    def test_refused_model_pick_is_not_a_successful_plan(self, run):
        # A review may still contain the prior plan when a forced pick is refused.
        run.return_value = subprocess.CompletedProcess([], 3, b'{"outcome":"planned"}')
        with self.assertRaisesRegex(RuntimeError, "plan: exit status 3"):
            proof.ask("plan", "--model", "too-large")
        run.return_value = subprocess.CompletedProcess([], 1, b'{"error":{"code":"CHECK_FAILED"}}')
        with self.assertRaisesRegex(RuntimeError, "plan: CHECK_FAILED"):
            proof.ask("plan")

    def test_correct_partition_and_exact_signed_parameters(self):
        boot = (b"boot=firelive root=PARTUUID=00c0ffee-02 ro fire.sha256=" + b"b" * 64 +
                b" fire.bytes=67 systemd.gpt_auto=no fstab=no noresume systemd.swap=no panic=0 "
                b"console=tty0 console=ttyS0,115200n8")
        header = disk.mbr(0xc0ffee)
        self.assertEqual(audit.binding(header, boot + b"\0"), ("b" * 64, 67))
        for bad in [boot.replace(b"-02", b"-01"), boot.replace(b" ro ", b" rw "),
                    boot + b" init=/bin/sh", boot.replace(b"=67", b"=9000000000"),
                    boot.replace(b"noresume", b"resume"), boot.replace(b"panic=0 ", b"")]:
            with self.assertRaises(ValueError):
                audit.binding(header, bad)

    def test_declared_root_bytes_must_match(self):
        with (self.root / "image").open("xb") as f:
            f.write(disk.mbr(1))
            f.seek(audit.OFFSET)
            f.write(b"x")
        cmd = (b"boot=firelive root=PARTUUID=00000001-02 ro fire.sha256=" + b"0" * 64 +
               b" fire.bytes=1 systemd.gpt_auto=no fstab=no noresume systemd.swap=no panic=0 "
               b"console=tty0 console=ttyS0,115200n8")
        with self.assertRaisesRegex(ValueError, "signed digest"):
            audit.check_root(self.root / "image", cmd)

    def test_production_no_test_files_or_extra_keys(self):
        files = {"usr/bin/fire", "usr/bin/fire-helper", "usr/bin/ever-fire-desktop",
                 audit.PREFIX + "session", audit.PREFIX + "updates.py", audit.PREFIX + "catalog.py"}
        audit.check_names(files, self.root, True)
        for extra in ("kb-keys/dev-test.pub", "proof.py", "development", "offline_smoke.py"):
            with self.assertRaises(ValueError):
                audit.check_names(files | {audit.PREFIX + extra}, self.root, True)

    def test_test_archive_is_complete(self):
        raw = gzip.decompress(writer_vm.archive({"scripts/firewriter": b"mountroot() { :; }"}))
        self.assertTrue(raw.startswith(b"070701"))
        self.assertIn(b"TRAILER!!!\0", raw)
        self.assertEqual(len(raw) % 4, 0)

    def test_creator_stage_requires_notices_in_each_portable_folder(self):
        for folder, executable in (("Linux", "fire-usb"), ("Windows", "ever-fire-usb-creator.exe")):
            stage = self.root / folder
            stage.mkdir()
            (stage / executable).write_bytes(b"fixture")
            for name in ("LICENSE.txt", "NOTICE.txt", "THIRD-PARTY-NOTICES.txt"):
                with self.assertRaisesRegex(ValueError, "missing or empty"):
                    bundle.check_creator_notices(self.root)
                (stage / name).touch()
                with self.assertRaisesRegex(ValueError, "missing or empty"):
                    bundle.check_creator_notices(self.root)
                (stage / name).write_bytes(b"notice")
            bundle.check_creator_notices(self.root)

    def test_signed_bundle_detects_changes_and_extra_files(self):
        private = self.root / "private"
        subprocess.run(["openssl", "genpkey", "-algorithm", "Ed25519", "-out", private], check=True)
        private.chmod(0o600)
        public = self.root / "trusted"
        public.write_text(catalog.signing_key(private).hex())
        kit = self.root / "kit"
        (kit / "Release").mkdir(parents=True)
        (kit / "Release/public.hex").write_bytes(public.read_bytes())
        program = kit / "Creator"
        program.write_bytes(b"fixture")
        bundle.sign(kit, private)
        bundle.verify(kit, public)
        program.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            bundle.verify(kit, public)
        program.write_bytes(b"fixture")
        (kit / "extra").touch()
        with self.assertRaises(ValueError):
            bundle.verify(kit, public)
        with self.assertRaises(ValueError):
            bundle.sign(kit, private)

    def test_enters_done_on_the_last_transition(self):
        rows = [{"kind": "step", "state": s} for s in ("BENCH", "TUNE", "VERIFY", "PUBLISH")]
        for name in ("a" * 64, "b" * 64):
            (self.root / "blobs" / name).touch()
            rows.insert(0, {"kind": "result", "state": "EXECUTE", "result": "ok",
                            "outputs": {"fetched": False, "sha256": name}})
        rows.append({"kind": "transition", "state": "PUBLISH",
                     "transition": {"from": "PUBLISH", "to": "DONE"}})
        proof.check_journal(rows, self.root)
        with self.assertRaises(RuntimeError):
            proof.check_journal(rows[:-1], self.root)
        rows[0]["outputs"]["fetched"] = True
        with self.assertRaises(RuntimeError):
            proof.check_journal(rows, self.root)


if __name__ == "__main__":
    unittest.main()
