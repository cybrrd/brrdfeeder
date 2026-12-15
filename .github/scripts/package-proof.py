#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Reproduce the two arm64 packages offline. Only the publisher prepares predicates."""
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import stat
import subprocess
import sys
import tarfile
import tempfile

ROOT = Path(__file__).resolve().parents[2]
SOURCE = '887ddcaf7bd11fcc354dd1ce4198058891f11d05'
TREE = '1378dac4914edd888181a7d27f7f676958de65ad'
HOST = Path('Component/brrdhostutils')
EPOCH = '1797298789'
INERT = '0.0.1'
REAL = '0.1.0'
MARK = 'usr/share/brrdhostutils/proof.txt'
PAYLOAD = b'Inert package verification fixture.\n'
CONTROL = b"""Package: brrdhostutils
Version: 0.0.1
Architecture: arm64
Maintainer: cyBRRD Development <dev@cybrrd.com>
Section: admin
Priority: optional
Description: Inert package verification fixture
"""


def need(ok, message):
    if not ok:
        raise ValueError(message)


def name(version):
    return f'brrdhostutils_{version}_arm64.deb'


def inert(out):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for path, content in [('DEBIAN/control', CONTROL), (MARK, PAYLOAD)]:
            dest = root / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(content)
            dest.chmod(0o644)
        for path in [root, *root.rglob('*')]:
            if path.is_dir():
                path.chmod(0o755)
            os.utime(path, (int(EPOCH), int(EPOCH)))
        subprocess.run(['dpkg-deb', '--root-owner-group', '--threads-max=1', '-Zxz', '-z6',
                        '--build', root, out / name(INERT)], check=True,
                       env={**os.environ, 'SOURCE_DATE_EPOCH': EPOCH})


PINS = {
    INERT: ('1c3435aca56cea7df93b9eb09326eed4b22b6e072b273067b0711a1294812113', 824, 36, 1),
    REAL: ('6133aef934c97592a0621811c0fd3f8819082a8f7289ac033625fc253f8a2982', 1896696, 13707153, 2),
}


def source():
    def git(*args):
        return subprocess.check_output(['git', '-C', ROOT, *args], text=True).strip()
    git('merge-base', '--is-ancestor', SOURCE, 'HEAD')
    need(git('show', '-s', '--format=%T %ct', SOURCE) == TREE + ' ' + EPOCH, 'package source drift')
    git('diff', '--exit-code', '--quiet', SOURCE, 'HEAD', '--', HOST, 'LICENSE', 'NOTICE')


def build(out):
    source()
    with tempfile.TemporaryDirectory() as tmp:
        for attempt in range(2):
            base = Path(tmp) / str(attempt)
            src, dest = base / 'src', base / 'out'
            subprocess.run(['git', 'clone', '-q', '--local', '--no-hardlinks', '--no-checkout', ROOT, src], check=True)
            subprocess.run(['git', '-C', src, 'checkout', '-q', '--detach', SOURCE], check=True)
            packaging = src / HOST / 'packaging'
            subprocess.run(['bash', packaging / 'build.sh', 'arm64', dest], check=True,
                           env={**os.environ, 'SOURCE_DATE_EPOCH': EPOCH})
            subprocess.run([sys.executable, packaging / 'inspect-package.py', dest / name(REAL)], check=True)
            inert(dest)
            for version, (digest, size, installed, _) in PINS.items():
                path = dest / name(version)
                need(path.stat().st_size == size and hashlib.sha256(path.read_bytes()).hexdigest() == digest,
                     'package bytes differ from pin ' + version)
                if attempt:
                    need(path.read_bytes() == (out / path.name).read_bytes(), 'independent builds differ')
                else:
                    shutil.copyfile(path, out / path.name)
                print(f'build {attempt + 1}/2 {path.name} {digest} {size} {installed}', flush=True)
            shutil.rmtree(base)


def payload(path, version, installed):
    for control in (False, True):
        flag = '--ctrl-tarfile' if control else '--fsys-tarfile'
        raw = subprocess.check_output(['dpkg-deb', flag, path])
        with tarfile.open(fileobj=io.BytesIO(raw)) as tar:
            files = [entry for entry in tar if entry.isfile()]
            if not control:
                need(len(files) == (1 if version == INERT else 12) and
                     sum(f.size for f in files) == installed, 'installed length mismatch')
            if version == INERT:
                expected = './control' if control else './' + MARK
                dirs = ['./'] if control else ['./', './usr/', './usr/share/', './usr/share/brrdhostutils/']
                need([f.name for f in tar.getmembers()] == [d.rstrip('/') for d in dirs] + [expected],
                     'unexpected inert member')
                for member in tar.getmembers():
                    need(member.uid == member.gid == 0 and not member.linkname and
                         ((member.isdir() and member.mode == 0o755) or
                          (member.isfile() and member.mode == 0o644 and member.name == expected)),
                         'unsafe inert member')
                need(tar.extractfile(files[0]).read() == (CONTROL if control else PAYLOAD), 'inert data drift')


