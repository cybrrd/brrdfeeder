# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation

"""Exercise dpkg guards inside the install-test disposable system."""
import grp
import os
from pathlib import Path
import pwd
import signal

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
    # A same-filesystem bind has the parent's device number. A read-only
    # source also guarantees the fixture can only observe guard behaviour.
    for source, target in ((saved, store), (saved / "state.db", regular)):
        run("mount", "--bind", str(source), str(target))
        try:
            run("mount", "-o", "remount,bind,ro", str(target))
            assert target.stat().st_dev == target.parent.stat().st_dev
            result = run(script, "purge", expected=None)
            assert result.returncode and "mount point in purge path" in result.stdout
            assert before == {p.name: p.read_bytes() for p in saved.iterdir()}
            assert not store.with_name(".brrdhostutils-purge").exists()
            print("refused mounted", target, flush=True)
        finally:
            run("umount", str(target))
    run("mount", "-t", "tmpfs", "-o", "size=64k", "tmpfs", str(store))
    try:
        result = run(script, "purge", expected=None)
        assert result.returncode and "mount point in purge path" in result.stdout
    finally:
        run("umount", str(store))
    run(script, "purge")
    assert not store.exists()
    interruptions(script, run, store, uid, gid)
    saved.rename(store)
    run("dpkg", "--purge", "brrdhostutils")
    assert not store.exists()


def interruptions(script, run, store, uid, gid):
    # Modify only a test copy. The installed script handles every retry.
    source = Path(script).read_text()
    points = ["mkdir($journal,", "rename($path,", "chown(0, 0,", "unlink($name)",
              "rmdir($pending)", "rmdir($journal)"]
    child_names = ("state.db", "state.db-shm", "state.db-wal")
    journal = store.with_name(".brrdhostutils-purge")
    probe = Path("/evidence/interrupt-postrm")
    for prefix in points:
        line, = [line for line in source.splitlines() if line.strip().startswith(prefix)]
        for child in (child_names if prefix == "unlink($name)" else (None,)):
            for after in (False, True):
                store.mkdir(mode=0o755)
                os.chown(store, uid, gid)
                for name in child_names:
                    (store / name).write_text("test record")
                kill = 'kill 9, $$' + (f' if $name eq "{child}"' if child else '') + ';'
                probe.write_text(source.replace(line, line + "\n" + kill if after else kill + "\n" + line))
                result = run("perl", str(probe), "purge", expected=None)
                assert result.returncode == -signal.SIGKILL
                run(script, "purge")
                assert not store.exists() and not journal.exists()
                print("retry passed", "after" if after else "before", prefix, child or "", flush=True)
    # A root-owned 0755 state path alone never authorizes a resumed purge.
    store.mkdir(mode=0o755)
    (store / "state.db").write_text("untouched")
    result = run(script, "purge", expected=None)
    assert result.returncode and "unexpected directory owner" in result.stdout
    assert (store / "state.db").read_text() == "untouched" and not journal.exists()
    (store / "state.db").unlink()
    store.rmdir()

    # Only the root-controlled journal can authorize the ownership transition.
    journal.mkdir(mode=0o700)
    os.chown(journal, uid, gid)
    result = run(script, "purge", expected=None)
    assert result.returncode and "unexpected purge journal ownership" in result.stdout
    journal.rmdir()
    store.mkdir(mode=0o755)
    os.chown(store, uid, gid)
    (store / "state.db").touch()
    line, = [s for s in source.splitlines() if s.strip().startswith("chown(0, 0,")]
    probe.write_text(source.replace(line, line + "\nkill 9, $$;"))
    assert run("perl", str(probe), "purge", expected=None).returncode == -signal.SIGKILL
    for user in ("brrd-hostd", "nobody"):
        assert run("runuser", "-u", user, "--", "test", "-x", str(journal),
                   expected=None).returncode == 1
    foreign = journal / "state/unknown"
    foreign.touch()
    result = run(script, "purge", expected=None)
    assert result.returncode and "unexpected entry" in result.stdout
    assert foreign.exists() and (journal / "state/state.db").exists()
    foreign.unlink()
    run(script, "purge")
    assert not journal.exists()


