package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"time"
)

// No command dispatch or native enrollment is wired here. Always use the
// existing trusted supervisor and never call an executable from the package.
func verifyInitialAlpha(ctx context.Context, session *firstRoleTrust, raw, roleBundle, artifactBundle, indexBundle, archiveBundle []byte,
	a initialAlphaAuthority, clock func() time.Time, deadline time.Time) (verifiedInitialAlpha, error) {
	grant, err := readInitialAlpha(raw, a)
	if session == nil || err != nil || clock == nil || deadline.IsZero() || !clock().Before(deadline) ||
		len(roleBundle) == 0 || len(roleBundle) > maxRequest ||
		len(artifactBundle) == 0 || len(artifactBundle) > maxRequest ||
		len(indexBundle) == 0 || len(indexBundle) > maxRequest || len(archiveBundle) == 0 || len(archiveBundle) > maxRequest {
		return verifiedInitialAlpha{}, denied
	}
	ctx, cancel := context.WithDeadline(ctx, deadline)
	defer cancel()
	r := grant.Build.Release
	artifact, err := authenticateUsing(ctx, session, request{1, r.Asset, r.SHA256, r.Commit, artifactBundle}, signer, predicate, time.Time{})
	if err != nil {
		return verifiedInitialAlpha{}, denied
	}
	index, err := authenticateUsing(ctx, session, request{1, "update-index.json", r.IndexSHA256, r.Commit, indexBundle}, signer, predicate, time.Time{})
	if err != nil {
		return verifiedInitialAlpha{}, denied
	}
	archive, err := authenticateUsing(ctx, session, request{1, r.Archive.Name, r.Archive.SHA256, r.Commit, archiveBundle}, signer, predicate, time.Time{})
	if err != nil {
		return verifiedInitialAlpha{}, denied
	}
	sum := sha256.Sum256(raw)
	role, err := authenticateUsing(ctx, session, request{1, initialAlphaSubject, hex.EncodeToString(sum[:]), a.WorkflowCommit, roleBundle},
		initialAlphaSigner, initialAlphaPredicate, time.Time{})
	if err != nil || ctx.Err() != nil {
		return verifiedInitialAlpha{}, denied
	}
	return admitInitialAlpha(raw, a, role, artifact, index, archive, clock, deadline)
}
