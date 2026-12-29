
"""Retain two independently reviewed inputs for the exact stock issuer CMake target.

No runtime grant, signer, enrollment, prior published FIRST or self digest is
required or produced by this candidate-only prelink materializer. The protected
caller authenticates the original owner review and the exact private provider.
"""
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
import json
import os
from pathlib import Path

import package_reviewed_windows_pair as custody
import package_windows as core
from hosted_owner_original import canonical, pin, require, unique

PLAN="stock-first-issuer-prelink.json"
APPROVAL_SCHEMA="presense-reviewed-stock-first-prelink-approval-v1"
CMAKE_SCHEMA="presense-stock-first-issuer-prelink-v1"
ROLE4_SCHEMA="presense-detached-stock-role4-candidate-v1"
MAX_PE=128*1024**2
MAX_PROVIDER=2*1024**2

@dataclass(frozen=True)
class HeldStockIssuerPrelink:
    source: str
    tree: str
    manifest: Path
    manifest_sha256: str
    provider: Path
    provider_sha256: str
    role4: Path
    role4_sha256: str
    held_manifest: object
    held_provider: object
    held_role4: object

    def cmake_flags(self):
        # Uses existing dedicated root target; this never sets stock/self or
        # disposable role admission, a signer pin, or the whole product kit.
        fields={
          "PRESSENSE_REVIEWED_STOCK_PRELINK":self.manifest.as_posix(),
          "PRESSENSE_REVIEWED_STOCK_PRELINK_SHA256":self.manifest_sha256,
          "PRESSENSE_REVIEWED_STOCK_SOURCE_COMMIT":self.source,
          "PRESSENSE_REVIEWED_STOCK_SOURCE_TREE":self.tree,
          "PRESSENSE_REVIEWED_STOCK_PROVIDER_CPP":self.provider.as_posix(),
          "PRESSENSE_REVIEWED_STOCK_ROLE4_EXE":self.role4.as_posix(),
        }
        return ("-DPRESSENSE_BUILD_MANAGED_LAUNCHER=ON",
                "-DPRESSENSE_BUILD_REVIEWED_STOCK_FIRST_ISSUER=ON",
                *("-D"+k+"="+v for k,v in fields.items()))


def reviewed_prelink_documents(raw, expected_original_sha256, candidate_role4_raw):
    """Parse exact owner-reviewed inputs; inspection/measurement only."""
    require(type(raw) is bytes and 0<len(raw)<=4096 and pin(expected_original_sha256,64)
            and core.digest(raw)==expected_original_sha256,
            "independent original reviewed stock prelink approval absent")
    plan=json.loads(raw,object_pairs_hook=unique)
    keys={"schema","source","tree","provider_sha256","role4_sha256","role4_bytes","role4_measurement_sha256",
          "role4_review_run","role4_review_sha256"}
    require(type(plan) is dict and set(plan)==keys and raw==canonical(plan)
            and plan["schema"]==APPROVAL_SCHEMA
            and all(pin(plan[k],40) for k in ("source","tree"))
            and all(pin(plan[k],64) for k in ("provider_sha256","role4_sha256","role4_measurement_sha256",
                                            "role4_review_sha256"))
            and plan["provider_sha256"]!=plan["role4_sha256"]
            and type(plan["role4_bytes"]) is int and 90<=plan["role4_bytes"]<=MAX_PE
            and type(plan["role4_review_run"]) is int and 0<plan["role4_review_run"]<10**16,
            "invalid original reviewed stock prelink scope")
    require(type(candidate_role4_raw) is bytes and 0<len(candidate_role4_raw)<=4096
            and core.digest(candidate_role4_raw)==plan["role4_measurement_sha256"],
            "exact independently selected detached Role4 candidate measurement absent")
    m=json.loads(candidate_role4_raw,object_pairs_hook=unique)
    require(type(m) is dict and set(m)=={"schema","repo_id","review_run","source","verifier_source",
                                            "review_sha256","bytes","sha256","admission"}
            and candidate_role4_raw==canonical(m)
            and m["schema"]==ROLE4_SCHEMA and type(m["repo_id"]) is int and m["repo_id"]==1480203745
            and m["admission"] is False and type(m["bytes"]) is int and type(m["review_run"]) is int
            and (m["source"],m["verifier_source"],m["review_run"],m["review_sha256"],m["bytes"],m["sha256"])==
                (plan["source"],plan["source"],plan["role4_review_run"],plan["role4_review_sha256"],
                 plan["role4_bytes"],plan["role4_sha256"]),
            "detached same-C Role4 candidate measurement differs from independent original")
    return canonical(dict(schema=CMAKE_SCHEMA,source_commit=plan["source"],source_tree=plan["tree"],
        provider_sha256=plan["provider_sha256"],role4_sha256=plan["role4_sha256"])),plan


