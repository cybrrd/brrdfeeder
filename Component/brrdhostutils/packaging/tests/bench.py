# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Optional installed-package regression checks. Requires a synchronized lab kernel."""
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import subprocess
import time


def run(*args):
    return subprocess.check_output(args, text=True, timeout=30).strip()


def rows(query):
    db = sqlite3.connect("file:/var/lib/brrd-hostd/state.db?mode=ro", uri=True)
    try:
        return db.execute(query).fetchall()
    finally:
        db.close()


def displays():
    cli = run("runuser", "-u", "nobody", "--", "brrdctl", "unit")
    screen = run("bash", "-o", "pipefail", "-c",
                 r"""(sleep 0.5; printf '1\033[B\r'; sleep 0.7; printf q) | """
                 "runuser -u nobody -- env TERM=xterm script -qec "
                 "'stty rows 180 cols 360; exec brrd-config' /dev/null")
    screen = " ".join(re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", " ", screen).split())
    for line in cli.splitlines():
        if line.startswith(("Position and time", "Receiver present.", "Attachment ",
                            "  Reason: ", "  Mapping:", "  Engine use:", "  Satellites used:", "  HDOP:")):
            print(line)
    assert "Unit State" in screen
    return cli, screen


def publish(trust=True, age=6, failed=False):
    written = int(time.time() * 1000) - 6000
    gps = dict(state="healthy", fix_quality=2, sat_count=13, hdop=0.82,
               last_reading_ms=written - 107 - (age - 6) * 1000)
    if failed:
        gps = dict(state="failed", error_count=15)
    payload = dict(schema_version=1, status_interval_secs=30, inventory={}, links={},
                   written_at=datetime.fromtimestamp(written / 1000, timezone.utc).isoformat(),
                   heartbeat=dict(os_clock_trusted=trust, gps=gps))
    temp = report.with_suffix(".new")
    temp.write_text(json.dumps(payload))
    temp.replace(report)
    for _ in range(50):
        if rows("select report_utc_ms from receiver_status") == [(written,)]:
            return written, gps.get("last_reading_ms")
        time.sleep(0.1)
    raise AssertionError("fixture report was not imported")


def require(condition, reason):
    if not condition:
        print("NO VERDICT", reason)
        raise SystemExit(77)


def check(name, results):
    results = list(results)
    print(name, sum(results), "/", len(results), flush=True)
    if not results or not all(results):
        failures.append(name)


require(os.environ.get("BRRD_PACKAGE_FIXTURE") == "1" and Path("/run/systemd/container").is_file(),
        "needs disposable system container")
marker = Path("/run/systemd/timesync/synchronized")
require(not marker.exists(), "unexpected sync marker")
report = Path("/var/lib/brrdfeeder-status/status.json")
report.parent.mkdir(exist_ok=True)
runtime = Path("/run/brrdfeeder-gps/device")
runtime.parent.mkdir(mode=0o700)
alias = Path("/dev/cybrrd_gps")
for node in (runtime, Path("/dev/ttyUSB0")):
    node.touch()
    run("mount", "--bind", "/dev/zero", node)
alias.symlink_to("ttyUSB0")
service = "brrd-hostd.service"
engine = "/usr/local/bin/brrdfeeder-engine"
Path(engine).parent.mkdir(exist_ok=True, parents=True)
shutil.copy("/usr/bin/sleep", engine)
run("systemd-run", "--unit=brrdfeeder-engine", "--uid=nobody", engine, "300")
package, = [
    p for p in Path("/inputs").glob("*.deb") if "+fixture" not in p.name]
run("dpkg", "-i", package)
print(run("systemctl", "show", service, "-p",
          "User,Group,DropInPaths,ProtectProc,ProtectClock,CapabilityBoundingSet,RestrictAddressFamilies"))
require(not run("systemctl", "show", service, "-p", "DropInPaths", "--value"), "service override")
probe = subprocess.run(["runuser", "-u", "brrd-hostd", "--", "timeout", "3", "busctl",
                        "--system", "get-property", "org.freedesktop.timedate1",
                        "/org/freedesktop/timedate1", "org.freedesktop.timedate1", "NTPSynchronized"],
                       capture_output=True, text=True)
require(probe.returncode == 0 and probe.stdout == "b true\n", "no positive system clock witness")
print("independent system bus", probe.stdout.strip())
failures = []
time.sleep(2)
written, sample = publish()
require(rows("select eligibility from devices") == [("pending",)], "shared bridge absent")
require(rows("select runtime from containers where name='engine'") == [("running",)], "engine unavailable")
require(not marker.exists(), "sync marker appeared")
earliest = int(time.time() * 1000)
views = displays()
latest = int(time.time() * 1000)
for source, timestamp, label in (("Report", written, "source"), ("Sample", sample, "sample")):
    pattern = rf"{source} UTC ms: {timestamp} \| {label} age (\d+) s"
    check(f"R1 {label} age", (bool(m := re.search(pattern, v))
          and (earliest - timestamp - 1) // 1000 <= int(m[1]) <= (latest - timestamp + 1) // 1000
          for v in views))
check("R1 fresh", ("Satellites used: Current 13" in v and "HDOP: Current 0.82" in v for v in views))
check("R2 partial", (all(x in v for x in ("legacy GPS link observed", "runtime mapping access denied",
                                           "Mapping: Unknown", "port owner: Unknown",
                                           "Engine use: unconfirmed")) for v in views))
check("Pending", ("Receiver present. Identification pending." in v and
                  "Position and time: Current Pending" in v and "Current Faulted" not in v
                  and "qualification pending, shared USB bridge" in v
                  for v in views))
check("stored pending", [rows("select state,selection,engine_gen from slots where slot='gps'") ==
                         [("faulted", "none", None)]])
publish(age=180)
check("R1 old sample", ("Sensor state: Current Healthy" in v and
                        "Satellites used: Last known 13" in v and "HDOP: Last known 0.82" in v
                        for v in displays()))
publish(trust=False)
check("R1 veto", ("Sensor state: Last known Healthy" in v for v in displays()))

# Keep the synthetic tty mount stable across the round trip. The fixture
# owns the backing tree for the read-only sysfs view under /evidence.
def wait_inventory(expected):
    for _ in range(300):
        if (rows("select eligibility from devices") == expected and
                rows("select coverage_state from coverage where covered_source='host'") == [("observing",)]):
            return
        time.sleep(0.2)
    require(False, "inventory did not reconcile")


bridge = Path("/evidence/devices/1-3")
removed = Path("/evidence/disconnected")
attachment, = rows("select attachment from devices")[0]
inode = runtime.stat().st_ino
alias.unlink()
bridge.rename(removed)
wait_inventory([])
publish(failed=True)
require(not os.path.lexists(alias) and runtime.is_char_device() and runtime.stat().st_ino == inode
        and runtime.parent.stat().st_uid == 0 and runtime.parent.stat().st_mode & 0o7777 == 0o700,
        "missing private stale node or unexpected alias")
departure = rows("select seq,kind,payload from events where reason='Device disconnected'")
print("departure", departure)
check("departure", [len(departure) == 1 and departure[0][1] in ("missed_event", "device_removed")
                    and any(c["table"] == "devices" and c["before"]["attachment"] == attachment
                            and c["after"] is None for c in json.loads(departure[0][2])["changes"])])
views = displays()
for name, view in zip(("cli", "tui"), views):
    Path(f"/evidence/unplugged-{name}.txt").write_text(view)
check("unplugged inventory", ("Inventory: no devices observed" in v and
                              "Sensor state: Current Failed" in v and
                              "Receiver present." not in v for v in views))
check("empty", ("Position and time: Current Empty (covered)" in v for v in views))
slots = [v.split("Position and time:", 1)[1].split("Inventory:", 1)[0] for v in views]
check("empty evidence", (all(x in slot for x in ("runtime mapping access denied", "GPS alias absent",
                                                 "Mapping: Unknown", "Engine use: unconfirmed"))
                         for slot in slots))
removed.rename(bridge)
alias.symlink_to("ttyUSB0")
wait_inventory([("pending",)])
publish()
check("new attachment", [rows("select attachment from devices")[0][0] != attachment])
check("return", ("Receiver present. Identification pending." in v and
                  "Position and time: Current Pending" in v and
                  "alias targets USB 001/003 10c4:ea60" in v.split("Attachment ", 1)[0]
                  for v in displays()))

# Positive control only. Expose the synthetic endpoint and share inode and uid.
run("systemctl", "stop", "brrdfeeder-engine")
runtime.parent.chmod(0o755)
alias.unlink()
alias.touch()
run("mount", "--bind", "/dev/zero", alias)
run("systemd-run", "--unit=brrdfeeder-engine", "--uid=brrd-hostd", "/bin/sh",
    "-c", "exec 7</dev/cybrrd_gps; exec " + engine + " 180")
run("systemctl", "restart", service)
time.sleep(2)
require(rows("select state from slots where slot='gps'") == [("active",)], "positive holder absent")
pair = "select d.owner,d.revision=s.revision from devices d join slots s on d.attachment=s.attachment"
check("R3 atomic hold", [rows(pair) == [("engine", 1)]])
check("R3 held", ("port owner: Engine" in v and "Engine use: confirmed" in v for v in displays()))
run("systemctl", "stop", "brrdfeeder-engine")
run("systemctl", "restart", service)
time.sleep(2)
check("R3 released", ("port owner: Unknown" in v and "Engine use: unconfirmed" in v for v in displays()))
check("R3 atomic release", [rows(pair) == [("unknown", 1)]])
if failures:
    raise SystemExit("failed: " + ", ".join(failures))
