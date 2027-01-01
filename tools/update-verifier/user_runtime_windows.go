//go:build windows && presense_user_launcher

package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

type userEngine struct {
	root         string
	rollbackOnce bool
	background   bool
	discover     func(context.Context, string) (*userPackage, error)
}
type userOffer struct {
	ID        string
	Source    userVersion
	Candidate userSlot
}
type userReply struct {
	Result                  string
	ID                      string
	Tag                     string
	Release, Index, Managed uint64
	Digest, Commit          string
}

func (e *userEngine) receipt(kind string, v userVersion, contextID string) error {
	f, err := os.OpenFile(filepath.Join(e.root, "history.jsonl"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0600)
	if err != nil {
		return err
	}
	defer f.Close()
	err = json.NewEncoder(f).Encode(struct {
		Event   string
		Time    time.Time
		Version userVersion
		Action  string
	}{kind, time.Now().UTC(), v, contextID})
	if err != nil {
		return err
	}
	return f.Sync()
}
func userJob() (windows.Handle, error) {
	j, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return 0, err
	}
	var limit windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION
	limit.BasicLimitInformation.LimitFlags = windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	_, err = windows.SetInformationJobObject(j, windows.JobObjectExtendedLimitInformation, uintptr(unsafe.Pointer(&limit)), uint32(unsafe.Sizeof(limit)))
	if err != nil {
		windows.CloseHandle(j)
		return 0, err
	}
	return j, nil
}
func userLock(root string) (windows.Handle, error) {
	p, err := windows.UTF16PtrFromString(filepath.Join(root, "running.lock"))
	if err != nil {
		return 0, err
	}
	return windows.CreateFile(p, windows.GENERIC_READ|windows.GENERIC_WRITE, 0, nil, windows.OPEN_ALWAYS,
		windows.FILE_FLAG_OPEN_REPARSE_POINT, 0)
}

// A one-time bootstrap starts only in a new directory. The independently
// verified index copied beside this launcher identifies the user's selection.
// Re-fetch and authenticate both subjects before accepting that selection.
// Never replace an old launcher, active slot, transaction or profile here.
func (e *userEngine) install(ctx context.Context) error {
	for _, name := range []string{"active.json", "pending.json", "rollback.json", "profile", "history.jsonl"} {
		if _, err := os.Lstat(filepath.Join(e.root, name)); !os.IsNotExist(err) {
			return denied
		}
	}
	p, err := e.discover(ctx, "")
	if err != nil {
		return err
	}
	if p == nil || userChannel(p.Version.Tag) == "" {
		return denied
	}
	index, err := userHoldFile(filepath.Join(e.root, "update-index.json"), p.Version.IndexSHA, 8192)
	if err != nil {
		return fmt.Errorf("use the verified index from the latest matching Beta release")
	}
	defer index.Close()
	first, err := userStage(e.root, *p)
	if err != nil {
		return err
	}
	file, err := userHold(filepath.Join(e.root, "pressense-launcher.exe"), first.Version.Images["pressense-launcher.exe"])
	if err != nil {
		return fmt.Errorf("launcher does not match the signed installation package")
	}
	defer file.Close()
	if err = e.receipt("verified-installation", first.Version, ""); err != nil {
		return err
	}
	return userSave(e.root, "active.json", first)
}

// Recovery and staging must agree on the same directed, non-replayed edge.
func userTransition(old, next userVersion) bool {
	return userNewer(old.Tag, next.Tag) && next.Commit != old.Commit &&
		next.Run != old.Run && next.Release != old.Release &&
		next.Index != next.Managed && next.Index != old.Index && next.Managed != old.Managed &&
		next.Index != old.Managed && next.Managed != old.Index &&
		next.ManagedSHA != old.ManagedSHA && next.IndexSHA != old.IndexSHA
}

