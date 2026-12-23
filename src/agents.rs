use crate::models::{
    AgentKind, AgentQuotaWindow, AgentRunState, AgentSnapshot, HookStatePayload,
    IslandNotification, NotificationSourceKind, SubBotInfo,
};
use chrono::{DateTime, Local, TimeZone, Utc};
use regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::WaitForSingleObject;

const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Default)]
struct AgyQuotaCache {
    primary_5h: Option<AgentQuotaWindow>,
    secondary_weekly: Option<AgentQuotaWindow>,
    third_party_note: String,
}

#[derive(Clone, Default)]
struct GrokPersistenceCache {
    weekly_mtime_ms: u64,
    roster_mtime_ms: u64,
    weekly_quota: Option<AgentQuotaWindow>,
    plan_label: String,
    total_bots: usize,
    active_bots: usize,
    running_bots: usize,
    waiting_bot_name: String,
    running_bot_name: String,
    sub_bots: Vec<SubBotInfo>,
}

#[derive(Clone, Default)]
struct CachedFileInfo {
    mtime_ms: u64,
    len: u64,
    today_tokens: i64,
    session_tokens: i64,
    context_tokens: i64,
    context_window: i64,
    cache_hit_percent: f64,
    model_name: String,
    workspace_name: String,
    step_count: i32,
    last_event_type: String,
    last_tool_name: String,
    last_complete_marker: String,
    primary_quota: Option<AgentQuotaWindow>,
    secondary_quota: Option<AgentQuotaWindow>,
    plan_label: String,
}

struct MonitorInner {
    hooks_dir: PathBuf,
    codex_dir: PathBuf,
    claude_dir: PathBuf,
    agy_brain_dir: PathBuf,
    grok_appdata_dir: PathBuf,
    grok_home_dir: PathBuf,

    seeded: bool,
    file_cache: HashMap<PathBuf, CachedFileInfo>,
    last_alert_marker: HashMap<AgentKind, String>,

    // Tier-2 cached state (refreshed every ~15s)
    cached_procs: HashSet<String>,
    last_proc_scan: Option<Instant>,
    last_dir_scan: Option<Instant>,
    known_codex_files: Vec<PathBuf>,
    known_agy_files: Vec<PathBuf>,
    known_claude_files: Vec<PathBuf>,

    // Grok Bot live state
    grok_today_count: i32,
    grok_last_toast: Option<DateTime<Local>>,
    grok_last_summary: String,
    grok_cache: GrokPersistenceCache,

    // Official `agy usage --json` cache (updated asynchronously every ~60s)
    agy_quota: AgyQuotaCache,

    latest_snapshots: Vec<AgentSnapshot>,
}

pub struct AgentMonitor {
    inner: Arc<Mutex<MonitorInner>>,
    stop: Arc<AtomicBool>,
    force_refresh: Arc<AtomicBool>,
    force_agy_quota: Arc<AtomicBool>,
    on_update: Arc<dyn Fn(Vec<AgentSnapshot>) + Send + Sync>,
    on_alert: Arc<dyn Fn(IslandNotification) + Send + Sync>,
}

impl AgentMonitor {
    pub fn start<FU, FA>(
        initial_history: &[IslandNotification],
        on_update: FU,
        on_alert: FA,
    ) -> (Self, Vec<AgentSnapshot>)
    where
        FU: Fn(Vec<AgentSnapshot>) + Send + Sync + 'static,
        FA: Fn(IslandNotification) + Send + Sync + 'static,
    {
        let home = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".to_string());
        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".to_string());
        let app_data = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());

        let hooks_dir = PathBuf::from(&local_app).join("SoftIsland").join("hooks");
        let _ = fs::create_dir_all(&hooks_dir);

        let mut inner = MonitorInner {
            hooks_dir: hooks_dir.clone(),
            codex_dir: PathBuf::from(&home).join(".codex").join("sessions"),
            claude_dir: PathBuf::from(&home).join(".claude").join("projects"),
            agy_brain_dir: PathBuf::from(&home)
                .join(".gemini")
                .join("antigravity")
                .join("brain"),
            grok_appdata_dir: PathBuf::from(&app_data).join("Grok Bot"),
            grok_home_dir: PathBuf::from(&home).join(".grokbot"),
            seeded: false,
            file_cache: HashMap::new(),
            last_alert_marker: HashMap::new(),
            cached_procs: HashSet::new(),
            last_proc_scan: None,
            last_dir_scan: None,
            known_codex_files: Vec::new(),
            known_agy_files: Vec::new(),
            known_claude_files: Vec::new(),
            grok_today_count: 0,
            grok_last_toast: None,
            grok_last_summary: String::new(),
            grok_cache: GrokPersistenceCache::default(),
            agy_quota: AgyQuotaCache::default(),
            latest_snapshots: Vec::new(),
        };

        // Seed Grok Bot toast count from initial history
        let today = Local::now().date_naive();
        for n in initial_history {
            if n.primary_id.to_ascii_lowercase().contains("grok bot") {
                if n.arrival_local.date_naive() == today {
                    inner.grok_today_count += 1;
                }
                if inner
                    .grok_last_toast
                    .map(|t| n.arrival_local > t)
                    .unwrap_or(true)
                {
                    inner.grok_last_toast = Some(n.arrival_local);
                    inner.grok_last_summary = first_non_empty(&[&n.body, &n.title, "新消息"]);
                }
            }
        }

        // Initial baseline scan (no alerts emitted)
        let (initial_snaps, _) = inner.refresh(false, true);
        inner.seeded = true;

        let inner_arc = Arc::new(Mutex::new(inner));
        let stop = Arc::new(AtomicBool::new(false));
        let force_refresh = Arc::new(AtomicBool::new(false));
        let force_agy_quota = Arc::new(AtomicBool::new(true)); // Fetch immediately on startup
        let on_update_arc: Arc<dyn Fn(Vec<AgentSnapshot>) + Send + Sync> = Arc::new(on_update);
        let on_alert_arc: Arc<dyn Fn(IslandNotification) + Send + Sync> = Arc::new(on_alert);

        // Thread 0: Official `agy usage --json` quota fetcher (startup + every 60s + manual refresh)
        {
            let inner_q = inner_arc.clone();
            let stop_q = stop.clone();
            let force_q = force_agy_quota.clone();
            let upd_q = on_update_arc.clone();
            thread::spawn(move || {
                let mut ticks_since_fetch = 999u32;
                while !stop_q.load(Ordering::Relaxed) {
                    let triggered = force_q.swap(false, Ordering::AcqRel);
                    if triggered || ticks_since_fetch >= 120 {
                        ticks_since_fetch = 0;
                        if let Some(q) = fetch_agy_usage_official() {
                            let snaps = {
                                let mut g = inner_q.lock().unwrap();
                                g.agy_quota = q;
                                let (s, _) = g.refresh(false, false);
                                s
                            };
                            upd_q(snaps);
                        }
                    }
                    thread::sleep(Duration::from_millis(500));
                    ticks_since_fetch = ticks_since_fetch.saturating_add(1);
                }
            });
        }

        // Thread 1: Zero-CPU Win32 kernel change notification on SoftIsland\hooks
        {
            let inner_h = inner_arc.clone();
            let stop_h = stop.clone();
            let upd_h = on_update_arc.clone();
            let alert_h = on_alert_arc.clone();
            let dir_h = hooks_dir.clone();
            thread::spawn(move || {
                watch_hooks_dir(dir_h, stop_h, move || {
                    let (snaps, alerts) = {
                        let mut g = inner_h.lock().unwrap();
                        g.refresh(true, false)
                    };
                    upd_h(snaps);
                    for a in alerts {
                        alert_h(a);
                    }
                });
            });
        }

