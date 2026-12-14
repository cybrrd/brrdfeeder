<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Acceptance registration

[Proposed] Register these witnesses before implementation. A pass requires the binding, reason, freshness and continuity described in the named scenario. Run lifecycle cases with both utilities closed during the change and compare their reports afterwards. Repeat for each radio at its release stage.

| Capability / scenario | Requirement | Stage | Evidence to retain |
|---|---|---|---|
| slot-model / Inventory starts with no sensors | M01 | Release A | Declared jobs and coverage |
| slot-model / Replacement has different identifiers | M02 | Release A | Same key with changed observed details |
| slot-model / Newly approved model arrives in the field | M03 | Release A | Independently audited catalogue pull request with match and non-match evidence, profile and operator instructions. Verify signed files together in the host package and witness the model match. After withdrawal, confirm that an existing use continues with a warning and the observer reports the model ineligible for new use. |
| slot-model / Engine filters its own candidates | M08 | later (engine release) | Later shared-catalogue engine refuses uncatalogued candidate |
| slot-model / Discovery and published binding differ | M09 | later (engine release) | Later single-decider engine uses only published assignment |
| slot-model / Selection from either tool | M04 | Release B | Same revision in both utilities |
| slot-model / Board, puck and an operator preference | M05 | Release B | Candidate list and three ordered preference changes |
| slot-model / Engine still reports a previous receiver | M06 | Release A | Host-ready revision and independent engine report |
| device-lifecycle / Receiver already connected | L01 | Release B | Boot inventory and first current snapshot |
| device-lifecycle / Late arrival | L02 | Release B | Arrival time and resulting binding |
| device-lifecycle / Last receiver removed | L03 | Release B | Removal, empty slot and successful management operation |
| device-lifecycle / Unplug and reconnect | L04 | Release B | Two distinct attachment generations |
| device-lifecycle / Second puck | L05 | Release B | Old and replacement observations |
| device-lifecycle / Board replaces a puck | L06 | Release B | Changed profile and cleared measurements |
| device-lifecycle / Unsupported receiver | L07 | Release B | Refusal reason, allowed list and untouched uplink |
| device-lifecycle / Two eligible receivers | L08 | Release B | Winner, runner-up and selection reason |
| device-lifecycle / Case electronics | L09 | Release A | Peripherals present with no slot transition |
| device-lifecycle / Receiver I/O fails | L10 | Release B | Recorded failure, fallback or recovery and independent jobs |
| unit-state / Two concurrent readers | S01 | Release A | Reader revisions and discovery-call count |
| unit-state / Concurrent switch | S02 | Release B | Pinned multi-table result and replayed cursor suffix |
| unit-state / Interrupted compaction | S03 | Release B | Identical row digests and preserved history floor after interruption |
| unit-state / Service disappears without a stop record | S04 | Release A | Stopped, starting, expired, disconnected-source and no-snapshot displays |
| host-boundary / Busy bridge | H01 | Release B | Lookalike, busy port and actual engine attachment evidence |
| host-boundary / Service stopped during reception | H02 | Release A | Engine invocation and continuing receiver data across daemon loss |
| host-boundary / Console unavailable | H03 | Release A | Independent container observations, no lifecycle commands |
| host-boundary / No receiver or sky | H04 | Release A | No-fix recovery receipt and separately staged reception witness |
| host-boundary / Observer unavailable | H05 | later (engine release) | Engine-reported loss and separately authorised upstream receipt |
| host-boundary / No fresh GPS status | H06 | Release A | Raw values with source age, missing fields and last-known labels |
| host-boundary / Attached receiver with frozen measurements | H06 | Release A | [Decided: reviewer, 14 Dec 2026] On stock 0.9.1 both tools show port owner unknown and engine receiver unconfirmed. The host observer cannot prove “port held by the engine” there. Defer that positive case to a later engine release with an engine holder report. [Proposed] Show the present receiver, degraded GPS, stale position and last advancing sample time. Frozen satellites used and HDOP carry “Last known”. |
| slot-migration / Image-updated installation lacks host helpers | U01 | Release A | Stock installation receipt, host package identity and recovery without sky |
| slot-migration / Local rule and interruption | U02 | Release B | File ownership inventory, preserved local rule and idempotent retry |
| slot-model / Shared bridge in two products | M07 | Release A | Board and lookalike with the same bridge ID and stock strings, including an occupied port. Both yield unconfirmed candidates on USB evidence alone, regardless of serial. Record the source of any higher confidence. |
| unit-state / Reader opens during a commit | S05 | Release A | Single writer, fresh read-only opens during operation and after exit, signed bundles outside SQLite |
| unit-state / Removal notification is lost | S06 | Release A | One missed-event record and correction, evidence time and method, failed scan distinguished from absence |
| unit-state / Reader starts before the writer after power loss | S07 | Release A | Last committed revision, boot ID and ordering, unknown cross-boot age and fresh confirmation |
| host-boundary / Uplink unavailable | H07 | Release A | Engine spool custody and payload-free host state |
| host-boundary / Receiver present and engine stopped | H08 | Release A | Separate host and engine sources, last reading age and no receiver access by brrd-hostd |
| host-boundary / Consumer upgrades from the legacy mapping | H09 | later (engine release) | Host mapping for legacy consumer, read-only binding revision and confirmed attachment for ringed engine |
| device-lifecycle / Board arrives beside a working puck | L11 | Release A | Candidate inventory and independent evidence of the actual consumer |
| unit-state / History limit reached in observation mode | S08 | Release A | Bounded history, atomic snapshots and offline reader |
| host-boundary / Observer installed then removed | H10 | Release A | Ownership diff, invocation and receiver continuity |
| host-boundary / Writer exits after takeover | H11 | Release B | Engine and receiver continuity under the new owner |
| host-boundary / Follow crosses a retention gap | H12 | Release B | Bounded follow from fresh source and explicit resnapshot |
| host-boundary / Both scanning radios receive without GPS clearance | H13 | later (engine release) | Ring evidence of both radio pipelines during hold |
| host-boundary / Engine supplies a generation-tagged sample | H14 | later (engine release) | New report correlated with independent binding evidence |
| slot-migration / Upgrade with no receiver | U03 | Release B | Unattended A-to-B upgrade and retained history |
| slot-model / Radio replacement after radio cutover | M10 | later (radios) | Both radio lifecycle matrices and protected uplink |

