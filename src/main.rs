#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use winreg::enums::*;
use winreg::RegKey;

use windows::core::w;
use windows::Media::Control::GlobalSystemMediaTransportControlsSessionManager;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

// ---------- constants ----------

const WM_TRAY: u32 = 0x8001;
const IDM_TOGGLE: usize = 1001;
const IDM_EXIT: usize = 1002;
const IDM_AUTOSTART: usize = 1003;

const TIMER_ANIM: usize = 1;
const TIMER_POLL: usize = 2;

// design-space (logical px at 96 DPI) dimensions
const W_COMPACT: f32 = 24.0;
const H_COMPACT: f32 = 12.0;
const W_EXPANDED: f32 = 360.0;
const H_EXPANDED: f32 = 440.0;

const HIT_PREV: i32 = 1;
const HIT_PLAY: i32 = 2;
const HIT_NEXT: i32 = 3;
const HIT_MUTE: i32 = 4;
const HIT_TRACK: i32 = 5;
const HIT_SOUND: i32 = 6;
const HIT_BT: i32 = 7;
const HIT_REFRESH: i32 = 8;
const HIT_EXIT: i32 = 9;
const HIT_CLOSE: i32 = 10;
const HIT_HIDE: i32 = 11;
const HIT_AUTOSTART: i32 = 12;

// ---------- Bluetooth link state ----------
//
// Windows exposes "is this device connected right now?" through the Bluetooth
// API (bthprops). The registry only lists *paired* devices, so we ask the stack
// directly and use the live connection flag.

#[repr(C)]
#[derive(Clone, Copy)]
struct BtAddress {
    value: u64,
}

#[repr(C)]
struct BtDeviceInfo {
    dw_size: u32,
    address: BtAddress,
    class_of_device: u32,
    connected: i32,
    remembered: i32,
    authenticated: i32,
    last_seen: [u16; 8],
    last_used: [u16; 8],
    name: [u16; 248],
}

#[repr(C)]
struct BtSearchParams {
    dw_size: u32,
    return_authenticated: i32,
    return_remembered: i32,
    return_unknown: i32,
    return_connected: i32,
    issue_inquiry: i32,
    timeout_multiplier: u8,
    radio: *mut c_void,
}

type BtFindFirst = unsafe extern "system" fn(*const BtSearchParams, *mut BtDeviceInfo) -> *mut c_void;
type BtFindNext = unsafe extern "system" fn(*mut c_void, *mut BtDeviceInfo) -> i32;
type BtFindClose = unsafe extern "system" fn(*mut c_void) -> i32;

/// Resolves the Bluetooth helper functions from bthprops.cpl at runtime so the
/// build does not depend on an import library (works with GNU and MSVC toolchains).
fn bt_api() -> Option<(BtFindFirst, BtFindNext, BtFindClose)> {
    unsafe {
        let lib = LoadLibraryW(w!("bthprops.cpl")).ok()?;
        let first = GetProcAddress(lib, windows::core::s!("BluetoothFindFirstDevice"))?;
        let next = GetProcAddress(lib, windows::core::s!("BluetoothFindNextDevice"))?;
        let close = GetProcAddress(lib, windows::core::s!("BluetoothFindDeviceClose"))?;
        // The module stays loaded for the lifetime of the process.
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, BtFindFirst>(first),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, BtFindNext>(next),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, BtFindClose>(close),
        ))
    }
}

/// True when at least one paired Bluetooth device is currently connected.
/// Inquiry is disabled, so this only inspects known devices and returns fast.
fn bt_connected() -> bool {
    let Some((find_first, find_next, find_close)) = bt_api() else {
        return false;
    };
    unsafe {
        let params = BtSearchParams {
            dw_size: std::mem::size_of::<BtSearchParams>() as u32,
            return_authenticated: 1,
            return_remembered: 1,
            return_unknown: 0,
            return_connected: 1,
            issue_inquiry: 0,
            timeout_multiplier: 0,
            radio: std::ptr::null_mut(),
        };
        let mut info: BtDeviceInfo = std::mem::zeroed();
        info.dw_size = std::mem::size_of::<BtDeviceInfo>() as u32;

        let handle = find_first(&params, &mut info);
        if handle.is_null() {
            return false;
        }
        loop {
            if info.connected != 0 {
                let _ = find_close(handle);
                return true;
            }
            info.dw_size = std::mem::size_of::<BtDeviceInfo>() as u32;
            if find_next(handle, &mut info) == 0 {
                break;
            }
        }
        let _ = find_close(handle);
        false
    }
}

// ---------- data ----------

#[derive(Clone)]
struct Device {
    name: String,
    address: Option<String>,
    profiles: Vec<String>,
}

struct State {
    anim: f32,
    target: f32,
    hover_item: i32,
    dragging_volume: bool,
    devices: Vec<Device>,
    volume: f32,
    muted: bool,
    audio_ok: bool,
    ticks: u32,
    leave_since: Option<Instant>,
    visible: bool,
    bt_linked: bool,
    autostart: bool,
    theme_light: bool,
    accent: u32,
    playing: bool,
    play_sync: u8,
}

impl State {
    fn is_gts(&self) -> bool {
        self.current()
            .map(|d| {
                let n = d.name.to_lowercase();
                // GREATNICE GTS-1468: matches by product name or by the known
                // unit's address (its Bluetooth name is just "BT SPEAKER").
                n.contains("gts-1468")
                    || n.contains("greatnice")
                    || d.address.as_deref() == Some("20:58:0C:6E:C4:0B")
            })
            .unwrap_or(false)
    }

    fn current(&self) -> Option<&Device> {
        if self.devices.is_empty() {
            None
        } else {
            Some(&self.devices[0])
        }
    }

    fn connected(&self) -> bool {
        self.bt_linked
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static SURF: RefCell<Option<Layer>> = const { RefCell::new(None) };
    static FONTS: RefCell<FontCache> = RefCell::new(FontCache::new());
}

// ---------- GDI+ helpers ----------

struct FontCache {
    ready: bool,
    ui: *mut GpFontFamily,
    icons: *mut GpFontFamily,
    fonts: HashMap<(u8, i32), *mut GpFont>,
    fmt_near: *mut GpStringFormat,
    fmt_center: *mut GpStringFormat,
    fmt_far: *mut GpStringFormat,
    fmt_measure: *mut GpStringFormat,
}

impl FontCache {
    fn new() -> Self {
        Self {
            ready: false,
            ui: std::ptr::null_mut(),
            icons: std::ptr::null_mut(),
            fonts: HashMap::new(),
            fmt_near: std::ptr::null_mut(),
            fmt_center: std::ptr::null_mut(),
            fmt_far: std::ptr::null_mut(),
            fmt_measure: std::ptr::null_mut(),
        }
    }

    unsafe fn init(&mut self) {
        if self.ready {
            return;
        }
        let mut family = std::ptr::null_mut();
        for name in [w!("Segoe UI"), w!("Segoe UI Variable Text"), w!("Arial")] {
            if GdipCreateFontFamilyFromName(name, std::ptr::null_mut(), &mut family) == Status(0) {
                break;
            }
            family = std::ptr::null_mut();
        }
        self.ui = family;
        let mut icons = std::ptr::null_mut();
        if GdipCreateFontFamilyFromName(w!("Segoe MDL2 Assets"), std::ptr::null_mut(), &mut icons) != Status(0) {
            GdipCreateFontFamilyFromName(w!("Segoe UI Symbol"), std::ptr::null_mut(), &mut icons);
        }
        self.icons = icons;

        self.fmt_near = make_format(StringAlignmentNear);
        self.fmt_center = make_format(StringAlignmentCenter);
        self.fmt_far = make_format(StringAlignmentFar);
        self.fmt_measure = {
            let mut f = std::ptr::null_mut();
            GdipCreateStringFormat(0, 0, &mut f);
            f
        };
        self.ready = true;
    }

