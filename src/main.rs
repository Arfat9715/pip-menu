// PIP MENU v1.3 - Liquid Glass Floating Islands desktop right-click menu.
// Single self-contained EXE: no installer, no downloads, no extra DLLs.
// Everything it needs is read live from Windows (shell APIs + registry).
// Icons: Microsoft Fluent UI System Icons (filled, MIT), embedded in src/icons.rs.
// GPL-3.0, see LICENSE. Design: see DESIGN.md.
// v1.1 fail-safe rules: the mouse hook runs on its own thread, only reads
// atomics, never touches Explorer, and never alters any mouse event except
// the exact desktop right-click pair it replaces (down+up always together).
#![windows_subsystem = "windows"]
#![allow(static_mut_refs)]
#![allow(clippy::too_many_arguments)]

use std::collections::HashMap;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::null_mut;
use std::path::Path as FsPath;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU32, Ordering};

mod icons;
use windows::core::{w, Interface, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Graphics::GdiPlus::*;
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};
use windows::Win32::System::Threading::*;
use windows::Win32::System::Variant::*;
use windows::Win32::System::WindowsProgramming::*;
use windows::Win32::UI::Controls::Dialogs::*;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use std::result::Result::{Err, Ok};

// ---------------------------------------------------------------- helpers --
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}
fn pcw(s: &[u16]) -> PCWSTR {
    PCWSTR(s.as_ptr())
}
fn from_wide(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let mut len = 0;
        while *p.add(len) != 0 {
            len += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    }
}
fn appdata_dir() -> String {
    unsafe {
        let mut buf = [0u16; MAX_PATH as usize];
        if SHGetFolderPathW(None, CSIDL_LOCAL_APPDATA as i32, None, 0, &mut buf).is_ok() {
            let d = format!("{}\\PIP MENU", from_wide(buf.as_ptr()));
            let _ = CreateDirectoryW(pcw(&wide(&d)), None);
            return d;
        }
    }
    ".".to_string()
}
fn config_path() -> String {
    format!("{}\\config.ini", appdata_dir())
}
fn log(msg: &str) {
    use std::io::Write;
    let path = format!("{}\\log.txt", appdata_dir());
    let now = unsafe { GetLocalTime() };
    let line = format!(
        "[{:04}-{:02}-{:02} {:02}:{:02}:{:02}] {}\r\n",
        now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond, msg
    );
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}

// ------------------------------------------- shared hook state (atomics) --
// The WH_MOUSE_LL hook runs on a dedicated thread and may ONLY read these
// atomics + PostMessage. It never locks, never calls into Explorer, never
// does file I/O. The UI thread publishes state here.
static HOOK_ENABLED: AtomicBool = AtomicBool::new(false); // cfg.enabled && !failsafe
static HOOK_FAILSAFE: AtomicBool = AtomicBool::new(false); // pass everything
static WATCHDOG_TRIPPED: AtomicBool = AtomicBool::new(false);
static MENU_OPEN: AtomicBool = AtomicBool::new(false);
static MAIN_WND: AtomicIsize = AtomicIsize::new(0);
static DESK_LIST: AtomicIsize = AtomicIsize::new(0);
static DESK_DEF: AtomicIsize = AtomicIsize::new(0);
static DESK_SHELL: AtomicIsize = AtomicIsize::new(0);
static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static UI_HEARTBEAT: AtomicU32 = AtomicU32::new(0);
// Right-button pair state: 0 = idle/pass-through, 1 = we swallowed the DOWN
// (desktop) so we must also swallow the matching UP.
static RBTN_SWALLOWED: AtomicI32 = AtomicI32::new(0);
static RBTN_DOWN_X: AtomicI32 = AtomicI32::new(0);
static RBTN_DOWN_Y: AtomicI32 = AtomicI32::new(0);
static MENU_WND_PUB: AtomicIsize = AtomicIsize::new(0);
static SUB_WND_PUB: AtomicIsize = AtomicIsize::new(0);
// Rapid-click queue (v1.2 fix): each swallowed desktop right-click pair
// is queued with ITS OWN down/up points. Before, a single shared
// RBTN_DOWN_X/Y was overwritten by the next rapid click before the UI
// processed the previous one, so the first click looked "dragged" and
// the OLD Windows menu was replayed. Ring of 16, hook pushes, UI pops.
const CLICK_Q: usize = 16;
static CQ_DOWN_X: [AtomicI32; CLICK_Q] = [const { AtomicI32::new(0) }; CLICK_Q];
static CQ_DOWN_Y: [AtomicI32; CLICK_Q] = [const { AtomicI32::new(0) }; CLICK_Q];
static CQ_UP_X: [AtomicI32; CLICK_Q] = [const { AtomicI32::new(0) }; CLICK_Q];
static CQ_UP_Y: [AtomicI32; CLICK_Q] = [const { AtomicI32::new(0) }; CLICK_Q];
static CQ_TICK: [AtomicU32; CLICK_Q] = [const { AtomicU32::new(0) }; CLICK_Q];
static CQ_HEAD: AtomicU32 = AtomicU32::new(0); // UI pops
static CQ_TAIL: AtomicU32 = AtomicU32::new(0); // hook pushes
fn click_queue_push(dx: i32, dy: i32, ux: i32, uy: i32) {
    let t = CQ_TAIL.fetch_add(1, Ordering::Relaxed);
    let i = (t as usize) % CLICK_Q;
    CQ_DOWN_X[i].store(dx, Ordering::Relaxed);
    CQ_DOWN_Y[i].store(dy, Ordering::Relaxed);
    CQ_UP_X[i].store(ux, Ordering::Relaxed);
    CQ_UP_Y[i].store(uy, Ordering::Relaxed);
    CQ_TICK[i].store(tick(), Ordering::Relaxed);
}
fn click_queue_pop() -> Option<(i32, i32, i32, i32, u32)> {
    let h = CQ_HEAD.load(Ordering::Relaxed);
    if h == CQ_TAIL.load(Ordering::Relaxed) {
        return None;
    }
    let i = (h as usize) % CLICK_Q;
    let v = (
        CQ_DOWN_X[i].load(Ordering::Relaxed),
        CQ_DOWN_Y[i].load(Ordering::Relaxed),
        CQ_UP_X[i].load(Ordering::Relaxed),
        CQ_UP_Y[i].load(Ordering::Relaxed),
        CQ_TICK[i].load(Ordering::Relaxed),
    );
    CQ_HEAD.store(h.wrapping_add(1), Ordering::Relaxed);
    Some(v)
}
// Published menu island rects in screen coords (max 4 islands + submenu),
// so the hook can tell "click inside our menu" without touching App.
const PUB_RECTS: usize = 5;
static PUB_X: [AtomicI32; PUB_RECTS] = [const { AtomicI32::new(0) }; PUB_RECTS];
static PUB_Y: [AtomicI32; PUB_RECTS] = [const { AtomicI32::new(0) }; PUB_RECTS];
static PUB_W: [AtomicI32; PUB_RECTS] = [const { AtomicI32::new(0) }; PUB_RECTS];
static PUB_H: [AtomicI32; PUB_RECTS] = [const { AtomicI32::new(0) }; PUB_RECTS];
fn publish_rect(i: usize, x: i32, y: i32, w: i32, h: i32) {
    if i < PUB_RECTS {
        PUB_X[i].store(x, Ordering::Relaxed);
        PUB_Y[i].store(y, Ordering::Relaxed);
        PUB_W[i].store(w, Ordering::Relaxed);
        PUB_H[i].store(h, Ordering::Relaxed);
    }
}
fn clear_published_rects() {
    for i in 0..PUB_RECTS {
        publish_rect(i, 0, 0, 0, 0);
    }
}
fn point_in_published(pt: POINT) -> bool {
    for i in 0..PUB_RECTS {
        let (x, y, w, h) = (
            PUB_X[i].load(Ordering::Relaxed),
            PUB_Y[i].load(Ordering::Relaxed),
            PUB_W[i].load(Ordering::Relaxed),
            PUB_H[i].load(Ordering::Relaxed),
        );
        if w > 0 && pt.x >= x && pt.x < x + w && pt.y >= y && pt.y < y + h {
            return true;
        }
    }
    false
}

// ----------------------------------------------------------------- config --
#[derive(Clone)]
struct Shortcut {
    name: String,
    path: String,
}
#[derive(Clone)]
struct Config {
    enabled: bool,
    search: bool,
    animation: bool,
    blur: bool,
    blur_strength: i32, // 0..100
    shadows: bool,
    opacity: i32,
    anim_speed: i32,
    accent: usize,
    density: i32,
    theme: i32, // 0 Dark (default), 1 Light, 2 Auto
    hide: HashMap<&'static str, bool>,
    shortcuts: Vec<Shortcut>,
}
impl Default for Config {
    fn default() -> Self {
        Config {
            enabled: true,
            search: true,
            animation: true,
            blur: true,
            blur_strength: 60,
            shadows: true,
            opacity: 92,
            anim_speed: 1,
            accent: 0,
            density: 1,
            theme: 0,
            hide: HashMap::new(),
            shortcuts: Vec::new(),
        }
    }
}
const ACCENTS: [(u8, u8, u8); 6] = [
    (37, 99, 235),
    (219, 39, 119),
    (5, 150, 105),
    (124, 58, 237),
    (234, 88, 12),
    (71, 85, 105),
];
const ACCENT_NAMES: [&str; 6] = ["Blue", "Pink", "Green", "Purple", "Orange", "Graphite"];
const VIS_ITEMS: [(&str, &str); 19] = [
    ("view", "View"),
    ("sort", "Sort by"),
    ("refresh", "Refresh"),
    ("copy", "Copy"),
    ("paste", "Paste"),
    ("undo", "Undo Delete"),
    ("selectall", "Select all icons"),
    ("terminal", "Open in Terminal"),
    ("new", "New"),
    ("goto", "Go To"),
    ("clipboard", "Clipboard history"),
    ("recent", "Recent files"),
    ("copypath", "Copy desktop path"),
    ("nextwall", "Next wallpaper"),
    ("personalize", "Personalize"),
    ("display", "Display settings"),
    ("recycle", "Recycle Bin"),
    ("systools", "System Tools"),
    ("power", "Power"),
];
fn ini_get_int(sec: &str, key: &str, def: i32) -> i32 {
    unsafe {
        GetPrivateProfileIntW(pcw(&wide(sec)), pcw(&wide(key)), def, pcw(&wide(&config_path())))
            as i32
    }
}
fn ini_set_int(sec: &str, key: &str, v: i32) {
    unsafe {
        let _ = WritePrivateProfileStringW(
            pcw(&wide(sec)),
            pcw(&wide(key)),
            pcw(&wide(&v.to_string())),
            pcw(&wide(&config_path())),
        );
    }
}
fn ini_get_str(sec: &str, key: &str) -> String {
    unsafe {
        let mut buf = [0u16; 1024];
        let n = GetPrivateProfileStringW(
            pcw(&wide(sec)),
            pcw(&wide(key)),
            w!(""),
            Some(&mut buf),
            pcw(&wide(&config_path())),
        );
        String::from_utf16_lossy(&buf[..n as usize])
    }
}
fn ini_set_str(sec: &str, key: &str, v: &str) {
    unsafe {
        let _ = WritePrivateProfileStringW(
            pcw(&wide(sec)),
            pcw(&wide(key)),
            pcw(&wide(v)),
            pcw(&wide(&config_path())),
        );
    }
}
impl Config {
    fn load() -> Config {
        let mut c = Config::default();
        c.enabled = ini_get_int("PipMenu", "Enabled", 1) != 0;
        c.search = ini_get_int("PipMenu", "Search", 1) != 0;
        c.animation = ini_get_int("PipMenu", "Animation", 1) != 0;
        c.blur = ini_get_int("PipMenu", "GlassBlur", 1) != 0;
        c.blur_strength = ini_get_int("PipMenu", "BlurStrength", 60).clamp(0, 100);
        c.shadows = ini_get_int("PipMenu", "Shadows", 1) != 0;
        c.opacity = ini_get_int("PipMenu", "GlassOpacity", 92).clamp(40, 100);
        c.anim_speed = ini_get_int("PipMenu", "AnimationSpeed", 1).clamp(0, 2);
        c.accent = ini_get_int("PipMenu", "Accent", 0).clamp(0, 5) as usize;
        c.density = ini_get_int("PipMenu", "Density", 1).clamp(0, 1);
        c.theme = ini_get_int("PipMenu", "Theme", 0).clamp(0, 2);
        for (key, _) in VIS_ITEMS {
            c.hide.insert(key, ini_get_int("HideItems", key, 0) != 0);
        }
        let n = ini_get_int("Shortcuts", "Count", 0).clamp(0, 24);
        for i in 0..n {
            let name = ini_get_str("Shortcuts", &format!("Name{i}"));
            let path = ini_get_str("Shortcuts", &format!("Path{i}"));
            if !name.is_empty() && !path.is_empty() {
                c.shortcuts.push(Shortcut { name, path });
            }
        }
        // v1.2 migration: configs written by v1/v1.1 have no
        // ConfigVersion and may carry a light theme / low glass opacity
        // that made white text unreadable. Force the dark, high-contrast
        // defaults once; every other user setting is preserved. After
        // this save, ConfigVersion=2, so later user choices stick.
        if ini_get_int("PipMenu", "ConfigVersion", 0) < 2 {
            c.theme = 0; // Dark glass
            c.opacity = c.opacity.max(92);
            c.blur = true;
            c.save();
            log("config migrated to v2: dark theme, glass opacity >= 92");
        }
        c
    }
    fn save(&self) {
        ini_set_int("PipMenu", "ConfigVersion", 2);
        ini_set_int("PipMenu", "Enabled", self.enabled as i32);
        ini_set_int("PipMenu", "Search", self.search as i32);
        ini_set_int("PipMenu", "Animation", self.animation as i32);
        ini_set_int("PipMenu", "GlassBlur", self.blur as i32);
        ini_set_int("PipMenu", "BlurStrength", self.blur_strength);
        ini_set_int("PipMenu", "Shadows", self.shadows as i32);
        ini_set_int("PipMenu", "GlassOpacity", self.opacity);
        ini_set_int("PipMenu", "AnimationSpeed", self.anim_speed);
        ini_set_int("PipMenu", "Accent", self.accent as i32);
        ini_set_int("PipMenu", "Density", self.density);
        ini_set_int("PipMenu", "Theme", self.theme);
        for (key, _) in VIS_ITEMS {
            ini_set_int("HideItems", key, *self.hide.get(key).unwrap_or(&false) as i32);
        }
        ini_set_int("Shortcuts", "Count", self.shortcuts.len() as i32);
        for (i, s) in self.shortcuts.iter().enumerate() {
            ini_set_str("Shortcuts", &format!("Name{i}"), &s.name);
            ini_set_str("Shortcuts", &format!("Path{i}"), &s.path);
        }
    }
    fn visible(&self, key: &str) -> bool {
        !self.hide.get(key).copied().unwrap_or(false)
    }
}
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
fn start_with_windows() -> bool {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, pcw(&wide(RUN_KEY)), Some(0), KEY_READ, &mut key).is_err() {
            return false;
        }
        let ok = RegQueryValueExW(key, w!("PIP MENU"), None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}
fn set_start_with_windows(on: bool) {
    unsafe {
        let mut key = HKEY::default();
        if RegCreateKeyExW(
            HKEY_CURRENT_USER,
            pcw(&wide(RUN_KEY)),
            Some(0),
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut key,
            None,
        )
        .is_err()
        {
            return;
        }
        if on {
            if let Ok(exe) = std::env::current_exe() {
                let cmd = format!("\"{}\"", exe.display());
                let data = wide(&cmd);
                let bytes =
                    std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
                let _ = RegSetValueExW(key, w!("PIP MENU"), Some(0), REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(key, w!("PIP MENU"));
        }
        let _ = RegCloseKey(key);
    }
}

// ------------------------------------------------------------ shell utils --
fn desktop_path() -> String {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| known_path(&FOLDERID_Desktop).unwrap_or_default())
        .clone()
}
fn known_path(id: &windows::core::GUID) -> Option<String> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = from_wide(p.0);
        CoTaskMemFree(Some(p.0 as *const c_void));
        Some(s)
    }
}
fn shell_open(file: &str, params: &str, dir: &str, verb: &str) -> bool {
    unsafe {
        let r = ShellExecuteW(
            None,
            pcw(&wide(verb)),
            pcw(&wide(file)),
            if params.is_empty() { PCWSTR::null() } else { pcw(&wide(params)) },
            if dir.is_empty() { PCWSTR::null() } else { pcw(&wide(dir)) },
            SW_SHOWNORMAL,
        );
        let ok = r.0 as isize > 32;
        if !ok {
            log(&format!("ShellExecute failed for: {file}"));
        }
        ok
    }
}
fn send_keys(keys: &[u16]) {
    unsafe {
        let mut inputs: Vec<INPUT> = Vec::new();
        for &k in keys {
            let mut i = INPUT::default();
            i.r#type = INPUT_KEYBOARD;
            i.Anonymous.ki.wVk = VIRTUAL_KEY(k);
            if k == VK_LWIN.0 || k == VK_RWIN.0 {
                i.Anonymous.ki.dwFlags = KEYEVENTF_EXTENDEDKEY;
            }
            inputs.push(i);
        }
        for &k in keys.iter().rev() {
            let mut i = INPUT::default();
            i.r#type = INPUT_KEYBOARD;
            i.Anonymous.ki.wVk = VIRTUAL_KEY(k);
            i.Anonymous.ki.dwFlags = KEYEVENTF_KEYUP
                | if k == VK_LWIN.0 || k == VK_RWIN.0 {
                    KEYEVENTF_EXTENDEDKEY
                } else {
                    KEYBD_EVENT_FLAGS(0)
                };
            inputs.push(i);
        }
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}
fn reg_get_dword(sub: &str, name: &str, def: u32) -> u32 {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, pcw(&wide(sub)), Some(0), KEY_READ, &mut key).is_err() {
            return def;
        }
        let mut v = def;
        let mut sz = 4u32;
        let mut ty = REG_VALUE_TYPE::default();
        let r = RegQueryValueExW(
            key,
            pcw(&wide(name)),
            None,
            Some(&mut ty),
            Some(&mut v as *mut u32 as *mut u8),
            Some(&mut sz),
        );
        let _ = RegCloseKey(key);
        if r.is_ok() && ty == REG_DWORD {
            v
        } else {
            def
        }
    }
}
fn reg_get_string(root: HKEY, sub: &str, name: &str) -> String {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(root, pcw(&wide(sub)), Some(0), KEY_READ, &mut key).is_err() {
            return String::new();
        }
        let mut buf = [0u16; 1024];
        let mut sz = (buf.len() * 2) as u32;
        let mut ty = REG_VALUE_TYPE::default();
        let ok = RegQueryValueExW(
            key,
            pcw(&wide(name)),
            None,
            Some(&mut ty),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut sz),
        )
        .is_ok();
        let _ = RegCloseKey(key);
        if !ok || (ty != REG_SZ && ty != REG_EXPAND_SZ) {
            return String::new();
        }
        buf[1023] = 0; // bounded scan, never past the buffer
        from_wide(buf.as_ptr())
    }
}
fn class_is(hwnd: HWND, name: &str) -> bool {
    unsafe {
        let mut buf = [0u16; 128];
        let n = GetClassNameW(hwnd, &mut buf);
        n > 0 && String::from_utf16_lossy(&buf[..n as usize]).eq_ignore_ascii_case(name)
    }
}

// ------------------------------------------------------------- desktop -----
#[derive(Clone, Copy, Default)]
struct DesktopWin {
    shell: HWND,
    def_view: HWND,
    list_view: HWND,
}
fn find_desktop() -> DesktopWin {
    unsafe {
        let mut d = DesktopWin::default();
        let progman = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
        if !progman.is_invalid() {
            if let Ok(def) =
                FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null())
            {
                d.shell = progman;
                d.def_view = def;
                d.list_view =
                    FindWindowExW(Some(def), None, w!("SysListView32"), PCWSTR::null())
                        .unwrap_or_default();
                if !d.list_view.is_invalid() {
                    return d;
                }
            }
        }
        // Wallpaper slideshow / live wallpaper: DefView lives under a WorkerW.
        struct Ctx {
            d: DesktopWin,
        }
        unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
            let ctx = &mut *(lp.0 as *mut Ctx);
            if class_is(hwnd, "WorkerW") {
                if let Ok(def) =
                    FindWindowExW(Some(hwnd), None, w!("SHELLDLL_DefView"), PCWSTR::null())
                {
                    ctx.d.shell = hwnd;
                    ctx.d.def_view = def;
                    ctx.d.list_view =
                        FindWindowExW(Some(def), None, w!("SysListView32"), PCWSTR::null())
                            .unwrap_or_default();
                    if !ctx.d.list_view.is_invalid() {
                        return BOOL(0);
                    }
                }
            }
            BOOL(1)
        }
        let mut ctx = Ctx { d };
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut Ctx as isize));
        if ctx.d.shell.is_invalid() {
            ctx.d.shell = progman;
        }
        ctx.d
    }
}
// Cached cross-process LVM_HITTEST so the hook decision stays fast.
#[derive(Default)]
struct HitCache {
    list_view: HWND,
    def_view: HWND,
    shell: HWND,
    pid: u32,
    proc: HANDLE,
    remote: *mut c_void,
}
fn reset_hit_cache(app: &mut App) {
    unsafe {
        if !app.hit.remote.is_null() && !app.hit.proc.is_invalid() {
            let _ = VirtualFreeEx(app.hit.proc, app.hit.remote, 0, MEM_RELEASE);
        }
        if !app.hit.proc.is_invalid() {
            let _ = CloseHandle(app.hit.proc);
        }
    }
    app.hit = HitCache::default();
}
fn prepare_hit_test(app: &mut App) -> bool {
    let d = find_desktop();
    if d.list_view.is_invalid() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(d.list_view, Some(&mut pid)) };
    if app.hit.list_view == d.list_view
        && app.hit.pid == pid
        && !app.hit.proc.is_invalid()
        && !app.hit.remote.is_null()
    {
        app.hit.def_view = d.def_view;
        app.hit.shell = d.shell;
        return true;
    }
    reset_hit_cache(app);
    unsafe {
        let proc = match OpenProcess(
            PROCESS_VM_OPERATION | PROCESS_VM_READ | PROCESS_VM_WRITE | PROCESS_QUERY_INFORMATION,
            false,
            pid,
        ) {
            Ok(p) => p,
            Err(_) => {
                log("HitTest: OpenProcess failed");
                return false;
            }
        };
        let remote = VirtualAllocEx(
            proc,
            None,
            std::mem::size_of::<LVHITTESTINFO>(),
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote.is_null() {
            log("HitTest: VirtualAllocEx failed");
            let _ = CloseHandle(proc);
            return false;
        }
        app.hit = HitCache {
            list_view: d.list_view,
            def_view: d.def_view,
            shell: d.shell,
            pid,
            proc,
            remote,
        };
        true
    }
}
// 1 = empty desktop, 0 = an icon, -1 = undetermined (caller passes through).
fn desktop_hit_test(app: &mut App, screen_pt: POINT) -> i32 {
    if !prepare_hit_test(app) {
        return -1;
    }
    unsafe {
        let mut pt = screen_pt;
        let _ = ScreenToClient(app.hit.list_view, &mut pt);
        let local = LVHITTESTINFO {
            pt,
            flags: LVHITTESTINFO_FLAGS(0),
            iItem: -1,
            iSubItem: 0,
            iGroup: 0,
        };
        if WriteProcessMemory(
            app.hit.proc,
            app.hit.remote,
            &local as *const _ as *const c_void,
            std::mem::size_of::<LVHITTESTINFO>(),
            None,
        )
        .is_err()
        {
            reset_hit_cache(app);
            return -1;
        }
        let mut result: usize = 0;
        let sent = SendMessageTimeoutW(
            app.hit.list_view,
            LVM_HITTEST,
            WPARAM(0),
            LPARAM(app.hit.remote as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            50,
            Some(&mut result),
        );
        if sent.0 == 0 {
            // Explorer busy/timeout: the queued LVM_HITTEST may still be
            // delivered and write through the remote pointer, so NEVER free
            // that buffer. Quarantine it (leak one page) and rebuild cache.
            log("hit-test timeout; quarantining remote buffer, replaying original menu");
            app.hit = HitCache::default();
            return -1;
        }
        let mut back = LVHITTESTINFO::default();
        if ReadProcessMemory(
            app.hit.proc,
            app.hit.remote,
            &mut back as *mut _ as *mut c_void,
            std::mem::size_of::<LVHITTESTINFO>(),
            None,
        )
        .is_err()
        {
            reset_hit_cache(app);
            return -1;
        }
        if back.iItem >= 0 || (back.flags.0 & 0xE) != 0 {
            0
        } else {
            1
        }
    }
}
// Cached desktop icon rectangles (screen coords), refreshed in the
// background on the UI thread. The right-click decision uses this
// first: no cross-process call on the click path at all.
fn refresh_icon_cache(app: &mut App) {
    if !prepare_hit_test(app) {
        return;
    }
    unsafe {
        let mut count: usize = 0;
        let sent = SendMessageTimeoutW(
            app.hit.list_view,
            LVM_GETITEMCOUNT,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            50,
            Some(&mut count),
        );
        if sent.0 == 0 {
            return;
        }
        let n = (count as i32).clamp(0, 256);
        let mut origin = POINT::default();
        let _ = ClientToScreen(app.hit.list_view, &mut origin);
        let mut rects: Vec<(i32, i32, i32, i32)> = Vec::with_capacity(n as usize);
        for i in 0..n {
            // RECT.left preset to LVIR_BOUNDS (0); reuse remote buffer.
            let zero = [0u8; 16];
            if WriteProcessMemory(
                app.hit.proc,
                app.hit.remote,
                zero.as_ptr() as *const c_void,
                16,
                None,
            )
            .is_err()
            {
                break;
            }
            let mut res: usize = 0;
            let ok = SendMessageTimeoutW(
                app.hit.list_view,
                LVM_GETITEMRECT,
                WPARAM(i as usize),
                LPARAM(app.hit.remote as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                30,
                Some(&mut res),
            );
            if ok.0 == 0 {
                // Explorer busy: keep whatever we have, mark stale-ish.
                break;
            }
            let mut rc = RECT::default();
            if ReadProcessMemory(
                app.hit.proc,
                app.hit.remote,
                &mut rc as *mut _ as *mut c_void,
                std::mem::size_of::<RECT>(),
                None,
            )
            .is_err()
            {
                break;
            }
            if rc.right > rc.left && rc.bottom > rc.top {
                rects.push((
                    rc.left + origin.x,
                    rc.top + origin.y,
                    rc.right + origin.x,
                    rc.bottom + origin.y,
                ));
            }
        }
        if !rects.is_empty() || n == 0 {
            app.icon_rects = rects;
            app.icon_cache_tick = tick();
        }
    }
}
fn point_on_icon(app: &App, pt: POINT) -> Option<bool> {
    // None = cache too stale to trust.
    if app.icon_cache_tick == 0 || tick().wrapping_sub(app.icon_cache_tick) > 10_000 {
        return None;
    }
    Some(
        app.icon_rects
            .iter()
            .any(|&(l, t, r, b)| pt.x >= l && pt.x < r && pt.y >= t && pt.y < b),
    )
}
// Live desktop folder view via COM (same object Explorer's own menu uses).
fn desktop_folder_view() -> Option<(IShellView, IFolderView2)> {
    unsafe {
        let psw: IShellWindows =
            CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
        let vt_loc = VARIANT::from(CSIDL_DESKTOP as i32);
        let vt_empty = VARIANT::default();
        let mut hwnd: i32 = 0;
        let pdisp = psw
            .FindWindowSW(
                &vt_loc,
                &vt_empty,
                SWC_DESKTOP,
                &mut hwnd,
                SWFO_NEEDDISPATCH,
            )
            .ok()?;
        let psp: IServiceProvider = pdisp.cast().ok()?;
        let psb: IShellBrowser = psp.QueryService(&SID_STopLevelBrowser).ok()?;
        let psv = psb.QueryActiveShellView().ok()?;
        let pfv2: IFolderView2 = psv.cast().ok()?;
        Some((psv, pfv2))
    }
}
fn refresh_desktop() {
    if let Some((psv, _)) = desktop_folder_view() {
        unsafe {
            let _ = psv.Refresh();
        }
        return;
    }
    let d = find_desktop();
    unsafe {
        if !d.list_view.is_invalid() {
            let _ = PostMessageW(Some(d.list_view), WM_KEYDOWN, WPARAM(VK_F5.0 as usize), LPARAM(0));
            let _ = PostMessageW(Some(d.list_view), WM_KEYUP, WPARAM(VK_F5.0 as usize), LPARAM(0));
        }
        let desk = desktop_path();
        SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, Some(pcw(&wide(&desk)).0 as *const c_void), None);
    }
}
fn desktop_chord(keys: &[u16]) {
    let d = find_desktop();
    unsafe {
        if !d.shell.is_invalid() {
            let _ = SetForegroundWindow(d.shell);
            if !d.list_view.is_invalid() {
                let _ = SetFocus(Some(d.list_view));
            }
        }
    }
    let keys: Vec<u16> = keys.to_vec();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        send_keys(&keys);
    });
}

