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
inputs=$(mktemp -d)
trap 'rm -rf -- "$inputs"' EXIT
bash Component/aviary/tools/build-arm64.sh "$version" "$inputs"
mv "$inputs/brrdfeeder-engine-$version.tar" "$inputs/brrdfeeder-engine.oci.tar"
sh Component/brrdhouse/build.sh arm64 "$inputs/brrdhouse.oci.tar"
cargo fetch --locked --manifest-path Component/brrdhostutils/Cargo.toml
bash Component/brrdhostutils/packaging/build.sh arm64 "$inputs"
python3 Component/brrdfeeder/release/assemble.py "$key" "$inputs" "$out"
