package main

import (
	"bytes"
	"context"
	"strings"
	"testing"
	"time"
)

type capsuleNeverRead struct{ t *testing.T }

func (r capsuleNeverRead) Read([]byte) (int, error) {
	r.t.Fatal("uncommissioned disposable verifier consumed input")
	return 0, denied
}

func TestProtectedDisposableCapsuleDefaultDeniesBeforeInput(t *testing.T) {
	var out bytes.Buffer
	if protectedDisposableCapsuleCommit != "" ||
		serveProtectedDisposableCapsule(context.Background(), capsuleNeverRead{t}, &out, time.Now().Add(time.Second)) == nil ||
		out.Len() != 0 {
		t.Fatal("uncommissioned role did not deny without output")
	}
}

func TestProtectedDisposableCapsuleRejectsNoncanonicalAndUnknown(t *testing.T) {
	old := protectedDisposableCapsuleCommit
	protectedDisposableCapsuleCommit = strings.Repeat("a", 40)
	defer func() { protectedDisposableCapsuleCommit = old }()
	for _, raw := range []string{
		"{}",
		"{\"operation\":\"windows-disposable-capsule-v1\",\"operation\":\"windows-disposable-capsule-v1\"}",
		"{\"operation\":\"windows-disposable-capsule-v1\",\"unknown\":true}",
		strings.Repeat(" ", maxRequest+1),
	} {
		var out bytes.Buffer
		if serveProtectedDisposableCapsule(context.Background(), strings.NewReader(raw), &out, time.Now().Add(time.Second)) == nil || out.Len() != 0 {
			t.Fatal("bad wire reached output")
		}
	}
	if !isStandaloneRole(disposableCapsuleSigner) {
		t.Fatal("disposable signer lost exact standalone bind")
	}
}