// --------------------------------------------------------------- actions ---
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    None,
    Refresh,
    Paste,
    CopySel,
    Undo,
    SelectAll,
    Screenshot,
    TerminalTile,
    ViewLarge,
    ViewMedium,
    ViewSmall,
    ViewShowIcons,
    ViewAutoArrange,
    SortName,
    SortSize,
    SortType,
    SortDate,
    TermWt,
    TermPs,
    TermCmd,
    TermAdmin,
    NewFolder,
    NewShortcut,
    NewText,
    NewMd,
    NewHtml,
    NewBitmap,
    NewZip,
    GotoDownloads,
    GotoDocuments,
    GotoPictures,
    GotoDesktop,
    GotoHome,
    GotoThisPc,
    Clipboard,
    Recent,
    CopyPath,
    NextWall,
    Personalize,
    Display,
    Recycle,
    RecycleOpen,
    TaskMgr,
    DevMgr,
    Services,
    DiskClean,
    RegEdit,
    Lock,
    Sleep,
    Restart,
    Shutdown,
    Settings,
    Shortcut,
    PinApp,
}
fn clipboard_has_files() -> bool {
    unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok() }
}
fn clipboard_has_image() -> bool {
    unsafe {
        IsClipboardFormatAvailable(CF_DIB.0 as u32).is_ok()
            || IsClipboardFormatAvailable(CF_BITMAP.0 as u32).is_ok()
    }
}
fn paste_to_desktop() {
    let desk = desktop_path();
    // Preferred: IFileOperation over the clipboard data object (Explorer's
    // own paste, incl. virtual files and the native collision dialog).
    let mut move_op = false;
    unsafe {
        let fmt = RegisterClipboardFormatW(w!("Preferred DropEffect"));
        if OpenClipboard(None).is_ok() {
            if let Ok(h) = GetClipboardData(fmt) {
                let p = GlobalLock(HGLOBAL(h.0)) as *const u32;
                if !p.is_null() {
                    move_op = (*p & DROPEFFECT_MOVE.0) != 0;
                    let _ = GlobalUnlock(HGLOBAL(h.0));
                }
            }
            let _ = CloseClipboard();
        }
    }
    let com_ok = unsafe {
        (|| -> Option<()> {
            let data: IDataObject = OleGetClipboard().ok()?;
            let dest: IShellItem =
                SHCreateItemFromParsingName(pcw(&wide(&desk)), None).ok()?;
            let fo: IFileOperation =
                CoCreateInstance(&FileOperation, None, CLSCTX_ALL).ok()?;
            fo.SetOperationFlags(FOF_ALLOWUNDO | FOF_NOCONFIRMMKDIR).ok()?;
            if move_op {
                fo.MoveItems(&data, &dest).ok()?;
            } else {
                fo.CopyItems(&data, &dest).ok()?;
            }
            fo.PerformOperations().ok()?;
            if move_op {
                // Tell the source the move succeeded so cut state clears.
                let fmt = RegisterClipboardFormatW(w!("Paste Succeeded")) as u16;
                let h = GlobalAlloc(GMEM_MOVEABLE, 4).ok()?;
                let p = GlobalLock(h) as *mut u32;
                if !p.is_null() {
                    *p = DROPEFFECT_MOVE.0;
                    let _ = GlobalUnlock(h);
                    let fe = FORMATETC {
                        cfFormat: fmt,
                        ptd: null_mut(),
                        dwAspect: DVASPECT_CONTENT.0,
                        lindex: -1,
                        tymed: TYMED_HGLOBAL.0 as u32,
                    };
                    let mut stg = STGMEDIUM {
                        tymed: TYMED_HGLOBAL.0 as u32,
                        u: STGMEDIUM_0 { hGlobal: h },
                        pUnkForRelease: std::mem::ManuallyDrop::new(None),
                    };
                    let _ = data.SetData(&fe, &stg, true);
                    std::mem::ManuallyDrop::drop(&mut stg.pUnkForRelease);
                }
            }
            Some(())
        })()
        .is_some()
    };
    if com_ok {
        refresh_desktop();
        return;
    }
    // Fallback: pasted image -> BMP file on the desktop.
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let mut dib: Vec<u8> = Vec::new();
        if let Ok(h) = GetClipboardData(CF_DIB.0 as u32) {
            let sz = GlobalSize(HGLOBAL(h.0));
            let p = GlobalLock(HGLOBAL(h.0)) as *const u8;
            if !p.is_null() && sz > 0 {
                dib = std::slice::from_raw_parts(p, sz).to_vec();
                let _ = GlobalUnlock(HGLOBAL(h.0));
            }
        }
        let _ = CloseClipboard();
        if dib.len() > std::mem::size_of::<BITMAPINFOHEADER>() {
            let path = unique_path(&desk, "Pasted image", ".bmp");
            let bih = &*(dib.as_ptr() as *const BITMAPINFOHEADER);
            let colors = if bih.biClrUsed != 0 {
                bih.biClrUsed
            } else if bih.biBitCount <= 8 {
                1u32 << bih.biBitCount
            } else {
                0
            };
            let mut fh = BITMAPFILEHEADER::default();
            fh.bfType = 0x4D42;
            fh.bfOffBits = (std::mem::size_of::<BITMAPFILEHEADER>()
                + bih.biSize as usize
                + colors as usize * 4) as u32;
            fh.bfSize = fh.bfOffBits
                + (dib.len() - bih.biSize as usize - colors as usize * 4) as u32;
            let mut out = Vec::new();
            out.extend_from_slice(std::slice::from_raw_parts(
                &fh as *const _ as *const u8,
                std::mem::size_of::<BITMAPFILEHEADER>(),
            ));
            out.extend_from_slice(&dib);
            if std::fs::write(&path, out).is_ok() {
                SHChangeNotify(
                    SHCNE_CREATE,
                    SHCNF_PATHW,
                    Some(pcw(&wide(&path)).0 as *const c_void),
                    None,
                );
                refresh_desktop();
            }
        }
    }
}
fn unique_path(dir: &str, base: &str, ext: &str) -> String {
    let mut p = format!("{dir}\\{base}{ext}");
    let mut i = 2;
    while std::path::Path::new(&p).exists() {
        p = format!("{dir}\\{base} ({i}){ext}");
        i += 1;
    }
    p
}
fn new_item(action: Action) {
    let desk = desktop_path();
    let mut path = String::new();
    let mut ok = false;
    match action {
        Action::NewFolder => {
            path = unique_path(&desk, "New folder", "");
            ok = std::fs::create_dir(&path).is_ok();
        }
        Action::NewText => {
            path = unique_path(&desk, "New Text Document", ".txt");
            ok = std::fs::write(&path, b"").is_ok();
        }
        Action::NewMd => {
            path = unique_path(&desk, "New Document", ".md");
            ok = std::fs::write(&path, b"# Title\n\n").is_ok();
        }
        Action::NewHtml => {
            path = unique_path(&desk, "New Page", ".html");
            ok = std::fs::write(
                &path,
                b"<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"UTF-8\">\n<title>New Page</title>\n</head>\n<body>\n\n</body>\n</html>\n",
            )
            .is_ok();
        }
        Action::NewBitmap => {
            path = unique_path(&desk, "New Bitmap Image", ".bmp");
            let (w, h) = (320i32, 240i32);
            let row = ((w * 3 + 3) / 4) * 4;
            let mut bih = BITMAPINFOHEADER::default();
            bih.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bih.biWidth = w;
            bih.biHeight = h;
            bih.biPlanes = 1;
            bih.biBitCount = 24;
            bih.biSizeImage = (row * h) as u32;
            let mut fh = BITMAPFILEHEADER::default();
            fh.bfType = 0x4D42;
            fh.bfOffBits = (std::mem::size_of::<BITMAPFILEHEADER>()
                + std::mem::size_of::<BITMAPINFOHEADER>()) as u32;
            fh.bfSize = fh.bfOffBits + bih.biSizeImage;
            let mut buf = vec![0xFFu8; fh.bfSize as usize];
            unsafe {
                std::ptr::copy_nonoverlapping(
                    &fh as *const _ as *const u8,
                    buf.as_mut_ptr(),
                    std::mem::size_of::<BITMAPFILEHEADER>(),
                );
                std::ptr::copy_nonoverlapping(
                    &bih as *const _ as *const u8,
                    buf.as_mut_ptr().add(std::mem::size_of::<BITMAPFILEHEADER>()),
                    std::mem::size_of::<BITMAPINFOHEADER>(),
                );
            }
            ok = std::fs::write(&path, buf).is_ok();
        }
        Action::NewZip => {
            path = unique_path(&desk, "New Compressed Folder", ".zip");
            let eocd: [u8; 22] = [0x50, 0x4B, 0x05, 0x06, 0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0];
            ok = std::fs::write(&path, eocd).is_ok();
        }
        Action::NewShortcut => {
            // Read Explorer's own ShellNew command, fall back to the classic.
            let cmd = reg_get_string(HKEY_CLASSES_ROOT, ".lnk\\ShellNew", "Command");
            if !cmd.is_empty() {
                let full = cmd.replace("%1", &format!("\"{desk}\""));
                let mut parts = full.splitn(2, ' ');
                let exe = parts.next().unwrap_or("rundll32.exe").trim_matches('"');
                let args = parts.next().unwrap_or("");
                shell_open(exe, args, "", "open");
            } else {
                shell_open(
                    "rundll32.exe",
                    &format!("appwiz.cpl,NewLinkHere \"{desk}\""),
                    "",
                    "open",
                );
            }
            return;
        }
        _ => {}
    }
    if ok {
        unsafe {
            SHChangeNotify(
                SHCNE_CREATE,
                SHCNF_PATHW,
                Some(pcw(&wide(&path)).0 as *const c_void),
                None,
            );
        }
        refresh_desktop();
    } else if !path.is_empty() {
        log(&format!("New item failed: {path}"));
        message_box(&format!("Could not create:\n{path}"), MB_ICONWARNING);
    }
}
fn message_box(text: &str, style: MESSAGEBOX_STYLE) {
    unsafe {
        MessageBoxW(None, pcw(&wide(text)), w!("PIP MENU"), style | MB_OK);
    }
}
fn msg_box(_owner: Option<HWND>, text: &str, _title: &str, style: MESSAGEBOX_STYLE) {
    message_box(text, style);
}
fn confirm(text: &str) -> bool {
    unsafe {
        MessageBoxW(
            None,
            pcw(&wide(text)),
            w!("PIP MENU"),
            // Default = No, and always in front: a confirmation the
            // user never sees is no confirmation at all.
            MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2 | MB_TOPMOST | MB_SETFOREGROUND,
        ) == IDYES
    }
}
fn open_terminal(action: Action) {
    let desk = desktop_path();
    match action {
        Action::TermWt | Action::TerminalTile => {
            if !shell_open("wt.exe", &format!("-d \"{desk}\""), &desk, "open") {
                shell_open("powershell.exe", "-NoExit", &desk, "open");
            }
        }
        Action::TermAdmin => {
            if !shell_open("wt.exe", &format!("-d \"{desk}\""), &desk, "runas") {
                shell_open("powershell.exe", "-NoExit", &desk, "runas");
            }
        }
        Action::TermPs => {
            shell_open("powershell.exe", "-NoExit", &desk, "open");
        }
        Action::TermCmd => {
            shell_open("cmd.exe", "", &desk, "open");
        }
        _ => {}
    }
}
fn next_wallpaper() {
    let cur = reg_get_string(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WallPaper");
    if cur.is_empty() {
        shell_open("ms-settings:personalization-background", "", "", "open");
        return;
    }
    let dir = match cur.rfind(['\\', '/']) {
        Some(i) => &cur[..i],
        None => {
            shell_open("ms-settings:personalization-background", "", "", "open");
            return;
        }
    };
    let mut imgs: Vec<String> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            let ext = p
                .extension()
                .map(|s| s.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            if ["jpg", "jpeg", "png", "bmp"].contains(&ext.as_str()) {
                imgs.push(p.to_string_lossy().to_string());
            }
        }
    }
    if imgs.len() < 2 {
        message_box(
            "Only one picture was found in your wallpaper folder, so there is \
             no next wallpaper to switch to.\n\nTip: put a few pictures in one \
             folder and set one as wallpaper, or use a slideshow in Personalize.",
            MB_ICONINFORMATION,
        );
        return;
    }
    imgs.sort_by_key(|s| s.to_lowercase());
    let idx = imgs
        .iter()
        .position(|p| p.eq_ignore_ascii_case(&cur))
        .unwrap_or(0);
    let next = &imgs[(idx + 1) % imgs.len()];
    unsafe {
        if SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(pcw(&wide(next)).0 as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .is_err()
        {
            log("NextWallpaper: SPI_SETDESKWALLPAPER failed");
        }
    }
}
fn enable_shutdown_privilege() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return;
        }
        let mut tp = TOKEN_PRIVILEGES::default();
        tp.PrivilegeCount = 1;
        tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        if LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut tp.Privileges[0].Luid).is_ok() {
            let _ = AdjustTokenPrivileges(token, false, Some(&tp), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}
fn copy_text_to_clipboard(text: &str) {
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let data = wide(text);
        if let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) {
            let p = GlobalLock(h) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(h);
                let _ = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0)));
            }
        }
        let _ = CloseClipboard();
    }
}
// View / Sort state read live via COM; registry only as fallback.
struct ViewState {
    icon_size: i32,
    auto_arrange: bool,
    icons_shown: bool,
    sort_key: Option<(windows::core::GUID, u32, i32)>, // fmtid, pid, direction
}
fn view_state() -> ViewState {
    let d = find_desktop();
    let icons_shown = unsafe {
        d.list_view.is_invalid() || IsWindowVisible(d.list_view).as_bool()
    };
    let mut st = ViewState {
        icon_size: reg_get_dword(
            "Software\\Microsoft\\Windows\\Shell\\Bags\\1\\Desktop",
            "IconSize",
            48,
        ) as i32,
        auto_arrange: reg_get_dword(
            "Software\\Microsoft\\Windows\\Shell\\Bags\\1\\Desktop",
            "FFlags",
            0,
        ) & 1
            != 0,
        icons_shown,
        sort_key: None,
    };
    if let Some((_, fv)) = desktop_folder_view() {
        unsafe {
            let mut mode = FOLDERVIEWMODE::default();
            let mut size = 0i32;
            if fv.GetViewModeAndIconSize(&mut mode, &mut size).is_ok() && size > 0 {
                st.icon_size = size;
            }
            if let Ok(flags) = fv.GetCurrentFolderFlags() {
                st.auto_arrange = flags & FWF_AUTOARRANGE.0 as u32 != 0;
            }
            if let Ok(count) = fv.GetSortColumnCount() {
                if count > 0 {
                    let mut cols = vec![SORTCOLUMN::default(); count as usize];
                    if fv.GetSortColumns(&mut cols).is_ok() && !cols.is_empty() {
                        st.sort_key = Some((
                            cols[0].propkey.fmtid,
                            cols[0].propkey.pid,
                            cols[0].direction.0,
                        ));
                    }
                }
            }
        }
    }
    st
}
fn set_icon_size(px: i32) {
    if let Some((_, fv)) = desktop_folder_view() {
        unsafe {
            if fv.SetViewModeAndIconSize(FVM_ICON, px).is_ok() {
                return;
            }
        }
    }
    // Fallback: desktop focus + Ctrl+Shift+2/3/4 (Large/Medium/Small).
    let key = match px {
        96 => b'2',
        32 => b'4',
        _ => b'3',
    };
    desktop_chord(&[VK_CONTROL.0, VK_SHIFT.0, key as u16]);
}
fn toggle_desktop_icons() {
    let d = find_desktop();
    unsafe {
        if !d.def_view.is_invalid() {
            // Explorer's own toggle command (updates HideIcons + animation).
            let mut res: usize = 0;
            let _ = SendMessageTimeoutW(
                d.def_view,
                WM_COMMAND,
                WPARAM(0x7402),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                200,
                Some(&mut res),
            );
        }
    }
}
fn toggle_auto_arrange() {
    let cur = view_state().auto_arrange;
    if let Some((_, fv)) = desktop_folder_view() {
        unsafe {
            let _ = fv.SetCurrentFolderFlags(
                FWF_AUTOARRANGE.0 as u32,
                if cur { 0 } else { FWF_AUTOARRANGE.0 as u32 },
            );
        }
    }
}
fn sort_desktop(action: Action) {
    // PKEY_ItemNameDisplay / Size / DateModified share a fmtid; ItemTypeText differs.
    let (fmtid, pid): (windows::core::GUID, u32) = match action {
        Action::SortSize => (
            windows::core::GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
            12,
        ),
        Action::SortDate => (
            windows::core::GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
            14,
        ),
        Action::SortType => (
            windows::core::GUID::from_u128(0x28636AA6_953D_11D2_B5D6_00C04FD918D0),
            11,
        ),
        _ => (
            windows::core::GUID::from_u128(0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
            10,
        ),
    };
    if let Some((_, fv)) = desktop_folder_view() {
        unsafe {
            // Clicking the same criterion again reverses direction (Explorer behaviour).
            let mut dir = 1i32;
            if let Some((f, p, d)) = view_state().sort_key {
                if f == fmtid && p == pid && d > 0 {
                    dir = -1;
                }
            }
            let col = SORTCOLUMN {
                propkey: PROPERTYKEY { fmtid, pid },
                direction: SORTDIRECTION(dir),
            };
            let was_auto = view_state().auto_arrange;
            let _ = fv.SetSortColumns(&[col]);
            if !was_auto {
                // Make icons physically reposition, then restore the flag.
                let _ = fv.SetCurrentFolderFlags(
                    FWF_AUTOARRANGE.0 as u32,
                    FWF_AUTOARRANGE.0 as u32,
                );
                let _ = fv.SetCurrentFolderFlags(FWF_AUTOARRANGE.0 as u32, 0);
            }
        }
    }
}

fn desktop_selected_count() -> i32 {
    // LVM_GETSELECTEDCOUNT: simple count, safe cross-process.
    let d = find_desktop();
    if d.list_view.is_invalid() {
        return 0;
    }
    unsafe { SendMessageW(d.list_view, 0x1032, None, None).0 as i32 }
}
fn copy_selected_desktop() {
    let n = desktop_selected_count();
    if n <= 0 {
        log("copy: no desktop icon selected, nothing copied");
        return;
    }
    // Explorer itself puts the selected file(s) on the clipboard as
    // CF_HDROP when it receives Ctrl+C with the desktop focused.
    log(&format!("copy: {n} selected desktop item(s) via Explorer Ctrl+C"));
    desktop_chord(&[VK_CONTROL.0, b'C' as u16]);
}
fn screenshot_fallback_clipboard() -> bool {
    // Last resort: full-screen capture straight to the clipboard.
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        if w <= 0 || h <= 0 {
            return false;
        }
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        if bmp.is_invalid() {
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            return false;
        }
        let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, w, h, Some(screen), 0, 0, SRCCOPY | CAPTUREBLT).is_ok();
        SelectObject(mem, old);
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        if !ok {
            let _ = DeleteObject(bmp.into());
            return false;
        }
        if OpenClipboard(None).is_err() {
            let _ = DeleteObject(bmp.into());
            return false;
        }
        let _ = EmptyClipboard();
        let set = SetClipboardData(CF_BITMAP.0 as u32, Some(HANDLE(bmp.0))).is_ok();
        let _ = CloseClipboard();
        if !set {
            let _ = DeleteObject(bmp.into());
        }
        set
    }
}
fn do_action(app: &mut App, action: Action, data: &str) {
    match action {
        Action::Refresh => refresh_desktop(),
        Action::Paste => paste_to_desktop(),
        Action::CopySel => copy_selected_desktop(),
        Action::Undo => desktop_chord(&[VK_CONTROL.0, b'Z' as u16]),
        Action::SelectAll => desktop_chord(&[VK_CONTROL.0, b'A' as u16]),
        Action::Screenshot => {
            // Menu is already hidden (activate_item). Delay briefly so
            // the capture UI does not include our closing animation.
            // v1.1 used a long ms-screenclip URI with query params that
            // silently did nothing on the user's PC; the plain protocol
            // is the reliable Win+Shift+S equivalent.
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(260));
                if shell_open("ms-screenclip:", "", "", "open") {
                    log("screenshot: ms-screenclip: opened");
                } else if shell_open("snippingtool.exe", "/clip", "", "open") {
                    log("screenshot: snippingtool.exe /clip opened");
                } else if screenshot_fallback_clipboard() {
                    log("screenshot: snipping unavailable; full-screen capture copied to clipboard (paste with Ctrl+V)");
                } else {
                    log("screenshot: all routes failed (protocol, snippingtool.exe, clipboard fallback)");
                }
            });
        }
        Action::ViewLarge => set_icon_size(96),
        Action::ViewMedium => set_icon_size(48),
        Action::ViewSmall => set_icon_size(32),
        Action::ViewShowIcons => toggle_desktop_icons(),
        Action::ViewAutoArrange => toggle_auto_arrange(),
        Action::SortName | Action::SortSize | Action::SortType | Action::SortDate => {
            sort_desktop(action)
        }
        Action::TerminalTile | Action::TermWt | Action::TermPs | Action::TermCmd
        | Action::TermAdmin => open_terminal(action),
        Action::NewFolder
        | Action::NewShortcut
        | Action::NewText
        | Action::NewMd
        | Action::NewHtml
        | Action::NewBitmap
        | Action::NewZip => new_item(action),
        Action::GotoDownloads => {
            let p = known_path(&FOLDERID_Downloads).unwrap_or_else(|| "shell:Downloads".into());
            shell_open("explorer.exe", &format!("\"{p}\""), "", "open");
        }
        Action::GotoDocuments => {
            let p = known_path(&FOLDERID_Documents).unwrap_or_else(|| "shell:Personal".into());
            shell_open("explorer.exe", &format!("\"{p}\""), "", "open");
        }
        Action::GotoPictures => {
            let p = known_path(&FOLDERID_Pictures).unwrap_or_else(|| "shell:My Pictures".into());
            shell_open("explorer.exe", &format!("\"{p}\""), "", "open");
        }
        Action::GotoDesktop => {
            shell_open("explorer.exe", &format!("\"{}\"", desktop_path()), "", "open");
        }
        Action::GotoHome => {
            let p = known_path(&FOLDERID_Profile).unwrap_or_else(|| "shell:Profile".into());
            shell_open("explorer.exe", &format!("\"{p}\""), "", "open");
        }
        Action::GotoThisPc => {
            shell_open("explorer.exe", "shell:MyComputerFolder", "", "open");
        }
        Action::Clipboard => {
            unsafe {
                if !app.prev_fg.is_invalid() && IsWindow(Some(app.prev_fg)).as_bool() {
                    let _ = SetForegroundWindow(app.prev_fg);
                }
            }
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_millis(60));
                send_keys(&[VK_LWIN.0, b'V' as u16]);
            });
        }
        Action::Recent => {
            shell_open("explorer.exe", "shell:Recent", "", "open");
        }
        Action::CopyPath => copy_text_to_clipboard(&desktop_path()),
        Action::NextWall => next_wallpaper(),
        Action::Personalize => {
            shell_open("ms-settings:personalization-background", "", "", "open");
        }
        Action::Display => {
            shell_open("ms-settings:display", "", "", "open");
        }
        Action::RecycleOpen => {
            shell_open("explorer.exe", "shell:RecycleBinFolder", "", "open");
        }
        Action::Recycle => {
            // NEVER delete immediately (user feedback v1.3.2): this
            // only runs from the submenu's "Empty Recycle Bin..."
            // row, and even then a confirmation (default No) must
            // be answered Yes first. "Open Recycle Bin" is offered
            // before it so the user can look first.
            unsafe {
                let mut info = SHQUERYRBINFO {
                    cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                    ..Default::default()
                };
                let items = if SHQueryRecycleBinW(PCWSTR::null(), &mut info).is_ok() {
                    info.i64NumItems
                } else {
                    0
                };
                if items <= 0 {
                    log("recycle: already empty, nothing deleted");
                } else {
                    let msg = format!(
                        "Permanently delete {} item(s) ({:.1} MB) in the Recycle Bin?\n\nThis cannot be undone.",
                        items,
                        info.i64Size as f64 / 1048576.0
                    );
                    if confirm(&msg) {
                        let _ = SHEmptyRecycleBinW(
                            None,
                            PCWSTR::null(),
                            SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND,
                        );
                        log("recycle: emptied after confirmation");
                    } else {
                        log("recycle: empty cancelled at confirmation");
                    }
                }
            }
        }
        Action::TaskMgr => {
            shell_open("taskmgr.exe", "", "", "open");
        }
        Action::DevMgr => {
            shell_open("devmgmt.msc", "", "", "open");
        }
        Action::Services => {
            shell_open("services.msc", "", "", "open");
        }
        Action::DiskClean => {
            shell_open("cleanmgr.exe", "", "", "open");
        }
        Action::RegEdit => {
            shell_open("regedit.exe", "", "", "open");
        }
        Action::Lock => unsafe {
            let _ = LockWorkStation();
        },
        Action::Sleep => {
            if confirm("Put this PC to sleep now?") {
                unsafe {
                    let _ = SetSuspendState(false, false, false);
                }
            }
        }
        Action::Restart => {
            if confirm("Restart this PC now? Unsaved work may be lost.") {
                enable_shutdown_privilege();
                unsafe {
                    let _ = ExitWindowsEx(
                        EWX_REBOOT | EWX_FORCEIFHUNG,
                        SHTDN_REASON_MAJOR_OTHER,
                    );
                }
            }
        }
        Action::Shutdown => {
            if confirm("Shut down this PC now? Unsaved work may be lost.") {
                enable_shutdown_privilege();
                unsafe {
                    let _ = ExitWindowsEx(
                        EWX_SHUTDOWN | EWX_FORCEIFHUNG | EWX_POWEROFF,
                        SHTDN_REASON_MAJOR_OTHER,
                    );
                }
            }
        }
        Action::Settings => open_settings(app),
        Action::PinApp => {
            app.set_section = 2;
            open_settings(app);
        }
        Action::Shortcut => {
            let mut path = data.to_string();
            unsafe {
                let mut expanded = [0u16; 1024];
                let n = ExpandEnvironmentStringsW(pcw(&wide(&path)), Some(&mut expanded));
                if n > 0 && (n as usize) < expanded.len() {
                    path = from_wide(expanded.as_ptr());
                }
            }
            let p = std::path::Path::new(&path);
            let dir = if p.is_file() {
                p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default()
            } else {
                String::new()
            };
            shell_open(&path, "", &dir, "open");
        }
        Action::None => {}
    }
}

