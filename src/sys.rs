//! 系统层：启动/切前台/扫描应用/持久化

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use windows::core::{w, BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, MessageBoxW,
    SetForegroundWindow, ShowWindow, SwitchToThisWindow, IDYES, MB_ICONINFORMATION, MB_ICONQUESTION,
    MB_OK, MB_YESNO, SW_RESTORE, SW_SHOWNORMAL,
};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn app_dir() -> PathBuf {
    // 便携优先：数据放在 exe 同级 data 目录；不可写时退回 %LOCALAPPDATA%\PecoDesk
    let portable = exe_dir().join("data");
    if std::fs::create_dir_all(&portable).is_ok() {
        let probe = portable.join(".w");
        if std::fs::write(&probe, b"1").is_ok() {
            let _ = std::fs::remove_file(&probe);
            return portable;
        }
    }
    let base = std::env::var("LOCALAPPDATA")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ".".into());
    let p = Path::new(&base).join("PecoDesk");
    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|x| x.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn launch(path: &str) {
    let op = wide("open");
    let file = wide(path);
    unsafe {
        ShellExecuteW(None, PCWSTR(op.as_ptr()), PCWSTR(file.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

pub fn open_folder(path: &str) {
    let _ = std::fs::create_dir_all(path);
    launch(path);
}

struct FindCtx {
    want: String,
    found: HWND,
}

pub fn find_window_for(exe: &str) -> Option<HWND> {
    let name = Path::new(exe).file_name().and_then(OsStr::to_str).unwrap_or("").to_lowercase();
    if name.is_empty() {
        return None;
    }
    let mut ctx = FindCtx { want: name, found: HWND(std::ptr::null_mut()) };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut ctx as *mut FindCtx as isize));
    }
    if ctx.found.0.is_null() {
        None
    } else {
        Some(ctx.found)
    }
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut FindCtx);
    if !ctx.found.0.is_null() {
        return BOOL(0);
    }
    if !IsWindowVisible(hwnd).as_bool() || GetWindowTextLengthW(hwnd) == 0 {
        return BOOL(1);
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return BOOL(1);
    }
    let Ok(proc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return BOOL(1);
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(proc, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
    let _ = CloseHandle(proc);
    if !ok {
        return BOOL(1);
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    let fname = Path::new(&full)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_lowercase();
    if fname == ctx.want {
        ctx.found = hwnd;
        return BOOL(0);
    }
    BOOL(1)
}

pub fn focus_window(hwnd: HWND) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_RESTORE);
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }
        SwitchToThisWindow(hwnd, true);
    }
}

pub fn activate(exe: &str) {
    match find_window_for(exe) {
        Some(h) => focus_window(h),
        None => launch(exe),
    }
}

pub fn is_running(exe: &str) -> bool {
    find_window_for(exe).is_some()
}

/// 开始菜单 + 桌面快捷方式
pub fn scan_apps() -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(p) = std::env::var("APPDATA") {
        roots.push(Path::new(&p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Ok(p) = std::env::var("ProgramData") {
        roots.push(Path::new(&p).join("Microsoft\\Windows\\Start Menu\\Programs"));
    }
    if let Ok(p) = std::env::var("USERPROFILE") {
        roots.push(Path::new(&p).join("Desktop"));
    }
    roots.push(PathBuf::from("C:\\Users\\Public\\Desktop"));

    for r in roots {
        walk(&r, 0, &mut out);
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<(String, String)>) {
    if depth > 4 || out.len() > 400 {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, depth + 1, out);
        } else if p.extension().and_then(OsStr::to_str).map(|s| s.eq_ignore_ascii_case("lnk")) == Some(true) {
            let name = p.file_stem().and_then(OsStr::to_str).unwrap_or("").to_string();
            if name.is_empty() || name.to_lowercase().contains("uninstall") || name.to_lowercase().contains("卸载") {
                continue;
            }
            out.push((name, p.display().to_string()));
        }
    }
}

// ---------- 持久化 ----------

pub fn load_todo() -> Vec<(bool, String)> {
    let p = app_dir().join("todo.txt");
    if let Ok(s) = std::fs::read_to_string(&p) {
        let mut v = Vec::new();
        for line in s.lines() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let (done, text) = if let Some(rest) = line.strip_prefix("[x]") {
                (true, rest.trim())
            } else if let Some(rest) = line.strip_prefix("[ ]") {
                (false, rest.trim())
            } else {
                (false, line)
            };
            v.push((done, text.to_string()));
        }
        if !v.is_empty() {
            return v;
        }
    }
    vec![
        (false, "整理 U9 数据字典字段映射".into()),
        (false, "把桌面方案发群里确认".into()),
        (false, "跑采购订单接口回归".into()),
        (false, "看 Harness 的上下文配置".into()),
    ]
}

