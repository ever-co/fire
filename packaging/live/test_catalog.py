# SPDX-License-Identifier: Apache-2.0
"""Run with python3 -B -m unittest discover -s packaging/live -p test_catalog.py."""

import base64
import hashlib
import io
import json
from pathlib import Path
import struct
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import catalog


def pin(name, kind, fmt="tar.gz"):
    data = name.encode()
    return dict(id=name, bytes=len(data), kind=kind, format=fmt,
                sha256=hashlib.sha256(data).hexdigest(),
                urls=[f"https://example.invalid/{name}"], gated=False,
                requires_acceptance=False, restricted="none")


def selection():
    live = {"schema": "ever-fire/live-brain@1",
            "brains": [{"id": name, "model": name} for name in ("default", "smaller")],
            "variants": [{"backend": backend, "os": "linux", "arch": "x86_64", "artifact": backend}
                         for backend in ("vulkan", "cpu")]}
    pins = [pin("default", "model-file", "gguf"), pin("cpu", "runtime-archive"),
            pin("vulkan", "engine-archive"), pin("tiny", "model-file", "gguf"),
            pin("smaller", "model-file", "gguf"),
            pin("no", "model-file", "gguf") | {"gated": True},
            pin("ok", "engine-archive"), pin("other", "engine-archive"),
            pin("wrong", "engine-archive"), pin("cpu", "engine-archive") | {"id": "copy"}]
    models = {"models": [{"title": "Test", "artifacts": [
        {"artifact": name, "format": "gguf", "quant": "Q4"} for name in ("default", "tiny", "no")
    ]}]}
    variants = []
    for name, os_name, arch in [("ok", "linux", "x86_64"), ("copy", "linux", "x86_64"),
                                ("other", "windows", "x86_64"), ("wrong", "linux", "arm64")]:
        variants.append({"id": name, "when": {"all": [{"fact": "os.family", "eq": os_name},
                                                      {"fact": "os.arch", "eq": arch}]},
                         "steps": [{"kind": "fetch", "artifact": name}]})
    recipes = {"items": [{"recipe": {"subject": "engine.test", "verb": "install", "variants": variants}}]}
    articles = {"items": [{"type": "engine", "id": "engine.test", "meta": {"title": "Test"}}]}
    brains = {"items": [{"id": name, "kind": "local", "title": name, "artifacts": [name]}
                        for name in ("default", "smaller")]}
    return live, {"items": [{"pin": p} for p in pins]}, recipes, models, articles, brains


