"""GitHub-owned data-only job. No PresSense role executable, signing or release output."""
from contextlib import contextmanager, ExitStack
from enum import Enum
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import sys
import time
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/"tools/update-verifier"),str(ROOT/"tools/managed-update")]

from hosted_owner_original import canonical,count,pin,require,unique
from initial_alpha_commission_intake import ScopeRead
from managed_alpha_solo_observer import api_path
import package_reviewed_windows_pair as custody
import package_windows as core
from stock_role4_host_material import _checkout_raw, _sid_protected
from stock_role4_public_data_origin import FLOW,JOB,observe_public_data
from stock_role4_public_python_projection import (PUBLIC_PYTHON_EMBED_ASSET,PUBLIC_PYTHON_EMBED_SHA256,
                                                  PUBLIC_PYTHON_EMBED_URL,measure_public_python_embed)


ROOT_FENCE=Path("C:/PresSense-Qualification-Scratch")
NATIVE_DATA=ROOT_FENCE/"stock-public-data"
MAX_PUBLIC_PYTHON=22*1024*1024
PUBLIC_PYTHON_VERSION="3.12.10 windows/amd64"
PUBLIC_PYTHON_SPDX=PUBLIC_PYTHON_EMBED_URL+".spdx.json"


class _Phase(Enum):
    SETUP="runner-setup"
    ORIGINAL="original-readback"
    SOURCE="source-readback"
    NAMESPACE="sealed-namespace"
    PYTHON_DOWNLOAD="public-python-download"
    PYTHON_PROJECT="public-python-projection"
    GO_TOOLCHAIN="public-go-toolchain"
    GO_MODULES="public-go-modules"
    RETAIN="protected-material"
    PACK="public-pack"
    FINAL_ORIGINAL="final-original-readback"
    OUTPUT="job-output"


def _refusal(phase):
    # Only fixed, developer-authored labels. Never emit exception, path,
    # effective endpoint, reviewer/custody data, or a traceback.
    safe=phase if type(phase) is _Phase else _Phase.SETUP
    return f"Protected public compiler-input preparation refused (stage={safe.value})."


def _public_url(kind,url,*,redirect=False):
    x=urlsplit(url)
    require(x.scheme=="https" and x.port is None and not x.username and not x.password and not x.fragment,
            "not an exact public dependency HTTPS endpoint")
    if kind=="python":
        valid=not redirect and url==PUBLIC_PYTHON_EMBED_URL
    elif kind=="go":
        valid=(x.hostname=="proxy.golang.org" and not x.query and "/@v/" in x.path or
               redirect and x.hostname=="storage.googleapis.com" and x.path.startswith("/proxy-golang-org-prod/"))
    else:
        valid=False
    require(valid,"public dependency redirected outside its official origin")
    return url


class PublicRedirect(HTTPRedirectHandler):
    def __init__(self,kind):
        super().__init__()
        self.kind=kind
    def redirect_request(self,req,fp,code,msg,headers,newurl):
        return super().redirect_request(req,fp,code,msg,headers,_public_url(self.kind,newurl,redirect=True))


@contextmanager
def public_read(kind,url,current):
    require(current() is True,"original public input fetch expired")
    request=Request(_public_url(kind,url),method="GET")
    with build_opener(PublicRedirect(kind)).open(request,timeout=20) as opened:
        require(opened.status==200 and _public_url(kind,opened.geturl(),redirect=kind=="go")
                and current() is True,"approved public dependency response refused")
        yield opened


def fetch_public_embed(destination,current):
    require(not destination.exists() and destination.name==PUBLIC_PYTHON_EMBED_ASSET,
            "official Python distribution destination changed")
    sha=hashlib.sha256()
    amount=0
    with public_read("python",PUBLIC_PYTHON_EMBED_URL,current) as package,destination.open("xb") as output:
        while chunk:=package.read(1024*1024):
            amount+=len(chunk)
            require(amount<=MAX_PUBLIC_PYTHON and current() is True,"official Python distribution extent changed")
            sha.update(chunk)
            output.write(chunk)
        output.flush()
        os.fsync(output.fileno())
    require(amount==11_133_606 and sha.hexdigest()==PUBLIC_PYTHON_EMBED_SHA256 and current() is True,
            "official Python release archive differs from its published SPDX checksum")


def protected_root(run,current,seal):
    require(count(run),"wrong original output run")
    with ExitStack() as held:
        for parent in (ROOT_FENCE,NATIVE_DATA,NATIVE_DATA/str(run)):
            require(current() is True,"public material original expired before output")
            if parent==NATIVE_DATA/str(run):
                require(not parent.exists(),"public material original already staged")
            if not parent.exists():
                parent.mkdir()
                _sid_protected(seal,parent,parent,directory=True,writable=True)
            held.enter_context(core.windows_stage(parent,directory_check=custody.admin_owned_handle))
    return NATIVE_DATA/str(run)


def workflow_output(env,path):
    file=Path(env["GITHUB_OUTPUT"])
    root=Path(env["RUNNER_TEMP"]).resolve(strict=True)
    require(file.is_absolute() and file.parent==root/"_runner_file_commands"
            and re.fullmatch(r"set_output_[0-9a-f-]{36}",file.name) and file.is_file()
            and file.resolve(strict=True)==file and file.stat().st_size==0 and path.is_relative_to(NATIVE_DATA),
            "unexpected hosted public data output target")
    with file.open("ab") as typed:
        typed.write(f"directory={path.as_posix()}".encode("ascii")+bytes([10]))


