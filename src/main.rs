#![windows_subsystem = "windows"]
//! PecoDesk v1 —— 极简 AI 工作台桌面层
//! 左侧常驻应用栏 + 右上待办 + 右下随笔 + 左下应用/收纳入口

mod gfx;
mod sys;

use std::cell::RefCell;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_WEIGHT_LIGHT, DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};
use windows::Win32::Graphics::Gdi::{BeginPaint, EndPaint, HBRUSH, PAINTSTRUCT};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    GetDpiForSystem, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;

use gfx::{color, rgba, Canvas, Glass, Gfx};

const RAIL_W: f32 = 62.0;
const RAIL_ICON: f32 = 46.0;
const RAIL_GAP: f32 = 9.0;
const CARD_W: f32 = 336.0;
const CARD_PAD: f32 = 18.0;
const SH: f32 = 16.0;
const ENTRY_W: f32 = 300.0;
const ENTRY_H: f32 = 54.0;
const ENTRY_GAP: f32 = 10.0;
const NOTES_H: f32 = 196.0;
const CARD_GAP: f32 = 14.0;

// —— Hub 弹出面板 ——
const POP_W: f32 = 900.0;
/// 展开面板的左缘：贴住侧栏右侧，不和侧栏重叠
const POP_LEFT: f32 = RAIL_W + 12.0;
const POP_H: f32 = 520.0;
const POP_R_MIN: f32 = 13.0;      // 与 Hub 按钮同一圆角，起手无跳变
const POP_R_MAX: f32 = 22.0;
const POP_PAD: f32 = 36.0;
const POP_HEAD: f32 = 78.0;
const POP_CELL_W: f32 = 138.0;
const POP_CELL_H: f32 = 104.0;
const POP_COLS: usize = 6;
const POP_ROWS: usize = 4;
const POP_STAGGER: f32 = 0.026;   // 图标逐个进入的相位差
const POP_ITEM_DUR: f32 = 0.42;   // 单图标自身的进出时长
const POP_OMEGA_W: f32 = 26.0;    // 宽度弹簧：先横向展开
const POP_OMEGA_H: f32 = 19.0;    // 高度弹簧：略慢，形成"长出来"的形变
const POP_ZETA_W: f32 = 0.92;     // 高阻尼，不甩尾
const POP_ZETA_H: f32 = 0.95;
const TIMER_ANIM: usize = 2;
const ANIM_MS: u32 = 15;

const C_PANEL: u32 = 0x12171FEF;
const C_BORDER: u32 = 0xFFFFFF14;
const C_TEXT: u32 = 0xE8EDF5FF;
const C_DIM: u32 = 0x8A97ABFF;
const C_FAINT: u32 = 0x5B6779FF;
const C_ACCENT: u32 = 0x7AA2FFFF;
const C_DONE: u32 = 0x2FBF8FFF;
const WM_MOUSELEAVE: u32 = 0x02A3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Rail,
    Cards,
    Entry,
    Clock,
    Drawer,
}

struct Panel {
    kind: Kind,
    hwnd: HWND,
    canvas: Option<Canvas>,
}

struct State {
    scale: f32,
    apps: Vec<(String, String)>,
    running: Vec<bool>,
    todo: Vec<(bool, String)>,
    notes: String,
    clock: String,
    date: String,
    hover: (Kind, usize),
    drawer_open: bool,
    drawer_items: Vec<(String, String)>,
    drawer_scroll: usize,
    work: (f32, f32, f32, f32),
    tick: u32,
    // 弹出面板动画
    pop_w: Spring,
    pop_h: Spring,
    pop_target: f32,
    pop_last: u64,
    pop_anim: bool,
}

/// 临界阻尼附近的一维弹簧，位置单位是 0..1 的进度
#[derive(Clone, Copy, Default)]
struct Spring {
    x: f32,
    v: f32,
}

impl Spring {
    fn step(&mut self, target: f32, omega: f32, zeta: f32, dt: f32) {
        let k = omega * omega;
        let c = 2.0 * zeta * omega;
        let a = -k * (self.x - target) - c * self.v;
        self.v += a * dt;
        self.x += self.v * dt;
    }

    fn settled(&self, target: f32) -> bool {
        (self.x - target).abs() < 0.002 && self.v.abs() < 0.03
    }
}

fn clamp01(t: f32) -> f32 {
    t.clamp(0.0, 1.0)
}

fn ease_out_cubic(t: f32) -> f32 {
    let t = clamp01(t);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

struct App {
    gfx: Gfx,
    st: State,
    panels: Vec<Panel>,
    glass: Option<Glass>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn todo_h(items: usize) -> f32 {
    let n = items.clamp(1, 7) as f32;
    46.0 + n * 30.0 + 12.0
}

fn now_text() -> (String, String) {
    use windows::Win32::System::SystemInformation::GetLocalTime;
    let t = unsafe { GetLocalTime() };
    let wd = ["日", "一", "二", "三", "四", "五", "六"];
    (
        format!("{:02}:{:02}", t.wHour, t.wMinute),
        format!("{} 月 {} 日 · 周{}", t.wMonth, t.wDay, wd[(t.wDayOfWeek as usize).min(6)]),
    )
}

fn log_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::args().any(|a| a == "--log") || std::env::var("PECODESK_LOG").is_ok())
}

fn log(s: &str) {
    if !log_on() {
        return;
    }
    use std::io::Write;
    let dir = std::path::Path::new("D:\\Dsektop_meihua\\rs");
    let _ = std::fs::create_dir_all(dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("run.log")) {
        let _ = writeln!(f, "{}", s);
    }
}

fn main() {
    let _ = std::panic::catch_unwind(|| real_main());
    log("exit");
}

