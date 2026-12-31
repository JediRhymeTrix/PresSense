//go:build windows && presense_user_launcher

package main

import (
	"archive/zip"
	"bytes"
	"crypto/rand"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"golang.org/x/sys/windows"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
)

// Exact signed payload for the maintained per-user route.
// Earlier published pilot binaries retain their original four-PE contract.
var userLeaves = func() []string {
	files := []string{
		"pressense-desktop.exe", "pressense-launcher.exe", "pressense.exe", "pressensectl.exe",
		"camera/License-onnxruntime.txt", "camera/License-person.txt", "camera/ThirdPartyNotices-onnxruntime.txt",
		"camera/onnxruntime.dll", "camera/onnxruntime_providers_shared.dll", "camera/person.onnx", "camera/pressense-camera.exe",
		"setup/files.json", "setup/uv.exe", "setup/uv-LICENSE-APACHE", "setup/uv-LICENSE-MIT",
	}
	for _, board := range []string{"esp32c3", "esp32s3"} {
		for _, leaf := range []string{"firmware.json", "pressense_bridge.bin", "bootloader/bootloader.bin", "partition_table/partition-table.bin"} {
			files = append(files, "setup/"+board+"/"+leaf)
		}
	}
	sort.Strings(files)
	return files
}()

func userLeafLimit(name string) uint64 {
	switch {
	case name == "setup/files.json":
		return 8192
	case strings.HasPrefix(name, "setup/esp32"):
		return 1 << 20
	default:
		return 96 << 20
	}
}

// Open known directories without following links and hold them against rename
// until every exact asset has been remeasured and the active slot is released.
func userHoldDirectory(path string) (*os.File, error) {
	p, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return nil, err
	}
	h, err := windows.CreateFile(p, windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE, nil, windows.OPEN_EXISTING,
		windows.FILE_FLAG_OPEN_REPARSE_POINT|windows.FILE_FLAG_BACKUP_SEMANTICS, 0)
	if err != nil {
		return nil, err
	}
	var facts windows.ByHandleFileInformation
	if windows.GetFileInformationByHandle(h, &facts) != nil || facts.FileAttributes&windows.FILE_ATTRIBUTE_DIRECTORY == 0 ||
		facts.FileAttributes&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0 {
		windows.CloseHandle(h)
		return nil, denied
	}
	return os.NewFile(uintptr(h), path), nil
}

func userID() string {
	var nonce [24]byte
	rand.Read(nonce[:])
	return fmt.Sprintf("%x", nonce)
}
func userDir(path string) error {
	if err := os.Mkdir(path, 0700); err != nil && !os.IsExist(err) {
		return err
	}
	return userPlain(path, true)
}
func userPlain(path string, dir bool) error {
	p, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return err
	}
	attr, err := windows.GetFileAttributes(p)
	if err != nil {
		return err
	}
	if attr&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0 || (attr&windows.FILE_ATTRIBUTE_DIRECTORY != 0) != dir {
		return denied
	}
	return nil
}
func userWrite(path string, b []byte) error {
	f, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	defer f.Close()
	if _, err = f.Write(b); err != nil {
		return err
	}
	if err = f.Sync(); err != nil {
		return err
	}
	return f.Close()
}
func userRename(from, to string, replace bool) error {
	src, e := windows.UTF16PtrFromString(from)
	if e != nil {
		return e
	}
	dst, e := windows.UTF16PtrFromString(to)
	if e != nil {
		return e
	}
	flags := uint32(windows.MOVEFILE_WRITE_THROUGH)
	if replace {
		flags |= windows.MOVEFILE_REPLACE_EXISTING
	}
	return windows.MoveFileEx(src, dst, flags)
}
func userSave(root, name string, v any) error {
	data, err := json.Marshal(v)
	if err != nil {
		return err
	}
	t := filepath.Join(root, ".save-"+userID())
	if err = userWrite(t, data); err != nil {
		return err
	}
	return userRename(t, filepath.Join(root, name), true)
}
func userRead(root, name string, v any) error {
	file := filepath.Join(root, name)
	if err := userPlain(file, false); err != nil {
		return err
	}
	f, err := os.Open(file)
	if err != nil {
		return err
	}
	defer f.Close()
	b, err := io.ReadAll(io.LimitReader(f, 16385))
	if err != nil || len(b) > 16384 {
		return denied
	}
	d := json.NewDecoder(bytes.NewReader(b))
	d.DisallowUnknownFields()
	if d.Decode(v) != nil || d.Decode(new(any)) != io.EOF {
		return denied
	}
	return nil
}
func userHold(path, hash string) (*os.File, error) {
	return userHoldFile(path, hash, 96<<20)
}

