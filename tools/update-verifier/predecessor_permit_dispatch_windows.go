//go:build windows && amd64 && pressense_predecessor_permit

package main

import (
	"context"
	"os"
	"time"

	"golang.org/x/sys/windows"
)

func dispatchPredecessorPermit(args []string) (bool, int) {
	if len(args) != 1 || args[0] != protectedPredecessorPermitArgument {
		return false, 0
	}
	if !nonzeroDisposableHex(protectedPredecessorCommitmentSignerCommit, 40) {
		return true, 1
	}
	// The native protected controller owns both fresh inherited pipe servers.
	// This corroborates transport only; its unprivileged verifier still
	// requires signed scope. It is not a process approval or writer grant.
	stdin, stdout := windows.Handle(os.Stdin.Fd()), windows.Handle(os.Stdout.Fd())
	inType, inErr := windows.GetFileType(stdin)
	outType, outErr := windows.GetFileType(stdout)
	var inPeer, outPeer uint32
	if stdin == stdout || inErr != nil || outErr != nil || inType != windows.FILE_TYPE_PIPE ||
		outType != windows.FILE_TYPE_PIPE || windows.GetNamedPipeServerProcessId(stdin, &inPeer) != nil ||
		windows.GetNamedPipeServerProcessId(stdout, &outPeer) != nil || inPeer == 0 ||
		inPeer != outPeer || inPeer == uint32(os.Getpid()) {
		return true, 1
	}
	tick := windows.NewLazySystemDLL("kernel32.dll").NewProc("GetTickCount64")
	if tick.Find() != nil {
		return true, 1
	}
	nowTick := func() uint64 { value, _, _ := tick.Call(); return uint64(value) }
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	deadline, _ := ctx.Deadline()
	if serveProtectedPredecessorPermit(ctx, os.Stdin, os.Stdout, deadline, time.Now, nowTick,
		verifyPredecessorPermit) != nil {
		return true, 1
	}
	return true, 0
}