    unsafe fn font(&mut self, size: f32, bold: bool, icons: bool) -> *mut GpFont {
        let key = ((bold as u8) | if icons { 2 } else { 0 }, (size * 10.0) as i32);
        if let Some(f) = self.fonts.get(&key) {
            return *f;
        }
        let family = if icons { self.icons } else { self.ui };
        let mut f = std::ptr::null_mut();
        let style = if bold { FontStyleBold.0 } else { FontStyleRegular.0 };
        GdipCreateFont(family, size, style, UnitPixel, &mut f);
        self.fonts.insert(key, f);
        f
    }
}

unsafe fn make_format(align: StringAlignment) -> *mut GpStringFormat {
    let mut f = std::ptr::null_mut();
    GdipCreateStringFormat(0, 0, &mut f);
    if !f.is_null() {
        GdipSetStringFormatAlign(f, align);
        GdipSetStringFormatLineAlign(f, StringAlignmentCenter);
        GdipSetStringFormatTrimming(f, StringTrimmingEllipsisCharacter);
        GdipSetStringFormatFlags(f, StringFormatFlagsNoWrap.0);
    }
    f
}

fn color_with_alpha(color: u32, alpha: f32) -> u32 {
    let a = ((color >> 24) & 0xFF) as f32 * alpha.clamp(0.0, 1.0);
    (color & 0x00FF_FFFF) | ((a as u32) << 24)
}

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

// ---------- COM audio ----------

fn with_endpoint<T>(f: impl FnOnce(&IAudioEndpointVolume) -> T) -> Option<T> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let ep: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
        Some(f(&ep))
    }
}

fn read_audio() -> Option<(f32, bool)> {
    with_endpoint(|ep| unsafe {
        let v = ep.GetMasterVolumeLevelScalar().ok()?;
        let m = ep.GetMute().ok()?.as_bool();
        Some((v.clamp(0.0, 1.0), m))
    })
    .flatten()
}

fn write_volume(v: f32) {
    with_endpoint(|ep| unsafe {
        let _ = ep.SetMasterVolumeLevelScalar(v.clamp(0.0, 1.0), std::ptr::null());
    });
}

fn toggle_mute(m: bool) {
    with_endpoint(|ep| unsafe {
        let _ = ep.SetMute(m, std::ptr::null());
    });
}
/// Current playback state of the active Windows media session (SMTC).
/// Returns None when no media session is available.
fn read_playing() -> Option<bool> {
    unsafe {
        let op = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().ok()?;
        let mgr = op.get().ok()?;
        let session = mgr.GetCurrentSession().ok()?;
        let info = session.GetPlaybackInfo().ok()?;
        let status = info.PlaybackStatus().ok()?;
        Some(status == windows::Media::Control::GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
    }
}
// ---------- device discovery ----------

fn clean_desc(raw: &str) -> String {
    let s = raw.trim();
    if s.is_empty() || s.starts_with('@') && !s.contains(';') {
        return String::new();
    }
    let candidate = if let Some(idx) = s.rfind(';') { &s[idx + 1..] } else { s };
    let candidate = candidate.trim();
    if candidate.is_empty()
        || candidate.starts_with('@')
        || candidate.contains('%')
        || candidate.contains('\\')
        || candidate.contains("BThenum")
    {
        return String::new();
    }
    candidate.to_string()
}

fn profile_from_key(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if !lower.starts_with("{0000") {
        return None;
    }
    if lower.contains("0000110b") {
        Some("A2DP")
    } else if lower.contains("0000110c") || lower.contains("0000110e") {
        Some("AVRCP")
    } else if lower.contains("00001124") {
        Some("HID")
    } else if lower.contains("00001105") || lower.contains("00001108") {
        Some("HFP")
    } else if lower.contains("00001101") {
        Some("Serial")
    } else if lower.contains("00001116") {
        Some("PAN")
    } else {
        None
    }
}

fn discover() -> Vec<Device> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let std::result::Result::Ok(root) = hklm.open_subkey("SYSTEM\\CurrentControlSet\\Enum\\BTHENUM") else {
        return Vec::new();
    };
    let mut map: HashMap<String, Device> = HashMap::new();

    // 1) parent DEV_ keys: real user-facing Bluetooth devices
    for key_name in root.enum_keys().filter_map(Result::ok) {
        let upper = key_name.to_ascii_uppercase();
        let Some(hex) = upper.strip_prefix("DEV_") else { continue };
        let hex: String = hex.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        if hex.len() != 12 {
            continue;
        }
        let std::result::Result::Ok(dev) = root.open_subkey(&key_name) else { continue };
        let address: String = hex
            .as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).unwrap_or("00").to_string())
            .collect::<Vec<_>>()
            .join(":");
        let mut name = String::new();
        for raw in ["FriendlyName", "DeviceDesc"] {
            if let std::result::Result::Ok(v) = dev.get_value::<String, _>(raw) {
                let c = clean_desc(&v);
                if !c.is_empty() {
                    name = c;
                    break;
                }
            }
        }
        for child_name in dev.enum_keys().filter_map(Result::ok) {
            if !name.is_empty() {
                break;
            }
            if let std::result::Result::Ok(child) = dev.open_subkey(&child_name) {
                for raw in ["FriendlyName", "DeviceDesc"] {
                    if let std::result::Result::Ok(v) = child.get_value::<String, _>(raw) {
                        let c = clean_desc(&v);
                        if !c.is_empty() {
                            name = c;
                            break;
                        }
                    }
                }
            }
        }
        if name.is_empty() {
            continue;
        }
        map.insert(
            hex,
            Device {
                name,
                address: Some(address),
                profiles: Vec::new(),
            },
        );
    }

    // 2) protocol keys {UUID}_VID&...: attach profile info to the matching device
    for key_name in root.enum_keys().filter_map(Result::ok) {
        let Some(profile) = profile_from_key(&key_name) else { continue };
        let std::result::Result::Ok(dev) = root.open_subkey(&key_name) else { continue };
        let key_upper = key_name.to_ascii_uppercase();
        for child_name in dev.enum_keys().filter_map(Result::ok) {
            let child_upper = child_name.to_ascii_uppercase();
            let mut target: Option<String> = None;
            for (addr_hex, _) in map.iter() {
                if child_upper.contains(addr_hex.as_str()) || key_upper.ends_with(addr_hex.as_str()) {
                    target = Some(addr_hex.clone());
                    break;
                }
            }
            if let Some(addr_hex) = target {
                if let Some(entry) = map.get_mut(&addr_hex) {
                    let p = profile.to_string();
                    if !entry.profiles.contains(&p) {
                        entry.profiles.push(p);
                    }
                }
            }
        }
    }

    let mut devices: Vec<Device> = map
        .into_values()
        .filter(|d| !d.profiles.is_empty())
        .collect();
    devices.sort_by(|a, b| {
        let a2dp = |d: &Device| d.profiles.iter().any(|p| p == "A2DP");
        a2dp(b)
            .cmp(&a2dp(a))
            .then_with(|| a.name.cmp(&b.name))
    });
    devices
}
/// Opens a Windows Settings page directly through the shell (no console window).
fn open_settings(page: &str) {
    let wide: Vec<u16> = page.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            windows::core::PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE: &str = "BluetoothIsland";

/// Whether the app is registered to start with Windows (HKCU Run key).
fn autostart_enabled() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(RUN_KEY)
        .and_then(|k| k.get_value::<String, _>(RUN_VALUE))
        .is_ok()
}

