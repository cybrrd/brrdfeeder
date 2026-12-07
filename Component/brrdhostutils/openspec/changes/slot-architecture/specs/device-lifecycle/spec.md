<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

[Proposed] Specify how each slot responds to changes after installation.

## ADDED Requirements

### Requirement: L01 Present at boot

[Proposed] **Release B.** brrd-hostd SHALL reconcile current inventory before publishing a fresh binding.

#### Scenario: Receiver already connected

- [Proposed] **WHEN** boot enumeration finds one eligible model
- [Proposed] **THEN** bind its current attachment, ready — “Receiver found during startup.” Management and both containers may start independently.

### Requirement: L02 Arrival after startup

[Proposed] **Release B.** brrd-hostd SHALL reconcile additions with no utility open.

#### Scenario: Late arrival

- [Proposed] **WHEN** an eligible sensorpack arrives in an empty slot
- [Proposed] **THEN** bind it, ready — “Device connected and available.” The other slots and management continue. Use M06 for subsequent engine confirmation.

### Requirement: L03 Removal

[Proposed] **Release B.** brrd-hostd SHALL commit invalidation of a departed attachment and reconsider alternatives within 500 ms of receipt of its removal notification. The short bound limits the time readers could act on a disconnected receiver. A missed notification follows the 45-second reconciliation schedule. Both bounds are trial values until measured on a bench unit.

#### Scenario: Last receiver removed

- [Proposed] **WHEN** the only receiver disappears
- [Proposed] **THEN** clear the binding, empty — “Receiver disconnected; waiting for a supported receiver.” Withdraw current GPS evidence. Management, update and recovery remain available; do not stop either container.

### Requirement: L04 Return

[Proposed] **Release B.** brrd-hostd SHALL treat a returned device as a new observation and qualify it again.

#### Scenario: Unplug and reconnect

- [Proposed] **WHEN** the sole eligible model returns after a recorded removal
- [Proposed] **THEN** create a new binding generation, ready — “Receiver reconnected.” Preserve the preference and history. Unaffected jobs continue.

### Requirement: L05 Same-model exchange

[Proposed] **Release B.** brrd-hostd SHALL record the observed exchange and select a replacement of the same model without reconfiguration.

#### Scenario: Second puck

- [Proposed] **WHEN** another puck with the same model key arrives after the first leaves
- [Proposed] **THEN** bind the new attachment with the same key, ready — “Replacement receiver found.” Management and other jobs continue. If the individual identity cannot be distinguished, report an observed reconnect.

### Requirement: L06 Different supported replacement

[Proposed] **Release B.** brrd-hostd SHALL re-evaluate recognition, rank and profile on a change of model.

#### Scenario: Board replaces a puck

- [Proposed] **WHEN** the puck leaves and the supported board qualifies
- [Proposed] **THEN** bind the board with its own profile, ready — “Using the available board; puck disconnected.” The tools and unrelated jobs continue. Discard the prior receiver’s live measurements.

### Requirement: L07 Refusal

[Decided: Slots 26, 42–43] **Release B.** brrd-hostd SHALL refuse an unsupported device presented for a restricted job. Explain the refusal and name the supported models.

#### Scenario: Unsupported receiver

- [Proposed] **WHEN** a receiver candidate is attributable to the GPS job with no other candidate and fails recognition
- [Proposed] **THEN** leave the slot unbound, unsupported — “This receiver is unsupported.” List allowed models. Preserve host networking, other jobs and management. With a valid occupant, show the refusal on the candidate and keep the existing binding.

### Requirement: L08 Competing candidates

[Proposed] **Release B.** The candidate list SHALL include all candidates with their eligibility, rank and reason. Bind at most one. Among interchangeable qualified units of the winning model retain the currently eligible attachment, otherwise take the first observed eligible arrival by local sequence. Never persist that attachment as a preference.

#### Scenario: Two eligible receivers

- [Proposed] **WHEN** two supported models are present in automatic mode
- [Proposed] **THEN** bind the preferred model, ready — “Two receivers found; board preferred.” Mark the other available, keep management and other jobs running. Simultaneous inventory receives distinct transient observation ordinals.

### Requirement: L09 Bus peripheral without a job

[Proposed] **Release A.** The unit SHALL distinguish a device present outside the slots from a candidate refused for a job.

#### Scenario: Case electronics

- [Proposed] **WHEN** a hub and case serial controller appear beside an active receiver
- [Proposed] **THEN** leave the receiver binding and active state intact. Show the peripherals as “Present; no slot applies.” All jobs continue. An empty bus observation can only say “Device has not been seen”; it cannot diagnose a power-only cable.

### Requirement: L10 Fault while bound

[Proposed] **Release B.** brrd-hostd SHALL retain the identity of a still-present failed occupant for diagnosis. Mark it ineligible for use and seek a healthy fallback. Loss of sky alone is a fix condition, independent of device failure.

#### Scenario: Receiver I/O fails

- [Proposed] **WHEN** fresh correlated evidence reports a read fault and there is no eligible alternative
- [Proposed] **THEN** retain the diagnostic binding, faulted — “Receiver present; data read failed.” Stop advertising usable GPS. Keep the engine process, tools and other jobs available. On recovery requalify; with a healthy fallback bind it and keep the fault on the failed candidate.

### Requirement: L11 Observe receiver changes

[Decided: reviewer, 7 Dec 2026] **Release A.** brrd-hostd SHALL record and report GPS candidates present at boot and their arrival, departure, return, replacement or fault. Compare observed devices with the catalogue without selecting or assigning one. (Addendum 4, lines 11–15.)

#### Scenario: Board arrives beside a working puck

- [Proposed] **WHEN** the supported board is observed beside a puck in current engine use
- [Proposed] **THEN** show both observed models if qualified, or the ambiguous bridge if qualification is pending. Report “Engine using puck” only on correlated evidence. Otherwise show “Engine receiver unconfirmed”. Arrival, removal or fault changes observations only.
