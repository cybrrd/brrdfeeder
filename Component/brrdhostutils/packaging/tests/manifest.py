# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Collect persistent and runtime filesystem entries without following symlinks."""
import hashlib
import json
import os
from pathlib import Path
import stat

def manifest():
    rows = {}
    for base, folders, files in os.walk("/", followlinks=False):
        if base == "/":
            folders[:] = [n for n in folders if n not in ("proc", "sys", "evidence", "inputs")]
        if base == "/run":
            folders[:] = [n for n in folders if n not in ("credentials",)]
        for name in folders + files:
            path = Path(base, name)
            try:
                st = path.lstat()
                mode = st.st_mode
                digest = None
                if stat.S_ISREG(mode):
                    with path.open("rb") as stream:
                        digest = hashlib.file_digest(stream, "sha256").hexdigest()
                if stat.S_ISLNK(mode):
                    digest = os.readlink(path)
                rows[str(path)] = [stat.filemode(mode), st.st_uid, st.st_gid, st.st_size,
                                   st.st_mtime_ns, digest]
            except FileNotFoundError:
                continue
            except PermissionError as error:
                rows[str(path)] = ["unreadable", str(error)]
    return rows

def save(path, data):
    path.write_text(json.dumps(data, sort_keys=True) + "\n")
