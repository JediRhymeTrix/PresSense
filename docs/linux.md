# Linux feasibility

The presence policy, declarative animation previews, and serial transport build on Linux. The test suite uses a pseudo-terminal to exercise exclusive raw reads and hangup. The first Linux deliverable is replay and preview. Automatic compositor dimming is not wired up yet.

A native Linux host can reuse the POSIX reader, select a stable USB identity with udev, and wait on hot-plug, serial readiness, session changes, and effect deadlines. Probe the session and display stack before creating an overlay.

| Session | Feasible path |
| --- | --- |
| X11 | Use a compositor-backed ARGB window on the chosen RandR output. The X Shape input region can make it click-through. Test multi-output geometry, compositor availability, exclusive fullscreen, and display/session changes before enabling it. |
| Wayland with a supported layer-shell protocol | A compositor may allow an output-targeted layer surface with an empty input region. Probe the advertised protocol and output capabilities. |
| Other Wayland compositors | Standard xdg-shell does not provide a portable always-on-top, arbitrary output-scoped shade. A compositor-specific capability or extension would be needed. Keep the Linux host in dry run when it cannot safely target an output. |

[Wayland xdg-shell protocol](https://gitlab.freedesktop.org/wayland/wayland-protocols/-/blob/main/stable/xdg-shell/xdg-shell.xml) · [wlroots layer-shell protocol](https://github.com/swaywm/wlr-protocols/blob/master/unstable/wlr-layer-shell-unstable-v1.xml) · [X Shape extension](https://www.x.org/releases/current/doc/xextproto/shape.html)
