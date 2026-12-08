<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

Step 2: how the host package (`brrdhostutils.deb`) is named and trusted, fetched, installed,
rolled back and reported on a fielded unit, and the independence its path must have from the
running workload.

## ADDED Requirements

### Requirement: The package manifest is its own signed domain
[Proposed] The host package SHALL be named by a manifest in a new signed domain, distinct from the image release domain and the updater-only domain, carrying an explicit package-only boolean and signed by the existing pinned keyring. The image and updater-only manifests SHALL NOT gain package fields.

#### Scenario: Boolean required
- **WHEN** a manifest without the package-only boolean is offered
- **THEN** it is refused and no state changes

#### Scenario: Image manifest cannot carry a package
- **WHEN** the image release manifest is extended with package fields
- **THEN** every helper, old and new, refuses it

### Requirement: The package manifest has its own path
[Proposed] The manifest SHALL be served at `<ring>/package.json` and the package at `package/<sha256>/linux-<arch>/brrdhostutils.deb` — distinct from the image path `<ring>/release.json` [Observed: release-system/updater.go:259-260] and the helper path `<ring>/updater.json` [Observed: release-system/host_update.go:166].

#### Scenario: Older helpers never fetch the package path
- **WHEN** either fielded helper build polls
- **THEN** it requests only the image and helper manifest paths and never the package path

#### Scenario: Package bytes are digest-addressed
- **WHEN** the package is published
- **THEN** its URL contains its SHA256, so no manifest can redirect the fetch

### Requirement: What the package manifest binds
[Proposed] The package manifest SHALL bind the package name, version string, architecture, SHA256 digest, byte size, unpacked installed size, package build sequence, a strictly increasing sequence, the minimum helper build, and the minimum engine and console build floors, with ring, audience, rollout percentage and salt.

#### Scenario: Wrong architecture
- **WHEN** the manifest's architecture does not match the host
- **THEN** the package is refused with a recorded reason

#### Scenario: Workload floor
- **WHEN** the helper's durable record of applied engine build is below the manifest's engine floor
- **THEN** installation is refused with a recorded reason

### Requirement: No wall-clock authority gates the package path
[Decided: reviewer, 7 Dec 2026] The package manifest carries no expiry date; freshness and anti-rollback rest on the sequence number plus the compiled floors. The package poll, install and rollback SHALL NOT require the engine's clock-trust report or any GPS-derived time.

#### Scenario: Engine stopped
- **WHEN** the engine is not running and no clock report exists
- **THEN** the package poll and install proceed

#### Scenario: Replay refused
- **WHEN** a package sequence at or below the durable seen-state is offered again
- **THEN** it is refused as a replay

### Requirement: The seen-state lifecycle
[Proposed] The durable seen-state SHALL start at a compiled minimum sequence floor — the mechanism the helper's own build floor already uses [Observed: release-system/host_update.go:30-32] — advance to a verified manifest's sequence before install, and be fsynced with its directory. Corrupt seen-state SHALL halt the package path with a receipt, never silently reinitialise. A recorded applied-build floor SHALL refuse manifests naming a package build below the highest ever installed.

#### Scenario: First contact
- **WHEN** no seen-state exists
- **THEN** only a manifest at or above the compiled sequence floor is accepted

#### Scenario: Corrupt state halts
- **WHEN** the seen-state file is unreadable or invalid
- **THEN** the package path halts with a receipt and no install happens

### Requirement: Corruption halts visibly
[Proposed] Halting on corrupt seen-state is a denial of service by local corruption: all package work stops on that unit until something recovers it. The halt SHALL be recorded in the attempt receipt and the public outcome record with an error code, so the condition is visible from outside without an operator. Recovery follows the decided rule: only a newer signed manifest above the recovery floor.

#### Scenario: Halt is visible
- **WHEN** the package path halts on corrupt seen-state
- **THEN** the public outcome record names the halt and its error code, and no operator action was needed to record it

