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
	"strings"
)

var userLeaves = []string{"pressense-desktop.exe", "pressense-launcher.exe", "pressense.exe", "pressensectl.exe"}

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
	n, err := io.Copy(hasher, io.LimitReader(f, 96<<20+1))
	if err != nil || n == 0 || n > 96<<20 || windows.GetFileInformationByHandle(h, &st) != nil ||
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
	if userPlain(dir, true) != nil {
		return nil, denied
	}
	leaves, e := os.ReadDir(dir)
	if e != nil || len(leaves) != len(userLeaves) {
		return nil, denied
	}
	var held []*os.File
	for _, name := range userLeaves {
		f, e := userHold(filepath.Join(dir, name), v.Images[name])
		if e != nil {
			userDrop(held)
			return nil, e
		}
		held = append(held, f)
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
	tmp := filepath.Join(root, "versions", ".stage-"+userID())
	if err = os.Mkdir(tmp, 0700); err != nil {
		return none, err
	}
	defer os.RemoveAll(tmp) // Only this private newly-created staging directory.
	v.Images = map[string]string{}
	for i, f := range z.File {
		if f.Name != userLeaves[i] || f.Method != zip.Store || f.CompressedSize64 != f.UncompressedSize64 ||
			f.UncompressedSize64 > 96<<20 || f.UncompressedSize64 < 1024 || f.Flags&1 != 0 ||
			!f.Mode().IsRegular() || len(f.Extra) != 0 || f.Comment != "" {
			return none, denied
		}
		in, err := f.Open()
		if err != nil {
			return none, err
		}
		b, err := io.ReadAll(io.LimitReader(in, int64(f.UncompressedSize64)+1))
		in.Close()
		if err != nil || uint64(len(b)) != f.UncompressedSize64 || string(b[:2]) != "MZ" {
			return none, denied
		}
		v.Images[f.Name] = userDigest(b)
		if err = userWrite(filepath.Join(tmp, f.Name), b); err != nil {
			return none, err
		}
	}
	slot := userSlot{v, v.Tag + "-" + v.ManagedSHA}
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
		p.Prior.Version.Tag != userSeedTag || p.Next.Version.Tag != userTargetTag ||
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