func (e *userEngine) check(current userSlot) (*userOffer, error) {
	if userChannel(current.Version.Tag) == "" {
		return nil, denied
	}
	ctx, cancel := context.WithTimeout(context.Background(), 150*time.Second)
	defer cancel()
	p, err := e.discover(ctx, current.Version.Tag)
	if err != nil || p == nil {
		return nil, err
	}
	v := p.Version
	old := current.Version
	if !userTransition(old, v) {
		return nil, denied
	}
	staged, err := userStage(e.root, *p)
	if err != nil {
		return nil, err
	}
	const launcher = "pressense-launcher.exe"
	// The versioned candidate and prior share the exact stable launcher
	// which authored the current session; never launch with divergent bytes.
	if !hash64.MatchString(old.Images[launcher]) || staged.Version.Images[launcher] != old.Images[launcher] {
		return nil, denied
	}
	pin, err := userHold(filepath.Join(e.root, launcher), old.Images[launcher])
	if err != nil {
		return nil, denied
	}
	pin.Close()
	offer := &userOffer{userID(), old, staged}
	if err = userSave(e.root, "last-check.json", offer); err != nil {
		return nil, err
	}
	return offer, e.receipt("verified-offer", staged.Version, offer.ID)
}
func (e *userEngine) snapshot(prior userSlot, offer *userOffer) (userPending, error) {
	var empty userPending
	if offer == nil || prior.Name != offer.Source.Tag+"-"+offer.Source.ManagedSHA {
		return empty, denied
	}
	name := "profile-backup-" + offer.ID
	source := filepath.Join(e.root, "profile")
	target := filepath.Join(e.root, name)
	sum, err := userProfile(source, target)
	if err != nil {
		return empty, err
	}
	if b, err := userProfile(target, ""); err != nil || b != sum {
		return empty, denied
	}
	if b, err := userProfile(source, ""); err != nil || b != sum {
		return empty, denied
	}
	p := userPending{prior, offer.Candidate, name, sum, offer.ID}
	if err = userSave(e.root, "pending.json", p); err != nil {
		return empty, err
	}
	return p, e.receipt("pending", p.Next.Version, p.Consent)
}

// Keep process retirement independent of the candidate's Ready result and
// startup error. An empty job must be observed before touching the profile.
type userRetirement struct {
	started bool
	empty   bool
}

