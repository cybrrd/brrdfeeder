#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Check a signed release directory with the installer's own code. Prints its version."""
import argparse
import base64
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import types

INSTALLER = Path(__file__).resolve().parents[1] / "install/brrdfeeder-install.sh"


def check(key, release):
    der = subprocess.check_output(["openssl", "pkey", "-pubin", "-in", key, "-outform", "DER"])
    app = types.ModuleType("installer")
    exec(INSTALLER.read_text().split("<<'PYTHON'\n")[1].rsplit("\nPYTHON", 1)[0], vars(app))
    app.PUBLIC_KEY = base64.b64encode(der).decode()
    with tempfile.TemporaryDirectory() as tmp:
        version, files = app.manifest(release, Path(tmp))
        app.fetch(release, files, Path(tmp))
    extra = {path.name for path in release.iterdir()} - {*files, "manifest.json", "manifest.sig"}
    if extra:
        raise ValueError("files outside the signed manifest: " + ", ".join(sorted(extra)))
    # Another key or version here would leave units unable to verify the next update.
    script = (release / app.INSTALLER).read_text()
    for name, value in (("PUBLIC_KEY", app.PUBLIC_KEY), ("VERSION", version)):
        if script.count(f"\n{name} = {json.dumps(value)}\n") != 1:
            raise ValueError("installer has another " + name)
    return version


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("public_key", type=Path)
    parser.add_argument("release", type=Path)
    args = parser.parse_args()
    try:
        print(check(args.public_key, args.release))
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError, TypeError) as exc:
        sys.exit("release refused: " + str(exc))
