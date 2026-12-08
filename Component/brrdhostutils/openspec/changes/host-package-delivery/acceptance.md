<!-- SPDX-License-Identifier: AGPL-3.0-or-later -->
<!-- SPDX-FileCopyrightText: 2026 Macawi LLC -->
# Acceptance registration

Fixtures run without hardware; bench and field observations are named separately. Evidence
contains no positions, serial numbers or addresses.

- host-helper-update / Fielded helper takes a higher build: `selfupdate_accepts`.
- host-helper-update / Build at or below the floor: `selfupdate_floor_refused`.
- host-helper-update / Full history refuses: `selfupdate_history_full`.
- host-helper-update / Below the cap proceeds: `selfupdate_history_below_cap`.
- host-helper-update / Self-test and identity unchanged: `selfupdate_contract`.
- host-helper-update / Interrupted swap: `selfupdate_interrupted_restore`.
- host-helper-update / No unit or launcher change: `selfupdate_no_unit_change`.
- host-helper-update / Package manifest served as the updater manifest: `old_helper_refuses_package_manifest`.
- host-helper-update / Foreign schema: `old_helper_refuses_foreign_schema`.
- host-helper-update / Helper swapped this tick: `one_swap_per_tick`.
- host-helper-update / Package transaction active: `swap_defers_during_package`.
- host-package-delivery / Boolean required: `package_only_boolean`.
- host-package-delivery / Image manifest cannot carry a package: `image_manifest_refuses_package_fields`.
- host-package-delivery / Older helpers never fetch the package path: `path_closure`.
- host-package-delivery / Package bytes are digest-addressed: `path_digest_addressed`.
- host-package-delivery / Wrong architecture: `package_architecture_refused`.
- host-package-delivery / Workload floor: `package_workload_floor_refused`.
- host-package-delivery / Engine stopped: `package_installs_engine_stopped`.
- host-package-delivery / Replay refused: `package_replay_refused`.
- host-package-delivery / First contact: `seenstate_first_contact`.
- host-package-delivery / Corrupt state halts: `seenstate_corrupt_halts`.
- host-package-delivery / Older state restored: `seenstate_older_restored`.
- host-package-delivery / Console stopped and address changed: `package_installs_console_down`.
- host-package-delivery / Digest mismatch: `package_digest_refused`.
- host-package-delivery / Insufficient space: `package_space_deferred`.
- host-package-delivery / Image transaction active: `package_defers_during_image`.
- host-package-delivery / Package transaction active: `image_defers_during_package`.
- host-package-delivery / Power lost during install: `package_powerloss_install`.
- host-package-delivery / Power lost between phases: `package_powerloss_phases`.
- host-package-delivery / Journal cleared on success: `package_journal_cleared`.
- host-package-delivery / Verification failure rolls back: `package_verify_rolls_back`.
- host-package-delivery / Altered files fail verification: `package_altered_files_fail`.
- host-package-delivery / First install failure: `package_first_install_failure`.
- host-package-delivery / Nothing from the package is executed: `package_no_execution`.
- host-package-delivery / Halt is visible: `corruption_halt_visible`.
- host-package-delivery / Halt record survives seen-state corruption: `halt_record_survives`.
- host-package-delivery / Halt record location unwritable: `halt_record_unwritable`.
- host-package-delivery / Older manifest refused while halted: `recovery_older_refused`.
- host-package-delivery / Newer manifest clears the halt: `recovery_newer_clears`.
- host-package-delivery / Never installed with a proven baseline: `recovery_floor_never_installed`.
- host-package-delivery / Intact history and installed package: `recovery_floor_intact`.
- host-package-delivery / Removal preserves the highest build: `recovery_floor_removed`.
- host-package-delivery / Database unavailable with intact history: `recovery_floor_database_unavailable`.
- host-package-delivery / History unavailable with intact database: `recovery_floor_history_unavailable`.
- host-package-delivery / Both recovery sources unavailable: `recovery_floor_both_unavailable`.
- host-package-delivery / Older installation after a newer build: `recovery_floor_older_install`.
- host-package-delivery / Power cut at the history write: `recovery_floor_power_cut`.
- host-package-delivery / Locked package database: `package_lock_defers`.
- host-package-delivery / No-op poll: `package_noop_receipt`.
- host-package-delivery / Restore without network: `package_rollback_local`.
- host-package-delivery / Recovery gives up: `package_recovery_terminal`.
- host-package-delivery / Two failures quarantine: `package_quarantine`.
- host-package-delivery / History cap: `package_history_cap`.
- host-package-delivery / Script fails: `script_failure_rolls_back`.
- host-package-delivery / Script hangs: `script_hang_killed`.
- host-package-delivery / Failure receipt: `package_receipt_bounded`.
- host-package-delivery / Outcome states the result: `package_outcome`.
- host-package-delivery / Slow download: `package_resumes_download`.
- host-package-delivery / Transport error defers: `package_transport_defers`.
- package-install-safety / GPS mechanism untouched: `safety_gps_untouched`.
- package-install-safety / Hand-written rule untouched: `safety_local_rule_untouched`.
- package-install-safety / Workload files unchanged: `safety_workload_files`.
- package-install-safety / Updater machinery unchanged: `safety_updater_untouched`.
- package-install-safety / Purge leaves nothing: `safety_purge_complete`.
- package-install-safety / Unsatisfied dependency refused: `safety_dependency_refused`.
- package-install-safety / Nothing persists: `safety_no_state`.
- package-install-safety / Refused before unpack: `safety_inert_refused`.
- package-install-safety / Linked or special member refused: `safety_special_member_refused`.
- package-install-safety / Owned or escaping path refused: `safety_owned_path_refused`.
- package-install-safety / No trigger runs: `safety_no_trigger_runs`.
- package-install-safety / Inert file accepted: `safety_inert_accepted`.
- package-install-safety / Installed twice: `safety_idempotent`.
- package-install-safety / Non-interactive run: `safety_noninteractive`.
- package-install-safety / No scripts in the first cut: `safety_first_cut_no_scripts`.
- package-install-safety / Out-of-bounds effect quarantined: `safety_script_confined`.
- package-install-safety / After removal: `safety_removal_restores`.
- package-install-safety / Remove and reinstall: `safety_remove_reinstall`.

Bench: task group 4 proves step 1, step 2, rollback and removal on one unit. Field: task group
5 proves the rings, the rollout and the receipts; the count of units that did not take step 1
is recorded for the reviewer.
