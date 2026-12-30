// update-metadata fetches one PresSense GitHub JSON response. It accepts no
// command-line options or credential source, and cannot download artifacts.
package main

import (
	"bytes"
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"mime"
	"net"
	"net/http"
	"os"
	"os/signal"
	"regexp"
	"strconv"
	"time"
)

const (
	host      = "api.github.com"
	repo      = "/repos/JediRhymeTrix/PresSense"
	maxInput  = 1024
	listLimit = 512 * 1024
	jsonLimit = 256 * 1024
	budget    = 8 * time.Second
)

var (
	errRequest  = errors.New("invalid-request")
	errResponse = errors.New("invalid-response")
	errTooBig   = errors.New("response-too-large")
	errNetwork  = errors.New("network-unavailable")
	tagPattern  = regexp.MustCompile(`^v(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-(alpha|beta|rc)\.[1-9][0-9]{0,8})?$`)
)

type request struct {
	path    string
	limit   int
	timeout time.Duration
}

func digest(s string, n int) bool {
	if len(s) != n {
		return false
	}
	nonzero := false
	for _, ch := range s {
		if !(ch >= '0' && ch <= '9') && !(ch >= 'a' && ch <= 'f') {
			return false
		}
		nonzero = nonzero || ch != '0'
	}
	return nonzero
}

func shape(kind, value string) (request, error) {
	r := request{limit: jsonLimit, timeout: budget}
	switch kind {
	case "repo":
		if value != "" {
			return request{}, errRequest
		}
		r.path = repo
	case "releases":
		if value != "1" && value != "2" && value != "3" {
			return request{}, errRequest
		}
		r.path, r.limit = repo+"/releases?per_page=20&page="+value, listLimit
	case "tag-ref":
		if value == "v0.2.0-alpha.19.1" {
			r.path = repo + "/git/ref/tags/" + value
			break
		}
		if len(value) > 64 || !tagPattern.MatchString(value) {
			return request{}, errRequest
		}
		// Match Rust semver's u64 version components, not regex shape alone.
		match := tagPattern.FindStringSubmatch(value)
		for _, component := range match[1:4] {
			if _, err := strconv.ParseUint(component, 10, 64); err != nil {
				return request{}, errRequest
			}
		}
		r.path = repo + "/git/ref/tags/" + value
	case "annotated-tag":
		if !digest(value, 40) {
			return request{}, errRequest
		}
		r.path = repo + "/git/tags/" + value
	case "asset-meta":
		id, err := strconv.ParseUint(value, 10, 64)
		if err != nil || id == 0 || strconv.FormatUint(id, 10) != value {
			return request{}, errRequest
		}
		r.path = repo + "/releases/assets/" + value
	case "attestations":
		if !digest(value, 64) {
			return request{}, errRequest
		}
		r.path = repo + "/attestations/sha256:" + value
	default:
		return request{}, errRequest
	}
	return r, nil
}

func decode(raw []byte) (request, error) {
	if len(raw) > maxInput {
		return request{}, errRequest
	}
	d := json.NewDecoder(bytes.NewReader(raw))
	d.UseNumber()
	if t, e := d.Token(); e != nil || t != json.Delim('{') {
		return request{}, errRequest
	}
	got := make(map[string]json.Token, 3)
	for d.More() {
		rawKey, err := d.Token()
		key, ok := rawKey.(string)
		if err != nil || !ok || (key != "kind" && key != "value" && key != "timeout_ms") {
			return request{}, errRequest
		}
		if _, exists := got[key]; exists {
			return request{}, errRequest
		}
		value, err := d.Token()
		if err != nil {
			return request{}, errRequest
		}
		if key == "timeout_ms" {
			if _, ok := value.(json.Number); !ok {
				return request{}, errRequest
			}
		} else if _, ok := value.(string); !ok {
			return request{}, errRequest
		}
		got[key] = value
	}
	if t, e := d.Token(); e != nil || t != json.Delim('}') {
		return request{}, errRequest
	}
	if _, e := d.Token(); e != io.EOF {
		return request{}, errRequest
	}
	kind, _ := got["kind"].(string)
	value, _ := got["value"].(string)
	r, err := shape(kind, value)
	if err != nil {
		return request{}, err
	}
	if timeout, ok := got["timeout_ms"].(json.Number); ok {
		ms, err := timeout.Int64()
		if err != nil || ms < 1 || ms > budget.Milliseconds() {
			return request{}, errRequest
		}
		r.timeout = time.Duration(ms) * time.Millisecond
	}
	return r, nil
}

func directTransport() *http.Transport {
	return &http.Transport{
		Proxy:                  nil, // Nothing from HTTP(S)_PROXY, system credentials, or Git config.
		DialContext:            (&net.Dialer{Timeout: 3 * time.Second}).DialContext,
		TLSClientConfig:        &tls.Config{MinVersion: tls.VersionTLS12},
		TLSHandshakeTimeout:    3 * time.Second,
		ResponseHeaderTimeout:  3 * time.Second,
		MaxResponseHeaderBytes: 32 * 1024,
		DisableCompression:     true,
		DisableKeepAlives:      true,
	}
}

