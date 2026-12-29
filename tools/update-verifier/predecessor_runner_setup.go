package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"time"
)

const runnerSetupMode = "windows-predecessor-runner-setup-only-v1"
const runnerSetupSubject = "windows-predecessor-runner-setup-only-commitment.json"
const runnerSetupPredicate = repositoryURI + "/attestations/windows-predecessor-runner-setup-only-commitment/v1"
const runnerSetupSigner = repositoryURI + "/.github/workflows/windows-predecessor-runner-setup-only.yml@" + sourceRef
const runnerSetupPrivateSchema = "presense-predecessor-runner-setup-plan-v1"
const runnerSetupApprovalSchema = "presense-predecessor-runner-setup-reviewed-commitment-v1"
const runnerSetupDomain = "presense/windows-predecessor-runner-setup-only/plan-commitment/v1\x00"

// No production/default config, runtime setter, role 6 or role 7 pin can
// populate this independent, uncommissioned workflow revision.
var protectedPredecessorRunnerSetupSignerCommit string

// Ordered native private canonical scope. Attempt is a fresh local CSPRNG ID
// and Reservation is the original held predecessor nonce, not a new lease.
// This type, including OriginalCutoff, is never marshaled to hosted evidence.
type runnerSetupScope struct {
	SourceCommit, SourceTree                                     string
	Attempt, Reservation                                         string
	SupervisorImage, ControllerImage, IssuerImage, VerifierImage string
	ApprovedAssetSHA256, SetupSHA256                             string
	OriginalCutoff                                               uint64
}

type runnerSetupPlan struct {
	Schema string           `json:"schema"`
	Scope  runnerSetupScope `json:"scope"`
}

// Authority is separately measured/verified by the protected local runner;
// the approval fields must never be filled by copying an incoming envelope.
type runnerSetupExpected struct {
	Scope                                         runnerSetupScope
	ApprovalArtifactDigest, OwnerRunWitnessDigest string
	WorkflowRun, KickoffRun, ApprovalEnvironment  uint64
}

type runnerSetupEnvelope struct {
	Mode, SourceCommit, SourceTree, Commitment    string
	ApprovalArtifactDigest, OwnerRunWitnessDigest string
	WorkflowRun, KickoffRun, ApprovalEnvironment  uint64
	Issued, Expires                               int64
}

type runnerSetupApproval struct {
	Schema       string `json:"schema"`
	SourceCommit string `json:"source_commit"`
	SourceTree   string `json:"source_tree"`
	Commitment   string `json:"commitment"`
	Issued       int64  `json:"issued"`
	Expires      int64  `json:"expires"`
}

func runnerSetupCommitment(scope runnerSetupScope, salt []byte) (string, error) {
	if len(salt) != 32 || bytes.Equal(salt, make([]byte, 32)) || scope.OriginalCutoff == 0 ||
		!nonzeroDisposableHex(scope.SourceCommit, 40) || !nonzeroDisposableHex(scope.SourceTree, 40) ||
		scope.Attempt == scope.Reservation {
		return "", denied
	}
	for _, h := range []string{scope.Attempt, scope.Reservation, scope.ApprovedAssetSHA256, scope.SetupSHA256} {
		if !nonzeroDisposableHex(h, 64) {
			return "", denied
		}
	}
	images := make(map[string]bool, 4)
	for _, h := range []string{scope.SupervisorImage, scope.ControllerImage, scope.IssuerImage, scope.VerifierImage} {
		if !nonzeroDisposableHex(h, 64) || images[h] {
			return "", denied
		}
		images[h] = true
	}
	leaf, err := json.Marshal(runnerSetupPlan{runnerSetupPrivateSchema, scope})
	if err != nil {
		return "", denied
	}
	defer clear(leaf)
	h := sha256.New()
	_, _ = h.Write([]byte(runnerSetupDomain))
	_, _ = h.Write(salt)
	_, _ = h.Write(leaf)
	return hex.EncodeToString(h.Sum(nil)), nil
}

func runnerSetupApprovalDigest(g runnerSetupEnvelope) (string, error) {
	leaf, err := json.Marshal(runnerSetupApproval{
		runnerSetupApprovalSchema, g.SourceCommit, g.SourceTree, g.Commitment, g.Issued, g.Expires,
	})
	if err != nil {
		return "", denied
	}
	sum := sha256.Sum256(leaf)
	return hex.EncodeToString(sum[:]), nil
}

