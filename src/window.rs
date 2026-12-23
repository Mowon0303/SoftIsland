use crate::agents::AgentMonitor;
use crate::gpu::GpuMonitor;
use crate::media::{MediaCommand, MediaMonitor};
use crate::models::{
    AgentKind, AgentRunState, AgentSnapshot, AppConfig, FilterMode, GpuSnapshot, IdleMode,
    IslandNotification, LayoutMode, MediaSnapshot, ThemeMode,
};
use crate::notifications::{create_demo_notification, matches_filter, NotificationWatcher};
use crate::renderer::{
    DashboardTab, GpuRenderer, HitAction, HitZone, RenderInput, VisualState, DOCK_EDGE_PAD,
    WIN_DIP_H, WIN_DIP_W,
};
use crate::spring::SpringValue;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{w, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, CreateRoundRectRgn, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, HGDIOBJ, HMONITOR, MONITORINFO,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ,
};
use windows::Win32::UI::HiDpi::{
    GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    MDT_EFFECTIVE_DPI,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconIndirect, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowRect, KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetCursor, SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow,
    TrackPopupMenuEx, TranslateMessage, CS_DBLCLKS, HICON, HWND_TOPMOST, ICONINFO, IDC_HAND,
    IDC_SIZEALL, LWA_ALPHA, MF_CHECKED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_HIDE, SW_SHOWNOACTIVATE, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP,
    WM_TIMER, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const WM_CANCELMODE: u32 = 0x001F;
const WM_MOUSEACTIVATE: u32 = 0x0021;
const WM_CAPTURECHANGED: u32 = 0x0215;
const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_DPICHANGED: u32 = 0x02E0;
const MA_NOACTIVATE: isize = 3;
const MK_LBUTTON: usize = 0x0001;

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_BG_EVENT: u32 = WM_APP + 2;
const WM_APP_VSYNC: u32 = WM_APP + 3;
const WM_APP_SHOW_MENU: u32 = WM_APP + 4;
const MENU_KIND_CAPSULE: usize = 0;
const MENU_KIND_TRAY: usize = 1;
const MENU_KIND_TOGGLES: usize = 2;
const TIMER_PULSE: usize = 2;
const TIMER_STARTUP: usize = 3;
const TIMER_HOVER: usize = 4;

const CF_UNICODETEXT: u32 = 13;

// Menu command IDs
const CMD_AGENTS: u32 = 1001;
const CMD_MESSAGES: u32 = 1002;
const CMD_DEMO: u32 = 1003;
const CMD_AGENT_ALERTS: u32 = 1004;
const CMD_SHOW_AGY: u32 = 1005;
const CMD_SHOW_CODEX: u32 = 1006;
const CMD_SHOW_CLAUDE: u32 = 1007;
const CMD_SHOW_GROK: u32 = 1008;
const CMD_SHOW_GROK_SUB: u32 = 1009;
const CMD_SHOW_STREAM: u32 = 1015;
const CMD_SHOW_ALL_ITEMS: u32 = 1016;
const CMD_SHOW_MEDIA: u32 = 1017;
const CMD_SHOW_GPU: u32 = 1018;
const CMD_FILTER_0: u32 = 1010;
const CMD_FILTER_1: u32 = 1011;
const CMD_FILTER_2: u32 = 1012;
const CMD_IDLE_0: u32 = 1020;
const CMD_IDLE_1: u32 = 1021;
const CMD_LAYOUT_HORIZ: u32 = 1025;
const CMD_LAYOUT_VERT: u32 = 1026;
const CMD_DOCK_RIGHT: u32 = 1027;
const CMD_DOCK_LEFT: u32 = 1028;
const CMD_HOVER_EXPAND: u32 = 1029;
const CMD_THEME_0: u32 = 1030;
const CMD_THEME_1: u32 = 1031;
const CMD_THEME_2: u32 = 1032;
const CMD_MON_0: u32 = 1040;
const CMD_MON_1: u32 = 1041;
const CMD_MON_2: u32 = 1042;
const CMD_RESET_POS: u32 = 1045;
const CMD_DUR_4: u32 = 1054;
const CMD_DUR_6: u32 = 1056;
const CMD_DUR_10: u32 = 1060;
const CMD_OPEN_WIN_NOTIF: u32 = 1070;
const CMD_OPEN_PHONE: u32 = 1071;
const CMD_AUTOSTART: u32 = 1072;
const CMD_DISMISS: u32 = 1080;
const CMD_EXIT: u32 = 1099;

pub enum BgEvent {
    Notifications(Vec<IslandNotification>),
    Agents(Vec<AgentSnapshot>),
    AgentAlert(IslandNotification),
    Media(MediaSnapshot),
    Gpu(GpuSnapshot),
}

struct VsyncControl {
    state: Mutex<(bool, bool)>, // (active, stop)
    cvar: Condvar,
    pending: AtomicBool,
}

impl VsyncControl {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new((false, false)),
            cvar: Condvar::new(),
            pending: AtomicBool::new(false),
        })
    }

    fn set_active(&self, active: bool) {
        if let Ok(mut g) = self.state.lock() {
            if g.0 != active {
                g.0 = active;
                if active {
                    self.cvar.notify_one();
                }
            }
        }
    }

    fn shutdown(&self) {
        if let Ok(mut g) = self.state.lock() {
            g.1 = true;
            g.0 = false;
            self.cvar.notify_one();
        }
    }
}

struct AppState {
    visual_hwnd: HWND,
    input_hwnd: HWND,
    tray_icon: HICON,
    config: AppConfig,
    renderer: GpuRenderer,
    vsync: Arc<VsyncControl>,
    bg_queue: Arc<Mutex<VecDeque<BgEvent>>>,
    agent_monitor: Option<AgentMonitor>,
    media_monitor: Option<MediaMonitor>,
    _gpu_monitor: Option<GpuMonitor>,
    _notif_watcher: Option<NotificationWatcher>,

    // Position & DPI
    win_phys_x: i32,
    win_phys_y: i32,
    dpi_scale: f32,
    last_input_rect_phys: (i32, i32, i32, i32, i32),
    last_input_rgn_size: (i32, i32, i32),
    last_cap_rect_dip: D2D_RECT_F,

    // Data
    agents: Vec<AgentSnapshot>,
    media: MediaSnapshot,
    gpu: GpuSnapshot,
    last_agent_sig: String,
    history: Vec<IslandNotification>,
    toast_queue: VecDeque<IslandNotification>,
    current_toast: Option<IslandNotification>,
    demo_counter: usize,

    // Visual & animation state
    state: VisualState,
    tab: DashboardTab,
    is_hovered: bool,
    tracking_leave: bool,
    vsync_running: bool,
    pulse_timer_on: bool,
    hover_timer_on: bool,
    hover_expand_at: Option<Instant>,
    hover_collapse_at: Option<Instant>,
    resize_grace_until: Option<Instant>,
    dashboard_locked_top: Option<f64>,
    hover_suppress_until_leave: bool,
    dashboard_pinned: bool,
    menu_open: bool,
    last_tick: Instant,
    pulse_phase: f64,
    pulse_alpha: f32,
    eq_phase: f64,

    // FPS measurement (for live diagnostics when --bench-fps is passed)
    bench_fps: bool,
    bench_frames: u32,
    bench_start: Option<Instant>,

    w: SpringValue,
    h: SpringValue,
    r: SpringValue,
    y: SpringValue,
    opacity: SpringValue,
    content_opacity: SpringValue,
    content_scale: SpringValue,
    tab_slide: SpringValue,
    dash_scroll_spring: SpringValue,
    dash_scroll_target: f64,
    dash_scrollable_h: f32,
    toast_body_scroll: f32,
    toast_body_scrollable_h: f32,
    scroll_thumb_fade: f64,
    desired_pill_w: f32,
    desired_pill_h: f32,
    desired_dash_h: f32,

    remaining_secs: f64,
    total_duration_secs: f64,
    glow_pulse: f64,
    content_reveal_delay: f64,
    otp_copied_until: Option<Instant>,

    // Drag & Click
    hits: Vec<HitZone>,
    hovered_hit: Option<HitAction>,
    pressed_hit: Option<HitAction>,
    mouse_down: bool,
    is_dragging: bool,
    drag_start_cursor: POINT,
    drag_start_win: POINT,
    down_hit: Option<HitAction>,
    last_collapse_at: Option<Instant>,

    // Startup flags
    open_agents_on_start: bool,
    preview_on_start: bool,
}