/// Adds or removes the HKCU Run entry pointing at this executable.
fn set_autostart(enable: bool) {
    let std::result::Result::Ok(key) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE | KEY_SET_VALUE)
    else {
        return;
    };
    if enable {
        if let std::result::Result::Ok(exe) = std::env::current_exe() {
            let cmd = format!("\"{}\"", exe.display());
            let _ = key.set_value(RUN_VALUE, &cmd);
        }
    } else {
        let _ = key.delete_value(RUN_VALUE);
    }
}

// ---------- media keys ----------

fn send_key(key: u16) {
    unsafe {
        let _ = keybd_event(key as u8, 0, KEYBD_EVENT_FLAGS(0), 0);
        let _ = keybd_event(key as u8, 0, KEYBD_EVENT_FLAGS(2), 0);
    }
}

// ---------- layout ----------

fn expanded_hits() -> Vec<(i32, (f32, f32, f32, f32))> {
    let w = W_EXPANDED;
    let card_x = 16.0;
    let card_w = w - 32.0;
    let total = 38.0 + 14.0 + 46.0 + 14.0 + 38.0;
    let x1 = card_x + (card_w - total) / 2.0;
    let x2 = x1 + 38.0 + 14.0;
    let x3 = x2 + 46.0 + 14.0;
    let cy = 114.0;
    vec![
        (HIT_PREV, (x1 - 5.0, cy - 23.0, 48.0, 46.0)),
        (HIT_PLAY, (x2 - 5.0, cy - 27.0, 56.0, 54.0)),
        (HIT_NEXT, (x3 - 5.0, cy - 23.0, 48.0, 46.0)),
        (HIT_MUTE, (24.0, 140.0, 34.0, 32.0)),
        (HIT_TRACK, (56.0, 140.0, 232.0, 32.0)),
        (HIT_SOUND, (16.0, 350.0, 72.0, 34.0)),
        (HIT_BT, (96.0, 350.0, 94.0, 34.0)),
        (HIT_REFRESH, (198.0, 350.0, 80.0, 34.0)),
        (HIT_EXIT, (w - 16.0 - 58.0, 350.0, 58.0, 34.0)),
        (HIT_AUTOSTART, (16.0, 392.0, w - 32.0, 30.0)),
        (HIT_HIDE, (w - 82.0, 10.0, 34.0, 40.0)),
        (HIT_CLOSE, (w - 48.0, 10.0, 40.0, 40.0)),
    ]
}

fn hit_test(dx: f32, dy: f32) -> i32 {
    for (id, (x, y, w, h)) in expanded_hits() {
        if dx >= x && dx <= x + w && dy >= y && dy <= y + h {
            return id;
        }
    }
    -1
}
// ---------- drawing ----------

const F_OK: Status = Status(0);

unsafe fn rr_path(x: f32, y: f32, w: f32, h: f32, r: [f32; 4]) -> *mut GpPath {
    let mut p = std::ptr::null_mut();
    if GdipCreatePath(FillModeAlternate, &mut p) != F_OK {
        return p;
    }
    let [tl, tr, br, bl] = [r[0].min(w / 2.0).min(h / 2.0), r[1].min(w / 2.0).min(h / 2.0), r[2].min(w / 2.0).min(h / 2.0), r[3].min(w / 2.0).min(h / 2.0)];
    let mut cx: f32;
    let mut cy: f32;
    if tl > 0.0 {
        GdipAddPathArc(p, x, y, tl * 2.0, tl * 2.0, 180.0, 90.0);
    } else {
        GdipAddPathLine(p, x, y, x, y);
    }
    cx = x + w - tr;
    cy = y;
    GdipAddPathLine(p, x + tl, y, cx, cy);
    if tr > 0.0 {
        GdipAddPathArc(p, x + w - tr * 2.0, y, tr * 2.0, tr * 2.0, 270.0, 90.0);
    }
    cx = x + w;
    cy = y + h - br;
    GdipAddPathLine(p, x + w, y + tr, cx, cy);
    if br > 0.0 {
        GdipAddPathArc(p, x + w - br * 2.0, y + h - br * 2.0, br * 2.0, br * 2.0, 0.0, 90.0);
    }
    cx = x + bl;
    cy = y + h;
    GdipAddPathLine(p, x + w - br, y + h, cx, cy);
    if bl > 0.0 {
        GdipAddPathArc(p, x, y + h - bl * 2.0, bl * 2.0, bl * 2.0, 90.0, 90.0);
    }
    GdipClosePathFigure(p);
    p
}

unsafe fn fill_path(g: *mut GpGraphics, path: *mut GpPath, color: u32) {
    if path.is_null() { return; }
    let mut b: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut b) == F_OK {
        GdipFillPath(g, b as *mut GpBrush, path);
        GdipDeleteBrush(b as *mut GpBrush);
    }
}

unsafe fn fill_rr(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: [f32; 4], color: u32) {
    if w <= 0.0 || h <= 0.0 { return; }
    let p = rr_path(x, y, w, h, r);
    fill_path(g, p, color);
    if !p.is_null() { GdipDeletePath(p); }
}

unsafe fn stroke_rr(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: [f32; 4], color: u32, width: f32) {
    let p = rr_path(x, y, w, h, r);
    if p.is_null() { return; }
    let mut pen: *mut GpPen = std::ptr::null_mut();
    if GdipCreatePen1(color, width, UnitPixel, &mut pen) == F_OK {
        GdipDrawPath(g, pen, p);
        GdipDeletePen(pen);
    }
    GdipDeletePath(p);
}

unsafe fn fill_ellipse(g: *mut GpGraphics, cx: f32, cy: f32, rx: f32, ry: f32, color: u32) {
    let mut b: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut b) == F_OK {
        GdipFillEllipse(g, b as *mut GpBrush, cx - rx, cy - ry, rx * 2.0, ry * 2.0);
        GdipDeleteBrush(b as *mut GpBrush);
    }
}

unsafe fn fill_rr_gradient(g: *mut GpGraphics, x: f32, y: f32, w: f32, h: f32, r: [f32; 4], c1: u32, c2: u32, vertical: bool) {
    if w <= 0.0 || h <= 0.0 { return; }
    let p = rr_path(x, y, w, h, r);
    if p.is_null() { return; }
    let p1 = PointF { X: x, Y: y };
    let p2 = if vertical { PointF { X: x, Y: y + h } } else { PointF { X: x + w, Y: y } };
    let mut b: *mut GpLineGradient = std::ptr::null_mut();
    if GdipCreateLineBrush(&p1, &p2, c1, c2, WrapMode(0), &mut b) == F_OK {
        GdipFillPath(g, b as *mut GpBrush, p);
        GdipDeleteBrush(b as *mut GpBrush);
    }
    GdipDeletePath(p);
}

unsafe fn draw_text(g: *mut GpGraphics, text: &str, x: f32, y: f32, w: f32, h: f32, size: f32, bold: bool, color: u32, align: StringAlignment) {
    if text.is_empty() || w <= 1.0 { return; }
    let (font, fmt) = FONTS.with(|f| {
        let mut f = f.borrow_mut();
        let font = f.font(size, bold, false);
        let fmt = match align.0 {
            1 => f.fmt_center,
            2 => f.fmt_far,
            _ => f.fmt_near,
        };
        (font, fmt)
    });
    if font.is_null() { return; }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let rect = RectF { X: x, Y: y, Width: w, Height: h };
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) != F_OK { return; }
    GdipDrawString(g, windows::core::PCWSTR(wide.as_ptr()), wide.len() as i32, font, &rect, fmt, brush as *const GpBrush);
    GdipDeleteBrush(brush as *mut GpBrush);
}

