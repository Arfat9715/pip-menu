// PIP MENU - Liquid Glass Floating Islands desktop right-click menu for Windows.
// Replaces the desktop (home screen) context menu only; icon right-clicks and
// every other app's menus are left untouched. GPL-3.0, see LICENSE.
//
// Rendering: one WS_EX_LAYERED window, GDI+ premultiplied-alpha bitmap,
// snapshot-blurred backdrop clipped to each island + white glass tint,
// SDF soft shadow (formula adapted from PIP BAR / Smooth glass).
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <windowsx.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shlwapi.h>
#include <commctrl.h>
#include <commdlg.h>
#include <dwmapi.h>
#include <objbase.h>
#include <gdiplus.h>
#include <powrprof.h>
#include <algorithm>
#include <cmath>
#include <cwctype>
#include <map>
#include <string>
#include <vector>

using namespace Gdiplus;

// ---------------------------------------------------------------- config ---
struct Config {
    bool enabled = true;
    bool search = true;
    bool animation = true;
    bool blur = true;          // snapshot backdrop blur
    int  opacity = 86;         // glass tint opacity %
    int  animSpeed = 1;        // 0 slow, 1 normal, 2 fast
    int  accent = 0;           // index into kAccents
    int  density = 0;          // 0 comfortable, 1 compact
    std::map<std::string,bool> hide;  // per-item hide toggles
    struct Shortcut { std::wstring name, path; };
    std::vector<Shortcut> shortcuts;
};
static Config g_cfg;
static const COLORREF kAccents[] = {
    RGB(37,99,235), RGB(219,39,119), RGB(5,150,105),
    RGB(124,58,237), RGB(234,88,12), RGB(71,85,105) };
static const wchar_t* kAccentNames[] = {
    L"Blue", L"Pink", L"Green", L"Purple", L"Orange", L"Graphite" };

static std::wstring AppDataDir() {
    wchar_t buf[MAX_PATH] = {};
    if (SUCCEEDED(SHGetFolderPathW(nullptr, CSIDL_LOCAL_APPDATA, nullptr, 0, buf))) {
        std::wstring d = std::wstring(buf) + L"\\PIP MENU";
        CreateDirectoryW(d.c_str(), nullptr);
        return d;
    }
    return L".";
}
static std::wstring ConfigPath() { return AppDataDir() + L"\\config.ini"; }

static void Log(const std::wstring& msg) {
    std::wstring p = AppDataDir() + L"\\log.txt";
    HANDLE h = CreateFileW(p.c_str(), FILE_APPEND_DATA, FILE_SHARE_READ, nullptr,
                           OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (h == INVALID_HANDLE_VALUE) return;
    SYSTEMTIME st; GetLocalTime(&st);
    wchar_t head[64];
    swprintf(head, 64, L"[%04d-%02d-%02d %02d:%02d:%02d] ",
             st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);
    std::wstring line = std::wstring(head) + msg + L"\r\n";
    // log file is UTF-16LE; write BOM once if empty
    LARGE_INTEGER sz{}; GetFileSizeEx(h, &sz);
    if (sz.QuadPart == 0) { WORD bom = 0xFEFF; DWORD w; WriteFile(h, &bom, 2, &w, nullptr); }
    DWORD written = 0;
    WriteFile(h, line.c_str(), (DWORD)(line.size() * sizeof(wchar_t)), &written, nullptr);
    CloseHandle(h);
}

// Item visibility keys (settings declutter toggles). label shown in settings.
struct VisItem { const char* key; const wchar_t* label; };
static const VisItem kVisItems[] = {
    {"view",        L"View"},
    {"sort",        L"Sort by"},
    {"refresh",     L"Refresh"},
    {"paste",       L"Paste"},
    {"undo",        L"Undo Delete"},
    {"selectall",   L"Select all icons"},
    {"terminal",    L"Open in Terminal"},
    {"new",         L"New"},
    {"goto",        L"Go To"},
    {"clipboard",   L"Clipboard history"},
    {"recent",      L"Recent files"},
    {"copypath",    L"Copy desktop path"},
    {"nextwall",    L"Next wallpaper"},
    {"personalize", L"Personalize"},
    {"display",     L"Display settings"},
    {"recycle",     L"Empty Recycle Bin"},
    {"systools",    L"System Tools"},
    {"power",       L"Power"},
};
static bool ItemVisible(const char* key) {
    auto it = g_cfg.hide.find(key);
    return it == g_cfg.hide.end() || !it->second;
}

static int IniGetInt(const wchar_t* sec, const wchar_t* key, int def) {
    return (int)GetPrivateProfileIntW(sec, key, def, ConfigPath().c_str());
}
static void IniSetInt(const wchar_t* sec, const wchar_t* key, int v) {
    wchar_t buf[32]; swprintf(buf, 32, L"%d", v);
    WritePrivateProfileStringW(sec, key, buf, ConfigPath().c_str());
}
static std::wstring IniGetStr(const wchar_t* sec, const wchar_t* key) {
    wchar_t buf[1024] = {};
    GetPrivateProfileStringW(sec, key, L"", buf, 1024, ConfigPath().c_str());
    return buf;
}
static void IniSetStr(const wchar_t* sec, const wchar_t* key, const std::wstring& v) {
    WritePrivateProfileStringW(sec, key, v.c_str(), ConfigPath().c_str());
}

static void LoadConfig() {
    g_cfg.enabled   = IniGetInt(L"PipMenu", L"Enabled", 1) != 0;
    g_cfg.search    = IniGetInt(L"PipMenu", L"Search", 1) != 0;
    g_cfg.animation = IniGetInt(L"PipMenu", L"Animation", 1) != 0;
    g_cfg.blur      = IniGetInt(L"PipMenu", L"GlassBlur", 1) != 0;
    g_cfg.opacity   = std::clamp(IniGetInt(L"PipMenu", L"GlassOpacity", 86), 40, 100);
    g_cfg.animSpeed = std::clamp(IniGetInt(L"PipMenu", L"AnimationSpeed", 1), 0, 2);
    g_cfg.accent    = std::clamp(IniGetInt(L"PipMenu", L"Accent", 0), 0, 5);
    g_cfg.density   = std::clamp(IniGetInt(L"PipMenu", L"Density", 0), 0, 1);
    g_cfg.hide.clear();
    for (auto& v : kVisItems) {
        std::wstring k(v.key, v.key + strlen(v.key));
        g_cfg.hide[v.key] = IniGetInt(L"HideItems", k.c_str(), 0) != 0;
    }
    g_cfg.shortcuts.clear();
    int n = std::clamp(IniGetInt(L"Shortcuts", L"Count", 0), 0, 24);
    for (int i = 0; i < n; i++) {
        wchar_t nk[32], pk[32];
        swprintf(nk, 32, L"Name%d", i); swprintf(pk, 32, L"Path%d", i);
        std::wstring name = IniGetStr(L"Shortcuts", nk);
        std::wstring path = IniGetStr(L"Shortcuts", pk);
        if (!name.empty() && !path.empty()) g_cfg.shortcuts.push_back({name, path});
    }
}
static void SaveConfig() {
    IniSetInt(L"PipMenu", L"Enabled", g_cfg.enabled ? 1 : 0);
    IniSetInt(L"PipMenu", L"Search", g_cfg.search ? 1 : 0);
    IniSetInt(L"PipMenu", L"Animation", g_cfg.animation ? 1 : 0);
    IniSetInt(L"PipMenu", L"GlassBlur", g_cfg.blur ? 1 : 0);
    IniSetInt(L"PipMenu", L"GlassOpacity", g_cfg.opacity);
    IniSetInt(L"PipMenu", L"AnimationSpeed", g_cfg.animSpeed);
    IniSetInt(L"PipMenu", L"Accent", g_cfg.accent);
    IniSetInt(L"PipMenu", L"Density", g_cfg.density);
    for (auto& v : kVisItems) {
        std::wstring k(v.key, v.key + strlen(v.key));
        IniSetInt(L"HideItems", k.c_str(), g_cfg.hide[v.key] ? 1 : 0);
    }
    IniSetInt(L"Shortcuts", L"Count", (int)g_cfg.shortcuts.size());
    for (size_t i = 0; i < g_cfg.shortcuts.size(); i++) {
        wchar_t nk[32], pk[32];
        swprintf(nk, 32, L"Name%d", (int)i); swprintf(pk, 32, L"Path%d", (int)i);
        IniSetStr(L"Shortcuts", nk, g_cfg.shortcuts[i].name);
        IniSetStr(L"Shortcuts", pk, g_cfg.shortcuts[i].path);
    }
}
static bool StartWithWindows() {
    HKEY k;
    if (RegOpenKeyExW(HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Run", 0, KEY_READ, &k) != ERROR_SUCCESS)
        return false;
    bool ok = RegQueryValueExW(k, L"PIP MENU", nullptr, nullptr, nullptr, nullptr) == ERROR_SUCCESS;
    RegCloseKey(k);
    return ok;
}
static void SetStartWithWindows(bool on) {
    HKEY k;
    if (RegCreateKeyExW(HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Windows\\CurrentVersion\\Run", 0, nullptr, 0,
        KEY_WRITE, nullptr, &k, nullptr) != ERROR_SUCCESS) return;
    if (on) {
        wchar_t exe[MAX_PATH] = {}; GetModuleFileNameW(nullptr, exe, MAX_PATH);
        std::wstring cmd = L"\"" + std::wstring(exe) + L"\"";
        RegSetValueExW(k, L"PIP MENU", 0, REG_SZ,
                       (const BYTE*)cmd.c_str(), (DWORD)((cmd.size() + 1) * sizeof(wchar_t)));
    } else {
        RegDeleteValueW(k, L"PIP MENU");
    }
    RegCloseKey(k);
}

// ----------------------------------------------------------------- utils ---
static std::wstring Lower(std::wstring s) {
    for (auto& c : s) c = (wchar_t)towlower(c);
    return s;
}
static std::wstring DesktopPath() {
    PWSTR p = nullptr;
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_Desktop, 0, nullptr, &p)) && p) {
        std::wstring r = p; CoTaskMemFree(p); return r;
    }
    wchar_t buf[MAX_PATH] = {};
    SHGetFolderPathW(nullptr, CSIDL_DESKTOPDIRECTORY, nullptr, 0, buf);
    return buf;
}
static std::wstring KnownPath(REFKNOWNFOLDERID id, const wchar_t* fallback) {
    PWSTR p = nullptr;
    if (SUCCEEDED(SHGetKnownFolderPath(id, 0, nullptr, &p)) && p) {
        std::wstring r = p; CoTaskMemFree(p); return r;
    }
    return fallback ? fallback : L"";
}
static void ShellOpen(const std::wstring& file, const std::wstring& params = L"",
                      const std::wstring& dir = L"", const wchar_t* verb = L"open") {
    HINSTANCE r = ShellExecuteW(nullptr, verb, file.c_str(),
        params.empty() ? nullptr : params.c_str(),
        dir.empty() ? nullptr : dir.c_str(), SW_SHOWNORMAL);
    if ((INT_PTR)r <= 32) Log(L"ShellExecute failed for: " + file);
}
static void SendKeys(std::vector<WORD> keys) {
    std::vector<INPUT> in;
    for (WORD k : keys) {
        INPUT i{}; i.type = INPUT_KEYBOARD; i.ki.wVk = k;
        if (k == VK_LWIN || k == VK_RWIN) i.ki.dwFlags = KEYEVENTF_EXTENDEDKEY;
        in.push_back(i);
    }
    for (int n = (int)keys.size() - 1; n >= 0; n--) {
        INPUT i{}; i.type = INPUT_KEYBOARD; i.ki.wVk = keys[n];
        i.ki.dwFlags = KEYEVENTF_KEYUP |
            ((keys[n] == VK_LWIN || keys[n] == VK_RWIN) ? KEYEVENTF_EXTENDEDKEY : 0);
        in.push_back(i);
    }
    SendInput((UINT)in.size(), in.data(), sizeof(INPUT));
}
static DWORD RegGetDword(HKEY root, const wchar_t* sub, const wchar_t* name, DWORD def) {
    HKEY k; DWORD v = def, sz = sizeof(v), type = 0;
    if (RegOpenKeyExW(root, sub, 0, KEY_READ, &k) == ERROR_SUCCESS) {
        if (RegQueryValueExW(k, name, nullptr, &type, (BYTE*)&v, &sz) != ERROR_SUCCESS || type != REG_DWORD)
            v = def;
        RegCloseKey(k);
    }
    return v;
}
static bool RegSetDword(HKEY root, const wchar_t* sub, const wchar_t* name, DWORD v) {
    HKEY k;
    if (RegCreateKeyExW(root, sub, 0, nullptr, 0, KEY_WRITE, nullptr, &k, nullptr) != ERROR_SUCCESS)
        return false;
    bool ok = RegSetValueExW(k, name, 0, REG_DWORD, (const BYTE*)&v, sizeof(v)) == ERROR_SUCCESS;
    RegCloseKey(k);
    return ok;
}
static std::wstring RegGetStr(HKEY root, const wchar_t* sub, const wchar_t* name) {
    HKEY k; wchar_t buf[1024] = {}; DWORD sz = sizeof(buf), type = 0;
    if (RegOpenKeyExW(root, sub, 0, KEY_READ, &k) == ERROR_SUCCESS) {
        RegQueryValueExW(k, name, nullptr, &type, (BYTE*)buf, &sz);
        RegCloseKey(k);
    }
    return buf;
}

