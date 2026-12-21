#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
# Called only from the verified runtime, before the first switch.
set -euo pipefail
cd "$(dirname "$0")"
packages=(podman python3-yaml iw usbutils)
if [[ $(dpkg-query -W -f='${db:Status-Status}\n' "${packages[@]}" 2>/dev/null | grep -cx installed) != ${#packages[@]} ]]; then
    apt-get update
    DEBIAN_FRONTEND=noninteractive apt-get install -y "${packages[@]}"
fi
if ! getent passwd brrdfeeder >/dev/null; then
    useradd --system --user-group --no-create-home --home-dir /var/lib/brrdfeeder --shell /usr/sbin/nologin brrdfeeder
fi
IFS=: read -r name _ uid gid _ home shell < <(getent passwd brrdfeeder)
[[ $name == brrdfeeder && $uid -gt 0 && $uid -lt 1000 && $gid -gt 0 &&
   $shell == /usr/sbin/nologin && $(id -gn brrdfeeder) == brrdfeeder ]] ||
    { echo 'Expected a dedicated brrdfeeder service account' >&2; exit 1; }
install -d -m 0755 /etc/brrdfeeder /usr/local/bin /usr/local/libexec /etc/containers/systemd
install -d -m 0750 -g "$gid" /etc/brrdfeeder/secrets
install -d -m 0750 -o "$uid" -g "$gid" /var/lib/brrdfeeder
install -d -m 0700 -o "$uid" -g "$gid" /var/lib/brrdfeeder/credentials
install -d -m 0755 -o "$uid" -g "$gid" /var/lib/brrdfeeder-status
# The identity and upload choice belong to the installation, never the release.
python3 -I - "$1" "$gid" <<'PY'
from pathlib import Path
import os, re, sys, tempfile, uuid
path = Path("/etc/brrdfeeder/config.yaml")
if not path.exists():
    config = Path("config.yaml").read_text().replace("local-example", "local-" + uuid.uuid4().hex)
    if sys.argv[1]:
        if not re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.:-]{0,14}", sys.argv[1]):
            sys.exit("invalid interface")
        config = config.replace("adapter_usb_id: auto", 'interface: "' + sys.argv[1] + '"')
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False, mode="w") as f:
        f.write(config)
        os.fchown(f.fileno(), 0, int(sys.argv[2]))
        os.fchmod(f.fileno(), 0o640)
    os.replace(f.name, path)
PY
