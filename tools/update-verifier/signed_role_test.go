package main

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"github.com/sigstore/sigstore-go/pkg/testing/ca"
	"github.com/sigstore/sigstore-go/pkg/verify"
	"strings"
	"testing"
	"time"
)

type fixtureLedger struct {
	head   distributionHead
	before func()
}

func (l *fixtureLedger) Commit(_ string, seq uint64, digest string, stillCurrent func() bool) error {
	if l.before != nil {
		l.before()
	}
	if !stillCurrent() {
		return denied
	}
	var err error
	l.head, err = advanceDistributionHead(l.head, seq, digest)
	return err
}
func TestSignedDistributionVirtualSigstore(t *testing.T) {
	fill := func(c string) string { return strings.Repeat(c, 64) }
	r := distributionRelease{"v0.2.0-beta.1", strings.Repeat("a", 40), "PresSense-v0.2.0-beta.1-windows-x64-managed.zip", fill("b"), fill("c"), "windows-x64-managed-v1", 22, 100}
	ts := time.Now().Add(time.Minute).Truncate(time.Second)
	g := distributionGrant{r, "public", "", fill("d"), fill("e"), ts.Unix() - 120, ts.Unix() + 60, 2}
	e := distributionEvidence{r, r, fill("f"), fill("d"), fill("e"), r}
	l := &fixtureLedger{head: distributionHead{1, fill("0")}}
	private, err := ca.NewVirtualSigstore()
	if err != nil {
		t.Fatal(err)
	}
	other, err := ca.NewVirtualSigstore()
	if err != nil {
		t.Fatal(err)
	}
	verifier, err := verify.NewVerifier(private, verify.WithTransparencyLog(1), verify.WithObserverTimestamps(1))
	if err != nil {
		t.Fatal(err)
	}
	trusted, err := verify.NewShortCertificateIdentity(issuer, "", distributionSigner, "")
	if err != nil {
		t.Fatal(err)
	}
	verifyFixture := func(g distributionGrant, who string, ca *ca.VirtualSigstore) ([]byte, receipt, error) {
		raw, _ := json.Marshal(g)
		sum := sha256.Sum256(raw)
		st := fmt.Sprintf(`{"_type":"https://in-toto.io/Statement/v0.1","predicateType":%q,"subject":[{"name":%q,"digest":{"sha256":"%x"}}],"predicate":{}}`, distributionPredicate, distributionSubject, sum)
		ent, err := ca.AttestAtTime(who, issuer, []byte(st), ts, true)
		if err != nil {
			return nil, receipt{}, err
		}
		result, err := verifier.Verify(ent, verify.NewPolicy(verify.WithArtifactDigest("sha256", sum[:]), verify.WithCertificateIdentity(trusted)))
		if err != nil {
			return nil, receipt{}, err
		}
		req := request{Protocol: 1, Subject: distributionSubject, SHA256: fmt.Sprintf("%x", sum), SourceCommit: r.Commit}
		if _, err := narrowRole(req, result, ts, distributionSigner, distributionPredicate); err != denied {
			t.Fatal("virtual certificate lacks required GitHub CI fields; production narrow must refuse")
		}
		// Fixture receipt models ONLY the production GitHub extension seam. Signature,
		// exact digest, signer identity, trust and observer time are SDK verified above.
		if len(result.VerifiedTimestamps) == 0 {
			t.Fatal("missing verified observer timestamp")
		}
		return raw, receipt{1, distributionSubject, req.SHA256, r.Commit, repositoryID, result.VerifiedTimestamps[0].Timestamp.Unix()}, nil
	}
	raw, p, err := verifyFixture(g, distributionSigner, private)
	if err != nil {
		t.Fatal(err)
	}
	wire, err := makeDistributionWireReceipt(raw, p, r.Commit, ts, ts.Add(time.Second))
	if err != nil || wire.Protocol != 2 || wire.Kind != distributionWireKind || wire.GrantSHA256 != p.SHA256 || wire.ReleaseID != r.ReleaseID || wire.SignerCommit != r.Commit || wire.Signer != distributionSigner || wire.Predicate != distributionPredicate {
		t.Fatal("invalid attested-only receipt")
	}
	for _, change := range []func(*receipt){
		func(p *receipt) { p.Subject = "update-index.json" },
		func(p *receipt) { p.SourceCommit = strings.Repeat("f", 40) },
		func(p *receipt) { p.SHA256 = fill("0") },
		func(p *receipt) { p.RepositoryID = "1" },
	} {
		wrong := p
		change(&wrong)
		if _, err := makeDistributionWireReceipt(raw, wrong, r.Commit, ts, ts.Add(time.Second)); err == nil {
			t.Fatal("crossed or forged receipt accepted")
		}
	}
	if _, err := makeDistributionWireReceipt(raw, p, r.Commit, ts, ts); err == nil {
		t.Fatal("elapsed deadline accepted")
	}
	if _, err := makeDistributionWireReceipt(raw, p, r.Commit, time.Unix(g.Expires, 0), time.Unix(g.Expires+1, 0)); err == nil {
		t.Fatal("stale grant emitted")
	}
	if err := admitVerifiedDistribution(raw, e, p, func() time.Time { return ts }, ts.Add(time.Second), "test", l); err != nil {
		t.Fatal(err)
	}
	if _, _, err := verifyFixture(g, signer, private); err == nil {
		t.Fatal("build role accepted")
	}
	if _, _, err := verifyFixture(g, distributionSigner, other); err == nil {
		t.Fatal("unknown test trust accepted")
	}
	bad := e
	bad.ApprovalSHA256 = fill("a")
	if admitVerifiedDistribution(raw, bad, p, func() time.Time { return ts }, ts.Add(time.Second), "test", l) == nil {
		t.Fatal("unknown owner approval accepted")
	}
	bad = e
	bad.Immutable.ReleaseID++
	if admitVerifiedDistribution(raw, bad, p, func() time.Time { return ts }, ts.Add(time.Second), "test", l) == nil {
		t.Fatal("nonmatching immutable release accepted")
	}
	if admitVerifiedDistribution(raw, e, p, func() time.Time { return time.Unix(g.Expires, 0) }, time.Unix(g.Expires+1, 0), "test", l) == nil {
		t.Fatal("expired grant accepted")
	}
	g.Expires++
	raw2, p2, err := verifyFixture(g, distributionSigner, private)
	if err != nil {
		t.Fatal(err)
	}
	if admitVerifiedDistribution(raw2, e, p2, func() time.Time { return ts }, ts.Add(time.Second), "test", l) == nil {
		t.Fatal("same sequence changed signed digest accepted")
	}
	if admitVerifiedDistribution(raw2, e, p, func() time.Time { return ts }, ts.Add(time.Second), "test", l) == nil {
		t.Fatal("old receipt accepted for different grant")
	}
	// Simulate a durable writer waiting on its exclusive lock until after the cutoff.
	current := ts
	cutoff := ts.Add(time.Second)
	slot := &fixtureLedger{head: distributionHead{1, fill("0")}, before: func() { current = cutoff }}
	if admitVerifiedDistribution(raw, e, p, func() time.Time { return current }, cutoff, "test", slot) == nil || slot.head.Sequence != 1 {
		t.Fatal("queued stale writer changed checkpoint")
	}
	if admitVerifiedDistribution(raw, e, p, func() time.Time { return cutoff }, cutoff, "test", slot) == nil || slot.head.Sequence != 1 {
		t.Fatal("late verification reached checkpoint")
	}
}
