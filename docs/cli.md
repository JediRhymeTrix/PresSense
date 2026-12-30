# Command line and local MCP

Open a terminal in the extracted folder. Keep the console, desktop and helper together. The original `pressense` helper still accepts its existing arguments.

| Platform | First command |
| --- | --- |
| Windows | `.\pressensectl.exe capabilities --json` |
| macOS | `./PresSense.app/Contents/MacOS/pressensectl capabilities --json` |
| Linux | `./pressensectl capabilities --json` |

Use `--help` for supported commands, `config --help` for a group or `config show --help` for one command. On all three platforms, `version`, `doctor`, `capabilities`, `effect list`, `firmware plan` and `tune guide` work offline. Use `firmware inspect` to check the local setup index or `firmware verify` to check both packaged board payloads. Neither command queries a board.

On macOS and Linux, `config show`, `camera status`, `lock status` and `saver status` summarize the saved default user profile. These commands cannot see a custom portable folder or identify the active session. Missing profiles return unavailable. Review the reported source before interpreting a result.

Doctor reports the desktop and helper files separately from `firmware_setup`. A host-only build reports `omitted` and returns unavailable (4) for firmware inspect and verify. Doctor exits successfully when it can report package health. An invalid setup folder or missing required index adds a warning, reports `invalid` and fails verification (9). The `index_verified` state checks only the index. Run `firmware verify` to check payloads. A capability describes platform support and prerequisites. It does not promise that a desktop or device is available.

## Windows monitor controls

Open the matching desktop normally as a regular user in the same unlocked local console session. Use one desktop per extracted folder. Demo, replay and custom helper sessions do not provide control. Start monitoring in Overview. A status query never starts it. A single detected port is a temporary suggestion. Reviewing an OLED change does not save the port. If the detected port changes during review, request the action again.

```powershell
.\pressensectl.exe monitor status --json
.\pressensectl.exe monitor pause
.\pressensectl.exe monitor watch --format ndjson --count 3
.\pressensectl.exe monitor resume
```

Pause retains the port. Resume can allow configured actions again. Both commands set a desired state and save it just like the tray control. Repeating a command leaves that state alone. A stopped monitor stays stopped. Read the original state first and resume only if you paused a running monitor. Status reports the desktop's requested state, without sensor readings or confirmation of physical effects. Watch samples at one-second intervals for 1 to 60 reports, default 10.

### Local trust boundary

The Windows endpoint accepts only local pipe connections under the same regular Windows account, session and package directory. Both sides check the Windows-resolved package folder and exact sibling filenames. Capitalization differences in a normal Windows folder are fine. Keep both executables together. Renamed files, links to individual executables and paths Windows cannot resolve are refused. A request must match the desktop version and build. The owner checks the active console before dispatch. A timed request expires if the client fails to acknowledge it. Use a trusted installation folder where other users cannot replace the executables. This protects against accidental cross-installation use. A process already controlling your account or replacing your software is outside this protection.

Replay and validation check the packaged helper digest. These checks run off the window thread. The console checks firmware files directly. If the client leaves or time runs out, PresSense cancels the read and discards late results.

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


## Capability matrix

The console reads the installed build's registry. Check the supported, class and requires fields in `capabilities --json`. Supported means the entry point exists. A guided command requires you to finish the task in PresSense.

| Task | Windows | macOS and Linux |
| --- | --- | --- |
| Package, effects catalog, tuning guide, firmware files | Offline | Offline |
| Profile, camera policy, saver and lock configuration | Paired desktop | Saved default profile only |
| Monitoring, radar trace, displays, inputs, alerts and camera tests | Paired desktop with controls described below | Use desktop |
| Guided capture, comparison, verification, Apply and group selection | Desktop handoff | Use desktop where supported |
| Board identification, installation and recovery | Setup handoff with separate consent | Use Devices where supported |
| [OLED protection](oled.md) | `oled status`, `oled options`, reviewed `oled edit --change JSON` for policy, apps, individual screen overrides and shortcuts, `oled setup`, `oled enable`, `oled disable` | Unavailable |
| MCP | Read-only or optional timing, display-list and OLED proposals | Read-only |

### Guided actions and plans

Enable **Show debugging tools on Overview** in **Settings → Developer Settings** before requesting `radar record` with monitoring running on Overview. Disabling that permission blocks a pending review and clears any trace. After confirmation, keep Overview focused for 15 seconds. Open Local diagnostics to view the trace. Switching windows can clear it. The console receives no individual readings. `effect preview` plays a synthetic ramp in Effects.

