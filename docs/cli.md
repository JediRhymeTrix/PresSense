# Command line and local MCP

Open a terminal in the extracted folder. Keep the console, desktop and helper together. The original `pressense` helper still accepts its existing arguments.

| Platform | First command |
| --- | --- |
| Windows | `.\pressensectl.exe capabilities --json` |
| macOS | `./PresSense.app/Contents/MacOS/pressensectl capabilities --json` |
| Linux | `./pressensectl capabilities --json` |

Use `--help` for supported commands. On all three platforms, `version`, `doctor`, `capabilities`, `effect list` and `tune guide` work offline. Doctor checks for sibling files only. A capability describes platform support and prerequisites. It does not promise that a desktop or device is available.

## Windows monitor controls

Open the matching desktop normally as a regular user in the same unlocked local console session. Use one desktop per extracted folder. Demo, replay and custom helper sessions do not provide control. Start monitoring in Overview. A status query never starts it.

```powershell
.\pressensectl.exe monitor status --json
.\pressensectl.exe monitor pause
.\pressensectl.exe monitor watch --format ndjson --count 3
.\pressensectl.exe monitor resume
```

Pause retains the port. Resume can allow configured actions again. Both commands set a desired state and save it just like the tray control. Repeating a command leaves that state alone. A stopped monitor stays stopped. Read the original state first and resume only if you paused a running monitor. Status reports the desktop's requested state, without sensor readings or confirmation of physical effects. Watch samples at one-second intervals for 1 to 60 reports, default 10.

### Local trust boundary

The Windows endpoint accepts only local pipe connections under the same regular Windows account, session and package directory. Both sides check the peer executable path. A request must match the desktop version and build. The owner checks the active console before dispatch. A timed request expires if the client fails to acknowledge it. Use a trusted installation folder where other users cannot replace the executables. This protects against accidental cross-installation use. A process already controlling your account or replacing your software is outside this protection.

Replay and validation check the packaged helper digest. These checks and bundled firmware inspection run off the window thread. If the client leaves or time runs out, PresSense cancels the read and discards late results.

## Request display availability for a short task

A timed Windows request asks the OS to prevent idle display sleep. It cannot unlock a session, guarantee illumination, suppress other screensavers, or override an explicit sleep command. The request is separate from monitoring and other applications' power requests.

```powershell
$ctl = ".\pressensectl.exe"
$reply = & $ctl display awake acquire --seconds 90 --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw $reply.error.message }
try {
    & $ctl display awake status --json
    # Run your short task here.
} finally {
    & $ctl display awake release --lease $reply.result.lease --json
}
```

Keep the returned ID private. Only one timed request can be active in this desktop. A second acquire cannot extend it. Status shows remaining milliseconds without revealing the ID. Use 1 to 900 seconds. If the calling script crashes, the request expires at its deadline. The desktop also drops the request on detected local session loss or process exit. Release never resumes monitoring.

## Inspect the Windows desktop

- `status`, `desktop status` and `radar health` report desktop state. Radar health reports monitoring ownership only. `desktop open` asks an existing window to reopen.
- `config show`, `alert list`, `camera status`, `lock status`, `saver status` and `input list` summarize loaded preferences. No camera permission check, capture or input scan runs.
- `display status`, `display group list`, `display plan` and `display wake plan` report configuration or cached counts. Confirm current coverage in Settings.
- `config validate` checks loaded profile syntax. `radar replay` runs a built-in synthetic timeline through the matching helper. Neither accepts file arguments.
- `firmware inspect` checks the setup index. `firmware verify` also checks both packaged board payloads. Neither queries the attached board.

Use the desktop for editing, tuning and applying changes, live device tests, switching inputs, notification previews and [firmware setup](FIRMWARE-START-HERE.md). These operations have no unattended approval flag.

## JSON and errors

Add `--json` for one response. Watch emits one JSON object per line with sequence and elapsed_ms. Example response for a running monitor follows.

```json
{"schema_version":1,"command":"monitor status","result":{"monitor":"running","source":"desktop_request","saved_pause":false},"warnings":[]}
```

An error replaces result with code, message and retryable. Exit codes are 0 success, 1 internal, 2 invalid, 3 unsupported, 4 unavailable, 5 conflict, 6 denied, 7 timeout, 8 unknown outcome and 9 verification mismatch. On conflict, check for pending edits or an existing request. On an unknown outcome inspect status before taking further action. Replace a mismatched package as a unit.

## Read-only MCP

Configure a trusted local MCP client to launch the absolute path to the console above with these arguments.

```json
["mcp","serve","--stdio","--policy","read-only"]
```

Read-only is the default and only policy. The server uses [MCP stdio](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports) with protocol 2025-06-18. Each UTF-8 JSON line including its newline must fit in 65,536 bytes. An oversized request ends the session. There is no network listener.

Ask the client to call `pressense_capabilities` with an empty object. Only entries marked mcp are available as tools. For example, on Windows ask for `pressense_monitor_status`. Review what you share with your client. Saved timings, alert rules and feature selections may be sensitive. Tools do not return occupancy, camera images, raw frames, file paths, serial numbers or lease IDs. MCP cannot pause, resume, acquire a request, launch a helper, apply a profile or operate a device.