fn real_main() {
    unsafe {
        log("boot");
        // 单实例：已在运行就安静退出，避免多份面板叠加（测试开关除外）
        let testing = std::env::args().any(|a| {
            matches!(a.as_str(), "--dump" | "--dump-t" | "--pop" | "--orgtest" | "--acttest" | "--selftest")
        });
        if !testing {
            use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
            use windows::core::w;
            use windows::Win32::System::Threading::CreateMutexW;
            let _mtx = CreateMutexW(None, true, w!("PecoDesk_SingleInstance_v1"));
            if GetLastError() == ERROR_ALREADY_EXISTS {
                log("already running");
                return;
            }
            std::mem::forget(_mtx);
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let dpi = GetDpiForSystem() as f32;
        let scale = if dpi > 0.0 { dpi / 96.0 } else { 1.0 };

        let mut rc = RECT::default();
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut rc as *mut RECT as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        let work = (
            rc.left as f32 / scale,
            rc.top as f32 / scale,
            rc.right as f32 / scale,
            rc.bottom as f32 / scale,
        );

        let gfx = match Gfx::new(scale) {
            Ok(g) => { log(&format!("data={:?}", sys::app_dir())); g }
            Err(e) => { log(&format!("gfx fail: {e}")); return; }
        };

        let (clock, date) = now_text();
        let todo = sys::load_todo();
        let apps = sys::load_apps();
        let running = apps.iter().map(|(_, p)| sys::is_running(p)).collect();
        let drawer_items = sys::scan_apps();

        let st = State {
            scale,
            apps,
            running,
            todo,
            notes: sys::load_notes(),
            clock,
            date,
            hover: (Kind::Rail, usize::MAX),
            drawer_open: false,
            drawer_items,
            drawer_scroll: 0,
            work,
            tick: 0,
            pop_w: Spring::default(),
            pop_h: Spring::default(),
            pop_target: 0.0,
            pop_last: 0,
            pop_anim: false,
        };

        let glass = unsafe { Glass::capture(4, 5) };
        let app = App { gfx, st, panels: Vec::new(), glass };
        APP.with(|a| *a.borrow_mut() = Some(app));

        log("panels...");
        create_panels(scale, work);
        log("panels ok");
        APP.with(|a| {
            let b = a.borrow();
            if let Some(app) = b.as_ref() {
                if let Some(p) = app.panels.iter().find(|p| p.kind == Kind::Rail) {
                    unsafe { sys::tray_add(p.hwnd); }
                }
                if sys::cfg_get("hideicons").as_deref() != Some("0") {
                    unsafe { sys::show_desktop_icons(false); }
                }
            }
        });

    let argv: Vec<String> = std::env::args().collect();
    if argv.iter().any(|a| a == "--orgtest") {
        let desk = std::path::PathBuf::from(&argv[2]);
        let root = std::path::PathBuf::from(&argv[3]);
        let (n, fails) = sys::organize_dir(&desk, &root);
        log(&format!("orgtest moved={} fails={:?}", n, fails));
        return;
    }
    if argv.iter().any(|a| a == "--selftest") {
        unsafe {
            let h = sys::desktop_icons();
            log(&format!("desktop_list={:?} visible={}", h, sys::desktop_icons_visible()));
            sys::show_desktop_icons(false);
            log(&format!("after hide visible={}", sys::desktop_icons_visible()));
            sys::show_desktop_icons(true);
            log(&format!("after show visible={}", sys::desktop_icons_visible()));
            log(&format!("autostart_before={}", sys::autostart()));
            log(&format!("set_on={:?}", sys::set_autostart(true)));
            log(&format!("autostart_now={}", sys::autostart()));
            log(&format!("set_off={:?}", sys::set_autostart(false)));
            log(&format!("autostart_end={}", sys::autostart()));
        }
        return;
    }    if argv.iter().any(|a| a == "--acttest") {
        let path = argv[2].clone();
        log(&format!("running={} activate {}", sys::is_running(&path), path));
        sys::activate(&path);
        std::thread::sleep(std::time::Duration::from_millis(700));
        let fg = unsafe { GetForegroundWindow() };
        log(&format!("foreground={:?}", fg));
        return;
    }
    if std::env::args().any(|a| a == "--dump") {
        APP.with(|a| {
            let mut b = a.borrow_mut();
            if let Some(app) = b.as_mut() {
                let hwnd = app.drawer_hwnd().unwrap_or_default();
                let App { gfx, st, .. } = app;
                let cw = ((st.work.2 - st.work.0) * st.scale) as i32;
                let chh = ((st.work.3 - st.work.1) * st.scale) as i32;
                if let Ok(mut cv) = unsafe { crate::gfx::Canvas::new(gfx, hwnd, st.scale, cw, chh) } {
                    {
                        unsafe { cv.begin() };
                        if !std::env::args().any(|a| a == "--dump-t") {
                            cv.fill_rect(0.0, 0.0, cv.w as f32 / cv.scale, cv.h as f32 / cv.scale, rgba(0x171A21FF));
                        }
                        for (kind, ox, oy) in [
                            (Kind::Rail, 0.0, 0.0),
                            (Kind::Clock, 88.0, 46.0),
                            (Kind::Cards, 1150.0, 26.0),
                            (Kind::Entry, 88.0, 760.0),
                        ] {
                            cv.set_offset(ox, oy);
                            match kind {
                                Kind::Rail => paint_rail(gfx, &mut cv, st),
                                Kind::Clock => paint_clock(gfx, &mut cv, st),
                                Kind::Cards => paint_cards(gfx, &mut cv, st),
                                Kind::Entry => paint_entry(gfx, &mut cv, st),
                                _ => {}
                            }
                        }
                        cv.set_offset(0.0, 0.0);
                        unsafe { cv.end() };
                        cv.save_bmp("D:/Dsektop_meihua/rs/dump_all.bmp");
                    }
                }
            }
        });
        return;
    }

    if std::env::args().any(|a| a == "--pop") {
        APP.with(|a| {
            let mut b = a.borrow_mut();
            if let Some(app) = b.as_mut() {
                app.ensure_drawer_canvas();
                app.st.drawer_items = sys::scan_apps();
                for (idx, p) in [0.06f32, 0.18, 0.35, 0.62, 1.0].iter().enumerate() {
                    app.st.pop_w = Spring { x: *p, v: 0.0 };
                    app.st.pop_h = Spring { x: *p, v: 0.0 };
                    if let Some(i) = app.panels.iter().position(|p| p.kind == Kind::Drawer) {
                        if let Some(mut cv) = app.panels[i].canvas.take() {
                            let App { gfx, st, .. } = app;
                            unsafe { cv.begin() };
                            paint_drawer(gfx, &mut cv, st);
                            unsafe { cv.end() };
                            cv.save_bmp(&format!("D:/Dsektop_meihua/rs/pop_{}.bmp", idx));
                            app.panels[i].canvas = Some(cv);
                        }
                    }
                }
            }
        });
        return;
    }

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe fn create_panels(scale: f32, work: (f32, f32, f32, f32)) {
    let (wl, wt, wr, wb) = work;
    let todo_hh = todo_h(APP.with(|a| a.borrow().as_ref().map(|x| x.st.todo.len()).unwrap_or(4)));
    let cards_h = todo_hh + CARD_GAP + NOTES_H + SH * 2.0;

    let rail_w = RAIL_W + 130.0;
    let rail = make_panel(wl, wt, rail_w, wb - wt, scale);
    let clock = make_panel(wl + RAIL_W + 26.0, wt + 46.0, 320.0, 108.0, scale);
    let cards = make_panel(
        wr - CARD_W - 34.0 - SH,
        wt + 26.0,
        CARD_W + SH * 2.0,
        cards_h,
        scale,
    );
    let entry = make_panel(
        wl + RAIL_W + 26.0,
        wb - (ENTRY_H * 2.0 + ENTRY_GAP + 34.0),
        ENTRY_W + SH * 2.0,
        ENTRY_H * 2.0 + ENTRY_GAP + SH * 2.0,
        scale,
    );
    // 只占左下角一块：面板最大 900x520，四周留 20 的阴影余量。
    // 点击面板外部靠 SetCapture 接住，不再用全屏窗口，省掉每帧 22MB 上传。
    let pop_w = (POP_LEFT + POP_W + 40.0).min(wr - wl);
    let pop_h = (POP_H + 40.0).min(wb - wt);
    let drawer = make_panel(wl, wb - pop_h, pop_w, pop_h, scale);

    APP.with(|a| {
        let mut b = a.borrow_mut();
        let app = b.as_mut().unwrap();
        app.panels = vec![
            Panel { kind: Kind::Rail, hwnd: rail, canvas: None },
            Panel { kind: Kind::Clock, hwnd: clock, canvas: None },
            Panel { kind: Kind::Cards, hwnd: cards, canvas: None },
            Panel { kind: Kind::Entry, hwnd: entry, canvas: None },
            Panel { kind: Kind::Drawer, hwnd: drawer, canvas: None },
        ];
        for p in app.panels.iter_mut() {
            if p.kind == Kind::Drawer {
                continue; // 全屏画布 22MB，首次打开抽屉时才分配
            }
            let mut cr = RECT::default();
            let _ = GetClientRect(p.hwnd, &mut cr);
            let w = (cr.right - cr.left).max(1);
            let h = (cr.bottom - cr.top).max(1);
            if let Ok(mut c) = Canvas::new(&app.gfx, p.hwnd, scale, w, h) {
                if let Some(gl) = app.glass.as_ref() {
                    let mut wr = RECT::default();
                    let _ = GetWindowRect(p.hwnd, &mut wr);
                    c.set_glass_region(gl, wr.left, wr.top, w, h);
                }
                p.canvas = Some(c);
            }
        }
    });

    // 先显示，再单独重绘，避免在借用 App 期间收到 WM_PAINT
    for (kind, hwnd) in [(Kind::Rail, rail), (Kind::Clock, clock), (Kind::Cards, cards), (Kind::Entry, entry)] {
        let _ = kind;
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        place_on_desktop(hwnd);
    }
    APP.with(|a| {
        let mut b = a.borrow_mut();
        if let Some(app) = b.as_mut() {
            for i in 0..app.panels.len() {
                app.paint(i);
            }
        }
    });

    APP.with(|a| {
        let b = a.borrow();
        if let Some(app) = b.as_ref() {
            log(&format!("apps={} todo={}", app.st.apps.len(), app.st.todo.len()));
            for p in &app.panels {
                let mut r = RECT::default();
                let _ = GetWindowRect(p.hwnd, &mut r);
                let (cw, chh) = p.canvas.as_ref().map(|c| (c.w, c.h)).unwrap_or((-1, -1));
                log(&format!("{:?} hwnd={:?} rect=({},{})=({},{}) canvas={}x{}", p.kind, p.hwnd, r.left, r.top, r.right, r.bottom, cw, chh));
            }
        }
    });

    let _ = SetTimer(Some(rail), 1, 1000, None);
}

/// 把面板放回桌面层：紧贴壁纸之上、所有普通窗口之下。
/// 不做 TOPMOST，否则最大化任何应用它都会浮在上层挡住内容。
unsafe fn place_on_desktop(hwnd: HWND) {
    if hwnd.0.is_null() {
        return;
    }
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindow, GW_HWNDPREV, HWND_NOTOPMOST};
    // 先摘掉置顶，否则插到普通窗口下也仍是 topmost 层
    let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    let progman = FindWindowW(w!("Progman"), PCWSTR::null()).unwrap_or_default();
    let mut after = HWND(std::ptr::null_mut());
    if !progman.0.is_null() {
        after = GetWindow(progman, GW_HWNDPREV).unwrap_or_default();
    }
    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if after.0.is_null() {
        let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
    } else {
        let _ = SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, flags);
    }
}

unsafe fn make_panel(x: f32, y: f32, w: f32, h: f32, scale: f32) -> HWND {
    register_class();
    let hinst = GetModuleHandleW(None).unwrap();
    let cls = sys::wide("PecoDeskPanel");
    let title = sys::wide("PecoDesk");
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        PCWSTR(cls.as_ptr()),
        PCWSTR(title.as_ptr()),
        WS_POPUP,
        (x * scale) as i32,
        (y * scale) as i32,
        (w * scale) as i32,
        (h * scale) as i32,
        None,
        None,
        Some(hinst.into()),
        None,
    )
    .unwrap_or(HWND(std::ptr::null_mut()))
}

