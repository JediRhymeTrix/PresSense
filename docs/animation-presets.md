# Animation presets

Run the on-demand editor on either host. It starts from that host's current profile, offers all built-in effects, and shows five static previews on a synthetic gray ramp. It needs no radar, desktop capture, or monitor access. An optional second path saves a complete new profile after confirmation, preserving the original file and its sensor settings.

```sh
pressense presets config.example.conf room-soft.conf
pressense preview room-soft.conf
```

Launch the host with the new profile path. If you change the active profile in place, reload from the macOS menu bar or with Ctrl+Alt+F10 on Windows. Copying a profile between machines is optional.

| Setting | Values and behavior |
| --- | --- |
| `preset_schema` | `1` for the portable text format. Existing profiles without a schema line retain their defaults. |
| `animation` | `instant`, `linear`, `ease`, `crt`, `spiral`, `wave`, `flicker`, `dissolve`. |
| `effect_intensity` | 0–100. Spatial effects blend the fade with their pattern. Zero removes the pattern. |
| `effect_black_point` | 0–35. Higher values deepen the intermediate overlay darkness while keeping the same clear and final states. This does not change a display ICC profile, gamma ramp, HDR transfer function, monitor brightness, or black level. |
| `effect_curve` | Five values in thousandths at 0%, 25%, 50%, 75%, and 100% of elapsed time. Start at 0, end at 1000, and keep them nondecreasing. |
| `fade_ms` | 0–10,000 ms. Zero selects the final frame immediately. |
| `reduced_motion` | `true` uses only the final frame. Live Windows and macOS also respect the system accessibility preference. |

For example, use `animation=spiral` with `effect_curve=0,100,500,950,1000` for a slow start and fast finish. Presets can compose existing shapes with original timing. This format accepts values and keyframes only. It does not load scripts, shaders, external assets, or programs.

Flicker is an optional, deliberately mild variation in the darkening rate. It uses a minimum 1.6-second non-looping transition, avoids reverse steps, and caps the deviation from the underlying fade to three opacity points. The flicker envelope uses its own fixed timing. Reduced motion takes priority. Spiral, wave, and dissolve use deterministic masks and never repeatedly toggle tiles on and off. The preview is static, while the native overlay animates the chosen transition.

Live effects use a temporary compositor shade over SDR content only before supported display sleep. `instant` disables the transition. The shade is removed before requesting sleep and on any cancellation. No transition runs in OS idle fallback. Windows requires the selected output to report known SDR. macOS rejects active EDR headroom and mirrored outputs, and its overlay also requires the user to select an SDR display with HDR off in System Settings. macOS screen/headroom notifications and exclusive fullscreen behavior still need physical validation. The monitor's underlying calibration and OLED care settings remain independent.
