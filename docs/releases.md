# Private builds and releases

[View experimental downloads](https://github.com/JediRhymeTrix/PresSense/releases). Sign in with an account that has access to the private repository.

| Asset suffix | Contents |
| --- | --- |
| `windows-x64.zip` | Windows desktop and native agent |
| `macos-arm64.tar.gz` | Apple silicon desktop and native agent |
| `linux-x64.tar.gz` | Linux desktop and native agent with live radar and optional USB camera checks on KDE Plasma Wayland |
| `esp32s3-super-mini.zip` | Recommended S3 USB build, target manifest, generated flash plan and guarded installer |
| `esp32c3-super-mini.zip` | Separate legacy C3 USB build with its own manifest and images |
| `SHA256SUMS` | SHA-256 for the packages and build record |
| `BUILDINFO.txt` | Exact Git commit, hosted workflow run and attempt, targets and signing status |

Keep both desktop executables together and follow the included [START-HERE](START-HERE.md). The [firmware guide](FIRMWARE-START-HERE.md) covers explicit device identification and flashing. Downloads use ad hoc signing on macOS without Developer ID or notarization. Windows and Linux archives are unsigned and separate from the app’s signed local-feed staging mechanism. Remote updates and physical hardware qualification are pending.

## Verify a download

Use the checksum file from the same private release. On Windows compare the printed hash to the line for your exact filename.

```powershell
Get-FileHash -Algorithm SHA256 .\PresSense-v0.2.0-alpha.13-windows-x64.zip
```

On macOS or Linux, substitute the file you downloaded or verify all files if you saved them together.

```sh
grep ' PresSense-v0.2.0-alpha.13-macos-arm64.tar.gz$' SHA256SUMS | shasum -a 256 -c -
```

## Cut an experimental release

1. Update the desktop version and lockfile, plus the embedded firmware version in `firmware/CMakeLists.txt`. Add a matching `## vX.Y.Z-alpha.N` entry to [CHANGELOG.md](../CHANGELOG.md). The workflow also accepts beta and rc suffixes.
2. Check that `main` contains the intended source and the repository remains private. In [Actions → Release](https://github.com/JediRhymeTrix/PresSense/actions/workflows/release.yml), use **Run workflow**, choose `main`, and enter the version tag. Leave **publish** off for a read-only rehearsal. Only after reviewing the results, dispatch again on the same commit with **publish** enabled. This builds fresh artifacts. A plain Git push runs CI without publishing.
3. The release work reuses read-only CI for all targets. CI builds and then extracts and smoke-tests the actual archives, including the desktop’s native replay and pipe fixture. It inspects and re-extracts both S3 and C3 firmware ZIPs with native target images and matching manifest hashes. The write-scoped job checks repository privacy again, uploads to a draft, verifies server-side hashes and publishes only the prerelease.
4. Check the tag, build record, GitHub run, visible Experimental preview label and all seven uploaded assets. Retries require identical hashes for every existing asset, including build metadata. A new run or attempt changes the build record. On mismatch, stop and inspect the draft. Use a new version for different bytes. A later commit with the same version can recover an empty draft created by the workflow. After assets are attached, use a new version for a changed commit. A complete published prerelease is retained. If a differing tag or release exists, resolve it deliberately without moving a published build.

The workflow uses GitHub's job token. GitHub Releases and temporary Actions artifacts are the only distribution channels. The owner controls repository access and any future licensing decision.
