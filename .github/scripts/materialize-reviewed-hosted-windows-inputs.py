"""Ephemeral hosted input bootstrap; authenticate original GitHub archive before extraction."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
import sys
import tempfile
from zipfile import ZipFile

REPO="JediRhymeTrix/PresSense"
LIMIT=1800*1024*1024
ROWS=55000
ROOT=r"C:\PresSense-Hosted-Build-Only"
SHA=re.compile(r"[0-9a-f]{64}")
ID=re.compile(r"[1-9][0-9]{0,15}")
LEAVES={"approval","projection","role-kit","companions"}
COMPONENT=re.compile(r"[A-Za-z0-9_. +@-]{1,140}")
DEV=re.compile(r"(?i)(CON|PRN|AUX|NUL|COM[1-9]|LPT[1-9])(?:\..*)?")


def require(ok,why):
    if not ok: raise ValueError(why)


def entry_paths(rows):
    paths,types={},{}
    require(0<len(rows)<=ROWS and sum(x.file_size for x in rows)<=LIMIT,"invalid archive cardinality")
    for x in rows:
        name=x.filename
        p=PurePosixPath(name)
        require(p.as_posix()==name and len(p.parts)>=2 and len(name)<=320 and p.parts[0] in LEAVES
                and all(COMPONENT.fullmatch(a) and a[0]!=" " and a[-1] not in ". "
                        and a.lower()!=".git" and not DEV.fullmatch(a) for a in p.parts)
                and not x.is_dir() and not x.flag_bits & 1 and
                stat.S_IFMT(x.external_attr>>16) in (0,stat.S_IFREG)
                and not x.external_attr & 0x400 and 0<=x.file_size<=1024**3,
                "unsafe input archive member")
        for node in (p,*p.parents[:-1]):
            key=node.as_posix().casefold()
            prior=paths.get(key)
            require(prior in (None,node) and (key not in types or types[key]==(node==p)),
                    "input archive alias or path/type overlap")
            paths[key],types[key]=node,node==p
        require(name not in types or paths[p.as_posix().casefold()]==p,"ambiguous archive member")
    require(len({x.filename.casefold() for x in rows})==len(rows),"duplicate archive input")
    require({PurePosixPath(x.filename).parts[0] for x in rows}==LEAVES,"incomplete original input archive")
    return sorted(rows,key=lambda x:x.filename)


def sha(path):
    with path.open("rb") as f:
        return hashlib.file_digest(f,"sha256").hexdigest()


def protected_dir(p, writable=False):
    require(p.resolve(strict=True)==p and p.is_dir() and not p.is_symlink(),"unsafe custody directory")
    icacls = Path(os.environ["SystemRoot"])/"System32"/"icacls.exe"
    def acl(*args):
        subprocess.run((icacls,str(p),*args),check=True,timeout=20,
                       stdout=subprocess.PIPE,stderr=subprocess.PIPE)
    acl("/setowner","*S-1-5-32-544")
    acl("/inheritance:r","/grant:r","*S-1-5-18:(F)",
        "*S-1-5-32-544:(F)" if writable else "*S-1-5-32-544:(RX)")


def run():
    e=os.environ
    require(os.name=="nt" and e.get("RUNNER_ENVIRONMENT")=="github-hosted" and e.get("RUNNER_OS")=="Windows"
            and e.get("RUNNER_ARCH")=="X64" and e.get("GITHUB_REPOSITORY_ID")=="1480203745"
            and e.get("GITHUB_REF")=="refs/heads/main" and e.get("GITHUB_REF_PROTECTED")=="true"
            and e.get("GITHUB_RUN_ATTEMPT")=="1" and e.get("GITHUB_EVENT_NAME")=="workflow_dispatch"
            and e.get("GITHUB_ACTOR_ID")=="41898282","only approved ephemeral hosted intake")
    run_id=e.get("GITHUB_RUN_ID","")
    artifact=e.get("PS_HOSTED_INPUT_ARTIFACT_ID","")
    source_run=e.get("PS_HOSTED_INPUT_ORIGINAL_RUN_ID","")
    expected=e.get("PS_HOSTED_INPUT_ARCHIVE_SHA256","")
    policy=e.get("PS_HOSTED_BUILD_ONLY_PLAN_SHA256","")
    head=e.get("PS_HOSTED_INPUT_ORIGINAL_COMMIT","")
    require(all(ID.fullmatch(x) for x in (run_id,artifact,source_run)) and run_id!=source_run
            and all(SHA.fullmatch(x) for x in (expected,policy))
            and re.fullmatch(r"[0-9a-f]{40}",head),"independently pinned immutable input origin required")
    endpoint=f"/repos/{REPO}/actions/artifacts/{artifact}"
    def meta():
        return json.loads(subprocess.check_output(("gh","api",endpoint),timeout=25))
    before=meta()
    run=before.get("workflow_run") or {}
    require(before.get("id")==int(artifact) and before.get("name")=="presense-reviewed-hosted-compiler-inputs"
            and before.get("expired") is False and before.get("digest")=="sha256:"+expected
            and type(before.get("size_in_bytes")) is int and 0<before["size_in_bytes"]<=LIMIT
            and run.get("id")==int(source_run) and run.get("head_repository_id")==1480203745
            and run.get("head_sha")==head,"wrong original input archive identity")
    root=Path(ROOT)
    root.mkdir(exist_ok=False)
    protected_dir(root,True)
    job=root/run_id
    job.mkdir()
    protected_dir(job,True)
    with tempfile.TemporaryDirectory(prefix=".intake-",dir=job) as tmp:
        archive=Path(tmp)/"original.zip"
        with subprocess.Popen(("gh","api",endpoint+"/zip"),stdout=subprocess.PIPE) as child, archive.open("xb") as out:
            try:
                remaining=before["size_in_bytes"]
                while chunk:=child.stdout.read(1024*1024):
                    require(len(chunk)<=remaining,"original download exceeded exact archive length")
                    remaining-=len(chunk)
                    out.write(chunk)
                require(remaining==0 and child.wait(timeout=20)==0,"truncated original archive download")
            finally:
                if child.poll() is None: child.kill()
        require(sha(archive)==expected and meta()==before,"original archive digest or metadata changed")
        extracted=Path(tmp)/"inputs"
        extracted.mkdir()
        with ZipFile(archive) as zipped:
            for x in entry_paths(zipped.infolist()):
                path=extracted.joinpath(*PurePosixPath(x.filename).parts)
                path.parent.mkdir(parents=True,exist_ok=True)
                remaining=x.file_size
                with zipped.open(x) as read, path.open("xb") as dest:
                    while b:=read.read(1024*1024):
                        require(len(b)<=remaining,"expanded member exceeded exact directory")
                        remaining-=len(b)
                        dest.write(b)
                require(remaining==0,"expanded member length changed")
        require(sha(extracted/"approval"/"approved-hosted-build-only.json")==policy,
                "independently approved compiler plan is not in the original archive")
        (job/"scratch").mkdir()
        extracted.rename(job/"inputs")
        for d,dirs,_ in os.walk(job/"inputs",topdown=False):
            for n in dirs:
                protected_dir(Path(d)/n)
        protected_dir(job/"inputs")


if __name__=="__main__":
    try: run()
    except (ValueError,OSError,subprocess.SubprocessError) as exc:
        sys.exit(f"Protected hosted intake refused: {exc}")
