#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Prepare standalone Cargo fixtures and check their locks against the aviary workspace."""
import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib
import traceback

HERE = Path(__file__).resolve().parent
WORKSPACE_LOCK = HERE.parents[3] / "aviary/Cargo.lock"
MEMORY = "memory-negative-control"
SHUTDOWN = "shutdown-fixture"
REMEDY = (
    "From the repository root, run:\n"
    "python3 Component/brrdfeeder/install/tests/cargo-fixtures/fixture_lockfiles.py --refresh\n"
    "Commit the refreshed lockfiles with the change that moved the dependency."
)


def packages(lock):
    with lock.open("rb") as stream:
        return tomllib.load(stream)["package"]


def write_manifest(target, name):
    manifest = f'[package]\nname="{name}"\nversion="0.0.0"\nedition="2021"\n'
    if name == MEMORY:
        versions = {p["name"]: p["version"] for p in packages(WORKSPACE_LOCK)}
        manifest += ('[lib]\npath="lib.rs"\n[dependencies]\n'
                     f'serde = {{ version = "={versions["serde"]}", features = ["derive"] }}\n'
                     f'serde_json = "={versions["serde_json"]}"\n'
                     f'libc = "={versions["libc"]}"\n')
    elif name == SHUTDOWN:
        manifest += '[dependencies]\ntokio={version="1",features=["full"]}\n'
    else:
        raise ValueError(f"unknown fixture {name}")
    (target / "Cargo.toml").write_text(manifest)


def prepare_fixture(target, name):
    write_manifest(target, name)
    shutil.copyfile(HERE / name / "Cargo.lock", target / "Cargo.lock")


def identity(package):
    return tuple(package.get(key) for key in ("name", "version", "source", "checksum"))


def check_locks(refresh):
    workspace = {identity(p) for p in packages(WORKSPACE_LOCK)}
    updated = {}
    for name, source in [(MEMORY, "lib.rs"), (SHUTDOWN, "src/main.rs")]:
        with tempfile.TemporaryDirectory(prefix="fixture-lock-") as folder:
            target = Path(folder)
            lock = target / "Cargo.lock"
            (target / source).parent.mkdir(exist_ok=True)
            (target / source).touch()
            if refresh:
                write_manifest(target, name)
                # Preserve workspace selections, including yanked versions, while
                # Cargo prunes packages and features unused by this fixture.
                shutil.copyfile(WORKSPACE_LOCK, lock)
            else:
                prepare_fixture(target, name)
            command = ["cargo", "metadata", "--offline", "--format-version=1",
                       "--manifest-path", str(target / "Cargo.toml")]
            if not refresh:
                command.append("--locked")
            subprocess.run(command, check=True, stdout=subprocess.DEVNULL)
            for p in packages(lock):
                if p["name"] == name and "source" not in p:
                    continue
                if identity(p) not in workspace:
                    raise SystemExit(f"{name}: {p['name']} {p['version']} does not match {WORKSPACE_LOCK}")
            if refresh:
                updated[HERE / name / "Cargo.lock"] = lock.read_bytes()
    for path, data in updated.items():
        path.write_bytes(data)


def check():
    try:
        expected = {HERE / name / "Cargo.lock" for name in (MEMORY, SHUTDOWN)}
        for path in sorted(HERE.rglob("Cargo.lock")):
            if path not in expected:
                return (f"unexpected fixture lockfile: {path}\n"
                        "Only registered fixtures may have a Cargo.lock here. "
                        "Remove the stray lockfile, or register the new fixture in this script "
                        "and then run --refresh.")
        check_locks(False)
    except SystemExit as error:
        print(error, file=sys.stderr)
    except Exception:
        traceback.print_exc()
    else:
        return None
    return REMEDY


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--refresh", action="store_true", help="derive fixture locks from the workspace lock")
    if parser.parse_args().refresh:
        check_locks(True)
    else:
        raise SystemExit(check())
