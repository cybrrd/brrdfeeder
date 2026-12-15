#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Reintroduce individual package defects into isolated source copies."""
from pathlib import Path
import shutil
import subprocess
import tempfile

SOURCE = Path(__file__).resolve().parents[1]
CASES = [
    ("host_package_transaction.go", "h.Purges >= 2", "Transaction/purge"),
    ("host_package_transaction.go", 'state != "installed"', "Transaction/partial"),
    ("host_package_transaction.go", 'h.Phase != "seen" || h.Highest == nil || h.Attempts != 0', "Transaction/normal"),
    ("host_package_system.go", 'fields[5] == "hold"', "Database/hold"),
    ("host_package_system.go", 'fields[1] != m.Version', "Database/other"),

    ("host_package.go", "m.Sequence < p.Sequence", "Proof/sequence"),
    ("host_package.go", "m.Build < p.Build", "Excluded"),
    ("host_package.go", "m.Build > p.Build && m.Version <= p.Version", "Proof/relabel"),
    ("host_package.go", "m.Salt != p.Salt", "Proof/salt"),
    ("host_package.go", "build < m.MinHelper", "Proof/helper"),
    ("host_package.go", "arch != m.Architecture", "Excluded"),
    ("host_package.go", "n < minBuild", "Proof/console"),
    ("host_package.go", "inodes < 2*inodeReserve", "Proof/inodes"),
    ("host_package.go", "h.Node != u.cfg.Node", "Proof/history-node"),
    ("host_package_archive.go", "h.Uid != 0", "InertMembers/owner"),
    ("host_package_archive.go", "|| seen[h.Name] {", "InertMembers/duplicate"),
    ("host_package_archive.go", "h.Mode != 0644", "InertMembers/executable"),
]


def check(root, test, mutant):
    name = "TestHostPackage" + test
    pattern = "/".join("^" + part + "$" for part in name.split("/"))
    run = subprocess.run(["go", "test", "-count=1", "-v", "-run", pattern, "."],
                         cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                         text=True, timeout=120)
    expect = "--- FAIL: " if mutant else "--- PASS: "
    if (run.returncode != int(mutant) or expect + name + " (" not in run.stdout
            or "SKIP:" in run.stdout or "panic:" in run.stdout):
        raise SystemExit("No valid verdict for " + name + "\n" + run.stdout[-1800:])


with tempfile.TemporaryDirectory() as work:
    root = Path(work)
    for file in [*SOURCE.glob("*.go"), SOURCE / "go.mod", SOURCE / "launcher.py"]:
        shutil.copy(file, root)
    shutil.copytree(SOURCE / "units", root / "units")
    for file, guard, test in CASES:
        path = root / file
        source = path.read_text()
        if source.count(guard) != 1:
            raise SystemExit("guard missing or ambiguous: " + guard)
        check(root, test, False)
        replacement = "|| false {" if guard.startswith("||") else "false && (" + guard + ")"
        path.write_text(source.replace(guard, replacement))
        check(root, test, True)
        path.write_text(source)
        print("detected", test, flush=True)
    if not CASES:
        raise SystemExit("empty mutation set")
    print(f"Detected {len(CASES)}/{len(CASES)} package defects")
