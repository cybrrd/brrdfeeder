<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 cyBRRD Corporation -->
# Building the host package

From the checkout root, with the workspace's pinned Rust toolchain and locked Cargo cache already provisioned, run

```sh
bash Component/brrdhostutils/packaging/build.sh arm64 /var/tmp/host-package
```

Use `amd64` for the x86-64 fixture. Supply a private output directory. The builder uses the GNU target and target-prefixed GCC (including its libc development files), the Rust standard library for the target, Python 3.11 through 3.14, gzip and dpkg-deb. On the existing native ARM release runner use the same arm64 command. Build dependencies must be provisioned before going offline. Each run retains a fresh target and stage. `SOURCE_DATE_EPOCH` defaults to the checked-out commit time. A change in that time changes the package hash even for a documentation-only commit. Pin `SOURCE_DATE_EPOCH` to the same value to compare builds across commits. The Debian version follows the host daemon crate.

The payload installs the CLI and terminal UI in /usr/bin, the observer in /usr/libexec, its system unit under /usr/lib/systemd/system, the catalogue under /usr/share/brrdhostutils/catalogue and licensing and change information under /usr/share/doc/brrdhostutils. Tracked release files placed in the component's catalogue/ directory are packaged together. The builder does not sign or verify model files.

The system service starts at installation. Its locked system account writes /var/lib/brrd-hostd/state.db. Local users can read the database and its WAL sidecars. Removal keeps this directory. Purge deletes the three known database files and removes the empty directory. Unexpected files cause a visible purge failure and are preserved. The service identity is retained to prevent UID reuse. Before unpack, a conflicting account or group stops installation. Purge validates the directory owner, mode and complete set of entries before removing anything. A mounted state path or child aborts purge. To survive interruption, purge moves the validated state directory into a temporary root-owned directory under /var/lib, syncs the rename, and then takes ownership and removes the checked files. Rerunning purge finishes the recorded operation. Unexpected objects are preserved for inspection.

The service receives read-only directory binds for `/run/brrdfeeder-gps` and `/var/lib/brrdfeeder-status`. A newly created, otherwise readable file in either directory is readable by the running service. The GPS `state.json` and engine `startup.json` masks cover only those existing names.

## Accepted limits

**Mounts above the state directory.** Purge refuses a mount at or below `/var/lib/brrd-hostd` or its purge journal, `/var/lib/.brrdhostutils-purge`, including a mount on a known database file. Purge accepts mounts above these directories. Every path has a mounted ancestor, and `/var` or `/var/lib` can have its own filesystem. When a mounted ancestor contains a matching state directory, purge creates or reuses the journal on that filesystem, renames the state directory to `state` inside the journal and changes its owner and group to root. It removes the validated files, the staged directory and the journal. Even if the original state path is absent, purge removes a valid empty journal or finishes removing valid staged state and its journal.

**Unavailable account sources.** Before unpacking on install or upgrade, `preinst` checks the configured name service against the local account files by name and numeric ID. It refuses inconsistent records and a group without a matching user. If neither lookup nor the local files return a user or group, installation proceeds and `postinst` creates the local system user and group.

An unavailable source can leave a user or group undiscovered. Lookups can also fall back to a valid local account during an upgrade, and enumeration can miss conflicting IDs or memberships. When the source returns, its records can conflict with the local identity.

Run `python3 Component/brrdhostutils/packaging/reproduce.py amd64 arm64` for two independent clean builds of HEAD. Each package is inspected before comparing its digest.
