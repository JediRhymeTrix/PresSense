package main

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"time"
)

const protectedInitialAlphaArgument = "--protected-initial-alpha-v1"

const initialAlphaOperation = "initial-alpha-enrollment-v1"
const initialAlphaInputLimit = 7 * maxRequest

type initialAlphaCommand struct {
	Commission       json.RawMessage `json:"commission"`
	CommissionBundle json.RawMessage `json:"commission_bundle"`
	Operation        string          `json:"operation"`
	Statement        json.RawMessage `json:"statement"`
	RoleBundle       json.RawMessage `json:"role_bundle"`
	ArtifactBundle   json.RawMessage `json:"artifact_bundle"`
	IndexBundle      json.RawMessage `json:"index_bundle"`
	ArchiveBundle    json.RawMessage `json:"archive_bundle"`
}

// The explicit role is recognized by the normal binary but denied unless a
// separately provisioned protected build supplies authority; pins never arrive
// on the stream. No fallback to ordinary build provenance, fixture trust or stdout on denial.
func serveProtectedInitialAlpha(ctx context.Context, in io.Reader, out io.Writer, commissionPin string, deadline time.Time) error {
	if !validAlphaCommissionPin(commissionPin) || deadline.IsZero() || !time.Now().Before(deadline) || ctx.Err() != nil {
		return denied
	}
	raw, err := io.ReadAll(io.LimitReader(in, initialAlphaInputLimit+1))
	if err != nil || len(raw) == 0 || len(raw) > initialAlphaInputLimit {
		return denied
	}
	var cmd initialAlphaCommand
	dec := json.NewDecoder(bytes.NewReader(raw))
	dec.DisallowUnknownFields()
	if dec.Decode(&cmd) != nil || dec.Decode(new(any)) != io.EOF || cmd.Operation != initialAlphaOperation {
		return denied
	}
	canonical, err := json.Marshal(cmd)
	if err != nil || !bytes.Equal(canonical, raw) {
		return denied
	}
	if len(cmd.Commission) == 0 || len(cmd.Commission) > 8192 || len(cmd.CommissionBundle) == 0 ||
		len(cmd.CommissionBundle) > maxRequest || ctx.Err() != nil || !time.Now().Before(deadline) {
		return denied
	}
	ctx, cancel := context.WithDeadline(ctx, deadline)
	defer cancel()
	var session firstRoleTrust
	commission, err := authenticatedAlphaCommission(ctx, &session, cmd.Commission, cmd.CommissionBundle, commissionPin, deadline)
	if err != nil {
		return denied
	}
	proof, err := verifyInitialAlpha(ctx, &session, cmd.Statement, cmd.RoleBundle, cmd.ArtifactBundle, cmd.IndexBundle, cmd.ArchiveBundle, commission.Authority, time.Now, deadline)
	if err != nil || ctx.Err() != nil {
		return denied
	}
	proof, err = boundInitialAlphaExpiry(proof, commission.Expires)
	if err != nil {
		return denied
	}
	response, err := encodeVerifiedInitialAlpha(proof, time.Now, deadline)
	if err != nil || ctx.Err() != nil || !time.Now().Before(deadline) || time.Now().Unix() >= proof.expires {
		return denied
	}
	return writeCurrentInitialAlphaResponse(ctx, out, response, proof.expires, time.Now, deadline)
}

// Receipt bytes from a late write are not accepted by the caller: it also
// requires the exact protected process to move to a successful zero exit.
func writeCurrentInitialAlphaResponse(ctx context.Context, out io.Writer, response []byte,
	expiry int64, clock func() time.Time, deadline time.Time) error {
	if clock == nil || deadline.IsZero() || len(response) == 0 || len(response) > 4096 {
		return denied
	}
	current := func() bool { now := clock(); return ctx.Err() == nil && now.Before(deadline) && now.Unix() < expiry }
	if !current() {
		return denied
	}
	n, err := out.Write(response)
	if err != nil || n != len(response) || !current() {
		return denied
	}
	return nil
}
