use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationSourceKind {
    IPhone,
    Chat,
    System,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterMode {
    IPhoneOnly = 0,
    IPhoneAndChat = 1,
    All = 2,
}

impl FilterMode {
    pub fn from_i32(v: i32) -> Self {
        match v {
            0 => FilterMode::IPhoneOnly,
            2 => FilterMode::All,
            _ => FilterMode::IPhoneAndChat,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleMode {
    Hidden = 0,
    SubtlePill = 1,
}

impl IdleMode {
    pub fn from_i32(v: i32) -> Self {
        if v == 0 {
            IdleMode::Hidden
        } else {
            IdleMode::SubtlePill
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Obsidian = 0,
    FrostedDark = 1,
    PorcelainLight = 2,
}

impl ThemeMode {
    pub fn from_i32(v: i32) -> Self {
        match v {
            1 => ThemeMode::FrostedDark,
            2 => ThemeMode::PorcelainLight,
            _ => ThemeMode::Obsidian,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutMode {
    HorizontalTop = 0,
    VerticalDock = 1,
}

impl LayoutMode {
    pub fn from_i32(v: i32) -> Self {
        if v == 1 {
            LayoutMode::VerticalDock
        } else {
            LayoutMode::HorizontalTop
        }
    }
}

#[derive(Debug, Clone)]
pub struct IslandNotification {
    pub id: i64,
    pub order: i64,
    pub arrival_local: DateTime<Local>,
    pub primary_id: String,
    pub app_name: String,
    pub source_kind: NotificationSourceKind,
    pub title: String,
    pub body: String,
    pub attribution: String,
    pub launch_uri: Option<String>,
    pub otp_code: Option<String>,
    pub accent_hex: String,
    pub icon_kind: String,
    pub is_demo: bool,
}

impl IslandNotification {
    pub fn source_label(&self) -> String {
        if self.source_kind == NotificationSourceKind::IPhone {
            if !self.app_name.is_empty() && !self.app_name.eq_ignore_ascii_case("iPhone") {
                return format!("iPhone · {}", self.app_name);
            }
            return "iPhone".to_string();
        }
        if self.app_name.is_empty() {
            "通知".to_string()
        } else {
            self.app_name.clone()
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AgentKind {
    Antigravity = 0,
    Codex = 1,
    ClaudeCode = 2,
    GrokBot = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentRunState {
    Offline = 0,
    Idle = 1,
    Running = 2,
    WaitingInput = 3,
    Completed = 4,
    Error = 5,
}

/// Unified quota window expressed as REMAINING percentage (0..100, higher = more quota left).
#[derive(Debug, Clone)]
pub struct AgentQuotaWindow {
    pub label: String,             // e.g. "5h", "周", "7d"
    pub remaining_percent: f64,    // 0..100
    pub resets_at_local: Option<DateTime<Local>>,
}

impl AgentQuotaWindow {
    pub fn format_reset_countdown(&self) -> String {
        let Some(reset) = self.resets_at_local else {
            return String::new();
        };
        let left = reset.signed_duration_since(Local::now());
        let secs = left.num_seconds();
        if secs <= 60 {
            return "即将重置".to_string();
        }
        let mins = (secs + 59) / 60;
        if mins < 60 {
            return format!("{}m后重置", mins);
        }
        let hours = mins / 60;
        let rem_m = mins % 60;
        if hours < 24 {
            return format!("{}h{}m后重置", hours, rem_m);
        }
        let days = hours / 24;
        let rem_h = hours % 24;
        format!("{}d{}h后重置", days, rem_h)
    }
}

#[derive(Debug, Clone)]
pub struct SubBotInfo {
    pub id: String,
    pub name: String,
    pub state: AgentRunState,
    pub preview: String,
    pub accent_hex: String,
    pub unread_count: i32,
    pub last_activity_local: Option<DateTime<Local>>,
}

#[derive(Debug, Clone)]
pub struct AgentSnapshot {
    pub kind: AgentKind,
    pub key: String,
    pub display_name: String,
    pub short_name: String,
    pub workspace_name: String,
    pub model_name: String,
    pub state: AgentRunState,
    pub activity_text: String,
    pub step_count: i32,
    pub context_tokens: i64,
    pub context_window: i64,
    pub context_percent: f64,   // -1.0 if unavailable
    pub cache_hit_percent: f64, // -1.0 if unavailable
    pub session_total_tokens: i64,
    pub today_total_tokens: i64,
    pub primary_quota: Option<AgentQuotaWindow>,
    pub secondary_quota: Option<AgentQuotaWindow>,
    pub extra_quota_note: String, // e.g. "3P 100%" for Antigravity Claude/GPT bucket
    pub plan_label: String,
    pub today_event_count: i32,
    pub total_sub_bots: usize,
    pub active_sub_bots: usize,
    pub sub_bots: Vec<SubBotInfo>,
    pub last_updated_local: Option<DateTime<Local>>,
    pub is_process_running: bool,
    pub accent_hex: String,
}

impl AgentSnapshot {
    pub fn format_tokens(tokens: i64) -> String {
        if tokens <= 0 {
            return "0".to_string();
        }
        if tokens >= 1_000_000_000 {
            format!("{:.1}B", tokens as f64 / 1_000_000_000.0)
        } else if tokens >= 10_000_000 {
            format!("{:.1}M", tokens as f64 / 1_000_000.0)
        } else if tokens >= 1_000_000 {
            format!("{:.2}M", tokens as f64 / 1_000_000.0)
        } else if tokens >= 100_000 {
            format!("{:.0}k", tokens as f64 / 1_000.0)
        } else if tokens >= 1_000 {
            format!("{:.1}k", tokens as f64 / 1_000.0)
        } else {
            tokens.to_string()
        }
    }
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub active: bool,
    pub is_playing: bool,
    pub title: String,
    pub artist: String,
    pub source_app: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub accent_hex: String,
    pub art_revision: u64,
    pub art_w: u32,
    pub art_h: u32,
    pub art_pbgra: Vec<u8>,
}

impl Default for MediaSnapshot {
    fn default() -> Self {
        Self {
            active: false,
            is_playing: false,
            title: String::new(),
            artist: String::new(),
            source_app: String::new(),
            position_secs: 0.0,
            duration_secs: 0.0,
            accent_hex: "#FA2D48".to_string(),
            art_revision: 0,
            art_w: 0,
            art_h: 0,
            art_pbgra: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct GpuSnapshot {
    pub available: bool,
    pub name: String,
    pub gpu_util: u32,
    pub mem_used_mb: u64,
    pub mem_total_mb: u64,
    pub temp_c: u32,
    pub power_w: f32,
    #[allow(dead_code)]
    pub power_limit_w: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HookStatePayload {
    #[serde(default)]
    pub agent: String,
    #[serde(default)]
    pub event_name: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub workspace: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub tool_name: String,
    #[serde(default)]
    pub step_idx: i32,
    #[serde(default)]
    pub termination_reason: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub timestamp_utc_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct AppConfig {
    #[serde(default = "default_filter_mode")]
    pub filter_mode: i32,
    #[serde(default = "default_idle_mode")]
    pub idle_mode: i32,
    #[serde(default)]
    pub theme_mode: i32,
    #[serde(default = "default_duration")]
    pub duration_seconds: i32,
    #[serde(default = "default_top_margin")]
    pub top_margin: i32,
    #[serde(default)]
    pub monitor_mode: i32,
    #[serde(default = "default_true")]
    pub agent_alerts_enabled: bool,
    #[serde(default)]
    pub use_custom_position: bool,
    #[serde(default)]
    pub custom_center_x: i32,
    #[serde(default)]
    pub custom_top_y: i32,

    // Layout mode: 0 = HorizontalTop, 1 = VerticalDock (hover-to-expand)
    #[serde(default)]
    pub layout_mode: i32,
    // Vertical dock side: 0 = Right edge (opens left), 1 = Left edge (opens right)
    #[serde(default)]
    pub vertical_dock_side: i32,
    #[serde(default = "default_true")]
    pub hover_expand_enabled: bool,
    #[serde(default)]
    pub vertical_use_custom_pos: bool,
    #[serde(default)]
    pub vertical_anchor_x: i32,
    #[serde(default)]
    pub vertical_center_y: i32,

    // Per-row visibility toggles
    #[serde(default = "default_true")]
    pub show_antigravity: bool,
    #[serde(default = "default_true")]
    pub show_codex: bool,
    #[serde(default = "default_true")]
    pub show_claude: bool,
    #[serde(default = "default_true")]
    pub show_grokbot: bool,
    #[serde(default = "default_true")]
    pub show_grok_subbots: bool,
    #[serde(default = "default_true")]
    pub show_recent_stream: bool,
    #[serde(default = "default_true")]
    pub show_media: bool,
    #[serde(default = "default_true")]
    pub show_gpu: bool,
}

fn default_filter_mode() -> i32 {
    FilterMode::IPhoneAndChat as i32
}
fn default_idle_mode() -> i32 {
    IdleMode::SubtlePill as i32
}
fn default_duration() -> i32 {
    6
}
fn default_top_margin() -> i32 {
    10
}
fn default_true() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            filter_mode: FilterMode::IPhoneAndChat as i32,
            idle_mode: IdleMode::SubtlePill as i32,
            theme_mode: ThemeMode::Obsidian as i32,
            duration_seconds: 6,
            top_margin: 10,
            monitor_mode: 0,
            agent_alerts_enabled: true,
            use_custom_position: false,
            custom_center_x: 0,
            custom_top_y: 0,
            layout_mode: LayoutMode::HorizontalTop as i32,
            vertical_dock_side: 0,
            hover_expand_enabled: true,
            vertical_use_custom_pos: false,
            vertical_anchor_x: 0,
            vertical_center_y: 0,
            show_antigravity: true,
            show_codex: true,
            show_claude: true,
            show_grokbot: true,
            show_grok_subbots: true,
            show_recent_stream: true,
            show_media: true,
            show_gpu: true,
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(appdata).join("SoftIsland").join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
                if !(2..=30).contains(&cfg.duration_seconds) {
                    cfg.duration_seconds = 6;
                }
                if !(2..=40).contains(&cfg.top_margin) {
                    cfg.top_margin = 10;
                }
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(self) {
            let _ = fs::write(&path, text);
        }
    }

    pub fn is_agent_visible(&self, kind: AgentKind) -> bool {
        match kind {
            AgentKind::Antigravity => self.show_antigravity,
            AgentKind::Codex => self.show_codex,
            AgentKind::ClaudeCode => self.show_claude,
            AgentKind::GrokBot => self.show_grokbot,
        }
    }
}

pub fn format_relative_time(dt: DateTime<Local>) -> String {
    let span = Local::now().signed_duration_since(dt);
    let secs = span.num_seconds();
    if secs < 50 {
        "刚刚".to_string()
    } else if secs < 3600 {
        format!("{}分钟前", secs / 60)
    } else if secs < 86400 {
        dt.format("%H:%M").to_string()
    } else {
        dt.format("%m/%d").to_string()
    }
}