pub fn save_todo(items: &[(bool, String)]) {
    let mut s = String::new();
    for (done, text) in items {
        s.push_str(if *done { "[x] " } else { "[ ] " });
        s.push_str(text);
        s.push('\n');
    }
    let path = app_dir().join("todo.txt");
    match std::fs::write(&path, s) {
        Ok(_) => crate::log(&format!("saved {:?}", path)),
        Err(e) => crate::log(&format!("save FAIL {:?} {}", path, e)),
    }
}

pub fn load_notes() -> String {
    let p = app_dir().join("notes.txt");
    if let Ok(s) = std::fs::read_to_string(&p) {
        return s;
    }
    "PecoFence 的 rect 是物理像素，200% 缩放下尺寸全要 ×2。\n待办别按项目分，按今天动不动手分。".into()
}

pub fn notes_path() -> PathBuf {
    let p = app_dir().join("notes.txt");
    if !p.exists() {
        let _ = std::fs::write(&p, load_notes());
    }
    p
}

pub fn load_apps() -> Vec<(String, String)> {
    let p = app_dir().join("apps.txt");
    if let Ok(s) = std::fs::read_to_string(&p) {
        let mut v = Vec::new();
        for line in s.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((name, path)) = line.split_once('|') {
                v.push((name.trim().to_string(), path.trim().to_string()));
            }
        }
        if !v.is_empty() {
            return v;
        }
    }
    // 首次运行：自动探测常见程序，任何机器上都不会是空栏
    let mut defaults: Vec<(String, String)> = Vec::new();
    let candidates: [(&str, [&str; 3]); 6] = [
        (
            "豆包",
            [
                "D:\\Doubao\\app\\Doubao.exe",
                "C:\\Program Files\\Doubao\\Doubao.exe",
                "C:\\Program Files (x86)\\Doubao\\Doubao.exe",
            ],
        ),
        (
            "WorkBuddy",
            [
                "D:\\WorkBuddy\\WorkBuddy.exe",
                "C:\\Program Files\\WorkBuddy\\WorkBuddy.exe",
                "C:\\Program Files (x86)\\WorkBuddy\\WorkBuddy.exe",
            ],
        ),
        (
            "DeepSeek",
            [
                "D:\\DeepSeekHarness\\DeepSeek Harness.exe",
                "C:\\Program Files\\DeepSeekHarness\\DeepSeek Harness.exe",
                "C:\\Program Files (x86)\\DeepSeekHarness\\DeepSeek Harness.exe",
            ],
        ),
        (
            "Cherry",
            [
                "C:\\Program Files\\Cherry Studio\\Cherry Studio.exe",
                "C:\\Program Files (x86)\\Cherry Studio\\Cherry Studio.exe",
                "C:\\Users\\Public\\Cherry Studio\\Cherry Studio.exe",
            ],
        ),
        (
            "微信",
            ["D:\\Weixin\\Weixin.exe", "C:\\Program Files\\Tencent\\Weixin\\Weixin.exe", ""],
        ),
        (
            "Edge",
            [
                "C:\\Program Files (x86)\\Microsoft\\Edge\\Application\\msedge.exe",
                "C:\\Program Files\\Microsoft\\Edge\\Application\\msedge.exe",
                "",
            ],
        ),
    ];
    for (name, paths) in candidates {
        if let Some(p) = paths.iter().find(|p| !p.is_empty() && Path::new(p).exists()) {
            defaults.push((name.to_string(), p.to_string()));
        }
    }
    // 兜底：任何 Windows 都有的三个
    if defaults.len() < 3 {
        for (name, p) in [
            ("资源管理器", "C:\\Windows\\explorer.exe"),
            ("记事本", "C:\\Windows\\System32\\notepad.exe"),
            ("设置", "C:\\Windows\\ImmersiveControlPanel\\SystemSettings.exe"),
        ] {
            if defaults.iter().all(|(_, e)| e != p) && Path::new(p).exists() {
                defaults.push((name.to_string(), p.to_string()));
            }
        }
    }
    let mut s = String::from("# 一行一个：名称|exe 完整路径\n");
    for (n, p) in &defaults {
        s.push_str(&format!("{}|{}\n", n, p));
    }
    let _ = std::fs::write(&p, s);
    defaults
        .into_iter()
        .map(|(n, p)| (n.to_string(), p.to_string()))
        .collect()
}

