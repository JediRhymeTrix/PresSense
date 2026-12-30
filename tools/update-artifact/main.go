package main

import (
	"context"
	"crypto/sha256"
	"crypto/tls"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/url"
	"os"
	"os/signal"
	"regexp"
	"strings"
	"time"
)

const (
	capRequest  = 1024
	capIndex    = 256 << 10
	capArchive  = 128 << 20
	maxLifetime = 120 * time.Second
	releaseBase = "https://github.com/JediRhymeTrix/PresSense/releases/download/"
	// GitHub documents this exact host for release downloads:
	// https://docs.github.com/en/actions/reference/runners/github-hosted-runners#communication-requirements-for-github-hosted-runners
	releaseCDN = "release-assets.githubusercontent.com"
)

var (
	tagPattern = regexp.MustCompile(`^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(alpha|beta|rc)\.[1-9][0-9]{0,8})?$`)
	hexPattern = regexp.MustCompile(`^[0-9a-f]{64}$`)
	cdnPath    = regexp.MustCompile(`^/github-production-release-asset/[1-9][0-9]{0,19}/[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$`)
)

type request struct {
	protocol        int
	tag, role, name string
	size            int64
	sha             string
	deadlineMS      int64
}

// The supervisor owns the held private staging file. Bytes on stdout are
// provisional until successful exit AND independent verification of provenance.
func main() {
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt)
	defer cancel()
	// Covers I/O outside net/http (blocked inherited stdin/stdout), including
	// callers which fail to enforce their own process deadline.
	watchdog := time.AfterFunc(maxLifetime, func() { os.Exit(1) })
	defer watchdog.Stop()
	transport := newTransport()
	defer transport.CloseIdleConnections()
	code := run(ctx, os.Stdin, os.Stdout, os.Stderr, transport, time.Now, func(t time.Time) {
		watchdog.Reset(time.Until(t))
	})
	if code != 0 {
		os.Exit(code)
	}
}

func newTransport() *http.Transport {
	return &http.Transport{
		// Do not use DefaultTransport: it has ambient proxy behavior.
		DialContext:            (&net.Dialer{}).DialContext,
		DisableCompression:     true,
		DisableKeepAlives:      true,
		MaxResponseHeaderBytes: 16 << 10,
		TLSClientConfig:        &tls.Config{MinVersion: tls.VersionTLS12},
		// Disable automatic HTTP/2 (including wire logging via http2debug).
		TLSNextProto: map[string]func(string, *tls.Conn) http.RoundTripper{},
	}
}

func run(parent context.Context, in io.Reader, out, diagnostics io.Writer, transport http.RoundTripper, now func() time.Time, tighten func(time.Time)) int {
	fail := func(atom string) int {
		// Only compile-time atoms reach diagnostics. Never print Go HTTP errors.
		_, _ = io.WriteString(diagnostics, atom+"\n")
		return 1
	}
	bootDeadline := now().Add(maxLifetime)
	req, valid := decode(in)
	if !valid || !req.valid() {
		return fail("invalid-request")
	}
	deadline := time.UnixMilli(req.deadlineMS)
	if !deadline.After(now()) || deadline.After(bootDeadline) {
		return fail("invalid-deadline")
	}
	tighten(deadline)
	ctx, cancel := context.WithDeadline(parent, deadline)
	defer cancel()
	if atom := fetch(ctx, transport, req, out); atom != "" {
		return fail(atom)
	}
	return 0
}

func decode(in io.Reader) (request, bool) {
	var r request
	input := &io.LimitedReader{R: in, N: capRequest + 1}
	d := json.NewDecoder(input)
	first, err := d.Token()
	if err != nil || first != json.Delim('{') {
		return r, false
	}
	keys := map[string]any{
		"protocol": &r.protocol, "tag": &r.tag, "role": &r.role, "name": &r.name,
		"size": &r.size, "sha256": &r.sha, "deadline_unix_ms": &r.deadlineMS,
	}
	for d.More() {
		token, err := d.Token()
		if err != nil {
			return r, false
		}
		key, isString := token.(string)
		if !isString {
			return r, false
		}
		dest, exists := keys[key]
		if !exists || d.Decode(dest) != nil {
			return r, false
		}
		delete(keys, key)
	}
	end, err := d.Token()
	if err != nil || end != json.Delim('}') || len(keys) != 0 {
		return r, false
	}
	_, err = d.Token()
	return r, err == io.EOF && input.N > 0
}

