"""Unregistered stock commissioning worker boundary; no CLI or default owner."""
from dataclasses import dataclass
from initial_alpha_commission_subject import produce_exact, require
from alpha_solo_commission import ApprovedProductionPolicy

@dataclass(frozen=True)
class HeldCommissioningRun:
    policy: ApprovedProductionPolicy
    original_kickoff_run: int
    bot_child_run: int
    witness_artifact: int
    witness_archive_sha256: str
    enrollment_workflow: int
    enrollment_workflow_blob: str
    reviewed_statement_sha256: str

def run_held(read, clock, held, reviewed_statement, actual_workflow_run):
    # Only the future reviewed protected bootstrap supplies this object.
    # No CLI, dispatch input, environment override or repository flag hydrates it.
    require(type(held) is HeldCommissioningRun and
            type(held.policy) is ApprovedProductionPolicy and
            type(actual_workflow_run) is int and actual_workflow_run == held.bot_child_run)
    return produce_exact(
        read, reviewed_statement, held.reviewed_statement_sha256,
        clock=clock, policy=held.policy, current_id=actual_workflow_run,
        kickoff_id=held.original_kickoff_run, witness_id=held.witness_artifact,
        witness_sha=held.witness_archive_sha256,
        enrollment_workflow_id=held.enrollment_workflow,
        enrollment_workflow_blob=held.enrollment_workflow_blob)