// ------------------------------------------------------------- desktop -----
static bool ClassIs(HWND h, const wchar_t* name) {
    wchar_t buf[128] = {};
    GetClassNameW(h, buf, 128);
    return _wcsicmp(buf, name) == 0;
}
struct DesktopWin { HWND shell = nullptr, defView = nullptr, listView = nullptr; };
static BOOL CALLBACK EnumWorkerW(HWND h, LPARAM lp) {
    if (!ClassIs(h, L"WorkerW")) return TRUE;
    HWND def = FindWindowExW(h, nullptr, L"SHELLDLL_DefView", nullptr);
    if (def) {
        auto* d = (DesktopWin*)lp;
        d->shell = h; d->defView = def;
        d->listView = FindWindowExW(def, nullptr, L"SysListView32", nullptr);
        return d->listView ? FALSE : TRUE;
    }
    return TRUE;
}
static DesktopWin FindDesktop() {
    DesktopWin d;
    HWND progman = FindWindowW(L"Progman", nullptr);
    if (progman) {
        HWND def = FindWindowExW(progman, nullptr, L"SHELLDLL_DefView", nullptr);
        if (def) {
            d.shell = progman; d.defView = def;
            d.listView = FindWindowExW(def, nullptr, L"SysListView32", nullptr);
            if (d.listView) return d;
        }
    }
    EnumWindows(EnumWorkerW, (LPARAM)&d);
    if (!d.shell) d.shell = progman;
    return d;
}
// True only if the point is over the desktop shell window (not an Explorer
// folder, not the taskbar, not an app). Fast enough for the mouse hook.
static bool IsDesktopPoint(POINT pt) {
    HWND h = WindowFromPoint(pt);
    if (!h) return false;
    // Walk up: SysListView32 -> SHELLDLL_DefView -> Progman/WorkerW.
    HWND cur = h;
    bool sawDefView = false;
    for (int i = 0; i < 6 && cur; i++) {
        if (ClassIs(cur, L"SHELLDLL_DefView")) sawDefView = true;
        if (ClassIs(cur, L"Progman") || ClassIs(cur, L"WorkerW"))
            return sawDefView || cur == h;
        if (ClassIs(cur, L"CabinetWClass") || ClassIs(cur, L"ExploreWClass"))
            return false;  // File Explorer folder window
        cur = GetParent(cur);
    }
    return false;
}
// Cross-process LVM_HITTEST on the desktop listview, with a cached remote
// buffer so the check inside the mouse hook stays well under the hook
// timeout. Returns: 1 = empty desktop, 0 = an icon, -1 = undetermined.
struct HitCache {
    HWND listView = nullptr;
    DWORD pid = 0;
    HANDLE proc = nullptr;
    void* remote = nullptr;
};
static HitCache g_hit;
struct HitInfo { POINT pt; UINT flags; int iItem; int iSubItem; int iGroup; };
static void ResetHitCache() {
    if (g_hit.remote && g_hit.proc)
        VirtualFreeEx(g_hit.proc, g_hit.remote, 0, MEM_RELEASE);
    if (g_hit.proc) CloseHandle(g_hit.proc);
    g_hit = HitCache{};
}
static bool PrepareHitTest() {
    DesktopWin d = FindDesktop();
    if (!d.listView) return false;
    DWORD pid = 0;
    GetWindowThreadProcessId(d.listView, &pid);
    if (g_hit.listView == d.listView && g_hit.pid == pid &&
        g_hit.proc && g_hit.remote)
        return true;
    ResetHitCache();
    HANDLE proc = OpenProcess(PROCESS_VM_OPERATION | PROCESS_VM_READ |
                              PROCESS_VM_WRITE | PROCESS_QUERY_INFORMATION,
                              FALSE, pid);
    if (!proc) { Log(L"HitTest: OpenProcess failed"); return false; }
    void* remote = VirtualAllocEx(proc, nullptr, sizeof(HitInfo),
                                  MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if (!remote) {
        Log(L"HitTest: VirtualAllocEx failed");
        CloseHandle(proc);
        return false;
    }
    g_hit.listView = d.listView; g_hit.pid = pid;
    g_hit.proc = proc; g_hit.remote = remote;
    return true;
}
static int DesktopHitTest(POINT screenPt) {
    if (!PrepareHitTest()) return -1;
    POINT pt = screenPt;
    ScreenToClient(g_hit.listView, &pt);
    HitInfo local{}; local.pt = pt; local.iItem = -1;
    if (!WriteProcessMemory(g_hit.proc, g_hit.remote, &local, sizeof(local), nullptr)) {
        ResetHitCache();
        return -1;
    }
    DWORD_PTR msgResult = 0;
    LRESULT sent = SendMessageTimeoutW(g_hit.listView, LVM_HITTEST, 0,
        (LPARAM)g_hit.remote, SMTO_ABORTIFHUNG | SMTO_BLOCK, 120, &msgResult);
    if (!sent) return -1;  // Explorer busy: caller passes the click through
    HitInfo back{};
    if (!ReadProcessMemory(g_hit.proc, g_hit.remote, &back, sizeof(back), nullptr)) {
        ResetHitCache();
        return -1;
    }
    return (back.iItem >= 0 || (back.flags & LVHT_ONITEM)) ? 0 : 1;
}
static void RefreshDesktop() {
    DesktopWin d = FindDesktop();
    if (d.listView) {
        PostMessageW(d.listView, WM_KEYDOWN, VK_F5, 0);
        PostMessageW(d.listView, WM_KEYUP, VK_F5, 0);
    }
    std::wstring desk = DesktopPath();
    SHChangeNotify(SHCNE_UPDATEDIR, SHCNF_PATHW, desk.c_str(), nullptr);
}
// Give the desktop keyboard focus, then send a key chord (Ctrl+Z, Ctrl+A).
static void DesktopChord(std::vector<WORD> keys) {
    DesktopWin d = FindDesktop();
    if (d.shell) {
        DWORD fgThread = GetWindowThreadProcessId(GetForegroundWindow(), nullptr);
        DWORD myThread = GetCurrentThreadId();
        bool attached = false;
        if (fgThread && fgThread != myThread)
            attached = AttachThreadInput(myThread, fgThread, TRUE) != FALSE;
        SetForegroundWindow(d.shell);
        if (d.listView) SetFocus(d.listView);
        if (attached) AttachThreadInput(myThread, fgThread, FALSE);
    }
    Sleep(40);
    SendKeys(keys);
}

// --------------------------------------------------------------- actions ---
enum Action {
    ACT_NONE = 0, ACT_REFRESH, ACT_PASTE, ACT_UNDO, ACT_SELECTALL,
    ACT_SCREENSHOT, ACT_TERMINAL_TILE,
    ACT_VIEW_LARGE, ACT_VIEW_MEDIUM, ACT_VIEW_SMALL, ACT_VIEW_SHOWICONS, ACT_VIEW_AUTOARRANGE,
    ACT_SORT_NAME, ACT_SORT_SIZE, ACT_SORT_TYPE, ACT_SORT_DATE,
    ACT_TERM_WT, ACT_TERM_PS, ACT_TERM_CMD, ACT_TERM_ADMIN,
    ACT_NEW_FOLDER, ACT_NEW_SHORTCUT, ACT_NEW_TEXT, ACT_NEW_MD, ACT_NEW_HTML,
    ACT_NEW_BITMAP, ACT_NEW_ZIP,
    ACT_GOTO_DOWNLOADS, ACT_GOTO_DOCUMENTS, ACT_GOTO_PICTURES, ACT_GOTO_DESKTOP,
    ACT_GOTO_HOME, ACT_GOTO_THISPC,
    ACT_CLIPBOARD, ACT_RECENT, ACT_COPYPATH,
    ACT_NEXTWALL, ACT_PERSONALIZE, ACT_DISPLAY, ACT_RECYCLE,
    ACT_TASKMGR, ACT_DEVMGR, ACT_SERVICES, ACT_DISKCLEAN, ACT_REGEDIT,
    ACT_LOCK, ACT_SLEEP, ACT_RESTART, ACT_SHUTDOWN,
    ACT_SETTINGS, ACT_SHORTCUT
};

static bool ClipboardHasFiles() {
    return IsClipboardFormatAvailable(CF_HDROP) != FALSE;
}
static bool ClipboardHasImage() {
    return IsClipboardFormatAvailable(CF_DIB) != FALSE ||
           IsClipboardFormatAvailable(CF_BITMAP) != FALSE;
}
static void PasteToDesktop() {
    std::wstring desk = DesktopPath();
    if (!OpenClipboard(nullptr)) return;
    bool move = false;
    UINT dropEffectFmt = RegisterClipboardFormatW(L"Preferred DropEffect");
    if (HANDLE h = GetClipboardData(dropEffectFmt)) {
        if (DWORD* v = (DWORD*)GlobalLock(h)) { move = (*v & DROPEFFECT_MOVE) != 0; GlobalUnlock(h); }
    }
    std::vector<std::wstring> files;
    if (HANDLE h = GetClipboardData(CF_HDROP)) {
        HDROP drop = (HDROP)h;
        UINT n = DragQueryFileW(drop, 0xFFFFFFFF, nullptr, 0);
        for (UINT i = 0; i < n; i++) {
            wchar_t path[MAX_PATH] = {};
            if (DragQueryFileW(drop, i, path, MAX_PATH)) files.push_back(path);
        }
    }
    // Pasted image -> save as BMP (Explorer-like behaviour).
    std::vector<BYTE> dib;
    if (files.empty()) {
        if (HANDLE h = GetClipboardData(CF_DIB)) {
            SIZE_T sz = GlobalSize(h);
            if (void* p = GlobalLock(h)) {
                dib.assign((BYTE*)p, (BYTE*)p + sz);
                GlobalUnlock(h);
            }
        }
    }
    CloseClipboard();
    if (!files.empty()) {
        std::wstring from;
        for (auto& f : files) { from += f; from.push_back(L'\0'); }
        from.push_back(L'\0');
        std::wstring to = desk; to.push_back(L'\0');
        SHFILEOPSTRUCTW op{};
        op.wFunc = move ? FO_MOVE : FO_COPY;
        op.pFrom = from.c_str();
        op.pTo = to.c_str();
        op.fFlags = FOF_ALLOWUNDO;  // Explorer-style collision dialog
        int r = SHFileOperationW(&op);
        if (r != 0 && !op.fAnyOperationsAborted)
            Log(L"Paste: SHFileOperation error " + std::to_wstring(r));
        RefreshDesktop();
        return;
    }
    if (dib.size() > sizeof(BITMAPINFOHEADER)) {
        // unique name
        std::wstring base = desk + L"\\Pasted image";
        std::wstring path = base + L".bmp";
        for (int i = 2; GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES; i++)
            path = base + L" (" + std::to_wstring(i) + L").bmp";
        BITMAPINFOHEADER* bih = (BITMAPINFOHEADER*)dib.data();
        DWORD colors = bih->biClrUsed ? bih->biClrUsed
                       : (bih->biBitCount <= 8 ? (1u << bih->biBitCount) : 0);
        BITMAPFILEHEADER fh{};
        fh.bfType = 0x4D42;
        fh.bfOffBits = sizeof(fh) + bih->biSize + colors * sizeof(RGBQUAD);
        fh.bfSize = fh.bfOffBits + (DWORD)(dib.size() - bih->biSize - colors * sizeof(RGBQUAD));
        HANDLE f = CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr,
                               CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (f != INVALID_HANDLE_VALUE) {
            DWORD w;
            WriteFile(f, &fh, sizeof(fh), &w, nullptr);
            WriteFile(f, dib.data(), (DWORD)dib.size(), &w, nullptr);
            CloseHandle(f);
            SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, path.c_str(), nullptr);
            RefreshDesktop();
        }
    }
}
static std::wstring UniquePath(const std::wstring& dir, const std::wstring& base,
                               const std::wstring& ext) {
    std::wstring p = dir + L"\\" + base + ext;
    for (int i = 2; GetFileAttributesW(p.c_str()) != INVALID_FILE_ATTRIBUTES; i++)
        p = dir + L"\\" + base + L" (" + std::to_wstring(i) + L")" + ext;
    return p;
}
static bool WriteFileBytes(const std::wstring& path, const void* data, size_t len) {
    HANDLE f = CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr,
                           CREATE_NEW, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (f == INVALID_HANDLE_VALUE) return false;
    DWORD w = 0;
    bool ok = len == 0 || WriteFile(f, data, (DWORD)len, &w, nullptr) != FALSE;
    CloseHandle(f);
    return ok;
}
static void NewItem(int action) {
    std::wstring desk = DesktopPath();
    std::wstring path;
    bool ok = false;
    switch (action) {
    case ACT_NEW_FOLDER:
        path = UniquePath(desk, L"New folder", L"");
        ok = CreateDirectoryW(path.c_str(), nullptr) != FALSE;
        break;
    case ACT_NEW_TEXT:
        path = UniquePath(desk, L"New Text Document", L".txt");
        ok = WriteFileBytes(path, nullptr, 0);
        break;
    case ACT_NEW_MD: {
        path = UniquePath(desk, L"New Document", L".md");
        const char* body = "# Title\n\n";
        ok = WriteFileBytes(path, body, strlen(body));
        break; }
    case ACT_NEW_HTML: {
        path = UniquePath(desk, L"New Page", L".html");
        const char* body = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n"
            "<meta charset=\"UTF-8\">\n<title>New Page</title>\n</head>\n"
            "<body>\n\n</body>\n</html>\n";
        ok = WriteFileBytes(path, body, strlen(body));
        break; }
    case ACT_NEW_BITMAP: {
        path = UniquePath(desk, L"New Bitmap Image", L".bmp");
        const int W = 320, H = 240;
        BITMAPFILEHEADER fh{}; BITMAPINFOHEADER bih{};
        bih.biSize = sizeof(bih); bih.biWidth = W; bih.biHeight = H;
        bih.biPlanes = 1; bih.biBitCount = 24; bih.biCompression = BI_RGB;
        int row = ((W * 3 + 3) / 4) * 4;
        bih.biSizeImage = row * H;
        fh.bfType = 0x4D42;
        fh.bfOffBits = sizeof(fh) + sizeof(bih);
        fh.bfSize = fh.bfOffBits + bih.biSizeImage;
        std::vector<BYTE> buf(fh.bfSize, 0xFF);  // white canvas
        memcpy(buf.data(), &fh, sizeof(fh));
        memcpy(buf.data() + sizeof(fh), &bih, sizeof(bih));
        ok = WriteFileBytes(path, buf.data(), buf.size());
        break; }
    case ACT_NEW_ZIP: {
        path = UniquePath(desk, L"New Compressed Folder", L".zip");
        // Empty ZIP = End Of Central Directory record only.
        BYTE eocd[22] = { 'P','K',5,6 };
        ok = WriteFileBytes(path, eocd, sizeof(eocd));
        break; }
    case ACT_NEW_SHORTCUT:
        ShellOpen(L"rundll32.exe", L"appwiz.cpl,NewLinkHere \"" + desk + L"\"");
        return;
    }
    if (ok) {
        SHChangeNotify(SHCNE_CREATE, SHCNF_PATHW, path.c_str(), nullptr);
        RefreshDesktop();
    } else {
        Log(L"New item failed: " + path);
        MessageBoxW(nullptr, (L"Could not create:\n" + path).c_str(),
                    L"PIP MENU", MB_ICONWARNING | MB_OK);
    }
}
static void OpenTerminal(int which) {
    std::wstring desk = DesktopPath();
    switch (which) {
    case ACT_TERM_WT:
    case ACT_TERMINAL_TILE: {
        HINSTANCE r = ShellExecuteW(nullptr, L"open", L"wt.exe",
            (L"-d \"" + desk + L"\"").c_str(), desk.c_str(), SW_SHOWNORMAL);
        if ((INT_PTR)r <= 32)  // Windows Terminal not installed
            ShellOpen(L"powershell.exe", L"-NoExit", desk);
        break; }
    case ACT_TERM_ADMIN: {
        HINSTANCE r = ShellExecuteW(nullptr, L"runas", L"wt.exe",
            (L"-d \"" + desk + L"\"").c_str(), desk.c_str(), SW_SHOWNORMAL);
        if ((INT_PTR)r <= 32)
            ShellExecuteW(nullptr, L"runas", L"powershell.exe",
                          L"-NoExit", desk.c_str(), SW_SHOWNORMAL);
        break; }
    case ACT_TERM_PS: ShellOpen(L"powershell.exe", L"-NoExit", desk); break;
    case ACT_TERM_CMD: ShellOpen(L"cmd.exe", L"", desk); break;
    }
}
static void NextWallpaper() {
    std::wstring cur = RegGetStr(HKEY_CURRENT_USER,
        L"Control Panel\\Desktop", L"WallPaper");
    if (cur.empty()) { ShellOpen(L"ms-settings:personalization-background"); return; }
    std::wstring dir = cur.substr(0, cur.find_last_of(L"\\/"));
    std::vector<std::wstring> imgs;
    const wchar_t* pats[] = { L"\\*.jpg", L"\\*.jpeg", L"\\*.png", L"\\*.bmp", L"\\*.webp" };
    for (auto* pat : pats) {
        WIN32_FIND_DATAW fd;
        HANDLE h = FindFirstFileW((dir + pat).c_str(), &fd);
        if (h == INVALID_HANDLE_VALUE) continue;
        do {
            if (!(fd.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY))
                imgs.push_back(dir + L"\\" + fd.cFileName);
        } while (FindNextFileW(h, &fd));
        FindClose(h);
    }
    if (imgs.size() < 2) {
        MessageBoxW(nullptr,
            L"Only one picture was found in your wallpaper folder, so there is "
            L"no next wallpaper to switch to.\n\nTip: put a few pictures in one "
            L"folder and set one as wallpaper, or use a slideshow in Personalize.",
            L"PIP MENU", MB_ICONINFORMATION | MB_OK);
        return;
    }
    std::sort(imgs.begin(), imgs.end(),
              [](const std::wstring& a, const std::wstring& b) { return Lower(a) < Lower(b); });
    size_t idx = 0;
    for (size_t i = 0; i < imgs.size(); i++)
        if (_wcsicmp(imgs[i].c_str(), cur.c_str()) == 0) { idx = i; break; }
    std::wstring next = imgs[(idx + 1) % imgs.size()];
    if (!SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, (PVOID)next.c_str(),
                               SPIF_UPDATEINIFILE | SPIF_SENDCHANGE))
        Log(L"NextWallpaper: SPI_SETDESKWALLPAPER failed");
}
static bool Confirm(const wchar_t* text) {
    return MessageBoxW(nullptr, text, L"PIP MENU",
                       MB_ICONQUESTION | MB_YESNO | MB_DEFBUTTON2) == IDYES;
}
static bool EnableShutdownPrivilege() {
    HANDLE token;
    if (!OpenProcessToken(GetCurrentProcess(),
                          TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &token)) return false;
    TOKEN_PRIVILEGES tp{}; tp.PrivilegeCount = 1;
    tp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
    bool ok = LookupPrivilegeValueW(nullptr, SE_SHUTDOWN_NAME,
                                    &tp.Privileges[0].Luid) &&
              AdjustTokenPrivileges(token, FALSE, &tp, 0, nullptr, nullptr) &&
              GetLastError() == ERROR_SUCCESS;
    CloseHandle(token);
    return ok;
}
static void CopyTextToClipboard(const std::wstring& text) {
    if (!OpenClipboard(nullptr)) return;
    EmptyClipboard();
    size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    HGLOBAL h = GlobalAlloc(GMEM_MOVEABLE, bytes);
    if (h) {
        if (void* p = GlobalLock(h)) { memcpy(p, text.c_str(), bytes); GlobalUnlock(h); }
        SetClipboardData(CF_UNICODETEXT, h);
    }
    CloseClipboard();
}

// Desktop View/Sort state lives in the shell "Bags" registry key.
static const wchar_t* kBagsDesktop =
    L"Software\\Microsoft\\Windows\\Shell\\Bags\\1\\Desktop";
static DWORD DesktopIconSize() { return RegGetDword(HKEY_CURRENT_USER, kBagsDesktop, L"IconSize", 48); }
static bool DesktopIconsShown() { return RegGetDword(HKEY_CURRENT_USER, kBagsDesktop, L"HideIcons", 0) == 0; }
static bool DesktopAutoArrange() {
    return (RegGetDword(HKEY_CURRENT_USER, kBagsDesktop, L"FFLAGS", 0) & 0x1) != 0;  // FWF_AUTOARRANGE
}
static void ApplyDesktopViewChange() {
    SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, nullptr, nullptr);
    DWORD_PTR r = 0;
    SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, (LPARAM)L"ShellState",
                        SMTO_ABORTIFHUNG, 200, &r);
    RefreshDesktop();
}
static void SetDesktopIconSize(DWORD px) {
    RegSetDword(HKEY_CURRENT_USER, kBagsDesktop, L"IconSize", px);
    ApplyDesktopViewChange();
}
static void ToggleDesktopIcons() {
    DesktopWin d = FindDesktop();
    // Classic shell command that toggles desktop icon visibility live.
    if (d.shell) SendMessageW(d.shell, WM_COMMAND, 0x7402, 0);
    else {
        RegSetDword(HKEY_CURRENT_USER, kBagsDesktop, L"HideIcons",
                    DesktopIconsShown() ? 1 : 0);
        ApplyDesktopViewChange();
    }
}
static void ToggleAutoArrange() {
    DWORD f = RegGetDword(HKEY_CURRENT_USER, kBagsDesktop, L"FFLAGS", 0);
    RegSetDword(HKEY_CURRENT_USER, kBagsDesktop, L"FFLAGS", f ^ 0x1);
    ApplyDesktopViewChange();
}
static void SortDesktop(int action) {
    // Explorer stores the desktop sort in the Bags key; values mirror the
    // shell's own sort keys. Best effort + refresh (see README limitations).
    DWORD sort = 0;  // 0 name, 1 size, 2 type, 3 date
    switch (action) {
    case ACT_SORT_NAME: sort = 0; break;
    case ACT_SORT_SIZE: sort = 1; break;
    case ACT_SORT_TYPE: sort = 2; break;
    case ACT_SORT_DATE: sort = 3; break;
    }
    RegSetDword(HKEY_CURRENT_USER, kBagsDesktop, L"Sort", sort);
    RegSetDword(HKEY_CURRENT_USER, kBagsDesktop, L"SortDirection", 1);
    ApplyDesktopViewChange();
}

