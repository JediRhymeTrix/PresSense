"""Non-retired private build inputs. No enrollment, signing, or qualification."""
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
import json
import os
import re
from pathlib import Path
import subprocess
import time

import check_commissioned_role_kit as kit
import package_reviewed_windows_pair as authority
import package_windows as core
import package_windows_first_enrollment as enclosure

SCHEMA = "presense-reviewed-product-native-build-v1"
PLAN = "approved-product-native-build.json"
PIN_ENV = "PRESSENSE_FROZEN_DESKTOP_NATIVE_PINS"



COMPANIONS = enclosure.TOOLS


def reviewed_companions(obj, role_pins):
    core.require(type(obj) is dict and set(obj) == set(COMPANIONS)
                 and all(kit.exact_hex(v,64) for v in obj.values())
                 and len(set(obj.values()) | set(role_pins)) == len(COMPANIONS) + len(role_pins),
                 "exact independent normal Check companions required without overlap")
    return obj


def hold_companions(stack, root, expected, *, require_acl=False):
    names, held = stack.enter_context(core.windows_stage(root,
        file_check=authority.admin_owned_handle if require_acl else None))
    core.require(sorted(names()) == sorted(COMPANIONS), "exact three Check images required")
    for name, want in expected.items():
        image = held(name)
        st = os.fstat(image.fileno())
        core.require(st.st_nlink == 1 and 0 < st.st_size <= core.MAX_ENTRY,
                     "normal Check companion outside held-image bounds")
        core.validate_pe(image)
        core.require(core.sample(image,st.st_size)[:2] == (st.st_size,want),
                     f"{name}: normal Check companion differs from reviewed scope")
    return names


def approved(raw, digest, now):
    core.require(0 < len(raw) <= 4096 and kit.exact_hex(digest, 64)
                 and core.digest(raw) == digest, "exact independent build plan required")
    p = json.loads(raw, object_pairs_hook=core.unique)
    core.require(type(p) is dict and set(p) == {
        "schema", "repository_id", "issued", "expires", "product_commit", "product_tree",
        "native_link_manifest_sha256", "normal_check_companions", "compiler_projection_sha256", "runner_sid",
    } and raw == authority.canonical(p) and p["schema"] == SCHEMA
        and type(p["repository_id"]) is int and p["repository_id"] == 1480203745
        and type(p["issued"]) is int and type(p["expires"]) is int
        and 0 < p["issued"] <= now < p["expires"] <= p["issued"] + 3600
        and kit.exact_hex(p["product_commit"], 40) and kit.exact_hex(p["product_tree"], 40)
        and kit.exact_hex(p["native_link_manifest_sha256"], 64)
        and kit.exact_hex(p["compiler_projection_sha256"], 64)
        and type(p["runner_sid"]) is str and re.fullmatch(r"S-1-5-21-(?:[1-9][0-9]{0,9}-){3}[1-9][0-9]{0,9}",p["runner_sid"]), "invalid reviewed build scope")
    reviewed_companions(p['normal_check_companions'], ())
    return p


def require_unmasked_index(raw):
    entries = raw.split(b"\0")
    core.require(len(entries) > 1 and entries[-1] == b""
                 and all(entry.startswith(b"H ") and len(entry) > 2 for entry in entries[:-1]),
                 "product index contains masked, unmerged, or nonmaterialized source")


def verify_checkout(git, repo, commit, tree):
    def read(*args):
        clean = {k: v for k,v in os.environ.items() if not k.upper().startswith("GIT_")}
        clean.update(GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1", GIT_OPTIONAL_LOCKS="0",
                     GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)
        out = subprocess.run([str(git), "-C", str(repo), *args], env=clean, check=True,
                             capture_output=True, timeout=30)
        return out.stdout
    core.require(Path(os.fsdecode(read("rev-parse", "--show-toplevel").rstrip(b"\r\n"))).resolve() == repo
                 and read("rev-parse", "HEAD", "HEAD^{tree}").splitlines()
                     == [commit.encode(), tree.encode()]
                 and not read("-c", "core.fsmonitor=false", "status", "--porcelain=v1",
                              "--untracked-files=all", "--ignore-submodules=none"),
                 "actual clean product checkout differs from reviewed commit/tree")
    require_unmasked_index(read("-c", "core.fsmonitor=false", "ls-files", "-v", "-z"))
    contents = read("show", "HEAD:CMakeLists.txt")
    core.require(contents == (repo / "CMakeLists.txt").read_bytes().replace(b"\r\n", b"\n")
                 and b"PRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST" in contents,
                 "exact product does not carry strict CMake pin support")


