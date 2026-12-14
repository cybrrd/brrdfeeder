# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation

"""Run a supplied reference observer against live, disposable sources."""
from concurrent.futures import ThreadPoolExecutor
import json
import sqlite3
import time
from pathlib import Path

def observe(run, put, install, service, store):
    status = Path("/var/lib/brrdfeeder-status/status.json")
    def publish(satellites):
        report = {
            "schema_version": 1, "written_at": "1970-01-01T00:00:10Z", "status_interval_secs": 5,
            "heartbeat": {"gps": {"state": "degraded", "sat_count": satellites,
                                  "last_reading_ms": 10000, "hdop": 1.2, "error_count": 0},
                          "position_status": {"state": "stale"}}, "inventory": {}, "links": {},
        }
        temp = status.with_suffix(".new")
        temp.write_text(json.dumps(report))
        temp.replace(status)
    publish(8)
    run("useradd", "--no-create-home", "--shell", "/usr/sbin/nologin", "brrdhouse")
    uid = run("id", "-u", "brrdhouse").stdout.strip()
    runtime = Path("/run/user") / uid
    (runtime / "systemd/units").mkdir(parents=True)
    # Use the real fixture manager as the console endpoint. Field user-manager
    # authentication is a hardware integration check.
    (runtime / "bus").symlink_to("/run/dbus/system_bus_socket")
    (runtime / "systemd/units/invocation:brrdhouse.service").touch()
    put("/run/systemd/system/brrdhouse.service", "[Service]\nExecStart=/bin/true\n")
    run("systemd-run", "--unit=brrdfeeder-engine", "/bin/sleep", "300")
    # systemctl --user prefers a private user-manager socket. The fixture has
    # one manager. Route only the read of this unit to its real D-Bus endpoint.
    run("cp", "/usr/bin/systemctl", "/usr/lib/a5-tests/systemctl")
    put("/usr/lib/a5-tests/console-query", """#!/bin/sh
if [ "$1 $2 $3 $4" = "--no-pager --user show brrdhouse.service" ]; then
    [ -S "$XDG_RUNTIME_DIR/bus" ] || exit 1
    export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
    shift 2
fi
exec /usr/lib/a5-tests/systemctl "$@"
""", 0o755)
    run("install", "-m755", "/inputs/reference-observer", "/usr/lib/a5-tests/reference-observer")
    # Let a process with the unit's actual credentials and mount view read
    # both siblings after it has witnessed their absence.
    siblings = [status.parent / "fixture-new", Path("/run/brrdfeeder-gps/fixture-new")]
    ready = store / "fixture-scope-ready"
    put("/usr/lib/a5-tests/check-siblings", """#!/bin/sh
set -eu
for f do test ! -e "$f"; done
touch /var/lib/brrd-hostd/fixture-scope-ready
for f do
    for i in $(seq 1 100); do test -e "$f" && break; sleep 0.1; done
    test "$(cat "$f")" = scope-observation
    echo "Readable new sibling $f"
done
""", 0o755)
    put("/run/systemd/system/brrd-hostd.service.d/reference.conf",
        "[Service]\nBindReadOnlyPaths=/usr/lib/a5-tests/reference-observer:/usr/libexec/brrd-hostd\n"
        "BindReadOnlyPaths=/usr/lib/a5-tests/console-query:/usr/bin/systemctl\n"
        "ExecStartPost=/usr/lib/a5-tests/check-siblings " + " ".join(map(str, siblings)) + "\n")
    Path("/dev/cybrrd_gps").symlink_to("/dev/null")
    with ThreadPoolExecutor(max_workers=1) as pool:
        startup = pool.submit(install)
        deadline = time.monotonic() + 40
        while not ready.exists():
            if startup.done():
                startup.result()
                raise AssertionError("scope witness did not start")
            assert time.monotonic() < deadline, "scope witness timed out"
            time.sleep(0.1)
        for path in siblings:
            path.write_text("scope-observation")
        startup.result()
    print("running unit read new GPS and engine status siblings", flush=True)
    expected = [(name, "observing", "[]") for name in ("containers", "engine", "host", "writer")]
    for satellites in (8, 11):
        if satellites != 8:
            publish(satellites)
        deadline = time.monotonic() + 15
        while True:
            try:
                with sqlite3.connect(f"file:{store}/state.db?mode=ro", uri=True) as db:
                    coverage = db.execute("select covered_source,coverage_state,gaps from coverage order by 1").fetchall()
                    fix = db.execute("select satellites_used from receiver_status").fetchone()
                    units = db.execute("select name,runtime from containers order by 1").fetchall()
                if coverage == expected and fix == (satellites,):
                    break
            except sqlite3.OperationalError as error:
                coverage, fix, units = str(error), None, None
            if time.monotonic() >= deadline:
                raise AssertionError((coverage, fix, units))
            time.sleep(0.2)
        print("coverage", coverage, "receiver", fix, "units", units, flush=True)
        assert sorted(row[1] for row in units) == ["running", "stopped"]
    run("systemctl", "is-active", service)
    run("journalctl", "-b", "-u", service, "--no-pager")
