package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strings"
	"time"
)

const disposableCapsuleSubject = "windows-disposable-qualification.json"
const disposableCapsuleSigner = repositoryURI + "/.github/workflows/windows-disposable-qualification.yml@" + sourceRef
const disposableCapsulePredicate = repositoryURI + "/attestations/windows-disposable-qualification/v1"

// Only a reviewed frozen link can provision this pin. This operation has no
// CLI/manifest fallback and a default empty image cannot authenticate a grant.
var protectedDisposableCapsuleCommit string

type disposableNativeFileID struct {
	Volume uint64
	File   string
}

type disposableCapsuleScope struct {
	SourceCommit, SourceTree, Challenge, Catalog, Profile, Launcher, InstallationExclusion string
	ApprovalArtifactDigest, OwnerRunWitnessDigest                                          string
	Root, Previous, Candidate, ProfileRecord                                               disposableNativeFileID
	Installation, ApprovedRelease, PreviousSlot, NextSlot                                  string
	OriginalCutoff, Creation, ConsentGeneration                                            uint64
	PID, Session                                                                           uint32
	WorkflowRun, KickoffRun, ApprovalEnvironment                                           uint64
}

type disposableCapsule struct {
	Mode            string
	Scope           disposableCapsuleScope
	Issued, Expires int64
}

type verifiedDisposableCapsule struct {
	grant     disposableCapsule
	statement receipt
}

func nonzeroDisposableHex(value string, n int) bool {
	if len(value) != n || value == strings.Repeat("0", n) {
		return false
	}
	b, err := hex.DecodeString(value)
	return err == nil && hex.EncodeToString(b) == value
}

func readDisposableCapsule(raw []byte, expected disposableCapsuleScope) (disposableCapsule, error) {
	var g disposableCapsule
	if len(raw) == 0 || len(raw) > 4096 || json.Unmarshal(raw, &g) != nil {
		return g, denied
	}
	canonical, err := json.Marshal(g)
	e := g.Scope
	if err != nil || !bytes.Equal(canonical, raw) || g.Mode != "windows-disposable-qualification-v1" ||
		e != expected || g.Issued <= 0 || g.Expires <= g.Issued || g.Expires-g.Issued > 900 ||
		!nonzeroDisposableHex(e.SourceCommit, 40) || !nonzeroDisposableHex(e.SourceTree, 40) ||
		e.OriginalCutoff == 0 || e.Creation == 0 || e.ConsentGeneration == 0 || e.PID == 0 || e.Session == 0 ||
		e.WorkflowRun == 0 || e.KickoffRun == 0 || e.WorkflowRun == e.KickoffRun || e.ApprovalEnvironment == 0 {
		return g, denied
	}
	for _, hash := range []string{e.Challenge, e.Catalog, e.Profile, e.Launcher, e.InstallationExclusion, e.ApprovalArtifactDigest,
		e.OwnerRunWitnessDigest, e.Installation, e.ApprovedRelease, e.PreviousSlot, e.NextSlot} {
		if !nonzeroDisposableHex(hash, 64) {
			return g, denied
		}
	}
	if e.PreviousSlot == e.NextSlot {
		return g, denied
	}
	seen := map[string]bool{}
	for _, id := range []disposableNativeFileID{e.Root, e.Previous, e.Candidate, e.ProfileRecord} {
		if id.Volume == 0 || id.Volume != e.Root.Volume || !nonzeroDisposableHex(id.File, 32) || seen[id.File] {
			return g, denied
		}
		seen[id.File] = true
	}
	return g, nil
}

// Expected comes only from the protected broker's independently observed
// sole-owner approval/run and retained scratch identities. The signed statement
// authenticates those facts together; it never grants production enrollment.
// A native broker must still revalidate its actual writer lease and original
// monotonic deadline at the effect; the UTC grant may not renew either.
func verifyDisposableCapsule(ctx context.Context, raw, bundle []byte, expected disposableCapsuleScope,
	clock func() time.Time, deadline time.Time) (verifiedDisposableCapsule, error) {
	var no verifiedDisposableCapsule
	pin := protectedDisposableCapsuleCommit
	if !nonzeroDisposableHex(pin, 40) || clock == nil || deadline.IsZero() || len(bundle) == 0 || len(bundle) > maxRequest {
		return no, denied
	}
	grant, err := readDisposableCapsule(raw, expected)
	now := clock()
	if err != nil || !now.Before(deadline) || now.Unix() < grant.Issued || now.Unix() >= grant.Expires {
		return no, denied
	}
	cutoff := time.Unix(grant.Expires, 0)
	if deadline.Before(cutoff) {
		cutoff = deadline
	}
	ctx, cancel := context.WithDeadline(ctx, cutoff)
	defer cancel()
	sum := sha256.Sum256(raw)
	digest := hex.EncodeToString(sum[:])
	proof, err := authenticateRole(ctx, request{1, disposableCapsuleSubject, digest, pin, bundle},
		disposableCapsuleSigner, disposableCapsulePredicate, time.Time{})
	after := clock()
	if err != nil || ctx.Err() != nil || after.Before(now) || !after.Before(cutoff) ||
		proof.Protocol != 1 || proof.Subject != disposableCapsuleSubject || proof.SHA256 != digest ||
		proof.SourceCommit != pin || proof.RepositoryID != repositoryID ||
		proof.SignedAt < grant.Issued || proof.SignedAt > after.Unix() || proof.SignedAt >= grant.Expires {
		return no, denied
	}
	return verifiedDisposableCapsule{grant, proof}, nil
}
