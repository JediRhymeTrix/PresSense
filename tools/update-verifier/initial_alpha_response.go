package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"time"
)

type initialAlphaResponse struct {
	Protocol                string      `json:"protocol"`
	RepositoryID            json.Number `json:"repository_id"`
	ReleaseID               uint64      `json:"release_id"`
	Tag                     string      `json:"tag"`
	SourceCommit            string      `json:"source_commit"`
	Target                  string      `json:"target"`
	IndexSHA256             string      `json:"index_sha256"`
	ManagedAsset            string      `json:"managed_asset"`
	ManagedAssetID          uint64      `json:"managed_asset_id"`
	ManagedSHA256           string      `json:"managed_sha256"`
	ManagedSize             uint64      `json:"managed_size"`
	EnrollmentAsset         string      `json:"enrollment_asset"`
	EnrollmentAssetID       uint64      `json:"enrollment_asset_id"`
	EnrollmentSHA256        string      `json:"enrollment_sha256"`
	EnrollmentSize          uint64      `json:"enrollment_size"`
	CoreManifestSHA256      string      `json:"core_manifest_sha256"`
	CoreInventorySHA256     string      `json:"core_inventory_sha256"`
	CoreRoles               [4]string   `json:"core_roles"`
	CompanionManifestSHA256 string      `json:"companion_manifest_sha256"`
	CompanionRoles          [3]string   `json:"companion_roles"`
	IssuerWorkflowCommit    string      `json:"issuer_workflow_commit"`
	IssuerStatementSHA256   string      `json:"issuer_statement_sha256"`
	SignedAt                int64       `json:"signed_at"`
	Expires                 int64       `json:"expires"`
}

// Only encode results from the supervised verification path. The response
// carries evidence, not authority: the native caller independently checks the
// exact process, receipt pipe, locally observed inventory, and original cutoff.
func encodeVerifiedInitialAlpha(proof verifiedInitialAlpha, clock func() time.Time, cutoff time.Time) ([]byte, error) {
	if clock == nil || cutoff.IsZero() || !exactInitialInventory(proof.build) ||
		!exactInitialRelease(proof.build.Release) ||
		!hash40.MatchString(proof.workflowCommit) ||
		!hash64.MatchString(proof.statementSHA256) ||
		proof.signedAt <= 0 || proof.expires <= proof.signedAt {
		return nil, denied
	}
	current := func() bool {
		now := clock()
		return now.Before(cutoff) && proof.signedAt <= now.Unix() && now.Unix() < proof.expires
	}
	if !current() {
		return nil, denied
	}
	core := sha256.New()
	_, _ = core.Write([]byte("PS-MANAGED-CATALOG-v1\x00"))
	for _, digest := range proof.build.Core {
		role, err := hex.DecodeString(digest)
		if err != nil {
			return nil, denied
		}
		_, _ = core.Write(role)
	}
	r := proof.build.Release
	response := initialAlphaResponse{
		Protocol: "initial-alpha-enrollment-v1", RepositoryID: json.Number(repositoryID), ReleaseID: r.ReleaseID,
		Tag: r.Tag, SourceCommit: r.Commit, Target: r.Target, IndexSHA256: r.IndexSHA256,
		ManagedAsset: r.Asset, ManagedAssetID: r.AssetID, ManagedSHA256: r.SHA256, ManagedSize: r.Size,
		EnrollmentAsset: r.Archive.Name, EnrollmentAssetID: r.Archive.AssetID,
		EnrollmentSHA256: r.Archive.SHA256, EnrollmentSize: r.Archive.Size,
		CoreManifestSHA256: proof.build.CoreManifest, CoreInventorySHA256: hex.EncodeToString(core.Sum(nil)),
		CoreRoles: proof.build.Core, CompanionManifestSHA256: proof.build.CompanionManifest,
		CompanionRoles: proof.build.Companions, IssuerWorkflowCommit: proof.workflowCommit,
		IssuerStatementSHA256: proof.statementSHA256, SignedAt: proof.signedAt, Expires: proof.expires,
	}
	data, err := json.Marshal(response)
	if err != nil || len(data) > 4096 || !current() {
		return nil, denied
	}
	return data, nil
}

// Carry commission expiration across the verifier process boundary. Do not
// renew local cutoff or turn its monotonic value into a UTC authority claim.
func boundInitialAlphaExpiry(proof verifiedInitialAlpha, commissionExpiry int64) (verifiedInitialAlpha, error) {
	if commissionExpiry <= proof.signedAt {
		return verifiedInitialAlpha{}, denied
	}
	if commissionExpiry < proof.expires {
		proof.expires = commissionExpiry
	}
	if proof.expires <= proof.signedAt {
		return verifiedInitialAlpha{}, denied
	}
	return proof, nil
}