pub fn ask(question: &str) -> bool {
    let m = wide(question);
    let t = wide("PecoDesk");
    unsafe {
        MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_YESNO | MB_ICONQUESTION) == IDYES
    }
}

pub fn info(msg: &str) {
    let m = wide(msg);
    let t = wide("PecoDesk");
    unsafe {
        let _ = MessageBoxW(None, PCWSTR(m.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONINFORMATION);
    }
}

/// 读 data\config.txt 的 key=value
pub fn cfg_get(key: &str) -> Option<String> {
    let p = app_dir().join("config.txt");
    let s = std::fs::read_to_string(p).ok()?;
    for line in s.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == key {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

/// 写回 data\config.txt，保留其它键
pub fn cfg_set(key: &str, val: &str) {
    let p = app_dir().join("config.txt");
    let mut lines: Vec<String> = Vec::new();
    let mut done = false;
    if let Ok(s) = std::fs::read_to_string(&p) {
        for line in s.lines() {
            let t = line.trim();
            if !t.starts_with('#') {
                if let Some((k, _)) = t.split_once('=') {
                    if k.trim() == key {
                        lines.push(format!("{}={}", key, val));
                        done = true;
                        continue;
                    }
                }
            }
            lines.push(line.to_string());
        }
    }
    if !done {
        lines.push(format!("{}={}", key, val));
    }
    let _ = std::fs::write(&p, lines.join("\n") + "\n");
}
/// 收纳目标目录：data\config.txt 里的 storage= 优先，其次 %USERPROFILE%\Desk
pub fn storage_dir() -> String {
    if let Some(v) = cfg_get("storage") {
        if !v.is_empty() {
            return v;
        }
    }
    let home = std::env::var("USERPROFILE").unwrap_or_else(|_| "C:\\".into());
    format!("{}\\Desk", home)
}

/// 桌面真实路径：优先读注册表 User Shell Folders，取不到就退回固定目录
pub fn desktop_dir() -> PathBuf {
    use windows::Win32::System::Registry::*;
    unsafe {
        let mut h = HKEY::default();
        let sub = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders");
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub.as_ptr()), Some(0), KEY_READ, &mut h).is_ok() {
            let name = wide("Desktop");
            let mut buf = [0u16; 512];
            let mut cb = (buf.len() * 2) as u32;
            let mut ty = REG_VALUE_TYPE::default();
            let ok = RegQueryValueExW(
                h,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut ty),
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut cb),
            )
            .is_ok();
            let _ = RegCloseKey(h);
            if ok {
                let s = String::from_utf16_lossy(&buf[..(cb as usize / 2).saturating_sub(1)]);
                let expanded = expand_env(&s);
                if !expanded.is_empty() && Path::new(&expanded).exists() {
                    return PathBuf::from(expanded);
                }
            }
        }
    }
    PathBuf::from("D:\\UserData\\Desktop")
}

