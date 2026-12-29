//go:build !windows || !amd64 || !pressense_predecessor_permit

package main

// Preserve ordinary CLI/stdio dispatch: no predecessor command is registered.
func dispatchPredecessorPermit([]string) (bool, int) { return false, 0 }