static HWND g_mainWnd = nullptr;
static void OpenSettings();  // fwd
static void DoAction(int action, const std::wstring& data) {
    switch (action) {
    case ACT_REFRESH: RefreshDesktop(); break;
    case ACT_PASTE: PasteToDesktop(); break;
    case ACT_UNDO: DesktopChord({VK_CONTROL, 'Z'}); break;
    case ACT_SELECTALL: DesktopChord({VK_CONTROL, 'A'}); break;
    case ACT_SCREENSHOT: {
        HINSTANCE r = ShellExecuteW(nullptr, L"open", L"ms-screenclip:",
                                    nullptr, nullptr, SW_SHOWNORMAL);
        if ((INT_PTR)r <= 32) ShellOpen(L"SnippingTool.exe");
        break; }
    case ACT_VIEW_LARGE: SetDesktopIconSize(96); break;
    case ACT_VIEW_MEDIUM: SetDesktopIconSize(48); break;
    case ACT_VIEW_SMALL: SetDesktopIconSize(32); break;
    case ACT_VIEW_SHOWICONS: ToggleDesktopIcons(); break;
    case ACT_VIEW_AUTOARRANGE: ToggleAutoArrange(); break;
    case ACT_SORT_NAME: case ACT_SORT_SIZE: case ACT_SORT_TYPE: case ACT_SORT_DATE:
        SortDesktop(action); break;
    case ACT_TERMINAL_TILE: case ACT_TERM_WT: case ACT_TERM_PS:
    case ACT_TERM_CMD: case ACT_TERM_ADMIN:
        OpenTerminal(action); break;
    case ACT_NEW_FOLDER: case ACT_NEW_SHORTCUT: case ACT_NEW_TEXT:
    case ACT_NEW_MD: case ACT_NEW_HTML: case ACT_NEW_BITMAP: case ACT_NEW_ZIP:
        NewItem(action); break;
    case ACT_GOTO_DOWNLOADS:
        ShellOpen(L"explorer.exe", L"\"" + KnownPath(FOLDERID_Downloads, L"shell:Downloads") + L"\""); break;
    case ACT_GOTO_DOCUMENTS:
        ShellOpen(L"explorer.exe", L"\"" + KnownPath(FOLDERID_Documents, L"shell:Personal") + L"\""); break;
    case ACT_GOTO_PICTURES:
        ShellOpen(L"explorer.exe", L"\"" + KnownPath(FOLDERID_Pictures, L"shell:My Pictures") + L"\""); break;
    case ACT_GOTO_DESKTOP:
        ShellOpen(L"explorer.exe", L"\"" + DesktopPath() + L"\""); break;
    case ACT_GOTO_HOME:
        ShellOpen(L"explorer.exe", L"\"" + KnownPath(FOLDERID_Profile, L"shell:Profile") + L"\""); break;
    case ACT_GOTO_THISPC:
        ShellOpen(L"explorer.exe", L"shell:MyComputerFolder"); break;
    case ACT_CLIPBOARD: SendKeys({VK_LWIN, 'V'}); break;
    case ACT_RECENT: ShellOpen(L"explorer.exe", L"shell:Recent"); break;
    case ACT_COPYPATH: CopyTextToClipboard(DesktopPath()); break;
    case ACT_NEXTWALL: NextWallpaper(); break;
    case ACT_PERSONALIZE: ShellOpen(L"ms-settings:personalization-background"); break;
    case ACT_DISPLAY: ShellOpen(L"ms-settings:display"); break;
    case ACT_RECYCLE: {
        SHQUERYRBINFO info{}; info.cbSize = sizeof(info);
        std::wstring msg = L"Permanently delete everything in the Recycle Bin?";
        if (SUCCEEDED(SHQueryRecycleBinW(nullptr, &info)) && info.i64NumItems > 0) {
            wchar_t buf[256];
            swprintf(buf, 256, L"Permanently delete %lld item(s) (%.1f MB) in the Recycle Bin?",
                     (long long)info.i64NumItems, info.i64Size / 1048576.0);
            msg = buf;
        }
        if (Confirm(msg.c_str()))
            SHEmptyRecycleBinW(nullptr, nullptr,
                SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND);
        break; }
    case ACT_TASKMGR: ShellOpen(L"taskmgr.exe"); break;
    case ACT_DEVMGR: ShellOpen(L"devmgmt.msc"); break;
    case ACT_SERVICES: ShellOpen(L"services.msc"); break;
    case ACT_DISKCLEAN: ShellOpen(L"cleanmgr.exe"); break;
    case ACT_REGEDIT: ShellOpen(L"regedit.exe"); break;
    case ACT_LOCK: LockWorkStation(); break;
    case ACT_SLEEP:
        if (Confirm(L"Put this PC to sleep now?"))
            SetSuspendState(FALSE, FALSE, FALSE);
        break;
    case ACT_RESTART:
        if (Confirm(L"Restart this PC now? Unsaved work may be lost.")) {
            EnableShutdownPrivilege();
            ExitWindowsEx(EWX_REBOOT | EWX_FORCEIFHUNG, SHTDN_REASON_MAJOR_OTHER);
        }
        break;
    case ACT_SHUTDOWN:
        if (Confirm(L"Shut down this PC now? Unsaved work may be lost.")) {
            EnableShutdownPrivilege();
            ExitWindowsEx(EWX_SHUTDOWN | EWX_FORCEIFHUNG | EWX_POWEROFF,
                          SHTDN_REASON_MAJOR_OTHER);
        }
        break;
    case ACT_SETTINGS: OpenSettings(); break;
    case ACT_SHORTCUT: {
        std::wstring path = data;
        wchar_t expanded[MAX_PATH * 2] = {};
        if (ExpandEnvironmentStringsW(path.c_str(), expanded, MAX_PATH * 2))
            path = expanded;
        std::wstring dir;
        size_t slash = path.find_last_of(L"\\/");
        if (slash != std::wstring::npos &&
            GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES &&
            !(GetFileAttributesW(path.c_str()) & FILE_ATTRIBUTE_DIRECTORY))
            dir = path.substr(0, slash);
        ShellOpen(path, L"", dir);
        break; }
    default: break;
    }
}

// ------------------------------------------------------------ menu model ---
enum Icon {
    IC_EYE, IC_SORT, IC_REFRESH, IC_PASTE, IC_UNDO, IC_SELECT, IC_TERMINAL,
    IC_PLUS, IC_GOTO, IC_CLIPBOARD, IC_CLOCK, IC_COPY, IC_WALLPAPER, IC_PALETTE,
    IC_MONITOR, IC_TRASH, IC_TOOLS, IC_POWER, IC_GEAR, IC_SEARCH, IC_CAMERA,
    IC_FOLDER, IC_DOC, IC_IMAGE, IC_LINK, IC_ZIP, IC_MD, IC_HTML,
    IC_DOWNLOAD, IC_HOME, IC_PC, IC_LOCK, IC_MOON, IC_RESTART, IC_SHUTDOWN,
    IC_ACTIVITY, IC_CHIP, IC_LIST, IC_DISK, IC_KEY, IC_STAR
};
struct Item {
    std::wstring label;
    int icon = IC_DOC;
    int action = ACT_NONE;
    std::wstring data;       // shortcut path etc.
    std::wstring key;        // right-side hint text
    bool sep = false;
    bool check = false;
    bool disabled = false;
    wchar_t mnemonic = 0;    // access key (Alt+letter), lowercase
    int mnPos = -1;          // index of underlined char in label
    std::vector<Item> sub;
};
static Item Row(const wchar_t* label, int icon, int action,
                const wchar_t* key = nullptr) {
    Item it; it.label = label; it.icon = icon; it.action = action;
    if (key) it.key = key;
    return it;
}
static Item Sep() { Item it; it.sep = true; return it; }
static Item Sub(const wchar_t* label, int icon, std::vector<Item> sub) {
    Item it; it.label = label; it.icon = icon; it.sub = std::move(sub);
    return it;
}

// Islands: [0]=search+tiles (special), [1]=main, [2]=system, [3]=shortcuts
struct MenuModel {
    std::vector<std::vector<Item>> islands;
    std::vector<Item> tiles;  // quick tiles in island 0
};
static void AssignMnemonicList(std::vector<Item>& items, std::vector<wchar_t>& used) {
    for (auto& it : items) {
        if (it.sep || it.disabled) continue;
        // prefer first letter, then any unused letter in the label
        for (size_t pass = 0; pass < it.label.size(); pass++) {
            size_t pos = pass;
            wchar_t c = (wchar_t)towlower(it.label[pos]);
            if (!iswalpha(c)) continue;
            if (std::find(used.begin(), used.end(), c) != used.end()) continue;
            it.mnemonic = c; it.mnPos = (int)pos;
            used.push_back(c);
            break;
        }
        if (!it.sub.empty()) {
            std::vector<wchar_t> subUsed;
            AssignMnemonicList(it.sub, subUsed);
        }
    }
}
static void AssignMnemonics(MenuModel& m) {
    std::vector<wchar_t> used;
    for (size_t i = 1; i < m.islands.size(); i++)
        AssignMnemonicList(m.islands[i], used);
}
static MenuModel BuildModel() {
    MenuModel m;
    m.tiles = {
        Row(L"Refresh", IC_REFRESH, ACT_REFRESH),
        Row(L"Paste", IC_PASTE, ACT_PASTE),
        Row(L"Screenshot", IC_CAMERA, ACT_SCREENSHOT),
        Row(L"Terminal", IC_TERMINAL, ACT_TERMINAL_TILE),
    };
    bool canPaste = ClipboardHasFiles() || ClipboardHasImage();
    m.tiles[1].disabled = !canPaste;

    std::vector<Item> main;
    if (ItemVisible("view")) {
        DWORD sz = DesktopIconSize();
        Item large = Row(L"Large icons", IC_EYE, ACT_VIEW_LARGE);
        Item medium = Row(L"Medium icons", IC_EYE, ACT_VIEW_MEDIUM);
        Item small = Row(L"Small icons", IC_EYE, ACT_VIEW_SMALL);
        large.check = sz >= 72; medium.check = sz >= 40 && sz < 72; small.check = sz < 40;
        Item show = Row(L"Show desktop icons", IC_EYE, ACT_VIEW_SHOWICONS);
        show.check = DesktopIconsShown();
        Item arrange = Row(L"Auto arrange icons", IC_SORT, ACT_VIEW_AUTOARRANGE);
        arrange.check = DesktopAutoArrange();
        main.push_back(Sub(L"View", IC_EYE, {large, medium, small, Sep(), show, arrange}));
    }
    if (ItemVisible("sort"))
        main.push_back(Sub(L"Sort by", IC_SORT, {
            Row(L"Name", IC_SORT, ACT_SORT_NAME),
            Row(L"Size", IC_SORT, ACT_SORT_SIZE),
            Row(L"Item type", IC_SORT, ACT_SORT_TYPE),
            Row(L"Date modified", IC_SORT, ACT_SORT_DATE) }));
    if (ItemVisible("refresh"))
        main.push_back(Row(L"Refresh", IC_REFRESH, ACT_REFRESH, L"F5"));
    if (!main.empty()) main.push_back(Sep());
    if (ItemVisible("paste")) {
        Item p = Row(L"Paste", IC_PASTE, ACT_PASTE, L"Ctrl+V");
        p.disabled = !canPaste;
        main.push_back(p);
    }
    if (ItemVisible("undo"))
        main.push_back(Row(L"Undo Delete", IC_UNDO, ACT_UNDO, L"Ctrl+Z"));
    if (ItemVisible("selectall"))
        main.push_back(Row(L"Select all icons", IC_SELECT, ACT_SELECTALL, L"Ctrl+A"));
    main.push_back(Sep());
    if (ItemVisible("terminal"))
        main.push_back(Sub(L"Open in Terminal", IC_TERMINAL, {
            Row(L"Windows Terminal", IC_TERMINAL, ACT_TERM_WT),
            Row(L"PowerShell", IC_TERMINAL, ACT_TERM_PS),
            Row(L"Command Prompt", IC_TERMINAL, ACT_TERM_CMD),
            Row(L"Windows Terminal (Admin)", IC_TERMINAL, ACT_TERM_ADMIN) }));
    if (ItemVisible("new"))
        main.push_back(Sub(L"New", IC_PLUS, {
            Row(L"Folder", IC_FOLDER, ACT_NEW_FOLDER),
            Row(L"Shortcut", IC_LINK, ACT_NEW_SHORTCUT),
            Row(L"Text Document", IC_DOC, ACT_NEW_TEXT),
            Row(L"Markdown Document", IC_MD, ACT_NEW_MD),
            Row(L"HTML Document", IC_HTML, ACT_NEW_HTML),
            Row(L"Bitmap image", IC_IMAGE, ACT_NEW_BITMAP),
            Row(L"Compressed (zipped) Folder", IC_ZIP, ACT_NEW_ZIP) }));
    if (ItemVisible("goto"))
        main.push_back(Sub(L"Go To", IC_GOTO, {
            Row(L"Downloads", IC_DOWNLOAD, ACT_GOTO_DOWNLOADS),
            Row(L"Documents", IC_DOC, ACT_GOTO_DOCUMENTS),
            Row(L"Pictures", IC_IMAGE, ACT_GOTO_PICTURES),
            Row(L"Desktop", IC_MONITOR, ACT_GOTO_DESKTOP),
            Row(L"Home", IC_HOME, ACT_GOTO_HOME),
            Row(L"This PC", IC_PC, ACT_GOTO_THISPC) }));
    if (ItemVisible("clipboard"))
        main.push_back(Row(L"Clipboard history", IC_CLIPBOARD, ACT_CLIPBOARD, L"Win+V"));
    if (ItemVisible("recent"))
        main.push_back(Row(L"Recent files", IC_CLOCK, ACT_RECENT));
    if (ItemVisible("copypath"))
        main.push_back(Row(L"Copy desktop path", IC_COPY, ACT_COPYPATH));
    // trim leading/trailing/double separators
    std::vector<Item> clean;
    for (auto& it : main) {
        if (it.sep && (clean.empty() || clean.back().sep)) continue;
        clean.push_back(it);
    }
    while (!clean.empty() && clean.back().sep) clean.pop_back();
    m.islands.push_back({});            // island 0 placeholder (search+tiles)
    m.islands.push_back(clean);

    std::vector<Item> sys;
    if (ItemVisible("nextwall"))
        sys.push_back(Row(L"Next wallpaper", IC_WALLPAPER, ACT_NEXTWALL));
    if (ItemVisible("personalize"))
        sys.push_back(Row(L"Personalize", IC_PALETTE, ACT_PERSONALIZE));
    if (ItemVisible("display"))
        sys.push_back(Row(L"Display settings", IC_MONITOR, ACT_DISPLAY));
    if (ItemVisible("recycle")) {
        Item bin = Row(L"Empty Recycle Bin", IC_TRASH, ACT_RECYCLE);
        SHQUERYRBINFO info{}; info.cbSize = sizeof(info);
        if (SUCCEEDED(SHQueryRecycleBinW(nullptr, &info)) && info.i64NumItems > 0) {
            wchar_t buf[64];
            swprintf(buf, 64, L"%lld item(s)", (long long)info.i64NumItems);
            bin.key = buf;
        } else {
            bin.disabled = true;
            bin.key = L"Empty";
        }
        sys.push_back(bin);
    }
    if (ItemVisible("systools"))
        sys.push_back(Sub(L"System Tools", IC_TOOLS, {
            Row(L"Task Manager", IC_ACTIVITY, ACT_TASKMGR),
            Row(L"Device Manager", IC_CHIP, ACT_DEVMGR),
            Row(L"Services", IC_LIST, ACT_SERVICES),
            Row(L"Disk Cleanup", IC_DISK, ACT_DISKCLEAN),
            Row(L"Registry Editor", IC_KEY, ACT_REGEDIT) }));
    if (ItemVisible("power"))
        sys.push_back(Sub(L"Power", IC_POWER, {
            Row(L"Lock", IC_LOCK, ACT_LOCK),
            Row(L"Sleep", IC_MOON, ACT_SLEEP),
            Row(L"Restart", IC_RESTART, ACT_RESTART),
            Row(L"Shut down", IC_SHUTDOWN, ACT_SHUTDOWN) }));
    sys.push_back(Row(L"PIP MENU settings", IC_GEAR, ACT_SETTINGS));
    m.islands.push_back(sys);

    if (!g_cfg.shortcuts.empty()) {
        std::vector<Item> mine;
        for (auto& s : g_cfg.shortcuts) {
            Item it = Row(s.name.c_str(), IC_STAR, ACT_SHORTCUT);
            it.data = s.path;
            mine.push_back(it);
            if (mine.size() >= 10) break;
        }
        m.islands.push_back(mine);
    }
    AssignMnemonics(m);
    return m;
}
static bool ItemMatches(const Item& it, const std::wstring& q) {
    if (q.empty()) return true;
    if (Lower(it.label).find(q) != std::wstring::npos) return true;
    for (auto& s : it.sub)
        if (!s.sep && Lower(s.label).find(q) != std::wstring::npos) return true;
    return false;
}

