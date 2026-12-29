package main

import (
	"encoding/hex"
	"github.com/sigstore/sigstore-go/pkg/testing/data"
	"github.com/sigstore/sigstore-go/pkg/verify"
	"strings"
	"testing"
	"time"
)

func TestPublishedGitHubIdentityNeverAuthorizesDistribution(t *testing.T) {
	const githubWorkflow = "https://github.com/sigstore/sigstore-js/.github/workflows/release.yml@refs/heads/main"
	root := data.TrustedRoot(t, "public-good.json")
	real := data.Bundle(t, "sigstore.js@2.0.0-provenance.sigstore.json")
	v, err := verify.NewVerifier(root, verify.WithSignedCertificateTimestamps(1), verify.WithTransparencyLog(1), verify.WithObserverTimestamps(1))
	if err != nil {
		t.Fatal(err)
	}
	digest, err := hex.DecodeString("46d4e2f74c4877316640000a6fdf8a8b59f1e0847667973e9859f774dd31b8f1e0937813b777fb66a2ac67d50540fe34640966eee9fc2ccca387082b4c85cd3c")
	if err != nil {
		t.Fatal(err)
	}
	withDigest := verify.WithArtifactDigest("sha512", digest)
	own, err := verify.NewShortCertificateIdentity(issuer, "", githubWorkflow, "")
	if err != nil {
		t.Fatal(err)
	}
	result, err := v.Verify(real, verify.NewPolicy(withDigest, verify.WithCertificateIdentity(own)))
	if err != nil {
		t.Fatal(err)
	}
	cert := result.Signature.Certificate
	if cert.Issuer != issuer || cert.SubjectAlternativeName != githubWorkflow || cert.SourceRepositoryURI != "https://github.com/sigstore/sigstore-js" || cert.BuildSignerDigest != cert.SourceRepositoryDigest || cert.BuildConfigURI != githubWorkflow || cert.BuildConfigDigest != cert.SourceRepositoryDigest || len(result.VerifiedTimestamps) == 0 {
		t.Fatal("official vector identity changed")
	}
	t.Logf("Authenticated extensions: build signer=%s source repository ID=%s commit=%s ref=%s trigger=%s runner=%s", cert.BuildSignerURI, cert.SourceRepositoryIdentifier, cert.SourceRepositoryDigest, cert.SourceRepositoryRef, cert.BuildTrigger, cert.RunnerEnvironment)
	for _, identity := range []string{signer, distributionSigner} {
		wrong, err := verify.NewShortCertificateIdentity(issuer, "", identity, "")
		if err != nil {
			t.Fatal(err)
		}
		if _, err := v.Verify(real, verify.NewPolicy(withDigest, verify.WithCertificateIdentity(wrong))); err == nil {
			t.Fatal("upstream certificate granted PresSense authority")
		}
	}
	if _, err := narrowRole(request{Subject: distributionSubject, SHA256: strings.Repeat("a", 64), SourceCommit: cert.SourceRepositoryDigest}, result, time.Now(), distributionSigner, distributionPredicate); err != denied {
		t.Fatal("ordinary upstream provenance confused with distribution admission")
	}
}
