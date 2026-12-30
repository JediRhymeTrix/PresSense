# Builds and releases

[View experimental downloads](https://github.com/JediRhymeTrix/PresSense/releases).

| Asset suffix | Contents |
| --- | --- |
| `windows-x64.zip` | Windows desktop and native agent |
| `macos-arm64.tar.gz` | Apple silicon desktop and native agent |
| `linux-x64.tar.gz` | Linux desktop and native agent with live radar and optional USB camera checks on KDE Plasma Wayland |
| `esp32s3-super-mini.zip` | Recommended S3 USB build, target manifest, generated flash plan and guarded installer |
| `esp32c3-super-mini.zip` | Separate legacy C3 USB build with its own manifest and images |
| `SHA256SUMS` | SHA-256 for the packages and build record |
| `BUILDINFO.txt` | Exact Git commit, hosted workflow run and attempt, targets and signing status |

Keep both desktop executables together and follow the included [START-HERE](START-HERE.md). The [firmware guide](FIRMWARE-START-HERE.md) covers explicit device identification and flashing. Downloads use ad hoc signing on macOS without Developer ID or notarization. Windows and Linux archives are unsigned and separate from the app’s signed local-feed staging mechanism. Physical hardware qualification is separate.

On Windows, macOS and Linux builds with **App updates**, [check the selected release channel in Settings](desktop.md#check-for-an-app-release) and open the official release notes and download links. A version listing is not a verified package. An eligible Windows portable installation can offer a signed in-app update in Settings; review the available release before installing it. For the ordinary packages above, download and verify the matching archive, then follow your platform's normal installation method. On macOS, download in your browser and compare the published SHA-256 before extracting in Finder. PresSense does not extract or install Mac updates. Supported Linux x64 portable builds can download the matching archive, compare it with the release SHA-256 and extract it into Downloads without installing it. For package-managed installations, use the package manager. The signed Windows route is separate from ordinary archive downloads. If Settings does not offer an install, the official GitHub release page remains available.

## Verify a download

Use the checksum file from the same release. Replace the example filename with the exact artifact for your selected version and platform. On Windows compare the printed hash to the line for that filename.

```powershell
Get-FileHash -Algorithm SHA256 .\PresSense-vX.Y.Z-alpha.N-windows-x64.zip
```

On macOS or Linux, substitute the file you downloaded or verify all files if you saved them together.

```sh
grep ' PresSense-vX.Y.Z-alpha.N-macos-arm64.tar.gz$' SHA256SUMS | shasum -a 256 -c -
```

## Signed Windows updater qualification

The two reserved prereleases use one protected Release run per version. That run builds from the reviewed merge, waits for independent approval of the measured files, signs them, verifies the public bundles and publishes the verified draft. The owner kickoff only dispatches and records the original run so that GitHub can enforce prevention of self-review. It has no signing or release permissions.

Use [the Windows release procedure](../tools/managed-update/REHEARSAL.md) for **v0.1.999-alpha.1** first and **v0.2.0-alpha.18** second. Both are immutable qualification builds. Their publication supplies the genuine inputs to the Settings rollback and retry test. Record a successful rollback before trying a fresh install on that same profile. Neither release represents acceptance of the post-test product or approval for Beta. Later product changes use Alpha.19 or a newer version.

### Install the Windows Alpha.19.1 hotfix

Earlier clients cannot discover the dotted version. Use the [official Alpha.19.1 release](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-alpha.19.1) when published. Alpha.19 remains immutable. The signed route uses the Windows managed archive and its update index. Verify both GitHub attestations against the release workflow and the reviewed source before running any file. Follow the [managed installation procedure](../tools/managed-update/REHEARSAL.md). Keep the previous installation and profile for rollback. The ordinary Windows ZIP has a different purpose and does not enroll the managed updater.

After installation, select Alpha in **Settings → App updates** to check for the reviewed Alpha.20 successor when available. Review the exact version before approving an install. A missing or unverifiable successor cannot be installed.

## Cut an experimental release

1. Update the desktop version and lockfile. Firmware reads the desktop manifest at configure time. Add a matching `## vX.Y.Z-alpha.N` entry to [CHANGELOG.md](../CHANGELOG.md). A beta-shaped tag stages a prerelease; it does not promote it.
2. For a read-only tooling rehearsal, check that `main` contains the intended source in the canonical repository. In [Actions -> Release](https://github.com/JediRhymeTrix/PresSense/actions/workflows/release.yml), choose `main` and leave **publish** off. That workflow rebuilds fresh archives; a rehearsal or ordinary CI run does not authorize publishing those bytes.
3. Stage only the frozen, independently verified artifacts that passed the signed and combined acceptance gates below, including the required managed Windows assets. Attach the exact inventory to a draft. Authenticate the server readback and compare the release ID, tag target, asset IDs, sizes and SHA-256 hashes with the approved inventory before publishing; stop on any difference. If the available release workflow rebuilds the package or cannot stage the full verified managed inventory, do not use it to publish. Wait for a reviewed publication path that can use the exact approved bytes.
4. Check the tag, build record, GitHub run, channel label and every uploaded asset in the exact approved release inventory, including the build record and checksums. Retries require identical hashes for every existing asset, including build metadata. A new run or attempt changes the build record. On mismatch, stop and inspect the draft. Use a new version for different bytes. A later commit with the same version can recover an empty draft created by the workflow. After assets are attached, use a new version for a changed commit. A complete published prerelease is retained. If a differing tag or release exists, resolve it deliberately without moving a published build.

The workflow uses GitHub's job token. GitHub Releases and temporary Actions artifacts are the only distribution channels. Public repository access does not grant a license to redistribute PresSense.

**Before general Alpha publication.** Verify the signed Settings sequence on a clean per-user Windows installation. First force a failure before Ready, confirm the original app and profile are restored, then review and install the exact same update with fresh consent. Complete combined simulated and real-hardware S.UAT on that candidate. Ordinary CI, fixtures, and portable installation do not satisfy these gates.

## Productization and beta promotion

**Optional pre-RC product consult.** Before freezing a candidate, an independent reviewer can compare the shipped baseline with the proposed product, guides, and evidence to identify fixable gaps. This is an advisory review, not user acceptance, a release GO, or permission to promote. For each proposal record:

| Observed user-facing gap | Evidence (baseline vs. candidate) | Priority, scope, effort | Exact acceptance criteria | Owner | Ship now or defer |
| --- | --- | --- | --- | --- | --- |
| What a user cannot do or understand | Where it was observed, and what is still unverified | Severity, affected surfaces, and size of the fix | Observable pass/fail result and test method | Who will follow through | Decision and rationale |

Route approved ship-now fixes through normal release integration. The release integrator owns the exact freeze, rebuild, and assignment of independent S.UAT and review. Review and land changes before freeze. If a material change lands after freeze, the integrator must re-freeze the exact source and build options, rebuild the artifacts, and rerun affected checks and the exact-candidate docs-only S.UAT and original-finder regression. A result from another commit, platform, or artifact flavor is not acceptance evidence. Record nonblocking deferrals and limit claims accordingly. In the same approved integration change, align the project and agent guidance with the user-facing guides, evaluator/S.UAT expectations, and release decision. Freeze the contributor snapshot bytes with the artifacts and use the same verified snapshot in the managed and ordinary packages. Verify exact asset names and measurements against the frozen evidence; do not carry old numbers or implied updater support forward. Keep private evidence paths, machine identifiers, and profile details out of repo guidance and public artifacts.

**Choosing a version.** The independent promotion reviewer recommends an unused release version from the actual changelog, published history and compatibility of installed updaters. The owner reviews that recommendation and separately authorizes public promotion. Automatic numbering can continue from the approved version. A reserved version in the client policy does not decide the outcome. If the recommendation changes a signed update path, review client compatibility and bind the exact new path before freezing or signing.

**Formal promotion.** After the Alpha prerelease is live and its hardware checks have passed, begin a separate, full-context **Astra High** evaluation of the frozen Beta candidate without an additional Alpha approval hold. Official managed Windows FIRST enrollment happens only after publication, against that exact Alpha release, never a local build or draft. Enrollment is required before the Beta update test, not before evaluation starts. The evaluator receives the exact commit/tree, build options, archive hashes, baseline and change scope, and evidence and known exclusions from the [combined acceptance guide](qa/ui-combined-acceptance.md). It must review:

- The actual product surface and public README, site, setup, compatibility, and release notes. Document unsupported paths accurately.
- All required CI checks and the extracted archives for the exact candidate, including matching host/firmware inventory and provenance. Any updater claim needs separately verified trust, supported format, and recovery evidence.
- Platform-specific results, distinct blind S.UAT and authorized live checks, and only reproducible measured resource claims. Name what was not tested.

A HOLD or unverified blocking gate stops promotion. After evaluation passes, stage the immutable candidate as a GitHub prerelease on its `vX.Y.Z-beta.N` tag with an explicit Public Beta title. On the designated Windows test machine, run the in-app updater from the enrolled Alpha to install that exact staged Beta. Verify the installed version and artifact identity, preserved profile and settings, and regular UI. Leave the verified Beta RC installed and wait for explicit release-owner approval to promote it.

After approval, [edit the same GitHub release](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository#editing-a-release) to clear the prerelease flag only. Do not move the tag, rebuild or replace assets, or change the title, release notes, or other metadata. Verify the release ID, tag target, asset IDs and hashes, release notes, site links, and prerelease status after the edit. Public Beta is not a stable-release claim.