unsafe fn draw_icon(g: *mut GpGraphics, glyph: u32, cx: f32, cy: f32, size: f32, color: u32) {
    let ch = char::from_u32(glyph).unwrap_or(' ');
    let mut buf = [0u16; 2];
    let s = ch.encode_utf16(&mut buf);
    let (font, fmt) = FONTS.with(|f| {
        let mut f = f.borrow_mut();
        (f.font(size, false, true), f.fmt_center)
    });
    if font.is_null() { return; }
    let rect = RectF { X: cx - 20.0, Y: cy - 20.0, Width: 40.0, Height: 40.0 };
    let mut brush: *mut GpSolidFill = std::ptr::null_mut();
    if GdipCreateSolidFill(color, &mut brush) != F_OK { return; }
    GdipDrawString(g, windows::core::PCWSTR(s.as_ptr()), s.len() as i32, font, &rect, fmt, brush as *const GpBrush);
    GdipDeleteBrush(brush as *mut GpBrush);
}

unsafe fn measure(g: *mut GpGraphics, text: &str, size: f32, bold: bool, icons: bool) -> f32 {
    let (font, fmt) = FONTS.with(|f| {
        let mut f = f.borrow_mut();
        (f.font(size, bold, icons), f.fmt_measure)
    });
    if font.is_null() { return 0.0; }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let layout = RectF { X: 0.0, Y: 0.0, Width: 600.0, Height: 200.0 };
    let mut box_ = RectF::default();
    if GdipMeasureString(g, windows::core::PCWSTR(wide.as_ptr()), wide.len() as i32, font, &layout, fmt, &mut box_, std::ptr::null_mut(), std::ptr::null_mut()) == F_OK {
        box_.Width
    } else {
        text.len() as f32 * size * 0.55
    }
}

// ---------- theme ----------

/// Colour palette derived from the Windows light/dark setting and accent colour.
#[derive(Clone, Copy)]
struct Palette {
    panel: u32,
    panel_top: u32,
    card: u32,
    card2: u32,
    card3: u32,
    text: u32,
    text2: u32,
    text_soft: u32,
    muted: u32,
    dim: u32,
    accent: u32,
    accent2: u32,
    on_accent: u32,
    green: u32,
    red: u32,
    border: u32,
    knob: u32,
    knob_dim: u32,
}

/// True when Windows is set to the light app theme.
fn theme_light() -> bool {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize")
        .and_then(|k| k.get_value::<u32, _>("AppsUseLightTheme"))
        .map(|v| v != 0)
        .unwrap_or(false)
}

/// Windows accent colour (stored as 0xAABBGGRR in the DWM key).
fn theme_accent() -> Option<u32> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\DWM")
        .ok()?;
    let v: u32 = key.get_value("AccentColor").ok()?;
    if (v >> 24) == 0 {
        return None;
    }
    let r = v & 0xFF;
    let g = (v >> 8) & 0xFF;
    let b = (v >> 16) & 0xFF;
    Some(0xFF00_0000 | (r << 16) | (g << 8) | b)
}

/// Blends a colour towards white (t = 0..1).
fn lighten(c: u32, t: f32) -> u32 {
    let mix = |ch: u32| -> u32 {
        let v = ch as f32 + (255.0 - ch as f32) * t;
        v.round().clamp(0.0, 255.0) as u32
    };
    let r = mix((c >> 16) & 0xFF);
    let g = mix((c >> 8) & 0xFF);
    let b = mix(c & 0xFF);
    0xFF00_0000 | (r << 16) | (g << 8) | b
}

fn palette() -> Palette {
    let accent = theme_accent().unwrap_or(0xFF4C8DFF);
    if theme_light() {
        Palette {
            panel: 0xFFF2F2F6,
            panel_top: 0xFFFCFCFE,
            card: 0xFFFFFFFF,
            card2: 0xFFE8E8EE,
            card3: 0xFFD6D6E0,
            text: 0xFF141418,
            text2: 0xFF3C3C45,
            text_soft: 0xFF26262D,
            muted: 0xFF6B6B76,
            dim: 0xFF8A8A96,
            accent,
            accent2: lighten(accent, 0.22),
            on_accent: 0xFFFFFFFF,
            green: 0xFF1DA83C,
            red: 0xFFD93036,
            border: 0x22000000,
            knob: 0xFFFFFFFF,
            knob_dim: 0xFF9A9AA6,
        }
    } else {
        Palette {
            panel: 0xFF0A0A0C,
            panel_top: 0xFF101014,
            card: 0xFF17171A,
            card2: 0xFF232327,
            card3: 0xFF2E2E33,
            text: 0xFFF5F5F7,
            text2: 0xFFD1D1D6,
            text_soft: 0xFFE4E4E9,
            muted: 0xFF8E8E93,
            dim: 0xFF636366,
            accent,
            accent2: lighten(accent, 0.30),
            on_accent: 0xFF0A0A0C,
            green: 0xFF32D74B,
            red: 0xFFFF5A5F,
            border: 0x1FFFFFFF,
            knob: 0xFFFFFFFF,
            knob_dim: 0xFFA1A1A6,
        }
    }
}
unsafe fn paint(g: *mut GpGraphics, st: &State, w: f32, h: f32) {
    let pal = palette();
    let e = smooth(st.anim);

    // panel: flush with the top edge, rounded bottom corners (phone-notch silhouette)
    let radius = 26.0;
    let shape = rr_path(0.0, 0.0, w, h, [0.0, 0.0, radius, radius]);
    if !shape.is_null() {
        let p1 = PointF { X: 0.0, Y: 0.0 };
        let p2 = PointF { X: 0.0, Y: h };
        let mut b: *mut GpLineGradient = std::ptr::null_mut();
        if GdipCreateLineBrush(&p1, &p2, pal.panel_top, pal.panel, WrapMode(0), &mut b) == F_OK {
            GdipFillPath(g, b as *mut GpBrush, shape);
            GdipDeleteBrush(b as *mut GpBrush);
        } else {
            fill_path(g, shape, pal.panel);
        }
    }
    let comp_alpha = (1.0 - e * 1.5).clamp(0.0, 1.0);
    let exp_alpha = ((e - 0.35) / 0.65).clamp(0.0, 1.0);
    if comp_alpha > 0.01 {
        paint_compact(g, st, w, h, comp_alpha);
    }
    if exp_alpha > 0.01 {
        paint_expanded(g, st, w, h, exp_alpha);
    }
    if !shape.is_null() {
        let mut pen: *mut GpPen = std::ptr::null_mut();
        if GdipCreatePen1(pal.border, 1.0, UnitPixel, &mut pen) == F_OK {
            GdipDrawPath(g, pen, shape);
            GdipDeletePen(pen);
        }
        GdipDeletePath(shape);
    }
}

