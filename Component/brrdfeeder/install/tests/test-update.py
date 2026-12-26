#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Real signed releases and on-disk switches, with only host effects replaced."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import types
import unittest
from unittest.mock import Mock, patch

import yaml
from runtime_fixture import assemble, runtime


class Update(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.root = Path(tmp.name)
        cls.key = cls.root / "test-key"
        public = cls.root / "test-public.pem"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", cls.key], check=True)
        subprocess.run(["openssl", "pkey", "-in", cls.key, "-pubout", "-out", public], check=True)
        inputs = cls.root / "inputs"
        inputs.mkdir()
        for name in ("brrdfeeder-engine.oci.tar", "brrdhouse.oci.tar", assemble.PACKAGE):
            (inputs / name).write_bytes(name.encode())
        cls.base = cls.root / assemble.VERSION
        assemble.assemble(public, inputs, cls.base)
        cls.script = (cls.base / assemble.INSTALLER).read_text()

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.work = Path(tmp.name)
        self.app = types.ModuleType("installer")
        exec(self.script.split("<<'PYTHON'\n")[1].rsplit("\nPYTHON", 1)[0], vars(self.app))
        self.app.ROOT = self.work / "opt"
        self.app.ETC = self.work / "etc"
        self.app.ETC.mkdir()
        self.app.LOCK = self.work / "update.lock"
        self.current = self.app.ROOT / "current"
        self.app.run = Mock()
        self.app.healthy = Mock(return_value=True)
        self.release(0)
        self.update(0)

    def release(self, number):
        version = f"0.95.{number}"
        path = self.work / version
        path.mkdir()
        doc = json.loads((self.base / "manifest.json").read_bytes())
        doc["version"] = version
        hashes = {}
        for name in doc["sha256"]:
            dest = name.replace(assemble.VERSION, version)
            raw = (self.base / name).read_bytes()
            if name == assemble.INSTALLER:
                raw = raw.replace(assemble.VERSION.encode(), version.encode())
            (path / dest).write_bytes(raw)
            hashes[dest] = self.app.hashlib.sha256(raw).hexdigest()
        doc["sha256"] = hashes
        (path / "manifest.json").write_text(json.dumps(doc))
        subprocess.run(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", self.key,
                        "-in", path / "manifest.json", "-out", path / "manifest.sig"], check=True)
        return path

    def update(self, number, requested=None):
        self.app.install("latest", self.work / f"0.95.{number}", requested)

    def test_install_and_update(self):
        self.release(1)
        self.update(1)
        self.assertEqual(self.current.resolve().name, "0.95.1")
        self.assertIn("0.95.1", subprocess.check_output([self.current / assemble.INSTALLER, "--version"], text=True))
        self.assertEqual(sum("provision.sh" in str(call) for call in self.app.run.call_args_list), 1)
        self.assertTrue((self.current / "runtime/brrdfeeder-update.timer").is_file())

    def test_bad_signature_before_host_changes(self):
        path = self.release(1)
        (path / "manifest.json").write_bytes(b"{}")
        self.app.run.reset_mock()
        with self.assertRaisesRegex(ValueError, "bad release signature"):
            self.update(1)
        self.app.run.assert_not_called()
        self.assertEqual(self.current.resolve().name, "0.95.0")

    def test_wrong_hash_each_artifact(self):
        path = self.release(1)
        for name in json.loads((path / "manifest.json").read_bytes())["sha256"]:
            with self.subTest(name=name):
                raw = (path / name).read_bytes()
                (path / name).write_bytes(b"corrupt")
                self.app.run.reset_mock()
                with self.assertRaisesRegex(ValueError, "wrong SHA-256"):
                    self.update(1)
                self.app.run.assert_not_called()
                self.assertEqual(self.current.resolve().name, "0.95.0")
                (path / name).write_bytes(raw)

    def test_failed_health_restores_services_and_link(self):
        self.release(1)
        self.app.healthy.side_effect = [False, True]
        self.app.run.reset_mock()
        with self.assertRaisesRegex(RuntimeError, "health check failed"):
            self.update(1)
        self.assertEqual(self.current.resolve().name, "0.95.0")
        activations = [c.args[2] for c in self.app.run.call_args_list if "activate.sh" in str(c)]
        self.assertEqual(activations, ["0.95.1", "0.95.0"])
        self.assertEqual(self.app.healthy.call_count, 3)

    def test_no_automatic_downgrade(self):
        self.release(10)
        self.release(2)
        self.update(10)
        self.update(2)
        self.assertEqual(self.current.resolve().name, "0.95.10")
        with self.assertRaisesRegex(ValueError, "does not match"):
            self.update(2, "0.95.1")
        self.update(2, "0.95.2")
        self.assertEqual(self.current.resolve().name, "0.95.2")

    def test_retention(self):
        with patch.object(subprocess, "run", wraps=subprocess.run) as commands:
            real = commands._mock_wraps
            commands.side_effect = lambda args, **kw: None if args[0] == "podman" else real(args, **kw)
            for n in range(1, 5):
                self.release(n)
                self.update(n)
        self.assertEqual(sorted(p.name for p in self.current.resolve().parent.iterdir()),
                         ["0.95.2", "0.95.3", "0.95.4"])

    def command(self, *args):
        with patch.object(self.app.os, "geteuid", return_value=0), \
             patch.object(self.app.platform, "machine", return_value="aarch64"):
            self.app.main("brrdfeeder", ["update", *args])

    def test_channel_switch_and_daily_off(self):
        self.release(1)
        self.release(2)
        routes = []
        original = self.app.download

        def simulate(source, name, directory, limit):
            routes.append(source)
            number = 1 if source.endswith(("/stable", "/v0.95.1")) else 2
            return original(self.work / f"0.95.{number}", name, directory, limit)

        self.app.download = simulate
        self.command("--channel", "stable")
        self.assertTrue(routes[0].endswith("/download/stable"))
        self.assertEqual(self.current.resolve().name, "0.95.1")
        routes.clear()
        self.command("--daily")
        self.assertTrue(routes[0].endswith("/download/stable"))
        routes.clear()
        self.command("--channel", "latest")
        self.assertTrue(routes[0].endswith("/latest/download"))
        self.assertEqual(self.current.resolve().name, "0.95.2")
        routes.clear()
        (self.app.ETC / "updates.json").write_text('{"channel":"latest","daily":false}')
        self.command("--daily")
        self.assertFalse(routes)

    def test_provision_local_identity_and_preserve_config(self):
        template = runtime()["provision.sh"].split("<<'PY'\n")[1].split("\nPY")[0]
        path = self.work / "config.yaml"
        # Run the shipped renderer with only the host destination redirected.
        source = template.replace('"/etc/brrdfeeder/config.yaml"', repr(str(path)))
        source = source.replace("os.fchown(f.fileno(), 0,", "os.fchown(f.fileno(), os.getuid(),")
        def render(interface=""):
            subprocess.run(["python3", "-I", "-", interface, str(os.getgid())],
                           input=source, text=True, cwd=self.current / "runtime", check=True)
            return yaml.safe_load(path.read_bytes())
        first = render()
        self.assertFalse(first["backhaul"]["upload"])
        self.assertFalse(first["sensors"]["gps"]["required"])
        self.assertNotIn("location", first["node"])
        self.assertEqual(first["capture"]["adapter_usb_id"], "auto")
        self.assertRegex(first["node"]["id"], "^local-[0-9a-f]{32}$")
        self.assertEqual(render(), first)
        original = b"backhaul:\n  upload: true\n"
        path.write_bytes(original)
        render()
        self.assertEqual(path.read_bytes(), original)
        path.unlink()
        second = render("wlan2")
        self.assertNotEqual(first["node"]["id"], second["node"]["id"])
        self.assertEqual(second["capture"]["interface"], "wlan2")
        self.assertNotIn("adapter_usb_id", second["capture"])

    KEPT = ("etc/brrdfeeder/config.yaml", "etc/brrdfeeder/secrets/unit.creds",
            "var/lib/brrdfeeder/g2/g2-1.jsonl", "var/lib/brrdfeeder-memory/log")

    def host(self):
        """The shipped activate.sh, run on a private root with only its host commands replaced."""
        host = self.app.HOST = self.work / "host"
        for name in ("usr/local/bin", "usr/local/libexec", "etc/udev/rules.d", "etc/systemd/system",
                     "etc/containers/systemd"):
            (host / name).mkdir(parents=True)
            (host / name / "someone-elses").write_text("stays")
        for name in (*self.KEPT, "run/brrdfeeder-gps/state.json", "run/brrdfeeder-memory/now"):
            (host / name).parent.mkdir(parents=True, exist_ok=True)
            (host / name).write_text("data")
        tools = self.work / "tools"
        tools.mkdir()
        for name, does in {"dpkg": "", "udevadm": "", "systemctl": f"echo $* >> {self.work}/systemctl", "id": "echo 990", "getent": "echo dialout:x:20:"}.items():
            (tools / name).write_text("#!/bin/sh\n" + does + "\n")
            (tools / name).chmod(0o755)
        script = runtime()["activate.sh"]
        for name in ("/etc/", "/usr/local/"):
            script = script.replace(name, str(host) + name)
        script = script.replace("/opt/brrdfeeder", str(self.app.ROOT))
        subprocess.run(["bash", "-s", "0.95.0", "latest"], input=script, text=True, check=True,
                       env={**os.environ, "PATH": str(tools) + ":" + os.environ["PATH"]})
        # brrd-hostd too: its package does not enable it again after an uninstall.
        self.assertIn("enable brrd-hostd.service", (self.work / "systemctl").read_text().splitlines())
        self.assertTrue((host / self.app.BLUETOOTH).is_file())
        self.assertTrue((host / "usr/local/bin/brrdfeeder").is_symlink())
        self.app.run.reset_mock()
        return host

    def uninstall(self, *args, active=(), account=True):
        self.log = []
        def host_command(command, **_):
            self.log.append(" ".join(map(str, command)))
            return Mock(returncode=0 if command[1] == "is-active" and command[-1] in active else 3)
        self.app.run.side_effect = self.app.run.side_effect or (
            lambda *command, **_: self.log.append(" ".join(map(str, command))))
        users = [types.SimpleNamespace(pw_name=n) for n in ("root", *(["brrdfeeder"] if account else []))]
        with patch.object(self.app.os, "geteuid", return_value=0), \
             patch.object(self.app.platform, "machine", return_value="aarch64"), \
             patch.object(self.app.pwd, "getpwall", return_value=users), \
             patch.object(self.app.subprocess, "run", side_effect=host_command):
            self.app.main("brrdfeeder", ["uninstall", *args])

    def files(self, host):
        return {str(p.relative_to(host)) for p in host.rglob("*") if not p.is_dir() or p.is_symlink()}

    OTHERS = {name + "/someone-elses" for name in ("usr/local/bin", "usr/local/libexec", "etc/udev/rules.d",
                                                   "etc/systemd/system", "etc/containers/systemd")}

    def test_uninstall_keeps_data_and_installs_again(self):
        host = self.host()
        self.uninstall()
        self.assertEqual(self.files(host), {*self.OTHERS, *self.KEPT})
        self.assertFalse(self.app.ROOT.exists())
        self.assertIn("dpkg --remove brrdhostutils", self.log)
        self.assertIn("podman rmi localhost/brrdfeeder-engine:0.95.0", self.log)
        self.assertNotIn("userdel brrdfeeder", self.log)
        # Bluetooth goes back after the engine and the timer that takes it have stopped.
        back = next(i for i, c in enumerate(self.log) if c.endswith("brrdfeeder-bluetooth restore"))
        for before in ("disable --now brrdfeeder-ble-takeover.timer", "stop brrdfeeder-engine.service",
                       "stop brrdfeeder-ble-takeover.service"):
            self.assertLess(self.log.index("systemctl " + before), back)
        self.uninstall()  # Once more changes nothing.
        self.assertEqual(self.files(host), {*self.OTHERS, *self.KEPT})
        self.app.run.side_effect = None
        self.update(0)
        self.assertEqual(self.current.resolve().name, "0.95.0")

    def test_purge_deletes_data(self):
        host = self.host()
        self.uninstall("--purge")
        self.assertEqual(self.files(host), self.OTHERS)
        self.assertIn("dpkg --purge brrdhostutils", self.log)
        self.assertIn("userdel brrdfeeder", self.log)

    def test_purge_after_uninstall(self):
        host = self.host()
        self.uninstall()
        self.uninstall("--purge", account=False)
        self.assertEqual(self.files(host), self.OTHERS)
        self.assertNotIn("userdel brrdfeeder", self.log)

    def test_uninstall_stops_before_deleting(self):
        host = self.host()
        before = self.files(host) - {self.app.RULES}
        with self.assertRaisesRegex(RuntimeError, "did not stop"):
            self.uninstall("--purge", active=("brrdfeeder-engine.service",))
        self.assertEqual(self.files(host), before)

        def refuse(*command, **_):
            if command[-1] == "restore":
                raise subprocess.CalledProcessError(1, command)
        self.app.run.side_effect = refuse
        with self.assertRaises(subprocess.CalledProcessError):
            self.uninstall("--purge")
        self.assertEqual(self.files(host), before)
        self.app.run.side_effect = None
        self.uninstall("--purge")
        self.assertEqual(self.files(host), self.OTHERS)

    def test_uninstall_leaves_an_older_installation(self):
        host = self.host()
        self.app.shutil.rmtree(self.app.ROOT)
        before = self.files(host)
        with self.assertRaisesRegex(RuntimeError, "not installed by this installer"):
            self.uninstall("--purge")
        self.assertEqual((self.files(host), self.log), (before, []))

    def test_purge_goes_with_uninstall_only(self):
        with patch("sys.stderr"), self.assertRaises(SystemExit):
            self.command("--purge")


if __name__ == "__main__":
    unittest.main(verbosity=2)
