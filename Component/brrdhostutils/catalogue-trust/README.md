<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Catalogue verification key

The build reads one public key from `ed25519.pub` here, 32 raw Ed25519 public-key bytes encoded as hexadecimal text. This directory is outside the signed catalogue. Verification uses the embedded public bytes and never accepts a key supplied by the catalogue.

The project trusts one catalogue release key. Cargo release builds and builds with the `brrd-core/catalogue-release` feature require the SHA-256 fingerprint of its 32 raw bytes to match the fingerprint approved in [the core build script](../crates/brrd-core/build.rs).

The project holds the private key offline. It is absent from all repositories and build hosts. Key rotation and a catalogue version floor are not yet supported.