thread_local! {
    static STATE: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

pub fn run_app(
    silent: bool,
    open_agents: bool,
    preview: bool,
    bench_fps: bool,
    force_vertical: bool,
    force_horizontal: bool,
) -> windows::core::Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);

        let hinst = GetModuleHandleW(None)?;

        // 1. Visual-only click-through DirectComposition GPU window
        let vis_cls = w!("SoftIslandVisualGpuClass");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(visual_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: vis_cls,
            ..Default::default()
        });

        // 2. Invisible rounded input/hit-test & tray window tightly fitted to capsule bounds
        let inp_cls = w!("SoftIslandInputClass");
        RegisterClassExW(&WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_DBLCLKS,
            lpfnWndProc: Some(input_wnd_proc),
            hInstance: hinst.into(),
            hCursor: LoadCursorW(None, IDC_HAND).unwrap_or_default(),
            lpszClassName: inp_cls,
            ..Default::default()
        });

        let mut config = AppConfig::load();
        if force_vertical {
            config.layout_mode = LayoutMode::VerticalDock as i32;
            config.save();
        } else if force_horizontal {
            config.layout_mode = LayoutMode::HorizontalTop as i32;
            config.save();
        }
        let init_scale = initial_monitor_dpi(&config);
        let init_pw = (WIN_DIP_W * init_scale).round() as i32;
        let init_ph = (WIN_DIP_H * init_scale).round() as i32;

        let visual_hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_TRANSPARENT,
            vis_cls,
            w!("SoftIslandVisual"),
            WS_POPUP,
            0,
            0,
            init_pw,
            init_ph,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;

        let input_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            inp_cls,
            w!("SoftIsland"),
            WS_POPUP,
            0,
            0,
            100,
            30,
            None,
            None,
            Some(hinst.into()),
            None,
        )?;
        // Alpha = 1/255: completely invisible to the eye, zero GDI blit overhead, yet 100% catches mouse!
        let _ = SetLayeredWindowAttributes(input_hwnd, COLORREF(0), 1, LWA_ALPHA);

        let renderer = GpuRenderer::new(visual_hwnd, init_scale)?;
        let tray_icon = create_pill_hicon();
        add_tray_icon(input_hwnd, tray_icon);

        // Start native DwmFlush VSync thread (0.00% CPU when idle, exact 165Hz/280Hz when active!)
        let vsync = VsyncControl::new();
        let vsync_bg = vsync.clone();
        let input_hwnd_raw = input_hwnd.0 as isize;
        thread::spawn(move || loop {
            {
                let mut g = vsync_bg.state.lock().unwrap();
                while !g.0 && !g.1 {
                    g = vsync_bg.cvar.wait(g).unwrap();
                }
                if g.1 {
                    break;
                }
            }
            // Wait for the EXACT hardware DWM VSync (165Hz on DISPLAY1, 280Hz on DISPLAY2!)
            if DwmFlush().is_err() {
                thread::sleep(Duration::from_millis(6));
            }
            if !vsync_bg.pending.swap(true, Ordering::AcqRel) {
                let _ = PostMessageW(
                    Some(HWND(input_hwnd_raw as _)),
                    WM_APP_VSYNC,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        });

        let bg_queue = Arc::new(Mutex::new(VecDeque::<BgEvent>::new()));

        let q_notif = bg_queue.clone();
        let (notif_watcher, initial_history) = NotificationWatcher::start(move |fresh| {
            if let Ok(mut q) = q_notif.lock() {
                q.push_back(BgEvent::Notifications(fresh));
            }
            let _ = PostMessageW(
                Some(HWND(input_hwnd_raw as _)),
                WM_APP_BG_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        });

        let q_upd = bg_queue.clone();
        let q_alert = bg_queue.clone();
        let (agent_monitor, initial_agents) = AgentMonitor::start(
            &initial_history,
            move |snaps| {
                if let Ok(mut q) = q_upd.lock() {
                    q.push_back(BgEvent::Agents(snaps));
                }
                let _ = PostMessageW(
                    Some(HWND(input_hwnd_raw as _)),
                    WM_APP_BG_EVENT,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
            move |alert| {
                if let Ok(mut q) = q_alert.lock() {
                    q.push_back(BgEvent::AgentAlert(alert));
                }
                let _ = PostMessageW(
                    Some(HWND(input_hwnd_raw as _)),
                    WM_APP_BG_EVENT,
                    WPARAM(0),
                    LPARAM(0),
                );
            },
        );

        let q_media = bg_queue.clone();
        let media_monitor = MediaMonitor::start(move |m| {
            if let Ok(mut q) = q_media.lock() {
                q.push_back(BgEvent::Media(m));
            }
            let _ = PostMessageW(
                Some(HWND(input_hwnd_raw as _)),
                WM_APP_BG_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        });

        let q_gpu = bg_queue.clone();
        let (gpu_monitor, initial_gpu) = GpuMonitor::start(move |g| {
            if let Ok(mut q) = q_gpu.lock() {
                q.push_back(BgEvent::Gpu(g));
            }
            let _ = PostMessageW(
                Some(HWND(input_hwnd_raw as _)),
                WM_APP_BG_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        });

        let mut app = AppState {
            visual_hwnd,
            input_hwnd,
            tray_icon,
            config,
            renderer,
            vsync,
            bg_queue,
            agent_monitor: Some(agent_monitor),
            media_monitor: Some(media_monitor),
            _gpu_monitor: Some(gpu_monitor),
            _notif_watcher: Some(notif_watcher),
            win_phys_x: 0,
            win_phys_y: 0,
            dpi_scale: init_scale,
            last_input_rect_phys: (0, 0, 0, 0, 0),
            last_input_rgn_size: (0, 0, 0),
            last_cap_rect_dip: D2D_RECT_F::default(),
            agents: initial_agents,
            media: MediaSnapshot::default(),
            gpu: initial_gpu,
            last_agent_sig: String::new(),
            history: Vec::new(),
            toast_queue: VecDeque::new(),
            current_toast: None,
            demo_counter: 0,
            state: VisualState::Hidden,
            tab: DashboardTab::Agents,
            is_hovered: false,
            tracking_leave: false,
            vsync_running: false,
            pulse_timer_on: false,
            hover_timer_on: false,
            hover_expand_at: None,
            hover_collapse_at: None,
            resize_grace_until: None,
            dashboard_locked_top: None,
            hover_suppress_until_leave: false,
            dashboard_pinned: false,
            menu_open: false,
            last_tick: Instant::now(),
            pulse_phase: 0.0,
            pulse_alpha: 1.0,
            eq_phase: 0.0,
            bench_fps,
            bench_frames: 0,
            bench_start: None,
            w: SpringValue::new(110.0, 265.0, 24.5),
            h: SpringValue::new(26.0, 265.0, 24.5),
            r: SpringValue::new(13.0, 265.0, 25.0),
            y: SpringValue::new(-30.0, 245.0, 23.0),
            opacity: SpringValue::new(0.0, 220.0, 26.0),
            content_opacity: SpringValue::new(0.0, 210.0, 24.0),
            content_scale: SpringValue::new(0.93, 270.0, 24.5),
            tab_slide: SpringValue::new(0.0, 320.0, 27.5),
            dash_scroll_spring: SpringValue::new(0.0, 210.0, 25.0),
            dash_scroll_target: 0.0,
            dash_scrollable_h: 0.0,
            toast_body_scroll: 0.0,
            toast_body_scrollable_h: 0.0,
            scroll_thumb_fade: 0.0,
            desired_pill_w: 196.0,
            desired_pill_h: 252.0,
            desired_dash_h: 432.0,
            remaining_secs: 0.0,
            total_duration_secs: 6.0,
            glow_pulse: 0.0,
            content_reveal_delay: 0.0,
            otp_copied_until: None,
            hits: Vec::new(),
            hovered_hit: None,
            pressed_hit: None,
            mouse_down: false,
            is_dragging: false,
            drag_start_cursor: POINT::default(),
            drag_start_win: POINT::default(),
            down_hit: None,
            last_collapse_at: None,
            open_agents_on_start: open_agents,
            preview_on_start: preview,
        };

        app.seed_history(initial_history);
        app.recenter_window();
        if IdleMode::from_i32(app.config.idle_mode) == IdleMode::SubtlePill {
            app.enter_state(VisualState::SubtlePill, false);
        }

        if !silent && (open_agents || preview) {
            SetTimer(Some(input_hwnd), TIMER_STARTUP, 300, None);
        }

        STATE.with(|s| *s.borrow_mut() = Some(app));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        STATE.with(|s| {
            if let Some(mut st) = s.borrow_mut().take() {
                st.vsync.shutdown();
                remove_tray_icon(st.input_hwnd);
                let _ = DestroyIcon(st.tray_icon);
                let _ = DestroyWindow(st.visual_hwnd);
                st.agent_monitor = None;
                st.media_monitor = None;
                st._gpu_monitor = None;
                st._notif_watcher = None;
            }
        });
    }
    Ok(())
}

impl AppState {
    fn seed_history(&mut self, items: Vec<IslandNotification>) {
        let mode = FilterMode::from_i32(self.config.filter_mode);
        self.history.clear();
        for n in items {
            let lower = n.primary_id.to_ascii_lowercase();
            let is_agent = lower.contains("grok bot")
                || lower.contains("openai.codex")
                || lower.contains("antigravity");
            if is_agent || matches_filter(&n, mode) {
                self.history.push(n);
            }
        }
        self.history.truncate(40);
    }

    fn layout_mode(&self) -> LayoutMode {
        LayoutMode::from_i32(self.config.layout_mode)
    }

    fn dock_on_left(&self) -> bool {
        self.config.vertical_dock_side == 1
    }

    fn hover_expand_active(&self) -> bool {
        self.layout_mode() == LayoutMode::VerticalDock && self.config.hover_expand_enabled
    }

    fn update_hover_timer(&mut self) {
        let need = self.hover_expand_at.is_some() || self.hover_collapse_at.is_some();
        if need {
            if !self.hover_timer_on {
                unsafe {
                    SetTimer(Some(self.input_hwnd), TIMER_HOVER, 40, None);
                }
                self.hover_timer_on = true;
            }
        } else if self.hover_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.input_hwnd), TIMER_HOVER);
            }
            self.hover_timer_on = false;
        }
    }

    fn cancel_hover_timers(&mut self) {
        self.hover_expand_at = None;
        self.hover_collapse_at = None;
        self.update_hover_timer();
    }

    fn on_hover_timer(&mut self) {
        let now = Instant::now();
        let cursor_inside = unsafe {
            let mut cur = POINT::default();
            let mut ir = RECT::default();
            GetCursorPos(&mut cur).is_ok()
                && GetWindowRect(self.input_hwnd, &mut ir).is_ok()
                && cur.x >= ir.left
                && cur.x <= ir.right
                && cur.y >= ir.top
                && cur.y <= ir.bottom
        };

        if let Some(due) = self.hover_expand_at {
            if !cursor_inside
                || self.state != VisualState::SubtlePill
                || self.is_dragging
                || self.menu_open
                || !self.hover_expand_active()
            {
                self.hover_expand_at = None;
            } else if now >= due {
                self.hover_expand_at = None;
                self.open_dashboard_inner(DashboardTab::Agents, false);
            }
        }

        if let Some(due) = self.hover_collapse_at {
            if cursor_inside
                || self.state != VisualState::Dashboard
                || self.dashboard_pinned
                || self.is_dragging
                || self.menu_open
                || !self.hover_expand_active()
            {
                self.hover_collapse_at = None;
            } else if now >= due {
                self.hover_collapse_at = None;
                self.return_to_idle();
            }
        }

        self.update_hover_timer();
    }

    fn switch_layout_mode(&mut self, next: LayoutMode) {
        self.config.layout_mode = next as i32;
        self.config.save();
        self.cancel_hover_timers();
        self.dashboard_locked_top = None;
        self.hover_suppress_until_leave = false;
        self.dashboard_pinned = false;
        self.recenter_window();
        self.update_targets();
        self.render_now();
        self.sync_input_window_to_capsule(true);
        self.start_vsync();
    }

    fn recenter_window(&mut self) {
        if self.is_dragging {
            return;
        }
        unsafe {
            if self.layout_mode() == LayoutMode::VerticalDock {
                if self.config.vertical_use_custom_pos {
                    let pt = POINT {
                        x: self.config.vertical_anchor_x,
                        y: self.config.vertical_center_y,
                    };
                    let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONULL);
                    if !hmon.is_invalid() {
                        let scale = monitor_dpi_scale(hmon);
                        let scale_changed = (scale - self.dpi_scale).abs() > 0.01;
                        self.dpi_scale = scale;
                        let phys_w = (WIN_DIP_W * scale).round() as i32;
                        let phys_h = (WIN_DIP_H * scale).round() as i32;
                        let anchor_off = if self.dock_on_left() {
                            (DOCK_EDGE_PAD * scale).round() as i32
                        } else {
                            ((WIN_DIP_W - DOCK_EDGE_PAD) * scale).round() as i32
                        };
                        self.win_phys_x = self.config.vertical_anchor_x - anchor_off;
                        self.win_phys_y = self.config.vertical_center_y - phys_h / 2;
                        let _ = SetWindowPos(
                            self.visual_hwnd,
                            Some(HWND_TOPMOST),
                            self.win_phys_x,
                            self.win_phys_y,
                            phys_w,
                            phys_h,
                            SWP_NOACTIVATE,
                        );
                        self.sync_input_window_to_capsule(scale_changed);
                        return;
                    }
                    self.config.vertical_use_custom_pos = false;
                }

                let hmon = resolve_target_monitor(self.config.monitor_mode);
                if !hmon.is_invalid() {
                    let mut mi = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                        let scale = monitor_dpi_scale(hmon);
                        let scale_changed = (scale - self.dpi_scale).abs() > 0.01;
                        self.dpi_scale = scale;
                        let phys_w = (WIN_DIP_W * scale).round() as i32;
                        let phys_h = (WIN_DIP_H * scale).round() as i32;
                        let edge_margin = (10.0 * scale).round() as i32;
                        self.win_phys_x = if self.dock_on_left() {
                            mi.rcWork.left + edge_margin - (DOCK_EDGE_PAD * scale).round() as i32
                        } else {
                            mi.rcWork.right
                                - edge_margin
                                - ((WIN_DIP_W - DOCK_EDGE_PAD) * scale).round() as i32
                        };
                        self.win_phys_y =
                            mi.rcWork.top + ((mi.rcWork.bottom - mi.rcWork.top) - phys_h) / 2;
                        let _ = SetWindowPos(
                            self.visual_hwnd,
                            Some(HWND_TOPMOST),
                            self.win_phys_x,
                            self.win_phys_y,
                            phys_w,
                            phys_h,
                            SWP_NOACTIVATE,
                        );
                        self.sync_input_window_to_capsule(scale_changed);
                    }
                }
                return;
            }

            if self.config.use_custom_position {
                let cap_mid_y = ((self.config.top_margin as f32 + 18.0) * self.dpi_scale.max(0.5))
                    .round() as i32;
                let pt = POINT {
                    x: self.config.custom_center_x,
                    y: self.config.custom_top_y + cap_mid_y,
                };
                let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONULL);
                if !hmon.is_invalid() {
                    let scale = monitor_dpi_scale(hmon);
                    let scale_changed = (scale - self.dpi_scale).abs() > 0.01;
                    self.dpi_scale = scale;
                    let phys_w = (WIN_DIP_W * scale).round() as i32;
                    let phys_h = (WIN_DIP_H * scale).round() as i32;
                    self.win_phys_x = self.config.custom_center_x - phys_w / 2;
                    self.win_phys_y = self.config.custom_top_y;
                    let _ = SetWindowPos(
                        self.visual_hwnd,
                        Some(HWND_TOPMOST),
                        self.win_phys_x,
                        self.win_phys_y,
                        phys_w,
                        phys_h,
                        SWP_NOACTIVATE,
                    );
                    self.sync_input_window_to_capsule(scale_changed);
                    return;
                }
                self.config.use_custom_position = false;
            }

            let hmon = resolve_target_monitor(self.config.monitor_mode);
            if !hmon.is_invalid() {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    let scale = monitor_dpi_scale(hmon);
                    let scale_changed = (scale - self.dpi_scale).abs() > 0.01;
                    self.dpi_scale = scale;
                    let phys_w = (WIN_DIP_W * scale).round() as i32;
                    let phys_h = (WIN_DIP_H * scale).round() as i32;
                    self.win_phys_x =
                        mi.rcMonitor.left + ((mi.rcMonitor.right - mi.rcMonitor.left) - phys_w) / 2;
                    self.win_phys_y = mi.rcMonitor.top;
                    let _ = SetWindowPos(
                        self.visual_hwnd,
                        Some(HWND_TOPMOST),
                        self.win_phys_x,
                        self.win_phys_y,
                        phys_w,
                        phys_h,
                        SWP_NOACTIVATE,
                    );
                    self.sync_input_window_to_capsule(scale_changed);
                }
            }
        }
    }

    fn sync_input_window_to_capsule(&mut self, force: bool) {
        if self.state == VisualState::Hidden {
            return;
        }
        let cr = self.last_cap_rect_dip;
        let w_dip = cr.right - cr.left;
        let h_dip = cr.bottom - cr.top;
        if w_dip < 10.0 || h_dip < 10.0 {
            return;
        }
        let sc = self.dpi_scale;
        let px = self.win_phys_x + (cr.left * sc).floor() as i32;
        let py = self.win_phys_y + (cr.top * sc).floor() as i32;
        let pw = (w_dip * sc).ceil() as i32;
        let ph = (h_dip * sc).ceil() as i32;
        let pr = ((self.r.value as f32).min(w_dip * 0.5).min(h_dip * 0.5) * sc).round() as i32;

        let key = (px, py, pw, ph, pr);
        if !force && key == self.last_input_rect_phys {
            return;
        }
        self.last_input_rect_phys = key;

        unsafe {
            let _ = SetWindowPos(
                self.input_hwnd,
                Some(HWND_TOPMOST),
                px,
                py,
                pw,
                ph,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let rgn_key = (pw, ph, pr);
            if force || rgn_key != self.last_input_rgn_size {
                self.last_input_rgn_size = rgn_key;
                let rgn = CreateRoundRectRgn(0, 0, pw + 1, ph + 1, pr * 2, pr * 2);
                if !rgn.is_invalid() {
                    // Windows owns `rgn` after SetWindowRgn succeeds
                    let _ = SetWindowRgn(self.input_hwnd, Some(rgn), false);
                }
            }
        }
    }

    fn ensure_visible_topmost(&mut self) {
        unsafe {
            let _ = ShowWindow(self.visual_hwnd, SW_SHOWNOACTIVATE);
            let _ = ShowWindow(self.input_hwnd, SW_SHOWNOACTIVATE);
            let _ = SetWindowPos(
                self.visual_hwnd,
                Some(HWND_TOPMOST),
                self.win_phys_x,
                self.win_phys_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.sync_input_window_to_capsule(true);
    }

    fn start_vsync(&mut self) {
        if !self.vsync_running {
            self.last_tick = Instant::now();
            self.vsync_running = true;
            self.vsync.set_active(true);
        }
    }

    fn stop_vsync(&mut self) {
        if self.vsync_running {
            self.vsync_running = false;
            self.vsync.set_active(false);
        }
    }

    fn any_agent_pulsing(&self) -> bool {
        let agent_pulse = self.state == VisualState::SubtlePill
            && self.agents.iter().any(|a| {
                self.config.is_agent_visible(a.kind)
                    && (a.state == AgentRunState::Running
                        || a.state == AgentRunState::WaitingInput)
            });
        let media_eq = self.config.show_media
            && self.media.is_playing
            && (self.state == VisualState::SubtlePill || self.state == VisualState::Dashboard);
        agent_pulse || media_eq
    }

    fn update_pulse_timer(&mut self) {
        let should_pulse = self.any_agent_pulsing();
        if should_pulse {
            if !self.pulse_timer_on {
                unsafe {
                    SetTimer(Some(self.input_hwnd), TIMER_PULSE, 65, None);
                }
                self.pulse_timer_on = true;
            }
        } else if self.pulse_timer_on {
            unsafe {
                let _ = KillTimer(Some(self.input_hwnd), TIMER_PULSE);
            }
            self.pulse_timer_on = false;
            self.pulse_alpha = 1.0;
        }
    }

    fn enter_state(&mut self, next: VisualState, immediate: bool) {
        let prev = self.state;
        self.state = next;
        if next != VisualState::Hidden {
            self.recenter_window();
            self.ensure_visible_topmost();
        }
        if prev != next && next != VisualState::Hidden {
            self.content_scale.snap(0.94);
        }
        if next == VisualState::Dashboard {
            if prev != VisualState::Dashboard {
                let th = self.desired_dash_h.clamp(154.0, 690.0) as f64;
                let centered = ((WIN_DIP_H as f64 - th) * 0.5)
                    .clamp(24.0, (WIN_DIP_H as f64 - th - 24.0).max(24.0));
                self.dashboard_locked_top = Some(centered);
                self.tab_slide
                    .snap(if self.tab == DashboardTab::Agents { 0.0 } else { 1.0 });
            }
        } else {
            self.dashboard_locked_top = None;
            self.hovered_hit = None;
            self.pressed_hit = None;
        }
        self.update_targets();
        self.update_pulse_timer();

        if immediate {
            self.w.snap(self.w.target);
            self.h.snap(self.h.target);
            self.r.snap(self.r.target);
            self.y.snap(self.y.target);
            self.opacity.snap(self.opacity.target);
            self.content_opacity.snap(self.content_opacity.target);
            self.content_scale.snap(self.content_scale.target);
            self.render_now();
        } else {
            self.start_vsync();
        }
    }

    fn update_targets(&mut self) {
        let top_m = self.config.top_margin as f64;
        let is_vert = self.layout_mode() == LayoutMode::VerticalDock;
        let vert_y = |h: f64| -> f64 {
            ((WIN_DIP_H as f64 - h) * 0.5).clamp(24.0, (WIN_DIP_H as f64 - h - 24.0).max(24.0))
        };

        match self.state {
            VisualState::Hidden => {
                self.w.stiffness = 285.0;
                self.w.damping = 29.0;
                self.h.stiffness = 285.0;
                self.h.damping = 29.0;
                if is_vert {
                    self.w.target = 18.0;
                    self.h.target = 64.0;
                    self.r.target = 9.0;
                    self.y.target = vert_y(64.0);
                } else {
                    self.w.target = 88.0;
                    self.h.target = 22.0;
                    self.r.target = 11.0;
                    self.y.target = -28.0;
                }
                self.opacity.target = 0.0;
                self.content_opacity.target = 0.0;
                self.content_scale.target = 0.90;
            }
            VisualState::SubtlePill => {
                if is_vert {
                    self.w.stiffness = 280.0;
                    self.w.damping = 25.0;
                    self.h.stiffness = 265.0;
                    self.h.damping = 24.5;
                    let tw = if self.is_hovered { 62.0 } else { 56.0 };
                    let th = self.desired_pill_h.clamp(106.0, 340.0) as f64
                        + if self.is_hovered { 6.0 } else { 0.0 };
                    self.w.target = tw;
                    self.h.target = th;
                    self.r.target = tw * 0.5;
                    self.y.target = vert_y(th);
                    self.opacity.target = 0.98;
                    self.content_opacity.target = 1.0;
                    self.content_scale.target = if self.is_hovered { 1.02 } else { 1.0 };
                } else {
                    self.w.stiffness = 260.0;
                    self.w.damping = 24.5;
                    self.h.stiffness = 260.0;
                    self.h.damping = 24.5;
                    self.w.target =
                        self.desired_pill_w as f64 + if self.is_hovered { 14.0 } else { 0.0 };
                    self.h.target = if self.is_hovered { 34.0 } else { 30.0 };
                    self.r.target = if self.is_hovered { 17.0 } else { 15.0 };
                    self.y.target = top_m;
                    self.opacity.target = 0.97;
                    self.content_opacity.target = 1.0;
                    self.content_scale.target = if self.is_hovered { 1.02 } else { 1.0 };
                }
            }
            VisualState::ToastCompact => {
                self.w.stiffness = 250.0;
                self.w.damping = 22.5;
                self.h.stiffness = 250.0;
                self.h.damping = 22.5;
                let has_otp = self
                    .current_toast
                    .as_ref()
                    .and_then(|t| t.otp_code.as_ref())
                    .is_some();
                self.w.target = if has_otp { 428.0 } else { 396.0 };
                self.h.target = 74.0;
                self.r.target = 37.0;
                self.y.target = if is_vert { vert_y(74.0) } else { top_m };
                self.opacity.target = 1.0;
                self.content_opacity.target = 1.0;
                self.content_scale.target = 1.0;
            }
            VisualState::ToastExpanded => {
                self.w.stiffness = 265.0;
                self.w.damping = 24.5;
                self.h.stiffness = 265.0;
                self.h.damping = 24.5;
                self.w.target = 422.0;
                let extra = self
                    .current_toast
                    .as_ref()
                    .map(|t| estimate_lines(&t.body, 22) as f64)
                    .unwrap_or(1.0);
                let th = (96.0 + ((extra - 1.0) * 19.5).clamp(16.0, 74.0)).min(176.0);
                self.h.target = th;
                self.r.target = 28.0;
                self.y.target = if is_vert { vert_y(th) } else { top_m + 2.0 };
                self.opacity.target = 1.0;
                self.content_opacity.target = 1.0;
                self.content_scale.target = 1.0;
            }
            VisualState::Dashboard => {
                self.w.stiffness = if is_vert { 265.0 } else { 245.0 };
                self.w.damping = if is_vert { 25.0 } else { 23.5 };
                self.h.stiffness = if is_vert { 255.0 } else { 245.0 };
                self.h.damping = if is_vert { 24.5 } else { 23.5 };
                let th = self.desired_dash_h.clamp(154.0, 690.0) as f64;
                self.w.target = 446.0;
                self.h.target = th;
                self.r.target = if is_vert { 26.0 } else { 28.0 };
                self.tab_slide.target = if self.tab == DashboardTab::Agents { 0.0 } else { 1.0 };
                self.y.target = if is_vert {
                    // Keep the Dashboard top header bar anchored in place when switching tabs
                    // or toggling sub-bots/items, so controls never shift out from under the cursor!
                    let max_top = (WIN_DIP_H as f64 - th - 24.0).max(24.0);
                    let clamped = self
                        .dashboard_locked_top
                        .unwrap_or_else(|| vert_y(th))
                        .clamp(24.0, max_top);
                    self.dashboard_locked_top = Some(clamped);
                    clamped
                } else {
                    top_m + 2.0
                };
                self.opacity.target = 1.0;
                self.content_opacity.target = 1.0;
                self.content_scale.target = 1.0;
            }
        }
    }

    fn show_notification(&mut self, item: IslandNotification) {
        self.history.insert(0, item.clone());
        self.history.truncate(50);

        if self.state == VisualState::ToastCompact || self.state == VisualState::ToastExpanded {
            if self.is_hovered {
                self.toast_queue.push_back(item);
                self.w.impulse(45.0);
                self.start_vsync();
                return;
            } else {
                self.present_toast(item, true);
                return;
            }
        }
        self.present_toast(item, false);
    }

    fn present_toast(&mut self, item: IslandNotification, in_place: bool) {
        self.current_toast = Some(item);
        self.otp_copied_until = None;
        self.toast_body_scroll = 0.0;
        self.total_duration_secs = (self.config.duration_seconds as f64).max(3.0);
        self.remaining_secs = self.total_duration_secs;
        self.glow_pulse = 1.0;

        if in_place {
            self.w.impulse(120.0);
            self.h.impulse(55.0);
            self.content_opacity.snap(0.35);
            self.content_scale.snap(0.95);
            self.content_reveal_delay = 0.0;
            let next = if self.is_hovered {
                VisualState::ToastExpanded
            } else {
                VisualState::ToastCompact
            };
            self.enter_state(next, false);
        } else {
            if self.state == VisualState::Hidden {
                self.w.snap(92.0);
                self.h.snap(24.0);
                self.r.snap(12.0);
                self.y.snap(-26.0);
                self.opacity.snap(0.0);
                self.content_opacity.snap(0.0);
                self.content_scale.snap(0.90);
                self.content_reveal_delay = 0.055;
            } else {
                self.content_opacity.snap(0.2);
                self.content_scale.snap(0.93);
                self.content_reveal_delay = 0.02;
            }
            self.enter_state(VisualState::ToastCompact, false);
        }
    }

    fn return_to_idle(&mut self) {
        self.current_toast = None;
        self.toast_queue.clear();
        self.is_hovered = false;
        self.dashboard_pinned = false;
        self.cancel_hover_timers();
        self.last_collapse_at = Some(Instant::now());
        if IdleMode::from_i32(self.config.idle_mode) == IdleMode::SubtlePill {
            self.enter_state(VisualState::SubtlePill, false);
        } else {
            self.enter_state(VisualState::Hidden, false);
        }
    }

    fn advance_queue_or_dismiss(&mut self) {
        if let Some(next) = self.toast_queue.pop_front() {
            self.present_toast(next, true);
        } else {
            self.return_to_idle();
        }
    }

    fn open_dashboard(&mut self, tab: DashboardTab) {
        self.open_dashboard_inner(tab, true);
    }

    fn open_dashboard_inner(&mut self, tab: DashboardTab, pinned: bool) {
        self.tab = tab;
        self.dashboard_pinned = pinned;
        self.cancel_hover_timers();
        self.dash_scroll_target = 0.0;
        self.dash_scroll_spring.snap(0.0);
        self.enter_state(VisualState::Dashboard, false);
    }

    fn on_vsync_tick(&mut self) {
        self.vsync.pending.store(false, Ordering::Release);

        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f64().clamp(0.001, 0.033);
        self.last_tick = now;

        if self.bench_fps {
            let start = *self.bench_start.get_or_insert(now);
            self.bench_frames += 1;
            let el = now.duration_since(start).as_secs_f64();
            if el >= 0.65 && self.bench_frames > 10 {
                let fps = self.bench_frames as f64 / el;
                let p = std::env::temp_dir().join("softisland_fps_bench.txt");
                let _ = std::fs::write(
                    &p,
                    format!("frames={} elapsed_s={:.3} fps={:.1}", self.bench_frames, el, fps),
                );
                self.bench_fps = false;
            }
        }

        self.w.step(dt);
        self.h.step(dt);
        self.r.step(dt);
        self.y.step(dt);
        self.opacity.step(dt);
        self.tab_slide.step(dt);

        if self.content_reveal_delay > 0.0 {
            self.content_reveal_delay = (self.content_reveal_delay - dt).max(0.0);
        } else {
            self.content_opacity.step(dt);
            self.content_scale.step(dt);
        }

        if self.glow_pulse > 0.001 {
            self.glow_pulse = (self.glow_pulse - dt * 0.95).max(0.0);
        }

        let mut scrolling = false;
        if self.state == VisualState::Dashboard {
            let max_s = self.dash_scrollable_h as f64;
            if max_s > 0.5 {
                self.dash_scroll_target = self.dash_scroll_target.clamp(0.0, max_s);
                self.dash_scroll_spring.target = self.dash_scroll_target;
                if !self.dash_scroll_spring.is_settled(0.15, 0.4) {
                    self.dash_scroll_spring.step(dt);
                    scrolling = true;
                } else {
                    self.dash_scroll_spring.snap(self.dash_scroll_target);
                }
            }
            if self.scroll_thumb_fade > 0.01 {
                self.scroll_thumb_fade = (self.scroll_thumb_fade - dt * 1.1).max(0.0);
                scrolling = true;
            }
        }

        let mut has_timer = false;
        if self.state == VisualState::ToastCompact || self.state == VisualState::ToastExpanded {
            has_timer = true;
            if let Some(until) = self.otp_copied_until {
                if now >= until {
                    self.otp_copied_until = None;
                    self.advance_queue_or_dismiss();
                }
            } else if !self.is_hovered {
                self.remaining_secs -= dt;
                if self.remaining_secs <= 0.0 {
                    self.advance_queue_or_dismiss();
                }
            }
        }

        self.render_now();

        let settled = self.w.is_settled(0.10, 0.3)
            && self.h.is_settled(0.10, 0.3)
            && self.r.is_settled(0.08, 0.3)
            && self.y.is_settled(0.08, 0.3)
            && self.opacity.is_settled(0.004, 0.02)
            && self.content_opacity.is_settled(0.004, 0.02)
            && self.content_scale.is_settled(0.002, 0.02)
            && self.tab_slide.is_settled(0.004, 0.02)
            && self.glow_pulse <= 0.002
            && self.content_reveal_delay <= 0.0
            && !scrolling;

        if settled && !has_timer {
            if self.state == VisualState::Hidden {
                unsafe {
                    let _ = ShowWindow(self.visual_hwnd, SW_HIDE);
                    let _ = ShowWindow(self.input_hwnd, SW_HIDE);
                }
            }
            self.stop_vsync();
        }
    }

    fn render_now(&mut self) {
        let visible_agents: Vec<AgentSnapshot> = self
            .agents
            .iter()
            .filter(|a| self.config.is_agent_visible(a.kind))
            .cloned()
            .collect();

        let inp = RenderInput {
            state: self.state,
            tab: self.tab,
            theme: ThemeMode::from_i32(self.config.theme_mode),
            layout: self.layout_mode(),
            dock_on_left: self.dock_on_left(),
            is_hovered: self.is_hovered,
            dpi_scale: self.dpi_scale,
            cap_w: self.w.value.max(32.0) as f32,
            cap_h: self.h.value.max(16.0) as f32,
            cap_r: self.r.value.max(4.0) as f32,
            cap_y: self.y.value as f32,
            opacity: self.opacity.value as f32,
            content_opacity: self.content_opacity.value as f32,
            content_scale: self.content_scale.value as f32,
            glow_pulse: self.glow_pulse as f32,
            pulse_alpha: self.pulse_alpha,
            eq_phase: self.eq_phase as f32,
            tab_slide: self.tab_slide.value as f32,
            hovered_hit: self.hovered_hit.as_ref(),
            pressed_hit: self.pressed_hit.as_ref(),
            progress_frac: (self.remaining_secs / self.total_duration_secs.max(0.1)) as f32,
            otp_copied: self.otp_copied_until.is_some(),
            queue_count: self.toast_queue.len(),
            dash_scroll: self.dash_scroll_spring.value.max(0.0) as f32,
            scroll_thumb_alpha: (0.35 + 0.55 * self.scroll_thumb_fade) as f32,
            toast_body_scroll: self.toast_body_scroll,
            show_grok_subbots: self.config.show_grok_subbots,
            show_recent_stream: self.config.show_recent_stream,
            show_media: self.config.show_media,
            show_gpu: self.config.show_gpu,
            current_toast: self.current_toast.as_ref(),
            media: &self.media,
            gpu: &self.gpu,
            agents: &visible_agents,
            history: &self.history,
        };

        if let Ok(out) = self.renderer.render_and_present(&inp) {
            self.hits = out.hits;
            self.last_cap_rect_dip = out.cap_rect;
            self.dash_scrollable_h = out.dash_scrollable_height;
            self.toast_body_scrollable_h = out.toast_body_scrollable_height;

            if !self.is_dragging {
                self.sync_input_window_to_capsule(false);
            }

            if self.state == VisualState::SubtlePill {
                if self.layout_mode() == LayoutMode::VerticalDock {
                    if (out.desired_pill_height - self.desired_pill_h).abs() > 1.5 {
                        self.desired_pill_h = out.desired_pill_height;
                        self.update_targets();
                        self.start_vsync();
                    }
                } else if (out.desired_pill_width - self.desired_pill_w).abs() > 1.5 {
                    self.desired_pill_w = out.desired_pill_width;
                    self.update_targets();
                    self.start_vsync();
                }
            } else if self.state == VisualState::Dashboard
                && (out.desired_dashboard_height - self.desired_dash_h).abs() > 1.5
            {
                self.desired_dash_h = out.desired_dashboard_height;
                self.update_targets();
                self.start_vsync();
            }
        }
    }

    fn hit_test_input_client(&self, client_x: f32, client_y: f32) -> Option<HitAction> {
        let sc = self.dpi_scale.max(0.5);
        let dip_x = self.last_cap_rect_dip.left + client_x / sc;
        let dip_y = self.last_cap_rect_dip.top + client_y / sc;
        for hz in self.hits.iter().rev() {
            if dip_x >= hz.rect.left
                && dip_x <= hz.rect.right
                && dip_y >= hz.rect.top
                && dip_y <= hz.rect.bottom
            {
                return Some(hz.action.clone());
            }
        }
        Some(HitAction::CapsuleBody)
    }

    fn process_bg_events(&mut self) {
        let events: Vec<BgEvent> = {
            let Ok(mut q) = self.bg_queue.lock() else {
                return;
            };
            q.drain(..).collect()
        };

        for ev in events {
            match ev {
                BgEvent::Notifications(fresh) => {
                    let mode = FilterMode::from_i32(self.config.filter_mode);
                    let alerts_on = self.config.agent_alerts_enabled;
                    for n in fresh {
                        let handled = self
                            .agent_monitor
                            .as_ref()
                            .map(|m| m.try_handle_external_toast(&n, alerts_on))
                            .unwrap_or(false);
                        if !handled && matches_filter(&n, mode) {
                            self.show_notification(n);
                        }
                    }
                }
                BgEvent::Agents(snaps) => {
                    let sig = compute_agent_sig(&snaps);
                    let changed = sig != self.last_agent_sig;
                    self.last_agent_sig = sig;
                    self.agents = snaps;
                    self.update_pulse_timer();
                    if changed
                        && (self.state == VisualState::SubtlePill
                            || self.state == VisualState::Dashboard)
                    {
                        self.render_now();
                        self.update_targets();
                        self.start_vsync();
                    }
                }
                BgEvent::AgentAlert(alert) => {
                    let visible = alert_agent_kind(&alert)
                        .map(|k| self.config.is_agent_visible(k))
                        .unwrap_or(true);
                    if self.config.agent_alerts_enabled && visible {
                        self.show_notification(alert);
                    }
                }
                BgEvent::Media(m) => {
                    self.media = m;
                    self.update_pulse_timer();
                    if self.config.show_media
                        && (self.state == VisualState::SubtlePill
                            || self.state == VisualState::Dashboard)
                    {
                        self.render_now();
                        self.update_targets();
                        self.start_vsync();
                    }
                }
                BgEvent::Gpu(g) => {
                    self.gpu = g;
                    if self.config.show_gpu && self.state == VisualState::Dashboard {
                        self.render_now();
                    }
                }
            }
        }
    }

    fn on_left_down(&mut self, client_x: f32, client_y: f32) {
        let hit = self.hit_test_input_client(client_x, client_y);
        self.down_hit = hit.clone();
        let new_pressed = hit
            .clone()
            .filter(|h| !matches!(h, HitAction::CapsuleBody));
        if new_pressed != self.pressed_hit {
            self.pressed_hit = new_pressed;
            if self.pressed_hit.is_some() {
                self.render_now();
            }
        }
        if matches!(hit, Some(HitAction::CapsuleBody)) {
            unsafe {
                let mut cur = POINT::default();
                let mut wr = RECT::default();
                if GetCursorPos(&mut cur).is_ok() && GetWindowRect(self.visual_hwnd, &mut wr).is_ok()
                {
                    self.mouse_down = true;
                    self.is_dragging = false;
                    self.drag_start_cursor = cur;
                    self.win_phys_x = wr.left;
                    self.win_phys_y = wr.top;
                    self.drag_start_win = POINT {
                        x: wr.left,
                        y: wr.top,
                    };
                    // Capture immediately so releasing outside a thin 30px pill never loses WM_LBUTTONUP
                    let _ = SetCapture(self.input_hwnd);
                }
            }
        }
    }

    fn on_left_dblclk(&mut self) {
        self.mouse_down = false;
        self.is_dragging = false;
        self.down_hit = None;
        unsafe {
            let _ = ReleaseCapture();
        }
        if self.state == VisualState::SubtlePill {
            // Double-clicking (or rapid click after drag) on SubtlePill opens Dashboard instead of swallowing clicks
            self.open_dashboard(DashboardTab::Agents);
        } else if self.state == VisualState::Dashboard {
            self.hover_suppress_until_leave = true;
            self.last_collapse_at = Some(Instant::now());
            self.return_to_idle();
        } else if self.state == VisualState::ToastCompact
            || self.state == VisualState::ToastExpanded
        {
            self.last_collapse_at = Some(Instant::now());
            self.advance_queue_or_dismiss();
        }
    }

    fn finalize_drag_session(&mut self) {
        let was_dragging = self.is_dragging;
        self.mouse_down = false;
        self.is_dragging = false;
        self.down_hit = None;
        self.tracking_leave = false;
        self.cancel_hover_timers();
        unsafe {
            let _ = ReleaseCapture();
        }
        if !was_dragging {
            return;
        }

        // Align DPI & visual_hwnd authoritatively to the monitor containing the capsule's final center
        let cr = self.last_cap_rect_dip;
        let old_sc = self.dpi_scale.max(0.5);
        let cap_cx_dip = (cr.left + cr.right) * 0.5;
        let cap_cy_dip = (cr.top + cr.bottom) * 0.5;
        let cap_cx_phys = self.win_phys_x + (cap_cx_dip * old_sc).round() as i32;
        let cap_cy_phys = self.win_phys_y + (cap_cy_dip * old_sc).round() as i32;

        unsafe {
            let hm = MonitorFromPoint(
                POINT {
                    x: cap_cx_phys,
                    y: cap_cy_phys,
                },
                MONITOR_DEFAULTTONEAREST,
            );
            let final_scale = monitor_dpi_scale(hm);
            let scale_changed = (final_scale - self.dpi_scale).abs() > 0.01;
            if scale_changed {
                self.dpi_scale = final_scale;
                self.win_phys_x = cap_cx_phys - (cap_cx_dip * final_scale).round() as i32;
                self.win_phys_y = cap_cy_phys - (cap_cy_dip * final_scale).round() as i32;
            }

            let mut need_rerender = scale_changed;

            // In VerticalDock mode, automatically pick left/right expansion side from monitor half
            if self.layout_mode() == LayoutMode::VerticalDock {
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hm, &mut mi).as_bool() {
                    let mon_mid_x = (mi.rcMonitor.left + mi.rcMonitor.right) / 2;
                    let new_on_left = cap_cx_phys < mon_mid_x;
                    if new_on_left != self.dock_on_left() {
                        let sc = self.dpi_scale;
                        let old_cap_left_phys = self.win_phys_x + (cr.left * sc).round() as i32;
                        let cap_w = cr.right - cr.left;
                        self.config.vertical_dock_side = if new_on_left { 1 } else { 0 };
                        let new_cap_left_dip = if new_on_left {
                            DOCK_EDGE_PAD
                        } else {
                            WIN_DIP_W - DOCK_EDGE_PAD - cap_w
                        };
                        self.win_phys_x =
                            old_cap_left_phys - (new_cap_left_dip * sc).round() as i32;
                        need_rerender = true;
                    }
                }
            }

            let pw = (WIN_DIP_W * self.dpi_scale).round() as i32;
            let ph = (WIN_DIP_H * self.dpi_scale).round() as i32;
            let _ = SetWindowPos(
                self.visual_hwnd,
                Some(HWND_TOPMOST),
                self.win_phys_x,
                self.win_phys_y,
                pw,
                ph,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            if need_rerender {
                self.render_now();
            }
        }

        if self.layout_mode() == LayoutMode::VerticalDock {
            let sc = self.dpi_scale;
            let anchor_off = if self.dock_on_left() {
                (DOCK_EDGE_PAD * sc).round() as i32
            } else {
                ((WIN_DIP_W - DOCK_EDGE_PAD) * sc).round() as i32
            };
            self.config.vertical_use_custom_pos = true;
            self.config.vertical_anchor_x = self.win_phys_x + anchor_off;
            self.config.vertical_center_y =
                self.win_phys_y + (WIN_DIP_H * sc * 0.5).round() as i32;
        } else {
            let phys_w = (WIN_DIP_W * self.dpi_scale).round() as i32;
            self.config.use_custom_position = true;
            self.config.custom_center_x = self.win_phys_x + phys_w / 2;
            self.config.custom_top_y = self.win_phys_y;
        }
        self.config.save();

        // Force full input_hwnd sync (position, size, rounded hit region, and topmost Z-order)
        self.sync_input_window_to_capsule(true);

        // Re-sync hover state based on actual cursor location after drag ends
        unsafe {
            let mut cur = POINT::default();
            let mut ir = RECT::default();
            if GetCursorPos(&mut cur).is_ok() && GetWindowRect(self.input_hwnd, &mut ir).is_ok() {
                let inside = cur.x >= ir.left
                    && cur.x <= ir.right
                    && cur.y >= ir.top
                    && cur.y <= ir.bottom;
                if inside {
                    // Don't immediately hover-expand right after dragging until user moves out & back
                    self.hover_suppress_until_leave = true;
                }
                if self.is_hovered != inside {
                    self.is_hovered = inside;
                    if self.state == VisualState::SubtlePill {
                        self.update_targets();
                        self.start_vsync();
                    }
                }
            }
        }
    }

    fn on_capture_lost(&mut self) {
        if self.is_dragging {
            self.finalize_drag_session();
        } else {
            self.mouse_down = false;
            self.down_hit = None;
        }
    }

    fn on_mouse_move(&mut self, wparam: WPARAM, client_x: f32, client_y: f32) {
        // Recover immediately if WM_LBUTTONUP was ever missed across a monitor/shell boundary
        if self.mouse_down && (wparam.0 & MK_LBUTTON) == 0 {
            if self.is_dragging {
                self.finalize_drag_session();
            } else {
                self.mouse_down = false;
                self.down_hit = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
        }

        if !self.tracking_leave {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.input_hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_leave = true;
        }

        if !self.is_hovered {
            self.is_hovered = true;
            self.hover_collapse_at = None;
            if self.state == VisualState::ToastCompact {
                self.enter_state(VisualState::ToastExpanded, false);
            } else if self.state == VisualState::SubtlePill {
                self.update_targets();
                self.start_vsync();
                if self.hover_expand_active()
                    && !self.hover_suppress_until_leave
                    && !self.is_dragging
                    && !self.menu_open
                {
                    self.hover_expand_at = Some(Instant::now() + Duration::from_millis(115));
                }
            }
            self.update_hover_timer();
        } else if self.hover_collapse_at.is_some() {
            self.hover_collapse_at = None;
            self.update_hover_timer();
        }

        if self.mouse_down {
            unsafe {
                let mut cur = POINT::default();
                if GetCursorPos(&mut cur).is_ok() {
                    let dx = cur.x - self.drag_start_cursor.x;
                    let dy = cur.y - self.drag_start_cursor.y;
                    if !self.is_dragging && (dx.abs() > 5 || dy.abs() > 5) {
                        self.is_dragging = true;
                        self.hovered_hit = None;
                        self.pressed_hit = None;
                        self.cancel_hover_timers();
                        let _ = SetCapture(self.input_hwnd);
                        if let Ok(c) = LoadCursorW(None, IDC_SIZEALL) {
                            SetCursor(Some(c));
                        }
                    }
                    if self.is_dragging {
                        self.win_phys_x = self.drag_start_win.x + dx;
                        self.win_phys_y = self.drag_start_win.y + dy;

                        // Dynamically adapt DPI when dragging across 125% <-> 100% monitors,
                        // keeping the exact grab point glued under the cursor (zero teleport!)
                        let hm = MonitorFromPoint(cur, MONITOR_DEFAULTTONEAREST);
                        let new_scale = monitor_dpi_scale(hm);
                        let scale_changed = (new_scale - self.dpi_scale).abs() > 0.01;
                        if scale_changed {
                            let old_scale = self.dpi_scale.max(0.5);
                            let rel_x_dip = (cur.x - self.win_phys_x) as f32 / old_scale;
                            let rel_y_dip = (cur.y - self.win_phys_y) as f32 / old_scale;
                            self.dpi_scale = new_scale;
                            self.win_phys_x = cur.x - (rel_x_dip * new_scale).round() as i32;
                            self.win_phys_y = cur.y - (rel_y_dip * new_scale).round() as i32;
                            self.drag_start_cursor = cur;
                            self.drag_start_win = POINT {
                                x: self.win_phys_x,
                                y: self.win_phys_y,
                            };

                            let pw = (WIN_DIP_W * new_scale).round() as i32;
                            let ph = (WIN_DIP_H * new_scale).round() as i32;
                            let _ = SetWindowPos(
                                self.visual_hwnd,
                                None,
                                self.win_phys_x,
                                self.win_phys_y,
                                pw,
                                ph,
                                SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                            self.render_now();
                        } else {
                            let _ = SetWindowPos(
                                self.visual_hwnd,
                                None,
                                self.win_phys_x,
                                self.win_phys_y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            }
        } else if self.state == VisualState::Dashboard
            || self.state == VisualState::ToastCompact
            || self.state == VisualState::ToastExpanded
        {
            let new_hov = self
                .hit_test_input_client(client_x, client_y)
                .filter(|h| !matches!(h, HitAction::CapsuleBody));
            if new_hov != self.hovered_hit {
                self.hovered_hit = new_hov;
                self.render_now();
            }
        }
    }

    fn on_mouse_leave(&mut self) {
        self.tracking_leave = false;
        if self.is_dragging {
            return;
        }
        // Ignore spurious WM_MOUSELEAVE triggered by SetWindowRgn / resize while cursor is still inside
        let still_inside = unsafe {
            let mut cur = POINT::default();
            let mut ir = RECT::default();
            GetCursorPos(&mut cur).is_ok()
                && GetWindowRect(self.input_hwnd, &mut ir).is_ok()
                && cur.x >= ir.left
                && cur.x <= ir.right
                && cur.y >= ir.top
                && cur.y <= ir.bottom
        };
        if still_inside {
            let mut tme = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.input_hwnd,
                dwHoverTime: 0,
            };
            unsafe {
                let _ = TrackMouseEvent(&mut tme);
            }
            self.tracking_leave = true;
            return;
        }

        self.is_hovered = false;
        let had_hov = self.hovered_hit.take().is_some() || self.pressed_hit.take().is_some();
        self.hover_expand_at = None;
        self.hover_suppress_until_leave = false;
        if had_hov && self.state == VisualState::Dashboard {
            self.render_now();
        }
        if self.state == VisualState::ToastExpanded {
            if self.remaining_secs < 2.0 {
                self.remaining_secs = 2.0;
            }
            self.enter_state(VisualState::ToastCompact, false);
        } else if self.state == VisualState::SubtlePill {
            self.update_targets();
            self.start_vsync();
        } else if self.state == VisualState::Dashboard
            && self.hover_expand_active()
            && !self.dashboard_pinned
            && !self.menu_open
        {
            let base = Instant::now() + Duration::from_millis(340);
            let due = match self.resize_grace_until {
                Some(g) if g > base => g,
                _ => base,
            };
            self.hover_collapse_at = Some(due);
        }
        self.update_hover_timer();
    }

    fn on_left_up(&mut self, client_x: f32, client_y: f32) {
        if let Some(t) = self.last_collapse_at {
            if t.elapsed().as_millis() < 260 {
                self.mouse_down = false;
                self.is_dragging = false;
                self.down_hit = None;
                unsafe {
                    let _ = ReleaseCapture();
                }
                return;
            }
        }

        if self.is_dragging {
            self.finalize_drag_session();
            return;
        }

        self.mouse_down = false;
        let had_pressed = self.pressed_hit.take().is_some();
        unsafe {
            let _ = ReleaseCapture();
        }
        if had_pressed {
            self.render_now();
        }

        let up_hit = self.hit_test_input_client(client_x, client_y);
        let action = match (self.down_hit.take(), up_hit) {
            (Some(a), Some(b)) if a == b => a,
            (_, Some(b)) => b,
            _ => return,
        };

        match action {
            HitAction::TabAgents => {
                self.tab = DashboardTab::Agents;
                self.tab_slide.target = 0.0;
                self.hover_collapse_at = None;
                self.resize_grace_until = Some(Instant::now() + Duration::from_millis(900));
                self.update_hover_timer();
                self.dash_scroll_target = 0.0;
                self.dash_scroll_spring.snap(0.0);
                self.render_now();
                self.update_targets();
                self.start_vsync();
            }
            HitAction::TabMessages => {
                self.tab = DashboardTab::Messages;
                self.tab_slide.target = 1.0;
                self.hover_collapse_at = None;
                self.resize_grace_until = Some(Instant::now() + Duration::from_millis(900));
                self.update_hover_timer();
                self.dash_scroll_target = 0.0;
                self.dash_scroll_spring.snap(0.0);
                self.render_now();
                self.update_targets();
                self.start_vsync();
            }
            HitAction::MediaPrev => {
                if let Some(ref m) = self.media_monitor {
                    m.send_command(MediaCommand::Previous);
                }
            }
            HitAction::MediaPlayPause => {
                if let Some(ref m) = self.media_monitor {
                    m.send_command(MediaCommand::TogglePlayPause);
                }
            }
            HitAction::MediaNext => {
                if let Some(ref m) = self.media_monitor {
                    m.send_command(MediaCommand::Next);
                }
            }
            HitAction::ToggleLayoutMode => {
                let next = if self.layout_mode() == LayoutMode::VerticalDock {
                    LayoutMode::HorizontalTop
                } else {
                    LayoutMode::VerticalDock
                };
                self.switch_layout_mode(next);
            }
            HitAction::OpenItemToggles => {
                unsafe {
                    let _ = PostMessageW(
                        Some(self.input_hwnd),
                        WM_APP_SHOW_MENU,
                        WPARAM(MENU_KIND_TOGGLES),
                        LPARAM(0),
                    );
                }
            }
            HitAction::ToggleGrokSubbots => {
                self.config.show_grok_subbots = !self.config.show_grok_subbots;
                self.config.save();
                self.apply_visibility_change();
            }
            HitAction::RefreshAgents => {
                if let Some(ref m) = self.agent_monitor {
                    m.trigger_refresh();
                }
            }
            HitAction::SendDemo => {
                let demo = create_demo_notification(self.demo_counter);
                self.demo_counter = self.demo_counter.wrapping_add(1);
                self.show_notification(demo);
            }
            HitAction::CloseDashboard => {
                self.hover_suppress_until_leave = true;
                self.return_to_idle();
            }
            HitAction::DismissToast => {
                self.advance_queue_or_dismiss();
            }
            HitAction::CopyOtp(code) => {
                copy_to_clipboard(&code);
                self.otp_copied_until = Some(Instant::now() + Duration::from_millis(1100));
                self.w.impulse(65.0);
                self.start_vsync();
            }
            HitAction::OpenMessage(idx) => {
                if let Some(item) = self.history.get(idx).cloned() {
                    if let Some(ref otp) = item.otp_code {
                        copy_to_clipboard(otp);
                        self.show_notification(IslandNotification {
                            id: -9,
                            order: 0,
                            arrival_local: chrono::Local::now(),
                            primary_id: String::new(),
                            app_name: "验证码".to_string(),
                            source_kind: crate::models::NotificationSourceKind::Other,
                            title: format!("已复制验证码 {}", otp),
                            body: "直接按 Ctrl+V 粘贴即可".to_string(),
                            attribution: String::new(),
                            launch_uri: None,
                            otp_code: None,
                            accent_hex: "#30D158".to_string(),
                            icon_kind: "spark".to_string(),
                            is_demo: true,
                        });
                    } else if let Some(ref uri) = item.launch_uri {
                        open_shell_uri(uri);
                        self.return_to_idle();
                    } else {
                        self.present_toast(item, false);
                    }
                }
            }
            HitAction::CapsuleBody => match self.state {
                VisualState::SubtlePill => self.open_dashboard(DashboardTab::Agents),
                VisualState::Dashboard => {
                    self.hover_suppress_until_leave = true;
                    self.return_to_idle();
                }
                VisualState::ToastCompact | VisualState::ToastExpanded => {
                    if let Some(uri) = self
                        .current_toast
                        .as_ref()
                        .and_then(|t| t.launch_uri.clone())
                    {
                        open_shell_uri(&uri);
                        self.advance_queue_or_dismiss();
                    } else {
                        self.open_dashboard(DashboardTab::Agents);
                    }
                }
                VisualState::Hidden => {}
            },
        }
    }

    fn on_mouse_wheel(&mut self, delta: i16) {
        if self.state == VisualState::Dashboard && self.dash_scrollable_h > 0.5 {
            let step = -(delta as f64) * 0.68;
            self.dash_scroll_target =
                (self.dash_scroll_target + step).clamp(0.0, self.dash_scrollable_h as f64);
            self.dash_scroll_spring.target = self.dash_scroll_target;
            self.scroll_thumb_fade = 1.0;
            self.start_vsync();
            return;
        }
        if self.state == VisualState::ToastExpanded && self.toast_body_scrollable_h > 0.5 {
            self.toast_body_scroll = (self.toast_body_scroll - (delta as f32) * 0.5)
                .clamp(0.0, self.toast_body_scrollable_h);
            self.render_now();
            return;
        }
        if (self.state == VisualState::ToastCompact || self.state == VisualState::ToastExpanded)
            && !self.toast_queue.is_empty()
        {
            self.advance_queue_or_dismiss();
        }
    }

    fn apply_visibility_change(&mut self) {
        self.hover_collapse_at = None;
        self.resize_grace_until = Some(Instant::now() + Duration::from_millis(900));
        self.update_hover_timer();
        self.dash_scroll_target = 0.0;
        self.dash_scroll_spring.snap(0.0);
        self.update_pulse_timer();
        self.render_now();
        self.update_targets();
        self.start_vsync();
    }

    unsafe fn append_item_toggle_entries(
        &self,
        menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    ) {
        append_item(
            menu,
            CMD_SHOW_AGY,
            "Antigravity（进度 / 上下文 / 剩余额度）",
            self.config.show_antigravity,
        );
        append_item(
            menu,
            CMD_SHOW_CODEX,
            "Codex（进度 / 上下文 / 剩余额度）",
            self.config.show_codex,
        );
        append_item(
            menu,
            CMD_SHOW_CLAUDE,
            "Claude Code（进度 / 上下文 / Token）",
            self.config.show_claude,
        );
        append_item(
            menu,
            CMD_SHOW_GROK,
            "Grok Bot（周剩余额度 & 多 Bot）",
            self.config.show_grokbot,
        );
        append_item(
            menu,
            CMD_SHOW_GROK_SUB,
            "  └ 展开 Grok 子 Bot 列表",
            self.config.show_grok_subbots,
        );
        append_item(
            menu,
            CMD_SHOW_STREAM,
            "近期提醒流（底部滚轮列表）",
            self.config.show_recent_stream,
        );
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        append_item(
            menu,
            CMD_SHOW_MEDIA,
            "媒体播放器（封面 / 频谱 / 切歌）",
            self.config.show_media,
        );
        append_item(
            menu,
            CMD_SHOW_GPU,
            "显卡状态（RTX GPU / 显存 / 温度）",
            self.config.show_gpu,
        );
        let all_on = self.config.show_antigravity
            && self.config.show_codex
            && self.config.show_claude
            && self.config.show_grokbot
            && self.config.show_grok_subbots
            && self.config.show_recent_stream
            && self.config.show_media
            && self.config.show_gpu;
        if !all_on {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            append_item(menu, CMD_SHOW_ALL_ITEMS, "全部显示", false);
        }
    }

    fn build_item_toggles_menu(
        &self,
    ) -> Option<(windows::Win32::UI::WindowsAndMessaging::HMENU, Vec<windows::Win32::UI::WindowsAndMessaging::HMENU>)> {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return None;
            };
            self.append_item_toggle_entries(menu);
            Some((menu, Vec::new()))
        }
    }

    fn build_context_menu(
        &self,
        is_tray: bool,
    ) -> Option<(windows::Win32::UI::WindowsAndMessaging::HMENU, Vec<windows::Win32::UI::WindowsAndMessaging::HMENU>)> {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else {
                return None;
            };
            let mut submenus = Vec::new();

            if !is_tray
                && (self.state == VisualState::ToastCompact
                    || self.state == VisualState::ToastExpanded)
            {
                append_item(menu, CMD_DISMISS, "收起这条提醒", false);
            }
            append_item(menu, CMD_AGENTS, "展开 Agent 监控面板（进度 / 额度 / 上下文）", false);
            append_item(menu, CMD_MESSAGES, "查看最近消息（iPhone / 通知）", false);
            append_item(menu, CMD_DEMO, "发送模拟提醒（看动效）", false);
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

            append_item(
                menu,
                CMD_AGENT_ALERTS,
                "Agent 任务完成 / 等审批自动弹窗",
                self.config.agent_alerts_enabled,
            );

            if let Ok(sub) = CreatePopupMenu() {
                self.append_item_toggle_entries(sub);
                append_sub(menu, sub, "显示的监控条目");
                submenus.push(sub);
            }

            if let Ok(sub) = CreatePopupMenu() {
                append_item(sub, CMD_FILTER_0, "仅 iPhone（手机连接）", self.config.filter_mode == 0);
                append_item(sub, CMD_FILTER_1, "iPhone + 常用通讯（推荐）", self.config.filter_mode == 1);
                append_item(sub, CMD_FILTER_2, "全部 Windows 通知", self.config.filter_mode == 2);
                append_sub(menu, sub, "手机/系统通知过滤");
                submenus.push(sub);
            }

            if let Ok(sub) = CreatePopupMenu() {
                append_item(
                    sub,
                    CMD_LAYOUT_HORIZ,
                    "顶部横向灵动岛",
                    self.layout_mode() == LayoutMode::HorizontalTop,
                );
                append_item(
                    sub,
                    CMD_LAYOUT_VERT,
                    "侧边竖向灵动条（悬停展开）",
                    self.layout_mode() == LayoutMode::VerticalDock,
                );
                let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
                append_item(sub, CMD_DOCK_RIGHT, "竖向停靠：屏幕右侧", !self.dock_on_left());
                append_item(sub, CMD_DOCK_LEFT, "竖向停靠：屏幕左侧", self.dock_on_left());
                append_item(
                    sub,
                    CMD_HOVER_EXPAND,
                    "竖向模式鼠标悬停自动展开",
                    self.config.hover_expand_enabled,
                );
                append_sub(menu, sub, "布局模式（横排 / 竖排）");
                submenus.push(sub);
            }

            if let Ok(sub) = CreatePopupMenu() {
                append_item(sub, CMD_IDLE_0, "无消息时完全隐藏", self.config.idle_mode == 0);
                append_item(sub, CMD_IDLE_1, "顶部状态胶囊常驻（推荐）", self.config.idle_mode == 1);
                append_sub(menu, sub, "平时显示方式");
                submenus.push(sub);
            }

            if let Ok(sub) = CreatePopupMenu() {
                append_item(sub, CMD_THEME_0, "曜石黑（iOS 原生灵动岛）", self.config.theme_mode == 0);
                append_item(sub, CMD_THEME_1, "液态磨砂黑", self.config.theme_mode == 1);
                append_item(sub, CMD_THEME_2, "极简柔雾白", self.config.theme_mode == 2);
                append_sub(menu, sub, "外观风格");
                submenus.push(sub);
            }

            if let Ok(sub) = CreatePopupMenu() {
                append_item(
                    sub,
                    CMD_MON_0,
                    "主显示器（屏幕 1）",
                    !self.config.use_custom_position && self.config.monitor_mode == 0,
                );
                append_item(
                    sub,
                    CMD_MON_1,
                    "跟随鼠标所在屏幕",
                    !self.config.use_custom_position && self.config.monitor_mode == 1,
                );
                append_item(
                    sub,
                    CMD_MON_2,
                    "副显示器（屏幕 2）",
                    !self.config.use_custom_position && self.config.monitor_mode == 2,
                );
                let _ = AppendMenuW(sub, MF_SEPARATOR, 0, None);
                append_item(sub, CMD_RESET_POS, "重置位置到顶部居中", false);
                append_sub(menu, sub, "显示屏幕与位置");
                submenus.push(sub);
            }

            if let Ok(sub) = CreatePopupMenu() {
                append_item(sub, CMD_DUR_4, "4 秒", self.config.duration_seconds == 4);
                append_item(sub, CMD_DUR_6, "6 秒", self.config.duration_seconds == 6);
                append_item(sub, CMD_DUR_10, "10 秒", self.config.duration_seconds == 10);
                append_sub(menu, sub, "弹窗停留时长");
                submenus.push(sub);
            }

            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            append_item(menu, CMD_OPEN_WIN_NOTIF, "打开 Windows 通知设置", false);
            append_item(menu, CMD_OPEN_PHONE, "打开手机连接（Phone Link）", false);
            append_item(menu, CMD_AUTOSTART, "开机自动启动", is_autostart_enabled());
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            append_item(menu, CMD_EXIT, "退出灵动岛", false);

            Some((menu, submenus))
        }
    }

    fn handle_menu_cmd(&mut self, cmd: u32) {
        match cmd {
            CMD_AGENTS => {
                if let Some(ref m) = self.agent_monitor {
                    m.trigger_refresh();
                }
                self.open_dashboard(DashboardTab::Agents);
            }
            CMD_MESSAGES => self.open_dashboard(DashboardTab::Messages),
            CMD_DEMO => {
                let d = create_demo_notification(self.demo_counter);
                self.demo_counter = self.demo_counter.wrapping_add(1);
                self.show_notification(d);
            }
            CMD_DISMISS => self.advance_queue_or_dismiss(),
            CMD_AGENT_ALERTS => {
                self.config.agent_alerts_enabled = !self.config.agent_alerts_enabled;
                self.config.save();
            }
            CMD_SHOW_AGY => {
                self.config.show_antigravity = !self.config.show_antigravity;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_CODEX => {
                self.config.show_codex = !self.config.show_codex;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_CLAUDE => {
                self.config.show_claude = !self.config.show_claude;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_GROK => {
                self.config.show_grokbot = !self.config.show_grokbot;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_GROK_SUB => {
                self.config.show_grok_subbots = !self.config.show_grok_subbots;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_STREAM => {
                self.config.show_recent_stream = !self.config.show_recent_stream;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_MEDIA => {
                self.config.show_media = !self.config.show_media;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_GPU => {
                self.config.show_gpu = !self.config.show_gpu;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_SHOW_ALL_ITEMS => {
                self.config.show_antigravity = true;
                self.config.show_codex = true;
                self.config.show_claude = true;
                self.config.show_grokbot = true;
                self.config.show_grok_subbots = true;
                self.config.show_recent_stream = true;
                self.config.show_media = true;
                self.config.show_gpu = true;
                self.config.save();
                self.apply_visibility_change();
            }
            CMD_FILTER_0 | CMD_FILTER_1 | CMD_FILTER_2 => {
                self.config.filter_mode = (cmd - CMD_FILTER_0) as i32;
                self.config.save();
            }
            CMD_LAYOUT_HORIZ => self.switch_layout_mode(LayoutMode::HorizontalTop),
            CMD_LAYOUT_VERT => self.switch_layout_mode(LayoutMode::VerticalDock),
            CMD_DOCK_RIGHT => {
                self.config.vertical_dock_side = 0;
                self.config.vertical_use_custom_pos = false;
                self.config.save();
                if self.layout_mode() == LayoutMode::VerticalDock {
                    self.recenter_window();
                    self.render_now();
                    self.sync_input_window_to_capsule(true);
                }
            }
            CMD_DOCK_LEFT => {
                self.config.vertical_dock_side = 1;
                self.config.vertical_use_custom_pos = false;
                self.config.save();
                if self.layout_mode() == LayoutMode::VerticalDock {
                    self.recenter_window();
                    self.render_now();
                    self.sync_input_window_to_capsule(true);
                }
            }
            CMD_HOVER_EXPAND => {
                self.config.hover_expand_enabled = !self.config.hover_expand_enabled;
                self.config.save();
                self.cancel_hover_timers();
            }
            CMD_IDLE_0 | CMD_IDLE_1 => {
                self.config.idle_mode = (cmd - CMD_IDLE_0) as i32;
                self.config.save();
                if self.state == VisualState::Hidden && self.config.idle_mode == 1 {
                    self.enter_state(VisualState::SubtlePill, false);
                } else if self.state == VisualState::SubtlePill && self.config.idle_mode == 0 {
                    self.enter_state(VisualState::Hidden, false);
                }
            }
            CMD_THEME_0 | CMD_THEME_1 | CMD_THEME_2 => {
                self.config.theme_mode = (cmd - CMD_THEME_0) as i32;
                self.config.save();
                self.render_now();
            }
            CMD_MON_0 | CMD_MON_1 | CMD_MON_2 => {
                self.config.use_custom_position = false;
                self.config.vertical_use_custom_pos = false;
                self.config.monitor_mode = (cmd - CMD_MON_0) as i32;
                self.config.save();
                self.recenter_window();
                self.render_now();
                self.sync_input_window_to_capsule(true);
            }
            CMD_RESET_POS => {
                if self.layout_mode() == LayoutMode::VerticalDock {
                    self.config.vertical_use_custom_pos = false;
                } else {
                    self.config.use_custom_position = false;
                }
                self.config.save();
                self.recenter_window();
                self.render_now();
                self.sync_input_window_to_capsule(true);
            }
            CMD_DUR_4 => {
                self.config.duration_seconds = 4;
                self.config.save();
            }
            CMD_DUR_6 => {
                self.config.duration_seconds = 6;
                self.config.save();
            }
            CMD_DUR_10 => {
                self.config.duration_seconds = 10;
                self.config.save();
            }
            CMD_OPEN_WIN_NOTIF => open_shell_uri("ms-settings:notifications"),
            CMD_OPEN_PHONE => open_shell_uri("ms-phone:"),
            CMD_AUTOSTART => {
                let next = !is_autostart_enabled();
                set_autostart(next);
            }
            CMD_EXIT => unsafe {
                let _ = DestroyWindow(self.input_hwnd);
            },
            _ => {}
        }
    }
}

unsafe extern "system" fn visual_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_DPICHANGED {
        return LRESULT(0);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe extern "system" fn input_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE),
        WM_DPICHANGED => LRESULT(0),
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_capture_lost();
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_SHOW_MENU => {
            let kind = wparam.0;
            // Build menu while holding STATE briefly, then release borrow BEFORE modal TrackPopupMenuEx!
            let built = STATE.with(|s| {
                s.try_borrow_mut().ok().and_then(|mut g| {
                    g.as_mut().and_then(|app| {
                        app.menu_open = true;
                        app.cancel_hover_timers();
                        match kind {
                            MENU_KIND_TOGGLES => app.build_item_toggles_menu(),
                            MENU_KIND_TRAY => app.build_context_menu(true),
                            _ => app.build_context_menu(false),
                        }
                    })
                })
            });
            if let Some((menu, submenus)) = built {
                let mut pt = POINT::default();
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);
                let flags = if kind == MENU_KIND_TRAY {
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON
                } else {
                    TPM_LEFTALIGN | TPM_RETURNCMD | TPM_RIGHTBUTTON
                };
                let cmd = TrackPopupMenuEx(menu, flags.0, pt.x, pt.y, hwnd, None).0 as u32;
                for s in submenus {
                    let _ = DestroyMenu(s);
                }
                let _ = DestroyMenu(menu);
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            app.menu_open = false;
                            app.tracking_leave = false;
                            if cmd != 0 {
                                app.handle_menu_cmd(cmd);
                            }
                        }
                    }
                });
            } else {
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            app.menu_open = false;
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_VSYNC => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_vsync_tick();
                    }
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_PULSE {
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            app.pulse_phase += 0.22;
                            if app.pulse_phase > std::f64::consts::TAU {
                                app.pulse_phase -= std::f64::consts::TAU;
                            }
                            app.pulse_alpha =
                                (0.42 + 0.58 * (0.5 + 0.5 * app.pulse_phase.sin())) as f32;
                            if app.config.show_media && app.media.is_playing {
                                app.eq_phase += 0.34;
                                if app.eq_phase > std::f64::consts::TAU * 4.0 {
                                    app.eq_phase -= std::f64::consts::TAU * 4.0;
                                }
                            }
                            if !app.vsync_running
                                && (app.state == VisualState::SubtlePill
                                    || (app.state == VisualState::Dashboard
                                        && app.config.show_media
                                        && app.media.is_playing))
                            {
                                app.render_now();
                            }
                        }
                    }
                });
            } else if wparam.0 == TIMER_HOVER {
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            app.on_hover_timer();
                        }
                    }
                });
            } else if wparam.0 == TIMER_STARTUP {
                let _ = KillTimer(Some(hwnd), TIMER_STARTUP);
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            if app.open_agents_on_start {
                                app.open_dashboard(DashboardTab::Agents);
                            } else if app.preview_on_start {
                                let d = create_demo_notification(0);
                                app.demo_counter = 1;
                                app.show_notification(d);
                            }
                        }
                    }
                });
            }
            LRESULT(0)
        }
        WM_APP_BG_EVENT => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.process_bg_events();
                    }
                }
            });
            LRESULT(0)
        }
        WM_APP_TRAY => {
            let ev = (lparam.0 & 0xFFFF) as u32;
            if ev == WM_LBUTTONUP {
                STATE.with(|s| {
                    if let Ok(mut guard) = s.try_borrow_mut() {
                        if let Some(ref mut app) = *guard {
                            if let Some(ref m) = app.agent_monitor {
                                m.trigger_refresh();
                            }
                            if app.state == VisualState::Dashboard {
                                app.return_to_idle();
                            } else {
                                app.open_dashboard(DashboardTab::Agents);
                            }
                        }
                    }
                });
            } else if ev == WM_RBUTTONUP {
                let _ = PostMessageW(
                    Some(hwnd),
                    WM_APP_SHOW_MENU,
                    WPARAM(MENU_KIND_TRAY),
                    LPARAM(0),
                );
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_left_down(x, y);
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_left_dblclk();
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_mouse_move(wparam, x, y);
                    }
                }
            });
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_mouse_leave();
                    }
                }
            });
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_left_up(x, y);
                    }
                }
            });
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let _ = PostMessageW(
                Some(hwnd),
                WM_APP_SHOW_MENU,
                WPARAM(MENU_KIND_CAPSULE),
                LPARAM(0),
            );
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.on_mouse_wheel(delta);
                    }
                }
            });
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            STATE.with(|s| {
                if let Ok(mut guard) = s.try_borrow_mut() {
                    if let Some(ref mut app) = *guard {
                        app.recenter_window();
                        app.render_now();
                    }
                }
            });
            LRESULT(0)
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn initial_monitor_dpi(cfg: &AppConfig) -> f32 {
    unsafe {
        if LayoutMode::from_i32(cfg.layout_mode) == LayoutMode::VerticalDock {
            if cfg.vertical_use_custom_pos {
                let hm = MonitorFromPoint(
                    POINT {
                        x: cfg.vertical_anchor_x,
                        y: cfg.vertical_center_y,
                    },
                    MONITOR_DEFAULTTONULL,
                );
                if !hm.is_invalid() {
                    return monitor_dpi_scale(hm);
                }
            }
        } else if cfg.use_custom_position {
            let hm = MonitorFromPoint(
                POINT {
                    x: cfg.custom_center_x,
                    y: cfg.custom_top_y + 20,
                },
                MONITOR_DEFAULTTONULL,
            );
            if !hm.is_invalid() {
                return monitor_dpi_scale(hm);
            }
        }
        let hm = resolve_target_monitor(cfg.monitor_mode);
        if !hm.is_invalid() {
            return monitor_dpi_scale(hm);
        }
    }
    1.0
}

