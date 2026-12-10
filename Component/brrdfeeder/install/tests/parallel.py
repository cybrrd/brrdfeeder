# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Ordered batches and one Linux child subreaper per active contract."""
import ctypes
from concurrent.futures import ThreadPoolExecutor
from itertools import groupby
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import time
import uuid


def batches(entries, jobs, execute):
    """An unverified worker fences every subsequent batch."""
    blocked = None
    with ThreadPoolExecutor(max_workers=jobs) as pool:
        for alone, group in groupby(entries, lambda e: e['kind'] == 'alone'):
            batch = list(group)
            if alone or blocked:
                for entry in batch:
                    result = fenced(blocked) if blocked else execute(entry)
                    yield entry, result
                    if not result[2]:
                        blocked = entry['name'] if not blocked else blocked
            else:
                for entry, result in zip(batch, pool.map(execute, batch)):
                    yield entry, result
                    if not result[2] and not blocked:
                        blocked = entry['name']


def fenced(name):
    return 1, f'Cannot start: cleanup unverified for {name}\n', False


def checkout(root, destination):
    """Give mutations a Git checkout of the caller's current working tree."""
    subprocess.run(['git', 'clone', '--quiet', '--shared', '--', root, destination], check=True)
    changed = subprocess.check_output(['git', 'diff', '--name-only', '--no-renames', '-z', 'HEAD'], cwd=root)
    changed += subprocess.check_output(['git', 'ls-files', '-z', '--others', '--exclude-standard'], cwd=root)
    for raw in set(changed.split(b'\0')) - {b''}:
        path = Path(os.fsdecode(raw))
        src, dst = root / path, destination / path
        if dst.is_file() or dst.is_symlink():
            dst.unlink()
        if src.exists() or src.is_symlink():
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(src, dst, follow_symlinks=False)


def child_ids():
    return Path('/proc/thread-self/children').read_text().split()