// ----------------------------------------------------------------- icons ---
// Hand-drawn vector icons in a -10..10 unit box, stroke style, round caps.
static void DrawIcon(Graphics& g, int id, float cx, float cy, float size, Color col) {
    GraphicsState st = g.Save();
    g.TranslateTransform(cx, cy);
    float u = size / 20.0f;
    g.ScaleTransform(u, u);
    Pen pen(col, 1.8f);
    pen.SetStartCap(LineCapRound); pen.SetEndCap(LineCapRound);
    pen.SetLineJoin(LineJoinRound);
    SolidBrush fill(col);
    auto line = [&](float x1, float y1, float x2, float y2) { g.DrawLine(&pen, x1, y1, x2, y2); };
    auto rect = [&](float x, float y, float w, float h) { g.DrawRectangle(&pen, x, y, w, h); };
    auto ell = [&](float x, float y, float w, float h) { g.DrawEllipse(&pen, x, y, w, h); };
    auto dot = [&](float x, float y, float r) { g.FillEllipse(&fill, x - r, y - r, r * 2.0f, r * 2.0f); };
    switch (id) {
    case IC_EYE: {
        GraphicsPath p;
        p.AddBezier(-9.0f, 0.0f, -5.0f, -6.0f, 5.0f, -6.0f, 9.0f, 0.0f);
        p.AddBezier(9.0f, 0.0f, 5.0f, 6.0f, -5.0f, 6.0f, -9.0f, 0.0f);
        g.DrawPath(&pen, &p); ell(-3.0f, -3.0f, 6.0f, 6.0f); break; }
    case IC_SORT:
        line(-4.0f, -8.0f, -4.0f, 6.0f); line(-7.0f, 3.0f, -4.0f, 6.5f); line(-1.0f, 3.0f, -4.0f, 6.5f);
        line(4.0f, 8.0f, 4.0f, -6.0f); line(1.0f, -3.0f, 4.0f, -6.5f); line(7.0f, -3.0f, 4.0f, -6.5f); break;
    case IC_REFRESH: case IC_RESTART:
        g.DrawArc(&pen, -7.0f, -7.0f, 14.0f, 14.0f, -40.0f, 300.0f);
        line(7.5f, -8.5f, 7.5f, -3.5f); line(7.5f, -3.5f, 2.5f, -3.5f); break;
    case IC_PASTE: case IC_CLIPBOARD:
        rect(-6.0f, -7.0f, 12.0f, 15.0f); g.DrawArc(&pen, -3.0f, -10.0f, 6.0f, 6.0f, 180.0f, 180.0f);
        if (id == IC_PASTE) { line(-3.0f, 0.0f, 3.0f, 0.0f); line(-3.0f, 4.0f, 1.0f, 4.0f); } break;
    case IC_UNDO:
        line(-3.0f, -7.0f, -8.0f, -2.0f); line(-8.0f, -2.0f, -3.0f, 3.0f);
        g.DrawArc(&pen, -8.0f, -2.0f, 15.0f, 13.0f, 180.0f, -160.0f); break;
    case IC_SELECT: {
        Pen dash(col, 1.8f); dash.SetDashStyle(DashStyleDash);
        dash.SetStartCap(LineCapRound); dash.SetEndCap(LineCapRound);
        g.DrawRectangle(&dash, -8.0f, -8.0f, 16.0f, 16.0f);
        line(-4.0f, 0.0f, -1.0f, 3.5f); line(-1.0f, 3.5f, 5.0f, -4.0f); break; }
    case IC_TERMINAL:
        rect(-9.0f, -7.0f, 18.0f, 14.0f); line(-5.0f, -3.0f, -1.5f, 0.5f); line(-1.5f, 0.5f, -5.0f, 4.0f);
        line(1.5f, 4.5f, 6.0f, 4.5f); break;
    case IC_PLUS:
        ell(-8.0f, -8.0f, 16.0f, 16.0f); line(0.0f, -4.5f, 0.0f, 4.5f); line(-4.5f, 0.0f, 4.5f, 0.0f); break;
    case IC_GOTO: case IC_FOLDER: {
        GraphicsPath p;
        p.AddLine(-8.0f, 7.0f, -8.0f, -5.0f); p.AddLine(-8.0f, -5.0f, -3.0f, -5.0f);
        p.AddLine(-3.0f, -5.0f, -1.0f, -2.5f); p.AddLine(-1.0f, -2.5f, 8.0f, -2.5f);
        p.AddLine(8.0f, -2.5f, 8.0f, 7.0f); p.CloseFigure();
        g.DrawPath(&pen, &p);
        if (id == IC_GOTO) { line(-3.0f, 2.5f, 3.5f, 2.5f); line(1.0f, 0.0f, 3.5f, 2.5f); line(1.0f, 5.0f, 3.5f, 2.5f); }
        break; }
    case IC_CLOCK:
        ell(-8.0f, -8.0f, 16.0f, 16.0f); line(0.0f, -4.5f, 0.0f, 0.0f); line(0.0f, 0.0f, 3.5f, 2.0f); break;
    case IC_COPY:
        rect(-7.0f, -5.0f, 11.0f, 13.0f); line(-3.0f, -5.0f, -3.0f, -8.0f); line(-3.0f, -8.0f, 7.0f, -8.0f);
        line(7.0f, -8.0f, 7.0f, 5.0f); line(7.0f, 5.0f, 4.0f, 5.0f); break;
    case IC_WALLPAPER: case IC_IMAGE:
        rect(-9.0f, -7.0f, 18.0f, 14.0f); dot(-4.5f, -2.5f, 1.6f);
        line(-9.0f, 6.0f, -3.0f, 0.0f); line(-3.0f, 0.0f, 1.0f, 4.0f); line(1.0f, 4.0f, 4.0f, 1.0f); line(4.0f, 1.0f, 9.0f, 6.0f); break;
    case IC_PALETTE: {
        ell(-8.5f, -8.5f, 17.0f, 17.0f);
        dot(-4.0f, -3.0f, 1.5f); dot(0.0f, -5.5f, 1.5f); dot(4.5f, -3.0f, 1.5f); dot(-5.0f, 2.0f, 1.5f);
        break; }
    case IC_MONITOR: case IC_PC:
        rect(-9.0f, -7.0f, 18.0f, 12.0f); line(-4.0f, 9.0f, 4.0f, 9.0f); line(0.0f, 5.0f, 0.0f, 9.0f); break;
    case IC_TRASH:
        line(-8.0f, -5.0f, 8.0f, -5.0f); line(-6.0f, -5.0f, -5.0f, 8.0f); line(6.0f, -5.0f, 5.0f, 8.0f);
        line(-5.0f, 8.0f, 5.0f, 8.0f); line(-3.0f, -5.0f, -3.0f, -8.0f); line(-3.0f, -8.0f, 3.0f, -8.0f); line(3.0f, -8.0f, 3.0f, -5.0f);
        line(-2.0f, -1.0f, -1.6f, 5.0f); line(2.0f, -1.0f, 1.6f, 5.0f); break;
    case IC_TOOLS: {
        g.DrawArc(&pen, -4.0f, -9.0f, 9.0f, 9.0f, 60.0f, 240.0f);
        line(-1.0f, -1.0f, -7.0f, 6.0f); line(-7.0f, 6.0f, -4.5f, 8.5f); line(-4.5f, 8.5f, 2.0f, 2.0f); break; }
    case IC_POWER: case IC_SHUTDOWN:
        g.DrawArc(&pen, -6.5f, -5.0f, 13.0f, 13.0f, -60.0f, 300.0f); line(0.0f, -9.0f, 0.0f, -1.0f); break;
    case IC_GEAR: {
        ell(-3.2f, -3.2f, 6.4f, 6.4f);
        for (int i = 0.0f; i < 8.0f; i++) {
            float a = i * 3.14159f / 4.0f;
            line(cosf(a) * 5.6f, sinf(a) * 5.6f, cosf(a) * 8.4f, sinf(a) * 8.4f);
        }
        break; }
    case IC_SEARCH:
        ell(-8.0f, -8.0f, 13.0f, 13.0f); line(3.5f, 3.5f, 8.5f, 8.5f); break;
    case IC_CAMERA:
        rect(-9.0f, -5.0f, 18.0f, 12.0f); line(-4.0f, -5.0f, -2.0f, -8.0f); line(-2.0f, -8.0f, 3.0f, -8.0f);
        line(3.0f, -8.0f, 5.0f, -5.0f); ell(-3.5f, -2.5f, 7.0f, 7.0f); break;
    case IC_DOC:
        rect(-6.0f, -9.0f, 12.0f, 18.0f); line(-3.0f, -3.0f, 3.0f, -3.0f); line(-3.0f, 1.0f, 3.0f, 1.0f); line(-3.0f, 5.0f, 1.0f, 5.0f); break;
    case IC_LINK:
        g.DrawArc(&pen, -8.0f, -2.0f, 9.0f, 9.0f, 90.0f, 180.0f); g.DrawArc(&pen, -1.0f, -7.0f, 9.0f, 9.0f, -90.0f, 180.0f);
        line(-4.0f, 4.0f, 4.0f, -4.0f); break;
    case IC_ZIP:
        rect(-6.0f, -9.0f, 12.0f, 18.0f); line(0.0f, -9.0f, 0.0f, -6.0f); line(0.0f, -4.0f, 0.0f, -1.0f);
        line(0.0f, 1.0f, 0.0f, 4.0f); rect(-2.5f, 5.0f, 5.0f, 4.0f); break;
    case IC_MD:
        rect(-9.0f, -6.5f, 18.0f, 13.0f);
        line(-6.0f, 3.5f, -6.0f, -3.5f); line(-6.0f, -3.5f, -3.0f, 0.5f);
        line(-3.0f, 0.5f, 0.0f, -3.5f); line(0.0f, -3.5f, 0.0f, 3.5f);
        line(4.5f, -3.5f, 4.5f, 2.0f); line(2.5f, 0.0f, 4.5f, 2.5f); line(6.5f, 0.0f, 4.5f, 2.5f);
        break;
    case IC_HTML:
        line(-3.0f, -5.0f, -8.0f, 0.0f); line(-8.0f, 0.0f, -3.0f, 5.0f);
        line(3.0f, -5.0f, 8.0f, 0.0f); line(8.0f, 0.0f, 3.0f, 5.0f); line(2.0f, -7.0f, -2.0f, 7.0f); break;
    case IC_DOWNLOAD:
        line(0.0f, -8.0f, 0.0f, 3.0f); line(-4.0f, -1.0f, 0.0f, 3.5f); line(4.0f, -1.0f, 0.0f, 3.5f);
        line(-7.0f, 7.5f, 7.0f, 7.5f); break;
    case IC_HOME:
        line(-8.0f, 0.0f, 0.0f, -8.0f); line(0.0f, -8.0f, 8.0f, 0.0f);
        line(-5.5f, -2.5f, -5.5f, 8.0f); line(5.5f, -2.5f, 5.5f, 8.0f); line(-5.5f, 8.0f, 5.5f, 8.0f);
        break;
    case IC_LOCK:
        rect(-6.5f, -1.0f, 13.0f, 10.0f); g.DrawArc(&pen, -4.5f, -9.0f, 9.0f, 10.0f, 180.0f, 180.0f);
        dot(0.0f, 4.0f, 1.7f); break;
    case IC_MOON: {
        GraphicsPath p;
        p.AddArc(-8.0f, -8.0f, 16.0f, 16.0f, 60.0f, 240.0f);
        p.AddBezier(4.0f, -6.9f, -2.0f, -3.0f, -2.0f, 3.0f, 4.0f, 6.9f);
        g.DrawPath(&pen, &p); break; }
    case IC_ACTIVITY:
        line(-9.0f, 0.0f, -4.0f, 0.0f); line(-4.0f, 0.0f, -1.5f, -7.0f); line(-1.5f, -7.0f, 2.0f, 7.0f);
        line(2.0f, 7.0f, 4.5f, 0.0f); line(4.5f, 0.0f, 9.0f, 0.0f); break;
    case IC_CHIP:
        rect(-5.0f, -5.0f, 10.0f, 10.0f); rect(-2.0f, -2.0f, 4.0f, 4.0f);
        for (int i = -1.0f; i <= 1.0f; i++) {
            line(i * 4.0f, -5.0f, i * 4.0f, -8.5f); line(i * 4.0f, 5.0f, i * 4.0f, 8.5f);
            line(-5.0f, i * 4.0f, -8.5f, i * 4.0f); line(5.0f, i * 4.0f, 8.5f, i * 4.0f);
        }
        break;
    case IC_LIST:
        for (int i = 0.0f; i < 3.0f; i++) {
            float y = -6.0f + i * 6.0f;
            dot(-6.5f, y, 1.4f); line(-2.5f, y, 7.5f, y);
        }
        break;
    case IC_DISK:
        ell(-8.0f, -8.0f, 16.0f, 16.0f); ell(-2.5f, -2.5f, 5.0f, 5.0f); break;
    case IC_KEY:
        ell(-8.0f, -5.0f, 10.0f, 10.0f); line(1.0f, 3.0f, 8.0f, 3.0f); line(5.5f, 3.0f, 5.5f, 6.5f);
        line(8.0f, 3.0f, 8.0f, 7.0f); break;
    case IC_STAR: {
        GraphicsPath p;
        for (int i = 0.0f; i < 10.0f; i++) {
            float a = -3.14159f / 2.0f + i * 3.14159f / 5.0f;
            float r = (i % 2 == 0.0f) ? 8.5f : 3.6f;
            float x = cosf(a) * r, y = sinf(a) * r;
            if (i == 0.0f) p.StartFigure(), p.AddLine(x, y, x, y);
            else p.AddLine(x, y, x, y);
        }
        p.CloseFigure();
        g.DrawPath(&pen, &p); break; }
    default:
        ell(-7.0f, -7.0f, 14.0f, 14.0f); break;
    }
    g.Restore(st);
}
static void RoundRectPath(GraphicsPath& p, float x, float y, float w, float h, float r) {
    r = std::min(r, std::min(w, h) / 2);
    p.Reset();
    p.AddArc(x, y, r * 2, r * 2, 180, 90);
    p.AddArc(x + w - r * 2, y, r * 2, r * 2, 270, 90);
    p.AddArc(x + w - r * 2, y + h - r * 2, r * 2, r * 2, 0, 90);
    p.AddArc(x, y + h - r * 2, r * 2, r * 2, 90, 90);
    p.CloseFigure();
}
static Color AccentColor(BYTE a = 255) {
    COLORREF c = kAccents[g_cfg.accent];
    return Color(a, GetRValue(c), GetGValue(c), GetBValue(c));
}

// ---------------------------------------------------------- menu window ----
struct RF { float x = 0, y = 0, w = 0, h = 0;
    bool Contains(float px, float py) const {
        return px >= x && px < x + w && py >= y && py < y + h; } };
static HWND g_menuWnd = nullptr, g_subWnd = nullptr;
static bool g_menuOpen = false, g_closing = false;
static DWORD g_openTick = 0, g_closeTick = 0;
static POINT g_anchorPt{};
static float g_dpiScale = 1.0f, g_scale = 1.0f;
static MenuModel g_model;
static std::vector<std::vector<Item>> g_view;   // filtered islands
static std::wstring g_query;
static std::vector<RF> g_islandRects;
static std::vector<std::vector<RF>> g_rowRects;
static RF g_searchRect;
static std::vector<RF> g_tileRects;
static std::vector<bool> g_tileDim;
static int g_winW = 0, g_winH = 0;
static POINT g_winPos{};
static int g_hoverIsland = -1, g_hoverRow = -1, g_hoverTile = -1;
static RF g_pill; static bool g_pillInit = false;
static bool g_pressed = false;
static bool g_caretOn = true; static DWORD g_caretTick = 0;
static Bitmap* g_backdrop = nullptr;   // blurred snapshot under menu
static Bitmap* g_subBackdrop = nullptr;
// submenu
static std::vector<Item> g_subItems;
static std::vector<RF> g_subRowRects;
static RF g_subIsland;
static int g_subW = 0, g_subH = 0; static POINT g_subPos{};
static int g_subHover = -1, g_subForIsland = -1, g_subForRow = -1;
static bool g_subOpen = false, g_subKeyboard = false;
static DWORD g_subOpenTick = 0, g_hoverSince = 0, g_subCloseAt = 0;
static bool g_mouseInSub = false;

static float AnimDur() {
    if (!g_cfg.animation) return 1.0f;
    return g_cfg.animSpeed == 0 ? 520.0f : g_cfg.animSpeed == 2 ? 260.0f : 380.0f;
}
static float EaseOutBack(float t) {
    t = std::clamp(t, 0.0f, 1.0f);
    const float s = 1.35f, u = t - 1;
    return 1 + (s + 1) * u * u * u + s * u * u;
}
static float EaseOutCubic(float t) {
    t = std::clamp(t, 0.0f, 1.0f);
    float u = 1 - t; return 1 - u * u * u;
}
struct Metrics { float rowH, sepH, pad, gap, tileH, searchH, font, icon; };
static Metrics GetMetrics(float s) {
    if (g_cfg.density == 1)  // compact: genuinely compact for laptops
        return {27*s, 9*s, 6*s, 8*s, 46*s, 32*s, 12.5f*s, 16.5f*s};
    return {34*s, 13*s, 8*s, 10*s, 56*s, 38*s, 13.5f*s, 19*s};
}

// Snapshot the screen region and blur it (downscale -> upscale).
static Bitmap* CaptureBlurred(int x, int y, int w, int h) {
    if (!g_cfg.blur || w <= 0 || h <= 0) return nullptr;
    HDC screen = GetDC(nullptr);
    HDC mem = CreateCompatibleDC(screen);
    BITMAPINFO bi{}; bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
    bi.bmiHeader.biWidth = w; bi.bmiHeader.biHeight = -h;
    bi.bmiHeader.biPlanes = 1; bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    void* bits = nullptr;
    HBITMAP bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
    Bitmap* result = nullptr;
    if (bmp) {
        HGDIOBJ old = SelectObject(mem, bmp);
        if (BitBlt(mem, 0, 0, w, h, screen, x, y, SRCCOPY | CAPTUREBLT)) {
            Bitmap shot(w, h, w * 4, PixelFormat32bppARGB, (BYTE*)bits);
            int sw = std::max(8, w / 7), sh = std::max(8, h / 7);
            Bitmap small(sw, sh, PixelFormat32bppARGB);
            {
                Graphics gs(&small);
                gs.SetInterpolationMode(InterpolationModeHighQualityBicubic);
                gs.DrawImage(&shot, 0, 0, sw, sh);
            }
            result = new Bitmap(w, h, PixelFormat32bppARGB);
            Graphics gr(result);
            gr.SetInterpolationMode(InterpolationModeHighQualityBicubic);
            gr.SetPixelOffsetMode(PixelOffsetModeHalf);
            gr.DrawImage(&small, -2, -2, w + 4, h + 4);
        }
        SelectObject(mem, old);
        DeleteObject(bmp);
    }
    DeleteDC(mem); ReleaseDC(nullptr, screen);
    return result;
}
// SDF soft shadow bitmap for an island (cached by size).
static std::map<long long, Bitmap*> g_shadowCache;
static Bitmap* ShadowBitmap(int w, int h, float reach, float radius) {
    long long key = ((long long)w << 32) | (unsigned)h;
    auto it = g_shadowCache.find(key);
    if (it != g_shadowCache.end()) return it->second;
    int pad = (int)ceilf(reach);
    int bw = w + pad * 2, bh = h + pad * 2;
    Bitmap* bmp = new Bitmap(bw, bh, PixelFormat32bppARGB);
    BitmapData data{};
    Rect rc(0, 0, bw, bh);
    if (bmp->LockBits(&rc, ImageLockModeWrite, PixelFormat32bppARGB, &data) == Ok) {
        float hw = w / 2.0f, hh = h / 2.0f;
        for (int y = 0; y < bh; y++) {
            BYTE* row = (BYTE*)data.Scan0 + y * data.Stride;
            for (int x = 0; x < bw; x++) {
                float px = fabsf(x + 0.5f - pad - hw), py = fabsf(y + 0.5f - pad - hh);
                float qx = px - (hw - radius), qy = py - (hh - radius);
                float d = hypotf(std::max(qx, 0.0f), std::max(qy, 0.0f)) +
                          std::min(std::max(qx, qy), 0.0f) - radius;
                float soft = powf(1 - std::clamp(d / reach + 0.12f, 0.0f, 1.0f), 3) * 0.62f;
                float tight = powf(1 - std::clamp(d / (reach * 0.22f), 0.0f, 1.0f), 2) * 0.30f;
                float a = std::clamp((soft + tight) * 0.55f, 0.0f, 1.0f);
                BYTE alpha = (BYTE)(a * 255);
                row[x * 4 + 0] = 30; row[x * 4 + 1] = 25; row[x * 4 + 2] = 20;
                row[x * 4 + 3] = alpha;
            }
        }
        bmp->UnlockBits(&data);
    }
    if (g_shadowCache.size() > 24) {  // keep cache small
        for (auto& kv : g_shadowCache) delete kv.second;
        g_shadowCache.clear();
    }
    g_shadowCache[key] = bmp;
    return bmp;
}

