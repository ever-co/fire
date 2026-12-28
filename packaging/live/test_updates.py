# SPDX-License-Identifier: Apache-2.0
"""Offline update, replay, trust and recovery tests. No network or device access."""

from contextlib import redirect_stdout
import io
from pathlib import Path
import shutil
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import catalog
import updates


def bundle(folder, release, *, channel="edge", content=b"archive"):
    folder.mkdir(exist_ok=True)
    name = f"kb-1-{channel}-{release}.tar.zst"
    manifest = {"release": release, "channel": channel, "bundle": {
        "name": name, "bytes": len(content), "sha256": updates.digest(content)}}
    (folder / "manifest.json").write_bytes(catalog.encode(manifest))
    (folder / "manifest.json.minisig").write_bytes(b"fixture")
    (folder / name).write_bytes(content)


def verify(_fire, state, root, source, channel, initialize):
    # The actual verifier is exercised separately against a signed KB release.
    if (source / "manifest.json.minisig").read_bytes() != b"fixture":
        raise ValueError("invalid signature")
    raw = (source / "manifest.json").read_bytes()
    return updates.parse(raw)["release"], updates.digest(raw)


class BootTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        base = Path(work.name)
        self.root = base / "image"
        self.root.mkdir()
        (self.root / "development").touch()
        bundle(self.root / "kb", 5)
        self.state = base / "state"
        self.cache = self.state / "store/updates"
        self.cache.mkdir(parents=True)
        self.inbox = self.cache / "inbox"
        self.args = SimpleNamespace(root=self.root, state=self.state, fire="fire")

    def boot(self):
        output = io.StringIO()
        with patch.object(updates, "sync", side_effect=verify), redirect_stdout(output):
            updates.boot(self.args)
        return output.getvalue()

    def test_base_without_network_then_inbox_and_saved_release(self):
        with patch.object(updates, "build_opener") as network:
            self.assertIn("5 from base", self.boot())
            bundle(self.inbox, 6)
            self.assertIn("6 from inbox", self.boot())
            bundle(self.inbox, 5)
            self.assertIn("6 from saved", self.boot())
            network.assert_not_called()
        floor = updates.cursor(self.cache / "accepted.json")
        self.assertEqual(floor[0], 6)
        self.assertFalse(any((self.cache / floor[1]).glob("*.pub")))

    def test_bad_inbox_does_not_replace_valid_base(self):
        bundle(self.inbox, 9)
        (self.inbox / "manifest.json.minisig").write_bytes(b"bad")
        self.assertIn("5 from base", self.boot())
        self.assertFalse((self.cache / "accepted.json").exists())
        bundle(self.inbox, 9)
        (self.inbox / "kb-1-edge-9.tar.zst").write_bytes(b"changed")
        self.assertIn("5 from base", self.boot())
        bundle(self.inbox, 5, content=b"conflict")
        self.assertIn("5 from base", self.boot())
        self.assertFalse((self.cache / "accepted.json").exists())

    def test_never_downgrades_even_when_cache_is_damaged(self):
        bundle(self.inbox, 7)
        self.boot()
        saved = self.cache / updates.cursor(self.cache / "accepted.json")[1]
        (saved / "manifest.json.minisig").write_bytes(b"bad")
        bundle(self.inbox, 6)
        with self.assertRaisesRegex(ValueError, "no fresh verified KB"):
            self.boot()
        bundle(self.inbox, 8)
        self.assertIn("8 from inbox", self.boot())

    def test_interruption_before_publication_preserves_previous_floor(self):
        bundle(self.inbox, 6)
        self.boot()
        bundle(self.inbox, 7)
        with patch.object(updates, "remember", side_effect=OSError("interrupted")), self.assertRaises(OSError):
            self.boot()
        self.assertEqual(updates.cursor(self.cache / "accepted.json")[0], 6)
        self.assertIn("7 from inbox", self.boot())

    def test_expired_base_can_be_replaced_and_insecure_endpoint_is_ignored(self):
        (self.root / "kb/manifest.json.minisig").write_bytes(b"expired")
        (self.cache / "https-url").write_text("http://example.invalid/")
        bundle(self.inbox, 6)
        with patch.object(updates, "build_opener") as network:
            self.assertIn("6 from inbox", self.boot())
            network.assert_not_called()

    def test_opt_in_https_uses_same_staging_and_handles_outage(self):
        source = self.root / "remote"
        bundle(source, 8)
        (self.cache / "https-url").write_text("https://example.invalid/kb/")
        with patch.object(updates, "build_opener") as network:
            network.return_value.open.side_effect = lambda url, timeout: io.BytesIO(
                (source / url.rsplit("/", 1)[1]).read_bytes())
            self.assertIn("8 from https", self.boot())
            network.return_value.open.side_effect = TimeoutError()
            self.assertIn("8 from saved", self.boot())

    def test_production_accepts_no_edge_override(self):
        (self.root / "development").rename(self.root / "unused")
        with self.assertRaisesRegex(ValueError, "unexpected image channel"):
            self.boot()
        bundle(self.root / "kb", 5, channel="stable")
        with patch.object(updates.subprocess, "run") as run:
            run.return_value.stdout = catalog.encode({
                "synced": True, "channel": "stable", "major": 1, "posture": "fresh",
                "trust": "development", "roles": ["dev"], "release": 5,
            })
            with self.assertRaisesRegex(ValueError, "untrusted"):
                updates.sync("fire", self.state, self.root, self.root / "kb", "stable", False)
            self.assertNotIn("--kb-keys", run.call_args.args[0])

    def test_configuration_requires_confirmation_and_can_disable_requests(self):
        config = self.cache / "https-url"
        with patch.object(updates, "STATE", self.state), patch.object(updates.subprocess, "run") as run:
            run.return_value = SimpleNamespace(returncode=1, stdout="https://example.invalid/")
            updates.configure(None)
            self.assertFalse(config.exists())
            run.return_value = SimpleNamespace(returncode=0, stdout="http://example.invalid/")
            updates.configure(None)
            self.assertFalse(config.exists())
            run.return_value = SimpleNamespace(returncode=0, stdout="https://example.invalid/feed")
            updates.configure(None)
            self.assertEqual(config.read_text(), "https://example.invalid/feed/")
            run.return_value = SimpleNamespace(returncode=0, stdout="")
            updates.configure(None)
            self.assertEqual(config.read_text(), "")

    def test_no_traversal_or_directory_symlink(self):
        self.inbox.symlink_to(self.root / "kb")
        self.assertIn("5 from base", self.boot())
        with self.assertRaises(ValueError):
            updates.Source(self.root / "kb").get("../development", 10)
        with self.assertRaises(ValueError):
            updates.Source("https://example.invalid/feed")
        with self.assertRaises(ValueError):
            updates.endpoint("https://example.invalid/?token=one")

    def test_requires_an_embedded_processor_pair_for_the_same_model(self):
        blobs = self.root / "blobs"
        blobs.mkdir()
        index = self.state / "index"
        index.mkdir()
        items = []
        for name in ("model", "server"):
            raw = name.encode()
            sha = updates.digest(raw)
            (blobs / sha).write_bytes(raw)
            items.append({"pin": {"id": name, "bytes": len(raw), "sha256": sha}})
        (index / "artifacts.json").write_bytes(catalog.encode({"items": items}))
        cpu = {"backend": "cpu", "os": "linux", "arch": "x86_64", "artifact": "server"}
        live = {"brains": [{"model": "model"}], "variants": [cpu]}
        self.assertTrue(updates.offline_pair(self.root, self.state, live))
        cpu["models"] = ["other"]
        self.assertFalse(updates.offline_pair(self.root, self.state, live))
        cpu["models"] = ["model"]
        (blobs / sha).write_bytes(b"partial")
        self.assertFalse(updates.offline_pair(self.root, self.state, live))


class CreatorTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.key = self.root / "private"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", self.key], check=True)
        self.key.chmod(0o600)
        self.public = self.root / "trusted.hex"
        self.public.write_text(catalog.signing_key(self.key).hex())
        self.source = self.root / "release"
        self.source.mkdir()
        self.data = b"small fixture"
        self.sha = updates.digest(self.data)
        (self.source / self.sha).write_bytes(self.data)
        self.args = SimpleNamespace(cache=self.root / "cache", public_key=self.public,
                                    source=str(self.source), download=False, minimum=1,
                                    output_image=None, creator_bin="fire-usb")
        self.publish(5)

    def publish(self, sequence, expires="2099-01-01T00:00:00Z", version="a"):
        manifest = catalog.encode({"schema": "ever-fire/live@1", "version": version, "extras": [],
                                   "image": {"url": "https://example.invalid/image", "sha256": self.sha,
                                             "bytes": len(self.data)}})
        catalog.sign_document(self.source, "live.json", manifest, self.key)
        feed = {"schema": "ever-fire/live-update@1", "sequence": sequence,
                "created": "2020-01-01T00:00:00Z", "expires": expires,
                "manifest_sha256": updates.digest(manifest)}
        catalog.sign_document(self.source, "updates.json", catalog.encode(feed), self.key)

    def refresh(self):
        output = io.StringIO()
        with patch.object(catalog, "BASE_BYTES", len(self.data)), \
                patch.object(catalog, "check_image", side_effect=lambda f: updates.digest(f.read())), \
                redirect_stdout(output):
            updates.creator(self.args)
        return Path(output.getvalue().strip())

    def test_authenticated_reuse_rollback_equivocation_and_expiry(self):
        path = self.refresh()
        self.assertEqual(path.read_bytes(), (self.source / "live.json").read_bytes())
        self.assertEqual((path.parent / self.sha).read_bytes(), self.data)
        (self.source / self.sha).rename(self.source / "offline")
        self.assertEqual(path, self.refresh())
        for seq, version in ((4, "a"), (5, "b")):
            self.publish(seq, version=version)
            with self.assertRaisesRegex(ValueError, "rollback"):
                self.refresh()
        self.publish(6, expires="2020-01-02T00:00:00Z")
        with self.assertRaisesRegex(ValueError, "expired"):
            self.refresh()
        self.assertEqual(updates.cursor(self.args.cache / "accepted.json")[0], 5)

    def test_bad_feed_manifest_signature_or_image_is_never_published(self):
        for name in ("updates.json", "updates.json.sig", "live.json", "live.json.sig", self.sha):
            path = self.source / name
            original = path.read_bytes()
            path.write_bytes(b"x" + original[1:])
            with self.subTest(name=name), self.assertRaises(updates.ERRORS):
                self.refresh()
            self.assertFalse((self.args.cache / "accepted.json").exists())
            path.write_bytes(original)

    def test_refuses_untrusted_signer_before_fetching_image(self):
        other = self.root / "other.hex"
        other.write_text("00" * 32)
        shutil.copyfile(self.public, self.source / "public.hex")
        self.args.public_key = other
        with patch.object(catalog, "transfer") as transfer, self.assertRaises(subprocess.CalledProcessError):
            self.refresh()
        transfer.assert_not_called()

    def test_automatic_creator_path_can_only_make_a_new_offline_file(self):
        self.args.output_image = self.root / "replacement.img"
        real = subprocess.run
        with patch.object(updates.subprocess, "run") as run:
            # Only the creator process is replaced. Both signatures are verified by OpenSSL.
            def invoke(argv, **kwargs):
                if argv[0] == "fire-usb":
                    self.assertEqual(argv[1], "image")
                    self.assertIn("--offline", argv)
                    self.assertNotIn("write", argv)
                    self.args.output_image.touch()
                    return
                return real(argv, **kwargs)

            run.side_effect = invoke
            self.refresh()
            self.assertTrue(self.args.output_image.exists())
            with self.assertRaisesRegex(ValueError, "already exists"):
                self.refresh()


if __name__ == "__main__":
    unittest.main()
