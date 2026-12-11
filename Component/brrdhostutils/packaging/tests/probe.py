# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""ExecStartPost witness. systemd applies the production unit's user and sandbox."""
import errno
import os
from pathlib import Path
import socket
import subprocess

def denied(label, operation):
    try:
        operation()
    except OSError as error:
        print(f"{label}: {error}", flush=True)
        if error.errno not in (errno.EACCES, errno.EPERM, errno.EROFS, errno.ENOENT):
            raise
    else:
        raise RuntimeError(f"unexpected success: {label}")

assert os.getuid() != 0
assert not Path("/tmp/a5-shared-marker").exists()
assert not Path("/var/lib/dpkg/status").exists()
print("uid", os.getuid(), flush=True)
assert Path("/var/lib/brrdfeeder-status/status.json").is_file()
assert os.access("/var/lib/brrd-hostd", os.W_OK)
assert Path("/etc/udev/rules.d/73-owner.rules").read_bytes()
assert Path("/usr/lib/a5-tests/writable").read_bytes()
for path in ("/etc/brrdfeeder/config", "/etc/brrdfeeder/credentials",
             "/etc/containers/systemd/brrdfeeder-engine.container",
             "/usr/local/libexec/brrdfeeder-release", "/var/lib/brrdfeeder/updater-receipt",
             "/var/lib/brrdfeeder-status/startup.json", "/run/brrdfeeder-gps/state.json",
             "/run/brrdfeeder-memory/state", "/home/a5-owner/notes"):
    denied("read " + path, lambda: Path(path).read_bytes())
denied("write owner GPS rule", lambda: os.close(os.open("/etc/udev/rules.d/73-owner.rules", os.O_WRONLY)))
denied("open serial stand-in", lambda: os.close(os.open("/dev/a5-receiver", os.O_RDONLY | os.O_NONBLOCK)))
denied("signal workload", lambda: os.kill(int(Path("/usr/lib/a5-tests/engine.pid").read_text()), 0))
with socket.socket(socket.AF_UNIX) as sock:
    denied("connect runtime control", lambda: sock.connect("/run/podman/podman.sock"))
denied("write outside store", lambda: os.close(os.open("/usr/lib/a5-tests/writable", os.O_WRONLY)))
denied("write shared memory", lambda: os.close(os.open("/dev/shm/a5-denied", os.O_CREAT | os.O_WRONLY, 0o600)))
for argv in (["systemctl", "--no-ask-password", "stop", "a5-engine.service"],
             ["systemctl", "--no-ask-password", "start", "a5-other.service"],
             ["setpriv", "--inh-caps=+net_raw", "/bin/true"]):
    result = subprocess.run(argv, capture_output=True, text=True, timeout=8)
    print(argv, result.returncode, result.stderr.strip(), flush=True)
    assert result.returncode != 0
for line in Path("/proc/self/status").read_text().splitlines():
    if line.startswith(("CapEff:", "CapBnd:", "CapAmb:")):
        print(line, flush=True)
        assert int(line.split()[1], 16) == 0
print("confinement witness passed", flush=True)