static void BuildView() {
    std::wstring q = Lower(g_query);
    g_view.clear();
    for (size_t i = 0; i < g_model.islands.size(); i++) {
        std::vector<Item> rows;
        if (i > 0) {
            for (auto& it : g_model.islands[i]) {
                if (it.sep) { if (!rows.empty()) rows.push_back(it); continue; }
                if (ItemMatches(it, q)) rows.push_back(it);
            }
            while (!rows.empty() && rows.back().sep) rows.pop_back();
        }
        g_view.push_back(rows);
    }
    g_tileDim.clear();
    for (auto& t : g_model.tiles)
        g_tileDim.push_back(!q.empty() && Lower(t.label).find(q) == std::wstring::npos);
}
// Lay out islands/rows at the current scale; returns content size.
static void LayoutMenu(bool keepOrigin, bool fitDone = false) {
    BuildView();
    float s = g_scale;
    Metrics mt = GetMetrics(s);
    const float contentW = 304 * s, pad = mt.pad, gap = mt.gap;
    const float rowH = mt.rowH, sepH = mt.sepH;
    auto islandHeight = [&](size_t i) -> float {
        if (i == 0) {
            float h = pad + mt.tileH + pad;
            if (g_cfg.search) h += mt.searchH + 8 * s;
            return h;
        }
        if (g_view[i].empty()) return 0;
        float h = pad * 2;
        if (i == 3) h += 20 * s;  // MY SHORTCUTS header
        for (auto& it : g_view[i]) h += it.sep ? sepH : rowH;
        return h;
    };
    // fit-to-work-area scale (recompute once if too tall/wide)
    HMONITOR mon = MonitorFromPoint(g_anchorPt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{}; mi.cbSize = sizeof(mi); GetMonitorInfoW(mon, &mi);
    float totalH = 0; int shown = 0;
    for (size_t i = 0; i < g_view.size(); i++) {
        float h = islandHeight(i);
        if (h > 0) { totalH += h + (shown ? gap : 0); shown++; }
    }
    float shadowX = 30 * s, shadowTop = 14 * s, shadowBot = 36 * s;
    float winH = totalH + shadowTop + shadowBot;
    float winW = contentW + shadowX * 2;
    float workW = (float)(mi.rcWork.right - mi.rcWork.left);
    float workH = (float)(mi.rcWork.bottom - mi.rcWork.top);
    if (!fitDone && (winH > workH - 8 || winW > workW - 8)) {
        float fit = std::min((workH - 8) / winH, (workW - 8) / winW);
        g_scale = std::max(0.55f, g_dpiScale * fit);
        LayoutMenu(keepOrigin, true);
        return;
    }
    g_winW = (int)ceilf(winW); g_winH = (int)ceilf(winH);
    if (!keepOrigin) {
        float x = g_anchorPt.x - shadowX;
        float y = g_anchorPt.y - shadowTop;
        if (x + winW > mi.rcWork.right) x = g_anchorPt.x - winW + shadowX;
        if (y + winH > mi.rcWork.bottom) y = g_anchorPt.y - winH + shadowBot;
        x = std::clamp(x, (float)mi.rcWork.left, std::max((float)mi.rcWork.left, mi.rcWork.right - winW));
        y = std::clamp(y, (float)mi.rcWork.top, std::max((float)mi.rcWork.top, mi.rcWork.bottom - winH));
        g_winPos = {(LONG)x, (LONG)y};
    } else {
        // keep top-left, clamp bottom into work area
        LONG maxY = mi.rcWork.bottom - g_winH;
        if (g_winPos.y > maxY) g_winPos.y = std::max((LONG)mi.rcWork.top, maxY);
    }
    g_islandRects.assign(g_view.size(), RF{});
    g_rowRects.assign(g_view.size(), {});
    float cy = shadowTop;
    for (size_t i = 0; i < g_view.size(); i++) {
        float h = islandHeight(i);
        if (h <= 0) continue;
        RF island{shadowX, cy, contentW, h};
        g_islandRects[i] = island;
        float ry = cy + pad;
        if (i == 0) {
            if (g_cfg.search) {
                g_searchRect = {island.x + pad, ry, contentW - pad * 2, mt.searchH};
                ry += mt.searchH + 8 * s;
            } else g_searchRect = {};
            g_tileRects.clear();
            float tw = (contentW - pad * 2 - 3 * 7 * s) / 4;
            for (int t = 0; t < 4; t++)
                g_tileRects.push_back({island.x + pad + t * (tw + 7 * s), ry, tw, mt.tileH});
        } else {
            if (i == 3) ry += 20 * s;
            for (auto& it : g_view[i]) {
                float rh = it.sep ? sepH : rowH;
                g_rowRects[i].push_back({island.x + pad, ry, contentW - pad * 2, rh});
                ry += rh;
            }
        }
        cy += h + gap;
    }
}

static Font* MakeFont(float px, bool bold) {
    FontFamily ff(L"Segoe UI Variable");
    if (!ff.IsAvailable()) {
        FontFamily alt(L"Segoe UI");
        return new Font(&alt, px, bold ? FontStyleBold : FontStyleRegular, UnitPixel);
    }
    return new Font(&ff, px, bold ? FontStyleBold : FontStyleRegular, UnitPixel);
}
static void DrawTextIn(Graphics& g, const std::wstring& text, RF r, float px,
                       bool bold, Color col, bool center = false, bool right = false) {
    Font* f = MakeFont(px, bold);
    SolidBrush brush(col);
    StringFormat sf;
    sf.SetLineAlignment(StringAlignmentCenter);
    sf.SetAlignment(center ? StringAlignmentCenter
                    : right ? StringAlignmentFar : StringAlignmentNear);
    sf.SetTrimming(StringTrimmingEllipsisCharacter);
    sf.SetFormatFlags(StringFormatFlagsNoWrap);
    RectF rr(r.x, r.y, r.w, r.h);
    g.DrawString(text.c_str(), -1, f, rr, &sf, &brush);
    delete f;
}
static void DrawIslandGlass(Graphics& g, RF r, Bitmap* backdrop,
                            int winW, int winH, float progress) {
    float s = g_scale;
    float radius = 20 * s;
    // shadow
    float reach = 30 * s;
    Bitmap* sh = ShadowBitmap((int)r.w, (int)r.h, reach, radius);
    g.DrawImage(sh, r.x - reach, r.y - reach + 6 * s,
                (float)sh->GetWidth(), (float)sh->GetHeight());
    GraphicsPath path;
    RoundRectPath(path, r.x, r.y, r.w, r.h, radius);
    GraphicsState st = g.Save();
    g.SetClip(&path);
    if (backdrop) {
        g.DrawImage(backdrop, 0.0f, 0.0f, (float)winW, (float)winH);
        int tintA = std::clamp((int)(g_cfg.opacity * 2.55f) - 52, 90, 235);
        LinearGradientBrush tint(PointF(r.x, r.y), PointF(r.x, r.y + r.h),
            Color((BYTE)tintA, 255, 255, 255),
            Color((BYTE)std::min(255, tintA + 14), 244, 246, 250));
        g.FillPath(&tint, &path);
    } else {
        int a = std::clamp((int)(g_cfg.opacity * 2.55f), 120, 255);
        LinearGradientBrush fill(PointF(r.x, r.y), PointF(r.x, r.y + r.h),
            Color((BYTE)a, 255, 255, 255),
            Color((BYTE)std::min(255, a + 12), 242, 245, 250));
        g.FillPath(&fill, &path);
    }
    // top inner highlight
    LinearGradientBrush hi(PointF(r.x, r.y), PointF(r.x, r.y + r.h * 0.45f),
        Color(90, 255, 255, 255), Color(0, 255, 255, 255));
    g.FillRectangle(&hi, r.x, r.y, r.w, r.h * 0.45f);
    g.Restore(st);
    // rim + hairline
    Pen hairline(Color(26, 20, 30, 50), 1.0f);
    GraphicsPath outer;
    RoundRectPath(outer, r.x - 0.5f, r.y - 0.5f, r.w + 1, r.h + 1, radius + 0.5f);
    g.DrawPath(&hairline, &outer);
    Pen rim(Color(190, 255, 255, 255), 1.0f);
    GraphicsPath inner;
    RoundRectPath(inner, r.x + 0.5f, r.y + 0.5f, r.w - 1, r.h - 1, radius - 0.5f);
    g.DrawPath(&rim, &inner);
    (void)progress;
}
static void DrawRow(Graphics& g, const Item& it, RF r, bool hovered) {
    float s = g_scale;
    if (it.sep) {
        LinearGradientBrush line(PointF(r.x + 10 * s, r.y), PointF(r.x + r.w - 10 * s, r.y),
            Color(0, 30, 40, 60), Color(46, 30, 40, 60));
        // two halves for fade at both ends
        g.FillRectangle(&line, r.x + 10 * s, r.y + r.h / 2, (r.w - 20 * s) / 2, 1.0f);
        LinearGradientBrush line2(PointF(r.x + r.w / 2, r.y), PointF(r.x + r.w - 10 * s, r.y),
            Color(46, 30, 40, 60), Color(0, 30, 40, 60));
        g.FillRectangle(&line2, r.x + r.w / 2, r.y + r.h / 2, (r.w - 20 * s) / 2, 1.0f);
        return;
    }
    Color iconCol = it.disabled ? Color(120, 120, 130, 145) : AccentColor();
    Color textCol = it.disabled ? Color(140, 110, 118, 132) : Color(255, 22, 28, 40);
    Metrics mt = GetMetrics(s);
    DrawIcon(g, it.icon, r.x + 17 * s, r.y + r.h / 2, mt.icon, iconCol);
    float labelX = r.x + 34 * s;
    float rightReserve = (it.sub.empty() ? 8 : 24) * s +
                         (it.key.empty() ? 0 : 62 * s) + (it.check ? 22 * s : 0);
    DrawTextIn(g, it.label, {labelX, r.y, r.w - (labelX - r.x) - rightReserve, r.h},
               mt.font, false, textCol);
    if (it.mnPos >= 0 && it.mnPos < (int)it.label.size() && !it.disabled) {
        Font* f = MakeFont(mt.font, false);
        RectF box;
        StringFormat sf; sf.SetFormatFlags(StringFormatFlagsNoWrap);
        g.MeasureString(it.label.substr(0, it.mnPos).c_str(), -1, f,
                        PointF(0, 0), &sf, &box);
        float preW = box.Width;
        g.MeasureString(it.label.substr(it.mnPos, 1).c_str(), -1, f,
                        PointF(0, 0), &sf, &box);
        float chW = std::max(box.Width - 2 * s, 4 * s);
        float uy = r.y + r.h / 2 + mt.font * 0.52f;
        Pen upen(AccentColor(200), 1.4f * s);
        upen.SetStartCap(LineCapRound); upen.SetEndCap(LineCapRound);
        g.DrawLine(&upen, labelX + preW + 1 * s, uy, labelX + preW + 1 * s + chW, uy);
        delete f;
    }
    float rx = r.x + r.w - 10 * s;
    if (!it.sub.empty()) {
        Pen chev(Color(150, 90, 100, 120), 1.8f * s);
        chev.SetStartCap(LineCapRound); chev.SetEndCap(LineCapRound);
        float cy = r.y + r.h / 2;
        g.DrawLine(&chev, rx - 6 * s, cy - 5 * s, rx - 1 * s, cy);
        g.DrawLine(&chev, rx - 1 * s, cy, rx - 6 * s, cy + 5 * s);
        rx -= 16 * s;
    }
    if (it.check) {
        Pen ck(AccentColor(), 2.2f * s);
        ck.SetStartCap(LineCapRound); ck.SetEndCap(LineCapRound);
        ck.SetLineJoin(LineJoinRound);
        float cy = r.y + r.h / 2;
        g.DrawLine(&ck, rx - 12 * s, cy, rx - 8 * s, cy + 4 * s);
        g.DrawLine(&ck, rx - 8 * s, cy + 4 * s, rx - 1 * s, cy - 5 * s);
        rx -= 18 * s;
    }
    if (!it.key.empty())
        DrawTextIn(g, it.key, {rx - 70 * s, r.y, 70 * s, r.h}, 11.5f * s,
                   false, Color(150, 100, 110, 128), false, true);
    (void)hovered;
}
// Present a layered window from a freshly drawn bitmap.
struct LayeredCanvas {
    HDC screen = nullptr, mem = nullptr;
    HBITMAP bmp = nullptr; HGDIOBJ old = nullptr;
    void* bits = nullptr; int w = 0, h = 0;
    bool Begin(int W, int H) {
        w = W; h = H;
        screen = GetDC(nullptr);
        mem = CreateCompatibleDC(screen);
        BITMAPINFO bi{}; bi.bmiHeader.biSize = sizeof(bi.bmiHeader);
        bi.bmiHeader.biWidth = W; bi.bmiHeader.biHeight = -H;
        bi.bmiHeader.biPlanes = 1; bi.bmiHeader.biBitCount = 32;
        bi.bmiHeader.biCompression = BI_RGB;
        bmp = CreateDIBSection(screen, &bi, DIB_RGB_COLORS, &bits, nullptr, 0);
        if (!bmp) return false;
        old = SelectObject(mem, bmp);
        return true;
    }
    void Present(HWND hwnd, POINT pos, BYTE alpha) {
        POINT dst = pos, src{0, 0};
        SIZE sz{w, h};
        BLENDFUNCTION bf{AC_SRC_OVER, 0, alpha, AC_SRC_ALPHA};
        UpdateLayeredWindow(hwnd, screen, &dst, &sz, mem, &src, 0, &bf, ULW_ALPHA);
    }
    ~LayeredCanvas() {
        if (mem && old) SelectObject(mem, old);
        if (bmp) DeleteObject(bmp);
        if (mem) DeleteDC(mem);
        if (screen) ReleaseDC(nullptr, screen);
    }
};
static void RenderMenu() {
    if (!g_menuWnd || g_winW <= 0) return;
    LayeredCanvas cv;
    if (!cv.Begin(g_winW, g_winH)) return;
    Bitmap canvas(g_winW, g_winH, g_winW * 4, PixelFormat32bppPARGB, (BYTE*)cv.bits);
    Graphics g(&canvas);
    g.SetSmoothingMode(SmoothingModeAntiAlias);
    g.SetTextRenderingHint(TextRenderingHintAntiAlias);
    g.SetInterpolationMode(InterpolationModeHighQualityBicubic);
    g.Clear(Color(0, 0, 0, 0));
    float s = g_scale;
    DWORD now = GetTickCount();
    float dur = AnimDur();
    BYTE winAlpha = 255;
    float globalScale = 1.0f;
    if (g_closing) {
        float t = std::clamp((now - g_closeTick) / 130.0f, 0.0f, 1.0f);
        winAlpha = (BYTE)(255 * (1 - t));
        globalScale = 1.0f - 0.03f * t;
    } else if (g_cfg.animation) {
        float t = std::clamp((now - g_openTick) / (dur * 0.55f), 0.0f, 1.0f);
        winAlpha = (BYTE)(255 * EaseOutCubic(t));
    }
    // anchor transform for close/open micro-scale
    float ax = g_islandRects.empty() ? 0 : g_islandRects[0].x;
    float ay = g_islandRects.empty() ? 0 : g_islandRects[0].y;
    for (size_t i = 0; i < g_view.size(); i++) {
        RF island = g_islandRects[i];
        if (island.w <= 0) continue;
        float p = 1.0f;
        if (!g_closing && g_cfg.animation) {
            float t = (now - g_openTick - (float)i * 55.0f) / dur;
            p = EaseOutBack(t);
        }
        GraphicsState st = g.Save();
        float sc = (0.94f + 0.06f * p) * globalScale;
        float lift = (1.0f - EaseOutCubic(std::clamp(p, 0.0f, 1.0f))) * 10 * s;
        g.TranslateTransform(ax, ay + lift);
        g.ScaleTransform(sc, sc);
        g.TranslateTransform(-ax, -ay);
        DrawIslandGlass(g, island, g_backdrop, g_winW, g_winH, p);
        // hover pill (animated rect) clipped to this island
        if (g_pillInit && g_hoverIsland == (int)i && g_hoverRow >= 0) {
            GraphicsPath clip;
            RoundRectPath(clip, island.x, island.y, island.w, island.h, 20 * s);
            GraphicsState st2 = g.Save();
            g.SetClip(&clip);
            GraphicsPath pill;
            float inset = g_pressed ? 1.5f * s : 0;
            RoundRectPath(pill, g_pill.x + inset, g_pill.y + inset,
                          g_pill.w - inset * 2, g_pill.h - inset * 2, 13 * s);
            SolidBrush hb(Color(g_pressed ? 205 : 175, 255, 255, 255));
            g.FillPath(&hb, &pill);
            Pen hp(Color(200, 255, 255, 255), 1.0f);
            g.DrawPath(&hp, &pill);
            g.Restore(st2);
        }
        if (i == 0) {
            if (g_cfg.search) {
                RF sr = g_searchRect;
                GraphicsPath sp;
                RoundRectPath(sp, sr.x, sr.y, sr.w, sr.h, 14 * s);
                SolidBrush well(Color(26, 30, 45, 70));
                g.FillPath(&well, &sp);
                Pen wp(Color(170, 255, 255, 255), 1.0f);
                g.DrawPath(&wp, &sp);
                DrawIcon(g, IC_SEARCH, sr.x + 19 * s, sr.y + sr.h / 2, 17 * s,
                         Color(190, 100, 112, 130));
                if (g_query.empty()) {
                    DrawTextIn(g, L"Search actions...", 
                        {sr.x + 34 * s, sr.y, sr.w - 44 * s, sr.h},
                        GetMetrics(s).font, false, Color(170, 110, 120, 138));
                } else {
                    std::wstring shown = g_query + (g_caretOn ? L"|" : L"");
                    DrawTextIn(g, shown, {sr.x + 34 * s, sr.y, sr.w - 44 * s, sr.h},
                               GetMetrics(s).font, false, Color(255, 22, 28, 40));
                }
            }
            for (size_t t = 0; t < g_tileRects.size() && t < g_model.tiles.size(); t++) {
                RF tr = g_tileRects[t];
                bool hov = g_hoverTile == (int)t;
                bool dim = t < g_tileDim.size() && g_tileDim[t];
                bool dis = g_model.tiles[t].disabled;
                float liftT = hov && !dis ? -2.5f * s : 0;
                GraphicsPath tp;
                RoundRectPath(tp, tr.x, tr.y + liftT, tr.w, tr.h, 16 * s);
                SolidBrush tb(Color(hov && !dis ? 215 : 120, 255, 255, 255));
                g.FillPath(&tb, &tp);
                Pen tpPen(Color(190, 255, 255, 255), 1.0f);
                g.DrawPath(&tpPen, &tp);
                Color ic = (dis || dim) ? Color(110, 125, 135, 150) : AccentColor();
                Color tc = (dis || dim) ? Color(130, 115, 123, 138) : Color(255, 35, 45, 65);
                DrawIcon(g, g_model.tiles[t].icon, tr.x + tr.w / 2,
                         tr.y + liftT + tr.h * 0.36f, 21 * s, ic);
                DrawTextIn(g, g_model.tiles[t].label,
                           {tr.x + 2, tr.y + liftT + tr.h * 0.58f, tr.w - 4, 20 * s},
                           11.5f * s, true, tc, true);
            }
        } else {
            if (i == 3) {
                DrawTextIn(g, L"MY SHORTCUTS",
                    {island.x + 18 * s, island.y + 8 * s, island.w - 36 * s, 18 * s},
                    10.5f * s, true, Color(170, 105, 116, 134));
            }
            for (size_t r = 0; r < g_view[i].size(); r++)
                DrawRow(g, g_view[i][r], g_rowRects[i][r],
                        g_hoverIsland == (int)i && g_hoverRow == (int)r);
        }
        g.Restore(st);
    }
    cv.Present(g_menuWnd, g_winPos, winAlpha);
}
static void RenderSub() {
    if (!g_subWnd || !g_subOpen || g_subW <= 0) return;
    LayeredCanvas cv;
    if (!cv.Begin(g_subW, g_subH)) return;
    Bitmap canvas(g_subW, g_subH, g_subW * 4, PixelFormat32bppPARGB, (BYTE*)cv.bits);
    Graphics g(&canvas);
    g.SetSmoothingMode(SmoothingModeAntiAlias);
    g.SetTextRenderingHint(TextRenderingHintAntiAlias);
    g.SetInterpolationMode(InterpolationModeHighQualityBicubic);
    g.Clear(Color(0, 0, 0, 0));
    float s = g_scale;
    float p = g_cfg.animation
        ? EaseOutBack((GetTickCount() - g_subOpenTick) / (AnimDur() * 0.8f)) : 1.0f;
    GraphicsState st = g.Save();
    float sc = 0.94f + 0.06f * p;
    g.TranslateTransform(g_subIsland.x, g_subIsland.y);
    g.ScaleTransform(sc, sc);
    g.TranslateTransform(-g_subIsland.x, -g_subIsland.y);
    DrawIslandGlass(g, g_subIsland, g_subBackdrop, g_subW, g_subH, p);
    if (g_subHover >= 0 && g_subHover < (int)g_subRowRects.size() &&
        !g_subItems[g_subHover].sep) {
        RF r = g_subRowRects[g_subHover];
        GraphicsPath pill;
        RoundRectPath(pill, r.x, r.y, r.w, r.h, 13 * s);
        SolidBrush hb(Color(175, 255, 255, 255));
        g.FillPath(&hb, &pill);
        Pen hp(Color(200, 255, 255, 255), 1.0f);
        g.DrawPath(&hp, &pill);
    }
    for (size_t i = 0; i < g_subItems.size(); i++)
        DrawRow(g, g_subItems[i], g_subRowRects[i], g_subHover == (int)i);
    g.Restore(st);
    BYTE alpha = 255;
    if (g_cfg.animation) {
        float t = std::clamp((GetTickCount() - g_subOpenTick) / (AnimDur() * 0.45f), 0.0f, 1.0f);
        alpha = (BYTE)(255 * EaseOutCubic(t));
    }
    cv.Present(g_subWnd, g_subPos, alpha);
}

// -------------------------------------------------------- menu behaviour ---
#define WM_APP_DESKTOP_RCLICK (WM_APP + 1)
#define WM_APP_CLOSE_MENU     (WM_APP + 2)
#define WM_APP_OPEN_SETTINGS  (WM_APP + 3)
#define WM_APP_NAVKEY         (WM_APP + 4)
#define WM_APP_TYPECHAR       (WM_APP + 5)
#define WM_APP_TRAY           (WM_APP + 6)
static bool g_dirty = true;
static void CloseSub() {
    if (!g_subOpen) return;
    g_subOpen = false;
    g_subHover = -1; g_subForIsland = -1; g_subForRow = -1;
    g_subKeyboard = false; g_mouseInSub = false;
    if (g_subWnd) ShowWindow(g_subWnd, SW_HIDE);
    delete g_subBackdrop; g_subBackdrop = nullptr;
}
static void HideMenuNow() {
    g_menuOpen = false; g_closing = false;
    CloseSub();
    if (g_menuWnd) { KillTimer(g_menuWnd, 1); ShowWindow(g_menuWnd, SW_HIDE); }
    delete g_backdrop; g_backdrop = nullptr;
    g_hoverIsland = g_hoverRow = g_hoverTile = -1;
    g_pillInit = false; g_pressed = false;
}
static void CloseMenu(bool animate) {
    if (!g_menuOpen) return;
    CloseSub();
    if (animate && g_cfg.animation) {
        g_menuOpen = false;
        g_closing = true;
        g_closeTick = GetTickCount();
        g_dirty = true;
        // timer keeps running until fade completes (see WM_TIMER)
    } else {
        HideMenuNow();
    }
}
static void ActivateItem(const Item& it) {
    if (it.sep || it.disabled || !it.sub.empty()) return;
    int action = it.action;
    std::wstring data = it.data;
    HideMenuNow();
    DoAction(action, data);
}
static void OpenSub(int island, int row) {
    if (island < 0 || island >= (int)g_view.size()) return;
    if (row < 0 || row >= (int)g_view[island].size()) return;
    const Item& parent = g_view[island][row];
    if (parent.sub.empty()) return;
    if (g_subOpen && g_subForIsland == island && g_subForRow == row) return;
    CloseSub();
    g_subItems = parent.sub;
    g_subForIsland = island; g_subForRow = row;
    float s = g_scale;
    Metrics mt = GetMetrics(s);
    const float contentW = 252 * s, pad = mt.pad, rowH = mt.rowH, sepH = mt.sepH;
    float contentH = pad * 2;
    for (auto& it : g_subItems) contentH += it.sep ? sepH : rowH;
    float shadowX = 30 * s, shadowTop = 14 * s, shadowBot = 36 * s;
    g_subW = (int)ceilf(contentW + shadowX * 2);
    g_subH = (int)ceilf(contentH + shadowTop + shadowBot);
    RF parentIsland = g_islandRects[island];
    RF parentRow = g_rowRects[island][row];
    HMONITOR mon = MonitorFromPoint(g_anchorPt, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{}; mi.cbSize = sizeof(mi); GetMonitorInfoW(mon, &mi);
    float x = g_winPos.x + parentIsland.x + parentIsland.w + 8 * s - shadowX;
    if (x + g_subW > mi.rcWork.right)
        x = g_winPos.x + parentIsland.x - 8 * s - contentW - shadowX;
    float y = g_winPos.y + parentRow.y - pad - shadowTop;
    y = std::clamp(y, (float)mi.rcWork.top,
                   std::max((float)mi.rcWork.top, (float)mi.rcWork.bottom - g_subH));
    g_subPos = {(LONG)x, (LONG)y};
    g_subIsland = {shadowX, shadowTop, contentW, contentH};
    g_subRowRects.clear();
    float ry = shadowTop + pad;
    for (auto& it : g_subItems) {
        float rh = it.sep ? sepH : rowH;
        g_subRowRects.push_back({shadowX + pad, ry, contentW - pad * 2, rh});
        ry += rh;
    }
    g_subBackdrop = CaptureBlurred(g_subPos.x, g_subPos.y, g_subW, g_subH);
    g_subOpen = true;
    g_subHover = -1;
    g_subOpenTick = GetTickCount();
    ShowWindow(g_subWnd, SW_SHOWNOACTIVATE);
    SetWindowPos(g_subWnd, HWND_TOPMOST, g_subPos.x, g_subPos.y, g_subW, g_subH,
                 SWP_NOACTIVATE | SWP_SHOWWINDOW);
    RenderSub();
}
static void ShowMenuAt(POINT pt) {
    HideMenuNow();
    g_anchorPt = pt;
    g_model = BuildModel();       // everything decided up-front: stable layout
    g_query.clear();
    g_hoverIsland = g_hoverRow = g_hoverTile = -1;
    g_pillInit = false;
    // DPI of the monitor under the cursor
    g_dpiScale = 1.0f;
    HMONITOR mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    UINT dpiX = 96, dpiY = 96;
    // GetDpiForMonitor via shcore (loaded dynamically to avoid link issues)
    HMODULE shcore = LoadLibraryW(L"shcore.dll");
    if (shcore) {
        auto fn = reinterpret_cast<HRESULT(WINAPI*)(HMONITOR, int, UINT*, UINT*)>(
            reinterpret_cast<void*>(GetProcAddress(shcore, "GetDpiForMonitor")));
        if (fn && SUCCEEDED(fn(mon, 0 /*MDT_EFFECTIVE_DPI*/, &dpiX, &dpiY)))
            g_dpiScale = dpiX / 96.0f;
        FreeLibrary(shcore);
    }
    g_scale = g_dpiScale;
    LayoutMenu(false);
    g_backdrop = CaptureBlurred(g_winPos.x, g_winPos.y, g_winW, g_winH);
    g_menuOpen = true;
    g_closing = false;
    g_openTick = GetTickCount();
    g_caretOn = true; g_caretTick = g_openTick;
    ShowWindow(g_menuWnd, SW_SHOW);
    SetWindowPos(g_menuWnd, HWND_TOPMOST, g_winPos.x, g_winPos.y, g_winW, g_winH,
                 SWP_SHOWWINDOW);
    // Take foreground so keyboard (search/arrows/Esc) works.
    DWORD fgThread = GetWindowThreadProcessId(GetForegroundWindow(), nullptr);
    DWORD myThread = GetCurrentThreadId();
    bool attached = false;
    if (fgThread && fgThread != myThread)
        attached = AttachThreadInput(myThread, fgThread, TRUE) != FALSE;
    SetForegroundWindow(g_menuWnd);
    SetFocus(g_menuWnd);
    if (attached) AttachThreadInput(myThread, fgThread, FALSE);
    SetTimer(g_menuWnd, 1, 16, nullptr);
    g_dirty = true;
    RenderMenu();
}
static void RelayoutForSearch() {
    int oldH = g_winH;
    LayoutMenu(true);
    if (g_winH != oldH) {
        // backdrop size changed: recapture would flash; keep old backdrop
        // (DrawIslandGlass stretches it) - acceptable while typing.
        SetWindowPos(g_menuWnd, HWND_TOPMOST, g_winPos.x, g_winPos.y,
                     g_winW, g_winH, SWP_NOACTIVATE);
    }
    g_hoverIsland = g_hoverRow = -1;
    g_pillInit = false;
    CloseSub();
    g_dirty = true;
    RenderMenu();
}
static std::vector<std::pair<int,int>> SelectableRows() {
    std::vector<std::pair<int,int>> out;
    for (size_t i = 1; i < g_view.size(); i++)
        for (size_t r = 0; r < g_view[i].size(); r++)
            if (!g_view[i][r].sep && !g_view[i][r].disabled)
                out.push_back({(int)i, (int)r});
    return out;
}
static void SetHoverRow(int island, int row) {
    if (g_hoverIsland == island && g_hoverRow == row) return;
    g_hoverIsland = island; g_hoverRow = row; g_hoverTile = -1;
    g_hoverSince = GetTickCount();
    g_dirty = true;
}
static void HandleKey(WPARAM vk) {
    if (!g_menuOpen) return;
    if ((GetAsyncKeyState(VK_CONTROL) & 0x8000) &&
        (vk == 'V' || vk == 'Z' || vk == 'A')) {
        HideMenuNow();
        DoAction(vk == 'V' ? ACT_PASTE : vk == 'Z' ? ACT_UNDO : ACT_SELECTALL, L"");
        return;
    }
    if (vk == VK_ESCAPE) {
        if (g_subOpen) { CloseSub(); g_subKeyboard = false; g_dirty = true; RenderMenu(); }
        else if (!g_query.empty()) { g_query.clear(); RelayoutForSearch(); }
        else CloseMenu(true);
        return;
    }
    if (vk == VK_BACK) {
        if (!g_query.empty()) { g_query.pop_back(); RelayoutForSearch(); }
        return;
    }
    if (g_subKeyboard && g_subOpen) {
        if (vk == VK_UP || vk == VK_DOWN) {
            int dir = vk == VK_DOWN ? 1 : -1;
            int n = (int)g_subItems.size();
            for (int step = 0; step < n; step++) {
                g_subHover = (g_subHover + dir + n) % n;
                if (!g_subItems[g_subHover].sep && !g_subItems[g_subHover].disabled) break;
            }
            RenderSub();
            return;
        }
        if (vk == VK_LEFT) { CloseSub(); g_subKeyboard = false; g_dirty = true; RenderMenu(); return; }
        if (vk == VK_RETURN && g_subHover >= 0) { ActivateItem(g_subItems[g_subHover]); return; }
    }
    if (vk == VK_UP || vk == VK_DOWN) {
        auto rows = SelectableRows();
        if (rows.empty()) return;
        int idx = -1;
        for (size_t i = 0; i < rows.size(); i++)
            if (rows[i].first == g_hoverIsland && rows[i].second == g_hoverRow) idx = (int)i;
        idx = (idx + (vk == VK_DOWN ? 1 : -1) + (int)rows.size()) % (int)rows.size();
        if (idx < 0) idx += (int)rows.size();
        SetHoverRow(rows[idx].first, rows[idx].second);
        CloseSub();
        RenderMenu();
        return;
    }
    if ((vk == VK_RIGHT || vk == VK_RETURN) &&
        g_hoverIsland > 0 && g_hoverRow >= 0 &&
        g_hoverIsland < (int)g_view.size() &&
        g_hoverRow < (int)g_view[g_hoverIsland].size()) {
        const Item& it = g_view[g_hoverIsland][g_hoverRow];
        if (!it.sub.empty()) {
            OpenSub(g_hoverIsland, g_hoverRow);
            g_subKeyboard = true;
            g_subHover = -1;
            for (size_t i = 0; i < g_subItems.size(); i++)
                if (!g_subItems[i].sep && !g_subItems[i].disabled) { g_subHover = (int)i; break; }
            RenderSub();
        } else if (vk == VK_RETURN) {
            ActivateItem(it);
        }
        return;
    }
}
static void HandleMnemonic(wchar_t ch) {
    if (!g_menuOpen) return;
    ch = (wchar_t)towlower(ch);
    if (g_subOpen) {
        for (auto& it : g_subItems)
            if (!it.sep && !it.disabled && it.mnemonic == ch) {
                ActivateItem(it);
                return;
            }
    }
    for (size_t i = 1; i < g_view.size(); i++)
        for (size_t r = 0; r < g_view[i].size(); r++) {
            const Item& it = g_view[i][r];
            if (it.sep || it.disabled || it.mnemonic != ch) continue;
            if (!it.sub.empty()) {
                SetHoverRow((int)i, (int)r);
                OpenSub((int)i, (int)r);
                g_subKeyboard = true;
                g_subHover = -1;
                for (size_t k = 0; k < g_subItems.size(); k++)
                    if (!g_subItems[k].sep && !g_subItems[k].disabled) {
                        g_subHover = (int)k; break;
                    }
                RenderMenu(); RenderSub();
            } else {
                ActivateItem(it);
            }
            return;
        }
}
#define WM_APP_MNEMONIC (WM_APP + 7)
static LRESULT CALLBACK MenuWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_NCHITTEST: {
        POINT pt{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
        ScreenToClient(hwnd, &pt);
        for (auto& r : g_islandRects)
            if (r.w > 0 && r.Contains((float)pt.x, (float)pt.y)) return HTCLIENT;
        return HTTRANSPARENT;
    }
    case WM_MOUSEMOVE: {
        if (!g_menuOpen) return 0;
        float x = (float)GET_X_LPARAM(lp), y = (float)GET_Y_LPARAM(lp);
        TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
        TrackMouseEvent(&tme);
        int tile = -1;
        for (size_t t = 0; t < g_tileRects.size(); t++)
            if (g_tileRects[t].Contains(x, y)) tile = (int)t;
        if (tile >= 0) {
            if (g_hoverTile != tile) {
                g_hoverTile = tile; g_hoverIsland = g_hoverRow = -1;
                g_pillInit = false; g_dirty = true;
                if (g_subOpen && !g_mouseInSub) g_subCloseAt = GetTickCount() + 200;
                RenderMenu();
            }
            return 0;
        }
        for (size_t i = 1; i < g_rowRects.size(); i++)
            for (size_t r = 0; r < g_rowRects[i].size(); r++)
                if (g_rowRects[i][r].Contains(x, y) && !g_view[i][r].sep) {
                    if (g_hoverIsland != (int)i || g_hoverRow != (int)r) {
                        SetHoverRow((int)i, (int)r);
                        g_subKeyboard = false;
                        RenderMenu();
                    }
                    return 0;
                }
        if (g_hoverRow >= 0 || g_hoverTile >= 0) {
            g_hoverIsland = g_hoverRow = g_hoverTile = -1;
            g_pillInit = false; g_dirty = true;
            RenderMenu();
        }
        return 0;
    }
    case WM_MOUSELEAVE:
        if (g_menuOpen && !g_mouseInSub) {
            g_hoverIsland = g_hoverRow = g_hoverTile = -1;
            g_pillInit = false; g_dirty = true;
            if (g_subOpen) g_subCloseAt = GetTickCount() + 250;
            RenderMenu();
        }
        return 0;
    case WM_LBUTTONDOWN:
        g_pressed = true; g_dirty = true; RenderMenu();
        return 0;
    case WM_LBUTTONUP: {
        g_pressed = false;
        if (!g_menuOpen) return 0;
        if (g_hoverTile >= 0 && g_hoverTile < (int)g_model.tiles.size()) {
            ActivateItem(g_model.tiles[g_hoverTile]);
            return 0;
        }
        if (g_hoverIsland > 0 && g_hoverRow >= 0) {
            const Item& it = g_view[g_hoverIsland][g_hoverRow];
            if (!it.sub.empty()) {
                if (g_subOpen && g_subForIsland == g_hoverIsland &&
                    g_subForRow == g_hoverRow) CloseSub();
                else OpenSub(g_hoverIsland, g_hoverRow);
                RenderMenu();
            }
            else ActivateItem(it);
        }
        return 0;
    }
    case WM_RBUTTONDOWN: case WM_RBUTTONUP:
        return 0;  // right-click on the menu itself: ignore
    case WM_KEYDOWN:
        HandleKey(wp);
        return 0;
    case WM_CHAR:
        if (g_menuOpen && wp >= 32 && wp != 127) {
            if (g_cfg.search) {
                g_query.push_back((wchar_t)wp);
                RelayoutForSearch();
            } else if (iswalpha((wchar_t)wp)) {
                HandleMnemonic((wchar_t)wp);
            }
        }
        return 0;
    case WM_SYSKEYDOWN:
        if (g_menuOpen && wp >= 'A' && wp <= 'Z') HandleMnemonic((wchar_t)wp);
        return 0;
    case WM_SYSCHAR:
        return 0;  // no beep for Alt+letter
    case WM_ACTIVATE:
        if (LOWORD(wp) == WA_INACTIVE && g_menuOpen)
            CloseMenu(true);
        return 0;
    case WM_TIMER: {
        DWORD now = GetTickCount();
        if (g_closing) {
            RenderMenu();
            if (now - g_closeTick > 150) HideMenuNow();
            return 0;
        }
        if (!g_menuOpen) return 0;
        bool need = g_dirty;
        if (g_cfg.animation && now - g_openTick < (DWORD)(AnimDur() + 300)) need = true;
        if (g_subOpen && g_cfg.animation &&
            now - g_subOpenTick < (DWORD)(AnimDur() * 0.8f + 60)) RenderSub();
        // caret blink
        if (g_cfg.search && now - g_caretTick > 530) {
            g_caretTick = now; g_caretOn = !g_caretOn; need = true;
        }
        // hover pill slide
        if (g_hoverIsland > 0 && g_hoverRow >= 0 &&
            g_hoverIsland < (int)g_rowRects.size() &&
            g_hoverRow < (int)g_rowRects[g_hoverIsland].size()) {
            RF target = g_rowRects[g_hoverIsland][g_hoverRow];
            if (!g_pillInit) { g_pill = target; g_pillInit = true; need = true; }
            else {
                float k = 0.38f;
                g_pill.x += (target.x - g_pill.x) * k;
                g_pill.y += (target.y - g_pill.y) * k;
                g_pill.w += (target.w - g_pill.w) * k;
                g_pill.h += (target.h - g_pill.h) * k;
                if (fabsf(target.y - g_pill.y) > 0.4f) need = true;
            }
        }
        // submenu hover-intent open / grace close
        if (g_hoverIsland > 0 && g_hoverRow >= 0 &&
            g_hoverIsland < (int)g_view.size() &&
            g_hoverRow < (int)g_view[g_hoverIsland].size() &&
            !g_view[g_hoverIsland][g_hoverRow].sub.empty() &&
            !(g_subOpen && g_subForIsland == g_hoverIsland && g_subForRow == g_hoverRow) &&
            now - g_hoverSince > 130) {
            OpenSub(g_hoverIsland, g_hoverRow);
            need = true;
        }
        if (g_subOpen && g_subCloseAt && now >= g_subCloseAt && !g_mouseInSub &&
            !(g_hoverIsland == g_subForIsland && g_hoverRow == g_subForRow)) {
            CloseSub();
            g_subCloseAt = 0;
            need = true;
        }
        if (need) { RenderMenu(); g_dirty = false; }
        return 0;
    }
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}
static LRESULT CALLBACK SubWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_NCHITTEST: {
        POINT pt{GET_X_LPARAM(lp), GET_Y_LPARAM(lp)};
        ScreenToClient(hwnd, &pt);
        return g_subIsland.Contains((float)pt.x, (float)pt.y)
            ? HTCLIENT : HTTRANSPARENT;
    }
    case WM_MOUSEMOVE: {
        g_mouseInSub = true;
        g_subCloseAt = 0;
        TRACKMOUSEEVENT tme{sizeof(tme), TME_LEAVE, hwnd, 0};
        TrackMouseEvent(&tme);
        float x = (float)GET_X_LPARAM(lp), y = (float)GET_Y_LPARAM(lp);
        for (size_t i = 0; i < g_subRowRects.size(); i++)
            if (g_subRowRects[i].Contains(x, y) && !g_subItems[i].sep) {
                if (g_subHover != (int)i) { g_subHover = (int)i; RenderSub(); }
                break;
            }
        return 0;
    }
    case WM_MOUSELEAVE:
        g_mouseInSub = false;
        if (g_subOpen) g_subCloseAt = GetTickCount() + 300;
        return 0;
    case WM_LBUTTONUP:
        if (g_subOpen && g_subHover >= 0 && g_subHover < (int)g_subItems.size())
            ActivateItem(g_subItems[g_subHover]);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

// ----------------------------------------------------------------- hooks ---
static HHOOK g_mouseHook = nullptr, g_keyHook = nullptr;
static bool PointInMenu(POINT pt) {
    if (!g_menuOpen && !g_closing) return false;
    for (auto& r : g_islandRects) {
        if (r.w <= 0) continue;
        RF screen{g_winPos.x + r.x, g_winPos.y + r.y, r.w, r.h};
        if (screen.Contains((float)pt.x, (float)pt.y)) return true;
    }
    if (g_subOpen) {
        RF screen{g_subPos.x + g_subIsland.x, g_subPos.y + g_subIsland.y,
                  g_subIsland.w, g_subIsland.h};
        if (screen.Contains((float)pt.x, (float)pt.y)) return true;
    }
    return false;
}
static LRESULT CALLBACK MouseHookProc(int code, WPARAM wp, LPARAM lp) {
    if (code == HC_ACTION) {
        auto* ms = (MSLLHOOKSTRUCT*)lp;
        bool injected = (ms->flags & LLMHF_INJECTED) != 0;
        if (!injected && g_cfg.enabled) {
            if (wp == WM_RBUTTONUP) {
                // Decide synchronously (cached hit-test): empty desktop ->
                // swallow and show PIP MENU; icon/unknown -> pass through so
                // the original Windows icon menu appears untouched.
                if (!PointInMenu(ms->pt) && IsDesktopPoint(ms->pt) &&
                    DesktopHitTest(ms->pt) == 1) {
                    PostMessageW(g_mainWnd, WM_APP_DESKTOP_RCLICK,
                                 (WPARAM)ms->pt.x, (LPARAM)ms->pt.y);
                    return 1;
                }
                if (g_menuOpen && !PointInMenu(ms->pt))
                    PostMessageW(g_mainWnd, WM_APP_CLOSE_MENU, 0, 0);
            } else if ((wp == WM_LBUTTONDOWN || wp == WM_MBUTTONDOWN) &&
                       g_menuOpen && !PointInMenu(ms->pt)) {
                PostMessageW(g_mainWnd, WM_APP_CLOSE_MENU, 0, 0);
                // pass the click through to whatever was clicked
            }
        }
    }
    return CallNextHookEx(g_mouseHook, code, wp, lp);
}
static bool IsNavKey(WPARAM vk) {
    return vk == VK_ESCAPE || vk == VK_UP || vk == VK_DOWN || vk == VK_LEFT ||
           vk == VK_RIGHT || vk == VK_RETURN || vk == VK_BACK;
}
static LRESULT CALLBACK KeyHookProc(int code, WPARAM wp, LPARAM lp) {
    if (code == HC_ACTION && g_menuOpen &&
        (wp == WM_KEYDOWN || wp == WM_SYSKEYDOWN)) {
        auto* kb = (KBDLLHOOKSTRUCT*)lp;
        bool injected = (kb->flags & LLKHF_INJECTED) != 0;
        bool ctrlAlt = (GetAsyncKeyState(VK_CONTROL) & 0x8000) &&
                       (GetAsyncKeyState(VK_MENU) & 0x8000);
        if (!injected && !ctrlAlt) {
            if ((GetAsyncKeyState(VK_MENU) & 0x8000) &&
                kb->vkCode >= 'A' && kb->vkCode <= 'Z') {
                PostMessageW(g_mainWnd, WM_APP_MNEMONIC, kb->vkCode, 0);
                return 1;
            }
            if (IsNavKey(kb->vkCode)) {
                PostMessageW(g_mainWnd, WM_APP_NAVKEY, kb->vkCode, 0);
                return 1;
            }
            // If the menu could not take focus, still route typing to search.
            if (g_cfg.search && GetForegroundWindow() != g_menuWnd &&
                !(GetAsyncKeyState(VK_CONTROL) & 0x8000)) {
                BYTE state[256] = {};
                GetKeyboardState(state);
                wchar_t buf[4] = {};
                HKL layout = GetKeyboardLayout(GetWindowThreadProcessId(
                    GetForegroundWindow(), nullptr));
                int n = ToUnicodeEx(kb->vkCode, kb->scanCode, state, buf, 4, 0, layout);
                if (n == 1 && buf[0] >= 32) {
                    PostMessageW(g_mainWnd, WM_APP_TYPECHAR, buf[0], 0);
                    return 1;
                }
            }
        }
    }
    return CallNextHookEx(g_keyHook, code, wp, lp);
}

// ------------------------------------------------------------------ tray ---
static NOTIFYICONDATAW g_tray{};
static void TrayUpdate() {
    wcscpy_s(g_tray.szTip, g_cfg.enabled
        ? L"PIP MENU - right-click your desktop (Ctrl+Alt+M to pause)"
        : L"PIP MENU - paused (Ctrl+Alt+M to resume)");
    Shell_NotifyIconW(NIM_MODIFY, &g_tray);
}
static void TrayAdd(HWND hwnd, HINSTANCE inst) {
    g_tray.cbSize = sizeof(g_tray);
    g_tray.hWnd = hwnd;
    g_tray.uID = 1;
    g_tray.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    g_tray.uCallbackMessage = WM_APP_TRAY;
    g_tray.hIcon = LoadIconW(inst, MAKEINTRESOURCEW(1));
    if (!g_tray.hIcon) g_tray.hIcon = LoadIconW(nullptr, IDI_APPLICATION);
    wcscpy_s(g_tray.szTip, L"PIP MENU");
    Shell_NotifyIconW(NIM_ADD, &g_tray);
    TrayUpdate();
    if (!IniGetInt(L"PipMenu", L"WelcomeShown", 0)) {
        IniSetInt(L"PipMenu", L"WelcomeShown", 1);
        g_tray.uFlags |= NIF_INFO;
        wcscpy_s(g_tray.szInfoTitle, L"PIP MENU is running");
        wcscpy_s(g_tray.szInfo,
            L"Right-click an empty area of your desktop to see the new menu. "
            L"Right-click a desktop icon for the original Windows menu. "
            L"Ctrl+Alt+M pauses PIP MENU; exit from this tray icon.");
        g_tray.dwInfoFlags = NIIF_INFO;
        Shell_NotifyIconW(NIM_MODIFY, &g_tray);
        g_tray.uFlags &= ~NIF_INFO;
    }
}
enum { ID_TRAY_SETTINGS = 1001, ID_TRAY_ENABLE, ID_TRAY_STARTUP, ID_TRAY_EXIT };
static void TrayMenu(HWND hwnd) {
    HMENU menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, ID_TRAY_SETTINGS, L"PIP MENU settings...");
    AppendMenuW(menu, MF_STRING | (g_cfg.enabled ? MF_CHECKED : 0),
                ID_TRAY_ENABLE, L"Enabled (Ctrl+Alt+M)");
    AppendMenuW(menu, MF_STRING | (StartWithWindows() ? MF_CHECKED : 0),
                ID_TRAY_STARTUP, L"Start with Windows");
    AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(menu, MF_STRING, ID_TRAY_EXIT, L"Exit PIP MENU");
    POINT pt; GetCursorPos(&pt);
    SetForegroundWindow(hwnd);
    int cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON,
                             pt.x, pt.y, 0, hwnd, nullptr);
    DestroyMenu(menu);
    switch (cmd) {
    case ID_TRAY_SETTINGS: OpenSettings(); break;
    case ID_TRAY_ENABLE:
        g_cfg.enabled = !g_cfg.enabled;
        if (!g_cfg.enabled) HideMenuNow();
        SaveConfig(); TrayUpdate();
        break;
    case ID_TRAY_STARTUP: SetStartWithWindows(!StartWithWindows()); break;
    case ID_TRAY_EXIT: PostMessageW(hwnd, WM_CLOSE, 0, 0); break;
    }
}

