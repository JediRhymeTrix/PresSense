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
GO_SAFE = re.compile(r"(?:[A-Za-z0-9_. +@-]|![a-z]){1,140}")
DEVICE = re.compile(r"(?i)(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\..*)?")


# The locked Go build requires full module trees for go mod verify, including
# these exact Windows-safe upstream testdata paths. This list never applies
# to product source, programs, archive member names outside these modules or tools.
_GO_MODULE_FIXTURES=(
    "github.com/aws/smithy-go@v1.28.11/transport/http/protocol/internal/json/testdata/test_parsing/n_structure_trailing_#.json",
    "github.com/go-openapi/loads@v0.25.4/testdata/bugs/145/Program Files (x86)/AppName/ref.json",
    "github.com/go-openapi/loads@v0.25.4/testdata/bugs/145/Program Files (x86)/AppName/todos-expanded.json",
    "github.com/go-openapi/loads@v0.25.4/testdata/bugs/145/Program Files (x86)/AppName/todos.common.json",
    "github.com/go-openapi/loads@v0.25.4/testdata/bugs/145/Program Files (x86)/AppName/todos.json",
    "github.com/go-openapi/spec@v1.0.2/testdata/bugs/145/Program Files (x86)/AppName/ref.json",
    "github.com/go-openapi/spec@v1.0.2/testdata/bugs/145/Program Files (x86)/AppName/todos.common.json",
    "github.com/go-openapi/spec@v1.0.2/testdata/bugs/145/Program Files (x86)/AppName/todos.json",
)
_GO_TUF_FIXTURE_PREFIX=(
    "github.com/theupdateframework/go-tuf@v0.7.1/client/testdata/"
    "go-tuf-transition-M3/consistent-snapshot-true/"
)
_GO_TUF_FIXTURES=frozenset(_GO_TUF_FIXTURE_PREFIX+p for p in (
    "0/repository/"
    "33b282c1970996734deff944f2862f84b196f0b2b67dfa7383f75f95ef3e8673602aa411e05572075729ead6caa35df6720ce5723fd67c63d4aaa81dd966c5a4.snapshot.json",
    "0/repository/"
    "6ecff211b4df20d84e5a99a1145b7f96752efe880147439a3a8c2ecc080762f84b5b784da1b41d2ccb1492d112c521b4b82973589285dfbcfbb6c423c559ff4e.targets.json",
    "1/repository/"
    "118c2a2b6b9f7bc667dca8404a2671910a22b6fe48e460816a9f6f2be66f7806a789c9dc4880d2c2812c0bc7607caac30cc0a8299183fd7228e1049f6920ce22.targets.json",
    "1/repository/"
    "23170400c30b4bbcd375c88ae22104241e377006e9c40c64ed49aef9ad2bdfa49ba2832ccb9c3776aaee336195de73cda28b5ba65fb468f7a5e60b870cbe26e9.snapshot.json",
    "2/repository/"
    "15c2c14fb300cecb52c9ef9a88545759028ec5d7e0f028269ba828c2199e3f0e56f963bdcfd0897c51ebb95ee2452666ec7f65bae688b48db1b8aa8de944e432.snapshot.json",
    "2/repository/"
    "bdcbdfe0a1ecaaf9c0c5dc9728bc2eebb1c931b17e57676bd251f8b05640826dcf923ed854c235247329e7068c0d01ad6920b4454a976feb0c9f29b64e338ee4.targets.json",
    "3/repository/"
    "148c273a895a85127bb254edd19da2190176272446cd0f43220aba2b0f72fe954a2eab52c38daf67b1c3cbe877848d01266d8a1af3e858c8d004682a3393f3a7.snapshot.json",
    "3/repository/"
    "7c7a5e381e1e8c3f10bc4ab1c1d33f6460f741a5c0bbeb8be4f206de58e9ce67964bef7cef0738d22d5c55238d2062a2a9a72c99f6df0c57a2bece6435a3e461.targets.json",
    "4/repository/"
    "c86fd75fe946b88488ece0fa399857a75f3cc80bd85bc71f3fcc030ad6201c559370cbc67a8a547f1964355911fc0ef8000dd8e9f0ff84a3cc8e45cbd42ec7db.targets.json",
    "4/repository/"
    "dce60b87bbc2b98c1e4cc86cc5798d381561600934b0da7d044ed72511dafefc5e4e640a76e59ea96f6c9edf1a002974180e1562b0496127fcb44ca6b08c294c.snapshot.json",
    "5/repository/"
    "63c16cc2225e77b7c94ec3b143271e02d97a1bfba828e11820392b9108412ef22f09732694673331f386b6f8a281103e20d07c21db78f487e1b046d9968173c8.snapshot.json",
    "5/repository/"
    "8ec9b98766edfe6acc23bb700183532a990b966ceb7b62784f6c80d4b1bfe5661df3cc2765b57bd0e78eb4b5c2b136f5ab7a365665c6e918d4137b83cb7e2262.targets.json",
))


def go_module_fixture(relative):
    return relative in _GO_MODULE_FIXTURES or relative in _GO_TUF_FIXTURES


def inventory(raw, expected, commit, tree, *, stock_go=False):
    required=ROOTS|({"go","go-mod-cache"} if stock_go else set())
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
        names = GO_SAFE if stock_go and p.parts and p.parts[0] in {"go","go-mod-cache"} else SAFE
        fixture = stock_go and name.startswith("go-mod-cache/") and go_module_fixture(name[len("go-mod-cache/"):])
        core.require(p.as_posix() == name and len(p.parts) > 1 and len(name) <= 340
                     and p.parts[0] in required
                     and (fixture or all(names.fullmatch(x) and x.lower() != ".git"
                                         and x[0] != " " and x[-1] not in ". " and not DEVICE.fullmatch(x)
                                         for x in p.parts))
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
    core.require(roots == required and "source/CMakeLists.txt" in files and "source/desktop/Cargo.lock" in files,
                 "required build and dependency roots missing")
    return direct



def bind_source_tree(files, commit_raw, commit, tree, read_tree, read_leaf, *, project_from_git=None):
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
                reader = read_leaf(path) if project_from_git is None else project_from_git(path,ref)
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
def hold_projection(root, policy_files, expected, commit, tree, *, stock_go=False):
    """Physically hold all administered directories/images; refuse additions or substitutions."""
    raw = authority.plain_read(policy_files, "compiler-projection.json", CAP)
    direct = inventory(raw, expected, commit, tree,stock_go=stock_go)
    with ExitStack() as stack:
        observed = []
        source_leaf = {}
        approved_readers = {}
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
                approved_readers[directory+"/"+leaf] = reader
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
        yield approved_readers
        core.require(all(set(listing()) == set(expected) for listing,expected in observed),
                     "compiler projection listing changed")
