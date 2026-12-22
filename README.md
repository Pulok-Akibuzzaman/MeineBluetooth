# Bluetooth Island

A tiny, native Windows **"Dynamic Island / phone-notch"** for your Bluetooth speaker.
Built in Rust with pure Win32 + GDI+ rendering — no Electron, no WebView, no PowerShell.

[![Release](https://img.shields.io/github/v/release/Pulok-Akibuzzaman/MeineBluetooth?color=3b82f6)](https://github.com/Pulok-Akibuzzaman/MeineBluetooth/releases/latest)
[![License: MIT](https://img.shields.io/badge/License-MIT-22c55e.svg)](LICENSE)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%20%2F%2011-0078d4.svg)](#requirements)
[![Made with Rust](https://img.shields.io/badge/Made%20with-Rust-orange.svg)](https://www.rust-lang.org/)

---

## Contents

- [Screenshots](#screenshots)
- [Features](#features)
- [Download & Install](#download--install)
- [How to Use](#how-to-use)
- [Compatibility](#compatibility)
- [Speaker Modes (RGB Light / FM / TF / AUX)](#speaker-modes-rgb-light--fm--tf--aux)
- [Build from Source](#build-from-source)
- [Project Structure](#project-structure)
- [Credits](#credits)
- [License](#license)

---

## Screenshots

| Collapsed notch (24 × 12 px, shown 4× zoomed) | Expanded panel on hover (dark) | Expanded panel on hover (light) |
| :---: | :---: | :---: |
| ![Collapsed notch](assets/screenshot-notch.png) | ![Expanded panel, dark](assets/screenshot-panel.png) | ![Expanded panel, light](assets/screenshot-panel-light.png) |

---

## Features

| | |
| --- | --- |
| **Shows only when connected** | The notch is visible only while a Bluetooth device is actually connected (checked through the Windows Bluetooth stack). Turn the device off and it disappears; turn it on and it comes back automatically. |
| **Follows the Windows theme** | Adapts live to Windows light/dark mode (title bars / app theme) and uses your Windows accent colour for the play button, volume bar, icons and toggles. Changes apply instantly without restarting. |
| **Crisp native typography** | Uses Segoe UI with larger, clearer text sizes so every label and value stays readable. |
| **Autostart option** | *Start with Windows* toggle in the panel (and in the tray menu) registers the app in `HKCU\...\Run` — no Task Scheduler or shortcut needed. |
| **Minimal collapsed notch** | 24 × 12 px capsule at the top-center of the screen with only a live status dot — green when a paired device is connected, grey otherwise. |
| **Big on hover** | Expands to a readable 360 × 440 panel (DPI-aware, auto-zooms on small screens) with a fast spring animation and collapses quickly when the cursor leaves. |
| **Dynamic Play / Pause** | The center button shows ⏸ while media is playing and ▶ when paused, synced with the active Windows media session (SMTC). |
| **Media keys** | Previous / Play-Pause / Next send standard AVRCP keys, so they also work with TF-card, FM radio and USB playback. |
| **Real system volume** | Volume slider and mute toggle drive Windows Core Audio directly. |
| **Device info** | Resolves the real Bluetooth name, MAC address and active profiles (A2DP, AVRCP, HID, HFP, Serial, PAN). |
| **Hide to tray** | In-panel **–** button tucks the island into the notification area; click the tray icon to bring it back. |
| **Quick settings** | *Sound* and *Bluetooth* buttons open the matching Windows Settings page directly (no console window). |
| **Fancy icon** | Custom blue-violet app/notification icon embedded in the executable. |
| **Lightweight** | About 20 MB RAM, low CPU, event-driven rendering, no installer or runtime required. |

---

## Download & Install

### ⬇️ [Download BluetoothIsland.exe (latest release)](https://github.com/Pulok-Akibuzzaman/MeineBluetooth/releases/latest)

1. Download `BluetoothIsland.exe` from the latest release (or the copy in this repository).
2. Double-click it. That's it — nothing to install.

> A prebuilt `BluetoothIsland.exe` is also tracked in the repository root for convenience;
> the **Releases** page always holds the newest build.

### Requirements

- Windows 10 or Windows 11 (64-bit)
- A Bluetooth adapter and a paired Bluetooth device
- No admin rights, no installer, no external runtime

---

## How to Use

| Action | Result |
| --- | --- |
| **Hover** the small notch at the top-center | Opens the full control panel |
| Move the cursor **away** | Panel collapses back to the tiny notch |
| **Left-click** the tray icon | Show / hide the island |
| **Right-click** the tray icon | Menu: *Show / Hide Island*, *Start with Windows*, *Exit* |

> The island hides itself automatically when no Bluetooth device is connected and reappears
> as soon as one connects. The tray icon stays available so you can always reach the app.

### Panel controls

| Control | Action |
| --- | --- |
| ⏮ | Previous track (media key) |
| ▶ / ⏸ | Play / Pause — icon follows the real playback state (media key) |
| ⏭ | Next track (media key) |
| Speaker icon | Mute / unmute |
| Volume slider | System master volume |
| **Sound** | Opens Windows Sound settings |
| **Bluetooth** | Opens Windows Bluetooth settings |
| **Refresh** | Re-scans paired Bluetooth devices |
| **Start with Windows** (toggle) | Turns autostart on/off (writes/removes the `BluetoothIsland` entry in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`). Also available in the tray menu. |
| **–** (header) | Hides the island to the notification area (tray) |
| **Exit** / **×** | Quits the app |

---

## Compatibility

**Yes — it works with any paired Bluetooth device**, not just the GREATNICE GTS-1468.
Device discovery and every control are generic; nothing is hard-coded to one speaker.

### What works with any device

| Part | How it works |
| --- | --- |
| **Device discovery** | Reads Windows' paired Bluetooth devices from the registry (`HKLM\SYSTEM\CurrentControlSet\Enum\BTHENUM`), resolves the real user-facing name and MAC address, and attaches profiles (A2DP, AVRCP, HID, HFP, Serial, PAN). |
| **Status dot / visibility** | The notch only appears while at least one paired Bluetooth device reports a live connection (checked every ~1.2 s via the Windows Bluetooth API). Green dot = connected, grey = not connected. |
| **Media keys** | Global Windows media keys — they control whatever media app is active, with any output device. |
| **Play / Pause state** | Read from the active Windows media session (SMTC), independent of the device. |
| **Volume & mute** | Master volume of the current Windows default audio output (works for any speaker or headphones). |
| **Device card** | Shows the detected device's name, address, profiles, status and output. |
| **Panel & tray** | Identical for every device. |

### What is device-specific

| Item | Behaviour |
| --- | --- |
| **GREATNICE GTS-1468 product specs** | The *"BT 5.0 · 5W · 2″ driver · 10m range / RGB LED · 800mAh · TF ≤ 32GB"* strip only appears when the device name contains **GTS-1468** / **GREATNICE**, or the address is the known unit `20:58:0C:6E:C4:0B` (its Bluetooth name is only "BT SPEAKER"). |
| **Other A2DP devices** (headphones, soundbars, other speakers) | The panel shows a generic *Device details* card (device name + "Media keys and system volume available") instead of the GTS-1468 specs. |
| **Non-audio devices** (mouse, keyboard, …) | Still listed with their profiles; media keys/volume remain system-wide. |

### Good to know

- The panel displays the **first paired A2DP device** Windows reports (A2DP devices are preferred, then sorted by name). It does not track which device is currently streaming.
- Control of RGB light effects and the BT / FM / TF / AUX input switch is **speaker-hardware only** — see the next section.

---

## Speaker Modes (RGB Light / FM / TF / AUX)

The GTS-1468's light modes and input sources (BT / FM / TF / USB / AUX) are handled by the
speaker's own hardware buttons. Windows only exposes Bluetooth Classic **A2DP** (audio) and
**AVRCP** (transport keys) for this speaker — there is no BLE vendor service or serial protocol
that a PC app can use to switch the LED effects or the radio.

The app therefore sends real AVRCP keys, which control playback in whichever mode the speaker
is currently set to. For example, ⏮ / ⏭ change FM stations or TF tracks once you switch the
speaker to FM/TF with its own **M** button.

---

## Build from Source

**Requirements:** Rust (stable) and a C toolchain with `windres` (e.g. MSYS2, Scoop, or the GNU toolchain).
The project is built with the `stable-x86_64-pc-windows-gnu` target.

```powershell
git clone https://github.com/Pulok-Akibuzzaman/MeineBluetooth.git
cd MeineBluetooth
cargo build --release
# result: target\release\bluetooth_island.exe
```

`build.rs` compiles `icon.rc` with `windres` to embed `assets/icon.ico` into the executable.

---

## Project Structure

```
src/main.rs          Entire application (Win32 window, tray, GDI+ rendering, Core Audio, SMTC)
assets/icon.ico      Multi-size app / tray icon (embedded in the exe)
assets/screenshot-*.png  Cropped screenshots used in this README
icon.rc              Windows resource script
build.rs             Embeds the icon at build time
Cargo.toml           Dependencies, metadata and release profile
BluetoothIsland.exe  Prebuilt release binary
LICENSE              MIT license
README.md            This document
```

---

## Credits

- **Author:** Pulok Akibuzzaman — [github.com/Pulok-Akibuzzaman](https://github.com/Pulok-Akibuzzaman)
- **Design inspiration:** [dynamic-island-windows](https://github.com/Fuwni/dynamic-island-windows) by Fuwni
- **Built with:** the [`windows`](https://crates.io/crates/windows) and [`winreg`](https://crates.io/crates/winreg) crates

---

## License

**MIT** — see [LICENSE](LICENSE).

Anyone is free to use, copy, modify, merge, publish and distribute this software, including
commercially, as long as the copyright notice and permission notice are kept. Contributions
and forks are welcome — please keep the credits.