func (r request) valid() bool {
	if r.protocol != 1 || len(r.tag) > 64 || (r.tag != "v0.2.0-alpha.19.1" && !tagPattern.MatchString(r.tag)) || !hexPattern.MatchString(r.sha) || r.size < 1 {
		return false
	}
	if r.role == "index" {
		return r.name == "update-index.json" && r.size <= capIndex
	}
	if r.size > capArchive {
		return false
	}
	if r.role == "windows-x64-managed-v1" {
		return r.name == "PresSense-"+r.tag+"-windows-x64-managed.zip"
	}
	var extension string
	switch r.role {
	case "windows-x64", "windows-x64-transient":
		extension = ".zip"
	case "linux-x64", "macos-arm64":
		extension = ".tar.gz"
	default:
		return false
	}
	return r.name == "PresSense-"+r.tag+"-"+r.role+extension
}

func redirect(h http.Header) (string, bool) {
	values := h.Values("Location")
	if len(values) != 1 || len(values[0]) > 8192 || strings.Contains(values[0], "#") {
		return "", false
	}
	raw := values[0]
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "https" || u.Host != releaseCDN ||
		u.User != nil || u.Opaque != "" || u.Fragment != "" || u.RawFragment != "" ||
		u.RawPath != "" || !cdnPath.MatchString(u.Path) || u.RawQuery == "" {
		return "", false
	}
	return raw, true
}

func fetch(ctx context.Context, rt http.RoundTripper, r request, out io.Writer) string {
	address := releaseBase + r.tag + "/" + r.name
	for hop := 0; hop <= 1; hop++ {
		if ctx.Err() != nil {
			return "transfer-canceled"
		}
		req, err := http.NewRequestWithContext(ctx, http.MethodGet, address, nil)
		if err != nil {
			return "invalid-request"
		}
		req.Header.Set("User-Agent", "PresSense-Update-Artifact/1")
		req.Header.Set("Accept-Encoding", "identity")
		req.Close = true
		// RoundTrip directly: no redirect machinery, credentials, cookies or referrer.
		res, err := rt.RoundTrip(req)
		if err != nil {
			if ctx.Err() != nil {
				return "transfer-canceled"
			}
			return "transfer-failed"
		}
		switch res.StatusCode {
		case 301, 302, 303, 307, 308:
			next, ok := redirect(res.Header)
			_ = res.Body.Close()
			if hop != 0 || !ok {
				return "redirect-rejected"
			}
			address = next
		case 200:
			defer res.Body.Close()
			return copyVerified(ctx, res, r, out)
		default:
			_ = res.Body.Close()
			return "status-rejected"
		}
	}
	return "redirect-rejected"
}

func copyVerified(ctx context.Context, res *http.Response, r request, out io.Writer) string {
	if res.Uncompressed || len(res.Header.Values("Content-Encoding")) != 0 ||
		len(res.Header.Values("Content-Range")) != 0 || res.ContentLength < -1 {
		return "encoding-rejected"
	}
	if res.ContentLength >= 0 && res.ContentLength != r.size {
		return "length-mismatch"
	}
	digest := sha256.New()
	// Never write the trailing probe byte. The supervisor must discard partial
	// stages on every failure, timeout or cancellation.
	copied, err := io.CopyN(io.MultiWriter(digest, out), res.Body, r.size)
	if ctx.Err() != nil {
		return "transfer-canceled"
	}
	if err != nil || copied != r.size {
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			return "length-mismatch"
		}
		return "transfer-failed"
	}
	var extra [1]byte
	n, err := io.ReadFull(res.Body, extra[:])
	if ctx.Err() != nil {
		return "transfer-canceled"
	}
	if n != 0 {
		return "length-mismatch"
	}
	if err != io.EOF {
		return "transfer-failed"
	}
	if hex.EncodeToString(digest.Sum(nil)) != r.sha {
		return "digest-mismatch"
	}
	return ""
}
