"""Stage the source-matched holdout tools for a private portable QA package."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil

ROOT = Path(__file__).resolve().parents[2]


def stage(package, commit):
    if not re.fullmatch(r"[a-f0-9]{40}", commit):
        raise ValueError("Expected the full QA package commit SHA.")
    support = package / "internal" / "support"
    support.mkdir(parents=True, exist_ok=False)
    fixtures = ROOT / "tests" / "fixtures"
    assets = {
        "score_holdout.py": ROOT / "tools" / "bench" / "score_holdout.py",
        "HOLDOUT.md": ROOT / "docs" / "qa" / "portable-holdout.md",
        "synthetic.conf": fixtures / "fast.conf",
    }
    for name, source in assets.items():
        shutil.copyfile(source, support / name)

    labels = (fixtures / "room.labels").read_text(encoding="ascii").splitlines()
    trace = (fixtures / "room.replay").read_text(encoding="ascii").splitlines()
    records = [line for line in trace if line and not line.startswith("#")]
    end = int(records[-1].split()[0]) + 1
    synthetic = [
        "# PresSense continuous holdout 1",
        "# SYNTHETIC QA fixture. No empirical radar or hardware validation.",
        *(f"# label {line}" for line in labels if line and not line.startswith("#")),
        *records, f"{end} tick", f"# end {end}",
    ]
    (support / "synthetic.replay").write_bytes(("\n".join(synthetic) + "\n").encode("ascii"))
    manifest = {
        "kind": "private-portable-qa-holdout",
        "commit": commit,
        "python_minimum": "3.9",
        "fixture_evidence": "synthetic",
        "files": {path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                  for path in sorted(support.iterdir())},
    }
    (support / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="ascii")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("commit")
    args = parser.parse_args()
    stage(args.package, args.commit)