func userHoldFile(path, hash string, limit int64) (*os.File, error) {
	if !hash64.MatchString(hash) || userPlain(path, false) != nil {
		return nil, denied
	}
	p, err := windows.UTF16PtrFromString(path)
	if err != nil {
		return nil, err
	}
	h, err := windows.CreateFile(p, windows.GENERIC_READ, windows.FILE_SHARE_READ, nil, windows.OPEN_EXISTING,
		windows.FILE_FLAG_OPEN_REPARSE_POINT, 0)
	if err != nil {
		return nil, err
	}
	f := os.NewFile(uintptr(h), path)
	var st windows.ByHandleFileInformation
	hasher := sha256.New()
	n, err := io.Copy(hasher, io.LimitReader(f, limit+1))
	if err != nil || n == 0 || n > limit || windows.GetFileInformationByHandle(h, &st) != nil ||
		st.NumberOfLinks != 1 || st.FileAttributes&windows.FILE_ATTRIBUTE_REPARSE_POINT != 0 ||
		fmt.Sprintf("%x", hasher.Sum(nil)) != hash {
		f.Close()
		return nil, denied
	}
	return f, nil
}

type userSlot struct {
	Version userVersion
	Name    string
}

func (s userSlot) path(root string) string { return filepath.Join(root, "versions", s.Name) }
func (s userSlot) hold(root string) ([]*os.File, error) {
	v := s.Version
	if userChannel(v.Tag) == "" || !hash40.MatchString(v.Commit) ||
		!hash64.MatchString(v.ManagedSHA) || !hash64.MatchString(v.IndexSHA) ||
		s.Name != v.Tag+"-"+v.ManagedSHA || v.Index == v.Managed || v.Release == 0 || v.Run == 0 ||
		v.Index == 0 || v.Managed == 0 || len(v.Images) != len(userLeaves) {
		return nil, denied
	}
	dir := s.path(root)
	// The directory layout is computed only from the fixed archive contract,
	// not the current filesystem or any data from the release/slot record.
	children := map[string]map[string]bool{"": {}}
	for _, name := range userLeaves {
		parent := ""
		parts := strings.Split(name, "/")
		for i, part := range parts {
			directory := i+1 < len(parts)
			if children[parent] == nil {
				children[parent] = map[string]bool{}
			}
			children[parent][part] = directory
			if parent != "" {
				parent += "/"
			}
			parent += part
		}
	}
	var held []*os.File
	var claim func(string) error
	claim = func(relative string) error {
		here := filepath.Join(dir, filepath.FromSlash(relative))
		anchor, err := userHoldDirectory(here)
		if err != nil {
			return err
		}
		held = append(held, anchor)
		expected := children[relative]
		scan, err := os.Open(here)
		if err != nil {
			return err
		}
		entries, err := scan.ReadDir(len(expected) + 1)
		scan.Close()
		if err != nil && err != io.EOF || len(entries) != len(expected) {
			return denied
		}
		for _, entry := range entries {
			name := entry.Name()
			directory, present := expected[name]
			if !present || directory != entry.IsDir() {
				return denied
			}
			leaf := name
			if relative != "" {
				leaf = relative + "/" + leaf
			}
			if directory {
				if err := claim(leaf); err != nil {
					return err
				}
			} else {
				f, err := userHold(filepath.Join(here, name), v.Images[leaf])
				if err != nil {
					return err
				}
				held = append(held, f)
			}
		}
		return nil
	}
	if err := claim(""); err != nil {
		userDrop(held)
		return nil, err
	}
	return held, nil
}
func userDrop(held []*os.File) {
	for _, f := range held {
		f.Close()
	}
}

