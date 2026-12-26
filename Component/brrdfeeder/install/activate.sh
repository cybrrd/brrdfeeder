#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
# Idempotent for both a new version and the previous version on rollback.
set -euo pipefail
release=$1
channel=$2
cd /opt/brrdfeeder/current/runtime
uid=$(id -u brrdfeeder)
gid=$(id -g brrdfeeder)
dialout=$(getent group dialout | cut -d: -f3)
[[ $uid -gt 0 && $gid -gt 0 && $dialout -gt 0 ]]
dpkg -i "../brrdhostutils_${release}_arm64.deb"
ln -sfnT /opt/brrdfeeder/current/brrdfeeder-install.sh /usr/local/bin/brrdfeeder
install -m 0755 gps-runtime.py /usr/local/libexec/brrdfeeder-gps-runtime
install -m 0755 bluetooth-state.py /usr/local/libexec/brrdfeeder-bluetooth
install -m 0755 memory-controller.py /usr/local/libexec/brrdfeeder-memory-controller
install -m 0755 host-memory.py /usr/local/libexec/brrdfeeder-host-memory
install -m 0755 brrdfeeder-image-identity.sh /usr/local/libexec/brrdfeeder-image-identity
install -m 0644 99-cybrrd-brrdfeeder.rules /etc/udev/rules.d/
install -m 0644 ./*.service ./*.timer /etc/systemd/system/
rfkill=""
if [[ ! -c /dev/rfkill ]]; then rfkill='\|^AddDevice=/dev/rfkill:|d'; fi
for name in brrdfeeder-engine brrdhouse; do
    target="/etc/containers/systemd/$name.container"
    sed -e "s/:verified$/:$release/" -e "s/^User=1001:20$/User=$uid:$gid/" \
        -e "s/^PodmanArgs=--group-add=20$/PodmanArgs=--group-add=$dialout/" -e "s/BRRDFEEDER_CHANNEL=latest/BRRDFEEDER_CHANNEL=$channel/" \
        -e "$rfkill" \
        "$name.container" > "$target.new"
    mv -fT "$target.new" "$target"
done
udevadm control --reload-rules
udevadm trigger --subsystem-match=tty --action=add
udevadm trigger --subsystem-match=rfkill --action=add
systemctl daemon-reload
systemctl enable --now brrdfeeder-{memory,gps-runtime,ble-takeover,update}.timer
# Its package enables it on a first install only, not on one that follows an uninstall.
systemctl enable brrd-hostd.service
