"""Check availability of existing reviewed role PEs, never accreditation or commissioning."""
import argparse
from contextlib import ExitStack
import json
import re
import os
from pathlib import Path

import package_windows as core

SCHEMA = "presense-native-issuer-link-pins-v1"
ROLES = {
    "commissioned_alpha_issuer": "commissioned-alpha-issuer.exe",
    "commissioned_alpha_verifier": "commissioned-alpha-verifier.exe",
    "disposable_alpha_issuer": "disposable-alpha-issuer.exe",
    "disposable_alpha_verifier": "disposable-alpha-verifier.exe",
}
LEAF = "native-link-manifest.json"
FIELDS = {"schema", "source_commit", "source_tree"} | {r + "_sha256" for r in ROLES}


def exact_hex(value, width):
    return type(value) is str and re.fullmatch(f"[0-9a-f]{{{width}}}", value) and int(value, 16)


def reviewed(raw, digest, source, tree):
    core.require(0 < len(raw) <= 4096 and exact_hex(digest, 64)
                 and core.digest(raw) == digest, "external reviewed manifest digest mismatch")
    core.require(exact_hex(source, 40) and exact_hex(tree, 40), "missing exact independently pinned source")
    obj = json.loads(raw, object_pairs_hook=core.unique)
    core.require(type(obj) is dict and set(obj) == FIELDS and obj["schema"] == SCHEMA
                 and obj["source_commit"] == source and obj["source_tree"] == tree,
                 "unknown or different managed pin manifest scope")
    expected = {r:obj[r + "_sha256"] for r in ROLES}
    core.require(all(exact_hex(v, 64) for v in expected.values()) and len(set(expected.values())) == 4,
                 "missing or overlapping reviewed role pins")
    return expected


def read_kit(root, digest, source, tree):
    core.require(root.is_absolute() and not any(p in (".", "..") for p in root.parts),
                 "absolute dedicated kit root required")
    with core.windows_stage(root) as (names, held):
        expected_names = sorted((LEAF, *ROLES.values()))
        core.require(sorted(names()) == expected_names, "unexpected or missing kit leaf")
        manifest_file = held(LEAF)
        manifest = manifest_file.read(4097)
        expected = reviewed(manifest, digest, source, tree)
        outputs = {}
        for role, name in ROLES.items():
            image = held(name)
            size = os.fstat(image.fileno()).st_size
            core.require(0 < size <= core.MAX_ENTRY, "image outside managed PE bounds")
            core.validate_pe(image)
            actual_size, pin, _ = core.sample(image, size)
            core.require(actual_size == size and pin == expected[role], f"{role}: measured image does not match reviewed pin")
            outputs[role] = {"bytes": size, "sha256": pin}
        manifest_file.seek(0)
        core.require(sorted(names()) == expected_names and manifest_file.read(4097) == manifest,
                     "held kit changed during review")
    return {"status":"all-listed-bytes-match-not-an-authorization", "source_commit":source,
            "source_tree":tree, "external_manifest_sha256":digest, "roles":outputs}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("held_kit", type=Path)
    parser.add_argument("externally_reviewed_manifest_sha256")
    parser.add_argument("reviewed_source_commit")
    parser.add_argument("reviewed_source_tree")
    args = parser.parse_args()
    if os.name != "nt":
        parser.exit(1, "Native Windows held-file review required.\n")
    try:
        result = read_kit(args.held_kit, args.externally_reviewed_manifest_sha256,
                          args.reviewed_source_commit, args.reviewed_source_tree)
    except (OSError, ValueError, TypeError, KeyError) as e:
        parser.exit(1, f"Four-role input check refused: {e}\n")
    print(json.dumps(result, sort_keys=True, separators=(",",":")))


if __name__ == "__main__":
    main()
