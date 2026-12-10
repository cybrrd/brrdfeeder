<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Offline shipped-code gate

Both `.github/workflows/test.yml` and `.gitea/workflows/package-console.yml`
invoke `python3 Component/brrdfeeder/install/tests/run.py --group all`.
`--list` prints the full catalog; `--out DIRECTORY` retains per-suite logs,
counts, failures and explicit skips. A missing dependency is a failure, not a skip.

Use `--list --json` to inspect each command, working directory, timeout,
capabilities and scheduling class. `--have pty,process-groups,quadlet,loopback-ifindex`
makes each entry requiring containers fail with a diagnostic. Add
`--runnable-only` to select the runnable subset and print every exclusion.
Repeat `--entry NAME` to run specific entries.

`--jobs N` bounds concurrent entries on Linux. One job is the default.
Exclusive entries wait for all preceding workers. Each own-copy worker gets
a temporary Git checkout, build outputs and receipt paths. Provide enough
private temporary space for N concurrent builds. For a launched entry,
`NAME.log` holds the command's stdout and stderr. `NAME.worker.log` holds
output from parallel worker setup, supervision and cleanup. The parallel runner reaps
descendants and checks container lifetimes before releasing exclusive work.
A missing cleanup receipt fences subsequent batches and fails the run.
Use a dedicated rootless Podman store during container checks. An unrelated
new container in the same store can prevent verification. A memory limit
for the whole suite must also contain the runtime's payloads.

The label guard in `catalog/test-capabilities.py` recognizes a fixed set of
spellings in command arguments, selected scripts and its table of nested
drivers. It skips shell syntax checks (`bash -n`). The spellings are:

| Capability | What the guard reads |
|---|---|
| `pty` | Python calls named `openpty` or ending in `.openpty`, `pty.fork` or `pty.spawn`. Rust calls spelled `openpty(`, allowing whitespace before the parenthesis. |
| `process-groups` | Python calls to `os.killpg` or `killpg`. |
| `containers` | A catalog command starting with `podman`. In Python, a list, tuple or call whose first two elements or arguments are literal strings naming `podman` or `docker` and `run`, `create` or `build`. In Go, the literal text `exec.Command("podman", argv...)`. In shell, a line starting with optional whitespace and optional `exec `, followed by either runtime, one of those three subcommands and a space. |
| `quadlet` | The known driver path `Component/aviary/tools/check-quadlet-cidfile.py`, including its mapped callers. |
| `loopback-ifindex` | The Rust spelling `iface_to_ifindex("lo")`, allowing whitespace around the argument. |

An unlabelled entry can still require a capability. The backstop is to run
the catalog in an environment that actually withholds that capability. A
mislabelled entry that exercises it fails under its catalog name. The
`--have` option declares availability for scheduling and selection.

The gate includes the original nine installer CI suites, BLE/rfkill, one-liner,
simple uninstall, bounded installer completion, self-update installer and host
updater, console Go tests, Rust workspace, mutation controls, image-identity and
build-procedure guards, and disposable OS/broker/Podman runtime fixtures.
Python suite discovery has a contract of its own: adding an uncatalogued
`test-*.py` fails the gate.

The root-only ownership/naming/legacy-installer tests run in disposable,
network-disabled Podman containers. The updater runtime test uses separate
temporary rootless stores, synthetic engine status, real console code, mocked
systemd/registry effectors and no host installations. Broker tests bind only
loopback. Hardware/RF acceptance is not claimed by this gate.

Provisioning downloads the exact dependencies in `.github/scripts/setup-tests.sh`
before the offline run. Locally provide `TEST_OS_IMAGE` (an already built immutable
fixture image) and the pinned NATS image. Tests require Python/YAML, Bash, jq,
udevadm, a Quadlet generator, Rust 1.100.1, Go 1.27.3, C headers and rootless Podman.
Do not run the guarded root fixture programs directly on an operator's machine.

After an aviary dependency change, refresh both standalone fixture locks from the
provisioned workspace cache with `python3 Component/brrdfeeder/install/tests/cargo-fixtures/fixture_lockfiles.py --refresh` from the repository root and commit the resulting lockfile changes.

Only test code and necessary synthetic/frozen fixtures are shipped here.
Private fleet/history/Caddy and signer-source comparisons stay in the private
gate. Historical host-bound build/RF acceptance and evidence validators are not
portable contracts; current product assertions live in these suites and the
component-local Go/Rust tests. Review reports and evidence logs are not shipped.

Frozen fixtures under `uninstall/fixtures` and `d44-rework/fixtures` replace
private Git-object reads; they retain the pre-change enrollment/bootstrap
comparisons with only the explicitly registered public-namespace substitutions.
