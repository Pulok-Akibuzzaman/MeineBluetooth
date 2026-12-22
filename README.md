# Bluetooth Island

A tiny, native Windows "Dynamic Island / phone notch" for your Bluetooth speaker.
Built in Rust with pure Win32 + GDI+ rendering — no Electron, no WebView, no PowerShell.

## Features

- **Phone-notch capsule** docked at the top-center of your primary screen.
- **Collapsed = minimal** (24 × 12 px): a tiny capsule with only a live status dot — green when a device is connected, grey otherwise.
- **Hover = big & readable** (≈360 × 400 px, DPI-aware and responsive): the full control panel
  slides open with a fast spring animation and collapses quickly when the cursor leaves.
- **Media controls** — Previous / Play-Pause / Next (sends standard AVRCP media keys, so they
  also work with TF-card playback, FM radio and USB mode when the speaker is switched to them).
  The play/pause button is **dynamic**: it shows ⏸ while media is playing and ▶ when paused,
  synced with the active Windows media session (SMTC).
- **System volume & mute** — real Windows Core Audio volume slider and mute toggle.
- **Device info** — resolves the actual Bluetooth name (e.g. `BT SPEAKER`), MAC address and
  active profiles (A2DP, AVRCP, HID, HFP, Serial, PAN).
- **Product details** for the GREATNICE GTS-1468: BT 5.0, 5 W, 2″ driver, 10 m range,
  RGB LED, 800 mAh battery, TF card ≤ 32 GB.
- **System tray icon** with *Show / Hide Island* and *Exit*, plus an in-panel **hide button (–)**
  that tucks the island into the notification area.
- **Fancy app icon** embedded in the executable and used in the tray.
- **Works for any paired Bluetooth device**; details adapt to what Windows reports.
- **Lightweight** — about 15–20 MB RAM, low CPU, event-driven rendering.

## Download & Run

**➡️ [Download BluetoothIsland.exe (latest release)](https://github.com/Pulok-Akibuzzaman/MeineBluetooth/releases/latest)**

Or grab the prebuilt `BluetoothIsland.exe` straight from this repository. Double-click it —
no installation or runtime is required.

- Hover over the tiny notch at the top-center of the screen to open the panel.
- Move the cursor away to collapse it back.
- Left-click the tray icon to show/hide the island; right-click for the menu (Exit).
- The **–** button in the panel hides the island to the notification area; clicking the tray icon opens it again.

## Controls

| Button | Action |
| --- | --- |
| ⏮ / ▶ / ⏭ | Previous track / Play-Pause / Next track (media keys) |
| Speaker icon | Mute / unmute |
| Volume slider | System master volume |
| Sound | Opens Windows Sound settings |
| Bluetooth | Opens Windows Bluetooth settings |
| Refresh | Re-scans Bluetooth devices |
| – (minimize) | Hides the island to the notification area (tray); click the tray icon to bring it back |
| Exit | Quits the app |
| × | Quits the app |

## About speaker "modes" (RGB light / FM radio / TF / AUX)

The GTS-1468's light modes and input sources (BT / FM / TF / USB / AUX) are handled by the
speaker's own hardware buttons. Windows only exposes Bluetooth Classic **A2DP** (audio) and
**AVRCP** (transport keys) for this speaker — there is no BLE vendor service or serial protocol
that a PC app can use to switch the LED effects or the radio. The app therefore sends real
AVRCP keys, which control playback in whichever mode the speaker is currently set to
(for example, ⏮/⏭ change FM stations or TF tracks when you switch the speaker to FM/TF with
its own **M** button).

## Build from source

Requirements: Rust (stable) and a C toolchain (`gcc`/`windres`, e.g. MSYS2, Scoop or the GNU
toolchain). The app is built with the `stable-x86_64-pc-windows-gnu` target.

```powershell
git clone https://github.com/Pulok-Akibuzzaman/MeineBluetooth.git
cd MeineBluetooth
cargo build --release
# result: target\release\bluetooth_island.exe
```

`build.rs` compiles `icon.rc` with `windres` to embed `assets/icon.ico` into the executable.

## Project layout

```
src/main.rs          Entire application (Win32 window, tray, GDI+ rendering, Core Audio)
assets/icon.ico      Multi-size app/tray icon (embedded in the exe)
icon.rc              Windows resource script
build.rs             Embeds the icon at build time
Cargo.toml           Dependencies and release profile
BluetoothIsland.exe  Prebuilt release binary
```

## Credits

- Created by **Pulok Akibuzzaman** — [github.com/Pulok-Akibuzzaman](https://github.com/Pulok-Akibuzzaman)
- Design inspired by Atoll / dynamic-island-windows by **Fuwni** — https://github.com/Fuwni/dynamic-island-windows
- Built with the [`windows`](https://crates.io/crates/windows) and [`winreg`](https://crates.io/crates/winreg) crates.

## License

MIT — see [LICENSE](LICENSE). Anyone is free to use, copy, modify, merge, publish and
distribute this software, including commercially, as long as the copyright notice and
permission notice are kept. Contributions and forks are welcome — please keep the credits.
