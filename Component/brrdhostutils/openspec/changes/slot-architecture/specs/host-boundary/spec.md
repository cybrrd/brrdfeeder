<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

[Proposed] Specify the boundary between host decisions and engine evidence.

## ADDED Requirements

### Requirement: H01 GPS handoff and port ownership

[Proposed] **Release B.** brrd-hostd SHALL publish the qualified GPS attachment at the engine’s existing host transport boundary. Distinguish published, mapped and verified in use. Use passive model evidence for host qualification. Preserve the current mapping if a new candidate cannot be identified.

#### Scenario: Busy bridge

- [Proposed] **WHEN** a busy shared-ID bridge appears without sufficient passive match evidence
- [Proposed] **THEN** show “Receiver identification pending; bridge identity is shared and the port is in use.” Preserve a known working mapping. Do not certify a new board from its bridge ID or the old receiver’s fix.

### Requirement: H02 Engine continuity

[Decided: Host service 48, 55; Brief 53] **Release A.** The engine SHALL keep running on the receiver it has when brrd-hostd stops.

#### Scenario: Service stopped during reception

- [Proposed] **WHEN** brrd-hostd exits while the engine is using a connected receiver
- [Proposed] **THEN** its open transport remains usable. No stop dependency, revocation, restart or reselection follows the service exit. Management identifies stale observations.

### Requirement: H03 Container observation

[Decided: Host service 48, 56; Brief 53–54] **Release A.** The unit SHALL observe and show the status of the engine and brrdhouse. brrd-hostd has no container lifecycle control.

#### Scenario: Console unavailable

- [Proposed] **WHEN** the web console stops with the engine still running
- [Proposed] **THEN** the tools report each container separately, including observation time and cause if known. The service issues no container command to repair it.

### Requirement: H04 Management during degraded operation

[Decided: Brief 36–39; baseline 1.1–1.2, 1.8 (76–77, 83)] **Release A.** Management, uninstall, recovery and unattended updates SHALL remain available under a GPS hold. Show actual legacy holds until the engine meets the baseline. H13 covers reception and Green clearance.

#### Scenario: No receiver or sky

- [Proposed] **WHEN** the engine is waiting for GPS during a package recovery
- [Proposed] **THEN** tools explain the observed hold and recovery can finish. Display “Engine waiting for GPS fix” if evidenced, with source and age. If the reason cannot be verified, display it as unknown.

### Requirement: H05 Independent witness

[Decided: Host service 48, 56] **later (engine release).** The engine SHALL monitor brrd-hostd independently and report loss of service upstream.

#### Scenario: Observer unavailable

- [Proposed] **WHEN** the engine observes a missed service deadline
- [Proposed] **THEN** the engine’s own status records the failure. At the later alert stage it reports the failure upstream independently of brrd-hostd.

### Requirement: H06 GPS diagnostics

[Proposed] **Release A.** Both tools SHALL show host-observed receiver identity and reason separately from engine-reported measurements imported from the existing status file. Show satellites used, HDOP, fix quality, rating, source time and clearance to the extent supported by fresh evidence. A display rating derived from reported fields cannot grant Green clearance. Unknown is distinct from zero. A Release A reader takes a fresh snapshot on request.

#### Scenario: No fresh GPS status

- [Proposed] **WHEN** the engine supplies only an aggregate count or the report expires
- [Proposed] **THEN** label missing fields unknown and previous measurements last known. Never synthesise a per-system breakdown or repeated new readings.

#### Scenario: Restricted mapping access

- [Decided: reviewer, 14 Dec 2026] **WHEN** Release A observes a receiver on a stock 0.9.1 unit and cannot inspect the private runtime mapping or the engine’s open port
- [Decided: reviewer, 14 Dec 2026] **THEN** both tools show port owner unknown and engine receiver unconfirmed. The host observer cannot prove “port held by the engine” on this stock layout. That positive case belongs to a later engine release in which the engine reports what it holds.

#### Scenario: Attached receiver with frozen measurements

- [Proposed] **WHEN** the receiver stays attached, the same running engine holds its port and reports degraded GPS and stale position for hours to days, and status reports repeat the last sample time, satellite count and HDOP
- [Proposed] **THEN** both utilities show receiver present, degraded GPS and stale position. Apply the restricted-access result on stock units. Show “Measurements have not advanced since” with the last successful sample time. Label the frozen count and HDOP “Last known” with the last evidenced sample time. A later report or import cannot move that time forward.

### Requirement: H07 Telemetry custody

[Decided: reviewer, 7 Dec 2026] **Release A.** Local NATS functionality is outside the slot architecture. A local NATS server with JetStream for buffered telemetry is a deferred future option. The engine already keeps unsent telemetry in its own on-disk outage spool. brrd-hostd SHALL NOT hold, buffer or forward telemetry. (Addendum 2, lines 7–10; nats_publisher.rs lines 176–210, 430–478; outage_spool.rs lines 269–330.)

