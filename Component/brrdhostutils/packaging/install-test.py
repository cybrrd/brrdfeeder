# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Install and exercise real packages in disposable, serial Debian system containers."""
import argparse
import os
from pathlib import Path
import subprocess
import tempfile
import uuid

here = Path(__file__).resolve().parent
arg = argparse.ArgumentParser()
arg.add_argument("--package", type=Path)
arg.add_argument("--output", type=Path, default=Path("/var/tmp"))
arg.add_argument("--storage", type=Path, help="private root containing the preloaded storage and runroot")
cases = ("lifecycle", "recovery", "enospc", "purge", "login", "system-login", "group")
arg.add_argument("--observer", type=Path, help="native reference executable for the observer case")
arg.add_argument("--case", choices=(*cases, "observer", "identities", "bench"), action="append")
args = arg.parse_args()
work = Path(tempfile.mkdtemp(dir=args.output, prefix="hostutils-install-")).resolve()
print(work, flush=True)
inputs = work / "inputs"
inputs.mkdir()
if args.observer:
    run_cases = args.case or (*cases, "observer", "identities")
    subprocess.run(["install", "-m", "0755", args.observer, inputs / "reference-observer"], check=True)
else:
    run_cases = args.case or (*cases, "identities")
    if "observer" in run_cases:
        arg.error("--case observer requires --observer")
arch = subprocess.check_output(["dpkg", "--print-architecture"], text=True).strip()
def run(*cmd, **opts):
    return subprocess.run(cmd, check=True, **opts)

if args.package:
    pkg = args.package.resolve()
else:
    run("bash", here / "build.sh", arch, work / "build")
    pkg, = (work / "build").glob("*.deb")
run("python3", here / "inspect-package.py", pkg)
run("cp", pkg, inputs)
# A new Debian revision of the exact same payload isolates upgrade behaviour.
stage = work / "revision"
run("dpkg-deb", "--raw-extract", pkg, stage)
control = stage / "DEBIAN/control"
version = subprocess.check_output(["dpkg-deb", "-f", pkg, "Version"], text=True).strip()
higher = version + "+fixture1"
control.write_text(control.read_text().replace(f"Version: {version}\n", f"Version: {higher}\n"))
run("dpkg-deb", "--root-owner-group", "--build", stage, inputs / f"brrdhostutils_{higher}_{arch}.deb")
image = os.environ["TEST_OS_IMAGE"]
storage = args.storage or work
podman = ["podman", "--root", str(storage / "storage"), "--runroot", str(storage / "runroot"),
          "--storage-driver=vfs"]
if not args.storage:
    archive = work / "base.tar"
    run("podman", "image", "inspect", "--format", "{{.Digest}} {{.Id}}", image)
    run("podman", "save", "--output", archive, image)
    run(*podman, "load", "--input", archive)
run(*podman, "image", "inspect", "--format", "{{.Digest}} {{.Id}}", image)
errors = []
for case in run_cases:
    name = "hostutils-" + uuid.uuid4().hex
    evidence = work / case
    evidence.mkdir()
    options = ["--tmpfs", "/usr/share/doc/brrdhostutils:size=4k,mode=0755"] if case == "enospc" else []
    if case == "bench":
        usb = evidence / "devices/1-3"
        (usb / "ttyUSB0").mkdir(parents=True)
        for key, value in [("busnum", "1"), ("devnum", "3"), ("idVendor", "10c4"), ("idProduct", "ea60")]:
            (usb / key).write_text(value)
        chars = work / "char"
        chars.mkdir()
        (chars / "1:5").symlink_to("/sys/bus/usb/devices/1-3/ttyUSB0")
        options += ["-v", f"{usb.parent}:/sys/bus/usb/devices:ro", "-v", f"{chars}:/sys/dev/char:ro"]
    run(*podman, "run", "-d", "--pull=never", "--network=none", "--systemd=always", "--cap-add=SYS_ADMIN",
        "--name", name, "-v", f"{inputs}:/inputs:ro", "-v", f"{evidence}:/evidence:rw",
        "-e", "BRRD_PACKAGE_FIXTURE=1", "-e", "PYTHONDONTWRITEBYTECODE=1",
        *options, image, "/sbin/init")
    try:
        run(*podman, "cp", str(here / "tests"), f"{name}:/usr/lib/a5-tests")
        run(*podman, "exec", name, "chmod", "-R", "a+rX", "/usr/lib/a5-tests")
        with (evidence / "commands.log").open("w") as log:
            script = "bench" if case == "bench" else "lifecycle"
            result = subprocess.run([*podman, "exec", name, "python3", f"/usr/lib/a5-tests/{script}.py", case],
                                    stdout=log, stderr=subprocess.STDOUT, timeout=600)
        if result.returncode:
            errors.append(case)
            print((evidence / "commands.log").read_text()[-3000:], flush=True)
            with (evidence / "journal.log").open("w") as log:
                subprocess.run([*podman, "exec", name, "journalctl", "-b", "--no-pager"], stdout=log)
    finally:
        run(*podman, "stop", "-t", "6", name)
if errors:
    raise SystemExit("failed cases: " + ", ".join(errors))