fn resolve_target_monitor(monitor_mode: i32) -> HMONITOR {
    unsafe {
        if monitor_mode == 1 {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                return MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            }
        }
        struct EnumData {
            primary: HMONITOR,
            secondary: HMONITOR,
        }
        unsafe extern "system" fn cb(
            hm: HMONITOR,
            _: HDC,
            _: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let d = &mut *(lparam.0 as *mut EnumData);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hm, &mut mi).as_bool() {
                if (mi.dwFlags & 1) != 0 {
                    d.primary = hm;
                } else if d.secondary.is_invalid() {
                    d.secondary = hm;
                }
            }
            BOOL(1)
        }
        let mut data = EnumData {
            primary: HMONITOR::default(),
            secondary: HMONITOR::default(),
        };
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(cb),
            LPARAM(&mut data as *mut EnumData as isize),
        );
        if monitor_mode == 2 && !data.secondary.is_invalid() {
            data.secondary
        } else if !data.primary.is_invalid() {
            data.primary
        } else {
            data.secondary
        }
    }
}

fn monitor_dpi_scale(hmon: HMONITOR) -> f32 {
    unsafe {
        let mut dx = 96u32;
        let mut dy = 96u32;
        if GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy).is_ok() && dx >= 72 {
            return dx as f32 / 96.0;
        }
    }
    1.0
}

