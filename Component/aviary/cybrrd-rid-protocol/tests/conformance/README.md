<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Remote ID conformance harness

These tests score the decoder against ASTM F3411-22a, row by row. They describe what the decoder does today,
defects included: a passing run means the outcome equals the predictions, **not** that the decoder conforms.
Read the printed table to see where it does not.

| Test | What it scores | Vectors | Predictions |
|---|---|---|---|
| `cybrrd-rid-core/tests/conformance.rs` | every message field, and Message Packs | `messages.jsonl`, `packs.jsonl` | `predictions.json` |
| `cybrrd-rid-core/tests/message_fields.rs` | every code of every list and both sides of every limit, beyond the vectors | none | none |
| `cybrrd-rid-core/tests/pack_fields.rs` | Message Pack rules: every count, size, first byte and length | none | none |
| `cybrrd-rid-protocol/tests/conformance_transport.rs` | Wi-Fi Beacon, NAN, Bluetooth 4 and 5 framing | `transports.jsonl` | `predictions.json` |
| `cybrrd-rid-protocol/tests/observation.rs` | transport framing beyond the vectors: one deviation at a time, frames cut at every length, controller values, identity memory | none | none |
| `cybrrd-rid-protocol/tests/reject_reasons.rs` | the older record's limits and reject reasons | none | none |
| `cybrrd-rid-protocol/tests/conformance_record.rs` | the record as a whole: reception time, raw frame, identity, version stamp, operator position | `transports.jsonl` | `predictions-record.json` |
| `cybrrd-rid-protocol/tests/record.rs` | the G2 record beyond those rules: every field in its place, times, absent values, cut and unusual frames, inferences, drop report | `expected-record.json` | none |
| `cybrrd-rid-protocol/tests/authentication.rs` | authentication pages in the G2 record: joined within one sender, transport and counter, missing, repeated and conflicting pages, the types that carry no data, the method byte, and the limits | `authentication.jsonl` | its own expected outcomes |
| `cybrrd-rid-protocol/tests/never_panics.rs` | no bytes from the air may crash the decoder | all of the above, damaged at random | none |

Message fields are scored three ways. `value` and `g2` score `message::decode_message`, the complete decode: is the
decoded value right, and are raw value, state and decoded value all present and right. `flat` scores the older merged
output, which the engine still uses. Vectors a field is predicted to fail at `g2` are named in `g2_failures`.

Message Packs are scored at `g2` against `pack::decode_pack`: the header, and each message in its own place.

Transport rows are scored twice. `g2_rows` and `g2_rules` score `observation`, the complete transport decode: a row
passes when its value is reported as sent and it is marked exactly when it deviates. `rows` and `rules` score the older
record. Some rows are not in the frame bytes: receive channel, advertising type, address type, data and set IDs, and
secondary packet length come from the receiver. The vectors give no value for them, except a random address type for
Bluetooth 5, which the harness passes in. For the others a pass means only that nothing was invented;
`tests/observation.rs` shows that a value the receiver does give is carried and judged.

The record is scored twice too. `g2_rules` scores `record::Recorder`: every record must carry the evidence it was given,
exactly. `g2_no_record` names each frame that gave a counted reason instead. None does since format 0.2.0:
a frame that shows it is Remote ID always gives a record, with what it lacks listed as absent. `rules` scores the older record.
The engine does not build or send G2 records yet. `cargo run -p cybrrd-rid-protocol --example g2_records` prints the
record of every vector.

Authentication pages stay in the record as received. What the receiver makes of them is added under `inferences`.
Pages are joined only within one sender address, transport, message counter value and authentication type, less than
5 seconds after the first of them, with at most 128 page sets held. No record waits for a page, and page sets given up
are counted. These limits are our own. Joining is not checking: no signature is verified.

Run, from `Component/aviary`:

    cargo test -p cybrrd-rid-core -p cybrrd-rid-protocol -- --nocapture

To score your own recordings, put `messages.jsonl`, `packs.jsonl` and `transports.jsonl` in the same format, with
`predictions-core.json`, `predictions-transport.json` and `predictions-record.json`, in one folder and name it:

    RID_CAPTURE_VECTORS=/path/to/folder cargo test -p cybrrd-rid-core -p cybrrd-rid-protocol preregistered

Recordings hold real serials and positions, and so does the printed output. Keep both out of this repository.

## Rules

- Each predictions file was committed before the test that reads it. When the decoder is fixed, the change to
  the prediction goes in the same commit as the fix, or in an earlier one.
- `expected-record.json` was committed before the code. The Location hour (closest to reception) and what makes a
  clock trusted are our own rules, not text of the standard.
- `authentication.jsonl` was committed before the code. Its payloads are made up, and both libraries named below read
  its pages and join the same data. They differ in two places. The first refuses a Length its pages cannot hold; we keep
  the page and give no joined data. The second joins additional data on a page of its own only when it is the error
  correction of RFC 9575; we keep any.
- The vectors are generated, not edited by hand. They are synthetic: no captured drone, serial or position.
- Message, pack and Wi-Fi vectors come from the Open Drone ID reference library, `opendroneid-core-c`
  (Apache-2.0). That library has no Bluetooth framing, so Bluetooth vectors are built from our reading of the
  standard and read back by a second, independent library, the `remoteid` crate (MIT).
