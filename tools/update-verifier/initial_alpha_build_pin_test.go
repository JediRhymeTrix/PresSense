package main

import (
	"strings"
	"testing"
)

// Only a test build may pass this expected linker value. Ordinary binaries
// expose no output or runtime control for the value.
var expectedSyntheticCommissionPin string

func TestProtectedCommissionPinIsLinkTimeOnly(t *testing.T) {
	t.Setenv("PRESENSE_ALPHA_COMMISSION_PIN", strings.Repeat("a", 40))
	if protectedAlphaCommissionCommit != expectedSyntheticCommissionPin {
		t.Fatal("unexpected build-time pin")
	}
	if validAlphaCommissionPin(protectedAlphaCommissionCommit) != (expectedSyntheticCommissionPin != "") {
		t.Fatal("absent or linked pin refused incorrectly")
	}
	if validAlphaCommissionPin(strings.Repeat("0", 40)) || validAlphaCommissionPin("runtime") {
		t.Fatal("nonreviewable pin shape accepted")
	}
}
