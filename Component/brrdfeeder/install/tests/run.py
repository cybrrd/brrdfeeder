#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Identical public/private offline gate; only isolated fixtures execute effectors.

Provision dependencies before running. No test contacts production, signs, or
publishes. Logs are written outside the source tree; --out retains local receipts.
The containers group requires a prebuilt disposable OS image (TEST_OS_IMAGE).
"""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time

# Catalog reads also run before the child environment is initialized.
sys.dont_write_bytecode = True
from catalog_metadata import CAPABILITIES, requirements

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[3]
INSTALL = ROOT/'Component/brrdfeeder/install'
RELEASE = ROOT/'Component/aviary/release-system'
BASELINES = [
    'catalog/test-capabilities.py',
    'catalog/test-parallel.py',
    'oauth-refresh/test-contract.py',
    'image-override/test-contract.py',
    'enrollment-refusal/test-contract.py',
    'ble-hotplug/test-contract.py',
    'wifi-capture-identity/test-contract.py',
    'device-code-confirm/test-contract.py',
    'credential-renewal/test-contract.py',
    'gps-runtime/test-contract.py',
    'gps-hotplug/test-contract.py',
    'gps-hotplug/test-first-fix.py',
    'gps-usb-id/test-contract.py',
    'gps-usb-id/test-autodetect.py',
    'directory-modes/test-contract.py',
    'lock-on/test-contract.py',
    'role-language/test-contract.py',
    'ownership/test-contract.py',
    'github-scaffold/test-contract.py',
    'github-scaffold/test-release.py',
    'build-sequence/test-contract.py',
    'public-ci/test-contract.py',
    'package-console/test-package.py',
    'uninstall/test-contract.py',
    'install-log/test-contract.py',
    'gps-position/test-contract.py',
    'brrdfeeder-naming/test-contract.py',
    'pi-native-p0/test-contract.py',
    'pi-native-p0/test-ble.py',
    'pi-native-p0/test-gps-diagnostics.py',
    'pi-native-p0/test-gps-hotplug.py',
    'ble-rfkill/test-contract.py',
    'oneliner-A/test-contract.py',
    'simple-uninstall/test-contract.py',
    'simple-uninstall/test-behavior.py',
    'uninstall-state/test-contract.py',
    'installer-vcgencmd/test-safety.py',
    'installer-vcgencmd/test-contract.py',
    'd44-rework/test-friday.py',
    'd44-rework/test-helper-upgrade.py',
    'self-update-2026-09-29/test-integration.py',
]
MUTATIONS = [
    'ble-hotplug/test-mutations.py',
    'ble-hotplug/test-config-mutations.py',
    'wifi-capture-identity/test-mutations.py',
    'device-code-confirm/test-mutations.py',
    'installer-ux/test-mutations.py',
    'gps-hotplug/test-mutations.py',
    'lock-on/test-mutations.py',
    'github-scaffold/test-mutations.py',
    'source-date/test-mutations.py',
    'simple-uninstall/test-mutations.py',
    'uninstall-state/test-mutations.py',
    'pi-native-p0/test-mutations.py',
    'ble-rfkill/run-proof.py',
]
GROUPS = ('installer', 'go', 'rust', 'mutations', 'containers')
p = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
p.add_argument('--group', choices=(*GROUPS, 'all'), default='all')
p.add_argument('--out', type=Path)
p.add_argument('--list', action='store_true')
p.add_argument('--list-json', '--json', action='store_true', help='list commands and resource requirements as JSON')
p.add_argument('--have', help='comma-separated capabilities (default: all)')
p.add_argument('--runnable-only', action='store_true', help='exclude entries with missing capabilities')
p.add_argument('--jobs', type=int, default=1, help='maximum concurrent entries')
p.add_argument('--entry', action='append', help='select a named catalog entry (repeatable)')
args = p.parse_args()
if args.jobs < 1:
    p.error('--jobs must be positive')
entries = []
seen = set()
have = CAPABILITIES if args.have is None else set(filter(None, args.have.split(',')))
if have - CAPABILITIES:
    p.error('unknown capabilities: ' + ', '.join(sorted(have - CAPABILITIES)))
listing = []
excluded = []
temporary = tempfile.TemporaryDirectory(prefix='brrd-contracts-')
out = (args.out or Path(temporary.name)).resolve()
out.mkdir(parents=True, exist_ok=True)
records = []
# Nested fixtures frequently copy their ambient environment. Keep every suite
# independent of the GitHub event and runner that launched this gate.
CI_ENV_PREFIXES = ('GITHUB_', 'RUNNER_', 'ACTIONS_')
env = {name: value for name, value in os.environ.items()
       if not name.startswith(CI_ENV_PREFIXES)}
env.update(PYTHONDONTWRITEBYTECODE='1', GOPROXY='off', GOSUMDB='off', GOTOOLCHAIN='local')
env.pop('D44_PODMAN', None)
env['P0_EVIDENCE'] = str(out/'pi')
env['INSTALLER_PROOF_OUT'] = str(out/'screens')
Path(env['P0_EVIDENCE']).mkdir(exist_ok=True)

def run(name, command, cwd=ROOT, timeout=1800):
    seen.add(name)
    if args.entry and name not in args.entry:
        return
    kind, labels = requirements(name, command)
    missing = sorted(set(labels) - have)
    if missing and args.runnable_only:
        excluded.append(f'{name}: {", ".join(missing)}')
        return
    if args.list_json:
        argv = [str(arg).replace(str(ROOT) + '/', '').replace(str(ROOT) + ':', '.:').replace(str(out) + '/', '$OUT/')
                for arg in command]
        if argv[0] == sys.executable:
            argv[0] = 'python3'
        listing.append(dict(name=name, labels=labels, scheduling=kind, command=argv,
                            cwd=str(cwd.relative_to(ROOT)), timeout=timeout))
        return
    if args.list:
        print(name+': '+' '.join(map(str,command)))
        return
    if args.jobs > 1:
        entries.append(dict(name=name, command=list(map(str, command)), cwd=str(cwd),
                            timeout=timeout, root=str(ROOT), out=str(out), missing=missing,
                            kind=kind, labels=labels))
        return
    current = dict(env, D44_EVIDENCE_DIR=str(out/name))
    start = time.monotonic()
    if '$TEST_OS_IMAGE' in command and not missing:
        code, output = 1, 'Missing TEST_OS_IMAGE for container fixture\n'
    elif missing:
        code, output = 1, 'Missing capabilities: ' + ', '.join(missing) + '\n'
    else:
        try:
            r = subprocess.run(list(map(str,command)), cwd=cwd, env=current,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                               text=True, timeout=timeout)
            output, code = r.stdout, r.returncode
        except OSError as error:
            output, code = f'Cannot start contract: {error}\n', 1
        except subprocess.TimeoutExpired as e:
            output = e.stdout or b''
            if isinstance(output, bytes): output = output.decode(errors='replace')
            output += '\nHARNESS TIMEOUT\n'
            code = 124
    record(name, code, output, time.monotonic() - start)

def record(name, code, output, seconds):
    (out/(name+'.log')).write_text(output)
    skips = re.findall(r'^--- SKIP: (\S+)|^test .* \.\.\. ignored|^.* \.\.\. skipped (.*)', output, re.M)
    # Native Rust has two explicitly broker-dependent ignored tests; container
    # integration is opt-in in Go. Neither is misreported as an offline pass.
    row = dict(name=name, exit=code, seconds=round(seconds,2),
               python_tests=[int(n) for n in re.findall(r'Ran (\d+) tests?',output)],
               go_passes=len(re.findall(r'^--- PASS:',output,re.M)),
               skips=skips, rust_results=re.findall(r'^test result:.*',output,re.M))
    records.append(row)
    (out/'summary.json').write_text(json.dumps(records,indent=2)+'\n')
    print(name+': '+('PASS' if code == 0 else 'FAIL')+' ('+str(row['seconds'])+'s)',flush=True)
    if code: print(output[-3000:], flush=True)

groups = GROUPS if args.group == 'all' else (args.group,)
for group in groups:
    if group == 'installer':
        run('single-lockfile', [sys.executable, HERE/'public-ci/check-single-lockfile.py'], timeout=30)
        run('uninstall-writer-paths', [sys.executable, HERE/'uninstall-state/check-writers.py'], timeout=30)
        run('reuse-lint',[sys.executable,HERE/'ownership/check-reuse.py'],timeout=240)
        run('actionlint', ['actionlint', '-shellcheck=', '-pyflakes=', *sorted((ROOT/'.github/workflows').glob('*.yml'))])
        for path in sorted((ROOT/'.github/scripts').glob('*.sh')):
            run('syntax-github-'+path.stem, ['bash', '-n', path], timeout=30)
        for name in BASELINES:
            run(name.replace('/','-').removesuffix('.py'),[sys.executable,HERE/name],timeout=240)
        run('launcher',[sys.executable,'launcher_test.py'],RELEASE,240)
        for name in ('test_validator.py', 'test_preimages.py'):
            run('helper5-'+name.removesuffix('.py'), [sys.executable, RELEASE/'qualification/helper5'/name], timeout=60)
        for name in ['test-image-identity.py','test-build-arm64.py']:
            run(name.removesuffix('.py'),[sys.executable,ROOT/'Component/aviary/tools'/name])
        run('bt-dongle-gate',['bash',ROOT/'Component/aviary/tools/test-bt-dongle-gate.sh'])
        run('quadlet-cidfile',[sys.executable,ROOT/'Component/aviary/tools/check-quadlet-cidfile.py'])
        run('memory-host-contracts',[sys.executable,ROOT/'Component/aviary/deploy/memory/test_memory.py'])
        run('memory-controller-contracts',[sys.executable,ROOT/'Component/aviary/deploy/memory/test_controller.py'])
        run('verbose',[sys.executable,HERE/'oneliner-verbose/proof.py','working',out/'verbose'])
        for path in sorted((ROOT/'Component').rglob('*.sh')):
            if (path.is_relative_to(ROOT/'Component/aviary') or path.is_relative_to(ROOT/'Component/brrdfeeder') or path.is_relative_to(ROOT/'Component/brrdhouse')) and not any(part in path.parts for part in ('target','.git')):
                run('syntax-'+str(path.relative_to(ROOT)).replace('/','-'),['bash','-n',path],timeout=30)
    elif group == 'go':
        for name,folder in [('console',ROOT/'Component/brrdhouse'),('release',RELEASE)]:
            run(name,['go','test','-race','-count=1','-v','./...'],folder)
            run(name+'-vet',['go','vet','./...'],folder)
    elif group == 'rust':
        run('cargo-fixture-lockfiles', [sys.executable, HERE/'cargo-fixtures/fixture_lockfiles.py'])
        run('cargo-fixture-lockfile-diagnostics', [sys.executable, HERE/'cargo-fixtures/test_diagnostics.py'])
        run('rust-shutdown-signals',[sys.executable,ROOT/'Component/aviary/engine/tests/shutdown-fixture.py'])
        run('rust-workspace',['cargo','test','--offline','--locked','--workspace','--','--nocapture'],
            ROOT/'Component/aviary',3600)
    elif group == 'mutations':
        run('memory-mutations',[sys.executable,ROOT/'Component/aviary/deploy/memory/mutate_memory.py'],timeout=600)
        for name in MUTATIONS:
            run(name.replace('/','-').removesuffix('.py'),[sys.executable,HERE/name])
        for name in ('run-go-proofs','run-rework-proofs','run-helper5-io-proofs','run-policy-proofs','run-rust-proofs'):
            run(name,[sys.executable,RELEASE/'tests'/(name+'.py')],timeout=3600)
    elif group == 'containers':
        run('container-timeout',[sys.executable,HERE/'catalog/container_timeout.py'])
        run('gps-runtime-start',[sys.executable,HERE/'gps-runtime/test-container.py'])
        run('ownership-image-packaging',[sys.executable,HERE/'ownership/check-images.py'])
        image = os.environ.get('TEST_OS_IMAGE')
        image = image or '$TEST_OS_IMAGE'
        base = ['podman','run','--rm','--pull=never','--network=none','-v',str(ROOT)+':/repo:ro',
                '-e','PYTHONDONTWRITEBYTECODE=1']
        run('uninstall-wtmpdb',base+[image,'python3','/repo/Component/brrdfeeder/install/tests/uninstall-wtmpdb/test-history.py'])
        run('uninstall-state',base+['-e','BRRD_UNINSTALL_STATE_CONTAINER=1',image,
            'python3','/repo/Component/brrdfeeder/install/tests/uninstall-state/test-container.py'])
        run('installer-ux-sudoers',base+['-e','BRRD_INSTALLER_UX_CONTAINER=1',image,
            'python3','/repo/Component/brrdfeeder/install/tests/installer-ux/test-sudoers.py'])
        run('installer-ux-full',base+['-e','BRRD_INSTALLER_UX_CONTAINER=1',image,
            'python3','/repo/Component/brrdfeeder/install/tests/installer-ux/test-full-install.py'])
        run('interrupted-install',base+['-e','BRRD_INTERRUPTED_CONTAINER=1',image,
            'python3','/repo/Component/brrdfeeder/install/tests/interrupted-install/test-container.py'])
        run('naming-compat',base+['-e','BRRD_NAMING_CONTAINER=1','-e','NAMING_ROOT=/repo',
            image,'python3','/repo/Component/brrdfeeder/install/tests/brrdfeeder-naming/container-tests.py'])
        run('release-real-podman',[sys.executable,RELEASE/'tests/run-runtime-proof.py'])
        run('rust-local-broker',[sys.executable,ROOT/'Component/aviary/engine/tests/run-broker-tests.py'])
        for name,guard in [('installer-quadlet','D12_INSTALLER_TEST_CONTAINER'),
                           ('installer-storage-class','D8_INSTALLER_TEST_CONTAINER'),
                           ('rfkill-boot-state','D8_INSTALLER_TEST_CONTAINER'),
                           ('blackbox-flush','D8_INSTALLER_TEST_CONTAINER')]:
            run(name,base+['-e',guard+'=1',image,'bash','/repo/Component/aviary/tools/test-'+name+'.sh'])
if args.entry and set(args.entry) - seen:
    p.error('unknown entries: ' + ', '.join(sorted(set(args.entry) - seen)))
if entries:
    import parallel

    def execute(entry):
        start = time.monotonic()
        result = parallel.execute(entry, env)
        entry['seconds'] = time.monotonic() - start
        return result

    for entry, result in parallel.batches(entries, args.jobs, execute):
        code, output, _ = result
        record(entry['name'], code, output, entry.get('seconds', 0))
if args.list_json:
    print(json.dumps(listing, indent=2))
if args.runnable_only:
    print(f'Excluded {len(excluded)} entries for missing capabilities', file=sys.stderr)
    for reason in excluded:
        print(reason, file=sys.stderr)
if not (args.list or args.list_json) and not records:
    (out/'summary.json').write_text('[]\n')
    print('No contracts selected for execution', file=sys.stderr)
    sys.exit(1)
sys.exit(any(r['exit'] for r in records))