Check `display group plan` for coverage of the last listed screens. `saver plan` and `lock plan` explain loaded policy without predicting a deadline. Neither changes the session or unlocks it. `firmware plan` lists targets and prerequisites offline, even without setup files. It does not identify a connected board.

Commands marked **[guided]** ask permission to open a workflow. Stop monitoring first. After confirmation, **handed_off** means you must continue in the desktop.

- `tune capture`, `tune compare`, `tune verify` and `tune apply` take you to [Tune](desktop-tuning.md). Keep Tune focused during capture. Compare your fit, collect independent verification and check the verdict. Only the desktop can accept qualifying evidence and apply the draft.
- `display group apply` opens Settings. List the displays, check the selection and [confirm coverage](display-groups.md).
- `firmware identify`, `firmware recover` and `firmware flash` open [Devices setup](FIRMWARE-START-HERE.md). Select the correct bridge. Identification can restart it. Review the board, eligibility and version before separately authorizing any write. Check readback in setup. The command itself cannot flash a board.

## Request a change on Windows

Use the 32 hexadecimal digits in the original response’s `request` field for review status. For an OLED edit, use one JSON object per command and get the current IDs from `oled options`.

Commands marked **[review]** in help ask for a decision in the paired desktop. Open PresSense, resolve pending edits and finish setup or tuning first. Requests expire in 30 seconds. Switch to the window, check the exact change and select **Allow once** or **Decline**. Keep PresSense focused until the checks finish. Closing the window cancels a check that has already started; a request still waiting for a decision can be reviewed after reopening if it has not expired. A request ID lets you check the latest decision. It cannot grant permission.

Stop monitoring before changing saved timings. For example, review the absence delay before setting it to 45 seconds.

```powershell
.\pressensectl.exe config plan --absence-ms 45000
$change = .\pressensectl.exe config apply --absence-ms 45000 --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw $change.error.message }
# Review in PresSense, then check the result.
.\pressensectl.exe review status --request $change.result.request
```

