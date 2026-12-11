# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Read a real observer's verified and refused USB observations through both utilities."""
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import runpy
import select
import sqlite3
import subprocess
import sys
import tempfile
import unittest

from terminal_check import PtyCase, Screen


COMPONENT = Path(__file__).resolve().parents[3]


class ObserverStore(PtyCase):
    def test_shared_bridge(self):
        # The A4 harness installs this run's public key in a disposable source
        # copy. Its normal build path consumes the key and its target is private.
        a4 = runpy.run_path(str(COMPONENT / 'tools/test-observer-catalogue.py'),
                            init_globals={'COMPONENT': COMPONENT})
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            key = root / 'test-key'
            a4['openssl']('genpkey', '-algorithm', 'ED25519', '-out', key)
            public = a4['openssl']('pkey', '-in', key, '-pubout', '-outform', 'DER')
            with a4['scratch'](os.environ.get('CARGO_TARGET_DIR') or '/var/tmp') as target:
                observer = a4['stage_binary'](root, public[-32:], target)
                catalogue = root / 'catalogue'
                subprocess.run([sys.executable, COMPONENT / 'tools/sign-catalogue.py',
                                key, COMPONENT / 'catalogue-src', catalogue], check=True)
                digest = hashlib.sha256((catalogue / 'catalogue.json').read_bytes()).hexdigest()
                bridge = root / 'sys/bus/usb/devices/1-2'
                bridge.mkdir(parents=True)
                for attr, value in [('busnum', '1'), ('devnum', '2'), ('idVendor', '10c4'), ('idProduct', 'ea60')]:
                    (bridge / attr).write_text(value + '\n')
                for verified in (True, False):
                    with self.subTest(verified=verified):
                        if not verified:
                            (catalogue / 'catalogue.json.sig').unlink()
                        state = root / ('verified' if verified else 'refused')
                        state.mkdir()
                        self.observe(observer, root / 'sys', state, catalogue)
                        self.check_store(state / 'unit.db', digest if verified else None)

    def observe(self, observer, sysfs, state, catalogue):
        subprocess.run([
            'bwrap', '--die-with-parent', '--unshare-all', '--clearenv', '--setenv', 'PATH', '/usr/bin',
            '--ro-bind', '/usr', '/usr', '--symlink', 'usr/bin', '/bin', '--symlink', 'usr/lib', '/lib',
            '--symlink', 'usr/lib64', '/lib64', '--proc', '/proc', '--dev', '/dev',
            '--ro-bind', sysfs, '/sys', '--bind', state, '/state',
            '--tmpfs', '/usr/share', '--ro-bind', catalogue, '/usr/share/brrdhostutils/catalogue',
            '--ro-bind', observer, '/observer', '--', '/usr/bin/timeout', '--preserve-status',
            '--kill-after=2', '3', '/observer', '/state/unit.db',
        ], check=True, timeout=10)

    def check_store(self, store, digest):
        descriptor = 'USB 001/002 10c4:ea60'
        with closing(sqlite3.connect(f'{store.as_uri()}?mode=ro', uri=True)) as db:
            (attachment, keys, eligibility, details), = db.execute(
                'SELECT attachment,candidate_keys,eligibility,details FROM devices')
            self.assertEqual((json.loads(keys), eligibility),
                             (['RBM-0008'], 'pending') if digest else ([], 'unassigned'))
            self.assertEqual(json.loads(details)['descriptor'], descriptor)
            models = db.execute('SELECT attachment,catalogue_digest,candidate_keys,match_inputs,'
                                'eligibility,profile_revision,preference_rank FROM model_evidence').fetchall()
            activations = [json.loads(payload)['detail']['catalogue_digest'] for payload, in
                           db.execute("SELECT payload FROM events WHERE kind='catalogue_activated'")]
            self.assertEqual(activations, [digest] if digest else [])
            if digest:
                (device, active, candidates, inputs, eligible, profile, rank), = models
                self.assertEqual((device, active, json.loads(candidates), eligible, profile, rank),
                                 (attachment, digest, ['RBM-0008'], 'pending', None, None))
                self.assertEqual(json.loads(inputs), {'bus': 'usb', 'vendor_id': '10c4', 'product_id': 'ea60'})
            else:
                self.assertEqual(models, [])
            (revision, stream, lifecycle), = db.execute('SELECT head_rev,stream_gen,lifecycle FROM history_window')
            self.assertEqual(lifecycle, 'stopped')

        env = {'BRRD_STATE_DB': str(store)}
        cli = subprocess.run([brrdctl, 'unit'], env={**os.environ, **env}, capture_output=True,
                             text=True, check=True, timeout=5).stdout.splitlines()
        header = f'Unit state as of revision {revision} (stream {stream})'
        master, _, _, process = self.launch([config], env)
        screen = Screen()
        self.wait_for(master, screen, lambda rows: rows[2] == 'Status')
        os.write(master, b'\x1b[B\r')
        def settled(predicate):
            self.wait_for(master, screen, predicate)
            # The terminal redraw can span multiple PTY reads.
            while select.select([master], [], [], 0.03)[0]:
                screen.feed(os.read(master, 65536))
            return screen.lines()

        frame = settled(lambda rows: header in rows)
        visible = frame[4:-1]
        for _ in range(sum(1 + len(line) // 80 for line in cli)):
            if any(row.startswith('History r') for row in visible):
                break
            os.write(master, b'\x1b[B')
            frame = settled(lambda rows: rows != frame)
            visible.append(frame[-2])
        self.assertTrue(any(row.startswith('History r') for row in visible))
        os.write(master, b'q')
        self.read_until(master, b'\x1b[?1049l')
        self.assertEqual(process.wait(timeout=3), 0)
        for rows in (cli, visible):
            self.assertIn(header, rows)
            self.assertIn('Catalogue: ' + (digest or 'no verified catalogue'), rows)
            candidate_line = ('  Candidates: RBM-0008 | eligibility: Pending' if digest else
                              '  Candidates: (none) | eligibility: Unassigned')
            first = rows.index(candidate_line)
            self.assertEqual(rows[first:first+2], [candidate_line, '  descriptor: ' + descriptor])
            if digest:
                model = rows.index(f'Model evidence for attachment {attachment}: RBM-0008 (Pending)')
                self.assertEqual(rows[model+1], '  Unconfirmed RBM-0008 candidate')
                self.assertEqual(rows.count('  Unconfirmed RBM-0008 candidate'), 1)
            else:
                self.assertFalse(any('RBM-' in line or 'Model evidence for attachment' in line for line in rows))
        print(f'{header}; models={len(models)}; catalogue={digest or "unverified"}; both displays agree')


if __name__ == '__main__':
    cargo, brrdctl = sys.argv[1:]
    build = subprocess.run([cargo, 'build', '--offline', '--locked', '-p', 'brrd-config',
                            '--bins', '--message-format=json'], check=True, capture_output=True, text=True)
    config, = [msg['executable'] for msg in map(json.loads, build.stdout.splitlines()) if msg.get('executable')]
    unittest.main(argv=[sys.argv[0]])