func readRunnerSetupEnvelope(raw []byte, e runnerSetupExpected, salt []byte) (runnerSetupEnvelope, error) {
	var g runnerSetupEnvelope
	if len(raw) == 0 || len(raw) > 4096 || json.Unmarshal(raw, &g) != nil {
		return runnerSetupEnvelope{}, denied
	}
	canonical, err := json.Marshal(g)
	if err != nil || !bytes.Equal(canonical, raw) || g.Mode != runnerSetupMode ||
		g.SourceCommit != e.Scope.SourceCommit || g.SourceTree != e.Scope.SourceTree ||
		g.ApprovalArtifactDigest != e.ApprovalArtifactDigest || !nonzeroDisposableHex(g.ApprovalArtifactDigest, 64) ||
		g.OwnerRunWitnessDigest != e.OwnerRunWitnessDigest || !nonzeroDisposableHex(g.OwnerRunWitnessDigest, 64) ||
		g.WorkflowRun != e.WorkflowRun || g.KickoffRun != e.KickoffRun || g.ApprovalEnvironment != e.ApprovalEnvironment ||
		g.WorkflowRun == 0 || g.KickoffRun == 0 || g.WorkflowRun == g.KickoffRun || g.ApprovalEnvironment == 0 ||
		g.Issued <= 0 || g.Expires <= g.Issued || g.Expires-g.Issued > 900 {
		return runnerSetupEnvelope{}, denied
	}
	commitment, err := runnerSetupCommitment(e.Scope, salt)
	if err != nil || commitment != g.Commitment {
		return runnerSetupEnvelope{}, denied
	}
	approved, err := runnerSetupApprovalDigest(g)
	if err != nil || approved != g.ApprovalArtifactDigest {
		return runnerSetupEnvelope{}, denied
	}
	return g, nil
}

// Setup evidence only; deliberately incompatible with verifiedPredecessorPermit,
// a writer reservation, or any installed/qualification permission. The native
// owner must independently guard its later one-shot setup decision and handles.
type verifiedRunnerSetup struct {
	publicCommitmentSHA256, workflowCommit string
	expires                                int64
}

type runnerSetupVerifyRole func(context.Context, request, string, string, time.Time) (receipt, error)

func verifyRunnerSetup(ctx context.Context, raw, bundle []byte, e runnerSetupExpected, salt []byte,
	clock func() time.Time, ticks func() uint64, wrapperDeadline time.Time) (verifiedRunnerSetup, error) {
	return verifyRunnerSetupWith(ctx, raw, bundle, e, salt, clock, ticks, wrapperDeadline,
		protectedPredecessorRunnerSetupSignerCommit, authenticateRole)
}

func verifyRunnerSetupWith(ctx context.Context, raw, bundle []byte, e runnerSetupExpected, salt []byte,
	clock func() time.Time, ticks func() uint64, wrapperDeadline time.Time,
	pin string, authenticate runnerSetupVerifyRole) (verifiedRunnerSetup, error) {
	if !nonzeroDisposableHex(pin, 40) || clock == nil || ticks == nil || authenticate == nil ||
		wrapperDeadline.IsZero() || len(bundle) == 0 || len(bundle) > maxRequest || ctx.Err() != nil {
		return verifiedRunnerSetup{}, denied
	}
	start, firstTick := clock(), ticks()
	if firstTick == 0 || firstTick >= e.Scope.OriginalCutoff || !start.Before(wrapperDeadline) {
		return verifiedRunnerSetup{}, denied
	}
	g, err := readRunnerSetupEnvelope(raw, e, salt)
	if err != nil || start.Unix() < g.Issued || start.Unix() >= g.Expires {
		return verifiedRunnerSetup{}, denied
	}
	cutoff := start.Add(12 * time.Second)
	for _, candidate := range []time.Time{wrapperDeadline, time.Unix(g.Expires, 0)} {
		if candidate.Before(cutoff) {
			cutoff = candidate
		}
	}
	if remaining := e.Scope.OriginalCutoff - firstTick; remaining < 12_000 {
		if candidate := start.Add(time.Duration(remaining) * time.Millisecond); candidate.Before(cutoff) {
			cutoff = candidate
		}
	}
	ctx, cancel := context.WithDeadline(ctx, cutoff)
	defer cancel()
	current := func() (time.Time, bool) {
		now, tick := clock(), ticks()
		return now, ctx.Err() == nil && !now.Before(start) && now.Before(cutoff) &&
			tick >= firstTick && tick < e.Scope.OriginalCutoff
	}
	if _, ok := current(); !ok {
		return verifiedRunnerSetup{}, denied
	}
	sum := sha256.Sum256(raw)
	want := hex.EncodeToString(sum[:])
	// Neither the private leaf, salt, nor e is passed to SDK verification.
	proof, err := authenticate(ctx, request{1, runnerSetupSubject, want, pin, bundle},
		runnerSetupSigner, runnerSetupPredicate, time.Time{})
	after, ok := current()
	if err != nil || !ok || proof.Protocol != 1 || proof.Subject != runnerSetupSubject ||
		proof.SHA256 != want || proof.SourceCommit != pin || proof.RepositoryID != repositoryID ||
		proof.SignedAt < g.Issued || proof.SignedAt > after.Unix() || proof.SignedAt >= g.Expires {
		return verifiedRunnerSetup{}, denied
	}
	return verifiedRunnerSetup{want, pin, g.Expires}, nil
}