static mut CLASS_DONE: bool = false;

unsafe fn register_class() {
    if CLASS_DONE {
        return;
    }
    CLASS_DONE = true;
    let hinst = GetModuleHandleW(None).unwrap();
    let cls = sys::wide("PecoDeskPanel");
    let wc = WNDCLASSW {
        style: WNDCLASS_STYLES(0),
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst.into(),
        hIcon: HICON(std::ptr::null_mut()),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        hbrBackground: HBRUSH(std::ptr::null_mut()),
        lpszMenuName: PCWSTR::null(),
        lpszClassName: PCWSTR(cls.as_ptr()),
    };
    let _ = RegisterClassW(&wc);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = APP.with(|a| match a.try_borrow_mut() {
        Ok(mut b) => match b.as_mut() {
            Some(app) => app.on_message(hwnd, msg, w, l),
            None => None,
        },
        Err(_) => None,
    });
    match handled {
        Some(r) => r,
        None => DefWindowProcW(hwnd, msg, w, l),
    }
}

impl App {
    fn panel_index(&self, hwnd: HWND) -> Option<usize> {
        self.panels.iter().position(|p| p.hwnd == hwnd)
    }

    unsafe fn on_message(&mut self, hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let idx = self.panel_index(hwnd)?;
        let kind = self.panels[idx].kind;
        let scale = self.st.scale;
        let px = |v: isize| v as f32 / scale;

        if msg == sys::WM_TRAY {
            let ev = (l.0 as u32) & 0xFFFF;
            if ev == 0x0202 {
                self.toggle_drawer();
            } else if ev == 0x0205 {
                let cmd = unsafe { sys::tray_menu(hwnd) };
                match cmd {
                    1 => self.toggle_drawer(),
                    2 => sys::open_folder(&sys::storage_dir()),
                    3 => self.quit(),
                    _ => {}
                }
            }
            return Some(LRESULT(0));
        }
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            let _ = BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            self.paint(idx);
            return Some(LRESULT(0));
        }
        if msg == WM_ERASEBKGND {
            return Some(LRESULT(0));
        }
        if msg == WM_MOUSEMOVE {
            let x = px(((l.0 & 0xFFFF) as i16) as isize);
            let y = px((((l.0 >> 16) & 0xFFFF) as i16) as isize);
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = TrackMouseEvent(&mut tme);
            let h = self.hit_test(kind, x, y);
            if h != self.st.hover {
                self.st.hover = h;
                self.paint(idx);
            }
            return Some(LRESULT(0));
        }
        if msg == WM_MOUSELEAVE {
            if self.st.hover.0 == kind && self.st.hover.1 != usize::MAX {
                self.st.hover = (kind, usize::MAX);
                self.paint(idx);
            }
            return Some(LRESULT(0));
        }
        if msg == WM_LBUTTONDOWN {
            let x = px(((l.0 & 0xFFFF) as i16) as isize);
            let y = px((((l.0 >> 16) & 0xFFFF) as i16) as isize);
            log(&format!("click {:?} at {:.1},{:.1}", kind, x, y));
            self.click(kind, x, y);
            return Some(LRESULT(0));
        }
        if msg == WM_RBUTTONDOWN {
            if kind == Kind::Rail {
                self.quit();
            } else if kind == Kind::Drawer {
                self.close_drawer();
            }
            return Some(LRESULT(0));
        }
        if msg == WM_MOUSEWHEEL {
            if kind == Kind::Drawer && self.st.drawer_open {
                let delta = ((w.0 >> 16) & 0xFFFF) as i16 as i32;
                self.scroll_drawer(if delta > 0 { -1 } else { 1 });
            }
            return Some(LRESULT(0));
        }
        if msg == WM_TIMER {
            if w.0 == TIMER_ANIM {
                self.pop_tick();
            } else {
                self.on_tick();
            }
            return Some(LRESULT(0));
        }
        // 分辨率/DPI/显示器变化：几何全部重算，先立刻收回，避免残留错位的面
        if msg == WM_DISPLAYCHANGE || msg == WM_DPICHANGED {
            if self.st.drawer_open {
                self.st.pop_w = Spring::default();
                self.st.pop_h = Spring::default();
                self.finish_close();
            }
            return Some(LRESULT(0));
        }
        if msg == WM_CAPTURECHANGED {
            if kind == Kind::Drawer && self.st.drawer_open {
                self.close_drawer();
            }
            return Some(LRESULT(0));
        }
        if msg == WM_DESTROY {
            PostQuitMessage(0);
            return Some(LRESULT(0));
        }
        None
    }

    fn organize_flow(&mut self) {
        if sys::ask(&format!(
            "把桌面上的文件按类型收进 {} ？\n\n桌面会变干净，文件不会丢，随时能从这里打开。",
            sys::storage_dir()
        )) {
            let (n, fails) = sys::organize_desktop();
            let mut msg = format!("已收纳 {} 个文件到 {}", n, sys::storage_dir());
            if !fails.is_empty() {
                msg.push_str(&format!(
                    "\n\n有 {} 个没搬走（可能正在使用）：\n{}",
                    fails.len(),
                    fails.join("\n")
                ));
            }
            sys::info(&msg);
            sys::open_folder(&sys::storage_dir());
        }
    }

    fn quit(&mut self) {
        unsafe {
            for p in &self.panels {
                let _ = DestroyWindow(p.hwnd);
            }
            PostQuitMessage(0);
        }
    }

    fn on_tick(&mut self) {
        self.st.tick = self.st.tick.wrapping_add(1);
        let (c, d) = now_text();
        let mut changed = false;
        if c != self.st.clock || d != self.st.date {
            self.st.clock = c;
            self.st.date = d;
            changed = true;
        }
        if self.st.tick % 2 == 0 {
            for (i, (_, path)) in self.st.apps.iter().enumerate() {
                let r = sys::is_running(path);
                if self.st.running.get(i).copied() != Some(r) {
                    if let Some(slot) = self.st.running.get_mut(i) {
                        *slot = r;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.paint_kind(Kind::Clock);
            self.paint_kind(Kind::Rail);
        }
    }

    // ---------- 命中测试 ----------

    fn hit_test(&self, kind: Kind, x: f32, y: f32) -> (Kind, usize) {
        match kind {
            Kind::Rail => {
                let start = 22.0;
                for i in 0..self.st.apps.len().min(7) {
                    let ty = start + i as f32 * (RAIL_ICON + RAIL_GAP);
                    if y >= ty && y <= ty + RAIL_ICON && x >= 8.0 && x <= RAIL_W - 8.0 {
                        return (Kind::Rail, i);
                    }
                }
                let gh = self.rail_h();
                if y >= gh - 66.0 && y <= gh - 20.0 && x >= 8.0 && x <= RAIL_W - 8.0 {
                    return (Kind::Rail, 100);
                }
                (Kind::Rail, usize::MAX)
            }
            Kind::Cards => {
                let y0 = SH + 46.0;
                for i in 0..self.st.todo.len().min(7) {
                    let ry = y0 + i as f32 * 30.0;
                    if y >= ry && y <= ry + 30.0 {
                        return (Kind::Cards, i);
                    }
                }
                let notes_top = SH + self.todo_card_h() + CARD_GAP;
                if y >= notes_top && y <= notes_top + NOTES_H {
                    return (Kind::Cards, 200);
                }
                (Kind::Cards, usize::MAX)
            }
            Kind::Entry => {
                if y >= SH && y <= SH + ENTRY_H {
                    return (Kind::Entry, 0);
                }
                if y >= SH + ENTRY_H + ENTRY_GAP && y <= SH + ENTRY_H * 2.0 + ENTRY_GAP {
                    return (Kind::Entry, 1);
                }
                (Kind::Entry, usize::MAX)
            }
            Kind::Drawer => {
                if !self.st.drawer_open {
                    return (Kind::Drawer, usize::MAX);
                }
                if let Some(i) = self.drawer_cell_at(x, y) {
                    return (Kind::Drawer, i);
                }
                (Kind::Drawer, usize::MAX)
            }
            _ => (kind, usize::MAX),
        }
    }

    fn click(&mut self, kind: Kind, x: f32, y: f32) {
        let (_, idx) = self.hit_test(kind, x, y);
        match kind {
            Kind::Rail => {
                if idx == 100 {
                    self.toggle_drawer();
                } else if idx < self.st.apps.len() {
                    let path = self.st.apps[idx].1.clone();
                    sys::activate(&path);
                }
            }
            Kind::Cards => {
                if idx < self.st.todo.len() {
                    self.st.todo[idx].0 = !self.st.todo[idx].0;
                    sys::save_todo(&self.st.todo);
                    self.paint_kind(Kind::Cards);
                } else if idx == 200 {
                    let p = sys::notes_path();
                    sys::launch(&p.display().to_string());
                }
            }
            Kind::Entry => {
                if idx == 0 {
                    self.toggle_drawer();
                } else if idx == 1 {
                    self.organize_flow();
                }
            }
            Kind::Drawer => {
                if self.st.drawer_open {
                    if idx != usize::MAX && idx < self.st.drawer_items.len() {
                        let path = self.st.drawer_items[idx].1.clone();
                        sys::launch(&path);
                    }
                    self.close_drawer();
                }
            }
            _ => {}
        }
    }

    fn rail_h(&self) -> f32 {
        if let Some(p) = self.panels.iter().find(|p| p.kind == Kind::Rail) {
            if let Some(c) = &p.canvas {
                return c.h as f32 / self.st.scale;
            }
        }
        900.0
    }

    fn todo_card_h(&self) -> f32 {
        todo_h(self.st.todo.len())
    }

    fn ensure_drawer_canvas(&mut self) {
        if let Some(i) = self.panels.iter().position(|p| p.kind == Kind::Drawer) {
            if self.panels[i].canvas.is_some() {
                return;
            }
            unsafe {
                let mut cr = RECT::default();
                let _ = GetClientRect(self.panels[i].hwnd, &mut cr);
                let w = (cr.right - cr.left).max(1);
                let h = (cr.bottom - cr.top).max(1);
                let hwnd = self.panels[i].hwnd;
                if let Ok(mut c) = Canvas::new(&self.gfx, hwnd, self.st.scale, w, h) {
                    if let Some(gl) = self.glass.as_ref() {
                        let mut wr = RECT::default();
                        let _ = GetWindowRect(hwnd, &mut wr);
                        c.set_glass_region(gl, wr.left, wr.top, w, h);
                    }
                    self.panels[i].canvas = Some(c);
                }
            }
        }
    }

    fn drawer_hwnd(&self) -> Option<HWND> {
        self.panels.iter().find(|p| p.kind == Kind::Drawer).map(|p| p.hwnd)
    }

    /// 系统「显示动画」总开关关闭时走 reduced-motion 降级
    fn motion_ok() -> bool {
        let mut on = windows::core::BOOL(1);
        let r = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some(&mut on as *mut _ as *mut std::ffi::c_void),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        r.is_ok() && on.as_bool()
    }

    /// 面板贴着 Hub 按钮左下角生长：锚点固定，宽高各自独立插值，不做整体缩放
    fn pop_geometry(&self, h: f32) -> (f32, f32, f32, f32, f32) {
        let pw = self.st.pop_w.x.clamp(0.0, 1.0);
        let ph = self.st.pop_h.x.clamp(0.0, 1.0);
        let hub_l = (RAIL_W - RAIL_ICON) * 0.5;
        let hub_bottom = h - 20.0;
        let w = RAIL_ICON + (POP_W - RAIL_ICON) * pw;
        let hh = RAIL_ICON + (POP_H - RAIL_ICON) * ph;
        let radius = POP_R_MIN + (POP_R_MAX - POP_R_MIN) * pw;
        // 起点贴在 Hub 按钮左缘，长开后右移让开侧栏
        let left = hub_l + (POP_LEFT - hub_l) * pw;
        (left, hub_bottom - hh, left + w, hub_bottom, radius)
    }

    fn start_pop_anim(&mut self) {
        let Some(hwnd) = self.drawer_hwnd() else { return };
        if !Self::motion_ok() {
            self.st.pop_w = Spring { x: self.st.pop_target, v: 0.0 };
            self.st.pop_h = Spring { x: self.st.pop_target, v: 0.0 };
            self.st.pop_anim = false;
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ANIM);
            }
            if self.st.pop_target < 0.5 {
                self.finish_close();
            }
            return;
        }
        self.st.pop_last = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
        if !self.st.pop_anim {
            self.st.pop_anim = true;
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ANIM, ANIM_MS, None);
            }
        }
    }

    fn pop_tick(&mut self) {
        let now = unsafe { windows::Win32::System::SystemInformation::GetTickCount64() };
        let mut remain = ((now.saturating_sub(self.st.pop_last)) as f32 / 1000.0).clamp(0.0, 0.05);
        self.st.pop_last = now;
        let target = self.st.pop_target;
        // 固定 8ms 子步：不同刷新率下手感一致，中途反向时速度也连续
        while remain > 0.0 {
            let step = remain.min(0.008);
            self.st.pop_w.step(target, POP_OMEGA_W, POP_ZETA_W, step);
            self.st.pop_h.step(target, POP_OMEGA_H, POP_ZETA_H, step);
            remain -= step;
        }
        let settled = self.st.pop_w.settled(target) && self.st.pop_h.settled(target);
        if settled {
            self.st.pop_w = Spring { x: target, v: 0.0 };
            self.st.pop_h = Spring { x: target, v: 0.0 };
            self.st.pop_anim = false;
            if let Some(hwnd) = self.drawer_hwnd() {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ANIM);
                }
            }
        }
        self.paint_kind(Kind::Drawer);
        if settled && target < 0.5 {
            self.finish_close();
        }
    }

    fn finish_close(&mut self) {
        self.st.drawer_open = false;
        self.st.pop_target = 0.0;
        if let Some(p) = self.panels.iter_mut().find(|p| p.kind == Kind::Drawer) {
            unsafe {
                // 先清状态再放捕获，避免 WM_CAPTURECHANGED 反过来再触发一次关闭
                if windows::Win32::UI::Input::KeyboardAndMouse::GetCapture() == p.hwnd {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
                }
                let _ = ShowWindow(p.hwnd, SW_HIDE);
                place_on_desktop(p.hwnd);
            }
            p.canvas = None; // 收回结束才释放画布
        }
        // 弹层收起后把左下入口放回来
        if let Some(p) = self.panels.iter().find(|p| p.kind == Kind::Entry) {
            unsafe {
                let _ = ShowWindow(p.hwnd, SW_SHOWNOACTIVATE);
                place_on_desktop(p.hwnd);
            }
        }
    }

    fn toggle_drawer(&mut self) {
        if self.st.drawer_open {
            self.close_drawer();
        } else {
            self.ensure_drawer_canvas();
            log("popover open");
            self.st.drawer_items = sys::scan_apps();
            self.st.drawer_scroll = 0;
            self.st.drawer_open = true;
            self.st.pop_target = 1.0;
            if let Some(p) = self.panels.iter().find(|p| p.kind == Kind::Drawer) {
                unsafe {
                    let _ = SetWindowPos(p.hwnd, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    let _ = ShowWindow(p.hwnd, SW_SHOWNOACTIVATE);
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetCapture(p.hwnd);
                }
            }
            self.start_pop_anim();
            // 弹层盖住左下角时把入口面板藏起来，避免透出来
            if let Some(p) = self.panels.iter().find(|p| p.kind == Kind::Entry) {
                unsafe { let _ = ShowWindow(p.hwnd, SW_HIDE); }
            }
            self.paint_kind(Kind::Drawer);
        }
    }

    fn close_drawer(&mut self) {
        if !self.st.drawer_open {
            return;
        }
        log("popover close");
        self.st.pop_target = 0.0;
        self.start_pop_anim();
        if !self.st.pop_anim {
            self.paint_kind(Kind::Drawer);
        }
    }

    fn scroll_drawer(&mut self, delta: i32) {
        let rows = (self.st.drawer_items.len() + POP_COLS - 1) / POP_COLS;
        let max = rows.saturating_sub(POP_ROWS) as i32;
        let v = (self.st.drawer_scroll as i32 + delta).clamp(0, max);
        self.st.drawer_scroll = v as usize;
        self.paint_kind(Kind::Drawer);
    }

    fn drawer_cell_at(&self, x: f32, y: f32) -> Option<usize> {
        let p = self.panels.iter().find(|p| p.kind == Kind::Drawer)?;
        let c = p.canvas.as_ref()?;
        let h = c.h as f32 / self.st.scale;
        // 面板还在生长/收回时不吃点击，避免误触和"打空"
        if self.st.pop_w.x < 0.92 || self.st.pop_h.x < 0.92 {
            return None;
        }
        let (pl, pt, pr, pb, _) = self.pop_geometry(h);
        if x < pl || x > pr || y < pt || y > pb {
            return None;
        }
        let gx = pl + POP_PAD;
        let gy = pt + POP_HEAD;
        if x >= gx && y >= gy {
            let col = ((x - gx) / POP_CELL_W) as usize;
            let row = ((y - gy) / POP_CELL_H) as usize;
            if col < POP_COLS && row < POP_ROWS {
                let i = (self.st.drawer_scroll + row) * POP_COLS + col;
                if i < self.st.drawer_items.len() {
                    return Some(i);
                }
            }
        }
        None
    }

    // ---------- 绘制 ----------

    fn paint_kind(&mut self, kind: Kind) {
        if let Some(i) = self.panels.iter().position(|p| p.kind == kind) {
            self.paint(i);
        }
    }

    fn paint(&mut self, idx: usize) {
        let kind = self.panels[idx].kind;
        let mut canvas = match self.panels[idx].canvas.take() {
            Some(c) => c,
            None => return,
        };
        {
            log(&format!("paint {:?}", kind));
            let App { gfx, st, .. } = self;
            unsafe { canvas.begin() };
            match kind {
                Kind::Rail => paint_rail(gfx, &mut canvas, st),
                Kind::Clock => paint_clock(gfx, &canvas, st),
                Kind::Cards => paint_cards(gfx, &mut canvas, st),
                Kind::Entry => paint_entry(gfx, &mut canvas, st),
                Kind::Drawer => paint_drawer(gfx, &mut canvas, st),
            }
            unsafe { canvas.end() };
        }
        self.panels[idx].canvas = Some(canvas);
    }
}