// ------------------------------------------------------------ menu model ---
#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Eye,
    Sort,
    Refresh,
    Paste,
    Undo,
    Select,
    Terminal,
    Plus,
    Goto,
    Clipboard,
    Clock,
    Copy,
    Wallpaper,
    Palette,
    Monitor,
    Trash,
    Tools,
    Power,
    Gear,
    Search,
    Camera,
    Folder,
    Doc,
    Image,
    Link,
    Zip,
    Md,
    Html,
    Download,
    Home,
    Pc,
    Lock,
    Moon,
    Restart,
    Shutdown,
    Activity,
    Chip,
    List,
    Disk,
    Key,
    Star,
}
#[derive(Clone)]
struct Item {
    label: String,
    icon: Icon,
    action: Action,
    data: String,
    key: String,
    sep: bool,
    check: bool,
    disabled: bool,
    mnemonic: char,
    mn_pos: i32,
    sub: Vec<Item>,
}
impl Item {
    fn row(label: &str, icon: Icon, action: Action) -> Item {
        Item {
            label: label.to_string(),
            icon,
            action,
            data: String::new(),
            key: String::new(),
            sep: false,
            check: false,
            disabled: false,
            mnemonic: '\0',
            mn_pos: -1,
            sub: Vec::new(),
        }
    }
    fn key(mut self, key: &str) -> Item {
        self.key = key.to_string();
        self
    }
    fn sep() -> Item {
        let mut it = Item::row("", Icon::Doc, Action::None);
        it.sep = true;
        it
    }
    fn sub(label: &str, icon: Icon, sub: Vec<Item>) -> Item {
        let mut it = Item::row(label, icon, Action::None);
        it.sub = sub;
        it
    }
}
#[derive(Clone, Default)]
struct MenuModel {
    islands: Vec<Vec<Item>>,
    tiles: Vec<Item>,
}
fn assign_mnemonic_list(items: &mut [Item], used: &mut Vec<char>) {
    for it in items.iter_mut() {
        if it.sep || it.disabled {
            continue;
        }
        for (pos, ch) in it.label.chars().enumerate() {
            let c = ch.to_ascii_lowercase();
            if !c.is_ascii_alphabetic() || used.contains(&c) {
                continue;
            }
            it.mnemonic = c;
            it.mn_pos = pos as i32;
            used.push(c);
            break;
        }
        if !it.sub.is_empty() {
            let mut sub_used = Vec::new();
            assign_mnemonic_list(&mut it.sub, &mut sub_used);
        }
    }
}
fn build_model(cfg: &Config) -> MenuModel {
    let can_paste = clipboard_has_files() || clipboard_has_image();
    let mut m = MenuModel::default();
    let sel_count = desktop_selected_count();
    // De-duplicated (user request): Refresh/Copy/Paste/Screenshot live
    // ONLY in the top quick tiles; Terminal lives ONLY in the main
    // menu below (with its submenu). Nothing appears twice.
    m.tiles = Vec::new();
    if cfg.visible("refresh") {
        m.tiles.push(Item::row("Refresh", Icon::Refresh, Action::Refresh));
    }
    if cfg.visible("copy") {
        let mut c = Item::row("Copy", Icon::Copy, Action::CopySel);
        c.disabled = sel_count <= 0;
        m.tiles.push(c);
    }
    if cfg.visible("paste") {
        let mut p = Item::row("Paste", Icon::Paste, Action::Paste);
        p.disabled = !can_paste;
        m.tiles.push(p);
    }
    m.tiles.push(Item::row("Screenshot", Icon::Camera, Action::Screenshot));

    let vs = view_state();
    let mut main: Vec<Item> = Vec::new();
    if cfg.visible("view") {
        let mut large = Item::row("Large icons", Icon::Eye, Action::ViewLarge);
        let mut medium = Item::row("Medium icons", Icon::Eye, Action::ViewMedium);
        let mut small = Item::row("Small icons", Icon::Eye, Action::ViewSmall);
        large.check = vs.icon_size >= 72;
        medium.check = (40..72).contains(&vs.icon_size);
        small.check = vs.icon_size < 40;
        let mut show = Item::row("Show desktop icons", Icon::Eye, Action::ViewShowIcons);
        show.check = vs.icons_shown;
        let mut arrange =
            Item::row("Auto arrange icons", Icon::Sort, Action::ViewAutoArrange);
        arrange.check = vs.auto_arrange;
        main.push(Item::sub(
            "View",
            Icon::Eye,
            vec![large, medium, small, Item::sep(), show, arrange],
        ));
    }
    if cfg.visible("sort") {
        let sort_item = |label: &str, action: Action, pid: u32, fmtid: u128| {
            let mut it = Item::row(label, Icon::Sort, action);
            if let Some((f, p, _)) = vs.sort_key {
                it.check = f == windows::core::GUID::from_u128(fmtid) && p == pid;
            }
            it
        };
        main.push(Item::sub(
            "Sort by",
            Icon::Sort,
            vec![
                sort_item("Name", Action::SortName, 10, 0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
                sort_item("Size", Action::SortSize, 12, 0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
                sort_item("Item type", Action::SortType, 11, 0x28636AA6_953D_11D2_B5D6_00C04FD918D0),
                sort_item("Date modified", Action::SortDate, 14, 0xB725F130_47EF_101A_A5F1_02608C9EEBAC),
            ],
        ));
    }
    if !main.is_empty() {
        main.push(Item::sep());
    }
    if cfg.visible("undo") {
        main.push(Item::row("Undo Delete", Icon::Undo, Action::Undo).key("Ctrl+Z"));
    }
    if cfg.visible("selectall") {
        main.push(
            Item::row("Select all icons", Icon::Select, Action::SelectAll).key("Ctrl+A"),
        );
    }
    main.push(Item::sep());
    if cfg.visible("terminal") {
        main.push(Item::sub(
            "Open in Terminal",
            Icon::Terminal,
            vec![
                Item::row("Windows Terminal", Icon::Terminal, Action::TermWt),
                Item::row("PowerShell", Icon::Terminal, Action::TermPs),
                Item::row("Command Prompt", Icon::Terminal, Action::TermCmd),
                Item::row("Windows Terminal (Admin)", Icon::Terminal, Action::TermAdmin),
            ],
        ));
    }
    if cfg.visible("new") {
        main.push(Item::sub(
            "New",
            Icon::Plus,
            vec![
                Item::row("Folder", Icon::Folder, Action::NewFolder),
                Item::row("Shortcut", Icon::Link, Action::NewShortcut),
                Item::row("Text Document", Icon::Doc, Action::NewText),
                Item::row("Markdown Document", Icon::Md, Action::NewMd),
                Item::row("HTML Document", Icon::Html, Action::NewHtml),
                Item::row("Bitmap image", Icon::Image, Action::NewBitmap),
                Item::row("Compressed (zipped) Folder", Icon::Zip, Action::NewZip),
            ],
        ));
    }
    if cfg.visible("goto") {
        main.push(Item::sub(
            "Go To",
            Icon::Goto,
            vec![
                Item::row("Downloads", Icon::Download, Action::GotoDownloads),
                Item::row("Documents", Icon::Doc, Action::GotoDocuments),
                Item::row("Pictures", Icon::Image, Action::GotoPictures),
                Item::row("Desktop", Icon::Monitor, Action::GotoDesktop),
                Item::row("Home", Icon::Home, Action::GotoHome),
                Item::row("This PC", Icon::Pc, Action::GotoThisPc),
            ],
        ));
    }
    if cfg.visible("clipboard") {
        main.push(
            Item::row("Clipboard history", Icon::Clipboard, Action::Clipboard).key("Win+V"),
        );
    }
    if cfg.visible("recent") {
        main.push(Item::row("Recent files", Icon::Clock, Action::Recent));
    }
    if cfg.visible("copypath") {
        main.push(Item::row("Copy desktop path", Icon::Copy, Action::CopyPath));
    }
    let mut clean: Vec<Item> = Vec::new();
    for it in main {
        if it.sep && (clean.is_empty() || clean.last().map(|i| i.sep).unwrap_or(false)) {
            continue;
        }
        clean.push(it);
    }
    while clean.last().map(|i| i.sep).unwrap_or(false) {
        clean.pop();
    }
    m.islands.push(Vec::new());
    m.islands.push(clean);

    let mut sys: Vec<Item> = Vec::new();
    if cfg.visible("nextwall") {
        let mut nw = Item::sub(
            "Next wallpaper",
            Icon::Wallpaper,
            vec![Item::row("Next (shuffle)", Icon::Refresh, Action::NextWall)],
        );
        nw.action = Action::NextWall;
        sys.push(nw);
    }
    if cfg.visible("personalize") {
        sys.push(Item::row("Personalize", Icon::Palette, Action::Personalize));
    }
    if cfg.visible("display") {
        sys.push(Item::row("Display settings", Icon::Monitor, Action::Display));
    }
    if cfg.visible("recycle") {
        // Submenu, not a direct delete (user feedback v1.3.2):
        // "Open Recycle Bin" first so the user can look, then
        // "Empty Recycle Bin..." which still asks confirmation.
        let mut count = 0i64;
        unsafe {
            let mut info = SHQUERYRBINFO {
                cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
                ..Default::default()
            };
            if SHQueryRecycleBinW(PCWSTR::null(), &mut info).is_ok() {
                count = info.i64NumItems;
            }
        }
        let mut empty = Item::row("Empty Recycle Bin...", Icon::Trash, Action::Recycle);
        if count > 0 {
            empty.key = format!("{count} item(s)");
        } else {
            empty.disabled = true;
            empty.key = "Empty".to_string();
        }
        let mut bin = Item::sub(
            "Recycle Bin",
            Icon::Trash,
            vec![
                Item::row("Open Recycle Bin", Icon::Folder, Action::RecycleOpen),
                empty,
            ],
        );
        bin.key = if count > 0 {
            format!("{count} item(s)")
        } else {
            "Empty".to_string()
        };
        sys.push(bin);
    }
    if cfg.visible("systools") {
        sys.push(Item::sub(
            "System Tools",
            Icon::Tools,
            vec![
                Item::row("Task Manager", Icon::Activity, Action::TaskMgr),
                Item::row("Device Manager", Icon::Chip, Action::DevMgr),
                Item::row("Services", Icon::List, Action::Services),
                Item::row("Disk Cleanup", Icon::Disk, Action::DiskClean),
                Item::row("Registry Editor", Icon::Key, Action::RegEdit),
            ],
        ));
    }
    if cfg.visible("power") {
        sys.push(Item::sub(
            "Power",
            Icon::Power,
            vec![
                Item::row("Lock", Icon::Lock, Action::Lock),
                Item::row("Sleep", Icon::Moon, Action::Sleep),
                Item::row("Restart", Icon::Restart, Action::Restart),
                Item::row("Shut down", Icon::Shutdown, Action::Shutdown),
            ],
        ));
    }
    sys.push(Item::row("PIP MENU settings", Icon::Gear, Action::Settings));
    // Pinned favourite apps: right-side vertical column (index 2),
    // top to bottom. Always present; last tile pins a new app.
    {
        let mut mine = Vec::new();
        for s in cfg.shortcuts.iter().take(10) {
            let mut it = Item::row(&s.name, Icon::Star, Action::Shortcut);
            it.data = s.path.clone();
            mine.push(it);
        }
        mine.push(Item::row("Pin app", Icon::Plus, Action::PinApp));
        m.islands.push(mine);
    }
    m.islands.push(sys);
    let mut used = Vec::new();
    for i in 1..m.islands.len() {
        assign_mnemonic_list(&mut m.islands[i], &mut used);
    }
    m
}
fn item_matches(it: &Item, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    if it.label.to_lowercase().contains(q) {
        return true;
    }
    it.sub
        .iter()
        .any(|s| !s.sep && s.label.to_lowercase().contains(q))
}

// ------------------------------------------------------------- GDI+ layer --
const PX_PARGB: i32 = 925707; // PixelFormat32bppPARGB
const PX_ARGB: i32 = 2498570; // PixelFormat32bppARGB
fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}
struct GpBitmapWrap {
    bmp: *mut GpBitmap,
    w: i32,
    h: i32,
}
impl Drop for GpBitmapWrap {
    fn drop(&mut self) {
        unsafe {
            if !self.bmp.is_null() {
                let _ = GdipDisposeImage(self.bmp as *mut GpImage);
            }
        }
    }
}
struct Gfx {
    g: *mut GpGraphics,
}
impl Drop for Gfx {
    fn drop(&mut self) {
        unsafe {
            if !self.g.is_null() {
                let _ = GdipDeleteGraphics(self.g);
            }
        }
    }
}
struct Path {
    p: *mut GpPath,
}
impl Drop for Path {
    fn drop(&mut self) {
        unsafe {
            if !self.p.is_null() {
                let _ = GdipDeletePath(self.p);
            }
        }
    }
}
impl Path {
    fn round_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Path {
        unsafe {
            let mut p: *mut GpPath = null_mut();
            let _ = GdipCreatePath(FillModeAlternate, &mut p);
            let r = r.min(w.min(h) / 2.0);
            let _ = GdipAddPathArc(p, x, y, r * 2.0, r * 2.0, 180.0, 90.0);
            let _ = GdipAddPathArc(p, x + w - r * 2.0, y, r * 2.0, r * 2.0, 270.0, 90.0);
            let _ = GdipAddPathArc(p, x + w - r * 2.0, y + h - r * 2.0, r * 2.0, r * 2.0, 0.0, 90.0);
            let _ = GdipAddPathArc(p, x, y + h - r * 2.0, r * 2.0, r * 2.0, 90.0, 90.0);
            let _ = GdipClosePathFigure(p);
            Path { p }
        }
    }
}
enum Brush {
    Solid(*mut GpSolidFill),
    Linear(*mut GpLineGradient),
}
impl Drop for Brush {
    fn drop(&mut self) {
        unsafe {
            match self {
                Brush::Solid(b) => {
                    let _ = GdipDeleteBrush(*b as *mut GpBrush);
                }
                Brush::Linear(b) => {
                    let _ = GdipDeleteBrush(*b as *mut GpBrush);
                }
            }
        }
    }
}
impl Brush {
    fn solid(color: u32) -> Brush {
        unsafe {
            let mut b: *mut GpSolidFill = null_mut();
            let _ = GdipCreateSolidFill(color, &mut b);
            Brush::Solid(b)
        }
    }
    fn linear(x1: f32, y1: f32, x2: f32, y2: f32, c1: u32, c2: u32) -> Brush {
        unsafe {
            let mut b: *mut GpLineGradient = null_mut();
            let p1 = PointF { X: x1, Y: y1 };
            let p2 = PointF { X: x2, Y: y2 };
            let _ = GdipCreateLineBrush(&p1, &p2, c1, c2, WrapModeTileFlipXY, &mut b);
            Brush::Linear(b)
        }
    }
    fn ptr(&self) -> *mut GpBrush {
        match self {
            Brush::Solid(b) => *b as *mut GpBrush,
            Brush::Linear(b) => *b as *mut GpBrush,
        }
    }
}
struct Pen {
    p: *mut GpPen,
}
impl Drop for Pen {
    fn drop(&mut self) {
        unsafe {
            if !self.p.is_null() {
                let _ = GdipDeletePen(self.p);
            }
        }
    }
}
impl Pen {
    fn new(color: u32, width: f32) -> Pen {
        unsafe {
            let mut p: *mut GpPen = null_mut();
            let _ = GdipCreatePen1(color, width, UnitPixel, &mut p);
            let _ = GdipSetPenLineCap197819(p, LineCapRound, LineCapRound, DashCapRound);
            let _ = GdipSetPenLineJoin(p, LineJoinRound);
            Pen { p }
        }
    }
    fn dash(self) -> Pen {
        unsafe {
            let _ = GdipSetPenDashStyle(self.p, DashStyleDash);
        }
        self
    }
}
impl Gfx {
    fn from_hdc(hdc: HDC) -> Option<Gfx> {
        unsafe {
            let mut g: *mut GpGraphics = null_mut();
            if GdipCreateFromHDC(hdc, &mut g).0 != 0 || g.is_null() {
                return None;
            }
            let _ = GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let _ = GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
            let _ = GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            Some(Gfx { g })
        }
    }
    fn from_bitmap(bmp: &GpBitmapWrap) -> Option<Gfx> {
        unsafe {
            let mut g: *mut GpGraphics = null_mut();
            if GdipGetImageGraphicsContext(bmp.bmp as *mut GpImage, &mut g).0 != 0 {
                return None;
            }
            let _ = GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let _ = GdipSetTextRenderingHint(g, TextRenderingHintAntiAlias);
            let _ = GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
            Some(Gfx { g })
        }
    }
    fn clear(&self, color: u32) {
        unsafe {
            let _ = GdipGraphicsClear(self.g, color);
        }
    }
    fn fill_path(&self, brush: &Brush, path: &Path) {
        unsafe {
            let _ = GdipFillPath(self.g, brush.ptr(), path.p);
        }
    }
    fn draw_path(&self, pen: &Pen, path: &Path) {
        unsafe {
            let _ = GdipDrawPath(self.g, pen.p, path.p);
        }
    }
    fn fill_rect(&self, brush: &Brush, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let _ = GdipFillRectangle(self.g, brush.ptr(), x, y, w, h);
        }
    }
    fn line(&self, pen: &Pen, x1: f32, y1: f32, x2: f32, y2: f32) {
        unsafe {
            let _ = GdipDrawLine(self.g, pen.p, x1, y1, x2, y2);
        }
    }
    fn ellipse(&self, pen: &Pen, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let _ = GdipDrawEllipse(self.g, pen.p, x, y, w, h);
        }
    }
    fn fill_ellipse(&self, brush: &Brush, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let _ = GdipFillEllipse(self.g, brush.ptr(), x, y, w, h);
        }
    }
    fn rect(&self, pen: &Pen, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let _ = GdipDrawRectangle(self.g, pen.p, x, y, w, h);
        }
    }
    fn arc(&self, pen: &Pen, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) {
        unsafe {
            let _ = GdipDrawArc(self.g, pen.p, x, y, w, h, start, sweep);
        }
    }
    fn draw_image(&self, bmp: &GpBitmapWrap, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            let _ = GdipDrawImageRect(self.g, bmp.bmp as *mut GpImage, x, y, w, h);
        }
    }
    fn save(&self) -> u32 {
        unsafe {
            let mut state = 0u32;
            let _ = GdipSaveGraphics(self.g, &mut state);
            state
        }
    }
    fn restore(&self, state: u32) {
        unsafe {
            let _ = GdipRestoreGraphics(self.g, state);
        }
    }
    fn translate(&self, x: f32, y: f32) {
        unsafe {
            let _ = GdipTranslateWorldTransform(self.g, x, y, MatrixOrderPrepend);
        }
    }
    fn scale(&self, sx: f32, sy: f32) {
        unsafe {
            let _ = GdipScaleWorldTransform(self.g, sx, sy, MatrixOrderPrepend);
        }
    }
    fn set_clip_path(&self, path: &Path) {
        unsafe {
            let _ = GdipSetClipPath(self.g, path.p, CombineModeReplace);
        }
    }
}
// Font cache (family objects intentionally kept for process lifetime).
struct FontCache {
    fonts: HashMap<(i32, bool), *mut GpFont>,
    family: *mut GpFontFamily,
}
impl FontCache {
    fn new() -> FontCache {
        FontCache {
            fonts: HashMap::new(),
            family: null_mut(),
        }
    }
    fn font(&mut self, px: f32, bold: bool) -> *mut GpFont {
        let key = ((px * 10.0) as i32, bold);
        if let Some(f) = self.fonts.get(&key) {
            return *f;
        }
        unsafe {
            if self.family.is_null() {
                let mut fam: *mut GpFontFamily = null_mut();
                let _ = GdipCreateFontFamilyFromName(w!("Segoe UI Variable"), null_mut(), &mut fam);
                if fam.is_null() {
                    let _ = GdipCreateFontFamilyFromName(w!("Segoe UI"), null_mut(), &mut fam);
                }
                self.family = fam;
            }
            let mut font: *mut GpFont = null_mut();
            let style = if bold { FontStyleBold } else { FontStyleRegular };
            let _ = GdipCreateFont(self.family, px, style.0, UnitPixel, &mut font);
            self.fonts.insert(key, font);
            font
        }
    }
}
#[derive(Clone, Copy, Default)]
struct RF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
impl RF {
    fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}
fn draw_text(
    gfx: &Gfx,
    fonts: &mut FontCache,
    text: &str,
    r: RF,
    px: f32,
    bold: bool,
    color: u32,
    align: StringAlignment,
) {
    unsafe {
        let font = fonts.font(px, bold);
        let mut fmt: *mut GpStringFormat = null_mut();
        let _ = GdipCreateStringFormat(0, 0, &mut fmt);
        let _ = GdipSetStringFormatAlign(fmt, align);
        let _ = GdipSetStringFormatLineAlign(fmt, StringAlignmentCenter);
        let _ = GdipSetStringFormatTrimming(fmt, StringTrimmingEllipsisCharacter);
        let _ = GdipSetStringFormatFlags(fmt, StringFormatFlagsNoWrap.0);
        let brush = Brush::solid(color);
        let rect = RectF {
            X: r.x,
            Y: r.y,
            Width: r.w,
            Height: r.h,
        };
        let _ = GdipDrawString(
            gfx.g,
            pcw(&wide(text)),
            -1,
            font,
            &rect,
            fmt,
            brush.ptr(),
        );
        let _ = GdipDeleteStringFormat(fmt);
    }
}
fn measure_text(gfx: &Gfx, fonts: &mut FontCache, text: &str, px: f32) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    unsafe {
        let font = fonts.font(px, false);
        let mut fmt: *mut GpStringFormat = null_mut();
        let _ = GdipCreateStringFormat(0, 0, &mut fmt);
        let _ = GdipSetStringFormatFlags(fmt, StringFormatFlagsNoWrap.0);
        let layout = RectF {
            X: 0.0,
            Y: 0.0,
            Width: 10000.0,
            Height: 100.0,
        };
        let mut box_ = RectF::default();
        let _ = GdipMeasureString(
            gfx.g,
            pcw(&wide(text)),
            -1,
            font,
            &layout,
            fmt,
            &mut box_,
            null_mut(),
            null_mut(),
        );
        let _ = GdipDeleteStringFormat(fmt);
        box_.Width
    }
}

// Microsoft Fluent UI System Icons, FILLED variants (MIT licence) embedded
// as path data in src/icons.rs (24x24 viewBox). Drawn FILLED with GDI+
// scaled into an exact square box centred on (cx, cy), so every icon has the
// same visual size, padding and optical centre at any DPI.
fn draw_icon(gfx: &Gfx, id: Icon, cx: f32, cy: f32, size: f32, color: u32) {
    let d = icons::icon_path(id);
    let st = gfx.save();
    gfx.translate(cx - size / 2.0, cy - size / 2.0);
    let u = size / 24.0;
    gfx.scale(u, u);
    let brush = Brush::solid(color);
    unsafe {
        let mut p: *mut GpPath = null_mut();
        if GdipCreatePath(FillModeAlternate, &mut p).0 == 0 && !p.is_null() {
            svg_path_to_gdiplus(p, d);
            let _ = GdipFillPath(gfx.g, brush.ptr(), p);
            let _ = GdipDeletePath(p);
        }
    }
    gfx.restore(st);
}

// Minimal SVG path parser for the Lucide subset: M/m L/l H/h V/v C/c A/a Z/z.
// Arcs are converted to cubic Beziers (standard endpoint->centre method).
fn svg_path_to_gdiplus(path: *mut GpPath, d: &str) {
    let b = d.as_bytes();
    let mut i = 0usize;
    let mut cmd = b'M';
    let (mut cx, mut cy) = (0.0f32, 0.0f32); // current point
    let (mut sx, mut sy) = (0.0f32, 0.0f32); // subpath start
    let mut have_point = false;
    let skip_sep = |i: &mut usize| {
        while *i < b.len() && (b[*i] == b' ' || b[*i] == b',' || b[*i] == b'\t') {
            *i += 1;
        }
    };
    let read_num = |i: &mut usize| -> Option<f32> {
        skip_sep(i);
        let start = *i;
        if *i < b.len() && (b[*i] == b'-' || b[*i] == b'+') {
            *i += 1;
        }
        let mut dot = false;
        while *i < b.len() && (b[*i].is_ascii_digit() || (b[*i] == b'.' && !dot)) {
            if b[*i] == b'.' {
                dot = true;
            }
            *i += 1;
        }
        if *i == start {
            return None;
        }
        d[start..*i].parse::<f32>().ok()
    };
    let read_flag = |i: &mut usize| -> f32 {
        skip_sep(i);
        if *i < b.len() && (b[*i] == b'0' || b[*i] == b'1') {
            let v = (b[*i] - b'0') as f32;
            *i += 1;
            v
        } else {
            read_num(i).unwrap_or(0.0)
        }
    };
    unsafe {
        while i < b.len() {
            skip_sep(&mut i);
            if i >= b.len() {
                break;
            }
            if b[i].is_ascii_alphabetic() {
                cmd = b[i];
                i += 1;
                if cmd == b'Z' || cmd == b'z' {
                    if have_point {
                        let _ = GdipClosePathFigure(path);
                        cx = sx;
                        cy = sy;
                    }
                    continue;
                }
            }
            let rel = cmd.is_ascii_lowercase();
            match cmd.to_ascii_uppercase() {
                b'M' => {
                    let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else { break };
                    let (x, y) = if rel && have_point { (cx + x, cy + y) } else { (x, y) };
                    let _ = GdipStartPathFigure(path);
                    cx = x;
                    cy = y;
                    sx = x;
                    sy = y;
                    have_point = true;
                    // Subsequent coordinate pairs are implicit linetos.
                    cmd = if rel { b'l' } else { b'L' };
                }
                b'L' => {
                    let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else { break };
                    let (x, y) = if rel { (cx + x, cy + y) } else { (x, y) };
                    let _ = GdipAddPathLine(path, cx, cy, x, y);
                    cx = x;
                    cy = y;
                }
                b'H' => {
                    let Some(x) = read_num(&mut i) else { break };
                    let x = if rel { cx + x } else { x };
                    let _ = GdipAddPathLine(path, cx, cy, x, cy);
                    cx = x;
                }
                b'V' => {
                    let Some(y) = read_num(&mut i) else { break };
                    let y = if rel { cy + y } else { y };
                    let _ = GdipAddPathLine(path, cx, cy, cx, y);
                    cy = y;
                }
                b'C' => {
                    let vals: Vec<f32> = (0..6).filter_map(|_| read_num(&mut i)).collect();
                    if vals.len() < 6 {
                        break;
                    }
                    let (mut x1, mut y1, mut x2, mut y2, mut x, mut y) =
                        (vals[0], vals[1], vals[2], vals[3], vals[4], vals[5]);
                    if rel {
                        x1 += cx; y1 += cy; x2 += cx; y2 += cy; x += cx; y += cy;
                    }
                    let _ = GdipAddPathBezier(path, cx, cy, x1, y1, x2, y2, x, y);
                    cx = x;
                    cy = y;
                }
                b'A' => {
                    let (Some(rx), Some(ry)) = (read_num(&mut i), read_num(&mut i)) else { break };
                    let _rot = read_num(&mut i).unwrap_or(0.0);
                    let large = read_flag(&mut i) != 0.0;
                    let sweep = read_flag(&mut i) != 0.0;
                    let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else { break };
                    let (x, y) = if rel { (cx + x, cy + y) } else { (x, y) };
                    arc_to_beziers(path, cx, cy, rx.abs(), ry.abs(), large, sweep, x, y);
                    cx = x;
                    cy = y;
                }
                _ => break,
            }
        }
    }
}

fn arc_to_beziers(
    path: *mut GpPath,
    x1: f32,
    y1: f32,
    mut rx: f32,
    mut ry: f32,
    large: bool,
    sweep: bool,
    x2: f32,
    y2: f32,
) {
    if rx < 0.001 || ry < 0.001 || (x1 == x2 && y1 == y2) {
        unsafe {
            let _ = GdipAddPathLine(path, x1, y1, x2, y2);
        }
        return;
    }
    // Endpoint -> centre parametrisation (rotation = 0 in all Lucide icons).
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let lambda = dx * dx / (rx * rx) + dy * dy / (ry * ry);
    if lambda > 1.0 {
        let s = lambda.sqrt();
        rx *= s;
        ry *= s;
    }
    let num = rx * rx * ry * ry - rx * rx * dy * dy - ry * ry * dx * dx;
    let den = rx * rx * dy * dy + ry * ry * dx * dx;
    let mut co = if den > 0.0 { (num / den).max(0.0).sqrt() } else { 0.0 };
    if large == sweep {
        co = -co;
    }
    let cxp = co * rx * dy / ry;
    let cyp = -co * ry * dx / rx;
    let ccx = cxp + (x1 + x2) / 2.0;
    let ccy = cyp + (y1 + y2) / 2.0;
    let ang = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = ux * vx + uy * vy;
        let len = (ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt();
        let mut a = (dot / len).clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 {
            a = -a;
        }
        a
    };
    let ux = (dx - cxp) / rx;
    let uy = (dy - cyp) / ry;
    let vx = (-dx - cxp) / rx;
    let vy = (-dy - cyp) / ry;
    let start = ang(1.0, 0.0, ux, uy);
    let mut delta = ang(ux, uy, vx, vy);
    if !sweep && delta > 0.0 {
        delta -= 2.0 * std::f32::consts::PI;
    }
    if sweep && delta < 0.0 {
        delta += 2.0 * std::f32::consts::PI;
    }
    let segs = ((delta.abs() / (std::f32::consts::PI / 2.0)).ceil() as i32).max(1);
    let step = delta / segs as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let (mut px, mut py) = (x1, y1);
    for n in 1..=segs {
        let a1 = start + step * (n - 1) as f32;
        let a2 = start + step * n as f32;
        let (s1, c1) = (a1.sin(), a1.cos());
        let (s2, c2) = (a2.sin(), a2.cos());
        let ex = ccx + rx * c2;
        let ey = ccy + ry * s2;
        unsafe {
            let _ = GdipAddPathBezier(
                path,
                px,
                py,
                px - k * rx * s1,
                py + k * ry * c1,
                ex + k * rx * s2,
                ey - k * ry * c2,
                ex,
                ey,
            );
        }
        px = ex;
        py = ey;
    }
}

