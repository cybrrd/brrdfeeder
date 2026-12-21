<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Offline contracts

Run `python3 Component/brrdfeeder/install/tests/run.py --group all --out DIRECTORY`
from the repository root after provisioning the dependencies in
`.github/scripts/setup-tests.sh`. Set `TEST_OS_IMAGE` to the locally built
Debian fixture. Use `--group installer`, `go`, `rust`, `mutations` or
`containers` for one group. See `summary.json` and individual logs for
executed tests and skips.

Run `python3 Component/brrdfeeder/install/tests/test-update.py` with Python
3.13, PyYAML and OpenSSL for the standalone release tests. They generate
a temporary test key, sign manifests, verify all five artifacts and switch
real directories. Podman and host service changes are simulated. Device
reception and the complete service lifecycle require a target board.