fn expand_env(s: &str) -> String {
    use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
    let w = wide(s);
    let mut buf = [0u16; 1024];
    unsafe {
        let n = ExpandEnvironmentStringsW(PCWSTR(w.as_ptr()), Some(&mut buf));
        if n > 0 && (n as usize) <= buf.len() {
            return String::from_utf16_lossy(&buf[..(n as usize - 1)]);
        }
    }
    s.to_string()
}

/// 把桌面上的文件按类型收进收纳目录。返回 (移动个数, 失败列表)
pub fn organize_desktop() -> (usize, Vec<String>) {
    organize_dir(&desktop_dir(), &PathBuf::from(storage_dir()))
}

pub fn organize_dir(desk: &Path, root: &Path) -> (usize, Vec<String>) {
    let desk = desk.to_path_buf();
    let root = root.to_path_buf();
    let mut moved = 0usize;
    let mut fails = Vec::new();

    let rd = match std::fs::read_dir(&desk) {
        Ok(r) => r,
        Err(e) => return (0, vec![format!("读桌面失败: {}", e)]),
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let name = ent.file_name().to_string_lossy().to_string();
        if name.eq_ignore_ascii_case("desktop.ini") {
            continue;
        }
        let md = match ent.metadata() {
            Ok(m) => m,
            Err(_) => continue,
        };
        if is_hidden(&md) {
            continue;
        }
        let cat = if md.is_dir() {
            "文件夹".to_string()
        } else {
            category_of(&name)
        };
        let target_dir = root.join(&cat);
        if std::fs::create_dir_all(&target_dir).is_err() {
            fails.push(format!("{}: 建目录失败", name));
            continue;
        }
        let mut dst = target_dir.join(&name);
        if dst.exists() {
            let stem = Path::new(&name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ext = Path::new(&name).extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let mut i = 1;
            loop {
                let cand = if ext.is_empty() {
                    target_dir.join(format!("{}({})", stem, i))
                } else {
                    target_dir.join(format!("{}({}).{}", stem, i, ext))
                };
                if !cand.exists() {
                    dst = cand;
                    break;
                }
                i += 1;
            }
        }
        if std::fs::rename(&p, &dst).is_ok() {
            moved += 1;
        } else if std::fs::copy(&p, &dst).is_ok() {
            let _ = std::fs::remove_file(&p);
            moved += 1;
        } else {
            fails.push(name);
        }
    }
    (moved, fails)
}

fn is_hidden(md: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
    const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
    let a = md.file_attributes();
    a & FILE_ATTRIBUTE_HIDDEN != 0 || a & FILE_ATTRIBUTE_SYSTEM != 0
}

fn category_of(name: &str) -> String {
    let ext = Path::new(name)
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let cat = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "svg" | "ico" | "heic" => "图片",
        "doc" | "docx" | "pdf" | "txt" | "md" | "rtf" | "odt" => "文档",
        "xls" | "xlsx" | "csv" | "et" => "表格",
        "ppt" | "pptx" | "dps" => "演示",
        "zip" | "rar" | "7z" | "tar" | "gz" => "压缩包",
        "exe" | "msi" | "apk" => "安装包",
        "lnk" | "url" => "快捷方式",
        "mp4" | "mov" | "mkv" | "avi" | "mp3" | "wav" | "flac" => "音视频",
        "psd" | "ai" | "sketch" | "fig" => "设计稿",
        _ => "其他",
    };
    cat.to_string()
}

pub fn _unused(_p: PCWSTR) -> PCWSTR {
    w!("")
}


// ---------- 托盘 ----------

pub const WM_TRAY: u32 = 0x8000 + 1;

pub unsafe fn tray_add(hwnd: HWND) {
    use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NOTIFYICONDATAW};
    use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};
    let mut nid = NOTIFYICONDATAW::default();
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = 1;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
    let tip: Vec<u16> = "PecoDesk 桌面".encode_utf16().collect();
    for (i, c) in tip.iter().take(127).enumerate() {
        nid.szTip[i] = *c;
    }
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

