"""Validate protected upstream launcher byte-custody records, not issuer authority."""
import json
import re

import package_windows as core

NAME = "launcher-custody.json"
SCHEMA = "presense-managed-launcher-custody-v1"
MAX = 4096
FIELDS = {"schema", "source_commit", "source_tree", "run_id", "run_attempt", "launcher_size",
          "launcher_sha256", "witness_response_sha256", "witness_sha256", "issuer_policy_sha256"}


def encode(record):
    return (json.dumps(record, sort_keys=True, separators=(",", ":")) + "\n").encode("ascii")


def parse(raw, commit, run_id):
    core.require(0 < len(raw) <= MAX, "bounded launcher custody record required")
    record = json.loads(raw, object_pairs_hook=core.unique)
    core.require(type(record) is dict and set(record) == FIELDS and record["schema"] == SCHEMA
                 and encode(record) == raw and record["source_commit"] == commit
                 and type(record["run_id"]) is int and record["run_id"] == run_id
                 and 0 < run_id < 10**16 and type(record["run_attempt"]) is int and record["run_attempt"] == 1,
                 "launcher custody does not match the exact original build")
    for name in ("source_commit", "source_tree"):
        value = record[name]
        core.require(type(value) is str and re.fullmatch(r"[0-9a-f]{40}", value) and value != "0" * 40,
                     "invalid custody source identity")
    for name in ("launcher_sha256", "witness_response_sha256", "witness_sha256", "issuer_policy_sha256"):
        value = record[name]
        core.require(type(value) is str and core.HASH.fullmatch(value) and value != "0" * 64,
                     "invalid custody proof digest")
    size = record["launcher_size"]
    core.require(type(size) is int and 0 < size <= core.MAX_ENTRY, "invalid custody launcher size")
    return record


def require_image(record, captured):
    core.require(captured == (record["launcher_size"], record["launcher_sha256"]),
                 "captured launcher does not match the independently qualified bytes")
