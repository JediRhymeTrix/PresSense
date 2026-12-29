// Predecessor-only policy, deliberately unbound to CLI, capsule role 6,
// product startup, and issuer dispatch. Uses the existing protected signer.
package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"time"
)

const predecessorPermitMode = "windows-predecessor-custody-quit-only-commitment-v1"
const predecessorPermitSubject = "windows-predecessor-custody-quit-only-commitment.json"
const predecessorPermitPredicate = repositoryURI + "/attestations/windows-predecessor-custody-quit-only-commitment/v1"

// Independent standalone predecessor workflow. Source draft is not a
// commissioned workflow and this role cannot substitute role-6 evidence.
const predecessorPermitSigner = repositoryURI + "/.github/workflows/windows-predecessor-custody-quit-only.yml@" + sourceRef

// Frozen independently reviewed signer workflow revision, not a digest of a
// future permit or child image; default remains unavailable. Private issuer
// provisioning and a predecessor-only protected-role binding are separate.
var protectedPredecessorCommitmentSignerCommit string

type predecessorPermitFileID struct {
	Volume uint64
	File   string
}

// Expected observations come from the independent protected coordinator, not
// from the signed document, the claimant, or the controller confirmation.
// Child birth and inherited aliases do not exist at prebirth approval; native
// PBR/PBC/PRD must bind them to this same nonce, issuer, epoch and cutoff.
type predecessorPermitScope struct {
	SourceCommit, SourceTree                                              string
	Nonce, ControllerImage, IssuerImage, VerifierImage, PriorDesktopImage string
	BaselineInventory, ScratchProfileDigest, ExcludedProfileDigest        string
	ApprovalArtifactDigest, OwnerRunWitnessDigest                         string
	PriorRoot, ScratchRoot, ScratchProfile, ExcludedRoot, ExcludedProfile predecessorPermitFileID
	IssuerPID, Session                                                    uint32
	IssuerCreation, Logon, OriginalCutoff                                 uint64
	WorkflowRun, KickoffRun, ApprovalEnvironment, ConsentGeneration       uint64
}

// The hosted envelope deliberately has no local plan, salt, file IDs, profile
// hashes, nonce, process/session identity, or original monotonic clock value.
type predecessorPermit struct {
	Mode, SourceCommit, SourceTree, Commitment    string
	ApprovalArtifactDigest, OwnerRunWitnessDigest string
	WorkflowRun, KickoffRun, ApprovalEnvironment  uint64
	Issued, Expires                               int64
}

const predecessorPrivatePlanSchema = "presense-predecessor-reviewed-approval-v1"
const predecessorPublicApprovalSchema = "presense-predecessor-reviewed-commitment-v1"
const predecessorCommitmentDomain = "presense/windows-predecessor-custody-quit-only/plan-commitment/v1\x00"

// Declaration order is the existing private 66a canonical leaf order. Public
// post-commitment owner/run evidence is checked independently, not hashed
// back into this leaf (which would make the approval-artifact digest cycle).
type predecessorPrivatePlanScope struct {
	SourceCommit, SourceTree                                              string
	Nonce, ControllerImage, IssuerImage, VerifierImage, PriorDesktopImage string
	BaselineInventory, ScratchProfileDigest, ExcludedProfileDigest        string
	PriorRoot, ScratchRoot, ScratchProfile, ExcludedRoot, ExcludedProfile predecessorPermitFileID
	IssuerPID, Session                                                    uint32
	IssuerCreation, Logon, OriginalCutoff, ConsentGeneration              uint64
}

type predecessorPrivatePlanLeaf struct {
	Schema string                      `json:"schema"`
	Scope  predecessorPrivatePlanScope `json:"scope"`
}

type predecessorPublicApprovalLeaf struct {
	Schema       string `json:"schema"`
	SourceCommit string `json:"source_commit"`
	SourceTree   string `json:"source_tree"`
	Commitment   string `json:"commitment"`
	Issued       int64  `json:"issued"`
	Expires      int64  `json:"expires"`
}

