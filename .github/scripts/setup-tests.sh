#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
# Dependency provisioning ONLY. Tests themselves run offline.
set -euo pipefail
# run-policy-proofs.py reads the helper-5 source at this commit, which is on no branch. GitHub keeps every
# pull request's head, so take it from #80 and check it is the expected one.
helper5_base=15b835400eb5732f21ca663a244ad845bae7fda1
git cat-file -e "$helper5_base^{commit}" 2>/dev/null || git fetch --no-tags origin refs/pull/80/head
git cat-file -e "$helper5_base^{commit}"
bash .github/scripts/setup-actionlint.sh
sudo apt-get update
sudo apt-get install -y --no-install-recommends \
  podman=4.9.3+ds1-1ubuntu0.2 uidmap=1:4.13+dfsg1-4ubuntu3.2 build-essential=12.10ubuntu1 \
  pkg-config=1.8.1-2build1 clang=1:18.0-59~exp2 libclang-dev=1:18.0-59~exp2 \
  libpcap0.8-dev=1.10.4-4.1ubuntu3.2 udev=255.4-1ubuntu8.19 libudev1=255.4-1ubuntu8.19
# udev and libudev1 are pinned as a pair: udev depends on libudev1 (= exact same
# upstream version), so a floating libudev1 turns every udev security update into a
# dependency conflict here. Bump both pins together.
python3 -m pip install pip==25.2 PyYAML==6.0.2 reuse==6.2.0
case "$(uname -m)" in
  aarch64) rust_arch=aarch64-unknown-linux-gnu; rust_sha=e3853c5a252fca15252d07cb23a1bdd9377a8c6f3efa01531109281ae47f841c ;;
  x86_64) rust_arch=x86_64-unknown-linux-gnu; rust_sha=20a06e644b0d9bd2fbdbfd52d42540bdde820ea7df86e92e533c073da0cdd43c ;;
  *) exit 2 ;;
esac
# Isolate hosted toolchains
# Never install components into a runner's pre-existing Rust installation.
# Persist these job-owned roots for the later offline contract step.
rust_root=$(mktemp -d "${RUNNER_TEMP:?}/brrd-rust.XXXXXXXX")
export RUSTUP_HOME="$rust_root/rustup"
export CARGO_HOME="$rust_root/cargo"
printf 'RUSTUP_HOME=%s\nCARGO_HOME=%s\n' "$RUSTUP_HOME" "$CARGO_HOME" >> "${GITHUB_ENV:?}"
# rustup dispatches by argv[0]; a random tmp.* basename is not an installer.
rust_installer_dir=$(mktemp -d)
rust_installer="$rust_installer_dir/rustup-init"
trap 'rm -f "$rust_installer"; rmdir "$rust_installer_dir"' EXIT
curl --fail --show-error --location --max-time 120 \
  "https://static.rust-lang.org/rustup/archive/1.28.2/$rust_arch/rustup-init" -o "$rust_installer"
printf '%s  %s\n' "$rust_sha" "$rust_installer" | sha256sum -c -
chmod 0700 "$rust_installer"
"$rust_installer" -y --profile minimal --default-toolchain 1.100.1 --no-modify-path
export PATH="$CARGO_HOME/bin:$PATH"
printf '%s\n' "$CARGO_HOME/bin" >> "$GITHUB_PATH"
rustup toolchain install 1.100.1 --profile minimal --component clippy,rustfmt
cargo fetch --locked --manifest-path Component/aviary/Cargo.toml
cargo fetch --locked --manifest-path Component/brrdhostutils/Cargo.toml
podman pull docker.io/library/nats@sha256:e4bf19f15fd3218814a4e3c9e0064e1334bd8aa20d5984b9f1a0afd084f8cc00
os_base=$(awk '$1=="FROM" {print $2}' Component/brrdfeeder/install/tests/Containerfile)
[[ $os_base =~ ^[^[:space:]]+@sha256:[a-f0-9]{64}$ ]]
podman pull "$os_base"
podman build --pull=never -f Component/brrdfeeder/install/tests/Containerfile \
  -t localhost/brrd-contract-os:20260929 Component/brrdfeeder/install/tests
