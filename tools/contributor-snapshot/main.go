// Produces one public attribution snapshot for the About panel. Not a runtime tool.
package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/tls"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"image"
	"image/color"
	_ "image/gif"
	_ "image/jpeg"
	_ "image/png"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

const repoID uint64 = 1480203745
const repo = "JediRhymeTrix/PresSense"
const ownerLogin = "JediRhymeTrix"
const ownerID uint64 = 26216205
const magic = "PSCO1\n"
const side = 48
const pixels = side * side * 4
const maxPeople = 32
const maxBundle = 16*1024 + maxPeople*pixels
const ttl = 14 * 24 * time.Hour
const apiRoot = "https://api.github.com/repos/" + repo
const mainRef = apiRoot + "/git/ref/heads/main"

var loginRE = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9-]{0,38}$`)
var revisionRE = regexp.MustCompile(`^[a-f0-9]{40}$`)

type publicUser struct {
	Login   string `json:"login"`
	ID      uint64 `json:"id"`
	Kind    string `json:"type"`
	Profile string `json:"html_url"`
	Avatar  string `json:"avatar_url"`
}
type publicRepo struct {
	ID         uint64     `json:"id"`
	Name       string     `json:"full_name"`
	Visibility string     `json:"visibility"`
	Private    bool       `json:"private"`
	Fork       bool       `json:"fork"`
	Owner      publicUser `json:"owner"`
}
type person struct {
	Login      string `json:"login"`
	ID         uint64 `json:"id"`
	Owner      bool   `json:"owner"`
	AvatarHash string `json:"avatar_sha256,omitempty"`
}
type manifest struct {
	Schema int      `json:"schema"`
	Repo   uint64   `json:"repository_id"`
	Source string   `json:"source"`
	Roster []person `json:"roster"`
}
type cachedAvatar struct {
	URL  string `json:"url"`
	Time int64  `json:"time"`
	ETag string `json:"etag,omitempty"`
	Hash string `json:"sha256"`
	RGBA []byte `json:"rgba"`
}
type cache struct {
	Schema     int                     `json:"schema"`
	Repo       uint64                  `json:"repository_id"`
	Source     string                  `json:"source"`
	BundleHash string                  `json:"bundle_sha256"`
	RosterTime int64                   `json:"roster_time"`
	RosterETag string                  `json:"roster_etag,omitempty"`
	Roster     []publicUser            `json:"public_roster"`
	Images     map[uint64]cachedAvatar `json:"images"`
}
type reply struct {
	status int
	body   []byte
	header http.Header
}
type reader func(context.Context, string, string, int) (reply, error)

func hash(p []byte) string { d := sha256.Sum256(p); return hex.EncodeToString(d[:]) }
func avatarURL(id uint64) string {
	return fmt.Sprintf("https://avatars.githubusercontent.com/u/%d?v=4&s=96", id)
}
func validUser(p publicUser) bool {
	return p.ID != 0 && loginRE.MatchString(p.Login) && !strings.HasSuffix(p.Login, "-") && !strings.Contains(p.Login, "--") &&
		p.Kind == "User" && p.Profile == "https://github.com/"+p.Login &&
		p.Avatar == fmt.Sprintf("https://avatars.githubusercontent.com/u/%d?v=4", p.ID)
}
func humanLogin(login string) bool {
	// Common service/pseudo identities can be attributed by email without
	// establishing personal authorship. Credit public linked people, not them.
	switch strings.ToLower(login) {
	case "noreply", "no-reply", "github-actions", "web-flow", "dependabot", "renovate", "github":
		return false
	}
	return true
}
func roster(raw []publicUser, owner publicUser) ([]publicUser, error) {
	if !validUser(owner) || owner.Login != ownerLogin || owner.ID != ownerID {
		return nil, errors.New("unverified owner")
	}
	people := []publicUser{owner}
	ids := map[uint64]bool{owner.ID: true}
	names := map[string]bool{strings.ToLower(owner.Login): true}
	ownerSeen := false
	if len(raw) > maxPeople {
		return nil, errors.New("roster over bound")
	}
	for _, row := range raw {
		if row.Kind != "User" || !humanLogin(row.Login) {
			continue
		}
		if !validUser(row) {
			return nil, errors.New("malformed attribution")
		}
		if row.ID == owner.ID && row.Login == owner.Login {
			if ownerSeen {
				return nil, errors.New("duplicate owner identity")
			}
			ownerSeen = true
			continue
		}
		lower := strings.ToLower(row.Login)
		if ids[row.ID] || names[lower] {
			return nil, errors.New("duplicate identity")
		}
		ids[row.ID] = true
		names[lower] = true
		people = append(people, row)
	}
	if len(people) > maxPeople {
		return nil, errors.New("roster over bound")
	}
	sort.Slice(people[1:], func(a, b int) bool { return strings.ToLower(people[a+1].Login) < strings.ToLower(people[b+1].Login) })
	return people, nil
}
func responseClient() *http.Client {
	return &http.Client{
		Timeout: 8 * time.Second,
		Transport: &http.Transport{Proxy: nil, DisableCompression: true, DisableKeepAlives: true,
			TLSClientConfig:     &tls.Config{MinVersion: tls.VersionTLS12},
			DialContext:         (&net.Dialer{Timeout: 3 * time.Second}).DialContext,
			TLSHandshakeTimeout: 3 * time.Second, ResponseHeaderTimeout: 3 * time.Second, MaxResponseHeaderBytes: 16 * 1024},
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
}
func fetch(client *http.Client) reader {
	return func(ctx context.Context, url, etag string, cap int) (reply, error) {
		q, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
		if err != nil || q.URL.Scheme != "https" || q.URL.User != nil || q.URL.Fragment != "" {
			return reply{}, errors.New("invalid request")
		}
		if url != apiRoot && url != mainRef && url != apiRoot+"/contributors?anon=false&per_page=32" &&
			(q.URL.Host != "avatars.githubusercontent.com" || !regexp.MustCompile(`^/u/[1-9][0-9]*\?v=4&s=96$`).MatchString(q.URL.RequestURI())) {
			return reply{}, errors.New("unexpected endpoint")
		}
		q.Header.Set("User-Agent", "PresSense contributor packaging")
		q.Header.Set("Accept-Encoding", "identity")
		if q.URL.Host == "api.github.com" {
			q.Header.Set("Accept", "application/vnd.github+json")
		}
		if goodTag(etag) {
			q.Header.Set("If-None-Match", etag)
		}
		r, e := client.Do(q)
		if e != nil {
			return reply{}, e
		}
		defer r.Body.Close()
		if r.Request == nil || r.Request.URL.String() != url {
			return reply{}, errors.New("unexpected final URL")
		}
		if r.StatusCode == http.StatusNotModified {
			return reply{status: r.StatusCode, header: r.Header}, nil
		}
		if r.StatusCode != http.StatusOK || r.ContentLength > int64(cap) ||
			(r.Header.Get("Content-Encoding") != "" && r.Header.Get("Content-Encoding") != "identity") {
			return reply{}, errors.New("unusable response")
		}
		b, e := io.ReadAll(io.LimitReader(r.Body, int64(cap+1)))
		if e != nil || len(b) > cap || ctx.Err() != nil {
			return reply{}, errors.New("bounded response failed")
		}
		return reply{status: r.StatusCode, body: b, header: r.Header}, nil
	}
}
func goodTag(x string) bool {
	return len(x) > 1 && len(x) <= 160 && strings.HasSuffix(x, `"`) &&
		(strings.HasPrefix(x, `"`) || strings.HasPrefix(x, `W/"`)) && !strings.ContainsAny(x, "\r\n\x00")
}
func raster(blob []byte) ([]byte, error) {
	cfg, _, e := image.DecodeConfig(bytes.NewReader(blob))
	if e != nil || cfg.Width < 1 || cfg.Height < 1 || cfg.Width > 128 || cfg.Height > 128 {
		return nil, errors.New("avatar dimensions out of range")
	}
	img, _, e := image.Decode(bytes.NewReader(blob))
	if e != nil {
		return nil, e
	}
	bounds := img.Bounds()
	if bounds.Dx() != cfg.Width || bounds.Dy() != cfg.Height {
		return nil, errors.New("avatar shape changed")
	}
	out := make([]byte, pixels)
	d := min(cfg.Width, cfg.Height)
	for y := 0; y < side; y++ {
		for x := 0; x < side; x++ {
			p := color.NRGBAModel.Convert(img.At(bounds.Min.X+(cfg.Width-d)/2+(2*x+1)*d/(2*side),
				bounds.Min.Y+(cfg.Height-d)/2+(2*y+1)*d/(2*side))).(color.NRGBA)
			dx, dy := 2*x+1-side, 2*y+1-side
			r2 := dx*dx + dy*dy
			lo, hi := (side-2)*(side-2), side*side
			coverage := 255
			if r2 >= hi {
				coverage = 0
			} else if r2 > lo {
				coverage = (hi - r2) * 255 / (hi - lo)
			}
			i := (y*side + x) * 4
			if coverage > 0 {
				out[i], out[i+1], out[i+2], out[i+3] = p.R, p.G, p.B, uint8(int(p.A)*coverage/255)
			}
		}
	}
	return out, nil
}

