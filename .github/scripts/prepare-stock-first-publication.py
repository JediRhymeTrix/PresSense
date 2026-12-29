"""Check three held stock SLSA subjects before present-on-first-publication."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from contextlib import ExitStack

ROOT=Path(__file__).resolve().parents[2]
sys.path.insert(0,str(ROOT/"tools/update-verifier"))
from alpha_solo_commission import OWNER_ID
from initial_alpha_commission_subject import canonical, hex_id, integer, require, unique
from initial_alpha_linux_seals import freeze, immutable_readonly
from produce_initial_stock_release_seed import held_leaf, read_leaf
from stock_first_immutable_readback import BUNDLE_FIELDS

STAGE_SCRIPT=Path(__file__).with_name("stage-protected-stock-first.py")
PUBLISH_SCRIPT=Path(__file__).with_name("publish-stock-first.sh")
HANDOFF="STOCK_FIRST_SEALED_PUBLICATION_FD"
REPOSITORY="JediRhymeTrix/PresSense"
STOCK_TAG="v0.1.999-alpha.1"
PORTABLES=("windows-x64.zip","macos-arm64.tar.gz","linux-x64.tar.gz")


def copy_verified_leaf(root,name,source,pin=None):
    source.seek(0)
    with (root/name).open("xb") as target:
        shutil.copyfileobj(source,target)
    if pin is not None:
        with (root/name).open("rb") as check:
            require(hashlib.file_digest(check,"sha256").hexdigest()==pin)


def stage_exact_indexed_payload(root, output, tag, source, index, place_once, names, opened, pins):
    with tempfile.TemporaryDirectory(prefix=".stock-publish-",dir=output.parent) as temp:
        pending=Path(temp)/"payload"
        pending.mkdir(mode=0o700)
        for n,f,pin in zip(names,opened,pins):
            copy_verified_leaf(pending,n,f,pin)
        with ExitStack() as portable_holds:
            for tail in PORTABLES:
                name=f"PresSense-{tag}-{tail}"
                copy_verified_leaf(pending,name,held_leaf(portable_holds,root,name,index.MAX))
            require((pending/"update-index.json").read_bytes()==index.build(pending,tag,source,managed=True))
            place_once(pending,output)


def prepare(root, output, protected_verifier, expected_verifier, env, *, publish=False):
    require(env.get("GITHUB_JOB")=="publish-stock-first" and env.get("GITHUB_ACTOR_ID")==str(OWNER_ID))
    spec=importlib.util.spec_from_file_location("original_stock_stage",STAGE_SCRIPT)
    mod=importlib.util.module_from_spec(spec)
    sys.modules[spec.name]=mod
    spec.loader.exec_module(mod)
    scope=mod.original_scope(env)
    require(mod.authorized(scope,env))
    require(scope.tag==env.get("RELEASE_TAG") and tuple(map(int,re.findall(r"[0-9]+",scope.tag)))<(0,2,0,18))
    core_stage=root/"stock-release"
    bundles=root/"stock-provenance"
    require(root.resolve(strict=True)==root and core_stage.resolve(strict=True)==core_stage
            and bundles.resolve(strict=True)==bundles and output.parent.resolve(strict=True)==output.parent
            and not output.exists() and hex_id(expected_verifier,64))
    with ExitStack() as stack:
        s=json.loads(read_leaf(stack,root,"stock-stage.json",4096),object_pairs_hook=unique)
        require(set(s)=={"commit","tag","managed","archive_sha256","archive_size","index_sha256"}
                and s["commit"]==scope.source_commit and s["tag"]==scope.tag
                and s["managed"]["input_manifest_sha256"]==scope.core_manifest)
        names=(f"PresSense-{scope.tag}-windows-x64-managed.zip","update-index.json",
               f"PresSense-{scope.tag}-windows-x64-first-enrollment.zip")
        pins=(s["managed"]["sha256"],s["index_sha256"],s["archive_sha256"])
        require(len(set(pins))==3 and all(hex_id(dig,64) for dig in pins)
                and s["managed"]["asset"]==names[0])
        opened=[held_leaf(stack,core_stage,n,256*1024*1024) for n in names]
        for f,pin in zip(opened,pins):
            require(hashlib.file_digest(f,"sha256").hexdigest()==pin)
        require(os.fstat(opened[0].fileno()).st_size==s["managed"]["size"]
                and os.fstat(opened[2].fileno()).st_size==s["archive_size"])
        values=[]
        for key,n,pin in zip(BUNDLE_FIELDS,names,pins):
            raw=read_leaf(stack,bundles,key+".sigstore.json",256*1024)
            values.append(dict(name=n,sha256=pin,bundle=json.loads(raw,object_pairs_hook=unique)))
        verifier=held_leaf(stack,protected_verifier.parent,protected_verifier.name,96*1024*1024)
        st=os.fstat(verifier.fileno())
        require(st.st_uid==0 and not st.st_mode&0o022 and st.st_mode&stat.S_IXUSR
                and hashlib.file_digest(verifier,"sha256").hexdigest()==expected_verifier)
        result=subprocess.run((f"/proc/{os.getpid()}/fd/{verifier.fileno()}","--stock-first-build-readback-v1"),
                              input=canonical(dict(tag=scope.tag,commit=scope.source_commit,
                                                   run=scope.workflow_run,subjects=values)),
                              capture_output=True,timeout=35,check=False,env={"PATH":"/usr/bin:/bin"})
        require(result.returncode==0 and result.stdout==b"stock-first-build-verified-v1\n" and not result.stderr)
        # A separate CI run's archives are not interchangeable even at the
        # same source; retain and recheck the exact approved indexed bytes.
        stage_exact_indexed_payload(core_stage,output,scope.tag,scope.source_commit,mod.index,
                                    mod.place_once,names,opened,pins)
        if publish:
            opened[1].seek(0)
            signed_index=opened[1].read(16385)
            require(0<len(signed_index)<=16384 and hashlib.sha256(signed_index).hexdigest()==pins[1])
            publish_checked(output,scope,env,names,pins,signed_index)



def _binding(env):
    source=env.get("GITHUB_SHA")
    run=env.get("GITHUB_RUN_ID","")
    require(env.get("GITHUB_REPOSITORY")==REPOSITORY and env.get("GITHUB_REPOSITORY_ID")=="1480203745"
            and env.get("GITHUB_WORKFLOW_REF")==f"{REPOSITORY}/.github/workflows/release.yml@refs/heads/main"
            and env.get("GITHUB_WORKFLOW_SHA")==source and hex_id(source,40)
            and env.get("GITHUB_JOB")=="publish-stock-first" and env.get("GITHUB_ACTOR_ID")==str(OWNER_ID)
            and env.get("GITHUB_REF")=="refs/heads/main" and env.get("GITHUB_REF_PROTECTED")=="true"
            and env.get("GITHUB_EVENT_NAME")=="workflow_dispatch" and env.get("GITHUB_RUN_ATTEMPT")=="1"
            and env.get("STOCK_FIRST_EXPLICIT_OPT_IN")=="true" and env.get("ORDINARY_PUBLISH")=="false"
            and env.get("RELEASE_TAG")==STOCK_TAG and re.fullmatch(r"[1-9][0-9]{0,15}",run))
    return {"repo_id":1480203745,"source":source,"tag":STOCK_TAG,"run":int(run)}


def _asset_names():
    prefix=f"PresSense-{STOCK_TAG}-"
    return {"BUILDINFO.txt","SHA256SUMS","update-index.json",
            *(prefix+tail for tail in (*PORTABLES,"windows-x64-managed.zip","windows-x64-first-enrollment.zip"))}


def _put_sealed(stack, stream, expected, size):
    require(integer(size,256*1024*1024) and hex_id(expected,64))
    writer=os.memfd_create("presense-stock-publication",os.MFD_CLOEXEC|os.MFD_ALLOW_SEALING)
    try:
        sha=hashlib.sha256()
        remaining=size
        while remaining:
            block=stream.read(min(remaining,1024*1024))
            require(bool(block))
            remaining-=len(block)
            sha.update(block)
            view=memoryview(block)
            while view:
                n=os.write(writer,view)
                require(n>0)
                view=view[n:]
        require(not stream.read(1) and sha.hexdigest()==expected)
        freeze(writer)
        fd=os.open(f"/proc/self/fd/{writer}",os.O_RDONLY|os.O_CLOEXEC)
        stack.callback(os.close,fd)
        require(immutable_readonly(fd) and os.fstat(fd).st_size==size)
        return fd
    finally:
        os.close(writer)


def _bytes_sealed(stack, raw):
    import io
    digest=hashlib.sha256(raw).hexdigest()
    return _put_sealed(stack,io.BytesIO(raw),digest,len(raw)),len(raw),digest


def _signed_row_pins(signed_index,names,pins):
    require(hashlib.sha256(signed_index).hexdigest()==pins[1])
    index=json.loads(signed_index,object_pairs_hook=unique)
    prefix=f"PresSense-{STOCK_TAG}-"
    expected={prefix+tail for tail in (*PORTABLES,"windows-x64-managed.zip")}
    rows=index.get("artifacts")
    require(type(rows) is list and len(rows)==len(expected))
    result={}
    for row in rows:
        name=row.get("asset")
        require(name in expected and name not in result and integer(row.get("size"),128*1024*1024)
                and hex_id(row.get("sha256"),64))
        result[name]=(row["size"],row["sha256"])
    require(set(result)==expected and result[names[0]][1]==pins[0])
    return result


def _build_info(b):
    source=b["source"]
    repo=f"https://github.com/{REPOSITORY}"
    return (f"PresSense {STOCK_TAG} (experimental prerelease)\n"
            f"Source commit: {source}\n"
            f"Source: {repo}/commit/{source}\n"
            f"Build and smoke tests: {repo}/actions/runs/{b['run']}\n"
            "Build attempt: 1\n"
            "Desktop targets: Windows x64, macOS arm64, Linux x64\n"
            "Firmware: not included in this stock FIRST prerelease\n"
            "Signing: ad hoc on macOS (no Developer ID or notarization), unsigned elsewhere\n"
            "Physical hardware validation: pending\n").encode("ascii")


def publish_checked(output,scope,env,names,pins,signed_index):
    binding=_binding(env)
    require(HANDOFF not in env and (scope.source_commit,scope.tag,scope.workflow_run)==
            (binding["source"],binding["tag"],binding["run"]))
    validated=_signed_row_pins(signed_index,names,pins)
    with ExitStack() as stack:
        rows={}
        for name in sorted((*validated,names[1],names[2])):
            stream=held_leaf(stack,output,name,256*1024*1024)
            observed=os.fstat(stream.fileno()).st_size
            size,sha=validated[name] if name in validated else (observed,pins[names.index(name)])
            require(observed==size)
            rows[name]=(_put_sealed(stack,stream,sha,size),size,sha)
        rows["BUILDINFO.txt"]=_bytes_sealed(stack,_build_info(binding))
        sums="".join(f"{rows[name][2]}  {name}\n" for name in sorted(rows)).encode("ascii")
        rows["SHA256SUMS"]=_bytes_sealed(stack,sums)
        require(set(rows)==_asset_names())
        raw=canonical(dict(schema="presense-stock-sealed-publication-v1",**binding,assets=rows))
        manifest,_,_=_bytes_sealed(stack,raw)
        subprocess.run(("bash",str(PUBLISH_SCRIPT),"--stock-first-reviewed"),cwd=ROOT,
                       pass_fds=(manifest,*(row[0] for row in rows.values())),
                       env=dict(env,**{HANDOFF:str(manifest)}),check=True)


def _read_handoff(env):
    bound=_binding(env)
    value=env.get(HANDOFF,"")
    require(re.fullmatch(r"[1-9][0-9]{0,8}",value))
    descriptor=int(value)
    require(immutable_readonly(descriptor))
    with os.fdopen(os.open(f"/proc/self/fd/{descriptor}",os.O_RDONLY|os.O_CLOEXEC),"rb") as fd:
        data=fd.read(8193)
    require(0<len(data)<=8192)
    raw=json.loads(data,object_pairs_hook=unique)
    require(raw==dict(schema="presense-stock-sealed-publication-v1",**bound,assets=raw.get("assets")))
    rows=raw["assets"]
    require(type(rows) is dict and set(rows)==_asset_names())
    handles={descriptor}
    for name,row in rows.items():
        require(type(row) is list and len(row)==3)
        fd,size,digest=row
        require(integer(fd,999999999) and fd not in handles and integer(size,256*1024*1024)
                and hex_id(digest,64) and immutable_readonly(fd) and os.fstat(fd).st_size==size)
        handles.add(fd)
    return bound, rows


def verify_exact_release(bound,rows,release_id,expected_phase,body):
    require(type(body) is dict and body.get("id")==release_id and body.get("tag_name")==bound["tag"]
            and body.get("prerelease") is True
            and (body.get("draft") is True if expected_phase=="draft"
                 else body.get("draft") is False and body.get("immutable") is True))
    assets=body.get("assets")
    require(type(assets) is list and len(assets)==len(rows))
    seen=set()
    for asset in assets:
        name=asset.get("name")
        require(name in rows and name not in seen and asset.get("state")=="uploaded"
                and asset.get("size")==rows[name][1] and asset.get("digest")=="sha256:"+rows[name][2])
        seen.add(name)
    require(seen==set(rows))


def _internal(argv,env):
    bound,rows=_read_handoff(env)
    if argv==["--stock-publish-roster"]:
        for name,(fd,size,digest) in sorted(rows.items()):
            print(f"{name}\t{fd}\t{size}\t{digest}")
    else:
        require(len(argv)==3 and argv[0]=="--stock-check-release"
                and re.fullmatch(r"[1-9][0-9]{0,18}",argv[1]) and argv[2] in {"draft","immutable"})
        raw=sys.stdin.buffer.read(512*1024+1)
        require(0<len(raw)<=512*1024)
        verify_exact_release(bound,rows,int(argv[1]),argv[2],json.loads(raw,object_pairs_hook=unique))

if __name__=="__main__":
    try:
        require(sys.platform=="linux")
        args=sys.argv[1:]
        if args and args[0] in {"--stock-publish-roster","--stock-check-release"}:
            _internal(args,os.environ)
        else:
            publish=args[:1]==["--publish-checked"]
            if publish:
                args=args[1:]
            require(len(args)==4)
            prepare(Path(args[0]),Path(args[1]),Path(args[2]),args[3],os.environ,publish=publish)
    except (AttributeError,KeyError,TypeError,ValueError,OSError,subprocess.SubprocessError):
        sys.exit("Protected stock publication refused.")