@dataclass(frozen=True)
class Inputs:
    cmake_flags: tuple
    pin_value: str
    companions: tuple = ()

    def cargo_environment(self, environment):
        core.require(not any(k.upper() in {PIN_ENV, *dict(self.companions)} for k in environment),
                     "caller supplied a separate Rust native pin set")
        return {**environment, PIN_ENV: self.pin_value, **dict(self.companions)}


@contextmanager
def verified_compiler_inputs(git, checkout, held_kit, companions, policy, independent_sha256, *, verified_projection=None):
    """Enter immediately before the actual native and Rust build; do not persist claimed inputs."""
    import ctypes as c

    core.require(os.name == "nt" and c.WinDLL("shell32", use_last_error=True).IsUserAnAdmin() == 0,
                 "requires a standard-user Windows build")
    core.require(all(p.is_absolute() and p.resolve(strict=True) == p
                     for p in (checkout, held_kit, companions, policy))
                 and policy.name == PLAN
                 and not any(a == b or a in b.parents or b in a.parents
                             for a,b in ((checkout,held_kit), (checkout,policy.parent),
                                         (held_kit,policy.parent), (companions,checkout), (companions,held_kit), (companions,policy.parent))),
                 "exact separate checkout, kit, and policy locations required")
    core.require(not any(k.upper() == PIN_ENV for k in os.environ),
                 "preexisting Rust native pin set")
    initial_wall, initial_clock = time.time_ns(), time.monotonic_ns()
    with ExitStack() as stack:
        _, open_policy = stack.enter_context(core.windows_stage(policy.parent))
        plan_file = open_policy(PLAN)
        st = os.fstat(plan_file.fileno())
        core.require(st.st_nlink == 1 and 0 < st.st_size <= 4096, "invalid held plan")
        authority.admin_owned_plan(plan_file)
        raw = plan_file.read(4097)
        p = approved(raw, independent_sha256, initial_wall // 10**9)
        commit, tree, digest = p["product_commit"], p["product_tree"], p["native_link_manifest_sha256"]
        if verified_projection is None:
            verify_checkout(git, checkout, commit, tree)
        else:
            core.require(verified_projection == p, 'different plan during projection acquisition')
        names, held = stack.enter_context(core.windows_stage(held_kit))
        expected_names = sorted((kit.LEAF, *kit.ROLES.values()))
        core.require(sorted(names()) == expected_names, "held role set incomplete or overlapping")
        manifest = held(kit.LEAF)
        manifest_raw = manifest.read(4097)
        expected = kit.reviewed(manifest_raw, digest, commit, tree)
        for role, name in kit.ROLES.items():
            pe = held(name)
            size = os.fstat(pe.fileno()).st_size
            core.require(0 < size <= core.MAX_ENTRY, "image outside managed PE bounds")
            core.validate_pe(pe)
            measured, pin, _ = core.sample(pe, size)
            core.require((measured, pin) == (size, expected[role]), f"{role}: held image pin mismatch")
        check = reviewed_companions(p['normal_check_companions'], tuple(expected.values()))
        names_check = hold_companions(stack, companions, check)
        lease_wall, lease_clock = time.time_ns(), time.monotonic_ns()
        authority.require_window(initial_wall, initial_clock, initial_wall, initial_clock,
                                 p["expires"], lease_wall, lease_clock)
        yield Inputs(("-DPRESSENSE_BUILD_MANAGED_LAUNCHER=ON",
                      "-DPRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST=ON",
                      "-DPRESSENSE_NATIVE_PIN_MANIFEST=" + (held_kit / kit.LEAF).as_posix(),
                      "-DPRESSENSE_NATIVE_PIN_MANIFEST_SHA256=" + digest,
                      "-DPRESSENSE_NATIVE_PIN_SOURCE_COMMIT=" + commit,
                      "-DPRESSENSE_NATIVE_PIN_SOURCE_TREE=" + tree),
                     ":".join(expected[role] for role in kit.ROLES),
                     tuple((f"PRESSENSE_UPDATE_{role.upper()}_SHA256", check[name])
                            for name,role in COMPANIONS.items()))
        if verified_projection is None:
            verify_checkout(git, checkout, commit, tree)
        else:
            core.require(verified_projection == p, 'different plan during projection acquisition')
        plan_file.seek(0)
        manifest.seek(0)
        authority.admin_owned_plan(plan_file)
        core.require(plan_file.read(4097) == raw and manifest.read(4097) == manifest_raw
                     and sorted(names()) == expected_names and sorted(names_check()) == sorted(COMPANIONS),
                     "held build authority changed")
        authority.require_window(initial_wall, initial_clock, lease_wall, lease_clock, p["expires"],
                                 time.time_ns(), time.monotonic_ns())



def current_runner_sid():
    import ctypes as c
    from ctypes import wintypes as w
    kernel,adv = (c.WinDLL(n,use_last_error=True) for n in ("kernel32","advapi32"))
    kernel.GetCurrentProcess.restype=w.HANDLE
    kernel.CloseHandle.argtypes=[w.HANDLE]
    kernel.LocalFree.argtypes=[w.HLOCAL]
    adv.OpenProcessToken.argtypes=[w.HANDLE,w.DWORD,c.POINTER(w.HANDLE)]
    adv.GetTokenInformation.argtypes=[w.HANDLE,c.c_int,w.LPVOID,w.DWORD,c.POINTER(w.DWORD)]
    adv.ConvertSidToStringSidW.argtypes=[w.LPVOID,c.POINTER(w.LPWSTR)]
    token = w.HANDLE()
    core.require(adv.OpenProcessToken(kernel.GetCurrentProcess(),8,c.byref(token)), "cannot read runner token")
    try:
        size = w.DWORD()
        adv.GetTokenInformation(token,1,None,0,c.byref(size))
        core.require(1 <= size.value <= 4096, "invalid runner token user evidence")
        block = c.create_string_buffer(size.value)
        core.require(adv.GetTokenInformation(token,1,block,size,c.byref(size)), "runner token user unavailable")
        result = w.LPWSTR()
        sid = c.cast(block,c.POINTER(w.LPVOID)).contents
        core.require(adv.ConvertSidToStringSidW(sid,c.byref(result)), "cannot identify runner SID")
        try:
            return result.value
        finally:
            kernel.LocalFree(c.cast(result,w.HLOCAL))
    finally:
        kernel.CloseHandle(token)

@contextmanager
def compile_reviewed_product(*, projection, held_kit, companions, policy, independent_sha256, build_root, approved_source):
    """Build scratch only, with every supplied compiler input coming from the held projection."""
    import ctypes as c
    from held_product_projection import hold_projection

    core.require(os.name == "nt" and c.WinDLL("shell32",use_last_error=True).IsUserAnAdmin() == 0,
                 "requires a standard-user Windows build")
    roots = (projection,held_kit,companions,policy.parent,build_root)
    core.require(policy.name == PLAN and all(p.is_absolute() and p.resolve(strict=True) == p
                 and p.is_dir() for p in roots)
                 and all(a != b and a not in b.parents and b not in a.parents
                         for i,a in enumerate(roots) for b in roots[i+1:])
                 and not any(build_root.iterdir()), "compiler custody and output must be fresh disjoint roots")
    start_wall, start_mono = time.time_ns(), time.monotonic_ns()
    with core.windows_stage(policy.parent,directory_check=authority.admin_owned_handle) as (_,policy_files):
        proof = policy_files(PLAN)
        authority.admin_owned_plan(proof)
        p = approved(proof.read(4097), independent_sha256, int(time.time()))
        core.require(p["product_commit"]==approved_source, "approved original job and compiler source differ")
        core.require(current_runner_sid() == p["runner_sid"], "not the original protected build runner identity")
        with hold_projection(projection,policy_files,p["compiler_projection_sha256"],
                             p["product_commit"],p["product_tree"]):
            with verified_compiler_inputs(None,projection/"source",held_kit,companions,policy,
                                         independent_sha256, verified_projection=p) as inputs:
                with core.windows_stage(build_root,directory_check=lambda h:
                        authority.admin_owned_handle(h,p["runner_sid"])):
                    locations = _compile_held(projection,build_root,inputs)
                    with hold_compiled_outputs(locations) as handoff:
                        wall,clock = time.time_ns(), time.monotonic_ns()
                        authority.require_window(start_wall,start_mono,start_wall,start_mono,
                                                 p["expires"],wall,clock)
                        proof.seek(0)
                        authority.admin_owned_plan(proof)
                        core.require(approved(proof.read(4097),independent_sha256,wall//10**9)==p,
                                     "original compiler approval changed before handoff")
                        yield handoff


def reviewed_msvc_environment(projection):
    """Use the identical held toolchain layout in CMake and the independent Cargo process."""
    vc, sdk = projection / "vc", projection / "sdk"
    toolchain = vc / "pressense-x64-toolchain.cmake"
    tracked = projection / "source/tools/managed-update/pressense-x64-toolchain.cmake"
    tools = (vc / "bin/cl.exe", vc / "bin/link.exe", vc / "bin/lib.exe",
             sdk / "bin/rc.exe", sdk / "bin/mt.exe")
    includes = (vc / "include", *(sdk / "include" / part
                                 for part in ("ucrt", "shared", "um", "winrt", "cppwinrt")))
    libraries = (vc / "lib/x64", sdk / "lib/ucrt/x64", sdk / "lib/um/x64")
    core.require(all(p.is_file() for p in (*tools, toolchain, tracked))
                 and all(p.is_dir() for p in (*includes, *libraries)),
                 "reviewed x64 compiler, SDK, or canonical toolchain leaf missing")
    with toolchain.open("rb") as selected, tracked.open("rb") as canonical:
        expected = canonical.read(8193)
        core.require(0 < len(expected) <= 8192 and selected.read(8193) == expected,
                     "reviewed projection toolchain differs from the protected Git source")
    return {"INCLUDE": ";".join(map(str, includes)), "LIB": ";".join(map(str, libraries)),
            "LIBPATH": "", "CL": "", "_CL_": "", "LINK": "", "_LINK_": ""}


def _compile_held(projection, build_root, inputs, *, remaining=None):
    checkout = projection / "source"
    core.require(b"PRESSENSE_REQUIRE_NATIVE_PIN_MANIFEST" in (checkout/"CMakeLists.txt").read_bytes(),
                 "held full source does not require the selected exact compiler pins")
    native = build_root / "native"
    desktop = build_root / "desktop"
    cmake = projection / "cmake/bin/cmake.exe"
    cargo = projection / "rust/bin/cargo.exe"
    rustc = projection / "rust/bin/rustc.exe"
    ninja = projection / "ninja/ninja.exe"
    toolchain = projection / "vc/pressense-x64-toolchain.cmake"
    core.require(all(p.is_file() for p in (cmake,cargo,rustc,ninja,toolchain)),
                 "reviewed exact compiler entry points absent")
    import hashlib
    python = projection / "python/python.exe"
    core.require(python.is_file(), "reviewed Python entry point absent")
    system_root = Path(os.environ["SystemRoot"])
    cargo_home = build_root / "cargo-home"
    msvc = reviewed_msvc_environment(projection)
    cargo_home.mkdir()
    env = {**msvc, "SystemRoot":str(system_root), "WINDIR":str(system_root),
           "PATH":os.pathsep.join(map(str,(projection/"rust/bin",projection/"vc/bin",
                                        projection/"sdk/bin",system_root/"System32",system_root))),
           "CARGO_HOME":str(cargo_home),"CARGO_NET_OFFLINE":"true",
           "RUSTC":str(rustc),"CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER":str(projection/"vc/bin/link.exe"),
           "TEMP":str(build_root),"TMP":str(build_root),"USERPROFILE":str(build_root),
           "PRESSENSE_REVIEWED_TOOLCHAIN_ROOT":str(projection)}
    def run(tool,*args,**options):
        budget=1200 if remaining is None else min(1200,remaining())
        core.require(budget>0,"stock compiler original expired before effect")
        return subprocess.run([str(tool),*map(str,args)],check=True,timeout=budget,
                             cwd=checkout,**options)
    run(cmake,"-S",checkout,"-B",native,"-G","Ninja","-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_MAKE_PROGRAM="+ninja.as_posix(),"-DCMAKE_TOOLCHAIN_FILE="+toolchain.as_posix(),
        "-DBUILD_TESTING=OFF","-DPRESSENSE_CAMERA_DEPS="+(projection/"sdk/camera").as_posix(),
        *inputs.cmake_flags,env=env)
    run(cmake,"--build",native,"--parallel","--target","pressense-launcher","pressense",env=env)
    def hash_file(path):
        with path.open("rb") as f:
            return hashlib.file_digest(f,"sha256").hexdigest()
    helper = hash_file(native/"pressense.exe")
    core.require(hash_file(native/"pressense-launcher.exe") != helper, "launcher and helper must be distinct")
    checker = checkout/".github/scripts/check_managed_cargo_features.py"
    features = run(python,"-B",checker,"--profile",env=env,capture_output=True,text=True).stdout.strip()
    env.update(PRESSENSE_HELPER_SHA256=helper,
               PRESSENSE_BUILD_ID=inputs.cmake_flags[-2].split("=",1)[1])
    with (build_root/"desktop-build.jsonl").open("xb") as report:
        run(cargo,"build","--manifest-path",checkout/"desktop/Cargo.toml","--locked","--offline",
            "--config",'source.crates-io.replace-with="reviewed-vendor"',
            "--config","source.reviewed-vendor.directory="+json.dumps((projection/"cargo-cache").as_posix()),
            "--release","--bins","--target","x86_64-pc-windows-msvc","--features",features,
            "--target-dir",desktop,"--message-format=json-render-diagnostics",
            stdout=report,env=inputs.cargo_environment(env))
    run(python,"-B",checker,build_root/"desktop-build.jsonl",checkout/"desktop/Cargo.toml",
        desktop/"x86_64-pc-windows-msvc/release",env=env)



    return {name: native/name for name in ("pressense.exe","pressense-launcher.exe")} | {
        name: desktop/"x86_64-pc-windows-msvc/release"/name
        for name in ("pressense-desktop.exe","pressensectl.exe")}


@contextmanager
def hold_compiled_outputs(locations):
    # Live handle handoff only. No publisher receipt, role authorization, or attestation.
    with ExitStack() as stack:
        result = {}
        pins = set()
        for name,path in locations.items():
            _,held = stack.enter_context(core.windows_stage(path.parent))
            pe = held(name)
            st = os.fstat(pe.fileno())
            core.require(st.st_nlink == 1 and 0 < st.st_size <= core.MAX_ENTRY,
                         "compiled output is not a distinct regular bounded image")
            core.validate_pe(pe)
            length,pin,_ = core.sample(pe,st.st_size)
            core.require(length == st.st_size and pin not in pins, "compiled output identity overlaps")
            pins.add(pin)
            pe.seek(0)
            result[name] = (pe,length,pin)
        yield result
