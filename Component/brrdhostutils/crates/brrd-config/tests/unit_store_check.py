# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Read the same writer-built store through the CLI and a real terminal."""
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import tempfile
import time
import unittest

from terminal_check import PtyCase, Screen


def boot_ms():
    return time.clock_gettime_ns(time.CLOCK_BOOTTIME) // 1_000_000


BINARY_TIMEOUT_S = 5


class UnitStore(PtyCase):
    @classmethod
    def setUpClass(cls):
        # Cargo exposes only this package's binaries to the Rust integration
        # test. Ask it for the sibling binary even on a clean package-only run.
        build = subprocess.run([cargo, 'build', '--offline', '--locked', '-p', 'brrd-config', '--bin', 'brrd-config',
                                '--message-format=json'], check=True, stdout=subprocess.PIPE, text=True)
        artifacts = map(json.loads, build.stdout.splitlines())
        cls.config, = [msg['executable'] for msg in artifacts
                   if msg.get('executable') and msg['target']['name'] == 'brrd-config']

    def check_read(self, lines, start, end):
        self.assertTrue(any(line.startswith('Unit state as of revision 3 (stream ') for line in lines))
        self.assertIn('Writer: Stopped | stored Stopped | incarnation local-test', lines)
        boot = Path('/proc/sys/kernel/random/boot_id').read_text().strip()
        pattern = re.compile(r'Read at (\d+) ms on boot ' + re.escape(boot))
        stamp = next((match for line in lines if (match := pattern.fullmatch(line))), None)
        self.assertIsNotNone(stamp, lines)
        read_ms = int(stamp[1])
        self.assertLessEqual(start, read_ms)
        self.assertLessEqual(read_ms, end)
        return read_ms

    def test_local_store(self):
        # The WAL and SHM live beside the symlink target.
        alias = Path(store).with_name('linked.db')
        alias.symlink_to(Path(store).name)
        env = {'BRRD_STATE_DB': str(alias)}
        start = boot_ms()
        cli = subprocess.run([brrdctl, 'unit'], env={**os.environ, **env},
                             check=True, capture_output=True, text=True, timeout=5)
        lines = cli.stdout.splitlines()
        self.check_read(lines, start, boot_ms())
        # This stopped fixture has no live UTC witness with a deadline.
        self.assertIn('  Sample UTC ms: 1000500 | sample age unknown', lines)

        master, _, _, process = self.launch([self.config], env)
        screen = Screen()
        self.wait_for(master, screen, lambda rows: rows[2] == 'Status')
        start = boot_ms()
        os.write(master, b'\x1b[B\r')
        lines = self.wait_for(master, screen, lambda rows: 'Orderly stop at 2000 ms on writer boot' in rows)
        self.check_read(lines, start, boot_ms())
        os.write(master, b'q')
        self.assertEqual(process.wait(timeout=3), 0)

    def test_nonregular_paths(self):
        with tempfile.TemporaryDirectory() as directory, socket.socket(socket.AF_UNIX) as sock:
            root = Path(directory)
            os.mkfifo(root / 'pipe')
            # A second read end lets a real write-only descriptor stay open and silent.
            os.mkfifo(root / 'held')
            with open(os.open(root / 'held', os.O_RDONLY | os.O_NONBLOCK), 'rb'), open(root / 'held', 'wb'):
                sock.bind(str(root / 'socket'))
                (root / 'dir').mkdir()
                (root / 'missing').symlink_to('absent')
                cases = {
                    'pipe': 'the store path is not a regular file',
                    'held': 'the store path is not a regular file',
                    'socket': 'the store path is not a regular file',
                    'dir': 'the store path is a directory',
                    '/dev/null': 'the store path is not a regular file',
                    'missing': None,
                }
                for target in ('pipe', 'held', 'socket', 'dir', '/dev/null'):
                    alias = 'ln-' + Path(target).name
                    (root / alias).symlink_to(target)
                    cases[alias] = cases[target]
                for path, reason in cases.items():
                    absent = reason is None
                    expected = ['Unit state: Store absent (observer has never run here)' if absent else
                                f'Unit state: Unavailable ({path}): {reason}', 'Last writer witness: unknown']
                    # Relative names fit on the 80-column terminal screen.
                    env = dict(os.environ, BRRD_STATE_DB=path)
                    with self.subTest(path=path, display='CLI'):
                        result = subprocess.run([brrdctl, 'unit'], cwd=root, env=env, timeout=BINARY_TIMEOUT_S,
                                                capture_output=True, text=True)
                        self.assertEqual(result.returncode, 0 if absent else 3)
                        self.assertEqual((result.stdout if absent else result.stderr).splitlines(), expected)
                        self.assertEqual(result.stderr if absent else result.stdout, '')
                    with self.subTest(path=path, display='terminal'):
                        master, _, _, process = self.launch([self.config], {'BRRD_STATE_DB': path}, cwd=root)
                        screen = Screen()
                        self.wait_for(master, screen, lambda rows: rows[2] == 'Status')
                        os.write(master, b'\x1b[B\r')
                        self.wait_for(master, screen, lambda rows: rows[4:6] == expected, timeout=BINARY_TIMEOUT_S)
                        os.write(master, b'q')
                        self.assertEqual(process.wait(timeout=BINARY_TIMEOUT_S), 0)


if __name__ == '__main__':
    cargo, brrdctl, store = sys.argv[1:]
    unittest.main(argv=[sys.argv[0]])
