# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Exercise terminal lifecycle against a real pseudo-terminal, without a shell."""
import fcntl
import os
from pathlib import Path
import pty
import re
import select
import signal
import struct
import subprocess
import sys
import termios
import time
import unittest

BINARY = sys.argv.pop(1)
IDLE_WINDOW_S = 1.25
EXIT_DEADLINE_S = 1.0
CPU_BUDGET_S = 0.10


def cpu_seconds(pid):
    # utime and stime, counted for all threads. Read before reaping.
    fields = Path(f'/proc/{pid}/stat').read_text().rsplit(') ', 1)[1].split()
    return (int(fields[11]) + int(fields[12])) / os.sysconf('SC_CLK_TCK')

class Screen:
    def __init__(self):
        self.cells = [[' '] * 80 for _ in range(24)]
        self.row = self.col = 0
        self.pending = ''

    def feed(self, data):
        self.pending += data.decode('utf-8', errors='replace')
        while self.pending:
            if self.pending.startswith('\x1b'):
                match = re.match(r'\x1b\[([0-9;?]*)([A-Za-z~])', self.pending)
                if not match:
                    return
                params, code = match.groups()
                if code in ('H', 'f'):
                    coords = [int(v or '1') for v in params.split(';')]
                    self.row = coords[0] - 1
                    self.col = (coords[1] if len(coords) > 1 else 1) - 1
                elif code == 'J' and params == '2':
                    self.cells = [[' '] * 80 for _ in range(24)]
                self.pending = self.pending[match.end():]
                continue
            char, self.pending = self.pending[0], self.pending[1:]
            if char == '\r':
                self.col = 0
            elif char == '\n':
                self.row += 1
            elif char.isprintable():
                if 0 <= self.row < 24 and 0 <= self.col < 80:
                    self.cells[self.row][self.col] = char
                self.col += 1

    def lines(self):
        return [''.join(row).rstrip() for row in self.cells]