def pinned(path, digest, size):
    st = path.lstat()
    need(stat.S_ISREG(st.st_mode) and st.st_nlink == 1 and st.st_size == size, 'wrong package file')
    need(hashlib.sha256(path.read_bytes()).hexdigest() == digest, 'package digest mismatch')


def predicates(ctx):
    origin = {k: ctx[k] for k in ('revision', 'tag', 'workflow_ref', 'run_id', 'run_attempt')}
    return {name(v): dict(origin, os='linux', name='brrdhostutils', architecture='arm64',
                          version=v, size=size, installed_size=installed, build_seq=build_id)
            for v, (_, size, installed, build_id) in PINS.items()}


def canonical(obj):
    return (json.dumps(obj, sort_keys=True, separators=(',', ':')) + '\n').encode()


def validate(folder, ctx, measured):
    info = folder / 'measurement.json'
    expected = predicates(ctx)
    need(folder.is_dir() and not folder.is_symlink(), 'wrong artifact folder')
    need(set(p.name for p in folder.iterdir()) == set(expected) | ({info.name} if measured else set()),
         'unexpected artifact contents')
    for version, (digest, size, installed, _) in PINS.items():
        path = folder / name(version)
        pinned(path, digest, size)
        payload(path, version, installed)
    if measured:
        need(stat.S_ISREG(info.lstat().st_mode) and info.stat().st_size == len(canonical(expected)) and
             info.read_bytes() == canonical(expected), 'wrong build origin or metadata')
    return expected


def stage(folder, ctx, outputs):
    need(ctx['tag'] is not None, 'release tag required')
    data = validate(folder, ctx, True)
    for version, (digest, _, _, _) in PINS.items():
        key = 'inert' if version == INERT else 'real'
        with (folder.parent / (key + '-predicate.json')).open('xb') as dest:
            dest.write(canonical(data[name(version)]))
        print(key + '=sha256:' + digest, file=outputs)


def controls(folder):
    ctx = dict(revision=SOURCE, tag='v0.9.2', run_id=123, run_attempt=1,
               workflow_ref='cybrrd/brrdfeeder/.github/workflows/release.yml@refs/tags/v0.9.2')
    def refuse(func, why):
        try:
            func()
        except ValueError as exc:
            need(str(exc) == why, 'unrelated refusal')
            return 1
        raise ValueError('unsafe artifact accepted')
    # Tamper only with independent copies in temporary storage.
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp) / 'packages'
        shutil.copytree(folder, repo)
        data = validate(repo, ctx, False)
        info = repo / 'measurement.json'
        info.write_bytes(canonical(data))
        out = io.StringIO()
        stage(repo, ctx, out)
        need(out.getvalue().splitlines() == ['inert=sha256:' + PINS[INERT][0], 'real=sha256:' + PINS[REAL][0]],
             'digest output drift')
        n = refuse(lambda: stage(repo, dict(ctx, tag=None), out), 'release tag required')
        for v in PINS:
            path = repo / name(v)
            raw = path.read_bytes()
            path.write_bytes(raw[:-1] + bytes([raw[-1] ^ 1]))
            n += refuse(lambda: validate(repo, ctx, True), 'package digest mismatch')
            path.unlink()
            n += refuse(lambda: validate(repo, ctx, True), 'unexpected artifact contents')
            path.symlink_to(folder / path.name)
            n += refuse(lambda: validate(repo, ctx, True), 'wrong package file')
            path.unlink()
            path.write_bytes(raw)
            for field in data[path.name]:
                bad = predicates(ctx)
                bad[path.name][field] = None
                info.write_bytes(canonical(bad))
                n += refuse(lambda: validate(repo, ctx, True), 'wrong build origin or metadata')
            info.write_bytes(canonical(data))
        (repo / 'helper').touch()
        n += refuse(lambda: validate(repo, ctx, True), 'unexpected artifact contents')
        need(n == 32, 'missing controls')
        print(f'PASS independent builds 2/2 per package, predicates 2/2, refusals {n}/32')


def main(args):
    if args == ['selftest'] or len(args) == 2 and args[0] == 'build':
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            build(folder)
            controls(folder)
            if args[0] == 'build':
                shutil.copytree(folder, args[1])
        return
    need(args in (['measure'], ['prepare']), 'expected selftest, build OUTPUT, measure or prepare')
    source()
    module = runpy.run_path(str(ROOT / '.github/scripts/release-metadata.py'))
    measure = args == ['measure']
    ctx = module['context'](measure and os.environ['GITHUB_REF'] == 'refs/heads/main')
    folder = Path(os.environ['RUNNER_TEMP']) / 'host-packages'
    if measure:
        data = validate(folder, ctx, False)
        (folder / 'measurement.json').write_bytes(canonical(data))
    else:
        with Path(os.environ['GITHUB_OUTPUT']).open('a') as outputs:
            stage(folder, ctx, outputs)


if __name__ == '__main__':
    main(sys.argv[1:])
