package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"image"
	"image/color"
	"image/png"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func user(login string, id uint64) publicUser {
	return publicUser{Login: login, ID: id, Kind: "User", Profile: "https://github.com/" + login,
		Avatar: strings.Split(avatarURL(id), "&")[0]}
}
func avatar() []byte {
	m := image.NewNRGBA(image.Rect(0, 0, 2, 2))
	m.Set(0, 0, color.NRGBA{R: 255, A: 255})
	m.Set(1, 1, color.NRGBA{G: 255, A: 255})
	var b bytes.Buffer
	if e := png.Encode(&b, m); e != nil {
		panic(e)
	}
	return b.Bytes()
}
func encode(x any) []byte {
	b, e := json.Marshal(x)
	if e != nil {
		panic(e)
	}
	return b
}
func mkReader(t *testing.T, rows []publicUser, avatarReads *int, head *string) reader {
	return func(_ context.Context, url, eta string, cap int) (reply, error) {
		switch url {
		case apiRoot:
			return reply{status: 200, body: encode(publicRepo{
				Name: repo, ID: repoID, Visibility: "public", Owner: user(ownerLogin, ownerID)})}, nil
		case mainRef:
			return reply{status: 200, body: encode(map[string]any{"ref": "refs/heads/main", "object": map[string]string{"type": "commit", "sha": *head}})}, nil
		case apiRoot + "/contributors?anon=false&per_page=32":
			if eta == `"roster-1"` {
				return reply{status: 304}, nil
			}
			return reply{status: 200, body: encode(rows), header: http.Header{"Etag": {`"roster-1"`}}}, nil
		default:
			*avatarReads++
			if url != avatarURL(4) && url != avatarURL(8) && url != avatarURL(ownerID) {
				t.Fatalf("unexpected avatar path: %s", url)
			}
			if cap != 48*1024 {
				t.Fatal("wrong avatar cap")
			}
			if eta == `"avatar-1"` {
				return reply{status: 304}, nil
			}
			return reply{status: 200, body: avatar(), header: http.Header{"Etag": {`"avatar-1"`}}}, nil
		}
	}
}

func TestStableOwnerFirstAndPseudoExcluded(t *testing.T) {
	owner := user(ownerLogin, ownerID)
	first := []publicUser{user("Zed", 8), user("noreply", 10), owner, user("Alice", 4)}
	second := []publicUser{user("Alice", 4), owner, user("Zed", 8)}
	r, e := roster(first, owner)
	if e != nil || len(r) != 3 || r[0] != owner || r[1].Login != "Alice" || r[2].Login != "Zed" {
		t.Fatalf("%+v %v", r, e)
	}
	other, e := roster(second, owner)
	if e != nil {
		t.Fatal(e)
	}
	one, _ := packed(strings.Repeat("a", 40), r, nil)
	two, _ := packed(strings.Repeat("a", 40), other, nil)
	if !bytes.Equal(one, two) || !bundleValid(one) {
		t.Fatal("unstable canonical output")
	}
	cases := [][]publicUser{
		{user("Alice", 4), user("alice", 7)},
		{user("Alice", 4), user("Zed", 4)},
		{owner, owner},
		{{Login: "bad/link", ID: 77, Kind: "User"}},
	}
	for _, batch := range cases {
		if _, e := roster(batch, owner); e == nil {
			t.Fatalf("accepted %#v", batch)
		}
	}
}

func TestImmutableSameSourceAvoidsAllRequestsAndWrites(t *testing.T) {
	count := 0
	now := time.Unix(2000000000, 0)
	source := strings.Repeat("a", 40)
	get := mkReader(t, []publicUser{user("Alice", 4), user(ownerLogin, ownerID)}, &count, &source)
	one, prior, e := rebuild(context.Background(), get, source, cache{}, nil, now)
	if e != nil || count != 2 || !bundleValid(one) {
		t.Fatalf("%v %d", e, count)
	}
	never := func(context.Context, string, string, int) (reply, error) {
		t.Fatal("unchanged source made a request")
		return reply{}, nil
	}
	two, _, e := rebuild(context.Background(), never, source, prior, one, now.Add(2*ttl))
	if e != nil || !bytes.Equal(one, two) {
		t.Fatal("source not frozen")
	}
	file := filepath.Join(t.TempDir(), "snapshot.bin")
	if e = sameWrite(file, one); e != nil {
		t.Fatal(e)
	}
	at := time.Unix(1700000000, 0)
	if e = os.Chtimes(file, at, at); e != nil {
		t.Fatal(e)
	}
	if e = sameWrite(file, two); e != nil {
		t.Fatal(e)
	}
	current, e := os.Stat(file)
	if e != nil || !current.ModTime().Equal(at) {
		t.Fatal("unchanged file rewritten")
	}
}