def _path(value,*,directory=False):
    require(isinstance(value,Path) and value.is_absolute() and value.resolve(strict=True)==value
              and not any(token in value.as_posix() for token in (";","$<","\r","\n",'"'))
              and (value.is_dir() if directory else value.is_file()),"invalid literal held Windows prelink path")
    return value


def _measure(file,limit,digest,*,pe=False,exact_size=None):
    info=os.fstat(file.fileno())
    require(info.st_nlink==1 and 0<info.st_size<=limit and (exact_size is None or info.st_size==exact_size),
            "wrong held native prelink input extent")
    if pe:
        core.validate_pe(file)
    require(core.sample(file,info.st_size)[:2]==(info.st_size,digest),
            "reviewed native prelink image or provider changed")
    file.seek(0)


@contextmanager
def hold_reviewed_stock_issuer_prelink(*,owner_review_raw,expected_owner_review_sha256,candidate_role4_raw,
                                      role4_path,provider_path,work,current):
    """Emit and retain exact existing CMake handoff inside independently held private custody.

    The caller owns the private operator provider, an independently authorized
    exact Role4 candidate, and the original authorizer through this context.
    Do not use the context manager as an approval or credential hydrator.
    """
    require(os.name=="nt" and callable(current) and current() is True,
            "held original Windows stock prelink custody required")
    raw,plan=reviewed_prelink_documents(owner_review_raw,expected_owner_review_sha256,candidate_role4_raw)
    role4,provider,work=_path(role4_path),_path(provider_path),_path(work,directory=True)
    require(role4.name=="pressense-update-verifier-stock-role4.exe" and provider.suffix==".cpp"
            and role4!=provider and all(not x.is_relative_to(work) and not work.is_relative_to(x.parent)
                                      for x in (role4,provider)),
            "stock prelink files and fresh measurement scratch overlap")
    manifest=work/PLAN
    digest=core.digest(raw)
    admin=custody.admin_owned_handle
    with ExitStack() as stack:
        roots={}
        def source_file(path):
            if path.parent not in roots:
                _,roots[path.parent]=stack.enter_context(core.windows_stage(path.parent,directory_check=admin,
                                                                                file_check=admin))
            return roots[path.parent](path.name)
        provider_file=source_file(provider)
        role4_file=source_file(role4)
        names,opened=stack.enter_context(core.windows_stage(work,directory_check=admin))
        require(not names() and current() is True,"stock prelink scratch is not fresh")
        def currents():
            require(current() is True,"original reviewed stock prelink lease ended")
            _measure(provider_file,MAX_PROVIDER,plan["provider_sha256"])
            _measure(role4_file,MAX_PE,plan["role4_sha256"],pe=True,exact_size=plan["role4_bytes"])
            require(current() is True,"original reviewed stock prelink lease ended during measurement")
        currents()
        with manifest.open("xb") as file:
            file.write(raw)
            file.flush()
            os.fsync(file.fileno())
        manifest_file=opened(PLAN)
        def exact_manifest():
            _measure(manifest_file,4096,digest,exact_size=len(raw))
            require(set(names())=={PLAN} and manifest_file.read(4097)==raw,
                    "exact stock CMake prelink input differs")
            manifest_file.seek(0)
        exact_manifest()
        currents()
        yield HeldStockIssuerPrelink(plan["source"],plan["tree"],manifest,digest,provider,plan["provider_sha256"],
                                     role4,plan["role4_sha256"],manifest_file,provider_file,role4_file)
        exact_manifest()
        currents()