- `config diff`, `config plan` and `config apply` accept one field at a time. For absence delay use `--absence-ms` from 1,000 to 3,600,000 ms. The desktop validates the actual save.
- For [media controls](presence-actions.md#pause-media-when-away), try `pressensectl config plan --pause-media-on-idle true`. On Windows stop monitoring, run `pressensectl config apply --pause-media-on-idle true` and approve in the desktop. The separate `--media-pause-toggle true` selects Play/Pause instead and **can start paused media**. Both default to `false`. Use `false` to turn either setting off. Start monitoring again after reviewing the saved profile.
- `config show` reports saved `pause_media_on_idle`, `media_pause_toggle` and `media_resume_on_return` booleans plus the selected `media_mode` (`off`, `pause`, `toggle`, or `unavailable`). `media_platform_supported` reports whether the build includes an adapter. `media_session_eligible` checks the current desktop environment. On Linux this requires KDE Plasma Wayland. The helper skips playback control unless it can verify an active, unlocked local session and fresh confirmed Away while monitoring. The option does not require a KWin display action. Neither field proves Away is confirmed, a player is available, or playback changed. On macOS and Linux the console reads the saved default profile. Use Settings to edit supported options.
- `alert plan --lead-seconds 10` checks the enabled timers. `alert apply --lead-seconds 10` requests the same lead for all those timers, replacing individual delays. Choose 1 to 3,600 seconds. Instant events and disabled rules are unchanged. Use `alert preview` to request a five-second preview.
- `radar list` and `display list` request discovery. Check the count in review status. `monitor start` requires a specific saved port. Starting allows saved actions to run. `monitor stop` releases the port.
- `camera list` requests discovery. Choose a camera in Settings. Pause monitoring before `camera test`. The test opens that camera briefly and shows the result in PresSense.
- Use `input list` to find saved slot numbers. `input plan --slot 1` checks local configuration only. To request a read-only scan with `input scan --slot 1`, select that slot and list monitors in Monitors first. `input switch --slot 1` and `input cycle --slot 1` request the same guarded operations as desktop controls. Use the cycle owner slot. Switching can make the desktop disappear.

After a console profile change, `config show --json` includes a rollback_revision when the previous profile can be restored. Use `config rollback --revision 1` with the actual revision and confirm in PresSense. One backup is held in memory for the current desktop session. Another console profile edit replaces it. Changes to the saved profile invalidate the restore. Rollback consumes the backup and leaves unrelated preferences alone. If the profile was originally implicit, the previous default values are saved explicitly.

**Pending** means the request reached the desktop. **Checking** means the user allowed preparation. It can still fail or expire. **Recording** and **previewing** describe a local start, without verifying the final result. Only one request can wait at a time. **Saved** confirms a settings transaction. **Listed** reports discovery. **Dispatched** means the desktop issued the action. Check the desktop for the actual device result. Declined, expired or blocked requests do not imply success. Only the most recent review is available. No request has an unattended approval flag.

## JSON and errors

Add `--json` for one response. Watch emits one JSON object per line with sequence and elapsed_ms. Example response for a running monitor follows.

```json
{"schema_version":1,"command":"monitor status","result":{"monitor":"running","source":"desktop_request","saved_pause":false},"warnings":[]}
```

An error replaces result with code, message and retryable. Exit codes are 0 success, 1 internal, 2 invalid, 3 unsupported, 4 unavailable, 5 conflict, 6 denied, 7 timeout, 8 unknown outcome, 9 verification mismatch and 10 response too large. For an oversized OLED options list, use Settings to view all overrides. On conflict, check for pending edits or an existing request. On an unknown outcome inspect status before taking further action. Replace a mismatched package as a unit.

## Local MCP

Configure a trusted local MCP client to launch the absolute path to the console above with these arguments.

```json
["mcp","serve","--stdio","--policy","read-only"]
```

Read-only is the default. On Windows you may explicitly launch with `--policy request-review` instead. That adds `pressense_config_apply` for one change at a time. Supply an integer `absence_ms` or one boolean, `pause_media_on_idle`, `media_pause_toggle`, or `media_resume_on_return`. Resume requires the Windows adapter and explicit Pause enabled; the config edit does not start playback. It also adds `pressense_alert_apply` with one integer `lead_seconds` and the [OLED configuration tools](oled.md) (`pressense_oled_edit` takes one change object and `pressense_display_list`, `pressense_oled_setup`, `pressense_oled_enable`, `pressense_oled_disable` take empty objects). These create proposals. You must separately approve each one in the paired desktop. No MCP argument changes policy, grants consent or initiates a device command. The server uses [MCP stdio](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports) with protocol 2025-06-18. Each UTF-8 JSON line including its newline must fit in 65,536 bytes. An oversized request ends the session. There is no network listener.

Ask the client to call `pressense_capabilities` with an empty object. Entries marked mcp are available in read-only mode. Additional request tools are marked mcp_request_review. Use the input schema returned by tools/list. On Windows, try `pressense_config_plan` with `{"pause_media_on_idle":true}` or `{"absence_ms":45000}`. Both `pressense_config_diff` and `pressense_config_plan` use the same single-field format. Ask for `pressense_monitor_status` to check monitoring. Review what you share with your client. Saved timings, alert rules and feature selections may be sensitive. Tools do not return occupancy, camera images, raw frames, file paths, serial numbers or lease IDs. MCP cannot independently pause, resume, acquire a request, launch a helper, apply a profile or operate a device. Approved OLED settings can change brightness when protection runs.

### Developer Events

A supported Windows package can expose [explicitly enabled live event cursors](developer-events.md#read-locally) using the paired local desktop connection. The event CLI and MCP tool do not change settings or control displays, and starting an event cursor does not return older events.

## Windows HDR format

Run `pressensectl hdr status` for cached preference and capability results. The read-only MCP tool exposes the same status without executable paths, monitor identifiers or native probes. The `playback_source` field distinguishes `not_built`, `inactive`, `listening`, `permission_denied`, `session_blocked`, `unavailable` and `lost`. Listening alone does not establish playback. Check the display's `control` for a manual override or a winning app rule. Run `pressensectl hdr setup` to request opening Monitors for attended changes. This does not apply a preference.

- `pressensectl hdr options --json` returns short-lived opaque display, app, and rule IDs and the current revision. Select executables locally in Monitors before using an app ID. Check the Monitors page if the cache is empty or stale.
- `pressensectl hdr edit --change JSON` requests one change for local confirmation. The request does not apply hardware or settings. The MCP tool uses the same typed payload and is exposed only in request-review mode.
- Supported operation names: `check_display`, `set_managed`, `set_override`, `toggle_override`, `set_quick_display`, `set_playback_display`, `set_playback_player`, `add_rule`, `update_rule`, `move_rule`, `remove_rule`. Playback enrollment operations return unavailable unless the build supports the feature. Enable automatic detection on a checked managed display with `set_playback_display`. The optional `set_playback_player` supplements late monitor matching for a selected executable. It cannot enable an unsupported playback pipeline. Rules accept `hdr10` or `dolby_vision`. Overrides also accept `follow_automation`. For example, using current IDs from the options command:

```json
{"op":"set_override","revision":"0123456789abcdef0123456789abcdef","id":"fedcba9876543210fedcba9876543210","mode":"hdr10"}
```
