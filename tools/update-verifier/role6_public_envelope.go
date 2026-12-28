package main

import (
	"bytes"
	"encoding/json"
	"strconv"
	"time"
)

const role6PublicEnvelopeMode = "windows-disposable-qualification-v2"
const maxRole6PublicEnvelope = 2048

// The public role-6 envelope contains only release-source facts, opaque digests,
// GitHub identities and a bounded approved UTC window. It is not authorization.
// Native scope, process/file identities, salt and monotonic lease remain local.
type role6PublicEnvelopeV2 struct {
	Mode, SourceCommit, SourceTree, Role6Commitment string
	RepositoryID, WorkflowID, WorkflowRun           uint64
	KickoffWorkflowID, KickoffRun                   uint64
	ApprovalEnvironment                             uint64
	ApprovalArtifactDigest, OwnerRunWitnessDigest   string
	Issued, Expires                                 int64
}

// expected must come from independently verified workflow, owner approval and
// native commitment observations, never from parsing raw or its metadata.
func readRole6PublicEnvelope(raw []byte, expected role6PublicEnvelopeV2, now time.Time) (role6PublicEnvelopeV2, error) {
	var got, no role6PublicEnvelopeV2
	if len(raw) == 0 || len(raw) > maxRole6PublicEnvelope || json.Unmarshal(raw, &got) != nil {
		return no, denied
	}
	canonical, err := json.Marshal(got)
	// Exact canonical bytes reject extra, duplicate, missing, case-insensitive,
	// reordered, and noncanonical representations without an extensible map.
	if err != nil || !bytes.Equal(canonical, raw) || got != expected || got.Mode != role6PublicEnvelopeMode ||
		strconv.FormatUint(got.RepositoryID, 10) != repositoryID ||
		got.WorkflowID == 0 || got.KickoffWorkflowID == 0 || got.WorkflowID == got.KickoffWorkflowID ||
		got.WorkflowRun == 0 || got.KickoffRun == 0 || got.WorkflowRun == got.KickoffRun || got.ApprovalEnvironment == 0 ||
		got.Issued <= 0 || got.Expires <= got.Issued || got.Expires-got.Issued > 900 ||
		now.IsZero() || now.Unix() < got.Issued || now.Unix() >= got.Expires ||
		!nonzeroDisposableHex(got.SourceCommit, 40) || !nonzeroDisposableHex(got.SourceTree, 40) ||
		!nonzeroDisposableHex(got.Role6Commitment, 64) || !nonzeroDisposableHex(got.ApprovalArtifactDigest, 64) ||
		!nonzeroDisposableHex(got.OwnerRunWitnessDigest, 64) {
		return no, denied
	}
	return got, nil
}
