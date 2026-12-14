# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Check both package archives before unpacking. Run against the target dpkg database."""
from email.parser import BytesParser
from pathlib import Path, PurePosixPath
import io
import subprocess
import sys
import tarfile

here = Path(__file__).resolve().parent
package = Path(sys.argv[1]).resolve()
def deb(*args):
    return subprocess.check_output(["dpkg-deb", *args, package])

def check(value, message):
    if not value:
        raise SystemExit(message)

fields = subprocess.check_output(["dpkg-deb", "-f", package, "Package", "Architecture"], text=True)
arch = fields.splitlines()[1].removeprefix("Architecture: ")
check(fields.splitlines()[0] == "Package: brrdhostutils" and arch in ("amd64", "arm64"), fields)
files = {"usr/bin/brrd-config": 0o755, "usr/bin/brrdctl": 0o755,
         "usr/libexec/brrd-hostd": 0o755, "usr/lib/systemd/system/brrd-hostd.service": 0o644,
         "usr/share/doc/brrdhostutils/changelog.gz": 0o644, "usr/share/doc/brrdhostutils/copyright": 0o644}
catalogue = "usr/share/brrdhostutils/catalogue"
tracked = subprocess.check_output(["git", "-C", here.parent, "ls-files", "-z", "--", "catalogue"])
for member in filter(None, tracked.decode().split("\0")):
    files["usr/share/brrdhostutils/" + member] = 0o644
directories = {".", catalogue}
for name in [*files, catalogue]:
    directories.update(map(str, PurePosixPath(name).parents))

for flag, entries, dirs in [
    ("--fsys-tarfile", files, directories),
    ("--ctrl-tarfile", {"control": 0o644, "preinst": 0o755, "postinst": 0o755, "prerm": 0o755, "postrm": 0o755}, {"."}),
]:
    seen = set()
    with tarfile.open(fileobj=io.BytesIO(deb(flag)), mode="r:") as archive:
        for member in archive:
            name = member.name.removeprefix("./") or "."
            check(name not in seen, f"duplicate {name}")
            seen.add(name)
            check(not member.pax_headers and member.uid == member.gid == 0, f"metadata {name}")
            if member.isdir():
                check(name in dirs and member.mode == 0o755, f"directory {name}")
                continue
            check(member.isreg() and entries.get(name) == member.mode, f"unexpected member {name}")
            data = archive.extractfile(member).read()
            if flag == "--ctrl-tarfile" and name == "control":
                control = BytesParser().parsebytes(data)
                allowed = {"Package", "Version", "Architecture", "Maintainer", "Section", "Priority",
                           "Depends", "Description"}
                check(len(control) == len(allowed) and set(control.keys()) == allowed, "control fields differ")
                check(control["Depends"] == "libc6, libgcc-s1, systemd", "unexpected dependency")
            if flag == "--ctrl-tarfile" and name != "control":
                check(data == (here / name).read_bytes(), f"maintainer script differs: {name}")
                check(not any(word in data for word in (b"dpkg-divert", b"update-alternatives", b"dpkg-trigger")),
                      f"unauthorised operation: {name}")
            if flag == "--fsys-tarfile":
                owners = subprocess.run(["dpkg-query", "-S", "/" + name], capture_output=True, text=True)
                check(owners.returncode == 1 or (owners.returncode == 0 and
                      all(s.startswith("brrdhostutils: ") for s in owners.stdout.splitlines())), f"owned: {name}")
                if member.mode == 0o755:
                    check(data[:6] == b"\x7fELF\x02\x01" and
                          int.from_bytes(data[18:20], "little") == {"arm64": 183, "amd64": 62}[arch],
                          f"wrong ELF machine: {name}")
    check(seen == set(entries) | dirs, f"archive inventory differs: {seen ^ (set(entries) | dirs)}")
print(f"{package.name}: verified {len(files)} regular payload members, {arch}")
