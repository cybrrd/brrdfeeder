# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Read the same writer-built store through the CLI and a real terminal."""
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import unittest

from terminal_check import PtyCase, Screen


def boot_ms():
    return time.clock_gettime_ns(time.CLOCK_BOOTTIME) // 1_000_000


class UnitStore(PtyCase):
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
        env = {'BRRD_STATE_DB': store}
        start = boot_ms()
        cli = subprocess.run([brrdctl, 'unit'], env={**os.environ, **env},
                             check=True, capture_output=True, text=True, timeout=5)
        lines = cli.stdout.splitlines()
        read_ms = self.check_read(lines, start, boot_ms())
        self.assertIn(f'  Sample UTC ms: 1000500 | sample age {(read_ms - 500) // 1000} s', lines)

        # Cargo exposes only this package's binaries to the Rust integration
        # test. Ask it for the sibling binary even on a clean package-only run.
        build = subprocess.run([cargo, 'build', '--offline', '--locked', '-p', 'brrd-config', '--bin', 'brrd-config',
                                '--message-format=json'], check=True, stdout=subprocess.PIPE, text=True)
        artifacts = map(json.loads, build.stdout.splitlines())
        config, = [msg['executable'] for msg in artifacts
                   if msg.get('executable') and msg['target']['name'] == 'brrd-config']
        master, _, _, process = self.launch([config], env)
        screen = Screen()
        self.wait_for(master, screen, lambda rows: rows[2] == 'Status')
        start = boot_ms()
        os.write(master, b'\x1b[B\r')
        lines = self.wait_for(master, screen, lambda rows: 'Orderly stop at 2000 ms on writer boot' in rows)
        self.check_read(lines, start, boot_ms())
        os.write(master, b'q')
        self.assertEqual(process.wait(timeout=3), 0)


if __name__ == '__main__':
    cargo, brrdctl, store = sys.argv[1:]
    unittest.main(argv=[sys.argv[0]])