def drain(deadline):
    """Reap to ECHILD. Killing a parent makes its descendants our children."""
    while time.monotonic() < deadline:
        try:
            while os.waitpid(-1, os.WNOHANG)[0]:
                pass
        except ChildProcessError:
            return
        for pid in child_ids():
            # Unreaped children keep their PIDs. This worker has one thread
            # and no other waiter, so these cannot become unrelated processes.
            try:
                os.kill(int(pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
        time.sleep(.02)
    raise RuntimeError('child processes still present after cleanup deadline')


def containers():
    output = subprocess.check_output(
        ['podman', 'ps', '--all', '--external', '--no-trunc', '--format', '{{.ID}}'],
        text=True, timeout=20)
    return set(output.split())


def supervise(entry, directory, env):
    resources = 'containers' in entry['labels']
    if resources:
        # Snapshot before enabling subreaping: Podman's shared pause process
        # belongs to the runtime, even when this is the first query of the day.
        try:
            before = containers()
        except (OSError, subprocess.SubprocessError) as error:
            print(f'Cannot inspect container store before launch: {error}')
            return 1
        owner = 'org.cybrrd.contract-worker=' + uuid.uuid4().hex
        wrapper = Path(__file__).with_name('podman-owned.py')
        backend = shutil.which('podman')
        if Path(backend).samefile(wrapper):
            backend = env['BRRD_TEST_PODMAN']
        (directory / 'podman').symlink_to(wrapper)
        env.update(BRRD_TEST_OWNER=owner, BRRD_TEST_PODMAN=backend,
                   PATH=str(directory) + os.pathsep + env['PATH'])
    # PR_SET_CHILD_SUBREAPER. A new session or process group still reparents
    # to this supervisor. Separate workers cannot adopt each other's children.
    if ctypes.CDLL(None, use_errno=True).prctl(36, 1, 0, 0, 0):
        raise OSError(ctypes.get_errno(), 'cannot enable child subreaper')
    root, cwd = Path(entry['root']), Path(entry['cwd'])
    argv = entry['command']
    env['D44_EVIDENCE_DIR'] = str(Path(entry['out']) / entry['name'])
    if entry['kind'] == 'own-copy':
        work = directory / 'source'
        checkout(root, work)
        cwd = work / cwd.relative_to(root)
        argv = [arg.replace(str(root) + '/', str(work) + '/') for arg in argv]
        receipts = Path(env['D44_EVIDENCE_DIR'])
        for key, path in {'P0_EVIDENCE': receipts / 'pi', 'INSTALLER_PROOF_OUT': receipts / 'screens',
                          'POLICY_EVIDENCE_DIR': receipts / 'policy', 'D44_EVIDENCE': receipts,
                          'TMPDIR': directory / 'tmp', 'GOTMPDIR': directory / 'go-tmp',
                          'GOCACHE': directory / 'go-cache',
                          'CARGO_TARGET_DIR': directory / 'target'}.items():
            path.mkdir(parents=True, exist_ok=True)
            env[key] = str(path)
        env['D44_OUTCOME'] = str(receipts / 'quarantine.json')
    marker = directory / 'private-store'
    env['BRRD_TEST_STORE_RECEIPT'] = str(marker)
    try:
        with (directory / 'output').open('w') as stream:
            process = subprocess.Popen(argv, cwd=cwd, env=env,
                                       stdout=stream, stderr=subprocess.STDOUT)
    except OSError as error:
        print(f'Cannot start contract: {error}', flush=True)
        return 1
    try:
        code = process.wait(timeout=entry['timeout'])
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=10)
        code = 124
        print('\nHARNESS TIMEOUT', flush=True)
    # Locally supervised Podman containers can outlive the CLI. Let finite
    # payloads finish or remove them by ownership label before reaping.
    if resources:
        deadline = time.monotonic() + 12
        while remaining := containers() - before:
            owned = subprocess.check_output(
                ['podman', 'ps', '-aq', '--no-trunc', '--filter', 'label=' + owner],
                text=True, timeout=15).split()
            if owned:
                subprocess.run(['podman', 'rm', '--force', '--ignore', *owned], check=True,
                               timeout=15, stdout=subprocess.DEVNULL)
                print(f'Removed {len(owned)} owned container(s)', flush=True)
            if time.monotonic() >= deadline:
                raise RuntimeError(f'container cleanup unverified: {sorted(remaining)}')
            time.sleep(.1)
    drain(time.monotonic() + 10)
    if resources:
        if containers() - before:
            raise RuntimeError('containers still present after reaping children')
        if marker.exists() and marker.read_text() != 'clean\n':
            raise RuntimeError('private Podman store cleanup unverified')
    return code


def worker(directory):
    entry = json.load(sys.stdin)
    clean = False
    try:
        code = supervise(entry, directory, dict(os.environ))
        clean = True
    except Exception as error:
        print(f'HARNESS ERROR: {error}', flush=True)
        code = 1
        try:
            drain(time.monotonic() + 10)
        except Exception as cleanup:
            print(f'CHILD CLEANUP ERROR: {cleanup}', flush=True)
    (directory / 'result.json').write_text(json.dumps([code, clean]))


def execute(entry, env):
    """Treat a missing supervisor receipt as a containment failure."""
    if '$TEST_OS_IMAGE' in entry['command'] and not entry['missing']:
        return 1, 'Missing TEST_OS_IMAGE for container fixture\n', True
    if entry['missing']:
        return 1, 'Missing capabilities: ' + ', '.join(entry['missing']) + '\n', True
    try:
        with tempfile.TemporaryDirectory(prefix='contract-worker-') as temp:
            directory = Path(temp)
            output_file = directory / 'output'
            output_file.touch()
            diagnostics = Path(entry['out']) / (entry['name'] + '.worker.log')
            with diagnostics.open('w') as stream:
                worker_result = subprocess.run(
                    [sys.executable, __file__, temp], env=env, input=json.dumps(entry),
                    stdout=stream, stderr=subprocess.STDOUT, text=True, timeout=entry['timeout'] + 240)
                receipt = directory / 'result.json'
                if worker_result.returncode or not receipt.is_file():
                    print('Worker died without a cleanup receipt', file=stream)
                    code, clean = 1, False
                else:
                    code, clean = json.loads(receipt.read_text())
            if code and diagnostics.stat().st_size:
                print(f"{entry['name']}: worker diagnostics: {diagnostics}", file=sys.stderr)
            return code, output_file.read_text(errors='replace'), clean
    except Exception as error:
        print(f"{entry['name']}: HARNESS ERROR: {error}", file=sys.stderr)
        return 1, '', False


if __name__ == '__main__':
    worker(Path(sys.argv[1]))
