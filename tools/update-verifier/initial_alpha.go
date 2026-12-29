package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"regexp"
	"time"
)

const (
	initialAlphaSigner    = repositoryURI + "/.github/workflows/initial-alpha-enrollment.yml@" + sourceRef
	initialAlphaSubject   = "initial-alpha-enrollment.json"
	initialAlphaPredicate = "https://slsa.dev/provenance/v1"
	initialAlphaTarget    = "windows-x64-managed-v1"
)

var alphaTag = regexp.MustCompile(`^v(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})-alpha\.[1-9][0-9]{0,8}$`)

type initialAlphaArchive struct {
	Name, SHA256  string
	AssetID, Size uint64
}

type initialAlphaRelease struct {
	Archive                                         initialAlphaArchive
	Tag, Commit, Asset, SHA256, IndexSHA256, Target string
	ReleaseID, AssetID, Size                        uint64
}

// Native wire order: launcher, desktop, CLI, helper. Protected companions
// remain outside all replaceable slots, ordered verifier, metadata, artifact.
type initialAlphaBuild struct {
	Release           initialAlphaRelease
	CoreManifest      string
	CompanionManifest string
	Core              [4]string
	Companions        [3]string
}

type initialAlphaGrant struct {
	Build           initialAlphaBuild
	Issued, Expires int64
}

// Inputs come from independently provisioned local issuer policy, the exact
// release/index identity, and the independently checked, held local inventory
// (not from the grant or its ZIP). No machine/profile ID or consent leaves the host.
type initialAlphaAuthority struct {
	WorkflowCommit string
	Immutable      initialAlphaRelease
	Held           initialAlphaBuild
}

// Only consumed inside the verifier after both exact-role proofs succeed.
// The receipt is not native enrollment or install authority.
type verifiedInitialAlpha struct {
	workflowCommit, statementSHA256 string
	build                           initialAlphaBuild
	signedAt                        int64
	expires                         int64
}

func isStandaloneRole(signer string) bool {
	return signer == alphaPilotSigner || signer == distributionSigner || signer == initialAlphaSigner || signer == alphaCommissionSigner || signer == disposableCapsuleSigner || signer == predecessorPermitSigner || signer == runnerSetupSigner
}

func exactInitialInventory(build initialAlphaBuild) bool {
	values := []string{build.CoreManifest, build.CompanionManifest, build.Release.SHA256, build.Release.IndexSHA256, build.Release.Archive.SHA256}
	values = append(values, build.Core[:]...)
	values = append(values, build.Companions[:]...)
	distinct := make(map[string]bool, len(values))
	for _, value := range values {
		if !hash64.MatchString(value) || distinct[value] {
			return false
		}
		distinct[value] = true
	}
	return true
}

func exactInitialRelease(r initialAlphaRelease) bool {
	return alphaTag.MatchString(r.Tag) && hash40.MatchString(r.Commit) &&
		r.ReleaseID != 0 && r.AssetID != 0 && r.Size != 0 && r.Size <= 128*1024*1024 &&
		r.Target == initialAlphaTarget && r.Asset == "PresSense-"+r.Tag+"-windows-x64-managed.zip" &&
		r.Archive.AssetID != 0 && r.Archive.AssetID != r.AssetID &&
		r.Archive.Size != 0 && r.Archive.Size <= 256*1024*1024 &&
		r.Archive.Name == "PresSense-"+r.Tag+"-windows-x64-first-enrollment.zip"
}

func readInitialAlpha(raw []byte, a initialAlphaAuthority) (initialAlphaGrant, error) {
	var g initialAlphaGrant
	if len(raw) == 0 || len(raw) > 8192 || !hash40.MatchString(a.WorkflowCommit) || json.Unmarshal(raw, &g) != nil {
		return g, denied
	}
	canonical, err := json.Marshal(g)
	if err != nil || !bytes.Equal(canonical, raw) || !exactInitialRelease(g.Build.Release) ||
		!exactInitialInventory(g.Build) || g.Build != a.Held || g.Build.Release != a.Immutable ||
		g.Issued <= 0 || g.Expires <= g.Issued || g.Expires-g.Issued > 72*3600 {
		return initialAlphaGrant{}, denied
	}
	return g, nil
}

func admitInitialAlpha(raw []byte, a initialAlphaAuthority, role, artifact, index, archive receipt,
	clock func() time.Time, deadline time.Time) (verifiedInitialAlpha, error) {
	if clock == nil || deadline.IsZero() {
		return verifiedInitialAlpha{}, denied
	}
	g, err := readInitialAlpha(raw, a)
	now := clock()
	sum := sha256.Sum256(raw)
	r := g.Build.Release
	matches := func(got receipt, subject, digest, commit string) bool {
		return got.Protocol == 1 && got.RepositoryID == repositoryID &&
			got.Subject == subject && got.SHA256 == digest && got.SourceCommit == commit &&
			got.SignedAt > 0 && got.SignedAt <= now.Unix()
	}
	if err != nil || !now.Before(deadline) || now.Unix() >= g.Expires ||
		!matches(role, initialAlphaSubject, hex.EncodeToString(sum[:]), a.WorkflowCommit) ||
		role.SignedAt < g.Issued ||
		!matches(artifact, r.Asset, r.SHA256, r.Commit) ||
		!matches(index, "update-index.json", r.IndexSHA256, r.Commit) ||
		!matches(archive, r.Archive.Name, r.Archive.SHA256, r.Commit) ||
		artifact.SignedAt > role.SignedAt || index.SignedAt > role.SignedAt || archive.SignedAt > role.SignedAt {
		return verifiedInitialAlpha{}, denied
	}
	return verifiedInitialAlpha{workflowCommit: a.WorkflowCommit, statementSHA256: role.SHA256,
		build: g.Build, signedAt: role.SignedAt, expires: g.Expires}, nil
}
