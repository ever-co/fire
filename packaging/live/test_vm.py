# SPDX-License-Identifier: Apache-2.0
"""Exercise boot acceptance and rejection checks without starting a VM."""
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import vm


class ProofEvidence(unittest.TestCase):
    def test_small_selection_needs_inference_from_the_right_model(self):
        line = b"fire live brain.minicpm5-2b backend=cpu layers=0 validated runtime=cpu"
        automatic = b"\nFire proof: PASS automatic served model selection"
        vm.check_small(line + automatic)
        larger = line.replace(b"minicpm5-2b", b"qwen3-5-4b")
        for invalid in (b"", line, larger + automatic, line + b"\n" + larger + automatic,
                        line.replace(b"validated", b"failed") + automatic):
            with self.subTest(invalid=invalid), self.assertRaises(SystemExit):
                vm.check_small(invalid)

    @staticmethod
    def transcript():
        return b"\r\n".join([
            b"Fire Live: system verified",
            b"Fire proof: private user, offline, delivery cache verified",
            b"Fire proof: signed KB accepted, asking the local brain",
            b"Fire proof: PASS local plan, 2 calls, 98.9s",
            b"Fire proof: PASS activated bundled model and engine",
            b"[ 245.789] python3[555]: Authenticated local chat Blue",
            b"Stopped local service and revoked the test key",
            b"Fire proof: PASS authenticated offline chat and revocation, 105.0s",
        ])

    def test_chat_requires_real_answer_and_shutdown_in_order(self):
        serial = self.transcript()
        vm.check_chat(serial)
        for marker in (b"system verified", b"private user", b"signed KB", b"2 calls",
                       b"activated", b"Blue", b"Stopped", b"revocation"):
            with self.subTest(marker=marker), self.assertRaises(SystemExit):
                vm.check_chat(serial.replace(marker, b"0 calls"))
        with self.assertRaises(SystemExit):
            vm.check_chat(serial.replace(b"Blue", b"Blue sky"))

    def test_second_engine_requires_an_independent_answer_and_all_records(self):
        chat = self.transcript()
        start = b"Fire proof: PASS local plan,"
        done = b"Fire proof: PASS authenticated offline chat"
        serial = chat.replace(start, b"\n".join((
            b"Colibri proof: verified 2.4.0 and referenced the embedded 4B file",
            b"Colibri proof: authenticated CPU chat HTTP 200 blue",
            b"Colibri proof: server stopped",
            b"fire live brain.qwen3-5-4b backend=cpu layers=0 validated runtime=cpu", start)))
        serial = serial.replace(done, b'Fire evidence: {"count":1}\n'
                                b'Fire recipe: {"kind":"result","result":"ok","run_id":"example",'
                                b'"step":{"recipe":"engine.fixture/verify"}}\n' + done)
        vm.check_engines(serial)
        for invalid in (chat, serial.replace(b"200 blue", b"200 red"),
                        serial.replace(b"server stopped", b""), serial.replace(b"backend=cpu", b"backend="),
                        serial.replace(b'"count":1', b'"count":2'), serial.replace(b'"ok"', b'"failed"')):
            with self.assertRaises(SystemExit):
                vm.check_engines(invalid)
        with self.assertRaises(SystemExit):
            vm.check_chat(serial.replace(b"Blue", b"") + b"\nAuthenticated local chat Blue\n")

    @patch("vm.control")
    @patch("vm.time.sleep")
    def test_unattended_chat_rejects_bad_evidence_before_poweroff(self, sleep, control):
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            (run / "before.sha256").write_text("0" * 64)
            (run / "serial.log").write_bytes(self.transcript().replace(b"Blue", b"Red"))
            with self.assertRaisesRegex(SystemExit, "out-of-order"):
                vm.finish_chat(run)
            (run / "serial.log").write_bytes(b"")
            with patch("vm.time.monotonic", side_effect=[0, 3601]), self.assertRaisesRegex(
                    SystemExit, "timed out"):
                vm.finish_chat(run)
            (run / "after.sha256").write_text("0" * 64)
            with self.assertRaisesRegex(SystemExit, "already exited"):
                vm.finish_chat(run)
        control.assert_not_called()
        sleep.assert_not_called()

    @patch("vm.time.sleep")
    def test_unattended_chat_reads_the_disk_after_poweroff(self, sleep):
        for damage in ("none", "digest", "disk", "missing"):
            with self.subTest(damage=damage), tempfile.TemporaryDirectory() as folder:
                run = Path(folder)
                disk = run / "other.img"
                disk.write_bytes(b"original")
                original = vm.digest(disk)
                (run / "before.sha256").write_text(original)
                (run / "serial.log").write_bytes(self.transcript())
                seen = []

                def command(directory, action, output):
                    self.assertEqual(directory, run)
                    seen.append(action)
                    if action == "screen":
                        self.assertEqual(output, run / "chat.png")
                    elif damage != "missing":
                        (run / "after.sha256").write_text("0" * 64 if damage == "digest" else original)
                        if damage == "disk":
                            disk.write_bytes(b"different")

                with patch("vm.control", side_effect=command), patch(
                        "vm.time.monotonic", side_effect=[0, 0, 121]):
                    if damage == "none":
                        vm.finish_chat(run)
                    else:
                        with self.assertRaisesRegex(SystemExit, "disk"):
                            vm.finish_chat(run)
                self.assertEqual(seen, ["screen", "poweroff"])

    @patch("vm.subprocess.Popen")
    @patch("vm.time.sleep")
    def test_firmware_log_can_arrive_late(self, sleep, popen):
        proc = popen.return_value.__enter__.return_value
        proc.poll.return_value = None
        with tempfile.TemporaryDirectory() as folder:
            run = Path(folder)
            log = run / "serial.log"

            def tick(_):
                if sleep.call_count == 2:
                    log.write_bytes(b"Secure boot enabled\nFire system checksum mismatch\n"
                                    b"Halting automatically due to panic= boot argument\n")
                elif sleep.call_count > 2:
                    self.fail("missed rejection")

            sleep.side_effect = tick
            vm.rejected([], run, corrupt=True)
            proc.terminate.assert_called_once()
            sleep.side_effect = None
            log.write_bytes(log.read_bytes() + b"(initramfs)")
            with self.assertRaisesRegex(SystemExit, "opened a console"):
                vm.rejected([], run, corrupt=True)

    @patch("vm.subprocess.Popen")
    @patch("vm.time.sleep")
    def test_early_vm_exit_is_not_a_rejection(self, sleep, popen):
        popen.return_value.__enter__.return_value.poll.return_value = 1
        with tempfile.TemporaryDirectory() as folder, self.assertRaisesRegex(SystemExit, "did not start"):
            vm.rejected([], Path(folder))