fn alert_agent_kind(n: &IslandNotification) -> Option<AgentKind> {
    let lower = n.primary_id.to_ascii_lowercase();
    if lower == "agy" || lower.contains("antigravity") {
        Some(AgentKind::Antigravity)
    } else if lower == "codex" || lower.contains("openai.codex") {
        Some(AgentKind::Codex)
    } else if lower == "claude" {
        Some(AgentKind::ClaudeCode)
    } else if lower.contains("grok bot") || lower == "grok" {
        Some(AgentKind::GrokBot)
    } else {
        None
    }
}

fn compute_agent_sig(list: &[AgentSnapshot]) -> String {
    let mut s = String::new();
    for a in list {
        let q1 = a
            .primary_quota
            .as_ref()
            .map(|q| (q.remaining_percent * 10.0).round() as i32)
            .unwrap_or(-1);
        let q2 = a
            .secondary_quota
            .as_ref()
            .map(|q| (q.remaining_percent * 10.0).round() as i32)
            .unwrap_or(-1);
        s.push_str(&format!(
            "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}[",
            a.key,
            a.state as i32,
            a.activity_text,
            a.step_count,
            a.context_tokens,
            a.today_total_tokens,
            a.today_event_count,
            q1,
            q2,
            a.extra_quota_note,
            a.total_sub_bots,
            a.active_sub_bots,
        ));
        for b in &a.sub_bots {
            s.push_str(&format!(
                "{}:{}:{}:{},",
                b.id, b.name, b.state as i32, b.unread_count
            ));
        }
        s.push_str("]|");
    }
    s
}

