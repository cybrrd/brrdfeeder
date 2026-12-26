# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Read exactly the bytes assembled for the signed runtime."""
import functools
from pathlib import Path
import sys
import tarfile
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "release"))
import assemble


@functools.cache
def runtime():
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "runtime.tar"
        assemble.runtime(path)
        with tarfile.open(path) as archive:
            return {item.name: archive.extractfile(item).read().decode() for item in archive}


def shipped():
    return "\n".join(runtime().values())
