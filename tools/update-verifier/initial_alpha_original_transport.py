"""Read and spend an original stock owner run without sharing role authority."""
import hashlib
import io
import json
import os
from pathlib import Path
import re
import stat
from zipfile import ZipFile

from alpha_solo_commission import REPO, REPO_ID
from initial_alpha_commission_subject import hex_id, integer, require
from managed_alpha_solo_observer import api_path, unique


def canonical(row):
    return json.dumps(row,ensure_ascii=True,sort_keys=True,separators=(",",":")).encode("ascii")


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def artifact_sha(text):
    require(type(text) is str)
    text=text.removeprefix("sha256:")
    require(hex_id(text,64))
    return text


def root_dir(env):
    h=Path(env.get("RUNNER_TEMP",""))
    require(h.is_absolute() and h.resolve(strict=True)==h and h.is_dir())
    return h


def exact_file(root,name,cap):
    p=root/name
    require(p.parent==root and p.resolve(strict=True)==p)
    fd=os.open(p,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    with os.fdopen(fd,"rb") as f:
        st=os.fstat(f.fileno()); require(stat.S_ISREG(st.st_mode) and st.st_nlink==1 and 0<st.st_size<=cap)
        raw=f.read(cap+1)
    require(len(raw)==st.st_size)
    return raw


def create(root,name,raw):
    require(name==Path(name).name and root.resolve(strict=True)==root)
    d=os.open(root,os.O_RDONLY|os.O_DIRECTORY|os.O_NOFOLLOW)
    try:
        fd=os.open(name,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600,dir_fd=d)
        with os.fdopen(fd,"wb") as output:
            require(output.write(raw)==len(raw))
            output.flush(); os.fsync(output.fileno())
        os.fsync(d)
    finally:
        os.close(d)


def read_owner_event(env,root):
    p=Path(env.get("GITHUB_EVENT_PATH",""))
    expected=root/"_github_workflow"/"event.json"
    require(p==expected and p.parent.resolve(strict=True)==p.parent)
    return json.loads(exact_file(p.parent,p.name,128*1024),object_pairs_hook=unique)


def read_original_artifact(read,fetch,run_id,source,ident,pin,name,leaf,cap=16384):
    route=api_path(f"/actions/artifacts/{ident}")
    before=read.json(route)
    anchor=before.get("workflow_run") or {}
    n=before.get("size_in_bytes")
    require(before.get("id")==ident and before.get("name")==name and before.get("expired") is False
            and before.get("digest")=="sha256:"+pin and integer(n) and n<=cap and anchor.get("id")==run_id
            and anchor.get("head_branch")=="main" and anchor.get("head_sha")==source
            and anchor.get("repository_id")==REPO_ID and anchor.get("head_repository_id")==REPO_ID)
    archive=fetch(route+"/zip",cap)
    require(type(archive) is bytes and len(archive)==n and digest(archive)==pin)
    with ZipFile(io.BytesIO(archive)) as opened:
        rows=opened.infolist(); require(len(rows)==1 and rows[0].filename==leaf
          and 0<rows[0].file_size<=4096 and not rows[0].flag_bits&1
          and stat.S_IFMT(rows[0].external_attr>>16) in {0,stat.S_IFREG})
        raw=opened.read(rows[0])
    require(read.json(route)==before)
    return before,raw


def returned_id(raw,original):
    normalized=raw.replace(b"\r\n",b"\n")
    require(b"\n\n" in normalized and len(normalized)<=8192)
    header,data=normalized.split(b"\n\n",1)
    require(re.fullmatch(rb"HTTP/(?:1[.]1|2(?:[.]0)?) 200(?: .*)?",header.split(b"\n",1)[0]))
    j=json.loads(data,object_pairs_hook=unique)
    require(type(j) is dict and set(j)=={"workflow_run_id","run_url","html_url"})
    child=j["workflow_run_id"]
    require(type(child) is int and 0<child<10**19 and child!=original
         and j["run_url"]==f"https://api.github.com/repos/{REPO}/actions/runs/{child}"
         and j["html_url"]==f"https://github.com/{REPO}/actions/runs/{child}")
    return child
