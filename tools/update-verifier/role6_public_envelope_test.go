package main

import (
	"encoding/json"
	"strings"
	"testing"
	"time"
)

const role6PublicEnvelopeFixture = `{"Mode":"windows-disposable-qualification-v2","SourceCommit":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","SourceTree":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","Role6Commitment":"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc","RepositoryID":1480203745,"WorkflowID":11,"WorkflowRun":21,"KickoffWorkflowID":12,"KickoffRun":22,"ApprovalEnvironment":31,"ApprovalArtifactDigest":"dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd","OwnerRunWitnessDigest":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee","Issued":1000,"Expires":1900}`

func role6ExpectedFixture() role6PublicEnvelopeV2 {
	return role6PublicEnvelopeV2{
		Mode: role6PublicEnvelopeMode, SourceCommit: strings.Repeat("a", 40), SourceTree: strings.Repeat("b", 40),
		Role6Commitment: strings.Repeat("c", 64), RepositoryID: 1480203745, WorkflowID: 11, WorkflowRun: 21,
		KickoffWorkflowID: 12, KickoffRun: 22, ApprovalEnvironment: 31, ApprovalArtifactDigest: strings.Repeat("d", 64),
		OwnerRunWitnessDigest: strings.Repeat("e", 64), Issued: 1000, Expires: 1900,
	}
}

func TestRole6PublicEnvelopeCanonicalFixture(t *testing.T) {
	want := role6ExpectedFixture()
	for _, observed := range []int64{1000, 1899} {
		got, err := readRole6PublicEnvelope([]byte(role6PublicEnvelopeFixture), want, time.Unix(observed, 0))
		if err != nil || got != want {
			t.Fatalf("canonical envelope denied at boundary %d: %v", observed, err)
		}
	}
}

func TestRole6PublicEnvelopeRejectsLeaksAndOtherWireVersions(t *testing.T) {
	want := role6ExpectedFixture()
	for _, field := range []string{
		"Scope", "Root", "Previous", "Candidate", "ProfileRecord", "File", "Volume", "PID", "Session",
		"Creation", "OriginalCutoff", "ConsentGeneration", "Challenge", "Salt", "Nonce",
		"LocalPath", "Installation", "Archive", "Role7Commitment",
	} {
		t.Run(field, func(t *testing.T) {
			raw := strings.TrimSuffix(role6PublicEnvelopeFixture, "}") + `,"` + field + `":1}`
			if got, err := readRole6PublicEnvelope([]byte(raw), want, time.Unix(1200, 0)); err == nil || got != (role6PublicEnvelopeV2{}) {
				t.Fatal("unknown/native field accepted or returned")
			}
		})
	}
	for key, raw := range map[string]string{
		"v1":                 strings.Replace(role6PublicEnvelopeFixture, role6PublicEnvelopeMode, "windows-disposable-qualification-v1", 1),
		"role7":              strings.Replace(role6PublicEnvelopeFixture, role6PublicEnvelopeMode, "windows-predecessor-permit-v2", 1),
		"duplicate identity": strings.Replace(role6PublicEnvelopeFixture, `"RepositoryID":1480203745`, `"RepositoryID":1480203745,"RepositoryID":1480203745`, 1),
		"case alias":         strings.Replace(role6PublicEnvelopeFixture, "WorkflowRun", "workflowRun", 1),
		"fractional ID":      strings.Replace(role6PublicEnvelopeFixture, `"WorkflowRun":21`, `"WorkflowRun":21.0`, 1),
		"null ID":            strings.Replace(role6PublicEnvelopeFixture, `"WorkflowRun":21`, `"WorkflowRun":null`, 1),
		"missing ID":         strings.Replace(role6PublicEnvelopeFixture, `"WorkflowRun":21,`, "", 1),
		"order":              strings.Replace(role6PublicEnvelopeFixture, `"WorkflowID":11,"WorkflowRun":21`, `"WorkflowRun":21,"WorkflowID":11`, 1),
		"trailing newline":   role6PublicEnvelopeFixture + "\n",
		"oversize":           role6PublicEnvelopeFixture + strings.Repeat(" ", maxRole6PublicEnvelope),
	} {
		t.Run(key, func(t *testing.T) {
			if _, err := readRole6PublicEnvelope([]byte(raw), want, time.Unix(1200, 0)); err == nil {
				t.Fatal("noncanonical or wrong-domain envelope accepted")
			}
		})
	}
}