func predecessorCommitment(e predecessorPermitScope, salt []byte) (string, error) {
	if len(salt) != 32 || bytes.Equal(salt, make([]byte, 32)) {
		return "", denied
	}
	// Native is responsible for one fresh CSPRNG salt for each approved plan.
	// Taking arbitrary 32 bytes here does not certify source or entropy.
	leaf, err := json.Marshal(predecessorPrivatePlanLeaf{predecessorPrivatePlanSchema, predecessorPrivatePlanScope{
		SourceCommit: e.SourceCommit, SourceTree: e.SourceTree,
		Nonce: e.Nonce, ControllerImage: e.ControllerImage, IssuerImage: e.IssuerImage,
		VerifierImage: e.VerifierImage, PriorDesktopImage: e.PriorDesktopImage, BaselineInventory: e.BaselineInventory,
		ScratchProfileDigest: e.ScratchProfileDigest, ExcludedProfileDigest: e.ExcludedProfileDigest,
		PriorRoot: e.PriorRoot, ScratchRoot: e.ScratchRoot, ScratchProfile: e.ScratchProfile,
		ExcludedRoot: e.ExcludedRoot, ExcludedProfile: e.ExcludedProfile,
		IssuerPID: e.IssuerPID, Session: e.Session, IssuerCreation: e.IssuerCreation, Logon: e.Logon,
		OriginalCutoff: e.OriginalCutoff, ConsentGeneration: e.ConsentGeneration,
	}})
	if err != nil {
		return "", denied
	}
	defer clear(leaf)
	digest := sha256.New()
	_, _ = digest.Write([]byte(predecessorCommitmentDomain))
	_, _ = digest.Write(salt)
	_, _ = digest.Write(leaf)
	return hex.EncodeToString(digest.Sum(nil)), nil
}

func predecessorApprovalDigest(permit predecessorPermit) (string, error) {
	leaf, err := json.Marshal(predecessorPublicApprovalLeaf{predecessorPublicApprovalSchema,
		permit.SourceCommit, permit.SourceTree, permit.Commitment, permit.Issued, permit.Expires})
	if err != nil {
		return "", denied
	}
	sum := sha256.Sum256(leaf)
	return hex.EncodeToString(sum[:]), nil
}

// No conversion into the disposable writer/installer or enrollment proof.
type verifiedPredecessorPermit struct {
	permit    predecessorPermit
	statement receipt
}

func readPredecessorPermit(raw []byte, e predecessorPermitScope, salt []byte) (predecessorPermit, error) {
	var g predecessorPermit
	if len(raw) == 0 || len(raw) > 4096 || json.Unmarshal(raw, &g) != nil {
		return predecessorPermit{}, denied
	}
	canonical, err := json.Marshal(g)
	if err != nil || !bytes.Equal(canonical, raw) || g.Mode != predecessorPermitMode ||
		g.SourceCommit != e.SourceCommit || g.SourceTree != e.SourceTree ||
		g.ApprovalArtifactDigest != e.ApprovalArtifactDigest || g.OwnerRunWitnessDigest != e.OwnerRunWitnessDigest ||
		g.WorkflowRun != e.WorkflowRun || g.KickoffRun != e.KickoffRun || g.ApprovalEnvironment != e.ApprovalEnvironment ||
		g.Issued <= 0 || g.Expires <= g.Issued || g.Expires-g.Issued > 900 ||
		!validPredecessorScope(e) {
		return predecessorPermit{}, denied
	}
	commitment, err := predecessorCommitment(e, salt)
	if err != nil || commitment != g.Commitment {
		return predecessorPermit{}, denied
	}
	digest, err := predecessorApprovalDigest(g)
	if err != nil || digest != g.ApprovalArtifactDigest {
		return predecessorPermit{}, denied
	}
	return g, nil
}

