# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Disposable Debian PID-1 systemd fixture. Never run this script on a host."""
import hashlib
import os
from pathlib import Path
import pty
import re
import select
import socket
import tty
import subprocess
import sys
import time

from manifest import manifest, save

assert Path("/run/.containerenv").exists() and Path("/proc/1/comm").read_text().strip() == "systemd"
assert os.environ.get("BRRD_PACKAGE_FIXTURE") == "1"
assert 'VERSION_ID="13"' in Path("/etc/os-release").read_text()
evidence = Path("/evidence")
service = "brrd-hostd.service"
store = Path("/var/lib/brrd-hostd")
package, upgrade = map(str, sorted(Path("/inputs").glob("*.deb"), key=lambda x: ("+fixture" in x.name, x.name)))
def run(*args, expected=0):
    result = subprocess.run(args, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=90)
    print("$", *args, "\n", result.stdout, f"[exit {result.returncode}]", flush=True)
    if expected is not None and result.returncode != expected:
        raise RuntimeError(args)
    return result

def put(name, data, mode=0o644):
    path = Path(name)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(data)
    path.chmod(mode)
    return path

def identity():
    return run("systemctl", "show", "a5-engine.service", "-p", "InvocationID", "--value").stdout.strip()

def state():
    result = run("dpkg-query", "-W", "-f=${Status}", "brrdhostutils", expected=None)
    return result.stdout if result.returncode == 0 else "absent"

run("systemctl", "is-system-running", "--wait", expected=None)
mode = sys.argv[1]
if mode in ("login", "system-login", "group"):
    from guards import account
    account(mode, package, run, state)
    sys.exit(0)
if mode == "identities":
    from guards import identities
    identities(package, upgrade, run, state)
    sys.exit(0)
if mode == "purge":
    from guards import purge
    purge(package, run, store)
    sys.exit(0)
protected = [
    put("/etc/udev/rules.d/73-owner.rules", 'SUBSYSTEM=="tty", SYMLINK+="owner-gps"\n'),
    put("/var/lib/brrdfeeder-status/status.json", '{"version":1}\n'),
    put("/etc/containers/systemd/brrdfeeder-engine.container", "# stand-in engine pin\n"),
    put("/etc/containers/systemd/brrdhouse.container", "# stand-in console pin\n"),
    put("/etc/brrdfeeder/config", "fixture configuration\n"),
    put("/var/lib/brrdfeeder-status/startup.json", "fixture startup report"),
    put("/run/brrdfeeder-memory/state", "fixture memory"),
    put("/home/a5-owner/notes", "fixture owner notes"),
    put("/etc/brrdfeeder/credentials", "fixture only\n", 0o600),
    put("/usr/local/libexec/brrdfeeder-release", "# fixture updater\n", 0o755),
    put("/var/lib/brrdfeeder/updater-receipt", "fixture receipt\n"),
]
put("/run/systemd/system/a5-other.service", "[Service]\nExecStart=/bin/true\n")
put("/run/systemd/system/brrd-hostd.service.d/fixture.conf",
    "[Service]\nExecStartPost=/usr/bin/python3 /usr/lib/a5-tests/probe.py\n")
master, slave = pty.openpty()
tty.setraw(slave)
Path("/dev/a5-receiver").symlink_to(os.ttyname(slave))
transport = Path("/run/brrdfeeder-gps/device")
transport.parent.mkdir()
protected.append(put("/run/brrdfeeder-gps/state.json", "fixture transport state"))
for path in protected:
    if path.stat().st_mode & 0o004:
        assert os.access(path, os.R_OK) and path.read_bytes()
transport.symlink_to("/dev/a5-receiver")
protected.extend([transport, Path("/dev/a5-receiver")])
run("systemd-run", "--unit=a5-engine", "/usr/bin/python3", "/usr/lib/a5-tests/engine.py")
run("systemd-run", "--unit=a5-legacy", "--on-active=10h", "/bin/true")
engine_id = identity()
assert engine_id
pid = run("systemctl", "show", "a5-engine", "-p", "MainPID", "--value").stdout.strip()
put("/usr/lib/a5-tests/engine.pid", pid)
os.close(os.open("/dev/a5-receiver", os.O_RDONLY | os.O_NONBLOCK))
put("/usr/lib/a5-tests/writable", "root write witness\n", 0o666)
put("/tmp/a5-shared-marker", "host temp directory")
for path in ("/etc/brrdfeeder/config", "/usr/local/libexec/brrdfeeder-release",
             "/var/lib/brrdfeeder/updater-receipt"):
    run("runuser", "-u", "nobody", "--", "test", "-r", path)
