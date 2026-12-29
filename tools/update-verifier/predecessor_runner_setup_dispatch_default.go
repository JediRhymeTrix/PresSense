//go:build !windows || !amd64 || !pressense_predecessor_runner_setup

package main

func dispatchRunnerSetup([]string) (bool, int) { return false, 0 }
