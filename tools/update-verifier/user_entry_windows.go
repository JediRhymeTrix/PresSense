//go:build windows && presense_user_launcher && presense_user_entry

package main

import (
	"context"
	"fmt"
	"golang.org/x/sys/windows"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// This tag is present only on the separate launcher, never on a verifier.
func init() {
	if err := userMain(); err != nil {
		m, _ := windows.UTF16PtrFromString("PresSense could not complete the requested action.\n" + err.Error())
		title, _ := windows.UTF16PtrFromString("PresSense update")
		windows.MessageBox(0, m, title, windows.MB_ICONERROR)
		os.Exit(1)
	}
	os.Exit(0)
}
func userMain() error {
	if windows.GetCurrentProcessToken().IsElevated() {
		return fmt.Errorf("open as a standard user")
	}
	home, err := windows.KnownFolderPath(windows.FOLDERID_LocalAppData, 0)
	if err != nil {
		return err
	}
	root := filepath.Join(home, "PresSense-Managed")
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	start := filepath.Join(root, "pressense-launcher.exe")
	if !strings.EqualFold(filepath.Clean(exe), start) {
		return fmt.Errorf("use the verified launcher in %s", root)
	}
	if userPlain(root, true) != nil {
		return denied
	}
	lock, err := userLock(root)
	if err != nil {
		return fmt.Errorf("another PresSense session is running")
	}
	defer windows.CloseHandle(lock)
	if len(os.Args) > 2 {
		return denied
	}
	var install, trial, background bool
	for _, arg := range os.Args[1:] {
		switch arg {
		case "--install":
			install = true
		case "--rollback-first":
			trial = true
		case "--background":
			// A login launch cannot enroll, upgrade or arm a rollback exercise.
			if len(os.Args) != 2 {
				return denied
			}
			background = true
		default:
			return denied
		}
	}
	// Only bootstrap a new per-user installation. Never overlay an existing
	// slot or a profile if the active record is damaged or missing.
	if _, err = os.Lstat(filepath.Join(root, "active.json")); os.IsNotExist(err) {
		if background {
			return denied
		}
		for _, name := range []string{"pending.json", "rollback.json", "profile", "history.jsonl"} {
			if _, err := os.Lstat(filepath.Join(root, name)); !os.IsNotExist(err) {
				return fmt.Errorf("this installation needs recovery")
			}
		}
		install = true
	}
	if err = userDir(filepath.Join(root, "versions")); err != nil {
		return err
	}
	engine := userEngine{root: root, rollbackOnce: trial, discover: userDiscover, background: background}
	if install {
		if _, err = os.Lstat(filepath.Join(root, "active.json")); !os.IsNotExist(err) {
			return fmt.Errorf("this installation already exists")
		}
		ctx, cancel := context.WithTimeout(context.Background(), 3*time.Minute)
		defer cancel()
		if err = engine.install(ctx); err != nil {
			return err
		}
		// Explicit installation is preparation only. Keep the profile closed
		// until the operator has transferred and checked the saved settings.
		if len(os.Args) == 2 && os.Args[1] == "--install" {
			return nil
		}
	}
	return engine.run()
}