Path("/run/podman").mkdir(exist_ok=True)
listener = socket.socket(socket.AF_UNIX)
listener.bind("/run/podman/podman.sock")
listener.listen(10)
with socket.socket(socket.AF_UNIX) as control:
    control.connect("/run/podman/podman.sock")
print("root positive controls: PTY and UNIX socket opened", flush=True)
package_paths = set()
for archive in (package, upgrade):
    listing = run("dpkg-deb", "-c", archive).stdout
    for line in listing.splitlines():
        package_paths.add(line.split()[-1].removeprefix(".").rstrip("/"))
        if line.startswith("-"):
            name = line.split()[-1].removeprefix(".")
            assert run("dpkg-query", "-S", name, expected=None).returncode == 1
run("cat", "/var/lib/dpkg/triggers/File")
initial_accounts = {"/etc/" + n: Path("/etc", n).read_text().splitlines()
                    for n in ("passwd", "group", "shadow", "gshadow")}
if mode in ("lifecycle", "recovery"):
    # Include timedated's systemd-managed PrivateTmp directories in the
    # baseline. Keep the persistent filesystem checks below unchanged.
    run("busctl", "--system", "get-property", "org.freedesktop.timedate1",
        "/org/freedesktop/timedate1", "org.freedesktop.timedate1", "NTPSynchronized")
baseline = manifest()
save(evidence / "00-baseline.json", baseline)
previous = baseline
def checkpoint(label):
    global previous
    current = manifest()
    save(evidence / (label + ".json"), current)
    delta = {p: [previous.get(p), current.get(p)] for p in previous.keys() | current.keys()
             if previous.get(p) != current.get(p)}
    save(evidence / (label + "-delta.json"), delta)
    # Detect writes anywhere else on the persistent filesystem. Account files
    # are checked by entry below. Save even expected manager/runtime churn.
    accounts = {"/etc/" + name + suffix for name in ("passwd", "group", "shadow", "gshadow")
                for suffix in ("", "-")}
    own = {str(store), *(str(store / ("state.db" + s)) for s in ("", "-wal", "-shm")),
           "/etc/systemd/system/multi-user.target.wants/brrd-hostd.service"}
    dpkg = {"/var/lib/dpkg/" + s for s in ("status", "status-old", "lock", "lock-frontend", "triggers/Lock")}
    parents = {str(parent) for member in package_paths | own | accounts | dpkg
               for parent in Path(member).parents}
    parents.update(("/var/lib/dpkg/info", "/var/lib/dpkg/updates"))
    for path, (old, new) in delta.items():
        if path in (os.ttyname(slave), "/dev/tty") and old and new:
            assert old[:4] == new[:4] and old[5:] == new[5:], path
            continue
        if path.startswith(("/run/", "/var/log/journal/", "/var/lib/dpkg/info/brrdhostutils.")):
            continue
        if path in own | accounts | dpkg | {"/var/log/dpkg.log", "/run", "/dev/pts", "/dev/pts/ptmx"}:
            continue
        if path in parents and old and new and old[0].startswith("d"):
            assert old[:3] == new[:3], path
            continue
        if path in package_paths and path not in baseline:
            continue
        raise RuntimeError(f"unexpected filesystem change: {path}")
    for key, lines in initial_accounts.items():
        assert [s for s in Path(key).read_text().splitlines() if s.split(":")[0] != "brrd-hostd"] == lines
    for path in protected:
        assert current[str(path)] == baseline[str(path)], path
    assert identity() == engine_id
    run("systemctl", "is-active", "a5-legacy.timer")
    os.write(master, b"?")
    assert select.select([master], [], [], 2)[0] and os.read(master, 1) == b"!"
    print(label, state(), "changed entries", len(delta), flush=True)
    previous = current

def install(archive=package, expected=0):
    return run("dpkg", "--install", archive, expected=expected)

def active():
    run("systemctl", "is-active", service)
    assert (store / "state.db-wal").exists()