class TerminalTests(unittest.TestCase):
    def launch(self, args=None, env=None, *, new_session=False):
        master_fd, slave = pty.openpty()
        master = os.fdopen(master_fd, 'r+b', buffering=0)
        self.addCleanup(master.close)
        self.addCleanup(os.close, slave)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 24, 80, 0, 0))
        before = termios.tcgetattr(slave)
        process = subprocess.Popen(args or [BINARY], stdin=slave, stdout=slave, stderr=slave,
                                   start_new_session=new_session,
                                   env=dict(os.environ, TERM='xterm', **(env or {})))
        def stop():
            if process.poll() is None:
                process.kill()
            process.wait(timeout=3)
        self.addCleanup(stop)
        return master, slave, before, process

    def read_until(self, master, needle, timeout=3):
        output = b''
        deadline = time.monotonic() + timeout
        while needle not in output and time.monotonic() < deadline:
            if select.select([master], [], [], 0.05)[0]:
                output += master.read(65536)
        self.assertIn(needle, output)
        return output

    def test_terminal_disconnect(self):
        self.check_disconnect(after_tick=False)

    def test_terminal_disconnect_after_tick(self):
        self.check_disconnect(after_tick=True)

    def check_disconnect(self, *, after_tick):
        master, _, _, process = self.launch(new_session=True)
        self.read_until(master, b'Up/Down')
        if after_tick:
            time.sleep(IDLE_WINDOW_S)
        cpu_before = cpu_seconds(process.pid)
        start = time.monotonic()
        master.close()
        while time.monotonic() - start < EXIT_DEADLINE_S:
            status = os.waitid(os.P_PID, process.pid, os.WEXITED | os.WNOHANG | os.WNOWAIT)
            if status is not None:
                break
            time.sleep(0.005)
        elapsed = time.monotonic() - start
        cpu = cpu_seconds(process.pid) - cpu_before
        self.assertIsNotNone(status, f'alive after {elapsed:.3f}s; used {cpu:.3f}s CPU')
        self.assertLessEqual(elapsed, EXIT_DEADLINE_S)
        self.assertLessEqual(cpu, CPU_BUDGET_S)
        self.assertEqual(process.wait(timeout=1), 3)
        print(f'closed PTY: exit 3 in {elapsed:.3f}s, CPU {cpu:.3f}s', file=sys.stderr)

    def test_open_terminal_idle_and_resize(self):
        master, slave, before, process = self.launch(new_session=True)
        self.read_until(master, b'Up/Down')
        cpu_before = cpu_seconds(process.pid)
        time.sleep(IDLE_WINDOW_S)
        self.assertIsNone(process.poll())
        cpu = cpu_seconds(process.pid) - cpu_before
        self.assertLessEqual(cpu, CPU_BUDGET_S)
        termios.tcflow(slave, termios.TCOOFF)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 30, 90, 0, 0))
        process.send_signal(signal.SIGWINCH)
        time.sleep(0.15)
        self.assertIsNone(process.poll())
        termios.tcflow(slave, termios.TCOON)
        self.read_until(master, b'\x1b[30;1H')
        master.write(b'q')
        self.assertEqual(process.wait(timeout=3), 0)
        self.assertEqual(termios.tcgetattr(slave), before)
        print(f'open PTY: alive for {IDLE_WINDOW_S:.3f}s, CPU {cpu:.3f}s, resized and quit',
              file=sys.stderr)

    def test_hangup_signal(self):
        master, _, _, process = self.launch(new_session=True)
        self.read_until(master, b'Up/Down')
        process.send_signal(signal.SIGHUP)
        self.assertEqual(process.wait(timeout=EXIT_DEADLINE_S), -signal.SIGHUP)

    def test_pty_exit_keys(self):
        for key in [b'0', b'q', b'\x03']:
            for page in [False, True]:
                with self.subTest(key=key, page=page):
                    master, slave, before, process = self.launch()
                    self.read_until(master, b'\x1b[?1049h')
                    if page:
                        master.write(b'\r')
                        self.read_until(master, b'Esc/Left back')
                    master.write(key)
                    output = self.read_until(master, b'\x1b[?1049l')
                    self.assertIn(b'\x1b[?25h', output)
                    self.assertEqual(process.wait(timeout=3), 0)
                    self.assertEqual(termios.tcgetattr(slave), before)

    def test_tick_redraw(self):
        master, _, _, process = self.launch()
        self.read_until(master, b'\x1b[?25l')
        while select.select([master], [], [], 0.2)[0]:
            master.read(65536)
        started = time.monotonic()
        self.read_until(master, b'\x1b[?25l', timeout=2)
        self.assertGreater(time.monotonic() - started, 0.5)
        self.assertIsNone(process.poll())
        master.write(b'q')
        self.assertEqual(process.wait(timeout=3), 0)

    def test_pty_live_page(self):
        self.assertNotEqual(os.geteuid(), 0)
        master, _, _, process = self.launch()
        screen = Screen()
        def wait_for(predicate, timeout=2):
            deadline = time.monotonic() + timeout
            while time.monotonic() < deadline:
                if select.select([master], [], [], 0.02)[0]:
                    screen.feed(master.read(65536))
                if predicate(screen.lines()):
                    return screen.lines()
            self.fail('screen did not update: ' + repr(screen.lines()))
        wait_for(lambda lines: lines[2] == 'Status')
        master.write(b'\r')
        lines = wait_for(lambda lines: any(line.startswith('Last reading: ') for line in lines))
        self.assertEqual(lines[2], 'Status > System Info')
        self.assertTrue(any(line.startswith('CPU cores: ') and 'unavailable' not in line for line in lines))
        self.assertTrue(any(line.startswith('  /: ') and 'unavailable' not in line for line in lines))
        old_memory = next(line for line in lines if line.startswith('Memory: '))
        old_time = next(line for line in lines if line.startswith('Last reading: '))
        allocation = bytearray(512 * 1024 * 1024)
        allocation[::4096] = b'x' * (len(allocation) // 4096)
        lines = wait_for(lambda lines: any(line.startswith('Memory: ') and line != old_memory for line in lines)
                         and any(line.startswith('Last reading: ') and line != old_time for line in lines)
                         and any(re.fullmatch(r'CPU usage: [0-9]+%', line) for line in lines))
        self.assertTrue(any(re.fullmatch(r'CPU usage: [0-9]+%', line) for line in lines))
        del allocation
        master.write(b'q')
        self.assertEqual(process.wait(timeout=3), 0)

if __name__ == '__main__':
    unittest.main()