#### Scenario: Uplink unavailable

- [Proposed] **WHEN** the uplink fails while devices continue to change
- [Proposed] **THEN** slot transitions remain readable locally. The engine retains eligible unsent telemetry in its own spool. No telemetry payload enters the host state database.

### Requirement: H08 Engine authority and state reporting

[Decided: reviewer, 7 Dec 2026] **Release A.** The engine alone SHALL read the receiver stream and supply GPS measurements, including fix quality, satellites used and receiver time. It decides whether to run and transmit. brrd-hostd never reads the stream or commands the engine. As the unit’s state agent, it records and publishes host observations and engine reports through SQLite state tables for local readers. See [readers](../../design.md#release-a-gps-reports). (Addendum 3, lines 7–15.)

#### Scenario: Receiver present and engine stopped

- [Proposed] **WHEN** the host confirms the receiver is present but the engine has stopped reporting and its exit is witnessed
- [Proposed] **THEN** readers can see the fresh host inventory and the last evidenced legacy mapping and independently labelled last-known engine readings, or unknown measurements if none were recorded. brrd-hostd neither probes the serial stream nor claims clearance.

### Requirement: H09 Engine adoption of a table binding

[Proposed] **later (engine release).** The engine SHALL open SQLite read-only and read one committed GPS slot revision. Resolve the published binding generation to an authorised device exposed inside the container. Verify current boot, freshness, eligibility and attachment at open. Report the generation actually in use. A host path or change to a row alone cannot grant access to a replacement device.

#### Scenario: Consumer upgrades from the legacy mapping

- [Proposed] **WHEN** a legacy engine starts on a qualified receiver, followed by a ringed engine with binding-table support
- [Proposed] **THEN** the legacy consumer uses the host-prepared device mapping. The new consumer validates the committed generation and reports uptake only after it has the usable transport. If the mapping is pending, it reports that reason. Once attached, daemon loss leaves the engine using that receiver and independently deciding clearance from fresh measurements.

### Requirement: H10 Observation without control

[Decided: reviewer, 7 Dec 2026] **Release A.** brrd-hostd SHALL write only its own observational state. Installation, operation, stopping, crashing and removal of the observer leave the legacy device rules, helpers, timers, engine mapping and both containers operating exactly as before. It writes no input consumed by the existing engine or host helpers. (Addendum 4, lines 11, 21–24.)

#### Scenario: Observer installed then removed

- [Proposed] **WHEN** a unit with a working puck and a hand-written rule receives the observer package, then the observer crashes, restarts and is removed
- [Proposed] **THEN** the engine keeps its receiver and invocation. Foreign and product device rules, container configuration, pre-start hooks and legacy timer state match their pre-install values. Native legacy hotplug behaviour continues.

### Requirement: H11 Continuity after binding cutover

[Decided: reviewer, 7 Dec 2026] **Release B.** Following transfer to the new binding owner, the engine SHALL keep running on its connected receiver if brrd-hostd stops. (Addendum 4, lines 13–15.)

#### Scenario: Writer exits after takeover

- [Proposed] **WHEN** the engine has confirmed use of the published mapping and brrd-hostd exits
- [Proposed] **THEN** the engine invocation and usable receiver transport persist. The utilities still read the last committed revision with its age.

### Requirement: H12 Follow changes to reported GPS state

[Proposed] **Release B.** brrdctl SHALL provide cursor-based follow using the H06 source and S02 read contract. See [follow timing](../../design.md#follow-timing).

#### Scenario: Follow crosses a retention gap

- [Proposed] **WHEN** the running reader falls behind the history floor
- [Proposed] **THEN** emit a gap, take a fresh snapshot and resume from its revision. A fresh report is visible within the stated follow latency.

### Requirement: H13 Receive through a GPS hold

[Decided: Brief 36–39; baseline 1.1–1.5 (76–80)] **later (engine release).** The engine SHALL remain responsible for deciding transmission. Keep Wi-Fi and Bluetooth reception available on eligible hardware through a GPS hold. Use effective clearance at capture for Green admission. Keep uncleared payloads only in bounded local memory and never promote them on recovery. Retain accepted clear captures for replay with their original time and provenance even while GPS remains on hold.

#### Scenario: Both scanning radios receive without GPS clearance

- [Proposed] **WHEN** a functioning receiver loses its fix while both scanning radios are receiving
- [Proposed] **THEN** continue local reception and decoding while gating new Green admissions. Management, recovery and permitted prior-evidence replay continue.

### Requirement: H14 Richer engine measurements

[Proposed] **later (engine release).** The versioned engine-origin report described in the design SHALL be introduced through the engine rings. Qualify faster diagnostics and per-constellation values only with producer evidence.

#### Scenario: Engine supplies a generation-tagged sample

- [Proposed] **WHEN** a compatible new report identifies its engine invocation, binding generation and source time
- [Proposed] **THEN** the host tables associate its nullable vitals and clearance with that binding. An old or uncorrelated sample remains last known.
