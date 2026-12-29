# Signed Windows prerelease procedure

The independent approval and publication boundary is a single run of [Release](../../.github/workflows/release.yml) per version. Only the two tags in [the reviewed policy](managed-release-policy.json) use this path.

| Order | Protected main version | Kickoff phase | Signed subjects |
| --- | --- | --- | --- |
| 1 | v0.1.999-alpha.1 | first | Windows managed ZIP, update-index.json, FIRST ZIP |
| 2 | v0.2.0-alpha.18 | candidate | Windows managed ZIP, update-index.json |

## Review and publish each version

1. Check the exact desktop manifest, lockfile and changelog in the normal pull request. Firmware reads that manifest. Complete all required checks and verify the merged main commit. Do not advance main until this release finishes.
2. Compare the SHA-256 of the LF-normalized policy with PS_MANAGED_CANDIDATE_BUILD_SHA256 and the reviewed Linux verifier with PS_MANAGED_READBACK_VERIFIER_SHA256. Set PS_MANAGED_CANDIDATE_APPROVED_SOURCE to the full reviewed main commit. Branch tips and local evidence cannot authorize a release.
3. The owner runs [Managed Windows pilot kickoff](../../.github/workflows/managed-update-kickoff.yml) on protected main with the phase above. The kickoff records the original Release run number. It transfers no product inputs. Never dispatch the release child directly or retry an ambiguous dispatch.
4. In that Release run, inspect the computed subjects, artifact ID, SHA-256 values, build policy and exact source. The Windows job compiles offline after fetching pinned dependencies. It receives no signing token. The separate Linux inspector reads back the same final subjects. No private role kit, machine credential or fixture issuer is an input.
5. Only after independent review, the owner approves the pending managed-windows-offline-build deployment in GitHub with the exact single-line comment printed by the inspector. Retain the main-only rule, prevention of self-review and disabled admin bypass. A new run requires new review.
6. The signer has no checkout or release write permission. The publisher verifies the exact same-run GitHub signatures with the pinned Sigstore reader and assembles one draft with the ordinary desktop and firmware assets, subjects, public bundles, build record and checksums. It compares every server digest and downloads the signed subjects by numeric asset ID. Confirm the immutable tag and identical inventory after publication. Stop on a mismatch. Never overwrite or retag a published release.

## Prove the Settings update

Use the independently authenticated lower launcher in a new standard-user Windows pilot directory under LocalAppData named PresSense-Alpha-Pilot. The launcher checks the actual lower GitHub release and its own file before starting the desktop. Leave privileged installations and the normal user profile untouched. No token, script or installer is required in Settings.

For the controlled rollback trial the operator starts this launcher with the one-session rollback-first option. Choose Alpha in Settings and select Check now. Match the verified Alpha.18 tag, release ID, index ID, package ID and SHA-256 against the immutable upper release. Select Install and restart. The trial stops the real candidate before Ready. Confirm the original executable, profile digest and ready lower window. Check the same release again from the restored Settings page and approve a fresh Install and restart. Confirm a new consent ID, committed upper and visible healthy window on the same installation. Retain the local history and rollback records privately.

The pilot supports this exact pair only. Keep Beta policy and privileged commissioning separate. Future signed pairs need an explicit reviewed version and channel policy and compatible launcher. Follow the [product release gates](../../docs/releases.md) for the combined build and obtain a distinct owner decision before Beta.
