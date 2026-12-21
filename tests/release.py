#!/usr/bin/env python3
"""Offline release manifest controls. Real binaries run in the native workflow."""

import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging"))
import release  # noqa: E402


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        env = patch.dict(os.environ, {
            "GITHUB_EVENT_NAME": "workflow_dispatch",
            "GITHUB_SHA": "1" * 40,
            "EXPECTED_SHA": "1" * 40,
            "GITHUB_REF": "refs/heads/main",
            "GITHUB_RUN_ID": "122",
            "GITHUB_RUN_ATTEMPT": "2",
        })
        env.start()
        self.addCleanup(env.stop)
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.matrix = Path(root.name) / "matrix"
        self.output = Path(root.name) / "output"
        for target in release.TARGETS:
            folder = self.matrix / f"agent-computer-2-{target}"
            folder.mkdir(parents=True)
            for name in release.names(target):
                (folder / name).write_bytes(name.encode())
            release.record(folder, target)
        self.first = next(self.matrix.iterdir())

    def refuse(self):
        with self.assertRaises(ValueError):
            release.collect(self.matrix, self.output)
        self.assertFalse(self.output.exists())

    def test_collect_exactly_once(self):
        release.collect(self.matrix, self.output)
        self.assertEqual(len(list(self.output.iterdir())), 8)
        self.assertEqual(len((self.output / "SHA256SUMS").read_text().splitlines()), 7)
        manifest = json.loads((self.output / "provenance.json").read_bytes())
        self.assertEqual(set(manifest["platforms"]), set(release.TARGETS))
        with self.assertRaises(FileExistsError):
            release.collect(self.matrix, self.output)

    def test_digest_mismatch(self):
        next(self.first.glob("*.tar.gz")).write_bytes(b"modified")
        self.refuse()

    def test_symlink(self):
        archive = next(self.first.glob("*.tar.gz"))
        dest = archive.rename(self.matrix.parent / "original")
        archive.symlink_to(dest)
        self.refuse()

    def test_native_attempt(self):
        for key, value in (("GITHUB_RUN_ATTEMPT", "3"), ("GITHUB_RUN_ID", "8"),
                           ("GITHUB_REF", "refs/heads/other"), ("EXPECTED_SHA", "2" * 40)):
            with self.subTest(key=key), patch.dict(os.environ, {key: value}):
                self.refuse()

    def test_wrong_target(self):
        receipt = self.first / "provenance.json"
        original = json.loads(receipt.read_bytes())
        receipt.write_text(json.dumps({**original, "target": "unverified"}))
        self.refuse()

    def test_incomplete_or_extra(self):
        (self.first / "extra").touch()
        self.refuse()
        (self.first / "extra").unlink()
        next(self.first.glob("*.tar.gz")).unlink()
        self.refuse()


if __name__ == "__main__":
    unittest.main()
