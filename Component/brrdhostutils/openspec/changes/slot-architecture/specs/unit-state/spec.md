<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

[Proposed] Specify the local event history and consistent read contract.

## ADDED Requirements

### Requirement: S01 Unit-local state tables

[Decided: Brief 9; host service 40–42] **Release A.** brrd-hostd SHALL observe changes on the host and project local state tables for the utilities and services. Reads of the published tables must be independent of new discovery or interrogation of upstream data sources.

#### Scenario: Two concurrent readers

- [Proposed] **WHEN** one utility reads GPS state through brrd-core while the other reads container status through brrd-core
- [Proposed] **THEN** both can read published state without triggering discovery or polling either container.

### Requirement: S02 Ordered changes and consistent reads

[Proposed] **Release B.** brrd-hostd SHALL append the event kinds in the design’s v1 encoding to one durable ordered unit stream. Apply complete revisions to the documented tables. Readers implement snapshot and follow-after-cursor from read-only SQLite transactions with explicit resynchronisation for a retention gap.

#### Scenario: Concurrent switch

- [Proposed] **WHEN** candidate selection changes while a reader retrieves multiple tables
- [Proposed] **THEN** return one revision containing either complete selection. Following from that revision delivers every subsequent committed change or an explicit gap.

### Requirement: S03 Replay, retention and recovery

[Proposed] **Release B.** All logical rows SHALL be rebuilt from the retained stream base and suffix. Bound retained history by bytes and age, disclose its range and intentional loss, and preserve replay continuity across reboot and supported upgrades.

#### Scenario: Interrupted compaction

- [Proposed] **WHEN** power fails while retiring old history
- [Proposed] **THEN** recover the old complete base and suffix or the verified replacement, including deletions. Replaying to the same revision gives identical rows without inspecting hardware.

### Requirement: S04 Independent freshness

[Proposed] **Release A.** brrd-hostd SHALL publish writer lifecycle and per-source coverage. Readers compute row freshness and its operator label using the accepted four-layer vocabulary in design.md, including when the writer cannot answer.

#### Scenario: Service disappears without a stop record

- [Proposed] **WHEN** a reader opens after an unclean stop or during replay
- [Proposed] **THEN** it reads the last committed rows and their observation ages directly. A reader distinguishes the writer’s lifecycle and lease from the source’s coverage. It displays retained stale evidence as “Last known” and missing evidence as “Unavailable”. An old active row is never proof of present use.

### Requirement: S05 Local SQLite authority

[Decided: reviewer, 7 Dec 2026] **Release A.** The unit SHALL use one local SQLite database for observed events, views and checkpoints. Only brrd-hostd writes it. Readers open SQLite directly in read-only mode, including when brrd-hostd is stopped. The daemon offers no serving interface for reads. The catalogue consists of signed files per model outside SQLite. (Addendum 1, lines 7–11; Addendum 2, line 12.)

#### Scenario: Reader opens during a commit

- [Proposed] **WHEN** a reader inspects the latest slot revision while brrd-hostd commits a change
- [Proposed] **THEN** the reader can see one complete revision with read-only access. It cannot change the catalogue or the observed rows. After stopping brrd-hostd, start a new reader and retrieve that revision directly from disk with its last-observed time and freshness label.

### Requirement: S06 Reconciliation and evidence provenance

[Proposed] **Release A.** brrd-hostd SHALL subscribe before enumerating. Compare host observations with the tables every 45 seconds and on source recovery. The period is a trial value until measured on a bench unit. Commit each verified mismatch as a missed-event record with its correction. Every row carries the evidence source, method (event or reconcile), last observation time, boot ID and counter defined by S07.

#### Scenario: Removal notification is lost

- [Proposed] **WHEN** a receiver leaves between two completed passes and its removal notification is lost
- [Proposed] **THEN** the next successful pass observes absence, invalidates the reported legacy attachment, and records the missed event and correction together. Show when absence was confirmed by reconcile. A failed pass preserves last-known evidence and reports the coverage gap.

### Requirement: S07 Boot-scoped ordering and durable current state

[Proposed] **Release A.** Each record SHALL carry a boot identifier and a strictly increasing per-boot counter recoverable after a same-boot daemon restart. Keep current state in memory and SQLite. Use embedded SQLite in WAL mode, commit bounded batches of transitions and rollups, and recover committed state after power loss. See [event batch limits](../../design.md#event-batch-limits).

#### Scenario: Reader starts before the writer after power loss

- [Proposed] **WHEN** the unit loses power with a receiver marked active, restarts without it and has no trusted clock
- [Proposed] **THEN** a fresh read-only client sees the last committed row, its previous boot and unverified age. Current presence is unknown until a new observation. The next successful inventory records absence with current-boot provenance. Restart the daemon in that same boot and verify its counter advances beyond the last committed value.

### Requirement: S08 Bounded observational history

[Proposed] **Release A.** Read-only snapshots and bounded, ordered observation history SHALL be available from the same SQLite transaction. Retain a complete current snapshot through pruning or power loss. Disclose the first retained revision and retired count. No cursor service or replay command is required.

#### Scenario: History limit reached in observation mode

- [Proposed] **WHEN** a size or age limit is reached while the engine is operating
- [Proposed] **THEN** retire complete old commits, retain recent evidence and the current revision, and show the retained interval in both tools. Reopening after a writer stop requires no binding or selection service.
