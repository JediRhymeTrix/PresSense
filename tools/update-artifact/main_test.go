package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"crypto/x509"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"
)

const fixtureCDN = "https://release-assets.githubusercontent.com/github-production-release-asset/123/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee?sig=NEVER_LOG_TEST_TOKEN"

type transportFunc func(*http.Request) (*http.Response, error)

func (f transportFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func fixture(body string, length int64, status int) *http.Response {
	return &http.Response{StatusCode: status, Header: make(http.Header), Body: io.NopCloser(strings.NewReader(body)), ContentLength: length}
}

func good(exact string) map[string]any {
	return map[string]any{"protocol": 1, "tag": "v0.2.0-alpha.18", "role": "index", "name": "update-index.json",
		"size": len(exact), "sha256": fmt.Sprintf("%x", sha256.Sum256([]byte(exact))), "deadline_unix_ms": time.Now().Add(10 * time.Second).UnixMilli()}
}

func invoke(t *testing.T, ctx context.Context, req map[string]any, tr transportFunc) (int, string, string) {
	t.Helper()
	in, err := json.Marshal(req)
	if err != nil {
		t.Fatal(err)
	}
	var out, diag bytes.Buffer
	code := run(ctx, bytes.NewReader(in), &out, &diag, tr, time.Now, func(time.Time) {})
	if strings.Contains(diag.String(), "NEVER_LOG_TEST_TOKEN") {
		t.Fatal("signed value reached diagnostics")
	}
	return code, out.String(), strings.TrimSpace(diag.String())
}

func TestNormalEntrypointCanonicalAndSingleCDN(t *testing.T) {
	for _, via := range []bool{false, true} {
		t.Run(fmt.Sprint(via), func(t *testing.T) {
			t.Setenv("HTTPS_PROXY", "http://127.0.0.1:1")
			t.Setenv("HTTP_PROXY", "http://127.0.0.1:1")
			t.Setenv("GH_TOKEN", "ambient-token")
			transport := newTransport()
			if transport.Proxy != nil || !transport.DisableCompression || !transport.DisableKeepAlives || transport.MaxResponseHeaderBytes <= 0 {
				t.Fatal("unsafe production transport")
			}
			calls := 0
			var deadline time.Time
			code, out, diag := invoke(t, context.Background(), good("abc"), func(r *http.Request) (*http.Response, error) {
				calls++
				want := releaseBase + "v0.2.0-alpha.18/update-index.json"
				d, ok := r.Context().Deadline()
				if !ok {
					t.Fatal("no deadline")
				}
				if calls > 1 {
					want = fixtureCDN
					if d != deadline {
						t.Fatal("deadline renewed")
					}
				}
				deadline = d
				if r.URL.String() != want || r.Method != "GET" || r.Header.Get("Authorization") != "" || r.Header.Get("Proxy-Authorization") != "" ||
					r.Header.Get("Cookie") != "" || r.Header.Get("Referer") != "" || r.Header.Get("Accept-Encoding") != "identity" {
					t.Fatal("request outside transport contract")
				}
				if via && calls == 1 {
					res := fixture("", 0, 302)
					res.Header.Set("Location", fixtureCDN)
					res.Header.Set("Set-Cookie", "secret=should-not-forward")
					return res, nil
				}
				return fixture("abc", 3, 200), nil
			})
			wantCalls := 1
			if via {
				wantCalls = 2
			}
			if code != 0 || out != "abc" || diag != "" || calls != wantCalls {
				t.Fatalf("unexpected result: %d %q %q %d", code, out, diag, calls)
			}
		})
	}
}

func TestRedirectRefusedAndSignedValueNeverReported(t *testing.T) {
	cases := []string{
		"//release-assets.githubusercontent.com/base?sig=NEVER_LOG_TEST_TOKEN",
		"http" + strings.TrimPrefix(fixtureCDN, "https"),
		strings.Replace(fixtureCDN, "release-assets.", "release-assets.unknown.", 1),
		strings.Replace(fixtureCDN, "release-assets.", "user@release-assets.", 1),
		strings.Replace(fixtureCDN, ".com/", ".com:443/", 1),
		strings.Replace(fixtureCDN, ".com/", ".com./", 1),
		strings.Replace(fixtureCDN, "/123/", "/123/../123/", 1),
		fixtureCDN + "#fragment",
		"/other",
		"",
		fixtureCDN, // offered again on the second hop
	}
	for i, v := range cases {
		calls := 0
		code, out, diag := invoke(t, context.Background(), good("abc"), func(_ *http.Request) (*http.Response, error) {
			calls++
			res := fixture("", 0, 302)
			res.Header.Set("Location", v)
			return res, nil
		})
		if code == 0 || out != "" || diag != "redirect-rejected" || calls != 1+btoi(v == fixtureCDN) {
			t.Errorf("case %d accepted or issued an extra hop", i)
		}
	}
	code, out, diag := invoke(t, context.Background(), good("abc"), func(r *http.Request) (*http.Response, error) {
		if r.URL.Host == "github.com" {
			res := fixture("", 0, 302)
			res.Header.Set("Location", fixtureCDN)
			return res, nil
		}
		return nil, fmt.Errorf("sensitive failure: %s", r.URL.String())
	})
	if code == 0 || out != "" || diag != "transfer-failed" {
		t.Fatal("unexpected signed URL error handling")
	}
}
func btoi(b bool) int {
	if b {
		return 1
	}
	return 0
}

func TestBodyBoundAndDigest(t *testing.T) {
	for _, tc := range []struct {
		body                  string
		claimed               int64
		contentEncoding, want string
		written               int
	}{
		{"ab", 2, "", "length-mismatch", 0},
		{"abcd", 4, "", "length-mismatch", 0},
		{"ab", -1, "", "length-mismatch", 2},
		{"abcd", -1, "", "length-mismatch", 3},
		{"abd", 3, "", "digest-mismatch", 3},
		{"abc", 3, "gzip", "encoding-rejected", 0},
	} {
		code, out, diag := invoke(t, context.Background(), good("abc"), func(_ *http.Request) (*http.Response, error) {
			res := fixture(tc.body, tc.claimed, 200)
			if tc.contentEncoding != "" {
				res.Header.Set("Content-Encoding", tc.contentEncoding)
			}
			return res, nil
		})
		if code == 0 || len(out) != tc.written || diag != tc.want {
			t.Fatalf("case %+v: %d %q %q", tc, code, out, diag)
		}
	}
}

func TestRejectInvalidBeforeNetwork(t *testing.T) {
	for _, pair := range [][2]any{
		{"name", "../../update-index.json"}, {"tag", "v0.2.0-alpha.18?other"},
		{"role", "firmware"}, {"tag", "v00.2.0"}, {"sha256", "deadbeef"},
		{"size", capIndex + 1}, {"deadline_unix_ms", time.Now().Add(-time.Second).UnixMilli()},
		{"deadline_unix_ms", time.Now().Add(3 * time.Minute).UnixMilli()},
	} {
		r := good("abc")
		r[pair[0].(string)] = pair[1]
		code, _, _ := invoke(t, context.Background(), r, func(_ *http.Request) (*http.Response, error) {
			t.Fatal("invalid request accessed network")
			return nil, nil
		})
		if code == 0 {
			t.Fatal("invalid request accepted")
		}
	}
	for _, body := range []string{
		`{"protocol":1,"protocol":1}`,
		`{"protocol":1,"unknown":true}`,
		strings.Repeat(" ", capRequest+1),
	} {
		if _, ok := decode(strings.NewReader(body)); ok {
			t.Fatal("malformed JSON accepted")
		}
	}
}

type cancelReader struct {
	ctx    context.Context
	cancel context.CancelFunc
	once   bool
}

func (r *cancelReader) Read(p []byte) (int, error) {
	if !r.once {
		r.once = true
		p[0] = 'a'
		return 1, nil
	}
	r.cancel()
	return 0, r.ctx.Err()
}
func TestHotfixArtifactIdentity(t *testing.T) {
	r := request{protocol: 1, tag: "v0.2.0-alpha.19.1", role: "windows-x64-managed-v1",
		name: "PresSense-v0.2.0-alpha.19.1-windows-x64-managed.zip", sha: strings.Repeat("a", 64), size: 4096}
	if !r.valid() {
		t.Fatal("exact hotfix managed name denied")
	}
	for _, tag := range []string{"v0.2.0-alpha.19.01", "v0.2.0-alpha.19.2", "v0.2.0-alpha.19.1+meta"} {
		r.tag = tag
		r.name = "PresSense-" + tag + "-windows-x64-managed.zip"
		if r.valid() {
			t.Fatal("unreviewed dotted form", tag)
		}
	}
}

func TestManagedRoleCannotAliasPortableOrTransientArchive(t *testing.T) {
	r := request{protocol: 1, tag: "v0.2.0-beta.1", role: "windows-x64-managed-v1",
		name: "PresSense-v0.2.0-beta.1-windows-x64-managed.zip", sha: strings.Repeat("a", 64), size: 4096}
	if !r.valid() {
		t.Fatal("exact managed artifact denied")
	}
	for _, name := range []string{"PresSense-v0.2.0-beta.1-windows-x64.zip",
		"PresSense-v0.2.0-beta.1-windows-x64-transient.zip",
		"PresSense-v0.2.0-beta.1-windows-x64-managed-v1.zip"} {
		alias := r
		alias.name = name
		if alias.valid() {
			t.Fatal("nonmanaged name admitted", name)
		}
	}
	r.role = "windows-x64"
	if r.valid() {
		t.Fatal("managed file admitted as legacy archive")
	}
}

func TestCancelMidTransfer(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	code, out, diag := invoke(t, ctx, good("abc"), func(r *http.Request) (*http.Response, error) {
		res := fixture("", -1, 200)
		res.Body = io.NopCloser(&cancelReader{ctx: r.Context(), cancel: cancel})
		return res, nil
	})
	if code == 0 || out != "a" || diag != "transfer-canceled" {
		t.Fatalf("unexpected cancellation result %d %q %q", code, out, diag)
	}
}

func TestExecutableEntryInvalidWithoutNetwork(t *testing.T) {
	if os.Getenv("PRESSENSE_ARTIFACT_TEST_CHILD") == "1" {
		main()
		return
	}
	cmd := exec.Command(os.Args[0], "-test.run=^TestExecutableEntryInvalidWithoutNetwork$")
	cmd.Env = append(os.Environ(), "PRESSENSE_ARTIFACT_TEST_CHILD=1")
	cmd.Stdin = strings.NewReader(`{"tag":"NEVER_LOG_TEST_TOKEN"}`)
	out, err := cmd.CombinedOutput()
	if ex, ok := err.(*exec.ExitError); !ok || ex.ExitCode() != 1 || string(out) != "invalid-request\n" {
		t.Fatalf("unexpected executable result: %s %v", out, err)
	}
}

// Exercise real HTTP framing and TLS through loopback only. The dialer and
// roots are fixture overrides; regular code receives neither a URL nor roots.
func TestLocalTLSFramingAndCredentials(t *testing.T) {
	t.Setenv("HTTPS_PROXY", "http://127.0.0.1:1")
	t.Setenv("GH_TOKEN", "must-not-leak")
	fixtureServer := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "" || r.Header.Get("Proxy-Authorization") != "" ||
			r.Header.Get("Cookie") != "" || r.Header.Get("Referer") != "" || r.Header.Get("Accept-Encoding") != "identity" {
			t.Error("unexpected request headers")
		}
		switch r.Host {
		case "github.com":
			w.Header().Set("Location", fixtureCDN)
			w.Header().Set("Set-Cookie", "leak=bad")
			w.WriteHeader(302)
		case releaseCDN:
			// An actual TLS chunked response permits a body with trailing bytes.
			w.(http.Flusher).Flush()
			_, _ = io.WriteString(w, "abcd")
		default:
			t.Error("unexpected authority")
		}
	}))
	defer fixtureServer.Close()
	prod := newTransport()
	defer prod.CloseIdleConnections()
	prod.DialContext = func(ctx context.Context, network, address string) (net.Conn, error) {
		if address != "github.com:443" && address != releaseCDN+":443" {
			return nil, fmt.Errorf("unexpected dial")
		}
		return (&net.Dialer{}).DialContext(ctx, "tcp", fixtureServer.Listener.Addr().String())
	}
	roots := x509.NewCertPool()
	cert := fixtureServer.Certificate()
	roots.AddCert(cert)
	prod.TLSClientConfig.RootCAs = roots
	prod.TLSClientConfig.ServerName = cert.IPAddresses[0].String()
	code, out, diag := invoke(t, context.Background(), good("abc"), prod.RoundTrip)
	if code != 1 || out != "abc" || diag != "length-mismatch" {
		t.Fatalf("unexpected wire result: %d %q %q", code, out, diag)
	}
}