// -------------------------------------------------------------- settings ---
static HWND g_settingsWnd = nullptr;
static std::vector<Config::Shortcut> g_editShortcuts;
enum {
    IDC_ENABLED = 2001, IDC_SEARCH, IDC_ANIM, IDC_BLUR, IDC_STARTUP,
    IDC_OPACITY, IDC_OPACITY_VAL, IDC_SPEED, IDC_ACCENT, IDC_DENSITY,
    IDC_VIS_BASE = 2100,  // + index into kVisItems
    IDC_SC_LIST = 2201, IDC_SC_NAME, IDC_SC_PATH, IDC_SC_ADD, IDC_SC_REMOVE,
    IDC_SC_BROWSE, IDC_SAVE, IDC_CANCEL
};
static HFONT g_uiFont = nullptr, g_uiFontBold = nullptr;
static HWND AddControl(HWND parent, const wchar_t* cls, const wchar_t* text,
                       DWORD style, int x, int y, int w, int h, int id) {
    HWND c = CreateWindowExW(0, cls, text, WS_CHILD | WS_VISIBLE | style,
                             x, y, w, h, parent, (HMENU)(INT_PTR)id,
                             GetModuleHandleW(nullptr), nullptr);
    SendMessageW(c, WM_SETFONT, (WPARAM)g_uiFont, TRUE);
    return c;
}
static std::wstring GetEditText(HWND parent, int id) {
    wchar_t buf[1024] = {};
    GetDlgItemTextW(parent, id, buf, 1024);
    return buf;
}
static void RefreshShortcutList(HWND hwnd) {
    HWND list = GetDlgItem(hwnd, IDC_SC_LIST);
    SendMessageW(list, LB_RESETCONTENT, 0, 0);
    for (auto& s : g_editShortcuts)
        SendMessageW(list, LB_ADDSTRING, 0,
                     (LPARAM)(s.name + L"  ->  " + s.path).c_str());
}
static LRESULT CALLBACK SettingsWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_COMMAND: {
        int id = LOWORD(wp);
        if (id == IDC_SAVE) {
            g_cfg.enabled = IsDlgButtonChecked(hwnd, IDC_ENABLED) == BST_CHECKED;
            g_cfg.search = IsDlgButtonChecked(hwnd, IDC_SEARCH) == BST_CHECKED;
            g_cfg.animation = IsDlgButtonChecked(hwnd, IDC_ANIM) == BST_CHECKED;
            g_cfg.blur = IsDlgButtonChecked(hwnd, IDC_BLUR) == BST_CHECKED;
            g_cfg.opacity = (int)SendDlgItemMessageW(hwnd, IDC_OPACITY, TBM_GETPOS, 0, 0);
            g_cfg.animSpeed = (int)SendDlgItemMessageW(hwnd, IDC_SPEED, CB_GETCURSEL, 0, 0);
            g_cfg.accent = (int)SendDlgItemMessageW(hwnd, IDC_ACCENT, CB_GETCURSEL, 0, 0);
            g_cfg.density = (int)SendDlgItemMessageW(hwnd, IDC_DENSITY, CB_GETCURSEL, 0, 0);
            if (g_cfg.density < 0) g_cfg.density = 0;
            if (g_cfg.animSpeed < 0) g_cfg.animSpeed = 1;
            if (g_cfg.accent < 0) g_cfg.accent = 0;
            for (size_t i = 0; i < sizeof(kVisItems) / sizeof(kVisItems[0]); i++)
                g_cfg.hide[kVisItems[i].key] =
                    IsDlgButtonChecked(hwnd, IDC_VIS_BASE + (int)i) != BST_CHECKED;
            g_cfg.shortcuts = g_editShortcuts;
            SetStartWithWindows(IsDlgButtonChecked(hwnd, IDC_STARTUP) == BST_CHECKED);
            SaveConfig();
            TrayUpdate();
            if (!g_cfg.enabled) HideMenuNow();
            DestroyWindow(hwnd);
            return 0;
        }
        if (id == IDC_CANCEL) { DestroyWindow(hwnd); return 0; }
        if (id == IDC_SC_ADD) {
            std::wstring name = GetEditText(hwnd, IDC_SC_NAME);
            std::wstring path = GetEditText(hwnd, IDC_SC_PATH);
            if (name.empty() || path.empty()) {
                MessageBoxW(hwnd, L"Type a name and a path (app, folder or web address) first.",
                            L"PIP MENU", MB_ICONINFORMATION | MB_OK);
                return 0;
            }
            if (g_editShortcuts.size() >= 10) {
                MessageBoxW(hwnd, L"Up to 10 shortcuts fit in the menu. Remove one first.",
                            L"PIP MENU", MB_ICONINFORMATION | MB_OK);
                return 0;
            }
            g_editShortcuts.push_back({name, path});
            SetDlgItemTextW(hwnd, IDC_SC_NAME, L"");
            SetDlgItemTextW(hwnd, IDC_SC_PATH, L"");
            RefreshShortcutList(hwnd);
            return 0;
        }
        if (id == IDC_SC_REMOVE) {
            LRESULT sel = SendDlgItemMessageW(hwnd, IDC_SC_LIST, LB_GETCURSEL, 0, 0);
            if (sel >= 0 && sel < (LRESULT)g_editShortcuts.size()) {
                g_editShortcuts.erase(g_editShortcuts.begin() + sel);
                RefreshShortcutList(hwnd);
            }
            return 0;
        }
        if (id == IDC_SC_BROWSE) {
            wchar_t file[MAX_PATH] = {};
            OPENFILENAMEW ofn{}; ofn.lStructSize = sizeof(ofn);
            ofn.hwndOwner = hwnd;
            ofn.lpstrFilter = L"Programs and files\0*.exe;*.lnk;*.*\0All files\0*.*\0";
            ofn.lpstrFile = file; ofn.nMaxFile = MAX_PATH;
            ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST;
            if (GetOpenFileNameW(&ofn)) {
                SetDlgItemTextW(hwnd, IDC_SC_PATH, file);
                if (GetEditText(hwnd, IDC_SC_NAME).empty()) {
                    std::wstring p = file;
                    size_t slash = p.find_last_of(L"\\/");
                    std::wstring base = slash == std::wstring::npos ? p : p.substr(slash + 1);
                    size_t dot = base.find_last_of(L'.');
                    if (dot != std::wstring::npos) base = base.substr(0, dot);
                    SetDlgItemTextW(hwnd, IDC_SC_NAME, base.c_str());
                }
            }
            return 0;
        }
        return 0;
    }
    case WM_HSCROLL: {
        if ((HWND)lp == GetDlgItem(hwnd, IDC_OPACITY)) {
            int v = (int)SendMessageW((HWND)lp, TBM_GETPOS, 0, 0);
            wchar_t buf[32]; swprintf(buf, 32, L"%d%%", v);
            SetDlgItemTextW(hwnd, IDC_OPACITY_VAL, buf);
        }
        return 0;
    }
    case WM_CTLCOLORSTATIC: {
        HDC dc = (HDC)wp;
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, RGB(22, 28, 40));
        static HBRUSH bg = CreateSolidBrush(RGB(243, 246, 251));
        return (LRESULT)bg;
    }
    case WM_DESTROY:
        g_settingsWnd = nullptr;
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}
static void OpenSettings() {
    if (g_settingsWnd) {
        ShowWindow(g_settingsWnd, SW_SHOW);
        SetForegroundWindow(g_settingsWnd);
        return;
    }
    g_editShortcuts = g_cfg.shortcuts;
    if (!g_uiFont) {
        g_uiFont = CreateFontW(-15, 0, 0, 0, FW_NORMAL, 0, 0, 0, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH, L"Segoe UI");
        g_uiFontBold = CreateFontW(-19, 0, 0, 0, FW_SEMIBOLD, 0, 0, 0, DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY,
            DEFAULT_PITCH, L"Segoe UI");
    }
    const int W = 600, H = 760;
    RECT work{}; SystemParametersInfoW(SPI_GETWORKAREA, 0, &work, 0);
    int x = work.left + ((work.right - work.left) - W) / 2;
    int y = (int)work.top + std::max(0, (int)((work.bottom - work.top) - H) / 2);
    g_settingsWnd = CreateWindowExW(WS_EX_TOPMOST, L"PipMenuSettings",
        L"PIP MENU settings",
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
        x, y, W, H, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    if (!g_settingsWnd) { Log(L"Settings window creation failed"); return; }
    HWND h = g_settingsWnd;
    // Win11 acrylic + rounded corners where available (harmless elsewhere)
    int backdrop = 3, corner = 2;
    DwmSetWindowAttribute(h, 38 /*DWMWA_SYSTEMBACKDROP_TYPE*/, &backdrop, sizeof(backdrop));
    DwmSetWindowAttribute(h, 33 /*DWMWA_WINDOW_CORNER_PREFERENCE*/, &corner, sizeof(corner));
    HWND title = AddControl(h, L"STATIC", L"PIP MENU settings", 0, 24, 16, 400, 26, -1);
    SendMessageW(title, WM_SETFONT, (WPARAM)g_uiFontBold, TRUE);
    AddControl(h, L"STATIC",
        L"Right-click empty desktop for the menu. Ctrl+Alt+M pauses/resumes.",
        0, 24, 44, 540, 20, -1);
    auto check = [&](const wchar_t* text, int cx, int cy, int id, bool on) {
        HWND c = AddControl(h, L"BUTTON", text, BS_AUTOCHECKBOX, cx, cy, 250, 22, id);
        SendMessageW(c, BM_SETCHECK, on ? BST_CHECKED : BST_UNCHECKED, 0);
    };
    check(L"Enabled", 24, 76, IDC_ENABLED, g_cfg.enabled);
    check(L"Search box in menu", 300, 76, IDC_SEARCH, g_cfg.search);
    check(L"Animation", 24, 102, IDC_ANIM, g_cfg.animation);
    check(L"Glass blur (backdrop)", 300, 102, IDC_BLUR, g_cfg.blur);
    check(L"Start with Windows", 24, 128, IDC_STARTUP, StartWithWindows());
    AddControl(h, L"STATIC", L"Menu density", 0, 300, 128, 110, 20, -1);
    HWND density = AddControl(h, L"COMBOBOX", L"", CBS_DROPDOWNLIST, 414, 124, 160, 80, IDC_DENSITY);
    SendMessageW(density, CB_ADDSTRING, 0, (LPARAM)L"Comfortable");
    SendMessageW(density, CB_ADDSTRING, 0, (LPARAM)L"Compact");
    SendMessageW(density, CB_SETCURSEL, g_cfg.density, 0);
    AddControl(h, L"STATIC", L"Glass opacity", 0, 24, 162, 110, 20, -1);
    HWND slider = AddControl(h, TRACKBAR_CLASSW, L"", TBS_HORZ | TBS_NOTICKS,
                             140, 158, 300, 26, IDC_OPACITY);
    SendMessageW(slider, TBM_SETRANGE, TRUE, MAKELPARAM(40, 100));
    SendMessageW(slider, TBM_SETPOS, TRUE, g_cfg.opacity);
    wchar_t obuf[32]; swprintf(obuf, 32, L"%d%%", g_cfg.opacity);
    AddControl(h, L"STATIC", obuf, 0, 452, 162, 60, 20, IDC_OPACITY_VAL);
    AddControl(h, L"STATIC", L"Animation speed", 0, 24, 194, 130, 20, -1);
    HWND speed = AddControl(h, L"COMBOBOX", L"", CBS_DROPDOWNLIST, 160, 190, 150, 120, IDC_SPEED);
    for (auto* s : {L"Slow", L"Normal", L"Fast"})
        SendMessageW(speed, CB_ADDSTRING, 0, (LPARAM)s);
    SendMessageW(speed, CB_SETCURSEL, g_cfg.animSpeed, 0);
    AddControl(h, L"STATIC", L"Accent colour", 0, 330, 194, 110, 20, -1);
    HWND accent = AddControl(h, L"COMBOBOX", L"", CBS_DROPDOWNLIST, 444, 190, 130, 160, IDC_ACCENT);
    for (auto* s : kAccentNames)
        SendMessageW(accent, CB_ADDSTRING, 0, (LPARAM)s);
    SendMessageW(accent, CB_SETCURSEL, g_cfg.accent, 0);

    HWND grp = AddControl(h, L"BUTTON", L"Menu items (uncheck to hide)",
                          BS_GROUPBOX, 16, 228, 560, 252, -1);
    SendMessageW(grp, WM_SETFONT, (WPARAM)g_uiFont, TRUE);
    int nVis = sizeof(kVisItems) / sizeof(kVisItems[0]);
    for (int i = 0; i < nVis; i++) {
        int col = i % 2, row = i / 2;
        check(kVisItems[i].label, 36 + col * 280, 252 + row * 25,
              IDC_VIS_BASE + i, ItemVisible(kVisItems[i].key));
    }
    HWND grp2 = AddControl(h, L"BUTTON", L"My shortcuts (shown in their own island)",
                           BS_GROUPBOX, 16, 492, 560, 176, -1);
    SendMessageW(grp2, WM_SETFONT, (WPARAM)g_uiFont, TRUE);
    AddControl(h, L"LISTBOX", L"", WS_BORDER | WS_VSCROLL | LBS_NOTIFY,
               32, 516, 528, 62, IDC_SC_LIST);
    AddControl(h, L"STATIC", L"Name", 0, 32, 588, 44, 20, -1);
    AddControl(h, L"EDIT", L"", WS_BORDER | ES_AUTOHSCROLL, 78, 585, 150, 24, IDC_SC_NAME);
    AddControl(h, L"STATIC", L"Path / URL", 0, 238, 588, 72, 20, -1);
    AddControl(h, L"EDIT", L"", WS_BORDER | ES_AUTOHSCROLL, 312, 585, 248, 24, IDC_SC_PATH);
    AddControl(h, L"BUTTON", L"Browse...", BS_PUSHBUTTON, 32, 620, 100, 28, IDC_SC_BROWSE);
    AddControl(h, L"BUTTON", L"Add shortcut", BS_PUSHBUTTON, 142, 620, 130, 28, IDC_SC_ADD);
    AddControl(h, L"BUTTON", L"Remove selected", BS_PUSHBUTTON, 282, 620, 150, 28, IDC_SC_REMOVE);
    RefreshShortcutList(h);
    AddControl(h, L"BUTTON", L"Save && close", BS_DEFPUSHBUTTON, 356, 684, 130, 34, IDC_SAVE);
    AddControl(h, L"BUTTON", L"Cancel", BS_PUSHBUTTON, 496, 684, 80, 34, IDC_CANCEL);
    ShowWindow(h, SW_SHOW);
    SetForegroundWindow(h);
}

// ------------------------------------------------------------------ main ---
static LRESULT CALLBACK MainWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    switch (msg) {
    case WM_APP_DESKTOP_RCLICK: {
        POINT pt{(LONG)wp, (LONG)lp};
        ShowMenuAt(pt);  // hook already verified empty desktop
        return 0;
    }
    case WM_APP_CLOSE_MENU:
        CloseMenu(true);
        return 0;
    case WM_APP_OPEN_SETTINGS:
        OpenSettings();
        return 0;
    case WM_APP_NAVKEY:
        HandleKey(wp);
        return 0;
    case WM_APP_MNEMONIC:
        HandleMnemonic((wchar_t)wp);
        return 0;
    case WM_APP_TYPECHAR:
        if (g_menuOpen && g_cfg.search && wp >= 32) {
            g_query.push_back((wchar_t)wp);
            RelayoutForSearch();
        }
        return 0;
    case WM_APP_TRAY:
        if (lp == WM_RBUTTONUP || lp == WM_CONTEXTMENU) TrayMenu(hwnd);
        else if (lp == WM_LBUTTONDBLCLK) OpenSettings();
        return 0;
    case WM_HOTKEY:
        if (wp == 1) {  // Ctrl+Alt+M
            g_cfg.enabled = !g_cfg.enabled;
            if (!g_cfg.enabled) HideMenuNow();
            SaveConfig();
            TrayUpdate();
        }
        return 0;
    case WM_CLOSE:
        DestroyWindow(hwnd);
        return 0;
    case WM_DESTROY:
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}
int WINAPI wWinMain(HINSTANCE inst, HINSTANCE, LPWSTR cmdLine, int) {
    // Per-monitor DPI awareness (before any window)
    HMODULE user32 = GetModuleHandleW(L"user32.dll");
    auto setDpi = reinterpret_cast<BOOL(WINAPI*)(HANDLE)>(
        reinterpret_cast<void*>(GetProcAddress(user32, "SetProcessDpiAwarenessContext")));
    if (setDpi) setDpi((HANDLE)-4 /*PER_MONITOR_AWARE_V2*/);

    bool wantExit = cmdLine && wcsstr(cmdLine, L"--exit");
    bool wantSettings = cmdLine && wcsstr(cmdLine, L"--settings");
    HANDLE mutex = CreateMutexW(nullptr, TRUE, L"PIP_MENU_SINGLE_INSTANCE");
    if (GetLastError() == ERROR_ALREADY_EXISTS) {
        HWND existing = FindWindowW(L"PipMenuMain", nullptr);
        if (existing) {
            if (wantExit) PostMessageW(existing, WM_CLOSE, 0, 0);
            else PostMessageW(existing, WM_APP_OPEN_SETTINGS, 0, 0);
        }
        return 0;
    }
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    ULONG_PTR gdipToken = 0;
    GdiplusStartupInput gdipIn;
    if (GdiplusStartup(&gdipToken, &gdipIn, nullptr) != Ok) {
        MessageBoxW(nullptr, L"PIP MENU could not start (graphics initialisation failed).",
                    L"PIP MENU", MB_ICONERROR | MB_OK);
        return 1;
    }
    LoadConfig();
    Log(L"PIP MENU starting");

    WNDCLASSW wc{};
    wc.hInstance = inst;
    wc.lpfnWndProc = MainWndProc;
    wc.lpszClassName = L"PipMenuMain";
    RegisterClassW(&wc);
    wc.lpfnWndProc = MenuWndProc;
    wc.lpszClassName = L"PipMenuMenu";
    wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    RegisterClassW(&wc);
    wc.lpfnWndProc = SubWndProc;
    wc.lpszClassName = L"PipMenuSub";
    RegisterClassW(&wc);
    wc.lpfnWndProc = SettingsWndProc;
    wc.lpszClassName = L"PipMenuSettings";
    wc.hbrBackground = CreateSolidBrush(RGB(243, 246, 251));
    wc.hIcon = LoadIconW(inst, MAKEINTRESOURCEW(1));
    RegisterClassW(&wc);

    g_mainWnd = CreateWindowExW(WS_EX_TOOLWINDOW, L"PipMenuMain", L"PIP MENU",
        WS_POPUP, 0, 0, 0, 0, nullptr, nullptr, inst, nullptr);
    g_menuWnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
        L"PipMenuMenu", L"", WS_POPUP, 0, 0, 10, 10, nullptr, nullptr, inst, nullptr);
    g_subWnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"PipMenuSub", L"", WS_POPUP, 0, 0, 10, 10, nullptr, nullptr, inst, nullptr);
    if (!g_mainWnd || !g_menuWnd || !g_subWnd) {
        Log(L"Window creation failed");
        MessageBoxW(nullptr, L"PIP MENU could not create its windows. See log.txt in %LOCALAPPDATA%\\PIP MENU.",
                    L"PIP MENU", MB_ICONERROR | MB_OK);
        return 1;
    }
    INITCOMMONCONTROLSEX icc{sizeof(icc), ICC_BAR_CLASSES};
    InitCommonControlsEx(&icc);

    g_mouseHook = SetWindowsHookExW(WH_MOUSE_LL, MouseHookProc, inst, 0);
    g_keyHook = SetWindowsHookExW(WH_KEYBOARD_LL, KeyHookProc, inst, 0);
    if (!g_mouseHook || !g_keyHook) {
        Log(L"Hook installation failed");
        MessageBoxW(nullptr,
            L"PIP MENU could not install its mouse/keyboard hooks, so it cannot "
            L"replace the desktop menu. It will now exit.",
            L"PIP MENU", MB_ICONERROR | MB_OK);
        return 1;
    }
    if (!RegisterHotKey(g_mainWnd, 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'M'))
        Log(L"Ctrl+Alt+M hotkey registration failed (another app may use it)");
    PrepareHitTest();  // warm the hit-test cache for the hook
    TrayAdd(g_mainWnd, inst);
    if (wantSettings) OpenSettings();

    MSG msg;
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    // Clean shutdown: nothing left hooked or changed.
    HideMenuNow();
    ResetHitCache();
    if (g_mouseHook) UnhookWindowsHookEx(g_mouseHook);
    if (g_keyHook) UnhookWindowsHookEx(g_keyHook);
    UnregisterHotKey(g_mainWnd, 1);
    Shell_NotifyIconW(NIM_DELETE, &g_tray);
    for (auto& kv : g_shadowCache) delete kv.second;
    Log(L"PIP MENU exiting cleanly");
    GdiplusShutdown(gdipToken);
    CoUninitialize();
    if (mutex) CloseHandle(mutex);
    return 0;
}
