//go:build windows && presense_user_launcher

// The self-contained per-user launcher shares only the production Sigstore verifier.
// It has no access to commissioned installations, tokens or machine-level state.
package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"

	"golang.org/x/mod/semver"
)

const (
	userRepo   = "JediRhymeTrix/PresSense"
	userAPI    = "https://api.github.com/repos/" + userRepo
	userTarget = "windows-x64-managed-v1"
)

type userAsset struct {
	ID            uint64
	Name          string
	Size          int64
	State, Digest string
	Browser       string `json:"browser_download_url"`
}
type userRelease struct {
	ID                           uint64
	Tag                          string `json:"tag_name"`
	Commit                       string `json:"target_commitish"`
	Draft, Immutable, Prerelease bool
	Assets                       []userAsset
}
type userVersion struct {
	Tag                          string
	Commit                       string
	Release, Run, Index, Managed uint64
	IndexSHA, ManagedSHA         string
	Images                       map[string]string
}
type userPackage struct {
	Version userVersion
	Zip     []byte
}

func userDigest(b []byte) string { return fmt.Sprintf("%x", sha256.Sum256(b)) }

// Never send application data, auth headers or caller-selected URLs.
func userGet(ctx context.Context, uri string, max int64) ([]byte, error) {
	cli := http.Client{Timeout: 75 * time.Second, CheckRedirect: func(req *http.Request, via []*http.Request) error {
		if len(via) > 3 || req.URL.Scheme != "https" || req.URL.User != nil || req.URL.Port() != "" {
			return denied
		}
		switch req.URL.Hostname() {
		case "release-assets.githubusercontent.com", "objects.githubusercontent.com":
			return nil
		}
		return denied
	}}
	req, err := http.NewRequestWithContext(ctx, "GET", uri, nil)
	if err != nil {
		return nil, err
	}
	req.Header.Set("User-Agent", "PresSense-managed-updater")
	res, err := cli.Do(req)
	if err != nil {
		return nil, err
	}
	defer res.Body.Close()
	if res.StatusCode != 200 || res.ContentLength > max {
		return nil, fmt.Errorf("GitHub HTTP %d or size mismatch", res.StatusCode)
	}
	data, err := io.ReadAll(io.LimitReader(res.Body, max+1))
	if err != nil || len(data) == 0 || int64(len(data)) > max {
		return nil, denied
	}
	return data, nil
}
func userMeta(ctx context.Context, path string, v any) error {
	raw, err := userGet(ctx, userAPI+path, 2<<20)
	if err != nil {
		return err
	}
	return json.Unmarshal(raw, v)
}
func userAssetBytes(ctx context.Context, tag string, a userAsset, limit int64) ([]byte, error) {
	link := repositoryURI + "/releases/download/" + tag + "/" + url.PathEscape(a.Name)
	if a.ID == 0 || a.State != "uploaded" || a.Size <= 0 || a.Size > limit || a.Browser != link {
		return nil, denied
	}
	raw, err := userGet(ctx, link, a.Size)
	if err != nil {
		return nil, err
	}
	if int64(len(raw)) != a.Size || a.Digest != "sha256:"+userDigest(raw) {
		return nil, denied
	}
	return raw, nil
}
func userRun(ctx context.Context, commit string, n uint64) error {
	var r struct {
		ID                              uint64
		Workflow                        uint64 `json:"workflow_id"`
		Attempt                         uint64 `json:"run_attempt"`
		Head                            string `json:"head_sha"`
		Branch                          string `json:"head_branch"`
		Event, Status, Conclusion, Path string
		Actor                           struct{ ID uint64 }
		Repository                      struct{ ID uint64 }
	}
	if n == 0 || userMeta(ctx, "/actions/runs/"+strconv.FormatUint(n, 10), &r) != nil || r.ID != n ||
		r.Workflow != 438364100 || r.Attempt != 1 || r.Head != commit || r.Branch != "main" ||
		r.Event != "workflow_dispatch" || r.Status != "completed" || r.Conclusion != "success" ||
		(r.Path != ".github/workflows/release.yml" && r.Path != ".github/workflows/release.yml@main") || r.Actor.ID != 41898282 || r.Repository.ID != 1480203745 {
		return denied
	}
	return nil
}

// The managed channel is deliberately narrower than informational browsing.
// Reuse the verifier's canonical Beta grammar. Neither GitHub's prerelease
// flag (which changes on promotion) nor an API response authorizes a package.
func userChannel(tag string) string {
	if betaTag.MatchString(tag) {
		return "beta"
	}
	return ""
}

func userNewer(old, next string) bool {
	return userChannel(old) != "" && userChannel(next) != "" && semver.Compare(next, old) > 0
}

