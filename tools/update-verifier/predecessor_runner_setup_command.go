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

const protectedRunnerSetupArgument = "--protected-predecessor-runner-setup-v1"

type runnerSetupCommand struct {
	Operation string              `json:"operation"`
	Expected  runnerSetupExpected `json:"expected"`
	Salt      []byte              `json:"salt"`
	Grant     []byte              `json:"grant"`
	Bundle    []byte              `json:"bundle"`
}

type runnerSetupResponse struct {
	Protocol       string `json:"protocol"`
	GrantSHA256    string `json:"grant_sha256"`
	WorkflowCommit string `json:"workflow_commit"`
	ExpiresAt      int64  `json:"expires_at"`
}

type runnerSetupAuthentication func(context.Context, []byte, []byte, runnerSetupExpected, []byte,
	func() time.Time, func() uint64, time.Time) (verifiedRunnerSetup, error)

func readRunnerSetupCommand(raw []byte) (runnerSetupCommand, error) {
	var c runnerSetupCommand
	if len(raw) == 0 || len(raw) > maxRequest {
		return runnerSetupCommand{}, denied
	}
	if json.Unmarshal(raw, &c) != nil || c.Operation != runnerSetupMode || len(c.Salt) != 32 ||
		len(c.Grant) == 0 || len(c.Grant) > 4096 || len(c.Bundle) == 0 || len(c.Bundle) > maxRequest {
		clear(c.Salt)
		return runnerSetupCommand{}, denied
	}
	canonical, err := json.Marshal(c)
	defer clear(canonical)
	if err != nil || !bytes.Equal(canonical, raw) {
		clear(c.Salt)
		return runnerSetupCommand{}, denied
	}
	return c, nil
}

// Only a private, bounded native verifier child uses this command. The pipe
// carries private scope locally, never to the SDK. Its result is receipt-only
// and cannot arm a provider, transfer custody, authorize Quit, or mint writes.
func serveRunnerSetup(ctx context.Context, in io.Reader, out io.Writer, bound time.Time,
	clock func() time.Time, ticks func() uint64, authenticate runnerSetupAuthentication) error {
	pin := protectedPredecessorRunnerSetupSignerCommit
	if !nonzeroDisposableHex(pin, 40) || clock == nil || ticks == nil || authenticate == nil ||
		bound.IsZero() || ctx.Err() != nil {
		return denied
	}
	start, startTick := clock(), ticks()
	if startTick == 0 || !start.Before(bound) {
		return denied
	}
	// The native controller bounds blocking IO with its existing child Job,
	// pipe handles and deadline. This process has no alternative input/exit lane.
	raw, err := io.ReadAll(io.LimitReader(in, maxRequest+1))
	defer clear(raw)
	if err != nil || ctx.Err() != nil {
		return denied
	}
	c, err := readRunnerSetupCommand(raw)
	defer clear(c.Salt)
	if err != nil {
		return denied
	}
	firstWall, firstTick := clock(), ticks()
	original := c.Expected.Scope.OriginalCutoff
	if firstWall.Before(start) || !firstWall.Before(bound) || firstTick < startTick || firstTick >= original {
		return denied
	}
	g, err := readRunnerSetupEnvelope(c.Grant, c.Expected, c.Salt)
	if err != nil || firstWall.Unix() < g.Issued || firstWall.Unix() >= g.Expires {
		return denied
	}
	for _, earlier := range []time.Time{start.Add(12 * time.Second), time.Unix(g.Expires, 0)} {
		if earlier.Before(bound) {
			bound = earlier
		}
	}
	if remaining := original - firstTick; remaining < 12_000 {
		if earlier := firstWall.Add(time.Duration(remaining) * time.Millisecond); earlier.Before(bound) {
			bound = earlier
		}
	}
	ctx, cancel := context.WithDeadline(ctx, bound)
	defer cancel()
	current := func() bool {
		now, tick := clock(), ticks()
		return ctx.Err() == nil && !now.Before(firstWall) && now.Before(bound) && tick >= firstTick && tick < original
	}
	if !current() {
		return denied
	}
	got, err := authenticate(ctx, c.Grant, c.Bundle, c.Expected, c.Salt, clock, ticks, bound)
	grant := sha256.Sum256(c.Grant)
	if err != nil || !current() || got.publicCommitmentSHA256 != hex.EncodeToString(grant[:]) ||
		got.workflowCommit != pin || got.expires != g.Expires {
		return denied
	}
	reply, err := json.Marshal(runnerSetupResponse{runnerSetupMode, got.publicCommitmentSHA256, got.workflowCommit, got.expires})
	if err != nil || !current() {
		return denied
	}
	reply = append(reply, '\n')
	n, err := out.Write(reply)
	// A late-write or partial reply cannot be accepted: native independently
	// checks byte-for-byte shape, EOF, zero child exit and original scope.
	if err != nil || n != len(reply) || !current() {
		return denied
	}
	return nil
}
