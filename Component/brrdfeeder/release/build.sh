#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
# Build the complete release without access to any signing credentials.
set -euo pipefail
[[ $# == 2 ]] || { echo 'usage: build.sh RELEASE-PUBLIC.pem NEW-OUTPUT-DIRECTORY' >&2; exit 2; }
key=$(realpath "$1")
out=$(realpath -m "$2")
cd "$(git rev-parse --show-toplevel)"
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Component/aviary/engine/Cargo.toml","rb"))["package"]["version"])')
# The isolated Podman graph can exceed a Pi or workstation's tmpfs.
inputs=$(mktemp -d "$(dirname "$out")/.brrd-build.XXXXXXXX")
cleanup() {
    # Container layers include subordinate IDs. Remove their contents in
    # the matching namespace, then the remaining empty host directories.
    podman unshare rm -rf -- "$inputs" 2>/dev/null || rm -rf -- "$inputs"
}
trap cleanup EXIT
bash Component/aviary/tools/build-arm64.sh "$version" "$inputs"
mv "$inputs/brrdfeeder-engine-$version.tar" "$inputs/brrdfeeder-engine.oci.tar"
sh Component/brrdhouse/build.sh arm64 "$inputs/brrdhouse.oci.tar"
cargo fetch --locked --manifest-path Component/brrdhostutils/Cargo.toml
bash Component/brrdhostutils/packaging/build.sh arm64 "$inputs"
python3 Component/brrdfeeder/release/assemble.py "$key" "$inputs" "$out"
