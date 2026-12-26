<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Four-tree uninstall coverage

The [pre-fix inventory](../../../../../docs/uninstall-state-inventory.md) records
writers at base `ab9328488cd166215a1b474ff653869ed56594ce`. This suite covers
`/var/lib/brrdfeeder` (S), `/var/lib/brrdfeeder-updater` (P),
`/var/lib/brrdfeeder-status` (T), and `/etc/brrdfeeder` (E).

`check-writers.py` extracts path constructors, filesystem/atomic-write call
arguments, literal path names, string bindings, literal arrays and numeric
ranges from Go/Rust production source; Python uses its AST. It scans new source
files too, plus installer Python heredocs. Go/Rust calls are followed through
project writer wrappers, and literal arguments at other calls are also retained.
It excludes test files and Rust
`cfg(test)` items, not the production code that follows them. The readable
`writer-paths.json` census is compared on every CI run. It contains expressions,
not file hashes: comments/formatting do not constitute a new path.

Literal destinations and rooted Go joins are projected directly. Known dynamic
families (Go and Python temporaries, credential keys, capture slots, upward lanes
and status temporaries) have explicit projections based on extracted writer
spellings. These paths are checked against the actual shell dispatch and the
embedded validator's name rules. A new literal Go destination still fails if
someone refreshes the census without adding uninstall coverage. Contracts also
assert that required dynamic families cannot disappear from the projection.

The census is deliberately conservative: it includes read paths and external
paths when a generic expression cannot be resolved. A change to one of those
requires review rather than an automatic assumption that it is harmless. This
is not a whole-program filesystem-effect proof. Reflection, new filesystem APIs,
arbitrary computed strings and dynamic imports require
extending the extractor; do not merely regenerate the census to dismiss its
failure. Runtime configuration coverage is the installed defaults plus the
documented optional S/status.json, S/capture and S/g2 placements. Other configured
destinations do not become deletion roots. No test claims to enumerate arbitrary
operator-supplied paths.

`test-container.py` runs complete dry-run and apply uninstalls with real files,
hardlinks, modes, service accounts and deletion tools. Systemd, Podman and
loginctl observations are inert; mount-refusal cases inject a findmnt observation.
The OS container must have networking disabled and only a read-only repository
mount. Tests fail instead of falling back to host execution. v0.8.29/v0.8.30
fixtures model their source-derived layouts; 0.9.0 adds active renewal secrets.
These are filesystem/account tests, not claims of native systemd integration.

New private files require root:root 0600, public attempt records root:root 0644,
and renewal secrets the service UID/GID with 0700 directories and 0600 files.
Renewal temporary keys must decode as NATS user public keys with valid CRCs.
Optional capture directories accept the deployed 0700/0750/0755 modes and private
0600 slots. Status and capture require matching configuration. The optional S/g2
directory must be 0700 with private 0600 numbered files; it needs no matching
configuration, since turning the setting off leaves its files behind. Temporary names
follow their writers' generated formats; arbitrary suffixes are rejected.

The sole multi-link exception is a root-owned 0600 pending file and a valid
`.pending-<uint32>` temporary, both inside root:root 0700 P, with the same device
and inode and exactly two links. There is no recovery mutation during validation
or dry-run. Normal tree removal unlinks both names after stopping services. A
third link, an external link, two temporary names without the pending target,
wrong metadata or a symlink refuses. Credentials retain private modes throughout
removal and disappear before their owning account; cleanup never broadens modes.

`test-mutations.py` removes each new acceptance rule independently. A complete
positive dry-run/apply control precedes every mutation. Each mutant must refuse
both dry-run and apply without changing seeded state. Separate catalogue
mutations delete or deregister the structural gate; the independent public-CI
guard must catch each. Writer-addition/rename/range negative controls run in
`test-contract.py` with their own clean controls and are reported separately.

The full offline runner includes these suites in installer, mutation and
container groups. Supply an already-provisioned immutable `TEST_OS_IMAGE`.

## Deferred follow-up (PR B)

The approved split explicitly defers:

- External `.update-*`, `.host-recover-*`, `.helper-candidate-*`, and private
  `.brrdfeeder-helper-*` staging directories
  in `/usr/local/libexec`, `/etc/systemd/system`, `/usr/local/bin` and
  `/etc/containers/systemd`; ownership in shared directories needs its own design.
  The helper dispatcher stages beside the installed executable because `/run`
  may be mounted `noexec`. Ordinary success/failure removes its private staging
  directory; process death may leave it for evidence. This does not authorize
  broad deletion from those shared directories.
- Narrowing T's existing acceptance of any regular non-symlink file.
- Narrowing the existing broad S/`*.tmp` pattern.
- Recursive provenance for `P/rejected-pending-*/entry/**` quarantined input.

PR A preserves those existing behaviors. Unknown-entry refusal claims apply to
S/P/E outside the explicitly retained patterns, and to credentials/capture
children; they do not claim the deferred broad policies are already fixed.

