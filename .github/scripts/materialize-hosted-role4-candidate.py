
"""Exact hosted Role4 material entry; fixed roots and read-only GitHub inputs."""
import os
from pathlib import Path
import runpy
import sys
import time

ROOT=Path(__file__).resolve().parents[2]
sys.path[:0]=[str(ROOT/"tools/update-verifier"),str(ROOT/"tools/managed-update")]
from initial_alpha_commission_intake import ScopeRead
from stock_role4_host_material import materialize_hosted_role4
from stock_role4_hosted_origin import observe_hosted_candidate_material

def main():
    if os.name!="nt" or len(sys.argv)!=1:
        return 1
    env=os.environ
    runner=Path(env["RUNNER_TEMP"]).resolve(strict=True)
    output=Path(env["GITHUB_OUTPUT"])
    import re
    if (not output.is_absolute() or output.parent!=runner/"_runner_file_commands"
            or not re.fullmatch(r"set_output_[a-f0-9-]{36}",output.name)
            or not output.is_file() or output.resolve(strict=True)!=output or output.stat().st_size):
        return 1
    sealer=runpy.run_path(str(Path(__file__).with_name("materialize-reviewed-hosted-windows-inputs.py")))["protected_entry"]
    root=materialize_hosted_role4(ScopeRead(env),env,ROOT,observe=observe_hosted_candidate_material,
                                 seal=sealer,clock=time.time,time_ns=time.time_ns,monotonic_ns=time.monotonic_ns)
    text=f"root={root}\n".encode("ascii")
    with output.open("ab") as out:
        out.write(text)
    return 0

if __name__=="__main__":
    try:
        status=main()
    except Exception:
        sys.stderr.write("Protected hosted Role4 material refused.\n")
        status=1
    raise SystemExit(status)
