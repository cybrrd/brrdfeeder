#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Exercise the fixture checker's command-line diagnostics on disposable copies."""
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[4]
CHECKER = HERE.relative_to(ROOT) / "fixture_lockfiles.py"
REFRESH_COMMAND = f"python3 {CHECKER.as_posix()} --refresh"


class LockfileDiagnostics(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="fixture-diagnostics-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.fixtures = self.root / CHECKER.parent
        shutil.copytree(HERE, self.fixtures)
        workspace_lock = Path("Component/aviary/Cargo.lock")
        self.workspace_lock = self.root / workspace_lock
        self.workspace_lock.parent.mkdir(parents=True)
        shutil.copyfile(ROOT / workspace_lock, self.workspace_lock)
        shutil.copyfile(ROOT / "rust-toolchain.toml", self.root / "rust-toolchain.toml")
        self.lock = self.fixtures / "shutdown-fixture/Cargo.lock"

    def check(self):
        return subprocess.run([sys.executable, CHECKER], cwd=self.root, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

    def assert_refresh_hint(self):
        result = self.check()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn(REFRESH_COMMAND, result.stdout.splitlines())
        return result.stdout

    def test_clean_copy_is_silent(self):
        result = self.check()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(result.stdout, "")

    def test_version_mismatch(self):
        # Move the workspace selection only. The real fixture still resolves
        # against CI's provisioned cache, regardless of the current Tokio version.
        changed, count = re.subn(r'(name = "tokio"\nversion = ")[^"]+', r'\g<1>0.0.0-test',
                                 self.workspace_lock.read_text())
        self.assertGreater(count, 0)
        self.workspace_lock.write_text(changed)
        output = self.assert_refresh_hint()
        self.assertRegex(output, r"shutdown-fixture: tokio \S+ does not match ")

    def test_deleted_lock(self):
        self.lock.unlink()
        self.assert_refresh_hint()

    def test_empty_lock(self):
        self.lock.write_bytes(b"")
        self.assert_refresh_hint()

    def test_unexpected_lock(self):
        stray = self.fixtures / "unregistered/Cargo.lock"
        stray.parent.mkdir()
        shutil.copyfile(self.lock, stray)
        result = self.check()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn(str(stray), result.stdout)
        self.assertIn("Only registered fixtures", result.stdout)
        self.assertIn("Remove the stray lockfile", result.stdout)
        self.assertIn("register the new fixture in this script and then run --refresh", result.stdout)
        self.assertNotIn(REFRESH_COMMAND, result.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
