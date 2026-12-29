
"""Populate only independently pinned public Go build inputs in a fresh data job.

The host must expressly authorize the fixed public Go HTTPS acquisition callback.
No ambient downloader, redirect policy, registry credential or product PEs live
here, and the resulting files cannot authorize a protected Role4 build.
"""
import base64
from dataclasses import dataclass
import hashlib
import re
from zipfile import ZipFile

import build_detached_stock_role4 as linker
import package_windows as core
from hosted_owner_original import pin, require
from stock_role4_host_material import _copy_bytes, _copy_checked, _plain_zip, _rows

GO_HOST="proxy.golang.org"
GO_DISTRIBUTION_PATH="/golang.org/toolchain/@v/v0.0.1-go1.27.3.windows-amd64.zip"
GO_DISTRIBUTION_PREFIX="golang.org/toolchain@v0.0.1-go1.27.3.windows-amd64/"
GO_VERSION="go1.27.3 windows/amd64"
GO_DISTRIBUTION_SIZE=76_890_515
GO_DISTRIBUTION_SHA256="ed8a27b55d5b20235641122b320ded78ea8e9c815eb82b880ca41a67e83e3805"
MARKER_SUFFIX=".ziphash"

def _escape(value,*,path=False):
    syntax=r"[A-Za-z0-9_.+-]+(?:/[A-Za-z0-9_.+-]+)*" if path else r"v[A-Za-z0-9_.+-]+"
    require(type(value) is str and re.fullmatch(syntax,value) and
            all(x not in (".","..") for x in value.split("/")), "invalid raw Go module path or version")
    return re.sub(r"[A-Z]",lambda m:"!"+m[0].lower(),value)

def _locked_hash(marker):
    require(type(marker) is str and re.fullmatch(r"h1:[A-Za-z0-9+/]{43}=",marker)
            and len(base64.b64decode(marker[3:],validate=True))==32,"noncanonical exact Go sum")
    return marker

@dataclass(frozen=True)
class PublicModule:
    path: str
    version: str
    cache_base: str
    exploded: str
    mod_sum: str|None
    zip_sum: str|None

def _locks(raw):
    require(type(raw) is bytes and 0<len(raw)<1024*1024 and raw.endswith(b"\n"),"wrong exact C go.sum")
    table={}
    for line in raw.decode("ascii").splitlines():
        fields=line.split(" ")
        require(len(fields)==3 and " ".join(fields)==line,"noncanonical locked Go dependency row")
        module,version,marker=fields
        only_mod=version.endswith("/go.mod")
        if only_mod:
            version=version[:-len("/go.mod")]
        epath,ever=_escape(module,path=True),_escape(version)
        entry=table.setdefault((module,version),[epath,ever,None,None])
        index=2 if only_mod else 3
        require(entry[index] is None,"duplicate Go lock row for this module and version")
        entry[index]=_locked_hash(marker)
    require(table and len(table)<=1000,"unexpected Go lock extent")
    out={}
    for (m,v),(em,ev,mod,full) in sorted(table.items()):
        key="cache/download/"+em+"/@v/"+ev
        require(key not in out,"escaped Go cache collision")
        out[key]=PublicModule(m,v,key,em+"@"+ev,mod,full)
    return out

def _h1(rows):
    summary=hashlib.sha256()
    for name,digest in sorted(rows,key=lambda row: row[0].encode("utf-8")):
        require("\n" not in name and pin(digest,64),"invalid Go content checksum record")
        summary.update(digest.encode("ascii")+b"  "+name.encode("utf-8")+b"\n")
    return "h1:"+base64.b64encode(summary.digest()).decode("ascii")

def _public_plan(raw_sum, expected):
    locks=_locks(raw_sum)
    source={}
    projected={}
    expanded={module.exploded:module for module in locks.values() if module.zip_sum}
    for name,row in expected.items():
        if name.startswith("cache/download/"):
            base,extension=name.rsplit(".",1)
            require(base in locks and extension in {"mod","zip","ziphash","info"},
                    "approved projection contains unlocked Go cache members")
            mod=locks[base]
            if extension in {"zip","ziphash","info"}:
                require(mod.zip_sum is not None,"unexpected sidecar for an unlocked module ZIP")
            source.setdefault(base,{})[extension]=row
        else:
            at=name.find("@")
            slash=name.find("/",at)
            require(at>0 and slash>at and name[:slash] in expanded,
                    "approved projection retains an unlocked expanded Go module")
            module=expanded[name[:slash]]
            projected.setdefault(module.cache_base,{})[name[slash+1:]]=row
    for base,mode in locks.items():
        members=source.get(base,{})
        require((not mode.mod_sum or "mod" in members) and
                (not mode.zip_sum or {"zip","ziphash"}<=set(members) and bool(projected.get(base))),
                "approved projection omits locked Go module bytes")
    return locks,source,projected

