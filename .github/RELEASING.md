<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# BRRDfeeder release

Build from the intended commit with full Git history, rootless Podman,
the pinned Rust toolchain, the aarch64 GNU target and compiler, Python
3.11+ and Debian packaging tools. An amd64 builder also needs ARM64
binfmt with the fix-binary flag. Supply the Ed25519 **public** PEM as the
first argument. For a workflow build, set the repository variable
`RELEASE_PUBLIC_KEY` to the PEM and run **Build release for offline signing**.
Download its artifact into a new directory. The workflow has read access only.

```sh
Component/brrdfeeder/release/build.sh "$PUBLIC_PEM" "$OUT"
```

Use a new output directory. The manifest covers five files by SHA-256
including the installer, runtime archive, engine and console OCI archives,
and the arm64 host package. The package contains all three utilities and the
catalogue. The installer contains the same public key for subsequent updates.

On the signing system, sign the exact manifest bytes once. Keep the private
key off the build host, repository, release and Pi. Verify the signature and
digests before handing off the seven files. Communicate the installer digest
through an independently trusted channel.

```sh
cd "$OUT"
openssl pkeyutl -sign -rawin -inkey "$SIGNING_KEY" -in manifest.json -out manifest.sig
openssl pkeyutl -verify -rawin -pubin -inkey "$PUBLIC_PEM" -in manifest.json -sigfile manifest.sig
python3 -c 'import json; print("".join(h+"  "+n+"\n" for n,h in json.load(open("manifest.json"))["sha256"].items()),end="")' | sha256sum -c -
```

Publish from the signed directory with the release tag at the built commit.
Use a new version for changed bytes. Keep all assets for each release.

```sh
gh release create v0.95.1 --repo cybrrd/brrdfeeder --verify-tag --latest --generate-notes manifest.json manifest.sig brrdfeeder-install.sh runtime.tar *.oci.tar brrdhostutils_0.95.1_arm64.deb
```

To promote a release, copy its original manifest and signature to the
`stable` release. On first promotion, create that release as a prerelease
so it does not replace GitHub's latest release. On later promotions update
only those two assets. A check between the two writes can fail verification
and retry on the next run. Artifact downloads always use the signed version.

```sh
gh release create stable --repo cybrrd/brrdfeeder --target "$COMMIT" --prerelease --title stable --notes "Promoted BRRDfeeder release" manifest.json manifest.sig
# Subsequent promotions
gh release upload stable --repo cybrrd/brrdfeeder --clobber manifest.json manifest.sig
```
