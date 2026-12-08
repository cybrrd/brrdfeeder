<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

Step 1 of the delivery route: a package-capable helper reaches helpers already in the field
through the existing signed updater-only channel, and the contract it must keep once there.

## ADDED Requirements

### Requirement: Step 1 uses the existing updater-only channel
[Decided: reviewer, 7 Dec 2026] A new helper build SHALL reach fielded helpers only through the existing signed updater-only manifest: one standalone executable, SHA256-pinned, architecture-matched, self-tested, with a build sequence above each helper's compiled floor. No other delivery path for the helper SHALL be added.

#### Scenario: Fielded helper takes a higher build
- **WHEN** a fielded helper polls and a signed updater-only manifest names a build above its compiled floor with a hash-verified executable for its architecture
- **THEN** the helper executable is replaced and the ownership receipt records the new digest

#### Scenario: Build at or below the floor
- **WHEN** the updater-only manifest names a build at or below the helper's compiled floor
- **THEN** nothing is installed and the poll records the refusal

### Requirement: Step 1 is conditional on the fielded attempt history
[Observed: release-system/host_update.go:187-192,207-210] Step 1 SHALL reach only units whose fielded helper attempt history is below the cap: a helper with 32 attempted executables refuses a further self-update whatever the manifest says, and a new sequence or salt does not reset the count.

#### Scenario: Full history refuses
- **WHEN** a fielded helper has 32 attempted executables in its history and a valid higher-build manifest is published
- **THEN** the helper refuses the update and records that review is required

#### Scenario: Below the cap proceeds
- **WHEN** a fielded helper has 31 attempted executables in its history and a valid higher-build manifest is published
- **THEN** the helper accepts the update

### Requirement: The new helper keeps the supervisor contract
[Proposed] The new helper SHALL answer the existing self-test and build-seq invocations with the established reply formats, SHALL write the same host transaction journal fields the installed supervisor reads, and SHALL NOT replace the supervisor, the launcher or the installed units.

#### Scenario: Self-test and identity unchanged
- **WHEN** the new helper is installed
- **THEN** its self-test reply and build-seq output keep the established formats

#### Scenario: Interrupted swap
- **WHEN** power is lost during the executable swap
- **THEN** the installed supervisor restores the previous executable locally at the next start

#### Scenario: No unit or launcher change
- **WHEN** the new helper is installed
- **THEN** the installed units and the launcher are byte-identical to before

### Requirement: Helpers without package support refuse the package manifest
[Proposed] A helper without package support that receives a package manifest or package bytes SHALL refuse without changing state: no journal, no download, no partial install. Refusal by strict parsing SHALL happen before any fetch.

#### Scenario: Package manifest served as the updater manifest
- **WHEN** a helper without package support receives a host-package manifest where its updater-only manifest is expected
- **THEN** parsing is refused and no state changes

#### Scenario: Foreign schema
- **WHEN** a manifest with an unknown schema string is offered
- **THEN** it is refused before any download

### Requirement: A tick runs at most one swap
[Proposed] The helper self-update and a package install SHALL NOT run in the same tick: when one is serviced, the other SHALL wait for a later tick. A helper swap SHALL NOT run while a package transaction is active.

#### Scenario: Helper swapped this tick
- **WHEN** a tick replaced the helper executable
- **THEN** any pending package work waits for a later tick

#### Scenario: Package transaction active
- **WHEN** the helper self-update check runs while a package transaction is active
- **THEN** the swap is deferred to a later tick
