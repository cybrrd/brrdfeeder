#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
# SPDX-FileCopyrightText: 2026 Macawi LLC
"""Approval/publication mutants must die by assertions in disposable copies."""
import importlib.util
import io
import json
from pathlib import Path
import re
import shutil
import tempfile
import unittest
import release_fixture

HERE=Path(__file__).parent
ROOT=HERE.resolve().parents[4]
def load(name,file):
    spec=importlib.util.spec_from_file_location(name,HERE/file)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module)
    return module
contracts=load('scaffold_contract','test-contract.py')
behavior=load('scaffold_behavior','test-release.py')
checkout_pin=re.search(r'actions/checkout@[0-9a-f]{40}\b',
                       (ROOT/'.github/workflows/release.yml').read_text())
if checkout_pin is None:
    raise AssertionError('missing SHA-pinned checkout mutation target')
cases=[
    ('helper-measurement-absent','.github/scripts/release-metadata.py','    regular(measurement)',
     '    if not measurement.exists(): return',
     behavior.Release,'test_helper_handoff_refuses_changed_digest_and_missing_measurement'),
    ('helper-measurement-digest','.github/scripts/release-metadata.py',
     "digest == evidence['sha256']", 'True',
     behavior.Release,'test_helper_handoff_refuses_changed_digest_and_missing_measurement'),
    ('helper-measurement-origin','.github/scripts/release-metadata.py',
     "json.dumps(evidence['predicate'], sort_keys=True) == json.dumps(predicate, sort_keys=True)", 'True',
     behavior.Release,'test_helper_handoff_refuses_foreign_measurements'),
    ('helper-boolean-build','.github/scripts/release-metadata.py',
     'type(build) is int', 'isinstance(build, int)',
     behavior.Release,'test_helper_handoff_refuses_foreign_measurements'),
    ('helper-staged-substitution','.github/scripts/draft-release.py',
     "'sha256:'+metadata.sha(host) == os.environ.get('ATTESTED_HELPER_DIGEST')", 'True',
     behavior.Release,'test_draft_rechecks_the_attested_staged_bytes'),
    ('helper-evidence-release-asset','.github/scripts/draft-release.py',
     'assets.append(str(host))', "assets.extend([str(host), str(root/'host-predicate.json')])",
     behavior.Release,'test_helper_attestation_preserves_v1_release_bytes'),
    ('helper-attestation-digest','.github/workflows/release.yml',
     'subject-digest: ${{ steps.helper.outputs.subject-digest }}','subject-digest: unchecked',
     contracts.Scaffold,'test_host_measurement_and_typed_attestation_boundary'),
    ('helper-wrong-machine','.github/scripts/release-metadata.py',
     "int.from_bytes(header[18:20], 'little') == 183", 'True',
     behavior.HostMeasurement,'test_wrong_elf_machine'),
    ('helper-wrong-os','.github/scripts/release-metadata.py',
     "target.get('GOOS') == 'linux'", 'True',
     behavior.HostMeasurement,'test_wrong_go_target'),
    ('helper-probe-mismatch','.github/scripts/release-metadata.py',
     "probe == (linker_build+'\\n').encode('ascii')", 'True',
     behavior.HostMeasurement,'test_probe_must_match_linker_build'),
    ('environment-bypass','.github/workflows/release.yml','environment: release','environment: unprotected',
     contracts.Scaffold,'test_publisher_requires_environment_and_all_builds'),
    ('oidc-on-build','.github/workflows/release.yml','permissions:\n      contents: read\n    steps:',
     'permissions:\n      contents: read\n      id-token: write\n    steps:',
     contracts.Scaffold,'test_no_build_or_scan_job_has_registry_or_oidc_writes'),
    ('registry-on-build','.github/workflows/release.yml','permissions:\n      contents: read\n    steps:',
     'permissions:\n      contents: read\n      packages: write\n    steps:',
     contracts.Scaffold,'test_no_build_or_scan_job_has_registry_or_oidc_writes'),
    ('settings-bypass','.github/workflows/release.yml'," && vars.RELEASE_APPROVAL_CONFIGURED == 'true'",'',
     contracts.Scaffold,'test_publisher_requires_environment_and_all_builds'),
    ('floating-action','.github/workflows/release.yml',checkout_pin[0],'actions/checkout@v7',
     contracts.Scaffold,'test_every_external_action_is_commit_pinned'),
    ('provenance-missing','.github/workflows/release.yml','actions/attest-build-provenance@','actions/not-provenance@',
     contracts.Scaffold,'test_two_image_provenances_are_after_approval'),
    ('artifact-check-bypass','.github/scripts/release-metadata.py','require(expected == actual,','require(True,',
     behavior.Release,'test_either_archive_or_sbom_drift_refuses_before_login'),
    ('approval-ack-bypass','.github/scripts/publish-images.sh','[[ ${RELEASE_APPROVAL_CONFIGURED:-} == true ]]','[[ true == true ]]',
     behavior.Release,'test_missing_approval_acknowledgement_refuses_all_effectors'),
    ('non-draft-release','.github/scripts/draft-release.py',"'--draft', ",'',
     behavior.Release,'test_draft_has_changelog_sboms_digests_and_attestations_never_publish'),
    ('receipt-sign-failure-ignored','.github/scripts/draft-release.py',
     'str(receipt_path)], check=True, timeout=180)', 'str(receipt_path)], check=False, timeout=180)',
     behavior.Release,'test_receipt_sign_failure_never_creates_draft'),
    ('receipt-run-binding-bypass','.github/scripts/release-metadata.py',
     'require(expected == actual,',
     "require({k:v for k,v in expected.items() if k not in ('run_id','run_attempt')} == {k:v for k,v in actual.items() if k not in ('run_id','run_attempt')},",
     behavior.Release,'test_receipt_rejects_wrong_run_attempt_workflow_and_event'),
    ('receipt-helper-hash-poison','.github/scripts/draft-release.py',
     "assets={Path(p).name: metadata.sha(Path(p)) for p in assets}",
     "assets={Path(p).name: '0'*64 for p in assets}",
     behavior.Release,'test_signed_receipt_binds_same_run_and_every_asset'),
    ('receipt-old-bundle-format','.github/scripts/draft-release.py',
     "'--new-bundle-format',", '',
     behavior.Release,'test_signed_receipt_binds_same_run_and_every_asset'),
]
results=[]
for name,relative,old,new,test,method in cases:
    with tempfile.TemporaryDirectory(prefix='scaffold-mutant-') as tmp:
        root=Path(tmp)
        shutil.copytree(ROOT/'.github',root/'.github')
        (root/'Component/brrdhouse').mkdir(parents=True)
        shutil.copyfile(ROOT/'Component/brrdhouse/Containerfile',root/'Component/brrdhouse/Containerfile')
        path=root/relative;source=path.read_text()
        if old not in source: raise AssertionError('stale mutation: '+name)
        path.write_text(source.replace(old,new,1))
        contracts.ROOT=root;release_fixture.ROOT=root
        stream=io.StringIO()
        result=unittest.TextTestRunner(stream=stream,verbosity=2).run(unittest.TestSuite([test(method)]))
        killed=bool(result.failures) and not result.errors
        results.append(dict(name=name,assertion=method,killed=killed))
        if not killed: print(stream.getvalue())
print(json.dumps(results,indent=2))
raise SystemExit(not all(r['killed'] for r in results))
