<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Design

Every statement is marked **[Decided: …]**, **[Proposed]**, **[Open]** or **[Observed: …]**.
A [Proposed] statement is a proposal even when worded with SHALL. Source citations are
repository-relative; `release-system/` means `Component/aviary/release-system/`. Open
decisions live in one ordered list at the end; the text refers to it by number.

## Context

The update path as it exists, all [Observed]:

| Fact | Source |
|---|---|
| Two root timers drive updates: the image poll and the host-updater poll; the launcher holds one lock for every mode | units/brrdfeeder-release-poll.timer:6-11; units/brrdfeeder-host-update.timer:7-10; launcher.py:135-137 |
| The updater-only channel delivers exactly one executable: hash-pinned, architecture-matched, self-test and build-seq probed, build above a compiled floor | host_update.go:134-228 |
| The updater-only attempt history caps at 32 attempted executables and refuses further self-updates when full; one attempt per signed executable, even across new release metadata | host_update.go:187-192,207-210 |
| The swap retains `.previous` with a checksum and journals the transaction; the installed Python supervisor restores it and is never replaced by the manifest | host_update.go:230-268; launcher.py:4-9,79-125 |
| Host-manifest publication tooling prepares unsigned metadata only; signing is not approved | host_update.go:269-299 |
| Shipped helpers read exactly two manifest paths: `<ring>/release.json` and `<ring>/updater.json` | updater.go:259-260; host_update.go:166 |
| A manifest HTTP 404 is a clean no-op; other errors fail | host_update.go:169-172 |
| Strict JSON: unknown fields, duplicate keys and trailing bytes are refused on every helper | manifest.go:122-180 |
| One pinned Ed25519 keyring verifies every signed domain | manifest.go:29-31 |
| The image path requires a fresh engine clock-trust report, GPS-derived, before and after fetch | updater.go:244-247,359-368 |
| The image poll inspects the console through the console account and fails when the console is down | updater.go:316; package.go:21-64 |
| The image apply health gate uses the fixed install-time console address | package.go:93-123 |
| Image attempts cap at two, then quarantine; failure history caps at 32 entries | updater.go:24; package.go:237-253 |
| The helper's durable state records the applied engine and console build floors | storage.go:72-87; package.go:465-467 |
| The host-update service unit has a five-minute start timeout; commands run under a five-minute bound | units/brrdfeeder-host-update.service:13; updater.go:31-46 |
| A helper self-update never runs while a package (image) transaction is active | host_update.go:231-233; updater.go:95-99 |
| dpkg records the installed version and per-file checksums, not the package file digest | dpkg's status database and per-file checksum list |
| The helper's atomic writes fsync the file and its parent directory | storage.go:108-145 |

The route is [Decided: reviewer, 7 Dec 2026]: step 1 uses the updater-only channel as it is;
step 2 is the new capability specified here.

## Goals / Non-Goals

**Goals:**

- A fielded unit takes both steps with no administrator action and no change to its unit
  files.
- The package path never depends on the engine running, a GPS fix, the web interface, or a
  console address.
- An old helper meeting any new artifact refuses cleanly and changes nothing.
- A failed package install leaves the unit in its prior installed state, or stopped safely
  with the reason recorded.

**Non-Goals:**

- Fixing the image path's dependencies (open question 8, facts only).
- The package's contents: the slot-architecture specification governs them.
- Rescuing units that cannot take step 1 (open question 6).
- Any signing or publication act; the route decision authorises none (open question 1).

## Decisions

### 1. The package manifest is a new signed domain at its own path

[Proposed] `cybrrd.host-package.v1`, signed by the existing pinned keyring (one trust root;
rotation is a reviewed change [Observed: manifest.go:29-31]). It mirrors the updater-only
discipline: a distinct schema string and an explicit `package_only` boolean, the way the
updater-only domain carries `updater_only` [Observed: host_update.go:34-35]. It binds: package
name, version string, architecture, SHA256 digest, byte size, unpacked installed size, package
build sequence, a strictly increasing sequence, minimum helper build, minimum engine and
console build floors, ring, audience, rollout percentage and salt. It shares no fields with
`cybrrd.release.v1` or `cybrrd.host-updater.v1`.