fn shadow(c: &Canvas, l: f32, t: f32, r: f32, b: f32, radius: f32) {
    for (e, a) in [(14.0f32, 0.045f32), (10.0, 0.05), (6.0, 0.055), (3.0, 0.06)] {
        c.fill_round(l - e, t - e + 2.0, r + e, b + e + 2.0, radius + e, color(0.0, 0.0, 0.0, a));
    }
}

fn paint_rail(g: &mut Gfx, c: &mut Canvas, st: &State) {
    let h = c.h as f32 / st.scale;
    c.fill_round(-24.0, 0.0, RAIL_W, h, 22.0, rgba(0x0B0F16D9));
    c.draw_glass(g, -24.0, 0.0, RAIL_W, h, 22.0);
    c.fill_round(-24.0, 0.0, RAIL_W, h, 22.0, rgba(0x0A0E15B4));
    c.fill_rect(RAIL_W - 1.0, 0.0, RAIL_W, h, rgba(0xFFFFFF0D));

    let start = 22.0;
    for (i, (name, path)) in st.apps.iter().enumerate().take(7) {
        let ty = start + i as f32 * (RAIL_ICON + RAIL_GAP);
        let tx = (RAIL_W - RAIL_ICON) / 2.0;
        let hovered = st.hover == (Kind::Rail, i);
        let running = st.running.get(i).copied().unwrap_or(false);
        if hovered {
            c.fill_round(tx, ty, tx + RAIL_ICON, ty + RAIL_ICON, 13.0, rgba(0xFFFFFF12));
        }
        if running || hovered {
            let bar = if hovered { C_ACCENT } else { 0x7AA2FF88 };
            c.fill_round(0.0, ty + 14.0, 3.0, ty + 32.0, 1.5, rgba(bar));
        }
        c.icon_at(g, path, tx + 10.0, ty + 10.0, 26.0, name);

        if hovered {
            let lx = RAIL_W + 8.0;
            let ly = ty + 8.0;
            let w = 26.0 + name.chars().count() as f32 * 12.0;
            c.fill_round(lx, ly, lx + w, ly + 30.0, 9.0, rgba(0x141A24F5));
            c.stroke_round(lx, ly, lx + w, ly + 30.0, 9.0, rgba(0xFFFFFF18), 1.0);
            c.text_nowrap(g, name, lx + 12.0, ly + 4.0, lx + w - 8.0, ly + 30.0, 12.0, DWRITE_FONT_WEIGHT_NORMAL, rgba(C_TEXT));
        }
    }

    let gy = h - 66.0;
    let gx = (RAIL_W - RAIL_ICON) / 2.0;
    let hovered = st.hover == (Kind::Rail, 100);
    c.fill_round(gx, gy, gx + RAIL_ICON, gy + RAIL_ICON, 13.0, rgba(if hovered { 0xFFFFFF16 } else { 0xFFFFFF0E }));
    c.stroke_round(gx, gy, gx + RAIL_ICON, gy + RAIL_ICON, 13.0, rgba(0xFFFFFF1A), 1.0);
    let dc = rgba(0xA3B3CCFF);
    let bx = gx + 15.0;
    let by = gy + 15.0;
    for (dx, dy) in [(0.0, 0.0), (11.0, 0.0), (0.0, 11.0), (11.0, 11.0)] {
        c.fill_round(bx + dx, by + dy, bx + dx + 5.5, by + dy + 5.5, 1.5, dc);
    }

    if hovered {
        let lx = RAIL_W + 8.0;
        let ly = gy + 8.0;
        c.fill_round(lx, ly, lx + 96.0, ly + 30.0, 9.0, rgba(0x141A24F5));
        c.stroke_round(lx, ly, lx + 96.0, ly + 30.0, 9.0, rgba(0xFFFFFF18), 1.0);
        c.text_nowrap(g, "全部应用", lx + 12.0, ly + 4.0, lx + 92.0, ly + 30.0, 12.0, DWRITE_FONT_WEIGHT_NORMAL, rgba(C_TEXT));
    }
}