def _borrowed_download(open_approved_public,*,origin,size,digest,destination,current):
    require(origin.startswith("/") and not origin.startswith("//") and
            not any(c in origin for c in ("?", "#", "\\", "\r", "\n")),
            "invalid fixed public Go download path")
    require(current() is True,"public dependency original expired before download")
    with open_approved_public(GO_HOST,origin) as reader:
        _copy_checked(reader,size,digest,destination,current=current)
    require(current() is True,"public dependency original expired during download")

def _verify_and_expand(module, archive, projected, root, *, current):
    prefix=module.path+"@"+module.version+"/"
    verified=[]
    with ZipFile(archive) as z:
        raw=_plain_zip(z,prefix=prefix)
        require(set(raw)==set(projected),"public Go module archive differs from its approved projection")
        for name,(size,digest) in sorted(projected.items()):
            row=raw[name]
            require(row.file_size==size,"public Go module member extent differs")
            path=module.exploded+"/"+name
            with z.open(row) as payload:
                _copy_checked(payload,size,digest,root.joinpath(*linker._leaf(path,modules=True).parts),current=current)
            verified.append((row.filename,digest))
        # Go HashZip includes existing named directory entries as empty inputs.
        blank=hashlib.sha256(b"").hexdigest()
        verified.extend((entry.filename,blank) for entry in z.infolist() if entry.is_dir())
    require(_h1(verified)==module.zip_sum,"raw Go ZIP contents do not match the exact C go.sum")

def populate_public_role4_go_inputs(*,review,read_raw,go_inventory,module_inventory,output,
                                     open_approved_public,current):
    """Fetch only precisely pinned public bytes through an explicit approved HTTPS scope.

    Produces a fresh role4-inputs directory for the data-only input assembler.
    Inputs are owner-reviewed public projections from a distinct original.
    The separate hosted driver owns source/cutoff checks, protected ACL sealing,
    the platform's egress decision and independently reviewed artifact upload.
    """
    require(callable(open_approved_public) and callable(current) and current() is True and
            output.is_absolute() and output.parent.resolve(strict=True)==output.parent
            and output.name=="role4-inputs" and not output.exists(),"live original or approved public Go acquisition absent")
    require(review.go_version==GO_VERSION and review.go_toolchain_archive_sha256==GO_DISTRIBUTION_SHA256,
            "approved public Go toolchain exact platform or immutable archive differs")
    go_raw=read_raw("tools/update-verifier/go.mod",1024*1024)
    sum_raw=read_raw("tools/update-verifier/go.sum",1024*1024)
    require(core.digest(go_raw)==review.go_mod_sha256 and core.digest(sum_raw)==review.go_sum_sha256
            and review.verifier_source==review.source,"raw same-run C Go locks do not match detached review")
    go=_rows(go_inventory,review.go_toolchain_projection_sha256,"go")
    modules=_rows(module_inventory,review.dependencies_sha256,"modules")
    locks,source,projected=_public_plan(sum_raw,modules)
    require("bin/go.exe" in go and go["bin/go.exe"][1]==review.go_exe_sha256,
            "independent public Go executable is not in approved inventory")
    output.mkdir()
    approved,cache=output/"approval",output/"modules"
    archive=approved/"go-toolchain.zip"
    _borrowed_download(open_approved_public,origin=GO_DISTRIBUTION_PATH,size=GO_DISTRIBUTION_SIZE,
                       digest=GO_DISTRIBUTION_SHA256,destination=archive,current=current)
    with ZipFile(archive) as public_go:
        members=_plain_zip(public_go,prefix=GO_DISTRIBUTION_PREFIX)
        require(set(members)==set(go) and all(members[n].file_size==row[0] for n,row in go.items()),
                "approved official Go distribution membership differs")
    completed=set()
    for base,members in sorted(source.items()):
        entry=locks[base]
        for extension,(size,digest) in sorted(members.items()):
            leaf=base+"."+extension
            path=cache.joinpath(*linker._leaf(leaf,modules=True).parts)
            if extension=="ziphash":
                marker=entry.zip_sum.encode("ascii")
                require(current() is True and [len(marker),core.digest(marker)]==[size,digest],
                        "approved cache checksum marker differs from exact C lock")
                _copy_bytes(marker,path)
            else:
                _borrowed_download(open_approved_public,origin="/"+base.removeprefix("cache/download/")+"."+extension,
                                   size=size,digest=digest,destination=path,current=current)
            if extension=="mod" and entry.mod_sum is not None:
                require(_h1((("go.mod",digest),))==entry.mod_sum,"actual Go.mod bytes do not match exact C go.sum")
            if extension=="zip":
                _verify_and_expand(entry,path,projected[base],cache,current=current)
                completed.update(entry.exploded+"/"+x for x in projected[base])
            completed.add(leaf)
    require(set(modules)==completed and current() is True,"incomplete exact reviewed module population")
    _copy_bytes(go_inventory,approved/"toolchain-inventory.json")
    _copy_bytes(module_inventory,approved/"modules-inventory.json")
    require(current() is True,"public data preparation expired at handoff")
    return output


