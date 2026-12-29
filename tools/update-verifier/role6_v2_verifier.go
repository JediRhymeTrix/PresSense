package main

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"time"
)

const (
	protectedRole6V2Argument = "--protected-disposable-capsule-v2"
	role6V2Subject           = "windows-disposable-qualification-v2.json"
	role6V2Signer            = repositoryURI + "/.github/workflows/windows-disposable-qualification-v2.yml@" + sourceRef
	role6V2Predicate         = repositoryURI + "/attestations/windows-disposable-qualification/v2"
)

// Deliberately empty. Reviewed v2 workflow commission/lifecycle are not part
// of this verifier seam. The retired v1 pin can never enable this dispatch.
var protectedRole6V2SignerCommit string

// This is evidence only. It cannot grant native authority, mutate a profile,
// mint a writer, launch another program or revive the original owner lease.
func servePrivateRole6V2(ctx context.Context, in io.Reader, out io.Writer, wrapper time.Time,
	clock func() time.Time, ticks func() uint64) error {
	pin := protectedRole6V2SignerCommit
	if !nonzeroDisposableHex(pin, 40) || clock == nil || ticks == nil ||
		wrapper.IsZero() || ctx.Err() != nil || !clock().Before(wrapper) {
		return denied
	}
	raw, err := io.ReadAll(io.LimitReader(in, maxRole6V2PrivateRequest+1))
	defer clear(raw)
	if err != nil || ctx.Err() != nil || !clock().Before(wrapper) {
		return denied
	}
	cmd, err := decodePrivateRole6V2(raw)
	defer cmd.clearOwned()
	if err != nil {
		return denied
	}
	firstWall, firstTick := clock(), ticks()
	deadline, err := role6V2OriginalDeadline(cmd.Original, firstWall, firstTick, wrapper)
	if err != nil {
		return denied
	}
	ctx, stop := context.WithDeadline(ctx, deadline)
	defer stop()
	current := func() bool {
		now, tick := clock(), ticks()
		return ctx.Err() == nil && !now.Before(firstWall) && now.Before(deadline) &&
			now.Unix() < cmd.Original.OriginalExpires && tick >= firstTick && tick < cmd.Original.EffectiveCutoff
	}
	grant, err := matchRole6V2LocalBinding(cmd, firstWall)
	if err != nil || grant.SourceCommit != pin || !current() {
		return denied
	}
	digest := sha256.Sum256(cmd.Grant)
	want := hex.EncodeToString(digest[:])
	// The existing pinned Sigstore authentication path is the only way to
	// produce a decision; no unauthenticated proof, digest or fixture hook.
	proof, err := authenticateRole(ctx, request{1, role6V2Subject, want, pin, cmd.Bundle},
		role6V2Signer, role6V2Predicate, time.Time{})
	if err != nil || !current() || proof.Protocol != 1 || proof.RepositoryID != repositoryID ||
		proof.Subject != role6V2Subject || proof.SHA256 != want || proof.SourceCommit != pin ||
		proof.SignedAt < grant.Issued || proof.SignedAt >= grant.Expires || proof.SignedAt > clock().Unix() {
		return denied
	}
	response, err := json.Marshal(role6V2Decision{role6V2Operation, want, proof.SourceCommit, grant.Expires})
	if err != nil || !current() {
		return denied
	}
	response = append(response, '\n')
	n, err := out.Write(response)
	if err != nil || n != len(response) || !current() {
		return denied
	}
	return nil
}
