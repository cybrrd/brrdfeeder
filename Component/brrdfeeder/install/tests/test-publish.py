#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Real signatures and the shipped publish script; only the gh command is replaced."""
import base64
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import yaml
from runtime_fixture import assemble

ROOT = Path(__file__).resolve().parents[4]
SCRIPT = ".github/scripts/publish-release.sh"
TAG = "v" + assemble.VERSION
COMMIT = "c" * 40
BUILD = [".github/workflows/release.yml", "workflow_dispatch", "main", "success", COMMIT]

# Keeps releases as folders. A folder named *.draft is not public.
GH = r'''#!@PYTHON@
import json, os, pathlib, shutil, sys
hub = pathlib.Path(os.environ["HUB"])
a = sys.argv[1:]
def opt(name): return a[a.index(name) + 1]
def fields(): return dict(x.split("=", 1) for f, x in zip(a, a[1:]) if f == "-f")
def files(): return [pathlib.Path(x) for x in a[3:] if x.startswith("/") and pathlib.Path(x).is_file()]
def find(tag):
    for path in (hub / tag, hub / (tag + ".draft")):
        if path.is_dir(): return path
    sys.exit("release not found")
def note(): (hub / "changes").open("a").write(" ".join(a[:3]) + "\n")
if a[0] == "api":
    path = next(x for x in a[1:] if x.startswith("repos/")).removeprefix("repos/cybrrd/brrdfeeder/")
    if path.startswith("actions/runs/"): print((hub / "run").read_text())
    elif path.startswith("git/matching-refs/tags/"):
        want = path.removeprefix("git/matching-refs/tags/")
        print("\n".join("refs/tags/" + t for t in (hub / "tags").read_text().split() if t.startswith(want)))
    elif path == "git/tags": note(); assert fields()["object"] == "c" * 40; print("d" * 40)
    elif path == "git/refs": note(); (hub / "tags").open("a").write(fields()["ref"].removeprefix("refs/tags/") + "\n")
    elif path == "releases": print("\n".join(p.name.removesuffix(".draft") for p in hub.iterdir() if p.is_dir() and p.name != "build"))
    elif path.startswith("commits/"): print("c" * 40)
    else: sys.exit("unexpected api " + path)
elif a[:2] == ["run", "download"]: shutil.copytree(hub / "build", opt("--dir"))
elif a[:2] == ["release", "create"]:
    note(); assert opt("--target") == "c" * 40
    path = hub / (a[2] + (".draft" if "--draft" in a else "")); path.mkdir()
    for f in files(): shutil.copy(f, path)
    if "--prerelease" in a: (hub / "prerelease").write_text(a[2])
    if os.environ.get("CORRUPT"): (path / "runtime.tar").write_bytes(b"corrupt")
elif a[:2] == ["release", "upload"]:
    note(); assert "--clobber" in a
    for f in files(): shutil.copy(f, find(a[2]))
elif a[:2] == ["release", "download"]: shutil.copytree(find(a[2]), opt("--dir"))
elif a[:2] == ["release", "view"]: print(str(find(a[2]).name.endswith(".draft")).lower())
elif a[:2] == ["release", "edit"]:
    note(); assert a[3:] == ["--draft=false", "--latest"]
    assert a[2] in (hub / "tags").read_text().split(); (hub / (a[2] + ".draft")).rename(hub / a[2])
else: sys.exit("unexpected gh " + " ".join(a))
'''


