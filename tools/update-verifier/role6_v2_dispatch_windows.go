//go:build windows && amd64 && pressense_disposable_capsule_v2

package main

import (
	"context"
	"os"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

func dispatchRole6V2(args []string) (bool, int) {
	if len(args) == 0 || args[0] != protectedRole6V2Argument {
		return false, 0
	}
	if len(args) != 1 || !nonzeroDisposableHex(protectedRole6V2SignerCommit, 40) {
		return true, 1
	}
	// The caller must hold the measured native owner and fresh paired local
	// endpoints. This matches the existing separated verifier's transport
	// corroboration; it does not establish the owner's device authority.
	stdin, stdout := windows.Handle(os.Stdin.Fd()), windows.Handle(os.Stdout.Fd())
	inType, inErr := windows.GetFileType(stdin)
	outType, outErr := windows.GetFileType(stdout)
	var inPeer, outPeer, inSession, outSession, ownSession uint32
	kernel := windows.NewLazySystemDLL("kernel32.dll")
	pipeSession := kernel.NewProc("GetNamedPipeServerSessionId")
	processSession := kernel.NewProc("ProcessIdToSessionId")
	if pipeSession.Find() != nil || processSession.Find() != nil {
		return true, 1
	}
	inOK, _, _ := pipeSession.Call(uintptr(stdin), uintptr(unsafe.Pointer(&inSession)))
	outOK, _, _ := pipeSession.Call(uintptr(stdout), uintptr(unsafe.Pointer(&outSession)))
	ownOK, _, _ := processSession.Call(uintptr(os.Getpid()), uintptr(unsafe.Pointer(&ownSession)))
	if stdin == stdout || inErr != nil || outErr != nil || inType != windows.FILE_TYPE_PIPE ||
		outType != windows.FILE_TYPE_PIPE || windows.GetNamedPipeServerProcessId(stdin, &inPeer) != nil ||
		windows.GetNamedPipeServerProcessId(stdout, &outPeer) != nil ||
		inOK == 0 || outOK == 0 || ownOK == 0 ||
		inPeer == 0 || inPeer != outPeer || inSession == 0 || inSession != outSession || inSession != ownSession || inPeer == uint32(os.Getpid()) {
		return true, 1
	}
	tick := kernel.NewProc("GetTickCount64")
	if tick.Find() != nil {
		return true, 1
	}
	nowTick := func() uint64 { value, _, _ := tick.Call(); return uint64(value) }
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	deadline, _ := ctx.Deadline()
	if servePrivateRole6V2(ctx, os.Stdin, os.Stdout, deadline, time.Now, nowTick) != nil {
		return true, 1
	}
	return true, 0
}
