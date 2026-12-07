<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

[Proposed] Specify how the unit reconciles declared jobs and supported models.

## ADDED Requirements

### Requirement: M01 Three restricted jobs

[Decided: Slots 11–17, 22, 37] **Release A.** Each unit SHALL declare exactly three jobs: Wi-Fi Remote ID scanning, Bluetooth Remote ID scanning, and position and time. Each permits one supported sensorpack at a time. A sensorpack is a device model. The catalogue declares which models can do each job. A binding reconciles that declaration with hardware observed on this unit. State describes the result in plain words.

#### Scenario: Inventory starts with no sensors

- [Proposed] **WHEN** all three jobs are declared and the fresh inventory is empty
- [Proposed] **THEN** each implemented job has an empty binding and a reason. Deferred jobs are labelled outside this release’s coverage.

### Requirement: M02 Model identity and profile

[Decided: Slots 23–26, 39–43; Brief 41] **Release A.** The unit SHALL recognise devices by model. Record and show available individual details locally for diagnosis. Never use serial number, hardware address, interface name, port, network address or install-time value as selection policy. Each entry declares recognition, slot, profile and operator notes. Apply the profile’s requirements and capabilities.

#### Scenario: Replacement has different identifiers

- [Proposed] **WHEN** a qualified unit appears under a new device name
- [Proposed] **THEN** its model remains eligible with the same profile. The diagnostics reflect the current observation.

### Requirement: M03 Catalogue and bundles

[Decided: Slots 27, 38, 52–53, 60–61; inventory 119] **Release A.** The system SHALL maintain one catalogue. Each supported model has an onboarding bundle holding platform requirements and operating information. Deliver catalogue updates to installed units.

[Decided: reviewer, 7 Dec 2026] Deliver signed per-model files in the host package as one verified catalogue. Adding a model requires a package release. O3 defines catalogue approval and withdrawal.

#### Scenario: Newly approved model arrives in the field

- [Proposed] **WHEN** the unit installs a compatible host package containing the approved model and observes a match in a covered slot
- [Proposed] **THEN** it recognises the new model without enrolment or local edits.

### Requirement: M08 Shared-catalogue engine release

[Decided: Slots 27, 38, 52–53, 60–61; inventory 119] **later (engine release).** In the shared-catalogue phase the engine SHALL accept only catalogued models for participating slots.

#### Scenario: Engine filters its own candidates

- [Proposed] **WHEN** an engine with shared-catalogue support sees an eligible-looking radio absent from the signed catalogue
- [Proposed] **THEN** it refuses that radio even if its driver supports capture. A supported radio can still be chosen by that engine.

### Requirement: M09 Published bindings in the single-decider release

[Decided: Slots 27, 38, 52–53, 60–61; inventory 119] **later (engine release).** In the single-decider phase brrd-hostd SHALL publish the bindings and the engine uses exactly those.

#### Scenario: Discovery and published binding differ

- [Proposed] **WHEN** a current published binding names one of two eligible radios
- [Proposed] **THEN** the engine uses only that binding. If the transport is unavailable it reports the failure without independently selecting the other radio.

### Requirement: M04 Tools share an authority

[Decided: Slots 28, 47; host service 52–54; Brief 51] **Release B.** brrd-config and brrdctl SHALL use brrd-core for slot reads and selection. brrd-hostd mediates changes and is the single configuration writer. Both tools offer select, unselect and reselect by model.

#### Scenario: Selection from either tool

- [Proposed] **WHEN** an operator selects a supported model in one utility
- [Proposed] **THEN** both show the same declared choice and independently observed effective binding.

### Requirement: M05 Default and operator preference

[Proposed] **Release B.** With no selection, brrd-hostd SHALL use catalogue preference order over eligible models. Prefer a qualified Adafruit Ultimate GPS board over a puck. Pucks remain supported and discouraged. Persist a model selection as a preference. If absent or faulted, use the best eligible fallback, name the missing preference, and restore it on return. See [selection commits](../../design.md#selection-commits).

#### Scenario: Board, puck and an operator preference

- [Proposed] **WHEN** both receivers qualify and the operator selects the puck, unselects it, then selects it again
- [Proposed] **THEN** show both candidates throughout. Publish puck, board, puck in order with operator or automatic reason. Repeating the same request has no additional effect.

### Requirement: M06 Host readiness and engine use

[Decided: Slots 45; host service 56] **Release A.** The unit SHALL report ready from host evidence and active only from engine evidence of use of the bound sensorpack.

#### Scenario: Engine still reports a previous receiver

- [Proposed] **WHEN** a qualified attachment is present while engine evidence is old or cannot identify its attachment
- [Proposed] **THEN** show ready, explain that engine use is unconfirmed, and timestamp the last engine report separately.

### Requirement: M07 RBM-0008 identity

[Decided: reviewer, 7 Dec 2026] **Release A.** RBM-0008 SHALL identify “Adafruit Ultimate GPS Breakout - 66 channel w/10 Hz updates - PA1616S”; the supplied module name is “MediaTek MTK3339”. The observed Silicon Labs CP2102N USB to UART Bridge Controller reports 10c4:ea60. Its shared ID alone cannot identify this model. See [board form and recognition evidence](../../design.md#catalogue-and-reconciliation). (Addendum 1, lines 15–17; Addendum 2, lines 14–16.)

#### Scenario: Shared bridge in two products

- [Proposed] **WHEN** a non-GPS device presents the same bridge descriptor
- [Proposed] **THEN** list the bridge as observed, refuse board qualification and preserve any eligible receiver.

### Requirement: M10 Radio-slot adoption

[Proposed] **later (radios).** The unit SHALL apply the catalogue, selection and lifecycle rules to the Wi-Fi and Bluetooth scanning jobs after GPS proof. Extend reporting, preserve the uplink guard, then transfer each radio owner at its qualified cutover. Repeat L01–L10 for each scanning job.

#### Scenario: Radio replacement after radio cutover

- [Proposed] **WHEN** a selected Bluetooth adapter departs and a supported replacement model appears
- [Proposed] **THEN** invalidate the old binding, apply the catalogue rule and show why the replacement is ready or active. Wi-Fi, management and existing network ownership continue.
