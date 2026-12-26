<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Install BRRDfeeder 0.95.2

Use a fresh 64-bit Raspberry Pi OS Trixie or Debian 13 host with systemd,
Python 3, OpenSSL 3 and CA certificates. Connect a dedicated monitor-capable
USB Wi-Fi adapter. The engine can start while waiting for an adapter. Keep
the uplink separate. The optional `--interface NAME` selects one device explicitly.
This installer does not migrate an existing 0.9.x deployment.

Get the built installer from a trusted release. Verify its SHA-256 against
an independently trusted copy of the release digest before running as root.
The public key is part of that installer. The source template has no key.

```sh
curl -fLO https://github.com/cybrrd/brrdfeeder/releases/download/v0.95.2/brrdfeeder-install.sh
sha256sum brrdfeeder-install.sh
sudo bash ./brrdfeeder-install.sh --to 0.95.2
sudo brrdfeeder check
brrdfeeder --version
```

For a pre-publication or offline install, put all seven assets from the
same signed release in a trusted directory and run from that directory.

```sh
sudo bash ./brrdfeeder-install.sh --from "$PWD" --to 0.95.2
sudo brrdfeeder check
```

The first run installs missing Debian packages through APT. Preinstall
`podman python3-yaml iw usbutils` for offline use. Open
[the local console](http://127.0.0.1:8080) on the Pi or use a local port
forward. Run `brrd-config` or `brrdctl unit` for host observations.
`check` waits for two fresh engine reports, the matching console response
and three active services. Confirm reception separately using the local
console. A healthy process alone cannot establish radio reception.

## Configuration

The installer creates a random local node ID once in
`/etc/brrdfeeder/config.yaml`. It preserves existing configuration and
credentials. Local capture defaults to `sensors.gps.required: false` and
`backhaul.upload: false`. No cloud login is needed. The console binds to
loopback. The daily release check contacts GitHub independently of upload.

For an enrolled unit, `backhaul.upload: true` requires valid credentials
for that node and enforces a GPS fix and clock discipline before capture.
Existing configurations without the upload switch inherit upload when
credentials are present. Explicit false always turns it off.
Restart `brrdfeeder-engine.service` after editing the engine configuration.
`sudo brrdfeeder renew` requests replacement credentials for an enrolled unit.

## Updates

```sh
sudo brrdfeeder update
sudo brrdfeeder update --channel stable
sudo brrdfeeder update --channel latest
sudo brrdfeeder update --to 0.95.2
```

The default is `latest`. A channel change persists after a successful check.
Only `--to` permits a downgrade. The daily check follows the configured
channel, so a manual downgrade can be upgraded again the next day.
Set `"daily": false` in `/etc/brrdfeeder/updates.json` to disable that check.
Manual updates still work. Inspect `systemctl list-timers brrdfeeder-update.timer`
and `journalctl -u brrdfeeder-update.service` for scheduling and results.

The updater verifies the detached Ed25519 signature and every artifact
digest before provisioning or switching. It loads local Podman archives,
switches `/opt/brrdfeeder/current`, installs the matching host package,
renders Quadlet units and restarts services. A failed activation restores
the preceding version and checks it again. After success it keeps the
last three installations under `/opt/brrdfeeder/versions`. Configuration,
credentials and observation data live outside these directories.

## Uninstall

```sh
sudo brrdfeeder uninstall
```

This stops the services, returns the Bluetooth adapter to the system and
removes the software, its container images and the `brrdhostutils` package.
It keeps settings, credentials and recordings in `/etc/brrdfeeder`,
`/var/lib/brrdfeeder`, `/var/lib/brrdfeeder-status` and
`/var/lib/brrdfeeder-memory`, and a later install uses them again.
**`sudo brrdfeeder uninstall --purge` deletes those too, and that cannot be
undone.** It needs no GPS and no network. The Debian packages and the locked
system user `brrd-hostd` stay. The unit
stays enrolled at the server. If a step fails, correct the cause and run the
command again. Without the `brrdfeeder` command, as after a failed first
install or to purge later, use `sudo bash ./brrdfeeder-install.sh uninstall`.
