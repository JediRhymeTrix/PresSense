"""Compare a GitHub release JSON response on stdin with the exact local files."""
import hashlib
import json
import sys
from pathlib import Path


def verify(root, release):
    assets = release["assets"]
    local = {p.name: p for p in root.iterdir()}
    if not local or sorted(local) != sorted(a["name"] for a in assets):
        raise ValueError("Missing, duplicate or unexpected release asset")
    for asset in assets:
        path = local[asset["name"]]
        if path.is_symlink() or not path.is_file() or not path.stat().st_size:
            raise ValueError("Invalid local release file")
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        if (asset["state"] != "uploaded" or asset["size"] != path.stat().st_size
                or asset.get("digest") != "sha256:" + digest):
            raise ValueError(f"Unverified release bytes for {path.name}")


if __name__ == "__main__":
    verify(Path("release-output"), json.load(sys.stdin))
