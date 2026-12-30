package main

import (
	"context"
	"errors"
	"io"
	"net/http"
	"strings"
	"testing"
	"time"
)

type transportFunc func(*http.Request) (*http.Response, error)

func (f transportFunc) RoundTrip(q *http.Request) (*http.Response, error) { return f(q) }

func TestStrictProtocol(t *testing.T) {
	for _, raw := range []string{
		`{"kind":"repo"}{"kind":"repo"}`,
		`{"kind":"repo","kind":"asset-meta","value":"2"}`,
		`{"kind":"repo","url":"https://example.invalid/"}`,
		`{"kind":"repo","value":null}`,
		`{"kind":"releases","value":"0"}`,
		`{"kind":"releases","value":"01"}`,
		`{"kind":"releases","value":"4"}`,
		`{"kind":"tag-ref","value":"v0.0.0-alpha.01"}`,
		`{"kind":"tag-ref","value":"v0.2.0-alpha.19.01"}`,
		`{"kind":"tag-ref","value":"v0.2.0-alpha.19.2"}`,
		`{"kind":"tag-ref","value":"v0.2.0-alpha.19.1+meta"}`,
		`{"kind":"tag-ref","value":"v0.0.0-alpha.1234567890"}`,
		`{"kind":"tag-ref","value":"v18446744073709551616.1.0"}`,
		`{"kind":"tag-ref","value":"v0.0.0%2f.."}`,
		`{"kind":"asset-meta","value":"+2"}`,
		`{"kind":"asset-meta","value":"02"}`,
		`{"kind":"annotated-tag","value":"abc"}`,
		`{"kind":"attestations","value":"../private"}`,
		strings.Repeat(" ", 1025) + `{"kind":"repo"}`,
	} {
		if _, err := decode([]byte(raw)); !errors.Is(err, errRequest) {
			t.Fatalf("accepted %q: %v", raw, err)
		}
	}
	for raw, suffix := range map[string]string{
		`{"kind":"repo"}`:                                                    "",
		`{"kind":"releases","value":"2"}`:                                    "/releases?per_page=20&page=2",
		`{"kind":"tag-ref","value":"v0.2.0-alpha.19.1"}`:                     "/git/ref/tags/v0.2.0-alpha.19.1",
		`{"kind":"tag-ref","value":"v0.2.0-rc.1"}`:                           "/git/ref/tags/v0.2.0-rc.1",
		`{"kind":"asset-meta","value":"761"}`:                                "/releases/assets/761",
		`{"kind":"annotated-tag","value":"` + strings.Repeat("a", 40) + `"}`: "/git/tags/" + strings.Repeat("a", 40),
		`{"kind":"attestations","value":"` + strings.Repeat("a", 64) + `"}`:  "/attestations/sha256:" + strings.Repeat("a", 64),
	} {
		got, err := decode([]byte(raw))
		if err != nil || got.path != repo+suffix {
			t.Fatalf("wrong protocol %q: %+v %v", raw, got, err)
		}
	}
}

func TestAdditionalDeadlineNeverWidensHelperBudget(t *testing.T) {
	for _, bad := range []string{"0", "8001", "1.0", "1e0", "-1", "true"} {
		if _, err := decode([]byte("{\"kind\":\"repo\",\"timeout_ms\":" + bad + "}")); !errors.Is(err, errRequest) {
			t.Fatal("invalid deadline accepted", bad)
		}
	}
	if r, err := decode([]byte("{\"kind\":\"repo\",\"timeout_ms\":1}")); err != nil || r.timeout != time.Millisecond {
		t.Fatal(r, err)
	}
}

func response(q *http.Request, status int, content string, length int64) *http.Response {
	return &http.Response{StatusCode: status, Request: q, ContentLength: length,
		Header: http.Header{"Content-Type": []string{"application/json; charset=utf-8"}},
		Body:   io.NopCloser(strings.NewReader(content))}
}

