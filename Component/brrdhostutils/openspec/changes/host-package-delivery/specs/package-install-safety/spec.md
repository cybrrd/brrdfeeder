<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
## Purpose

What the host package's installation and removal may and may not do to a running unit. The
package is additive: it adds the owner-side tools and the host service of the slot
architecture without changing how the unit works.

## ADDED Requirements

### Requirement: The package only adds
[Decided: reviewer, 7 Dec 2026 — Release A] The package install SHALL NOT change which receiver the engine uses, SHALL NOT restart or reconfigure a container, and SHALL NOT remove or rewrite an existing device rule, including a hand-written local rule.

#### Scenario: GPS mechanism untouched
- **WHEN** the package is installed on a unit using today's GPS mechanism
- **THEN** the GPS device link and its rules are unchanged and the engine is not restarted

#### Scenario: Hand-written rule untouched
- **WHEN** a hand-written local device rule exists
- **THEN** it is present and unchanged after the install

### Requirement: Workload and updater state is untouched
[Proposed] The package SHALL NOT modify the engine or console Quadlets, the unit configuration, the credentials, the updater configuration, the helper executable, the launcher or the installed units.

#### Scenario: Workload files unchanged
- **WHEN** the package is installed
- **THEN** the engine Quadlet, console Quadlet, configuration and credential files are byte-identical to before

#### Scenario: Updater machinery unchanged
- **WHEN** the package is installed
- **THEN** the helper executable, its receipt and the installed units are unchanged

### Requirement: The package is self-contained
[Proposed] The package SHALL declare no conffiles, no dependency that is not already installed on a fielded unit, and a fixed file list; its files SHALL live in one package-owned directory, and purging the package SHALL remove every file it owns. These constraints make the file rollback exact. Persistent data is not restored by reinstall or purge; its contract is open decision 2, and the first cut has none.

#### Scenario: Purge leaves nothing
- **WHEN** the package is purged
- **THEN** no file from its fixed list and nothing in its file directory remain

#### Scenario: Unsatisfied dependency refused
- **WHEN** the manifest's package names a dependency absent on the unit
- **THEN** installation is refused before dpkg runs

### Requirement: The first cut has no persistent state
[Proposed] The first-cut package SHALL declare no state directory and SHALL hold no data that persists across removal. Reinstalling it changes nothing but its files, so the data question cannot arise there.

#### Scenario: Nothing persists
- **WHEN** the first cut is removed and then installed again
- **THEN** no data from the previous install exists, because none was ever written

### Requirement: The first cut is provably inert
[Proposed] The first cut SHALL contain only regular files, with fixed owner and mode, in one named directory, and SHALL NOT contain maintainer scripts, triggers, service or unit files, executables, setuid or setgid bits, or file capabilities. The helper SHALL inspect the package before unpacking and SHALL refuse one that violates any of these constraints. Nothing from the package SHALL be executed as root at any point.

#### Scenario: Refused before unpack
- **WHEN** the first-cut package declares a maintainer script, a trigger, a conffile, an executable or setuid file, a capability, a diversion or an alternative, or a non-regular member
- **THEN** the helper refuses it before unpacking and no file is written

#### Scenario: Inert file accepted
- **WHEN** the first cut contains one regular data file in the named directory with the fixed owner and mode
- **THEN** the install completes, the file list matches the pre-unpack inspection and the digest receipt, and nothing from the package was executed

### Requirement: The inspection closes the remaining dpkg side effects
[Proposed] The pre-unpack inspection SHALL also refuse: hard links and all symbolic links; device nodes, FIFOs and sockets; member paths that are absolute, contain `..`, resolve outside the named directory after canonicalisation, or duplicate another member's path; and any path already owned by another installed package.

#### Scenario: Linked or special member refused
- **WHEN** a member is a hard link or symbolic link, a device node, a FIFO or a socket
- **THEN** the helper refuses the package before unpacking

#### Scenario: Owned or escaping path refused
- **WHEN** a member path is absolute, contains `..`, canonicalises outside the named directory, duplicates another member, or is already owned by another installed package
- **THEN** the helper refuses the package before unpacking

### Requirement: The destination is free of other packages' triggers
[Proposed] The named directory SHALL be one that no installed package's trigger watches [Proposed: `/usr/share/brrdhostutils`]. This SHALL be established on a clean fielded image by listing every registered trigger interest and confirming that none covers the directory or an ancestor of it. A fixture SHALL install the inert package and show that no trigger ran.

#### Scenario: No trigger runs
- **WHEN** the inert package is installed on the audited image
- **THEN** the package-manager log for the transaction shows no trigger processing

### Requirement: Maintainer scripts are idempotent and silent
[Proposed] The package's maintainer scripts SHALL be idempotent, SHALL NOT prompt, and SHALL NOT block on input, a network or a device. A second install over the same version SHALL leave the same state.

#### Scenario: Installed twice
- **WHEN** the package is installed twice
- **THEN** the second run completes without prompts and leaves the same state

#### Scenario: Non-interactive run
- **WHEN** a maintainer script would otherwise prompt
- **THEN** it runs non-interactively and completes

### Requirement: Maintainer scripts are confined root code
[Proposed] Package maintainer scripts execute as root — a named trust expansion, since the helper already runs as root [Observed: release-system/launcher.py:128-140; main.go:78-80]. Their effects SHALL be confined to the package's own files, directory and service, and SHALL NOT touch workload or updater files, device rules, or listening sockets. Prevention is review before publication; detection is post-install comparison and quarantine.

#### Scenario: No scripts in the first cut
- **WHEN** the first-cut package is built
- **THEN** it contains no maintainer scripts

#### Scenario: Out-of-bounds effect quarantined
- **WHEN** a script writes outside its allowed scope and the post-install comparison detects it
- **THEN** the package is quarantined and the write is reported

### Requirement: Removal restores the prior behaviour
[Proposed] Removing the package SHALL leave the unit behaving as before the package was installed: containers, device rules, and engine and console pins unchanged; only the package's own files and services are removed.

#### Scenario: After removal
- **WHEN** the package is removed
- **THEN** the engine keeps running on the same image, the GPS link is unchanged, and no package-provided service remains

#### Scenario: Remove and reinstall
- **WHEN** the package is removed and then installed again
- **THEN** the unit reaches the same working state as after the first install