[Proposed] Paths: the manifest is served at `<ring>/package.json` and the package at
`package/<sha256>/linux-<arch>/brrdhostutils.deb`, mirroring the updater's digest-addressed
layout [Observed: host_update.go:193]. Shipped helpers read exactly two manifest paths
[Observed: updater.go:259-260; host_update.go:166], so no older helper ever fetches the
package path; and if a package manifest were served at `updater.json` by mistake, strict
parsing refuses it before any fetch [Observed: manifest.go:122-180]. Open decision 4 confirms
the path and assigns the release identities.

*Alternative considered:* extending the updater-only manifest with package fields. Rejected:
older helpers refuse unknown fields, so the extension could not reach them, and a mixed
manifest blurs the one-artifact-per-domain separation the source states [Observed:
host_update.go:34-35].

### 2. Sequence state instead of wall-clock authority, with the residual stated

[Decided: reviewer, 7 Dec 2026] The package manifest carries no expiry date. Freshness and
anti-rollback rest on the sequence number plus the compiled floors, so package delivery
never depends on a GPS-derived clock. The accepted cost: if a unit's record of the last
sequence is lost or restored from an older copy, a replayed older manifest could install an
older signed package (never unsigned bytes, never the images or the helper).

[Proposed] The seen-state lifecycle rests on those floors, as the updater-only replay floors
already do [Observed: host_update.go:180-182]: it starts at a compiled minimum sequence
floor — the mechanism the helper's own build floor already uses [Observed:
host_update.go:30-32] — so first contact refuses anything older than the first published
sequence; it advances to a verified manifest's sequence at receipt, before install; it is
fsynced with its directory [Observed: storage.go:108-145]; corrupt state halts the package
path with a receipt and never silently reinitialises; and a separate applied-build floor
refuses any manifest naming a package build below the highest ever installed.

[Proposed] The accepted cost in detail: while seen-state is intact, a replayed old signed
manifest is refused. If the seen-state is lost or restored from an older copy, freshness
cannot be proven: a manifest between that copy and the true latest that was validly signed
would be accepted. What such a replay can cause: installation of an older, validly signed,
add-only package, at or above the compiled floor — never unsigned bytes, never workload
changes, never a helper swap. What it cannot cause: anything outside the package constraints
in `package-install-safety`. Expiry verified against OS time and expiry verified against the
engine's trusted clock were considered and not chosen. [Observed: every existing domain
carries expiry and time checks — host_update.go:47-59 — so this is a deliberate deviation.]

[Decided: reviewer, 7 Dec 2026] On corrupt or unreadable seen-state the unit halts visibly,
and recovers only from a newer signed manifest above the highest build ever installed. It
does not wait for an operator and does not reset from the compiled floor. Staying halted
until an operator acts, and reinitialising from the compiled floor, were considered and not
chosen.

