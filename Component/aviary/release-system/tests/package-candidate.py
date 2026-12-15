#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Exercise the exact package in a simulated Debian transaction."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import tempfile

root = Path(__file__).resolve().parents[1]
candidate = Path(sys.argv[1]).resolve()
if hashlib.sha256(candidate.read_bytes()).hexdigest() != "6133aef934c97592a0621811c0fd3f8819082a8f7289ac033625fc253f8a2982":
    sys.exit("unexpected Debian digest")
source = (root / "host_package_system.go").read_text()
for flag, group, count in [("--ctrl-tarfile", "reviewedScripts", 4), ("--fsys-tarfile", "reviewedFiles", 12)]:
    raw = subprocess.check_output(["dpkg-deb", flag, candidate], timeout=30)
    with tarfile.open(fileobj=io.BytesIO(raw)) as archive:
        files = {m.name.removeprefix("./"): hashlib.sha256(archive.extractfile(m).read()).hexdigest()
                 for m in archive if m.isfile() and m.name != "./control"}
    block = source.split("var " + group + " =", 1)[1].split("\n}", 1)[0]
    pins = {name.lstrip("/"): value for name, value in re.findall(r'"([^"]+)":\s*"([a-f0-9]{64})"', block)}
    if len(files) != count or pins != files:
        sys.exit("pin mismatch for " + group)
    print(group, count, flush=True)
with tempfile.TemporaryDirectory() as tmp:
    overlay = Path(tmp) / "overlay.json"
    overlay.write_text(json.dumps({"Replace": {str(root / "package_candidate_test.go"):
                                             str(root / "tests/package-candidate.go.in")}}))
    run = subprocess.run(["go", "test", "-overlay", overlay, "-race", "-count=1", "-v",
                          "-run", "^TestHostPackageFrozenCandidate$", "."], cwd=root,
                         env=dict(os.environ, PACKAGE_CANDIDATE=str(candidate)), timeout=150,
                         stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    print(run.stdout)
    if run.returncode or run.stdout.count("--- PASS: TestHostPackageFrozenCandidate/") != 4 or "SKIP:" in run.stdout:
        sys.exit("candidate proof incomplete")
