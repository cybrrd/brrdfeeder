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

Run **Publish signed release** on `main` with the number of the build run and
the signature. The signature is public. The signing key never goes to GitHub.

```sh
gh workflow run publish.yml --repo cybrrd/brrdfeeder -f run_id="$RUN" -f signature="$(base64 -w0 manifest.sig)"
```

The workflow checks the signature and all files with the installer's own code,
uploads them as a draft, checks the uploaded copies, then tags the built commit
and publishes. A release tag cannot be moved or deleted, so changed bytes need
a new version. If it stops after creating a draft, delete the draft and run it
again. If it stopped after creating the tag, publish the checked draft by hand.

To promote a release, run **Promote release to stable** with its version. It
checks the published files, then copies the original manifest and signature to
the `stable` prerelease. A check between the two writes can fail verification
and retry on the next run. Artifact downloads always use the signed version.

```sh
gh workflow run promote.yml --repo cybrrd/brrdfeeder -f version=0.95.3
```
