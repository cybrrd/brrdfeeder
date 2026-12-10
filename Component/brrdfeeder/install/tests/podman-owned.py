#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Attach the worker's ownership label to local container creations."""
import os
import sys

args = sys.argv[1:]
if args[:1] in (['run'], ['create']):
    args[1:1] = ['--label', os.environ['BRRD_TEST_OWNER']]
os.execv(os.environ['BRRD_TEST_PODMAN'], ['podman', *args])
