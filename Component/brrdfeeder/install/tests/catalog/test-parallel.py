#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import threading
import unittest

TESTS = Path(__file__).resolve().parents[1]
ROOT = TESTS.parents[3]
sys.path.insert(0, str(TESTS))
import parallel


class Workers(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)

    def entry(self, name, code, timeout=10, kind='safe'):
        return dict(name=name, command=[sys.executable, '-c', code],
                    root=str(ROOT), cwd=str(ROOT), out=str(self.directory),
                    missing=[], labels=[], kind=kind, timeout=timeout)

    def test_timeout_and_driver_death_reap_detached_grandchildren(self):
        for action, expected in [('time.sleep(30)', 124),
                                 ('os.kill(os.getpid(), signal.SIGKILL)', -signal.SIGKILL)]:
            path = self.directory / str(expected)
            program = ('import os, signal, subprocess, sys, time\n'
                       "p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)'], "
                       'start_new_session=True)\n'
                       f'open({str(path)!r}, "w").write(str(p.pid))\n' + action)
            entry = self.entry('interrupted', program, timeout=2)
            code, output, clean = parallel.execute(entry, dict(os.environ))
            self.assertTrue(clean, output)
            self.assertEqual(code, expected, output)
            self.assertFalse(Path('/proc', path.read_text()).exists())
            print(f'driver={expected} exit={code} descendant_gone=True', flush=True)

    def test_overlap_order_and_exclusive_fence(self):
        second = threading.Event()
        done = []
        entries = [dict(name=n, kind=k) for n, k in [
            ('first','safe'), ('second','own-copy'), ('third','alone'),
            ('uncertain','alone'), ('later','safe'), ('last','alone')]]

        def execute(entry):
            name = entry['name']
            if name == 'first':
                self.assertTrue(second.wait(5))
            done.append(name)
            if name == 'second':
                second.set()
            return 0 if name != 'uncertain' else 1, name, name != 'uncertain'

        results = list(parallel.batches(entries, 2, execute))
        self.assertEqual([e for e, r in results], entries)
        self.assertEqual(done, ['second','first','third','uncertain'])
        self.assertTrue(all('cleanup unverified for uncertain' in r[1] for _, r in results[-2:]))

    def test_own_copy_resources_and_dirty_input(self):
        script = """
import json, os
from pathlib import Path
# A session leader could acquire a fixture PTY as its controlling
# terminal and receive SIGHUP when the master closes.
assert os.getsid(0) != os.getpid(), 'contract driver became a session leader'
print(json.dumps([os.getcwd(), *[os.environ[k] for k in
    ('CARGO_TARGET_DIR', 'TMPDIR', 'GOTMPDIR', 'GOCACHE', 'D44_EVIDENCE_DIR', 'P0_EVIDENCE')]]))
"""
        entry = self.entry('private', script, kind='own-copy')
        code, output, clean = parallel.execute(entry, dict(os.environ, GOTMPDIR=str(ROOT)))
        self.assertTrue(clean, output)
        self.assertEqual(code, 0, output)
        paths = json.loads(output)
        self.assertNotEqual(paths[0], str(ROOT))
        self.assertEqual(len(paths), len(set(paths)))
        self.assertTrue(all(not Path(path).is_relative_to(ROOT) for path in paths))
        self.assertTrue(Path(paths[-1]).is_dir())

    def test_own_copy_from_detached_checkout(self):
        source = self.directory / 'detached'
        config = self.directory / 'empty-config'
        config.touch()
        env = dict(os.environ, GIT_CONFIG_GLOBAL=str(config), GIT_CONFIG_SYSTEM=str(config))
        subprocess.run(['git', 'clone', '--quiet', '--shared', '--no-checkout', ROOT, source],
                       env=env, check=True)
        subprocess.run(['git', 'checkout', '--quiet', '--detach', 'HEAD'], cwd=source,
                       env=env, check=True)
        self.assertEqual(subprocess.run(['git', 'symbolic-ref', '-q', 'HEAD'],
                                        cwd=source, env=env).returncode, 1)
        (source / 'dirty-input').write_text('entry stdout')
        script = ("from pathlib import Path; import sys; "
                  "print(Path('dirty-input').read_text(), flush=True); "
                  "print('entry stderr', file=sys.stderr)")
        entry = self.entry('detached-copy', script, kind='own-copy')
        entry.update(root=str(source), cwd=str(source))
        # Trace checkout setup even on Git versions that emit no branch hint.
        code, output, clean = parallel.execute(entry, dict(env, GIT_TRACE='1'))
        self.assertTrue(clean)
        self.assertEqual(code, 0)
        self.assertEqual(output, 'entry stdout\nentry stderr\n')
        diagnostics = (self.directory / 'detached-copy.worker.log').read_text()
        self.assertIn('git clone', diagnostics)
        self.assertNotIn('entry stderr', diagnostics)

    def test_three_injected_failures_match_serial(self):
        source = self.directory / 'broken'
        parallel.checkout(ROOT, source)
        tests = source / TESTS.relative_to(ROOT)
        names = []
        for name, path in [('single-lockfile', 'public-ci/check-single-lockfile.py'),
                           ('uninstall-writer-paths', 'uninstall-state/check-writers.py'),
                           ('simple-uninstall-test-behavior', 'simple-uninstall/test-behavior.py')]:
            (tests / path).write_text(f"print('injected {name}')\nraise SystemExit(23)\n")
            names.extend(['--entry', name])
        results = []
        for jobs in (1, 2, 4):
            out = self.directory / f'out-{jobs}'
            proc = subprocess.run([sys.executable, tests/'run.py', *names, '--out', out,
                                   '--jobs', str(jobs)], capture_output=True, text=True)
            self.assertEqual(proc.returncode, 1, proc.stdout + proc.stderr)
            rows = json.loads((out/'summary.json').read_text())
            observed = [(r['name'], r['exit'], (out/(r['name']+'.log')).read_text()) for r in rows]
            self.assertEqual([code for _, code, _ in observed], [23, 23, 23])
            results.append(observed)
            print(f'injection jobs={jobs}: ' + ', '.join(f'{n}={c}' for n,c,_ in observed))
        self.assertEqual(results[0], results[1])
        self.assertEqual(results[0], results[2])


if __name__ == '__main__':
    unittest.main(verbosity=2)