def identities(package, upgrade, run, state):
    name = "brrd-hostd"
    etc = Path("/etc")
    tables = ("passwd", "group", "shadow", "gshadow")
    initial = {table: (etc / table).read_bytes() for table in tables}
    nsswitch = etc / "nsswitch.conf"
    original_switch = nsswitch.read_bytes()
    passwd = "brrd-hostd:x:900:900:BRRD host observer:/nonexistent:/usr/sbin/nologin"
    group = "brrd-hostd:x:900:"
    def append(table, rows):
        with (etc / table).open("a") as f:
            for row in rows:
                print(row, file=f)
    def reset():
        for table, contents in initial.items():
            (etc / table).write_bytes(contents)
        nsswitch.write_bytes(original_switch)
    def accounts():
        paths = [etc / (name + suffix) for name in tables for suffix in ("", "-")]
        return {p.name: p.read_bytes() for p in paths if p.exists()}
    def rejected(label):
        before = accounts()
        result = run("dpkg", "--install", package, expected=None)
        assert result.returncode and "existing brrd-hostd user or group" in result.stdout
        assert before == accounts() and state() in ("absent", "install ok not-installed")
        for path in ("/usr/bin/brrdctl", "/usr/bin/brrd-config", "/usr/libexec/brrd-hostd",
                     "/usr/lib/systemd/system/brrd-hostd.service", "/var/lib/brrd-hostd",
                     "/etc/systemd/system/multi-user.target.wants/brrd-hostd.service"):
            assert not os.path.lexists(path), path
        print(label, "refused before unpack", flush=True)

    # Debian's stock compat source can override the visible login fields.
    # Both views are queried explicitly before testing the package's decision.
    login = passwd.replace("BRRD host observer:/nonexistent:/usr/sbin/nologin",
                           "Fixture login:/home/fixture:/bin/bash")
    append("passwd", ["+brrd-hostd::::BRRD host observer:/nonexistent:/usr/sbin/nologin", login])
    append("group", [group])
    append("shadow", ["brrd-hostd:!:1::::::"])
    nsswitch.write_text(original_switch.decode().replace("passwd:         files",
                                                         "passwd: compat\npasswd_compat: files"))
    assert run("getent", "passwd", name).stdout.strip() == passwd
    assert run("getent", "-s", "files", "passwd", name).stdout.strip() == login
    rejected("local login and conforming NSS user")
    reset()
    for label, users, groups, locked in (
            ("password", [passwd], [group], False),
            ("primary group", [passwd.replace(":900:900:", ":900:899:")], [group], True),
            ("UID outside system range", [passwd.replace(":900:900:", ":1500:900:")], [group], True),
            ("UID alias", [passwd, "a5-alias:x:900:1::/:/bin/false"], [group], True),
            ("GID alias", [passwd], [group, "a5-alias:x:900:"], True),
            ("local group disagreement", [passwd], [group, group.replace("900", "1500")], True),
            ("local user disagreement", [passwd, login.replace(":900:900:", ":1500:1500:")], [group], True)):
        append("passwd", users)
        append("group", groups)
        append("shadow", ["brrd-hostd:" + ("!" if locked else "fixture-password") + ":1::::::"])
        rejected(label)
        reset()
    # Start from a conforming files-only identity after resolving the conflict.
    append("passwd", [passwd])
    append("group", [group])
    append("shadow", ["brrd-hostd:!:1::::::"])
    for archive in (package, package, upgrade):
        run("dpkg", "--install", archive)
        assert state() == "install ok installed" and pwd.getpwnam(name).pw_uid == 900
    for operation in ("--remove", "--purge"):
        run("dpkg", operation, "brrdhostutils")
        run("dpkg", "--install", package)
        assert state() == "install ok installed" and pwd.getpwnam(name).pw_uid == 900
    print("files-only first install, retry, reinstall, upgrade, remove-install and purge-install passed",
          flush=True)