        // Thread 2: Ultra-low-overhead tiered poll (2.5s metadata-only, 15s process/dir refresh)
        {
            let inner_p = inner_arc.clone();
            let stop_p = stop.clone();
            let force_p = force_refresh.clone();
            let upd_p = on_update_arc.clone();
            let alert_p = on_alert_arc.clone();
            thread::spawn(move || {
                let mut tick = 0u32;
                while !stop_p.load(Ordering::Relaxed) {
                    // Sleep in 250ms chunks so shutdown and manual refresh react promptly
                    for _ in 0..10 {
                        if stop_p.load(Ordering::Relaxed) || force_p.swap(false, Ordering::AcqRel) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(250));
                    }
                    if stop_p.load(Ordering::Relaxed) {
                        break;
                    }
                    tick = tick.wrapping_add(1);
                    let full_rescan = tick % 6 == 0; // every ~15s
                    let (snaps, alerts) = {
                        let mut g = inner_p.lock().unwrap();
                        g.refresh(true, full_rescan)
                    };
                    upd_p(snaps);
                    for a in alerts {
                        alert_p(a);
                    }
                }
            });
        }

        (
            Self {
                inner: inner_arc,
                stop,
                force_refresh,
                force_agy_quota,
                on_update: on_update_arc,
                on_alert: on_alert_arc,
            },
            initial_snaps,
        )
    }

    pub fn trigger_refresh(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.last_proc_scan = None;
            g.last_dir_scan = None;
            g.grok_cache.weekly_mtime_ms = 0;
            g.grok_cache.roster_mtime_ms = 0;
        }
        self.force_refresh.store(true, Ordering::Release);
        self.force_agy_quota.store(true, Ordering::Release);
    }

    pub fn try_handle_external_toast(
        &self,
        toast: &IslandNotification,
        alerts_enabled: bool,
    ) -> bool {
        let lower = toast.primary_id.to_ascii_lowercase();
        if lower.contains("grok bot") {
            let (snaps, alert) = {
                let mut g = self.inner.lock().unwrap();
                g.grok_today_count += 1;
                g.grok_last_toast = Some(Local::now());
                g.grok_last_summary = first_non_empty(&[&toast.body, &toast.title, "Grok Bot 回复"]);
                let (s, _) = g.refresh(false, false);
                let a = if alerts_enabled {
                    Some(IslandNotification {
                        id: toast.id,
                        order: toast.order,
                        arrival_local: Local::now(),
                        primary_id: toast.primary_id.clone(),
                        app_name: "Grok Bot".to_string(),
                        source_kind: NotificationSourceKind::Other,
                        title: if toast.title.trim().is_empty() {
                            "Grok Bot 已完成".to_string()
                        } else {
                            format!("Grok Bot · {}", toast.title)
                        },
                        body: if toast.body.trim().is_empty() {
                            "任务有新进展".to_string()
                        } else {
                            toast.body.clone()
                        },
                        attribution: String::new(),
                        launch_uri: None,
                        otp_code: None,
                        accent_hex: "#A855F7".to_string(),
                        icon_kind: "spark".to_string(),
                        is_demo: false,
                    })
                } else {
                    None
                };
                (s, a)
            };
            (self.on_update)(snaps);
            if let Some(a) = alert {
                (self.on_alert)(a);
            }
            return true;
        }

        if lower.contains("openai.codex") {
            let (snaps, alert) = {
                let mut g = self.inner.lock().unwrap();
                let (s, _) = g.refresh(false, false);
                let marker = format!(
                    "codex-toast:{}:{}",
                    toast.id,
                    toast.arrival_local.timestamp_millis()
                );
                let a = if alerts_enabled && g.try_claim_alert(AgentKind::Codex, marker) {
                    let codex = s.iter().find(|x| x.kind == AgentKind::Codex);
                    let metrics = format_codex_short_metrics(codex);
                    let mut body = first_non_empty(&[&toast.body, &toast.title, "Codex 回合已完成"]);
                    if !metrics.is_empty() {
                        body = format!("{} · {}", body, metrics);
                    }
                    Some(IslandNotification {
                        id: toast.id,
                        order: toast.order,
                        arrival_local: Local::now(),
                        primary_id: toast.primary_id.clone(),
                        app_name: "Codex".to_string(),
                        source_kind: NotificationSourceKind::Other,
                        title: "Codex 任务完成".to_string(),
                        body,
                        attribution: String::new(),
                        launch_uri: None,
                        otp_code: None,
                        accent_hex: "#10A37F".to_string(),
                        icon_kind: "spark".to_string(),
                        is_demo: false,
                    })
                } else {
                    None
                };
                (s, a)
            };
            (self.on_update)(snaps);
            if let Some(a) = alert {
                (self.on_alert)(a);
            }
            return true;
        }

        false
    }
}

impl Drop for AgentMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn watch_hooks_dir<F: Fn()>(dir: PathBuf, stop: Arc<AtomicBool>, on_change: F) {
    let mut wide: Vec<u16> = dir.to_string_lossy().encode_utf16().collect();
    wide.push(0);
    unsafe {
        let Ok(handle) = FindFirstChangeNotificationW(
            PCWSTR(wide.as_ptr()),
            false,
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE,
        ) else {
            return;
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_invalid() {
            return;
        }
        while !stop.load(Ordering::Relaxed) {
            let wait = WaitForSingleObject(handle, 1000);
            if wait.0 == 0 {
                // WAIT_OBJECT_0: hook file updated! Brief 30ms coalesce
                thread::sleep(Duration::from_millis(30));
                on_change();
                let _ = FindNextChangeNotification(handle);
            }
        }
        let _ = FindCloseChangeNotification(handle);
    }
}

impl MonitorInner {
    fn refresh(&mut self, emit_alerts: bool, force_tier2: bool) -> (Vec<AgentSnapshot>, Vec<IslandNotification>) {
        let now = Instant::now();
        let need_procs = force_tier2
            || self
                .last_proc_scan
                .map(|t| now.duration_since(t) >= Duration::from_secs(14))
                .unwrap_or(true);
        if need_procs {
            self.cached_procs = list_running_processes_fast();
            self.last_proc_scan = Some(now);
        }

        let need_dirs = force_tier2
            || self
                .last_dir_scan
                .map(|t| now.duration_since(t) >= Duration::from_secs(15))
                .unwrap_or(true);
        if need_dirs {
            self.discover_session_files();
            self.last_dir_scan = Some(now);
        }

        let hooks = self.read_hook_files();
        let mut alerts = Vec::new();
        let mut snaps = Vec::with_capacity(4);
        snaps.push(self.collect_antigravity(&hooks, emit_alerts, &mut alerts));
        snaps.push(self.collect_codex(emit_alerts, &mut alerts));
        snaps.push(self.collect_claude(&hooks, emit_alerts, &mut alerts));
        snaps.push(self.collect_grok());

        self.latest_snapshots = snaps.clone();
        (snaps, alerts)
    }

    fn discover_session_files(&mut self) {
        let today = Local::now().date_naive();

        // 1. Codex: today's YYYY/MM/DD folder, or fallback to latest rollout
        self.known_codex_files.clear();
        let today_dir = self
            .codex_dir
            .join(today.format("%Y").to_string())
            .join(today.format("%m").to_string())
            .join(today.format("%d").to_string());
        if let Ok(rd) = fs::read_dir(&today_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    if name.starts_with("rollout-") && name.ends_with(".jsonl") {
                        self.known_codex_files.push(p);
                    }
                }
            }
        }
        if self.known_codex_files.is_empty() {
            if let Some(latest) = find_latest_codex_rollout(&self.codex_dir) {
                self.known_codex_files.push(latest);
            }
        }

        // 2. Antigravity: all brain/*/.system_generated/logs/transcript.jsonl modified today + newest overall
        self.known_agy_files.clear();
        let mut agy_best: Option<(u64, PathBuf)> = None;
        if let Ok(rd) = fs::read_dir(&self.agy_brain_dir) {
            for ent in rd.flatten() {
                let p = ent
                    .path()
                    .join(".system_generated")
                    .join("logs")
                    .join("transcript.jsonl");
                if let Ok(md) = fs::metadata(&p) {
                    let mtime_ms = meta_mtime_ms(&md);
                    let is_today = ms_to_local(mtime_ms).date_naive() == today;
                    if is_today {
                        self.known_agy_files.push(p.clone());
                    }
                    if agy_best.as_ref().map(|(b, _)| mtime_ms > *b).unwrap_or(true) {
                        agy_best = Some((mtime_ms, p));
                    }
                }
            }
        }
        if let Some((_, best)) = agy_best {
            if !self.known_agy_files.contains(&best) {
                self.known_agy_files.push(best);
            }
        }