fn estimate_lines(text: &str, chars_per_line: usize) -> usize {
    if text.trim().is_empty() {
        return 1;
    }
    let mut units = 0.0f64;
    for c in text.chars() {
        units += if (c as u32) > 127 { 1.0 } else { 0.56 };
    }
    ((units / chars_per_line as f64).ceil() as usize).clamp(1, 4)
}

unsafe fn append_item(
    menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    id: u32,
    text: &str,
    checked: bool,
) {
    let mut w: Vec<u16> = text.encode_utf16().collect();
    w.push(0);
    let flags = if checked {
        MF_STRING | MF_CHECKED
    } else {
        MF_STRING
    };
    let _ = AppendMenuW(menu, flags, id as usize, PCWSTR(w.as_ptr()));
}

unsafe fn append_sub(
    menu: windows::Win32::UI::WindowsAndMessaging::HMENU,
    sub: windows::Win32::UI::WindowsAndMessaging::HMENU,
    text: &str,
) {
    let mut w: Vec<u16> = text.encode_utf16().collect();
    w.push(0);
    let _ = AppendMenuW(menu, MF_POPUP, sub.0 as usize, PCWSTR(w.as_ptr()));
}

unsafe fn add_tray_icon(hwnd: HWND, icon: HICON) {
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_APP_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    let tip: Vec<u16> = "SoftIsland (Rust GPU) · Agents & iPhone 灵动岛"
        .encode_utf16()
        .collect();
    let n = tip.len().min(nid.szTip.len() - 1);
    nid.szTip[..n].copy_from_slice(&tip[..n]);
    let _ = Shell_NotifyIconW(NIM_ADD, &nid);
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    };
    let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
}

