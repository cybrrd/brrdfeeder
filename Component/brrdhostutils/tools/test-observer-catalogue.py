#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Run the real observer in synthetic Linux namespaces with a disposable trust anchor."""
import argparse
from contextlib import closing, contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import time
import unittest


@contextmanager
def scratch(parent=None):
    root = Path(tempfile.mkdtemp(prefix="catalogue-observer-", dir=parent))
    try:
        yield root
    finally:
        for directory, subdirs, files in os.walk(root, topdown=False):
            for name in files:
                (Path(directory) / name).unlink()
            for name in subdirs:
                path = Path(directory) / name
                if path.is_symlink():
                    path.unlink()
                else:
                    path.rmdir()
        root.rmdir()


def openssl(*args):
    return subprocess.check_output(["openssl", *args])


def read_snapshot(path):
    tables = ("history_window", "devices", "model_evidence", "slots", "containers",
              "receiver_status", "coverage", "preferences", "migration", "events", "replay_base")
    with closing(sqlite3.connect(f"{path.as_uri()}?mode=ro", uri=True)) as db:
        db.row_factory = sqlite3.Row
        db.execute("BEGIN")
        return {name: [dict(row) for row in db.execute(f"SELECT * FROM {name} ORDER BY 1,2")]
                for name in tables}


def run_until_observed(holder):
    store = Path("/state/unit.db")
    old_id = read_snapshot(store)["history_window"][0]["writer_id"] if store.exists() else None
    with subprocess.Popen(["/observer", store]) as observer:
        try:
            deadline = time.monotonic() + 8
            while time.monotonic() < deadline:
                if observer.poll() is not None:
                    raise AssertionError(f"observer exited during startup: {observer.returncode}")
                if store.exists():
                    try:
                        with closing(sqlite3.connect(f"{store.as_uri()}?mode=ro", uri=True)) as db:
                            row = db.execute("SELECT writer_id,lifecycle FROM history_window").fetchone()
                        if row and row[0] != old_id and row[1] == "running":
                            break
                    except sqlite3.OperationalError as error:
                        if "no such table" not in str(error):
                            raise
                time.sleep(.025)
            else:
                raise AssertionError("observer did not publish its completed inventory")
            observer.terminate()
            assert observer.wait(timeout=4) == 0
            if holder:
                assert holder.poll() is None
        finally:
            if observer.poll() is None:
                observer.kill()
            observer.wait()


def inside(held, change):
    # This process is PID 1's child in the test namespace. Exercise the production
    # cgroup, open-fd and inode checks with a separate process holding a synthetic port.
    holder = None
    if held:
        with open("/dev/cybrrd_gps", "rb") as port:
            holder = subprocess.Popen(["/usr/local/bin/brrdfeeder-engine", "30"], pass_fds=[port.fileno()])
        Path("/sys/fs/cgroup/engine/cgroup.procs").write_text(str(holder.pid))
    try:
        if change:
            installed = Path("/usr/share/brrdhostutils/catalogue")
            installed.symlink_to("/first")
        run_until_observed(holder)
        if change:
            (Path("/state") / "before-switch.json").write_text(json.dumps(read_snapshot(Path("/state/unit.db"))))
            installed.unlink()
            installed.symlink_to("/next")
            run_until_observed(holder)
    finally:
        if holder:
            holder.terminate()
            holder.wait(timeout=3)


def stage_binary(work, public, target):
    # Copy source only. The disposable build gets its own freshly generated
    # public key at the same file that the normal debug build consumes.
    workspace = work / "workspace"
    workspace.mkdir()
    for name in ("Cargo.toml", "Cargo.lock", "rust-toolchain.toml"):
        shutil.copyfile(COMPONENT / name, workspace / name)
    for name in ("crates", ".cargo", "catalogue-src"):
        shutil.copytree(COMPONENT / name, workspace / name, copy_function=shutil.copyfile)
    trust = workspace / "catalogue-trust"
    trust.mkdir()
    (trust / "ed25519.pub").write_text(public.hex())
    build = subprocess.run(["cargo", "build", "--locked", "--offline", "-p", "brrd-hostd",
                            "--target-dir", target, "--message-format=json"], cwd=workspace,
                           stdout=subprocess.PIPE, text=True, check=True)
    return next(Path(msg["executable"]) for msg in map(json.loads, build.stdout.splitlines())
                if msg.get("executable") and msg["target"]["name"] == "brrd-hostd")


