//go:build windows && presense_user_launcher

package main

import (
	"encoding/json"
	"strings"
	"testing"
)

func TestHotfixSignedChain(t *testing.T) {
	makeVersion := func(tag, ch string, id uint64) userVersion {
		return userVersion{Tag: tag, Commit: strings.Repeat(ch, 40), Run: id, Release: id + 1,
			Index: id + 2, Managed: id + 3, ManagedSHA: strings.Repeat(ch, 64), IndexSHA: strings.Repeat(ch, 64)}
	}
	a := makeVersion("v0.2.0-alpha.19.1", "a", 100)
	b := makeVersion("v0.2.0-alpha.20", "b", 200)
	c := makeVersion("v0.2.0-beta.1", "c", 300)
	if !userTransition(a, b) || !userTransition(b, c) || userTransition(a, c) ||
		userTransition(b, a) || userTransition(a, a) || userTransition(c, a) {
		t.Fatal("only the reviewed forward edges are eligible")
	}
	for _, bad := range []string{"v0.2.0-alpha.19", "v0.2.0-alpha.19.01", "v0.2.0-alpha.19.1+local", "v0.2.0-alpha.19.2", "v0.2.0-alpha.21", "v0.2.0-beta.2"} {
		if userChannel(bad) != "" || userNextTag(bad) != "" {
			t.Fatal("unexpected managed tag", bad)
		}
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
		channel := "alpha"
		if current.Tag == c.Tag {
			channel = "beta"
		}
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