unsafe fn create_pill_hicon() -> HICON {
    let dc = CreateCompatibleDC(None);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 32,
            biHeight: -32,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let Ok(color_bmp) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
        let _ = DeleteDC(dc);
        return HICON::default();
    };

    let pixels = std::slice::from_raw_parts_mut(bits as *mut u32, 32 * 32);
    for py in 0..32 {
        for px in 0..32 {
            let x = px as f32 + 0.5;
            let y = py as f32 + 0.5;
            let qx = (x - 16.0).abs() - 6.0;
            let qy = (y - 16.0).abs();
            let d = (qx.max(0.0).hypot(qy.max(0.0))) - 8.0;

            let mut pixel = 0u32;
            if d <= 0.6 {
                let cov = (0.6 - d).clamp(0.0, 1.0);
                let (mut r, mut g, mut b) = if d > -1.3 {
                    (235.0, 238.0, 245.0)
                } else {
                    (16.0, 18.0, 24.0)
                };

                let d1 = (x - 11.5).hypot(y - 16.0);
                if d1 < 3.4 {
                    let t = (3.4 - d1).clamp(0.0, 1.0);
                    r = r * (1.0 - t) + 66.0 * t;
                    g = g * (1.0 - t) + 133.0 * t;
                    b = b * (1.0 - t) + 244.0 * t;
                }
                let d2 = (x - 20.5).hypot(y - 16.0);
                if d2 < 3.4 {
                    let t = (3.4 - d2).clamp(0.0, 1.0);
                    r = r * (1.0 - t) + 48.0 * t;
                    g = g * (1.0 - t) + 209.0 * t;
                    b = b * (1.0 - t) + 88.0 * t;
                }

                let a = (cov * 255.0) as u32;
                let pr = (r * cov) as u32;
                let pg = (g * cov) as u32;
                let pb = (b * cov) as u32;
                pixel = (a << 24) | (pr << 16) | (pg << 8) | pb;
            }
            pixels[py * 32 + px] = pixel;
        }
    }

    let mask_bmp = CreateBitmap(32, 32, 1, 1, None);
    let ii = ICONINFO {
        fIcon: BOOL(1),
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: mask_bmp,
        hbmColor: color_bmp,
    };
    let hicon = CreateIconIndirect(&ii).unwrap_or_default();
    let _ = DeleteObject(HGDIOBJ(color_bmp.0));
    let _ = DeleteObject(HGDIOBJ(mask_bmp.0));
    let _ = DeleteDC(dc);
    hicon
}

