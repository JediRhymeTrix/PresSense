# Sensor and replay protocol

The radar UART is 256,000 bit/s, 8N1, with TTL signals. The firmware enters configuration, requests engineering mode, acknowledges the mode and exits configuration. It forwards supported engineering reports verbatim to USB. ESP native USB Serial/JTAG uses CDC, and the Windows host requests 115,200 8N1 as its interface line coding.

PresSense accepts type `01` reports with the four-byte header `f4 f3 f2 f1`, a little-endian payload length of 33 or 35, an engineering payload including nine motion and nine still energy bytes, and the four-byte trailer `f8 f7 f6 f5`. Reports must carry payload markers `aa` near the start and `55 00` at the end. Each energy is 0–100 inclusive. Gates above the reported maxima are zeroed. Header, length, marker, value and trailer validation use fixed storage. The radar format has no end-to-end checksum or source timestamp, so freshness means valid arrival at the host. Basic mode and unknown report shapes do not update freshness. See the [Hi-Link wire specification](https://github.com/ncmreynolds/ld2410/blob/main/docs/HLK-LD2410C_protocol.md).

The target state byte and summary distances do not drive PresSense policy. For example, motion outside enabled gates may leave the radar's target flag asserted even when the desk is empty. Gates are distance bands, and their physical size depends on the module's configured resolution. Verify them against the desk before editing a profile.

## Setup heartbeat

During an explicit local setup check the host can send `PSH? <8 lowercase hex digits>\n` over USB to a running bridge. A supported default firmware replies `PSH1 <same digits> <esp32s3|esp32c3> <version> <ready|waiting>\n`. A ready bridge has completed the engineering handshake and recently received a valid engineering report on its radar UART. This does not prove the host received it, so setup also requires fresh valid radar reports over USB. If valid reports stop for about 2.5 seconds, the bridge reports waiting and retries the volatile engineering-mode handshake with a delay between attempts. After a previously healthy stream, fresh valid reports that resume during that delay can restore readiness without requiring another handshake. This does not reset the radar, write its stored settings, or affect an uninterrupted radar stream when the USB client reconnects. Older bridge firmware may report ready from the prior handshake alone. The USB receive task blocks between requests and does not emit periodic messages. Existing monitoring continues using the same engineering reports.

## Replay

Each line contains a nondecreasing millisecond timestamp (0 to 86,400,000), a space, and either an unspaced hexadecimal USB chunk or one of `tick`, `pause`, `resume`, `disconnect`, or `connect`. Replay starts with an attached link. Between disconnect and connect, sensor bytes are ignored. Blank lines and lines beginning with `#` are allowed. Chunks can split or concatenate reports. `tick` advances the watchdog and fade in virtual time. EOF resets the display. The supplied fixture is synthetic and contains errors and fragmented data on purpose.

## Desktop companion

The desktop helper uses inherited stdin and stdout. The UI sends `S <positive-epoch>` for a new subscription and `U` to unsubscribe. Commands end in LF. The desktop also sends `P` to pause, `R` to resume, and `C` to apply the saved live action controls. The helper emits `PS2 <epoch> <monotonic-ms> <event>` for `attached`, `hold`, `resumed` or `lost`. A reading is `PS2 <epoch> <monotonic-ms> frame <state> <gate> <display-ok> <9 motion energies> <9 still energies>`. A missing gate is `-1`. Display status aggregates the currently configured targets. The serial loop never writes to the desktop pipe. The mailbox keeps one status, one reading, and one coarse camera outcome per subscription, and drops them on unsubscribe. It caps radar samples at eight per second. A camera outcome is `PS2 <epoch> <monotonic-ms> camera <sleep|wake> <verdict> <elapsed-ms>`. It includes no camera identifiers or image data. EOF exits the helper.

During a focused Windows Overview subscription, **Capture diagnostics** sends `M <epoch> <generation>` for up to 15 seconds. Enabling the controls or tracing radar alone sends no such request. The helper accepts a positive, increasing capture generation for the current sensor epoch. Only a matching `m <epoch> <generation>` cancels that lease. A replacement sensor subscription, `U`, shutdown or expiry also ends the lease. Neither capture command changes the sensor epoch.

The helper coalesces new media outcomes into one `PSM2 <epoch> <generation> <code>` slot. In-flight records retain their originating generation through delivery. The desktop rejects old generations, mismatched epochs and legacy status lines that lack a generation. Codes are 1 checking, 2 no eligible player, 3 desktop or session blocked, 4 expired before Pause, 5 cancelled before Pause, 6 unavailable, 7 at least one Pause accepted, 8 declined, 9 uncertain, 10 worker busy, 11 Toggle selected and 12 saver or session blocked. No result authorizes Resume. Older helpers can ignore the command.

Resume adds 13 waiting for return after an accepted Pause, 14 accepted Pause without a receipt, 15 return expired or revoked, 16 desktop or session blocked, 17 player or Play unavailable, 18 at least one Play accepted, 19 declined and 20 uncertain. Code 22 reports a conflicting playback state. Codes 25–28 report a media change, a session list change, an unverified session and a missing Play control respectively. Codes 30–32 report an unconfirmed return, a return lost during the desktop transition and a player no longer confirmed paused. Values 21, 23, 24, 29 and 33–35 remain reserved for earlier helpers. Codes 36–39 distinguish an unverified unlocked local session, an unavailable or protected input desktop, a saver whose identity or policy could not be verified and a desktop or session change during the final Play check. Diagnostics carry no playback positions, titles or authorization.

During capture Windows can also emit one coalesced `PSW2 <epoch> <generation> <raw> <basis> <radar> <rearmed> <check> <used> <send>` snapshot under the same debug subscription. Each field after the generation is one digit. Raw and decision power use 0 unknown, 1 On, 2 Dim, 3 Off and 4 unsubscribed. Radar uses 0 no edge, 1–2 ordinary or learned Away, 3–4 ordinary or learned Return and 5–6 ordinary or learned qualified presence. Rearmed and used are booleans. Check uses 0 idle, 1 no Off, 2 confirming, 3 scope denied, 4 camera active, 5 camera veto, 6 already used or 7 sent. Send uses 0 no request, 1 accepted, 2 unconfirmed, 3 inferred accepted or 4 inferred unconfirmed. A request outcome does not prove illumination. These fields contain no display identifiers or raw frames and never authorize actions.

See [Shared diagnostics schema 2](#shared-diagnostics-schema-2) for the redacted report and its consent boundaries.

The optional LF-terminated command `N` enables independent notification summaries. Lowercase `n` stops planning and drops queued summaries. The helper sends `PSN0` after any summary already in flight for each active subscription it stops. On rapid resubscription the desktop ignores summaries until all outstanding stops are acknowledged. Use the bundled helper. A legacy helper selected with --native may ignore the stop command. After two seconds without acknowledgment on re-enable, Settings shows a warning and live notifications stay paused pending acknowledgment. Monitoring continues. `U` stops detailed readings only. `PSN1 <monotonic-ms> <state> <lock> <sleep> <camera> <saver> <shade>` carries absolute deadlines in the same clock domain, with zero for an inactive deadline. Equal nonzero camera and display deadlines indicate a shared verification decision. State codes are 0 for reset, 1 for Present, 2 for Absence pending, 3 for Away and 4 for signal loss. A reset clears outstanding warnings. Summaries contain no raw samples or camera results.

## Shared diagnostics schema 2

This is the field reference for the [local snapshot](desktop.md#local-diagnostics). Start with `schema`, `platform` and `availability`. Use exact, case-sensitive names. Treat unfamiliar versions or values as unknown. A report never authorizes a device, media or update action.

### Collection and consent

**Show debugging tools on Overview** exposes the controls. It does not start capture. In focused Classic Overview, **Capture diagnostics** adds a bounded in-memory trace to the existing live subscription. **Trace radar for 15 seconds** records radar events alone. Either trace stops after 15 seconds or 128 radar events. Leaving or unfocusing Overview, **Stop and clear trace**, or turning off debugging clears both types of trace. Closing **Local diagnostics** clears the combined capture. Expiry can leave the finished trace available to share until cleared or replaced.

**Share redacted diagnostics** takes one snapshot of available state, with or without a trace. The desktop encodes at most 8,192 bytes of UTF-8 JSON. It rejects larger reports. The local file has a 60-second lease. **Stop sharing**, hiding or closing the app, or disabling debugging ends the lease early. Clearing the trace alone does not rewrite a shared file. PresSense does not upload the file. A reader can retain its own copy.

A share starts no device scan, camera test, update check, Developer Events reader or webhook request. Capture adds no idle polling or background timer. The share uses a temporary expiry worker. Windows requests deletion on handle close. Unix can leave a private file after a crash. At ordinary non-demo startup, Unix checks the existing report directory for expired, exclusively lockable files and verifies ownership, mode and identity before removing them. This pre-existing startup cleanup can perform I/O even with debugging hidden.

The report excludes serial ports, raw device and display identifiers, app and file paths, radar energies and presence labels, images, audio, camera person/clear verdicts, media titles and positions, credentials, addresses, webhook data, cursors and free-form errors. Timing, counts and action categories can still reveal activity. Review the file before passing a copy to anyone.

### Reading the snapshot

`schema` is the integer `2`. `platform` is `windows`, `macos` or `linux`. `version` is the desktop package version. `monitoring` is the desktop's current `running`, `paused`, `stopped` or `simulation` state. Counts are nonnegative integers. Durations and ages use milliseconds. Booleans use JSON `true` and `false`.

`availability` contains build and platform capabilities. A false flag means that adapter is unavailable in this build. A true flag says nothing about permissions, configuration, detected hardware or successful operation. A null object or field means no usable value was available at snapshot time. Possible reasons include missing support, an unobserved source or a busy owner. Empty arrays mean no retained observations. A measured zero is different from null. The literal categories `unknown` and `unavailable` describe the source's own result.

| Capability in `availability` | Source |
| --- | --- |
| `manual_camera_timing`, `windows_wake`, `windows_media`, `hdr` | Windows manual camera worker, wake decisions, system media outcomes and HDR manager respectively. |
| `hdr_playback`, `developer_transport`, `managed_updater` | Optional Windows playback matching, Developer Events transport and verified update features respectively. |
| `archive_verification`, `archive_download` | Local checksum comparison and optional download support for macOS Apple silicon and Linux x64 builds with the corresponding features. |

All three platforms use the same desktop gates, radar and live camera fields. Windows-only arrays stay empty when unsupported. Other unavailable sections or measurements stay null. This snapshot combines existing readings from different owners. It has no global event clock.

### App and monitoring

| Object | Fields and meaning |
| --- | --- |
| `app` | `save_pending` indicates a scheduled settings save. `settings_error` and `input_error` indicate current save or monitor-input errors. `setup_busy` and `camera_test_busy` indicate active setup and manual camera work. Windows adds the `display_retry` flag for a required display retry and `oled_error` for an OLED manager error. These last two are null elsewhere. |
| `transport` | Null without a readable live inbox. `link` is `Waiting` for a link, `Validating` after attach or resume, `Held` during a hold, `Tracking` with a fresh frame, or `Stale` after the freshness deadline. `last_engineering_report_age_ms` is time since the last retained valid engineering sample, or null without one. |
| `transport` health | `interrupted` reflects a lost previously reporting stream or an overdue revalidation. `rechecking` means a previously reporting sensor currently lacks a fresh frame. `display_ok` comes from a current sample. `camera_check_pending` comes from current verification detail. `calibration` is `Legacy`, `Synchronizing`, `Active` or `Frozen` when fresh calibration detail is available. Missing evidence does not establish absence. |
| `transport` trace | `trace_active` indicates a trace still accepting records. `samples` counts sample rows and `losses` counts link-loss rows in the retained trace. `events` lists ordered pairs of elapsed milliseconds since trace start and one of `attached`, `held`, `resumed`, `lost`, `sample`. `capture` is null without a retained combined capture. |

### Capture observations

`transport.capture` contains `camera`, `wake` and `media`. The current link, app, update and manager state can predate capture. The trace does not reconstruct earlier activity. A new combined capture has a fresh generation even if the sensor epoch stays the same. Only matching generation and epoch pairs enter the Windows wake and media arrays. Their wire IDs stay out of the file. Each array is ordered oldest to newest, with consecutive equal projections coalesced. Native mailboxes can also replace intermediate records. Do not infer a complete history or order events across arrays.

A wake row describes a decision snapshot. Treat initial retained state as context unless a new transition is established. A generation identifies which capture received a row. It does not prove when the underlying display last changed. A media worker's asynchronous results stay bound to the capture in which its request started.

| Object | Fields and meaning |
| --- | --- |
| `camera` | Latest live camera check received in the capture, or null. `phase` is `sleep`, `wake` or `unknown`. `status` is `completed`, `inconclusive`, `denied`, `busy`, `missing`, `timeout`, `limited` or `unavailable`. `elapsed_ms` is the reported duration capped at 60,000. Completed combines both definitive results. Inconclusive combines dark and uncertain results. |
| `wake` | Up to four Windows decisions. `notification` is the raw power category and `basis` the decision's power evidence. Each uses `unknown`, `On`, `Dim`, `Off` or `unsubscribed`. `learned` is true for a learned radar edge, false for an ordinary edge and null for no edge. `rearmed` and `used` indicate a reset and whether the wake opportunity has been used. |
| `wake` decision | `gate` is `idle`, `no Off`, `confirming`, `scope denied`, `camera`, `camera veto`, `already used` or `sent`. `request` is `no request`, `OS accepted`, `OS unconfirmed`, `inferred accepted` or `inferred unconfirmed`. Inferred outcomes identify a qualified Return or a trusted saver close without an observed Off. Acceptance does not prove illumination. |
| `media` | Up to eight Windows outcome strings. The following table maps them to the media wire codes in the desktop companion section. Accepted requests do not prove the player's final state. |

| Media wire codes | Serialized outcomes in code order |
| --- | --- |
| 1–6 | `checking`, `no_player`, `pause_blocked`, `expired`, `cancelled`, `unavailable` |
| 7–12 | `pause_accepted`, `pause_declined`, `pause_uncertain`, `busy`, `toggle`, `saver_blocked` |
| 13–17 | `awaiting_return`, `no_receipt`, `return_retired`, `resume_blocked`, `session_changed` |
| 18–20, 22 | `play_accepted`, `play_declined`, `play_uncertain`, `playback_changed` |
| 25–28 | `content_changed`, `sessions_changed`, `session_missing`, `play_disabled` |
| 30–32 | `return_unconfirmed`, `saver_transition_expired`, `no_longer_paused` |
| 36–39 | `local_session_unavailable`, `desktop_unavailable`, `saver_unverified`, `scope_changed` |

### Other sources

These sections read available operational state at Share time. Their counters and results can cover a longer period than the trace.

| Object | Fields and meaning |
| --- | --- |
| `camera_test` | Latest available Windows manual test, or null. `elapsed_ms` measures total desktop test duration. `status` is `completed`, `denied`, `busy`, `missing`, `timeout` or `unavailable`. `stages` contains recognized pairs of worker stage and elapsed milliseconds from the first 16 output lines, up to 60,000 ms per marker. Each stage time is an offset from worker initialization. |
| `camera_test` detail | Stage names are `detector startup`, `device discovery`, `camera activation`, `video format setup`, `waiting for the first frame`, `collecting samples`, `releasing camera`, `detection after camera release` and `worker cleanup`. Optional `exposure` lists four counts in order, reports received, dark, usable dim and accepted stable. It is omitted if unavailable or invalid. |
| `hdr` | Windows manager's last available view, or null. `pending` signals an operation in flight and `error` an existing manager error. Committed counts include managed displays (`managed`), managed displays with playback enabled (`playback_enabled`), all app rules (`rules`), enabled rules (`active_rules`) and optional player entries (`optional_players`). |
| `hdr` display counts | `hdr10` and `dolby_vision` count ready displays by reported preference. `off`, `unsupported`, `ambiguous` and `unavailable` count other display states. A preference does not establish the physical signal. |
| `hdr` reason counts | `baseline`, `app_rule`, `manual` and `external` count displays following Windows, an application rule, a manual choice or an outside change. `playback_matched`, `playback_pending`, `playback_held` and `unverified` count playback matches, pending matches, held decisions and unverified writes. Missing or unknown reasons contribute to none of these counts. |
| `hdr` source | `playback_source` reports `not_built`, `inactive`, `listening`, `permission_denied`, `session_blocked`, `unavailable` or `lost`. |
| `developer_events` | Windows event owner, or null. `source_active` indicates an existing observer and `saving` a configuration save. `saved_destinations` counts committed webhooks only if already loaded. |
| `developer_events` counters | For the active source, `native_dropped` is the last reported native drop count, `wire_missing` counts sequence gaps, `history_evicted` counts local history evictions and `hdr_dropped` counts discarded HDR events. For an existing delivery worker, `delivered`, `failed`, `expired` and `queue_full` count successful, failed, expired and overflowed deliveries. Unavailable counters are null. Do not sum different loss measures. |
| `updates` | `check` is the informational check state, `unavailable`, `idle`, `checking`, `current`, `listed` or `failed`. A listing alone has no install authority. `preferences_error` indicates an error saving update preferences. |
| `updates` stage | `stage` is null without applicable state. Portable builds can report `verifying`, `verified`, `verification_failed`, `downloading`, `download_failed` or `extracted`. The Windows verified owner can report `checking`, `review`, `handoff`, `awaiting_active`, `active`, `verifying`, `current`, `offer`, `staging`, `staged` or `verification_failed`. Extraction or staging does not establish a completed install. |
| `updates` outcome | `active_confirmed` is the managed session's activation acknowledgement when available. `rollback_confirmed` is null because this desktop receives no authenticated terminal rollback receipt. A failed check is insufficient evidence of rollback. |

### Synthetic examples

A `transport.capture` fragment can represent a completed camera check with no retained Windows outcomes.

```json
{"camera":{"phase":"sleep","status":"completed","elapsed_ms":240},"wake":[],"media":[]}
```

An `updates` fragment can describe an unavailable check without asserting a successful install or rollback.

```json
{"check":"unavailable","preferences_error":false,"stage":null,"active_confirmed":null,"rollback_confirmed":null}
```