[Proposed] For Release B (H01) exercise the board with external antenna and BNC bulkhead, a cold no-fix start, acquisition, loss, reconnect, selection with a puck and unrelated serial hardware. Record publication and actual consumer uptake separately. A restart-dependent live swap remains an outstanding gate under O4.

[Proposed] For Release B follow and replay (S02–S03, inheriting S04) inject an event during snapshot creation, a repeat delivery, a gap, loss of wall-clock trust, a retained-history cursor older than the floor, power loss on each side of the checkpoint switch, and schema rollback. Compare complete rows and ordered transitions, including deleted attachments. Exercise age and byte pruning independently on representative storage.

[Proposed] For Release A (S05–S07) open the host store read-only with brrd-config, brrdctl and a plain SQLite reader under a different host account from the writer, with read-only store access. Start all three without a cache during operation, after clean exit, after a crash with committed WAL pages and after power loss before writer restart. At each point compare their reads at the same committed revision. Require complete rows, freshness evidence and provenance without writer assistance, including committed pages still in the WAL. Generate a plug event during initial enumeration, suppress a later removal notification, then compare rows and event order after the trial 45-second pass. Freeze the period only after measurement on a bench unit. On a sample burst check that the durable record count follows transitions and bounded rollups.

[Proposed] For H04 and O9, record the existing GPS startup hold in Release A and exercise the baseline behaviour in the ringed engine release assigned to deliver it. In the later trial, stop the daemon during an established fix and during a GPS hold. Check receiver ownership, both radio pipelines, Green eligibility at capture, and previously admitted spool drainage. Require an independent engine decision with fresh measurement evidence throughout daemon loss.

[Proposed] For Release A (H06 and H08) present a fresh version-1 report, then reread the same sample through a reconcile, change only satellite count, stop the engine cleanly, and repeat with a stale file left after abrupt exit. Check report age against three effective intervals. A new report with the previous sample time cannot refresh that sample. With local status disabled, require a visible host inventory, honest attribution of any legacy mapping and unavailable engine readings. Verify the console still reads engine status.

