# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Emit the workspace licence and notices from the locked target dependency tree."""
from html.parser import HTMLParser
import json
from pathlib import Path
import subprocess
import sys

target, root = sys.argv[1:]
metadata = json.loads(subprocess.check_output([
    "cargo", "metadata", "--locked", "--offline", "--format-version=1",
    "--filter-platform", target,
]))
packages = {p["id"]: p for p in metadata["packages"]}
nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
pending = list(metadata["workspace_members"])
included = set()
while pending:
    ident = pending.pop()
    if ident not in included:
        included.add(ident)
        pending.extend(d["pkg"] for d in nodes[ident]["deps"]
                       if any(k["kind"] is None for k in d["dep_kinds"]))
print("brrdhostutils\nCopyright 2026 Macawi LLC\n")
print((Path(root) / "NOTICE").read_text())
print((Path(root) / "LICENSE").read_text())
class NoticeText(HTMLParser):
    def handle_data(self, data):
        print(data, end="")


sysroot = Path(subprocess.check_output(["rustc", "--print", "sysroot"], text=True).strip())
NoticeText().feed((sysroot / "share/doc/rust/COPYRIGHT-library.html").read_text())
for ident in sorted(included):
    package = packages[ident]
    if not package["source"]:
        continue
    print(f"\n{package['name']} {package['version']}: {package['license']}")
    print(", ".join(package["authors"]))
    parent = Path(package["manifest_path"]).parent
    candidates = {path for path in parent.iterdir() if path.is_file() and
                  path.name.upper().startswith(("LICENSE", "COPYING", "NOTICE", "COPYRIGHT"))}
    if package["license_file"]:
        candidates.add(parent / package["license_file"])
    for path in sorted(candidates):
        print(path.read_text(encoding="utf-8"))