unsafe fn paint_compact(g: *mut GpGraphics, _st: &State, w: f32, h: f32, alpha: f32) {
    let pal = palette();
    // Tiny capsule: just a live status dot, no icon or text.
    let connected = _st.connected();
    let cx = w / 2.0;
    let cy = h / 2.0;
    let dot_r = 2.1;
    if connected {
        fill_ellipse(g, cx, cy, dot_r + 1.3, dot_r + 1.3, color_with_alpha(0x3332D74B, alpha));
        fill_ellipse(g, cx, cy, dot_r, dot_r, color_with_alpha(pal.green, alpha));
    } else {
        fill_ellipse(g, cx, cy, dot_r - 0.4, dot_r - 0.4, color_with_alpha(pal.dim, alpha));
    }
}
unsafe fn paint_expanded(g: *mut GpGraphics, st: &State, w: f32, _h: f32, alpha: f32) {
    let pal = palette();
    let w = w.max(W_EXPANDED);
    let a = |c: u32| color_with_alpha(c, alpha);
    let hover = st.hover_item;
    let connected = st.connected();
    let is_speaker = st
        .current()
        .map(|d| d.profiles.iter().any(|p| p == "A2DP"))
        .unwrap_or(false);
    let name = st.current().map(|d| d.name.as_str()).unwrap_or("No Bluetooth device");
    let subtitle = if !connected {
        "No Bluetooth audio device connected".to_string()
    } else if is_speaker {
        "Connected  ·  Bluetooth audio".to_string()
    } else {
        format!("Connected  ·  {}", st.current().map(|d| d.profiles.join(" / ")).unwrap_or_default())
    };

    // ---------- header ----------
    fill_rr(g, 16.0, 12.0, 40.0, 40.0, [12.0; 4], a(pal.card2));
    draw_icon(g, 0xE702, 36.0, 31.5, 20.0, a(if connected { pal.accent } else { pal.muted }));
    draw_text(g, name, 68.0, 8.0, w - 68.0 - 58.0, 26.0, 19.5, true, a(pal.text), StringAlignmentNear);
    draw_text(g, &subtitle, 68.0, 35.0, w - 68.0 - 58.0, 18.0, 12.5, false, a(pal.muted), StringAlignmentNear);

    fill_rr(g, w - 82.0, 16.0, 30.0, 30.0, [15.0; 4], a(if hover == HIT_HIDE { pal.card3 } else { pal.card }));
    draw_icon(g, 0xE921, w - 67.0, 31.0, 11.0, a(if hover == HIT_HIDE { pal.text } else { pal.muted }));

    fill_rr(g, w - 46.0, 16.0, 30.0, 30.0, [15.0; 4], a(if hover == HIT_CLOSE { pal.card3 } else { pal.card }));
    draw_icon(g, 0xE711, w - 31.0, 31.0, 12.0, a(if hover == HIT_CLOSE { pal.text } else { pal.muted }));

    // ---------- playback ----------
    draw_text(g, "PLAYBACK", 16.0, 60.0, 120.0, 14.0, 10.0, true, a(pal.muted), StringAlignmentNear);
    let card_x = 16.0;
    let card_w = w - 32.0;
    fill_rr(g, card_x, 80.0, card_w, 98.0, [20.0; 4], a(pal.card));

    let cy = 114.0;
    let total = 38.0 + 14.0 + 46.0 + 14.0 + 38.0;
    let x1 = card_x + (card_w - total) / 2.0;
    let x2 = x1 + 38.0 + 14.0;
    let x3 = x2 + 46.0 + 14.0;

    // previous / next
    fill_ellipse(g, x1 + 19.0, cy, 19.0, 19.0, a(if hover == HIT_PREV { pal.card3 } else { pal.card2 }));
    draw_icon(g, 0xE892, x1 + 19.0, cy - 0.5, 13.0, a(if hover == HIT_PREV { pal.text } else { pal.text2 }));
    fill_ellipse(g, x3 + 19.0, cy, 19.0, 19.0, a(if hover == HIT_NEXT { pal.card3 } else { pal.card2 }));
    draw_icon(g, 0xE893, x3 + 19.0, cy - 0.5, 13.0, a(if hover == HIT_NEXT { pal.text } else { pal.text2 }));

    // play
    let play_cx = x2 + 23.0;
    fill_ellipse(g, play_cx, cy, 23.0, 23.0, a(if hover == HIT_PLAY { pal.accent2 } else { pal.accent }));
    let (play_glyph, play_dx, play_size) = if st.playing { (0xE769, 0.0, 13.0) } else { (0xE768, 1.5, 14.5) };
    draw_icon(g, play_glyph, play_cx + play_dx, cy - 0.5, play_size, a(pal.on_accent));

    // volume row
    let muted = st.muted;
    let vol_icon_color = if muted { pal.dim } else if hover == HIT_MUTE { pal.text } else { pal.muted };
    draw_icon(g, if muted { 0xE74F } else { 0xE767 }, 42.0, 156.0, 15.0, a(vol_icon_color));

    let track_x = 60.0;
    let track_w = 218.0;
    let track_y = 152.0;
    let track_h = 8.0;
    fill_rr(g, track_x, track_y, track_w, track_h, [4.0; 4], a(pal.card2));
    let v = if st.audio_ok { st.volume } else { 0.0 };
    let fill_w = track_w * v;
    if fill_w > 0.5 {
        fill_rr_gradient(
            g,
            track_x,
            track_y,
            fill_w.max(track_h),
            track_h,
            [4.0; 4],
            a(if muted { pal.dim } else { pal.accent }),
            a(if muted { pal.muted } else { pal.accent2 }),
            false,
        );
    }
    let knob_x = track_x + fill_w;
    fill_ellipse(g, knob_x, track_y + track_h / 2.0, 7.0, 7.0, a(if muted { pal.knob_dim } else { pal.knob }));

    let pct = format!("{}%", (v * 100.0).round() as i32);
    draw_text(g, &pct, track_x + track_w + 10.0, 144.0, 44.0, 24.0, 13.0, true, a(pal.text), StringAlignmentFar);

    // ---------- device card ----------
    fill_rr(g, card_x, 186.0, card_w, 90.0, [20.0; 4], a(pal.card));
    let col1 = 36.0;
    let col2 = 196.0;
    let val_w = col2 - col1 - 10.0;
    let right_w = w - 36.0 - col2;
    draw_text(g, "ADDRESS", col1, 196.0, val_w, 12.0, 9.5, true, a(pal.muted), StringAlignmentNear);
    let address = st.current().and_then(|d| d.address.clone()).unwrap_or_else(|| "—".to_string());
    draw_text(g, &address, col1, 208.0, val_w, 18.0, 13.0, true, a(pal.text), StringAlignmentNear);
    draw_text(g, "PROFILES", col2, 196.0, right_w, 12.0, 9.5, true, a(pal.muted), StringAlignmentNear);
    let profiles = st.current().map(|d| d.profiles.join(" · ")).unwrap_or_else(|| "—".to_string());
    draw_text(g, &profiles, col2, 208.0, right_w, 18.0, 13.0, true, a(pal.text), StringAlignmentNear);

    draw_text(g, "STATUS", col1, 235.0, val_w, 12.0, 9.5, true, a(pal.muted), StringAlignmentNear);
    draw_text(g, if connected { "Connected" } else { "Waiting" }, col1, 247.0, val_w, 18.0, 13.0, true, a(if connected { pal.text } else { pal.muted }), StringAlignmentNear);
    draw_text(g, "OUTPUT", col2, 235.0, right_w, 12.0, 9.5, true, a(pal.muted), StringAlignmentNear);
    let output = if !st.audio_ok { "No audio endpoint" } else if st.muted { "Muted" } else { "System audio" };
    draw_text(g, output, col2, 247.0, right_w, 18.0, 13.0, true, a(pal.text), StringAlignmentNear);

    // ---------- product / device details strip ----------
    fill_rr(g, card_x, 284.0, card_w, 56.0, [18.0; 4], a(pal.card));
    let inner = card_w - 32.0;
    // Device-specific details only for the GREATNICE GTS-1468; any other
    // paired device gets a generic card instead of wrong specs.
    let is_gts = is_speaker && st.is_gts();
    let (overline, line1, line2): (&str, String, String) = if !connected {
        ("DEVICE DETAILS", "Pair a Bluetooth device to get started".to_string(), String::new())
    } else if is_gts {
        (
            "GREATNICE GTS-1468  ·  PRODUCT DETAILS",
            "BT 5.0  ·  5W  ·  2″ driver  ·  10m range".to_string(),
            "RGB LED  ·  800mAh  ·  TF card ≤ 32GB".to_string(),
        )
    } else {
        let detail = if is_speaker {
            "Media keys and system volume available"
        } else {
            "Paired Bluetooth device"
        };
        ("DEVICE DETAILS", name.to_string(), detail.to_string())
    };
    draw_text(g, overline, 32.0, 289.0, inner, 13.0, 9.5, true, a(pal.muted), StringAlignmentNear);
    draw_text(g, &line1, 32.0, 302.0, inner, 16.0, 11.5, true, a(pal.text2), StringAlignmentNear);
    if !line2.is_empty() {
        draw_text(g, &line2, 32.0, 318.0, inner, 16.0, 11.5, true, a(pal.text2), StringAlignmentNear);
    }

    // ---------- footer ----------
    let chips: [(i32, f32, f32, &str); 4] = [
        (HIT_SOUND, 16.0, 72.0, "Sound"),
        (HIT_BT, 96.0, 94.0, "Bluetooth"),
        (HIT_REFRESH, 198.0, 80.0, "Refresh"),
        (HIT_EXIT, w - 16.0 - 58.0, 58.0, "Exit"),
    ];
    for (id, x, cw, label) in chips {
        let active = hover == id;
        fill_rr(g, x, 350.0, cw, 34.0, [17.0; 4], a(if active { pal.card3 } else { pal.card }));
        let color = if id == HIT_EXIT && active { pal.red } else if active { pal.text } else { pal.text2 };
        draw_text(g, label, x, 350.0, cw, 34.0, 12.5, true, a(color), StringAlignmentCenter);
    }

    // ---------- start with Windows toggle ----------
    let autostart_on = st.autostart;
    fill_rr(
        g,
        card_x,
        392.0,
        card_w,
        30.0,
        [15.0; 4],
        a(if hover == HIT_AUTOSTART { pal.card3 } else { pal.card }),
    );
    draw_icon(
        g,
        0xE7E8,
        33.0,
        407.0,
        12.5,
        a(if autostart_on { pal.accent } else { pal.muted }),
    );
    draw_text(
        g,
        "Start with Windows",
        48.0,
        392.0,
        card_w - 96.0,
        30.0,
        12.5,
        true,
        a(pal.text_soft),
        StringAlignmentNear,
    );
    let sw = 38.0;
    let sh = 20.0;
    let sx = card_x + card_w - sw - 10.0;
    let sy = 397.0;
    fill_rr(
        g,
        sx,
        sy,
        sw,
        sh,
        [10.0; 4],
        a(if autostart_on { pal.accent } else { pal.card3 }),
    );
    let knob_x = if autostart_on { sx + sw - 10.0 } else { sx + 10.0 };
    fill_ellipse(g, knob_x, sy + sh / 2.0, 7.5, 7.5, a(pal.knob));
}
// ---------- layered surface ----------

