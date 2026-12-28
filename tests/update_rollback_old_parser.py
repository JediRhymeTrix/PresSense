"""Check a sealed previous helper against disposable profile bytes only.

The native `validate` path parses configuration, without opening devices.
Pass the independently verified previous helper and its recorded digest.
"""
import argparse
import hashlib
from pathlib import Path
import subprocess
import tempfile

parser = argparse.ArgumentParser()
parser.add_argument("previous_helper", type=Path)
parser.add_argument("expected_sha256")
args = parser.parse_args()
helper = args.previous_helper.resolve(strict=True)
assert hashlib.sha256(helper.read_bytes()).hexdigest() == args.expected_sha256
base = (Path(__file__).resolve().parents[1] / "config.example.conf").read_bytes()
with tempfile.TemporaryDirectory() as scratch:
    root = Path(scratch)
    profile = root / "presence.conf"
    for suffix, should_accept in [(b"", True), (b"\nmedia_resume_on_return=false\n", False),
                                   (b"\nmedia_resume_on_return=true\n", False), (b"", True)]:
        profile.write_bytes(base + suffix)
        result = subprocess.run([str(helper), "validate", str(profile)], cwd=root,
                                capture_output=True, timeout=5)
        assert (result.returncode == 0) == should_accept, result.stderr
print("Previous native parser: original and exact-restored accepted; both new field values rejected.")