def reader(label):
    def measure():
        result = {}
        for path in store.iterdir():
            digest = hashlib.sha256(path.read_bytes()).hexdigest()
            st = path.stat()
            result[path.name] = [digest, st.st_size, st.st_mode, st.st_uid, st.st_gid,
                                 st.st_mtime_ns, st.st_ctime_ns, st.st_atime_ns]
        return result
    # Warm relatime before comparing a user read.
    before = measure()
    run("runuser", "-u", "nobody", "--", "python3", "/usr/lib/a5-tests/reader.py")
    help_text = run("brrdctl", "--help").stdout
    has_unit = any(line.strip().startswith("unit ") for line in help_text.splitlines())
    user = ["runuser", "-u", "nobody", "--"]
    run(*user, "brrdctl", *(["unit"] if has_unit else ["status", "--system"]))
    # script supplies a controlling terminal. Capture the screen and exit code.
    keys = "1\\033[B\\r" if has_unit else "1\\r"
    screen = run("bash", "-o", "pipefail", "-c",
                 '(sleep 0.5; printf "%b" "$1"; sleep 0.5; printf q) | '
                 'runuser -u nobody -- env TERM=xterm script -qec '
                 "'stty rows 24 cols 80; exec brrd-config' /dev/null", "reader", keys)
    rendered = " ".join(re.sub(r"\x1b\[[0-9;?]*[A-Za-z]", " ", screen.stdout).split())
    assert ("Unit State" if has_unit else "CPU cores") in rendered
    after = measure()
    save(evidence / (label + "-read.json"), [before, after])
    assert before == after

if mode == "observer":
    from observer import observe
    observe(run, put, install, service, store)
elif mode == "lifecycle":
    install()
    active()
    checkpoint("01-install")
    run("systemctl", "start", service)
    checkpoint("02-start")
    reader("running")
    run("systemd-analyze", "security", "--no-pager", service)
    run("journalctl", "-b", "-u", service, "--no-pager")
    run("systemctl", "stop", service)
    checkpoint("03-stop")
    reader("stopped")
    run("systemctl", "restart", service)
    active()
    checkpoint("04-restart")
    old = run("systemctl", "show", service, "-p", "InvocationID", "--value").stdout
    run("systemctl", "kill", "--kill-whom=main", "-s", "KILL", service)
    for attempt in range(50):
        time.sleep(0.25)
        changed = run("systemctl", "show", service, "-p", "InvocationID", "--value").stdout
        if old != changed and run("systemctl", "is-active", service, expected=None).returncode == 0:
            break
    else:
        raise RuntimeError("service did not recover")
    checkpoint("05-kill")
    install(upgrade)
    active()
    checkpoint("06-upgrade")
    run("dpkg", "--remove", "brrdhostutils")
    assert store.joinpath("state.db").exists()
    checkpoint("07-remove")
    run("dpkg", "--purge", "brrdhostutils")
    assert not store.exists() and state() == "absent"
    checkpoint("08-purge")
    uid = run("id", "-u", "brrd-hostd").stdout
    install()
    active()
    assert run("id", "-u", "brrd-hostd").stdout == uid
    checkpoint("09-after-purge-install")
    run("dpkg", "--purge", "brrdhostutils")
    checkpoint("10-final-purge")
elif mode == "recovery":
    path = put("/run/systemd/system/brrd-hostd.service.d/fail.conf", "[Service]\nExecStartPre=/bin/false\nRestart=no\n")
    failure = install(expected=None)
    assert failure.returncode != 0 and "half-configured" in state()
    checkpoint("01-failed-start")
    path.unlink()
    run("systemctl", "daemon-reload")
    run("dpkg", "--configure", "brrdhostutils")
    active()
    checkpoint("02-configure-retry")
    before_id = run("systemctl", "show", service, "-p", "InvocationID", "--value").stdout
    install()
    active()
    assert run("systemctl", "show", service, "-p", "InvocationID", "--value").stdout == before_id
    checkpoint("03-install-twice")
    binary = Path("/usr/bin/brrdctl")
    original = hashlib.sha256(binary.read_bytes()).hexdigest()
    binary.write_bytes(b"damaged fixture\n")
    install()
    assert hashlib.sha256(binary.read_bytes()).hexdigest() == original
    checkpoint("04-repair")
    run("dpkg", "--purge", "brrdhostutils")
    assert not store.exists() and state() == "absent"
    checkpoint("05-direct-purge")
elif mode == "enospc":
    assert os.path.ismount("/usr/share/doc/brrdhostutils") and os.statvfs("/usr/share/doc/brrdhostutils").f_blocks * os.statvfs("/usr/share/doc/brrdhostutils").f_frsize <= 1048576
    failure = install(expected=None)
    assert failure.returncode != 0 and "No space left on device" in failure.stdout
    assert state() in ("absent", "install ok not-installed") and not store.exists()
    assert not Path("/usr/bin/brrdctl").exists()
    checkpoint("01-full-disk")
else:
    raise ValueError(mode)