struct Layer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut c_void,
    w: i32,
    h: i32,
}

impl Layer {
    unsafe fn new(w: i32, h: i32) -> Option<Layer> {
        let dc = CreateCompatibleDC(HDC::default());
        if dc.0.is_null() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bmp = match CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
            std::result::Result::Ok(b) => b,
            Err(_) => {
                let _ = DeleteDC(dc);
                return None;
            }
        };
        let old = SelectObject(dc, bmp);
        Some(Layer { dc, bmp, old, bits, w, h })
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            let _ = SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp);
            let _ = DeleteDC(self.dc);
        }
    }
}

fn dpi_scale() -> f32 {
    unsafe { (GetDpiForSystem() as f32 / 96.0).clamp(1.0, 4.0) }
}

fn work_area() -> RECT {
    let mut rc = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut RECT as *mut c_void),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    if rc.right <= rc.left || rc.bottom <= rc.top {
        rc = RECT {
            left: 0,
            top: 0,
            right: unsafe { GetSystemMetrics(SYSTEM_METRICS_INDEX(0)) },
            bottom: unsafe { GetSystemMetrics(SYSTEM_METRICS_INDEX(1)) },
        };
    }
    rc
}

/// Global UI scale = DPI scale x responsive zoom.
/// The notch fills the same share of the screen on small / low-resolution
/// displays (e.g. 1366x768) and stays at 100% on 1080p and larger screens.
fn scale() -> f32 {
    let dpi = dpi_scale();
    let rc = work_area();
    let logical_w = rc.right - rc.left;
    let logical_h = rc.bottom - rc.top;
    let fx = logical_w as f32 / (1700.0 * dpi);
    let fy = logical_h as f32 / (1040.0 * dpi);
    let zoom = fx.min(fy).clamp(0.78, 1.0);
    dpi * zoom
}

fn render(hwnd: HWND) {
    STATE.with(|slot| {
        let slot = slot.borrow();
        let Some(st) = slot.as_ref() else { return };
        let s = scale();
        let e = smooth(st.anim);
        let w_design = lerp(W_COMPACT, W_EXPANDED, e);
        let h_design = lerp(H_COMPACT, H_EXPANDED, e);
        let pw = (w_design * s).round().max(1.0) as i32;
        let ph = (h_design * s).round().max(1.0) as i32;

        SURF.with(|surf| {
            let mut surf = surf.borrow_mut();
            if surf.as_ref().map(|l| l.w != pw || l.h != ph).unwrap_or(true) {
                *surf = unsafe { Layer::new(pw, ph) };
            }
            let Some(layer) = surf.as_ref() else { return };
            unsafe {
                // clear to fully transparent
                std::ptr::write_bytes(layer.bits as *mut u8, 0, (pw * ph * 4) as usize);

                let mut g: *mut GpGraphics = std::ptr::null_mut();
                if GdipCreateFromHDC(layer.dc, &mut g) != F_OK {
                    return;
                }
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
                GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
                GdipScaleWorldTransform(g, s, s, MatrixOrderPrepend);

                paint(g, st, w_design, h_design);
                GdipDeleteGraphics(g);

                let wa = work_area();
                let pt_dst = POINT { x: wa.left + ((wa.right - wa.left) - pw) / 2, y: wa.top };
                let size = SIZE { cx: pw, cy: ph };
                let pt_src = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let _ = UpdateLayeredWindow(
                    hwnd,
                    HDC::default(),
                    Some(&pt_dst),
                    Some(&size),
                    layer.dc,
                    Some(&pt_src),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
            }
        });
    });
}

// ---------- tray ----------

unsafe fn add_tray_icon(hwnd: HWND) {
    let module = GetModuleHandleW(None).unwrap_or_default();
    let instance = HINSTANCE::from(module);
    let icon = LoadIconW(instance, windows::core::PCWSTR(1 as *const u16))
        .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        .unwrap_or_default();
    let mut tip = [0u16; 128];
    for (i, c) in "Bluetooth Island".encode_utf16().take(127).enumerate() {
        tip[i] = c;
    }
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        szTip: tip,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_ADD, &data);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &data);
}

unsafe fn show_balloon(hwnd: HWND, title: &str, msg: &str) {
    let mut data: NOTIFYICONDATAW = std::mem::zeroed();
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd;
    data.uID = 1;
    data.uFlags = NIF_INFO;
    data.dwInfoFlags = NIIF_INFO;
    for (i, c) in title.encode_utf16().take(data.szInfoTitle.len() - 1).enumerate() {
        data.szInfoTitle[i] = c;
    }
    for (i, c) in msg.encode_utf16().take(data.szInfo.len() - 1).enumerate() {
        data.szInfo[i] = c;
    }
    let _ = Shell_NotifyIconW(NIM_MODIFY, &data);
}