class CatalogueObserver(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        ctx = scratch()
        cls.work = ctx.__enter__()
        cls.addClassCleanup(ctx.__exit__, None, None, None)
        cls.key = cls.work / "key"
        openssl("genpkey", "-algorithm", "ED25519", "-out", cls.key)
        public = openssl("pkey", "-in", cls.key, "-pubout", "-outform", "DER")
        build_parent = Path(os.environ["CARGO_TARGET_DIR"]).resolve()
        build_parent.mkdir(parents=True, exist_ok=True)
        target = cls.enterClassContext(scratch(build_parent))
        cls.binary = stage_binary(cls.work, public[-32:], target)

    def setUp(self):
        ctx = scratch()
        self.root = ctx.__enter__()
        self.addCleanup(ctx.__exit__, None, None, None)
        self.sys = self.root / "sys"
        self.source = self.root / "models"
        shutil.copytree(COMPONENT / "catalogue-src", self.source)
        (self.root / "state").mkdir()
        (self.sys / "bus/usb/devices").mkdir(parents=True)
        (self.sys / "fs/cgroup/engine").mkdir(parents=True)
        self.shim = self.root / "systemctl"
        self.shim.write_text("#!/bin/sh\necho LoadState=loaded\ncase \"$*\" in\n"
                             "*brrdfeeder-engine.service*) echo ActiveState=active; echo ControlGroup=/engine; "
                             "echo InvocationID=11111111111111111111111111111111;;\n"
                             "*brrdhouse.service*) echo ActiveState=inactive;;\n*) exit 1;;\nesac\n")
        self.shim.chmod(0o755)
        (self.root / "passwd").write_text("brrdhouse:x:42:42::/:/bin/false\n")
        (self.root / "status.json").write_text(json.dumps({
            "schema_version": 1, "written_at": "1970-01-01T00:00:10Z", "status_interval_secs": 5,
            "heartbeat": {"gps": {"state": "degraded", "sat_count": 8, "last_reading_ms": 10000},
                          "position_status": {"state": "stale"}}, "inventory": {}, "links": {}}))

    def usb(self, number, vendor, product):
        dev = self.sys / f"bus/usb/devices/1-{number}"
        dev.mkdir()
        for attr, value in (("busnum", "1"), ("devnum", str(number)), ("idVendor", vendor),
                            ("idProduct", product), ("product", "USB test device"),
                            ("serial", "SERIAL-MUST-STAY-PRIVATE")):
            (dev / attr).write_text(value + "\n")
        (dev / "driver").symlink_to("/sys/bus/usb/drivers/usb")
        return dev

    def signed(self, name="catalogue", key=None):
        dest = self.root / name
        subprocess.run([sys.executable, COMPONENT / "tools/sign-catalogue.py", key or self.key,
                        self.source, dest], check=True)
        return dest

    def change_model(self, key, **changes):
        path = self.source / (key + ".json")
        model = json.loads(path.read_bytes())
        model.update(changes)
        path.write_text(json.dumps(model))

    def observe(self, catalogue, label, held=False, replacement=None):
        args = ["bwrap", "--die-with-parent", "--unshare-all", "--clearenv", "--setenv", "PATH", "/usr/bin",
                "--ro-bind", "/usr/bin", "/usr/bin", "--ro-bind", "/usr/lib", "/usr/lib",
                "--symlink", "usr/bin", "/bin", "--symlink", "usr/lib", "/lib",
                "--proc", "/proc", "--dev", "/dev", "--ro-bind", self.sys, "/sys",
                "--ro-bind", self.shim, "/usr/bin/systemctl", "--ro-bind", self.root / "passwd", "/etc/passwd",
                "--ro-bind", self.root / "status.json", "/var/lib/brrdfeeder-status/status.json",
                "--bind", self.root / "state", "/state", "--ro-bind", self.binary, "/observer",
                "--ro-bind", __file__, "/fixture.py", "--dir", "/usr/share/brrdhostutils"]
        if Path("/usr/lib64").is_dir():
            args += ["--ro-bind", "/usr/lib64", "/usr/lib64", "--symlink", "usr/lib64", "/lib64"]
        if replacement:
            args += ["--ro-bind", catalogue, "/first", "--ro-bind", replacement, "/next"]
        elif catalogue:
            args += ["--ro-bind", catalogue, "/usr/share/brrdhostutils/catalogue"]
        if held:
            args += ["--ro-bind", "/usr/bin/sleep", "/usr/local/bin/brrdfeeder-engine",
                     "--bind", self.sys / "fs/cgroup/engine", "/sys/fs/cgroup/engine"]
            for target in ("/dev/cybrrd_gps", "/dev/ttyUSB0", "/run/brrdfeeder-gps/device"):
                args += ["--dev-bind", "/dev/zero", target]
        subprocess.run(args + ["--", "/usr/bin/python3", "-B", "/fixture.py", "--inside", str(int(held)), str(int(replacement is not None))],
                       check=True, timeout=16)
        snapshot = read_snapshot(self.root / "state/unit.db")
        if EVIDENCE:
            (EVIDENCE / (label + ".json")).write_text(json.dumps(snapshot, indent=2) + "\n")
        self.assertNotIn("SERIAL-MUST-STAY-PRIVATE", json.dumps(snapshot))
        self.assertEqual(snapshot["history_window"][0]["lifecycle"], "stopped")
        self.assertEqual({c["name"]: c["runtime"] for c in snapshot["containers"]},
                         {"engine": "running", "brrdhouse": "stopped"})
        self.assertEqual(snapshot["receiver_status"][0]["satellites_used"], 8)
        self.assertFalse(snapshot["preferences"] or snapshot["migration"])
        return snapshot

    @staticmethod
    def activations(snapshot):
        return [json.loads(e["payload"])["detail"]["catalogue_digest"] for e in snapshot["events"]
                if e["kind"] == "catalogue_activated"]

    @staticmethod
    def digest(directory):
        return hashlib.sha256((directory / "catalogue.json").read_bytes()).hexdigest()

    def test_matching(self):
        self.usb(2, "1546", "01a7")
        self.usb(3, "10c4", "ea60")
        self.usb(4, "aaaa", "bbbb")
        self.change_model("RBM-0003", positive_usb={"vendor_id": "1546", "product_id": "01a7",
                                                    "driver": "usb", "descriptor": "USB test device"})
        cat = self.signed()
        s = self.observe(cat, "verified")
        digest = self.digest(cat)
        self.assertEqual(self.activations(s), [digest])
        models = {m["attachment"]: m for m in s["model_evidence"]}
        expected = {"1546:01a7": (["RBM-0003"], "eligible", "1"),
                    "10c4:ea60": (["RBM-0008"], "pending", None),
                    "aaaa:bbbb": ([], "unassigned", None)}
        self.assertEqual(len(s["devices"]), 3)
        self.assertEqual(len(models), 3)
        for d in s["devices"]:
            ids = json.loads(d["details"])["descriptor"].split()[-1]
            keys, eligibility, profile = expected.pop(ids)
            m = models[d["attachment"]]
            self.assertEqual((m["boot_id"], m["catalogue_digest"], m["preference_rank"]),
                             (d["boot_id"], digest, None))
            self.assertEqual((json.loads(m["candidate_keys"]), m["eligibility"], m["profile_revision"]),
                             (keys, eligibility, profile))
            self.assertEqual((json.loads(d["candidate_keys"]), d["eligibility"]), (keys, eligibility))
            vendor, product = ids.split(":")
            inputs = {"bus": "usb", "vendor_id": vendor, "product_id": product}
            if keys == ["RBM-0003"]:
                inputs.update(driver="usb", descriptor="USB test device")
            self.assertEqual(json.loads(m["match_inputs"]), inputs)

    def test_two_candidates(self):
        self.usb(2, "10c4", "ea60")
        self.change_model("RBM-0003", positive_usb={"vendor_id": "10c4", "product_id": "ea60"},
                          negative_usb={"vendor_id": "ffff", "product_id": "ffff"})
        s = self.observe(self.signed(), "ambiguous")
        m, = s["model_evidence"]
        self.assertEqual((json.loads(m["candidate_keys"]), m["eligibility"], m["profile_revision"]),
                         (["RBM-0003", "RBM-0008"], "pending", None))

    def test_restarts(self):
        self.usb(2, "10c4", "ea60")
        cat = self.signed()
        d1 = self.digest(cat)
        self.assertEqual(self.activations(self.observe(cat, "initial")), [d1])
        self.assertEqual(self.activations(self.observe(cat, "same")), [d1])
        self.change_model("RBM-0008", notes="Updated operator notes")
        cat = self.signed("changed")
        d2 = self.digest(cat)
        s = self.observe(cat, "changed")
        self.assertEqual(self.activations(s), [d1, d2])
        self.assertEqual([m["catalogue_digest"] for m in s["model_evidence"]], [d2])
        s = self.observe(None, "previously-verified-now-missing")
        self.check_refused(s, "cannot open catalogue directory")
        self.assertEqual(self.activations(s), [d1, d2])
        self.assertEqual(self.activations(self.observe(cat, "reactivated")), [d1, d2, d2])

    def test_refusal_during_inventory_gap(self):
        bridge = self.usb(2, "10c4", "ea60")
        before = self.observe(self.signed(), "before-scan-gap")["devices"][0]
        (bridge / "devnum").write_text("invalid")
        s = self.observe(None, "refused-with-scan-gap")
        self.assertEqual(s["model_evidence"], [])
        d, = s["devices"]
        self.assertEqual((json.loads(d["candidate_keys"]), d["eligibility"], d["slot"]),
                         ([], "unassigned", None))
        for field in ("boot_id", "attachment", "writer_id", "observed_ms", "details"):
            self.assertEqual(d[field], before[field])
        host, = (r for r in s["coverage"] if r["covered_source"] == "host")
        self.assertEqual(host["coverage_state"], "lost")
        self.assertIn("catalogue refused: cannot open catalogue directory", host["reason"])

    def check_refused(self, snapshot, reason):
        self.assertEqual(snapshot["model_evidence"], [])
        dev, = snapshot["devices"]
        self.assertEqual((json.loads(dev["candidate_keys"]), dev["eligibility"], dev["slot"]),
                         ([], "unassigned", None))
        host, = (r for r in snapshot["coverage"] if r["covered_source"] == "host")
        self.assertEqual(host["coverage_state"], "observing")
        self.assertIn("catalogue refused: " + reason, host["reason"])

    def test_refusals(self):
        self.usb(2, "10c4", "ea60")
        for case, reason in (("missing", "cannot open catalogue directory"),
                             ("empty", "cannot open catalogue.json:"),
                             ("unsigned", "cannot open catalogue.json.sig:"),
                             ("wrong-key", "invalid signature for catalogue.json"),
                             ("truncated", "invalid signature length for catalogue.json"),
                             ("changed-index", "invalid signature for catalogue.json"),
                             ("tampered", "digest mismatch for RBM-0008.json"),
                             ("member-signature", "invalid signature for RBM-0008.json"),
                             ("missing-member", "cannot open RBM-0008.json:"),
                             ("unsigned-member", "cannot open RBM-0008.json.sig:"),
                             ("symlinked-member", "RBM-0008.json must be a regular file"),
                             ("extra", "unlisted file in catalogue"),
                             ("malformed", "invalid catalogue JSON:")):
            with self.subTest(case=case):
                cat = self.root / case
                if case == "missing":
                    cat = None
                elif case == "empty":
                    cat.mkdir()
                elif case == "wrong-key":
                    other = self.root / "other-key"
                    openssl("genpkey", "-algorithm", "ED25519", "-out", other)
                    self.signed(case, other)
                else:
                    self.signed(case)
                    member = cat / "RBM-0008.json"
                    sig = cat / "catalogue.json.sig"
                    if case == "unsigned":
                        sig.unlink()
                    elif case == "truncated":
                        sig.write_bytes(sig.read_bytes()[:12])
                    elif case == "changed-index":
                        index = cat / "catalogue.json"
                        index.write_bytes(index.read_bytes() + b" ")
                    elif case == "tampered":
                        member.write_bytes(member.read_bytes() + b" ")
                    elif case == "member-signature":
                        (cat / "RBM-0008.json.sig").write_bytes(sig.read_bytes())
                    elif case == "missing-member":
                        member.unlink()
                    elif case == "unsigned-member":
                        (cat / "RBM-0008.json.sig").unlink()
                    elif case == "symlinked-member":
                        member.unlink()
                        member.symlink_to("RBM-0003.json")
                    elif case == "extra":
                        (cat / "unexpected").touch()
                    elif case == "malformed":
                        index = cat / "catalogue.json"
                        index.write_text("{")
                        openssl("pkeyutl", "-sign", "-rawin", "-inkey", self.key, "-in", index, "-out", sig)
                snapshot = self.observe(cat, case)
                self.assertEqual(self.activations(snapshot), [])
                self.check_refused(snapshot, reason)

    def test_invalid_signed_metadata(self):
        self.usb(2, "10c4", "ea60")
        for case, field, value, reason in (
                ("malformed-key", "key", "RBM-00ZZ", "malformed RBM key"),
                ("reused-key", "key", "RBM-0003", "reused model key"),
                ("bad-digest", "sha256", "ABC", "invalid model digest"),
                ("unsupported-format", "format", "other", "unsupported catalogue format"),
                ("missing-issued-key", "models", [], "catalogue does not contain the issued Release A models"),
                ("unknown-field", "extra", True, "invalid catalogue JSON:"),
                ("duplicate-field", None, None, "invalid catalogue JSON:")):
            with self.subTest(case=case):
                cat = self.signed(case)
                index = cat / "catalogue.json"
                data = json.loads(index.read_bytes())
                if field in ("key", "sha256"):
                    data["models"][1][field] = value
                    index.write_text(json.dumps(data))
                elif field:
                    data[field] = value
                    index.write_text(json.dumps(data))
                else:
                    index.write_text(index.read_text().replace('"format":', '"format":"first","format":'))
                openssl("pkeyutl", "-sign", "-rawin", "-inkey", self.key, "-in", index,
                        "-out", cat / "catalogue.json.sig")
                s = self.observe(cat, case)
                self.assertEqual(self.activations(s), [])
                self.check_refused(s, reason)

        for case, field, value, reason in (
                ("reused-identity", "hardware", "other chip", "issued key reused for a different product"),
                ("claimed-board", "strength", "identified", "shared bridge cannot identify RBM-0008"),
                ("wrong-slot", "slot", "wifi", "invalid slot for issued GPS model"),
                ("serial-rule", "positive_usb", {"serial": "forbidden-input"}, "invalid catalogue JSON:")):
            with self.subTest(case=case):
                shutil.copyfile(COMPONENT / "catalogue-src/RBM-0008.json", self.source / "RBM-0008.json")
                self.change_model("RBM-0008", **{field: value})
                s = self.observe(self.signed(case), case)
                self.assertEqual(self.activations(s), [])
                self.check_refused(s, reason)

    def test_withdrawal(self):
        dev = self.usb(2, "1546", "01a7")
        (dev / "ttyUSB0").mkdir()
        entry = self.sys / "dev/char/1:5"
        entry.parent.mkdir(parents=True)
        entry.symlink_to("../../bus/usb/devices/1-2/ttyUSB0")
        self.change_model("RBM-0003", status="withdrawn")
        cat = self.signed()
        for held in (False, True):
            with self.subTest(held=held):
                s = self.observe(cat, "withdrawn-held" if held else "withdrawn-new", held)
                m, = s["model_evidence"]
                self.assertEqual((json.loads(m["candidate_keys"]), m["eligibility"], m["preference_rank"]),
                                 (["RBM-0003"], "refused", None))
                gps, = (r for r in s["slots"] if r["slot"] == "gps")
                if held:
                    self.assertEqual((gps["state"], gps["selection"], gps["model_key"]),
                                     ("active", "legacy", "RBM-0003"))
                    self.assertEqual(gps["attachment"], m["attachment"])
                    self.assertIn("RBM-0003 is withdrawn; existing use continues", gps["reason"])
                else:
                    self.assertEqual(gps["state"], "unsupported")
                    self.assertIsNone(gps["model_key"])
                    self.assertNotIn("existing use continues", gps["reason"])

        # A revised withdrawn rule no longer offers the puck even as a match.
        # The freshly witnessed holder of the previously identified attachment
        # still has the same generation and the withdrawal warning.
        self.change_model("RBM-0003", positive_usb={"vendor_id": "ffff", "product_id": "ffff"})
        revised = self.signed("withdrawn-revised")
        s = self.observe(cat, "withdrawn-retained", held=True, replacement=revised)
        before = json.loads((self.root / "state/before-switch.json").read_bytes())
        prior, = (r for r in before["slots"] if r["slot"] == "gps")
        if EVIDENCE:
            (EVIDENCE / "withdrawn-before-switch.json").write_text(json.dumps(before, indent=2))
        self.assertEqual((prior["state"], prior["model_key"]), ("active", "RBM-0003"))
        self.assertEqual(json.loads(s["model_evidence"][0]["candidate_keys"]), [])
        gps, = (r for r in s["slots"] if r["slot"] == "gps")
        self.assertEqual((gps["state"], gps["model_key"]), ("active", "RBM-0003"))
        self.assertEqual(gps["binding_gen"], prior["binding_gen"])
        self.assertIn("RBM-0003 is withdrawn; existing use continues", gps["reason"])
        # Replacing it with a shared bridge ends that attachment. An open port
        # on this new device cannot carry the old identity or identify the board.
        (dev / "idVendor").write_text("10c4")
        (dev / "idProduct").write_text("ea60")
        s = self.observe(revised, "held-shared-bridge", held=True)
        m, = s["model_evidence"]
        self.assertEqual((json.loads(m["candidate_keys"]), m["eligibility"]), (["RBM-0008"], "pending"))
        gps, = (r for r in s["slots"] if r["slot"] == "gps")
        self.assertIsNone(gps["model_key"])
        self.assertNotIn("existing use continues", gps["reason"])


if __name__ == "__main__":
    if sys.argv[1:2] == ["--inside"]:
        inside(sys.argv[2] == "1", sys.argv[3] == "1")
    else:
        COMPONENT = Path(__file__).resolve().parents[1]
        parser = argparse.ArgumentParser(add_help=False)
        parser.add_argument("--evidence-dir", type=Path)
        args, remaining = parser.parse_known_args()
        EVIDENCE = args.evidence_dir
        if EVIDENCE:
            EVIDENCE.mkdir(parents=True, exist_ok=True)
        unittest.main(argv=[sys.argv[0], *remaining])