class Publish(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.root = Path(tmp.name)
        for name in ("key", "other"):
            subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", cls.root / name], check=True)
            subprocess.run(["openssl", "pkey", "-in", cls.root / name, "-pubout",
                            "-out", cls.root / (name + ".pem")], check=True)
        inputs = cls.root / "inputs"
        inputs.mkdir()
        for name in ("brrdfeeder-engine.oci.tar", "brrdhouse.oci.tar", assemble.PACKAGE):
            (inputs / name).write_bytes(name.encode())
        assemble.assemble(cls.root / "key.pem", inputs, cls.root / "build")
        assemble.assemble(cls.root / "other.pem", inputs, cls.root / "other-build")
        (cls.root / "bin").mkdir()
        gh = cls.root / "bin/gh"
        gh.write_text(GH.replace("@PYTHON@", sys.executable))
        gh.chmod(0o755)

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.hub = Path(tmp.name)
        shutil.copytree(self.root / "build", self.hub / "build")
        (self.hub / "tags").write_text("v0.9.2\n" + TAG + "1\n")
        self.run_is(BUILD)

    def run_is(self, values):
        (self.hub / "run").write_text(" ".join(values))

    def sign(self, key="key"):
        raw = subprocess.check_output(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", self.root / key,
                                       "-in", self.hub / "build/manifest.json"])
        return base64.b64encode(raw).decode()

    def go(self, mode="publish", **values):
        env = dict(os.environ, PATH=f"{self.root}/bin:{os.environ['PATH']}", HUB=str(self.hub),
                   GH_REPO="cybrrd/brrdfeeder", RELEASE_PUBLIC_KEY=(self.root / "key.pem").read_text().strip(),
                   RUN_ID="7", VERSION=assemble.VERSION)
        env.update(values)
        if mode == "publish":
            env.setdefault("SIGNATURE", self.sign())
        return subprocess.run(["bash", SCRIPT, mode], cwd=ROOT, env=env, capture_output=True, text=True, timeout=60)

    def refused(self, reason, mode="publish", **values):
        before = (self.hub / "changes").read_text() if (self.hub / "changes").exists() else ""
        result = self.go(mode, **values)
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertIn(reason, result.stderr)
        after = (self.hub / "changes").read_text() if (self.hub / "changes").exists() else ""
        self.assertEqual(after, before, "a refused release changed GitHub")

    def published(self):
        result = self.go()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_publishes_exactly_the_signed_files(self):
        self.published()
        public = self.hub / TAG
        self.assertEqual({p.name for p in public.iterdir()},
                         {p.name for p in (self.root / "build").iterdir()} | {"manifest.sig"})
        for path in (self.root / "build").iterdir():
            self.assertEqual((public / path.name).read_bytes(), path.read_bytes())
        self.assertIn(TAG, (self.hub / "tags").read_text().split())

    def test_bad_signatures(self):
        good = self.sign()
        self.refused("bad release signature", SIGNATURE=self.sign("other"))
        self.refused("bad release signature", SIGNATURE="")
        self.refused("not base64", SIGNATURE="***")
        manifest = self.hub / "build/manifest.json"
        manifest.write_bytes(manifest.read_bytes() + b"\n")
        self.refused("bad release signature", SIGNATURE=good)

    def test_each_altered_file(self):
        for name in json.loads((self.hub / "build/manifest.json").read_bytes())["sha256"]:
            with self.subTest(name=name):
                path = self.hub / "build" / name
                raw = path.read_bytes()
                path.write_bytes(raw + b"x")
                self.refused("wrong SHA-256 for " + name)
                path.write_bytes(raw)

    def test_unsigned_extra_file(self):
        (self.hub / "build/extra").write_text("x")
        self.refused("files outside the signed manifest: extra")

    def test_installer_with_another_key(self):
        shutil.rmtree(self.hub / "build")
        shutil.copytree(self.root / "other-build", self.hub / "build")
        self.refused("installer has another PUBLIC_KEY")

    def test_only_a_successful_release_build_of_main(self):
        for index, value in enumerate((".github/workflows/test.yml", "pull_request", "feature", "failure")):
            with self.subTest(value=value):
                self.run_is([*BUILD[:index], value, *BUILD[index + 1:]])
                self.refused("not a successful release build of main")
        self.refused("is a number", RUN_ID="7/../8")

    def test_existing_tag(self):
        (self.hub / "tags").write_text(TAG + "\n")
        self.refused(TAG + " exists already")

    def test_damaged_upload_stays_a_draft_without_a_tag(self):
        result = self.go(CORRUPT="1")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("uploaded files differ", result.stderr)
        self.assertTrue((self.hub / (TAG + ".draft")).is_dir())
        self.assertNotIn(TAG, (self.hub / "tags").read_text().split())

    def test_promote_first_and_again(self):
        self.published()
        for _ in range(2):
            result = self.go("promote")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual({p.name for p in (self.hub / "stable").iterdir()}, {"manifest.json", "manifest.sig"})
            for name in ("manifest.json", "manifest.sig"):
                self.assertEqual((self.hub / "stable" / name).read_bytes(), (self.hub / TAG / name).read_bytes())
            (self.hub / "stable/manifest.sig").write_bytes(b"older")
        self.assertEqual((self.hub / "prerelease").read_text(), "stable")
        self.assertIn("release upload stable", (self.hub / "changes").read_text())

    def test_promote_refuses(self):
        self.refused("release not found", "promote")
        self.refused("give a version", "promote", VERSION="latest")
        self.published()
        (self.hub / "v9.9.9").mkdir()
        shutil.copytree(self.hub / TAG, self.hub / "v9.9.9", dirs_exist_ok=True)
        self.refused("another version", "promote", VERSION="9.9.9")
        (self.hub / TAG / "runtime.tar").write_bytes(b"x")
        self.refused("wrong SHA-256 for runtime.tar", "promote")
        (self.hub / TAG).rename(self.hub / (TAG + ".draft"))
        self.refused("is not published", "promote")

    def test_workflows_run_only_by_hand_with_pinned_steps(self):
        for name, mode in (("publish", "publish"), ("promote", "promote")):
            with self.subTest(name=name):
                doc = yaml.safe_load((ROOT / f".github/workflows/{name}.yml").read_text())
                self.assertEqual(list(doc[True]), ["workflow_dispatch"])
                self.assertEqual(doc["permissions"], {})
                (job,) = doc["jobs"].values()
                self.assertEqual(job["if"], "github.repository == 'cybrrd/brrdfeeder' && github.ref == 'refs/heads/main'")
                checkout, step = job["steps"]
                self.assertRegex(checkout["uses"], r"^actions/checkout@[0-9a-f]{40}$")
                # Typed values reach the shell only as variables.
                self.assertEqual(step["run"], f"bash {SCRIPT} {mode}")


if __name__ == "__main__":
    unittest.main(verbosity=2)
