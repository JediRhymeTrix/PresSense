package main

import (
	"bytes"
	"context"
	"io"
	"strings"
	"testing"
	"time"
)

type unopenedDistributionInput struct{ t *testing.T }

func (r unopenedDistributionInput) Read([]byte) (int, error) {
	r.t.Fatal("unprovisioned or cancelled role read stdin")
	return 0, io.EOF
}

func TestProtectedDistributionDispatchDeniesUnprovisionedAndForgedInput(t *testing.T) {
	ctx := context.Background()
	until := time.Now().Add(time.Minute)
	var out bytes.Buffer
	if serveProtectedDistribution(ctx, unopenedDistributionInput{t}, &out,
		protectedDistributionWorkflowCommit, until) == nil || out.Len() != 0 {
		t.Fatal("unprovisioned process accepted command")
	}
	if serveProtectedDistribution(ctx, unopenedDistributionInput{t}, &out,
		zeroDistributionWorkflowCommit, until) == nil || out.Len() != 0 {
		t.Fatal("zero workflow revision accepted command")
	}
	pin := strings.Repeat("a", 40)
	for _, raw := range []string{
		"{}", strings.Repeat("x", distributionInputLimit+1),
		"{\"operation\":\"verify-distribution-v1\",\"operation\":\"verify-distribution-v1\",\"statement\":{},\"bundle\":{}}",
		"{\"operation\":\"verify-distribution-v1\",\"statement\":{},\"bundle\":{},\"workflow_commit\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}",
		"{\"operation\":\"verify-distribution-v1\",\"statement\":{},\"bundle\":{}}",
		"{\"operation\":\"initial-alpha-enrollment-v1\",\"statement\":{},\"bundle\":{}}",
	} {
		if serveProtectedDistribution(ctx, strings.NewReader(raw), &out, pin, until) == nil || out.Len() != 0 {
			t.Fatal("untrusted input yielded a receipt")
		}
	}
	cancelled, stop := context.WithCancel(ctx)
	stop()
	if serveProtectedDistribution(cancelled, unopenedDistributionInput{t}, &out, pin, until) == nil || out.Len() != 0 {
		t.Fatal("cancelled role accepted command")
	}
}
