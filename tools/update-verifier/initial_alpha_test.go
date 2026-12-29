package main

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strings"
	"testing"
	"time"
)

func TestInitialAlphaRequiresExactSeparateSubjectsAndPins(t *testing.T) {
	fill := func(c string) string { return strings.Repeat(c, 64) }
	now := time.Unix(1700000000, 0)
	r := initialAlphaRelease{initialAlphaArchive{"PresSense-v0.2.0-alpha.18-windows-x64-first-enrollment.zip", fill("e"), 103, 200}, "v0.2.0-alpha.18", strings.Repeat("a", 40),
		"PresSense-v0.2.0-alpha.18-windows-x64-managed.zip", fill("1"), fill("2"),
		initialAlphaTarget, 101, 102, 100}
	b := initialAlphaBuild{r, fill("3"), fill("4"), [4]string{fill("5"), fill("6"), fill("7"), fill("8")},
		[3]string{fill("9"), fill("a"), fill("b")}}
	g := initialAlphaGrant{b, now.Unix() - 100, now.Unix() + 100}
	a := initialAlphaAuthority{strings.Repeat("c", 40), r, b}
	clock := func() time.Time { return now }
	proof := func(raw []byte) receipt {
		sum := sha256.Sum256(raw)
		return receipt{1, initialAlphaSubject, hex.EncodeToString(sum[:]), a.WorkflowCommit, repositoryID, now.Unix() - 1}
	}
	artifact := receipt{1, r.Asset, r.SHA256, r.Commit, repositoryID, now.Unix() - 2}
	index := receipt{1, "update-index.json", r.IndexSHA256, r.Commit, repositoryID, now.Unix() - 2}
	archive := receipt{1, r.Archive.Name, r.Archive.SHA256, r.Commit, repositoryID, now.Unix() - 2}
	raw, _ := json.Marshal(g)
	role := proof(raw)

	type vector struct {
		grant                          []byte
		authority                      initialAlphaAuthority
		role, artifact, index, archive receipt
		cutoff                         time.Time
	}
	base := vector{raw, a, role, artifact, index, archive, now.Add(time.Second)}
	check := func(name string, accept bool, mutate func(*vector)) {
		t.Helper()
		t.Run(name, func(t *testing.T) {
			x := base
			mutate(&x)
			got, err := admitInitialAlpha(x.grant, x.authority, x.role, x.artifact, x.index, x.archive, clock, x.cutoff)
			if accept && err == nil {
				out, encodeErr := encodeVerifiedInitialAlpha(got, clock, x.cutoff)
				var wire initialAlphaResponse
				if encodeErr != nil || json.Unmarshal(out, &wire) != nil ||
					wire.RepositoryID != repositoryID || wire.Protocol != "initial-alpha-enrollment-v1" ||
					wire.EnrollmentSHA256 != r.Archive.SHA256 || wire.CoreRoles[0] != b.Core[0] ||
					!hash64.MatchString(wire.CoreInventorySHA256) || wire.IssuerStatementSHA256 != role.SHA256 {
					t.Fatalf("exact admitted content not reflected in protected encoding: %v", encodeErr)
				}
				shortened, boundErr := boundInitialAlphaExpiry(got, now.Unix()+1)
				shortWire, shortErr := encodeVerifiedInitialAlpha(shortened, clock, x.cutoff)
				var effective initialAlphaResponse
				if boundErr != nil || shortErr != nil || json.Unmarshal(shortWire, &effective) != nil ||
					effective.Expires != now.Unix()+1 || effective.Expires >= wire.Expires {
					t.Fatal("commission expiry did not bound emitted signed receipt")
				}
				if deniedWire, err := encodeVerifiedInitialAlpha(shortened, func() time.Time { return time.Unix(effective.Expires, 0) }, x.cutoff.Add(time.Second)); err == nil || len(deniedWire) != 0 {
					t.Fatal("exact effective expiry emitted a receipt")
				}
				calls := 0
				late := func() time.Time {
					calls++
					if calls == 1 {
						return now
					}
					return x.cutoff
				}
				if delayed, err := encodeVerifiedInitialAlpha(got, late, x.cutoff); err == nil || len(delayed) != 0 {
					t.Fatal("late encoding disclosed a positive verifier response")
				}
			}
			if (err == nil) != accept {
				t.Fatalf("accept = %v, error = %v", err == nil, err)
			}
		})
	}
	check("exact", true, func(*vector) {})
	check("absent-policy", false, func(v *vector) { v.authority.WorkflowCommit = "" })
	check("different-workflow-revision", false, func(v *vector) { v.role.SourceCommit = strings.Repeat("d", 40) })
	check("production-asset-or-beta-predicate-role", false, func(v *vector) { v.role.Subject = "update-distribution.json" })
	check("different-immutable-asset-ID", false, func(v *vector) { v.authority.Immutable.AssetID++ })
	check("different-loader-bytes", false, func(v *vector) { v.authority.Held.Core[0] = fill("c") })
	check("wrong-repo", false, func(v *vector) { v.role.RepositoryID = "1" })
	check("wrong-enrollment-archive-proof", false, func(v *vector) { v.archive.SHA256 = fill("d") })
	check("missing-index", false, func(v *vector) { v.index = receipt{} })
	check("wrong-artifact-digest", false, func(v *vector) { v.artifact.SHA256 = fill("d") })
	check("later-artifact", false, func(v *vector) { v.artifact.SignedAt = now.Unix() })
	check("expired-local-consent", false, func(v *vector) { v.cutoff = now })
	check("noncanonical", false, func(v *vector) { v.grant = append([]byte(" "), v.grant...); v.role = proof(v.grant) })
	check("expired-signed-grant", false, func(v *vector) {
		changed := g
		changed.Expires = now.Unix()
		v.grant, _ = json.Marshal(changed)
		v.role = proof(v.grant)
	})
	check("beta-is-not-an-initial-install", false, func(v *vector) {
		changed := g
		changed.Build.Release.Tag = "v0.2.0-beta.1"
		changed.Build.Release.Asset = "PresSense-v0.2.0-beta.1-windows-x64-managed.zip"
		v.grant, _ = json.Marshal(changed)
		v.role = proof(v.grant)
		v.authority.Held = changed.Build
		v.authority.Immutable = changed.Build.Release
		v.artifact.Subject = changed.Build.Release.Asset
	})
}
