<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Changelog

## 0.95.2

- Start locally with an installation identity. GPS and enrollment are required for federated upload.
- Verify one release manifest for both Podman images, the runtime, the installer and the host package including its catalogue.
- Switch between side-by-side versions with health checks and automatic rollback. The daily update follows `latest` or `stable`.
- `sudo brrdfeeder uninstall` removes the software and keeps settings, credentials and recordings. With `--purge` it deletes those too.
- Install on a fresh 64-bit Trixie system. Migration of 0.9.x hosts is separate.
- Signal strength of Wi-Fi Remote ID (`signal_rssi_dbm`) is now that of the frame.
  On adapters with several antennas it was the last antenna's, up to 23 dB lower in
  our recordings. Readings sent by earlier versions stay as they were, so values
  before and after the update are not comparable on those adapters.
- `capture.g2_records` (off by default) keeps complete local records of Remote ID
  frames, now also of Bluetooth advertisements that the controller split or cut.
  Frames that the operating system dropped before the engine could read them are
  counted there too. Every record says where the receiver was, from GPS or its
  settings, or that this is unknown.
- `backhaul.remote_id_format: g2` sends those complete records instead of the present
  ones, for every frame received. The default, `g0`, sends what earlier versions sent.
  Set `g2` only for a server that reads it.

## 0.9.1

- Admit Bluetooth 0bda:876e/0bda:8771/0bda:a728; report observed long-range capability and retain legacy capture after extended-scan refusal. Add cumulative Bluetooth decoder/drop diagnostics to operational reports. 8771 native proof remains pending.

- Missing RID.BLE configuration now means enabled intent with automatic supported
  adapter selection; explicit off remains off. Existing explicit sections keep
  their previous enabled/rfkill defaults on engine-only updates. Installer
  takeover validates selection before ownership changes and cleans up a new
  receipt after successful rollback. Missing/lost adapters retry,
  with local status reasons and console display instead of terminal failure.
- Supported-ID HCI ADD rules and a five-second retry/ownership timer invoke the
  receipt-guarded Bluetooth helper without rewriting config or stopping an
  enabled engine. Manual bluetoothd unmask/start is reported, never reclaimed
  automatically. Uninstall removes the service, timer, rules and runtime state.
- Native hardware acceptance remains required before release inclusion.

- A CP2102N GPS first attached after installation can be receive-only
  NMEA-qualified and passed through the existing exact-device transport without
  a prompt or reinstall. Busy/uncertain ports stay unopened, restore failure
  refuses adoption, replacement identities require fresh confirmation, and
  native u-blox behavior remains preferred.
- GPS hotplug uses an ADD-only systemd trigger plus the existing five-second
  reconciliation timer. It never rewrites `gps.required`, never starts a
  deliberately stopped engine and retains the bounded restart budget.

- Late-qualified GPS attachments now reach the first-fix waiter before container
  startup. Optional PMTK initialization waits for confirmed NMEA on each open.

- Enrollment and owner recovery no
  longer request offline access; the installer no longer stores unused refresh
  tokens. Credential renewal uses NKey renewal or interactive owner recovery.
  Existing tokens are untouched; inventory/revocation is a separate migration.

- Stop installer enrollment with exit 77 after an owner-capacity refusal, retaining capacity-help guidance without suggesting manual credential provisioning.

- Replace serde_yaml/unsafe-libyaml with serde-saphyr. Installer-generated
  configuration retains identical typed values and defaults. Hand-edited YAML
  accepts yes/no/on/off in boolean fields, 011 as decimal 11, and 1_000 as 1000
  in numeric fields; typed string IDs retain these exact spellings. Merge keys are expanded
  with explicit values taking precedence, and literal blocks preserve their
  trailing newline unless `|-` is used. Non-finite coordinates remain refused.
  See `docs/yaml-configuration-semantics.md` for compatibility and safety decisions.

- Native engine builds explicitly fetch locked registry and Git dependencies
  before offline compilation. Document disconnected-builder cache preparation
  and track the temporary nmea Git pin's crates.io exit as DEP-091-NMEA-REGISTRY
  in `docs/nmea-registry-follow-up.md`.

- Defer timer-driven release/host polling with exit 75 while fresh engine clock trust is unavailable; retain the security gate and journal recovery guidance while genuine errors still fail.

## 0.9.0 — Released 2026-11-03

- Automatically confirm CP2102N GPS receivers without a prompt, resolve the correct tty, skip busy ports, restore probe settings, and generate a usable confirmed-device udev rule.
- Installer reruns refuse conflicting explicit image pins instead of silently retaining installed images; fresh-install overrides remain last-wins.
- Installer enrollment refusals identify account node limits and provide install-help and private-support guidance.
- Automatic engine-side HTTPS credential renewal with local replacement keys,
  independent JWT verification, private atomic credential rotation and explicit
  supervisor reconnect preserving the queue.
- Owner recovery through `sudo brrdfeeder renew`, without uninstalling or changing
  node identity; dedicated writable credential directory and read-only trust.
- Silver renewal status and Red expiry/recovery signals. Companion server renewal
  routes, identity-pinned owner recovery and a short-TTL canary must precede rollout.
