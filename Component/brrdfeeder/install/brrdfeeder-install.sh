#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
# The release builder embeds the public key. The installed command is this same file.
set -eu
export PATH=/usr/sbin:/usr/bin:/sbin:/bin
if [[ ${1:-} == renew ]]; then
  set +x
  set -euo pipefail
  [[ $EUID -eq 0 && $# -eq 1 ]] || { echo 'Usage: sudo brrdfeeder renew' >&2; exit 1; }
  RENEW_CLOCK_SYNC=$(timedatectl show -p NTPSynchronized --value) && [[ $RENEW_CLOCK_SYNC == yes ]] || { echo 'Clock is not synchronized; restore time service before renewal.' >&2; exit 1; }
  podman exec -i brrdfeeder-engine /usr/local/libexec/brrdfeeder-policy renew-owner "$(hostname)" || exit $?
  podman kill --signal USR1 brrdfeeder-engine >/dev/null || { echo 'Credentials installed; reconnect signal failed. Contact the operator.' >&2; exit 1; }
  echo 'Replacement installed; engine reconnect requested. Check the local console for broker confirmation.'
  exit 0
fi
exec /usr/bin/python3 -I - "$0" "$@" <<'PYTHON'
import argparse
import base64
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request

VERSION = "0.95.1"
PUBLIC_KEY = "@RELEASE_PUBLIC_KEY@"
RELEASES = "https://github.com/cybrrd/brrdfeeder/releases"
ROOT = Path("/opt/brrdfeeder")
ETC = Path("/etc/brrdfeeder")
STATUS = Path("/var/lib/brrdfeeder-status/status.json")
LOCK = Path("/run/brrdfeeder-update.lock")
INSTALLER = "brrdfeeder-install.sh"
IMAGES = ("brrdfeeder-engine", "brrdhouse")
SERVICES = ("brrdfeeder-engine.service", "brrdhouse.service", "brrd-hostd.service")


def version(text):
    if not isinstance(text, str) or not re.fullmatch(r"(?:0|[1-9][0-9]{0,8})(?:\.(?:0|[1-9][0-9]{0,8})){2}", text):
        raise ValueError("invalid release version")
    return tuple(map(int, text.split(".")))


def atomic(path, data, mode=0o644):
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as tmp:
        tmp.write(data.encode())
        os.fchmod(tmp.fileno(), mode)
        os.fsync(tmp.fileno())
    os.replace(tmp.name, path)


def link(path, target):
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name("." + path.name + ".new")
    tmp.unlink(missing_ok=True)
    tmp.symlink_to(target)
    os.replace(tmp, path)


def run(*args, **kwargs):
    subprocess.run(args, check=True, **kwargs)


def download(source, name, directory, limit):
    target = directory / name
    stream = ((source / name).open("rb") if isinstance(source, Path)
              else urllib.request.urlopen(source + "/" + name, timeout=60))
    with stream, target.open("xb") as output:
        while block := stream.read(1024 * 1024):
            limit -= len(block)
            if limit < 0:
                raise ValueError("oversized " + name)
            output.write(block)
    return target


def manifest(source, directory):
    raw = download(source, "manifest.json", directory, 16384)
    sig = download(source, "manifest.sig", directory, 64)
    key = directory / "release.der"
    key.write_bytes(base64.b64decode(PUBLIC_KEY, validate=True))
    result = subprocess.run(["openssl", "pkeyutl", "-verify", "-pubin", "-keyform", "DER",
                             "-inkey", key, "-rawin", "-in", raw, "-sigfile", sig],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if result.returncode:
        raise ValueError("bad release signature")
    doc = json.loads(raw.read_bytes())
    release = doc["version"]
    version(release)
    names = {INSTALLER, "runtime.tar", "brrdhostutils_" + release + "_arm64.deb",
             *(image + ".oci.tar" for image in IMAGES)}
    if doc["product"] != "brrdfeeder" or doc["arch"] != "arm64" or set(doc["sha256"]) != names:
        raise ValueError("unexpected release contents")
    return release, doc["sha256"]


def fetch(source, files, directory):
    for name, expected in files.items():
        path = download(source, name, directory, 1024**3)
        with path.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise ValueError("wrong SHA-256 for " + name)
    (directory / INSTALLER).chmod(0o755)
    with tarfile.open(directory / "runtime.tar") as archive:
        archive.extractall(directory / "runtime", filter="data")


def healthy(release, started):
    # An active service alone can be crash-looping. Require two distinct new
    # engine snapshots and an HTTP response from this release of the console.
    first = None
    for _ in range(45):
        time.sleep(2)
        try:
            with STATUS.open("rb") as stream:
                stamp = os.fstat(stream.fileno()).st_mtime_ns
                if stamp <= started or stamp == first:
                    continue
                data = json.loads(stream.read(1024 * 1024))
            if data["heartbeat"]["product_version"] != release:
                continue
            if first is None:
                first = stamp
                continue
            conn = http.client.HTTPConnection("127.0.0.1", 8080, timeout=2)
            try:
                conn.request("GET", "/")
                response = conn.getresponse()
                if response.status != 200 or response.getheader("X-BRRDhouse-Release") != release:
                    continue
            finally:
                conn.close()
            for service in SERVICES:
                run("systemctl", "is-active", "--quiet", service)
            return True
        except (OSError, ValueError, KeyError, TypeError, http.client.HTTPException,
                subprocess.CalledProcessError):
            continue
    return False


def activate(path, channel):
    release = path.name
    for image in IMAGES:
        run("podman", "load", "-i", path / (image + ".oci.tar"))
        run("podman", "image", "exists", "localhost/" + image + ":" + release)
    link(ROOT / "current", path)
    run("/bin/bash", path / "runtime/activate.sh", release, channel)
    started = time.time_ns()
    run("systemctl", "restart", *SERVICES)
    if not healthy(release, started):
        raise RuntimeError("health check failed for " + release)


def prune(versions, keep):
    others = [p for p in versions.iterdir() if p not in keep and p.is_dir()
              and not p.is_symlink() and re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", p.name)]
    for old in sorted(others, key=lambda p: p.stat().st_mtime_ns, reverse=True)[3-len(keep):]:
        for image in IMAGES:
            subprocess.run(["podman", "rmi", "localhost/" + image + ":" + old.name],
                           stdout=subprocess.DEVNULL, check=False)
        shutil.rmtree(old)


def report_check(channel, available):
    # Public display only. The updater never reads this file or trusts the
    # status directory for policy. Display failures must not block rollback.
    try:
        atomic(STATUS.with_name("update.json"), json.dumps({
            "channel": channel, "available": available, "checked": int(time.time())
        }) + "\n")
    except OSError:
        print("Update check status unavailable", file=sys.stderr)


def install(channel, source=None, requested=None, interface=None, previous_channel=None):
    versions = ROOT / "versions"
    current = ROOT / "current"
    previous = current.resolve(strict=True) if current.is_symlink() else None
    if previous and previous.parent != versions:
        raise ValueError("unexpected current link")
    route = ("download/v" + requested if requested else
             "latest/download" if channel == "latest" else "download/stable")
    with tempfile.TemporaryDirectory(prefix="brrdfeeder-") as tmp:
        metadata = Path(tmp)
        # A pinned/offline release cannot establish the current channel head.
        check = previous and not source and not requested and previous_channel == channel
        try:
            release, files = manifest(source or RELEASES + "/" + route, metadata)
        except Exception:
            if check:
                report_check(channel, None)
            raise
        if check:
            # Expose the verified target during download and after a rollback.
            report_check(channel, release)
        if requested and requested != release:
            raise ValueError("requested version does not match manifest")
        if previous and (release == previous.name or
                         (not requested and version(release) < version(previous.name))):
            print("Keeping BRRDfeeder " + previous.name)
            return release
        versions.mkdir(parents=True, exist_ok=True)
        candidate = versions / release
        with tempfile.TemporaryDirectory(dir=versions) as stage:
            path = Path(stage)
            fetch(source or RELEASES + "/download/v" + release, files, path)
            shutil.copyfile(metadata / "manifest.json", path / "manifest.json")
            shutil.copyfile(metadata / "manifest.sig", path / "manifest.sig")
            if not previous:
                run("/bin/bash", path / "runtime/provision.sh", interface or "")
            if candidate.exists():
                shutil.rmtree(candidate)
            path.chmod(0o755)
            path.rename(candidate)
    try:
        activate(candidate, channel)
    except BaseException:
        if previous:
            print("Restoring BRRDfeeder " + previous.name, file=sys.stderr)
            activate(previous, previous_channel or channel)
        else:
            current.unlink(missing_ok=True)
            subprocess.run(["systemctl", "stop", *SERVICES], check=False)
        raise
    os.utime(candidate)
    prune(versions, {candidate, previous} - {None})
    print("Running BRRDfeeder " + release)
    return release


def main(program, argv):
    parser = argparse.ArgumentParser(prog=Path(program).name)
    parser.add_argument("--version", action="version", version="BRRDfeeder " + VERSION)
    parser.add_argument("command", nargs="?", choices=["install", "update", "check"])
    parser.add_argument("--channel", choices=["latest", "stable"])
    parser.add_argument("--from", dest="source", type=Path, help="local signed release directory")
    parser.add_argument("--to", type=version_arg, help="request an exact version, including older releases")
    parser.add_argument("--interface", help="dedicated capture interface on fresh install")
    parser.add_argument("--daily", action="store_true", help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    if args.command is None and Path(program).name == "brrdfeeder":
        parser.error("choose update or check")
    if os.geteuid() or platform.machine() != "aarch64":
        parser.error("run as root on an arm64 Pi")
    if PUBLIC_KEY.startswith("@"):
        parser.error("use the release installer built with the release public key")
    os.umask(0o022)
    with open(LOCK, "a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if args.command == "check":
            installed = (ROOT / "current").resolve(strict=True).name
            if not healthy(installed, time.time_ns()):
                raise RuntimeError("health check failed")
            print("Healthy BRRDfeeder " + installed)
            return
        settings = ETC / "updates.json"
        cfg = json.loads(settings.read_bytes()) if settings.exists() else {"channel": "latest", "daily": True}
        if cfg["channel"] not in ("latest", "stable") or type(cfg["daily"]) is not bool:
            parser.error("invalid updates.json")
        if args.daily and not cfg["daily"]:
            return
        previous_channel = cfg["channel"]
        if args.channel:
            cfg["channel"] = args.channel
        target = install(cfg["channel"], args.source, args.to, args.interface, previous_channel)
        if args.channel or not settings.exists():
            atomic(settings, json.dumps(cfg, indent=2) + "\n")
            # A failed switch must leave the previous channel on display.
            report_check(cfg["channel"], None if args.source or args.to else target)


def version_arg(value):
    version(value)
    return value


if __name__ == "__main__":
    try:
        main(sys.argv[1], sys.argv[2:])
    except (OSError, RuntimeError, subprocess.CalledProcessError, ValueError, KeyError, tarfile.TarError) as exc:
        sys.exit("BRRDfeeder: " + str(exc))
PYTHON
