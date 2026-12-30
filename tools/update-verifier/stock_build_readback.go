// Read-only certification of the three exact stock FIRST build subjects.
// This does not enroll, write a release, mint trust, or grant update authority.
package main

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"strconv"
	"time"

	"github.com/sigstore/sigstore-go/pkg/verify"
)

const stockBuildReadbackArgument = "--stock-first-build-readback-v1"

type stockBuildReadback struct {
	Tag      string              `json:"tag"`
	Commit   string              `json:"commit"`
	Run      uint64              `json:"run"`
	Subjects []stockBuildSubject `json:"subjects"`
}
type stockBuildSubject struct {
	Name   string          `json:"name"`
	Digest string          `json:"sha256"`
	Bundle json.RawMessage `json:"bundle"`
}

func exactStockBuildRun(result *verify.VerificationResult, run, subject string) bool {
	if result == nil || result.Signature == nil || result.Signature.Certificate == nil ||
		result.Statement == nil || len(result.Statement.GetSubject()) != 1 || result.Statement.GetSubject()[0].GetName() != subject {
		return false
	}
	cert := result.Signature.Certificate
	return cert.RunInvocationURI == run && cert.BuildConfigURI == signer &&
		cert.BuildConfigDigest == cert.SourceRepositoryDigest && cert.BuildSignerDigest == cert.SourceRepositoryDigest
}

const candidateBuildReadbackArgument = "--managed-candidate-build-readback-v1"

func parseStockBuildReadback(in io.Reader) (stockBuildReadback, error) {
	return parseBuildReadback(in, false)
}

// Candidate provenance must never satisfy the three-subject FIRST readback.
func parseBuildReadback(in io.Reader, candidate bool) (stockBuildReadback, error) {
	var req stockBuildReadback
	const limit = 3*maxRequest + 4096
	raw, err := io.ReadAll(io.LimitReader(in, limit+1))
	if err != nil || len(raw) > limit {
		return req, denied
	}
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if dec.Decode(&req) != nil || dec.Decode(new(any)) != io.EOF || (!candidate && !alphaTag.MatchString(req.Tag)) || !hash40.MatchString(req.Commit) ||
		req.Commit == "0000000000000000000000000000000000000000" || req.Run == 0 ||
		req.Run >= 10_000_000_000_000_000 {
		return req, denied
	}
	canonical, err := json.Marshal(req)
	if err != nil || !bytes.Equal(canonical, raw) {
		return req, denied
	}
	names := []string{"PresSense-" + req.Tag + "-windows-x64-managed.zip", "update-index.json",
		"PresSense-" + req.Tag + "-windows-x64-first-enrollment.zip"}
	if candidate {
		switch req.Tag {
		case "v0.2.0-alpha.18", "v0.2.0-alpha.19", "v0.2.0-alpha.19.1", "v0.2.0-alpha.20", "v0.2.0-beta.1":
		default:
			return req, denied
		}
		names = names[:2]
	}
	if len(req.Subjects) != len(names) {
		return req, denied
	}
	seen := map[string]bool{}
	for i, s := range req.Subjects {
		if s.Name != names[i] || !hash64.MatchString(s.Digest) || seen[s.Digest] ||
			s.Digest == "0000000000000000000000000000000000000000000000000000000000000000" ||
			len(s.Bundle) == 0 || len(s.Bundle) > maxRequest {
			return req, denied
		}
		seen[s.Digest] = true
	}
	return req, nil
}

func stockBuildReadbackCLI(in io.Reader, out io.Writer) int {
	return buildReadbackCLI(in, out, false)
}

func buildReadbackCLI(in io.Reader, out io.Writer, candidate bool) int {
	req, err := parseBuildReadback(in, candidate)
	if err != nil {
		return 1
	}
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	run := repositoryURI + "/actions/runs/" + strconv.FormatUint(req.Run, 10) + "/attempts/1"
	var session firstRoleTrust
	for _, s := range req.Subjects {
		if _, err := authenticateUsingForRun(ctx, &session, request{1, s.Name, s.Digest, req.Commit, s.Bundle},
			signer, predicate, time.Time{}, run); err != nil {
			return 1
		}
	}
	mark := "stock-first-build-verified-v1"
	if candidate {
		mark = "managed-candidate-build-verified-v1"
	}
	if _, err := fmt.Fprintln(out, mark); err != nil {
		return 1
	}
	return 0
}
