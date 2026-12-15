#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
set -euo pipefail
: "${RUNNER_TEMP:?}" "${CARGO_HOME:?}" "${RUSTUP_HOME:?}"
[[ $(uname -m) == x86_64 && $(id -u) != 0 ]]
export RUSTUP_TOOLCHAIN=1.100.1
rustup target add aarch64-unknown-linux-gnu
cargo fetch --locked --manifest-path Component/brrdhostutils/Cargo.toml
sudo apt-get update
sudo apt-get install -y --no-install-recommends podman=4.9.3+ds1-1ubuntu0.2 uidmap=1:4.13+dfsg1-4ubuntu3.2
work=$(mktemp -d "$RUNNER_TEMP/packages.XXXXXXXX")
mkdir "$work/output"
# Empty build context. The build image contains no checkout or release secrets.
podman build --iidfile "$work/image" --file - "$work" <<'EOF'
FROM docker.io/library/debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update && apt-get install -y --no-install-recommends \
    python3 git build-essential gcc-aarch64-linux-gnu libc6-dev-arm64-cross xz-utils
EOF
# Resolve dependencies above. Neither checkout nor build needs network access.
podman run --rm --network=none --security-opt=no-new-privileges \
    -v "$PWD:/source:ro" -w /source \
    -v "$CARGO_HOME:/cargo" -e CARGO_HOME=/cargo \
    -v "$RUSTUP_HOME:/rustup:ro" -e RUSTUP_HOME=/rustup -e RUSTUP_TOOLCHAIN \
    -e PATH=/cargo/bin:/usr/bin:/bin -e CARGO_BUILD_JOBS=2 \
    -v "$work/output:/output" -e TMPDIR=/output \
    "$(cat "$work/image")" python3 .github/scripts/package-proof.py build /output/host-packages
mv "$work/output/host-packages" "$RUNNER_TEMP/host-packages"
python3 .github/scripts/package-proof.py measure
