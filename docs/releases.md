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

On Windows, macOS and Linux builds with **App updates**, [check the selected release channel in Settings](desktop.md#check-for-an-app-release) and open the official release notes and download links. This public check lists newer versions; it does not verify or install a package. For the ordinary packages above, download and verify the matching archive, then follow your platform's normal installation method. On macOS, download in your browser and compare the published SHA-256 before extracting in Finder. PresSense does not extract or install Mac updates. Supported Linux x64 portable builds can download the matching archive, compare it with the release SHA-256 and extract it into Downloads without installing it. For package-managed installations, use the package manager. Managed installation is a separate Windows-only qualification and is not available in these downloads.

## Verify a download

Use the checksum file from the same release. Replace the example filename with the exact artifact for your selected version and platform. On Windows compare the printed hash to the line for that filename.

```powershell
Get-FileHash -Algorithm SHA256 .\PresSense-vX.Y.Z-alpha.N-windows-x64.zip
```

On macOS or Linux, substitute the file you downloaded or verify all files if you saved them together.

```sh
grep ' PresSense-vX.Y.Z-alpha.N-macos-arm64.tar.gz$' SHA256SUMS | shasum -a 256 -c -
```

## Cut an experimental release

1. Update the desktop version and lockfile, plus the embedded firmware version in `firmware/CMakeLists.txt`. Add a matching `## vX.Y.Z-alpha.N` entry to [CHANGELOG.md](../CHANGELOG.md). The current workflow accepts beta and rc suffixes syntactically, but it always sets the GitHub prerelease flag; a beta-shaped tag does not implement Public Beta promotion.
2. Check that `main` contains the intended source in the canonical PresSense repository. In [Actions → Release](https://github.com/JediRhymeTrix/PresSense/actions/workflows/release.yml), use **Run workflow**, choose `main`, and enter the version tag. Leave **publish** off for a read-only rehearsal. Only after reviewing the results, dispatch again on the same commit with **publish** enabled. This builds fresh artifacts. A plain Git push runs CI without publishing.
3. The release work reuses read-only CI for all targets. CI builds and then extracts and smoke-tests the actual archives, including the desktop’s native replay and pipe fixture. It inspects and re-extracts both S3 and C3 firmware ZIPs with native target images and matching manifest hashes. The write-scoped job checks the repository and main branch again, uploads to a draft, verifies server-side hashes and publishes only the prerelease.
4. Check the tag, build record, GitHub run, channel label and every uploaded asset in the exact approved release inventory, including the build record and checksums. Retries require identical hashes for every existing asset, including build metadata. A new run or attempt changes the build record. On mismatch, stop and inspect the draft. Use a new version for different bytes. A later commit with the same version can recover an empty draft created by the workflow. After assets are attached, use a new version for a changed commit. A complete published prerelease is retained. If a differing tag or release exists, resolve it deliberately without moving a published build.

The workflow uses GitHub's job token. GitHub Releases and temporary Actions artifacts are the only distribution channels. Public repository access does not grant a license to redistribute PresSense.

## Productization and beta promotion

**Optional pre-RC product consult.** Before freezing a candidate, an independent reviewer can compare the shipped baseline with the proposed product, guides, and evidence to identify fixable gaps. This is an advisory review, not user acceptance, a release GO, or permission to promote. For each proposal record:

| Observed user-facing gap | Evidence (baseline vs. candidate) | Priority, scope, effort | Exact acceptance criteria | Owner | Ship now or defer |
| --- | --- | --- | --- | --- | --- |
| What a user cannot do or understand | Where it was observed, and what is still unverified | Severity, affected surfaces, and size of the fix | Observable pass/fail result and test method | Who will follow through | Decision and rationale |

Route approved ship-now fixes through normal release integration. The release integrator owns the exact freeze, rebuild, and assignment of independent S.UAT and review. Review and land changes before freeze. If a material change lands after freeze, the integrator must re-freeze the exact source and build options, rebuild the artifacts, and rerun affected checks and the exact-candidate docs-only S.UAT and original-finder regression. A result from another commit, platform, or artifact flavor is not acceptance evidence. Record nonblocking deferrals and limit claims accordingly. In the same approved integration change, align the project and agent guidance with the user-facing guides, evaluator/S.UAT expectations, and release decision. Verify exact asset names and measurements against the frozen evidence; do not carry old numbers or implied updater support forward. Keep private evidence paths, machine identifiers, and profile details out of repo guidance and public artifacts.

**Formal promotion.** After the alpha has shipped, collect explicit owner acceptance of the actual evaluator build and obtain a separate, full-context **Astra High** review on the frozen candidate proposed for public beta. The evaluator's user acceptance covers their observed experience; it is not a review verdict or authorization for a later artifact. The independent review receives the exact commit/tree, build options, archive hashes, baseline and change scope, and the evidence and known exclusions from the [combined acceptance guide](qa/ui-combined-acceptance.md). It must review:

- The actual product surface and public README, site, setup, compatibility, and release notes. Document unsupported paths accurately.
- All required CI checks and the extracted archives for the exact candidate, including matching host/firmware inventory and provenance. Any updater claim needs separately verified trust, supported format, and recovery evidence.
- Platform-specific results, distinct blind S.UAT and authorized live checks, and only reproducible measured resource claims. Name what was not tested.

A HOLD or unverified blocking gate stops promotion. A GO makes the exact frozen candidate eligible for an explicit publication decision; it does not publish or promote automatically. Alpha ships as a GitHub prerelease. After that exact alpha is shipped and accepted by the user, and full-context Astra High has issued a GO on the exact candidate, publish **Public Beta** as a normal GitHub Release with the **prerelease flag off**, using a `vX.Y.Z-beta.N` tag and an explicit beta name. That label is not a stable-release claim. The current prerelease-only workflow cannot perform this promotion. Until a separately reviewed and approved publication path supports the required flag and verifies the exact inventory, promotion is blocked; do not publish a beta as a GitHub prerelease or flip a live flag as a workaround. Verify the live tag, channel, asset hashes, release notes, and site links after publication. Never move a published tag or reuse its approval for changed bytes.
