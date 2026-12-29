package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"io"
	"strings"
	"testing"
	"time"
)

type runnerSetupWriter func([]byte) (int, error)

func (w runnerSetupWriter) Write(p []byte) (int, error) { return w(p) }

func TestRunnerSetupCommandCanonicalFenceAndRetirement(t *testing.T) {
	now := time.Now()
	tick := uint64(100)
	wall := func() time.Time { return now }
	ticks := func() uint64 { return tick }
	e, salt, g, grant := setupFixture(t, now.Unix(), now.Unix()+10)
	cmd := runnerSetupCommand{runnerSetupMode, e, salt, grant, []byte("synthetic bundle")}
	encode := func(x runnerSetupCommand) []byte {
		b, err := json.Marshal(x)
		if err != nil {
			t.Fatal(err)
		}
		return b
	}
	raw := encode(cmd)
	previous := protectedPredecessorRunnerSetupSignerCommit
	defer func() { protectedPredecessorRunnerSetupSignerCommit = previous }()
	protectedPredecessorRunnerSetupSignerCommit = ""
	pin := strings.Repeat("d", 40)
	nativeBound := now.Add(8 * time.Second)
	sum := sha256.Sum256(grant)
	digest := hex.EncodeToString(sum[:])
	calls := 0
	late := false
	mock := func(_ context.Context, b, proof []byte, expect runnerSetupExpected, localSalt []byte,
		_ func() time.Time, _ func() uint64, bound time.Time) (verifiedRunnerSetup, error) {
		calls++
		if !bytes.Equal(b, grant) || !bytes.Equal(proof, cmd.Bundle) || expect != e ||
			!bytes.Equal(localSalt, salt) || !bound.Equal(now.Add(4*time.Second)) {
			t.Fatal("native setup payload, scope, or original bound changed")
		}
		if late {
			tick = e.Scope.OriginalCutoff
		}
		return verifiedRunnerSetup{digest, pin, g.Expires}, nil
	}
	run := func(in io.Reader, out io.Writer) error {
		return serveRunnerSetup(context.Background(), in, out, nativeBound, wall, ticks, mock)
	}
	var output bytes.Buffer
	if run(predecessorNeverRead{t}, &output) == nil || calls != 0 || output.Len() != 0 {
		t.Fatal("uncommissioned setup accepted input")
	}
	protectedPredecessorRunnerSetupSignerCommit = pin
	oldRole := cmd
	oldRole.Operation = predecessorPermitMode
	writerRole := cmd
	writerRole.Operation = disposableCapsuleOperation
	wrongSalt := cmd
	wrongSalt.Salt = make([]byte, 32)
	for _, b := range [][]byte{encode(oldRole), encode(writerRole), encode(wrongSalt), []byte("{}"),
		append(append([]byte(nil), raw...), '\n'), bytes.Repeat([]byte("X"), maxRequest+1)} {
		if run(bytes.NewReader(b), &output) == nil || calls != 0 || output.Len() != 0 {
			t.Fatal("bad local frame reached setup verifier")
		}
	}
	late = true
	if run(bytes.NewReader(raw), &output) == nil || calls != 1 || output.Len() != 0 {
		t.Fatal("at-cutoff auth printed success")
	}
	late = false
	tick = 100
	if run(bytes.NewReader(raw), &output) != nil || calls != 2 {
		t.Fatal("exact setup fixture did not finish")
	}
	want, err := json.Marshal(runnerSetupResponse{runnerSetupMode, digest, pin, g.Expires})
	if err != nil || !bytes.Equal(output.Bytes(), append(want, '\n')) {
		t.Fatal("setup reply is not exact public receipt")
	}
	if run(bytes.NewReader(raw), runnerSetupWriter(func(p []byte) (int, error) { return len(p) - 1, nil })) == nil {
		t.Fatal("partial child reply accepted")
	}
	if run(bytes.NewReader(raw), runnerSetupWriter(func(p []byte) (int, error) { tick = e.Scope.OriginalCutoff; return len(p), nil })) == nil {
		t.Fatal("late reply accepted; native must require zero exit")
	}
}

func TestRunnerSetupCommandNotRegisteredByDefault(t *testing.T) {
	// The platform-specific tagged dispatcher admits only its separately
	// commissioned role; the ordinary Linux/unit build must not handle it.
	if handled, _ := dispatchRunnerSetup([]string{protectedPredecessorPermitArgument}); handled {
		t.Fatal("setup dispatcher admits predecessor-only permit role")
	}
	if handled, _ := dispatchRunnerSetup([]string{protectedRunnerSetupArgument, "extra"}); handled {
		t.Fatal("setup dispatcher admits extra command-line data")
	}
}
