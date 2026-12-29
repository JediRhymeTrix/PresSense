package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/sigstore/sigstore-go/pkg/testing/ca"
	"github.com/sigstore/sigstore-go/pkg/verify"
)

func testPilotGrant(now int64) alphaPilotGrant {
	fill := func(c string) string { return strings.Repeat(c, 64) }
	release := func(id uint64, tag string, digit string, index string, managed string) alphaPilotRelease {
		return alphaPilotRelease{
			Commit: strings.Repeat(digit, 40), Tag: tag, ReleaseID: id,
			Index:   alphaPilotAsset{id + 1, "update-index.json", fill(index), 234},
			Managed: alphaPilotAsset{id + 2, "PresSense-" + tag + "-windows-x64-managed.zip", fill(managed), 1000}}
	}
	return alphaPilotGrant{
		ApprovalSHA256: fill("a"), Audience: fill("b"), IssuerEpoch: fill("c"), Sequence: 2,
		Issued: now - 30, Expires: now + 600, Protocol: alphaPilotProtocol,
		RepositoryID: repositoryID, Target: initialAlphaTarget, IssuerCommit: strings.Repeat("2", 40),
		Lower: release(11, alphaPilotLower, "1", "3", "4"),
		Upper: release(21, alphaPilotUpper, "2", "5", "6"),
	}
}

func TestAlphaPilotPurposeAndExactPair(t *testing.T) {
	now := time.Now().Truncate(time.Second)
	original := testPilotGrant(now.Unix())
	raw, _ := json.Marshal(original)
	parsed, err := parseAlphaPilot(raw)
	if err != nil || parsed != original || !isStandaloneRole(alphaPilotSigner) ||
		alphaPilotSigner == distributionSigner || betaTag.MatchString(original.Upper.Tag) ||
		subjectName.MatchString(alphaPilotSubject) {
		t.Fatal("wrong Alpha purpose or encoding")
	}
	for n, corrupt := range []func(*alphaPilotGrant){
		func(g *alphaPilotGrant) { g.Lower.Tag = alphaPilotUpper },
		func(g *alphaPilotGrant) { g.Upper.Tag = "v0.2.0-beta.1" },
		func(g *alphaPilotGrant) { g.Upper.Managed.ID = g.Lower.Index.ID },
		func(g *alphaPilotGrant) { g.Upper.Managed.SHA256 = g.Lower.Managed.SHA256 },
		func(g *alphaPilotGrant) { g.Upper.ReleaseID = g.Lower.ReleaseID },
		func(g *alphaPilotGrant) { g.Upper.Index.Size = 8193 },
		func(g *alphaPilotGrant) { g.IssuerCommit = g.Lower.Commit },
		func(g *alphaPilotGrant) { g.Upper.Managed.Name = g.Lower.Managed.Name },
		func(g *alphaPilotGrant) { g.Sequence = 0 },
		func(g *alphaPilotGrant) { g.Audience = strings.Repeat("0", 64) },
		func(g *alphaPilotGrant) { g.Expires = g.Issued + 86401 },
		func(g *alphaPilotGrant) { g.Target = "windows-x64" },
	} {
		changed := original
		corrupt(&changed)
		swapped, _ := json.Marshal(changed)
		if _, err := parseAlphaPilot(swapped); err == nil {
			t.Fatalf("accepted variant %d", n)
		}
	}
	if _, err := parseAlphaPilot(append(raw, ' ')); err == nil {
		t.Fatal("accepted noncanonical bytes")
	}
	cmd, _ := json.Marshal(alphaPilotCommand{json.RawMessage("{}"), alphaPilotOperation, raw})
	var out bytes.Buffer
	for _, input := range [][]byte{cmd, append(cmd, ' '), bytes.Repeat([]byte("x"), maxRequest+1)} {
		if serveAlphaPilot(context.Background(), bytes.NewReader(input), &out, now.Add(time.Minute)) == nil || out.Len() != 0 {
			t.Fatal("unverified pilot authority")
		}
	}
	if serveProtectedDistribution(context.Background(), bytes.NewReader(cmd), &out, original.Upper.Commit, now.Add(time.Minute)) == nil || out.Len() != 0 {
		t.Fatal("Alpha command available from Beta")
	}
}

