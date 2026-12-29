"""Stock FIRST enrollment subject; caller must supply protected original custody."""
from initial_alpha_commission_subject import canonical, hex_id, integer, observe_release, require, reviewed_subject
from managed_alpha_solo_observer import _observe, expect_scope

def prepare_enrollment(read, clock, held_commission, held_digest, *,
                       enrollment_source, kickoff_id, run_id, workflow_id,
                       witness_workflow_id, environment_id, child_nonce):
    start = clock()
    d = reviewed_subject(held_commission, held_digest, start)
    authority = d["Authority"]
    immutable = authority["Immutable"]
    require(enrollment_source == authority["WorkflowCommit"]
            and hex_id(child_nonce, 64)
            and all(integer(n) for n in (kickoff_id, run_id, workflow_id,
                                          witness_workflow_id, environment_id))
            and kickoff_id != run_id and workflow_id != witness_workflow_id and environment_id == 32358575995)
    original = observe_release(read, immutable)
    expect_scope("enrollment", enrollment_source, immutable["Tag"], held_digest,
                 immutable["ReleaseID"], immutable["Commit"])
    w = _observe(read, phase="enrollment", source=enrollment_source,
                 role=(".github/workflows/initial-alpha-enrollment.yml",
                       "attest-initial-alpha", "initial-alpha-enrollment"),
                 witness=(".github/workflows/initial-alpha-enrollment-kickoff.yml",
                          "initial-alpha-enrollment-kickoff"), now=None, prepared=False, stock_enrollment=True,
                      tag=immutable["Tag"], scope_sha=held_digest,
                      release_id=immutable["ReleaseID"], release_source=immutable["Commit"],
                      current_id=run_id, kickoff_id=kickoff_id,
                      current_workflow_id=workflow_id, witness_workflow_id=witness_workflow_id,
                      environment_id=environment_id, child_nonce=child_nonce)
    final = clock()
    require(integer(final) and final >= start and final < w["expires"]
            and reviewed_subject(held_commission, held_digest, final) == d
            and observe_release(read, immutable) == original)
    last = clock()
    expiry = min(d["Expires"], w["expires"])
    require(integer(last) and final <= last < expiry)
    # Go initialAlphaGrant JSON order. No owner/profile secrets leave this host.
    return canonical({"Build": authority["Held"], "Issued": last, "Expires": expiry})