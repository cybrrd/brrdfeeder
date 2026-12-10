#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""A killed driver must not leave its detached, network-disabled fixture alive."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile

TESTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TESTS))
import parallel

with tempfile.TemporaryDirectory() as folder:
    directory = Path(folder)
    cid = directory / 'started'
    command = [sys.executable, '-c', """
import pathlib, subprocess, sys, time
cid = subprocess.check_output(['podman', 'run', '-d', '--rm', '--pull=never', '--network=none',
                               sys.argv[1], 'sleep', '60'], text=True).strip()
pathlib.Path(sys.argv[2]).write_text(cid)
time.sleep(60)
""", os.environ['TEST_OS_IMAGE'], str(cid)]
    entry = dict(name='forced-timeout', command=command, cwd=str(TESTS), root=str(TESTS.parents[3]),
                 out=folder, labels=['containers'], kind='alone', missing=[], timeout=8)
    code, output, clean = parallel.execute(entry, dict(os.environ))
    print(output, end='')
    assert code == 124 and clean, (code, clean)
    container = cid.read_text()
    assert len(container) == 64, container
    check = subprocess.run(['podman', 'container', 'exists', container])
    assert check.returncode == 1, check.returncode
    print('1/1 timed-out drivers, 1/1 started fixture IDs verified absent')