func fetch(ctx context.Context, h http.RoundTripper, r request) ([]byte, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	address := "https://" + host + r.path
	q, err := http.NewRequestWithContext(ctx, http.MethodGet, address, nil)
	if err != nil || q.URL.Host != host || q.URL.Scheme != "https" || q.URL.User != nil || q.URL.Fragment != "" {
		return nil, errRequest
	}
	q.Header.Set("Accept", "application/vnd.github+json")
	q.Header.Set("X-GitHub-Api-Version", "2022-11-28")
	q.Header.Set("User-Agent", "PresSense-Update-Discovery")
	q.Header.Set("Accept-Encoding", "identity")
	client := http.Client{
		Transport: h, Timeout: budget, // No jar, auth, or shared default client.
		CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
	}
	resp, err := client.Do(q)
	if err != nil {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		return nil, errNetwork
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 || resp.Request == nil || resp.Request.URL.String() != address {
		return nil, errResponse
	}
	if encoding := resp.Header.Get("Content-Encoding"); encoding != "" && encoding != "identity" {
		return nil, errResponse
	}
	media, _, err := mime.ParseMediaType(resp.Header.Get("Content-Type"))
	if err != nil || (media != "application/json" && media != "application/vnd.github+json") {
		return nil, errResponse
	}
	if resp.ContentLength > int64(r.limit) {
		return nil, errTooBig
	}
	limit := r.limit
	if resp.ContentLength >= 0 && resp.ContentLength < int64(limit) {
		limit = int(resp.ContentLength)
	}
	// Cap before allocation; a lying length cannot enlarge the allocation.
	body := make([]byte, limit)
	n, err := io.ReadFull(resp.Body, body)
	if err != nil && err != io.ErrUnexpectedEOF && err != io.EOF {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		return nil, errNetwork
	}
	if err == nil {
		var extra [1]byte
		got, final := io.ReadFull(resp.Body, extra[:])
		if got != 0 {
			return nil, errTooBig
		}
		if final != io.EOF {
			return nil, errNetwork
		}
	}
	if ctx.Err() != nil {
		return nil, ctx.Err()
	}
	if n == 0 || (resp.ContentLength >= 0 && int64(n) != resp.ContentLength) ||
		!json.Valid(body[:n]) {
		return nil, errResponse
	}
	return body[:n], nil
}

func readCommand(ctx context.Context, in io.Reader) (request, error) {
	type result struct {
		request request
		err     error
	}
	ready := make(chan result, 1)
	go func() {
		raw, err := io.ReadAll(io.LimitReader(in, maxInput+1))
		if err != nil {
			ready <- result{err: errRequest}
			return
		}
		r, err := decode(raw)
		ready <- result{request: r, err: err}
	}()
	select {
	case <-ctx.Done():
		return request{}, ctx.Err()
	case r := <-ready:
		return r.request, r.err
	}
}

func emit(ctx context.Context, out io.Writer, body []byte) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	done := make(chan error, 1)
	go func() {
		n, err := out.Write(body)
		if err == nil && n != len(body) {
			err = io.ErrShortWrite
		}
		done <- err
	}()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case err := <-done:
		if ctx.Err() != nil {
			return ctx.Err()
		}
		return err
	}
}

func run(ctx context.Context, read io.Reader, write io.Writer) error {
	r, err := readCommand(ctx, read)
	if err != nil {
		return err
	}
	ctx, expire := context.WithTimeout(ctx, r.timeout)
	defer expire()
	t := directTransport()
	defer t.CloseIdleConnections()
	body, err := fetch(ctx, t, r)
	if err != nil {
		return err
	}
	return emit(ctx, write, body)
}

func main() {
	if len(os.Args) != 1 {
		fmt.Fprintln(os.Stderr, "invalid-request")
		os.Exit(2)
	}
	signals, stop := signal.NotifyContext(context.Background(), os.Interrupt)
	defer stop()
	ctx, expire := context.WithTimeout(signals, budget)
	defer expire()
	if err := run(ctx, os.Stdin, os.Stdout); err != nil {
		switch {
		case errors.Is(err, errRequest):
			fmt.Fprintln(os.Stderr, "invalid-request")
		case errors.Is(err, errTooBig):
			fmt.Fprintln(os.Stderr, "response-too-large")
		case errors.Is(err, context.Canceled), errors.Is(err, context.DeadlineExceeded):
			fmt.Fprintln(os.Stderr, "cancelled")
		default:
			fmt.Fprintln(os.Stderr, "metadata-unavailable")
		}
		os.Exit(1)
	}
}
