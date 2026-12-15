#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Exercise real dpkg in an isolated disposable OS. Never install on the builder."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
image = os.environ["TEST_OS_IMAGE"]
if not image or image.startswith("-"):
    raise SystemExit("supply the local contract OS image")
with tempfile.TemporaryDirectory() as tmp:
    worker = Path(tmp) / "worker"
    overlay = Path(tmp) / "overlay.json"
    overlay.write_text(json.dumps({"Replace": {
        str(root / "package_disposable_test.go"): str(root / "tests/package-inert.go.in")
    }}))
    subprocess.run(["go", "test", "-c", "-overlay", overlay, "-o", worker, "."],
                   cwd=root, check=True, timeout=180)
    result = subprocess.run(["podman", "run", "--rm", "--pull=never", "--network=none",
                             "-v", str(worker) + ":/test:ro", "-e", "INERT_OS=1",
                             "--entrypoint", "/test", image, "-test.run",
                             "^TestHostPackageDisposableOS$", "-test.v"],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            text=True, timeout=300)
    print(result.stdout)
    if result.returncode or "--- PASS: TestHostPackageDisposableOS (" not in result.stdout:
        raise SystemExit("inert install and purge unproven")
