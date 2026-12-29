package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"strings"
	"time"
)

// Proof of an independently attested, immutable Alpha release pair only.
// This command has neither a store nor a device identity. The enrolled owner
// checks its independently held issuer revision, recipient and original Check
// against the verified bytes before committing its own one-use ledger.
const (
	alphaPilotArgument  = "--protected-alpha-pilot-v1"
	alphaPilotOperation = "verify-alpha-pilot-v1"
	alphaPilotSigner    = repositoryURI + "/.github/workflows/alpha-pilot.yml@" + sourceRef
	alphaPilotSubject   = "alpha-pilot.json"
	alphaPilotPredicate = repositoryURI + "/attestations/alpha-pilot/v1"
	alphaPilotProtocol  = "presense-alpha-pilot-v1"
	alphaPilotLower     = "v0.1.999-alpha.1"
	alphaPilotUpper     = "v0.2.0-alpha.18"
)

type alphaPilotAsset struct {
	ID     uint64 `json:"id"`
	Name   string `json:"name"`
	SHA256 string `json:"sha256"`
	Size   uint64 `json:"size"`
}
type alphaPilotRelease struct {
	Commit    string          `json:"commit"`
	Index     alphaPilotAsset `json:"index"`
	Managed   alphaPilotAsset `json:"managed"`
	ReleaseID uint64          `json:"release_id"`
	Tag       string          `json:"tag"`
}
type alphaPilotGrant struct {
	ApprovalSHA256 string            `json:"approval_sha256"`
	Audience       string            `json:"audience"`
	Expires        int64             `json:"expires"`
	Issued         int64             `json:"issued"`
	IssuerCommit   string            `json:"issuer_commit"`
	IssuerEpoch    string            `json:"issuer_epoch"`
	Lower          alphaPilotRelease `json:"lower"`
	Protocol       string            `json:"protocol"`
	RepositoryID   string            `json:"repository_id"`
	Sequence       uint64            `json:"sequence"`
	Target         string            `json:"target"`
	Upper          alphaPilotRelease `json:"upper"`
}
type alphaPilotCommand struct {
	Bundle    json.RawMessage `json:"bundle"`
	Operation string          `json:"operation"`
	Statement json.RawMessage `json:"statement"`
}
type alphaPilotProof struct {
	Protocol  string  `json:"protocol"`
	Signer    string  `json:"signer"`
	Predicate string  `json:"predicate"`
	Statement receipt `json:"statement"`
}

func parseAlphaPilot(raw []byte) (alphaPilotGrant, error) {
	var g alphaPilotGrant
	if len(raw) == 0 || len(raw) > 8192 || json.Unmarshal(raw, &g) != nil {
		return alphaPilotGrant{}, denied
	}
	exact, err := json.Marshal(g)
	if err != nil || !bytes.Equal(exact, raw) || g.Protocol != alphaPilotProtocol ||
		g.RepositoryID != repositoryID || g.Target != initialAlphaTarget ||
		g.Sequence == 0 || g.Issued <= 0 || g.Expires <= g.Issued || g.Expires-g.Issued > 86400 ||
		g.Lower.Tag != alphaPilotLower || g.Upper.Tag != alphaPilotUpper ||
		g.Lower.Commit == g.Upper.Commit || g.IssuerCommit != g.Upper.Commit ||
		g.Lower.ReleaseID == g.Upper.ReleaseID {
		return alphaPilotGrant{}, denied
	}
	seen := map[string]bool{}
	ids := map[uint64]bool{}
	for _, digest := range []string{g.Audience, g.IssuerEpoch, g.ApprovalSHA256} {
		if !hash64.MatchString(digest) || digest == strings.Repeat("0", 64) || seen[digest] {
			return alphaPilotGrant{}, denied
		}
		seen[digest] = true
	}
	for _, release := range []alphaPilotRelease{g.Lower, g.Upper} {
		if !hash40.MatchString(release.Commit) || release.Commit == zeroDistributionWorkflowCommit ||
			release.ReleaseID == 0 || release.Index.Name != "update-index.json" ||
			release.Index.Size > 8192 || release.Managed.Name != "PresSense-"+release.Tag+"-windows-x64-managed.zip" {
			return alphaPilotGrant{}, denied
		}
		for _, asset := range []alphaPilotAsset{release.Index, release.Managed} {
			if asset.ID == 0 || ids[asset.ID] || asset.Size == 0 || asset.Size > 128*1024*1024 ||
				!hash64.MatchString(asset.SHA256) || asset.SHA256 == strings.Repeat("0", 64) || seen[asset.SHA256] {
				return alphaPilotGrant{}, denied
			}
			seen[asset.SHA256] = true
			ids[asset.ID] = true
		}
	}
	return g, nil
}

func alphaPilotResponse(raw []byte, proof receipt, now time.Time) ([]byte, int64, error) {
	g, err := parseAlphaPilot(raw)
	digest := sha256.Sum256(raw)
	if err != nil || proof.Protocol != 1 || proof.RepositoryID != repositoryID || proof.Subject != alphaPilotSubject ||
		proof.SHA256 != hex.EncodeToString(digest[:]) || proof.SourceCommit != g.IssuerCommit ||
		proof.SignedAt < g.Issued || proof.SignedAt > now.Unix() || now.Unix() >= g.Expires {
		return nil, 0, denied
	}
	response, err := json.Marshal(alphaPilotProof{alphaPilotProtocol, alphaPilotSigner, alphaPilotPredicate, proof})
	return response, g.Expires, err
}

func serveAlphaPilot(ctx context.Context, in io.Reader, out io.Writer, deadline time.Time) error {
	current := func() bool { return ctx.Err() == nil && !deadline.IsZero() && time.Now().Before(deadline) }
	if !current() {
		return denied
	}
	raw, err := io.ReadAll(io.LimitReader(in, maxRequest+1))
	var cmd alphaPilotCommand
	if err != nil || len(raw) == 0 || len(raw) > maxRequest || !current() || json.Unmarshal(raw, &cmd) != nil ||
		cmd.Operation != alphaPilotOperation || len(cmd.Bundle) < 2 || cmd.Bundle[0] != '{' {
		return denied
	}
	exact, err := json.Marshal(cmd)
	if err != nil || !bytes.Equal(raw, exact) {
		return denied
	}
	grant, err := parseAlphaPilot(cmd.Statement)
	now := time.Now().Unix()
	if err != nil || now < grant.Issued || now >= grant.Expires || !current() {
		return denied
	}
	digest := sha256.Sum256(cmd.Statement)
	req := request{1, alphaPilotSubject, hex.EncodeToString(digest[:]), grant.IssuerCommit, cmd.Bundle}
	proof, err := authenticateRole(ctx, req, alphaPilotSigner, alphaPilotPredicate, time.Time{})
	if err != nil || !current() {
		return denied
	}
	response, expires, err := alphaPilotResponse(cmd.Statement, proof, time.Now())
	if err != nil || !current() {
		return denied
	}
	return writeCurrentInitialAlphaResponse(ctx, out, response, expires, time.Now, deadline)
}