fn paint_clock(g: &mut Gfx, c: &Canvas, st: &State) {
    c.text_nowrap(g, &st.clock, 0.0, 0.0, 320.0, 56.0, 44.0, DWRITE_FONT_WEIGHT_LIGHT, rgba(0xEDF3FBFF));
    c.text_nowrap(g, &st.date, 2.0, 56.0, 320.0, 78.0, 11.5, DWRITE_FONT_WEIGHT_NORMAL, rgba(0x7F8DA2FF));
}

fn paint_cards(g: &mut Gfx, c: &mut Canvas, st: &State) {
    let th = todo_h(st.todo.len());
    let l = SH;
    let t = SH;
    let r = SH + CARD_W;

    shadow(c, l, t, r, t + th, 18.0);
    c.fill_round(l, t, r, t + th, 18.0, rgba(C_PANEL));
    c.draw_glass(g, l, t, r, t + th, 18.0);
    c.fill_round(l, t, r, t + th, 18.0, rgba(0x0C111ACC));
    c.stroke_round(l, t, r, t + th, 18.0, rgba(C_BORDER), 1.0);

    c.text_nowrap(g, "今日待办", l + CARD_PAD, t + 15.0, r - 100.0, t + 36.0, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(0xB9C6DAFF));
    let done = st.todo.iter().filter(|x| x.0).count();
    c.text_right(
        g,
        &format!("{}/{}", done, st.todo.len()),
        l + CARD_W - CARD_PAD - 60.0,
        t + 15.0,
        r - CARD_PAD,
        t + 36.0,
        10.5,
        DWRITE_FONT_WEIGHT_NORMAL,
        rgba(0x6F7D91FF),
    );

    for (i, (is_done, text)) in st.todo.iter().enumerate().take(7) {
        let ry = t + 46.0 + i as f32 * 30.0;
        let bx = l + CARD_PAD;
        let by = ry + 6.0;
        if *is_done {
            c.fill_round(bx, by, bx + 15.0, by + 15.0, 5.0, rgba(C_DONE));
            c.text_center(g, "✓", bx, by, bx + 15.0, by + 15.0, 9.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(0x0B0F15FF));
        } else {
            c.stroke_round(bx, by, bx + 15.0, by + 15.0, 5.0, rgba(0xFFFFFF38), 1.4);
        }
        let hovered = st.hover == (Kind::Cards, i);
        let col = if *is_done {
            C_FAINT
        } else if hovered {
            0xFFFFFFFF
        } else {
            0xD6DEEAFF
        };
        c.text_nowrap(g, text, bx + 24.0, ry + 2.0, r - CARD_PAD, ry + 26.0, 13.0, DWRITE_FONT_WEIGHT_NORMAL, rgba(col));
    }

    let nt = t + th + CARD_GAP;
    shadow(c, l, nt, r, nt + NOTES_H, 18.0);
    c.fill_round(l, nt, r, nt + NOTES_H, 18.0, rgba(C_PANEL));
    c.draw_glass(g, l, nt, r, nt + NOTES_H, 18.0);
    c.fill_round(l, nt, r, nt + NOTES_H, 18.0, rgba(0x0C111ACC));
    c.stroke_round(l, nt, r, nt + NOTES_H, 18.0, rgba(C_BORDER), 1.0);
    c.text_nowrap(g, "随笔", l + CARD_PAD, nt + 15.0, r - 120.0, nt + 36.0, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(0xB9C6DAFF));
    c.text(g, &st.notes, l + CARD_PAD, nt + 44.0, r - CARD_PAD, nt + NOTES_H - 30.0, 12.8, DWRITE_FONT_WEIGHT_NORMAL, rgba(0xC3CFE0FF));
    if st.hover == (Kind::Cards, 200) {
        c.stroke_round(l + 2.0, nt + 2.0, r - 2.0, nt + NOTES_H - 2.0, 16.0, rgba(0x7AA2FF33), 1.0);
    }
    c.text_nowrap(g, "点击编辑", l + CARD_PAD, nt + NOTES_H - 26.0, r - 160.0, nt + NOTES_H - 8.0, 10.0, DWRITE_FONT_WEIGHT_NORMAL, rgba(0x5B6779FF));
    c.text_right(g, "自动保存", l + CARD_W - CARD_PAD - 120.0, nt + NOTES_H - 26.0, r - CARD_PAD, nt + NOTES_H - 8.0, 10.0, DWRITE_FONT_WEIGHT_NORMAL, rgba(0x5B6779FF));
}

