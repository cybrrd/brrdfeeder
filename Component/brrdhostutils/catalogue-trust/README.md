<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Catalogue verification key

The build reads one public key from `ed25519.pub` here, 32 raw Ed25519 public-key bytes encoded as hexadecimal text. This directory is outside the signed catalogue. Verification uses the embedded public bytes and never accepts a key supplied by the catalogue.

No release key has been approved. Cargo release builds and builds marked with the `brrd-core/catalogue-release` feature require a public key whose raw-byte SHA-256 matches the independently reviewed approval in the core build script. Unapproved keys can exercise development builds only. Provisioning, custody, rotation and signing authority remain open.
