# Darken an idle screen on Windows

Keep a second screen dark while you work on the first. You can give each app its own screens, delays and activity rules. OLED protection is off by default and works without radar. It requires the normal Windows desktop outside the replay demo. It limits static content on idle screens but cannot guarantee against burn-in. macOS and Linux do not offer this control.

Choose a display you can restore easily. For your first test, keep another screen active and the mouse nearby.

1. Open **Settings → OLED protection → Find screens**. Choose **Add** beside a screen. Start with one extended screen and **Blackout**. If the list changes, choose **Refresh screens**. After a timeout, check the Windows desktop and retry manually.
2. Set the delay (1 second to 24 hours, default 30 seconds). Select at least one way to keep this screen active. Any selected condition restarts its timer.
   To type a delay, double-click the seconds value and press Enter after editing. Settings checks saved screens in the background when you return to the app or Windows reports a display change. If the check fails, choose **Find screens** or **Refresh screens** to retry. The status above the list reports live protection separately. A disconnected or inactive screen keeps its settings. Reconnect it and choose **Refresh screens**.
3. Select **Follow app rules** and check **Protect by default**. Move the pointer to the other screen and leave it there. Each screen stays dark until one of its selected activities returns. Moving on another screen counts only with **Using any screen**. A focused window spanning both screens counts on both if **Focused window overlaps** is selected. Move the mouse before clicking. The cover lets clicks through, so a click may act on an app underneath. Hardware brightness can take longer to respond.
4. To use the tray, turn on **Settings → Background & login → Keep monitoring in the tray when I close the window**. Use **OLED protection** in the tray to turn protection off or back on. In Settings you can assign **Toggle OLED protection** to an unused shortcut. Use the tray or shortcut to restore every screen if the selected activity is hard to trigger. Your screen selections stay saved.

| Keep active when | What counts |
| --- | --- |
| Pointer is here | The pointer is inside the screen, even when stationary. |
| Focused window overlaps | The foreground window occupies any part of the screen. A window spanning two screens can keep both active. |
| Using any screen | Keyboard or pointer activity anywhere in this Windows session. |


**Only black out during reported playback** is optional and off by default. Change it while protection is off. When enabled, each selected software Blackout screen still waits for its own idle timer and respects its configured activity and app rules. Reported playback is shared across compatible Windows apps in your current user session, including background audio. PresSense cannot identify the screen playing media, so select only the screens you want to black out. If playback stops, pauses, or can no longer be verified, playback-gated covers are removed and the idle interval starts fresh when playback is reported again. This option does not change brightness modes or control playback.

For each app, choose **Use global setting**, **Require playback** or **Ignore playback** for software Blackout. The matching **In front** rule wins, then the first matching **Running** rule. **Use global setting** follows the checkbox even when another matching rule specifies playback. A rule that pauses protection takes priority over every playback choice.

**Require playback** accepts playback from any supported app in the session. **Ignore playback** still respects each screen's delay and activity settings. Neither choice affects dimming or minimum brightness. This check is independent of [Dolby Vision playback matching](hdr-format.md#experimental-playback-matching).

## Choose how to darken each display

**Blackout** places a black layer over the display. It does not turn off the monitor or lock the computer. Optionally lower physical brightness to minimum too. **Dim** requests a percentage of the monitor’s brightness range over DDC/CI. It never intentionally raises a lower setting. If the monitor cannot accept the change, PresSense attempts software shading and reports fallback or unavailability. Software shading leaves the actual brightness setting alone.

On an **Advanced color (blackout only)** screen, select **Blackout** without lowering brightness. PresSense uses an opaque black window over the ordinary Windows desktop. This requires at least two identified, active screens in extended mode. A single Advanced color screen, mirrored or missing displays and unknown or ambiguous targets are unavailable. **Dim**, software shading fallback and all brightness operations require verified SDR.

When PresSense detects a display or color mode change, it clears the affected cover and checks the new layout. An existing brightness rule waits for SDR instead of switching to Blackout automatically. A pending brightness restore also waits for the original screen to be verified in SDR. Choose **Refresh screens** to update the labels. If only one Advanced color screen remains, its saved row shows **needs extended layout**. PresSense keeps your choices and hides unsupported controls until the screen qualifies again.