fn paint_entry(g: &mut Gfx, c: &mut Canvas, st: &State) {
    let l = SH;
    let r = SH + ENTRY_W;
    let t1 = SH;
    let t2 = SH + ENTRY_H + ENTRY_GAP;
    let rows = [
        (t1, "全部应用", format!("{} 个程序 · 点一下展开", st.drawer_items.len())),
        (t2, "文件收纳", "D:\\Desk · 桌面文件收进这里".to_string()),
    ];

    for (i, (t, title, sub)) in rows.iter().enumerate() {
        let hovered = st.hover == (Kind::Entry, i);
        let bg = if hovered { 0xFFFFFF0F } else { 0xFFFFFF08 };
        c.fill_round(l, *t, r, *t + ENTRY_H, 16.0, rgba(bg));
        c.draw_glass(g, l, *t, r, *t + ENTRY_H, 16.0);
        c.fill_round(l, *t, r, *t + ENTRY_H, 16.0, rgba(0x0D121BC0));
        c.stroke_round(l, *t, r, *t + ENTRY_H, 16.0, rgba(0xFFFFFF16), 1.0);

        let ix = l + 10.0;
        let iy = *t + 10.0;
        c.fill_round(ix, iy, ix + 34.0, iy + 34.0, 11.0, rgba(0x7AA2FF26));
        c.stroke_round(ix, iy, ix + 34.0, iy + 34.0, 11.0, rgba(0x7AA2FF42), 1.0);
        let dot = rgba(0x9DB9FFFF);
        if i == 0 {
            for (dx, dy) in [(0.0, 0.0), (9.0, 0.0), (0.0, 9.0), (9.0, 9.0)] {
                c.fill_round(ix + 8.0 + dx, iy + 8.0 + dy, ix + 13.0 + dx, iy + 13.0 + dy, 1.5, dot);
            }
        } else {
            c.fill_round(ix + 8.0, iy + 10.0, ix + 26.0, iy + 24.0, 2.5, dot);
            c.fill_rect(ix + 9.0, iy + 12.5, ix + 25.0, iy + 14.5, rgba(0x7AA2FF66));
        }

        c.text_nowrap(g, title, ix + 46.0, *t + 9.0, r - 12.0, *t + 30.0, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, rgba(C_TEXT));
        c.text_nowrap(g, sub, ix + 46.0, *t + 30.0, r - 12.0, *t + 48.0, 10.0, DWRITE_FONT_WEIGHT_NORMAL, rgba(0x7A8798FF));
    }
    let _ = C_DIM;
}