// As in desktop discovery, reject a changing or incomplete inventory. Never
// substitute an older result when the highest eligible version fails proof.
func userLatest(page func(int) ([]userRelease, error)) (userRelease, error) {
	var best userRelease
	tags := map[string]bool{}
	ids := map[uint64]bool{}
	for n := 1; n <= 3; n++ {
		rows, err := page(n)
		if err != nil || len(rows) > 20 {
			return userRelease{}, denied
		}
		for _, row := range rows {
			if row.Draft || userChannel(row.Tag) == "" {
				continue
			}
			if row.ID == 0 || ids[row.ID] || tags[row.Tag] {
				return userRelease{}, denied
			}
			ids[row.ID], tags[row.Tag] = true, true
			if best.ID == 0 || userNewer(best.Tag, row.Tag) {
				best = row
			}
		}
		if len(rows) < 20 {
			if best.ID == 0 || !best.Immutable || !hash40.MatchString(best.Commit) {
				return userRelease{}, denied
			}
			return best, nil
		}
	}
	return userRelease{}, denied
}

func userDiscover(ctx context.Context, installed string) (*userPackage, error) {
	best, err := userLatest(func(n int) ([]userRelease, error) {
		var rows []userRelease
		err := userMeta(ctx, "/releases?per_page=20&page="+strconv.Itoa(n), &rows)
		if err != nil || rows == nil {
			return nil, denied
		}
		return rows, nil
	})
	if err != nil {
		return nil, err
	}
	if installed != "" {
		if userChannel(installed) == "" || semver.Compare(best.Tag, installed) < 0 {
			return nil, denied
		}
		if installed == best.Tag {
			return nil, nil
		}
	}
	p, err := userFetch(ctx, best.Tag)
	if err != nil {
		return nil, err
	}
	if p.Version.Release != best.ID || p.Version.Commit != best.Commit || p.Version.Tag != best.Tag {
		return nil, denied
	}
	return &p, nil
}

func userIndex(v userVersion, raw []byte, n int) error {
	channel := userChannel(v.Tag)
	if channel == "" {
		return denied
	}
	// Canonical schema emitted by release_subjects.py and candidate_payload.py.
	expected, err := json.Marshal(map[string]any{
		"schema": 1, "repository": userRepo, "tag": v.Tag, "channel": channel, "source_commit": v.Commit,
		"artifacts": []any{map[string]any{"target": userTarget, "version": v.Tag[1:], "size": n,
			"asset": "PresSense-" + v.Tag + "-windows-x64-managed.zip", "sha256": v.ManagedSHA}},
	})
	if err != nil || !bytes.Equal(append(expected, '\n'), raw) || v.IndexSHA != userDigest(raw) {
		return denied
	}
	return nil
}

func userFetch(ctx context.Context, tag string) (userPackage, error) {
	var none userPackage
	if userChannel(tag) == "" {
		return none, denied
	}
	var r userRelease
	var commit struct{ SHA string }
	if err := userMeta(ctx, "/releases/tags/"+tag, &r); err != nil {
		return none, err
	}
	if r.Tag != tag || r.ID == 0 || r.Draft || !r.Immutable || !hash40.MatchString(r.Commit) ||
		userMeta(ctx, "/commits/"+tag+"?per_page=1", &commit) != nil || commit.SHA != r.Commit {
		return none, denied
	}
	byName := make(map[string]userAsset)
	ids := make(map[uint64]bool)
	for _, a := range r.Assets {
		if a.ID == 0 || ids[a.ID] || a.Name == "" || byName[a.Name].ID != 0 {
			return none, denied
		}
		ids[a.ID] = true
		byName[a.Name] = a
	}
	info, err := userAssetBytes(ctx, tag, byName["BUILDINFO.txt"], 16384)
	if err != nil {
		return none, err
	}
	var run uint64
	prefix := "Build and smoke tests: " + repositoryURI + "/actions/runs/"
	for _, line := range strings.Split(string(info), "\n") {
		if strings.HasPrefix(line, prefix) {
			if run != 0 {
				return none, denied
			}
			run, err = strconv.ParseUint(strings.TrimPrefix(line, prefix), 10, 64)
			if err != nil {
				return none, err
			}
		}
	}
	if userRun(ctx, r.Commit, run) != nil {
		return none, fmt.Errorf("original protected workflow did not match")
	}
	checked := &firstRoleTrust{}
	verifySubject := func(name, key string, max int64) ([]byte, error) {
		data, e := userAssetBytes(ctx, tag, byName[name], max)
		if e != nil {
			return nil, e
		}
		proof, e := userAssetBytes(ctx, tag, byName[key+".sigstore.json"], maxRequest)
		if e != nil {
			return nil, e
		}
		q := request{1, name, userDigest(data), r.Commit, proof}
		_, e = authenticateUsingForRun(ctx, checked, q, signer, predicate, time.Time{},
			fmt.Sprintf("%s/actions/runs/%d/attempts/1", repositoryURI, run))
		if e != nil {
			return nil, fmt.Errorf("original %s signature failed", key)
		}
		return data, nil
	}
	const index = "update-index.json"
	zipName := "PresSense-" + tag + "-windows-x64-managed.zip"
	manifest, err := verifySubject(index, "index", 8192)
	if err != nil {
		return none, err
	}
	data, err := verifySubject(zipName, "managed", 128<<20)
	if err != nil {
		return none, err
	}
	v := userVersion{tag, r.Commit, r.ID, run, byName[index].ID, byName[zipName].ID,
		userDigest(manifest), userDigest(data), nil}
	if userIndex(v, manifest, len(data)) != nil {
		return none, fmt.Errorf("signed index mismatch")
	}
	return userPackage{v, data}, nil
}