fn copy_to_clipboard(text: &str) {
    unsafe {
        if OpenClipboard(None).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let bytes = wide.len() * 2;
        if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes) {
            let ptr = GlobalLock(hmem);
            if !ptr.is_null() {
                std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, bytes);
                let _ = GlobalUnlock(hmem);
                let _ = SetClipboardData(
                    CF_UNICODETEXT,
                    Some(windows::Win32::Foundation::HANDLE(hmem.0)),
                );
            }
        }
        let _ = CloseClipboard();
    }
}

fn open_shell_uri(uri: &str) {
    let mut w: Vec<u16> = uri.encode_utf16().collect();
    w.push(0);
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNOACTIVATE,
        );
    }
}

fn is_autostart_enabled() -> bool {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return false;
        }
        let mut size = 0u32;
        let ok = RegQueryValueExW(hkey, w!("SoftIsland"), None, None, None, Some(&mut size)).is_ok()
            && size > 2;
        let _ = RegCloseKey(hkey);
        ok
    }
}

fn set_autostart(enable: bool) {
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            Some(0),
            KEY_WRITE,
            &mut hkey,
        )
        .is_err()
        {
            return;
        }
        if enable {
            if let Ok(exe) = std::env::current_exe() {
                let val = format!("\"{}\" --silent", exe.to_string_lossy());
                let mut wide: Vec<u16> = val.encode_utf16().collect();
                wide.push(0);
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                let _ = RegSetValueExW(hkey, w!("SoftIsland"), Some(0), REG_SZ, Some(bytes));
            }
        } else {
            let _ = RegDeleteValueW(hkey, w!("SoftIsland"));
        }
        let _ = RegCloseKey(hkey);
    }
}
