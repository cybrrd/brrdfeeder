<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# BRRDhouse — read-only console

The read-only HTTP console uses embedded assets. It reads public status
and host memory reports without broker access. Local mode shows cloud
upload as off and does not request repairs for an optional GPS.

## Installation

The [BRRDfeeder installer](../brrdfeeder/install/README.md) ships the console
as a Podman archive. The system Quadlet runs it as UID 65532 with no
capabilities and read-only status mounts. It listens on 127.0.0.1:8080.
Run `sudo brrdfeeder check` to verify a fresh engine report and the console
release header. Build and sign it with the [complete release](../../.github/RELEASING.md).

## Verification and licensing

Run `go test -race -count=1 -v ./...` and `go vet ./...` inside the pinned builder
container. Set `D43_EVIDENCE` to collect the four rendered proofs. The review
harness inverts/restores the freshness comparison, records the expected failing
stale assertion and renders the stale mutant as healthy.

AGPL-3.0-or-later applies to this console from day one; see `LICENSE`. htmx core
and SSE retain their upstream licenses in `licenses/`. Pinned asset checksums
are in `vendor.sha256` (a final newline is normalized when vendoring). Runtime
images neither bundle nor serve `/source.tar.gz`; that path returns 404. The
console retains its existing license notice and `/LICENSE` link, but does not
feature source/repository/revision disclosures on the website page, per the release approver's
amended item 4. Corresponding source is offered under the included license;
release licensing agreements and accompanying documentation must state how to
obtain the exact corresponding source, including build and dependency/license
files. Keep those source-offer details in the licensing documentation, not the
console UI. Removing the page link does not change LICENSE or its obligations.
Rebuild the console image for this change;
registry/image names, service accounts and installer pins are not renamed here.

Second cut: TLS-authenticated administration, claim-code/password recovery,
unit-agent actions, binding, signed updates/rollback and native physical Pi
acceptance. This page does not complete the management console.

## GPS reception rating

Both startup and running POSITION cards use `gps.go`'s single policy. Defaults:
Good = confirmed fix AND at least 6 used satellites AND HDOP ≤2; Marginal =
confirmed fix AND at least 4 used satellites AND HDOP ≤5; Poor = another confirmed
fix (including missing quality measurements); No fix = no confirmed fix.
HDOP is geometry, not a measured accuracy or safety guarantee. Missing values are
not zero. Stale reports do not receive a reception rating.

Operators can tune the console's `Exec` arguments with `--gps-good-min-sats`,
`--gps-good-max-hdop`, `--gps-marginal-min-sats`, `--gps-marginal-max-hdop`.
Invalid/inverted/non-finite thresholds refuse startup. No write/admin UI is added.
The waiter has no HDOP field yet: a transient confirmed waiter fix therefore
cannot be Good; it remains engine-offline. The engine does not publish satellites
in view or per-satellite SNR; those are explicitly marked not reported.

Whenever reception is not Good, the card explains what the service is doing and
shows: GPS satellites are mostly in the southern sky. Put the GPS where it can see
south and overhead. North-facing windows, metal roofs and tree cover can prevent
a fix. This placement advice reflects the northern-hemisphere installation in
this packet; a clear overhead view remains important everywhere.
