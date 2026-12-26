# KDE Plasma on Wayland

PresSense alpha.5 supports live USB radar on x64 KDE Plasma Wayland with systemd-logind and udev. Its native agent uses KWin's Wayland socket and PowerDevil's user D-Bus API. Direct display power is experimental and off by default. Replay and preview remain available on Linux without a Plasma session.

## Start with radar and OS idle

1. Sign in to Plasma on Wayland. Connect the ESP32-S3 or ESP32-C3 to the PC with a data-capable USB cable. The existing PresSense USB firmware and LD2410 reporting protocol work here.
2. Extract the archive and run `./pressense-desktop`. Open **Devices & updates**, refresh, and choose your stable port. **Follow one Espressif bridge** works if exactly one verified Espressif USB Serial/JTAG device is attached. Start monitoring and confirm fresh samples in Live telemetry.
3. Run `./pressense linux-probe` to check session, tty discovery, permissions and KWin capabilities. `./pressense serial-ports` lists stable `/dev/serial/by-id/` paths. The probe opens no tty and issues no display commands.
4. If the tty is busy, close other serial readers. If access is denied, use your distro's existing device ACL or serial-group procedure, often `dialout` or `uucp`. Sign out and back in if group membership changed. The agent runs as your desktop user.

```bash
./pressense linux-probe
./pressense serial-ports
./pressense live auto ./config.example.conf
```

On an already-configured Plasma system, the agent uses the desktop's `libwayland-client.so.0`, `libsystemd.so.0`, and `libudev.so.1`. The portable Rust desktop also needs working OpenGL and the system's usual Wayland graphics libraries. A native development build uses the corresponding headers, `wayland-scanner`, and KDE's `plasma-wayland-protocols` package. For Debian/Ubuntu package names see the Linux build step in `.github/workflows/ci.yml`.

## Keep awake and experimental display power

**Keep display awake while present** requests PowerDevil's screen-idle inhibition. PowerDevil also ties that request to its automatic suspend policy. **Keep system awake while present** alone requests only the desktop's automatic-suspend inhibition. It does not request OS-wide suspension blocking. Both leases end on confirmed departure, pause, source loss, session hold or process exit. The desktop retains control of user-initiated power actions, screen lock and sign-in. [PowerDevil policy implementation](https://github.com/KDE/powerdevil/blob/master/daemon/powerdevilpolicyagent.cpp)

Direct sleep requires **Enable experimental KWin display power**, **Sleep & wake**, an exact selected `/dev/serial/by-id/` route marked as verified during display standby, and every active named Wayland output selected. Use **List displays** or `./pressense monitors` for connector names. Re-select after a cable or output layout change. An `auto` USB route can monitor radar but cannot certify a wake route. Start with a directly attached USB sensor and verify its standby behavior before putting the sensor behind a monitor hub or KVM.

```bash
./pressense live /dev/serial/by-id/YOUR-VERIFIED-PORT ./config.local.conf --display DP-1
```

The backend checks for a local active session, KWin protocol v1, named outputs, advertised per-output support and an initial on-state. It requests display-only off and waits for the compositor's readback. Missing readback, unsupported outputs, a mixed set or an absent opt-in leave screen timing to KDE. Only PresSense-owned outputs are restored on return, pause, disconnect, topology change or exit. If seat ownership has already moved away, PresSense defers restoration until that same session is active again. Ordinary keyboard and mouse wake remain controlled by the compositor. [KWin DPMS protocol](https://wayland.app/protocols/kde-dpms)

The Linux alpha leaves system suspend, automatic lock and manual display wake to the desktop. Tray integration, global shortcuts and SDR overlays are outside its scope. Display power uses native KWin Wayland. Direct DPMS remains off by default even when a nested compositor test passes. Verify physical output readback, manual wake, session and KVM transfer, serial re-enumeration and idle behavior on your own hardware.

## USB camera verification

Open **Settings → Camera presence checks**, choose **Find cameras**, select your USB camera, and run **Test camera** in an unlocked local Plasma Wayland session. After checking normal seating and lighting, enable **Use camera for presence checks** and **Check when I step away** or **Check when I return**, or both. These checks apply only to display power PresSense owns. They preserve the verified radar wake route and all KWin display guards.

The native helper uses V4L2 capture with a USB camera that offers single-planar YUYV streaming. The device access check uses the desktop user's existing video ACL or distribution video group. The app requests no privileges and changes no permissions. Keep the extracted `camera` directory beside the agent. The worker additionally needs the system's OpenSSL 3 `libcrypto.so.3`. Portal, PipeWire-only, sandboxed, non-USB and MJPEG-only cameras are outside this alpha. See the [camera setup and outcomes](camera-presence.md) for recovery and build instructions.

## Validation

The portable package runs desktop replay and native pipe smoke tests. A protocol fixture tests selection, off/on readback, external compositor wake and rollback when one output ignores a request. The hosted Debian KWin job separately launches a real, virtual Plasma 6 compositor and reads its Wayland registry and output state. Where that backend advertises per-output power, it exercises off/on in the isolated virtual session. Virtual validation does not measure physical standby, input latency or USB routing.