def measurement_selection(env,inventory_sha):
    raw=env.get("ROLE4_PUBLIC_APPROVED_PYTHON","")
    digest=env.get("ROLE4_PUBLIC_APPROVED_PYTHON_SHA256")
    require(0<len(raw)<=4096 and raw.isascii() and pin(digest,64) and core.digest(raw.encode("ascii"))==digest,
            "separately reviewed exact public Python policy required")
    plan=json.loads(raw,object_pairs_hook=unique)
    expected=dict(schema="presense-role4-public-python-approval-v1",version=PUBLIC_PYTHON_VERSION,
                  origin=PUBLIC_PYTHON_EMBED_URL,spdx=PUBLIC_PYTHON_SPDX,distribution_sha256=PUBLIC_PYTHON_EMBED_SHA256,
                  inventory_sha256=inventory_sha)
    require(plan==expected and raw.encode("ascii")==canonical(expected),"hosted public Python changed after review")
    return expected


def run(read,env,*,seal,clock=time.time,wall_ns=time.time_ns,tick_ns=time.monotonic_ns,
        progress=None):
    def phase(value):
        if progress is not None:
            progress[0]=value
    require(os.name=="nt",
            "not the original public Windows compiler-data stage")
    phase(_Phase.ORIGINAL)
    state=observe_public_data(read,env,clock)
    wall,tick=wall_ns(),tick_ns()
    def current():
        older,now=wall_ns(),tick_ns()
        custody.require_window(wall,tick,wall,tick,state.expires,older,now)
        return True
    def reobserve():
        require(current() is True and observe_public_data(read,env,clock)==state and current() is True,
                "public compiler-data original changed")
    phase(_Phase.SOURCE)
    official=read.json(api_path(f"/git/trees/{state.review.tree}?recursive=1"))
    read_raw=_checkout_raw(ROOT,official,state.review)
    reobserve()
    phase(_Phase.NAMESPACE)
    root=protected_root(state.run,current,seal)
    source=root/PUBLIC_PYTHON_EMBED_ASSET
    phase(_Phase.PYTHON_DOWNLOAD)
    fetch_public_embed(source,current)
    phase(_Phase.PYTHON_PROJECT)
    _sid_protected(seal,source,root)
    with core.windows_stage(root,directory_check=custody.admin_owned_handle,
                            file_check=custody.admin_owned_handle) as (_,files):
        held_python=files(source.name)
        python=measure_public_python_embed(held_python,PUBLIC_PYTHON_EMBED_SHA256,current=current)
        inventory_sha=core.digest(python)
        measurement_selection(env,inventory_sha)
        phase(_Phase.ORIGINAL)
        reobserve()
        phase(_Phase.GO_TOOLCHAIN)
        from stock_role4_public_input_producer import assemble_public_role4_input_carrier
        from stock_role4_public_go_population import GO_DISTRIBUTION_PATH, measure_public_role4_go_inputs
        def open_go(host,path):
            require(host=="proxy.golang.org" and path.startswith("/") and not path.startswith("//")
                    and not any(x in path for x in ("?", "#", chr(92), "..")),
                    "not a fixed canonical Go dependency URL")
            phase(_Phase.GO_TOOLCHAIN if path==GO_DISTRIBUTION_PATH else _Phase.GO_MODULES)
            return public_read("go","https://"+host+path,current)
        role_inputs=root/"role4-inputs"
        measure_public_role4_go_inputs(review=state.review,read_raw=read_raw,output=role_inputs,
                                           open_approved_public=open_go,current=current)
        phase(_Phase.RETAIN)
        for parent,dirs,paths in os.walk(role_inputs,topdown=False,followlinks=False):
            p=Path(parent)
            for name in sorted(paths):
                require(current(),"public dependency verification original expired")
                _sid_protected(seal,p/name,root)
            for name in sorted(dirs):
                _sid_protected(seal,p/name,root,directory=True)
        _sid_protected(seal,role_inputs,root,directory=True)
        phase(_Phase.PACK)
        result=assemble_public_role4_input_carrier(review=state.review,read_raw=read_raw,role4_inputs=role_inputs,
              held_python_zip=held_python,python_distribution_sha256=PUBLIC_PYTHON_EMBED_SHA256,python_inventory=python,
              output=root/"presense-role4-native-candidate-public-inputs",current=current)
        phase(_Phase.FINAL_ORIGINAL)
        reobserve()
        print(canonical(dict(assets_sha256=result.assets_sha256,admission=False)).decode("ascii"))
        return result.directory


def main(progress):
    if os.name!="nt" or len(sys.argv)!=1 or os.environ.get("GITHUB_JOB")!=JOB:
        return 1
    sealer=runpy.run_path(str(Path(__file__).with_name("materialize-reviewed-hosted-windows-inputs.py")))["protected_entry"]
    directory=run(ScopeRead(os.environ),os.environ,seal=sealer,progress=progress)
    progress[0]=_Phase.OUTPUT
    workflow_output(os.environ,directory)
    return 0


if __name__=="__main__":
    progress=[_Phase.SETUP]
    try:
        status=main(progress)
    except Exception:
        print(_refusal(progress[0]),file=sys.stderr)
        status=1
    raise SystemExit(status)
