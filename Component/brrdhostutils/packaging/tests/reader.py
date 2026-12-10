# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Run as nobody. Trace the SQLite statements and the open descriptors."""
import os
from pathlib import Path
import sqlite3

directory = Path("/var/lib/brrd-hostd")
assert os.getuid() != 0
try:
    (directory / "reader-write").touch(exist_ok=False)
except PermissionError as error:
    print(error)
else:
    raise RuntimeError("reader created a file")
for path in directory.iterdir():
    try:
        os.close(os.open(path, os.O_WRONLY))
    except PermissionError as error:
        print(error)
    else:
        raise RuntimeError(f"reader could open {path} for writing")
db = sqlite3.connect(f"file:{directory}/state.db?mode=ro", uri=True)
db.set_trace_callback(print)
print("tables", db.execute("select count(*) from sqlite_schema").fetchone())
for fd in Path("/proc/self/fd").iterdir():
    target = fd.readlink() if fd.exists() else None
    if target and target.parent == directory:
        info = Path(f"/proc/self/fdinfo/{fd.name}").read_text()
        flags = int(next(line.split()[1] for line in info.splitlines() if line.startswith("flags:")), 8)
        print(target, oct(flags), flush=True)
        assert flags & os.O_ACCMODE == os.O_RDONLY
db.close()