[Proposed] For Release A delivery (U01) and separately Release B adoption (U02–U03), require an ordinary unattended poll from each supported stock helper cohort, including missing host pieces, with an absent receiver and unavailable console. Interrupt package staging and commit in each release. Interrupt the GPS writer handoff separately in B. Record the committed host/workload tuple and the outcome of that same poll invocation. Repeat the poll after reboot. A fresh install is a separate witness.

## Release A

### How this release is proven

[Proposed] **Without hardware.** Use captured-format synthetic inventory, engine status and container lifecycle records. Enumerate both models, repeat with an unidentified bridge, remove notifications, simulate an engine stop and advance the clock through expiry. Require no control operation, correct candidate and provenance rows, compensation at the next good reconcile, and identical read-only snapshots in both tools after stopping the writer. Check byte/age pruning and power interruption of a snapshot transaction. Assert that no preference or migration record is created. The observed legacy binding must never be inferred from catalogue rank. For the two-unit observation recorded under O15, exercise H06 with fixed attachment, port owner and engine invocation. Use fresh reports 24 hours apart with degraded GPS, stale position and the same last successful sample time, satellite count and HDOP. Advance host coverage and import time. Both tools must show the original sample time and label both frozen values “Last known” while showing the receiver as present. [Decided: reviewer, 14 Dec 2026] In the stock restricted-access case expect port owner unknown and engine receiver unconfirmed. The positive holder case belongs to a later engine release.

[Proposed] **On the bench.** Measure reconciliation, writer lease, batching and history retention on the unit before freezing A’s trial limits. Record protected file digests, pre-start definitions, timer state, active engine invocation and actual receiver before installing A on a working legacy unit. Include an owner-written rule. Use one run with the board present and puck in use, another with no fix, and one with no receiver. Stop, crash and uninstall the observer. Compare rules, mappings, helper configuration and container state before and after each step. Pass only if the existing receiver path and original owner continue independently, the unit requires no intervention, and the tools accurately distinguish known use, unconfirmed use, holds and stale data. Check the H06 frozen case against a sanitised status sequence with independently witnessed attachment and port ownership. A fresh import must leave the last-sample time and labels intact. [Decided: reviewer, 14 Dec 2026] On stock 0.9.1 the host observer cannot prove “port held by the engine”. Require port owner unknown and engine receiver unconfirmed. Test positive ownership in a later engine release using the engine’s own report. [Proposed] Keep the independent bench observation separate from what the tools can prove. Repeat plug/unplug against a legacy-only control to distinguish a native helper action from observer interference.

[Proposed] **In the field.** During live aircraft traffic on several units, record only a pseudonymous trial ID, release stage, receiver model, observation age, operating state, time window and aggregate local frame counts. Compare A’s reported receiver/hold with independent engine evidence and check continued reception wherever the legacy engine is receiving. Include an observer outage on a qualified witness and verify the engine invocation continues. A quiet interval yields insufficient evidence; obtain a live-traffic interval before calling it passed. If the H06 degraded state occurs, compare the displayed sample age and last-known labels with the engine’s last successful reading across fresh reports from the same invocation. A must never claim to cure an existing GPS hold. Record no position values in any fixture, bench record or field evidence; capture no raw receiver message, aircraft frame or unredacted status file.

## Release B

### How this release is proven

[Proposed] **Without hardware.** Start with an actual A-format fixture: observational rows, empty preferences and migration, current history cursor and a verified legacy ownership record in the migration input. Apply B twice. Require one ownership transfer, preserved A rows and cursor continuity. Exercise board-first choice, select/unselect/reselect, duplicates, stale requests, owner conflicts, interruption at each switch boundary, all five timing checks at their assigned stages, and gap/replay fixtures. Pass only with the correct committed model, at most one GPS writer, retained foreign rule, bounded retry outcome and equivalent independent reader results.