## GPS discovery census review (0.9.0)

The installer GPS probe now enumerates `/proc/*/fd` and stats character devices
to skip ports held by another process. These are read paths outside all four
uninstall trees. The probe opens only the selected tty with `O_RDONLY`, changes
and restores termios, and creates no files. The GPS-only census update leaves
all projected uninstall destinations unchanged; no deletion policy is expanded.
`gps-usb-id/test-autodetect.py` exercises busy aliases, unknown ownership,
receive-only PTYs and restored settings on success, timeout and read failure.

PR #84 restore-failure follow-up adds only the `restore-failed` result to the
GPS probe census. Projected uninstall destinations are unchanged; PTY fault
injection covers restore exceptions and readback mismatch without authorizing
a mapping. Restoration is attempted and verified, not guaranteed.

## GPS hotplug census review (0.9.1)

Late CP2102N qualification moves the same receive-only probe into
`gps-runtime.py`, adding read expressions for `/sys/class/tty`, `/proc/*/fd`
and the selected `/dev/tty*`, plus fixed NMEA parser/state vocabulary. Runtime
state remains under the already inventoried `/run/brrdfeeder-gps` root. Comparing
the old and refreshed censuses yields no added or removed projected uninstall
path, so no persistent deletion policy is expanded. The GPS hotplug PTY/sysfs
suite proves busy and ownership-unknown outcomes do not call `os.open`, the
probe never writes serial bytes, and restore failure cannot qualify a device.

## Combined Bluetooth/GPS first-fix census (0.9.1)

The combined source includes Bluetooth HCI metadata numeric ranges, GPS parser
predicates and a moved serial `try_write` call gated on confirmed NMEA. The seed
helper additionally reads the already-owned `/run/brrdfeeder-gps/state.json` and
checks the qualified tty identity. These changes add no persistent writer or
uninstall destination: the projected path set is identical before and after
the refresh. Existing root-only runtime cleanup remains responsible for the
state file. The first-fix PTY suite exercises identity handoff and replacement
refusal; the engine PTY test exercises the PMTK write gate.
## Receiver evidence census review (0.95 development)

`engine/src/g2_input.rs` reads captured bytes and clock values in memory, and the
Bluetooth report carries one more member. The new expressions are slices,
lengths and fixed reason names. None opens, names or writes a file, and the
projected path set is identical before and after the refresh.

The clock check that followed asks the kernel, read-only, whether a time service
keeps the clock synchronised (`adjtimex` with no change requested). Its new
expressions are fixed trust and source names. It touches no file, and the
projected path set is again identical.

`engine/src/g2_records.rs` is a new writer, off by default. It creates one
directory, S/g2, with files named `g2-<20 digits>.jsonl`, which are the one new
projected path. Rotation removes only names of that form. The validator, the
dispatch, the container fixtures and two rule mutations cover it. The other new
expressions are messages, configuration checks and fixed reason names.

Joining split Bluetooth reports adds slices, lengths and lists in memory to those
two files. No file is opened or named, and the projected path set is identical.

Counting what the operating system dropped reads one number from the open capture and
one from the open Bluetooth socket. It touches no file, and the projected path set is
identical.

The receiver's position in each record comes from the settings already read and from
the GPS sensor's last fix in memory. No file is opened or named, and the projected
path set is identical.

Sending the same records (`backhaul.remote_id_format: g2`) adds no file and no
path: they go to S/outage, through the writer that already holds the present
records.

## Helper 5 qualification tools (0.9.1 candidate)

The helper target/diagnostic changes alter string expressions but introduce no
installed runtime paths. The separately packaged `qualification/helper5` kit is
also included in the conservative source census. Its only native write surface
is the six registered helper preimages plus the recognized trial journal. Its
restore companion reuses the existing root-owned `.host-recover-<8 chars>` atomic
family in P/E and `/usr/local/libexec`; the projector now follows that companion
as well as the launcher. P/E acceptance and the explicitly deferred shared-root
cleanup policy are unchanged. New kit bindings, checksums, health captures and
archives belong to the operator-selected evidence directory, not new uninstall
deletion roots. Binding/adapter code only reads credentials and config; it exports
hashes/metadata. The in-memory preimage tests verify all refusals precede writes
and that the old launcher is restored last. Native kit execution remains pending.

The Helper 5 packaging baseline is now the released 0.9.0 commit 9faae55f.
The census change replaces only that immutable Git object ID; projected
uninstall destinations and deletion policy are unchanged.

## Host utilities helper (0.9.2)

The private updater directory gains two root-owned 0600 regular files,
`host-package-state.json` and `host-package-candidate.deb`. The first retains
enrollment, replay and recovery evidence. The second holds staged bytes.
Both use the existing atomic temporary family. The projection follows the
helper's literal suffixes. Both files are covered by uninstall fixtures and
separate validator removal controls. Debian owns the installed payload and
its service. The feeder uninstall does not purge them. Reinstallation after
explicit removal of updater history requires separate reconciliation before
re-enrollment.
