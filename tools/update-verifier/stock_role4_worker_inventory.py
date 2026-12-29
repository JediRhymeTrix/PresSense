"""Exact source-only Python closure of the credential-free native Role4 worker."""
import ast
import hashlib
from pathlib import PurePosixPath
import sys

from hosted_owner_original import canonical,require


WORKER="tools/update-verifier/stock_hosted_role4_worker.py"
VERIFIER=("alpha_solo_commission","build_detached_stock_role4","hosted_owner_original",
          "initial_alpha_commission_subject","initial_alpha_original_transport","managed_alpha_solo_observer",
          "stock_candidate_pipe_transport","stock_candidate_win_child","stock_hosted_role4_protocol",
          "stock_hosted_role4_worker","stock_native_role4_candidate","stock_role4_link_review","stock_role4_operational_budget",
          "stock_same_run_native_provider")
MANAGED=("check_commissioned_role_kit","held_product_projection","launcher_custody",
         "package_reviewed_windows_pair","package_windows","package_windows_first_enrollment",
         "prepare_role6_v2_frozen_product","reviewed_product_build_inputs")
WORKER_FILES=frozenset({f"tools/update-verifier/{n}.py" for n in VERIFIER}
                       |{f"tools/managed-update/{n}.py" for n in MANAGED})
SOURCE_LIMIT=512*1024


def reviewed_inventory(read_raw):
    """Compute from exact raw Git objects supplied by the independently reviewed caller."""
    modules={PurePosixPath(path).stem:path for path in WORKER_FILES}
    require(len(modules)==len(WORKER_FILES),"provider worker import aliases")
    root=PurePosixPath(WORKER).stem
    reached={}
    def visit(name):
        if name in reached:
            return
        require(name in modules,"worker import outside exact reviewed source closure")
        path=modules[name]
        body=read_raw(path,SOURCE_LIMIT)
        require(type(body) is bytes and 0<len(body)<=SOURCE_LIMIT,"invalid original worker source bytes")
        reached[name]=(path,[len(body),hashlib.sha256(body).hexdigest()])
        for node in ast.walk(ast.parse(body, filename=path)):
            if isinstance(node,ast.Import):
                imported=[x.name.split(".")[0] for x in node.names]
            elif isinstance(node,ast.ImportFrom):
                require(node.level==0 and bool(node.module),"inexact worker package import")
                imported=[node.module.split(".")[0]]
            else:
                if isinstance(node,ast.Call):
                    target=ast.unparse(node.func)
                    require(target not in {"__import__","importlib.import_module","runpy.run_path"},
                            "dynamic worker module loading outside reviewed closure")
                imported=[]
            for unit in imported:
                if unit in modules:
                    visit(unit)
                else:
                    require(unit in sys.stdlib_module_names,"worker depends on an ambient Python package")
    visit(root)
    require(set(reached)==set(modules),"worker inventory not the exact used source closure")
    return canonical(dict(schema="presense-role4-go-inputs-v1",kind="role4-worker",files=dict(reached.values())))