- Go 1.27.3 across the console, host helper, container builds and CI.
- Patched Rust TLS dependencies: rustls 0.23.46 and quinn-proto 0.11.18.
- Durable, bounded telemetry custody during broker outages, with ordered replay
  of stored records and explicit loss diagnostics when capacity is exhausted.
- Explicit host helper build 2-or-3-to-4 upgrade through `--upgrade-helper`, preserving
  node identity, configuration and credentials, with transactional recovery and
  an idempotent repeat path. Existing 0.8.31 system-only credential layouts
  are accepted without creating or migrating credentials; present renewal
  credentials retain their full ownership, mode and trust checks.
- An unpublished host-updater ring manifest (HTTP 404) is a successful no-op
  with an explicit journal message. Executable 404 and all other HTTP failures
  still fail, with the download stage and numeric status in the error.
- Safe uninstall of known updater attempts, credential-renewal state and
  interrupted package writes. Private credentials are removed before their
  service account; pending-file hardlinks are accepted only as the validated
  two-name pair inside the private updater directory.
- Hermetic Bluetooth installer fixtures and job-wide Python bytecode suppression
  keep offline CI independent of host adapters and generated cache files.
- Portable outage tests check correctness independently of machine latency;
  the 250-ms local-disk acceptance checks remain separate opt-in drills.
- Telemetry retains the full decoded Remote ID fields, including hardware serials
  and operator position when broadcast.
- The v4 wire format is unchanged. Native helper/reboot/rollback qualification,
  deployed-server renewal and broker confirmation remain rollout gates. This
  candidate does not claim those checks passed or that a release was published.
- Existing broad uninstall rules for status files, engine-state `*.tmp` and
  quarantined pending entries remain; external temporary-file cleanup and tighter
  provenance checks are deferred. See `docs/uninstall-state-inventory.md`.

### Support

- For install help and bug reports, use the [Install help or Bug report form](https://github.com/cybrrd/brrdfeeder/issues/new/choose).
  For private help, email admin@cybrrd.com. Report security vulnerabilities only
  through [private vulnerability reporting](https://github.com/cybrrd/brrdfeeder/security/advisories/new).

### Known limits

- Reinstalling with the same account and hostname issues a new credential
  without revoking the old credential. Contact support at admin@cybrrd.com to
  revoke the old credential; automatic revocation is planned for 0.9.1.
- Units on older releases need a one-time uninstall and reinstall to get
  self-update. There is no silent migration.
- Existing 0.8.31 installations keep their limit of three engine starts within
  five minutes (manual starts included) after helper-only or automatic updates.
  A successful rerun of the current full installer applies the corrected engine
  restart policy; verify `StartLimitIntervalUSec=0` afterward. Existing units can
  otherwise still stop after repeated starts.
- A Linux kernel TCP flaw (CVE-2026-98432) is fixed upstream; Raspberry Pi OS
  has not yet shipped a fixed kernel. Keep your OS updated
  (`sudo apt update && sudo apt full-upgrade`) and do not expose the node web
  page (port 8080) to the internet.
- Bluetooth: the adapter must be present at install; hotplug is planned for 0.9.1.

## 0.8.31 — Published 2026-10-25 (build 1045)

- Prepare the healthy follow-up to the separately reviewed, deliberately
  unhealthy `0.8.31-drill.1` prerelease. The healthy console returns its normal
  status response and an `X-BRRDhouse-Release: 0.8.31` header; it contains no
  deliberate failure code. Native rollback and convergence are not yet proved.
- Includes the already merged [#44](https://github.com/cybrrd/brrdfeeder/pull/44)
  Red boot-grace change. No credential renewer is included.

## 0.8.30 — Unreleased

Release preparation only. The changes below are merged into the release
candidate; this is not a claim that a release has shipped. The final tagged
commit and GitHub release notes determine the delivered scope.

- MERGED [#39](https://github.com/cybrrd/brrdfeeder/pull/39)
  ([eb229523](https://github.com/cybrrd/brrdfeeder/commit/eb2295236d41445b61a0ba5bf4905a68e29edbba)):
  sign a same-run
  release receipt and attach `release-receipt.json` and
  `release-receipt.sigstore.json` to the draft GitHub release, bringing its asset
  set to 13. These receipts are release evidence, not update-ring promotion
  permission.
- MERGED [#40](https://github.com/cybrrd/brrdfeeder/pull/40)
  ([9f7bc02b](https://github.com/cybrrd/brrdfeeder/commit/9f7bc02bc3a733dfdb547c1b910d3145803f8898)):
  reconcile the public
  host-updater build, join, and proof documentation; add documentation regression
  checks while preserving the distinction between fixture and native proof.
- MERGED [#42](https://github.com/cybrrd/brrdfeeder/pull/42)
  ([1010d0c5](https://github.com/cybrrd/brrdfeeder/commit/1010d0c51f3626a14fa37d62dcc79b8443c61d21)):
  Adafruit Ultimate GPS support through explicit USB-device opt-in and passive
  NMEA confirmation, plus default-off PMTK initialization. No claim of PPS
  enablement, hardware qualification, or a completed field measurement is made.