Run `pressense monitor-timings` to check the Windows classification without changing it. Advanced color alone cannot identify a particular HDR format. Exclusive fullscreen, protected video and secure desktops are outside this coverage. A dark layer offers no privacy guarantee. Windows power, security and monitor maintenance policies still apply. Pausing presence monitoring suspends protection. Stopping radar alone leaves this independent feature available.

PresSense records the original brightness before a change. It restores only a matching target on the original route and leaves a different manual value alone. If a restore is pending, check that the same display is connected and accepts brightness changes over DDC/CI. Keep PresSense open and monitoring unpaused. Pending restores retry even if you removed the rule or turned protection off. Other PresSense profiles in the session cannot start a second OLED worker. An active software shade, OLED protection on a darkened screen and monitor input commands take turns. Wait for restoration or clear the shade before switching inputs. Check the monitor’s own brightness control if a restore remains pending.

## Set a default and change it for one app

[![An app rule shows Only for selected, Require playback and the collapsed Customize screens control.](https://jedirhymetrix.github.io/PresSense/media/oled-app-rules-8ccf6e58bee8ab40.png)](https://jedirhymetrix.github.io/PresSense/media/oled-app-rules-8ccf6e58bee8ab40.png)\
*Windows · 0.2.0-beta.1 · Settings*\
This app rule requires playback. Expand Customize screens to see its screen selection.

Choose **Follow app rules**. Leave **Protect by default** on to protect the selected screens during normal use, or turn it off to protect them only for specific apps.

Expand **App rules**. The number in parentheses counts saved apps. Select **Choose running app**, or switch to an app and back while rules are active and use **Add recent app**. **In front** matches the focused app. **Running** keeps matching in the background, even when minimized. Apps with the same executable name share a rule. PresSense never matches window titles or documents.

- **Use default** keeps the usual on/off setting. In **Customize screens**, the count shows how many saved displays have overrides for this app. Choose which screens to protect and change their delay, activity conditions or method independently. Untouched settings follow future default changes. Reset a single group or choose **Reset screen** to remove all overrides for that display.
- **On** starts protection even if the default is off. For a game, choose **In front** and **On**. Under **Customize screens**, set the game screen to **Off** and the second screen to **On** with a 60-second **Blackout**. Switching away from the game releases its rule.
- **Off** pauses all screens while the app matches. Use it for presentations. It replaces the old **Pause for** label and wins over matching On rules.
- **Only for** restricts an enabled default to matching apps. An explicit **On** can still enable protection.

When an Off rule pauses protection, Settings names the first matching Off app in the saved list. The console and MCP report the pause without the app name.

If multiple apps customize the same display, the first matching **In front** rule wins, then the first matching **Running** rule. That screen uses the winning rule over the display defaults. A changed screen starts a fresh delay. An app cannot bypass display or color mode checks.

**Force on** uses only the default screen selections and settings. **Force off** stops protection and background app checks. Both ignore all rules until you choose **Follow app rules** again. With app rules, the tray and shortcut can turn protection off for all apps and return to following rules. An unchecked default with an On rule still needs to watch for that app.

Screen IDs and app names stay in the local profile’s `oled.json`. A temporary brightness record uses `oled-recovery.json`. Opening the app picker requests a current list.

## Upgrade or roll back

Before upgrading, quit PresSense and back up the whole profile, including `oled.json`. Existing Pause for and Only for rules load in the new version. Older builds cannot read all new rules. Before the first OLED edit to an existing alpha.16 file, PresSense keeps a verified copy as `oled.before-alpha17.json` beside it. Keep your full backup too. To go back, quit, keep a separate copy of your newer profile and restore the original app and its matching profile backup together. Resolve pending brightness restoration first.

## Configure from PowerShell or MCP

Open the normal Windows desktop. In PowerShell 7.3 or later, use the console in the same folder. Each request needs a separate **Allow once** in PresSense within 30 seconds. **Pending** means the request is waiting. Check with `pressensectl review status --request ID`. A saved preference does not prove the physical effect.

1. Run `.\pressensectl.exe display list` and approve the refresh. You can also use **Find screens** in Settings.
2. Run `.\pressensectl.exe oled options --json`. Screen positions follow the last display list. Saved screens missing from that list have no list position. Rules follow the order in Settings. The targets are temporary IDs for this desktop session. No process inventory, window titles, screen paths, app names or actual key combinations are returned. Refresh the list after a connection or color change.
3. Review a screen in Settings before choosing the corresponding target. In `oled options`, `software_blackout_only` identifies a listed Advanced color target. Use `blackout: true` with `brightness: null` there. The list is a snapshot. PresSense checks the route again before acting. This example proposes a 60-second software blackout for the first listed SDR display. It leaves the master switch alone.

```powershell
$ctl = '.\pressensectl.exe'
$options = (& $ctl oled options --json | ConvertFrom-Json).result
$screen = $options.screens | Where-Object listed_sdr | Select-Object -First 1
if (!$screen) { throw 'List displays and check for an extended SDR screen.' }
$change = @{ op='screen'; target=$screen.target; enabled=$true; seconds=60;
             pointer=$true; focus=$false; input=$false; blackout=$true }
& $ctl oled edit --change ($change | ConvertTo-Json -Compress) --json
```

Each edit changes one item. Run `oled options` again after approval. A screen edit replaces the entire selected row. To keep other values, start from that row’s settings.

For `rule`, `update_rule`, `app` and `app_mode`, the optional `playback` field accepts `inherit`, `require` or `ignore`. Omit it to preserve a saved choice. New rules default to `inherit`. Check the result with `pressensectl oled options` after local review.

| Operation | Fields inside the change object |
| --- | --- |
| `screen` | `target`, `enabled`, `seconds` (1–86400), `pointer`, `focus`, `input`, `blackout`. Choose at least one activity flag. Omit `brightness` or set it to null for software blackout. A value of 0 with blackout requests minimum physical brightness. For dimming use `blackout: false` and `brightness` from 1 to 99. |
| `remove_screen` | Screen `target`. Removing a screen clears its app overrides. Deselecting the last default screen turns off the default. |
| `rule` | `exe` (simple executable name such as `player.exe`), `foreground` and `pause`. Adds or replaces that rule. At 32 rules, all edits by name are refused. Use the opaque target with `update_rule` or remove a rule first. Use Settings for names outside the console’s limited character set. |
| `update_rule` | Rule `target`, `foreground` and `pause`. Set `foreground` to false for **Running** and `pause` to false for **Only for**. |
| `policy` | `enabled` sets the normal default. Set `mode` to `follow`, `force_on` or `force_off`. |
| `app` / `app_mode` | Supply `exe` for an upsert or rule `target` for an existing rule, respectively. Include `foreground` and `action` (`inherit`, `on`, `off` or `only`). Existing screen overrides are kept. |
| `override` | Rule `target`, saved screen token `screen` and `settings`. This replaces one app’s overrides for that screen. Omit fields to inherit. Use `{}` to reset the screen. |
| `remove_rule` | Rule `target`. |
| `shortcut` | `chord` such as `Ctrl+Alt+K`, or an empty string to clear. Reserved or conflicting shortcuts are refused. |

For example, use `{"op":"override","target":"RULE_TOKEN","screen":"SCREEN_TOKEN","settings":{"enabled":true,"seconds":60,"method":"blackout","activity":{"pointer":true,"focus":false,"input":false}}}`. Replace both tokens from `oled options`. Other method values are `"minimum"` and `{"dim":20}` for SDR. The options response includes `default_enabled`, `mode` and the current rules with their overrides. The top-level `enabled` means protection is armed, including waiting for a matching On rule.

Large rule sets that exceed the local reply limit return `too_large` in both CLI and MCP. Open Settings for the complete rules. No partial list is returned.

The read-only MCP tools are `pressense_oled_status` and `pressense_oled_options`. With explicit `request-review` policy, use `pressense_display_list` to propose a refresh or `pressense_oled_edit` to propose an edit. For example, send `{"change":{"op":"rule","exe":"player.exe","foreground":true,"pause":true}}` to request a foreground exception. The name you supply is visible in your command history or MCP client. Use Settings to keep it out of those channels.

## Turn protection on or off

Run `pressensectl oled status` beside the running desktop. It returns counts without app or display names. Use `pressensectl oled setup` to request the settings panel, then choose screens and rules there. Use `pressensectl oled enable` or `pressensectl oled disable` to request a change. Each requires desktop approval. See [local control and MCP](cli.md) for policy and review states.

The idle controls were inspired by Diego Demétrio’s [OLED Sleeper v2.3.0](https://github.com/Quorthon13/OLED-Sleeper/tree/c8ae4e3b3364acd92c4eb430778a5ee1d203469c). PresSense implements them independently in its Windows desktop. No companion download or background service is required.