func TestRole6PublicEnvelopeRejectsScopeMismatchAndBadClock(t *testing.T) {
	want := role6ExpectedFixture()
	for _, now := range []time.Time{{}, time.Unix(999, 999999999), time.Unix(1900, 0)} {
		if _, err := readRole6PublicEnvelope([]byte(role6PublicEnvelopeFixture), want, now); err == nil {
			t.Fatal("invalid observation clock accepted")
		}
	}
	for name, modify := range map[string]func(*role6PublicEnvelopeV2){
		"source":           func(e *role6PublicEnvelopeV2) { e.SourceCommit = strings.Repeat("f", 40) },
		"tree":             func(e *role6PublicEnvelopeV2) { e.SourceTree = strings.Repeat("f", 40) },
		"commitment":       func(e *role6PublicEnvelopeV2) { e.Role6Commitment = strings.Repeat("f", 64) },
		"repository":       func(e *role6PublicEnvelopeV2) { e.RepositoryID++ },
		"workflow":         func(e *role6PublicEnvelopeV2) { e.WorkflowID++ },
		"run":              func(e *role6PublicEnvelopeV2) { e.WorkflowRun++ },
		"kickoff workflow": func(e *role6PublicEnvelopeV2) { e.KickoffWorkflowID++ },
		"kickoff run":      func(e *role6PublicEnvelopeV2) { e.KickoffRun++ },
		"environment":      func(e *role6PublicEnvelopeV2) { e.ApprovalEnvironment++ },
		"artifact digest":  func(e *role6PublicEnvelopeV2) { e.ApprovalArtifactDigest = strings.Repeat("f", 64) },
		"witness digest":   func(e *role6PublicEnvelopeV2) { e.OwnerRunWitnessDigest = strings.Repeat("f", 64) },
		"approval start":   func(e *role6PublicEnvelopeV2) { e.Issued++ },
		"approval expiry":  func(e *role6PublicEnvelopeV2) { e.Expires-- },
	} {
		t.Run(name, func(t *testing.T) {
			expected := want
			modify(&expected)
			if _, err := readRole6PublicEnvelope([]byte(role6PublicEnvelopeFixture), expected, time.Unix(1200, 0)); err == nil {
				t.Fatal("public artifact replaced a separately observed fact")
			}
		})
	}
	for name, modify := range map[string]func(*role6PublicEnvelopeV2){
		"repository":       func(e *role6PublicEnvelopeV2) { e.RepositoryID++ },
		"same workflow":    func(e *role6PublicEnvelopeV2) { e.WorkflowID = e.KickoffWorkflowID },
		"same run":         func(e *role6PublicEnvelopeV2) { e.WorkflowRun = e.KickoffRun },
		"zero environment": func(e *role6PublicEnvelopeV2) { e.ApprovalEnvironment = 0 },
		"zero commitment":  func(e *role6PublicEnvelopeV2) { e.Role6Commitment = strings.Repeat("0", 64) },
		"uppercase digest": func(e *role6PublicEnvelopeV2) { e.OwnerRunWitnessDigest = strings.ToUpper(e.OwnerRunWitnessDigest) },
		"negative window":  func(e *role6PublicEnvelopeV2) { e.Issued = -1 },
		"too long window":  func(e *role6PublicEnvelopeV2) { e.Expires++ },
		"reversed window":  func(e *role6PublicEnvelopeV2) { e.Expires = e.Issued - 1 },
	} {
		t.Run(name, func(t *testing.T) {
			expected := want
			modify(&expected)
			raw, err := json.Marshal(expected)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := readRole6PublicEnvelope(raw, expected, time.Unix(1200, 0)); err == nil {
				t.Fatal("unsound matching values accepted")
			}
		})
	}
}