func validPredecessorScope(e predecessorPermitScope) bool {
	if !nonzeroDisposableHex(e.SourceCommit, 40) || !nonzeroDisposableHex(e.SourceTree, 40) ||
		e.IssuerPID == 0 || e.Session == 0 || e.IssuerCreation == 0 || e.Logon == 0 ||
		e.OriginalCutoff == 0 || e.WorkflowRun == 0 || e.KickoffRun == 0 ||
		e.WorkflowRun == e.KickoffRun || e.ApprovalEnvironment == 0 || e.ConsentGeneration == 0 {
		return false
	}
	for _, h := range []string{e.Nonce, e.ControllerImage, e.IssuerImage, e.VerifierImage, e.PriorDesktopImage,
		e.BaselineInventory, e.ScratchProfileDigest, e.ExcludedProfileDigest, e.ApprovalArtifactDigest, e.OwnerRunWitnessDigest} {
		if !nonzeroDisposableHex(h, 64) {
			return false
		}
	}
	images := map[string]bool{}
	for _, h := range []string{e.ControllerImage, e.IssuerImage, e.VerifierImage, e.PriorDesktopImage} {
		if images[h] {
			return false
		}
		images[h] = true
	}
	ids := map[predecessorPermitFileID]bool{}
	for _, id := range []predecessorPermitFileID{e.PriorRoot, e.ScratchRoot, e.ScratchProfile, e.ExcludedRoot, e.ExcludedProfile} {
		if id.Volume == 0 || !nonzeroDisposableHex(id.File, 32) || ids[id] {
			return false
		}
		ids[id] = true
	}
	return e.ScratchRoot.Volume == e.ScratchProfile.Volume && e.ExcludedRoot.Volume == e.ExcludedProfile.Volume
}

// Verify exact protected evidence under the existing attestation roots, while
// the native owner separately retains its original monotonic cutoff/lease.
// A UTC grant can shorten this deadline, never extend or renew it.
func verifyPredecessorPermit(ctx context.Context, raw, bundle []byte, expected predecessorPermitScope,
	salt []byte, clock func() time.Time, nativeDeadline time.Time) (verifiedPredecessorPermit, error) {
	pin := protectedPredecessorCommitmentSignerCommit
	if !nonzeroDisposableHex(pin, 40) || clock == nil || nativeDeadline.IsZero() ||
		len(bundle) == 0 || len(bundle) > maxRequest {
		return verifiedPredecessorPermit{}, denied
	}
	permit, err := readPredecessorPermit(raw, expected, salt)
	now := clock()
	if err != nil || ctx.Err() != nil || !now.Before(nativeDeadline) ||
		now.Unix() < permit.Issued || now.Unix() >= permit.Expires {
		return verifiedPredecessorPermit{}, denied
	}
	cutoff := time.Unix(permit.Expires, 0)
	if nativeDeadline.Before(cutoff) {
		cutoff = nativeDeadline
	}
	ctx, cancel := context.WithDeadline(ctx, cutoff)
	defer cancel()
	sum := sha256.Sum256(raw)
	want := hex.EncodeToString(sum[:])
	proof, err := authenticateRole(ctx, request{1, predecessorPermitSubject, want, pin, bundle},
		predecessorPermitSigner, predecessorPermitPredicate, time.Time{})
	after := clock()
	if err != nil || ctx.Err() != nil || after.Before(now) || !after.Before(cutoff) ||
		proof.Protocol != 1 || proof.Subject != predecessorPermitSubject || proof.SHA256 != want ||
		proof.SourceCommit != pin || proof.RepositoryID != repositoryID ||
		proof.SignedAt < permit.Issued || proof.SignedAt > after.Unix() || proof.SignedAt >= permit.Expires {
		return verifiedPredecessorPermit{}, denied
	}
	return verifiedPredecessorPermit{permit, proof}, nil
}