func userStage(root string, p userPackage) (userSlot, error) {
	var none userSlot
	v := p.Version
	if userDigest(p.Zip) != v.ManagedSHA || len(p.Zip) > 128<<20 || userChannel(v.Tag) == "" {
		return none, denied
	}
	z, err := zip.NewReader(bytes.NewReader(p.Zip), int64(len(p.Zip)))
	if err != nil || len(z.File) != len(userLeaves) || z.Comment != "" {
		return none, denied
	}
	base, err := userHoldDirectory(root)
	if err != nil {
		return none, err
	}
	defer base.Close()
	versions, err := userHoldDirectory(filepath.Join(root, "versions"))
	if err != nil {
		return none, err
	}
	defer versions.Close()
	tmp := filepath.Join(root, "versions", ".stage-"+userID())
	if err = os.Mkdir(tmp, 0700); err != nil {
		return none, err
	}
	defer os.RemoveAll(tmp) // Only this private newly-created staging directory.
	stageRoot, err := userHoldDirectory(tmp)
	if err != nil {
		return none, err
	}
	stageDirs := map[string]*os.File{tmp: stageRoot}
	closeStage := func() {
		for _, anchor := range stageDirs {
			anchor.Close()
		}
		clear(stageDirs)
	}
	defer closeStage()
	var pinStageDirectory func(string) error
	pinStageDirectory = func(path string) error {
		if stageDirs[path] != nil {
			return nil
		}
		if err := pinStageDirectory(filepath.Dir(path)); err != nil {
			return err
		}
		if err := userDir(path); err != nil {
			return err
		}
		anchor, err := userHoldDirectory(path)
		if err != nil {
			return err
		}
		stageDirs[path] = anchor
		return nil
	}
	v.Images = map[string]string{}
	for i, f := range z.File {
		if f.Name != userLeaves[i] || f.Method != zip.Store || f.CompressedSize64 != f.UncompressedSize64 ||
			f.UncompressedSize64 > userLeafLimit(f.Name) || f.UncompressedSize64 == 0 || f.Flags != 0 ||
			!f.Mode().IsRegular() || len(f.Extra) != 0 || f.Comment != "" {
			return none, denied
		}
		in, err := f.Open()
		if err != nil {
			return none, err
		}
		b, err := io.ReadAll(io.LimitReader(in, int64(f.UncompressedSize64)+1))
		in.Close()
		pe := strings.HasSuffix(f.Name, ".exe") || strings.HasSuffix(f.Name, ".dll")
		if err != nil || uint64(len(b)) != f.UncompressedSize64 || (pe && (len(b) < 1024 || string(b[:2]) != "MZ")) {
			return none, denied
		}
		v.Images[f.Name] = userDigest(b)
		path := filepath.Join(tmp, filepath.FromSlash(f.Name))
		if err = pinStageDirectory(filepath.Dir(path)); err != nil {
			return none, err
		}
		if err = userWrite(path, b); err != nil {
			return none, err
		}
	}
	slot := userSlot{v, v.Tag + "-" + v.ManagedSHA}
	// Drop the new directory pins only for the bounded same-parent rename;
	// the destination is then reopened and fully remeasured as a slot.
	closeStage()
	dest := slot.path(root)
	if _, err = os.Lstat(dest); os.IsNotExist(err) {
		if err = userRename(tmp, dest, false); err != nil {
			return none, err
		}
	} else if err != nil {
		return none, err
	}
	held, e := slot.hold(root)
	userDrop(held)
	if e != nil {
		return none, e
	}
	return slot, nil
}

// Copy only ordinary per-user profile files after the old desktop and its
// helpers have stopped. On a failed launch the original profile path is kept.
func userProfile(src, dst string) (string, error) {
	h := sha256.New()
	e := filepath.WalkDir(src, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		if userPlain(path, d.IsDir()) != nil {
			return denied
		}
		rel, err := filepath.Rel(src, path)
		if err != nil || !filepath.IsLocal(rel) {
			return denied
		}
		target := filepath.Join(dst, rel)
		fmt.Fprintf(h, "%d:%s:%t:", len(rel), rel, d.IsDir())
		if d.IsDir() {
			if dst != "" {
				return os.Mkdir(target, 0700)
			}
			return nil
		}
		if !d.Type().IsRegular() {
			return denied
		}
		file, err := os.Open(path)
		if err != nil {
			return err
		}
		defer file.Close()
		digest := sha256.New()
		var w io.Writer = digest
		var out *os.File
		if dst != "" {
			out, err = os.OpenFile(target, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
			if err != nil {
				return err
			}
			defer out.Close()
			w = io.MultiWriter(digest, out)
		}
		if _, err = io.Copy(w, file); err != nil {
			return err
		}
		h.Write(digest.Sum(nil))
		if out != nil {
			return out.Sync()
		}
		return nil
	})
	return fmt.Sprintf("%x", h.Sum(nil)), e
}

type userPending struct {
	Prior, Next                   userSlot
	Snapshot, ProfileSHA, Consent string
}

func userRecover(root string, current userSlot, p userPending) error {
	if len(p.Consent) != 48 || strings.Trim(p.Consent, "0123456789abcdef") != "" ||
		p.Snapshot != "profile-backup-"+p.Consent || !hash64.MatchString(p.ProfileSHA) ||
		!userTransition(p.Prior.Version, p.Next.Version) ||
		p.Prior.Version.Images["pressense-launcher.exe"] != p.Next.Version.Images["pressense-launcher.exe"] {
		return denied
	}
	profile := filepath.Join(root, "profile")
	backup := filepath.Join(root, p.Snapshot)
	if current.Name == p.Prior.Name {
		if sum, err := userProfile(profile, ""); err != nil || sum != p.ProfileSHA {
			if sum, err = userProfile(backup, ""); err != nil || sum != p.ProfileSHA {
				return denied
			}
			if _, err = os.Lstat(profile); err == nil {
				if err = userRename(profile, filepath.Join(root, "interrupted-"+p.Consent), false); err != nil {
					return err
				}
			} else if !os.IsNotExist(err) {
				return err
			}
			if err = userRename(backup, profile, false); err != nil {
				return err
			}
		}
		if sum, err := userProfile(profile, ""); err != nil || sum != p.ProfileSHA {
			return denied
		}
		held, err := current.hold(root)
		userDrop(held)
		if err != nil {
			return err
		}
		if err = userSave(root, "rollback.json", p); err != nil {
			return err
		}
	} else if current.Name != p.Next.Name {
		return denied
	}
	return os.Remove(filepath.Join(root, "pending.json"))
}