[Proposed] **On the bench.** Measure selection, removal, follow and migration retry limits on the unit before freezing B’s trial values. Upgrade a qualified A installation unattended, including no receiver, no console and a hand-written rule. Attach puck and board, verify passive recognition, switch model preferences through both utilities, replace the receiver, then stop the writer while the engine has an open receiver. Record desired model, published transport generation and confirmed engine use separately. Require each supported handoff to meet the O4 ruling; a pending mapping cannot pass a promised live-uptake gate. Verify safe deferral or rollback under a foreign claim, continuing management and subsequent clean update. Compare file digests, owner, engine invocation and reported state after reboot.

[Proposed] **In the field.** After bench qualification and release approval, observe live aircraft traffic on several upgraded units. Establish overlapping observation windows before and after a qualified receiver change. Record selection reason, actual transport uptake, GPS health, report age, engine continuity and aggregate capture counts. Require verified uptake for the claimed handoff, continued reception where legacy prerequisites are met, and accurate explicit holds elsewhere. Verify normal recovery after the host writer restarts. Missing traffic, missing correlation or unexplained interruption cannot count as a pass. Apply the same position-free evidence rule as Release A.

## Read-only compatibility fixtures (schema v1)

[Proposed] The full fixture is a Release B profile. For A snapshot checks, omit the preferences row, replace GPS selection auto with legacy, and treat removal as an observed legacy change with identical queried answers. A exercises snapshot, retained-history and freshness assertions; B also exercises cursor follow, replay and compaction. Give the same database facts and reader clock to two independent readers, one in Go and one in Rust. Compare the named result fields and order below exactly. Tuples are logical results; whitespace and host-language formatting do not participate. SQL NULL appears as null. The fixture clocks and limits supply exact test inputs. They do not freeze the deployed timing or retention values. The fixture uses synthetic tokens and contains no individual device identity.

[Proposed] **Base at revision 10.** user_version is 1. The stream token is G, boot B, writer W, reader boot B, reader time 12,000 ms. Common columns on each base row are revision 10, boot_id B, writer_id W, boot_count 10, source host, method reconcile, observed_ms 10,000, utc_trusted 0 and reason “Inventory complete”. All unspecified nullable columns are NULL. For history_window and coverage only, source is writer, method event and reason “Observation running”. The seven rows below comprise the complete base, all other state tables are empty. The checkpoint uses version 1, boot B, writer W, boot_count 10 and base_last_seq 10. Its payload holds these exact row images. The retained events table starts empty.

| Table | Complete additions to the common values, including overrides |
|---|---|
| [Proposed] history_window | stream_gen G, lifecycle running, lease_until_ms 70000, floor_rev 10, head_rev 10, base_last_seq 10, head_seq 10, retired_count 10, byte_limit 4194304, age_limit_s 2592000, replay_state complete |
| [Proposed] coverage | covered_source host, epoch 1, coverage_state observing, last_positive_ms 10000, deadline_ms 70000, gaps [] |
| [Proposed] devices | attachment 7, bus usb, kind receiver, details {}, candidate_keys ["RBM-0003"], slot gps, eligibility eligible, owner engine |
| [Proposed] preferences | slot gps, mode auto, preference_revision 1, intent_origin default |
| [Proposed] slots | slot gps, implemented 1, binding_gen 7, model_key RBM-0003, attachment 7, selection auto, state ready, reason “Receiver connected” |
| [Proposed] slots | slot wifi, implemented 0, selection none, state empty, reason “Outside release coverage” |
| [Proposed] slots | slot bluetooth, implemented 0, selection none, state empty, reason “Outside release coverage” |

[Proposed] **Removal at revision 11.** At observed_ms 13000 append one version-1 device_removed event with seq, revision and boot_count all 11, stream G, boot B, writer W, source host, method event, observed_utc_ms NULL, utc_trusted 0 and reason “Receiver disconnected”. Detail is {"attachment":7,"slot":"gps"}. Its ordered changes are (devices, ["B",7], delete), (slots, ["gps"], replace), (history_window, ["G"], replace). Before-images are the exact base rows. The GPS after-image clears binding_gen, model_key and attachment, sets selection none and state empty. Its revision and provenance are the event’s and its reason is “Receiver disconnected”. The history_window after-image copies the base row, advances revision, head_rev, head_seq and boot_count to 11, and observed_ms to 13000. Its source remains writer. All other columns stay as supplied. Commit the event and resulting rows together.

