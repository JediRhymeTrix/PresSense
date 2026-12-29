package main

import (
	"context"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

func TestDisposableCapsuleCanonicalScope(t *testing.T) {
	h := strings.Repeat("1", 64)
	id := func(s string) disposableNativeFileID { return disposableNativeFileID{7, strings.Repeat(s, 32)} }
	e := disposableCapsuleScope{SourceCommit: h[:40], SourceTree: h[:40], Challenge: h, Catalog: h, Profile: h, Launcher: h,
		InstallationExclusion: h, ApprovalArtifactDigest: h, OwnerRunWitnessDigest: h, Root: id("1"), Previous: id("2"), Candidate: id("3"), ProfileRecord: id("4"),
		Installation: h, ApprovedRelease: h, PreviousSlot: h, NextSlot: strings.Repeat("2", 64), OriginalCutoff: 88, Creation: 19, ConsentGeneration: 6,
		PID: 8, Session: 3, WorkflowRun: 41, KickoffRun: 40, ApprovalEnvironment: 99}
	now := time.Now()
	g := disposableCapsule{"windows-disposable-qualification-v1", e, now.Unix() - 5, now.Unix() + 45}
	raw, _ := json.Marshal(g)
	if _, err := readDisposableCapsule(raw, e); err != nil {
		t.Fatal(err)
	}
	if _, err := verifyDisposableCapsule(context.Background(), raw, []byte{1}, e, time.Now, now.Add(time.Minute)); err == nil {
		t.Fatal("unprovisioned verifier accepted")
	}
	for _, f := range []func(*disposableCapsule){
		func(g *disposableCapsule) { g.Mode = "initial-alpha-enrollment-v1" },
		func(g *disposableCapsule) { g.Scope.ProfileRecord.File = g.Scope.Root.File },
		func(g *disposableCapsule) { g.Scope.Candidate.Volume++ },
		func(g *disposableCapsule) { g.Scope.OriginalCutoff++ },
		func(g *disposableCapsule) { g.Scope.InstallationExclusion = strings.Repeat("0", 64) },
		func(g *disposableCapsule) { g.Scope.WorkflowRun = g.Scope.KickoffRun },
		func(g *disposableCapsule) { g.Expires = g.Issued + 901 },
	} {
		modified := g
		f(&modified)
		raw, _ := json.Marshal(modified)
		if _, err := readDisposableCapsule(raw, e); err == nil {
			t.Fatalf("accepted crossed scope: %+v", modified)
		}
	}
	if _, err := readDisposableCapsule(append(raw, '\n'), e); err == nil {
		t.Fatal("accepted noncanonical trailing byte")
	}
}
