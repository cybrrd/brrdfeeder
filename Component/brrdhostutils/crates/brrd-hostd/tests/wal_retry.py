# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Check recovery from a checkpoint refusal with one local snapshot and synthetic sources."""
import contextlib
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time


def wait_for(check, message, timeout=8):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = check()
        if result:
            return result
        time.sleep(0.04)
    raise AssertionError(message)


def report(root, count):
    path = root / 'var/lib/brrdfeeder-status/status.json'
    temp = path.with_suffix('.new')
    temp.write_text(json.dumps({
        'schema_version': 1, 'written_at': '1970-01-01T00:00:10Z', 'status_interval_secs': 5,
        'heartbeat': {'gps': {'state': 'degraded', 'sat_count': count, 'last_reading_ms': 10000,
                              'hdop': 1.2, 'error_count': 0}, 'position_status': {'state': 'stale'}},
        'inventory': {}, 'links': {},
    }))
    temp.replace(path)


def snapshot(path):
    if not path.exists():
        return None
    try:
        with contextlib.closing(sqlite3.connect(f'file:{path}?mode=ro', uri=True)) as db:
            db.execute('BEGIN')
            head = db.execute('SELECT writer_id,head_rev,lifecycle FROM history_window').fetchone()
            rows = db.execute('SELECT covered_source,coverage_state,gaps FROM coverage ORDER BY covered_source')
            coverage = {source: (state, json.loads(gaps)) for source, state, gaps in rows}
            sample = db.execute('SELECT satellites_used FROM receiver_status').fetchone()
            events = db.execute('SELECT seq,revision,kind,observed_ms,reason FROM events ORDER BY seq').fetchall()
            engine = db.execute("SELECT runtime FROM containers WHERE name='engine'").fetchone()
            return head, coverage, sample, events, engine
    except sqlite3.OperationalError as error:
        if 'no such table' not in str(error):
            raise
        return None


