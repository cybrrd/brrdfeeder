<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Proposal

Every statement below is marked **[Decided: …]**, **[Proposed]**, **[Open]** or
**[Observed: …]**. A [Proposed] statement is a proposal even when it is worded with
SHALL. Nothing here is decided unless its marker says so. Open decisions are numbered as in
design.md.

## Why

The host package — `brrdhostutils.deb`, carrying `brrd-config`, `brrdctl`, `brrd-hostd`,
supporting files and the signed model catalogue — must reach units already in the field with
no administrator action. The governing rule: one package, every unit treated the same,
thousands of units, zero administrator intervention, no per-unit scripts.

Nothing in the current release can install a Debian package unattended [Observed: a source
study of the update path, Dec 2026 — apt and dpkg appear only in container image builds and
the operator-run installer; the image manifest binds two container digests; the host manifest
binds one executable]. Four routes were found. The reviewer chose the second:

**[Decided: reviewer, 7 Dec 2026]** "Approve publishing a helper update." One helper update is
delivered through the existing signed host-updater channel; after it, the new helper can
install the host package.

This decides the **route**. It does not by itself authorise any signing or publication act:
each of those remains a separate, explicit approval by the reviewer at the time, through the
existing release rings. Until such an act is approved, the host-updater manifest stays
unpublished and units continue to treat "not found" as a clean no-op.

## What Changes

- **Step 1 [Decided: reviewer, 7 Dec 2026]:** the next helper build — above the fielded
  helper floor of 7 [Observed: release-system/host_update.go:30-32] — is delivered by the
  existing updater-only channel, exactly as fielded helpers already accept it: one standalone
  executable, SHA256-pinned in the manifest, self-tested, build sequence above each helper's
  compiled floor, rolled back through the retained previous copy and the supervisor that is
  never replaced [Observed: release-system/host_update.go:134-268;
  release-system/launcher.py:79-125]. A fielded helper whose attempt history is full (32
  attempted executables) refuses the update and needs review [Observed:
  release-system/host_update.go:187-192].
- **Step 2 [Proposed]:** that helper gains a package capability. It polls a separately signed
  package manifest at `<ring>/package.json`, verifies it, downloads the named package by
  digest, and installs it with dpkg under a durable journal — with rollback, attempt limits
  and receipts, independently of the engine, the GPS-derived clock, the web interface and any
  console address. The manifest carries no expiry date: freshness and anti-rollback rest on
  the sequence number plus the compiled floors [Decided: reviewer, 7 Dec 2026].
- Rollback is exact for the package files [Proposed]: the package is self-contained (no
  conffiles, no new dependencies, a fixed file list in one directory), so the prior file
  state — previous version installed, or absent — is restored by reinstalling the retained
  previous package or purging. Persistent data is not restored by either: its contract is
  open decision 2 (the Release A state is the observation store, rebuildable from live
  observation), and the first cut has no persistent state at all.
- Package-controlled code as root is a named trust expansion of this route [Proposed]. The
  first cut is provably inert: only regular files in one named directory, no maintainer
  scripts, triggers, services, executables, setuid bits or capabilities, inspected before
  unpacking, and verified by the helper alone without running anything from the package.
  The real package's maintainer scripts, running program and service are each a trust
  expansion under open decision 3.
- Every older helper refuses the new domain cleanly: strict parsing rejects unknown fields
  and foreign schemas on every shipped helper [Observed:
  release-system/manifest.go:122-180], and no shipped helper ever fetches the package path
  [Observed: release-system/updater.go:259-260; release-system/host_update.go:166].
- The smallest first cut [Proposed]: a helper that installs one inert data file — delivered
  as a Debian package through dpkg [Decided: reviewer, 7 Dec 2026] — proving the route end
  to end, including that no package-controlled code ever ran, before the real package is
  staged.

Not in this change: the package's contents (governed by the slot-architecture specification:
Release A adds only; Release B later), any fix to the image path's own dependencies (open
question 8, facts only), any workaround for units that cannot take step 1 (open question 6),
and any signing or publication act (open question 1).

This change owns the delivery mechanics — transport, transaction, rollback and receipts; the
slot-architecture change refers here for them.

## Capabilities

### New Capabilities

- `host-helper-update`: how the package-capable helper reaches fielded helpers through the
  existing updater-only channel, and the contract it must keep once there.
- `host-package-delivery`: how the package is named and trusted, fetched, installed, rolled
  back and reported, and the independence its path must have from the running workload.
- `package-install-safety`: what the package's installation and removal may and may not do to
  a running unit.

### Modified Capabilities

None.

## Impact

- `Component/aviary/release-system`: the helper gains the package poll and transaction. The
  image transaction, the launcher, the supervisor and the installed units are untouched.
- `Component/brrdhostutils`: the package that step 2 installs, built from this component.
- Serving: a package manifest and digest-addressed package bytes on the existing release
  host.
- No new trust root: the package manifest is signed by the existing pinned keyring
  [Proposed].
- Which OpenSpec tree hosts this change: the repository has one tree, under
  `Component/brrdhostutils/openspec/`, while the code this change touches is mostly under
  `Component/aviary/release-system/`. Hosting this change in the existing tree keeps one
  validation root; the reviewer rules (open question 8).
