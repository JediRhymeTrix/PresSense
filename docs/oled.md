# Darken an idle screen on Windows

Keep a second screen dark while you work on the first. OLED protection is off by default and works without radar. Use the normal desktop on Windows, outside the replay demo. macOS and Linux do not offer this control.

1. Open **Settings → OLED protection → Find screens**. Choose **Add** beside a screen. Start with one extended SDR screen and **Blackout**. If the list changes, choose **Refresh screens**.
2. Set the delay (1 second to 24 hours, default 30 seconds). Select at least one way to keep this screen active. Any selected condition restarts its timer.
3. Turn on **Protect idle screens**. Move the pointer to the other screen and leave it there. Once the screen is dark, mouse or keyboard activity restores protected screens. Hardware brightness can take longer to respond.
4. Use **OLED protection** in the tray to turn it off or back on. In Settings you can assign **Toggle OLED protection** to an unused shortcut. Your screen selections stay saved.

| Keep active when | What counts |
| --- | --- |
| Pointer is here | The pointer is inside the screen, even when stationary. |
| Focused window overlaps | The foreground window occupies any part of the screen. A window spanning two screens can keep both active. |
| Using any screen | Keyboard or pointer activity anywhere in this Windows session. |

## Choose how to darken each display

**Blackout** places a black layer over the display. It does not turn off the monitor or lock the computer. Optionally lower physical brightness to minimum too. **Dim** requests a percentage of the monitor’s brightness range over DDC/CI. It never intentionally raises a lower setting. If the monitor cannot accept the change, PresSense attempts software shading and reports fallback or unavailability. Software shading leaves the actual brightness setting alone.

Use extended SDR displays. Cloned, missing, ambiguous and unknown color routes are unavailable. Exclusive surfaces may remain visible. A dark layer offers no privacy guarantee. Windows power, security and monitor maintenance policies still apply. Pausing presence monitoring suspends protection. Stopping radar alone leaves this independent feature available.

PresSense records the original brightness before a change. It restores only a matching target on the original route and leaves a different manual value alone. If a restore is pending, check that the same display is connected and accepts brightness changes over DDC/CI. Keep PresSense open and monitoring unpaused. Pending restores retry even if you removed the rule or turned protection off. Other PresSense profiles in the session cannot start a second OLED worker. An active software shade, OLED protection on a darkened screen and monitor input commands take turns. Wait for restoration or clear the shade before switching inputs. Check the monitor’s own brightness control if a restore remains pending.

## Make an exception

Expand **App rules**. While protection runs, switch briefly to another app and back, then choose **Add recent app**. Or select **Choose running app**. Rules match the executable name, so two programs with the same name share a rule. No titles or document names are used.

- Choose **Pause for** and **In front** to watch a film in the foreground without dimming. Switch away and the idle timer can start again.
- Choose **Running** to keep that exception while the app is minimized. Close background processes too if the rule still applies.
- **Only for** limits protection to times when at least one such rule matches. A matching pause rule takes priority. Settings tells you whether an app in front or a running app paused protection, or no app matches **Only for**.

Screen IDs and selected app names stay in the local profile’s `oled.json`. A temporary brightness record uses `oled-recovery.json`. Turning protection off stops background app sampling. Opening the app picker requests a current list.

## Use the console

Run `pressensectl oled status` beside the running desktop. It returns counts without app or display names. Use `pressensectl oled setup` to request the settings panel, then choose screens and rules there. Use `pressensectl oled enable` or `pressensectl oled disable` to request a change. Each requires desktop approval. See [local control and MCP](cli.md) for policy and review states.

The idle controls were inspired by Diego Demétrio’s [OLED Sleeper v2.3.0](https://github.com/Quorthon13/OLED-Sleeper/tree/c8ae4e3b3364acd92c4eb430778a5ee1d203469c). PresSense implements them independently in its Windows desktop. No companion download or background service is required.