unsafe fn hide_to_tray(hwnd: HWND) {
    STATE.with(|slot| {
        if let Some(st) = slot.borrow_mut().as_mut() {
            st.visible = false;
            st.target = 0.0;
            st.anim = 0.0;
            st.hover_item = -1;
            st.dragging_volume = false;
            st.leave_since = None;
        }
    });
    let _ = KillTimer(hwnd, TIMER_ANIM);
    let _ = ShowWindow(hwnd, SW_HIDE);
    show_balloon(
        hwnd,
        "Bluetooth Island",
        "Still running in the notification area. Click the tray icon to open it again.",
    );
}
// ---------- helpers ----------

fn point_in(pt: POINT, rc: RECT) -> bool {
    pt.x >= rc.left && pt.x <= rc.right && pt.y >= rc.top && pt.y <= rc.bottom
}

fn cursor_pos() -> POINT {
    let mut pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut pt);
    }
    pt
}

fn cursor_design(hwnd: HWND) -> Option<(f32, f32)> {
    let mut rc = RECT::default();
    unsafe {
        let _ = GetWindowRect(hwnd, &mut rc);
    }
    let pt = cursor_pos();
    if !point_in(pt, rc) {
        return None;
    }
    let s = scale();
    Some(((pt.x - rc.left) as f32 / s, (pt.y - rc.top) as f32 / s))
}

