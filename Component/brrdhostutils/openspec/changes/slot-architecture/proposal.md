<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Proposal

Vocabulary for the decisions below is defined in the [design glossary](design.md#terms-and-state-vocabulary).

In a statement marked Proposed or Open, SHALL describes the obligation that would apply if adopted. The marker gives its current decision status.

Source labels such as “Slots”, “Brief” and “Addendum” refer to the maintainers’ unpublished design record, and each statement stands on its own.

## Decisions and open questions

- [Decided: reviewer, 7 Dec 2026] **O3. Catalogue authority.** For now the reviewer approves the catalogue. Add, change or withdraw a model by pull request with positive and negative match evidence, its profile and operator instructions. Each pull request receives an independent audit like any other change. The first entries are RBM-0003 and RBM-0008. A withdrawn model takes no new use. A unit already using it keeps working and warns.

  [Open] **O3a.** Which key signs the catalogue files?

- [Open] **O4. When may a running engine take a different GPS mapping?** Publish readiness immediately. Prove an existing independent attachment mechanism before promising immediate engine use. If activation needs a container restart, keep it pending until the normal engine start and seek a separate decision on bounded automatic remapping. Acceptance of live GPS replacement in Release B. A pending handoff alone cannot pass an immediate-use gate. (Host service 53–55, 62–66; Brief 53–54; GPS runtime 279–307, 340–349; engine Quadlet 33–34, 57–59.)

- [Open] **O5. Which existing host update paths may bootstrap the package unattended?** Qualify an authenticated updater-only bridge to a package-capable helper for each stock cohort. Gate promotion on actual delivery including offline-console and no-GPS cases. First field deployment. Earlier manual install advice conflicts with zero administration; image delivery alone lacks this payload. (Release choices 18, 34–40; Brief 37–39; baseline 7.2, 8.1 (190, 201); host updater 25–42.)

- [Open] **O6. How should ambiguous radio models and existing selectors be treated?** Retain both issued Alfa keys and display the candidate set. Permit only behaviour common to both after approval. Translate a legacy selector to model intent only with verified evidence; preserve ambiguous owner settings separately and expose the conflict. Maintain the uplink guard. Radio rollout, including identical candidates where uniquely designating a radio matters. (Inventory 117–119, 152–160; Slots 23, 75–77; evidence 42–48; baseline 3.1, 3.3 (137, 139).)

- [Open] **O7. Which legacy models and ownership boundaries enter radio enforcement?** Use the observed keys as review inputs; qualify each bundle and the transition for any existing noncatalogued adapter. Keep the dedicated-unit aim while preserving other host devices and owner opt-outs. Radio catalogue freeze and release communications; the earlier two-adapter intent, three actual Bluetooth products and broad Wi-Fi discovery differ. (Catalogue draft 7, 13–25, 39–43; inventory 33–36, 103–111; Slots 29, 77, 80; baseline 8.4 (204).)

- [Decided: reviewer, 7 Dec 2026] **O8. Reader contract.** Release A uses the schema version 1 table layout and state vocabulary as written. Reads are local and read-only. Unselect means return to automatic selection. A true off is deferred. Timing and retention numbers are trial values and freeze only after a bench test has measured them on a unit.

  [Open] **O8a.** What timing and retention limits will the unit bench measurements support?

- [Open] **O9. Which engine release will qualify reception through a GPS hold and the associated GPS diagnostics?** Target the ringed BRRDfeeder release implementing frozen baseline rows 1.1–1.5, 1.11–1.12 and 1.16–1.17. Confirm release assignment, native witnesses and whether one-second and per-constellation reporting ship together or follow. Require no-sky cold start and continuing local Wi-Fi and Bluetooth reception through loss, with the engine applying effective clearance at capture to new Green evidence. Check independent management, the empty clearance tick and drainage of previously admitted evidence. Stop brrd-hostd during reception. Release A reports the existing gate; fulfilling the baseline needs engine and pre-start integration work. (Baseline lines 76–80, 86–87, 91–92; installer lines 5591–5598; main.rs lines 566–590, 662–669, 713–732; Addendum 3, lines 11–15, 22.)

  Earlier reviewer direction on the startup gate (Addendum 2, line 33):

  > Today, the brrdfeeder container aka engine is deciding whether to run or not run based on it receiving GPS, and it is in control of the WiFi and Bluetooth telemetry and won't initiate processing when GPS is not in a GREEN status (sufficient satellites and quality, etc.). brrd-hostd moves status knowledge of that prerequisite the engine depends upon into a host daemon/service (\"brrd-hostd\") and would require the engine change so that it looks to that authority rather than itself and its monitoring of the GPS serial stream.

  [Decided: reviewer, 7 Dec 2026] Addendum 3 settles the authority questions formerly listed as O9a–O9d. The engine reads the receiver and decides whether to run and transmit. brrd-hostd records engine and host evidence for local readers, including the engine at H09’s later integration stage. brrd-hostd never reads the receiver stream or commands the engine. (Addendum 3, lines 7–15.)

- [Open] **O10. What fallback and equal-rank rules should apply after catalogue preference?** When the preferred model is absent, use the highest-ranked qualified fallback and retain the declared preference. Qualify ties and local-rule coexistence before cutover. Deterministic selection and a single writer on upgraded units. Earlier phase ordering and native-puck precedence differ from Release B selection. (Slots 27, 60–62; release choices 44–53, 65–76, 84–85; Brief 28, 51; GPS runtime 225–246.)

- [Decided: reviewer, 7 Dec 2026] **O11. Catalogue delivery.** Signed per-model files travel in the host package as one verified catalogue. Delivering models separately from the package is deferred. Adding a model requires a package release.

  [Open] **O11a.** What gates apply to the later engine discovery release and the upstream alert? A separate engine ring release and separate approval for the Red alert remain the proposed gates.

- [Open] **O12. How should stranded stock units count toward unattended adoption?** Retain the stock-helper denominator. Record each unit that cannot fetch its own bridge and any separately authorised assistance; never count assistance as unattended. Require an approved recovery route or evidence of an independent eligible path. Field coverage claim and permission to release. The baseline allows a one-time assisted exception; the current brief requires zero administrator intervention. (Baseline 2.4 (123), 7.2 (190); Brief 37–39; host updater 140–175.)

- [Open] **O13. Which older GPS rules may Release B recognise, and what receiver-stream evidence may it use for RBM-0008?** The stock USB identity and installed rules establish no board-model match on the test unit. See [M07’s observed evidence](specs/slot-model/spec.md#requirement-m07-rbm-0008-identity). Treat legacy family IDs, declarations and a working mapping as observations. An existing mapping may need an adoption exception. The template and draft list one puck ID and the installer emits a five-product family. For the board, qualify a model-specific discriminator and its attribution before promising unattended first use. Release A reports the shared bridge ID as an unconfirmed candidate and may raise confidence only from evidence the engine already publishes. brrd-hostd never opens the stream. (Catalogue draft 28–37, baseline 8.3 (203), installer 1230, 3953–3963, example udev rules 4–7.)

- [Open] **O14. Which product versions will carry Release A and Release B?** Assign each only after the host bootstrap cohorts, signing and rollback compatibility, bench evidence and multi-unit flight observations are known. Release B also needs evidence that A’s stored history is readable, the legacy owner is known, and the receiver can be handed over safely. Record the release targets separately from the SQLite schema version. (Addendum 4, lines 19–28.)

- [Open] **O15. How should the later engine release handle the GPS defect observed on two units?** [Observed: test unit, 7 Dec 2026] For hours to days the engine reported degraded GPS and stale position. The receiver stayed attached, the same engine invocation held its port, and satellite count and precision in the status file stayed at their last values. H06 covers the Release A display.

## Why

[Decided: Brief 9, 36–41] A unit must accommodate device changes throughout its installed life and remain manageable when hardware fails. Other local programs need a consistent account of the host without each interrogating devices or containers.

## What Changes

[Decided: reviewer, 7 Dec 2026] **Release A — observe and report.** Ship a GPS catalogue containing RBM-0003 and RBM-0008, device observation and reconciliation, local SQLite tables and history, both utilities reading those tables, container status, and measurements from the existing engine report. Preserve the entire legacy receiver delivery path. (Addendum 4, lines 9–15.)

[Decided: reviewer, 7 Dec 2026] **Release B — bind and select.** brrd-hostd takes ownership of GPS handling on an unattended update. It decides the binding, prefers a qualified board to a puck, and accepts operator select, unselect and reselect by model from either utility. HOSTD-01, HOSTD-05 and HOSTD-06 start in A; HOSTD-02 and HOSTD-03 start in B. HOSTD-04 applies independently to both. HOSTD-07 and HOSTD-08 are later engine work. (Addendum 4, lines 11–15.)

[Decided: reviewer, 7 Dec 2026] The service owns one SQLite database for observations. The catalogue stays in signed per-model files. RBM-0008 identifies the Adafruit Ultimate GPS Breakout - 66 channel w/10 Hz updates - PA1616S, with the supplied module name MediaTek MTK3339. (Addendum 1, lines 7–11, 15–17.)

[Decided: reviewer, 7 Dec 2026] O1 is closed. The reviewer identified the single board and its direct USB-C connection. M07 records the physical form and the limits of the observed bridge evidence. (Addendum 2, lines 14–16.)

## Capabilities

- [Proposed] `slot-model` — how the unit reconciles declared jobs and supported models.
- [Proposed] `device-lifecycle` — how each slot responds to changes after installation.
- [Proposed] `unit-state` — the local event history and consistent read contract.
- [Proposed] `host-boundary` — the boundary between host decisions and engine evidence.
- [Proposed] `slot-migration` — how field installations acquire one binding authority.

## Impact

[Decided: reviewer, 7 Dec 2026] brrdhouse continues to read engine status. A switch to the state tables is outside this change and can be considered only when engine and host reports cover all relevant information there. The reviewer estimates one to three releases to reach that point. (Addendum 3, lines 7, 14.)

[Decided: Brief 9] Additional local services are out of scope.

## Release decision gates

[Proposed] **Release A.** O5 gates field delivery on a proven host update route for the intended cohorts. Choose the catalogue signing key (O3a) and measure A’s trial limits on a bench unit before freeze (O8a). Verify local read-only access to the accepted v1 layout and verify the catalogue delivered in the host package. O12 covers the stock population and O14 version and promotion. An unconfirmed candidate satisfies A under O13. O4 and O10 first apply in B.

[Proposed] **Release B.** Verify B’s catalogue with the key chosen under O3a and qualify host package delivery under O5. Measure B’s trial limits on a unit before freeze (O8a). O14 covers version and promotion. Resolve O4 for live uptake, O10 for preference, fallback and rule coexistence, O12 for unattended adoption and O13 for model evidence and legacy claims. Confirmed selection requires a qualified model. See [upgrade prerequisites](design.md#release-boundaries). O6 and O7 gate radios, O9 later engine reception. O11a concerns later engine discovery and alert gates. O15 is for engine review.

## Requirement traceability

**Release A** 21, **Release B** 18, **later (radios)** 1, **later (engine release)** 6. Each requirement has one delivery stage; later releases inherit accepted behaviour.

“None” identifies a proposed mechanism without a governing decision. Scenario details marked proposed are acceptance examples.

| Requirement | Stage | Source |
|---|---|---|
| M01 | Release A | D-1; Slots 11–17, 37 |
| M02 | Release A | D-2 to D-5; Brief 41 |
| M03 | Release A | D-6; Slots 38, 52–53; O3 and O11 |
| M08 | later (engine release) | D-6; Slots 27, 42, 60–61 |
| M09 | later (engine release) | D-6; Slots 27, 60–61 |
| M04 | Release B | D-7; HOSTD-03 |
| M05 | Release B | HOSTD-03; Brief 28, 51; fallback mechanics: none |
| M06 | Release A | D-6; Slots 45 |
| L01 | Release B | HOSTD-01–02 |
| L02 | Release B | HOSTD-01–02 |
| L03 | Release B | HOSTD-01–02; baseline 1.8 |
| L04 | Release B | HOSTD-01–02 |
| L05 | Release B | D-2; Slots 50 |
| L06 | Release B | HOSTD-01–03; D-3 |
| L07 | Release B | D-5 |
| L08 | Release B | HOSTD-03; equal-model tie: none |
| L09 | Release A | Brief 50; baseline 3.3 (partial) |
| L10 | Release B | Brief 50; fallback mechanics: none |
| S01 | Release A | Brief 9; host service 40–42 |
| S02 | Release B | Brief 52; cursor protocol: none |
| S03 | Release B | Brief 52; baseline 3.10, 5.3 (related) |
| S04 | Release A | HOSTD-06; baseline 5.2 |
| H01 | Release B | HOSTD-02; Brief 53 |
| H02 | Release A | HOSTD-04 |
| H03 | Release A | HOSTD-05 |
| H04 | Release A | Brief 36–39; baseline 1.1–1.2, 1.8 |
| H05 | later (engine release) | HOSTD-07–08 |
| H06 | Release A | baseline 1.11, 5.2; GPS observation 7–31; Addendum 3, lines 19–20; Loop-back 2 item 5 |
| U01 | Release A | Brief 15–17, 39; baseline 7.2, 8.1 |
| U02 | Release B | Brief 55; baseline 3.1, 8.1; adoption algorithm: none |
| M07 | Release A | Addendum 1, lines 15–17; Addendum 2, lines 14–16; Loop-back 2 item 4 |
| S05 | Release A | Addendum 1, lines 7–11; Addendum 2, line 12; O8 |
| S06 | Release A | Addendum 2, lines 20–25 |
| S07 | Release A | Addendum 2, lines 25–27 |
| H07 | Release A | Addendum 2, lines 7–10 |
| H08 | Release A | Addendum 3, lines 11–15 |
| H09 | later (engine release) | Addendum 3, lines 13, 19–22; HOSTD-02, HOSTD-04 |
| L11 | Release A | HOSTD-01; Addendum 4, line 11 |
| S08 | Release A | Brief 52; baseline 5.3; Addendum 4, lines 11, 25 |
| H10 | Release A | HOSTD-04; Addendum 4, lines 11, 21–24 |
| H11 | Release B | HOSTD-04; Addendum 4, line 15 |
| H12 | Release B | GPS observation 7–31; Brief 52; Addendum 4, line 25 |
| H13 | later (engine release) | Baseline 1.1–1.5, 1.16–1.17; Addendum 3, line 22 |
| H14 | later (engine release) | Addendum 3, lines 15, 19–22 |
| U03 | Release B | Addendum 4, lines 13, 26; baseline 3.1, 8.1 |
| M10 | later (radios) | D-1–D-7; HOSTD-03; Addendum 4, lines 13–15 |
