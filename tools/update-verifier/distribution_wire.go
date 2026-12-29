package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"time"
)

// distributionWireReceipt authenticates the grant bytes only. It does not
// authorize release visibility, owner admission, startup, or durable commit.
type distributionWireReceipt struct {
	Protocol           uint32 `json:"protocol"`
	Kind               string `json:"kind"`
	Predicate          string `json:"predicate"`
	Subject            string `json:"subject"`
	Signer             string `json:"signer"`
	SignerCommit       string `json:"signer_commit"`
	RepositoryID       string `json:"repository_id"`
	ReleaseID          uint64 `json:"release_id"`
	Tag                string `json:"tag"`
	SourceCommit       string `json:"source_commit"`
	IndexSHA256        string `json:"index_sha256"`
	Artifact           string `json:"artifact"`
	ArtifactSHA256     string `json:"artifact_sha256"`
	ArtifactSize       uint64 `json:"artifact_size"`
	Target             string `json:"target"`
	Sequence           uint64 `json:"sequence"`
	Audience           string `json:"audience"`
	PilotID            string `json:"pilot_id"`
	GrantSHA256        string `json:"grant_sha256"`
	ApprovalSHA256     string `json:"approval_sha256"`
	PilotVerdictSHA256 string `json:"pilot_verdict_sha256"`
	IssuedAt           int64  `json:"issued_at"`
	SignedAt           int64  `json:"signed_at"`
	ExpiresAt          int64  `json:"expires_at"`
}

const distributionWireKind = "attested-distribution-v1"
const distributionWireProtocol = 2

func verifyDistributionWire(ctx context.Context, raw, bundle []byte, pinnedWorkflowCommit string, clock func() time.Time, deadline time.Time) (distributionWireReceipt, error) {
	if clock == nil || deadline.IsZero() || !clock().Before(deadline) || ctx.Err() != nil {
		return distributionWireReceipt{}, denied
	}
	p, err := verifyDistributionStatement(ctx, raw, bundle, pinnedWorkflowCommit)
	if err != nil || ctx.Err() != nil {
		return distributionWireReceipt{}, denied
	}
	out, err := makeDistributionWireReceipt(raw, p, pinnedWorkflowCommit, clock(), deadline)
	if err != nil || ctx.Err() != nil {
		return distributionWireReceipt{}, denied
	}
	return out, nil
}

func makeDistributionWireReceipt(raw []byte, p receipt, pinned string, now, deadline time.Time) (distributionWireReceipt, error) {
	reject := func() (distributionWireReceipt, error) { return distributionWireReceipt{}, denied }
	if len(raw) == 0 || len(raw) > 16384 || deadline.IsZero() || !now.Before(deadline) ||
		p.Protocol != 1 || p.RepositoryID != repositoryID || p.Subject != distributionSubject ||
		p.SourceCommit != pinned || !hash40.MatchString(pinned) {
		return reject()
	}
	var g distributionGrant
	if json.Unmarshal(raw, &g) != nil {
		return reject()
	}
	canon, err := json.Marshal(g)
	if err != nil || !bytes.Equal(raw, canon) {
		return reject()
	}
	sum := sha256.Sum256(raw)
	if p.SHA256 != hex.EncodeToString(sum[:]) {
		return reject()
	}
	r := g.Release
	if !betaTag.MatchString(r.Tag) || r.ReleaseID == 0 || r.Size == 0 || r.Size > 128*1024*1024 ||
		r.Target != "windows-x64-managed-v1" || r.Asset != "PresSense-"+r.Tag+"-windows-x64-managed.zip" ||
		!hash40.MatchString(r.Commit) || !hash64.MatchString(r.SHA256) || !hash64.MatchString(r.IndexSHA256) ||
		!hash64.MatchString(g.ApprovalSHA256) || g.Sequence == 0 || g.Issued <= 0 || p.SignedAt < g.Issued ||
		p.SignedAt > now.Unix() || now.Unix() >= g.Expires {
		return reject()
	}
	switch g.Audience {
	case "pilot":
		if !hash64.MatchString(g.PilotID) || g.PilotVerdictSHA256 != "" || g.Expires-g.Issued > 86400 {
			return reject()
		}
	case "public":
		if g.PilotID != "" || !hash64.MatchString(g.PilotVerdictSHA256) || g.Expires-g.Issued > 604800 {
			return reject()
		}
	default:
		return reject()
	}
	return distributionWireReceipt{
		Protocol: distributionWireProtocol, Kind: distributionWireKind, Predicate: distributionPredicate, Subject: distributionSubject,
		Signer: distributionSigner, SignerCommit: pinned, RepositoryID: repositoryID, ReleaseID: r.ReleaseID, Tag: r.Tag,
		SourceCommit: r.Commit, IndexSHA256: r.IndexSHA256, Artifact: r.Asset, ArtifactSHA256: r.SHA256, ArtifactSize: r.Size, Target: r.Target,
		Sequence: g.Sequence, Audience: g.Audience, PilotID: g.PilotID, GrantSHA256: p.SHA256, ApprovalSHA256: g.ApprovalSHA256,
		PilotVerdictSHA256: g.PilotVerdictSHA256, IssuedAt: g.Issued, SignedAt: p.SignedAt, ExpiresAt: g.Expires}, nil
}
