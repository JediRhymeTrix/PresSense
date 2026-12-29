//go:build !windows || !amd64 || !pressense_disposable_capsule_v2

package main

func dispatchRole6V2(args []string) (bool, int) {
	if len(args) > 0 && args[0] == protectedRole6V2Argument {
		return true, 1
	}
	return false, 0
}