// ---------- window procedure ----------

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            add_tray_icon(hwnd);
            let _ = SetTimer(hwnd, TIMER_POLL, 150, None);
            LRESULT(0)
        }
        WM_TRAY => {
            let event = (lparam.0 & 0xffff) as u32;
            match event {
                WM_LBUTTONUP => STATE.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        st.visible = !st.visible;
                        let _ = ShowWindow(hwnd, if st.visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                    }
                }),
                WM_RBUTTONUP => {
                    let menu = CreatePopupMenu().unwrap_or_default();
                    let _ = AppendMenuW(menu, MF_STRING, IDM_TOGGLE, w!("Show / Hide Island"));
                    let auto_flags = if autostart_enabled() { MF_STRING | MF_CHECKED } else { MF_STRING };
                    let _ = AppendMenuW(menu, auto_flags, IDM_AUTOSTART, w!("Start with Windows"));
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, w!(""));
                    let _ = AppendMenuW(menu, MF_STRING, IDM_EXIT, w!("Exit"));
                    let mut pt = POINT::default();
                    let _ = GetCursorPos(&mut pt);
                    let _ = SetForegroundWindow(hwnd);
                    let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, 0, hwnd, None);
                    let _ = DestroyMenu(menu);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 {
                IDM_TOGGLE => STATE.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        st.visible = !st.visible;
                        let _ = ShowWindow(hwnd, if st.visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                    }
                }),
                IDM_AUTOSTART => {
                    let now = autostart_enabled();
                    set_autostart(!now);
                    let on = autostart_enabled();
                    STATE.with(|slot| {
                        if let Some(st) = slot.borrow_mut().as_mut() {
                            st.autostart = on;
                        }
                    });
                    render(hwnd);
                }
                IDM_EXIT => {
                    remove_tray_icon(hwnd);
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_TIMER => {
            match wparam.0 {
                TIMER_POLL => {
                    let mut need_render = false;

                    // Bluetooth link watchdog: the island is only on screen while
                    // a Bluetooth device is actually connected.
                    let (linked_now, linked_before) = STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        let Some(st) = slot.as_mut() else { return (true, true) };
                        if st.ticks % 8 != 1 {
                            return (st.bt_linked, st.bt_linked);
                        }
                        let now = bt_connected();
                        let before = st.bt_linked;
                        if now != before {
                            st.bt_linked = now;
                            need_render = true;
                            if !now {
                                st.anim = 0.0;
                                st.target = 0.0;
                                st.hover_item = -1;
                                st.dragging_volume = false;
                                st.leave_since = None;
                            }
                        }
                        (now, before)
                    });
                    if linked_now != linked_before {
                        if linked_now {
                            let show = STATE.with(|slot| {
                                slot.borrow().as_ref().map(|st| st.visible).unwrap_or(false)
                            });
                            if show {
                                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            }
                        } else {
                            let _ = ShowWindow(hwnd, SW_HIDE);
                        }
                    }

                    let pt = cursor_pos();
                    let mut rc = RECT::default();
                    let _ = GetWindowRect(hwnd, &mut rc);
                    let shown = IsWindowVisible(hwnd).as_bool();
                    let inside_now = shown && point_in(pt, rc);
                    let d = if shown { cursor_design(hwnd) } else { None };
                    let new_hover = match d {
                        Some((x, y)) => hit_test(x, y),
                        None => -1,
                    };
                    let (new_target, start_anim) = STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        let Some(st) = slot.as_mut() else { return (0.0, false) };
                        if st.hover_item != new_hover {
                            st.hover_item = new_hover;
                            need_render = true;
                        }
                        if inside_now {
                            st.leave_since = None;
                            if st.target < 1.0 {
                                st.target = 1.0;
                                return (1.0, true);
                            }
                        } else if st.target > 0.0 {
                            match st.leave_since {
                                Some(t) if t.elapsed() > Duration::from_millis(140) => {
                                    st.target = 0.0;
                                    st.dragging_volume = false;
                                    st.hover_item = -1;
                                    st.leave_since = None;
                                    return (0.0, true);
                                }
                                Some(_) => {}
                                None => st.leave_since = Some(Instant::now()),
                            }
                        }
                        (st.target, false)
                    });
                    let _ = new_target;
                    if start_anim {
                        let _ = SetTimer(hwnd, TIMER_ANIM, 12, None);
                    }

                    // refresh device / audio state
                    let mut changed = false;
                    STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        let Some(st) = slot.as_mut() else { return };
                        st.ticks = st.ticks.wrapping_add(1);
                        if st.ticks % 4 == 0 {
                            // Follow Windows light/dark mode and accent colour live.
                            let light = theme_light();
                            let accent = theme_accent().unwrap_or(0xFF4C8DFF);
                            if st.theme_light != light || st.accent != accent {
                                st.theme_light = light;
                                st.accent = accent;
                                changed = true;
                            }
                        }
                        if st.ticks % 8 == 0 {
                            let devices = discover();
                            if devices.len() != st.devices.len()
                                || devices.iter().zip(st.devices.iter()).any(|(a, b)| a.name != b.name || a.address != b.address || a.profiles != b.profiles)
                            {
                                st.devices = devices;
                                changed = true;
                            }
                        }
                        match read_audio() {
                            Some((v, m)) => {
                                if !st.dragging_volume && (v - st.volume).abs() > 0.004 {
                                    st.volume = v;
                                    changed = true;
                                }
                                if st.muted != m {
                                    st.muted = m;
                                    changed = true;
                                }
                                if !st.audio_ok {
                                    st.audio_ok = true;
                                    changed = true;
                                }
                            }
                            None => {
                                if st.audio_ok {
                                    st.audio_ok = false;
                                    changed = true;
                                }
                            }
                        }
                    });
                    // keep the play/pause button in sync with the real media state
                    STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        let Some(st) = slot.as_mut() else { return };
                        if st.anim <= 0.01 {
                            return;
                        }
                        if st.play_sync > 0 {
                            st.play_sync -= 1;
                            return;
                        }
                        if let Some(p) = read_playing() {
                            if p != st.playing {
                                st.playing = p;
                                need_render = true;
                            }
                        }
                    });
                    if need_render || changed {
                        render(hwnd);
                    }
                }
                TIMER_ANIM => {
                    let mut done = false;
                    STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        let Some(st) = slot.as_mut() else { return };
                        let diff = st.target - st.anim;
                        if diff.abs() < 0.004 {
                            st.anim = st.target;
                            done = true;
                        } else {
                            st.anim += diff * 0.36;
                        }
                    });
                    render(hwnd);
                    if done {
                        let _ = KillTimer(hwnd, TIMER_ANIM);
                    }
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let s = scale();
            let dx = x as f32 / s;
            let _dy = y as f32 / s;
            let mut changed = false;
            STATE.with(|slot| {
                let mut slot = slot.borrow_mut();
                let Some(st) = slot.as_mut() else { return };
                if st.dragging_volume && st.anim > 0.5 {
                    let track_x = 60.0;
                    let track_w = 218.0;
                    let v = ((dx - track_x) / track_w).clamp(0.0, 1.0);
                    if (v - st.volume).abs() > 0.002 {
                        st.volume = v;
                        changed = true;
                    }
                }
            });
            if changed {
                STATE.with(|slot| {
                    if let Some(st) = slot.borrow().as_ref() {
                        let v = st.volume;
                        write_volume(v);
                    }
                });
                render(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xffff) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
            let s = scale();
            let (dx, dy) = (x as f32 / s, y as f32 / s);
            let id = STATE.with(|slot| {
                let mut slot = slot.borrow_mut();
                let Some(st) = slot.as_mut() else { return -1 };
                if st.anim < 0.5 {
                    return -1;
                }
                let id = hit_test(dx, dy);
                if id == HIT_TRACK {
                    st.dragging_volume = true;
                    st.volume = ((dx - 60.0) / 218.0).clamp(0.0, 1.0);
                    return id;
                }
                id
            });
            if id == HIT_TRACK {
                STATE.with(|slot| {
                    if let Some(st) = slot.borrow().as_ref() {
                        let v = st.volume;
                        write_volume(v);
                    }
                });
                render(hwnd);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (dx, dy, was_drag) = {
                let x = (lparam.0 & 0xffff) as i16 as i32;
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as i32;
                let s = scale();
                let mut was_drag = false;
                STATE.with(|slot| {
                    if let Some(st) = slot.borrow_mut().as_mut() {
                        was_drag = st.dragging_volume;
                        st.dragging_volume = false;
                    }
                });
                (x as f32 / s, y as f32 / s, was_drag)
            };
            if was_drag {
                render(hwnd);
                return LRESULT(0);
            }
            let id = hit_test(dx, dy);
            // ignore clicks while compact (hover already expands)
            let expanded_enough = STATE.with(|slot| slot.borrow().as_ref().map(|s| s.anim > 0.5).unwrap_or(false));
            if !expanded_enough {
                return LRESULT(0);
            }
            match id {
                HIT_PREV => send_key(VK_MEDIA_PREV_TRACK.0),
                HIT_PLAY => {
                    send_key(VK_MEDIA_PLAY_PAUSE.0);
                    STATE.with(|slot| {
                        if let Some(st) = slot.borrow_mut().as_mut() {
                            st.playing = !st.playing;
                            st.play_sync = 6;
                        }
                    });
                    render(hwnd);
                }
                HIT_NEXT => send_key(VK_MEDIA_NEXT_TRACK.0),
                HIT_MUTE => {
                    let new_mute = STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        if let Some(st) = slot.as_mut() {
                            st.muted = !st.muted;
                            st.muted
                        } else {
                            false
                        }
                    });
                    toggle_mute(new_mute);
                    render(hwnd);
                }
                HIT_SOUND => open_settings("ms-settings:sound"),
                HIT_BT => open_settings("ms-settings:bluetooth"),
                HIT_REFRESH => {
                    STATE.with(|slot| {
                        if let Some(st) = slot.borrow_mut().as_mut() {
                            st.devices = discover();
                        }
                    });
                    render(hwnd);
                }
                HIT_HIDE => hide_to_tray(hwnd),
                HIT_AUTOSTART => {
                    let now = STATE.with(|slot| {
                        let mut slot = slot.borrow_mut();
                        if let Some(st) = slot.as_mut() {
                            st.autostart = !st.autostart;
                            st.autostart
                        } else {
                            false
                        }
                    });
                    set_autostart(now);
                    let applied = autostart_enabled();
                    STATE.with(|slot| {
                        if let Some(st) = slot.borrow_mut().as_mut() {
                            st.autostart = applied;
                        }
                    });
                    render(hwnd);
                }
                HIT_EXIT | HIT_CLOSE => {
                    remove_tray_icon(hwnd);
                    let _ = DestroyWindow(hwnd);
                }
                _ => {}
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            // let the user drag the notch anywhere from the compact bar
            LRESULT(HTCLIENT as isize)
        }
        WM_DESTROY => {
            remove_tray_icon(hwnd);
            let _ = KillTimer(hwnd, TIMER_ANIM);
            let _ = KillTimer(hwnd, TIMER_POLL);
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let mut token: usize = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        if GdiplusStartup(&mut token, &input, std::ptr::null_mut()) != F_OK {
            return;
        }
        FONTS.with(|f| f.borrow_mut().init());

        let module = GetModuleHandleW(None).unwrap_or_default();
        let instance = HINSTANCE::from(module);
        let class_name = w!("BluetoothIslandGdiplus");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: instance,
            hIcon: LoadIconW(instance, windows::core::PCWSTR(1 as *const u16)).unwrap_or_default(),
            hIconSm: LoadIconW(instance, windows::core::PCWSTR(1 as *const u16)).unwrap_or_default(),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: class_name,
            hbrBackground: HBRUSH::default(),
            ..Default::default()
        };
        if RegisterClassExW(&wc) == 0 {
            return;
        }

        let s = scale();
        let pw = (W_COMPACT * s).round() as i32;
        let ph = (H_COMPACT * s).round() as i32;
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED,
            class_name,
            w!("Bluetooth Island"),
            WS_POPUP,
            { let wa = work_area(); wa.left + ((wa.right - wa.left) - pw) / 2 },
            { work_area().top },
            pw,
            ph,
            None,
            None,
            instance,
            None,
        ) {
            std::result::Result::Ok(h) => h,
            Err(_) => return,
        };

        let (volume, muted) = read_audio().map(|(v, m)| (v, m)).unwrap_or((0.5, false));
        STATE.with(|slot| {
            *slot.borrow_mut() = Some(State {
                anim: 0.0,
                target: 0.0,
                hover_item: -1,
                dragging_volume: false,
                devices: discover(),
                volume,
                muted,
                audio_ok: read_audio().is_some(),
                ticks: 0,
                leave_since: None,
                visible: true,
                bt_linked: bt_connected(),
                autostart: autostart_enabled(),
                theme_light: theme_light(),
                accent: theme_accent().unwrap_or(0xFF4C8DFF),
                playing: read_playing().unwrap_or(false),
                play_sync: 0,
            });
        });

        // Only show the island if a Bluetooth device is connected right now.
        let linked = STATE.with(|slot| slot.borrow().as_ref().map(|st| st.bt_linked).unwrap_or(false));
        if linked {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        render(hwnd);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = GdipDeleteFontFamily(FONTS.with(|f| f.borrow().ui));
        let _ = GdipDeleteFontFamily(FONTS.with(|f| f.borrow().icons));
    }
}
