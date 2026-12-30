[CmdletBinding()]
param(
    [switch]$WindowsTransientCandidate,
    [switch]$MacManualDownloadCandidate,
    [switch]$PlanOnly,
    [switch]$TestWindowsRelease,
    [switch]$Offline,
    [string]$TargetDirectory
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$mode = 'default'
$arguments = @('build', '--locked', '--release', '--bins')
if ($TestWindowsRelease) {
    if (-not $IsWindows -or $WindowsTransientCandidate -or $MacManualDownloadCandidate) {
        throw 'The Windows release tests use only the ordinary Windows feature set.'
    }
    $arguments = @('test', '--locked')
}
if ($Offline) { $arguments += '--offline' }
# Ordinary Linux release builds include the click-only portable extraction path.
# Windows, macOS and the user's launch-check preference are unchanged.
if ($IsLinux -and -not $WindowsTransientCandidate) {
    $arguments += @('--features', 'manual-app-download')
}
# Compile the opt-in Dolby listener in the ordinary Windows desktop too.
# This does not enroll a player, enable tracing or opt into managed updates.
if ($IsWindows -and -not $WindowsTransientCandidate -and -not $MacManualDownloadCandidate) {
    $arguments += @('--features', 'developer-webhooks-transport,windows-hdr-playback')
}
if ($WindowsTransientCandidate) {
    if (-not $IsWindows) { throw 'The transient candidate is Windows-only.' }
    $hostLine = @(rustc -vV | Where-Object { $_ -like 'host: *' })
    if ($LASTEXITCODE -ne 0 -or $hostLine.Count -ne 1 -or $hostLine[0] -cne 'host: x86_64-pc-windows-msvc') {
        throw 'The private transient candidate requires a native Windows x64 MSVC toolchain.'
    }
    if (-not $TargetDirectory) { throw 'Use a dedicated output directory for the Windows transient candidate.' }
    $mode = 'windows-transient-opt-in'
    $arguments += @('--target', 'x86_64-pc-windows-msvc', '--features', 'windows-transient-settings')
}
if ($MacManualDownloadCandidate) {
    if (-not $IsMacOS -or $WindowsTransientCandidate) { throw 'The manual download candidate requires its own native Apple Silicon build.' }
    $hostLine = @(rustc -vV | Where-Object { $_ -like 'host: *' })
    if ($LASTEXITCODE -ne 0 -or $hostLine.Count -ne 1 -or $hostLine[0] -cne 'host: aarch64-apple-darwin' -or
        [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture -ne [System.Runtime.InteropServices.Architecture]::Arm64) {
        throw 'The Mac manual candidate requires the native aarch64-apple-darwin toolchain and ARM64 host.'
    }
    $sdk = (& /usr/bin/xcrun --sdk macosx --show-sdk-path)
    if ($LASTEXITCODE -ne 0 -or $sdk -isnot [string] -or -not (Test-Path -LiteralPath $sdk -PathType Container)) {
        throw 'The installed Xcode macOS SDK could not be verified.'
    }
    if (-not $TargetDirectory) { throw 'The Mac manual candidate needs a separate output directory.' }
    $mode = 'macos-arm64-manual-download-opt-in'
    $arguments += @('--target', 'aarch64-apple-darwin', '--features', 'manual-app-download')
}
if ($TargetDirectory) {
    $TargetDirectory = [IO.Path]::GetFullPath($TargetDirectory)
    $arguments += @('--target-dir', $TargetDirectory)
}
$artifactDirectory = if ($TargetDirectory) { $TargetDirectory } elseif ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root 'desktop/target' }
if ($WindowsTransientCandidate) { $artifactDirectory = Join-Path $artifactDirectory 'x86_64-pc-windows-msvc' }
if ($MacManualDownloadCandidate) { $artifactDirectory = Join-Path $artifactDirectory 'aarch64-apple-darwin' }
$artifactDirectory = Join-Path $artifactDirectory 'release'
if ($PlanOnly) {
    [pscustomobject]@{ mode = $mode; cargoArguments = $arguments; artifacts = $artifactDirectory } | ConvertTo-Json -Compress
    return
}
if ($WindowsTransientCandidate) {
    if ($env:PRESSENSE_HELPER_SHA256 -cnotmatch '^[0-9a-f]{64}$' -or $env:PRESSENSE_SETUP_INDEX -cnotmatch '^[0-9a-f]{64}$' -or
        $env:PRESSENSE_BUILD_ID -cnotmatch '^[0-9a-f]{40}$') {
        throw 'Candidate requires the exact native helper SHA256, setup index SHA256 and source commit in the build environment.'
    }
    $actual = (git -C $root rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0 -or $actual -cne $env:PRESSENSE_BUILD_ID) { throw 'Candidate build ID does not match the source checkout.' }
    $dirty = @(git -C $root status --porcelain --untracked-files=normal)
    if ($LASTEXITCODE -ne 0 -or $dirty.Count -ne 0) { throw 'Candidate requires a clean checkout.' }
}
$originalDeploymentTarget = $env:MACOSX_DEPLOYMENT_TARGET
Push-Location (Join-Path $root 'desktop')
try {
    if ($MacManualDownloadCandidate) { $env:MACOSX_DEPLOYMENT_TARGET = '12.0' }
    cargo @arguments
    if ($LASTEXITCODE -ne 0) { throw "Rust desktop build failed ($LASTEXITCODE)." }
} finally {
    if ($MacManualDownloadCandidate) { $env:MACOSX_DEPLOYMENT_TARGET = $originalDeploymentTarget }
    Pop-Location
}