        // 3. Claude: projects/*/*.jsonl modified today + newest overall
        self.known_claude_files.clear();
        let mut cl_best: Option<(u64, PathBuf)> = None;
        if let Ok(rd) = fs::read_dir(&self.claude_dir) {
            for proj in rd.flatten() {
                if let Ok(files) = fs::read_dir(proj.path()) {
                    for ent in files.flatten() {
                        let p = ent.path();
                        if p.extension().and_then(|s| s.to_str()) != Some("jsonl") {
                            continue;
                        }
                        if let Ok(md) = fs::metadata(&p) {
                            let mtime_ms = meta_mtime_ms(&md);
                            let is_today = ms_to_local(mtime_ms).date_naive() == today;
                            if is_today {
                                self.known_claude_files.push(p.clone());
                            }
                            if cl_best.as_ref().map(|(b, _)| mtime_ms > *b).unwrap_or(true) {
                                cl_best = Some((mtime_ms, p));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, best)) = cl_best {
            if !self.known_claude_files.contains(&best) {
                self.known_claude_files.push(best);
            }
        }
    }

    fn read_hook_files(&self) -> Vec<HookStatePayload> {
        let mut out = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.hooks_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.extension().and_then(|s| s.to_str()) != Some("json") {
                    continue;
                }
                if let Ok(raw) = read_shared_string(&p, 256 * 1024) {
                    if let Ok(h) = serde_json::from_str::<HookStatePayload>(&raw) {
                        out.push(h);
                    }
                }
            }
        }
        out
    }

    fn try_claim_alert(&mut self, kind: AgentKind, marker: String) -> bool {
        if self.last_alert_marker.get(&kind).map(|s| s == &marker).unwrap_or(false) {
            return false;
        }
        self.last_alert_marker.insert(kind, marker);
        true
    }

    fn collect_antigravity(
        &mut self,
        hooks: &[HookStatePayload],
        emit_alerts: bool,
        alerts: &mut Vec<IslandNotification>,
    ) -> AgentSnapshot {
        let proc_running = self.cached_procs.contains("antigravity");
        let mut snap = AgentSnapshot {
            kind: AgentKind::Antigravity,
            key: "antigravity".to_string(),
            display_name: "Antigravity".to_string(),
            short_name: "AGY".to_string(),
            workspace_name: String::new(),
            model_name: String::new(),
            state: if proc_running {
                AgentRunState::Idle
            } else {
                AgentRunState::Offline
            },
            activity_text: if proc_running {
                "待命中".to_string()
            } else {
                "未运行".to_string()
            },
            step_count: 0,
            context_tokens: 0,
            context_window: 1_000_000,
            context_percent: -1.0,
            cache_hit_percent: -1.0,
            session_total_tokens: 0,
            today_total_tokens: 0,
            primary_quota: self.agy_quota.primary_5h.clone(),
            secondary_quota: self.agy_quota.secondary_weekly.clone(),
            extra_quota_note: self.agy_quota.third_party_note.clone(),
            plan_label: String::new(),
            today_event_count: 0,
            total_sub_bots: 0,
            active_sub_bots: 0,
            sub_bots: Vec::new(),
            last_updated_local: None,
            is_process_running: proc_running,
            accent_hex: "#4285F4".to_string(),
        };

        let today = Local::now().date_naive();
        let mut today_total = 0i64;
        let mut latest_info: Option<CachedFileInfo> = None;
        let files = self.known_agy_files.clone();

        for path in files {
            let Ok(md) = fs::metadata(&path) else { continue };
            let mtime = meta_mtime_ms(&md);
            let len = md.len();
            let info = self.get_or_parse_agy(&path, mtime, len);
            if ms_to_local(mtime).date_naive() == today {
                today_total += info.today_tokens;
            }
            if latest_info.as_ref().map(|b| mtime > b.mtime_ms).unwrap_or(true) {
                latest_info = Some(info);
            }
        }

        if let Some(ref li) = latest_info {
            snap.model_name = li.model_name.clone();
            snap.context_tokens = li.context_tokens;
            snap.context_window = if li.context_window > 0 {
                li.context_window
            } else {
                1_000_000
            };
            if snap.context_tokens > 0 {
                snap.context_percent =
                    (snap.context_tokens as f64 * 100.0 / snap.context_window as f64).min(100.0);
            }
            snap.cache_hit_percent = li.cache_hit_percent;
            snap.session_total_tokens = li.session_tokens;
            snap.today_total_tokens = today_total;
            snap.step_count = li.step_count;
            snap.last_updated_local = Some(ms_to_local(li.mtime_ms));
        }

        let latest_hook = hooks
            .iter()
            .filter(|h| {
                let a = h.agent.to_ascii_lowercase();
                a == "agy" || a == "antigravity"
            })
            .max_by_key(|h| h.timestamp_utc_ms);

        let mut hook_handled = false;
        if let Some(h) = latest_hook {
            if h.timestamp_utc_ms > 0 {
                let hook_dt = ms_to_local(h.timestamp_utc_ms as u64);
                if !h.workspace.is_empty() {
                    snap.workspace_name = h.workspace.clone();
                }
                if snap.model_name.is_empty() && !h.model.is_empty() {
                    snap.model_name = format_model_name(&h.model);
                }
                if h.step_idx > snap.step_count {
                    snap.step_count = h.step_idx;
                }

                let age_sec = Local::now().signed_duration_since(hook_dt).num_seconds();
                let log_dt = snap.last_updated_local.unwrap_or(hook_dt);
                if age_sec < 1800 && hook_dt >= log_dt - chrono::Duration::seconds(3) {
                    hook_handled = true;
                    snap.last_updated_local = Some(hook_dt);
                    let ev = h.event_name.to_ascii_lowercase();
                    if ev == "stop" {
                        let has_err = h.error.as_deref().map(|s| !s.is_empty()).unwrap_or(false)
                            || h.termination_reason.eq_ignore_ascii_case("error");
                        snap.state = if has_err {
                            AgentRunState::Error
                        } else {
                            AgentRunState::Completed
                        };
                        snap.activity_text = if has_err {
                            "执行出错中断".to_string()
                        } else {
                            "本轮任务已完成".to_string()
                        };
                        let marker = format!("agy-stop:{}:{}", h.session_id, h.timestamp_utc_ms);
                        if emit_alerts && self.try_claim_alert(AgentKind::Antigravity, marker.clone())
                        {
                            let ctx_str = if snap.context_percent >= 0.0 {
                                format!(
                                    "上下文 {:.0}% ({})",
                                    snap.context_percent,
                                    AgentSnapshot::format_tokens(snap.context_tokens)
                                )
                            } else {
                                format!("共 {} 步", snap.step_count)
                            };
                            alerts.push(IslandNotification {
                                id: h.timestamp_utc_ms,
                                order: 0,
                                arrival_local: Local::now(),
                                primary_id: "agy".to_string(),
                                app_name: "Antigravity".to_string(),
                                source_kind: NotificationSourceKind::Other,
                                title: if has_err {
                                    "Antigravity 执行中断".to_string()
                                } else {
                                    "Antigravity 任务已完成".to_string()
                                },
                                body: h
                                    .error
                                    .clone()
                                    .filter(|s| !s.is_empty())
                                    .unwrap_or_else(|| {
                                        format!("{} · {}", snap.workspace_name, ctx_str)
                                    }),
                                attribution: String::new(),
                                launch_uri: None,
                                otp_code: None,
                                accent_hex: if has_err { "#FF453A" } else { "#4285F4" }.to_string(),
                                icon_kind: "spark".to_string(),
                                is_demo: false,
                            });
                        } else if !emit_alerts {
                            self.last_alert_marker.insert(AgentKind::Antigravity, marker);
                        }
                    } else if ev == "pretooluse" && age_sec < 90 {
                        snap.state = AgentRunState::Running;
                        snap.activity_text = format!("执行 {}", friendly_tool(&h.tool_name));
                    } else if (ev == "preinvocation" || ev == "posttooluse" || ev == "sessionstart")
                        && age_sec < 60
                    {
                        snap.state = AgentRunState::Running;
                        snap.activity_text = if ev == "posttooluse" && !h.tool_name.is_empty() {
                            format!("完成 {} · 思考中", friendly_tool(&h.tool_name))
                        } else {
                            "模型思考中".to_string()
                        };
                    }
                }
            }
        }

        if !hook_handled {
            if let Some(ref li) = latest_info {
                let age_sec = Local::now()
                    .signed_duration_since(ms_to_local(li.mtime_ms))
                    .num_seconds();
                if age_sec < 25 && !li.last_tool_name.is_empty() {
                    snap.state = AgentRunState::Running;
                    snap.activity_text = format!("执行 {}", friendly_tool(&li.last_tool_name));
                } else if age_sec < 25 && li.last_event_type == "USER_INPUT" {
                    snap.state = AgentRunState::Running;
                    snap.activity_text = "模型思考中".to_string();
                } else if age_sec < 600 {
                    snap.state = AgentRunState::Completed;
                    snap.activity_text = "本轮已完成".to_string();
                }
            }
        }

        snap
    }

    fn get_or_parse_agy(&mut self, path: &Path, mtime_ms: u64, len: u64) -> CachedFileInfo {
        if let Some(c) = self.file_cache.get(path) {
            if c.mtime_ms == mtime_ms && c.len == len {
                return c.clone();
            }
        }

        let mut info = CachedFileInfo {
            mtime_ms,
            len,
            context_window: 1_000_000,
            cache_hit_percent: -1.0,
            ..Default::default()
        };

        if let Ok(file) = OpenOptions::new().read(true).share_mode(FILE_SHARE_ALL).open(path) {
            let reader = BufReader::new(file);
            let today = Local::now().date_naive();
            for line in reader.lines().flatten() {
                if line.len() < 10 {
                    continue;
                }
                let has_tokens = line.contains("\"input_tokens\"");
                let has_type = line.contains("\"type\"");
                if !has_tokens && !has_type {
                    continue;
                }
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if let Some(step) = v.get("step_index").and_then(|x| x.as_i64()) {
                    if step as i32 > info.step_count {
                        info.step_count = step as i32;
                    }
                }
                if let Some(t) = v.get("type").and_then(|x| x.as_str()) {
                    info.last_event_type = t.to_string();
                    if t == "PLANNER_RESPONSE" {
                        info.last_tool_name.clear();
                    }
                }
                if let Some(m) = v.get("model").and_then(|x| x.as_str()) {
                    if !m.is_empty() {
                        info.model_name = format_model_name(m);
                    }
                }
                if let Some(tcs) = v.get("tool_calls").and_then(|x| x.as_array()) {
                    if let Some(last_tc) = tcs.last() {
                        if let Some(n) = last_tc
                            .get("name")
                            .or_else(|| last_tc.get("tool_name"))
                            .and_then(|x| x.as_str())
                        {
                            info.last_tool_name = n.to_string();
                        }
                    }
                }
                if has_tokens {
                    let inp = v.get("input_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                    let cache = v
                        .get("cache_read_tokens")
                        .and_then(|x| x.as_i64())
                        .unwrap_or(0);
                    let outp = v.get("output_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                    let ctx = inp + cache;
                    let turn_tot = ctx + outp;
                    if ctx > 0 {
                        info.context_tokens = ctx;
                        info.cache_hit_percent = cache as f64 * 100.0 / ctx as f64;
                    }
                    info.session_tokens += turn_tot;
                    let is_today_line = v
                        .get("created_at")
                        .and_then(|x| x.as_str())
                        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                        .map(|d| d.with_timezone(&Local).date_naive() == today)
                        .unwrap_or_else(|| ms_to_local(mtime_ms).date_naive() == today);
                    if is_today_line {
                        info.today_tokens += turn_tot;
                    }
                }
            }
        }
        if info.model_name.is_empty() {
            info.model_name = "Gemini".to_string();
        }
        self.file_cache.insert(path.to_path_buf(), info.clone());
        info
    }

    fn collect_codex(
        &mut self,
        emit_alerts: bool,
        alerts: &mut Vec<IslandNotification>,
    ) -> AgentSnapshot {
        let proc_running = self.cached_procs.contains("codex");
        let mut snap = AgentSnapshot {
            kind: AgentKind::Codex,
            key: "codex".to_string(),
            display_name: "Codex".to_string(),
            short_name: "Codex".to_string(),
            workspace_name: String::new(),
            model_name: "Codex".to_string(),
            state: if proc_running {
                AgentRunState::Idle
            } else {
                AgentRunState::Offline
            },
            activity_text: if proc_running {
                "待命中".to_string()
            } else {
                "未运行".to_string()
            },
            step_count: 0,
            context_tokens: 0,
            context_window: 258_400,
            context_percent: -1.0,
            cache_hit_percent: -1.0,
            session_total_tokens: 0,
            today_total_tokens: 0,
            primary_quota: None,
            secondary_quota: None,
            extra_quota_note: String::new(),
            plan_label: String::new(),
            today_event_count: 0,
            total_sub_bots: 0,
            active_sub_bots: 0,
            sub_bots: Vec::new(),
            last_updated_local: None,
            is_process_running: proc_running,
            accent_hex: "#10A37F".to_string(),
        };

        let today = Local::now().date_naive();
        let mut today_tokens = 0i64;
        let mut latest_info: Option<CachedFileInfo> = None;
        let files = self.known_codex_files.clone();

        for path in files {
            let Ok(md) = fs::metadata(&path) else { continue };
            let mtime = meta_mtime_ms(&md);
            let len = md.len();
            let info = self.get_or_parse_codex(&path, mtime, len);
            if ms_to_local(mtime).date_naive() == today {
                today_tokens += info.session_tokens;
            }
            if latest_info.as_ref().map(|b| mtime > b.mtime_ms).unwrap_or(true) {
                latest_info = Some(info);
            }
        }

        if let Some(li) = latest_info {
            snap.workspace_name = li.workspace_name.clone();
            snap.plan_label = li.plan_label.clone();
            snap.model_name = if li.plan_label.is_empty() {
                "Codex".to_string()
            } else {
                format!("Codex {}", li.plan_label)
            };
            snap.context_tokens = li.context_tokens;
            snap.context_window = if li.context_window > 0 {
                li.context_window
            } else {
                258_400
            };
            if snap.context_tokens > 0 {
                snap.context_percent =
                    (snap.context_tokens as f64 * 100.0 / snap.context_window as f64).min(100.0);
            }
            snap.cache_hit_percent = li.cache_hit_percent;
            snap.session_total_tokens = li.session_tokens;
            snap.today_total_tokens = if today_tokens > 0 {
                today_tokens
            } else {
                li.session_tokens
            };
            snap.primary_quota = li.primary_quota.clone();
            snap.secondary_quota = li.secondary_quota.clone();
            let updated = ms_to_local(li.mtime_ms);
            snap.last_updated_local = Some(updated);

            let age_sec = Local::now().signed_duration_since(updated).num_seconds();
            if li.last_event_type == "task_complete" {
                if age_sec < 1800 {
                    snap.state = AgentRunState::Completed;
                    snap.activity_text = "回合已完成".to_string();
                }
                let marker = format!("codex-complete:{}", li.last_complete_marker);
                if emit_alerts
                    && !li.last_complete_marker.is_empty()
                    && age_sec < 60
                    && self.try_claim_alert(AgentKind::Codex, marker.clone())
                {
                    let metrics = format_codex_short_metrics(Some(&snap));
                    alerts.push(IslandNotification {
                        id: Local::now().timestamp_millis(),
                        order: 0,
                        arrival_local: Local::now(),
                        primary_id: "codex".to_string(),
                        app_name: "Codex".to_string(),
                        source_kind: NotificationSourceKind::Other,
                        title: "Codex 任务已完成".to_string(),
                        body: if snap.workspace_name.is_empty() {
                            metrics
                        } else {
                            format!("{} · {}", snap.workspace_name, metrics)
                        },
                        attribution: String::new(),
                        launch_uri: None,
                        otp_code: None,
                        accent_hex: "#10A37F".to_string(),
                        icon_kind: "spark".to_string(),
                        is_demo: false,
                    });
                } else if !emit_alerts && !li.last_complete_marker.is_empty() {
                    self.last_alert_marker.insert(AgentKind::Codex, marker);
                }
            } else if age_sec < 35 {
                snap.state = AgentRunState::Running;
                if !li.last_tool_name.is_empty() {
                    snap.activity_text = format!("执行 {}", friendly_tool(&li.last_tool_name));
                } else if li.last_event_type == "reasoning" {
                    snap.activity_text = "深度推理中".to_string();
                } else {
                    snap.activity_text = "运行中".to_string();
                }
            }
        }

        snap
    }

    fn get_or_parse_codex(&mut self, path: &Path, mtime_ms: u64, len: u64) -> CachedFileInfo {
        if let Some(c) = self.file_cache.get(path) {
            if c.mtime_ms == mtime_ms && c.len == len {
                return c.clone();
            }
        }

        let mut info = CachedFileInfo {
            mtime_ms,
            len,
            context_window: 258_400,
            cache_hit_percent: -1.0,
            ..Default::default()
        };

        // 1. Head 64KB regex for workspace cwd
        if let Ok(head) = read_file_head(path, 65536) {
            static CWD_RE: OnceLock<Regex> = OnceLock::new();
            let re = CWD_RE.get_or_init(|| Regex::new(r#""cwd"\s*:\s*"((?:[^"\\]|\\.)+)""#).unwrap());
            if let Some(cap) = re.captures(&head) {
                if let Some(m) = cap.get(1) {
                    let unescaped = m.as_str().replace("\\\\", "\\");
                    if let Some(base) = Path::new(&unescaped).file_name().and_then(|s| s.to_str()) {
                        info.workspace_name = base.to_string();
                    }
                }
            }
        }

        // 2. Tail 220KB (expand to 1.2MB if large tool output pushed token_count further back)
        let mut tail = read_file_tail(path, 220 * 1024).unwrap_or_default();
        if !tail.contains("\"token_count\"") && len > 220 * 1024 {
            tail = read_file_tail(path, 1200 * 1024).unwrap_or(tail);
        }

        for line in tail.lines().rev() {
            let l = line.trim();
            if l.len() < 10 || !l.starts_with('{') {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(l) else {
                continue;
            };
            let typ = v.get("type").and_then(|x| x.as_str()).unwrap_or("");
            let payload = v.get("payload");
            let ptype = payload
                .and_then(|p| p.get("type"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let ts = v.get("timestamp").and_then(|x| x.as_str()).unwrap_or("");

            if info.last_event_type.is_empty() {
                match ptype {
                    "task_complete" => {
                        info.last_event_type = "task_complete".to_string();
                        info.last_complete_marker = format!(
                            "{}:{}",
                            path.file_name().and_then(|s| s.to_str()).unwrap_or(""),
                            if ts.is_empty() {
                                len.to_string()
                            } else {
                                ts.to_string()
                            }
                        );
                    }
                    "function_call" | "custom_tool_call" => {
                        info.last_event_type = ptype.to_string();
                        if let Some(name) = payload.and_then(|p| p.get("name")).and_then(|x| x.as_str()) {
                            info.last_tool_name = name.to_string();
                        }
                    }
                    "reasoning" | "message" => {
                        info.last_event_type = ptype.to_string();
                    }
                    _ => {}
                }
            }

            if info.session_tokens == 0 && typ == "event_msg" && ptype == "token_count" {
                if let Some(p) = payload {
                    if let Some(idict) = p.get("info") {
                        if let Some(cw) = idict.get("model_context_window").and_then(|x| x.as_i64()) {
                            if cw > 0 {
                                info.context_window = cw;
                            }
                        }
                        if let Some(tot) = idict.get("total_token_usage") {
                            info.session_tokens =
                                tot.get("total_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                            let tin = tot.get("input_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                            let tcache = tot
                                .get("cached_input_tokens")
                                .and_then(|x| x.as_i64())
                                .unwrap_or(0);
                            if tin > 0 {
                                info.cache_hit_percent = tcache as f64 * 100.0 / tin as f64;
                            }
                        }
                        if let Some(last) = idict.get("last_token_usage") {
                            let lin = last.get("input_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                            let ltot = last.get("total_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
                            info.context_tokens = if lin > 0 { lin } else { ltot };
                        }
                    }
                    if let Some(rl) = p.get("rate_limits") {
                        if let Some(plan) = rl.get("plan_type").and_then(|x| x.as_str()) {
                            info.plan_label = title_case(plan);
                        }
                        info.primary_quota = parse_codex_quota(rl.get("primary"), "5h");
                        info.secondary_quota = parse_codex_quota(rl.get("secondary"), "7d");
                    }
                }
            }

            if !info.last_event_type.is_empty() && info.session_tokens > 0 {
                break;
            }
        }

        self.file_cache.insert(path.to_path_buf(), info.clone());
        info
    }

    fn collect_claude(
        &mut self,
        hooks: &[HookStatePayload],
        emit_alerts: bool,
        alerts: &mut Vec<IslandNotification>,
    ) -> AgentSnapshot {
        let proc_running = self.cached_procs.contains("claude");
        let mut snap = AgentSnapshot {
            kind: AgentKind::ClaudeCode,
            key: "claude".to_string(),
            display_name: "Claude Code".to_string(),
            short_name: "Claude".to_string(),
            workspace_name: String::new(),
            model_name: "Claude".to_string(),
            state: if proc_running {
                AgentRunState::Idle
            } else {
                AgentRunState::Offline
            },
            activity_text: if proc_running {
                "待命中".to_string()
            } else {
                "未运行".to_string()
            },
            step_count: 0,
            context_tokens: 0,
            context_window: 200_000,
            context_percent: -1.0,
            cache_hit_percent: -1.0,
            session_total_tokens: 0,
            today_total_tokens: 0,
            primary_quota: None,
            secondary_quota: None,
            extra_quota_note: String::new(),
            plan_label: String::new(),
            today_event_count: 0,
            total_sub_bots: 0,
            active_sub_bots: 0,
            sub_bots: Vec::new(),
            last_updated_local: None,
            is_process_running: proc_running,
            accent_hex: "#D97757".to_string(),
        };

        let today = Local::now().date_naive();
        let mut today_tokens = 0i64;
        let mut latest_info: Option<CachedFileInfo> = None;
        let files = self.known_claude_files.clone();

        for path in files {
            let Ok(md) = fs::metadata(&path) else { continue };
            let mtime = meta_mtime_ms(&md);
            let len = md.len();
            let info = self.get_or_parse_claude(&path, mtime, len);
            if ms_to_local(mtime).date_naive() == today {
                today_tokens += info.today_tokens;
            }
            if latest_info.as_ref().map(|b| mtime > b.mtime_ms).unwrap_or(true) {
                latest_info = Some(info);
            }
        }

        if let Some(ref li) = latest_info {
            snap.model_name = li.model_name.clone();
            snap.workspace_name = li.workspace_name.clone();
            snap.context_tokens = li.context_tokens;
            snap.context_window = if li.context_window > 0 {
                li.context_window
            } else {
                200_000
            };
            if snap.context_tokens > 0 {
                snap.context_percent =
                    (snap.context_tokens as f64 * 100.0 / snap.context_window as f64).min(100.0);
            }
            snap.cache_hit_percent = li.cache_hit_percent;
            snap.session_total_tokens = li.session_tokens;
            snap.today_total_tokens = today_tokens;
            snap.last_updated_local = Some(ms_to_local(li.mtime_ms));
        }

        let latest_hook = hooks
            .iter()
            .filter(|h| h.agent.eq_ignore_ascii_case("claude"))
            .max_by_key(|h| h.timestamp_utc_ms);

        let mut hook_handled = false;
        if let Some(h) = latest_hook {
            if h.timestamp_utc_ms > 0 {
                let hook_dt = ms_to_local(h.timestamp_utc_ms as u64);
                if !h.workspace.is_empty() {
                    snap.workspace_name = h.workspace.clone();
                }
                let age_sec = Local::now().signed_duration_since(hook_dt).num_seconds();
                if age_sec < 1800 {
                    hook_handled = true;
                    snap.last_updated_local = Some(hook_dt);
                    let ev = h.event_name.to_ascii_lowercase();
                    if ev == "notification" {
                        snap.state = AgentRunState::WaitingInput;
                        snap.activity_text = "等待确认 / 输入".to_string();
                        let marker = format!("claude-notif:{}:{}", h.session_id, h.timestamp_utc_ms);
                        if emit_alerts && self.try_claim_alert(AgentKind::ClaudeCode, marker.clone())
                        {
                            alerts.push(IslandNotification {
                                id: h.timestamp_utc_ms,
                                order: 0,
                                arrival_local: Local::now(),
                                primary_id: "claude".to_string(),
                                app_name: "Claude Code".to_string(),
                                source_kind: NotificationSourceKind::Other,
                                title: "Claude Code 等待确认".to_string(),
                                body: if h.message.is_empty() {
                                    format!("{} · 需要你的审批或输入", snap.workspace_name)
                                } else {
                                    h.message.clone()
                                },
                                attribution: String::new(),
                                launch_uri: None,
                                otp_code: None,
                                accent_hex: "#FF9F0A".to_string(),
                                icon_kind: "bell".to_string(),
                                is_demo: false,
                            });
                        } else if !emit_alerts {
                            self.last_alert_marker.insert(AgentKind::ClaudeCode, marker);
                        }
                    } else if ev == "stop" {
                        snap.state = AgentRunState::Completed;
                        snap.activity_text = "本轮任务已完成".to_string();
                        let marker = format!("claude-stop:{}:{}", h.session_id, h.timestamp_utc_ms);
                        if emit_alerts && self.try_claim_alert(AgentKind::ClaudeCode, marker.clone())
                        {
                            let body = if snap.context_percent >= 0.0 {
                                format!(
                                    "{} · 上下文 {:.0}% · 今日 {}",
                                    snap.workspace_name,
                                    snap.context_percent,
                                    AgentSnapshot::format_tokens(snap.today_total_tokens)
                                )
                            } else {
                                "回合已完成".to_string()
                            };
                            alerts.push(IslandNotification {
                                id: h.timestamp_utc_ms,
                                order: 0,
                                arrival_local: Local::now(),
                                primary_id: "claude".to_string(),
                                app_name: "Claude Code".to_string(),
                                source_kind: NotificationSourceKind::Other,
                                title: "Claude Code 任务完成".to_string(),
                                body,
                                attribution: String::new(),
                                launch_uri: None,
                                otp_code: None,
                                accent_hex: "#D97757".to_string(),
                                icon_kind: "spark".to_string(),
                                is_demo: false,
                            });
                        } else if !emit_alerts {
                            self.last_alert_marker.insert(AgentKind::ClaudeCode, marker);
                        }
                    } else if ev == "pretooluse" && age_sec < 90 {
                        snap.state = AgentRunState::Running;
                        snap.activity_text = format!("执行 {}", friendly_tool(&h.tool_name));
                    } else if ev == "posttooluse" && age_sec < 60 {
                        snap.state = AgentRunState::Running;
                        snap.activity_text = "模型思考中".to_string();
                    }
                }
            }
        }

        if !hook_handled {
            if let Some(dt) = snap.last_updated_local {
                if Local::now().signed_duration_since(dt).num_seconds() < 25 {
                    snap.state = AgentRunState::Running;
                    snap.activity_text = "运行中".to_string();
                }
            }
        }

        snap
    }

    fn get_or_parse_claude(&mut self, path: &Path, mtime_ms: u64, len: u64) -> CachedFileInfo {
        if let Some(c) = self.file_cache.get(path) {
            if c.mtime_ms == mtime_ms && c.len == len {
                return c.clone();
            }
        }

        let mut info = CachedFileInfo {
            mtime_ms,
            len,
            context_window: 200_000,
            cache_hit_percent: -1.0,
            ..Default::default()
        };

        let today = Local::now().date_naive();
        let parse_full = ms_to_local(mtime_ms).date_naive() == today && len <= 25 * 1024 * 1024;

        let mut handle_line = |line: &str| {
            if line.len() < 15 || !line.contains("\"usage\"") {
                return;
            }
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                return;
            };
            if let Some(cwd) = v.get("cwd").and_then(|x| x.as_str()) {
                if let Some(base) = Path::new(cwd).file_name().and_then(|s| s.to_str()) {
                    info.workspace_name = base.to_string();
                }
            }
            let Some(msg) = v.get("message") else { return };
            if let Some(m) = msg.get("model").and_then(|x| x.as_str()) {
                if !m.is_empty() {
                    info.model_name = format_model_name(m);
                }
            }
            let Some(u) = msg.get("usage") else { return };
            let inp = u.get("input_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
            let cr = u
                .get("cache_read_input_tokens")
                .and_then(|x| x.as_i64())
                .unwrap_or(0);
            let cc = u
                .get("cache_creation_input_tokens")
                .and_then(|x| x.as_i64())
                .unwrap_or(0);
            let outp = u.get("output_tokens").and_then(|x| x.as_i64()).unwrap_or(0);
            let ctx = inp + cr + cc;
            let tot = ctx + outp;
            if ctx > 0 {
                info.context_tokens = ctx;
                info.cache_hit_percent = cr as f64 * 100.0 / ctx as f64;
            }
            info.session_tokens += tot;
            if let Some(ts) = v.get("timestamp").and_then(|x| x.as_str()) {
                if let Ok(dt) = DateTime::parse_from_rfc3339(ts) {
                    if dt.with_timezone(&Local).date_naive() == today {
                        info.today_tokens += tot;
                    }
                }
            }
        };

        if parse_full {
            if let Ok(file) = OpenOptions::new().read(true).share_mode(FILE_SHARE_ALL).open(path) {
                for line in BufReader::new(file).lines().flatten() {
                    handle_line(&line);
                }
            }
        } else if let Ok(tail) = read_file_tail(path, 220 * 1024) {
            for line in tail.lines() {
                handle_line(line);
            }
        }

        if info.model_name.is_empty() {
            info.model_name = "Claude".to_string();
        }
        info.context_window = if info.context_tokens > 200_000 {
            1_000_000
        } else {
            200_000
        };
        self.file_cache.insert(path.to_path_buf(), info.clone());
        info
    }

    fn collect_grok(&mut self) -> AgentSnapshot {
        let proc_alive = self.cached_procs.iter().any(|p| p.contains("grok"));
        let mut hb_dt: Option<DateTime<Local>> = None;

        let sess_dir = self.grok_appdata_dir.join("dune-reliability").join("sessions");
        if let Ok(rd) = fs::read_dir(&sess_dir) {
            for ent in rd.flatten() {
                let p = ent.path();
                if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                    if !name.ends_with(".running.json") {
                        continue;
                    }
                    if let Ok(md) = fs::metadata(&p) {
                        let dt = ms_to_local(meta_mtime_ms(&md));
                        if hb_dt.map(|b| dt > b).unwrap_or(true) {
                            hb_dt = Some(dt);
                        }
                    }
                    if let Ok(raw) = read_shared_string(&p, 64 * 1024) {
                        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                            if let Some(ms) = v.get("heartbeatAtMs").and_then(|x| x.as_u64()) {
                                if ms > 1_000_000_000_000 {
                                    let dt = ms_to_local(ms);
                                    if hb_dt.map(|b| dt > b).unwrap_or(true) {
                                        hb_dt = Some(dt);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        let exec_daemon = self.grok_home_dir.join("local-exec-daemon.json");
        if let Ok(md) = fs::metadata(&exec_daemon) {
            let dt = ms_to_local(meta_mtime_ms(&md));
            if hb_dt.map(|b| dt > b).unwrap_or(true) {
                hb_dt = Some(dt);
            }
        }

        let exec_log = self.grok_home_dir.join("local-exec-daemon.log");
        let exec_fresh = fs::metadata(&exec_log)
            .map(|md| {
                let dt = ms_to_local(meta_mtime_ms(&md));
                Local::now().signed_duration_since(dt).num_seconds() < 30
            })
            .unwrap_or(false);

        self.refresh_grok_persistence(exec_fresh);

        let hb_fresh = hb_dt
            .map(|d| Local::now().signed_duration_since(d).num_seconds() < 180)
            .unwrap_or(false);
        let online = proc_alive || hb_fresh || exec_fresh;

        let latest_bot_dt = self
            .grok_cache
            .sub_bots
            .first()
            .and_then(|b| b.last_activity_local);
        let latest_act = [self.grok_last_toast, hb_dt, latest_bot_dt]
            .into_iter()
            .flatten()
            .max();

        let (state, activity) = if !online {
            (AgentRunState::Offline, "未运行".to_string())
        } else if !self.grok_cache.waiting_bot_name.is_empty() {
            (
                AgentRunState::WaitingInput,
                format!("{} 等待确认", self.grok_cache.waiting_bot_name),
            )
        } else if self.grok_cache.running_bots > 0 {
            let txt = if self.grok_cache.running_bots == 1 {
                format!("{} 运行中", self.grok_cache.running_bot_name)
            } else {
                format!(
                    "{} 个 Bot 运行中（{} 等）",
                    self.grok_cache.running_bots, self.grok_cache.running_bot_name
                )
            };
            (AgentRunState::Running, txt)
        } else {
            let unread_bots = self
                .grok_cache
                .sub_bots
                .iter()
                .filter(|b| b.unread_count > 0)
                .count();
            if unread_bots > 0 {
                (
                    AgentRunState::Completed,
                    format!(
                        "{} 个 Bot 有新回复 · 共 {} 个",
                        unread_bots, self.grok_cache.total_bots
                    ),
                )
            } else if self.grok_cache.total_bots > 0 {
                (
                    AgentRunState::Idle,
                    format!(
                        "{} 个近期活跃 · 今日提醒 {}",
                        self.grok_cache.active_bots, self.grok_today_count
                    ),
                )
            } else {
                (AgentRunState::Idle, "在线心跳正常 · 等待新消息".to_string())
            }
        };

        let model_lbl = if self.grok_cache.plan_label.is_empty() {
            "Desktop".to_string()
        } else {
            self.grok_cache.plan_label.clone()
        };
        let ws_lbl = if self.grok_cache.total_bots > 0 {
            format!("{} 个 Bot", self.grok_cache.total_bots)
        } else {
            "多 Bot 联动".to_string()
        };

        AgentSnapshot {
            kind: AgentKind::GrokBot,
            key: "grokbot".to_string(),
            display_name: "Grok Bot".to_string(),
            short_name: "Grok".to_string(),
            workspace_name: ws_lbl,
            model_name: model_lbl,
            state,
            activity_text: activity,
            step_count: 0,
            context_tokens: 0,
            context_window: 0,
            context_percent: -1.0,
            cache_hit_percent: -1.0,
            session_total_tokens: 0,
            today_total_tokens: 0,
            primary_quota: self.grok_cache.weekly_quota.clone(),
            secondary_quota: None,
            extra_quota_note: String::new(),
            plan_label: self.grok_cache.plan_label.clone(),
            today_event_count: self.grok_today_count,
            total_sub_bots: self.grok_cache.total_bots,
            active_sub_bots: self.grok_cache.active_bots,
            sub_bots: self.grok_cache.sub_bots.clone(),
            last_updated_local: latest_act,
            is_process_running: online,
            accent_hex: "#A855F7".to_string(),
        }
    }

    fn refresh_grok_persistence(&mut self, exec_fresh: bool) {
        let dir = self.grok_appdata_dir.join("sand-client-persistence");
        let Ok(rd) = fs::read_dir(&dir) else { return };

        let mut weekly_file: Option<(PathBuf, u64)> = None;
        let mut roster_file: Option<(PathBuf, u64)> = None;
        let mut replica_files: HashMap<String, PathBuf> = HashMap::new();

        for ent in rd.flatten() {
            let p = ent.path();
            let Some(fname) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let decoded = decode_base32_lower(fname);
            let Ok(md) = fs::metadata(&p) else { continue };
            let mt = meta_mtime_ms(&md);

            if decoded.contains(".weekly-usage.cache") {
                if weekly_file.as_ref().map(|(_, m)| mt > *m).unwrap_or(true) {
                    weekly_file = Some((p, mt));
                }
            } else if decoded.contains(".roster.last-roster") {
                if roster_file.as_ref().map(|(_, m)| mt > *m).unwrap_or(true) {
                    roster_file = Some((p, mt));
                }
            } else if let Some(pos) = decoded.find(".transcript.replicas.") {
                let bot_id = &decoded[pos + ".transcript.replicas.".len()..];
                if bot_id.len() >= 16 {
                    replica_files.insert(bot_id.to_string(), p);
                }
            }
        }

        if let Some((wp, wmt)) = weekly_file {
            if wmt != self.grok_cache.weekly_mtime_ms {
                self.grok_cache.weekly_mtime_ms = wmt;
                if let Ok(raw) = read_shared_string(&wp, 64 * 1024) {
                    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                        if let Some(u) = v
                            .get("value")
                            .and_then(|x| x.get("reading"))
                            .and_then(|x| x.get("usage"))
                        {
                            if let Some(pct_used) = u.get("percentUsed").and_then(|x| x.as_f64()) {
                                let rem = (100.0 - pct_used).clamp(0.0, 100.0);
                                let reset = u
                                    .get("nextResetMs")
                                    .and_then(|x| x.as_u64())
                                    .filter(|&ms| ms > 1_000_000_000_000)
                                    .map(ms_to_local);
                                self.grok_cache.weekly_quota = Some(AgentQuotaWindow {
                                    label: "周".to_string(),
                                    remaining_percent: rem,
                                    resets_at_local: reset,
                                });
                            }
                            if let Some(plan) = u
                                .get("unifiedPlanName")
                                .or_else(|| u.get("grokPlanLabel"))
                                .and_then(|x| x.as_str())
                            {
                                self.grok_cache.plan_label = plan.to_string();
                            }
                        }
                    }
                }
            }
        }

        if let Some((rp, rmt)) = roster_file {
            if rmt != self.grok_cache.roster_mtime_ms
                || exec_fresh
                || self.grok_cache.running_bots > 0
            {
                self.grok_cache.roster_mtime_ms = rmt;
                if let Ok(raw) = read_shared_string(&rp, 512 * 1024) {
                    if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                        if let Some(rows) = v
                            .get("value")
                            .and_then(|x| x.get("rows"))
                            .and_then(|x| x.as_array())
                        {
                            let now_ms = Utc::now().timestamp_millis() as u64;
                            let mut parsed = Vec::new();
                            let mut total_visible = 0usize;
                            let mut active_cnt = 0usize;
                            let mut running_cnt = 0usize;
                            let mut waiting_name = String::new();
                            let mut running_name = String::new();

                            for row in rows {
                                let hidden = row
                                    .get("isHiddenFromSidebar")
                                    .and_then(|x| x.as_bool())
                                    .unwrap_or(false)
                                    || row
                                        .get("isRemovedFromSidebar")
                                        .and_then(|x| x.as_bool())
                                        .unwrap_or(false);
                                if hidden {
                                    continue;
                                }
                                total_visible += 1;

                                let id = row
                                    .get("id")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .to_string();
                                let name = row
                                    .get("name")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("Bot")
                                    .trim()
                                    .to_string();
                                // Use true activity timestamp from roster (NOT replica file mtime, which
                                // Grok Bot updates during background sync even for days-old idle bots!)
                                let last_act_ms = row
                                    .get("lastActivityAt")
                                    .or_else(|| row.get("updatedAt"))
                                    .and_then(|x| x.as_u64())
                                    .unwrap_or(0);
                                let mut eff_ms = last_act_ms;
                                let mut replica_streaming = false;
                                let mut replica_pending_user = false;

                                // For recently active bots (< 15 min), inspect replica tail for real streaming/pending turn
                                if last_act_ms > 0 && now_ms.saturating_sub(last_act_ms) < 900_000 {
                                    if let Some(rep_path) = replica_files.get(&id) {
                                        let (rep_ts, is_str, pending_usr) =
                                            inspect_grok_replica_tail(rep_path, now_ms);
                                        if rep_ts > eff_ms {
                                            eff_ms = rep_ts;
                                        }
                                        replica_streaming = is_str;
                                        replica_pending_user = pending_usr;
                                    }
                                }

                                let age_sec = now_ms.saturating_sub(eff_ms) / 1000;

                                let awaiting = row
                                    .get("awaitingUserResponse")
                                    .map(|x| !x.is_null())
                                    .unwrap_or(false);
                                let has_unread = row
                                    .get("hasUnread")
                                    .and_then(|x| x.as_bool())
                                    .unwrap_or(false);
                                let raw_unread = row
                                    .get("unreadCount")
                                    .and_then(|x| x.as_i64())
                                    .unwrap_or(0) as i32;
                                let unread_cnt = if raw_unread > 0 {
                                    raw_unread
                                } else if has_unread {
                                    1
                                } else {
                                    0
                                };

                                let preview = row
                                    .get("lastEntry")
                                    .and_then(|le| {
                                        le.get("sessionPreview")
                                            .and_then(|sp| sp.get("text"))
                                            .or_else(|| le.get("text"))
                                    })
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("")
                                    .replace(['\r', '\n'], " ");

                                let is_running = replica_streaming
                                    || replica_pending_user
                                    || age_sec < 60
                                    || (exec_fresh && age_sec < 180);

                                let state = if awaiting {
                                    if waiting_name.is_empty() {
                                        waiting_name = name.clone();
                                    }
                                    active_cnt += 1;
                                    AgentRunState::WaitingInput
                                } else if is_running {
                                    running_cnt += 1;
                                    active_cnt += 1;
                                    if running_name.is_empty() {
                                        running_name = name.clone();
                                    }
                                    AgentRunState::Running
                                } else if unread_cnt > 0 {
                                    active_cnt += 1;
                                    AgentRunState::Completed
                                } else if age_sec < 1800 {
                                    active_cnt += 1;
                                    AgentRunState::Idle
                                } else {
                                    AgentRunState::Idle
                                };

                                let color_name = row
                                    .get("avatarColor")
                                    .and_then(|x| x.as_str())
                                    .unwrap_or("");
                                let accent = map_grok_avatar_color(color_name);

                                parsed.push((
                                    eff_ms,
                                    SubBotInfo {
                                        id,
                                        name,
                                        state,
                                        preview,
                                        accent_hex: accent.to_string(),
                                        unread_count: unread_cnt,
                                        last_activity_local: if eff_ms > 1_000_000_000_000 {
                                            Some(ms_to_local(eff_ms))
                                        } else {
                                            None
                                        },
                                    },
                                ));
                            }

                            parsed.sort_by(|(t_a, a), (t_b, b)| {
                                let prio = |s: &SubBotInfo| -> u8 {
                                    match s.state {
                                        AgentRunState::WaitingInput => 0,
                                        AgentRunState::Running => 1,
                                        AgentRunState::Completed => 2,
                                        _ => 3,
                                    }
                                };
                                prio(a).cmp(&prio(b)).then_with(|| t_b.cmp(t_a))
                            });

                            self.grok_cache.total_bots = total_visible;
                            self.grok_cache.active_bots = active_cnt;
                            self.grok_cache.running_bots = running_cnt;
                            self.grok_cache.waiting_bot_name = waiting_name;
                            self.grok_cache.running_bot_name = running_name;
                            self.grok_cache.sub_bots =
                                parsed.into_iter().take(6).map(|(_, b)| b).collect();
                        }
                    }
                }
            }
        }
    }
}

fn list_running_processes_fast() -> HashSet<String> {
    let mut set = HashSet::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return set;
        };
        if snap == INVALID_HANDLE_VALUE || snap.is_invalid() {
            return set;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
                let stem = name.strip_suffix(".exe").unwrap_or(&name).to_string();
                set.insert(stem);
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
    }
    set
}

fn find_latest_codex_rollout(root: &Path) -> Option<PathBuf> {
    let mut best: Option<(u64, PathBuf)> = None;
    fn walk(dir: &Path, best: &mut Option<(u64, PathBuf)>, depth: u8) {
        if depth > 4 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else { return };
        for ent in rd.flatten() {
            let p = ent.path();
            if p.is_dir() {
                walk(&p, best, depth + 1);
            } else if let Some(n) = p.file_name().and_then(|s| s.to_str()) {
                if n.starts_with("rollout-") && n.ends_with(".jsonl") {
                    if let Ok(md) = fs::metadata(&p) {
                        let m = meta_mtime_ms(&md);
                        if best.as_ref().map(|(b, _)| m > *b).unwrap_or(true) {
                            *best = Some((m, p));
                        }
                    }
                }
            }
        }
    }
    walk(root, &mut best, 0);
    best.map(|(_, p)| p)
}

fn parse_codex_quota(v: Option<&Value>, fallback_label: &str) -> Option<AgentQuotaWindow> {
    let d = v?;
    let pct_used = d.get("used_percent").and_then(|x| x.as_f64())?;
    let win_min = d.get("window_minutes").and_then(|x| x.as_i64()).unwrap_or(0);
    let label = if win_min >= 1440 {
        format!("{}d", win_min / 1440)
    } else if win_min >= 60 {
        format!("{}h", win_min / 60)
    } else if win_min > 0 {
        format!("{}m", win_min)
    } else {
        fallback_label.to_string()
    };
    let resets_at_local = d
        .get("resets_at")
        .and_then(|x| x.as_i64())
        .filter(|&ts| ts > 1_000_000_000)
        .and_then(|ts| Utc.timestamp_opt(ts, 0).single())
        .map(|u| u.with_timezone(&Local));

    Some(AgentQuotaWindow {
        label,
        remaining_percent: (100.0 - pct_used).clamp(0.0, 100.0),
        resets_at_local,
    })
}

fn format_codex_short_metrics(codex: Option<&AgentSnapshot>) -> String {
    let Some(c) = codex else {
        return String::new();
    };
    let mut parts = Vec::new();
    if c.context_percent >= 0.0 {
        parts.push(format!("上下文 {:.0}%", c.context_percent));
    }
    if let Some(ref q) = c.primary_quota {
        parts.push(format!("{}剩余 {:.0}%", q.label, q.remaining_percent));
    }
    parts.join(" · ")
}

fn fetch_agy_usage_official() -> Option<AgyQuotaCache> {
    let mut candidates: Vec<String> = Vec::with_capacity(2);
    if let Ok(custom) = std::env::var("AGY_CLI_PATH") {
        let trimmed = custom.trim();
        if !trimmed.is_empty() {
            candidates.push(trimmed.to_string());
        }
    }
    candidates.push("agy".to_string());

    let mut raw_out = None;
    for exe in &candidates {
        if let Ok(output) = Command::new(exe)
            .args(["usage", "--json"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            if output.status.success() && !output.stdout.is_empty() {
                raw_out = Some(String::from_utf8_lossy(&output.stdout).into_owned());
                break;
            }
        }
    }
    let raw = raw_out?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    let groups = v
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(|g| g.as_array())?;

    let mut cache = AgyQuotaCache::default();
    for g in groups {
        let gname = g
            .get("name")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(buckets) = g.get("buckets").and_then(|x| x.as_array()) else {
            continue;
        };

        if gname.contains("gemini") {
            for b in buckets {
                let win = b.get("window").and_then(|x| x.as_str()).unwrap_or("");
                let Some(rem) = b
                    .get("remaining_fraction")
                    .and_then(|x| x.as_f64())
                    .map(|f| (f * 100.0).clamp(0.0, 100.0))
                else {
                    continue;
                };
                let reset = b
                    .get("reset_time")
                    .and_then(|x| x.as_str())
                    .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                    .map(|d| d.with_timezone(&Local));

                if win == "5h" {
                    cache.primary_5h = Some(AgentQuotaWindow {
                        label: "5h".to_string(),
                        remaining_percent: rem,
                        resets_at_local: reset,
                    });
                } else if win == "weekly" {
                    cache.secondary_weekly = Some(AgentQuotaWindow {
                        label: "周".to_string(),
                        remaining_percent: rem,
                        resets_at_local: reset,
                    });
                }
            }
        } else if gname.contains("claude") || gname.contains("gpt") {
            let mut p5 = None;
            let mut pw = None;
            for b in buckets {
                let win = b.get("window").and_then(|x| x.as_str()).unwrap_or("");
                if let Some(f) = b.get("remaining_fraction").and_then(|x| x.as_f64()) {
                    let rem = (f * 100.0).clamp(0.0, 100.0);
                    if win == "5h" {
                        p5 = Some(rem);
                    } else if win == "weekly" {
                        pw = Some(rem);
                    }
                }
            }
            if let (Some(a), Some(b)) = (p5, pw) {
                cache.third_party_note = format!("3P {:.0}%/{:.0}%", a, b);
            }
        }
    }

    if cache.primary_5h.is_some() || cache.secondary_weekly.is_some() {
        Some(cache)
    } else {
        None
    }
}

fn inspect_grok_replica_tail(path: &Path, now_ms: u64) -> (u64, bool, bool) {
    let Ok(raw) = read_shared_string(path, 512 * 1024) else {
        return (0, false, false);
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return (0, false, false);
    };
    let Some(entries) = v
        .get("value")
        .and_then(|x| x.get("entries"))
        .and_then(|x| x.as_array())
    else {
        return (0, false, false);
    };
    let Some(last) = entries.last() else {
        return (0, false, false);
    };
    let ts = last.get("timestampMs").and_then(|x| x.as_u64()).unwrap_or(0);
    let is_streaming = last
        .get("isStreaming")
        .and_then(|x| x.as_bool())
        .unwrap_or(false);
    let kind = last.get("kind").and_then(|x| x.as_str()).unwrap_or("");
    let role = last.get("role").and_then(|x| x.as_str()).unwrap_or("");
    let pending_user =
        kind == "message" && role == "user" && ts > 0 && now_ms.saturating_sub(ts) < 240_000;
    (ts, is_streaming, pending_user)
}

fn decode_base32_lower(name: &str) -> String {
    let mut bits: u32 = 0;
    let mut val: u32 = 0;
    let mut out = Vec::with_capacity(name.len() * 5 / 8 + 1);
    for b in name.bytes() {
        let idx = match b {
            b'a'..=b'z' => (b - b'a') as u32,
            b'A'..=b'Z' => (b - b'A') as u32,
            b'2'..=b'7' => (b - b'2' + 26) as u32,
            _ => break,
        };
        val = (val << 5) | idx;
        bits += 5;
        if bits >= 8 {
            out.push(((val >> (bits - 8)) & 0xFF) as u8);
            bits -= 8;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn map_grok_avatar_color(c: &str) -> &'static str {
    match c.to_ascii_lowercase().as_str() {
        "red" => "#FF453A",
        "violet" | "purple" => "#A855F7",
        "blue" => "#0A84FF",
        "magenta" | "pink" => "#FF375F",
        "cyan" | "teal" => "#32ADE6",
        "green" => "#30D158",
        "orange" | "yellow" => "#FF9F0A",
        _ => "#A855F7",
    }
}

fn meta_mtime_ms(md: &fs::Metadata) -> u64 {
    md.modified()
        .ok()
        .and_then(|s| s.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn ms_to_local(ms: u64) -> DateTime<Local> {
    let secs = (ms / 1000) as i64;
    let nanos = ((ms % 1000) * 1_000_000) as u32;
    Utc.timestamp_opt(secs, nanos)
        .single()
        .map(|u| u.with_timezone(&Local))
        .unwrap_or_else(Local::now)
}

fn read_shared_string(path: &Path, max_bytes: usize) -> std::io::Result<String> {
    let f = OpenOptions::new().read(true).share_mode(FILE_SHARE_ALL).open(path)?;
    let mut buf = Vec::new();
    f.take(max_bytes as u64).read_to_end(&mut buf)?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

fn read_file_head(path: &Path, max_bytes: usize) -> std::io::Result<String> {
    read_shared_string(path, max_bytes)
}

fn read_file_tail(path: &Path, max_bytes: u64) -> std::io::Result<String> {
    let mut f = OpenOptions::new().read(true).share_mode(FILE_SHARE_ALL).open(path)?;
    let len = f.metadata()?.len();
    let start = len.saturating_sub(max_bytes);
    f.seek(SeekFrom::Start(start))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    let s = String::from_utf8_lossy(&buf).into_owned();
    if start > 0 {
        if let Some(nl) = s.find('\n') {
            return Ok(s[nl + 1..].to_string());
        }
    }
    Ok(s)
}

fn first_non_empty(items: &[&str]) -> String {
    for s in items {
        let t = s.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    String::new()
}

fn title_case(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        None => String::new(),
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
    }
}

fn format_model_name(raw: &str) -> String {
    let s = raw.trim();
    let lower = s.to_ascii_lowercase();
    if lower.contains("neon") {
        return if lower.contains("xhigh") {
            "Gemini Neon (XHigh)".to_string()
        } else {
            "Gemini Neon".to_string()
        };
    }
    if lower.contains("carbon") {
        return "Gemini Carbon".to_string();
    }
    if lower.contains("hydrogen") {
        return "Gemini Hydrogen".to_string();
    }
    if lower.contains("claude-opus-5-5") {
        return "Claude Opus 5.5".to_string();
    }
    if let Some(rest) = lower.strip_prefix("claude-") {
        let pretty: Vec<String> = rest.split('-').map(title_case).collect();
        return format!("Claude {}", pretty.join(" "));
    }
    s.chars().take(24).collect()
}

fn friendly_tool(tool: &str) -> String {
    match tool.to_ascii_lowercase().as_str() {
        "run_command" | "bash" | "shell" | "exec_command" => "终端命令".to_string(),
        "edit_file" | "write_file" | "write" | "edit" | "apply_patch" => "修改代码".to_string(),
        "read_file" | "read" | "view_file" => "读取文件".to_string(),
        "search_web" | "websearch" => "搜索网页".to_string(),
        "" => "工具".to_string(),
        other => other.chars().take(18).collect(),
    }
}
