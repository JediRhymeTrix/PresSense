param([Parameter(Mandatory = $true)][string] $Destination)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
New-Item -ItemType Directory -Path $Destination -Force | Out-Null
$root = (Resolve-Path $Destination).Path

function Get-PinnedFile([string] $Url, [string] $Path, [string] $Hash) {
    if (!(Test-Path $Path) -or (Get-FileHash $Path -Algorithm SHA256).Hash -ine $Hash) {
        Invoke-WebRequest -Uri $Url -OutFile $Path
    }
    if ((Get-FileHash $Path -Algorithm SHA256).Hash -ine $Hash) {
        throw "SHA-256 mismatch for $Path"
    }
}

$version = "1.32.0"
$revision = "39a1451d0f9b23fc4ebaed06a277127efa0374d0"
$hf = "https://huggingface.co/opencv/opencv_zoo"
$modelFolder = "models/person_detection_mediapipe"
Get-PinnedFile "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/microsoft.ml.onnxruntime.$version.nupkg" `
    "$root/onnxruntime.nupkg" "a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db"
Get-PinnedFile "$hf/resolve/$revision/$modelFolder/person_detection_mediapipe_2023mar.onnx" `
    "$root/person.onnx" "47fd5599d6fa17608f03e0eb0ae230baa6e597d7e8a2c8199fe00abea55a701f"
Get-PinnedFile "$hf/raw/$revision/$modelFolder/LICENSE" `
    "$root/License-person.txt" "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30"

Add-Type -AssemblyName System.IO.Compression.FileSystem
$archive = [IO.Compression.ZipFile]::OpenRead("$root/onnxruntime.nupkg")
try {
    foreach ($entry in $archive.Entries) {
        $name = $entry.FullName
        $target = switch -Regex ($name) {
            '^build/native/include/[a-zA-Z0-9_.-]+\.h$' { "$root/ort/$name"; break }
            '^runtimes/win-x64/native/onnxruntime(_providers_shared)?\.dll$' { "$root/ort/$name"; break }
            '^LICENSE$' { "$root/License-onnxruntime.txt"; break }
            '^ThirdPartyNotices\.txt$' { "$root/ThirdPartyNotices-onnxruntime.txt"; break }
        }
        if ($target) {
            New-Item -ItemType Directory -Path (Split-Path -Parent $target) -Force | Out-Null
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
        }
    }
}
finally {
    $archive.Dispose()
}
