package main

import (
	"bytes"
	"context"
	"testing"
	"time"
)

type alphaWriterFunc func([]byte) (int, error)

func (f alphaWriterFunc) Write(b []byte) (int, error) { return f(b) }
func TestAlphaReceiptWriteMustStillBeCurrent(t *testing.T) {
	const expiry = 150
	now := time.Unix(149, 0)
	deadline := time.Unix(151, 0)
	clock := func() time.Time { return now }
	var wire bytes.Buffer
	raw := []byte("bounded canonical test result")
	if err := writeCurrentInitialAlphaResponse(context.Background(), &wire, raw, expiry, clock, deadline); err != nil || !bytes.Equal(wire.Bytes(), raw) {
		t.Fatal("fresh write denied")
	}
	wire.Reset()
	slow := alphaWriterFunc(func(p []byte) (int, error) { n, e := wire.Write(p); now = time.Unix(expiry, 0); return n, e })
	if err := writeCurrentInitialAlphaResponse(context.Background(), slow, raw, expiry, clock, deadline); err == nil || !bytes.Equal(wire.Bytes(), raw) {
		t.Fatal("already emitted but expired response obtained a successful exit")
	}
	wire.Reset()
	if err := writeCurrentInitialAlphaResponse(context.Background(), &wire, raw, expiry, clock, deadline); err == nil || wire.Len() != 0 {
		t.Fatal("expired response began writing")
	}
}
