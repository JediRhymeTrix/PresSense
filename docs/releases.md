# Builds and releases

[View releases and prereleases](https://github.com/JediRhymeTrix/PresSense/releases).

## Beta.1 downloads

[Full public beta notes](https://github.com/JediRhymeTrix/PresSense/releases/tag/v0.2.0-beta.1) · [SHA256SUMS](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/SHA256SUMS) · [Build record](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/BUILDINFO.txt)

**Ordinary archives** · [Windows x64](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/PresSense-v0.2.0-beta.1-windows-x64.zip) · [macOS Apple silicon](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/PresSense-v0.2.0-beta.1-macos-arm64.tar.gz) · [Linux x64](https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0-beta.1/PresSense-v0.2.0-beta.1-linux-x64.tar.gz)

Both Windows editions support per-screen [OLED protection](oled.md), manual and per-app [HDR format](hdr-format.md) choices and opt-in [Developer Events](developer-events.md). Experimental Dolby Vision playback matching ships only in the ordinary Windows ZIP. The managed edition uses a separate launcher, a signed update index and a [one-time installation procedure](#first-managed-beta-installation). GitHub attestations verify the managed ZIP and index. Windows executables have no Authenticode signature.

Keep an intact copy of your previous installation and settings. If you use a portable profile, include that folder in the backup. Quit the old app before starting live monitoring in another copy so only one process owns the radar.

## Ordinary downloads

| Asset suffix | Contents |
| --- | --- |
| `windows-x64.zip` | Windows desktop and native agent |
| `macos-arm64.tar.gz` | Apple silicon desktop and native agent |
| `linux-x64.tar.gz` | Linux desktop and native agent with live radar and optional USB camera checks on KDE Plasma Wayland |
| `esp32s3-super-mini.zip` | Recommended S3 USB build, target manifest, generated flash plan and guarded installer |
| `esp32c3-super-mini.zip` | Separate legacy C3 USB build with its own manifest and images |
| `SHA256SUMS` | SHA-256 for the packages and build record |
| `BUILDINFO.txt` | Exact Git commit, hosted workflow run and attempt, targets and signing status |

Keep the desktop and native agent together and follow the included [START-HERE](START-HERE.md). The [firmware guide](FIRMWARE-START-HERE.md) explains board identification and flashing. The macOS app uses ad hoc signing without Apple Developer ID or notarization. Ordinary Windows and Linux archives are unsigned.

### Choose an update route

Expand **Updates & more** in **Settings → About**. [Check your channel](desktop.md#check-for-an-app-release) and review the release notes. A listing alone cannot verify a download.

- **Ordinary Windows ZIP**. Download and verify a fresh archive. Extract to its own folder. Keep the previous installation and back up your settings before switching. Checking a channel does not enroll this ZIP in managed updates.
- **Managed Windows installation**. Use the enrolled launcher. Only eligible, verified successors can be installed in the app. Review the exact version and identity before choosing **Install and restart**. Stop if the offer differs from the release you intended. See [Alpha.19.1 installation](#install-the-windows-alpha191-hotfix) or [first managed Beta installation](#first-managed-beta-installation) for the applicable procedure.
- **macOS**. Verify the downloaded archive before extracting in Finder. PresSense leaves extraction and installation to you.
- **Linux**. Use your package manager where applicable. For a portable installation, verify the matching archive. If the helper cannot extract a release, download the complete archive from the official release page, [check its SHA-256](#verify-a-download) and extract it into a new folder. Installation remains manual.

## Verify a download

Use the checksum file from the same release. These examples use Beta.1. Substitute the filename for your platform and version. On Windows compare the printed hash to the line for that filename.

```powershell
Get-FileHash -Algorithm SHA256 .\PresSense-v0.2.0-beta.1-windows-x64.zip
```

On macOS or Linux, substitute the file you downloaded or verify all files if you saved them together.

```sh
grep ' PresSense-v0.2.0-beta.1-macos-arm64.tar.gz$' SHA256SUMS | shasum -a 256 -c -
```

## Signed Windows updater qualification

The two reserved prereleases use one protected Release run per version. That run builds from the reviewed merge, waits for independent approval of the measured files, signs them, verifies the public bundles and publishes the verified draft. The owner kickoff only dispatches and records the original run so that GitHub can enforce prevention of self-review. It has no signing or release permissions.

Use [the Windows release procedure](../tools/managed-update/REHEARSAL.md) for **v0.1.999-alpha.1** first and **v0.2.0-alpha.18** second. Both are immutable qualification builds. Their publication supplies the genuine inputs to the Settings rollback and retry test. Record a successful rollback before trying a fresh install on that same profile. Neither release represents acceptance of the post-test product or approval for Beta. Later product changes use Alpha.19 or a newer version.

### Install the Windows Alpha.19.1 hotfix

Earlier clients cannot discover the dotted version. On [Releases](https://github.com/JediRhymeTrix/PresSense/releases), look for the exact tag `v0.2.0-alpha.19.1`. Stop if the release or either required asset is missing. Alpha.19 remains immutable. The signed route requires `PresSense-v0.2.0-alpha.19.1-windows-x64-managed.zip` and `update-index.json`. Verify both GitHub attestations against the release workflow and the reviewed source before running any file. Follow the [managed installation procedure](../tools/managed-update/REHEARSAL.md). Keep the previous installation and profile for rollback. The ordinary Windows ZIP has a different purpose and does not enroll the managed updater.

Enrollment creates a separate profile. It does not import your settings or register login launch. Keep only one monitoring process in control of the radar. The Alpha.19.1 launcher accepts only its pinned Alpha successor. Selecting Beta cannot skip that requirement. Check the managed installation procedure above for the exact route and recovery steps.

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

**Formal promotion.** After the Alpha prerelease is live and its hardware checks have passed, begin a separate, full-context **Astra High** evaluation of the frozen Beta candidate without an additional Alpha approval hold. Official Windows FIRST enrollment still requires its exact published Alpha. Keep that evidence with the original qualification pair. Evaluate the first managed Beta installation and any later in-app update separately. The evaluator receives the exact commit/tree, build options, archive hashes, baseline and change scope, and evidence and known exclusions from the [combined acceptance guide](qa/ui-combined-acceptance.md). It must review:

- The actual product surface and public README, site, setup, compatibility, and release notes. Document unsupported paths accurately.
- All required CI checks and the extracted archives for the exact candidate, including matching host/firmware inventory and provenance. Any updater claim needs separately verified trust, supported format, and recovery evidence.
- Platform-specific results, distinct blind S.UAT and authorized live checks, and only reproducible measured resource claims. Name what was not tested.

A HOLD or unverified blocking gate stops promotion. Staging a GitHub prerelease exposes the files publicly. After evaluation passes, obtain explicit authorization for that step. Use the protected Release workflow and independent review to stage the exact immutable candidate on its `vX.Y.Z-beta.N` tag with an explicit Public Beta title. A private build, rehearsal or draft cannot activate a signed managed installation. For the first Beta, verify the one-time installation below. For subsequent Betas, verify the in-app update from a compatible managed Beta.

### First managed Beta installation

The published Alpha.19.1 launcher cannot install Beta in Settings. Use this one-time procedure on the designated Windows test machine only after the approved Beta prerelease is published. The launcher accepts a first installation only in the canonical `%LOCALAPPDATA%\PresSense-Managed` root without an existing `active.json`; do not run `--install` over Alpha.19.1.

1. Confirm the approved Beta tag, release ID, target commit, successful protected run and asset inventory. Before executing anything, verify GitHub attestations for both the managed ZIP and the separately published `update-index.json` against `JediRhymeTrix/PresSense`, that commit and the same `.github/workflows/release.yml` run. Match the signed index to the exact Windows archive name, version, size and SHA-256. Stop on any mismatch or downgrade.
2. Quit the Alpha.19.1 desktop, launcher and helper, and confirm no update is pending and no monitoring process still owns the radar. Record the canonical managed root, its complete file inventory and hashes, the saved profile and any external settings paths, and the exact existing login command. Make and read back a separate restorable backup of the entire Alpha.19.1 root, settings and login entry. Keep its original signed files and rollback records together. Do not overwrite or combine version directories or profiles.
3. With those backups verified and every old process stopped, retain the whole original managed root outside the canonical path. Leave `%LOCALAPPDATA%\PresSense-Managed` absent or empty. As a standard user, place only `pressense-launcher.exe` from the verified Beta managed ZIP and the matching separately published `update-index.json` in that clean canonical root. Run `.\pressense-launcher.exe --install` there. The launcher fetches and verifies the release again, checks its own bytes and prepares the Beta slot without opening the profile. Stop if it selects a different release or the root is not clean.
4. Verify the active record and installed files against the approved Beta package. After `--install` exits and the installed slot is verified, create `%LOCALAPPDATA%\PresSense-Managed\profile` as the standard user while both versions remain closed. Then transfer only approved saved settings from the backup into that new profile and rebind any stored paths. Do not create the profile before `--install`. Launch the canonical launcher normally; verify Ready, exact version and artifact identity, regular UI, preserved settings, selected devices and one monitoring owner. If login launch was previously enabled, replace that one entry with the verified canonical launcher using `--background` only after Ready, then read it back. Do not add a duplicate startup entry.
5. If installation or validation fails, stop the Beta desktop, launcher and helper. Retain the failed Beta root separately for diagnosis, restore the complete original Alpha.19.1 root and matching profile at the canonical path, and restore the original login command together. Recheck the saved hashes and start the original launcher; confirm its Ready state, settings and single monitoring owner before ending recovery. Never restore only the executable or only the profile.

### Later managed Beta updates

From a compatible managed Beta, select **Beta** in Settings and choose **Check now**. For a strictly newer signed Beta, match the verified tag, release ID, index ID, package ID and SHA-256 to the approved release before choosing **Install and restart**. Require the same launcher bytes, fresh consent, verified recovery and successful restart. Record this in-app test separately. The first installation cannot establish it.

### Public promotion

Leave the verified candidate installed and wait for separate, explicit release-owner approval to promote it.

After approval, [edit the same GitHub release](https://docs.github.com/en/repositories/releasing-projects-on-github/managing-releases-in-a-repository#editing-a-release) to clear the prerelease flag only. Do not move the tag, rebuild or replace assets, or change the title, release notes, or other metadata. Verify the release ID, tag target, asset IDs and hashes, release notes, site links, and prerelease status after the edit. Public Beta is not a stable-release claim.