fn paint_drawer(g: &mut Gfx, c: &mut Canvas, st: &State) {
    let w = c.w as f32 / st.scale;
    let h = c.h as f32 / st.scale;
    // 只留 1/255 的黑：肉眼不可见，但让整块区域仍能接住"点空白关闭"
    c.fill_rect(0.0, 0.0, w, h, color(0.0, 0.0, 0.0, 3.0 / 255.0));

    let pw = st.pop_w.x.clamp(0.0, 1.0);
    let ph = st.pop_h.x.clamp(0.0, 1.0);
    if pw <= 0.0 && ph <= 0.0 {
        return;
    }

    let hub_l = (RAIL_W - RAIL_ICON) * 0.5;
    let hub_bottom = h - 20.0;
    let panel_w = RAIL_ICON + (POP_W - RAIL_ICON) * pw;
    let panel_h = RAIL_ICON + (POP_H - RAIL_ICON) * ph;
    let l = hub_l + (POP_LEFT - hub_l) * pw;
    let t = hub_bottom - panel_h;
    let r = l + panel_w;
    let b = hub_bottom;
    // 圆角跟着宽度进度走：起手是按钮的 13，长成面板时收到 22
    let radius = POP_R_MIN + (POP_R_MAX - POP_R_MIN) * pw;
    let grow = ease_out_cubic(ph);

    // 阴影用四层圆角叠加，不做模糊，尺寸随面板一起长
    for (e, a) in [(16.0f32, 0.05f32), (11.0, 0.055), (6.0, 0.06), (3.0, 0.07)] {
        c.fill_round(l - e, t - e + 3.0, r + e, b + e + 3.0, radius + e, color(0.0, 0.0, 0.0, a * (0.3 + 0.7 * grow)));
    }
    c.fill_round(l, t, r, b, radius, color(0.067, 0.090, 0.122, 0.70 + 0.28 * grow));
    c.draw_glass(g, l, t, r, b, radius);
    c.fill_round(l, t, r, b, radius, color(0.055, 0.075, 0.105, 0.42 + 0.38 * grow));
    c.stroke_round(l, t, r, b, radius, color(1.0, 1.0, 1.0, 0.10 * grow), 1.0);

    // 内容裁进面板：生长过程中图标不会漏到框外
    c.push_clip(l + 1.0, t + 1.0, r - 1.0, b - 1.0);

    let head = clamp01((ph - 0.22) / 0.30);
    if head > 0.01 {
        c.text_nowrap(
            g,
            "全部应用",
            l + POP_PAD,
            t + 22.0,
            l + POP_PAD + 280.0,
            t + 50.0,
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            color(0.91, 0.93, 0.96, head),
        );
        if pw > 0.62 {
        c.text_right(
            g,
            &format!("共 {} 项 · 滚轮翻页 · 点空白关闭", st.drawer_items.len()),
            (r - 380.0).max(l + POP_PAD + 120.0),
            t + 24.0,
            r - POP_PAD,
            t + 46.0,
            10.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            color(0.44, 0.49, 0.57, head),
        );
        }
    }

    let gx = l + POP_PAD;
    let gy = t + POP_HEAD;
    for row in 0..POP_ROWS {
        for col in 0..POP_COLS {
            let i = (st.drawer_scroll + row) * POP_COLS + col;
            if i >= st.drawer_items.len() {
                continue;
            }
            // 相位差错落：越靠后的格子进场越晚，但共用同一条弹簧进度
            let local = ease_out_cubic((ph - 0.30 - i as f32 * POP_STAGGER) / POP_ITEM_DUR);
            if local <= 0.004 {
                continue;
            }
            let (name, path) = &st.drawer_items[i];
            let x = gx + col as f32 * POP_CELL_W;
            let y = gy + row as f32 * POP_CELL_H + (1.0 - local) * 10.0;
            if st.hover == (Kind::Drawer, i) && local > 0.9 {
                c.fill_round(x + 2.0, y + 2.0, x + POP_CELL_W - 6.0, y + POP_CELL_H - 6.0, 14.0, color(1.0, 1.0, 1.0, 0.06));
            }
            c.icon_at_a(g, path, x + (POP_CELL_W - 44.0) / 2.0, y + 14.0, 44.0, name, local);
            let short: String = if name.chars().count() > 10 {
                let mut t: String = name.chars().take(9).collect();
                while t.ends_with(' ') || t.ends_with('-') {
                    t.pop();
                }
                t.push('…');
                t
            } else {
                name.clone()
            };
            c.text_center(
                g,
                &short,
                x + 2.0,
                y + 66.0,
                x + POP_CELL_W - 6.0,
                y + 92.0,
                10.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                color(0.78, 0.82, 0.87, local * 0.95),
            );
        }
    }

    c.pop_clip();
}














































