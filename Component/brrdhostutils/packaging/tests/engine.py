# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
"""Keep a synthetic receiver open and acknowledge one test byte per checkpoint."""
import os

fd = os.open("/run/brrdfeeder-gps/device", os.O_RDWR | os.O_NOCTTY)
while os.read(fd, 1) == b"?":
    os.write(fd, b"!")
