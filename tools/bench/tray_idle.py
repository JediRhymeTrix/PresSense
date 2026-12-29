"""Detect excessive path CPU in tray mode with monitoring already active."""
import argparse
import ctypes as ct
from ctypes import wintypes as wt
from pathlib import Path
import time


def check(cpu_seconds, elapsed):
    if elapsed < 5:
        raise ValueError("Need at least five seconds of hidden monitoring.")
    if cpu_seconds > elapsed / 4:
        raise RuntimeError("Background PresSense used over a quarter of one CPU core.")


def main():
    import psutil

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("pid", type=int)
    parser.add_argument("desktop", type=Path)
    args = parser.parse_args()
    app = psutil.Process(args.pid)
    if args.desktop.name.lower() != "pressense-desktop.exe" or not args.desktop.samefile(app.exe()):
        raise RuntimeError("Wrong desktop process.")
    helper, = app.children()
    if not args.desktop.with_name("pressense.exe").samefile(helper.exe()) or "live" not in helper.cmdline():
        raise RuntimeError("Expected a paired live helper.")

    user = ct.windll.user32
    roots = []
    callback = ct.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)

    @callback
    def inspect(hwnd, _):
        owner = wt.DWORD()
        handle = wt.HWND(hwnd)
        tid = user.GetWindowThreadProcessId(handle, ct.byref(owner))
        if owner.value == args.pid:
            name = ct.create_unicode_buffer(128)
            user.GetClassNameW(handle, name, len(name))
            if name.value == "Window Class":
                roots.append((hwnd, tid))
        return True

    def sample():
        roots.clear()
        if not user.EnumWindows(inspect, 0) or len(roots) > 1:
            raise RuntimeError("Could not identify the desktop window state.")
        if not app.is_running() or app.children() != [helper]:
            raise RuntimeError("Monitoring process changed.")
        if not roots:
            # The resident desktop destroys its graphics window in tray mode.
            # Gate all desktop threads together rather than guessing a thread.
            usage = app.cpu_times()
            return None, usage.user + usage.system, time.monotonic()
        hwnd, tid = roots[0]
        if user.IsWindowVisible(wt.HWND(hwnd)) or user.IsIconic(wt.HWND(hwnd)):
            raise RuntimeError("Close to tray first.")
        thread, = [t for t in app.threads() if t.id == tid]
        return (hwnd, tid), thread.user_time + thread.system_time, time.monotonic()

    identity, cpu, start = sample()
    for _ in range(10):
        time.sleep(1)
        current, total, end = sample()
        if current != identity:
            raise RuntimeError("Window changed.")
    scope = "Renderer-free desktop" if identity is None else "Hidden UI thread"
    print(f"{scope} used {total - cpu:.3f} CPU seconds over {end - start:.3f} seconds.")
    check(total - cpu, end - start)


if __name__ == "__main__":
    main()
