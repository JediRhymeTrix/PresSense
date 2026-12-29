package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"strings"
	"testing"
	"time"

	in_toto "github.com/in-toto/attestation/go/v1"
	"github.com/sigstore/sigstore-go/pkg/fulcio/certificate"
	"github.com/sigstore/sigstore-go/pkg/verify"
)

type predecessorNeverRead struct{ t *testing.T }

func (r predecessorNeverRead) Read([]byte) (int, error) {
	r.t.Fatal("uncommissioned predecessor verifier read input")
	return 0, denied
}

func TestPredecessorCommandFormatAndFinalFence(t *testing.T) {
	start := time.Now()
	wall := func() time.Time { return start }
	tick := uint64(100)
	ticks := func() uint64 { return tick }
	scope, salt, permit := predecessorFixture(t, start.Unix())
	scope.OriginalCutoff = 4100
	var err error
	permit.Commitment, err = predecessorCommitment(scope, salt)
	if err != nil {
		t.Fatal(err)
	}
	permit.ApprovalArtifactDigest, err = predecessorApprovalDigest(permit)
	if err != nil {
		t.Fatal(err)
	}
	scope.ApprovalArtifactDigest = permit.ApprovalArtifactDigest
	grant, err := json.Marshal(permit)
	if err != nil {
		t.Fatal(err)
	}
	digest := sha256.Sum256(grant)
	encode := func(c predecessorPermitCommand) []byte {
		raw, err := json.Marshal(c)
		if err != nil {
			t.Fatal(err)
		}
		return raw
	}
	cmd := predecessorPermitCommand{predecessorPermitMode, scope, salt, grant, []byte("test only")}
	var out bytes.Buffer
	calls := 0
	stale := false
	mock := func(_ context.Context, b, bundle []byte, got predecessorPermitScope, gotSalt []byte, _ func() time.Time, deadline time.Time) (verifiedPredecessorPermit, error) {
		calls++
		if got != scope || !bytes.Equal(gotSalt, salt) || !bytes.Equal(b, grant) || !bytes.Equal(bundle, cmd.Bundle) || !deadline.Equal(start.Add(4*time.Second)) {
			t.Fatal("verified transport changed exact scope/bytes or extended the original cutoff")
		}
		if stale {
			tick = scope.OriginalCutoff
		}
		return verifiedPredecessorPermit{permit, receipt{1, predecessorPermitSubject, hex.EncodeToString(digest[:]), protectedPredecessorCommitmentSignerCommit, repositoryID, start.Unix()}}, nil
	}
	run := func(in io.Reader) error {
		return serveProtectedPredecessorPermit(context.Background(), in, &out, start.Add(8*time.Second), wall, ticks, mock)
	}
	before := protectedPredecessorCommitmentSignerCommit
	defer func() { protectedPredecessorCommitmentSignerCommit = before }()
	protectedPredecessorCommitmentSignerCommit = ""
	if run(predecessorNeverRead{t}) == nil || calls != 0 || out.Len() != 0 {
		t.Fatal("unprovisioned command produced a fixture receipt")
	}
	protectedPredecessorCommitmentSignerCommit = strings.Repeat("a", 40)
	raw := encode(cmd)
	for _, data := range [][]byte{
		[]byte("{}"), append([]byte("{\"operation\":\"other\","), raw[1:]...),
		append(append([]byte(nil), raw...), '\n'), append(append([]byte(nil), raw...), raw...),
		bytes.Repeat([]byte("X"), maxRequest+1),
		encode(predecessorPermitCommand{disposableCapsuleOperation, scope, salt, grant, cmd.Bundle}),
		encode(predecessorPermitCommand{"windows-predecessor-custody-quit-only-v1", scope, salt, grant, cmd.Bundle}),
		encode(predecessorPermitCommand{predecessorPermitMode, scope, nil, grant, cmd.Bundle}),
		encode(predecessorPermitCommand{predecessorPermitMode, scope, bytes.Repeat([]byte{0x74}, 32), grant, cmd.Bundle}),
	} {
		if run(bytes.NewReader(data)) == nil || calls != 0 || out.Len() != 0 {
			t.Fatal("noncanonical or cross-role request reached verification")
		}
	}
	stale = true
	if run(bytes.NewReader(raw)) == nil || calls != 1 || out.Len() != 0 {
		t.Fatal("verifier result passed after native expiry")
	}
	tick, stale = 100, false
	if err := run(bytes.NewReader(raw)); err != nil || calls != 2 {
		t.Fatalf("exact non-network fixture did not finish: %v", err)
	}
	want, err := json.Marshal(predecessorPermitResponse{predecessorPermitMode, hex.EncodeToString(digest[:]), protectedPredecessorCommitmentSignerCommit, permit.Expires})
	if err != nil || !bytes.Equal(out.Bytes(), append(want, '\n')) {
		t.Fatal("retirement verifier receipt framing drift")
	}
}

// Synthetic authenticated-result metadata only; this does not sign, verify
// fresh provenance, load trust data, make requests, or authorize a native run.
func TestPredecessorPolicyRejectsRoleSixSignerAndReusableCaller(t *testing.T) {
	const p = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
	const h = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
	req := request{Protocol: 1, Subject: predecessorPermitSubject, SHA256: h, SourceCommit: p}
	now := time.Now()
	makeResult := func(role, caller, predicate string) *verify.VerificationResult {
		return &verify.VerificationResult{
			VerifiedIdentity: &verify.CertificateIdentity{},
			Statement: &in_toto.Statement{PredicateType: predicate, Subject: []*in_toto.ResourceDescriptor{
				{Name: predecessorPermitSubject, Digest: map[string]string{"sha256": h}},
			}},
			Signature: &verify.SignatureVerificationResult{Certificate: &certificate.Summary{
				SubjectAlternativeName: role, Extensions: certificate.Extensions{
					Issuer: issuer, BuildSignerURI: role, BuildSignerDigest: p, BuildTrigger: "workflow_dispatch",
					RunnerEnvironment: "github-hosted", SourceRepositoryURI: repositoryURI,
					SourceRepositoryIdentifier: repositoryID, SourceRepositoryRef: sourceRef, SourceRepositoryDigest: p,
					BuildConfigURI: caller, BuildConfigDigest: p,
				},
			}},
			VerifiedTimestamps: []verify.TimestampVerificationResult{{Timestamp: now}},
		}
	}
	if predecessorPermitSigner == disposableCapsuleSigner || !isStandaloneRole(predecessorPermitSigner) {
		t.Fatal("role-specific exact standalone signer absent")
	}
	if _, err := narrowRole(req, makeResult(predecessorPermitSigner, predecessorPermitSigner, predecessorPermitPredicate),
		now, predecessorPermitSigner, predecessorPermitPredicate); err != nil {
		t.Fatal("exact metadata shape rejected")
	}
	for _, result := range []*verify.VerificationResult{
		makeResult(disposableCapsuleSigner, disposableCapsuleSigner, predecessorPermitPredicate),
		makeResult(predecessorPermitSigner, disposableCapsuleSigner, predecessorPermitPredicate),
		makeResult(predecessorPermitSigner, predecessorPermitSigner, disposableCapsulePredicate),
		makeResult(predecessorPermitSigner, predecessorPermitSigner, repositoryURI+"/attestations/windows-predecessor-custody-quit-only/v1"),
	} {
		if _, err := narrowRole(req, result, now, predecessorPermitSigner, predecessorPermitPredicate); err == nil {
			t.Fatal("cross-role or reusable-caller identity passed")
		}
	}
}
