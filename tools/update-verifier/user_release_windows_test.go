//go:build windows && presense_user_launcher

package main

import (
	"encoding/json"
	"os"
	"strings"
	"testing"
)

func TestManagedVersionsMatchDesktop(t *testing.T) {
	raw, err := os.ReadFile("../../tests/managed_versions.tsv")
	if err != nil || len(raw) == 0 {
		t.Fatal("missing shared vectors", err)
	}
	for _, line := range strings.Split(strings.TrimSpace(string(raw)), "\n") {
		f := strings.Fields(line)
		if len(f) != 3 || userNewer(f[0], f[1]) != (f[2] == "yes") {
			t.Fatal(line)
		}
	}
}

func TestManagedLatest(t *testing.T) {
	row := func(tag string, id uint64) userRelease {
		return userRelease{ID: id, Tag: tag, Commit: strings.Repeat("a", 40), Immutable: true}
	}
	latest := row("v1.2.3-beta.10", 1)
	latest.Prerelease = true
	older := row("v1.2.3-beta.9", 2)
	draft := row("v1.2.3-beta.11", 3)
	draft.Draft = true
	rows := []userRelease{older, row("v8.0.0-alpha.20", 4), draft, latest}
	read := func(n int) ([]userRelease, error) { return rows, nil }
	for _, prerelease := range []bool{true, false} {
		rows[3].Prerelease = prerelease
		got, err := userLatest(read)
		if err != nil || got.ID != latest.ID {
			t.Fatal(got.Tag, err)
		}
	}
	rows[3].Immutable = false
	if _, err := userLatest(read); err == nil {
		t.Fatal("fell back from mutable highest release")
	}
	rows = []userRelease{older, older}
	if _, err := userLatest(read); err == nil {
		t.Fatal("ambiguous census")
	}
	rows = make([]userRelease, 20)
	rows[0] = latest
	if _, err := userLatest(func(n int) ([]userRelease, error) {
		if n > 1 {
			return make([]userRelease, 20), nil
		}
		return rows, nil
	}); err == nil {
		t.Fatal("truncated inventory")
	}
}

func TestManagedSignedChain(t *testing.T) {
	makeVersion := func(tag, ch string, id uint64) userVersion {
		return userVersion{Tag: tag, Commit: strings.Repeat(ch, 40), Run: id, Release: id + 1,
			Index: id + 2, Managed: id + 3, ManagedSHA: strings.Repeat(ch, 64), IndexSHA: strings.Repeat(ch, 64)}
	}
	a := makeVersion("v1.2.3-beta.9", "a", 100)
	b := makeVersion("v1.2.3-beta.10", "b", 200)
	c := makeVersion("v1.3.0-beta.1", "c", 300)
	if !userTransition(a, b) || !userTransition(b, c) || !userTransition(a, c) ||
		userTransition(b, a) || userTransition(a, a) || userTransition(c, a) {
		t.Fatal("only forward Beta transitions are eligible")
	}
	for _, change := range []func(*userVersion){
		func(x *userVersion) { x.Commit = a.Commit }, func(x *userVersion) { x.Run = a.Run },
		func(x *userVersion) { x.Release = a.Release }, func(x *userVersion) { x.Managed = a.Managed },
		func(x *userVersion) { x.Index = a.Managed }, func(x *userVersion) { x.Index = x.Managed },
		func(x *userVersion) { x.ManagedSHA = a.ManagedSHA }, func(x *userVersion) { x.IndexSHA = a.IndexSHA },
	} {
		next := b
		change(&next)
		if userTransition(a, next) {
			t.Fatal("replayed version identity")
		}
	}
	for _, current := range []userVersion{a, b, c} {
		channel := "beta"
		name := "PresSense-" + current.Tag + "-windows-x64-managed.zip"
		if !subjectName.MatchString(name) {
			t.Fatal("subject refused", name)
		}
		index := map[string]any{"schema": 1, "repository": userRepo, "tag": current.Tag,
			"channel": channel, "source_commit": current.Commit,
			"artifacts": []any{map[string]any{"version": current.Tag[1:], "target": userTarget,
				"asset": name, "size": 512, "sha256": current.ManagedSHA}}}
		check := func() error {
			raw, err := json.Marshal(index)
			if err != nil {
				t.Fatal(err)
			}
			raw = append(raw, '\n')
			current.IndexSHA = userDigest(raw)
			return userIndex(current, raw, 512)
		}
		if err := check(); err != nil {
			t.Fatal(err)
		}
		index["channel"] = "stable"
		if check() == nil {
			t.Fatal("mismatched channel admitted")
		}
		index["channel"] = channel
		index["source_commit"] = strings.Repeat("f", 40)
		if check() == nil {
			t.Fatal("wrong source admitted")
		}
	}
}
