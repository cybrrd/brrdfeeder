# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Rebuild the same revision in independent checkouts and compare package bytes."""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

here = Path(__file__).resolve().parent
root = Path(subprocess.check_output(["git", "-C", here, "rev-parse", "--show-toplevel"], text=True).strip())
parser = argparse.ArgumentParser()
parser.add_argument("architectures", nargs="*", default=[subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()])
parser.add_argument("--output", type=Path)
args = parser.parse_args()
work = Path(tempfile.mkdtemp(prefix="hostutils-reproduce-", dir=args.output or "/var/tmp"))
print(work, flush=True)
commit = subprocess.check_output(["git", "-C", root, "rev-parse", "HEAD"], text=True).strip()
previous = {}
for attempt in ("first", "second"):
    folder = work / attempt
    subprocess.run(["git", "clone", "-q", "--local", "--no-checkout", str(root), folder], check=True)
    subprocess.run(["git", "-C", folder, "checkout", "-q", "--detach", commit], check=True)
    packaging = folder / here.relative_to(root)
    for arch in args.architectures:
        out = work / f"{attempt}-{arch}"
        subprocess.run(["bash", packaging / "build.sh", arch, out], check=True)
        package, = out.glob("*.deb")
        subprocess.run(["python3", packaging / "inspect-package.py", package], check=True)
        digest = hashlib.sha256(package.read_bytes()).hexdigest()
        print(digest, package, flush=True)
        if previous.setdefault(arch, digest) != digest:
            raise SystemExit(f"{arch}: independent builds differ")