// The child is the exact held PE. It must wait for the launcher before
// opening the profile. Both channels are anonymous and private to this launch.
func (e *userEngine) runSlot(slot userSlot, pending *userPending, retired *userRetirement) (ready bool, next *userOffer, err error) {
	held, err := slot.hold(e.root)
	if err != nil {
		return false, nil, err
	}
	defer userDrop(held)
	job, err := userJob()
	if err != nil {
		return false, nil, err
	}
	defer windows.CloseHandle(job)
	cmd := exec.Command(filepath.Join(slot.path(e.root), "pressense-desktop.exe"), "--per-user-update")
	cmd.Dir = slot.path(e.root)
	to, err := cmd.StdinPipe()
	if err != nil {
		return false, nil, err
	}
	defer to.Close()
	from, err := cmd.StdoutPipe()
	if err != nil {
		return false, nil, err
	}
	defer from.Close()
	if err = cmd.Start(); err != nil {
		return false, nil, err
	}
	retired.started = true
	waited := false
	defer func() {
		if !waited {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
		}
		_ = windows.TerminateJobObject(job, 1)
		// Wait for the entire private process tree, including profile helpers.
		deadline := time.Now().Add(5 * time.Second)
		for {
			var accounting [6]uint64
			if windows.QueryInformationJobObject(job, windows.JobObjectBasicAccountingInformation,
				uintptr(unsafe.Pointer(&accounting)), uint32(unsafe.Sizeof(accounting)), nil) != nil {
				err = fmt.Errorf("could not confirm application retirement")
				return
			}
			if uint32(accounting[5]) == 0 {
				retired.empty = true
				return
			}
			if time.Now().After(deadline) {
				err = fmt.Errorf("application retirement timed out")
				return
			}
			time.Sleep(10 * time.Millisecond)
		}
	}()
	ph, err := windows.OpenProcess(windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE|windows.PROCESS_QUERY_LIMITED_INFORMATION, false, uint32(cmd.Process.Pid))
	if err != nil {
		return false, nil, err
	}
	err = windows.AssignProcessToJobObject(job, ph)
	windows.CloseHandle(ph)
	if err != nil {
		return false, nil, err
	}
	lines := make(chan string, 4)
	done := make(chan struct{})
	defer close(done)
	go func() {
		defer close(lines)
		scanner := bufio.NewScanner(io.LimitReader(from, 1<<20))
		scanner.Buffer(make([]byte, 1024), 4096)
		for scanner.Scan() {
			select {
			case lines <- scanner.Text():
			case <-done:
				return
			}
		}
	}()
	nonce := userID()
	if _, err = fmt.Fprintf(to, "START %s %s %d\n", nonce, slot.Version.Tag, os.Getpid()); err != nil {
		return false, nil, err
	}
	wait := func(want string) error {
		select {
		case line, ok := <-lines:
			if !ok || line != want+" "+nonce {
				return fmt.Errorf("missing %s from selected desktop", want)
			}
			return nil
		case <-time.After(40 * time.Second):
			return fmt.Errorf("%s timeout", want)
		}
	}
	if err = wait("STARTED"); err != nil {
		return false, nil, err
	}
	if pending != nil && e.rollbackOnce {
		e.rollbackOnce = false
		if err = e.receipt("forced-before-ready", slot.Version, pending.Consent); err != nil {
			return false, nil, err
		}
		// Exercise the real failure path while the candidate is gated before profile access.
		if err = cmd.Process.Kill(); err != nil {
			return false, nil, err
		}
		return false, nil, fmt.Errorf("requested pre-Ready failure")
	}
	if _, err = fmt.Fprintln(to, "OPEN", nonce); err != nil {
		return false, nil, err
	}
	if err = wait("READY"); err != nil {
		return false, nil, err
	}
	if pending != nil {
		if err = userSave(e.root, "active.json", slot); err != nil {
			return false, nil, err
		}
		ready = true
		if err = e.receipt("committed", slot.Version, pending.Consent); err != nil {
			return true, nil, err
		}
		if err = os.Remove(filepath.Join(e.root, "pending.json")); err != nil {
			return true, nil, err
		}
	}
	ready = true
	if err = e.receipt("ready", slot.Version, nonce); err != nil {
		return true, nil, err
	}
	// Use the authenticated pipe only after the existing slot reached Ready.
	// Never carry the login request across an install, rollback or second open.
	activation := "ACTIVE"
	if e.background && pending == nil {
		activation = "BACKGROUND"
	}
	e.background = false
	if _, err = fmt.Fprintln(to, activation, nonce); err != nil {
		return true, nil, err
	}
	installedID := ""
	var offer *userOffer
	var until time.Time
	var quit <-chan time.Time
	for {
		select {
		case <-quit:
			return true, nil, fmt.Errorf("desktop did not shut down in time")
		case line, ok := <-lines:
			if !ok {
				err = cmd.Wait()
				waited = true
				if err != nil {
					return true, nil, err
				}
				return true, next, nil
			}
			action := strings.Fields(line)
			if len(action) < 2 || action[1] != nonce || next != nil {
				return true, nil, denied
			}
			reply := userReply{Result: "Failed"}
			switch {
			case len(action) == 3 && action[0] == "CHECK" && action[2] == "beta":
				installedID = ""
				offer, err = e.check(slot)
				if err != nil {
					offer = nil
					_ = e.receipt("check-failed", slot.Version, "")
				} else if offer == nil {
					reply.Result = "Current"
				} else {
					v := offer.Candidate.Version
					until = time.Now().Add(10 * time.Minute)
					reply = userReply{"Offer", offer.ID, v.Tag, v.Release, v.Index, v.Managed, v.ManagedSHA, v.Commit}
				}
			case len(action) == 4 && action[0] == "INSTALL":
				if offer == nil || installedID != "" || action[2] != offer.ID || action[3] != offer.Candidate.Version.Tag || !time.Now().Before(until) {
					return true, nil, denied
				}
				verify, x := offer.Candidate.hold(e.root)
				userDrop(verify)
				if x != nil {
					return true, nil, x
				}
				if err = e.receipt("install-consent", offer.Candidate.Version, offer.ID); err != nil {
					return true, nil, err
				}
				installedID = offer.ID
				reply = userReply{Result: "Staged", ID: offer.ID}
				until = time.Now().Add(60 * time.Second)
			case len(action) == 3 && action[0] == "QUIT":
				if offer == nil || installedID != offer.ID || action[2] != offer.ID || !time.Now().Before(until) {
					return true, nil, denied
				}
				next = offer
				quit = time.After(50 * time.Second)
				continue
			default:
				return true, nil, denied
			}
			if err = json.NewEncoder(to).Encode(reply); err != nil {
				return true, nil, err
			}
		}
	}
}

func (e *userEngine) run() error {
	var active userSlot
	if err := userRead(e.root, "active.json", &active); err != nil {
		return err
	}
	var p userPending
	if err := userRead(e.root, "pending.json", &p); err == nil {
		if err = userRecover(e.root, active, p); err != nil {
			return err
		}
	} else if !os.IsNotExist(err) {
		return err
	}
	if err := userDir(filepath.Join(e.root, "profile")); err != nil {
		return err
	}
	var pending *userPending
	for {
		current := active
		if pending != nil {
			current = pending.Next
		}
		var retired userRetirement
		ready, next, err := e.runSlot(current, pending, &retired)
		if retired.started && !retired.empty {
			// Leave the durable pending record and snapshot intact. Do not
			// restore, relaunch or start a second transaction on a live tree.
			if err != nil {
				return err
			}
			return fmt.Errorf("application retirement not confirmed")
		}
		if pending != nil && !ready {
			if err = userRecover(e.root, active, *pending); err != nil {
				return err
			}
			if err = e.receipt("reverted", active.Version, pending.Consent); err != nil {
				return err
			}
			pending = nil
			continue
		}
		if err != nil {
			return err
		}
		active = current
		if next == nil {
			return nil
		}
		p, err := e.snapshot(active, next)
		if err != nil {
			return err
		}
		pending = &p
	}
}