| Independent read | Exact result, fields in the order specified |
|---|---|
| [Proposed] Base, GPS (revision, slot, state, model_key, row freshness, operator label, confirmation age in whole seconds) | (10, gps, ready, RBM-0003, current, “Current”, 2) |
| [Proposed] Base, no receiver_status value (freshness, label, satellites_used) | (unavailable, “Unavailable”, null) |
| [Proposed] Base, same data and reader time but reader boot C, UTC untrusted (state, freshness, label, confirmation age in seconds) | (ready, stale, “Last known”, null) |
| [Proposed] Base with same-boot writer restart: replace envelope writer_id with W2 and lifecycle with starting in a new committed revision; no new device evidence. Read GPS (state, freshness, label, confirmation age in seconds) | (ready, stale, “Last known”, 2) |
| [Proposed] Base at reader boot B, time 70001, no stop record (stored writer lifecycle, GPS freshness, label) | (running, stale, “Last known”) |
| [Proposed] Follow (G,10) after removal, projecting (revision, seq, kind, payload_version, slot) | [(11, 11, device_removed, 1, gps)] |
| [Proposed] Post-removal at reader time 14000, GPS (revision, state, model_key, binding_gen, method, reason, age in seconds) | (11, empty, null, null, event, “Receiver disconnected”, 1) |
| [Proposed] Post-removal device keys and slot keys in binary primary-key order | Devices []; slots [bluetooth, gps, wifi] |
| [Proposed] Follow (G,11); follow (G,9); follow (OLD,10) after removal | Empty list []; gap with resnapshot at (G,11); gap with resnapshot at (G,11), respectively |
| [Proposed] Same base with unsupported user_version 2 | “Incompatible schema” |

[Proposed] For sample expiry, extend the base with observing engine coverage (same times as host coverage), a containers row (name engine, runtime running, source containers, nullable fields NULL, other common values as in the base), and a receiver_status row for binding 7 from source engine, observed and imported at boot time 10000, report and sample UTC 1000000 ms, interval_s 5, satellites_used 8, valid_until_ms 25000 and trusted observation UTC 1000000. Set remaining nullable fields NULL and sensor_state healthy. With boot and writer matching and UTC advancing with the boot clock, the tuple (satellites_used, freshness, label) at 25000 ms is (8, current, “Current”); at 25001 ms it is (8, stale, “Last known”). Re-reading the file leaves that deadline unchanged.

## Timing and retry witnesses

[Decided: reviewer, 7 Dec 2026] The numeric bounds below are trial values. Freeze each limit only after testing it on a bench unit for the applicable release.

| Requirement | Bench assertion for the trial limits |
|---|---|
| [Proposed] M05 | Timestamp valid select, unselect and reselect at writer ingress. From a separate read transaction verify the effective preference and reconciled binding commit within 1000 ms for each. An acknowledgement before durable commit fails. |
| [Proposed] L03 | Timestamp receipt of a removal notification, then measure to the commit invalidating the old binding and vitals. Require at most 500 ms. Suppress the notification in a separate trial and require the correction on the next successful 45-second reconciliation pass. |
| [Proposed] S07 | Under sparse traffic the oldest buffered record commits within 250 ms. Under sustained bursts assert both the 250-ms maximum and at most 32 event records per normal transaction. Exercise a 33-record burst of independent transitions and verify no lost or split logical transition. |
| [Proposed] H12 | Measure a fresh changed file from atomic replacement to follow output; require at most 2000 ms. With interval_s 5, at exactly 15000 ms report age keep the report eligible, and at the first poll above 15000 ms show “Last known”. Poll spacing must be at most 500 ms. Advance the history floor beyond the cursor during follow and require a gap by the next poll. |
| [Proposed] U02 | Inject a transient failure three times. Each attempt ends within 30 s, retries begin after back-offs of 5 s then 20 s (allow 1 s scheduler tolerance each), and the third failure commits deferred, count 3, reason and verified owner. Further unchanged polls and a reboot start zero new attempts. A known local conflict commits deferred on attempt 1. Withhold evidence of ownership and require owner unknown. |