func packed(source string, rows []publicUser, imgs map[uint64]cachedAvatar) ([]byte, error) {
	if !revisionRE.MatchString(source) {
		return nil, errors.New("invalid revision")
	}
	m := manifest{Schema: 1, Repo: repoID, Source: source}
	var data bytes.Buffer
	for _, p := range rows {
		row := person{Login: p.Login, ID: p.ID, Owner: p.ID == ownerID}
		if img, ok := imgs[p.ID]; ok && validImage(p.ID, img) {
			row.AvatarHash = img.Hash
			data.Write(img.RGBA)
		}
		m.Roster = append(m.Roster, row)
	}
	payload, e := json.Marshal(m)
	if e != nil {
		return nil, e
	}
	out := make([]byte, len(magic)+4)
	copy(out, magic)
	binary.LittleEndian.PutUint32(out[len(magic):], uint32(len(payload)))
	out = append(out, payload...)
	return append(out, data.Bytes()...), nil
}
func validImage(id uint64, c cachedAvatar) bool {
	return c.URL == avatarURL(id) && len(c.RGBA) == pixels && c.Hash == hash(c.RGBA)
}
func fresh(unix int64, now time.Time) bool {
	elapsed := now.Sub(time.Unix(unix, 0))
	return elapsed >= 0 && elapsed <= ttl
}