func TestStrictHostRedirectAndNoCredentials(t *testing.T) {
	r, _ := shape("releases", "1")
	for _, other := range []string{
		"https://api.github.com/repos/JediRhymeTrix/PresSense/releases",
		"https://release-assets.githubusercontent.com/x",
		"https://api.github.com.invalid/",
		"http://api.github.com/",
	} {
		calls := 0
		h := transportFunc(func(q *http.Request) (*http.Response, error) {
			calls++
			if q.Method != "GET" || q.URL.String() != "https://api.github.com"+r.path ||
				q.Header.Get("Authorization") != "" || q.Header.Get("Proxy-Authorization") != "" ||
				q.Header.Get("Cookie") != "" {
				t.Fatalf("unexpected request: %v", q)
			}
			out := response(q, 302, "{}", 2)
			out.Header.Set("Location", other)
			return out, nil
		})
		if body, err := fetch(context.Background(), h, r); len(body) != 0 || !errors.Is(err, errResponse) || calls != 1 {
			t.Fatalf("redirect not refused: %s %v calls=%d", body, err, calls)
		}
	}
	tr := directTransport()
	if tr.Proxy != nil || !tr.DisableCompression || !tr.DisableKeepAlives || tr.MaxResponseHeaderBytes <= 0 ||
		tr.TLSClientConfig.InsecureSkipVerify {
		t.Fatal("production transport policy drift")
	}
}

type countReader struct {
	left  int
	count *int
}

func (x *countReader) Read(p []byte) (int, error) {
	if x.left == 0 {
		return 0, io.EOF
	}
	n := len(p)
	if n > x.left {
		n = x.left
	}
	for i := 0; i < n; i++ {
		p[i] = ' '
	}
	x.left -= n
	*x.count += n
	return n, nil
}

func TestBoundBeforeReadAndRejectMalformedBody(t *testing.T) {
	r, _ := shape("repo", "")
	for _, known := range []bool{true, false} {
		read := 0
		h := transportFunc(func(q *http.Request) (*http.Response, error) {
			res := response(q, 200, "", -1)
			if known {
				res.ContentLength = int64(r.limit + 1)
			}
			res.Body = io.NopCloser(&countReader{left: r.limit + 500, count: &read})
			return res, nil
		})
		if _, err := fetch(context.Background(), h, r); !errors.Is(err, errTooBig) {
			t.Fatal(err)
		}
		want := r.limit + 1
		if known {
			want = 0
		}
		if read != want {
			t.Fatalf("read=%d, want=%d", read, want)
		}
	}
	for _, body := range []string{"", "{", "<html>not data</html>", "{}[]"} {
		if _, err := fetch(context.Background(), transportFunc(func(q *http.Request) (*http.Response, error) {
			return response(q, 200, body, int64(len(body))), nil
		}), r); !errors.Is(err, errResponse) {
			t.Fatal(err)
		}
	}
	good, err := fetch(context.Background(), transportFunc(func(q *http.Request) (*http.Response, error) {
		return response(q, 200, `{"test":true}`, -1), nil
	}), r)
	if string(good) != `{"test":true}` || err != nil {
		t.Fatal(string(good), err)
	}
}

func TestCancelledOrLateResultDoesNotEscape(t *testing.T) {
	r, _ := shape("repo", "")
	ctx, cancel := context.WithCancel(context.Background())
	late := transportFunc(func(q *http.Request) (*http.Response, error) {
		cancel()
		return response(q, 200, "{}", 2), nil
	})
	if data, err := fetch(ctx, late, r); len(data) != 0 || !errors.Is(err, context.Canceled) {
		t.Fatal(string(data), err)
	}
	short, stop := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer stop()
	stalled := transportFunc(func(q *http.Request) (*http.Response, error) {
		<-q.Context().Done()
		return nil, q.Context().Err()
	})
	if _, err := fetch(short, stalled, r); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
	reader, writer := io.Pipe()
	defer reader.Close()
	defer writer.Close()
	if _, err := readCommand(short, reader); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
	if err := emit(short, writer, []byte("{}")); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatal(err)
	}
}
