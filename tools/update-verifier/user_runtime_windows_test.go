//go:build windows && presense_user_launcher && !presense_user_entry

package main

import (
	"archive/zip"
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"hash/crc32"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const fixtureRoot = "PRESSENSE_TEST_PRIVATE_UPDATER_ROOT"

// This child exists only in a Go test binary. The real launcher owns the
// private pipes, Job, staged files, consent records and profile transaction.
func TestMain(m *testing.M) {
	if len(os.Args) != 2 || os.Args[1] != "--per-user-update" {
		os.Exit(m.Run())
	}
	root := os.Getenv(fixtureRoot)
	exe, err := os.Executable()
	if err != nil || root == "" || filepath.Dir(filepath.Dir(filepath.Dir(exe))) != root {
		os.Exit(10)
	}
	in := bufio.NewScanner(os.Stdin)
	line := func() string {
		if !in.Scan() {
			os.Exit(11)
		}
		return in.Text()
	}
	start := strings.Fields(line())
	if len(start) != 4 || start[0] != "START" || !strings.HasPrefix(filepath.Base(filepath.Dir(exe)), start[2]+"-") {
		os.Exit(12)
	}
	token := start[1]
	fmt.Println("STARTED", token)
	if line() != "OPEN "+token {
		os.Exit(13)
	}
	settings := filepath.Join(root, "profile", "desktop.json")
	if b, err := os.ReadFile(settings); err != nil || string(b) != "original" {
		os.Exit(14)
	}
	next := start[2] == "v1.2.3-beta.10"
	_, err = os.Stat(filepath.Join(root, "rollback.json"))
	first := os.IsNotExist(err)
	if next && first {
		// Crash after touching a disposable profile but before Ready.
		if os.WriteFile(settings, []byte("uncommitted"), 0600) != nil {
			os.Exit(15)
		}
		os.Exit(16)
	}
	fmt.Println("READY", token)
	activation := "ACTIVE"
	if first {
		activation = "BACKGROUND"
	}
	if line() != activation+" "+token {
		os.Exit(17)
	}
	if next {
		os.Exit(0)
	}
	fmt.Println("CHECK", token, "beta")
	var offer, ack userReply
	if json.Unmarshal([]byte(line()), &offer) != nil || offer.Result != "Offer" || offer.Tag != "v1.2.3-beta.10" {
		os.Exit(18)
	}
	fmt.Println("INSTALL", token, offer.ID, offer.Tag)
	if json.Unmarshal([]byte(line()), &ack) != nil || ack.Result != "Staged" || ack.ID != offer.ID {
		os.Exit(19)
	}
	fmt.Println("QUIT", token, offer.ID)
	os.Exit(0)
}

func TestManagedBootstrapAndRollback(t *testing.T) {
	root := t.TempDir()
	t.Setenv(fixtureRoot, root)
	must := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	exe, err := os.Executable()
	must(err)
	client, err := os.ReadFile(exe)
	must(err)
	launcher := append([]byte("MZ"), make([]byte, 1024)...)
	// These packages are fixtures below the authenticated transport boundary.
	// No production reader accepts unsigned data or test-supplied roots.
	fixture := func(tag, ch string, id uint64) (*userPackage, []byte) {
		var data bytes.Buffer
		z := zip.NewWriter(&data)
		for _, name := range userLeaves {
			b := append([]byte("MZ"), bytes.Repeat([]byte(ch), 1024)...)
			switch name {
			case "pressense-desktop.exe":
				b = client
			case "pressense-launcher.exe":
				b = launcher
			}
			size := uint64(len(b))
			w, err := z.CreateRaw(&zip.FileHeader{Name: name, Method: zip.Store, CRC32: crc32.ChecksumIEEE(b), CompressedSize64: size, UncompressedSize64: size})
			must(err)
			_, err = w.Write(b)
			must(err)
		}
		must(z.Close())
		v := userVersion{Tag: tag, Commit: strings.Repeat(ch, 40), Release: id, Run: id + 1, Index: id + 2, Managed: id + 3, ManagedSHA: userDigest(data.Bytes())}
		raw, err := json.Marshal(map[string]any{"schema": 1, "repository": userRepo, "channel": "beta", "source_commit": v.Commit, "tag": tag, "artifacts": []any{map[string]any{
			"asset": "PresSense-" + tag + "-windows-x64-managed.zip", "version": tag[1:], "size": data.Len(), "target": userTarget, "sha256": v.ManagedSHA}}})
		must(err)
		raw = append(raw, '\n')
		v.IndexSHA = userDigest(raw)
		must(userIndex(v, raw, data.Len()))
		return &userPackage{v, data.Bytes()}, raw
	}
	old, idx := fixture("v1.2.3-beta.9", "a", 100)
	next, _ := fixture("v1.2.3-beta.10", "b", 200)
	e := userEngine{root: root, background: true, discover: func(_ context.Context, tag string) (*userPackage, error) {
		switch tag {
		case "":
			return old, nil
		case old.Version.Tag:
			return next, nil
		default:
			return nil, denied
		}
	}}
	must(userDir(filepath.Join(root, "versions")))
	must(userWrite(filepath.Join(root, "pressense-launcher.exe"), launcher))
	must(userWrite(filepath.Join(root, "update-index.json"), idx))
	must(e.install(context.Background()))
	if e.install(context.Background()) == nil {
		t.Fatal("overlapping install")
	}
	original := t.TempDir()
	must(userWrite(filepath.Join(original, "desktop.json"), []byte("original")))
	profile := filepath.Join(root, "profile")
	before, err := userProfile(original, profile)
	must(err)
	must(e.run())
	var active userSlot
	var rollback userPending
	must(userRead(root, "active.json", &active))
	must(userRead(root, "rollback.json", &rollback))
	if _, err := os.Lstat(filepath.Join(root, "pending.json")); !os.IsNotExist(err) {
		t.Fatal("transaction left open")
	}
	if active.Version.Tag != next.Version.Tag || rollback.Prior.Version.Tag != old.Version.Tag ||
		rollback.ProfileSHA != before || rollback.Consent == "" {
		t.Fatal("incorrect activation or restoration")
	}
	for _, dir := range []string{original, profile} {
		after, err := userProfile(dir, "")
		must(err)
		if after != before {
			t.Fatal("profile changed")
		}
	}
	failed, err := os.ReadFile(filepath.Join(root, "interrupted-"+rollback.Consent, "desktop.json"))
	must(err)
	if string(failed) != "uncommitted" {
		t.Fatal("failure was not exercised")
	}
	log, err := os.ReadFile(filepath.Join(root, "history.jsonl"))
	must(err)
	var approvals []string
	for _, line := range bytes.Split(bytes.TrimSpace(log), []byte("\n")) {
		var row struct{ Event, Action string }
		must(json.Unmarshal(line, &row))
		if row.Event == "install-consent" {
			approvals = append(approvals, row.Action)
		}
	}
	if len(approvals) != 2 || approvals[0] != rollback.Consent || approvals[0] == approvals[1] {
		t.Fatal("retry requires fresh consent")
	}
}
