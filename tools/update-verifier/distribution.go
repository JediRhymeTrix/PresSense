package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"regexp"
	"time"
)

const distributionPredicate = repositoryURI + "/attestations/update-distribution/v1"
const distributionSubject = "update-distribution.json"

var betaTag = regexp.MustCompile(`^v(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})-beta\.[1-9][0-9]{0,8}$`)

type distributionRelease struct {
	Tag, Commit, Asset, SHA256, IndexSHA256, Target string
	ReleaseID, Size                                 uint64
}
type distributionGrant struct {
	Release                                               distributionRelease
	Audience, PilotID, ApprovalSHA256, PilotVerdictSHA256 string
	Issued, Expires                                       int64
	Sequence                                              uint64
}

// Populated by the trusted owner boundary, not a download or the verifier request.
type distributionEvidence struct {
	Build, Immutable                                    distributionRelease
	LocalEnrollment, ApprovalSHA256, PilotVerdictSHA256 string
	PilotVerdictRelease                                 distributionRelease
}

// The launcher must provide scoped durable CAS (including durable success on
// replay), not process memory. It must refuse invalid/missing prior state and
// rollback across restarts. Check stillCurrent inside exclusive CAS
// immediately before state transition; a queued stale write must not commit. No production store is provided by this slice.
type distributionLedger interface {
	Commit(epoch string, sequence uint64, digest string, stillCurrent func() bool) error
}

func verifyDistributionStatement(ctx context.Context, raw, attestation []byte, workflowCommit string) (receipt, error) {
	if len(raw) == 0 || len(raw) > 16384 || len(attestation) == 0 || len(attestation) > maxRequest || !hash40.MatchString(workflowCommit) {
		return receipt{}, denied
	}
	sum := sha256.Sum256(raw)
	req := request{1, distributionSubject, hex.EncodeToString(sum[:]), workflowCommit, attestation}
	return authenticateRole(ctx, req, distributionSigner, distributionPredicate, time.Time{})
}

func admitVerifiedDistribution(raw []byte, e distributionEvidence, proof receipt, clock func() time.Time, deadline time.Time, epoch string, ledger distributionLedger) error {
	if clock == nil || deadline.IsZero() {
		return denied
	}
	now := clock()
	var g distributionGrant
	if err := json.Unmarshal(raw, &g); err != nil {
		return denied
	}
	canonical, err := json.Marshal(g)
	sum := sha256.Sum256(raw)
	if err != nil || !bytes.Equal(raw, canonical) || proof.SHA256 != hex.EncodeToString(sum[:]) {
		return denied
	}
	r := g.Release
	if ledger == nil || epoch == "" || g.Sequence == 0 || proof.Protocol != 1 || proof.Subject != distributionSubject || proof.RepositoryID != repositoryID ||
		!hash64.MatchString(proof.SHA256) || !betaTag.MatchString(r.Tag) || r.ReleaseID == 0 || r.Size == 0 || r.Size > 128*1024*1024 ||
		r.Target != "windows-x64-managed-v1" || r.Asset != "PresSense-"+r.Tag+"-windows-x64-managed.zip" ||
		!hash40.MatchString(r.Commit) || !hash64.MatchString(r.SHA256) || !hash64.MatchString(r.IndexSHA256) ||
		r != e.Build || r != e.Immutable || !hash64.MatchString(e.LocalEnrollment) || !hash64.MatchString(g.ApprovalSHA256) ||
		g.ApprovalSHA256 != e.ApprovalSHA256 || g.Issued <= 0 || proof.SignedAt < g.Issued ||
		proof.SignedAt > now.Unix() || now.Unix() >= g.Expires {
		return denied
	}
	switch g.Audience {
	case "pilot":
		if g.PilotID != e.LocalEnrollment || g.PilotVerdictSHA256 != "" || g.Expires-g.Issued > 86400 {
			return denied
		}
	case "public":
		if g.PilotID != "" || g.Expires-g.Issued > 7*86400 || !hash64.MatchString(g.PilotVerdictSHA256) ||
			g.PilotVerdictSHA256 != e.PilotVerdictSHA256 || e.PilotVerdictRelease != r {
			return denied
		}
	default:
		return denied
	}
	stillCurrent := func() bool {
		current := clock()
		return !current.Before(now) && current.Before(deadline) && current.Unix() < g.Expires
	}
	if !stillCurrent() {
		return denied
	}
	if err := ledger.Commit(epoch, g.Sequence, proof.SHA256, stillCurrent); err != nil {
		return err
	}
	if !stillCurrent() {
		return denied
	}
	return nil
}

// admitSignedDistribution is intentionally not exposed on the CLI: production
// needs the independently provisioned policy commit, evidence and durable store.
func admitSignedDistribution(ctx context.Context, raw, bundle []byte, pinnedWorkflowCommit string, e distributionEvidence, clock func() time.Time, deadline time.Time, epoch string, ledger distributionLedger) error {
	proof, err := verifyDistributionStatement(ctx, raw, bundle, pinnedWorkflowCommit)
	if err != nil || ctx.Err() != nil {
		return denied
	}
	return admitVerifiedDistribution(raw, e, proof, clock, deadline, epoch, ledger)
}

type distributionHead struct {
	Sequence uint64
	Digest   string
}

// A store calls this inside its exclusive durable compare-and-swap. An absent
// head is admissible only during a separately authorized enrollment ceremony.
func advanceDistributionHead(old distributionHead, sequence uint64, digest string) (distributionHead, error) {
	if old.Sequence == 0 || !hash64.MatchString(old.Digest) || !hash64.MatchString(digest) ||
		sequence < old.Sequence || (sequence == old.Sequence && digest != old.Digest) {
		return old, denied
	}
	return distributionHead{sequence, digest}, nil
}
