<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Tasks

## 1. Fixtures without hardware

- [ ] 1.1 Old-helper refusal: a helper build without package support is offered the package manifest, both where its updater-only manifest is expected and at the package manifest's own path, and refuses with no state change
- [ ] 1.2 Path closure: both fielded helper builds request only `release.json` and `updater.json`; the package path is never fetched; a package manifest served at `updater.json` is refused before any fetch
- [ ] 1.3 Strict parsing: unknown fields, duplicate keys and trailing bytes in a host-package manifest are refused
- [ ] 1.4 Independence: with the engine stopped, no clock report, the web interface stopped and its address unreachable, the package still installs
- [ ] 1.5 Workload floor: a manifest above the helper's durable applied-build record is refused; a missing record is refused
- [ ] 1.6 Seen-state: first contact accepts only at or above the compiled sequence floor; corrupt state halts with a receipt; state restored from an older copy accepts a replayed signed manifest within the window, recorded as the accepted cost of the no-expiry decision
- [ ] 1.28 Corrupt-seen-state recovery fixtures: exercise proven never installed, intact history and database, removal/purge, unavailable database, unavailable history, both unavailable, and an older install or rollback after a newer build. Check the strict historical build floor, visible halt reasons and automatic recovery only on a verified newer install. Interrupt the atomic history write and confirmation at each boundary and verify the floor on restart.
- [ ] 1.7 Attempt history: a fielded helper at 31 attempted executables takes a higher build; at 32 it refuses with a review-required receipt; a new sequence does not reset the count
- [ ] 1.8 Failed install rolls back: a post-install version mismatch or an altered-file finding restores the previous package state
- [ ] 1.9 First-install failure: a failing candidate on a unit with no previous package is purged
- [ ] 1.10 Maintainer scripts: a script that fails, and a script killed at the command bound for hanging, each leave the failed state and trigger rollback
- [ ] 1.11 Disk exhaustion during unpack reaches the defined failed state and the next tick rolls the transaction back
- [ ] 1.12 Locked package database defers without consuming an attempt
- [ ] 1.13 Power loss at each phase — before journal, during install, during verify, during rollback — the next tick continues from the last fsynced phase
- [ ] 1.14 Attempt limits: two failures quarantine the digest; a new sequence does not reset it; the 32-entry cap stops installation
- [ ] 1.15 Space check: a manifest whose byte size, unpacked size and rollback copy exceed free space defers
- [ ] 1.16 Digest receipt decides the no-op; the receipt names the installed digest and version
- [ ] 1.17 Purge removes every owned file from the fixed list and the package directory; an unsatisfied dependency is refused before dpkg runs; removing and reinstalling the first cut leaves no data, because none was written
- [ ] 1.18 An out-of-bounds maintainer-script write is detected by the post-install comparison and quarantined
- [ ] 1.19 Three failed rollback attempts reach the terminal recovery-failed state with the journal retained
- [ ] 1.20 A transport error and an interrupted download defer without consuming an attempt; the partial download resumes
- [ ] 1.21 The package touches nothing out of bounds: engine and console Quadlets, configuration, credentials, device rules, helper, launcher and units are byte-identical after install and after rollback
- [ ] 1.22 Receipts carry phase, error code, HTTP status and digest only — no URLs, bodies or raw errors
- [ ] 1.23 Pre-unpack inertness: the helper inspects the package's control and data members and refuses maintainer scripts, declared triggers, conffiles, diversions and alternatives, service or unit files, executables, setuid or setgid bits, file capabilities, hard links and all symbolic links, device nodes, FIFOs and sockets, non-regular members, and paths that are absolute, contain `..`, canonicalise outside the named directory, duplicate another member, or are already owned by another installed package — all before unpacking
- [ ] 1.24 Nothing from the package is executed: first-cut verification uses only package database state, the file list and digests
- [ ] 1.25 A corrupt-seen-state halt is recorded in the attempt receipt and the public halt record with an error code, visible without an operator
- [ ] 1.26 Halt-record durability: corrupt the seen-state, run a tick, read the intact halt record from its independent path; separately, with the record's location unwritable, the halt still takes effect and the write failure is reported
- [ ] 1.27 Trigger audit: on a clean fielded image, list every registered trigger interest and confirm none covers the first cut's destination or an ancestor; install the inert package and show from the package-manager log that no trigger ran

## 2. The helper build

- [ ] 2.1 Keep the supervisor contract: self-test reply, build-seq output and journal fields unchanged; the launcher and units are byte-identical after a self-update
- [ ] 2.2 Implement the package manifest fetch and verification: domain, boolean, keyring, fields, floors, sequence, path
- [ ] 2.3 Implement the seen-state lifecycle and the compiled sequence floor
- [ ] 2.4 Implement the download, digest check, space check and resumable ticks
- [ ] 2.5 Implement the transaction, rollback, digest receipt, attempt limits and receipts
- [ ] 2.6 Prepare unsigned publication metadata for the package manifest, as the updater-only publisher does
- [ ] 2.7 Implement the pre-unpack package inspection and the inertness refusal
- [ ] 2.8 Add the strict validator gate to the repository's continuous integration

## 3. The package

- [ ] 3.1 Build the smallest package: one inert regular data file in one named directory (the audited, trigger-free destination), fixed owner and mode, no scripts, triggers, services, executables, setuid bits or capabilities
- [ ] 3.2 Record its manifest fields: digest, byte size, unpacked size, version, architecture, floors
- [ ] 3.3 The real package contents, service and catalogue: a separate change under the slot-architecture specification, reviewed against the root-script trust boundary before any script ships

## 4. On a bench unit

- [ ] 4.1 Step 1: the bench unit takes the helper update; the receipt, host state and build-seq report the new build
- [ ] 4.2 Step 2: the smallest package installs, verified by the helper alone; the outcome record states applied and nothing from the package ran
- [ ] 4.3 Rollback on the bench: verification forced to fail; the previous state is restored; the workload is untouched
- [ ] 4.4 Removal: after removing the package, the unit behaves as before
- [ ] 4.5 Run `openspec validate host-package-delivery --strict` and record exit 0, `valid: true` and zero issues

## 5. Publication prerequisites — facts and approvals, each the reviewer's

- [ ] 5.1 The host-artifact signing endpoint exists and is validated (source records it as not yet approved)
- [ ] 5.2 Publication ledger and per-ring records agreed
- [ ] 5.3 Ring order: an isolated dev proof precedes staging and general; the same proved digests are promoted without rebuilding
- [ ] 5.4 Dev-ring evidence: the fixture set of task group 1 plus the bench proofs of task group 4
- [ ] 5.5 What proves a unit took the helper: the ownership receipt's new digest, the host state's build, the helper's build-seq report, and the attempt receipt
- [ ] 5.6 What proves rollback: the retained previous executable restored, the supervisor's receipt, and the rollback attempt receipt
- [ ] 5.7 General-ring rollout: cohort percentage and salt fixed as the percentage rises
- [ ] 5.8 Field observation through receipts and outcome records; evidence carries no positions, serial numbers or addresses
- [ ] 5.9 Record the count of units that did not take step 1 for the reviewer

## Workflow follow-up

- Archive the change after review.
