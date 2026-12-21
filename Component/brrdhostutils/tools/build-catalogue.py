#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Build the catalogue index for inclusion in a signed release."""
import argparse
from contextlib import ExitStack
import hashlib
import json
import re
import tempfile
from pathlib import Path


def build(source, output):
    if output.exists() or output.is_symlink():
        raise ValueError("output already exists")
    sources = sorted(source.iterdir())
    if not sources:
        raise ValueError("no model sources")
    with ExitStack() as cleanup:
        stage = Path(tempfile.mkdtemp(dir=output.parent))
        cleanup.callback(stage.rmdir)
        members = []
        for path in sources:
            if not re.fullmatch(r"RBM-[0-9A-F]{4}\.json", path.name) or path.is_symlink() or not path.is_file():
                raise ValueError("unexpected model source")
            raw = path.read_bytes()
            dest = stage / path.name
            cleanup.callback(dest.unlink, missing_ok=True)
            dest.write_bytes(raw)
            members.append({"key": path.stem, "sha256": hashlib.sha256(raw).hexdigest()})
        index = stage / "catalogue.json"
        cleanup.callback(index.unlink, missing_ok=True)
        index.write_bytes((json.dumps({"format": "brrd.catalogue.v1", "models": members}, indent=2) + "\n").encode())
        output.mkdir()
        with ExitStack() as rollback:
            rollback.callback(output.rmdir)
            for path in sorted(stage.iterdir(), key=lambda p: p.name == "catalogue.json"):
                dest = output / path.name
                path.rename(dest)
                rollback.callback(dest.unlink)
            rollback.pop_all()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("source", "output"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    try:
        build(args.source, args.output)
    except (OSError, ValueError) as error:
        parser.exit(1, f"catalogue build failed: {error}\n")
