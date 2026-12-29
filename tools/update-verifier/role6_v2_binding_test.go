package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

func role6V2LocalFixture(t *testing.T) role6V2Command {
	t.Helper()
	e := role6ExpectedFixture()
	bucket := func(ch string) string { return strings.Repeat(ch, 64) }
	id := func(ch string, v uint64) disposableNativeFileID {
		return disposableNativeFileID{v, strings.Repeat(ch, 32)}
	}
	leaf := role6V2PrivateLeaf{role6V2PrivateSchema, role6V2PrivateScope{
		SourceCommit: e.SourceCommit, SourceTree: e.SourceTree, WorkflowCommit: e.SourceCommit,
		ProductManifest: bucket("a"),
		Challenge:       bucket("1"), Catalog: bucket("2"), Profile: bucket("3"), Launcher: bucket("4"),
		Root: id("1", 11), Previous: id("2", 11), Candidate: id("3", 11), ProfileRecord: id("4", 11),
		ExcludedRoot: id("5", 11), ExcludedProfile: id("6", 11), Installation: bucket("5"),
		ApprovedRelease: bucket("6"), PreviousSlot: bucket("7"), NextSlot: bucket("8"),
		OriginalCutoff: 9000, Creation: 2000, ConsentGeneration: 2, PID: 3, Session: 4,
	}}
	native, err := json.Marshal(leaf)
	if err != nil {
		t.Fatal("cannot construct synthetic local fixture")
	}
	salt := make([]byte, 32)
	for i := range salt {
		salt[i] = byte(i + 1)
	}
	h := sha256.New()
	_, _ = h.Write([]byte(role6V2PrivateDomain))
	_, _ = h.Write(salt)
	_, _ = h.Write(native)
	e.Role6Commitment = hex.EncodeToString(h.Sum(nil))
	approval, _ := json.Marshal(role6V2ApprovalLeaf{"presense-disposable-reviewed-commitment-v2", e.SourceCommit,
		e.SourceTree, e.Role6Commitment, e.Issued, e.Expires})
	a := sha256.Sum256(approval)
	e.ApprovalArtifactDigest = hex.EncodeToString(a[:])
	grant, _ := json.Marshal(e)
	return role6V2Command{Operation: role6V2Operation, Expected: e, Original: role6V2Original{9000, 8000, e.Issued, e.Expires},
		Native: native, Salt: salt, Grant: grant}
}

func TestRole6V2LocalBindingBeforeAttestation(t *testing.T) {
	now := time.Unix(1200, 0)
	cmd := role6V2LocalFixture(t)
	t.Cleanup(cmd.clearOwned)
	if _, err := matchRole6V2LocalBinding(cmd, now); err != nil {
		t.Fatal("coherent synthetic local binding denied")
	}
	for label, mutate := range map[string]func(*role6V2Command){
		"salt": func(c *role6V2Command) { c.Salt[0] ^= 1 },
		"changed private product record": func(c *role6V2Command) {
			c.Native = []byte(strings.Replace(string(c.Native), strings.Repeat("a", 64), strings.Repeat("b", 64), 1))
		},
		"absent private product record": func(c *role6V2Command) {
			c.Native = []byte(strings.Replace(string(c.Native), `"ProductManifest":"`+strings.Repeat("a", 64)+`",`, "", 1))
		},
		"original clock": func(c *role6V2Command) { c.Original.OriginalCutoff++ },
		"UTC expiry":     func(c *role6V2Command) { c.Original.OriginalExpires++ },
		"native PID":     func(c *role6V2Command) { c.Native = []byte(strings.Replace(string(c.Native), `"PID":3`, `"PID":5`, 1)) },
		"unexpected native field": func(c *role6V2Command) {
			c.Native = []byte(strings.Replace(string(c.Native), `"Session":4`, `"Session":4,"Alias":1`, 1))
		},
		"independent owner": func(c *role6V2Command) { c.Expected.OwnerRunWitnessDigest = strings.Repeat("1", 64) },
		"legacy grant": func(c *role6V2Command) {
			c.Grant = []byte(strings.Replace(string(c.Grant), role6PublicEnvelopeMode, "windows-disposable-qualification-v1", 1))
		},
	} {
		t.Run(label, func(t *testing.T) {
			next := role6V2LocalFixture(t)
			t.Cleanup(next.clearOwned)
			mutate(&next)
			if _, err := matchRole6V2LocalBinding(next, now); err == nil {
				t.Fatal("mismatched local binding admitted")
			}
		})
	}
}

func TestRole6V2OriginalDeadlineNeverExtends(t *testing.T) {
	now := time.Unix(1200, 0)
	wrapper := now.Add(12 * time.Second)
	original := role6V2Original{20_000, 10_000, 1199, 1205}
	want := now.Add(4 * time.Second)
	if got, err := role6V2OriginalDeadline(original, now, 6000, wrapper); err != nil || !got.Equal(want) {
		t.Fatal("shorter effective monotonic limit not retained")
	}
	if got, err := role6V2OriginalDeadline(original, now, 3000, wrapper); err != nil || !got.Equal(now.Add(5*time.Second)) {
		t.Fatal("shorter original UTC limit not retained")
	}
	if got, err := role6V2OriginalDeadline(original, now, 3000, now.Add(time.Second)); err != nil || !got.Equal(now.Add(time.Second)) {
		t.Fatal("shorter wrapper limit not retained")
	}
	for _, x := range []struct {
		lease role6V2Original
		tick  uint64
	}{
		{original, 0}, {original, 10_000}, {original, 10_001},
		{role6V2Original{20_000, 20_001, 1199, 1205}, 6000},
		{role6V2Original{20_000, 10_000, 1201, 1205}, 6000},
		{role6V2Original{20_000, 10_000, 1199, 1200}, 6000},
	} {
		if _, err := role6V2OriginalDeadline(x.lease, now, x.tick, wrapper); err == nil {
			t.Fatal("invalid original lease admitted")
		}
	}
}
