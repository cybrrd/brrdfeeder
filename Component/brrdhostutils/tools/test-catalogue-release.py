#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Build the real workspace in a disposable source copy with absent and test trust."""
from contextlib import ExitStack
from pathlib import Path
import os
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def main():
    if not os.environ.get("CARGO_TARGET_DIR"):
        raise SystemExit("set CARGO_TARGET_DIR to the private build directory")
    with ExitStack() as cleanup:
        work = Path(tempfile.mkdtemp(prefix="catalogue-release-"))
        cleanup.callback(work.rmdir)

        def mkdir(path):
            if not path.exists():
                mkdir(path.parent)
                path.mkdir()
                cleanup.callback(path.rmdir)

        files = subprocess.check_output(["git", "ls-files", "-z", "--", "crates", ".cargo",
                                         "Cargo.toml", "Cargo.lock", "rust-toolchain.toml"],
                                        cwd=ROOT).decode().split("\0")
        for name in filter(None, files):
            dest = work / name
            mkdir(dest.parent)
            shutil.copyfile(ROOT / name, dest)
            cleanup.callback(dest.unlink)
        trust = work / "catalogue-trust"
        mkdir(trust)
        for case, reason in [("absent", "release catalogue public key is absent"),
                             ("runtime-generated test key", "catalogue key is not approved for release")]:
            if case != "absent":
                private = subprocess.check_output(["openssl", "genpkey", "-algorithm", "ED25519"])
                public = subprocess.check_output(["openssl", "pkey", "-pubout", "-outform", "DER"], input=private)
                del private
                assert public[:-32] == bytes.fromhex("302a300506032b6570032100")
                path = trust / "ed25519.pub"
                path.write_text(public[-32:].hex())
                cleanup.callback(path.unlink)
            result = subprocess.run(["cargo", "build", "--release", "--offline", "--locked", "-p", "brrd-hostd"],
                                    cwd=work, capture_output=True, text=True)
            if result.returncode == 0 or reason not in result.stderr:
                raise SystemExit(f"{case}: unexpected build result\n{result.stderr}")
            print(f"{case}: cargo build --release exited {result.returncode}: {reason}")


if __name__ == "__main__":
    main()
