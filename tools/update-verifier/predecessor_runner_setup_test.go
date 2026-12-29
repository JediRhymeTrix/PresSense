package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

func setupFixture(t *testing.T, issued, expires int64) (runnerSetupExpected, []byte, runnerSetupEnvelope, []byte) {
	t.Helper()
	h := func(c string) string { return strings.Repeat(c, 64) }
	s := runnerSetupScope{
		strings.Repeat("1", 40), strings.Repeat("2", 40),
		h("3"), h("4"), h("5"), h("6"), h("7"), h("8"), h("9"), h("a"), 4100,
	}
	salt := make([]byte, 32)
	for i := range salt {
		salt[i] = byte(i)
	}
	commitment, err := runnerSetupCommitment(s, salt)
	if err != nil {
		t.Fatal(err)
	}
	g := runnerSetupEnvelope{runnerSetupMode, s.SourceCommit, s.SourceTree, commitment,
		"", h("b"), 9, 8, 7, issued, expires}
	g.ApprovalArtifactDigest, err = runnerSetupApprovalDigest(g)
	if err != nil {
		t.Fatal(err)
	}
	e := runnerSetupExpected{s, g.ApprovalArtifactDigest, g.OwnerRunWitnessDigest, 9, 8, 7}
	raw, err := json.Marshal(g)
	if err != nil {
		t.Fatal(err)
	}
	return e, salt, g, raw
}

func TestRunnerSetupCanonicalPrivacyAndIndependentScope(t *testing.T) {
	e, salt, g, raw := setupFixture(t, 123, 140)
	if g.Commitment != "6de9d9e49f446388daf55568d7ac4f05ab4cf8f50932e3c8257e38ec9987177b" ||
		g.ApprovalArtifactDigest != "35b1ac7d52758ddf3a42a5a66ea989ef7ff545ca918a4b3203cde3f4bab53633" {
		t.Fatal("cross-language canonical contract drift")
	}
	if _, err := readRunnerSetupEnvelope(raw, e, salt); err != nil {
		t.Fatal(err)
	}
	for _, forbidden := range []string{"OriginalCutoff", "Attempt", "Reservation", "Image", "SetupSHA256", "Salt",
		e.Scope.Attempt, e.Scope.Reservation, e.Scope.SupervisorImage, e.Scope.SetupSHA256} {
		if bytes.Contains(raw, []byte(forbidden)) {
			t.Fatal("private data in public envelope")
		}
	}
	for _, change := range []func(*runnerSetupExpected){
		func(x *runnerSetupExpected) { x.Scope.SupervisorImage = strings.Repeat("f", 64) },
		func(x *runnerSetupExpected) { x.Scope.Attempt = strings.Repeat("f", 64) },
		func(x *runnerSetupExpected) { x.Scope.Reservation = strings.Repeat("f", 64) },
		func(x *runnerSetupExpected) { x.Scope.SetupSHA256 = strings.Repeat("f", 64) },
		func(x *runnerSetupExpected) { x.Scope.ApprovedAssetSHA256 = strings.Repeat("f", 64) },
		func(x *runnerSetupExpected) { x.Scope.OriginalCutoff++ },
		func(x *runnerSetupExpected) { x.KickoffRun++ },
		func(x *runnerSetupExpected) { x.OwnerRunWitnessDigest = strings.Repeat("f", 64) },
	} {
		moved := e
		change(&moved)
		if _, err := readRunnerSetupEnvelope(raw, moved, salt); err == nil {
			t.Fatal("changed protected attempt accepted")
		}
	}
	for _, wrong := range [][]byte{nil, make([]byte, 32), bytes.Repeat([]byte("x"), 32)} {
		if _, err := readRunnerSetupEnvelope(raw, e, wrong); err == nil {
			t.Fatal("missing or wrong local salt accepted")
		}
	}
	for _, malformed := range [][]byte{append(append([]byte(nil), raw...), '\n'), append([]byte("{\"Mode\":\"wrong\","), raw[1:]...),
		bytes.Replace(raw, []byte(runnerSetupMode), []byte(predecessorPermitMode), 1),
		bytes.Replace(raw, []byte(runnerSetupMode), []byte(disposableCapsuleOperation), 1)} {
		if _, err := readRunnerSetupEnvelope(malformed, e, salt); err == nil {
			t.Fatal("noncanonical or wrong purpose accepted")
		}
	}
}

func TestRunnerSetupDefaultDenyAndExactDeadline(t *testing.T) {
	now := time.Now()
	e, salt, g, raw := setupFixture(t, now.Unix(), now.Unix()+10)
	before := protectedPredecessorRunnerSetupSignerCommit
	defer func() { protectedPredecessorRunnerSetupSignerCommit = before }()
	protectedPredecessorRunnerSetupSignerCommit = ""
	tick := uint64(100)
	clock := func() time.Time { return now }
	ticks := func() uint64 { return tick }
	deadline := now.Add(8 * time.Second)
	calls := 0
	if _, err := verifyRunnerSetup(context.Background(), raw, []byte("unused"), e, salt, clock, ticks, deadline); err == nil {
		t.Fatal("default empty setup pin accepted")
	}
	pin := strings.Repeat("d", 40)
	stale := false
	signerWrong := false
	mock := func(ctx context.Context, r request, signer, predicate string, _ time.Time) (receipt, error) {
		calls++
		sum := sha256.Sum256(raw)
		cutoff, _ := ctx.Deadline()
		if signer != runnerSetupSigner || predicate != runnerSetupPredicate || !isStandaloneRole(signer) ||
			signer == predecessorPermitSigner || signer == disposableCapsuleSigner ||
			r.Subject != runnerSetupSubject || r.SHA256 != hex.EncodeToString(sum[:]) || r.SourceCommit != pin ||
			!bytes.Equal(r.Bundle, []byte("test proof")) || !cutoff.Equal(now.Add(4*time.Second)) {
			t.Fatal("SDK request lost role, sent non-public bytes, or extended original deadline")
		}
		if stale {
			tick = e.Scope.OriginalCutoff
		}
		proof := receipt{1, r.Subject, r.SHA256, pin, repositoryID, g.Issued}
		if signerWrong {
			proof.Subject = predecessorPermitSubject
		}
		return proof, nil
	}
	run := func(pin string) (verifiedRunnerSetup, error) {
		return verifyRunnerSetupWith(context.Background(), raw, []byte("test proof"), e, salt, clock, ticks, deadline, pin, mock)
	}
	if _, err := run(""); err == nil || calls != 0 {
		t.Fatal("uncommissioned issuer reached SDK")
	}
	got, err := run(pin)
	if err != nil || calls != 1 || got.expires != g.Expires {
		t.Fatal("synthetic exact setup evidence denied")
	}
	signerWrong = true
	if _, err := run(pin); err == nil || calls != 2 {
		t.Fatal("predecessor-only proof accepted for setup")
	}
	signerWrong = false
	stale = true
	if _, err := run(pin); err == nil || calls != 3 {
		t.Fatal("verification completed at native cutoff")
	}
}