func TestSignedAlphaPilotVirtualSigstore(t *testing.T) {
	now := time.Now().Truncate(time.Second)
	raw, _ := json.Marshal(testPilotGrant(now.Unix()))
	// Optional private integration run consumes the exact unmodified bytes
	// emitted by alpha_pilot_issue.py from measured Windows packages.
	if file := os.Getenv("PRESSENSE_TEST_ALPHA_PILOT_INPUT"); file != "" {
		var err error
		raw, err = os.ReadFile(file)
		if err != nil {
			t.Fatal(err)
		}
	}
	g, err := parseAlphaPilot(raw)
	if err != nil {
		t.Fatal("issuer bytes rejected", err)
	}
	private, err := ca.NewVirtualSigstore()
	if err != nil {
		t.Fatal(err)
	}
	verifier, err := verify.NewVerifier(private, verify.WithTransparencyLog(1), verify.WithObserverTimestamps(1))
	if err != nil {
		t.Fatal(err)
	}
	trusted, err := verify.NewShortCertificateIdentity(issuer, "", alphaPilotSigner, "")
	if err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256(raw)
	st := fmt.Sprintf(`{"_type":"https://in-toto.io/Statement/v0.1","predicateType":%q,"subject":[{"name":%q,"digest":{"sha256":"%x"}}],"predicate":{}}`, alphaPilotPredicate, alphaPilotSubject, sum)
	signTime := now.Add(time.Second)
	entity, err := private.AttestAtTime(alphaPilotSigner, issuer, []byte(st), signTime, true)
	if err != nil {
		t.Fatal(err)
	}
	result, err := verifier.Verify(entity, verify.NewPolicy(verify.WithArtifactDigest("sha256", sum[:]), verify.WithCertificateIdentity(trusted)))
	if err != nil || len(result.VerifiedTimestamps) == 0 {
		t.Fatal("unverified fixture signature", err)
	}
	req := request{Protocol: 1, Subject: alphaPilotSubject, SHA256: fmt.Sprintf("%x", sum), SourceCommit: g.IssuerCommit}
	if _, err := narrowRole(req, result, signTime, alphaPilotSigner, alphaPilotPredicate); err != denied {
		t.Fatal("production accepted a virtual certificate without GitHub identity")
	}
	// The fixture does not have the GitHub certificate extensions. Exercise
	// the response consumer separately after proving production rejection.
	proof := receipt{1, req.Subject, req.SHA256, g.IssuerCommit, repositoryID, result.VerifiedTimestamps[0].Timestamp.Unix()}
	response, expiry, err := alphaPilotResponse(raw, proof, signTime)
	if err != nil || expiry != g.Expires || len(response) == 0 {
		t.Fatal("fixture response rejected", err)
	}
	if file := os.Getenv("PRESSENSE_TEST_ALPHA_PILOT_OUTPUT"); file != "" {
		if os.Getenv("PRESSENSE_TEST_ALPHA_PILOT_INPUT") == "" {
			t.Fatal("missing integration input")
		}
		f, err := os.OpenFile(file, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
		if err != nil {
			t.Fatal(err)
		}
		if n, err := f.Write(response); err != nil || n != len(response) {
			t.Fatal("fixture write failed", err)
		}
		if err := f.Close(); err != nil {
			t.Fatal(err)
		}
	}
	t.Logf("Alpha statement sha256=%x L=%s U=%s virtual signature verified, production declined", sum, g.Lower.Managed.SHA256, g.Upper.Managed.SHA256)
	if _, _, err := alphaPilotResponse(raw, proof, time.Unix(g.Expires, 0)); err == nil {
		t.Fatal("expired")
	}
	changed := g
	changed.Sequence++
	altered, _ := json.Marshal(changed)
	changedDigest := sha256.Sum256(altered)
	if _, err := verifier.Verify(entity, verify.NewPolicy(verify.WithArtifactDigest("sha256", changedDigest[:]), verify.WithCertificateIdentity(trusted))); err == nil {
		t.Fatal("signature replayed for new sequence")
	}
	if _, _, err := alphaPilotResponse(altered, proof, signTime); err == nil {
		t.Fatal("replayed response")
	}
	proof.SourceCommit = g.Lower.Commit
	if _, _, err := alphaPilotResponse(raw, proof, signTime); err == nil {
		t.Fatal("crossed issuer")
	}
}
