package main

import (
	"bytes"
	"encoding/json"
	"strings"
	"testing"

	in_toto "github.com/in-toto/attestation/go/v1"
	"github.com/sigstore/sigstore-go/pkg/fulcio/certificate"
	"github.com/sigstore/sigstore-go/pkg/verify"
)

func TestStockBuildReadbackMetadata(t *testing.T) {
	run := repositoryURI + "/actions/runs/123/attempts/1"
	subject := "update-index.json"
	const commit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
	cert := &certificate.Summary{Extensions: certificate.Extensions{
		RunInvocationURI: run, BuildConfigURI: signer, BuildConfigDigest: commit,
		BuildSignerDigest: commit, SourceRepositoryDigest: commit,
	}}
	result := &verify.VerificationResult{Signature: &verify.SignatureVerificationResult{Certificate: cert},
		Statement: &in_toto.Statement{Subject: []*in_toto.ResourceDescriptor{{Name: subject}}}}
	if !exactStockBuildRun(result, run, subject) || exactStockBuildRun(result, run+"0", subject) ||
		exactStockBuildRun(result, run, "other") {
		t.Fatal("run or subject binding regression")
	}
	result.Statement.Subject = append(result.Statement.Subject, &in_toto.ResourceDescriptor{Name: "extra"})
	if exactStockBuildRun(result, run, subject) {
		t.Fatal("multi-subject provenance accepted")
	}
}

func TestStockBuildReadbackShape(t *testing.T) {
	tag := "v0.2.0-alpha.18"
	req := stockBuildReadback{Tag: tag, Commit: strings.Repeat("a", 40), Run: 123}
	for i, leaf := range []string{"PresSense-" + tag + "-windows-x64-managed.zip", "update-index.json",
		"PresSense-" + tag + "-windows-x64-first-enrollment.zip"} {
		req.Subjects = append(req.Subjects, stockBuildSubject{leaf, strings.Repeat(string(rune('b'+i)), 64), json.RawMessage("{}")})
	}
	body, _ := json.Marshal(req)
	if _, err := parseStockBuildReadback(bytes.NewReader(body)); err != nil {
		t.Fatal(err)
	}
	if stockBuildReadbackCLI(bytes.NewReader(body), &bytes.Buffer{}) != 1 {
		t.Fatal("unsigned fixture crossed actual CLI verifier")
	}
	req.Subjects[2].Digest = req.Subjects[0].Digest
	body, _ = json.Marshal(req)
	if _, err := parseStockBuildReadback(bytes.NewReader(body)); err == nil {
		t.Fatal("reused subject digest accepted")
	}
}

func TestCandidateAndEnrollmentSubjectsAreDisjoint(t *testing.T) {
	const tag = "v0.2.0-alpha.18"
	req := stockBuildReadback{Tag: tag, Commit: strings.Repeat("a", 40), Run: 123}
	for i, leaf := range []string{"PresSense-" + tag + "-windows-x64-managed.zip", "update-index.json"} {
		req.Subjects = append(req.Subjects, stockBuildSubject{leaf, strings.Repeat(string(rune('b'+i)), 64), json.RawMessage("{}")})
	}
	raw, _ := json.Marshal(req)
	if _, err := parseBuildReadback(bytes.NewReader(raw), true); err != nil {
		t.Fatal(err)
	}
	if _, err := parseStockBuildReadback(bytes.NewReader(raw)); err == nil {
		t.Fatal("candidate passed FIRST readback")
	}
	var out bytes.Buffer
	if buildReadbackCLI(bytes.NewReader(raw), &out, true) != 1 || out.Len() != 0 {
		t.Fatal("unsigned candidate accepted")
	}
	for _, reviewed := range []string{"v0.2.0-alpha.19", "v0.2.0-alpha.19.1", "v0.2.0-alpha.20", "v0.2.0-beta.1"} {
		canonical := strings.ReplaceAll(string(raw), tag, reviewed)
		parsed, err := parseBuildReadback(strings.NewReader(canonical), true)
		if err != nil || parsed.Tag != reviewed || len(parsed.Subjects) != 2 {
			t.Fatal("reviewed two-subject candidate refused", reviewed, err)
		}
		out.Reset()
		if buildReadbackCLI(strings.NewReader(canonical), &out, true) != 1 || out.Len() != 0 {
			t.Fatal("unsigned subject accepted", reviewed)
		}
		if _, err := parseStockBuildReadback(strings.NewReader(canonical)); err == nil {
			t.Fatal("candidate admitted as FIRST", reviewed)
		}
	}
	for _, bad := range []string{"v0.1.999-alpha.1", "v0.2.0-beta.2", "v0.2.0-alpha.21", "v0.2.0-alpha.19.2", "v0.2.0-alpha.19.01", "v0.2.0-alpha.19.1+other"} {
		if _, err := parseBuildReadback(strings.NewReader(strings.ReplaceAll(string(raw), tag, bad)), true); err == nil {
			t.Fatal("other tag admitted", bad)
		}
	}
	req.Subjects = append(req.Subjects, stockBuildSubject{"PresSense-" + tag + "-windows-x64-first-enrollment.zip", strings.Repeat("d", 64), json.RawMessage("{}")})
	raw, _ = json.Marshal(req)
	if _, err := parseBuildReadback(bytes.NewReader(raw), true); err == nil {
		t.Fatal("FIRST subjects passed candidate readback")
	}
}