@contextlib.contextmanager
def daemon(root, binary):
    # The shell records its PID on the synthetic host and execs the daemon.
    cmd = ['bwrap', '--die-with-parent', '--unshare-user', '--unshare-net', '--unshare-ipc',
           '--unshare-uts', '--clearenv', '--setenv', 'PATH', '/usr/bin', '--bind', root, '/',
           '--ro-bind', '/usr', '/usr', '--ro-bind', root/'systemctl', '/usr/bin/systemctl',
           '--ro-bind', binary, '/observer', '--proc', '/proc', '--remount-ro', '/proc',
           '--chdir', '/', '--', '/bin/sh', '-c', 'echo $$ > /pid; exec /observer /state/unit.db']
    (root/'pid').unlink(missing_ok=True)
    with subprocess.Popen(cmd) as child:
        def pid_ready():
            assert child.poll() is None, 'daemon exited during startup'
            contents = (root/'pid').read_text().strip() if (root/'pid').exists() else ''
            return contents and int(contents)
        pid = wait_for(pid_ready, 'missing fixture PID')
        try:
            yield child, pid
        finally:
            if child.poll() is None:
                try:
                    os.kill(pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.kill(pid, signal.SIGKILL)
                    child.wait(timeout=5)
                    raise


def ticks(pid):
    stat = Path(f'/proc/{pid}/stat').read_text().split(') ', 1)[1].split()
    return int(stat[11]) + int(stat[12])


def scenario(root, binary, ending):
    for name in ('usr', 'state', 'dev', 'sys/bus/usb/devices', 'etc/udev/rules.d',
                 'run/systemd/units', 'var/lib/brrdfeeder-status', 'proc'):
        (root/name).mkdir(parents=True, exist_ok=True)
    for name in ('bin', 'lib', 'lib64'):
        (root/name).symlink_to('usr/'+name)
    for name in ('observer', 'dev/null'):
        (root/name).touch()
    shim = root/'systemctl'
    shim.write_text('#!/bin/sh\n[ "$1 $2 $3" = "--no-pager show brrdfeeder-engine.service" ] || exit 1\n'
                    'cat /unit-state\necho LoadState=loaded\n')
    (root/'unit-state').write_text('ActiveState=active\n')
    shim.chmod(0o755)
    report(root, 4)
    path = root/'state/unit.db'

    def running(count, previous=None):
        state = snapshot(path)
        if state and state[0][0] != previous and state[0][2] == 'running' and state[2] == (count,) and state[3][-1][-1] == 'Writer running':
            return state
        return None

    with daemon(root, binary) as (child, pid):
        before = wait_for(lambda: running(4), 'initial report missing')
        assert before[4] == ('running',)
        assert len(before[1]) == 4 and all(row == ('observing', []) for row in before[1].values())
        print(ending, 'before', before[:3], flush=True)
        with contextlib.closing(sqlite3.connect(f'file:{path}?mode=ro', uri=True)) as pin:
            pin.execute('BEGIN')
            pin.execute('SELECT head_rev FROM history_window').fetchone()
            # Model an already allocated WAL on this disposable database. Keep
            # every committed frame intact. This avoids varying the production
            # threshold or generating a long stream of synthetic observations.
            with path.with_name(path.name + '-wal').open('r+b') as wal:
                os.posix_fallocate(wal.fileno(), 0, wal_fixture_bytes)
            first_ms = time.clock_gettime_ns(time.CLOCK_BOOTTIME) // 1_000_000
            report(root, 6)
            time.sleep(1.5)
            assert child.poll() is None, 'daemon exited on publication back-pressure'
            during = snapshot(path)
            assert during[:3] == before[:3], 'fixture did not block publication'
            (root/'unit-state').write_text('ActiveState=inactive\n')
            report(root, 9)
            start = time.monotonic()
            cpu_start = ticks(pid)
            time.sleep(2.2)
            cpu = (ticks(pid) - cpu_start) / os.sysconf('SC_CLK_TCK')
            window = time.monotonic() - start
            print(ending, 'during', during[:3], f'CPU {cpu:.3f}s / {window:.3f}s', flush=True)
            assert cpu / window < 0.10, 'retry used too much CPU'
            if ending != 'release':
                os.kill(pid, signal.SIGTERM if ending == 'term' else signal.SIGKILL)
                status = child.wait(timeout=5)
                assert (status == 0 if ending == 'term' else status in (-9, 137)), (ending, status)
                with daemon(root, binary) as (replacement, _):
                    # Start while the same snapshot still prevents checkpoint.
                    time.sleep(1.2)
                    assert replacement.poll() is None, 'restart exited before release'
                    assert snapshot(path)[0] == before[0], 'blocked restart changed the head'
                    pin.rollback()
                    after = wait_for(lambda: running(9, before[0][0]), 'restart did not reconcile')
            else:
                release_ms = time.clock_gettime_ns(time.CLOCK_BOOTTIME) // 1_000_000
                pin.rollback()
                after = wait_for(lambda: running(9), 'fresh reconciliation missing')
                assert after[0][0] == before[0][0], 'unexpected restart'
    assert after[4] == ('stopped',), 'unit without a watch notification was not reconciled'
    print(ending, 'after', after[:3], 'engine', after[4], flush=True)
    assert len(after[1]) == 4 and all(
        state == 'observing' and gaps and gaps[-1][1] is not None
        for state, gaps in after[1].values()), 'missing durable coverage interval'
    first = [e for e in after[3] if e[1] == before[0][1] + 1]
    if ending == 'release':
        assert len(first) == 4 and all(e[2] == 'source_lost' for e in first), first
        assert len({e[3] for e in first}) == 1, first
        assert first_ms <= first[0][3] <= release_ms, "loss timestamp was not retained"
        print('first recovered commit', first, flush=True)
    else:
        assert [e[2] for e in first] == ['writer_start'], first
    opened = {}
    with contextlib.closing(sqlite3.connect(f'file:{path}?mode=ro', uri=True)) as db:
        for seq, payload in db.execute('SELECT seq,payload FROM events WHERE revision=?', (first[0][1],)):
            for change in json.loads(payload)['changes']:
                if change['table'] == 'coverage':
                    row = change['after']
                    source = row['covered_source']
                    assert row['gaps'][-1] == [seq, None], (source, row['gaps'])
                    assert after[1][source][1][-1][0] == seq
                    opened[source] = row['coverage_state']
    expected = dict.fromkeys(before[1], 'lost')
    if ending != 'release':
        expected['writer'] = 'starting'
    assert opened == expected, opened
    print(ending, 'first publishable coverage', opened, flush=True)


if __name__ == '__main__':
    wal_fixture_bytes = int(sys.argv[2])
    for ending in ('release', 'term', 'kill'):
        with tempfile.TemporaryDirectory() as directory:
            scenario(Path(directory), Path(sys.argv[1]).resolve(), ending)
