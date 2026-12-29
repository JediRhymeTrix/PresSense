package main

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"time"
)

const (
	role6V2Operation         = "windows-disposable-capsule-v2"
	role6V2PrivateSchema     = "presense-windows-disposable-private-scope-v2"
	role6V2PrivateDomain     = "presense/windows-disposable-qualification/held-scope-commitment/v2\x00"
	maxRole6V2PrivateRequest = 288 * 1024 // includes base64 expansion of bounded grant/bundle
)

type role6V2PrivateScope struct {
	SourceCommit, SourceTree, WorkflowCommit string
	ProductManifest                          string
	Challenge, Catalog, Profile, Launcher    string
	Root, Previous, Candidate, ProfileRecord disposableNativeFileID
	ExcludedRoot, ExcludedProfile            disposableNativeFileID
	Installation, ApprovedRelease            string
	PreviousSlot, NextSlot                   string
	OriginalCutoff, Creation                 uint64
	ConsentGeneration                        uint64
	PID, Session                             uint32
}

type role6V2PrivateLeaf struct {
	Schema string              `json:"schema"`
	Scope  role6V2PrivateScope `json:"scope"`
}

type role6V2Original struct {
	OriginalCutoff  uint64 `json:"original_cutoff"`
	EffectiveCutoff uint64 `json:"effective_cutoff"`
	OriginalIssued  int64  `json:"original_issued"`
	OriginalExpires int64  `json:"original_expires"`
}

// Expected and Original are local inputs from the separately measured
// native owner. No hosted result or argv/environment value supplies them.
type role6V2Command struct {
	Operation string                `json:"operation"`
	Expected  role6PublicEnvelopeV2 `json:"expected"`
	Original  role6V2Original       `json:"original"`
	Native    []byte                `json:"native"`
	Salt      []byte                `json:"salt"`
	Grant     []byte                `json:"grant"`
	Bundle    []byte                `json:"bundle"`
}

type role6V2Decision struct {
	Protocol       string `json:"protocol"`
	GrantSHA256    string `json:"grant_sha256"`
	WorkflowCommit string `json:"workflow_commit"`
	ExpiresAt      int64  `json:"expires_at"`
}

type role6V2ApprovalLeaf struct {
	Schema       string `json:"schema"`
	SourceCommit string `json:"source_commit"`
	SourceTree   string `json:"source_tree"`
	Commitment   string `json:"commitment"`
	Issued       int64  `json:"issued"`
	Expires      int64  `json:"expires"`
}

func (cmd *role6V2Command) clearOwned() {
	// Best effort for owned buffers only; no guarantee about Go decoder
	// allocations or GC copies. None of these bytes are logged or persisted.
	clear(cmd.Native)
	clear(cmd.Salt)
	clear(cmd.Grant)
	clear(cmd.Bundle)
}

func decodePrivateRole6V2(raw []byte) (role6V2Command, error) {
	var cmd role6V2Command
	if len(raw) == 0 || len(raw) > maxRole6V2PrivateRequest || json.Unmarshal(raw, &cmd) != nil ||
		cmd.Operation != role6V2Operation || len(cmd.Native) == 0 || len(cmd.Native) > 4096 ||
		len(cmd.Salt) != sha256.Size || len(cmd.Grant) == 0 || len(cmd.Grant) > maxRole6PublicEnvelope ||
		len(cmd.Bundle) == 0 || len(cmd.Bundle) > 192*1024 {
		cmd.clearOwned()
		return role6V2Command{}, denied
	}
	canonical, err := json.Marshal(cmd)
	defer clear(canonical)
	if err != nil || !bytes.Equal(canonical, raw) {
		cmd.clearOwned()
		return role6V2Command{}, denied
	}
	return cmd, nil
}