[Proposed] Halting on corrupt seen-state is a denial of service by local corruption, because
all package work on that unit stops until recovery. The halt is recorded in the attempt
receipt and the public halt record — `/var/lib/brrdfeeder/package_outcome.json`, a location
independent of the seen-state file, written by atomic replace with fsync of the file and its
directory [Observed: the helper's atomic-write discipline, storage.go:108-145] — with an
error code, so the condition is visible from outside without an operator. If the record's
location is itself unwritable, the halt still takes effect and the write failure is
reported; the guarantee covers corruption of the seen-state, not a wholly unwritable
filesystem.

#### Recovery build history

[Proposed] The helper SHALL own a root-private record named `package-build-history.json` in its
durable updater state directory, separate from seen-state, the transaction journal, the package
database and all package-owned files. It SHALL identify the package, format version and either
proven “never installed” or the greatest confirmed numeric package build. An integrity check SHALL
cover the complete record. Removal, purge, rollback, helper replacement and installation of a
legitimate older build SHALL preserve its maximum. Only the helper SHALL write it, under the updater
lock.

[Proposed] Before the first possible package transaction, the helper SHALL durably establish the
never-installed value only at a proven first introduction of the package capability with a known
package-free baseline and a healthy database consistent with that baseline. The same automatic rule
SHALL apply to every node. An absent file, empty database, removal entry, old helper version or
fresh copy of seen-state SHALL NOT establish first use. If the unit cannot distinguish first
introduction from lost history, it SHALL take the unknown-history halt below.

[Proposed] After dpkg completes and all checks in “Installed” pass, but before confirming the
transaction, reporting success, clearing the journal or allowing rollback/removal, the helper SHALL
persist the maximum of the prior record and the verified signed package build. The journal SHALL
retain the signed build identity and enough verification evidence to finish that update after
interruption. Write a complete checksummed record to a private temporary file in the same directory,
fsync the file, atomically rename it over the destination and fsync the directory before confirming.
After a cut the final path SHALL contain the complete old or new record. Under the same lock,
reconcile the pending transaction first and repeat the maximum update idempotently before releasing
it. A failed candidate that never passed installation verification SHALL NOT advance history. If the
installation outcome or record integrity cannot be established, halt visibly before any further
package mutation.

[Proposed] For corrupt seen-state, the recovery build floor SHALL be the maximum of the compiled
**package build** floor, the verified historical maximum (no build term for proven never installed),
and the current installed build when present in a healthy database. Match the exact database package
identity and version to a verified signed manifest for that installed digest to obtain its numeric
package build. Version strings and manifest sequences are distinct from package builds. Reconcile
any unfinished install first. A healthy database with no package entry or a removal entry
contributes no current build. A lower current build leaves the historical maximum intact. An
unexplained database/history conflict, including a current build above the record with no
reconcilable transaction, makes history uncertain. Require an otherwise eligible newer signed
manifest with a build **strictly greater** than the established floor, enforce the separate compiled
sequence floor and clear the halt only after confirmed installation and durable history update.

[Proposed] Missing, unreadable, invalid or untrustworthy history (including an old copy or a known
gap in install coverage) SHALL keep the unit halted with `package_history_unknown` even if the
database reports a current version, a removal or no entry. Both sources unavailable SHALL give the
same halt. With intact history but a missing, damaged or unreadable database, or an installed
version whose build cannot be verified, halt with `package_database_unavailable` and retain the
historical bound. The helper SHALL publish the halt and reason in the attempt receipt and in
`/var/lib/brrdfeeder/package_outcome.json`, following the existing unwritable-outcome rule. Each
normal tick SHALL re-evaluate the evidence automatically. While the floor or the database needed to
verify installation remains unavailable, every offer leaves the halt visible. No tick SHALL create
replacement history from the compiled floor, clear the halt on receipt alone, or require an operator
or per-node procedure.

### 3. The package check rides the existing host-update tick

[Proposed] Fielded units invoke `poll-updater` on the host-update timer; the new helper
performs the package check in that same mode, after the helper self-update check, and never in
a tick that serviced a helper swap — mirroring the existing rule that host code waits for a
later independent tick [Observed: updater.go:95-99]. The image poll mode gains nothing. No
unit file changes. The whole operation respects the unit's five-minute start timeout
[Observed: units/brrdfeeder-host-update.service:13]; work that cannot finish in a tick
continues on the next.

The helper self-update check keeps its existing clock gate, because the updater-only domain
carries expiry and its verification is the fielded contract [Observed:
host_update.go:141-143]. The package check is not gated by it: when the clock gate defers the
helper check, the package check still runs.

### 4. Workload compatibility is checked from the helper's own record

[Proposed] The manifest's engine and console build floors are compared against the helper's
durable applied-build record [Observed: storage.go:72-87; package.go:465-467] — never against
live containers, the status file or the console store, each of which would reintroduce a
workload dependency. If the record is absent, the package is refused.

*Alternative considered:* inspecting image labels live. Rejected: the console store is
reached through the console account, which fails when that account's runtime is absent — an
observed failure mode of the image path.

### 5. What rollback honestly is, for an add-only package

[Proposed] Full restoration of arbitrary dpkg side effects cannot be promised: reinstalling a
`.deb` or re-running dpkg does not undo conffile edits, dependency changes, script effects or
database state in general. What is promised instead is exact, and the package is constrained
to make it true:

- The prior state is one of two things: the previous version installed, or no package
  installed. Restoring it means reinstalling the retained previous package, or purging.
- That is exact for the package **files** because the package is self-contained
  (`package-install-safety`): no conffiles, no dependencies beyond what a fielded unit
  already has, a fixed file list in one package-owned directory that a purge removes.
- It is **not** exact for persistent data: purging removes the package's data with it, and
  reinstalling restores files, not data. The state in question for Release A is the
  observation store, which the slot specification defines as rebuildable from live
  observation — presence is never trusted from disk at start, and history is bounded and
  observational. The data contract is open decision 2, with three options: (a) state is
  disposable — rollback and removal discard it and the store rebuilds, with the loss of
  observational history stated plainly; (b) state outlives the package in a directory the
  package does not own, with a schema rule that an older version refuses a newer store
  cleanly — the slot specification already requires a reader to refuse an unknown newer
  schema — and an older writer that refuses to write a newer store; (c) state is backed up
  and restored around install, with the backup's size, verification and failure semantics
  to define. The first cut sidesteps the question: it has no persistent state at all.
- The helper keeps its own digest receipt for what is installed, because dpkg records the
  version and per-file checksums, not the `.deb` digest [Observed: dpkg's status database];
  the receipt decides the no-op case and provides evidence of which digest is installed.
- Verification after install executes nothing from the package: dpkg's file verification,
  the file list and digests. A package that later includes a running program or a service
  is a trust expansion (decision 10, open decision 3).
- Space is budgeted for reality: the manifest declares byte size and unpacked installed
  size, and the check covers both plus the retained rollback copy; disk exhaustion during
  unpack is a defined failure that the journal drives to rollback.
- Maintainer scripts run under the helper's command bound; a script that fails or hangs is
  killed, the attempt is failed, and rollback runs (decision 10).
- Journal and phase transitions are fsynced with their parent directories [Observed:
  storage.go:108-145]; power loss at any point leaves the next tick continuing from the last
  recorded phase.
- Recovery is bounded: three failed rollback attempts end in a terminal recovery-failed
  state that retains the journal and records operator review. Two failed install attempts
  of one digest quarantine it, as the image path does [Observed: updater.go:24]; the failure
  history caps at 32 entries; a locked package database, a transport error or an unfinished
  tick is a defer, not a failure.

### 6. Space, size and tick budget

[Proposed] The manifest declares the package byte size and the unpacked installed size. The
helper refuses to download when free space on the private state directory is below both plus
the retained rollback copy. The image reserve is metadata-only by design [Observed:
resources.go:13-15]; a package's sizes are known, so a real check is possible. External
commands keep the existing five-minute bound [Observed: updater.go:31-46]. A download that
cannot finish in one tick is resumed on the next without consuming an attempt.

### 7. Independence

[Proposed] The package poll, install, rollback and receipts shall not use the engine status
reader, the clock-trust gate, the console inspection, or the console URL — the four observed
image-path dependencies [Observed: updater.go:154-212,359-368; updater.go:316;
package.go:93-123]. The present image-path dependencies that are out of scope are recorded in
open question 8, facts only.

### 8. Cohorts

[Observed] The fielded helper (compiled floor 7) accepts a higher-build updater-only
manifest, so those units take step 1 unattended and then step 2 — unless its attempt history
holds 32 attempted executables, which refuses further self-updates regardless of the manifest
[Observed: host_update.go:187-192]. [Observed] An older fielded helper (compiled floor 4)
runs the same channel code and also accepts a higher build — but its poll requires a running
engine and a trusted clock [Observed: host_update.go:141-143], and its units treat a clock
defer as a failed service (they predate the defer exit status). Units failing those
conditions cannot take step 1; no workaround is designed here (open question 6).

### 9. The first cut is provably inert

[Decided: reviewer, 7 Dec 2026] The first cut is delivered as a Debian package through
dpkg.

[Proposed] The first published helper build installs a package whose only content is one
regular, non-executable data file in one named directory, with a fixed owner and mode: no
maintainer scripts, no triggers, no service or unit files, no executables, no setuid or
setgid bits, no file capabilities, nothing outside the named directory, and no persistent
state. The helper inspects the package before unpacking — its control members and data
member list — and refuses one that violates any of these constraints, plus the remaining
dpkg side effects: hard links and all symbolic links; device nodes, FIFOs and sockets;
member paths that are absolute, contain `..`, canonicalise outside the named directory, or
duplicate another member; conffiles, diversions and alternatives; and any path already
owned by another installed package. "Installed" is verified by the helper alone: package
database state, the file list and the digests; nothing from the package is executed
(`package-install-safety`).

[Proposed] One side effect is outside the package and cannot be refused by inspecting it:
triggers owned by **other** installed packages, which the package manager fires for
certain destination paths (manual pages, library paths, desktop and icon caches, unit
directories and the like). This is the accepted cost of delivering the first cut as a
Debian package through dpkg. The first cut's destination is
therefore `/usr/share/brrdhostutils`, chosen so that no installed package's trigger watches
it. This is established on a clean fielded image by reading every registered trigger
interest — `grep -hE '^(interest|activate)' /var/lib/dpkg/info/*.triggers` — and confirming that no interest
covers the destination or an ancestor of it; a fixture installs the inert package and
shows from the package-manager log that no trigger ran. Inertness with dpkg cannot be
proven a priori: what the helper proves is its own package's content, and what the audit
and fixture prove is the destination on that image. That boundary is stated plainly.

That single run proves: manifest signing and serving, the self-update, the package
manifest fetch and verification, the download, the space check, the pre-unpack inspection,
the transaction, the receipts, and rollback when verification is made to fail. The real
package contents are staged after it, under the slot-architecture specification's
releases.

### 10. The real package's additions are trust expansions

[Proposed] No new operating-system privilege is needed: the helper already runs as root
[Observed: launcher.py:128-140; main.go:78-80]. What step 2 adds is root execution of
package-controlled code — maintainer scripts, and later the package's own running program
and service. Each is a named trust expansion of the signing and publication boundary:
scripts are confined to the package's own files, directory and service; forbidden from
workload or updater files, device rules and listening sockets; idempotent and
non-interactive; bounded by the helper's command bound. The running program and the service
carry the same boundary and each needs the reviewer's approval under open decision 3.
Prevention is by package review before publication; detection is by the post-install byte
comparison and quarantine. The first cut ships none of this at all (decision 9).

This change owns the delivery mechanics — transport, transaction, rollback and receipts;
the slot-architecture change refers here for them.

## Risks / Trade-offs

- [dpkg is not transactional] → the add-only constraints make the file rollback exact; data
  is governed by open decision 2 and the first cut has none; journal, retained previous
  package and purge are the recovery; proven by power-loss fixtures at each phase.
- [A published package manifest is visible to every helper] → older helpers refuse it by
  strict parsing and never fetch its path; proven by a fixture.
- [Five-minute tick budget] → work continues across ticks without consuming attempts; proven
  by a slow-download fixture.
- [Disk pressure from unpacked files and retained packages] → size-declared manifests and a
  real space check covering unpacked size.
- [A defective new helper could break updates] → the supervisor and the retained previous
  executable restore it locally [Observed: launcher.py:79-125]; the package never touches
  that machinery.
- [Root maintainer scripts] → a named trust expansion, confined, reviewed, detected after
  the fact; the first cut has none.
- [The route depends on approvals that do not exist yet] → nothing is signed or published by
  this change; the checklist in the tasks names each approval as the reviewer's.

## Open decisions

One list, no duplicates, ordered by how much each blocks. The ordering follows the recheck
audit: data correctness and root-code safety come before real content; signing first.
Repository placement is item 8 and build-history evidence is item 9.

1. **[Open] The host-artifact signing endpoint and publication approvals.** Source prepares
   unsigned metadata only and requires separate approval [Observed:
   host_update.go:293-299]. Blocks all publication of both steps. Each act is the
   reviewer's, through the existing rings.
2. **[Open] Data lifecycle and rollback contract.** Purge deletes the package's data;
   reinstall restores files, not data. The Release A state is the observation store,
   rebuildable from live observation, with bounded observational history. Options with
   consequences: (a) state is disposable — rollback and removal discard it, the store
   rebuilds, and the loss of observational history is stated plainly; (b) state outlives the
   package in a directory the package does not own, with a schema rule that an older
   version refuses a newer store cleanly (the slot specification already requires a reader
   to refuse an unknown newer schema) and an older writer that refuses to write a newer
   store; (c) state is backed up and restored around install, with the backup's size,
   verification and failure semantics to define. The first cut needs none of this: it has
   no persistent state.
3. **First-cut form and root trust.** [Decided: reviewer, 7 Dec 2026] The inert first cut
   is delivered as a Debian package through dpkg. What that form gives: the package
   database entry, recorded file ownership, standard removal, and the transaction the real
   host utilities will use. Its accepted cost: the pre-unpack inspection, and inertness
   resting on the per-image trigger audit and the no-trigger fixture. [Open] The root-trust
   part: explicitly approve executing package-controlled code as root — the real package's
   maintainer scripts, running program and service are each a trust expansion needing this
   decision.
4. **[Open] Manifest path and release identities.** Confirm `package.json` and the
   digest-addressed package path; assign the helper build, package version and sequence.
   Current helpers have compiled floors 4 and 7 and refuse self-updates at a full 32-entry
   attempt history.
5. **[Open] Transaction and recovery contract.** Approve installed/failed/rolled-back as
   specified (decision 5), including the bounded recovery-failed terminal state, what
   rollback does not promise, and the data decision above.
6. **[Open] Stranded cohort handling.** Units that cannot take step 1: older helpers'
   engine/clock gates, full attempt histories; count unknown; one known unit is handled by
   hand by the reviewer.
7. **[Open] Real-package sizes and margins.** Set the byte-size cap, unpacked budget and
   rollback margin once the real package is measured, including any state backup the data
   decision requires.
8. **[Open] Repository placement and image-path defects.** Placement is administrative: one
   OpenSpec tree exists, under `Component/brrdhostutils/openspec/`, while the code this
   change touches is mostly under `Component/aviary/release-system/`. The image-path
   defects stay out of scope, facts only: the image poll requires the engine's GPS-derived
   trusted clock [Observed: updater.go:244-247]; the image poll fails when the console is
   down [Observed: updater.go:316; package.go:21-64]; the apply health gate uses the fixed
   install-time console address [Observed: package.go:93-123].
9. **[Open] Evidence of complete package build history.** The proposed helper-owned
   maximum has to start from a provable first-use baseline and survive every confirmed
   install. An integrity check detects damage but cannot date an intact old copy. Which
   evidence should every unit use automatically?
   - Use the durable record from a verifiable, one-time introduction before the first
     possible package install. If first use or continuity cannot be proved, including
     after known loss or restoration of the record, recovery stays visibly unavailable.
   - Also maintain an independent monotonic witness initialized at that same proven
     baseline and advanced at every confirmation. It can establish the floor after loss
     of the primary record, at the cost of another durability and crash-reconciliation
     contract. Loss of both proofs still leaves the unit visibly halted.
