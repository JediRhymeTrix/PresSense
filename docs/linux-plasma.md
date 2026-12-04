# KDE Plasma on Wayland

PresSense alpha.3 supports live USB radar on x64 KDE Plasma Wayland with systemd-logind and udev. Its native agent uses KWin's Wayland socket and PowerDevil's user D-Bus API. Direct display power is experimental and off by default. Replay and preview remain available on Linux without a Plasma session.

## Start with radar and OS idle

1. Sign in to Plasma on Wayland. Connect the ESP32-C3 to the PC with a data-capable USB cable. The existing PresSense USB firmware and LD2410 reporting protocol work here.
2. Extract the archive and run `./pressense-desktop`. Open **Devices & updates**, refresh, and choose your stable port. **Follow a single C3** works if exactly one verified Espressif USB Serial/JTAG device is attached. Start monitoring and confirm fresh samples in Live telemetry.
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

The Linux alpha has no camera verification, automatic lock, tray integration, global shortcuts, or SDR overlays. It does not control system suspend, does not wake a suspended host, and uses no XWayland power fallback. Direct DPMS remains off by default even when a nested compositor test passes. Verify physical output readback, manual wake, session and KVM transfer, serial re-enumeration and idle behavior on your own hardware.

## Validation

The portable package runs desktop replay and native pipe smoke tests. A protocol fixture tests selection, off/on readback, external compositor wake and rollback when one output ignores a request. The hosted Debian KWin job separately launches a real, virtual Plasma 6 compositor and reads its Wayland registry and output state. Where that backend advertises per-output power, it exercises off/on in the isolated virtual session. Virtual validation does not measure physical standby, input latency or USB routing.