struct Wallpaper {
    path: String,
    thumb: Option<GpBitmapWrap>,
    tried: bool,
}
fn set_wallpaper_file(path: &str) -> bool {
    unsafe {
        let ok = SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            Some(pcw(&wide(path)).0 as *mut c_void),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .is_ok();
        log(&format!("wallpaper set {}: {}", if ok { "ok" } else { "FAILED" }, path));
        ok
    }
}
fn scan_wallpapers(app: &mut App) {
    log("wallpaper: scan start");
    // Live from Windows: current wallpaper folder (registry), Pictures,
    // Windows stock wallpapers, Themes cache. Capped, deduped.
    let cur = reg_get_string(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WallPaper");
    app.wall_current = cur.clone();
    let mut dirs: Vec<String> = Vec::new();
    if let Some(i) = cur.rfind(['\\', '/']) {
        dirs.push(cur[..i].to_string());
    }
    unsafe {
        let mut buf = [0u16; MAX_PATH as usize];
        if SHGetFolderPathW(None, CSIDL_MYPICTURES as i32, None, 0, &mut buf).is_ok() {
            let pics = from_wide(buf.as_ptr());
            dirs.push(format!("{pics}\\Wallpapers"));
            dirs.push(pics);
        }
        if let Ok(windir) = std::env::var("WINDIR") {
            dirs.push(format!("{windir}\\Web\\Wallpaper"));
        }
    }
    dirs.push(format!("{}\\Microsoft\\Windows\\Themes", {
        let d = appdata_dir();
        d.trim_end_matches("\\PIP MENU").to_string()
    }));
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<Wallpaper> = Vec::new();
    let mut sources = 0;
    fn collect(dir: &str, depth: i32, seen: &mut Vec<String>, out: &mut Vec<Wallpaper>) {
        if out.len() >= 24 {
            return;
        }
        if let Ok(rd) = std::fs::read_dir(dir) {
            // Cap entries examined so a huge folder can't stall hover.
            let mut entries: Vec<_> = rd.flatten().take(400).collect();
            entries.sort_by_key(|e| e.path().to_string_lossy().to_lowercase());
            for e in entries {
                if out.len() >= 24 {
                    return;
                }
                let p = e.path();
                if p.is_dir() {
                    if depth > 0 {
                        collect(&p.to_string_lossy(), depth - 1, seen, out);
                    }
                    continue;
                }
                let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                // Skip huge files (screenshots/RAW exports in Pictures):
                // decoding them for a 104px thumb is slow and risky.
                let too_big = e.metadata().map(|m| m.len() > 40 * 1024 * 1024).unwrap_or(true);
                if !too_big && ["jpg", "jpeg", "png", "bmp"].contains(&ext.as_str()) {
                    let path = p.to_string_lossy().to_string();
                    let key = path.to_lowercase();
                    if !seen.contains(&key) {
                        seen.push(key);
                        out.push(Wallpaper { path, thumb: None, tried: false });
                    }
                }
            }
        }
    }
    for d in &dirs {
        let before = out.len();
        collect(d, 1, &mut seen, &mut out);
        if out.len() > before {
            sources += 1;
        }
    }
    // Current wallpaper first so it is easy to spot.
    out.sort_by_key(|w| !w.path.eq_ignore_ascii_case(&cur));
    log(&format!(
        "wallpaper thumbnails: {} found from {} source folder(s); current={}",
        out.len(),
        sources,
        cur
    ));
    // Keep already-decoded thumbs for paths we still have.
    // v1.3 CRASH FIX: v1.2 copied the raw bitmap handle into the new
    // entry and called forget() on a *copy* of the wrapper, but the
    // original wrapper in `old` still dropped at end of scope and
    // disposed the bitmap - leaving the new entry holding a disposed
    // GDI+ image. Drawing it on the next hover crashed the app.
    // Now ownership truly moves via Option::take().
    let mut old = std::mem::take(&mut app.wallpapers);
    let mut kept = 0;
    for w in out.iter_mut() {
        if let Some(o) = old.iter_mut().find(|o| o.path.eq_ignore_ascii_case(&w.path)) {
            if o.thumb.is_some() {
                w.thumb = o.thumb.take();
                w.tried = true;
                kept += 1;
            } else if o.tried {
                w.tried = true; // known-bad file: do not retry every hover
            }
        }
    }
    drop(old); // disposes only thumbs whose paths disappeared
    app.wallpapers = out;
    log(&format!("wallpaper: scan done, {} kept cached thumbs", kept));
}
fn decode_thumb(path: &str) -> Option<GpBitmapWrap> {
    // Bulletproof (v1.3): any panic or bad file yields None (placeholder
    // tile), never a dead app. Uses GDI+ thumbnail decode so a 4K/8K
    // wallpaper is never fully decoded just for a 104x64 tile.
    let path_owned = path.to_string();
    match catch_unwind(AssertUnwindSafe(move || decode_thumb_inner(&path_owned))) {
        Ok(r) => r,
        Err(_) => {
            log(&format!("wallpaper: decode PANIC caught, skipping {path}"));
            None
        }
    }
}
fn decode_thumb_inner(path: &str) -> Option<GpBitmapWrap> {
    unsafe {
        let mut img: *mut GpBitmap = null_mut();
        let st = GdipCreateBitmapFromFile(pcw(&wide(path)), &mut img);
        if st.0 != 0 || img.is_null() {
            log(&format!("wallpaper: decode open failed (status {}) {path}", st.0));
            return None;
        }
        let (mut iw, mut ih) = (0u32, 0u32);
        let _ = GdipGetImageWidth(img as *mut GpImage, &mut iw);
        let _ = GdipGetImageHeight(img as *mut GpImage, &mut ih);
        if iw == 0 || ih == 0 || iw > 20000 || ih > 20000 {
            log(&format!("wallpaper: decode bad dimensions {iw}x{ih} {path}"));
            let _ = GdipDisposeImage(img as *mut GpImage);
            return None;
        }
        let (tw, th) = (208i32, 128i32);
        // Prefer the embedded/scaled thumbnail (fast, low memory).
        let mut thumb: *mut GpImage = null_mut();
        let tst = GdipGetImageThumbnail(
            img as *mut GpImage,
            tw as u32,
            th as u32,
            &mut thumb,
            0,
            null_mut(),
        );
        let (src, sw, sh, src_is_thumb) = if tst.0 == 0 && !thumb.is_null() {
            let (mut w2, mut h2) = (0u32, 0u32);
            let _ = GdipGetImageWidth(thumb, &mut w2);
            let _ = GdipGetImageHeight(thumb, &mut h2);
            if w2 == 0 || h2 == 0 {
                let _ = GdipDisposeImage(thumb);
                (img, iw, ih, false)
            } else {
                (thumb as *mut GpBitmap, w2, h2, true)
            }
        } else {
            if !thumb.is_null() {
                let _ = GdipDisposeImage(thumb);
            }
            // Fallback full decode only for sane sizes.
            if iw > 8000 || ih > 8000 {
                log(&format!("wallpaper: thumbnail failed, image too large {iw}x{ih} {path}"));
                let _ = GdipDisposeImage(img as *mut GpImage);
                return None;
            }
            (img, iw, ih, false)
        };
        let mut bmp: *mut GpBitmap = null_mut();
        let _ = GdipCreateBitmapFromScan0(tw, th, 0, PX_ARGB, None, &mut bmp);
        if bmp.is_null() {
            if src_is_thumb {
                let _ = GdipDisposeImage(src as *mut GpImage);
            }
            let _ = GdipDisposeImage(img as *mut GpImage);
            return None;
        }
        let wrap = GpBitmapWrap { bmp, w: tw, h: th };
        if let Some(g) = Gfx::from_bitmap(&wrap) {
            // Centre-crop via SOURCE rect: destination is always
            // exactly 208x128, so extreme aspect ratios (1x8000)
            // can never create a megapixel destination draw.
            let target = tw as f32 / th as f32;
            let (mut sx, mut sy, mut cw, mut ch) = (0.0f32, 0.0f32, sw as f32, sh as f32);
            if sw as f32 / sh.max(1) as f32 > target {
                cw = sh as f32 * target;
                sx = (sw as f32 - cw) / 2.0;
            } else {
                ch = sw as f32 / target;
                sy = (sh as f32 - ch) / 2.0;
            }
            let _ = GdipDrawImageRectRect(
                g.g,
                src as *mut GpImage,
                0.0,
                0.0,
                tw as f32,
                th as f32,
                sx,
                sy,
                cw.max(1.0),
                ch.max(1.0),
                UnitPixel,
                null_mut(),
                0,
                null_mut(),
            );
        }
        if src_is_thumb {
            let _ = GdipDisposeImage(src as *mut GpImage);
        }
        let _ = GdipDisposeImage(img as *mut GpImage);
        Some(wrap)
    }
}
// -------------------------------------------------------------- app state --
struct App {
    cfg: Config,
    main_wnd: HWND,
    menu_wnd: HWND,
    sub_wnd: HWND,
    settings_wnd: HWND,
    menu_open: bool,
    closing: bool,
    open_tick: u32,
    close_tick: u32,
    anchor: POINT,
    prev_fg: HWND,
    dpi_scale: f32,
    scale: f32,
    model: MenuModel,
    view: Vec<Vec<Item>>,
    query: String,
    island_rects: Vec<RF>,
    row_rects: Vec<Vec<RF>>,
    search_rect: RF,
    tile_rects: Vec<RF>,
    tile_dim: Vec<bool>,
    win_w: i32,
    win_h: i32,
    win_pos: POINT,
    hover_island: i32,
    hover_row: i32,
    hover_tile: i32,
    pill: RF,
    pill_init: bool,
    pressed: bool,
    caret_on: bool,
    search_focused: bool,
    caret_tick: u32,
    backdrop: Option<GpBitmapWrap>,
    glass_dark: bool,
    sub_backdrop: Option<GpBitmapWrap>,
    sub_items: Vec<Item>,
    sub_row_rects: Vec<RF>,
    sub_island: RF,
    sub_w: i32,
    sub_h: i32,
    sub_pos: POINT,
    sub_hover: i32,
    sub_for_island: i32,
    sub_for_row: i32,
    sub_open: bool,
    sub_keyboard: bool,
    sub_open_tick: u32,
    hover_since: u32,
    sub_close_at: u32,
    mouse_in_sub: bool,
    dirty: bool,
    hit: HitCache,
    down_pt: POINT,
    down_on_desktop: bool,
    quitting: bool,
    last_heartbeat_log: u32,
    tray: NOTIFYICONDATAW,
    fonts: FontCache,
    shadow_cache: HashMap<(i32, i32), GpBitmapWrap>,
    edit_shortcuts: Vec<Shortcut>,
    // v1.2 settings panel state
    set_section: i32,
    set_hover: i32,
    set_drag: i32,
    set_regions: Vec<(i32, RF)>,
    set_backdrop: Option<GpBitmapWrap>,
    set_canvas: Option<GpBitmapWrap>,
    logo_bmp: Option<GpBitmapWrap>,
    set_scale: f32,
    set_startup: bool,
    set_brush: HBRUSH,
    sub_wallpaper: bool,
    wallpapers: Vec<Wallpaper>,
    wall_current: String,
    wall_hover: i32,
    icon_rects: Vec<(i32, i32, i32, i32)>,
    icon_cache_tick: u32,
    ui_font: HFONT,
    ui_font_bold: HFONT,
    taskbar_created_msg: u32,
}
impl App {
    fn new() -> App {
        App {
            cfg: Config::default(),
            main_wnd: HWND::default(),
            menu_wnd: HWND::default(),
            sub_wnd: HWND::default(),
            settings_wnd: HWND::default(),
            menu_open: false,
            closing: false,
            open_tick: 0,
            close_tick: 0,
            anchor: POINT::default(),
            prev_fg: HWND::default(),
            dpi_scale: 1.0,
            scale: 1.0,
            model: MenuModel::default(),
            view: Vec::new(),
            query: String::new(),
            island_rects: Vec::new(),
            row_rects: Vec::new(),
            search_rect: RF::default(),
            tile_rects: Vec::new(),
            tile_dim: Vec::new(),
            win_w: 0,
            win_h: 0,
            win_pos: POINT::default(),
            hover_island: -1,
            hover_row: -1,
            hover_tile: -1,
            pill: RF::default(),
            pill_init: false,
            pressed: false,
            caret_on: true,
            search_focused: false,
            caret_tick: 0,
            backdrop: None,
            glass_dark: true,
            sub_backdrop: None,
            sub_items: Vec::new(),
            sub_row_rects: Vec::new(),
            sub_island: RF::default(),
            sub_w: 0,
            sub_h: 0,
            sub_pos: POINT::default(),
            sub_hover: -1,
            sub_for_island: -1,
            sub_for_row: -1,
            sub_open: false,
            sub_keyboard: false,
            sub_open_tick: 0,
            hover_since: 0,
            sub_close_at: 0,
            mouse_in_sub: false,
            dirty: true,
            hit: HitCache::default(),
            down_pt: POINT::default(),
            down_on_desktop: false,
            quitting: false,
            last_heartbeat_log: 0,
            tray: NOTIFYICONDATAW::default(),
            fonts: FontCache::new(),
            shadow_cache: HashMap::new(),
            edit_shortcuts: Vec::new(),
            set_section: 0,
            set_hover: -1,
            set_drag: -1,
            set_regions: Vec::new(),
            set_backdrop: None,
            set_canvas: None,
            logo_bmp: None,
            set_scale: 1.0,
            set_startup: false,
            set_brush: HBRUSH::default(),
            sub_wallpaper: false,
            wallpapers: Vec::new(),
            wall_current: String::new(),
            wall_hover: -1,
            icon_rects: Vec::new(),
            icon_cache_tick: 0,
            ui_font: HFONT::default(),
            ui_font_bold: HFONT::default(),
            taskbar_created_msg: 0,
        }
    }
}
static mut APP: *mut App = null_mut();
fn app() -> &'static mut App {
    unsafe { &mut *APP }
}
fn tick() -> u32 {
    unsafe { GetTickCount() }
}
fn anim_dur(cfg: &Config) -> f32 {
    if !cfg.animation {
        return 1.0;
    }
    match cfg.anim_speed {
        0 => 340.0,
        2 => 140.0,
        _ => 210.0,
    }
}
// Smooth premium spring (v1.3): critically-damped feel, NO overshoot/pop.
// easeOutQuint: fast start, long gentle settle, never exceeds 1.
fn ease_spring(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    1.0 - u * u * u * u * u
}
fn ease_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let u = 1.0 - t;
    1.0 - u * u * u
}
struct Metrics {
    row_h: f32,
    sep_h: f32,
    pad: f32,
    gap: f32,
    tile_h: f32,
    search_h: f32,
    font: f32,
    icon: f32,
}
fn metrics(cfg: &Config, s: f32) -> Metrics {
    if cfg.density == 1 {
        Metrics {
            row_h: 27.0 * s,
            sep_h: 9.0 * s,
            pad: 6.0 * s,
            gap: 8.0 * s,
            tile_h: 46.0 * s,
            search_h: 32.0 * s,
            font: 12.5 * s,
            icon: 18.0 * s,
        }
    } else {
        Metrics {
            row_h: 34.0 * s,
            sep_h: 13.0 * s,
            pad: 8.0 * s,
            gap: 10.0 * s,
            tile_h: 56.0 * s,
            search_h: 38.0 * s,
            font: 13.5 * s,
            icon: 20.0 * s,
        }
    }
}
fn accent_color(cfg: &Config, a: u8) -> u32 {
    let (r, g, b) = ACCENTS[cfg.accent];
    argb(a, r, g, b)
}
// Bright filled-icon colour for dark glass: accent lifted 55% toward
// white so e.g. blue (37,99,235) becomes ~(179,200,248) - clearly
// visible on the dark tint while keeping its hue.
fn accent_bright(cfg: &Config, a: u8) -> u32 {
    let (r, g, b) = ACCENTS[cfg.accent];
    let lift = |c: u8| (c as f32 + (255.0 - c as f32) * 0.65) as u8;
    argb(a, lift(r), lift(g), lift(b))
}
// HSL -> RGB (same math as PIP BAR's shapes::color::Color::from_hsl).
fn hsl_rgb(h: f32, sat: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * sat;
    let hp = h.rem_euclid(360.0) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    (
        ((r + m) * 255.0).round() as u8,
        ((g + m) * 255.0).round() as u8,
        ((b + m) * 255.0).round() as u8,
    )
}
fn accent_hue(cfg: &Config) -> f32 {
    let (r, g, b) = ACCENTS[cfg.accent];
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    if mx - mn < 1e-5 {
        return 220.0;
    }
    let h = if mx == r {
        ((g - b) / (mx - mn)).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / (mx - mn) + 2.0
    } else {
        (r - g) / (mx - mn) + 4.0
    };
    h * 60.0
}
// Snapshot the screen region and blur it (downscale -> upscale).
fn capture_blurred(cfg: &Config, x: i32, y: i32, w: i32, h: i32) -> Option<(GpBitmapWrap, f32)> {
    // v1.3 speed: downscale on the GPU/GDI path FIRST (StretchBlt to
    // 1/7 size), then saturation/luminance on ~2% of the pixels.
    // v1.2 looped over every full-res pixel with float math before the
    // first frame could appear.
    if !cfg.blur || w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        // Blur strength slider (0..100) -> downscale divisor 2..14.
        // Higher = smaller snapshot = stronger, smoother blur.
        let divisor = 2.0 + cfg.blur_strength.clamp(0, 100) as f32 / 100.0 * 12.0;
        let sw = ((w as f32 / divisor) as i32).max(8);
        let sh = ((h as f32 / divisor) as i32).max(8);
        let screen = GetDC(None);
        if screen.is_invalid() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(screen));
        let mut bi = BITMAPINFO::default();
        bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        bi.bmiHeader.biWidth = sw;
        bi.bmiHeader.biHeight = -sh;
        bi.bmiHeader.biPlanes = 1;
        bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB.0;
        let mut bits: *mut c_void = null_mut();
        let bmp = match CreateDIBSection(Some(screen), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(b) if !bits.is_null() => b,
            _ => {
                let _ = DeleteDC(mem);
                ReleaseDC(None, screen);
                return None;
            }
        };
        let old = SelectObject(mem, bmp.into());
        SetStretchBltMode(mem, HALFTONE);
        let _ = SetBrushOrgEx(mem, 0, 0, None);
        let mut result = None;
        if StretchBlt(mem, 0, 0, sw, sh, Some(screen), x, y, w, h, SRCCOPY | CAPTUREBLT).as_bool() {
            // Force opaque alpha + saturation boost (PIP BAR backdrop
            // effect) + average luminance, on the SMALL bitmap only.
            let px = bits as *mut u8;
            let mut lum_sum = 0f64;
            let n = (sw * sh) as usize;
            for i in 0..n {
                let o = i * 4;
                *px.add(o + 3) = 255;
                let (b0, g0, r0) = (*px.add(o) as f32, *px.add(o + 1) as f32, *px.add(o + 2) as f32);
                let grey = 0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0;
                let sat = |c: f32| (grey + (c - grey) * 1.45).clamp(0.0, 255.0) as u8;
                *px.add(o) = sat(b0);
                *px.add(o + 1) = sat(g0);
                *px.add(o + 2) = sat(r0);
                lum_sum += grey as f64;
            }
            let avg_lum = if n > 0 { (lum_sum / n as f64) as f32 } else { 200.0 };
            let mut small: *mut GpBitmap = null_mut();
            let _ = GdipCreateBitmapFromScan0(sw, sh, sw * 4, PX_ARGB, Some(bits as *const u8), &mut small);
            if !small.is_null() {
                let small_wrap = GpBitmapWrap { bmp: small, w: sw, h: sh };
                let mut big: *mut GpBitmap = null_mut();
                let _ = GdipCreateBitmapFromScan0(w, h, 0, PX_ARGB, None, &mut big);
                if !big.is_null() {
                    let big_wrap = GpBitmapWrap { bmp: big, w, h };
                    // Two-pass upscale (small -> mid -> full) for a
                    // smooth, creamy Liquid Glass blur with no
                    // blockiness, even at high strength.
                    let (mw, mh) = ((sw * 3).min(w), (sh * 3).min(h));
                    let mut mid: *mut GpBitmap = null_mut();
                    let _ = GdipCreateBitmapFromScan0(mw, mh, 0, PX_ARGB, None, &mut mid);
                    if !mid.is_null() {
                        let mid_wrap = GpBitmapWrap { bmp: mid, w: mw, h: mh };
                        if let Some(gr) = Gfx::from_bitmap(&mid_wrap) {
                            gr.draw_image(&small_wrap, -1.0, -1.0, (mw + 2) as f32, (mh + 2) as f32);
                        }
                        if let Some(gr) = Gfx::from_bitmap(&big_wrap) {
                            gr.draw_image(&mid_wrap, -2.0, -2.0, (w + 4) as f32, (h + 4) as f32);
                        }
                    } else if let Some(gr) = Gfx::from_bitmap(&big_wrap) {
                        gr.draw_image(&small_wrap, -2.0, -2.0, (w + 4) as f32, (h + 4) as f32);
                    }
                    result = Some((big_wrap, avg_lum));
                }
            }
        }
        SelectObject(mem, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        result
    }
}

