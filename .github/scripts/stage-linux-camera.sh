#!/usr/bin/env bash
set -euo pipefail

root="$1"
mkdir -p "$root"
version=1.32.0
revision=39a1451d0f9b23fc4ebaed06a277127efa0374d0
source=https://huggingface.co/opencv/opencv_zoo
folder=models/person_detection_mediapipe

pinned() {
  local url="$1" target="$2" digest="$3"
  if ! printf '%s  %s\n' "$digest" "$target" | sha256sum --check --status; then
    curl --fail --location --silent --show-error --retry 3 --output "$target.tmp" "$url"
    printf '%s  %s\n' "$digest" "$target.tmp" | sha256sum --check
    mv "$target.tmp" "$target"
  fi
}

pinned "https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$version/microsoft.ml.onnxruntime.$version.nupkg" \
  "$root/onnxruntime.nupkg" a9150bc2992cbbb6722070da9910e1ffa989a8bfc67bdd5bb8e745ca755641db
pinned "$source/resolve/$revision/$folder/person_detection_mediapipe_2023mar.onnx" \
  "$root/person.onnx" 47fd5599d6fa17608f03e0eb0ae230baa6e597d7e8a2c8199fe00abea55a701f
pinned "$source/raw/$revision/$folder/LICENSE" \
  "$root/License-person.txt" cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30

python3 - "$root" <<'PY'
from pathlib import Path
from shutil import copyfileobj
from sys import argv
from zipfile import ZipFile

root = Path(argv[1])
headers = "build/native/include/"
runtime = "runtimes/linux-x64/native/"
with ZipFile(root / "onnxruntime.nupkg") as archive:
    assets = {
        runtime + "libonnxruntime.so": root / "ort" / "libonnxruntime.so",
        runtime + "libonnxruntime_providers_shared.so": root / "ort" / "libonnxruntime_providers_shared.so",
        "LICENSE": root / "License-onnxruntime.txt",
        "ThirdPartyNotices.txt": root / "ThirdPartyNotices-onnxruntime.txt",
    }
    for name in archive.namelist():
        header = name.removeprefix(headers)
        if name.startswith(headers) and "/" not in header and header.endswith(".h"):
            assets[name] = root / "ort" / "include" / header
    for name, target in assets.items():
        target.parent.mkdir(parents=True, exist_ok=True)
        with archive.open(name) as source, target.open("wb") as dest:
            copyfileobj(source, dest)
PY