# Names only, not policy or bytes. The detached original still pins the
# entire canonical projection, including exact official bytes of these four.
PUBLIC_INFO_KEYS=frozenset({
    ("github.com/go-viper/mapstructure/v2","v2.5.0"),
    ("github.com/golang-jwt/jwt/v5","v5.3.1"),
    ("github.com/google/uuid","v1.6.0"),
    ("gopkg.in/yaml.v3","v3.0.1"),
})
TOTAL_MEASUREMENT_BYTES=2*1024**3

def _canonical_inventory(kind, rows):
    from hosted_owner_original import canonical
    return canonical(dict(schema="presense-role4-go-inputs-v1",kind=kind,files=rows))

def _read_measure(reader, limit, current, output=None):
    sha=hashlib.sha256()
    size=0
    while chunk:=reader.read(min(1024*1024,limit-size+1)):
        size+=len(chunk)
        require(size<=limit and current() is True,"public dependency measurement exceeded bounds")
        sha.update(chunk)
        if output is not None:
            output.write(chunk)
    require(current() is True,"public original elapsed during measurement")
    return [size,sha.hexdigest()]

def _measure_save(reader,destination,limit,current):
    destination.parent.mkdir(parents=True,exist_ok=True)
    with destination.open("xb") as file:
        return _read_measure(reader,limit,current,file)

def _measure_projected_zip(archive,module,root,*,current,charge):
    prefix=module.path+"@"+module.version+"/"
    verified=[]
    measured={}
    with ZipFile(archive) as z:
        listed=_plain_zip(z,prefix=prefix)
        for name,row in sorted(listed.items()):
            charge(row.file_size)
            leaf=module.exploded+"/"+name
            path=root.joinpath(*linker._leaf(leaf,modules=True).parts)
            with z.open(row) as payload:
                facts=_measure_save(payload,path,row.file_size,current)
            require(facts[0]==row.file_size,"official public ZIP member was truncated")
            measured[leaf]=facts
            verified.append((row.filename,facts[1]))
        blank=hashlib.sha256(b"").hexdigest()
        verified.extend((entry.filename,blank) for entry in z.infolist() if entry.is_dir())
    require(_h1(verified)==module.zip_sum,"official module ZIP does not agree with exact C go.sum")
    return measured

