<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Installer provenance

The [release builder](../release/assemble.py) injects the release public key
into the installer template. The signed manifest includes the resulting
installer hash. See [release instructions](../../../.github/RELEASING.md).