func confirmsHead(ctx context.Context, get reader, source string) bool {
	if !revisionRE.MatchString(source) {
		return false
	}
	result, err := get(ctx, mainRef, "", 64*1024)
	if err != nil || result.status != 200 {
		return false
	}
	var ref struct {
		Name   string `json:"ref"`
		Object struct {
			Kind string `json:"type"`
			SHA  string `json:"sha"`
		} `json:"object"`
	}
	return json.Unmarshal(result.body, &ref) == nil && ref.Name == "refs/heads/main" &&
		ref.Object.Kind == "commit" && ref.Object.SHA == source
}
func rebuild(ctx context.Context, get reader, source string, prior cache, priorBundle []byte, now time.Time) ([]byte, cache, error) {
	if prior.Schema != 1 || prior.Repo != repoID {
		prior = cache{}
		priorBundle = nil
	}

	if prior.Schema == 1 && prior.Repo == repoID && prior.Source == source && len(priorBundle) <= maxBundle &&
		bundleSource(priorBundle) == source && bundleValid(priorBundle) && prior.BundleHash == hash(priorBundle) {
		// The approved artifact for this immutable source release is frozen.
		return priorBundle, prior, nil
	}
	ownerResp, e := get(ctx, apiRoot, "", 256*1024)
	var canonical publicRepo
	if e != nil || ownerResp.status != 200 || json.Unmarshal(ownerResp.body, &canonical) != nil ||
		canonical.ID != repoID || canonical.Name != repo || canonical.Visibility != "public" || canonical.Private || canonical.Fork {
		return nil, cache{}, errors.New("unverified repository")
	}
	if !confirmsHead(ctx, get, source) {
		return nil, cache{}, errors.New("fresh roster is not anchored to the checked source")
	}
	etag := ""
	if prior.Schema == 1 && prior.Repo == repoID && goodTag(prior.RosterETag) && fresh(prior.RosterTime, now) {
		etag = prior.RosterETag
	}
	listing, e := get(ctx, apiRoot+"/contributors?anon=false&per_page=32", etag, 192*1024)
	var rows []publicUser
	if e != nil {
		return nil, cache{}, e
	}
	if listing.status == 304 && etag != "" {
		rows = prior.Roster
	} else if listing.status == 200 && !strings.Contains(strings.ToLower(strings.Join(listing.header.Values("Link"), ",")), `rel="next"`) &&
		json.Unmarshal(listing.body, &rows) == nil && rows != nil {
		etag = listing.header.Get("ETag")
	} else {
		return nil, cache{}, errors.New("partial or unverified roster")
	}
	if !confirmsHead(ctx, get, source) {
		return nil, cache{}, errors.New("public source moved during roster read")
	}
	clean, e := roster(rows, canonical.Owner)
	if e != nil {
		return nil, cache{}, e
	}
	current := cache{Schema: 1, Repo: repoID, Source: source, RosterTime: now.Unix(), RosterETag: etag, Roster: clean, Images: map[uint64]cachedAvatar{}}
	for _, p := range clean {
		img, found := prior.Images[p.ID]
		known := found && validImage(p.ID, img)
		if known && fresh(img.Time, now) {
			current.Images[p.ID] = img
			continue
		}
		validator := ""
		if known && goodTag(img.ETag) {
			validator = img.ETag
		}
		req, e := get(ctx, avatarURL(p.ID), validator, 48*1024)
		if e != nil {
			continue
		} // Keep valid credit; initials remain on avatar failure.
		if req.status == 304 && validator != "" {
			img.Time = now.Unix()
			current.Images[p.ID] = img
			continue
		}
		if req.status != 200 {
			continue
		}
		raw, e := raster(req.body)
		if e != nil {
			continue
		}
		current.Images[p.ID] = cachedAvatar{URL: avatarURL(p.ID), RGBA: raw, Hash: hash(raw), Time: now.Unix(), ETag: req.header.Get("ETag")}
	}
	bundle, e := packed(source, clean, current.Images)
	if e != nil {
		return nil, cache{}, e
	}
	current.BundleHash = hash(bundle)
	return bundle, current, nil
}
func readCap(path string, cap int) ([]byte, error) {
	f, e := os.Open(path)
	if e != nil {
		return nil, e
	}
	defer f.Close()
	b, e := io.ReadAll(io.LimitReader(f, int64(cap+1)))
	if e != nil || len(b) > cap {
		return nil, errors.New("cache input exceeds cap")
	}
	return b, nil
}
func sameWrite(path string, data []byte) error {
	if previous, e := readCap(path, len(data)); e == nil && bytes.Equal(previous, data) {
		return nil
	}
	if e := os.MkdirAll(filepath.Dir(path), 0755); e != nil {
		return e
	}
	f, e := os.CreateTemp(filepath.Dir(path), ".snapshot-*")
	if e != nil {
		return e
	}
	defer os.Remove(f.Name())
	if e = f.Chmod(0644); e != nil {
		f.Close()
		return e
	}
	if _, e = f.Write(data); e != nil {
		f.Close()
		return e
	}
	if e = f.Close(); e != nil {
		return e
	}
	return os.Rename(f.Name(), path)
}
func main() {
	source := flag.String("revision", "", "exact source revision")
	cacheDir := flag.String("cache-dir", "", "isolated trusted CI cache")
	fallback := flag.String("fallback", "", "checked-in deterministic snapshot")
	output := flag.String("output", "", "output snapshot location")
	online := flag.Bool("online", false, "allow only canonical public reads")
	flag.Parse()
	if !revisionRE.MatchString(*source) || *cacheDir == "" || *output == "" || *fallback == "" || flag.NArg() != 0 {
		os.Exit(2)
	}
	owner := publicUser{Login: ownerLogin, ID: ownerID, Kind: "User", Profile: "https://github.com/" + ownerLogin,
		Avatar: fmt.Sprintf("https://avatars.githubusercontent.com/u/%d?v=4", ownerID)}
	offline, e := readCap(*fallback, maxBundle)
	if e != nil || !bundleValid(offline) {
		offline, _ = packed(strings.Repeat("0", 40), []publicUser{owner}, nil)
	}
	bundle := offline
	if *online {
		indexPath := filepath.Join(*cacheDir, "cache.json")
		blobPath := filepath.Join(*cacheDir, "snapshot.bin")
		var old cache
		if raw, e := readCap(indexPath, 2*maxBundle); e == nil {
			if json.Unmarshal(raw, &old) != nil {
				old = cache{}
			}
		}
		prior, _ := readCap(blobPath, maxBundle)
		if !bundleValid(prior) {
			prior = nil
		}
		ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
		next, newCache, e := rebuild(ctx, fetch(responseClient()), *source, old, prior, time.Now())
		cancel()
		if e == nil {
			bundle = next
			if encoded, e := json.Marshal(newCache); e == nil {
				if sameWrite(blobPath, next) == nil {
					_ = sameWrite(indexPath, encoded)
				}
			}
		} else {
			fmt.Fprintln(os.Stderr, "Public contributor refresh unavailable; using checked-in snapshot.")
		}
	}
	if e := sameWrite(*output, bundle); e != nil {
		fmt.Fprintln(os.Stderr, "Could not write contributor snapshot")
		os.Exit(1)
	}
}
func bundleSource(blob []byte) string {
	if len(blob) < len(magic)+4 || string(blob[:len(magic)]) != magic {
		return ""
	}
	n := int(binary.LittleEndian.Uint32(blob[len(magic):]))
	if n < 1 || n > 16*1024 || len(magic)+4+n > len(blob) {
		return ""
	}
	var m manifest
	if json.Unmarshal(blob[len(magic)+4:len(magic)+4+n], &m) != nil {
		return ""
	}
	return m.Source
}