func role6V2OriginalDeadline(e role6V2Original, now time.Time, tick uint64, wrapper time.Time) (time.Time, error) {
	if now.IsZero() || wrapper.IsZero() || !now.Before(wrapper) || tick == 0 || tick >= e.EffectiveCutoff ||
		e.EffectiveCutoff > e.OriginalCutoff || e.OriginalCutoff-tick > 900_000 ||
		e.OriginalIssued <= 0 || e.OriginalExpires <= e.OriginalIssued || e.OriginalExpires-e.OriginalIssued > 900 ||
		now.Unix() < e.OriginalIssued || now.Unix() >= e.OriginalExpires {
		return time.Time{}, denied
	}
	cutoff := now.Add(time.Duration(e.EffectiveCutoff-tick) * time.Millisecond)
	if utc := time.Unix(e.OriginalExpires, 0); utc.Before(cutoff) {
		cutoff = utc
	}
	if wrapper.Before(cutoff) {
		cutoff = wrapper
	}
	if !now.Before(cutoff) {
		return time.Time{}, denied
	}
	return cutoff, nil
}

func matchRole6V2LocalBinding(cmd role6V2Command, now time.Time) (role6PublicEnvelopeV2, error) {
	var leaf role6V2PrivateLeaf
	var no role6PublicEnvelopeV2
	if len(cmd.Native) == 0 || len(cmd.Native) > 4096 || len(cmd.Salt) != sha256.Size ||
		bytes.Equal(cmd.Salt, make([]byte, sha256.Size)) || json.Unmarshal(cmd.Native, &leaf) != nil {
		return no, denied
	}
	canonical, err := json.Marshal(leaf)
	defer clear(canonical)
	if err != nil || !bytes.Equal(canonical, cmd.Native) || leaf.Schema != role6V2PrivateSchema {
		return no, denied
	}
	grant, err := readRole6PublicEnvelope(cmd.Grant, cmd.Expected, now)
	s := leaf.Scope
	if err != nil || grant.Issued != cmd.Original.OriginalIssued || grant.Expires != cmd.Original.OriginalExpires ||
		s.SourceCommit != grant.SourceCommit || s.SourceTree != grant.SourceTree || s.WorkflowCommit != grant.SourceCommit ||
		s.OriginalCutoff == 0 || s.OriginalCutoff != cmd.Original.OriginalCutoff ||
		s.PID == 0 || s.Session == 0 || s.Creation == 0 || s.ConsentGeneration == 0 || s.PreviousSlot == s.NextSlot {
		return no, denied
	}
	for _, hash := range []string{s.ProductManifest, s.Challenge, s.Catalog, s.Profile, s.Launcher,
		s.Installation, s.ApprovedRelease, s.PreviousSlot, s.NextSlot} {
		if !nonzeroDisposableHex(hash, 64) {
			return no, denied
		}
	}
	ids := [...]disposableNativeFileID{s.Root, s.Previous, s.Candidate, s.ProfileRecord, s.ExcludedRoot, s.ExcludedProfile}
	for i, id := range ids {
		if id.Volume == 0 || (i < 4 && id.Volume != s.Root.Volume) || !nonzeroDisposableHex(id.File, 32) {
			return no, denied
		}
		for _, prior := range ids[:i] {
			if id == prior {
				return no, denied
			}
		}
	}
	h := sha256.New()
	_, _ = h.Write([]byte(role6V2PrivateDomain))
	_, _ = h.Write(cmd.Salt)
	_, _ = h.Write(canonical)
	if hex.EncodeToString(h.Sum(nil)) != grant.Role6Commitment {
		return no, denied
	}
	approval, err := json.Marshal(role6V2ApprovalLeaf{"presense-disposable-reviewed-commitment-v2",
		grant.SourceCommit, grant.SourceTree, grant.Role6Commitment, grant.Issued, grant.Expires})
	if err != nil {
		return no, denied
	}
	approvalHash := sha256.Sum256(approval)
	if hex.EncodeToString(approvalHash[:]) != grant.ApprovalArtifactDigest {
		return no, denied
	}
	return grant, nil
}
