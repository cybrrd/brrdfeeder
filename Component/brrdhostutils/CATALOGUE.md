<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Release A observational catalogue

The two reviewed JSON sources are in `catalogue-src/`. From the component directory an offline operator with Python 3, OpenSSL 3 and a supplied Ed25519 PEM private key can create a **new** output directory:

```sh
python3 tools/sign-catalogue.py "$CATALOGUE_KEY_FILE" catalogue-src "$NEW_OUTPUT_DIRECTORY"
```

The command signs the exact file bytes (including any final newline) and never generates a private key. Supply the signed output to the package build as `catalogue/`. The installed directory is `/usr/share/brrdhostutils/catalogue`. It contains exactly `catalogue.json`, `RBM-0003.json`, `RBM-0008.json` and a companion `.sig` for each. Each signature is a raw 64-byte Ed25519 signature over its corresponding JSON file. No signature is checked into the source tree.

The index has format `brrd.catalogue.v1` and a `models` array. Each member contains its RBM `key` and the lowercase hexadecimal SHA-256 of the entire model file. The key determines the filename. The catalogue digest for the store and activation event is the lowercase hexadecimal SHA-256 of the exact signed **index** bytes. Reformatting JSON changes the digest or invalidates its detached signature. Changing only a signature does not change the digest.

Each model carries its issued product and hardware identities, GPS slot, current/withdrawn status, positive and negative USB rules, recognition strength, profile revision, platform and operating notes, and operator instructions. A rule requires an exact vendor/product pair on USB. If supplied, its driver and descriptor strings must also match exactly. A matching negative rule excludes the model. Recognition accepts no serial field. An RBM key has four uppercase hexadecimal digits. The reviewed issuance list binds already issued keys to their original product and chipset identities; a new model requires a reviewed package release.

Host code loads `VerifiedCatalogue::load(Path::new(INSTALLED_DIR))` from `brrd_core::catalogue`. A load checks every member and returns one complete verified value or a reason for refusal. The trust anchor is outside the catalogue; see [catalogue trust](catalogue-trust/README.md). Release A defines neither a catalogue listing command nor an independent monotonic version floor.

Call `match_attachment` on the verified value with passive fields and, when independently witnessed, the model already in use on this attachment. The result supplies sorted candidate keys, new-use eligibility, the known inputs actually consulted, and a profile revision for a unique eligible model. Multiple possible models stay pending. All-withdrawn candidates are refused for new use. An existing use of a withdrawn model is returned separately with its warning. The matcher never reads a port, selects a model or writes to the store.