def header(size):
    sector = bytearray(512)
    sector[440:444] = b"demo"
    sector[510:] = b"\x55\xaa"
    struct.pack_into("<B3xB3xII", sector, 446, 128, 0xef, 2048, 256 * 2048)
    struct.pack_into("<B3xB3xII", sector, 462, 0, 0x83, 257 * 2048, size // 512 - 257 * 2048)
    return sector


class CatalogTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.cache = self.root / "cache"
        self.cache.mkdir()
        self.bundle = self.root / "source"
        self.bundle.mkdir()
        archive = "kb-1-edge-7.tar.zst"
        (self.bundle / "manifest.json").write_bytes(catalog.encode({
            "bundle": {"name": archive}, "expires": "2099-01-01T00:00:00Z"}))
        (self.bundle / "manifest.json.minisig").write_bytes(b"fixture")
        (self.bundle / archive).write_bytes(b"fixture")
        (self.bundle / "dev-other.key").write_bytes(b"ignore")
        key = base64.b64encode(b"Ed" + bytes(40))
        (self.bundle / "dev-example.pub").write_bytes(b"untrusted comment: private note\n" + key + b"\n")
        self.opts = SimpleNamespace(action=catalog.prepare, fire="fire", kb=self.bundle, keys=self.bundle,
                                    cache=self.cache, output=self.root / "prepared", download=False, production=False)
        self.required, self.extras = catalog.select(*selection())
        for data in (b"default", b"vulkan", b"cpu"):
            (self.cache / hashlib.sha256(data).hexdigest()).write_bytes(data)

    def test_selects_public_models_and_matching_linux_archives_once(self):
        self.assertEqual(len(self.required), 3)
        self.assertEqual([p["id"] for p in self.extras], ["ok", "tiny", "smaller"])
        live, *other = selection()
        live["variants"].pop()
        with self.assertRaises(ValueError):
            catalog.select(live, *other)

    def test_prefers_first_eligible_server_for_the_embedded_model(self):
        live, *other = selection()
        alternate = dict(live["variants"][0], models=["smaller"], artifact="other")
        live["variants"].insert(0, alternate)
        self.assertEqual(catalog.select(live, *other)[0], self.required)
        alternate["models"] = ["default"]
        self.assertNotEqual(catalog.select(live, *other)[0], self.required)

    def test_rejects_traversal_and_non_https_downloads(self):
        for url in ("file:///tmp/x", "http://host/x", "https://user@host/x", "https://host/x#frag"):
            with self.subTest(url=url), self.assertRaises(ValueError):
                catalog.https(url)
        (self.bundle / "manifest.json").write_bytes(catalog.encode({"bundle": {"name": "../x"}}))
        with self.assertRaisesRegex(ValueError, "bundle name"):
            catalog.build(self.opts)
        self.assertFalse(self.opts.output.exists())

    def test_never_reads_an_unverified_release(self):
        with patch.object(catalog.subprocess, "run") as run, patch.object(catalog, "read") as read:
            run.side_effect = [SimpleNamespace(stdout="{}"), SimpleNamespace(stdout='{"synced":false}')]
            with self.assertRaisesRegex(ValueError, "fresh development"):
                catalog.verified("fire", self.root)
            read.assert_not_called()
            self.assertEqual(run.call_args_list[0].args[0][3:5], ["state", "init"])
            self.assertIn("--kb-keys", run.call_args.args[0])
            self.assertIn("--kb-source", run.call_args.args[0])

    def test_size_checks_bound_the_stream(self):
        for data in (b"ab", b"abcd"):
            with self.subTest(data=data), self.assertRaises(ValueError):
                catalog.transfer(io.BytesIO(data), 3)

    def test_production_rejects_dev_inputs_and_never_uses_override_keys(self):
        self.opts.production = True
        with self.assertRaisesRegex(ValueError, "only for development"):
            catalog.build(self.opts)
        self.opts.keys = None
        with self.assertRaisesRegex(ValueError, "channel"):
            catalog.build(self.opts)
        with patch.object(catalog.subprocess, "run") as run:
            run.side_effect = [SimpleNamespace(stdout="{}"), SimpleNamespace(stdout=json.dumps({
                "synced": True, "channel": "stable", "major": 1, "trust": "development",
                "posture": "fresh", "roles": ["dev"], "release": 1,
            }))]
            with self.assertRaisesRegex(ValueError, "built-in trust"):
                catalog.verified("fire", self.root, production=True)
            self.assertIn("stable", run.call_args.args[0])
            self.assertNotIn("--kb-keys", run.call_args.args[0])

    def test_prepare_copies_only_public_material_and_checked_bytes(self):
        with patch.object(catalog, "verified", return_value=(self.required, self.extras)):
            catalog.build(self.opts)
            with self.assertRaisesRegex(ValueError, "already exists"):
                catalog.build(self.opts)
        output = self.opts.output
        self.assertEqual(len(list((output / "kb").iterdir())), 3)
        self.assertEqual(len(list((output / "blobs").iterdir())), 3)
        self.assertEqual(len(list((output / "kb-keys").iterdir())), 1)
        self.assertNotIn(b"private note", (output / "kb-keys/dev-example.pub").read_bytes())
        self.assertEqual(catalog.read(output / "extras.json"), self.extras)
        cached = self.cache / self.required[0]["sha256"]
        cached.write_bytes(b"changed")
        self.assertEqual((output / "blobs" / cached.name).read_bytes(), b"default")

    def test_no_network_by_default_or_after_cache_corruption(self):
        with patch.object(catalog, "verified", return_value=(self.required, self.extras)), \
                patch.object(catalog, "build_opener") as network:
            path = self.cache / self.required[0]["sha256"]
            path.rename(self.cache / "saved")
            with self.assertRaisesRegex(ValueError, "cache miss"):
                catalog.build(self.opts)
            self.opts.download = True
            path.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "corrupt asset"):
                catalog.build(self.opts)
            network.assert_not_called()
            self.assertFalse(self.opts.output.exists())

    def test_explicit_download_is_checked_too(self):
        with patch.object(catalog, "verified", return_value=(self.required, self.extras)), \
                patch.object(catalog, "build_opener") as network:
            path = self.cache / self.required[0]["sha256"]
            path.rename(self.cache / "saved")
            self.opts.download = True
            network.return_value.open.side_effect = [io.BytesIO(b"changed"), io.BytesIO(b"default")]
            with self.assertRaisesRegex(ValueError, "corrupt asset"):
                catalog.build(self.opts)
            catalog.build(self.opts)
            self.assertEqual((self.opts.output / "blobs" / path.name).read_bytes(), b"default")

    def test_refuses_a_personalized_base(self):
        sector = header(catalog.BASE_BYTES)
        sector[478] = 1
        with self.assertRaisesRegex(ValueError, "unmodified"):
            catalog.check_image(io.BytesIO(sector))

    def test_real_ed25519_signature_covers_exact_catalogue_and_detects_tampering(self):
        key = self.root / "dev.pem"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", key], check=True)
        key.chmod(0o644)
        with self.assertRaisesRegex(ValueError, "0600"):
            catalog.signing_key(key)
        key.chmod(0o600)
        image = self.root / "base.img"
        # Preserve the physical layout with a smaller, sparse system partition for this test.
        size = 258 * 2**20
        with image.open("wb") as stream:
            stream.write(header(size))
            stream.truncate(size)
        args = SimpleNamespace(action=catalog.sign, prepared=self.opts.output, fire="fire", image=image, sequence=3, production=False,
                               url="https://example.invalid/base", key=key, version="dev", output=self.root / "catalog")
        with patch.object(catalog, "verified", return_value=(self.required, self.extras)), \
                patch.object(catalog, "BASE_BYTES", size):
            catalog.build(self.opts)
            catalog.build(args)
            dest = args.output
            args.output = self.root / "retry"
            (args.prepared / "extras.json").write_bytes(b"[]")
            with self.assertRaisesRegex(ValueError, "extras differ"):
                catalog.build(args)
            (args.prepared / "extras.json").write_bytes(catalog.encode(self.extras))
            (args.prepared / "blobs" / self.required[0]["sha256"]).write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "blob changed"):
                catalog.build(args)
        raw = dest / "live.json"
        info = json.loads(raw.read_bytes())
        feed = catalog.read(dest / "updates.json")
        self.assertEqual(feed["sequence"], 3)
        self.assertEqual(feed["manifest_sha256"], hashlib.sha256(raw.read_bytes()).hexdigest())
        self.assertEqual(info["schema"], "ever-fire/live@1")
        self.assertEqual((dest / info["image"]["sha256"]).resolve(strict=True), image)
        self.assertEqual(bytes.fromhex((dest / "public.hex").read_text()), catalog.signing_key(key))
        signature = self.root / "signature.bin"
        signature.write_bytes(bytes.fromhex((dest / "live.json.sig").read_text()))
        check = ["openssl", "pkeyutl", "-verify", "-rawin", "-inkey", key,
                 "-in", raw, "-sigfile", signature]
        subprocess.run(check, check=True, capture_output=True)
        raw.write_bytes(raw.read_bytes() + b"\n")
        self.assertNotEqual(subprocess.run(check, capture_output=True).returncode, 0)


if __name__ == "__main__":
    unittest.main()
