package main

import (
	"strings"
	"testing"
)

func TestDistributionHeadRejectsRollbackEquivocationAndMissing(t *testing.T) {
	a, b := strings.Repeat("a", 64), strings.Repeat("b", 64)
	old := distributionHead{8, a}
	for _, x := range []struct {
		head   distributionHead
		seq    uint64
		digest string
		ok     bool
	}{
		{old, 7, a, false}, {old, 8, b, false}, {old, 8, a, true}, {old, 9, b, true}, {distributionHead{}, 9, b, false},
	} {
		res, err := advanceDistributionHead(x.head, x.seq, x.digest)
		if (err == nil) != x.ok || (err != nil && res != x.head) {
			t.Fatalf("unexpected checkpoint for sequence %d", x.seq)
		}
	}
}
