# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Read one real observer's committed USB inventory through both utilities."""
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

from terminal_check import PtyCase, Screen


class ObserverStore(PtyCase):
    def test_shared_bridge(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            bridge = root / 'sys/bus/usb/devices/1-2'
            bridge.mkdir(parents=True)
            for key, value in (('busnum', '1'), ('devnum', '2'), ('idVendor', '10c4'), ('idProduct', 'ea60')):
                (bridge / key).write_text(value + '\n')
            state = root / 'state'
            state.mkdir()
            # Only the observer can populate the store. There is no engine report,
            # catalogue, receiver stream or host systemd socket in this namespace.
            subprocess.run([
                'bwrap', '--die-with-parent', '--unshare-all', '--clearenv', '--setenv', 'PATH', '/usr/bin',
                '--ro-bind', '/usr', '/usr', '--symlink', 'usr/bin', '/bin', '--symlink', 'usr/lib', '/lib',
                '--symlink', 'usr/lib64', '/lib64', '--proc', '/proc', '--dev', '/dev',
                '--ro-bind', root / 'sys', '/sys', '--bind', state, '/state',
                '--ro-bind', hostd, '/observer', '--', '/usr/bin/timeout', '--preserve-status',
                '--kill-after=2', '3', '/observer', '/state/unit.db',
            ], check=True, timeout=10)
            store = state / 'unit.db'
            with closing(sqlite3.connect(f'{store.as_uri()}?mode=ro', uri=True)) as db:
                (keys, eligibility, details), = db.execute('SELECT candidate_keys, eligibility, details FROM devices')
                self.assertEqual((json.loads(keys), eligibility), (['RBM-0008'], 'pending'))
                self.assertEqual(json.loads(details)['descriptor'], 'USB 001/002 10c4:ea60')
                self.assertEqual(db.execute('SELECT count(*) FROM model_evidence').fetchone(), (0,))
                (revision, stream, lifecycle), = db.execute('SELECT head_rev, stream_gen, lifecycle FROM history_window')
                self.assertEqual(lifecycle, 'stopped')

            header = f'Unit state as of revision {revision} (stream {stream})'
            fields = ['  Candidates: RBM-0008 | eligibility: Pending',
                      '  Unconfirmed RBM-0008 candidate',
                      '  descriptor: USB 001/002 10c4:ea60']
            env = {'BRRD_STATE_DB': str(store)}
            cli = subprocess.run([brrdctl, 'unit'], env={**os.environ, **env}, capture_output=True,
                                 text=True, check=True, timeout=5).stdout.splitlines()
            self.assertIn(header, cli)
            self.assertEqual(cli.count(fields[1]), 1)
            first = cli.index(fields[0])
            self.assertEqual(cli[first:first + len(fields)], fields)

            master, _, _, process = self.launch([config], env)
            screen = Screen()
            self.wait_for(master, screen, lambda rows: rows[2] == 'Status')
            os.write(master, b'\x1b[B\r')
            lines = self.wait_for(master, screen, lambda rows: header in rows)
            # Scroll the pinned page until the descriptor is visible, reading each
            # redraw before moving again so even a short final viewport is checked.
            for _ in range(sum(1 + len(line) // 80 for line in cli)):
                if fields[-1] in lines:
                    break
                os.write(master, b'\x1b[B')
                lines = self.wait_for(master, screen, lambda rows: rows != lines)
            self.assertIn(fields[-1], lines)
            first = lines.index(fields[-1]) + 1 - len(fields)
            self.assertEqual(lines[first:first + len(fields)], fields)
            os.write(master, b'q')
            self.read_until(master, b'\x1b[?1049l')
            self.assertEqual(process.wait(timeout=3), 0)
            print(f'{header}; devices=1, model_evidence=0; CLI and PTY both showed:', *fields, sep='\n')


if __name__ == '__main__':
    cargo, brrdctl = sys.argv[1:]
    build = subprocess.run([cargo, 'build', '--offline', '--locked', '-p', 'brrd-hostd', '-p', 'brrd-config',
                            '--bins', '--message-format=json'], check=True, capture_output=True, text=True)
    binaries = {msg['target']['name']: msg['executable'] for msg in map(json.loads, build.stdout.splitlines())
                if msg.get('executable')}
    hostd, config = binaries['brrd-hostd'], binaries['brrd-config']
    unittest.main(argv=[sys.argv[0]])
