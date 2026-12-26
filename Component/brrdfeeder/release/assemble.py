#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Assemble the complete unsigned GitHub Release. Only the public key is needed."""
import argparse
import base64
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
import tomllib

COMPONENT = Path(__file__).resolve().parents[2]
AVIARY = COMPONENT / "aviary"
INSTALL = COMPONENT / "brrdfeeder/install"
VERSION = tomllib.loads((AVIARY / "engine/Cargo.toml").read_text())["package"]["version"]
INSTALLER = "brrdfeeder-install.sh"
PACKAGE = f"brrdhostutils_{VERSION}_arm64.deb"


def runtime_files():
    deploy = AVIARY / "deploy"
    return [AVIARY / "config.yaml", COMPONENT / "brrdhouse/deploy/brrdhouse.container",
             deploy / "udev/99-cybrrd-brrdfeeder.rules",
             deploy / "bootstrap/brrdfeeder-image-identity.sh",
             deploy / "memory/host-memory.py", deploy / "memory/memory-controller.py",
             *sorted((deploy / "memory").glob("brrdfeeder-memory.*")),
             *sorted((deploy / "quadlet").glob("brrdfeeder-*")),
             *(INSTALL / name for name in ("provision.sh", "activate.sh", "gps-runtime.py",
                                            "bluetooth-state.py", "brrdfeeder-update.service",
                                            "brrdfeeder-update.timer"))]


def runtime(target):
    with tarfile.open(target, "w") as archive:
        for path in runtime_files():
            item = archive.gettarinfo(str(path), path.name)
            item.uid = item.gid = item.mtime = 0
            item.uname = item.gname = "root"
            item.mode = 0o644
            with path.open("rb") as stream:
                archive.addfile(item, stream)


def assemble(key, inputs, output):
    der = subprocess.check_output(["openssl", "pkey", "-pubin", "-in", key, "-outform", "DER"])
    if len(der) != 44 or not der.startswith(bytes.fromhex("302a300506032b6570032100")):
        raise ValueError("expected Ed25519 public key")
    output.mkdir()
    script = (INSTALL / INSTALLER).read_text()
    if f'VERSION = "{VERSION}"' not in script:
        raise ValueError("installer version differs from engine")
    (output / INSTALLER).write_text(script.replace("@RELEASE_PUBLIC_KEY@", base64.b64encode(der).decode()))
    (output / INSTALLER).chmod(0o755)
    runtime(output / "runtime.tar")
    for name in ("brrdfeeder-engine.oci.tar", "brrdhouse.oci.tar", PACKAGE):
        shutil.copyfile(inputs / name, output / name)
    hashes = {}
    for path in sorted(output.iterdir()):
        with path.open("rb") as stream:
            hashes[path.name] = hashlib.file_digest(stream, "sha256").hexdigest()
    doc = dict(product="brrdfeeder", version=VERSION, arch="arm64", sha256=hashes)
    (output / "manifest.json").write_text(json.dumps(doc, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("public_key", "inputs", "output"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    assemble(args.public_key, args.inputs, args.output)