fn shadow_bitmap(app: &mut App, w: i32, h: i32, reach: f32, radius: f32) -> Option<&GpBitmapWrap> {
    if !app.shadow_cache.contains_key(&(w, h)) {
        if app.shadow_cache.len() > 24 {
            app.shadow_cache.clear();
        }
        let pad = reach.ceil() as i32;
        let bw = w + pad * 2;
        let bh = h + pad * 2;
        unsafe {
            let mut bmp: *mut GpBitmap = null_mut();
            let _ = GdipCreateBitmapFromScan0(bw, bh, 0, PX_ARGB, None, &mut bmp);
            if bmp.is_null() {
                return None;
            }
            let mut data = BitmapData::default();
            let rc = Rect {
                X: 0,
                Y: 0,
                Width: bw,
                Height: bh,
            };
            if GdipBitmapLockBits(bmp, &rc, ImageLockModeWrite.0 as u32, PX_ARGB, &mut data).0 == 0 {
                let hw = w as f32 / 2.0;
                let hh = h as f32 / 2.0;
                for y in 0..bh {
                    let row = (data.Scan0 as *mut u8).add((y * data.Stride) as usize);
                    for x in 0..bw {
                        let px = (x as f32 + 0.5 - pad as f32 - hw).abs();
                        let py = (y as f32 + 0.5 - pad as f32 - hh).abs();
                        let qx = px - (hw - radius);
                        let qy = py - (hh - radius);
                        let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt()
                            + qx.max(qy).min(0.0)
                            - radius;
                        let soft = (1.0 - (d / reach + 0.12).clamp(0.0, 1.0)).powi(3) * 0.62;
                        let tight =
                            (1.0 - (d / (reach * 0.22)).clamp(0.0, 1.0)).powi(2) * 0.30;
                        // Shadow ONLY outside the island (d > 0). Inside it
                        // must be fully transparent, else the whole island
                        // darkens (v1 black/dark background bug). Colours
                        // are premultiplied for PX_PARGB-style blending.
                        let a = if d <= 0.0 {
                            0.0
                        } else {
                            ((soft + tight) * 0.55).clamp(0.0, 1.0)
                        };
                        let pxp = row.add((x * 4) as usize);
                        *pxp = (30.0 * a) as u8;
                        *pxp.add(1) = (25.0 * a) as u8;
                        *pxp.add(2) = (20.0 * a) as u8;
                        *pxp.add(3) = (a * 255.0) as u8;
                    }
                }
                let _ = GdipBitmapUnlockBits(bmp, &mut data);
            }
            app.shadow_cache.insert((w, h), GpBitmapWrap { bmp, w: bw, h: bh });
        }
    }
    app.shadow_cache.get(&(w, h))
}
fn build_view(app: &mut App) {
    let q = app.query.to_lowercase();
    app.view = app
        .model
        .islands
        .iter()
        .enumerate()
        .map(|(i, island)| {
            if i == 0 {
                return Vec::new();
            }
            let mut rows: Vec<Item> = Vec::new();
            for it in island {
                if it.sep {
                    if !rows.is_empty() {
                        rows.push(it.clone());
                    }
                    continue;
                }
                if item_matches(it, &q) {
                    rows.push(it.clone());
                }
            }
            while rows.last().map(|i| i.sep).unwrap_or(false) {
                rows.pop();
            }
            rows
        })
        .collect();
    app.tile_dim = app
        .model
        .tiles
        .iter()
        .map(|t| !q.is_empty() && !t.label.to_lowercase().contains(&q))
        .collect();
}
fn layout_menu(app: &mut App, keep_origin: bool, fit_done: bool) {
    build_view(app);
    let s = app.scale;
    let mt = metrics(&app.cfg, s);
    let content_w = 304.0 * s;
    let island_height = |app: &App, i: usize| -> f32 {
        if i == 0 {
            let mut h = mt.pad + mt.tile_h + mt.pad;
            if app.cfg.search {
                h += mt.search_h + 8.0 * s;
            }
            return h;
        }
        if app.view[i].is_empty() {
            return 0.0;
        }
        let mut h = mt.pad * 2.0;
        if i == 2 {
            h += 20.0 * s;
        }
        for it in &app.view[i] {
            h += if it.sep { mt.sep_h } else { mt.row_h };
        }
        h
    };
    let mon = unsafe { MonitorFromPoint(app.anchor, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(mon, &mut mi);
    }
    // Pinned column (island 2) sits on the right, full height;
    // total_h is the main stack only.
    let col_w = 80.0 * s;
    let col_gap = 10.0 * s;
    let mut total_h = 0.0f32;
    let mut shown = 0;
    for i in 0..app.view.len() {
        if i == 2 {
            continue;
        }
        let h = island_height(app, i);
        if h > 0.0 {
            total_h += h + if shown > 0 { mt.gap } else { 0.0 };
            shown += 1;
        }
    }
    let shadow_x = 30.0 * s;
    let shadow_top = 14.0 * s;
    let shadow_bot = 36.0 * s;
    let win_h = total_h + shadow_top + shadow_bot;
    let win_w = content_w + col_gap + col_w + shadow_x * 2.0;
    let work_w = (mi.rcWork.right - mi.rcWork.left) as f32;
    let work_h = (mi.rcWork.bottom - mi.rcWork.top) as f32;
    if !fit_done && (win_h > work_h - 8.0 || win_w > work_w - 8.0) {
        let fit = ((work_h - 8.0) / win_h).min((work_w - 8.0) / win_w);
        app.scale = (app.dpi_scale * fit).max(0.55);
        layout_menu(app, keep_origin, true);
        return;
    }
    app.win_w = win_w.ceil() as i32;
    app.win_h = win_h.ceil() as i32;
    if !keep_origin {
        let mut x = app.anchor.x as f32 - shadow_x;
        let mut y = app.anchor.y as f32 - shadow_top;
        if x + win_w > mi.rcWork.right as f32 {
            x = app.anchor.x as f32 - win_w + shadow_x;
        }
        if y + win_h > mi.rcWork.bottom as f32 {
            y = app.anchor.y as f32 - win_h + shadow_bot;
        }
        x = x.clamp(
            mi.rcWork.left as f32,
            (mi.rcWork.right as f32 - win_w).max(mi.rcWork.left as f32),
        );
        y = y.clamp(
            mi.rcWork.top as f32,
            (mi.rcWork.bottom as f32 - win_h).max(mi.rcWork.top as f32),
        );
        app.win_pos = POINT {
            x: x as i32,
            y: y as i32,
        };
    } else {
        let max_y = mi.rcWork.bottom - app.win_h;
        if app.win_pos.y > max_y {
            app.win_pos.y = max_y.max(mi.rcWork.top);
        }
    }
    app.island_rects = vec![RF::default(); app.view.len()];
    app.row_rects = vec![Vec::new(); app.view.len()];
    let mut cy = shadow_top;
    for i in 0..app.view.len() {
        if i == 2 {
            // Right-side pinned column, top to bottom, full height.
            let island = RF {
                x: shadow_x + content_w + col_gap,
                y: shadow_top,
                w: col_w,
                h: total_h,
            };
            app.island_rects[i] = island;
            let n = app.view[i].len().max(1) as f32;
            let avail = total_h - mt.pad * 2.0 - 20.0 * s;
            let tile_h = (avail / n).min(58.0 * s);
            let mut ry = shadow_top + mt.pad + 20.0 * s;
            let rows: Vec<RF> = app.view[i]
                .iter()
                .map(|_| {
                    let r = RF {
                        x: island.x + mt.pad,
                        y: ry,
                        w: col_w - mt.pad * 2.0,
                        h: tile_h,
                    };
                    ry += tile_h;
                    r
                })
                .collect();
            app.row_rects[i] = rows;
            continue;
        }
        let h = island_height(app, i);
        if h <= 0.0 {
            continue;
        }
        let island = RF {
            x: shadow_x,
            y: cy,
            w: content_w,
            h,
        };
        app.island_rects[i] = island;
        let mut ry = cy + mt.pad;
        if i == 0 {
            if app.cfg.search {
                app.search_rect = RF {
                    x: island.x + mt.pad,
                    y: ry,
                    w: content_w - mt.pad * 2.0,
                    h: mt.search_h,
                };
                ry += mt.search_h + 8.0 * s;
            } else {
                app.search_rect = RF::default();
            }
            app.tile_rects.clear();
            let n_tiles = app.model.tiles.len().max(1);
            let tw = (content_w - mt.pad * 2.0 - (n_tiles - 1) as f32 * 7.0 * s) / n_tiles as f32;
            for t in 0..n_tiles {
                app.tile_rects.push(RF {
                    x: island.x + mt.pad + t as f32 * (tw + 7.0 * s),
                    y: ry,
                    w: tw,
                    h: mt.tile_h,
                });
            }
        } else {
            let rows: Vec<RF> = app.view[i]
                .iter()
                .map(|it| {
                    let rh = if it.sep { mt.sep_h } else { mt.row_h };
                    let r = RF {
                        x: island.x + mt.pad,
                        y: ry,
                        w: content_w - mt.pad * 2.0,
                        h: rh,
                    };
                    ry += rh;
                    r
                })
                .collect();
            app.row_rects[i] = rows;
        }
        cy += h + mt.gap;
    }
}

// Soft drop shadow UNDER an option (hover pill, tile, search field):
// stacked, downward-offset dark rounded rects with falling alpha.
// This replaces the old white specular shade strips on top of the
// islands/options (user feedback v1.3.2: no white shade on top -
// the shadow belongs underneath the option instead).
fn draw_option_shadow(gfx: &Gfx, r: RF, radius: f32, s: f32, dark: bool, strong: bool, on: bool) {
    if !on {
        return;
    }
    let base: [u8; 6] = if strong {
        [52, 40, 29, 20, 12, 6]
    } else {
        [38, 28, 20, 13, 8, 4]
    };
    for (i, a) in base.iter().enumerate().rev() {
        let spread = i as f32 * 1.35 * s;
        let drop = (2.5 + i as f32 * 1.1) * s;
        let p = Path::round_rect(
            r.x - spread,
            r.y + drop - spread * 0.35,
            r.w + spread * 2.0,
            r.h + spread * 1.4,
            radius + spread,
        );
        let alpha = if dark { *a } else { (*a as f32 * 0.7) as u8 };
        gfx.fill_path(&Brush::solid(argb(alpha, 4, 5, 12)), &p);
    }
}

fn draw_island_glass(
    app: &mut App,
    gfx: &Gfx,
    r: RF,
    backdrop: Option<&GpBitmapWrap>,
    win_w: i32,
    win_h: i32,
) {
    let s = app.scale;
    let radius = 20.0 * s;
    let reach = 30.0 * s;
    // shadow (clone the ptr info to avoid borrow clash)
    let shadow = if app.cfg.shadows {
        shadow_bitmap(app, r.w as i32, r.h as i32, reach, radius).map(|b| (b.bmp, b.w, b.h))
    } else {
        None
    };
    if let Some((bmp, bw, bh)) = shadow {
        let wrap = GpBitmapWrap { bmp, w: bw, h: bh };
        gfx.draw_image(&wrap, r.x - reach, r.y - reach + 6.0 * s, bw as f32, bh as f32);
        std::mem::forget(wrap);
    }
    // Feathered/faded rim (user request): concentric tint strokes just
    // outside the island with falling alpha, so the dark glass melts
    // into the wallpaper over ~6px - no hard outline, no white border.
    // Drawn before the clipped interior, so only the outside half of
    // each stroke shows; hit area is unchanged.
    let feather: [u8; 7] = [96, 68, 46, 31, 20, 12, 6];
    for (i, a) in feather.iter().enumerate() {
        let d = i as f32 * 1.05 * s;
        let fp = Path::round_rect(r.x - d, r.y - d, r.w + d * 2.0, r.h + d * 2.0, radius + d);
        let col = if app.glass_dark {
            argb(*a, 10, 11, 19)
        } else {
            argb(*a, 242, 246, 252)
        };
        gfx.draw_path(&Pen::new(col, 1.7 * s), &fp);
    }
    let path = Path::round_rect(r.x, r.y, r.w, r.h, radius);
    let st = gfx.save();
    gfx.set_clip_path(&path);
    // Liquid Glass tint. v1.1 bug: dark tint alpha was only ~144/255
    // (56%) plus a white highlight wash, so over a light wallpaper the
    // island rendered mid-grey (~RGB 164) and white text sat at only
    // ~2.4:1 contrast - "not clearly visible". v1.2 dark glass uses a
    // dense tint (see PIP BAR match below): alpha 0.85 top / 0.93
    // bottom at default over the blurred, saturation-boosted
    // snapshot - the deep "black blur" Liquid Glass the user asked
    // for, identical to the PIP BAR taskbar. Worst case (pure white
    // wallpaper) effective background is ~RGB 52, giving white text
    // >12:1 contrast (>= 7:1 required), while ~15% of the blurred
    // wallpaper still glows through: black glass, never flat paint.
    let base_a = ((app.cfg.opacity as f32 - 40.0) * 1.1 + 40.0).clamp(40.0, 125.0) as u8;
    // Matched to PIP BAR (pipbar-fork crates/shapes/src/color.rs
    // Palette::new dark + crates/shell settings "Dark" preset):
    //   base = HSL(accent_hue, 0.16, 0.075), deep = HSL(hue, 0.20, 0.055)
    //   tint alpha = strength (Dark preset 0.85) top,
    //   min(strength + 0.08, 0.97) bottom.
    // Our GlassOpacity slider is centred so 92 == PIP BAR Dark 0.85.
    // v1.3.3 real-blur fix: the old 0.85..0.93 tint hid the blurred
    // backdrop almost completely, so the menu looked solid black and
    // "blur not working". Now ~0.58 at default: the blurred wallpaper
    // clearly glows through (Liquid Glass), white text still >6:1
    // even over a white wallpaper. No backdrop (blur off) = denser.
    let dark_a = (0.58 + (app.cfg.opacity as f32 - 92.0) * 0.01
        + if backdrop.is_none() { 0.28 } else { 0.0 })
    .clamp(0.42, 0.92);
    let hue = accent_hue(&app.cfg);
    let (br, bgc, bb) = hsl_rgb(hue, 0.16, 0.075);
    let (dr, dg, db) = hsl_rgb(hue, 0.20, 0.055);
    let (c_top, c_bot) = if app.glass_dark {
        (
            argb((dark_a * 255.0) as u8, br, bgc, bb),
            argb(((dark_a + 0.08).min(0.97) * 255.0) as u8, dr, dg, db),
        )
    } else {
        (argb(base_a, 255, 255, 255), argb(base_a.saturating_add(16), 240, 244, 250))
    };
    if let Some(bd) = backdrop {
        gfx.draw_image(bd, 0.0, 0.0, win_w as f32, win_h as f32);
    }
    let tint = Brush::linear(r.x, r.y, r.x, r.y + r.h, c_top, c_bot);
    gfx.fill_path(&tint, &path);
    // NO white shade/highlight strip on top (user feedback v1.3.2):
    // the old specular sheen band + top-arc glint read as white
    // strips across the top of every island, so both are gone.
    // Depth now comes from the soft shadow UNDER the island and
    // under each option (draw_option_shadow), never from white
    // paint on top. No white border/stroke either - the edge is
    // the dark tint + feathered fade + shadow alone.
    gfx.restore(st);
}
fn draw_row(app: &mut App, gfx: &Gfx, it: &Item, r: RF) {
    let s = app.scale;
    if it.sep {
        let b1 = Brush::linear(
            r.x + 10.0 * s,
            r.y,
            r.x + r.w / 2.0,
            r.y,
            argb(0, 200, 210, 228),
            argb(70, 200, 210, 228),
        );
        gfx.fill_rect(&b1, r.x + 10.0 * s, r.y + r.h / 2.0, (r.w - 20.0 * s) / 2.0, 1.0);
        let b2 = Brush::linear(
            r.x + r.w / 2.0,
            r.y,
            r.x + r.w - 10.0 * s,
            r.y,
            argb(70, 200, 210, 228),
            argb(0, 200, 210, 228),
        );
        gfx.fill_rect(&b2, r.x + r.w / 2.0, r.y + r.h / 2.0, (r.w - 20.0 * s) / 2.0, 1.0);
        return;
    }
    let mt = metrics(&app.cfg, s);
    let icon_col = if it.disabled {
        if app.glass_dark { argb(170, 175, 188, 205) } else { argb(120, 120, 130, 145) }
    } else if app.glass_dark {
        // Balanced palette: soft blue-white filled icons; accent is
        // used sparingly (tiles, checks, toggles, selection), danger
        // actions get a muted red.
        match it.icon {
            Icon::Trash | Icon::Power | Icon::Shutdown => argb(255, 248, 113, 113),
            _ => argb(255, 208, 220, 248),
        }
    } else {
        accent_color(&app.cfg, 255)
    };
    let text_col = if it.disabled {
        if app.glass_dark { argb(205, 198, 206, 220) } else { argb(140, 110, 118, 132) }
    } else if app.glass_dark {
        argb(255, 255, 255, 255) // pure white on dark glass
    } else {
        argb(255, 22, 28, 40)
    };
    // Fixed icon column: 20px box centred at +18, label starts at +36 (x scale).
    draw_icon(gfx, it.icon, r.x + 18.0 * s, r.y + r.h / 2.0, mt.icon, icon_col);
    let label_x = r.x + 36.0 * s;
    let right_reserve = (if it.sub.is_empty() { 8.0 } else { 24.0 }) * s
        + if it.key.is_empty() { 0.0 } else { 62.0 * s }
        + if it.check { 22.0 * s } else { 0.0 };
    draw_text(
        gfx,
        &mut app.fonts,
        &it.label,
        RF {
            x: label_x,
            y: r.y,
            w: r.w - (label_x - r.x) - right_reserve,
            h: r.h,
        },
        mt.font,
        app.glass_dark, // semibold white labels on dark glass
        text_col,
        StringAlignmentNear,
    );
    if it.mn_pos >= 0 && (it.mn_pos as usize) < it.label.chars().count() && !it.disabled {
        let prefix: String = it.label.chars().take(it.mn_pos as usize).collect();
        let ch: String = it.label.chars().skip(it.mn_pos as usize).take(1).collect();
        let pre_w = measure_text(gfx, &mut app.fonts, &prefix, mt.font);
        let ch_w = (measure_text(gfx, &mut app.fonts, &ch, mt.font) - 2.0 * s).max(4.0 * s);
        let uy = r.y + r.h / 2.0 + mt.font * 0.52;
        let pen = Pen::new(accent_color(&app.cfg, 200), 1.4 * s);
        gfx.line(&pen, label_x + pre_w + s, uy, label_x + pre_w + s + ch_w, uy);
    }
    let mut rx = r.x + r.w - 10.0 * s;
    if !it.sub.is_empty() {
        let pen = Pen::new(if app.glass_dark { argb(225, 215, 224, 238) } else { argb(150, 90, 100, 120) }, 1.8 * s);
        let cy = r.y + r.h / 2.0;
        gfx.line(&pen, rx - 6.0 * s, cy - 5.0 * s, rx - s, cy);
        gfx.line(&pen, rx - s, cy, rx - 6.0 * s, cy + 5.0 * s);
        rx -= 16.0 * s;
    }
    if it.check {
        let pen = Pen::new(accent_color(&app.cfg, 255), 2.2 * s);
        let cy = r.y + r.h / 2.0;
        gfx.line(&pen, rx - 12.0 * s, cy, rx - 8.0 * s, cy + 4.0 * s);
        gfx.line(&pen, rx - 8.0 * s, cy + 4.0 * s, rx - s, cy - 5.0 * s);
        rx -= 18.0 * s;
    }
    if !it.key.is_empty() {
        draw_text(
            gfx,
            &mut app.fonts,
            &it.key,
            RF {
                x: rx - 70.0 * s,
                y: r.y,
                w: 70.0 * s,
                h: r.h,
            },
            11.5 * s,
            false,
            if app.glass_dark { argb(215, 204, 198, 192) } else { argb(150, 100, 110, 128) },
            StringAlignmentFar,
        );
    }
}
struct LayeredCanvas {
    screen: HDC,
    mem: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut c_void,
    w: i32,
    h: i32,
}
impl LayeredCanvas {
    fn begin(w: i32, h: i32) -> Option<LayeredCanvas> {
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let mut bi = BITMAPINFO::default();
            bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            bi.bmiHeader.biWidth = w;
            bi.bmiHeader.biHeight = -h;
            bi.bmiHeader.biPlanes = 1;
            bi.bmiHeader.biBitCount = 32;
            bi.bmiHeader.biCompression = BI_RGB.0;
            let mut bits: *mut c_void = null_mut();
            let bmp = match CreateDIBSection(Some(screen), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(b) if !bits.is_null() => b,
                _ => {
                    let _ = DeleteDC(mem);
                    ReleaseDC(None, screen);
                    return None;
                }
            };
            let old = SelectObject(mem, bmp.into());
            Some(LayeredCanvas {
                screen,
                mem,
                bmp,
                old,
                bits,
                w,
                h,
            })
        }
    }
    fn present(&self, hwnd: HWND, pos: POINT, alpha: u8) {
        unsafe {
            let size = SIZE {
                cx: self.w,
                cy: self.h,
            };
            let src = POINT::default();
            let bf = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            if UpdateLayeredWindow(
                hwnd,
                Some(self.screen),
                Some(&pos),
                Some(&size),
                Some(self.mem),
                Some(&src),
                COLORREF(0),
                Some(&bf),
                ULW_ALPHA,
            )
            .is_err()
            {
                static ULW_LOGGED: AtomicBool = AtomicBool::new(false);
                if !ULW_LOGGED.swap(true, Ordering::Relaxed) {
                    log("UpdateLayeredWindow failed (menu may not display)");
                }
            }
        }
    }
}
impl Drop for LayeredCanvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.mem);
            ReleaseDC(None, self.screen);
        }
    }
}
fn render_menu(app: &mut App) {
    if app.menu_wnd.is_invalid() || app.win_w <= 0 {
        return;
    }
    let cv = match LayeredCanvas::begin(app.win_w, app.win_h) {
        Some(c) => c,
        None => return,
    };
    let canvas = unsafe {
        let mut bmp: *mut GpBitmap = null_mut();
        let _ = GdipCreateBitmapFromScan0(
            app.win_w,
            app.win_h,
            app.win_w * 4,
            PX_PARGB,
            Some(cv.bits as *const u8),
            &mut bmp,
        );
        GpBitmapWrap {
            bmp,
            w: app.win_w,
            h: app.win_h,
        }
    };
    if canvas.bmp.is_null() {
        return;
    }
    let gfx = match Gfx::from_bitmap(&canvas) {
        Some(g) => g,
        None => return,
    };
    // Alpha=1 base: a layered window is click-through where alpha is 0,
    // so paint an invisible alpha-1 floor to make every pixel clickable.
    gfx.clear(argb(1, 0, 0, 0));
    let s = app.scale;
    let now = tick();
    let dur = anim_dur(&app.cfg);
    let mut win_alpha: u8 = 255;
    let mut global_scale = 1.0f32;
    if app.closing {
        let t = ((now - app.close_tick) as f32 / 130.0).clamp(0.0, 1.0);
        win_alpha = (255.0 * (1.0 - t)) as u8;
        global_scale = 1.0;
    } else if app.cfg.animation {
        let t = ((now - app.open_tick) as f32 / (dur * 0.7)).clamp(0.0, 1.0);
        win_alpha = (255.0 * ease_out_cubic(t)) as u8;
    }
    // Animation origin = the click point (window coords), so the menu
    // springs out of where the user right-clicked.
    let (ax, ay) = (
        (app.anchor.x - app.win_pos.x) as f32,
        (app.anchor.y - app.win_pos.y) as f32,
    );
    // Clone the small layout/model pieces we iterate while borrowing app mutably.
    let view = app.view.clone();
    let island_rects = app.island_rects.clone();
    let row_rects = app.row_rects.clone();
    for (i, rows) in view.iter().enumerate() {
        let island = island_rects[i];
        if island.w <= 0.0 {
            continue;
        }
        // Cascade: search/tiles, then main, then system (28ms stagger),
        // smooth spring, no pop/overshoot (v1.3 user feedback).
        let p = if !app.closing && app.cfg.animation {
            ease_spring((now.wrapping_sub(app.open_tick) as f32 - i as f32 * 28.0) / dur)
        } else if app.closing && app.cfg.animation {
            let t = ((now - app.close_tick) as f32 / 130.0).clamp(0.0, 1.0);
            1.0 - ease_out_cubic(t)
        } else {
            1.0
        };
        let st = gfx.save();
        let sc = (0.965 + 0.035 * p.clamp(0.0, 1.0)) * global_scale;
        let lift = (1.0 - ease_spring(p.clamp(0.0, 1.0))) * 7.0 * s;
        gfx.translate(ax, ay + lift);
        gfx.scale(sc, sc);
        gfx.translate(-ax, -ay);
        let backdrop = app.backdrop.as_ref().map(|b| (b.bmp, b.w, b.h));
        let bd_wrap = backdrop.map(|(bmp, w, h)| GpBitmapWrap { bmp, w, h });
        draw_island_glass(app, &gfx, island, bd_wrap.as_ref(), app.win_w, app.win_h);
        if let Some(w) = bd_wrap {
            std::mem::forget(w);
        }
        if app.pill_init && app.hover_island == i as i32 && app.hover_row >= 0 {
            let clip = Path::round_rect(island.x, island.y, island.w, island.h, 20.0 * s);
            let st2 = gfx.save();
            gfx.set_clip_path(&clip);
            let inset = if app.pressed { 1.5 * s } else { 0.0 };
            // Soft shadow under the hovered option (no white shade on top).
            draw_option_shadow(
                &gfx,
                RF {
                    x: app.pill.x + inset,
                    y: app.pill.y + inset,
                    w: app.pill.w - inset * 2.0,
                    h: app.pill.h - inset * 2.0,
                },
                13.0 * s,
                s,
                app.glass_dark,
                !app.pressed,
                app.cfg.shadows,
            );
            let pill = Path::round_rect(
                app.pill.x + inset,
                app.pill.y + inset,
                app.pill.w - inset * 2.0,
                app.pill.h - inset * 2.0,
                13.0 * s,
            );
            gfx.fill_path(
                &Brush::solid(argb(if app.glass_dark { if app.pressed { 58 } else { 40 } } else if app.pressed { 205 } else { 175 }, 255, 255, 255)),
                &pill,
            );
            gfx.restore(st2);
        }
        if i == 0 {
            if app.cfg.search {
                let sr = app.search_rect;
                draw_option_shadow(&gfx, sr, 14.0 * s, s, app.glass_dark, false, app.cfg.shadows);
                let sp = Path::round_rect(sr.x, sr.y, sr.w, sr.h, 14.0 * s);
                // Liquid Glass search field (user feedback v1.3): NO
                // opaque white/black inset. The fill is a barely-there
                // transparent tint so the island's blurred wallpaper
                // backdrop shows straight through the search box, like
                // the rest of the glass. Focus only deepens the accent
                // tint slightly - it never paints a solid background.
                if app.search_focused && app.glass_dark {
                    gfx.fill_path(&Brush::solid(accent_color(&app.cfg, 40)), &sp);
                } else if app.glass_dark {
                    let glass = Brush::linear(
                        sr.x,
                        sr.y,
                        sr.x,
                        sr.y + sr.h,
                        argb(26, 20, 28, 46),
                        argb(44, 6, 8, 16),
                    );
                    gfx.fill_path(&glass, &sp);
                } else {
                    let glass = Brush::linear(
                        sr.x,
                        sr.y,
                        sr.x,
                        sr.y + sr.h,
                        argb(14, 30, 45, 70),
                        argb(24, 30, 45, 70),
                    );
                    gfx.fill_path(&glass, &sp);
                }
                draw_icon(
                    &gfx,
                    Icon::Search,
                    sr.x + 18.0 * s,
                    sr.y + sr.h / 2.0,
                    18.0 * s,
                    if app.glass_dark { argb(235, 215, 224, 238) } else { argb(190, 100, 112, 130) },
                );
                let mt = metrics(&app.cfg, s);
                if app.query.is_empty() {
                    draw_text(
                        &gfx,
                        &mut app.fonts,
                        if app.search_focused && app.caret_on {
                            "| Search actions..."
                        } else {
                            "Search actions..."
                        },
                        RF {
                            x: sr.x + 34.0 * s,
                            y: sr.y,
                            w: sr.w - 44.0 * s,
                            h: sr.h,
                        },
                        mt.font,
                        false,
                        if app.glass_dark { argb(225, 205, 213, 230) } else { argb(170, 110, 120, 138) },
                        StringAlignmentNear,
                    );
                } else {
                    let shown = if app.caret_on && app.search_focused {
                        format!("{}|", app.query)
                    } else {
                        app.query.clone()
                    };
                    draw_text(
                        &gfx,
                        &mut app.fonts,
                        &shown,
                        RF {
                            x: sr.x + 34.0 * s,
                            y: sr.y,
                            w: sr.w - 44.0 * s,
                            h: sr.h,
                        },
                        mt.font,
                        false,
                        if app.glass_dark { argb(255, 255, 255, 255) } else { argb(255, 22, 28, 40) },
                        StringAlignmentNear,
                    );
                }
            }
            let tiles = app.model.tiles.clone();
            let tile_rects = app.tile_rects.clone();
            let tile_dim = app.tile_dim.clone();
            for (t, tr) in tile_rects.iter().enumerate() {
                if t >= tiles.len() {
                    break;
                }
                let hov = app.hover_tile == t as i32;
                let dim = tile_dim.get(t).copied().unwrap_or(false);
                let dis = tiles[t].disabled;
                let lift_t = if hov && !dis { -2.5 * s } else { 0.0 };
                // Soft shadow under each tile; stronger when it lifts on hover.
                draw_option_shadow(
                    &gfx,
                    RF { x: tr.x, y: tr.y + lift_t, w: tr.w, h: tr.h },
                    16.0 * s,
                    s,
                    app.glass_dark,
                    hov && !dis,
                    app.cfg.shadows,
                );
                let tp = Path::round_rect(tr.x, tr.y + lift_t, tr.w, tr.h, 16.0 * s);
                gfx.fill_path(
                    &Brush::solid(argb(if app.glass_dark { if hov && !dis { 56 } else { 34 } } else if hov && !dis { 215 } else { 120 }, 255, 255, 255)),
                    &tp,
                );
                let ic = if dis || dim {
                    argb(150, 160, 172, 190)
                } else if app.glass_dark {
                    accent_bright(&app.cfg, 255)
                } else {
                    accent_color(&app.cfg, 255)
                };
                let tc = if dis || dim {
                    if app.glass_dark { argb(150, 165, 175, 195) } else { argb(130, 115, 123, 138) }
                } else if app.glass_dark {
                    argb(255, 255, 255, 255)
                } else {
                    argb(255, 35, 45, 65)
                };
                draw_icon(
                    &gfx,
                    tiles[t].icon,
                    tr.x + tr.w / 2.0,
                    tr.y + lift_t + tr.h * 0.36,
                    22.0 * s,
                    ic,
                );
                draw_text(
                    &gfx,
                    &mut app.fonts,
                    &tiles[t].label,
                    RF {
                        x: tr.x + 2.0,
                        y: tr.y + lift_t + tr.h * 0.58,
                        w: tr.w - 4.0,
                        h: 20.0 * s,
                    },
                    11.5 * s,
                    true,
                    tc,
                    StringAlignmentCenter,
                );
            }
        } else {
            if i == 2 {
                draw_text(
                    &gfx,
                    &mut app.fonts,
                    "PINNED",
                    RF {
                        x: island.x + 4.0 * s,
                        y: island.y + 8.0 * s,
                        w: island.w - 8.0 * s,
                        h: 18.0 * s,
                    },
                    10.5 * s,
                    true,
                    if app.glass_dark { argb(215, 190, 200, 216) } else { argb(170, 105, 116, 134) },
                    StringAlignmentCenter,
                );
                // Vertical pinned tiles: icon on top, label below.
                for (r, it) in rows.iter().enumerate() {
                    let tr = row_rects[i][r];
                    let ic = if app.glass_dark {
                        accent_bright(&app.cfg, 255)
                    } else {
                        accent_color(&app.cfg, 255)
                    };
                    draw_icon(&gfx, it.icon, tr.x + tr.w / 2.0, tr.y + tr.h * 0.36, 22.0 * s, ic);
                    draw_text(
                        &gfx,
                        &mut app.fonts,
                        &it.label,
                        RF { x: tr.x - 4.0 * s, y: tr.y + tr.h * 0.58, w: tr.w + 8.0 * s, h: 20.0 * s },
                        11.0 * s,
                        true,
                        if app.glass_dark { argb(255, 255, 255, 255) } else { argb(255, 35, 45, 65) },
                        StringAlignmentCenter,
                    );
                }
            } else {
                for (r, it) in rows.iter().enumerate() {
                    draw_row(app, &gfx, it, row_rects[i][r]);
                }
            }
        }
        gfx.restore(st);
    }
    drop(gfx);
    drop(canvas);
    cv.present(app.menu_wnd, app.win_pos, win_alpha);
}
fn wall_rects(app: &App) -> (RF, Vec<RF>) {
    let s = app.scale;
    let isl = app.sub_island;
    let shuffle = RF { x: isl.x + 12.0 * s, y: isl.y + 12.0 * s, w: isl.w - 24.0 * s, h: 40.0 * s };
    let mut thumbs = Vec::new();
    for i in 0..app.wallpapers.len() {
        let (col, row) = ((i % 4) as f32, (i / 4) as f32);
        thumbs.push(RF {
            x: isl.x + 12.0 * s + col * (104.0 + 8.0) * s,
            y: isl.y + 60.0 * s + row * (64.0 + 8.0) * s,
            w: 104.0 * s,
            h: 64.0 * s,
        });
    }
    (shuffle, thumbs)
}
fn render_sub(app: &mut App) {
    if app.sub_wnd.is_invalid() || !app.sub_open || app.sub_w <= 0 {
        return;
    }
    let cv = match LayeredCanvas::begin(app.sub_w, app.sub_h) {
        Some(c) => c,
        None => return,
    };
    let canvas = unsafe {
        let mut bmp: *mut GpBitmap = null_mut();
        let _ = GdipCreateBitmapFromScan0(
            app.sub_w,
            app.sub_h,
            app.sub_w * 4,
            PX_PARGB,
            Some(cv.bits as *const u8),
            &mut bmp,
        );
        GpBitmapWrap {
            bmp,
            w: app.sub_w,
            h: app.sub_h,
        }
    };
    if canvas.bmp.is_null() {
        return;
    }
    let gfx = match Gfx::from_bitmap(&canvas) {
        Some(g) => g,
        None => return,
    };
    gfx.clear(argb(1, 0, 0, 0));
    let s = app.scale;
    let p = if app.cfg.animation {
        ease_spring((tick() as f32 - app.sub_open_tick as f32) / (anim_dur(&app.cfg) * 0.85))
    } else {
        1.0
    };
    let st = gfx.save();
    let sc = 0.965 + 0.035 * p.clamp(0.0, 1.0);
    gfx.translate(app.sub_island.x, app.sub_island.y);
    gfx.scale(sc, sc);
    gfx.translate(-app.sub_island.x, -app.sub_island.y);
    let backdrop = app.sub_backdrop.as_ref().map(|b| (b.bmp, b.w, b.h));
    let bd_wrap = backdrop.map(|(bmp, w, h)| GpBitmapWrap { bmp, w, h });
    let island = app.sub_island;
    draw_island_glass(app, &gfx, island, bd_wrap.as_ref(), app.sub_w, app.sub_h);
    if let Some(w) = bd_wrap {
        std::mem::forget(w);
    }
    if app.sub_wallpaper {
        // Decode a few thumbnails per frame so opening stays instant;
        // the menu timer keeps rendering until all are ready.
        let total = app.wallpapers.len();
        let mut decoded = 0;
        for (idx, w) in app.wallpapers.iter_mut().enumerate() {
            if decoded >= 2 {
                break;
            }
            if !w.tried {
                w.tried = true;
                log(&format!("wallpaper: decode {}/{} {}", idx + 1, total, w.path));
                w.thumb = decode_thumb(&w.path);
                decoded += 1;
            }
        }
        let (shuffle, thumbs) = wall_rects(app);
        if app.wall_hover == -2 {
            draw_option_shadow(&gfx, shuffle, 12.0 * s, s, app.glass_dark, true, app.cfg.shadows);
            let pill = Path::round_rect(shuffle.x, shuffle.y, shuffle.w, shuffle.h, 12.0 * s);
            gfx.fill_path(&Brush::solid(argb(if app.glass_dark { 40 } else { 175 }, 255, 255, 255)), &pill);
        }
        draw_icon(&gfx, Icon::Refresh, shuffle.x + 20.0 * s, shuffle.y + shuffle.h / 2.0, 19.0 * s,
            if app.glass_dark { argb(255, 208, 220, 248) } else { accent_color(&app.cfg, 255) });
        draw_text(&gfx, &mut app.fonts, "Next (shuffle)",
            RF { x: shuffle.x + 38.0 * s, y: shuffle.y, w: shuffle.w - 46.0 * s, h: shuffle.h },
            13.5 * s, app.glass_dark,
            if app.glass_dark { argb(255, 255, 255, 255) } else { argb(255, 22, 28, 40) },
            StringAlignmentNear);
        if app.wallpapers.is_empty() {
            draw_text(&gfx, &mut app.fonts, "No wallpapers found in Pictures or Windows folders",
                RF { x: island.x + 16.0 * s, y: island.y + 68.0 * s, w: island.w - 32.0 * s, h: 44.0 * s },
                12.5 * s, false,
                if app.glass_dark { argb(225, 205, 213, 230) } else { argb(255, 90, 100, 118) },
                StringAlignmentCenter);
        }
        let current = app.wall_current.clone();
        for (i, tr) in thumbs.iter().enumerate() {
            let st2 = gfx.save();
            let clip = Path::round_rect(tr.x, tr.y, tr.w, tr.h, 10.0 * s);
            gfx.set_clip_path(&clip);
            match &app.wallpapers[i].thumb {
                Some(t) => {
                    let wrap = GpBitmapWrap { bmp: t.bmp, w: t.w, h: t.h };
                    gfx.draw_image(&wrap, tr.x, tr.y, tr.w, tr.h);
                    std::mem::forget(wrap);
                }
                None => {
                    gfx.fill_rect(&Brush::solid(argb(70, 255, 255, 255)), tr.x, tr.y, tr.w, tr.h);
                    draw_icon(&gfx, Icon::Image, tr.x + tr.w / 2.0, tr.y + tr.h / 2.0, 22.0 * s,
                        argb(200, 208, 220, 248));
                }
            }
            gfx.restore(st2);
            if app.wall_hover == i as i32 {
                // Accent wash on hover (no white border).
                let hp = Path::round_rect(tr.x, tr.y, tr.w, tr.h, 10.0 * s);
                gfx.fill_path(&Brush::solid(accent_color(&app.cfg, 56)), &hp);
            }
            if app.wallpapers[i].path.eq_ignore_ascii_case(&current) {
                // Current wallpaper: accent check badge.
                let badge = RF { x: tr.x + tr.w - 26.0 * s, y: tr.y + 6.0 * s, w: 20.0 * s, h: 20.0 * s };
                let bp = Path::round_rect(badge.x, badge.y, badge.w, badge.h, 10.0 * s);
                gfx.fill_path(&Brush::solid(accent_color(&app.cfg, 255)), &bp);
                draw_text(&gfx, &mut app.fonts, "✓", badge, 12.0 * s, true,
                    argb(255, 255, 255, 255), StringAlignmentCenter);
            }
        }
    } else {
        if app.sub_hover >= 0
            && (app.sub_hover as usize) < app.sub_row_rects.len()
            && !app.sub_items[app.sub_hover as usize].sep
        {
            let r = app.sub_row_rects[app.sub_hover as usize];
            draw_option_shadow(&gfx, r, 13.0 * s, s, app.glass_dark, true, app.cfg.shadows);
            let pill = Path::round_rect(r.x, r.y, r.w, r.h, 13.0 * s);
            gfx.fill_path(&Brush::solid(argb(if app.glass_dark { 40 } else { 175 }, 255, 255, 255)), &pill);
        }
        let items = app.sub_items.clone();
        let rects = app.sub_row_rects.clone();
        for (i, it) in items.iter().enumerate() {
            draw_row(app, &gfx, it, rects[i]);
        }
    }
    gfx.restore(st);
    drop(gfx);
    drop(canvas);
    let alpha = if app.cfg.animation {
        let t = ((tick() as f32 - app.sub_open_tick as f32) / (anim_dur(&app.cfg) * 0.45))
            .clamp(0.0, 1.0);
        (255.0 * ease_out_cubic(t)) as u8
    } else {
        255
    };
    cv.present(app.sub_wnd, app.sub_pos, alpha);
}