class BootPair(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.first, self.second = [Path(tmp.name) / n for n in ("one", "two")]
        for run, cache, proof in [
            (self.first, "initialized", "atomic store promotion succeeded"),
            (self.second, "reused", "verified a cached file from an earlier boot"),
        ]:
            run.mkdir()
            (run / "other.img").write_bytes(run.name.encode())
            for stage in ("before", "after"):
                (run / f"{stage}.sha256").write_text(vm.digest(run / "other.img") + "\n")
            (run / "serial.log").write_text(
                "Fire Live: system verified\n"
                f"Fire Live: {cache} USB cache\n"
                f"Fire proof: {proof}\n"
                "Fire proof: private user, offline, delivery cache verified\n"
                "Fire proof: signed KB accepted, asking the local brain\n"
                "Fire proof: PASS local plan, 2 calls, 123.4s\n"
            )

    def test_completed_boots(self):
        vm.check_pair(self.first, self.second)

    def test_cannot_reuse_same_evidence(self):
        with self.assertRaisesRegex(SystemExit, "witness disk"):
            vm.check_pair(self.first, self.first)

    def test_modified_witness(self):
        (self.second / "other.img").write_bytes(b"edited")
        with self.assertRaisesRegex(SystemExit, "witness disk"):
            vm.check_pair(self.first, self.second)

    def test_missing_proof_or_zero_calls(self):
        log = self.second / "serial.log"
        original = log.read_text()
        for marker in ("system verified", "reused USB cache", "verified a cached file",
                       "private user", "signed KB accepted", "2 calls"):
            with self.subTest(marker=marker):
                log.write_text(original.replace(marker, "0 calls"))
                with self.assertRaises(SystemExit):
                    vm.check_pair(self.first, self.second)


if __name__ == "__main__":
    unittest.main()
