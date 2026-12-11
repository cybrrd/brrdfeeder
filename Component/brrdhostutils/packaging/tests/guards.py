# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation

"""Exercise dpkg guards inside the install-test disposable system."""
import grp
import os
from pathlib import Path
import pwd

def account(case, package, run, state):
    name = "brrd-hostd"
    if case == "group":
        run("groupadd", "--system", name)
    else:
        flags = ["--system", "--home-dir", "/nonexistent"] if case == "system-login" else []
        run("useradd", *flags, "--no-create-home", "--shell", "/bin/bash", name)
    accounts = [Path("/etc") / file for file in ("passwd", "group", "shadow", "gshadow")]
    before = [p.read_bytes() for p in accounts]
    result = run("dpkg", "--install", package, expected=None)
    assert result.returncode and result.stdout.count("existing brrd-hostd user or group") == 1
    assert [p.read_bytes() for p in accounts] == before
    assert state() in ("absent", "install ok not-installed")
    for path in ("/usr/bin/brrdctl", "/usr/bin/brrd-config", "/usr/libexec/brrd-hostd",
                 "/usr/lib/systemd/system/brrd-hostd.service", "/var/lib/brrd-hostd",
                 "/etc/systemd/system/multi-user.target.wants/brrd-hostd.service"):
        assert not os.path.lexists(path), path
    assert run("systemctl", "is-active", "brrd-hostd", expected=None).returncode
    print(case, "collision refused before unpack", flush=True)

def purge(package, run, store):
    run("dpkg", "--install", package)
    run("dpkg", "--remove", "brrdhostutils")
    saved = store.with_name("a5-saved-store")
    store.rename(saved)
    uid = pwd.getpwnam("brrd-hostd").pw_uid
    gid = grp.getgrnam("brrd-hostd").gr_gid
    script = "/var/lib/dpkg/info/brrdhostutils.postrm"
    def refused(label):
        result = run(script, "purge", expected=None)
        assert result.returncode and len(result.stdout.splitlines()) == 1
        assert result.stdout.startswith("brrdhostutils: cannot purge ")
        print(label, "refused", flush=True)
    def device(path):
        path.touch()
        run("mount", "--bind", "/dev/null", str(path))
        assert path.is_char_device()
    run(script, "purge")  # absent
    before = {p.name: p.read_bytes() for p in saved.iterdir()}
    assert "state.db" in before
    store.symlink_to(saved)
    refused("linked directory")
    assert store.is_symlink() and {p.name: p.read_bytes() for p in saved.iterdir()} == before
    store.unlink()
    store.write_text("unexpected")
    refused("regular file")
    assert store.read_text() == "unexpected"
    store.unlink()
    os.mkfifo(store)
    refused("fifo")
    assert store.is_fifo()
    store.unlink()
    device(store)
    refused("device")
    run("umount", str(store))
    store.unlink()
    store.mkdir(mode=0o755)
    for owner in ((0, gid), (uid, 0)):
        os.chown(store, *owner)
        refused("foreign ownership")
        assert (store.stat().st_uid, store.stat().st_gid) == owner
    os.chown(store, uid, gid)
    regular = store / "state.db"
    regular.write_text("keep the whole set")
    other = store / "state.db-wal"
    for kind in ("symlink", "fifo", "directory", "device", "hardlink", "unknown"):
        if kind == "symlink":
            other.symlink_to(saved / "state.db")
        elif kind == "fifo":
            os.mkfifo(other)
        elif kind == "directory":
            other.mkdir()
        elif kind == "device":
            device(other)
        elif kind == "hardlink":
            os.link(saved / "state.db", other)
        else:
            other = store / "owner-file"
            other.touch()
        original = other.lstat()
        refused("child " + kind)
        assert regular.read_text() == "keep the whole set"
        assert (other.lstat().st_ino, other.lstat().st_mode) == (original.st_ino, original.st_mode)
        if kind == "device":
            run("umount", str(other))
        if kind == "directory":
            other.rmdir()
        else:
            other.unlink()
    for name in ("state.db-wal", "state.db-shm"):
        (store / name).touch()
    run(script, "purge")
    assert not store.exists()
    saved.rename(store)
    run("dpkg", "--purge", "brrdhostutils")
    assert not store.exists()