#### Scenario: Older state restored
- **WHEN** seen-state is restored from an older copy and a validly signed manifest between that copy and the true latest is replayed
- **THEN** it is accepted — the residual consequence the reviewer accepted with the no-expiry decision

### Requirement: The halt record is durable and independent
[Proposed] The public halt record SHALL be written to `/var/lib/brrdfeeder/package_outcome.json`, a location independent of the seen-state file, by atomic replace with fsync of the file and its directory [Observed: the helper's atomic-write discipline, release-system/storage.go:108-145]. If that location is itself unwritable, the halt SHALL still take effect and the write failure SHALL be reported; the guarantee covers corruption of the seen-state, not a wholly unwritable filesystem.

#### Scenario: Halt record survives seen-state corruption
- **WHEN** the seen-state file is corrupted, a tick runs, and the halt record is read back
- **THEN** the record is intact at its path and names the halt with its error code

#### Scenario: Halt record location unwritable
- **WHEN** the halt record's location cannot be written
- **THEN** the package path still halts, the write failure is reported, and no install happens

### Requirement: Recovery from corrupt seen-state
[Decided: reviewer, 7 Dec 2026] On corrupt or unreadable seen-state the unit SHALL halt visibly and SHALL recover only from a newer signed manifest above the highest build ever installed. It SHALL NOT wait for an operator and SHALL NOT reset from the compiled floor.

#### Scenario: Older manifest refused while halted
- **WHEN** the seen-state is corrupt and an older signed manifest is offered
- **THEN** it is refused and the halt remains

#### Scenario: Newer manifest clears the halt
- **WHEN** the seen-state is corrupt and a newer signed manifest above the highest build ever installed is offered
- **THEN** it is installed and the halt is cleared

### Requirement: The recovery floor survives seen-state corruption
[Proposed] Before confirming an install, the helper SHALL atomically persist the greatest verified package build in independent, purge-safe history. Recovery SHALL require a newer signed manifest above the maximum of that history, the verified current package build if installed, and the compiled package build floor. If history cannot be established or the package database is unusable, the unit SHALL remain visibly halted. Design decision 2 specifies the write and reconciliation rules.

#### Scenario: Never installed with a proven baseline
- **WHEN** the seen-state is corrupt, the compiled package build floor is 5, the intact first-use record says never installed and the healthy database has no package entry
- **THEN** a valid signed manifest for build 5 is refused and the halt remains. An otherwise eligible newer signed manifest for build 6 installs, records 6 and clears the halt.

#### Scenario: Intact history and installed package
- **WHEN** the seen-state is corrupt, the compiled build floor is 5 and both the history and the healthy database identify build 12
- **THEN** a newer sequence offering build 12 or lower is refused. An eligible newer signed manifest for build 13 installs, records 13 and clears the halt.

#### Scenario: Removal preserves the highest build
- **WHEN** the helper confirmed build 12, then the package was removed, and the seen-state is corrupt (exercise both a removal entry and no package entry after purge in a healthy database)
- **THEN** the record still says 12. A signed offer of build 11 is refused, and an eligible newer signed manifest for build 13 installs and clears the halt.

#### Scenario: Database unavailable with intact history
- **WHEN** the seen-state is corrupt, the record says 12 and the database is missing, unreadable or damaged
- **THEN** the attempt receipt and public outcome show a halt with `package_database_unavailable` across ticks, including offers of 11 and 13. No install starts. Once a healthy database is available, build 11 is still refused and an eligible newer signed manifest for build 13 installs and clears the halt.

#### Scenario: History unavailable with intact database
- **WHEN** the seen-state is corrupt and the historical record is missing or fails its integrity check after build 12, with a healthy database showing either build 9 or a removal
- **THEN** offers of builds 11 and 13 both leave the unit visibly halted with `package_history_unknown` across restarts. No install or new baseline is written. Neither the current version nor removal establishes the maximum.

#### Scenario: Both recovery sources unavailable
- **WHEN** the seen-state is corrupt and the history and database are both missing or damaged, including the case where all three files are absent after earlier use
- **THEN** the attempt receipt and public outcome show `package_history_unknown` on successive ticks even with a valid signed higher build. The unit performs no install and creates no empty history.

#### Scenario: Older installation after a newer build
- **WHEN** build 12 was confirmed, then build 9 legitimately became current after an older seen-state was restored, and the seen-state subsequently becomes corrupt (repeat with rollback to 9)
- **THEN** the history remains 12 although the database reports 9. With fresh manifest sequences, signed builds 10 and 12 are refused and an eligible signed build 13 installs, records 13 and clears the halt.

#### Scenario: Power cut at the history write
- **WHEN** build 9 is confirmed, then verified build 12 reaches the history update and power is cut before replacement, after replacement before directory sync, or after directory sync before confirmation or journal cleanup
- **THEN** restart finds a complete 9 or 12 and reconciles the transaction before another operation. Confirmed 12 always has a durable floor of at least 12. After confirmation and seen-state corruption, build 11 is refused and an eligible newer signed build 13 installs and clears the halt. An indeterminate transaction stays visibly halted.

### Requirement: The package path is independent of the web interface
[Proposed] The package poll, install, rollback and receipts SHALL NOT require the web interface running, the console container running, the console account's runtime, or the console's address.

#### Scenario: Console stopped and address changed
- **WHEN** the web interface container is stopped and its address is unreachable
- **THEN** the package still installs and its receipts are written

### Requirement: Fetching the package
[Proposed] The helper SHALL fetch the manifest and package over credential-free HTTPS with redirects refused and size caps enforced. Downloaded bytes SHALL hash to the manifest digest, and the helper SHALL refuse to download when free space is below the manifest's byte size plus its unpacked installed size plus the retained rollback copy.

#### Scenario: Digest mismatch
- **WHEN** the downloaded bytes do not hash to the manifest digest
- **THEN** the attempt fails and nothing is installed

#### Scenario: Insufficient space
- **WHEN** free space is below the declared sizes plus the rollback copy
- **THEN** the attempt is deferred with a recorded reason

### Requirement: Package transactions never overlap other updates
[Proposed] A package transaction SHALL NOT run while an image or helper-executable transaction is active and SHALL NOT read or write image-transaction state. Other transactions SHALL NOT run while a package transaction is active.

#### Scenario: Image transaction active
- **WHEN** an image transaction journal is active
- **THEN** the package check defers to a later tick

#### Scenario: Package transaction active
- **WHEN** an image poll tick fires while a package transaction holds the updater lock
- **THEN** the image poll defers and retries on its next tick

### Requirement: The package transaction journal
[Proposed] Before install, the helper SHALL journal the previous package digest (or "absent") and the candidate digest in the root-private updater directory, with phases prepared, installing, verifying and confirmed. The journal and every phase transition SHALL be fsynced with its parent directory, as the helper's atomic writes already are [Observed: release-system/storage.go:108-145].

#### Scenario: Power lost during install
- **WHEN** power is lost after the journal is written and before the outcome
- **THEN** the next tick finds the journal and completes or rolls back the install

#### Scenario: Power lost between phases
- **WHEN** power is lost at any phase transition
- **THEN** the next tick continues from the last fsynced phase

#### Scenario: Journal cleared on success
- **WHEN** a package is confirmed installed
- **THEN** no package journal remains and the receipt states the applied digest

### Requirement: Installed
[Proposed] "Installed" SHALL mean: dpkg completed; dpkg's recorded version matches the manifest; the helper's digest receipt records the installed package digest; dpkg's file verification reports no altered files; and the installed file list matches what the helper inspected before unpacking. Verification SHALL NOT execute anything from the package.

#### Scenario: Verification failure rolls back
- **WHEN** the version dpkg records does not match the manifest after install
- **THEN** the install is failed and the previous package state is restored

#### Scenario: Altered files fail verification
- **WHEN** dpkg's file verification reports an altered installed file
- **THEN** the install is failed and the previous package state is restored

#### Scenario: Nothing from the package is executed
- **WHEN** the first cut is verified as installed
- **THEN** the helper used only package database state, the file list and digests, and nothing from the package ran

### Requirement: Failed and rolled back
[Proposed] "Failed" SHALL mean a step did not complete while the unit is in a defined state, with the attempt counted. "Rolled back" SHALL mean the prior installed state of the package files is restored: the previous version reinstalled, or the package purged when none was installed. Persistent data is not restored by either (open decision 2); the first cut has none.

#### Scenario: First install failure
- **WHEN** a candidate fails on a unit with no previous package
- **THEN** the candidate is purged and the unit reports the absent state

#### Scenario: Locked package database
- **WHEN** the package database is held by another process
- **THEN** the attempt defers without consuming a failure attempt

### Requirement: Installed-digest evidence
[Proposed] The helper SHALL keep its own receipt binding the installed package digest and version, because dpkg records the version and per-file checksums, not the package file digest [Observed: dpkg's status database]. The receipt SHALL decide the no-op case.

#### Scenario: No-op poll
- **WHEN** the helper's receipt matches the manifest's digest and version
- **THEN** nothing is installed and a no-op receipt is written

### Requirement: Rollback restores the prior installed state
[Proposed] The helper SHALL retain the verified previous package file and its digest until the candidate is confirmed, and SHALL restore locally: reinstall the previous version, or purge when none was installed. Rollback retries SHALL be bounded: after three failed attempts the transaction enters a terminal recovery-failed state that retains the journal and records that operator review is required.

#### Scenario: Restore without network
- **WHEN** a candidate fails and the previous package is retained
- **THEN** the previous version is reinstalled locally and the workload is untouched

#### Scenario: Recovery gives up
- **WHEN** three rollback attempts have failed
- **THEN** the transaction stops retrying, retains the journal and records operator review

### Requirement: Attempt limits and quarantine
[Proposed] Two failed attempts of the same package digest SHALL quarantine that digest: later polls of it SHALL report quarantined without installing. The failure history SHALL cap at 32 entries, after which operator review is required. A new sequence or salt SHALL NOT reset quarantine.

#### Scenario: Two failures quarantine
- **WHEN** two attempts of one digest have failed
- **THEN** subsequent polls of that digest report quarantined and install nothing

#### Scenario: History cap
- **WHEN** the failure history reaches 32 entries
- **THEN** package installation stops and records that operator review is required

### Requirement: Maintainer script failure and hang
[Proposed] Maintainer scripts SHALL run under the helper's existing command bound. A script that fails, or is killed at the bound for hanging, SHALL leave the transaction in the failed state and trigger rollback. No script SHALL be retried within the same attempt.

#### Scenario: Script fails
- **WHEN** a maintainer script exits nonzero
- **THEN** the install is failed and rollback runs

#### Scenario: Script hangs
- **WHEN** a maintainer script exceeds the command bound
- **THEN** it is killed, the install is failed and rollback runs

### Requirement: Receipts and outcomes
[Proposed] Each package poll and install SHALL write bounded receipts recording phase, error code, HTTP status, whether network was attempted, and the package digest and version. Receipts SHALL NOT contain URLs, response bodies or raw error text. A public outcome record SHALL state the package result.

#### Scenario: Failure receipt
- **WHEN** an attempt fails
- **THEN** the receipt names the phase and an error code only

#### Scenario: Outcome states the result
- **WHEN** a package is applied, rolled back, quarantined or recovery-failed
- **THEN** the public outcome record states which

### Requirement: Work continues across ticks
[Proposed] Package work SHALL respect the host-update unit's start timeout and the per-command bound. A transport error, an interrupted download or an unfinished tick SHALL be a defer, not a counted failure, with progress retained.

#### Scenario: Slow download
- **WHEN** a package download does not finish within a tick
- **THEN** the partial download is retained and the next tick resumes it

#### Scenario: Transport error defers
- **WHEN** the manifest or package fetch fails transiently
- **THEN** the attempt defers without consuming a failure attempt
