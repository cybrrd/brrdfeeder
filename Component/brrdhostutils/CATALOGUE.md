<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Supported devices

Run `python3 tools/build-catalogue.py catalogue-src NEW_DIRECTORY` from
the host utilities directory to generate model files and the index.
Track the generated JSON under `catalogue/` when updating a release.
The signed BRRDfeeder release covers the host package which includes the
catalogue at `/usr/share/brrdhostutils/catalogue`. The observer compares
the index to the bytes embedded in its binary and checks every model
against the index SHA-256. Unlisted files and symlinks are refused.
No separate catalogue key or independent update is used.

Each model carries its issued product and hardware identities, GPS slot, current/withdrawn status, positive and negative USB rules, recognition strength, profile revision, platform and operating notes, and operator instructions. A rule requires an exact vendor/product pair on USB. If supplied, its driver and descriptor strings must also match exactly. A matching negative rule excludes the model. Recognition accepts no serial field. An RBM key has four uppercase hexadecimal digits. The reviewed issuance list binds already issued keys to their original product and chipset identities; a new model requires a reviewed package release.

Host code loads `VerifiedCatalogue::load(Path::new(INSTALLED_DIR))` from `brrd_core::catalogue`. A load checks every member and returns one complete verified value or a reason for refusal.

Call `match_attachment` on the verified value with passive fields and, when independently witnessed, the model already in use on this attachment. The result supplies sorted candidate keys, new-use eligibility, the known inputs actually consulted, and a profile revision for a unique eligible model. Multiple possible models stay pending. All-withdrawn candidates are refused for new use. An existing use of a withdrawn model is returned separately with its warning. The matcher never reads a port, selects a model or writes to the store.
