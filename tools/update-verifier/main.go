// A paired one-shot verifier. It reads a bounded local stdin request, never
// installs or opens a release asset, and uses only the SDK's public TUF trust.
package main

import (
	"bytes"
	"context"
	"encoding/hex"
	"encoding/json"
	"io"
	"os"
	"time"

	"github.com/sigstore/sigstore-go/pkg/bundle"
	"github.com/sigstore/sigstore-go/pkg/root"
	"github.com/sigstore/sigstore-go/pkg/tuf"
	"github.com/sigstore/sigstore-go/pkg/verify"
)

type request struct {
	Protocol     uint32          `json:"protocol"`
	Subject      string          `json:"subject"`
	SHA256       string          `json:"sha256"`
	SourceCommit string          `json:"source_commit"`
	Bundle       json.RawMessage `json:"bundle"`
}

func readRequest(input io.Reader) (request, error) {
	var req request
	raw, err := io.ReadAll(io.LimitReader(input, maxRequest+1))
	if err != nil || len(raw) > maxRequest {
		return req, denied
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.DisallowUnknownFields()
	if decoder.Decode(&req) != nil || decoder.Decode(new(any)) != io.EOF ||
		req.Protocol != 1 || len(req.Subject) > 96 || !subjectName.MatchString(req.Subject) ||
		!hash64.MatchString(req.SHA256) || !hash40.MatchString(req.SourceCommit) || len(req.Bundle) == 0 {
		return request{}, denied
	}
	return req, nil
}

func narrow(req request, result *verify.VerificationResult, now time.Time) (receipt, error) {
	return narrowRole(req, result, now, signer, predicate)
}

func narrowRole(req request, result *verify.VerificationResult, now time.Time, signer, predicate string) (receipt, error) {
	if result == nil || result.Signature == nil || result.Signature.Certificate == nil ||
		result.VerifiedIdentity == nil || result.Statement == nil || result.Statement.GetPredicateType() != predicate {
		return receipt{}, denied
	}
	cert := result.Signature.Certificate
	if cert.Issuer != issuer || cert.SubjectAlternativeName != signer || cert.BuildSignerURI != signer ||
		cert.BuildTrigger != "workflow_dispatch" || cert.RunnerEnvironment != "github-hosted" ||
		cert.SourceRepositoryURI != repositoryURI || cert.SourceRepositoryIdentifier != repositoryID ||
		cert.SourceRepositoryRef != sourceRef || cert.SourceRepositoryDigest != req.SourceCommit {
		return receipt{}, denied
	}
	// Standalone roles require the exact non-reusable workflow
	// at the pinned revision, not an arbitrary caller of a reusable workflow.
	if isStandaloneRole(signer) &&
		(cert.BuildSignerDigest != req.SourceCommit || cert.BuildConfigURI != signer ||
			cert.BuildConfigDigest != req.SourceCommit) {
		return receipt{}, denied
	}
	count := 0
	subjects := result.Statement.GetSubject()
	if len(subjects) == 0 || len(subjects) > 12 || (isStandaloneRole(signer) && len(subjects) != 1) {
		return receipt{}, denied
	}
	for _, subject := range subjects {
		name := subject.GetName()
		if name == req.Subject || (!isStandaloneRole(signer) && req.Subject != "update-index.json" && name == "release-output/"+req.Subject) {
			if subject.GetDigest()["sha256"] != req.SHA256 {
				return receipt{}, denied
			}
			count++
		}
	}
	if count != 1 {
		return receipt{}, denied
	}
	var signed time.Time
	for _, attested := range result.VerifiedTimestamps {
		if !attested.Timestamp.IsZero() && !attested.Timestamp.After(now.Add(2*time.Minute)) &&
			(signed.IsZero() || attested.Timestamp.Before(signed)) {
			signed = attested.Timestamp
		}
	}
	if signed.IsZero() {
		return receipt{}, denied
	}
	return receipt{1, req.Subject, req.SHA256, req.SourceCommit, repositoryID, signed.Unix()}, nil
}

func authenticate(ctx context.Context, req request) (receipt, error) {
	return authenticateRole(ctx, req, signer, predicate, time.Time{})
}

func freshVerifier(ctx context.Context) (*verify.Verifier, error) {
	// SDK bootstrap is embedded in the preinstalled verifier, not sent by the
	// caller. Its TUF client verifies root rotation, versioning and expiry.
	roots, err := tuf.New(tuf.DefaultOptions().WithContext(ctx).WithDisableLocalCache())
	if err != nil {
		return nil, denied
	}
	trusted, err := root.GetTrustedRoot(roots)
	if err != nil || ctx.Err() != nil {
		return nil, denied
	}
	return verify.NewVerifier(trusted, verify.WithSignedCertificateTimestamps(1),
		verify.WithTransparencyLog(1), verify.WithObserverTimestamps(1))
}

func authenticateRole(ctx context.Context, req request, signer, predicate string, now time.Time) (receipt, error) {
	return authenticateUsing(ctx, nil, req, signer, predicate, now)
}

// A protected FIRST command may reuse its freshly authenticated, in-memory TUF
// root during this one deadline; each bundle still gets its own exact policy.
type firstRoleTrust struct{ verifier *verify.Verifier }

func authenticateUsing(ctx context.Context, session *firstRoleTrust, req request, signer, predicate string, now time.Time) (receipt, error) {
	return authenticateUsingForRun(ctx, session, req, signer, predicate, now, "")
}

func authenticateUsingForRun(ctx context.Context, session *firstRoleTrust, req request, signer, predicate string, now time.Time, run string) (receipt, error) {
	var b bundle.Bundle
	if ctx.Err() != nil || b.UnmarshalJSON(req.Bundle) != nil {
		return receipt{}, denied
	}
	var verifier *verify.Verifier
	if session != nil {
		verifier = session.verifier
	}
	if verifier == nil {
		var err error
		verifier, err = freshVerifier(ctx)
		if err != nil {
			return receipt{}, denied
		}
		if session != nil {
			session.verifier = verifier
		}
	}
	digest, err := hex.DecodeString(req.SHA256)
	if err != nil {
		return receipt{}, denied
	}
	exact, err := verify.NewShortCertificateIdentity(issuer, "", signer, "")
	if err != nil {
		return receipt{}, denied
	}
	result, err := verifier.Verify(&b, verify.NewPolicy(verify.WithArtifactDigest("sha256", digest),
		verify.WithCertificateIdentity(exact)))
	if err != nil || ctx.Err() != nil {
		return receipt{}, denied
	}
	if now.IsZero() {
		now = time.Now()
	}
	if run != "" && !exactStockBuildRun(result, run, req.Subject) {
		return receipt{}, denied
	}
	return narrowRole(req, result, now, signer, predicate)
}

func main() {
	if len(os.Args) == 2 && os.Args[1] == candidateBuildReadbackArgument {
		os.Exit(buildReadbackCLI(os.Stdin, os.Stdout, true))
	}
	if len(os.Args) == 2 && os.Args[1] == stockBuildReadbackArgument {
		os.Exit(stockBuildReadbackCLI(os.Stdin, os.Stdout))
	}
	if handled, code := dispatchRunnerSetup(os.Args[1:]); handled {
		os.Exit(code)
	}
	if handled, code := dispatchPredecessorPermit(os.Args[1:]); handled {
		os.Exit(code)
	}
	// The old grant exported private native facts. Retired unconditionally,
	// even when a previous build supplied the v1 protected signer pin.
	if len(os.Args) > 1 && os.Args[1] == protectedDisposableCapsuleArgument {
		os.Exit(1)
	}
	if handled, code := dispatchRole6V2(os.Args[1:]); handled {
		os.Exit(code)
	}
	if len(os.Args) == 2 && os.Args[1] == alphaPilotArgument {
		ctx, stop := context.WithTimeout(context.Background(), 12*time.Second)
		deadline, _ := ctx.Deadline()
		err := serveAlphaPilot(ctx, os.Stdin, os.Stdout, deadline)
		stop()
		if err != nil {
			os.Exit(1)
		}
		return
	}
	if len(os.Args) == 2 && os.Args[1] == protectedDistributionArgument {
		ctx, stop := context.WithTimeout(context.Background(), 12*time.Second)
		deadline, _ := ctx.Deadline()
		err := serveProtectedDistribution(ctx, os.Stdin, os.Stdout, protectedDistributionWorkflowCommit, deadline)
		stop()
		if err != nil {
			os.Exit(1)
		}
		return
	}
	if len(os.Args) == 2 && os.Args[1] == protectedInitialAlphaArgument {
		ctx, stop := context.WithTimeout(context.Background(), 12*time.Second)
		deadline, _ := ctx.Deadline()
		err := serveProtectedInitialAlpha(ctx, os.Stdin, os.Stdout, protectedAlphaCommissionCommit, deadline)
		stop()
		if err != nil {
			os.Exit(1)
		}
		return
	}
	if len(os.Args) != 1 {
		os.Exit(2)
	}
	req, err := readRequest(os.Stdin)
	if err != nil {
		os.Exit(2)
	}
	ctx, stop := context.WithTimeout(context.Background(), 12*time.Second)
	result, err := authenticate(ctx, req)
	stop()
	if err != nil {
		os.Exit(1)
	}
	if json.NewEncoder(os.Stdout).Encode(result) != nil {
		os.Exit(1)
	}
}
