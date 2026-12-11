#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Compile real Rust config mutants in an isolated source copy; no hardware."""
import json
import os
import re
from pathlib import Path
import shutil
import subprocess
import tempfile

def failed_test(code, text, expected):
    # With --nocapture, concurrent test output can split a live status line.
    # The harness prints its final list after every test has joined.
    summary = re.search(r'(?m)^failures:\n((?:    [^\n]+\n)+)\ntest result: FAILED\.', text)
    return code == 101 and summary is not None and '    ' + expected in summary[1].splitlines()


ROOT = Path(__file__).resolve().parents[5]
with tempfile.TemporaryDirectory(prefix='ble-config-mutants-') as tmp:
    root = Path(tmp)
    # Copy tracked source bytes from the working tree, including uncommitted fixes.
    for name in subprocess.check_output(['git','ls-files','-z'],cwd=ROOT).decode().split('\0'):
        if not name: continue
        src = ROOT/name
        if src.is_file():
            dst = root/name
            dst.parent.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(src,dst)
    out = Path(os.environ.get('D44_EVIDENCE_DIR', str(root/'evidence')))
    out.mkdir(parents=True,exist_ok=True)
    env = dict(os.environ)
    env.setdefault('CARGO_TARGET_DIR',str(ROOT/'Component/aviary/target'))
    command = ['cargo','test','--offline','--locked','-p','engine','hotplug_','--','--nocapture']
    def run(label):
        result = subprocess.run(command,cwd=root/'Component/aviary',env=env,
                                capture_output=True,text=True,timeout=900)
        text = result.stdout+result.stderr
        (out/(label+'.log')).write_text(text)
        return result.returncode,text
    code,text = run('positive')
    assert code == 0,text
    print('Rust positive: hotplug lifecycle/config tests PASS',flush=True)
    path = root/'Component/aviary/engine/src/node_config.rs'
    original = path.read_text()
    controls = [
        ('absent-disabled','pub fn absent() -> Self {','enabled: true,','enabled: false,','hotplug_absent_section_enables_auto_and_targeted_unblock'),
        ('explicit-unblock','impl Default for RidBleYaml {','unblock_rfkill: false,','unblock_rfkill: true,','hotplug_explicit_section_preserves_legacy_defaults_and_policies'),
        ('explicit-enable','impl Default for RidBleYaml {','enabled: false,','enabled: true,','hotplug_explicit_section_preserves_legacy_defaults_and_policies'),
    ]
    records = []
    for label,anchor,before,after,test in controls:
        index = original.index(anchor)
        assert before in original[index:]
        path.write_text(original[:index]+original[index:].replace(before,after,1))
        code,text = run(label)
        path.write_text(original)
        killed = failed_test(code, text, 'node_config::tests::'+test) and 'test result: FAILED' in text
        records.append(dict(control=label,killed=killed,exit=code))
        assert killed,label+' survived or failed before assertions: '+text
        print(label+': KILLED',flush=True)
        restored_code,restored_text = run(label+'-restored')
        assert restored_code == 0 and re.search(r'test result: ok\. [1-9]',restored_text),label+' restoration failed: '+restored_text
        records[-1]['restored_exit'] = restored_code
        print(label+': restored GREEN',flush=True)
    path = root/'Component/aviary/engine/src/rid_ble.rs'
    original = path.read_text()
    for label,after in [
        ('drop-a728', 'const SUPPORTED_USB: [&str; 2] = ["0bda:876e", "0bda:8771"];'),
        ('drop-8771', 'const SUPPORTED_USB: [&str; 2] = ["0bda:876e", "0bda:a728"];'),
    ]:
        before = 'const SUPPORTED_USB: [&str; 3] = ["0bda:876e", "0bda:8771", "0bda:a728"];'
        assert before in original
        path.write_text(original.replace(before,after,1))
        code,text = run(label)
        path.write_text(original)
        killed = failed_test(code, text, 'rid_ble::hotplug_tests::hotplug_finite_allowlist_and_a728_reason')
        records.append(dict(control=label,killed=killed,exit=code))
        assert killed,label+' survived or failed before assertions: '+text
        print(label+': KILLED',flush=True)
        restored_code,restored_text = run(label+'-restored')
        assert restored_code == 0 and re.search(r'test result: ok\. [1-9]',restored_text),label+' restoration failed: '+restored_text
        records[-1]['restored_exit'] = restored_code
        print(label+': restored GREEN',flush=True)
    # Removing the runtime OFF guard must break the running restart transition.
    path = root/'Component/aviary/engine/src/rid_ble.rs'
    original = path.read_text()
    before = 'if !self.0.enabled {'
    assert original.count(before) == 1
    path.write_text(original.replace(before, 'if false && !self.0.enabled {'))
    command[6] = 'hotplug_running_auto_to_off_after_documented_restart_without_receipt'
    code,text = run('runtime-off-ignored')
    path.write_text(original)
    killed = failed_test(code, text, 'rid_ble::hotplug_tests::'+command[6])
    records.append(dict(control='runtime-off-ignored',killed=killed,exit=code))
    assert killed,'runtime OFF guard mutant survived: '+text
    print('runtime-off-ignored: KILLED',flush=True)
    restored_code,restored_text = run('runtime-off-restored')
    assert restored_code == 0 and re.search(r'test result: ok\. [1-9]',restored_text),restored_text
    records[-1]['restored_exit'] = restored_code
    print('runtime-off-ignored: restored GREEN',flush=True)
    (out/'results.json').write_text(json.dumps(records,indent=2)+'\n')
