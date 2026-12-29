package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"time"
)

const protectedPredecessorPermitArgument = "--protected-predecessor-permit-commitment-v1"

type predecessorPermitCommand struct {
	Operation string                 `json:"operation"`
	Expected  predecessorPermitScope `json:"expected"`
	Salt      []byte                 `json:"salt"`
	Grant     []byte                 `json:"grant"`
	Bundle    []byte                 `json:"bundle"`
}

type predecessorPermitResponse struct {
	Protocol       string `json:"protocol"`
	GrantSHA256    string `json:"grant_sha256"`
	WorkflowCommit string `json:"workflow_commit"`
	ExpiresAt      int64  `json:"expires_at"`
}

type predecessorPermitAuthentication func(context.Context, []byte, []byte, predecessorPermitScope, []byte,
	func() time.Time, time.Time) (verifiedPredecessorPermit, error)

func readPredecessorPermitCommand(raw []byte) (predecessorPermitCommand, error) {
	var cmd predecessorPermitCommand
	if len(raw) == 0 || len(raw) > maxRequest || json.Unmarshal(raw, &cmd) != nil ||
		cmd.Operation != predecessorPermitMode || len(cmd.Salt) != 32 || len(cmd.Grant) == 0 || len(cmd.Grant) > 4096 ||
		len(cmd.Bundle) == 0 || len(cmd.Bundle) > maxRequest {
		return predecessorPermitCommand{}, denied
	}
	canonical, err := json.Marshal(cmd)
	defer clear(canonical)
	if err != nil || !bytes.Equal(canonical, raw) {
		clear(cmd.Salt)
		return predecessorPermitCommand{}, denied
	}
	return cmd, nil
}

// Evidence only: verification can never open a file, start a predecessor,
// or mint a writer. A later consumer still owns the original native scope.
func serveProtectedPredecessorPermit(ctx context.Context, in io.Reader, out io.Writer,
	wrapperDeadline time.Time, clock func() time.Time, ticks func() uint64,
	authenticate predecessorPermitAuthentication) error {
	pin := protectedPredecessorCommitmentSignerCommit
	if !nonzeroDisposableHex(pin, 40) || clock == nil || ticks == nil || authenticate == nil ||
		wrapperDeadline.IsZero() || ctx.Err() != nil || !clock().Before(wrapperDeadline) {
		return denied
	}
	raw, err := io.ReadAll(io.LimitReader(in, maxRequest+1))
	if err != nil || ctx.Err() != nil || !clock().Before(wrapperDeadline) {
		return denied
	}
	// Best-effort clear only buffers we own; this is not a promise of
	// wiping all Go runtime copies. None of these bytes is logged.
	defer clear(raw)
	cmd, err := readPredecessorPermitCommand(raw)
	defer clear(cmd.Salt)
	firstWall := clock()
	firstTick := ticks()
	if err != nil || firstTick == 0 || firstTick >= cmd.Expected.OriginalCutoff {
		return denied
	}
	if !firstWall.Before(wrapperDeadline) {
		return denied
	}
	nativeDeadline := wrapperDeadline
	// Bound conversion to avoid overflowing Duration when a hostile input
	// claims a huge unsigned cutoff. The wrapper always caps later clock work.
	if ms := cmd.Expected.OriginalCutoff - firstTick; ms < 12_000 {
		if earlier := firstWall.Add(time.Duration(ms) * time.Millisecond); earlier.Before(nativeDeadline) {
			nativeDeadline = earlier
		}
	}
	ctx, stop := context.WithDeadline(ctx, nativeDeadline)
	defer stop()
	current := func() bool {
		now, tick := clock(), ticks()
		return ctx.Err() == nil && !now.Before(firstWall) && now.Before(nativeDeadline) &&
			tick >= firstTick && tick < cmd.Expected.OriginalCutoff
	}
	if !current() {
		return denied
	}
	permit, err := readPredecessorPermit(cmd.Grant, cmd.Expected, cmd.Salt)
	if err != nil || !current() || clock().Unix() < permit.Issued || clock().Unix() >= permit.Expires {
		return denied
	}
	proof, err := authenticate(ctx, cmd.Grant, cmd.Bundle, cmd.Expected, cmd.Salt, clock, nativeDeadline)
	grantSHA := sha256.Sum256(cmd.Grant)
	if err != nil || !current() || proof.permit != permit ||
		proof.statement.Subject != predecessorPermitSubject || proof.statement.SourceCommit != pin ||
		proof.statement.Protocol != 1 || proof.statement.RepositoryID != repositoryID ||
		proof.statement.SHA256 != hex.EncodeToString(grantSHA[:]) || proof.permit.Expires <= clock().Unix() {
		return denied
	}
	response, err := json.Marshal(predecessorPermitResponse{
		predecessorPermitMode, proof.statement.SHA256, proof.statement.SourceCommit, proof.permit.Expires,
	})
	if err != nil || !current() || proof.permit.Expires <= clock().Unix() {
		return denied
	}
	// The native side requires exact bytes, EOF and a clean child exit. A
	// partial response, canceled child, or late write cannot be a receipt.
	response = append(response, '\n')
	n, err := out.Write(response)
	if err != nil || n != len(response) || !current() || proof.permit.Expires <= clock().Unix() {
		return denied
	}
	return nil
}
