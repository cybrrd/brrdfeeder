<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Remote ID conformance harness

These tests score the decoder against ASTM F3411-22a, row by row. They describe what the decoder does today,
defects included: a passing run means the outcome equals the predictions, **not** that the decoder conforms.
Read the printed table to see where it does not.

| Test | What it scores | Vectors | Predictions |
|---|---|---|---|
| `cybrrd-rid-core/tests/conformance.rs` | every message field, and Message Packs | `messages.jsonl`, `packs.jsonl` | `predictions.json` |
| `cybrrd-rid-protocol/tests/conformance_transport.rs` | Wi-Fi Beacon, NAN, Bluetooth 4 and 5 framing | `transports.jsonl` | `predictions.json` |
| `cybrrd-rid-protocol/tests/conformance_record.rs` | the record as a whole: reception time, raw frame, identity, version stamp, operator position | `transports.jsonl` | `predictions-record.json` |
| `cybrrd-rid-protocol/tests/never_panics.rs` | no bytes from the air may crash the decoder | all of the above, damaged at random | none |

Run, from `Component/aviary`:

    cargo test -p cybrrd-rid-core -p cybrrd-rid-protocol -- --nocapture

To score your own recordings, put `messages.jsonl`, `packs.jsonl` and `transports.jsonl` in the same format, with
`predictions-core.json`, `predictions-transport.json` and `predictions-record.json`, in one folder and name it:

    RID_CAPTURE_VECTORS=/path/to/folder cargo test -p cybrrd-rid-core -p cybrrd-rid-protocol preregistered

Recordings hold real serials and positions, and so does the printed output. Keep both out of this repository.

## Rules

- Each predictions file was committed before the test that reads it. When the decoder is fixed, the change to
  the prediction goes in the same commit as the fix.
- The vectors are generated, not edited by hand. They are synthetic: no captured drone, serial or position.
- Message, pack and Wi-Fi vectors come from the Open Drone ID reference library, `opendroneid-core-c`
  (Apache-2.0). That library has no Bluetooth framing, so Bluetooth vectors are built from our reading of the
  standard and read back by a second, independent library, the `remoteid` crate (MIT).