def measure_public_role4_go_inputs(*,review,read_raw,output,open_approved_public,current,
                                  info_keys=PUBLIC_INFO_KEYS):
    """Reconstruct the independently approved inventories without transferring their raw bytes.

    Only normal public Go distribution/dependency acquisition is requested
    through the explicitly admitted callback. Nothing here executes Go,
    publishes assets or grants a protected build. Partial data remain private
    on failure, and no approval inventories are emitted until BOTH exact
    independently approved final projection hashes match.
    """
    require(callable(open_approved_public) and callable(current) and current() is True and
            output.is_absolute() and output.parent.resolve(strict=True)==output.parent
            and output.name=="role4-inputs" and not output.exists(),
            "approved data-only original, public acquisition or fresh staging absent")
    require(review.go_version==GO_VERSION and review.go_toolchain_archive_sha256==GO_DISTRIBUTION_SHA256
            and pin(review.go_toolchain_projection_sha256,64) and pin(review.dependencies_sha256,64),
            "exact independently approved official Go projection absent")
    require(type(info_keys) is frozenset and info_keys==PUBLIC_INFO_KEYS,
            "unexpected independently reviewed module metadata profile")
    mod=read_raw("tools/update-verifier/go.mod",1024*1024)
    sums=read_raw("tools/update-verifier/go.sum",1024*1024)
    require(core.digest(mod)==review.go_mod_sha256 and core.digest(sums)==review.go_sum_sha256
            and review.verifier_source==review.source,"exact final C raw Go module locks differ")
    locks=_locks(sums)
    require(info_keys<={(m.path,m.version) for m in locks.values() if m.zip_sum},
            "public metadata profile is outside exact C go.sum")
    output.mkdir()
    approval,module_cache=output/"approval",output/"modules"
    go_zip=approval/"go-toolchain.zip"
    _borrowed_download(open_approved_public,origin=GO_DISTRIBUTION_PATH,size=GO_DISTRIBUTION_SIZE,
                       digest=GO_DISTRIBUTION_SHA256,destination=go_zip,current=current)
    go={}
    total=GO_DISTRIBUTION_SIZE
    def charge(size):
        nonlocal total
        total+=size
        require(0<=total<=TOTAL_MEASUREMENT_BYTES,"public dependency projection exceeds original total budget")
    with ZipFile(go_zip) as z:
        for name,row in sorted(_plain_zip(z,prefix=GO_DISTRIBUTION_PREFIX).items()):
            charge(row.file_size)
            with z.open(row) as payload:
                facts=_read_measure(payload,row.file_size,current)
            require(facts[0]==row.file_size,"public Go archive member extent differs")
            go[name]=facts
    go_manifest=_canonical_inventory("go",go)
    _rows(go_manifest,review.go_toolchain_projection_sha256,"go")
    require("bin/go.exe" in go and go["bin/go.exe"][1]==review.go_exe_sha256,
            "actual public Go compiler differs from independent review")
    modules={}
    for base,module in sorted(locks.items()):
        extensions=[]
        if module.mod_sum:
            extensions.append(("mod",2*1024**2))
        if module.zip_sum:
            extensions.append(("zip",512*1024**2))
        if (module.path,module.version) in info_keys:
            extensions.append(("info",2*1024**2))
        for ext,limit in extensions:
            leaf=base+"."+ext
            expected_path="/"+leaf.removeprefix("cache/download/")
            require(current() is True,"public original elapsed before material acquisition")
            dest=module_cache.joinpath(*linker._leaf(leaf,modules=True).parts)
            with open_approved_public(GO_HOST,expected_path) as reader:
                facts=_measure_save(reader,dest,limit,current)
            charge(facts[0])
            require(facts[0]>0,"missing official public module input")
            modules[leaf]=facts
            if ext=="mod":
                require(_h1((("go.mod",facts[1]),))==module.mod_sum,
                        "official Go module metadata differs from secure C lock")
            elif ext=="zip":
                tree=_measure_projected_zip(archive=dest,module=module,root=module_cache,current=current,charge=charge)
                require(not tree.keys()&modules.keys(),"expanded Go source overlaps measured cache")
                modules.update(tree)
                marker=module.zip_sum.encode("ascii")
                marker_name=base+".ziphash"
                _copy_bytes(marker,module_cache.joinpath(*linker._leaf(marker_name,modules=True).parts))
                modules[marker_name]=[len(marker),core.digest(marker)]
            else:
                import json
                value=json.loads(dest.read_bytes())
                require(type(value) is dict and value.get("Version")==module.version,
                        "official public .info does not name exact reviewed module version")
    module_manifest=_canonical_inventory("modules",modules)
    _rows(module_manifest,review.dependencies_sha256,"modules")
    _public_plan(sums,modules)
    require(current() is True,"independent original elapsed before approved data handoff")
    _copy_bytes(go_manifest,approval/"toolchain-inventory.json")
    _copy_bytes(module_manifest,approval/"modules-inventory.json")
    require(current() is True,"independent original elapsed at approved data handoff")
    return output
