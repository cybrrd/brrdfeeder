#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 cyBRRD Corporation
set -euo pipefail
[[ $# == 2 ]] || { echo 'usage: build.sh {amd64|arm64} OUTPUT' >&2; exit 2; }
case $1 in
    amd64) triple=x86_64-unknown-linux-gnu; cross=x86_64-linux-gnu ;;
    arm64) triple=aarch64-unknown-linux-gnu; cross=aarch64-linux-gnu ;;
    *) echo "unsupported architecture: $1" >&2; exit 2 ;;
esac
arch=$1
(umask 077; mkdir -p -- "$2")
out=$(realpath "$2")
cd -- "$(dirname -- "$0")/.."
pin=$(python3 -c 'import tomllib; print(tomllib.load(open("rust-toolchain.toml","rb"))["toolchain"]["channel"])')
[[ $(rustc --version) == "rustc $pin "* && $(cargo --version) == "cargo $pin "* ]] || {
    echo "Rust and Cargo $pin required" >&2
    exit 1
}
root=$(git rev-parse --show-toplevel)
export SOURCE_DATE_EPOCH=${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct)}
build=$(mktemp -d "$out/build.XXXXXXXX")
stage=$build/package
export CARGO_TARGET_DIR=$build/target
export CARGO_NET_OFFLINE=true
cargo_home=$(realpath "${CARGO_HOME:-$HOME/.cargo}")
export RUSTFLAGS="--remap-path-prefix=$root=/src --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$build=/build"
export CFLAGS="-ffile-prefix-map=$root=/src -ffile-prefix-map=$cargo_home=/cargo -ffile-prefix-map=$build=/build"
linkvar=CARGO_TARGET_${triple^^}_LINKER
export "${linkvar//-/_}=$cross-gcc"
export CARGO_PROFILE_RELEASE_STRIP=symbols
cargo build --locked --offline --release --workspace --bins --target "$triple"
version=$(python3 -c 'import tomllib; print(tomllib.load(open("crates/brrd-hostd/Cargo.toml","rb"))["package"]["version"])')
umask 022
install -d -m 0755 "$stage/DEBIAN" "$stage/usr/share/brrdhostutils/catalogue"
for bin in brrdctl brrd-config; do
    install -Dm0755 "$CARGO_TARGET_DIR/$triple/release/$bin" "$stage/usr/bin/$bin"
done
install -Dm0755 "$CARGO_TARGET_DIR/$triple/release/brrd-hostd" "$stage/usr/libexec/brrd-hostd"
install -Dm0644 packaging/brrd-hostd.service "$stage/usr/lib/systemd/system/brrd-hostd.service"
# A4 supplies the release catalogue as tracked regular files under catalogue/.
if [[ -d catalogue ]]; then
    git ls-files -z -- catalogue/ > "$build/catalogue-files"
    while IFS= read -r -d '' member; do
        [[ -f "$member" && ! -L "$member" ]] || exit 1
        install -Dm0644 "$member" "$stage/usr/share/brrdhostutils/$member"
    done < "$build/catalogue-files"
fi
doc=$stage/usr/share/doc/brrdhostutils
install -dm0755 "$doc"
python3 packaging/licenses.py "$triple" "$root" > "$doc/copyright"
{ printf 'brrdhostutils (%s) trixie; urgency=medium\n\n' "$version"
  printf '  * Package the host observation utilities.\n\n -- cyBRRD Development <dev@cybrrd.com>  %s\n' "$(LC_ALL=C date -Ru -d "@$SOURCE_DATE_EPOCH")"
} | gzip -n -9 > "$doc/changelog.gz"
for script in preinst postinst prerm postrm; do
    install -m 0755 "packaging/$script" "$stage/DEBIAN/$script"
done
cat > "$stage/DEBIAN/control" <<EOF
Package: brrdhostutils
Version: $version
Architecture: $arch
Maintainer: cyBRRD Development <dev@cybrrd.com>
Section: admin
Priority: optional
Depends: libc6, libgcc-s1, systemd
Description: Local host observation tools for BRRDfeeder
 Provides the host observation service and command-line and terminal readers.
EOF
find "$stage" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
dpkg-deb --root-owner-group --threads-max=1 -Zxz -z6 --build "$stage" "$out/brrdhostutils_${version}_${arch}.deb"
