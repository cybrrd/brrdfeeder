# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Read all logical row images from a fresh system SQLite connection."""
import json
from pathlib import Path
import sqlite3
import sys

db = sqlite3.connect(Path(sys.argv[1]).as_uri() + "?mode=ro", uri=True)
db.row_factory = sqlite3.Row
db.execute("BEGIN")
assert db.execute("PRAGMA user_version").fetchone()[0] == 1
keys = {
    "model_evidence": "boot_id,attachment,catalogue_digest",
    "devices": "boot_id,attachment", "preferences": "slot", "slots": "slot",
    "receiver_status": "binding_gen", "containers": "name",
    "coverage": "covered_source", "history_window": "stream_gen",
    "migration": "slot", "events": "stream_gen,seq", "replay_base": "stream_gen,floor_rev",
}
json_columns = {"candidate_keys", "details", "match_inputs", "gaps", "payload", "per_system"}
result = {}
for table, key in keys.items():
    rows = []
    for record in db.execute(f"SELECT * FROM {table} ORDER BY {key}"):
        rows.append({k: json.loads(v) if k in json_columns and v is not None else v
                     for k, v in dict(record).items()})
    result[table] = rows
print(json.dumps(result))
