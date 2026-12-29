"""Original read-held compiler input inventory; no staging, trust enrollment, or keys."""
from collections import defaultdict
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import PurePosixPath
import re

import package_reviewed_windows_pair as authority
import package_windows as core

ROOTS = frozenset({"source","cmake","ninja","vc","sdk","rust","python","cargo-cache"})
CAP = 16 * 1024 * 1024
SAFE = re.compile(r"[A-Za-z0-9_. +@-]{1,140}")
DEVICE = re.compile(r"(?i)(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\..*)?")


def inventory(raw, expected, commit, tree):
    core.require(0 < len(raw) <= CAP and core.digest(raw) == expected, "independent input inventory mismatch")
    val = json.loads(raw,object_pairs_hook=core.unique)
    core.require(type(val) is dict and set(val) == {"schema","source_commit","source_tree","files"}
                 and raw == authority.canonical(val)
                 and val["schema"] == "presense-held-product-compiler-inputs-v1"
                 and val["source_commit"] == commit and val["source_tree"] == tree,
                 "wrong original compiler input projection")
    files = val["files"]
    core.require(type(files) is dict and 0 < len(files) <= 50000, "invalid compiler input inventory size")
    all_names, direct = {}, defaultdict(dict)
    roots = set()
    for name,row in files.items():
        p = PurePosixPath(name)
        core.require(p.as_posix() == name and len(p.parts) > 1 and len(name) <= 340
                     and p.parts[0] in ROOTS
                     and all(SAFE.fullmatch(x) and x.lower() != ".git"
                             and x[0] != " " and x[-1] not in ". " and not DEVICE.fullmatch(x)
                             for x in p.parts)
                     and type(row) is list and len(row) == 2 and type(row[0]) is int
                     and 0 <= row[0] <= 1024**3 and type(row[1]) is str
                     and core.HASH.fullmatch(row[1]), "invalid projected file entry")
        for member in (p, *p.parents[:-1]):
            s = member.as_posix()
            folded = s.casefold()
            core.require(folded not in all_names or all_names[folded] == s, "projected input case collision")
            all_names[folded] = s
            root = member.parent.as_posix()
            marker = row if member == p else None
            core.require(member.name not in direct[root] or direct[root][member.name] == marker,
                         "projected directory/file collision")
            direct[root][member.name] = marker
        roots.add(p.parts[0])
    core.require(roots == ROOTS and "source/CMakeLists.txt" in files and "source/desktop/Cargo.lock" in files,
                 "required build and dependency roots missing")
    return direct



def bind_source_tree(files, commit_raw, commit, tree, read_tree, read_leaf):
    """Bind all independently selected source leaves to unfiltered original Git objects."""
    import hashlib

    def oid(kind, raw):
        return hashlib.sha1(f"{kind} {len(raw)}\0".encode()+raw).hexdigest()

    core.require(oid("commit",commit_raw) == commit
                 and commit_raw.startswith(f"tree {tree}\n".encode()),
                 "projected source commit/tree origin mismatch")
    seen = set()
    pending = [(tree,"source/",0)]
    while pending:
        expected,parent,depth = pending.pop()
        core.require(depth <= 24 and len(seen) <= 50000,"raw source tree exceeds structural bounds")
        raw = read_tree(expected)
        core.require(oid("tree",raw) == expected,"raw Git tree does not match original pointer")
        cursor = 0
        entries = set()
        while cursor < len(raw):
            split = raw.index(b" ",cursor)
            stop = raw.index(b"\0",split+1)
            mode = raw[cursor:split]
            name = raw[split+1:stop].decode("ascii")
            core.require(SAFE.fullmatch(name) and name.lower() != ".git" and name not in {".",".."}
                         and not DEVICE.fullmatch(name) and name[-1] not in ". " and name[0] != " "
                         and name.casefold() not in entries and stop+21 <= len(raw),
                         "invalid raw Git path or alias")
            entries.add(name.casefold())
            ref = raw[stop+1:stop+21].hex()
            cursor=stop+21
            path=parent+name
            if mode == b"40000":
                pending.append((ref,path+"/",depth+1))
            else:
                core.require(mode in (b"100644",b"100755") and path in files and path not in seen,
                             "unsupported, omitted or substituted Git leaf")
                size,digest = files[path]
                reader = read_leaf(path)
                blob = hashlib.sha1(f"blob {size}\0".encode())
                sha = hashlib.sha256()
                measured = 0
                with reader() as image:
                    image.seek(0)
                    while chunk := image.read(core.BLOCK):
                        measured += len(chunk)
                        core.require(measured <= size,"projected blob exceeds original size")
                        blob.update(chunk)
                        sha.update(chunk)
                core.require(measured == size and blob.hexdigest() == ref and sha.hexdigest() == digest,
                             "materialized input is not the reviewed raw Git blob")
                seen.add(path)
    core.require(seen == {name for name in files if name.startswith("source/")},
                 "projection contains an input outside the raw reviewed source tree")

@contextmanager
def hold_projection(root, policy_files, expected, commit, tree):
    """Physically hold all administered directories/images; refuse additions or substitutions."""
    raw = authority.plain_read(policy_files, "compiler-projection.json", CAP)
    direct = inventory(raw, expected, commit, tree)
    with ExitStack() as stack:
        observed = []
        source_leaf = {}
        for directory,expected_leaves in direct.items():
            physical = root.joinpath(*PurePosixPath(directory).parts)
            listing,files = stack.enter_context(core.windows_stage(physical, directory_check=authority.admin_owned_handle,
                                                                 file_check=authority.admin_owned_handle, borrow_files=True))
            core.require(set(listing()) == set(expected_leaves), "materialized compiler projection differs")
            observed.append((listing,expected_leaves))
            for leaf,row in expected_leaves.items():
                if row is None:
                    continue
                reader = files(leaf)
                if directory == "source" or directory.startswith("source/"):
                    source_leaf[directory+"/"+leaf] = reader
                with reader() as file:
                    st = os.fstat(file.fileno())
                    core.require(st.st_nlink == 1 and st.st_size == row[0]
                                 and core.sample(file,row[0])[:2] == tuple(row),
                                 "physical compiler input differs from independent projection")
        def read_leaf(path):
            return source_leaf[path]
        raw_commit = authority.plain_read(policy_files,"product-commit.object",256*1024)
        files = json.loads(raw,object_pairs_hook=core.unique)["files"]
        bind_source_tree(files,raw_commit,commit,tree,
                         lambda oid: authority.plain_read(policy_files,f"raw-tree-{oid}.object",1024*1024),
                         read_leaf)
        yield
        core.require(all(set(listing()) == set(expected) for listing,expected in observed),
                     "compiler projection listing changed")
