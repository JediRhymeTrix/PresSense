# Developer Events

[![Developer Events is off. No webhooks are configured. The CLI, MCP server and local developer stream are disabled.](https://jedirhymetrix.github.io/PresSense/media/events-consent-b103069c9472589e.png)](https://jedirhymetrix.github.io/PresSense/media/events-consent-b103069c9472589e.png)\
*Windows · 0.2.0-beta.1 · Settings*\
Developer Events is off. To share events, choose each local reader separately, then review and save your choices.

Developer Events is off by default. In a supported Windows build, choose which tools can read events and which destinations can receive them. **Show debugging tools on Overview** is a separate switch. Showing those controls leaves event delivery, radar monitoring and [local diagnostics capture](desktop.md#local-diagnostics) unchanged. It sends no report or network request.

Both [Windows Beta.1 packages](releases.md#beta1-downloads) include Developer Events. Live events require a verified helper and an unlocked local Windows session. The CLI, MCP and local developer stream each need separate permission. Enabling a local reader sends nothing over the network. Outbound webhooks require their own destination for each event type.

macOS, KDE Linux and feature-disabled source builds do not produce live Developer Events, expose live reader commands, or send webhooks. The separate Overview debugging switch and normal presence/display controls still work.

## Enable and test your setup

1. Open **Settings → Developer Settings → Developer Events and webhooks**. Choose **Configure Developer Events**.
2. Turn on **Enable Developer Events**. Under **Read-only local access**, select only the readers you need. For a webhook, find the event under **Webhooks**, choose **Enter destination**, enter the URL and select **Use this destination**. The saved URL stays hidden. You can replace it or choose **Remove destination**.
3. Choose **Review changes** and **Save Developer Events settings**. This does not send a test. It retires the previous event scope. Stop and start monitoring in an unlocked local Windows session to use the new settings. Playback, the Overview debugging switch, and notification settings don't enable events.
4. To test the CLI reader, select **Allow the PresSense CLI** in step 2 and [open a cursor](#read-locally) before moving away. Return normally with a live, verified radar source, then read the next page with that cursor. Simulated, preview and prior events never send webhooks.

A session lock, console/suspend transition, monitor stop, live source loss or rebind, or relevant policy change may retire a cursor immediately. Start a clean monitoring session and open a new cursor when appropriate. Saving new developer settings does not create a native display action or initialize a destination.

## Choose an event

| Event | When PresSense offers it |
| --- | --- |
| `presence.away.confirmed` | Fresh live evidence confirms Away after PresSense has already confirmed that you're present in this monitoring scope. Starting with an empty desk is not an Away event. |
| `presence.return.confirmed` | Fresh live evidence confirms Return from an Away episode that PresSense observed in the same scope. Reconnecting after a gap is not itself Return. |
| `display.action.will_run` | The Windows live backend attempts an eligible display action. The event is offered immediately before native dispatch, without waiting for any receiver. This is not an acknowledgment or proof that a panel changed. |
| `display.hdr.preference.will_change` | **Before an HDR preference change** reports an impending Windows preference request. |
| `display.hdr.preference.changed` | **After a verified HDR preference change** reports the confirmed result. See [HDR format events](#hdr-format-events). |

Display actions include sleep, wake, system screensaver start and dismissal, and showing or restoring a software shade in the live presence workflow. Preview and animation frames do not publish separate attempts. Per-output attempts identify only their scope, not the display or output. For example:

```json
{
  "schema": 1,
  "stream_epoch": "8",
  "sequence": "12",
  "monotonic_ms": "23041",
  "event": "display.action.will_run",
  "display_action": {
    "operation": "wake",
    "trigger": "return",
    "scope": "session"
  }
}
```

Stream epoch, sequence and time are decimal strings. Use sequence for ordering within one epoch. The monotonic timestamp measures elapsed time and cannot identify the wall-clock time. For `display.action.will_run`, supported triggers are `away`, `return`, `recovery`, `early_evidence`, `manual` and `policy`. Supported scopes are `session`, `selected` and `output`. No event includes an account, raw radar frames, camera images, device names, file paths, a URL or credentials.

## Read locally

CLI access, MCP access, and the local automation feed each require their own saved opt-in. They use the existing authenticated local PresSense connection, not a network listener.

```text
pressensectl developer events --json
pressensectl developer events --cursor CURSOR_FROM_THE_FIRST_REPLY --json
```

The first call returns an opaque cursor starting **now**, with no older rows. Follow it to read new pages in order; a response can legitimately be empty while no events arrive. The separate stdio automation route follows the same request/response pattern with `pressensectl developer stream`. For MCP, call `pressense_developer_events` first with `{}`, and then with `{"cursor":"CURSOR_FROM_THE_FIRST_REPLY"}`. Do not move cursors between surfaces. If a cursor expired or was retired, open a fresh one instead of trying to recover old events.

The event store is bounded. Each response includes loss counters for native drops, gaps in received sequences, and history eviction. It is not a durable audit log or a reliable-delivery channel.

## Webhook destinations

- The destination is the exact URL you saved for that event. PresSense accepts HTTPS with a publicly routable destination. To target a service running on this same PC, explicitly enable the per-destination exception for numeric `http://127.0.0.1` or `http://[::1]`. Other private-network destinations, user-info credentials and redirects are not supported. Public address validation is not a claim about how a VPN routes that address.
- PresSense sends a versioned JSON POST. A webhook receives the same scalar event shape, not local reader cursor or status information. The endpoint is protected for your Windows account at rest and is not part of the ordinary profile, diagnostic exports, or renderer projections. Only add endpoints you control or trust.
- Delivery has a short deadline. The display and media actions never wait for delivery, and one failure does not trigger retries or substitute another URL. Full queues can drop new messages, and events older than their original limit are not sent. Turning off the feature cancels work that has not already been submitted; it cannot recall a request a receiver already got.

[Local diagnostics](desktop.md#local-diagnostics) can include build support, observer and save status, the saved destination count if already loaded, and available loss and delivery counters. Sharing opens no reader or webhook connection and includes no endpoint, payload or cursor. A missing counter means it was unavailable.

### HDR format events

On supported Windows builds, the desktop owner can emit `display.hdr.preference.will_change` just before requesting an HDR preference change, and `display.hdr.preference.changed` only after Windows confirms the new value. Verified restores are included; previews and no-ops do not emit either event. A failed write or readback does not emit `changed`.

The event's `hdr_preference` object contains `scope` (`output`), `previous` and `preference` (`hdr10` or `dolby_vision`), and a trigger such as `manual`, `app_rule`, `playback_match`, `playback_pending` or `restore`. These events describe the requested or confirmed [Windows preference](hdr-format.md). They cannot establish the active display signal. No monitor IDs, player details, executable names, paths, media titles or trace strings are published.

These events follow the same existing opt-in readers, cursor and webhook rules. Webhooks are optional per event; network delivery never delays a preference change. Native helper ingress still validates its own loss counters separately.