func TestDifferentSourceReusesWarmAssetsAndConditionalRefresh(t *testing.T) {
	count := 0
	now := time.Unix(2000000000, 0)
	head := strings.Repeat("a", 40)
	get := mkReader(t, []publicUser{user("Alice", 4)}, &count, &head)
	base, prior, e := rebuild(context.Background(), get, head, cache{}, nil, now)
	if e != nil || count != 2 {
		t.Fatal(e, count)
	}
	count = 0
	head = strings.Repeat("b", 40)
	changed, next, e := rebuild(context.Background(), get, head, prior, base, now.Add(time.Hour))
	if e != nil || count != 0 || bytes.Equal(base, changed) || !bundleValid(changed) {
		t.Fatal(e, count)
	}
	old, want := next.Images[4], prior.Images[4]
	if old.Hash != want.Hash || !bytes.Equal(old.RGBA, want.RGBA) {
		t.Fatal("cached image not preserved")
	}
	count = 0
	head = strings.Repeat("c", 40)
	_, _, e = rebuild(context.Background(), get, head, next, changed, now.Add(2*ttl))
	if e != nil || count != 2 {
		t.Fatal("expired images must be revalidated conditionally", e, count)
	}
}

func TestMissingAvatarKeepsCreditAndPartialOrRateLimitedRosterFails(t *testing.T) {
	now := time.Unix(2000000000, 0)
	source := strings.Repeat("a", 40)
	baseGet := mkReader(t, []publicUser{user("Alice", 4)}, new(int), &source)
	loss := func(ctx context.Context, url, etag string, cap int) (reply, error) {
		if url == avatarURL(4) {
			return reply{}, errors.New("offline avatar")
		}
		return baseGet(ctx, url, etag, cap)
	}
	bundle, got, e := rebuild(context.Background(), loss, source, cache{}, nil, now)
	if e != nil || len(got.Roster) != 2 || got.Images[4].Hash != "" || !bundleValid(bundle) {
		t.Fatal("lost valid credit", e)
	}
	for _, mode := range []string{"rate", "partial", "wrong-repo"} {
		altered := func(ctx context.Context, url, etag string, cap int) (reply, error) {
			if mode == "wrong-repo" && url == apiRoot {
				return reply{status: 200, body: encode(publicRepo{ID: 1, Name: repo, Owner: user(ownerLogin, ownerID)})}, nil
			}
			if strings.Contains(url, "/contributors?") {
				if mode == "rate" {
					return reply{status: 429}, nil
				}
				if mode == "partial" {
					return reply{status: 200, body: encode([]publicUser{user("Alice", 4)}),
						header: http.Header{"Link": {`<https://api.github.com/prev>; rel="prev"`, `<https://api.github.com/next>; rel="next"`}}}, nil
				}
			}
			return baseGet(ctx, url, etag, cap)
		}
		bad, _, e := rebuild(context.Background(), altered, source, cache{}, nil, now)
		if e == nil || bad != nil {
			t.Fatalf("accepted %s incomplete evidence", mode)
		}
	}
	corrupt := append([]byte(nil), bundle...)
	corrupt[len(corrupt)-1] ^= 1
	if bundleValid(corrupt) {
		t.Fatal("accepted tampered avatar")
	}
}

func TestDoNotWriteFreshSnapshotWhenPublicSourceMoves(t *testing.T) {
	source := strings.Repeat("a", 40)
	count := 0
	get := mkReader(t, []publicUser{user("Alice", 4)}, &count, &source)
	calls := 0
	moved := func(ctx context.Context, url, etag string, cap int) (reply, error) {
		if url == mainRef {
			calls++
			if calls == 2 {
				return reply{status: 200, body: encode(map[string]any{
					"ref": "refs/heads/main", "object": map[string]string{"type": "commit", "sha": strings.Repeat("b", 40)}})}, nil
			}
		}
		return get(ctx, url, etag, cap)
	}
	bundle, _, err := rebuild(context.Background(), moved, source, cache{}, nil, time.Unix(2000000000, 0))
	if err == nil || bundle != nil || count != 0 || calls != 2 {
		t.Fatal("published a moved-source roster or read unnecessary avatars", err, count, calls)
	}
}
