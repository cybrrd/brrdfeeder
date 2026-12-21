<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# BRRDfeeder

[![Scorecard workflow](https://github.com/cybrrd/brrdfeeder/actions/workflows/scorecard.yml/badge.svg)](https://github.com/cybrrd/brrdfeeder/actions/workflows/scorecard.yml)

BRRDfeeder 0.95.1 receives Remote ID observations on a 64-bit Raspberry Pi.
Local capture and the BRRDhouse console work without GPS or enrollment.
Cloud upload is off on fresh installations. The [local activity page](Component/brrdhouse/README.md#sensor-activity)
shows recent detections, their full decoded contents and sensor health.

- [Install and update on Debian 13 or Raspberry Pi OS Trixie](Component/brrdfeeder/install/README.md)
- [Signed releases](https://github.com/cybrrd/brrdfeeder/releases)
- [Host utilities and supported devices](Component/brrdhostutils/README.md)
- [Specifications](docs/specs/README.md)
- [Release evidence](docs/specs/SBOM.md)

- [Engine](Component/aviary/README.md)
- [Console](Component/brrdhouse/README.md)
- [Release workflow and maintainer setup](.github/RELEASING.md)
- [Security reporting](SECURITY.md)
- [Contribution policy](CONTRIBUTING.md)

The Scorecard badge reports workflow status, not a numerical security rating.
Detailed results go to GitHub code scanning. Outside contributions are not
accepted. [GitHub Issues](https://github.com/cybrrd/brrdfeeder/issues/new/choose)
are open for install help and bug reports through the **Install help** and
**Bug report** forms. Discussions remain disabled. Report security vulnerabilities
only through [private vulnerability reporting](https://github.com/cybrrd/brrdfeeder/security/advisories/new).
For private install help or bug reports, email **admin@cybrrd.com**.

Licensing is described in the root [LICENSE](LICENSE). Release approval and
publishing a draft release remain maintainer actions; successful CI alone does
not authorize a release.

## Bluetooth hotplug

With the matching engine and host installer update, an absent `sensors.rid_ble`
key means automatic reception when one allowed Realtek **0bda:876e**, **0bda:8771**
or **0bda:a728** adapter is plugged in. Explicit `enabled: false` stays off.
Long range is reported only after a Coded-PHY report; extended 1M does not count.
8771 native proof remains pending at its remote site. See the
[adapter matrix](docs/specs/evidence/ble-adapters.md).
Missing or unplugged adapters are retried about every five seconds; local status
and the console explain waiting, unsupported hardware, ambiguous selection and
ownership conflicts. See [behavior, limits and native checks](docs/ble-hotplug.md).

## Ownership

Copyright © 2026 cyBRRD Corporation, Delaware, USA.
BRRDfeeder and BRRDhouse are licensed under the GNU Affero General Public License v3.0 or later (see LICENSE).
cyBRRD, BRRDfeeder and BRRDhouse are developed and operated by cyBRRD Corporation.

When account linking is refused because the owner has reached the node limit,
the installer exits with status **77**. Re-run after a node slot frees, or ask
**admin@cybrrd.com** for a capacity exception. No new node or credentials were
created by that refused enrollment. Other incomplete enrollment flows retain
the existing retry/manual-provisioning guidance.
