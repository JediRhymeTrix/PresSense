package main

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"time"
)

const protectedDisposableCapsuleArgument = "--protected-disposable-capsule-v1"
const disposableCapsuleOperation = "windows-disposable-capsule-v1"

type disposableCapsuleCommand struct {
	Operation string                 `json:"operation"`
	Expected  disposableCapsuleScope `json:"expected"`
	Grant     []byte                 `json:"grant"`
	Bundle    []byte                 `json:"bundle"`
}

type disposableCapsuleProof struct {
	Protocol       string `json:"protocol"`
	GrantSHA256    string `json:"grant_sha256"`
	WorkflowCommit string `json:"workflow_commit"`
	ExpiresAt      int64  `json:"expires_at"`
}

func serveProtectedDisposableCapsule(ctx context.Context, in io.Reader, out io.Writer, deadline time.Time) error {
	current := func() bool { return ctx.Err() == nil && !deadline.IsZero() && time.Now().Before(deadline) }
	if !nonzeroDisposableHex(protectedDisposableCapsuleCommit, 40) || !current() {
		return denied
	}
	raw, err := io.ReadAll(io.LimitReader(in, maxRequest+1))
	if err != nil || len(raw) == 0 || len(raw) > maxRequest || !current() {
		return denied
	}
	var cmd disposableCapsuleCommand
	if json.Unmarshal(raw, &cmd) != nil || cmd.Operation != disposableCapsuleOperation {
		return denied
	}
	canonical, err := json.Marshal(cmd)
	if err != nil || !bytes.Equal(canonical, raw) || !current() {
		return denied
	}
	verified, err := verifyDisposableCapsule(ctx, cmd.Grant, cmd.Bundle, cmd.Expected, time.Now, deadline)
	if err != nil || !current() {
		return denied
	}
	proof := disposableCapsuleProof{disposableCapsuleOperation, verified.statement.SHA256,
		verified.statement.SourceCommit, verified.grant.Expires}
	response, err := json.Marshal(proof)
	if err != nil {
		return denied
	}
	return writeCurrentInitialAlphaResponse(ctx, out, response, proof.ExpiresAt, time.Now, deadline)
}
