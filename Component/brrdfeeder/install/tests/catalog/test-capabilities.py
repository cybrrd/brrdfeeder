#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Audit the executable catalog, including capability-bearing nested drivers."""
import ast
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import unittest
from unittest.mock import patch

TESTS = Path(__file__).resolve().parents[1]
ROOT = TESTS.parents[3]
sys.path.insert(0, str(TESTS))
from catalog_metadata import CAPABILITIES, ENTRIES, requirements

GPS = ROOT / 'Component/aviary/engine/src/sensor_gps.rs'
WATCHDOG = ROOT / 'Component/aviary/engine/src/watchdog.rs'
LOGGER = TESTS.parent / 'install-log.py'
GENERATOR = ROOT / 'Component/aviary/tools/check-quadlet-cidfile.py'
# Indirect execution (filtered mutations, dynamically loaded modules and native
# workspaces). A text mention in a mocked command is not a launch.
NESTED = {
    'rust-workspace': [GPS, WATCHDOG],
    'run-rust-proofs': [GPS, WATCHDOG],
    'install-log-test-contract': [LOGGER],
    'installer-vcgencmd-test-safety': [LOGGER],
    'simple-uninstall-test-mutations': [TESTS / 'simple-uninstall/test-behavior.py'],
    'gps-hotplug-test-mutations': [TESTS / 'gps-hotplug/test-contract.py'],
    'installer-ux-test-mutations': [TESTS / 'pi-native-p0/test-contract.py'],
    'ble-rfkill-run-proof': [LOGGER, TESTS / 'pi-native-p0/test-gps-hotplug.py'],
    'memory-mutations': [GENERATOR],
    'memory-host-contracts': [GENERATOR],
    'release-real-podman': [ROOT / 'Component/aviary/release-system/podman_test.go'],
}


def implied(path, source):
    found = set()
    if path == GENERATOR:
        found.add('quadlet')
    if path.suffix == '.py':
        for node in ast.walk(ast.parse(source)):
            if isinstance(node, ast.Call):
                name = ast.unparse(node.func)
                if name.endswith(('.openpty', 'pty.fork', 'pty.spawn')) or name == 'openpty':
                    found.add('pty')
                if name in ('os.killpg', 'killpg'):
                    found.add('process-groups')
            if isinstance(node, (ast.List, ast.Tuple, ast.Call)):
                args = node.args if isinstance(node, ast.Call) else node.elts
                if len(args) >= 2 and all(isinstance(x, ast.Constant) for x in args[:2]):
                    if args[0].value in ('podman', 'docker') and args[1].value in ('run', 'create', 'build'):
                        found.add('containers')
    elif path.suffix == '.rs':
        if re.search(r'\bopenpty\s*\(', source):
            found.add('pty')
        if re.search(r'\biface_to_ifindex\(\s*"lo"\s*\)', source):
            found.add('loopback-ifindex')
    elif path.suffix == '.go' and 'exec.Command("podman", argv...)' in source:
        found.add('containers')
    elif path.suffix == '.sh' and re.search(r'(?m)^\s*(?:exec )?(?:podman|docker) (?:run|create|build) ', source):
        found.add('containers')
    return found


def audit(row):
    cmd = row['command']
    if cmd[:2] == ['bash', '-n']:
        return set()
    found = {'containers'} if cmd[0] == 'podman' else set()
    paths = list(NESTED.get(row['name'], []))
    for arg in cmd[1:]:
        path = Path(arg.removeprefix('/repo/'))
        if path.suffix in ('.py', '.sh'):
            path = ROOT / row['cwd'] / path if len(path.parts) == 1 else ROOT / path
            paths.append(path)
    for path in paths:
        found.update(implied(path, path.read_text()))
    return found - set(row['labels'])


class Catalog(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.rows = json.loads(subprocess.check_output(
            [sys.executable, TESTS/'run.py', '--list-json'], text=True))

    def test_catalog_and_source_agree(self):
        names = [row['name'] for row in self.rows]
        self.assertEqual(len(names), len(set(names)))
        self.assertEqual(set(ENTRIES), {n for n in names if not n.startswith('syntax-')})
        for row in self.rows:
            with self.subTest(name=row['name']):
                self.assertFalse(audit(row))

    def test_removed_labels_fail(self):
        for name in ('gps-hotplug-test-contract', 'installer-vcgencmd-test-contract',
                     'uninstall-state-test-mutations', 'memory-mutations', 'rust-workspace'):
            row = next(row for row in self.rows if row['name'] == name)
            self.assertEqual(audit(dict(row, labels=[])), set(row['labels']))
            self.assertTrue(row['labels'])

    def test_new_calls_require_labels(self):
        for source, label in [('import pty; pty.openpty()', 'pty'),
                              ('os.killpg(pid, sig)', 'process-groups'),
                              ("subprocess.run(['podman', 'create', image])", 'containers')]:
            self.assertEqual(implied(Path('new.py'), source), {label})

    def test_invalid_declaration_and_unknown_entry(self):
        with patch.dict(ENTRIES, {'broken': ('safe', ('future',))}):
            with self.assertRaisesRegex(ValueError, 'future'):
                requirements('broken', [])
        with self.assertRaises(KeyError):
            requirements('undeclared', [])

    def test_cli_selection_and_missing_failures(self):
        command = [sys.executable, TESTS/'run.py', '--group', 'containers', '--have', '']
        env = dict(os.environ)
        env.pop('TEST_OS_IMAGE', None)
        result = subprocess.run(command, capture_output=True, env=env, text=True)
        number = sum(r['name'] == 'gps-runtime-start' for r in self.rows)
        self.assertEqual(number, 1)
        count = sum('containers' in r['labels'] and r['name'] != 'uninstall-state-test-mutations'
                    for r in self.rows)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout.count('Missing capabilities: containers'), count)
        result = subprocess.run(command + ['--runnable-only', '--list-json'],
                                capture_output=True, env=env, text=True, check=True)
        self.assertEqual(json.loads(result.stdout), [])
        self.assertIn(f'Excluded {count} entries', result.stderr)
        self.assertEqual(len(result.stderr.splitlines()), count + 1)
        empty = subprocess.run(command + ['--runnable-only'], capture_output=True, env=env, text=True)
        self.assertEqual(empty.returncode, 1)
        self.assertIn('No contracts selected for execution', empty.stderr)
        bad = subprocess.run(command + ['--have', 'future'], capture_output=True, text=True)
        self.assertEqual(bad.returncode, 2)
        self.assertIn('unknown capabilities: future', bad.stderr)


if __name__ == '__main__':
    unittest.main(verbosity=2)
