package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"
)

func predecessorFixture(t *testing.T, issued int64) (predecessorPermitScope, []byte, predecessorPermit) {
	t.Helper()
	h := func(c string) string { return strings.Repeat(c, 64) }
	file := func(c string) predecessorPermitFileID { return predecessorPermitFileID{1, strings.Repeat(c, 32)} }
	scope := predecessorPermitScope{
		SourceCommit: strings.Repeat("a", 40), SourceTree: strings.Repeat("b", 40),
		Nonce: h("1"), ControllerImage: h("2"), IssuerImage: h("3"), VerifierImage: h("4"), PriorDesktopImage: h("5"),
		BaselineInventory: h("6"), ScratchProfileDigest: h("7"), ExcludedProfileDigest: h("8"),
		ApprovalArtifactDigest: h("9"), OwnerRunWitnessDigest: h("a"),
		PriorRoot: file("1"), ScratchRoot: file("2"), ScratchProfile: file("3"), ExcludedRoot: file("4"), ExcludedProfile: file("5"),
		IssuerPID: 1, Session: 1, IssuerCreation: 1, Logon: 1, OriginalCutoff: 1,
		WorkflowRun: 1, KickoffRun: 2, ApprovalEnvironment: 3, ConsentGeneration: 4,
	}
	salt := bytes.Repeat([]byte{0x75}, 32)
	commitment, err := predecessorCommitment(scope, salt)
	if err != nil {
		t.Fatal(err)
	}
	valid := predecessorPermit{
		Mode: predecessorPermitMode, SourceCommit: scope.SourceCommit, SourceTree: scope.SourceTree,
		Commitment: commitment, OwnerRunWitnessDigest: scope.OwnerRunWitnessDigest,
		WorkflowRun: scope.WorkflowRun, KickoffRun: scope.KickoffRun, ApprovalEnvironment: scope.ApprovalEnvironment,
		Issued: issued, Expires: issued + 10,
	}
	valid.ApprovalArtifactDigest, err = predecessorApprovalDigest(valid)
	if err != nil {
		t.Fatal(err)
	}
	scope.ApprovalArtifactDigest = valid.ApprovalArtifactDigest
	return scope, salt, valid
}

func TestPredecessorPermitCanonicalAndScopeIsolation(t *testing.T) {
	scope, salt, valid := predecessorFixture(t, 1)
	pack := func(g any) []byte {
		b, err := json.Marshal(g)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	raw := pack(valid)
	if _, err := readPredecessorPermit(raw, scope, salt); err != nil {
		t.Fatal(err)
	}
	for _, private := range []string{
		"Scope", "Salt", "Nonce", "Logon", "OriginalCutoff", "ScratchProfileDigest",
		"IssuerPID", "PriorRoot", scope.Nonce, scope.ScratchProfileDigest,
	} {
		if bytes.Contains(raw, []byte(private)) {
			t.Fatal("private value in hosted envelope")
		}
	}
	wrongRole := valid
	wrongRole.Mode = "windows-predecessor-custody-quit-only-v1"
	longer := valid
	longer.Expires = longer.Issued + 901
	duplicate := append([]byte("{\"Mode\":\"other\","), raw[1:]...)
	oldEnvelope := pack(struct {
		Mode            string
		Scope           predecessorPermitScope
		Issued, Expires int64
	}{
		"windows-predecessor-custody-quit-only-v1", scope, valid.Issued, valid.Expires,
	})
	wrongApproval := valid
	wrongApproval.ApprovalArtifactDigest = strings.Repeat("b", 64)
	for _, data := range [][]byte{pack(wrongRole), pack(longer), duplicate, append([]byte(" "), raw...), oldEnvelope, pack(wrongApproval)} {
		if _, err := readPredecessorPermit(data, scope, salt); err == nil {
			t.Fatal("noncanonical or unauthorized predecessor permit admitted")
		}
	}
	for _, edit := range []func(*predecessorPermitScope){
		func(s *predecessorPermitScope) { s.OriginalCutoff++ },
		func(s *predecessorPermitScope) { s.ConsentGeneration++ },
		func(s *predecessorPermitScope) { s.IssuerImage = s.ControllerImage },
		func(s *predecessorPermitScope) { s.ExcludedProfile = s.ScratchProfile },
		func(s *predecessorPermitScope) { s.Logon++ },
		func(s *predecessorPermitScope) { s.WorkflowRun += 10 },
		func(s *predecessorPermitScope) { s.KickoffRun += 10 },
		func(s *predecessorPermitScope) { s.ApprovalEnvironment++ },
		func(s *predecessorPermitScope) { s.OwnerRunWitnessDigest = strings.Repeat("c", 64) },
	} {
		moved := scope
		edit(&moved)
		if _, err := readPredecessorPermit(raw, moved, salt); err == nil {
			t.Fatal("independently observed predecessor scope could be replaced")
		}
	}
	for _, incorrect := range [][]byte{nil, make([]byte, 32), salt[1:], bytes.Repeat([]byte{0x74}, 32)} {
		if _, err := readPredecessorPermit(raw, scope, incorrect); err == nil {
			t.Fatal("wrong or missing local salt admitted")
		}
	}
	// Editing both the hosted field and its supplied expected mirror still
	// cannot detach the independent scope from the exact public approval leaf.
	wrong := scope
	wrong.ApprovalArtifactDigest = wrongApproval.ApprovalArtifactDigest
	if _, err := readPredecessorPermit(pack(wrongApproval), wrong, salt); err == nil {
		t.Fatal("approval digest not bound to the canonical public leaf")
	}
}

// Frozen cross-language rehearsal shared with native; not actual held IDs or salt.
func TestPredecessorCommitmentWireVector(t *testing.T) {
	h := func(b string) string { return strings.Repeat(b, 32) }
	id := func(b string) predecessorPermitFileID { return predecessorPermitFileID{7, strings.Repeat(b, 16)} }
	scope := predecessorPermitScope{
		SourceCommit: strings.Repeat("11", 20), SourceTree: strings.Repeat("22", 20),
		Nonce: h("03"), ControllerImage: h("04"), IssuerImage: h("05"), VerifierImage: h("06"),
		PriorDesktopImage: h("07"), BaselineInventory: h("08"), ScratchProfileDigest: h("09"), ExcludedProfileDigest: h("0a"),
		PriorRoot: id("01"), ScratchRoot: id("02"), ScratchProfile: id("03"), ExcludedRoot: id("04"), ExcludedProfile: id("05"),
		IssuerPID: 19, Session: 2, IssuerCreation: 2030, Logon: 34, OriginalCutoff: 5123, ConsentGeneration: 113,
	}
	salt := make([]byte, 32)
	for i := range salt {
		salt[i] = byte(i)
	}
	got, err := predecessorCommitment(scope, salt)
	if err != nil || got != "abf34b6f5693d6771fe20ecdfa39fa13211ee2fa21afd62dc4879dde23822b12" {
		t.Fatal("native-compatible commitment byte contract changed")
	}
}
