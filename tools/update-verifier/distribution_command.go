package main

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"time"
)

const protectedDistributionArgument = "--protected-distribution-v1"
const distributionOperation = "verify-distribution-v1"
const distributionInputLimit = 2 * maxRequest

// A separately reviewed product build must pin the exact protected distribution
// workflow. Neither the request, GitHub release metadata, nor an environment
// setting can supply a pin. A normal build has no active distribution command.
const protectedDistributionWorkflowCommit = ""
const zeroDistributionWorkflowCommit = "0000000000000000000000000000000000000000"

type distributionCommand struct {
	Operation string          `json:"operation"`
	Statement json.RawMessage `json:"statement"`
	Bundle    json.RawMessage `json:"bundle"`
}

// This role only verifies a signed statement. The caller must independently
// keep the enrolled role image and original bounded pipe/job, require exact
// EOF and zero exit, and match immutable release evidence plus durable local
// distribution admission. Invocation of this role never grants an install.
func serveProtectedDistribution(ctx context.Context, in io.Reader, out io.Writer,
	workflowPin string, deadline time.Time) error {
	current := func() bool { return ctx.Err() == nil && !deadline.IsZero() && time.Now().Before(deadline) }
	if !hash40.MatchString(workflowPin) || workflowPin == zeroDistributionWorkflowCommit || !current() {
		return denied
	}
	raw, err := io.ReadAll(io.LimitReader(in, distributionInputLimit+1))
	if err != nil || len(raw) == 0 || len(raw) > distributionInputLimit || !current() {
		return denied
	}
	var cmd distributionCommand
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if dec.Decode(&cmd) != nil || dec.Decode(new(any)) != io.EOF || cmd.Operation != distributionOperation {
		return denied
	}
	canonical, err := json.Marshal(cmd)
	if err != nil || !bytes.Equal(canonical, raw) || !current() {
		return denied
	}
	proof, err := verifyDistributionWire(ctx, cmd.Statement, cmd.Bundle, workflowPin, time.Now, deadline)
	if err != nil || !current() {
		return denied
	}
	response, err := json.Marshal(proof)
	if err != nil {
		return denied
	}
	// Same bounded full response and before/after expiry checks as the existing
	// protected Alpha role. A late write can't be accepted by a zero-exit caller.
	return writeCurrentInitialAlphaResponse(ctx, out, response, proof.ExpiresAt, time.Now, deadline)
}
