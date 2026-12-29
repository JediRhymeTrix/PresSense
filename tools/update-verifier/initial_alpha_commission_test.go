package main

import (
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"strings"
	"testing"
	"time"
)

func TestDetachedAlphaCommissionRequiresSeparateExactAuthority(t *testing.T) {
	r := initialAlphaRelease{
		Archive: initialAlphaArchive{Name: "PresSense-v0.2.0-alpha.18-windows-x64-first-enrollment.zip", SHA256: "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee", AssetID: 103, Size: 200},
		Tag:     "v0.2.0-alpha.18", Commit: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", Asset: "PresSense-v0.2.0-alpha.18-windows-x64-managed.zip", SHA256: "1111111111111111111111111111111111111111111111111111111111111111", IndexSHA256: "2222222222222222222222222222222222222222222222222222222222222222",
		Target: "windows-x64-managed-v1", ReleaseID: 101, AssetID: 102, Size: 100}
	b := initialAlphaBuild{Release: r, CoreManifest: "3333333333333333333333333333333333333333333333333333333333333333", CompanionManifest: "4444444444444444444444444444444444444444444444444444444444444444",
		Core: [4]string{"5555555555555555555555555555555555555555555555555555555555555555", "6666666666666666666666666666666666666666666666666666666666666666", "7777777777777777777777777777777777777777777777777777777777777777", "8888888888888888888888888888888888888888888888888888888888888888"}, Companions: [3]string{"9999999999999999999999999999999999999999999999999999999999999999", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}}
	pin := strings.Repeat("8", 40)
	now := time.Unix(200, 0)
	profile := alphaCommission{alphaCommissionProtocol, repositoryID, initialAlphaAuthority{"cccccccccccccccccccccccccccccccccccccccc", r, b}, 100, 300}
	raw, _ := json.Marshal(profile)
	role := receipt{Protocol: 1, Subject: alphaCommissionSubject, SHA256: fmt.Sprintf("%x", sha256.Sum256(raw)), SourceCommit: pin, RepositoryID: repositoryID, SignedAt: 180}
	if _, err := openAlphaCommission(raw, role, pin, now); err != nil {
		t.Fatal("exact detached policy rejected")
	}
	for _, x := range []receipt{{Protocol: 1, Subject: initialAlphaSubject, SHA256: role.SHA256, SourceCommit: pin, RepositoryID: repositoryID, SignedAt: 180}, {Protocol: 1, Subject: alphaCommissionSubject, SHA256: strings.Repeat("f", 64), SourceCommit: pin, RepositoryID: repositoryID, SignedAt: 180}} {
		if _, err := openAlphaCommission(raw, x, pin, now); err == nil {
			t.Fatal("untrusted proof admitted")
		}
	}
	if _, err := openAlphaCommission(raw, role, "", now); err == nil {
		t.Fatal("unprovisioned profile")
	}
	if _, err := openAlphaCommission(raw, role, pin, time.Unix(300, 0)); err == nil {
		t.Fatal("expired profile")
	}
}
