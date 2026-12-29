package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"time"
)

const alphaCommissionSigner = repositoryURI + "/.github/workflows/initial-alpha-commissioning.yml@" + sourceRef
const alphaCommissionSubject = "initial-alpha-commissioning.json"
const alphaCommissionPredicate = repositoryURI + "/attestations/initial-alpha-commissioning/v1"
const alphaCommissionProtocol = "initial-alpha-commissioning-v1"

// Only a separately approved build may replace the empty pin with an
// independently enrolled exact workflow commit. No profiles or keys baked in;
// the detached profile can bind the measured verifier's final bytes.
// Set only by an independently measured protected build link step (-X).
// Do not add a runtime setter or interpret configuration/env as a pin.
var protectedAlphaCommissionCommit string

func validAlphaCommissionPin(pin string) bool {
	return hash40.MatchString(pin) && pin != "0000000000000000000000000000000000000000"
}

type alphaCommission struct {
	Protocol        string
	RepositoryID    string
	Authority       initialAlphaAuthority
	Issued, Expires int64
}

func openAlphaCommission(raw []byte, proof receipt, pin string, now time.Time) (alphaCommission, error) {
	var p alphaCommission
	if !validAlphaCommissionPin(pin) || len(raw) == 0 || len(raw) > 8192 || json.Unmarshal(raw, &p) != nil {
		return p, denied
	}
	canonical, err := json.Marshal(p)
	sum := sha256.Sum256(raw)
	if err != nil || !bytes.Equal(raw, canonical) || proof.Protocol != 1 ||
		proof.RepositoryID != repositoryID || proof.Subject != alphaCommissionSubject ||
		proof.SourceCommit != pin || proof.SHA256 != hex.EncodeToString(sum[:]) ||
		p.Protocol != alphaCommissionProtocol || p.RepositoryID != repositoryID ||
		!hash40.MatchString(p.Authority.WorkflowCommit) ||
		p.Authority.Held.Release != p.Authority.Immutable || !exactInitialRelease(p.Authority.Immutable) ||
		!exactInitialInventory(p.Authority.Held) || p.Issued <= 0 || proof.SignedAt < p.Issued ||
		proof.SignedAt > now.Unix() || p.Expires <= now.Unix() || p.Expires-p.Issued > 72*3600 {
		return p, denied
	}
	return p, nil
}

func authenticatedAlphaCommission(ctx context.Context, session *firstRoleTrust, raw, b []byte, pin string, deadline time.Time) (alphaCommission, error) {
	if session == nil || !validAlphaCommissionPin(pin) || len(raw) == 0 || len(raw) > 8192 || len(b) == 0 || len(b) > maxRequest ||
		deadline.IsZero() || !time.Now().Before(deadline) || ctx.Err() != nil {
		return alphaCommission{}, denied
	}
	sum := sha256.Sum256(raw)
	req := request{1, alphaCommissionSubject, hex.EncodeToString(sum[:]), pin, b}
	proof, err := authenticateUsing(ctx, session, req, alphaCommissionSigner, alphaCommissionPredicate, time.Time{})
	now := time.Now()
	if err != nil || ctx.Err() != nil || !now.Before(deadline) {
		return alphaCommission{}, denied
	}
	return openAlphaCommission(raw, proof, pin, now)
}