// -------------------------------------------------------- menu behaviour ---
const WM_APP_DESKTOP_RCLICK: u32 = WM_APP + 1;
const WM_APP_CLOSE_MENU: u32 = WM_APP + 2;
const WM_APP_OPEN_SETTINGS: u32 = WM_APP + 3;
const WM_APP_NAVKEY: u32 = WM_APP + 4;
const WM_APP_TYPECHAR: u32 = WM_APP + 5;
const WM_APP_TRAY: u32 = WM_APP + 6;
const WM_APP_MNEMONIC: u32 = WM_APP + 7;
fn close_sub(app: &mut App) {
    if !app.sub_open {
        return;
    }
    app.sub_open = false;
    app.sub_hover = -1;
    app.sub_for_island = -1;
    app.sub_for_row = -1;
    app.sub_keyboard = false;
    app.mouse_in_sub = false;
    app.sub_wallpaper = false;
    app.wall_hover = -1;
    publish_rect(4, 0, 0, 0, 0);
    unsafe {
        let _ = ShowWindow(app.sub_wnd, SW_HIDE);
    }
    app.sub_backdrop = None;
}
fn hide_menu_now(app: &mut App) {
    app.menu_open = false;
    MENU_OPEN.store(false, Ordering::Relaxed);
    clear_published_rects();
    app.closing = false;
    close_sub(app);
    unsafe {
        let _ = KillTimer(Some(app.menu_wnd), 1);
        let _ = ShowWindow(app.menu_wnd, SW_HIDE);
    }
    app.backdrop = None;
    app.hover_island = -1;
    app.hover_row = -1;
    app.hover_tile = -1;
    app.pill_init = false;
    app.pressed = false;
}
fn close_menu(app: &mut App, animate: bool) {
    if !app.menu_open {
        return;
    }
    close_sub(app);
    if animate && app.cfg.animation {
        app.menu_open = false;
        app.closing = true;
        app.close_tick = tick();
        app.dirty = true;
    } else {
        hide_menu_now(app);
    }
}
fn activate_item(app: &mut App, it: &Item) {
    if it.sep || it.disabled || !it.sub.is_empty() {
        return;
    }
    let action = it.action;
    let data = it.data.clone();
    hide_menu_now(app);
    do_action(app, action, &data);
}
fn open_sub(app: &mut App, island: usize, row: usize) {
    if island >= app.view.len() || row >= app.view[island].len() {
        return;
    }
    if app.view[island][row].sub.is_empty() {
        return;
    }
    if app.sub_open && app.sub_for_island == island as i32 && app.sub_for_row == row as i32 {
        return;
    }
    close_sub(app);
    app.sub_items = app.view[island][row].sub.clone();
    app.sub_for_island = island as i32;
    app.sub_for_row = row as i32;
    let s = app.scale;
    let mt = metrics(&app.cfg, s);
    app.sub_wallpaper = app.view[island][row].action == Action::NextWall;
    let (content_w, content_h) = if app.sub_wallpaper {
        scan_wallpapers(app);
        app.wall_hover = -1;
        let n = app.wallpapers.len();
        let rows = ((n + 3) / 4).max(1) as f32;
        let grid_h = if n == 0 { 64.0 * s } else { rows * 64.0 * s + (rows - 1.0) * 8.0 * s };
        (464.0 * s, 12.0 * s + 40.0 * s + 8.0 * s + grid_h + 12.0 * s)
    } else {
        let mut h = mt.pad * 2.0;
        for it in &app.sub_items {
            h += if it.sep { mt.sep_h } else { mt.row_h };
        }
        (252.0 * s, h)
    };
    let shadow_x = 30.0 * s;
    let shadow_top = 14.0 * s;
    let shadow_bot = 36.0 * s;
    app.sub_w = (content_w + shadow_x * 2.0).ceil() as i32;
    app.sub_h = (content_h + shadow_top + shadow_bot).ceil() as i32;
    let parent_island = app.island_rects[island];
    let parent_row = app.row_rects[island][row];
    let mon = unsafe { MonitorFromPoint(app.anchor, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let _ = GetMonitorInfoW(mon, &mut mi);
    }
    let mut x = app.win_pos.x as f32 + parent_island.x + parent_island.w + 8.0 * s - shadow_x;
    if x + app.sub_w as f32 > mi.rcWork.right as f32 {
        x = app.win_pos.x as f32 + parent_island.x - 8.0 * s - content_w - shadow_x;
    }
    let mut y = app.win_pos.y as f32 + parent_row.y - mt.pad - shadow_top;
    y = y.clamp(
        mi.rcWork.top as f32,
        (mi.rcWork.bottom as f32 - app.sub_h as f32).max(mi.rcWork.top as f32),
    );
    app.sub_pos = POINT {
        x: x as i32,
        y: y as i32,
    };
    app.sub_island = RF {
        x: shadow_x,
        y: shadow_top,
        w: content_w,
        h: content_h,
    };
    app.sub_row_rects.clear();
    let mut ry = shadow_top + mt.pad;
    for it in &app.sub_items {
        let rh = if it.sep { mt.sep_h } else { mt.row_h };
        app.sub_row_rects.push(RF {
            x: shadow_x + mt.pad,
            y: ry,
            w: content_w - mt.pad * 2.0,
            h: rh,
        });
        ry += rh;
    }
    app.sub_backdrop = capture_blurred(&app.cfg, app.sub_pos.x, app.sub_pos.y, app.sub_w, app.sub_h)
        .map(|(b, _)| b);
    app.sub_open = true;
    app.sub_hover = -1;
    app.sub_open_tick = tick();
    unsafe {
        let _ = ShowWindow(app.sub_wnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            app.sub_wnd,
            Some(HWND_TOPMOST),
            app.sub_pos.x,
            app.sub_pos.y,
            app.sub_w,
            app.sub_h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }
    enable_dwm_blur(app.sub_wnd, &[app.sub_island], 20.0 * s);
    if app.sub_wallpaper {
        log(&format!(
            "wallpaper: submenu show ({} thumbs, {}x{})",
            app.wallpapers.len(),
            app.sub_w,
            app.sub_h
        ));
    }
    // Paint must never kill the app: catch and close submenu instead.
    if catch_unwind(AssertUnwindSafe(|| render_sub(app))).is_err() {
        log("wallpaper/submenu: render PANIC caught; closing submenu");
        close_sub(app);
        return;
    }
    publish_menu_state(app);
}
fn enable_dwm_blur(hwnd: HWND, rects: &[RF], radius: f32) {
    unsafe {
        let mut region: HRGN = CreateRectRgn(0, 0, 0, 0);
        for r in rects {
            if r.w <= 0.0 {
                continue;
            }
            let rr = CreateRoundRectRgn(
                r.x as i32,
                r.y as i32,
                (r.x + r.w) as i32,
                (r.y + r.h) as i32,
                (radius * 2.0) as i32,
                (radius * 2.0) as i32,
            );
            let _ = CombineRgn(Some(region), Some(region), Some(rr), RGN_OR);
            let _ = DeleteObject(rr.into());
        }
        let bb = DWM_BLURBEHIND {
            dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
            fEnable: BOOL(1),
            hRgnBlur: region,
            fTransitionOnMaximized: BOOL(0),
        };
        let ok = DwmEnableBlurBehindWindow(hwnd, &bb).is_ok();
        let _ = DeleteObject(region.into());
        log(&format!("DWM blur-behind (island region): {}", if ok { "on" } else { "unavailable, snapshot glass fallback" }));
    }
}
// Give the menu window real keyboard focus so WM_CHAR/WM_KEYDOWN reach
// it (search typing). v1.1 bug: plain SetForegroundWindow+SetFocus
// silently fails under Windows' foreground lock when the menu was
// opened from a swallowed desktop right-click (Explorer stays
// foreground), so typing went to Explorer and search "did not work".
// Fix: briefly AttachThreadInput to the foreground thread ONLY for
// the focus call, then detach immediately (v1 shared queues for the
// menu's whole lifetime, which could stall both threads).
fn focus_menu(app: &mut App, why: &str) {
    unsafe {
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if fg.is_invalid() {
            0
        } else {
            GetWindowThreadProcessId(fg, None)
        };
        let attached = fg_tid != 0
            && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = BringWindowToTop(app.menu_wnd);
        let fg_ok = SetForegroundWindow(app.menu_wnd).as_bool();
        let focus = SetFocus(Some(app.menu_wnd)).unwrap_or_default();
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
        app.search_focused = GetFocus() == app.menu_wnd;
        log(&format!(
            "search focus ({why}): foreground_ok={fg_ok} focus_set={} focused={} query_len={}",
            !focus.is_invalid(),
            app.search_focused,
            app.query.chars().count()
        ));
    }
}
fn show_menu_at(app: &mut App, pt: POINT) {
    hide_menu_now(app);
    app.anchor = pt;
    app.prev_fg = unsafe { GetForegroundWindow() };
    // Model is cached (rebuilt on settings change), not rebuilt here:
    // first frame must appear in single-digit/low-double-digit ms.
    app.query.clear();
    app.hover_island = -1;
    app.hover_row = -1;
    app.hover_tile = -1;
    app.pill_init = false;
    app.dpi_scale = 1.0;
    unsafe {
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() {
            app.dpi_scale = dpi_x as f32 / 96.0;
        }
    }
    app.scale = app.dpi_scale;
    layout_menu(app, false, false);
    match capture_blurred(&app.cfg, app.win_pos.x, app.win_pos.y, app.win_w, app.win_h) {
        Some((bmp, lum)) => {
            app.backdrop = Some(bmp);
            // Default theme is Dark Liquid Glass; Light/Auto in settings.
            app.glass_dark = match app.cfg.theme {
                1 => false,
                2 => lum < 110.0,
                _ => true,
            };
            log(&format!("glass: theme={} wallpaper luminance {lum:.0} -> {} glass", app.cfg.theme, if app.glass_dark { "dark" } else { "light" }));
        }
        None => {
            app.backdrop = None;
            app.glass_dark = app.cfg.theme != 1;
        }
    }
    app.menu_open = true;
    app.closing = false;
    app.open_tick = tick();
    app.caret_on = true;
    app.caret_tick = app.open_tick;
    unsafe {
        let _ = SetWindowPos(
            app.menu_wnd,
            Some(HWND_TOPMOST),
            app.win_pos.x,
            app.win_pos.y,
            app.win_w,
            app.win_h,
            SWP_NOACTIVATE,
        );
        SetTimer(Some(app.menu_wnd), 1, 16, None);
    }
    enable_dwm_blur(app.menu_wnd, &app.island_rects.clone(), 20.0 * app.scale);
    app.dirty = true;
    // Render the complete first frame while still hidden, THEN show:
    // no blank/old frame flash, clickable from the first visible frame.
    render_menu(app);
    unsafe {
        let _ = ShowWindow(app.menu_wnd, SW_SHOW);
    }
    focus_menu(app, "menu open");
    publish_menu_state(app);
    log(&format!(
        "menu open: win=({},{} {}x{}) dpi_scale={:.2} scale={:.2} islands={}",
        app.win_pos.x, app.win_pos.y, app.win_w, app.win_h, app.dpi_scale, app.scale,
        app.island_rects.iter().filter(|r| r.w > 0.0).count()
    ));
}
fn relayout_for_search(app: &mut App) {
    let old_h = app.win_h;
    layout_menu(app, true, false);
    if app.win_h != old_h {
        unsafe {
            let _ = SetWindowPos(
                app.menu_wnd,
                Some(HWND_TOPMOST),
                app.win_pos.x,
                app.win_pos.y,
                app.win_w,
                app.win_h,
                SWP_NOACTIVATE,
            );
        }
    }
    app.hover_island = -1;
    app.hover_row = -1;
    app.pill_init = false;
    close_sub(app);
    app.dirty = true;
    render_menu(app);
}
fn selectable_rows(app: &App) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for i in 1..app.view.len() {
        for r in 0..app.view[i].len() {
            if !app.view[i][r].sep && !app.view[i][r].disabled {
                out.push((i, r));
            }
        }
    }
    out
}
fn set_hover_row(app: &mut App, island: i32, row: i32) {
    if app.hover_island == island && app.hover_row == row {
        return;
    }
    app.hover_island = island;
    app.hover_row = row;
    app.hover_tile = -1;
    app.hover_since = tick();
    app.dirty = true;
}
fn handle_key(app: &mut App, vk: u16) {
    if !app.menu_open {
        return;
    }
    unsafe {
        if GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000 != 0
            && (vk == b'V' as u16 || vk == b'Z' as u16 || vk == b'A' as u16)
        {
            hide_menu_now(app);
            do_action(
                app,
                match vk {
                    x if x == b'V' as u16 => Action::Paste,
                    x if x == b'Z' as u16 => Action::Undo,
                    _ => Action::SelectAll,
                },
                "",
            );
            return;
        }
    }
    if vk == VK_ESCAPE.0 {
        if app.sub_open {
            close_sub(app);
            app.sub_keyboard = false;
            app.dirty = true;
            render_menu(app);
        } else if !app.query.is_empty() {
            app.query.clear();
            relayout_for_search(app);
        } else {
            close_menu(app, true);
        }
        return;
    }
    if vk == VK_BACK.0 {
        if app.query.pop().is_some() {
            log(&format!("search query_len={}", app.query.chars().count()));
            relayout_for_search(app);
        }
        return;
    }
    if vk == VK_DELETE.0 {
        if !app.query.is_empty() {
            app.query.clear();
            log("search cleared (Delete)");
            relayout_for_search(app);
        }
        return;
    }
    if vk == VK_RETURN.0 && !app.query.is_empty() && app.hover_row < 0 {
        // Enter with a query activates the first matching item.
        let rows = selectable_rows(app);
        if let Some(&(island, row)) = rows.first() {
            let it = app.view[island][row].clone();
            if it.sub.is_empty() {
                activate_item(app, &it);
            } else {
                set_hover_row(app, island as i32, row as i32);
                open_sub(app, island, row);
                app.sub_keyboard = true;
                render_menu(app);
                render_sub(app);
            }
        }
        return;
    }
    if app.sub_keyboard && app.sub_open {
        if vk == VK_UP.0 || vk == VK_DOWN.0 {
            let dir: i32 = if vk == VK_DOWN.0 { 1 } else { -1 };
            let n = app.sub_items.len() as i32;
            for _ in 0..n {
                app.sub_hover = (app.sub_hover + dir + n) % n;
                let it = &app.sub_items[app.sub_hover as usize];
                if !it.sep && !it.disabled {
                    break;
                }
            }
            render_sub(app);
            return;
        }
        if vk == VK_LEFT.0 {
            close_sub(app);
            app.sub_keyboard = false;
            app.dirty = true;
            render_menu(app);
            return;
        }
        if vk == VK_RETURN.0 && app.sub_hover >= 0 {
            let it = app.sub_items[app.sub_hover as usize].clone();
            activate_item(app, &it);
            return;
        }
    }
    if vk == VK_UP.0 || vk == VK_DOWN.0 {
        let rows = selectable_rows(app);
        if rows.is_empty() {
            return;
        }
        let mut idx: i32 = -1;
        for (i, (island, row)) in rows.iter().enumerate() {
            if *island as i32 == app.hover_island && *row as i32 == app.hover_row {
                idx = i as i32;
            }
        }
        idx = (idx + if vk == VK_DOWN.0 { 1 } else { -1 }).rem_euclid(rows.len() as i32);
        set_hover_row(app, rows[idx as usize].0 as i32, rows[idx as usize].1 as i32);
        close_sub(app);
        render_menu(app);
        return;
    }
    if (vk == VK_RIGHT.0 || vk == VK_RETURN.0)
        && app.hover_island > 0
        && app.hover_row >= 0
        && (app.hover_island as usize) < app.view.len()
        && (app.hover_row as usize) < app.view[app.hover_island as usize].len()
    {
        let island = app.hover_island as usize;
        let row = app.hover_row as usize;
        let it = app.view[island][row].clone();
        if !it.sub.is_empty() {
            open_sub(app, island, row);
            app.sub_keyboard = true;
            app.sub_hover = app
                .sub_items
                .iter()
                .position(|i| !i.sep && !i.disabled)
                .map(|p| p as i32)
                .unwrap_or(-1);
            render_sub(app);
        } else if vk == VK_RETURN.0 {
            activate_item(app, &it);
        }
    }
}
fn handle_mnemonic(app: &mut App, ch: char) {
    if !app.menu_open {
        return;
    }
    let ch = ch.to_ascii_lowercase();
    if app.sub_open {
        let found = app
            .sub_items
            .iter()
            .find(|it| !it.sep && !it.disabled && it.mnemonic == ch)
            .cloned();
        if let Some(it) = found {
            activate_item(app, &it);
            return;
        }
    }
    for i in 1..app.view.len() {
        for r in 0..app.view[i].len() {
            let it = app.view[i][r].clone();
            if it.sep || it.disabled || it.mnemonic != ch {
                continue;
            }
            if !it.sub.is_empty() {
                set_hover_row(app, i as i32, r as i32);
                open_sub(app, i, r);
                app.sub_keyboard = true;
                app.sub_hover = app
                    .sub_items
                    .iter()
                    .position(|x| !x.sep && !x.disabled)
                    .map(|p| p as i32)
                    .unwrap_or(-1);
                render_menu(app);
                render_sub(app);
            } else {
                activate_item(app, &it);
            }
            return;
        }
    }
}
fn lo_word(v: isize) -> i32 {
    (v & 0xffff) as i16 as i32
}
fn hi_word(v: isize) -> i32 {
    ((v >> 16) & 0xffff) as i16 as i32
}
// Click hit-testing is ALWAYS computed from the click coordinates, never
// from hover state (v1 bug: WM_LBUTTONUP used hover set by WM_MOUSEMOVE, so
// clicks did nothing whenever a move event had not landed first).
enum Hit {
    Tile(usize),
    Row(usize, usize),
    Search,
    Island,
    Outside,
}
fn hit_test_menu(app: &App, x: f32, y: f32) -> Hit {
    for (t, r) in app.tile_rects.iter().enumerate() {
        if r.contains(x, y) {
            return Hit::Tile(t);
        }
    }
    if app.cfg.search && app.search_rect.w > 0.0 && app.search_rect.contains(x, y) {
        return Hit::Search;
    }
    for i in 1..app.row_rects.len() {
        for r in 0..app.row_rects[i].len() {
            if app.row_rects[i][r].contains(x, y) && !app.view[i][r].sep {
                return Hit::Row(i, r);
            }
        }
    }
    for r in &app.island_rects {
        if r.w > 0.0 && r.contains(x, y) {
            return Hit::Island;
        }
    }
    Hit::Outside
}
fn apply_hover(app: &mut App, x: f32, y: f32) {
    match hit_test_menu(app, x, y) {
        Hit::Tile(t) => {
            if app.hover_tile != t as i32 {
                app.hover_tile = t as i32;
                app.hover_island = -1;
                app.hover_row = -1;
                app.pill_init = false;
                app.dirty = true;
            }
        }
        Hit::Row(i, r) => {
            if app.hover_island != i as i32 || app.hover_row != r as i32 {
                set_hover_row(app, i as i32, r as i32);
                app.sub_keyboard = false;
            }
        }
        _ => {
            if app.hover_row >= 0 || app.hover_tile >= 0 {
                app.hover_island = -1;
                app.hover_row = -1;
                app.hover_tile = -1;
                app.pill_init = false;
                app.dirty = true;
            }
        }
    }
}

unsafe extern "system" fn menu_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| {
        menu_wnd_proc_inner(hwnd, msg, wp, lp)
    }));
    match result {
        Ok(r) => r,
        Err(_) => {
            log("panic caught in menu window proc; hiding menu (fail-safe)");
            let app = app();
            app.cfg.animation = false;
            hide_menu_now(app);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}
fn menu_wnd_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let app = app();
    unsafe {
        match msg {
            // Whole window is client area; clicks in the shadow/gap are
            // handled explicitly (close), never silently passed through.
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            // Never let Windows eat the activating click.
            WM_MOUSEACTIVATE => LRESULT(MA_ACTIVATE as isize),
            WM_MOUSEMOVE => {
                if !app.menu_open {
                    return LRESULT(0);
                }
                let x = lo_word(lp.0) as f32;
                let y = hi_word(lp.0) as f32;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                let mut tile: i32 = -1;
                for (t, r) in app.tile_rects.iter().enumerate() {
                    if r.contains(x, y) {
                        tile = t as i32;
                    }
                }
                if tile >= 0 {
                    if app.hover_tile != tile {
                        app.hover_tile = tile;
                        app.hover_island = -1;
                        app.hover_row = -1;
                        app.pill_init = false;
                        app.dirty = true;
                        if app.sub_open && !app.mouse_in_sub {
                            app.sub_close_at = tick() + 200;
                        }
                        render_menu(app);
                    }
                    return LRESULT(0);
                }
                for i in 1..app.row_rects.len() {
                    for r in 0..app.row_rects[i].len() {
                        if app.row_rects[i][r].contains(x, y) && !app.view[i][r].sep {
                            if app.hover_island != i as i32 || app.hover_row != r as i32 {
                                set_hover_row(app, i as i32, r as i32);
                                app.sub_keyboard = false;
                                render_menu(app);
                            }
                            return LRESULT(0);
                        }
                    }
                }
                if app.hover_row >= 0 || app.hover_tile >= 0 {
                    app.hover_island = -1;
                    app.hover_row = -1;
                    app.hover_tile = -1;
                    app.pill_init = false;
                    app.dirty = true;
                    render_menu(app);
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                if app.menu_open && !app.mouse_in_sub {
                    app.hover_island = -1;
                    app.hover_row = -1;
                    app.hover_tile = -1;
                    app.pill_init = false;
                    app.dirty = true;
                    if app.sub_open {
                        app.sub_close_at = tick() + 250;
                    }
                    render_menu(app);
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                if !app.menu_open {
                    return LRESULT(0);
                }
                let x = lo_word(lp.0) as f32;
                let y = hi_word(lp.0) as f32;
                apply_hover(app, x, y);
                app.pressed = true;
                app.dirty = true;
                let _ = SetCapture(hwnd);
                if !app.search_focused {
                    focus_menu(app, "menu click");
                }
                render_menu(app);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                app.pressed = false;
                let _ = ReleaseCapture();
                if !app.menu_open {
                    return LRESULT(0);
                }
                let x = lo_word(lp.0) as f32;
                let y = hi_word(lp.0) as f32;
                match hit_test_menu(app, x, y) {
                    Hit::Tile(t) => {
                        if t < app.model.tiles.len() {
                            let it = app.model.tiles[t].clone();
                            log(&format!("click tile '{}' at ({x:.0},{y:.0})", it.label));
                            if !it.disabled {
                                activate_item(app, &it);
                            } else {
                                render_menu(app);
                            }
                        }
                    }
                    Hit::Row(island, row) => {
                        let it = app.view[island][row].clone();
                        log(&format!("click row '{}' at ({x:.0},{y:.0})", it.label));
                        if !it.sub.is_empty() {
                            if app.sub_open
                                && app.sub_for_island == island as i32
                                && app.sub_for_row == row as i32
                            {
                                close_sub(app);
                            } else {
                                open_sub(app, island, row);
                            }
                            publish_menu_state(app);
                            render_menu(app);
                        } else if !it.disabled {
                            activate_item(app, &it);
                        } else {
                            render_menu(app);
                        }
                    }
                    Hit::Search => {
                        focus_menu(app, "search box click");
                        app.caret_on = true;
                        app.caret_tick = tick();
                        render_menu(app);
                    }
                    Hit::Island => {
                        render_menu(app);
                    }
                    Hit::Outside => {
                        log(&format!("click outside islands at ({x:.0},{y:.0}); closing"));
                        close_menu(app, true);
                    }
                }
                LRESULT(0)
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP => LRESULT(0),
            WM_KEYDOWN => {
                handle_key(app, wp.0 as u16);
                LRESULT(0)
            }
            WM_CHAR => {
                if app.menu_open && wp.0 >= 32 && wp.0 != 127 {
                    if let Some(ch) = char::from_u32(wp.0 as u32) {
                        if app.cfg.search {
                            app.query.push(ch);
                            app.caret_on = true;
                            app.caret_tick = tick();
                            log(&format!("search query_len={}", app.query.chars().count()));
                            relayout_for_search(app);
                        } else if ch.is_ascii_alphabetic() {
                            handle_mnemonic(app, ch);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_SYSKEYDOWN => {
                if app.menu_open && wp.0 >= b'A' as usize && wp.0 <= b'Z' as usize {
                    handle_mnemonic(app, wp.0 as u8 as char);
                }
                LRESULT(0)
            }
            WM_SYSCHAR => LRESULT(0),
            WM_ACTIVATE => {
                let state = (wp.0 & 0xffff) as u32;
                if state == WA_INACTIVE && app.menu_open {
                    app.search_focused = false;
                    // Do not close if activation went to our own
                    // settings/submenu window.
                    let other = HWND(lp.0 as *mut c_void);
                    if other != app.settings_wnd && other != app.sub_wnd {
                        close_menu(app, true);
                    }
                } else if state != WA_INACTIVE {
                    app.search_focused = true;
                }
                LRESULT(0)
            }
            WM_TIMER => {
                let now = tick();
                if app.closing {
                    render_menu(app);
                    if now - app.close_tick > 150 {
                        hide_menu_now(app);
                    }
                    return LRESULT(0);
                }
                if !app.menu_open {
                    return LRESULT(0);
                }
                let mut need = app.dirty;
                if app.cfg.animation && now - app.open_tick < (anim_dur(&app.cfg) + 120.0) as u32 {
                    need = true;
                }
                if app.sub_open
                    && ((app.cfg.animation
                        && now - app.sub_open_tick < (anim_dur(&app.cfg) * 0.8 + 60.0) as u32)
                        || (app.sub_wallpaper && app.wallpapers.iter().any(|w| !w.tried)))
                {
                    render_sub(app);
                }
                if app.cfg.search && now - app.caret_tick > 530 {
                    app.caret_tick = now;
                    app.caret_on = !app.caret_on;
                    need = true;
                }
                if app.hover_island > 0
                    && app.hover_row >= 0
                    && (app.hover_island as usize) < app.row_rects.len()
                    && (app.hover_row as usize)
                        < app.row_rects[app.hover_island as usize].len()
                {
                    let target =
                        app.row_rects[app.hover_island as usize][app.hover_row as usize];
                    if !app.pill_init {
                        app.pill = target;
                        app.pill_init = true;
                        need = true;
                    } else {
                        let k = 0.38f32;
                        app.pill.x += (target.x - app.pill.x) * k;
                        app.pill.y += (target.y - app.pill.y) * k;
                        app.pill.w += (target.w - app.pill.w) * k;
                        app.pill.h += (target.h - app.pill.h) * k;
                        if (target.y - app.pill.y).abs() > 0.4 {
                            need = true;
                        }
                    }
                }
                if app.hover_island > 0
                    && app.hover_row >= 0
                    && (app.hover_island as usize) < app.view.len()
                    && (app.hover_row as usize) < app.view[app.hover_island as usize].len()
                    && !app.view[app.hover_island as usize][app.hover_row as usize]
                        .sub
                        .is_empty()
                    && !(app.sub_open
                        && app.sub_for_island == app.hover_island
                        && app.sub_for_row == app.hover_row)
                    && now - app.hover_since > 130
                {
                    let (i, r) = (app.hover_island as usize, app.hover_row as usize);
                    open_sub(app, i, r);
                    need = true;
                }
                if app.sub_open
                    && app.sub_close_at != 0
                    && now >= app.sub_close_at
                    && !app.mouse_in_sub
                    && !(app.hover_island == app.sub_for_island
                        && app.hover_row == app.sub_for_row)
                {
                    close_sub(app);
                    app.sub_close_at = 0;
                    need = true;
                }
                if need {
                    render_menu(app);
                    app.dirty = false;
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
unsafe extern "system" fn sub_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| sub_wnd_proc_inner(hwnd, msg, wp, lp)));
    match result {
        Ok(r) => r,
        Err(_) => {
            log("panic caught in submenu window proc; closing submenu (fail-safe)");
            close_sub(app());
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}
fn sub_wnd_proc_inner(hwnd: HWND, msg: u32, _wp: WPARAM, lp: LPARAM) -> LRESULT {
    let app = app();
    unsafe {
        match msg {
            WM_NCHITTEST => LRESULT(HTCLIENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_MOUSEMOVE => {
                app.mouse_in_sub = true;
                app.sub_close_at = 0;
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                let x = lo_word(lp.0) as f32;
                let y = hi_word(lp.0) as f32;
                if app.sub_wallpaper {
                    let (shuffle, thumbs) = wall_rects(app);
                    let mut hov = -1;
                    if shuffle.contains(x, y) {
                        hov = -2;
                    } else {
                        for (i, tr) in thumbs.iter().enumerate() {
                            if tr.contains(x, y) {
                                hov = i as i32;
                                break;
                            }
                        }
                    }
                    if hov != app.wall_hover {
                        app.wall_hover = hov;
                        render_sub(app);
                    }
                    return LRESULT(0);
                }
                for i in 0..app.sub_row_rects.len() {
                    if app.sub_row_rects[i].contains(x, y) && !app.sub_items[i].sep {
                        if app.sub_hover != i as i32 {
                            app.sub_hover = i as i32;
                            render_sub(app);
                        }
                        break;
                    }
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                app.mouse_in_sub = false;
                if app.sub_open {
                    app.sub_close_at = tick() + 300;
                }
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let _ = SetCapture(hwnd);
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let _ = ReleaseCapture();
                if app.sub_open {
                    // From click coordinates, not hover state.
                    let x = lo_word(lp.0) as f32;
                    let y = hi_word(lp.0) as f32;
                    if app.sub_wallpaper {
                        let (shuffle, thumbs) = wall_rects(app);
                        if shuffle.contains(x, y) {
                            hide_menu_now(app);
                            next_wallpaper();
                        } else {
                            for (i, tr) in thumbs.iter().enumerate() {
                                if tr.contains(x, y) {
                                    let path = app.wallpapers[i].path.clone();
                                    hide_menu_now(app);
                                    set_wallpaper_file(&path);
                                    break;
                                }
                            }
                        }
                        return LRESULT(0);
                    }
                    for i in 0..app.sub_row_rects.len() {
                        if app.sub_row_rects[i].contains(x, y) && !app.sub_items[i].sep {
                            let it = app.sub_items[i].clone();
                            log(&format!("click submenu '{}' at ({x:.0},{y:.0})", it.label));
                            if !it.disabled {
                                activate_item(app, &it);
                            }
                            break;
                        }
                    }
                }
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, _wp, lp),
        }
    }
}

// ----------------------------------------------------------------- hooks ---
// FAIL-SAFE DESIGN (v1.1):
// * Only ONE low-level hook: WH_MOUSE_LL, on its own dedicated thread.
//   (No keyboard hook at all - the menu window has focus and handles keys.)
// * The hook proc only reads atomics, optionally PostMessages the UI thread,
//   and returns. No locks, no Explorer calls, no file I/O, no allocation.
// * Mouse behaviour is NEVER altered except for the exact desktop
//   right-click pair we replace: if we swallow WM_RBUTTONDOWN we always
//   swallow its matching WM_RBUTTONUP, and vice versa. Every other event -
//   including all injected/synthetic events - passes through untouched.
//   (v1 swallowed only the UP, leaving Explorer with a stuck button state:
//   that is what made the mouse behave reversed/flipped.)
// * A watchdog on the hook thread disables interception if the UI thread
//   heartbeat goes stale, so the mouse can never be held hostage.
const WM_APP_HOOK_HEARTBEAT: u32 = WM_APP + 40;

unsafe extern "system" fn mouse_hook_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code != HC_ACTION as i32 || lp.0 == 0 {
        return CallNextHookEx(None, code, wp, lp);
    }
    // catch_unwind at the FFI boundary; on any panic, pass the event through.
    match catch_unwind(AssertUnwindSafe(|| mouse_hook_inner(wp, lp))) {
        Ok(r) => r,
        Err(_) => CallNextHookEx(None, code, wp, lp),
    }
}

fn post_main(msg: u32, x: i32, y: i32) -> bool {
    let hwnd = MAIN_WND.load(Ordering::Relaxed);
    if hwnd == 0 {
        return false;
    }
    unsafe {
        PostMessageW(
            Some(HWND(hwnd as *mut c_void)),
            msg,
            WPARAM(x as usize),
            LPARAM(y as isize),
        )
        .is_ok()
    }
}

fn mouse_hook_inner(wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let ms = &*(lp.0 as *const MSLLHOOKSTRUCT);
        // Injected/synthetic events (including our own replayed icon-menu
        // click) are never touched.
        if ms.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 {
            return CallNextHookEx(None, 0, wp, lp);
        }
        let pt = ms.pt;
        match wp.0 as u32 {
            WM_RBUTTONDOWN => {
                // SWALLOW-FIRST (v1.3): any right-button pair over the
                // desktop or our own menu windows is swallowed here,
                // synchronously. The empty-vs-icon decision happens
                // afterwards on the UI thread from cached icon rects.
                // Detection is by window CLASS (SysListView32 /
                // SHELLDLL_DefView / Progman / WorkerW), not only by
                // cached HWNDs, so Explorer restarts / slideshow
                // WorkerW swaps can never make the desktop
                // unrecognisable and leak the Windows menu.
                // v1.2 leaked at speed because clicks inside the
                // published island rects were passed through (menu
                // closing/hidden -> Explorer got the pair), and
                // stale cached HWNDs failed the desktop check.
                let intercept = HOOK_ENABLED.load(Ordering::Relaxed)
                    && !HOOK_FAILSAFE.load(Ordering::Relaxed);
                if intercept {
                    let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000 != 0;
                    if !shift {
                        let at_hwnd = WindowFromPoint(pt);
                        let at = at_hwnd.0 as isize;
                        let mut buf = [0u16; 64];
                        let n = if at != 0 { GetClassNameW(at_hwnd, &mut buf) } else { 0 };
                        let cls = if n > 0 {
                            String::from_utf16_lossy(&buf[..n as usize])
                        } else {
                            String::new()
                        };
                        let desktop_class = cls.eq_ignore_ascii_case("SysListView32")
                            || cls.eq_ignore_ascii_case("SHELLDLL_DefView")
                            || cls.eq_ignore_ascii_case("Progman")
                            || cls.eq_ignore_ascii_case("WorkerW");
                        let ours = at != 0
                            && (at == MENU_WND_PUB.load(Ordering::Relaxed)
                                || at == SUB_WND_PUB.load(Ordering::Relaxed));
                        let cached = at != 0
                            && (at == DESK_LIST.load(Ordering::Relaxed)
                                || at == DESK_DEF.load(Ordering::Relaxed)
                                || at == DESK_SHELL.load(Ordering::Relaxed));
                        if desktop_class || ours || cached {
                            RBTN_SWALLOWED.store(1, Ordering::Relaxed);
                            RBTN_DOWN_X.store(pt.x, Ordering::Relaxed);
                            RBTN_DOWN_Y.store(pt.y, Ordering::Relaxed);
                            return LRESULT(1); // swallow DOWN; UP will match
                        }
                    }
                }
                // Any other right-click (other apps, taskbar): untouched.
                // If our menu is open, ask the UI to close it.
                if MENU_OPEN.load(Ordering::Relaxed) && !point_in_published(pt) {
                    let _ = post_main(WM_APP_CLOSE_MENU, 0, 0);
                }
                CallNextHookEx(None, 0, wp, lp)
            }
            WM_RBUTTONUP => {
                if RBTN_SWALLOWED.swap(0, Ordering::Relaxed) == 1 {
                    // Matching UP for a DOWN we swallowed: swallow it too
                    // and let the UI thread decide (empty desktop -> PIP
                    // MENU; icon -> replay a clean synthetic pair so the
                    // original Windows icon menu appears).
                    CLICK_TICK.store(tick(), Ordering::Relaxed);
                    click_queue_push(
                        RBTN_DOWN_X.load(Ordering::Relaxed),
                        RBTN_DOWN_Y.load(Ordering::Relaxed),
                        pt.x,
                        pt.y,
                    );
                    // Never fail open on the desktop: retry the post,
                    // swallow the UP regardless (a leaked UP is what
                    // makes Explorer show the Windows menu).
                    if !post_main(WM_APP_DESKTOP_RCLICK, pt.x, pt.y) {
                        let _ = post_main(WM_APP_DESKTOP_RCLICK, pt.x, pt.y);
                    }
                    return LRESULT(1);
                }
                CallNextHookEx(None, 0, wp, lp)
            }
            WM_LBUTTONDOWN => {
                // Never swallowed. Only used to close our menu on outside
                // click; the click itself always reaches its target.
                if MENU_OPEN.load(Ordering::Relaxed) && !point_in_published(pt) {
                    let _ = post_main(WM_APP_CLOSE_MENU, 0, 0);
                }
                CallNextHookEx(None, 0, wp, lp)
            }
            _ => CallNextHookEx(None, 0, wp, lp),
        }
    }
}

// Replay a clean right-click pair (used when the user right-clicked a
// desktop icon: Explorer then shows its original icon menu). The events are
// injected, so our own hook ignores them.
fn replay_right_click(pt: POINT) {
    unsafe {
        let _ = SetCursorPos(pt.x, pt.y);
        let mut inputs: [INPUT; 2] = [INPUT::default(), INPUT::default()];
        for (i, flag) in [MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP]
            .iter()
            .enumerate()
        {
            inputs[i].r#type = INPUT_MOUSE;
            inputs[i].Anonymous.mi.dwFlags = *flag;
        }
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

// Dedicated hook thread: installs WH_MOUSE_LL, pumps its own message loop,
// runs the watchdog. The UI thread can stall/render/modal-dialog freely -
// mouse input system-wide is never delayed by it.
fn hook_thread() {
    unsafe {
        HOOK_THREAD_ID.store(GetCurrentThreadId(), Ordering::Relaxed);
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), Some(inst.into()), 0)
            .unwrap_or_default();
        if hook.is_invalid() {
            log("mouse hook installation FAILED (hook thread)");
            HOOK_FAILSAFE.store(true, Ordering::Relaxed);
            post_main(WM_APP_HOOK_FAILED, 0, 0);
            return;
        }
        log("mouse hook installed on dedicated thread (fail-safe v1.1)");
        // Watchdog timer on this thread's loop.
        let _ = SetTimer(None, 1, 1000, None);
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                break;
            }
            if msg.message == WM_APP_HOOK_QUIT {
                break;
            }
            if msg.message == WM_TIMER {
                // If the UI heartbeat is stale while we are intercepting,
                // stop intercepting: the original Windows menu/mouse wins.
                let hb = UI_HEARTBEAT.load(Ordering::Relaxed);
                let now = tick();
                if hb != 0 && now.wrapping_sub(hb) > 8000 && !HOOK_FAILSAFE.load(Ordering::Relaxed) {
                    HOOK_FAILSAFE.store(true, Ordering::Relaxed);
                    WATCHDOG_TRIPPED.store(true, Ordering::Relaxed);
                    RBTN_SWALLOWED.store(0, Ordering::Relaxed);
                    log("WATCHDOG: UI heartbeat stale >8s; interception paused (mouse untouched) until UI recovers.");
                }
                // Auto-recover: v1.2 stayed disabled forever after one
                // stall, so the Windows menu kept leaking afterwards.
                if WATCHDOG_TRIPPED.load(Ordering::Relaxed)
                    && hb != 0
                    && now.wrapping_sub(hb) < 2000
                {
                    WATCHDOG_TRIPPED.store(false, Ordering::Relaxed);
                    HOOK_FAILSAFE.store(false, Ordering::Relaxed);
                    log("WATCHDOG: UI heartbeat recovered; interception re-enabled.");
                }
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        let _ = UnhookWindowsHookEx(hook);
        log("mouse hook removed (hook thread exit)");
    }
}
const WM_APP_HOOK_QUIT: u32 = WM_APP + 41;
const WM_APP_HOOK_FAILED: u32 = WM_APP + 42;

// UI-thread helpers to publish state for the hook.
fn publish_desktop_cache(app: &App) {
    DESK_LIST.store(app.hit.list_view.0 as isize, Ordering::Relaxed);
    DESK_DEF.store(app.hit.def_view.0 as isize, Ordering::Relaxed);
    DESK_SHELL.store(app.hit.shell.0 as isize, Ordering::Relaxed);
}
fn publish_menu_state(app: &App) {
    MENU_OPEN.store(app.menu_open, Ordering::Relaxed);
    MENU_WND_PUB.store(app.menu_wnd.0 as isize, Ordering::Relaxed);
    SUB_WND_PUB.store(app.sub_wnd.0 as isize, Ordering::Relaxed);
    if !app.menu_open {
        clear_published_rects();
        return;
    }
    for i in 0..4 {
        if i < app.island_rects.len() && app.island_rects[i].w > 0.0 {
            let r = app.island_rects[i];
            publish_rect(
                i,
                app.win_pos.x + r.x as i32,
                app.win_pos.y + r.y as i32,
                r.w as i32,
                r.h as i32,
            );
        } else {
            publish_rect(i, 0, 0, 0, 0);
        }
    }
    if app.sub_open {
        publish_rect(
            4,
            app.sub_pos.x + app.sub_island.x as i32,
            app.sub_pos.y + app.sub_island.y as i32,
            app.sub_island.w as i32,
            app.sub_island.h as i32,
        );
    } else {
        publish_rect(4, 0, 0, 0, 0);
    }
}

// ------------------------------------------------------------------ tray ---
fn tray_add(app: &mut App) {
    unsafe {
        app.tray = NOTIFYICONDATAW::default();
        app.tray.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        app.tray.hWnd = app.main_wnd;
        app.tray.uID = 1;
        app.tray.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        app.tray.uCallbackMessage = WM_APP_TRAY;
        let inst = GetModuleHandleW(None).unwrap_or_default();
        app.tray.hIcon = LoadIconW(Some(inst.into()), PCWSTR(1 as *const u16))
            .unwrap_or_else(|_| LoadIconW(None, IDI_APPLICATION).unwrap_or_default());
        let tip = wide("PIP MENU - desktop right-click menu");
        for (i, c) in tip.iter().take(127).enumerate() {
            app.tray.szTip[i] = *c;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &app.tray);
    }
}
fn tray_balloon(app: &mut App, title: &str, text: &str) {
    unsafe {
        let mut nid = app.tray;
        nid.uFlags = NIF_INFO;
        let t = wide(title);
        for i in 0..64 {
            nid.szInfoTitle[i] = 0;
        }
        for (i, c) in t.iter().take(63).enumerate() {
            nid.szInfoTitle[i] = *c;
        }
        let b = wide(text);
        for i in 0..256 {
            nid.szInfo[i] = 0;
        }
        for (i, c) in b.iter().take(255).enumerate() {
            nid.szInfo[i] = *c;
        }
        nid.dwInfoFlags = NIIF_INFO;
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}
fn tray_menu(app: &mut App) {
    unsafe {
        let menu = match CreatePopupMenu() {
            Ok(m) => m,
            Err(_) => return,
        };
        let _ = AppendMenuW(menu, MF_STRING, 100, PCWSTR(wide("PIP MENU").as_ptr()));
        let _ = EnableMenuItem(menu, 100, MF_BYCOMMAND | MF_GRAYED);
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let label = if app.cfg.enabled {
            "Disable (original menu)"
        } else {
            "Enable PIP MENU"
        };
        let _ = AppendMenuW(menu, MF_STRING, 101, PCWSTR(wide(label).as_ptr()));
        let _ = AppendMenuW(menu, MF_STRING, 102, PCWSTR(wide("Settings...").as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, 103, PCWSTR(wide("Exit PIP MENU").as_ptr()));
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let _ = SetForegroundWindow(app.main_wnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            Some(0),
            app.main_wnd,
            None,
        );
        let _ = PostMessageW(Some(app.main_wnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 {
            101 => toggle_enabled(app),
            102 => open_settings(app),
            103 => {
                let _ = PostMessageW(Some(app.main_wnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
    }
}
fn toggle_enabled(app: &mut App) {
    app.cfg.enabled = !app.cfg.enabled;
    HOOK_FAILSAFE.store(false, Ordering::Relaxed);
    HOOK_ENABLED.store(app.cfg.enabled, Ordering::Relaxed);
    app.cfg.save();
    log(&format!("PIP MENU enabled={} (toggled)", app.cfg.enabled));
    if !app.cfg.enabled {
        hide_menu_now(app);
    }
    let text = if app.cfg.enabled {
        "PIP MENU is on. Right-click the empty desktop."
    } else {
        "PIP MENU is off. The original Windows menu is back. Ctrl+Alt+M turns it on."
    };
    tray_balloon(app, "PIP MENU", text);
}

// -------------------------------------------------------------- settings ---
// v1.2: custom-drawn dark Liquid Glass settings panel (no plain Win32
// dialog look, no white strokes): left sidebar sections, filled icons,
// toggle switches, sliders, segmented controls, accent swatches,
// hide-item toggles, tidy shortcut editor and a live mini preview.
// Changes apply + persist immediately. Only the shortcut name/path
// EDITs and LISTBOX are real child controls (dark-themed).
const IDC_SC_LIST: i32 = 2201;
const IDC_SC_NAME: i32 = 2202;
const IDC_SC_PATH: i32 = 2203;
const SET_W: f32 = 900.0;
const SET_H: f32 = 640.0;
fn make_control(
    class: &str,
    text: &str,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: HWND,
    id: i32,
    font: HFONT,
) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide(class).as_ptr()),
            PCWSTR(wide(text).as_ptr()),
            WINDOW_STYLE(style),
            x,
            y,
            w,
            h,
            Some(parent),
            Some(HMENU(id as isize as *mut c_void)),
            Some(inst.into()),
            None,
        )
        .unwrap_or_default();
        if !hwnd.is_invalid() && !font.is_invalid() {
            let _ = SendMessageW(hwnd, WM_SETFONT, Some(WPARAM(font.0 as usize)), Some(LPARAM(1)));
        }
        hwnd
    }
}
fn ctrl(parent: HWND, id: i32) -> HWND {
    unsafe { GetDlgItem(Some(parent), id).unwrap_or_default() }
}
fn get_text(hwnd: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}
fn refresh_shortcut_list(app: &App, parent: HWND) {
    unsafe {
        let list = ctrl(parent, IDC_SC_LIST);
        let _ = SendMessageW(list, LB_RESETCONTENT, None, None);
        for sc in &app.edit_shortcuts {
            let label = wide(&format!("{}  -  {}", sc.name, sc.path));
            let _ = SendMessageW(list, LB_ADDSTRING, None, Some(LPARAM(label.as_ptr() as isize)));
        }
    }
}
fn settings_apply(app: &mut App) {
    app.cfg.shortcuts = app.edit_shortcuts.clone();
    app.cfg.save();
    HOOK_FAILSAFE.store(false, Ordering::Relaxed);
    HOOK_ENABLED.store(app.cfg.enabled, Ordering::Relaxed);
    app.model = build_model(&app.cfg.clone());
    if !app.cfg.enabled {
        hide_menu_now(app);
    }
    if !app.settings_wnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(app.settings_wnd), None, false);
        }
    }
}
fn layout_settings_children(app: &App) {
    if app.settings_wnd.is_invalid() {
        return;
    }
    let s = app.set_scale;
    let show = app.set_section == 2;
    unsafe {
        for (id, x, y, w, h) in [
            (IDC_SC_LIST, 224.0, 128.0, 424.0, 176.0),
            (IDC_SC_NAME, 224.0, 344.0, 424.0, 34.0),
            (IDC_SC_PATH, 224.0, 414.0, 424.0, 34.0),
        ] {
            let c = ctrl(app.settings_wnd, id);
            if !c.is_invalid() {
                let _ = MoveWindow(
                    c,
                    (x * s) as i32,
                    (y * s) as i32,
                    (w * s) as i32,
                    (h * s) as i32,
                    true,
                );
                let _ = ShowWindow(c, if show { SW_SHOW } else { SW_HIDE });
            }
        }
    }
}
fn open_settings(app: &mut App) {
    if !app.settings_wnd.is_invalid() {
        app.set_startup = start_with_windows();
        layout_settings_children(app);
        unsafe {
            let _ = ShowWindow(app.settings_wnd, SW_SHOW);
            let _ = SetForegroundWindow(app.settings_wnd);
            let _ = InvalidateRect(Some(app.settings_wnd), None, false);
        }
        return;
    }
    app.edit_shortcuts = app.cfg.shortcuts.clone();
    app.set_startup = start_with_windows();
    app.set_hover = -1;
    app.set_drag = -1;
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(mon, &mut mi);
        let mut dpi_x = 96u32;
        let mut dpi_y = 96u32;
        if GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y).is_ok() {
            app.set_scale = dpi_x as f32 / 96.0;
        }
        // Clamp scale so the panel always fits the work area.
        let work_w = (mi.rcWork.right - mi.rcWork.left) as f32;
        let work_h = (mi.rcWork.bottom - mi.rcWork.top) as f32;
        app.set_scale = app
            .set_scale
            .min(work_w / (SET_W + 24.0))
            .min(work_h / (SET_H + 24.0))
            .max(0.6);
        let s = app.set_scale;
        let (w, h) = ((SET_W * s) as i32, (SET_H * s) as i32);
        let x = mi.rcWork.left + ((mi.rcWork.right - mi.rcWork.left) - w) / 2;
        let y = mi.rcWork.top + ((mi.rcWork.bottom - mi.rcWork.top) - h) / 2;
        // Snapshot-blur backdrop behind the panel (dark glass over it).
        let mut cfg = app.cfg.clone();
        cfg.blur = true;
        app.set_backdrop = capture_blurred(&cfg, x, y, w, h).map(|(b, _)| b);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(wide("PipMenuSettings").as_ptr()),
            PCWSTR(wide("PIP MENU settings").as_ptr()),
            WS_POPUP | WS_SYSMENU | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            x,
            y.max(mi.rcWork.top),
            w,
            h,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap_or_default();
        if hwnd.is_invalid() {
            return;
        }
        app.settings_wnd = hwnd;
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, (36.0 * s) as i32, (36.0 * s) as i32);
        let _ = SetWindowRgn(hwnd, Some(rgn), true);
        enable_dwm_blur(
            hwnd,
            &[RF { x: 0.0, y: 0.0, w: w as f32, h: h as f32 }],
            18.0 * s,
        );
        let font = app.ui_font;
        make_control(
            "LISTBOX",
            "",
            WS_CHILD.0 | WS_VSCROLL.0 | LBS_NOTIFY as u32,
            0, 0, 10, 10,
            hwnd,
            IDC_SC_LIST,
            font,
        );
        make_control(
            "EDIT",
            "",
            WS_CHILD.0 | ES_AUTOHSCROLL as u32 | WS_TABSTOP.0,
            0, 0, 10, 10,
            hwnd,
            IDC_SC_NAME,
            font,
        );
        make_control(
            "EDIT",
            "",
            WS_CHILD.0 | ES_AUTOHSCROLL as u32 | WS_TABSTOP.0,
            0, 0, 10, 10,
            hwnd,
            IDC_SC_PATH,
            font,
        );
        layout_settings_children(app);
        refresh_shortcut_list(app, hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}
// --- settings painting helpers (fills only, never white strokes) ---
fn set_rr(gfx: &Gfx, r: RF, radius: f32, color: u32) {
    let p = Path::round_rect(r.x, r.y, r.w, r.h, radius);
    gfx.fill_path(&Brush::solid(color), &p);
}
fn set_text(app: &mut App, gfx: &Gfx, text: &str, r: RF, px: f32, bold: bool, color: u32, align: StringAlignment) {
    draw_text(gfx, &mut app.fonts, text, r, px, bold, color, align);
}
const SET_WHITE: u32 = 0xfff6f6f8; // PIP BAR text #f6f6f8
const SET_DIM: u32 = 0xffc9c2ba; // warm grey secondary
const SET_CARD: u32 = 0x14ffffff; // PIP BAR card white 0.065-ish
fn draw_toggle(app: &mut App, gfx: &Gfx, x: f32, y: f32, s: f32, on: bool) {
    let track = RF { x, y, w: 46.0 * s, h: 26.0 * s };
    set_rr(
        gfx,
        track,
        13.0 * s,
        if on { accent_color(&app.cfg, 255) } else { argb(52, 255, 255, 255) },
    );
    let kx = if on { x + 23.0 * s } else { x + 3.0 * s };
    let knob = Path::round_rect(kx, y + 3.0 * s, 20.0 * s, 20.0 * s, 10.0 * s);
    gfx.fill_path(&Brush::solid(argb(255, 255, 255, 255)), &knob);
}
fn vis_icon(key: &str) -> Icon {
    match key {
        "view" => Icon::Eye,
        "sort" => Icon::Sort,
        "refresh" => Icon::Refresh,
        "paste" => Icon::Paste,
        "copy" => Icon::Copy,
        "undo" => Icon::Undo,
        "selectall" => Icon::Select,
        "terminal" => Icon::Terminal,
        "new" => Icon::Plus,
        "goto" => Icon::Goto,
        "clipboard" => Icon::Clipboard,
        "recent" => Icon::Clock,
        "copypath" => Icon::Copy,
        "nextwall" => Icon::Wallpaper,
        "personalize" => Icon::Palette,
        "display" => Icon::Monitor,
        "recycle" => Icon::Trash,
        "systools" => Icon::Tools,
        _ => Icon::Power,
    }
}
fn paint_settings(app: &mut App, hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc = BeginPaint(hwnd, &mut ps);
        if hdc.is_invalid() {
            return;
        }
        let s = app.set_scale;
        let (w, h) = ((SET_W * s) as i32, (SET_H * s) as i32);
        // Double-buffer into a CACHED GDI+ bitmap (no alloc per paint).
        let need_new = match &app.set_canvas {
            Some(c) => c.w != w || c.h != h || c.bmp.is_null(),
            None => true,
        };
        if need_new {
            let mut bmp: *mut GpBitmap = null_mut();
            let _ = GdipCreateBitmapFromScan0(w, h, 0, PX_ARGB, None, &mut bmp);
            if bmp.is_null() {
                let _ = EndPaint(hwnd, &ps);
                return;
            }
            app.set_canvas = Some(GpBitmapWrap { bmp, w, h });
        }
        // Borrow the bitmap handle without taking ownership.
        let (cbmp, cw2, ch2) = {
            let c = app.set_canvas.as_ref().unwrap();
            (c.bmp, c.w, c.h)
        };
        let canvas = GpBitmapWrap { bmp: cbmp, w: cw2, h: ch2 };
        if let Some(gfx) = Gfx::from_bitmap(&canvas) {
            draw_settings(app, &gfx, w as f32, h as f32);
            drop(gfx);
            if let Some(screen) = Gfx::from_hdc(hdc) {
                screen.draw_image(&canvas, 0.0, 0.0, w as f32, h as f32);
            }
        }
        std::mem::forget(canvas); // cached bitmap stays alive in App
        let _ = EndPaint(hwnd, &ps);
    }
}
fn draw_logo(app: &mut App, gfx: &Gfx, r: RF) -> bool {
    if app.logo_bmp.is_none() {
        static LOGO_PNG: &[u8] = include_bytes!("../assets/logo256.png");
        unsafe {
            if let Some(stream) = SHCreateMemStream(Some(LOGO_PNG)) {
                let mut bmp: *mut GpBitmap = null_mut();
                let _ = GdipCreateBitmapFromStream(&stream, &mut bmp);
                if !bmp.is_null() {
                    app.logo_bmp = Some(GpBitmapWrap { bmp, w: 256, h: 256 });
                }
            }
        }
    }
    match &app.logo_bmp {
        Some(logo) => {
            let wrap = GpBitmapWrap { bmp: logo.bmp, w: logo.w, h: logo.h };
            gfx.draw_image(&wrap, r.x, r.y, r.w, r.h);
            std::mem::forget(wrap);
            true
        }
        None => false,
    }
}
fn draw_settings(app: &mut App, gfx: &Gfx, w: f32, h: f32) {
    let s = app.set_scale;
    app.set_regions.clear();
    let mut reg = |app: &mut App, id: i32, r: RF| app.set_regions.push((id, r));
    // Background: blurred snapshot + dense dark tint (PIP BAR match).
    gfx.clear(argb(255, 13, 14, 22));
    if let Some(bd) = &app.set_backdrop {
        let wrap = GpBitmapWrap { bmp: bd.bmp, w: bd.w, h: bd.h };
        gfx.draw_image(&wrap, 0.0, 0.0, w, h);
        std::mem::forget(wrap);
    }
    let hue = accent_hue(&app.cfg);
    let (br, bgc, bb) = hsl_rgb(hue, 0.16, 0.075);
    let (dr, dg, db) = hsl_rgb(hue, 0.20, 0.055);
    let tint = Brush::linear(0.0, 0.0, 0.0, h, argb(168, br, bgc, bb), argb(188, dr, dg, db));
    gfx.fill_rect(&tint, 0.0, 0.0, w, h);
    // Sidebar
    set_rr(gfx, RF { x: 0.0, y: 0.0, w: 196.0 * s, h }, 0.0, argb(26, 255, 255, 255));
    if !draw_logo(app, gfx, RF { x: 20.0 * s, y: 22.0 * s, w: 38.0 * s, h: 38.0 * s }) {
        draw_icon(gfx, Icon::Gear, 38.0 * s, 42.0 * s, 26.0 * s, accent_bright(&app.cfg, 255));
    }
    set_text(app, gfx, "PIP MENU", RF { x: 58.0 * s, y: 26.0 * s, w: 130.0 * s, h: 32.0 * s }, 19.0 * s, true, SET_WHITE, StringAlignmentNear);
    set_text(app, gfx, "Settings", RF { x: 24.0 * s, y: 66.0 * s, w: 150.0 * s, h: 22.0 * s }, 12.5 * s, false, SET_DIM, StringAlignmentNear);
    let sections = [
        (Icon::Palette, "Appearance"),
        (Icon::List, "Menu items"),
        (Icon::Star, "Pinned apps"),
        (Icon::Home, "About"),
    ];
    for (i, (icon, name)) in sections.iter().enumerate() {
        let r = RF { x: 14.0 * s, y: (118.0 + i as f32 * 54.0) * s, w: 168.0 * s, h: 44.0 * s };
        let sel = app.set_section == i as i32;
        if sel {
            set_rr(gfx, r, 13.0 * s, accent_color(&app.cfg, 64));
        } else if app.set_hover == 1 + i as i32 {
            set_rr(gfx, r, 13.0 * s, argb(30, 255, 255, 255));
        }
        draw_icon(gfx, *icon, r.x + 24.0 * s, r.y + r.h / 2.0, 20.0 * s,
            if sel { accent_bright(&app.cfg, 255) } else { argb(255, 208, 220, 248) });
        set_text(app, gfx, name, RF { x: r.x + 44.0 * s, y: r.y, w: r.w - 48.0 * s, h: r.h },
            14.0 * s, sel, if sel { SET_WHITE } else { SET_DIM }, StringAlignmentNear);
        reg(app, 1 + i as i32, r);
    }
    // Settings footer: author's name, always visible.
    set_text(app, gfx, "by Mohammad Arafat", RF { x: 24.0 * s, y: h - 70.0 * s, w: 164.0 * s, h: 20.0 * s }, 11.5 * s, true, SET_WHITE, StringAlignmentNear);
    set_text(app, gfx, "@Arfat9715", RF { x: 24.0 * s, y: h - 50.0 * s, w: 160.0 * s, h: 20.0 * s }, 11.0 * s, false, SET_DIM, StringAlignmentNear);
    set_text(app, gfx, "Changes apply instantly", RF { x: 24.0 * s, y: h - 30.0 * s, w: 160.0 * s, h: 20.0 * s }, 11.0 * s, false, SET_DIM, StringAlignmentNear);
    // Title + close
    let title = sections[app.set_section.clamp(0, 3) as usize].1;
    set_text(app, gfx, title, RF { x: 224.0 * s, y: 26.0 * s, w: 300.0 * s, h: 34.0 * s }, 22.0 * s, true, SET_WHITE, StringAlignmentNear);
    let close = RF { x: w - 52.0 * s, y: 20.0 * s, w: 34.0 * s, h: 34.0 * s };
    if app.set_hover == 10 {
        set_rr(gfx, close, 17.0 * s, argb(200, 190, 60, 60));
    }
    set_text(app, gfx, "✕", close, 15.0 * s, true, SET_WHITE, StringAlignmentCenter);
    reg(app, 10, close);
    let cx = 224.0 * s;
    let cw = 424.0 * s;
    match app.set_section {
        0 => draw_settings_appearance(app, gfx, cx, cw, s),
        1 => draw_settings_items(app, gfx, cx, cw, s),
        2 => draw_settings_shortcuts(app, gfx, cx, cw, s),
        _ => draw_settings_about(app, gfx, cx, cw, s),
    }
    draw_settings_preview(app, gfx, s);
    // Done button
    let done = RF { x: w - 150.0 * s, y: h - 62.0 * s, w: 124.0 * s, h: 40.0 * s };
    set_rr(gfx, done, 13.0 * s, accent_color(&app.cfg, if app.set_hover == 11 { 255 } else { 225 }));
    set_text(app, gfx, "Done", done, 14.5 * s, true, argb(255, 255, 255, 255), StringAlignmentCenter);
    reg(app, 11, done);
}
fn set_label(app: &mut App, gfx: &Gfx, text: &str, x: f32, y: f32, s: f32) {
    set_text(app, gfx, text, RF { x, y, w: 300.0 * s, h: 22.0 * s }, 13.0 * s, true, SET_WHITE, StringAlignmentNear);
}
fn draw_segmented(app: &mut App, gfx: &Gfx, x: f32, y: f32, w: f32, s: f32, labels: &[&str], sel: i32, base_id: i32) {
    let r = RF { x, y, w, h: 38.0 * s };
    set_rr(gfx, r, 12.0 * s, argb(36, 255, 255, 255));
    let seg_w = w / labels.len() as f32;
    for (i, label) in labels.iter().enumerate() {
        let sr = RF { x: x + seg_w * i as f32 + 3.0 * s, y: y + 3.0 * s, w: seg_w - 6.0 * s, h: 32.0 * s };
        if sel == i as i32 {
            set_rr(gfx, sr, 9.0 * s, accent_color(&app.cfg, 255));
        }
        set_text(app, gfx, label, sr, 13.0 * s, sel == i as i32,
            if sel == i as i32 { argb(255, 255, 255, 255) } else { SET_DIM }, StringAlignmentCenter);
        app.set_regions.push((base_id + i as i32, RF { x: x + seg_w * i as f32, y, w: seg_w, h: 38.0 * s }));
    }
}
fn draw_slider(app: &mut App, gfx: &Gfx, x: f32, y: f32, w: f32, s: f32, frac: f32, id: i32) {
    let track = RF { x, y: y + 9.0 * s, w, h: 6.0 * s };
    set_rr(gfx, track, 3.0 * s, argb(46, 255, 255, 255)); // PIP BAR track
    let fill = RF { x, y: track.y, w: (w * frac.clamp(0.0, 1.0)).max(6.0 * s), h: 6.0 * s };
    set_rr(gfx, fill, 3.0 * s, accent_color(&app.cfg, 255));
    let kx = x + w * frac.clamp(0.0, 1.0) - 11.0 * s;
    let knob = Path::round_rect(kx, y + 1.0 * s, 22.0 * s, 22.0 * s, 11.0 * s);
    gfx.fill_path(&Brush::solid(argb(255, 255, 255, 255)), &knob);
    app.set_regions.push((id, RF { x: x - 6.0 * s, y: y - 4.0 * s, w: w + 12.0 * s, h: 32.0 * s }));
}
fn draw_toggle_row(app: &mut App, gfx: &Gfx, x: f32, y: f32, w: f32, s: f32, icon: Icon, label: &str, on: bool, id: i32) {
    let r = RF { x, y, w, h: 42.0 * s };
    if app.set_hover == id {
        set_rr(gfx, r, 12.0 * s, argb(24, 255, 255, 255));
    }
    draw_icon(gfx, icon, x + 16.0 * s, y + 21.0 * s, 18.0 * s, argb(255, 208, 220, 248));
    set_text(app, gfx, label, RF { x: x + 32.0 * s, y, w: w - 88.0 * s, h: 42.0 * s }, 13.0 * s, false, SET_WHITE, StringAlignmentNear);
    draw_toggle(app, gfx, x + w - 52.0 * s, y + 8.0 * s, s, on);
    app.set_regions.push((id, r));
}
fn draw_settings_appearance(app: &mut App, gfx: &Gfx, cx: f32, cw: f32, s: f32) {
    let mut y = 78.0 * s;
    set_label(app, gfx, "Theme", cx, y, s);
    draw_segmented(app, gfx, cx, y + 26.0 * s, cw, s, &["Dark", "Light", "Auto"], app.cfg.theme, 40);
    y += 74.0 * s;
    set_label(app, gfx, "Accent colour", cx, y, s);
    for i in 0..6 {
        let (r, g, b) = ACCENTS[i];
        let sr = RF { x: cx + i as f32 * 52.0 * s, y: y + 28.0 * s, w: 38.0 * s, h: 38.0 * s };
        if app.cfg.accent == i {
            set_rr(gfx, RF { x: sr.x - 4.0 * s, y: sr.y - 4.0 * s, w: sr.w + 8.0 * s, h: sr.h + 8.0 * s }, 23.0 * s, argb(70, 255, 255, 255));
        }
        let p = Path::round_rect(sr.x, sr.y, sr.w, sr.h, 19.0 * s);
        gfx.fill_path(&Brush::solid(argb(255, r, g, b)), &p);
        if app.cfg.accent == i {
            set_text(app, gfx, "✓", sr, 17.0 * s, true, argb(255, 255, 255, 255), StringAlignmentCenter);
        }
        app.set_regions.push((60 + i as i32, sr));
    }
    y += 80.0 * s;
    set_label(app, gfx, "Glass opacity", cx, y, s);
    set_text(app, gfx, &format!("{}%", app.cfg.opacity), RF { x: cx + cw - 70.0 * s, y, w: 70.0 * s, h: 22.0 * s }, 13.0 * s, true, SET_DIM, StringAlignmentFar);
    draw_slider(app, gfx, cx, y + 28.0 * s, cw, s, (app.cfg.opacity - 70) as f32 / 30.0, 30);
    y += 62.0 * s;
    set_label(app, gfx, "Density", cx, y, s);
    draw_segmented(app, gfx, cx, y + 26.0 * s, cw * 0.58, s, &["Comfortable", "Compact"], app.cfg.density, 50);
    y += 74.0 * s;
    set_label(app, gfx, "Animation speed", cx, y, s);
    let speed_name = ["Slow", "Normal", "Fast"][app.cfg.anim_speed.clamp(0, 2) as usize];
    set_text(app, gfx, speed_name, RF { x: cx + cw - 90.0 * s, y, w: 90.0 * s, h: 22.0 * s }, 13.0 * s, true, SET_DIM, StringAlignmentFar);
    draw_slider(app, gfx, cx, y + 28.0 * s, cw, s, app.cfg.anim_speed as f32 / 2.0, 31);
    y += 58.0 * s;
    set_label(app, gfx, "Blur strength", cx, y, s);
    set_text(app, gfx, &format!("{}%", app.cfg.blur_strength), RF { x: cx + cw - 70.0 * s, y, w: 70.0 * s, h: 22.0 * s }, 13.0 * s, true, SET_DIM, StringAlignmentFar);
    draw_slider(app, gfx, cx, y + 28.0 * s, cw, s, app.cfg.blur_strength as f32 / 100.0, 32);
    y += 58.0 * s;
    let col_w = (cw - 12.0 * s) / 2.0;
    let rows: [(Icon, &str, bool, i32); 6] = [
        (Icon::Power, "Enable PIP MENU", app.cfg.enabled, 20),
        (Icon::Home, "Start with Windows", app.set_startup, 21),
        (Icon::Search, "Search box", app.cfg.search, 22),
        (Icon::Activity, "Animation", app.cfg.animation, 23),
        (Icon::Eye, "Glass blur", app.cfg.blur, 24),
        (Icon::Moon, "Shadows", app.cfg.shadows, 25),
    ];
    for (i, (icon, label, on, id)) in rows.iter().enumerate() {
        let x = cx + (i % 2) as f32 * (col_w + 12.0 * s);
        let yy = y + (i / 2) as f32 * 44.0 * s;
        draw_toggle_row(app, gfx, x, yy, col_w, s, *icon, label, *on, *id);
    }
}
fn draw_settings_items(app: &mut App, gfx: &Gfx, cx: f32, cw: f32, s: f32) {
    set_text(app, gfx, "Choose what shows in the menu", RF { x: cx, y: 72.0 * s, w: cw, h: 22.0 * s }, 12.5 * s, false, SET_DIM, StringAlignmentNear);
    let col_w = (cw - 12.0 * s) / 2.0;
    for (i, (key, name)) in VIS_ITEMS.iter().enumerate() {
        let x = cx + (i % 2) as f32 * (col_w + 12.0 * s);
        let y = (104.0 + (i / 2) as f32 * 48.0) * s;
        let on = app.cfg.visible(key);
        draw_toggle_row(app, gfx, x, y, col_w, s, vis_icon(key), name, on, 100 + i as i32);
    }
}
fn draw_settings_shortcuts(app: &mut App, gfx: &Gfx, cx: f32, cw: f32, s: f32) {
    set_text(app, gfx, "Pin favourite apps - they appear in the menu", RF { x: cx, y: 72.0 * s, w: cw, h: 22.0 * s }, 12.5 * s, false, SET_DIM, StringAlignmentNear);
    set_rr(gfx, RF { x: cx - 6.0 * s, y: 122.0 * s, w: cw + 12.0 * s, h: 188.0 * s }, 14.0 * s, SET_CARD);
    set_label(app, gfx, "Name", cx, 320.0 * s, s);
    set_rr(gfx, RF { x: cx - 6.0 * s, y: 338.0 * s, w: cw + 12.0 * s, h: 46.0 * s }, 12.0 * s, SET_CARD);
    set_label(app, gfx, "Path / URL", cx, 390.0 * s, s);
    set_rr(gfx, RF { x: cx - 6.0 * s, y: 408.0 * s, w: cw + 12.0 * s, h: 46.0 * s }, 12.0 * s, SET_CARD);
    let buttons = [(200, "Pin app"), (201, "Unpin"), (202, "Browse...")];
    for (i, (id, label)) in buttons.iter().enumerate() {
        let r = RF { x: cx + i as f32 * 142.0 * s, y: 470.0 * s, w: 132.0 * s, h: 40.0 * s };
        set_rr(gfx, r, 12.0 * s, if *id == 200 { accent_color(&app.cfg, 255) } else { argb(if app.set_hover == *id { 58 } else { 38 }, 255, 255, 255) });
        set_text(app, gfx, label, r, 13.0 * s, *id == 200, SET_WHITE, StringAlignmentCenter);
        app.set_regions.push((*id, r));
    }
    set_text(app, gfx, &format!("{} of 10 pinned favourites", app.edit_shortcuts.len()),
        RF { x: cx, y: 524.0 * s, w: cw, h: 20.0 * s }, 12.0 * s, false, SET_DIM, StringAlignmentNear);
}
fn draw_settings_about(app: &mut App, gfx: &Gfx, cx: f32, cw: f32, s: f32) {
    let badge = RF { x: cx, y: 92.0 * s, w: 72.0 * s, h: 72.0 * s };
    if !draw_logo(app, gfx, badge) {
        set_rr(gfx, badge, 22.0 * s, accent_color(&app.cfg, 255));
        draw_icon(gfx, Icon::Gear, badge.x + 36.0 * s, badge.y + 36.0 * s, 40.0 * s, argb(255, 255, 255, 255));
    }
    set_text(app, gfx, "PIP MENU", RF { x: cx + 90.0 * s, y: 100.0 * s, w: 280.0 * s, h: 34.0 * s }, 24.0 * s, true, SET_WHITE, StringAlignmentNear);
    set_text(app, gfx, "Version 1.3.3 · Dark Liquid Glass", RF { x: cx + 90.0 * s, y: 136.0 * s, w: 300.0 * s, h: 22.0 * s }, 13.0 * s, false, SET_DIM, StringAlignmentNear);
    let lines = [
        "by Mohammad Arafat (Arfat9715)",
        "Copyright \u{00a9} 2026 Mohammad Arafat",
        "A fast Floating Islands right-click menu for the",
        "Windows desktop. One Rust EXE, no installer,",
        "no downloads, nothing else to install.",
        "",
        "Right-click empty desktop: PIP MENU",
        "Right-click an icon: original Windows menu",
        "Ctrl+Alt+M: pause / resume",
        "",
        "Settings: %LOCALAPPDATA%\\PIP MENU\\config.ini",
        "Icons: Fluent UI filled (MIT) · GPL-3.0",
    ];
    for (i, line) in lines.iter().enumerate() {
        set_text(app, gfx, line, RF { x: cx, y: (188.0 + i as f32 * 23.0) * s, w: cw, h: 22.0 * s },
            13.0 * s, false, if i < 3 { SET_WHITE } else { SET_DIM }, StringAlignmentNear);
    }
    for (i, (id, label)) in [(210, "Open config folder"), (211, "View log")].iter().enumerate() {
        let r = RF { x: cx + i as f32 * 196.0 * s, y: 470.0 * s, w: 186.0 * s, h: 40.0 * s };
        set_rr(gfx, r, 12.0 * s, argb(if app.set_hover == *id { 58 } else { 38 }, 255, 255, 255));
        set_text(app, gfx, label, r, 13.0 * s, false, SET_WHITE, StringAlignmentCenter);
        app.set_regions.push((*id, r));
    }
}
fn draw_settings_preview(app: &mut App, gfx: &Gfx, s: f32) {
    let card = RF { x: 672.0 * s, y: 78.0 * s, w: 204.0 * s, h: 470.0 * s };
    // Colourful "wallpaper" so the glass tint is visible in preview.
    let st = gfx.save();
    let clip = Path::round_rect(card.x, card.y, card.w, card.h, 20.0 * s);
    gfx.set_clip_path(&clip);
    let bg = Brush::linear(card.x, card.y, card.x + card.w, card.y + card.h,
        argb(255, 56, 120, 220), argb(255, 236, 130, 170));
    gfx.fill_rect(&bg, card.x, card.y, card.w, card.h);
    let dark = app.cfg.theme != 1;
    let hue = accent_hue(&app.cfg);
    let island = RF { x: card.x + 14.0 * s, y: card.y + 44.0 * s, w: card.w - 28.0 * s, h: 392.0 * s };
    // feathered rim, same as the real menu
    for (i, a) in [96u8, 68, 46, 31, 20, 12, 6].iter().enumerate() {
        let d = i as f32 * 1.05 * s;
        let fp = Path::round_rect(island.x - d, island.y - d, island.w + d * 2.0, island.h + d * 2.0, 18.0 * s + d);
        gfx.draw_path(&Pen::new(if dark { argb(*a, 10, 11, 19) } else { argb(*a, 242, 246, 252) }, 1.7 * s), &fp);
    }
    let ip = Path::round_rect(island.x, island.y, island.w, island.h, 18.0 * s);
    let tint = if dark {
        let dark_a = (0.58 + (app.cfg.opacity as f32 - 92.0) * 0.01).clamp(0.42, 0.80);
        let (br, bgc, bb) = hsl_rgb(hue, 0.16, 0.075);
        let (dr, dg, db) = hsl_rgb(hue, 0.20, 0.055);
        Brush::linear(island.x, island.y, island.x, island.y + island.h,
            argb((dark_a * 255.0) as u8, br, bgc, bb),
            argb(((dark_a + 0.07).min(0.90) * 255.0) as u8, dr, dg, db))
    } else {
        Brush::linear(island.x, island.y, island.x, island.y + island.h,
            argb(215, 255, 255, 255), argb(228, 240, 244, 250))
    };
    gfx.fill_path(&tint, &ip);
    let text_col = if dark { SET_WHITE } else { argb(255, 22, 28, 40) };
    let icon_col = if dark { argb(255, 208, 220, 248) } else { accent_color(&app.cfg, 255) };
    let mut y = island.y + 12.0 * s;
    if app.cfg.search {
        let sr = RF { x: island.x + 10.0 * s, y, w: island.w - 20.0 * s, h: 30.0 * s };
        // Same transparent Liquid Glass search fill as the real menu:
        // no opaque inset, backdrop blur shows through.
        set_rr(gfx, sr, 10.0 * s, if dark { argb(36, 10, 14, 28) } else { argb(18, 30, 45, 70) });
        draw_icon(gfx, Icon::Search, sr.x + 15.0 * s, sr.y + 15.0 * s, 14.0 * s, icon_col);
        set_text(app, gfx, "Search actions...", RF { x: sr.x + 28.0 * s, y: sr.y, w: sr.w - 32.0 * s, h: sr.h },
            11.0 * s, false, if dark { argb(225, 205, 213, 230) } else { SET_DIM }, StringAlignmentNear);
        y += 40.0 * s;
    }
    // quick tiles
    let tiles = [(Icon::Refresh, "Refresh"), (Icon::Copy, "Copy"), (Icon::Paste, "Paste"), (Icon::Camera, "Shot")];
    let tw = (island.w - 20.0 * s - 18.0 * s) / 4.0;
    for (i, (icon, label)) in tiles.iter().enumerate() {
        let tr = RF { x: island.x + 10.0 * s + i as f32 * (tw + 6.0 * s), y, w: tw, h: 44.0 * s };
        draw_option_shadow(gfx, tr, 11.0 * s, s, dark, false, app.cfg.shadows);
        set_rr(gfx, tr, 11.0 * s, argb(if dark { 34 } else { 120 }, 255, 255, 255));
        draw_icon(gfx, *icon, tr.x + tr.w / 2.0, tr.y + 16.0 * s, 16.0 * s,
            if dark { accent_bright(&app.cfg, 255) } else { accent_color(&app.cfg, 255) });
        set_text(app, gfx, label, RF { x: tr.x, y: tr.y + 26.0 * s, w: tr.w, h: 14.0 * s }, 9.0 * s, true, text_col, StringAlignmentCenter);
    }
    y += 54.0 * s;
    let row_h = if app.cfg.density == 1 { 27.0 * s } else { 34.0 * s };
    let mut shown = 0;
    for (key, name) in VIS_ITEMS.iter() {
        if !app.cfg.visible(key) || shown >= 8 || matches!(*key, "refresh" | "copy" | "paste") {
            continue;
        }
        if shown == 1 {
            let hr = RF { x: island.x + 8.0 * s, y, w: island.w - 16.0 * s, h: row_h };
            draw_option_shadow(gfx, hr, 10.0 * s, s, dark, true, app.cfg.shadows);
            set_rr(gfx, hr, 10.0 * s, argb(if dark { 40 } else { 175 }, 255, 255, 255));
        }
        draw_icon(gfx, vis_icon(key), island.x + 24.0 * s, y + row_h / 2.0, 16.0 * s,
            if matches!(*key, "recycle" | "power") && dark { argb(255, 248, 113, 113) } else { icon_col });
        set_text(app, gfx, name, RF { x: island.x + 40.0 * s, y, w: island.w - 48.0 * s, h: row_h },
            11.5 * s, dark, text_col, StringAlignmentNear);
        y += row_h;
        shown += 1;
    }
    gfx.restore(st);
    set_text(app, gfx, "Live preview", RF { x: card.x, y: card.y + 10.0 * s, w: card.w, h: 22.0 * s },
        12.0 * s, true, argb(255, 255, 255, 255), StringAlignmentCenter);
}
fn settings_click(app: &mut App, id: i32, x: f32) {
    match id {
        1..=4 => {
            app.set_section = id - 1;
            layout_settings_children(app);
        }
        10 | 11 => unsafe {
            let _ = DestroyWindow(app.settings_wnd);
        },
        20 => { app.cfg.enabled = !app.cfg.enabled; settings_apply(app); }
        21 => {
            app.set_startup = !app.set_startup;
            set_start_with_windows(app.set_startup);
        }
        22 => { app.cfg.search = !app.cfg.search; settings_apply(app); }
        23 => { app.cfg.animation = !app.cfg.animation; settings_apply(app); }
        24 => { app.cfg.blur = !app.cfg.blur; settings_apply(app); }
        25 => { app.cfg.shadows = !app.cfg.shadows; settings_apply(app); }
        40..=42 => { app.cfg.theme = id - 40; settings_apply(app); }
        50..=51 => { app.cfg.density = id - 50; settings_apply(app); }
        60..=65 => { app.cfg.accent = (id - 60) as usize; settings_apply(app); }
        100..=118 => {
            let (key, _) = VIS_ITEMS[(id - 100) as usize];
            let now = app.cfg.visible(key);
            app.cfg.hide.insert(key, now);
            settings_apply(app);
        }
        200 => {
            let hwnd = app.settings_wnd;
            let name = get_text(ctrl(hwnd, IDC_SC_NAME)).trim().to_string();
            let path = get_text(ctrl(hwnd, IDC_SC_PATH)).trim().to_string();
            if !name.is_empty() && !path.is_empty() && app.edit_shortcuts.len() < 10 {
                app.edit_shortcuts.push(Shortcut { name, path });
                unsafe {
                    let _ = SetWindowTextW(ctrl(hwnd, IDC_SC_NAME), PCWSTR(wide("").as_ptr()));
                    let _ = SetWindowTextW(ctrl(hwnd, IDC_SC_PATH), PCWSTR(wide("").as_ptr()));
                }
                refresh_shortcut_list(app, hwnd);
                settings_apply(app);
            }
        }
        201 => {
            let hwnd = app.settings_wnd;
            let sel = unsafe { SendMessageW(ctrl(hwnd, IDC_SC_LIST), LB_GETCURSEL, None, None).0 };
            if sel >= 0 && (sel as usize) < app.edit_shortcuts.len() {
                app.edit_shortcuts.remove(sel as usize);
                refresh_shortcut_list(app, hwnd);
                settings_apply(app);
            }
        }
        202 => {
            let hwnd = app.settings_wnd;
            unsafe {
                let mut file = vec![0u16; 1024];
                let filter = wide("Programs and shortcuts\0*.exe;*.lnk;*.bat;*.cmd\0All files\0*.*\0");
                let mut ofn = OPENFILENAMEW::default();
                ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
                ofn.hwndOwner = hwnd;
                ofn.lpstrFilter = PCWSTR(filter.as_ptr());
                ofn.lpstrFile = PWSTR(file.as_mut_ptr());
                ofn.nMaxFile = file.len() as u32;
                ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
                if GetOpenFileNameW(&mut ofn).as_bool() {
                    let path = String::from_utf16_lossy(
                        &file[..file.iter().position(|c| *c == 0).unwrap_or(0)],
                    );
                    let _ = SetWindowTextW(ctrl(hwnd, IDC_SC_PATH), PCWSTR(wide(&path).as_ptr()));
                    if get_text(ctrl(hwnd, IDC_SC_NAME)).trim().is_empty() {
                        let stem = FsPath::new(&path)
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        let _ = SetWindowTextW(ctrl(hwnd, IDC_SC_NAME), PCWSTR(wide(&stem).as_ptr()));
                    }
                }
            }
        }
        210 => { shell_open(&appdata_dir(), "", "", "open"); }
        211 => {
            let log_path = format!("{}\\log.txt", appdata_dir());
            shell_open("notepad.exe", &format!("\"{log_path}\""), "", "open");
        }
        _ => {}
    }
    let _ = x;
    if !app.settings_wnd.is_invalid() {
        unsafe {
            let _ = InvalidateRect(Some(app.settings_wnd), None, false);
        }
    }
}
fn settings_slider_set(app: &mut App, id: i32, x: f32) {
    if let Some((_, r)) = app.set_regions.iter().find(|(rid, _)| *rid == id).cloned() {
        let frac = ((x - (r.x + 6.0 * app.set_scale)) / (r.w - 12.0 * app.set_scale)).clamp(0.0, 1.0);
        if id == 30 {
            app.cfg.opacity = (70.0 + frac * 30.0).round() as i32;
        } else if id == 31 {
            app.cfg.anim_speed = (frac * 2.0).round() as i32;
        } else if id == 32 {
            app.cfg.blur_strength = (frac * 100.0).round() as i32;
            if app.cfg.blur_strength > 0 {
                app.cfg.blur = true;
            }
        }
        // Live preview only while dragging; persist on mouse-up.
        // (v1.2 saved config + rebuilt model on EVERY mousemove = lag.)
        if !app.settings_wnd.is_invalid() {
            unsafe {
                let _ = InvalidateRect(Some(app.settings_wnd), None, false);
            }
        }
    }
}
unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| {
        settings_wnd_proc_inner(hwnd, msg, wp, lp)
    }));
    match result {
        Ok(r) => r,
        Err(_) => {
            log("panic caught in settings window proc");
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}
fn settings_wnd_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let app = app();
    unsafe {
        match msg {
            WM_PAINT => {
                paint_settings(app, hwnd);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_NCHITTEST => {
                let mut pt = POINT { x: lo_word(lp.0), y: hi_word(lp.0) };
                let _ = ScreenToClient(hwnd, &mut pt);
                let (x, y) = (pt.x as f32, pt.y as f32);
                // Drag by the title strip (except the close button).
                if y < 62.0 * app.set_scale && x < SET_W * app.set_scale - 60.0 * app.set_scale {
                    return LRESULT(HTCAPTION as isize);
                }
                LRESULT(HTCLIENT as isize)
            }
            WM_MOUSEMOVE => {
                let (x, y) = (lo_word(lp.0) as f32, hi_word(lp.0) as f32);
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                if app.set_drag >= 0 {
                    settings_slider_set(app, app.set_drag, x);
                    return LRESULT(0);
                }
                let hov = app
                    .set_regions
                    .iter()
                    .find(|(_, r)| r.contains(x, y))
                    .map(|(id, _)| *id)
                    .unwrap_or(-1);
                if hov != app.set_hover {
                    let old = app.set_hover;
                    app.set_hover = hov;
                    // Dirty-rect repaint: only the two hover areas.
                    for id in [old, hov] {
                        if let Some((_, r)) =
                            app.set_regions.iter().find(|(rid, _)| *rid == id)
                        {
                            let rc = RECT {
                                left: r.x as i32 - 2,
                                top: r.y as i32 - 2,
                                right: (r.x + r.w) as i32 + 2,
                                bottom: (r.y + r.h) as i32 + 2,
                            };
                            let _ = InvalidateRect(Some(hwnd), Some(&rc), false);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                app.set_hover = -1;
                let _ = InvalidateRect(Some(hwnd), None, false);
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (lo_word(lp.0) as f32, hi_word(lp.0) as f32);
                let hit = app
                    .set_regions
                    .iter()
                    .find(|(_, r)| r.contains(x, y))
                    .map(|(id, _)| *id);
                if let Some(id) = hit {
                    if id == 30 || id == 31 || id == 32 {
                        app.set_drag = id;
                        let _ = SetCapture(hwnd);
                        settings_slider_set(app, id, x);
                    } else {
                        settings_click(app, id, x);
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                if app.set_drag >= 0 {
                    app.set_drag = -1;
                    let _ = ReleaseCapture();
                    settings_apply(app);
                    log("settings saved (slider)");
                }
                LRESULT(0)
            }
            WM_COMMAND => {
                // IsDialogMessageW converts Esc->IDCANCEL, Enter->IDOK
                // and consumes the key; handle them here or Esc dies.
                let cmd = (wp.0 & 0xffff) as i32;
                if cmd == IDCANCEL.0 {
                    let _ = DestroyWindow(hwnd);
                } else if cmd == IDOK.0 {
                    if app.set_section == 2 {
                        settings_click(app, 200, 0.0);
                    } else {
                        let _ = DestroyWindow(hwnd);
                    }
                }
                LRESULT(0)
            }
            WM_KEYDOWN => {
                if wp.0 == VK_ESCAPE.0 as usize {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX | WM_CTLCOLORSTATIC => {
                let hdc = HDC(wp.0 as *mut c_void);
                SetTextColor(hdc, COLORREF(0x00f8f6f6));
                SetBkColor(hdc, COLORREF(0x00261a18));
                if app.set_brush.is_invalid() {
                    app.set_brush = CreateSolidBrush(COLORREF(0x00261a18));
                }
                LRESULT(app.set_brush.0 as isize)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                app.settings_wnd = HWND::default();
                app.set_backdrop = None;
                app.set_canvas = None;
                app.set_regions.clear();
                log("settings closed");
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

// ----------------------------------------------------------- main window ---
static CLICK_TICK: AtomicU32 = AtomicU32::new(0);
unsafe extern "system" fn main_wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let result = catch_unwind(AssertUnwindSafe(|| main_wnd_proc_inner(hwnd, msg, wp, lp)));
    match result {
        Ok(r) => r,
        Err(_) => {
            log("panic caught in main window proc");
            DefWindowProcW(hwnd, msg, wp, lp)
        }
    }
}
fn main_wnd_proc_inner(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let app = app();
    if app.quitting && msg != WM_DESTROY {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    unsafe {
        if msg == app.taskbar_created_msg && msg != 0 {
            tray_add(app);
            reset_hit_cache(app);
            if prepare_hit_test(app) {
                publish_desktop_cache(app);
            }
            app.icon_cache_tick = 0;
            refresh_icon_cache(app);
            log("explorer restarted; tray icon re-added, desktop caches rebuilt");
            return LRESULT(0);
        }
        match msg {
            WM_APP_DESKTOP_RCLICK => {
                // Hook swallowed a matched down+up pair on the desktop.
                // Decide here on the UI thread: empty area -> PIP MENU;
                // icon (or undetermined/drag) -> replay a clean synthetic
                // pair so Explorer shows its original menu untouched.
                // Pop this click's own down/up from the rapid-click
                // queue; coalesce: if a newer click is already queued,
                // only the latest one matters (skip stale positions).
                let mut entry = click_queue_pop();
                let mut coalesced = 0;
                while let Some(next) = click_queue_pop() {
                    entry = Some(next);
                    coalesced += 1;
                }
                let (down, pt, queued_tick) = match entry {
                    Some((dx, dy, ux, uy, t)) => {
                        (POINT { x: dx, y: dy }, POINT { x: ux, y: uy }, t)
                    }
                    None => {
                        let pt = POINT {
                            x: wp.0 as i32,
                            y: lp.0 as i32,
                        };
                        (pt, pt, tick())
                    }
                };
                if coalesced > 0 {
                    log(&format!(
                        "rapid right-clicks coalesced: skipped {coalesced} stale, using latest at ({},{})",
                        pt.x, pt.y
                    ));
                }
                let dragged = (pt.x - down.x).abs() > 8 || (pt.y - down.y).abs() > 8;
                // Decision from cached icon rects first (no Explorer
                // call on the click path); cross-process hit-test only
                // when the cache is stale. Uncertainty = PIP MENU.
                let (icon_hit, source) = match (point_on_icon(app, down), point_on_icon(app, pt)) {
                    (Some(d), Some(u)) => (d || u, "icon-cache"),
                    _ => {
                        let mut hit = desktop_hit_test(app, down);
                        if hit == -1 {
                            hit = desktop_hit_test(app, down);
                        }
                        publish_desktop_cache(app);
                        (hit == 0, "hit-test")
                    }
                };
                // Only a CONFIRMED icon hit replays the original menu
                // (icon click, or right-drag starting on an icon).
                // Right-drag from empty area shows PIP MENU at the
                // release point - replaying it leaked the Windows menu.
                if icon_hit {
                    log(&format!(
                        "desktop right-click at ({},{}) icon confirmed via {source} dragged={dragged}; replaying original Windows icon menu",
                        pt.x, pt.y
                    ));
                    hide_menu_now(app);
                    replay_right_click(pt);
                    return LRESULT(0);
                }
                log(&format!(
                    "desktop right-click at ({},{}) empty area via {source} dragged={dragged}; opening PIP MENU",
                    pt.x, pt.y
                ));
                show_menu_at(app, pt);
                let started = CLICK_TICK.load(Ordering::Relaxed);
                if started != 0 {
                    log(&format!(
                        "right-click to first frame: {} ms",
                        tick().wrapping_sub(started)
                    ));
                }
                LRESULT(0)
            }
            WM_APP_CLOSE_MENU => {
                close_menu(app, true);
                LRESULT(0)
            }
            WM_APP_OPEN_SETTINGS => {
                open_settings(app);
                LRESULT(0)
            }
            WM_APP_NAVKEY => {
                handle_key(app, wp.0 as u16);
                LRESULT(0)
            }
            WM_APP_MNEMONIC => {
                handle_mnemonic(app, wp.0 as u8 as char);
                LRESULT(0)
            }
            WM_APP_TYPECHAR => {
                if app.menu_open {
                    if let Some(ch) = char::from_u32(wp.0 as u32) {
                        if app.cfg.search {
                            app.query.push(ch);
                            relayout_for_search(app);
                        } else if ch.is_ascii_alphabetic() {
                            handle_mnemonic(app, ch);
                        }
                    }
                }
                LRESULT(0)
            }
            WM_APP_TRAY => {
                let event = (lp.0 & 0xffff) as u32;
                if event == WM_RBUTTONUP || event == WM_LBUTTONUP {
                    tray_menu(app);
                } else if event == WM_LBUTTONDBLCLK {
                    open_settings(app);
                }
                LRESULT(0)
            }
            WM_HOTKEY => {
                if wp.0 == 1 {
                    toggle_enabled(app);
                }
                LRESULT(0)
            }
            WM_DISPLAYCHANGE => {
                app.icon_cache_tick = 0;
                reset_hit_cache(app);
                let _ = prepare_hit_test(app);
                publish_desktop_cache(app);
                hide_menu_now(app);
                LRESULT(0)
            }
            WM_TIMER => {
                // UI heartbeat for the hook watchdog + keep desktop /
                // icon caches fresh on this thread (never in the hook).
                UI_HEARTBEAT.store(tick(), Ordering::Relaxed);
                let cache_ok = !app.hit.list_view.is_invalid()
                    && unsafe { IsWindow(Some(app.hit.list_view)).as_bool() };
                if !cache_ok && prepare_hit_test(app) {
                    publish_desktop_cache(app);
                    app.icon_cache_tick = 0;
                    log("desktop window re-detected (Explorer restart?)");
                }
                if !app.menu_open
                    && (app.icon_cache_tick == 0
                        || tick().wrapping_sub(app.icon_cache_tick) > 4000)
                {
                    refresh_icon_cache(app);
                }
                LRESULT(0)
            }
            WM_APP_HOOK_FAILED => {
                tray_balloon(
                    app,
                    "PIP MENU could not connect",
                    "The mouse hook failed to start, so the original Windows menu stays in charge. Details: %LOCALAPPDATA%\\PIP MENU\\log.txt",
                );
                LRESULT(0)
            }
            WM_CLOSE => {
                app.quitting = true;
                HOOK_ENABLED.store(false, Ordering::Relaxed);
                hide_menu_now(app);
                let tid = HOOK_THREAD_ID.load(Ordering::Relaxed);
                if tid != 0 {
                    let _ = PostThreadMessageW(tid, WM_APP_HOOK_QUIT, WPARAM(0), LPARAM(0));
                }
                let _ = UnregisterHotKey(Some(hwnd), 1);
                let _ = Shell_NotifyIconW(NIM_DELETE, &app.tray);
                reset_hit_cache(app);
                if !app.settings_wnd.is_invalid() {
                    let _ = DestroyWindow(app.settings_wnd);
                }
                let _ = DestroyWindow(app.menu_wnd);
                let _ = DestroyWindow(app.sub_wnd);
                log("PIP MENU exiting cleanly");
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
fn register_class(name: &str, proc: WNDPROC, brush: HBRUSH) -> bool {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        let class_name = wide(name);
        let mut wc = WNDCLASSW::default();
        wc.lpfnWndProc = proc;
        wc.hInstance = inst.into();
        wc.lpszClassName = PCWSTR(class_name.as_ptr());
        wc.hCursor = LoadCursorW(None, IDC_ARROW).unwrap_or_default();
        wc.hbrBackground = brush;
        wc.hIcon = LoadIconW(Some(inst.into()), PCWSTR(1 as *const u16)).unwrap_or_default();
        RegisterClassW(&wc) != 0
    }
}
fn create_popup(class: &str, ex_style: WINDOW_EX_STYLE) -> HWND {
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default();
        CreateWindowExW(
            ex_style,
            PCWSTR(wide(class).as_ptr()),
            PCWSTR(wide("PIP MENU").as_ptr()),
            WS_POPUP,
            0,
            0,
            10,
            10,
            None,
            None,
            Some(inst.into()),
            None,
        )
        .unwrap_or_default()
    }
}
fn main() {
    // Panic hook: never die silently (GUI subsystem has no console).
    std::panic::set_hook(Box::new(|info| {
        log(&format!("PANIC: {info}"));
        HOOK_FAILSAFE.store(true, Ordering::Relaxed);
        RBTN_SWALLOWED.store(0, Ordering::Relaxed);
    }));
    let start_tick = unsafe { GetTickCount() };
    let args: Vec<String> = std::env::args().collect();
    let want_settings = args.iter().any(|a| a == "--settings");
    let want_exit = args.iter().any(|a| a == "--exit");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let _ = OleInitialize(None);
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let _ = std::fs::create_dir_all(appdata_dir());
    let first_run = !FsPath::new(&config_path()).exists();
    // Single instance.
    let mutex = unsafe {
        CreateMutexW(None, true, PCWSTR(wide("Local\\PIP_MENU_single_instance").as_ptr()))
            .unwrap_or_default()
    };
    let already = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
    if already {
        unsafe {
            if let Ok(existing) = FindWindowW(PCWSTR(wide("PipMenuMain").as_ptr()), None) {
                if want_exit {
                    let _ = PostMessageW(Some(existing), WM_CLOSE, WPARAM(0), LPARAM(0));
                } else {
                    let _ = PostMessageW(
                        Some(existing),
                        WM_APP_OPEN_SETTINGS,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }
        return;
    }
    if want_exit {
        return;
    }
    log("PIP MENU v1.3.3 starting (Rust, single exe, fail-safe hooks, Fluent filled icons, dark glass contrast fix)");
    let mut gdi_token: usize = 0;
    let mut gdi_input = GdiplusStartupInput {
        GdiplusVersion: 1,
        DebugEventCallback: 0,
        SuppressBackgroundThread: BOOL(0),
        SuppressExternalCodecs: BOOL(0),
    };
    let gdi_status = unsafe { GdiplusStartup(&mut gdi_token, &mut gdi_input, null_mut()) };
    if gdi_status.0 != 0 {
        msg_box(
            None,
            "PIP MENU could not start GDI+ graphics. Please restart Windows and try again.",
            "PIP MENU",
            MB_OK | MB_ICONERROR,
        );
        log("GDI+ startup failed");
        return;
    }
    let app_box = Box::new(App::new());
    let app_ptr = Box::into_raw(app_box);
    unsafe {
        APP = app_ptr;
    }
    let app = app();
    app.cfg = Config::load();
    if first_run {
        app.cfg.save();
        log("first run: config created automatically");
    }
    // UI fonts for settings.
    unsafe {
        let mut lf = LOGFONTW::default();
        lf.lfHeight = -15;
        lf.lfWeight = FW_NORMAL.0 as i32;
        for (i, c) in wide("Segoe UI").iter().take(31).enumerate() {
            lf.lfFaceName[i] = *c;
        }
        app.ui_font = CreateFontIndirectW(&lf);
        lf.lfWeight = FW_BOLD.0 as i32;
        lf.lfHeight = -17;
        app.ui_font_bold = CreateFontIndirectW(&lf);
        let _ = InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        });
    }
    register_class("PipMenuMain", Some(main_wnd_proc), HBRUSH::default());
    register_class("PipMenuMenu", Some(menu_wnd_proc), HBRUSH::default());
    register_class("PipMenuSub", Some(sub_wnd_proc), HBRUSH::default());
    register_class(
        "PipMenuSettings",
        Some(settings_wnd_proc),
        HBRUSH::default(),
    );
    app.main_wnd = create_popup("PipMenuMain", WS_EX_TOOLWINDOW);
    app.menu_wnd = create_popup(
        "PipMenuMenu",
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
    );
    app.sub_wnd = create_popup(
        "PipMenuSub",
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
    );
    if app.main_wnd.is_invalid() || app.menu_wnd.is_invalid() || app.sub_wnd.is_invalid() {
        msg_box(
            None,
            "PIP MENU could not create its windows. Details are in %LOCALAPPDATA%\\PIP MENU\\log.txt",
            "PIP MENU",
            MB_OK | MB_ICONERROR,
        );
        log("window creation failed");
        return;
    }
    publish_menu_state(app);
    app.taskbar_created_msg =
        unsafe { RegisterWindowMessageW(PCWSTR(wide("TaskbarCreated").as_ptr())) };
    // Pre-warm: desktop path, model, fonts, shadow cache (fast first open).
    let _ = desktop_path();
    app.model = build_model(&app.cfg.clone());
    app.anchor = POINT { x: 400, y: 300 };
    app.scale = 1.0;
    layout_menu(app, false, false);
    render_menu(app);
    unsafe {
        let _ = ShowWindow(app.menu_wnd, SW_HIDE);
    }
    // Publish state, tray + hotkey FIRST, then start the hook thread.
    // No modal dialog before the message loop (v1 could dispatch clicks
    // mid-startup).
    MAIN_WND.store(app.main_wnd.0 as isize, Ordering::Relaxed);
    HOOK_ENABLED.store(app.cfg.enabled, Ordering::Relaxed);
    UI_HEARTBEAT.store(tick(), Ordering::Relaxed);
    let desktop_found = prepare_hit_test(app);
    publish_desktop_cache(app);
    if !desktop_found {
        log("desktop window not found at startup; heartbeat timer will keep retrying");
    }
    unsafe {
        let _ = SetTimer(Some(app.main_wnd), 99, 1000, None);
        if RegisterHotKey(
            Some(app.main_wnd),
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            u32::from(b'M'),
        )
        .is_err()
        {
            log("Ctrl+Alt+M hotkey registration failed (already in use?)");
        }
    }
    tray_add(app);
    refresh_icon_cache(app);
    log(&format!(
        "self-test: desktop_found={} icon_cache={} icons, swallow-first hook, class-based desktop detection",
        desktop_found,
        app.icon_rects.len()
    ));
    std::thread::spawn(hook_thread);
    log(&format!(
        "ready in {} ms; enabled={}; desktop_found={}",
        unsafe { GetTickCount() }.wrapping_sub(start_tick),
        app.cfg.enabled,
        desktop_found
    ));
    if first_run {
        tray_balloon(
            app,
            "PIP MENU is ready",
            "Right-click the empty desktop to open it. Right-click an icon for the original menu. Tray icon = settings/exit.",
        );
    }
    if want_settings {
        open_settings(app);
    }
    unsafe {
        let mut msg = MSG::default();
        loop {
            let r = GetMessageW(&mut msg, None, 0, 0);
            if r.0 <= 0 {
                break;
            }
            if !app.settings_wnd.is_invalid()
                && IsDialogMessageW(app.settings_wnd, &msg).as_bool()
            {
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if !app.ui_font.is_invalid() {
            let _ = DeleteObject(app.ui_font.into());
        }
        if !app.ui_font_bold.is_invalid() {
            let _ = DeleteObject(app.ui_font_bold.into());
        }
        GdiplusShutdown(gdi_token);
        OleUninitialize();
        CoUninitialize();
        if !mutex.is_invalid() {
            let _ = CloseHandle(mutex);
        }
    }
}
