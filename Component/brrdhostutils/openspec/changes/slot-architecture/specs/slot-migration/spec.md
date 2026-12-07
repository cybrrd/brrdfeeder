<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

[Proposed] Specify how field installations acquire one binding authority.

The mechanics of unattended delivery are specified separately in the host package delivery change.

## ADDED Requirements

### Requirement: U01 One unattended delivery

[Decided: Brief 15–17, 39; host service 52–53] **Release A.** brrdtools, brrd-hostd and supporting files SHALL be delivered through brrdhostutils.deb. Containers remain a separate download. Existing installations must receive host changes without a local administrator or a GPS fix.

#### Scenario: Image-updated installation lacks host helpers

- [Proposed] **WHEN** the normal update cycle reaches an eligible legacy unit
- [Proposed] **THEN** the authenticated host delivery installs the package and begins GPS observation even with no receiver. No enrolment or custom unit configuration is required.

### Requirement: U02 Transactional ownership transfer

[Proposed] **Release B.** Ownership transfer SHALL follow the migration sequence in the design. Preserve intentional local policy, unknown files and recoverability. An interrupted attempt or retry must converge with at most one product binding writer per slot. See [migration retries](../../design.md#migration-retries).

#### Scenario: Local rule and interruption

- [Proposed] **WHEN** a hand-written rule claims the GPS alias and power fails during adoption
- [Proposed] **THEN** preserve the rule byte for byte. Resume or restore a single verified owner, report a conflict where necessary, keep management and subsequent updates available.

### Requirement: U03 Adopt an observed installation

[Proposed] **Release B.** The upgrade SHALL verify the installed Release A package, compatible signed catalogue and database schema, readable last commit, single incumbent GPS owner and a recoverable previous configuration before switching binding authority. A documented no-device observation is sufficient; a fix and running console are unnecessary.

#### Scenario: Upgrade with no receiver

- [Proposed] **WHEN** a compatible Release A unit with a verified legacy owner receives Release B while GPS is absent
- [Proposed] **THEN** preserve the observation history, migrate once under U02 and publish an empty slot. If authority is disputed, commit deferred with reason, leave the verified legacy owner in place and keep maintenance available.