func bundleValid(blob []byte) bool {
	if len(blob) < len(magic)+4 || len(blob) > maxBundle || string(blob[:len(magic)]) != magic {
		return false
	}
	n := int(binary.LittleEndian.Uint32(blob[len(magic):]))
	start := len(magic) + 4
	if n < 1 || n > 16*1024 || start+n > len(blob) {
		return false
	}
	var m manifest
	if json.Unmarshal(blob[start:start+n], &m) != nil || m.Schema != 1 || m.Repo != repoID || !revisionRE.MatchString(m.Source) ||
		len(m.Roster) < 1 || len(m.Roster) > maxPeople {
		return false
	}
	data := blob[start+n:]
	names := map[string]bool{}
	ids := map[uint64]bool{}
	for i, p := range m.Roster {
		name := strings.ToLower(p.Login)
		if p.ID == 0 || !loginRE.MatchString(p.Login) || strings.HasSuffix(p.Login, "-") || strings.Contains(p.Login, "--") ||
			!humanLogin(p.Login) || p.Owner != (i == 0) || (p.Owner && (p.Login != ownerLogin || p.ID != ownerID)) || names[name] || ids[p.ID] {
			return false
		}
		names[name] = true
		ids[p.ID] = true
		if p.AvatarHash != "" {
			if len(data) < pixels || hash(data[:pixels]) != p.AvatarHash {
				return false
			}
			data = data[pixels:]
		}
	}
	return len(data) == 0
}