/// 弹出托盘菜单，返回选中的命令 id（0 表示没选）
pub unsafe fn tray_menu(hwnd: HWND) -> usize {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, SetForegroundWindow,
        TrackPopupMenu, MF_SEPARATOR, MF_STRING, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    };
    let Ok(menu) = CreatePopupMenu() else { return 0 };
    let a = wide("全部应用");
    let b = wide("文件收纳");
    let d = wide(if desktop_icons_visible() { "隐藏桌面图标" } else { "显示桌面图标" });
    let e = wide(if autostart() { "开机自启：开" } else { "开机自启：关" });
    let c = wide("退出 PecoDesk");
    let _ = AppendMenuW(menu, MF_STRING, 1, PCWSTR(a.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, 2, PCWSTR(b.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, 4, PCWSTR(d.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, 5, PCWSTR(e.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, 3, PCWSTR(c.as_ptr()));
    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
    let _ = DestroyMenu(menu);
    cmd.0 as usize
}

// ---------- 桌面图标显隐 ----------
pub unsafe fn desktop_icons() -> HWND {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW};
    let progman = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
    let mut view = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null()).unwrap_or_default();
    if view.0.is_null() {
        view = FindWindowExW(None, None, w!("SHELLDLL_DefView"), PCWSTR::null()).unwrap_or_default();
    }
    if view.0.is_null() {
        return HWND::default();
    }
    FindWindowExW(Some(view), None, w!("SysListView32"), PCWSTR::null()).unwrap_or_default()
}

pub unsafe fn desktop_icons_visible() -> bool {
    let h = desktop_icons();
    if h.0.is_null() {
        return true;
    }
    windows::Win32::UI::WindowsAndMessaging::IsWindowVisible(h).as_bool()
}

pub unsafe fn show_desktop_icons(show: bool) {
    // 经典做法：向 SHELLDLL_DefView 发 0x7402 切换桌面图标
    if desktop_icons_visible() == show {
        return;
    }
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, SendMessageW, WM_COMMAND};
    let progman = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
    let mut view = FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), PCWSTR::null()).unwrap_or_default();
    if view.0.is_null() {
        view = FindWindowExW(None, None, w!("SHELLDLL_DefView"), PCWSTR::null()).unwrap_or_default();
    }
    if view.0.is_null() {
        return;
    }
    let _ = SendMessageW(view, WM_COMMAND, Some(windows::Win32::Foundation::WPARAM(0x7402)), None);
}
// ---------- 开机自启 ----------
const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_NAME: &str = "PecoDesk";

pub unsafe fn autostart() -> bool {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE,
    };
    let mut key = HKEY::default();
    let path = wide(RUN_KEY);
    if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(path.as_ptr()), Some(0), KEY_QUERY_VALUE, &mut key).is_err() {
        return false;
    }
    let name = wide(RUN_NAME);
    let mut size = 0u32;
    let r = RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, Some(&mut size));
    let _ = RegCloseKey(key);
    r.0 == 0 && size > 2
}

pub unsafe fn set_autostart(on: bool) -> Result<(), String> {
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        REG_OPTION_NON_VOLATILE, REG_SZ,
    };
    let mut key = HKEY::default();
    let path = wide(RUN_KEY);
    let rc = RegCreateKeyExW(
        HKEY_CURRENT_USER,
        PCWSTR(path.as_ptr()),
        Some(0),
        PCWSTR::null(),
        REG_OPTION_NON_VOLATILE,
        KEY_SET_VALUE,
        None,
        &mut key,
        None,
    );
    if rc.0 != 0 {
        return Err(format!("RegCreateKeyExW: {}", rc.0));
    }
    let name = wide(RUN_NAME);
    let ok = if on {
        let exe = std::env::current_exe().unwrap_or_default();
        let val = wide(&format!("\"{}\"", exe.display()));
        let bytes = std::slice::from_raw_parts(val.as_ptr() as *const u8, val.len() * 2);
        let r = RegSetValueExW(key, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes));
        if r.0 == 0 {
            Ok(())
        } else {
            Err(format!("RegSetValueExW: {}", r.0))
        }
    } else {
        let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        Ok(())
    };
    let _ = RegCloseKey(key);
    ok
}




