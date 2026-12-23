use crate::models::{FilterMode, IslandNotification, NotificationSourceKind};
use crate::sqlite_win::SqliteConn;
use chrono::{DateTime, Local, TimeZone, Utc};
use regex::Regex;
use std::collections::{HashSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime};

const FILE_SHARE_ALL: u32 = 0x0000_0001 | 0x0000_0002 | 0x0000_0004;

pub struct NotificationWatcher {
    stop: Arc<AtomicBool>,
    temp_dir: PathBuf,
}

impl NotificationWatcher {
    pub fn start<F>(on_fresh: F) -> (Self, Vec<IslandNotification>)
    where
        F: Fn(Vec<IslandNotification>) + Send + 'static,
    {
        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let src_dir = PathBuf::from(local_app)
            .join("Microsoft")
            .join("Windows")
            .join("Notifications");
        let temp_dir = std::env::temp_dir().join(format!("softisland_rs_wpn_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);

        let mut last_order = 0i64;
        let mut last_arrival_ft = 0i64;
        let mut seen = HashSet::<String>::new();
        let mut seen_q = VecDeque::<String>::new();
        let mut initial_history = Vec::new();

        if let Some(snap) = copy_db_snapshot(&src_dir, &temp_dir) {
            if let Some(conn) = SqliteConn::open_readwrite(&snap) {
                if let Some(st) = conn.prepare(
                    "SELECT COALESCE(MAX([Order]), 0), COALESCE(MAX(ArrivalTime), 0) FROM Notification WHERE Type = 'toast'",
                ) {
                    if st.step_row() {
                        last_order = st.col_i64(0);
                        last_arrival_ft = st.col_i64(1);
                    }
                }
                let sql_hist = r#"
                    SELECT n.[Order], n.Id, n.ArrivalTime, h.PrimaryId,
                           (SELECT AssetValue FROM HandlerAssets a WHERE a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName' LIMIT 1),
                           (SELECT AssetValue FROM HandlerAssets a WHERE a.HandlerId = h.RecordId AND a.AssetKey = 'LaunchArgs' LIMIT 1),
                           n.Payload
                    FROM Notification n
                    JOIN NotificationHandler h ON n.HandlerId = h.RecordId
                    WHERE n.Type = 'toast'
                    ORDER BY n.ArrivalTime DESC, n.[Order] DESC
                    LIMIT 35
                "#;
                initial_history = query_notifications(&conn, sql_hist, None);
                for item in &initial_history {
                    remember_key(&mut seen, &mut seen_q, item.id, item.arrival_local.timestamp_nanos_opt().unwrap_or(0));
                }
            }
        }

        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let temp_bg = temp_dir.clone();

        thread::spawn(move || {
            let mut last_fp = dir_fingerprint(&src_dir);
            while !stop_bg.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(650));
                if stop_bg.load(Ordering::Relaxed) {
                    break;
                }
                let fp = dir_fingerprint(&src_dir);
                if fp == last_fp {
                    continue;
                }
                // Brief debounce for WpnUserService WAL commit
                thread::sleep(Duration::from_millis(90));
                last_fp = dir_fingerprint(&src_dir);

                let Some(snap) = copy_db_snapshot(&src_dir, &temp_bg) else {
                    continue;
                };
                let Some(conn) = SqliteConn::open_readwrite(&snap) else {
                    continue;
                };
                let sql = r#"
                    SELECT n.[Order], n.Id, n.ArrivalTime, h.PrimaryId,
                           (SELECT AssetValue FROM HandlerAssets a WHERE a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName' LIMIT 1),
                           (SELECT AssetValue FROM HandlerAssets a WHERE a.HandlerId = h.RecordId AND a.AssetKey = 'LaunchArgs' LIMIT 1),
                           n.Payload
                    FROM Notification n
                    JOIN NotificationHandler h ON n.HandlerId = h.RecordId
                    WHERE n.Type = 'toast' AND (n.[Order] > ?1 OR n.ArrivalTime > ?2)
                    ORDER BY n.ArrivalTime ASC, n.[Order] ASC
                    LIMIT 20
                "#;
                let rows = query_notifications(&conn, sql, Some((last_order, last_arrival_ft)));
                let mut fresh = Vec::new();
                for n in rows {
                    if n.order > last_order {
                        last_order = n.order;
                    }
                    let ft = datetime_to_filetime(n.arrival_local);
                    if ft > last_arrival_ft {
                        last_arrival_ft = ft;
                    }
                    let key = format!("{}:{}", n.id, n.arrival_local.timestamp_nanos_opt().unwrap_or(0));
                    if seen.contains(&key) {
                        continue;
                    }
                    remember_key(&mut seen, &mut seen_q, n.id, n.arrival_local.timestamp_nanos_opt().unwrap_or(0));
                    if n.title.trim().is_empty() && n.body.trim().is_empty() {
                        continue;
                    }
                    fresh.push(n);
                }
                if !fresh.is_empty() {
                    on_fresh(fresh);
                }
            }
        });

        (Self { stop, temp_dir }, initial_history)
    }
}

impl Drop for NotificationWatcher {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = fs::remove_dir_all(&self.temp_dir);
    }
}

fn remember_key(seen: &mut HashSet<String>, q: &mut VecDeque<String>, id: i64, ts: i64) {
    let k = format!("{}:{}", id, ts);
    if seen.insert(k.clone()) {
        q.push_back(k);
        while q.len() > 500 {
            if let Some(old) = q.pop_front() {
                seen.remove(&old);
            }
        }
    }
}

fn file_fp(p: &Path) -> (u64, u64) {
    if let Ok(m) = fs::metadata(p) {
        let t = m
            .modified()
            .ok()
            .and_then(|s| s.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        (t, m.len())
    } else {
        (0, 0)
    }
}

fn dir_fingerprint(src_dir: &Path) -> ((u64, u64), (u64, u64)) {
    (
        file_fp(&src_dir.join("wpndatabase.db-wal")),
        file_fp(&src_dir.join("wpndatabase.db")),
    )
}

fn copy_shared(src: &Path, dst: &Path) -> io::Result<()> {
    let mut input = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_ALL)
        .open(src)?;
    let mut output = fs::File::create(dst)?;
    io::copy(&mut input, &mut output)?;
    Ok(())
}

fn copy_db_snapshot(src_dir: &Path, temp_dir: &Path) -> Option<String> {
    let src_db = src_dir.join("wpndatabase.db");
    if !src_db.exists() {
        return None;
    }
    let _ = fs::create_dir_all(temp_dir);
    for name in ["wpndatabase.db", "wpndatabase.db-wal", "wpndatabase.db-shm"] {
        let src = src_dir.join(name);
        let dst = temp_dir.join(name);
        if src.exists() {
            if copy_shared(&src, &dst).is_err() && name == "wpndatabase.db" {
                return None;
            }
        } else if dst.exists() {
            let _ = fs::remove_file(&dst);
        }
    }
    Some(temp_dir.join("wpndatabase.db").to_string_lossy().into_owned())
}

fn filetime_to_local(ft: i64) -> DateTime<Local> {
    const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
    if ft > EPOCH_DIFF_100NS {
        let unix_100ns = ft - EPOCH_DIFF_100NS;
        let secs = unix_100ns / 10_000_000;
        let nanos = ((unix_100ns % 10_000_000) * 100) as u32;
        if let Some(utc) = Utc.timestamp_opt(secs, nanos).single() {
            return utc.with_timezone(&Local);
        }
    }
    Local::now()
}

fn datetime_to_filetime(dt: DateTime<Local>) -> i64 {
    const EPOCH_DIFF_100NS: i64 = 116_444_736_000_000_000;
    let utc = dt.with_timezone(&Utc);
    utc.timestamp() * 10_000_000 + (utc.timestamp_subsec_nanos() as i64 / 100) + EPOCH_DIFF_100NS
}

fn query_notifications(
    conn: &SqliteConn,
    sql: &str,
    bind: Option<(i64, i64)>,
) -> Vec<IslandNotification> {
    let mut out = Vec::new();
    let Some(st) = conn.prepare(sql) else {
        return out;
    };
    if let Some((p1, p2)) = bind {
        st.bind_i64(1, p1);
        st.bind_i64(2, p2);
    }
    while st.step_row() {
        let order = st.col_i64(0);
        let id = st.col_i64(1);
        let arrival_ft = st.col_i64(2);
        let primary_id = st.col_text(3).unwrap_or_default();
        let display_name = st.col_text(4);
        let launch_args = st.col_text(5);
        let payload_xml = st.col_blob_utf8(6).unwrap_or_default();

        out.push(parse_notification(
            order,
            id,
            arrival_ft,
            &primary_id,
            display_name.as_deref(),
            launch_args.as_deref(),
            &payload_xml,
        ));
    }
    out
}

fn parse_notification(
    order: i64,
    id: i64,
    arrival_ft: i64,
    primary_id: &str,
    asset_name: Option<&str>,
    asset_launch: Option<&str>,
    payload_xml: &str,
) -> IslandNotification {
    let arrival_local = filetime_to_local(arrival_ft);
    let (app_name, source_kind, launch_uri, accent_hex, icon_kind) =
        classify_source(primary_id, asset_name, asset_launch);

    let (mut title, body, attribution) = parse_toast_xml(payload_xml);
    if title.is_empty() {
        title = app_name.clone();
    }

    let combined = format!("{} {}", title, body);
    let otp_code = extract_otp_code(&combined);

    IslandNotification {
        id,
        order,
        arrival_local,
        primary_id: primary_id.to_string(),
        app_name,
        source_kind,
        title,
        body,
        attribution,
        launch_uri,
        otp_code,
        accent_hex,
        icon_kind,
        is_demo: false,
    }
}

fn map_ios_bundle(bundle: &str) -> Option<&'static str> {
    match bundle.to_ascii_lowercase().as_str() {
        "com.tencent.xin" => Some("微信"),
        "com.tencent.mqq" => Some("QQ"),
        "com.tencent.tim" => Some("TIM"),
        "com.tencent.qqmail" => Some("QQ 邮箱"),
        "com.apple.mobilesms" => Some("信息"),
        "com.apple.mobilemail" => Some("邮件"),
        "com.apple.mobilecal" => Some("日历"),
        "com.apple.reminders" => Some("提醒事项"),
        "com.apple.mobilephone" => Some("电话"),
        "com.google.gmail" => Some("Gmail"),
        "com.openai.chat" => Some("ChatGPT"),
        "com.hammerandchisel.discord" => Some("Discord"),
        "ph.telegra.telegraph" => Some("Telegram"),
        "net.whatsapp.whatsapp" => Some("WhatsApp"),
        "com.xingin.discover" => Some("小红书"),
        "com.ss.iphone.ugc.aweme" => Some("抖音"),
        "com.sina.weibo" => Some("微博"),
        "com.meituan.imeituan" => Some("美团"),
        "me.ele.ios.eleme" => Some("饿了么"),
        "com.alipay.iphoneclient" => Some("支付宝"),
        "com.taobao.taobao4iphone" => Some("淘宝"),
        "com.360buy.jdmobile" => Some("京东"),
        "com.hpbr.bosszhipin" => Some("BOSS直聘"),
        "com.zhihu.ios" => Some("知乎"),
        "tv.danmaku.bilianime" => Some("哔哩哔哩"),
        "com.bytedance.ee.lark" => Some("飞书"),
        "com.laiwang.dingtalk" => Some("钉钉"),
        "com.microsoft.office.outlook" => Some("Outlook"),
        "com.tinyspeck.chatlyio" => Some("Slack"),
        "com.atebits.tweetie2" => Some("X"),
        _ => None,
    }
}

fn classify_source(
    primary_id: &str,
    asset_name: Option<&str>,
    asset_launch: Option<&str>,
) -> (String, NotificationSourceKind, Option<String>, String, String) {
    let lower = primary_id.to_ascii_lowercase();
    let asset = asset_name.map(|s| s.trim()).filter(|s| !s.is_empty());
    let launch_opt = asset_launch
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    // 1. iPhone via Phone Link
    if lower.starts_with("microsoft.yourphone") {
        let mut app_name = asset.unwrap_or("iPhone").to_string();
        let mut bundle = String::new();
        let mut launch = launch_opt.unwrap_or_else(|| "ms-phone:phonenotifications".to_string());

        if let Some(pos) = lower.find("yourphonenotifications_") {
            bundle = primary_id[pos + "yourphonenotifications_".len()..].to_string();
            if let Some(mapped) = map_ios_bundle(&bundle) {
                app_name = mapped.to_string();
            }
        } else if lower.contains("yourphonemessages") {
            app_name = "信息".to_string();
            launch = "ms-phone:messages".to_string();
        } else if lower.contains("yourphonecalls") {
            app_name = "电话".to_string();
            launch = "ms-phone:calls".to_string();
        }

        if app_name.to_ascii_lowercase().ends_with(" notifications") {
            app_name = "iPhone".to_string();
        }

        let al = app_name.to_ascii_lowercase();
        let bl = bundle.to_ascii_lowercase();
        let (accent, icon) = if bl.contains("tencent.xin") || al.contains("微信") || al.contains("wechat") {
            ("#30D158", "chat")
        } else if al == "信息" || al == "messages" || bl.contains("mobilesms") {
            ("#34C759", "sms")
        } else if bl.contains("gmail") || al.contains("gmail") || al.contains("邮件") || al.contains("mail") {
            (if bl.contains("qqmail") { "#0A84FF" } else { "#FF453A" }, "mail")
        } else if bl.contains("discord") || al.contains("discord") {
            ("#5E5CE6", "chat")
        } else if bl.contains("openai") || al.contains("chatgpt") {
            ("#10A37F", "spark")
        } else if bl.contains("tencent.mqq") || al == "qq" {
            ("#38BDF8", "chat")
        } else if bl.contains("meituan") || al.contains("美团") || al.contains("淘宝") {
            ("#FF9F0A", "bag")
        } else if bl.contains("discover") || al.contains("小红书") {
            ("#FF375F", "spark")
        } else if bl.contains("bosszhipin") || al.contains("boss") {
            ("#00C4B4", "chat")
        } else {
            ("#0A84FF", "phone")
        };

        return (
            app_name,
            NotificationSourceKind::IPhone,
            Some(launch),
            accent.to_string(),
            icon.to_string(),
        );
    }

    // 2. Desktop Chat apps
    if lower.contains("wechat")
        || lower.contains("weixin")
        || lower.contains("tencent.qq")
        || lower.ends_with("\\qq.exe")
        || lower.contains("telegram")
        || lower.contains("discord")
        || lower.contains("slack")
        || lower.contains("teams")
        || lower.contains("dingtalk")
        || lower.contains("feishu")
        || lower.contains("lark")
        || lower.contains("whatsapp")
        || lower.contains("outlook")
        || lower.contains("windowslive.mail")
        || lower.contains("foxmail")
    {
        let mut name = asset
            .map(|s| s.to_string())
            .unwrap_or_else(|| friendly_name(primary_id));
        let mut accent = "#30D158";
        let mut icon = "chat";
        if lower.contains("wechat") || lower.contains("weixin") {
            name = "微信".to_string();
        } else if lower.contains("qq") {
            name = "QQ".to_string();
            accent = "#38BDF8";
        } else if lower.contains("discord") {
            accent = "#5E5CE6";
        } else if lower.contains("telegram") {
            accent = "#32ADE6";
        } else if lower.contains("mail") || lower.contains("outlook") {
            accent = "#0A84FF";
            icon = "mail";
        } else if lower.contains("feishu") || lower.contains("lark") {
            name = "飞书".to_string();
            accent = "#00D6B9";
        } else if lower.contains("dingtalk") {
            name = "钉钉".to_string();
            accent = "#0A84FF";
        }
        return (
            name,
            NotificationSourceKind::Chat,
            launch_opt,
            accent.to_string(),
            icon.to_string(),
        );
    }

    // 3. System
    if lower.starts_with("windows.") || lower.starts_with("microsoft.windows.") {
        return (
            asset.unwrap_or("Windows").to_string(),
            NotificationSourceKind::System,
            launch_opt,
            "#64D2FF".to_string(),
            "shield".to_string(),
        );
    }

    // 4. Other desktop apps (including Grok Bot, Codex, Antigravity)
    let name = asset
        .map(|s| s.to_string())
        .unwrap_or_else(|| friendly_name(primary_id));
    let accent = if lower.contains("grok") {
        "#A855F7"
    } else if lower.contains("codex") {
        "#10A37F"
    } else if lower.contains("antigravity") {
        "#4285F4"
    } else {
        "#BF5AF2"
    };
    (
        name,
        NotificationSourceKind::Other,
        launch_opt,
        accent.to_string(),
        "spark".to_string(),
    )
}

fn friendly_name(pid: &str) -> String {
    if pid.is_empty() {
        return "应用通知".to_string();
    }
    if let Some(rest) = pid.strip_prefix("electron.app.") {
        return rest.to_string();
    }
    let s = pid.split('!').next().unwrap_or(pid);
    let s = s.split('_').next().unwrap_or(s);
    if s.contains('\\') {
        Path::new(s)
            .file_stem()
            .and_then(|x| x.to_str())
            .unwrap_or("应用通知")
            .to_string()
    } else if let Some(last) = s.rsplit('.').next() {
        if last.is_empty() {
            "应用通知".to_string()
        } else {
            last.to_string()
        }
    } else {
        s.to_string()
    }
}

fn parse_toast_xml(xml: &str) -> (String, String, String) {
    static TEXT_RE: OnceLock<Regex> = OnceLock::new();
    let re = TEXT_RE.get_or_init(|| {
        Regex::new(r#"(?s)<text\b([^>]*)>(.*?)</text>"#).expect("valid text regex")
    });

    let mut main_lines = Vec::new();
    let mut attribution = String::new();

    for cap in re.captures_iter(xml) {
        let attrs = cap.get(1).map(|m| m.as_str()).unwrap_or("");
        let inner = cap.get(2).map(|m| m.as_str()).unwrap_or("");
        let unescaped = xml_unescape(inner).trim().to_string();
        if unescaped.is_empty() {
            continue;
        }
        if attrs.to_ascii_lowercase().contains("attribution") {
            attribution = unescaped;
        } else {
            main_lines.push(unescaped);
        }
    }

    let title = main_lines.first().cloned().unwrap_or_default();
    let body = if main_lines.len() > 1 {
        main_lines[1..].join("\n")
    } else {
        String::new()
    };
    (title, body, attribution)
}

fn xml_unescape(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#xA;", "\n")
        .replace("&#10;", "\n")
}

pub fn extract_otp_code(text: &str) -> Option<String> {
    static EXPLICIT: OnceLock<Regex> = OnceLock::new();
    static REVERSE: OnceLock<Regex> = OnceLock::new();
    static KEYWORD: OnceLock<Regex> = OnceLock::new();
    static DIGITS: OnceLock<Regex> = OnceLock::new();

    let r1 = EXPLICIT.get_or_init(|| {
        Regex::new(r"(?i)(?:验证码|动态码|校验码|登录码|安全码|确认码|提取码|verification\s*code|security\s*code|login\s*code|passcode|one[- ]time\s*(?:code|password)|otp)[^\dA-Za-z]{0,12}(\d{4,8})\b").unwrap()
    });
    if let Some(c) = r1.captures(text) {
        return c.get(1).map(|m| m.as_str().to_string());
    }

    let r2 = REVERSE.get_or_init(|| {
        Regex::new(r"(?i)\b(\d{4,8})\s*(?:为您的|是您的|是您|为|is\s+your)[^\n]{0,18}(?:验证码|动态码|校验码|登录码|安全码|code|otp)").unwrap()
    });
    if let Some(c) = r2.captures(text) {
        return c.get(1).map(|m| m.as_str().to_string());
    }

    let r3 = KEYWORD.get_or_init(|| {
        Regex::new(r"(?i)(?:验证码|动态码|校验码|登录|验证|切勿泄露|分钟内有效|verification|passcode|otp|one[- ]time)").unwrap()
    });
    if r3.is_match(text) {
        let r4 = DIGITS.get_or_init(|| Regex::new(r"\b(\d{4,8})\b").unwrap());
        for c in r4.captures_iter(text) {
            if let Some(m) = c.get(1) {
                let d = m.as_str();
                if d.len() == 4 && d.starts_with("20") {
                    continue;
                }
                return Some(d.to_string());
            }
        }
    }
    None
}

pub fn matches_filter(n: &IslandNotification, mode: FilterMode) -> bool {
    if n.is_demo {
        return true;
    }
    match mode {
        FilterMode::IPhoneOnly => n.source_kind == NotificationSourceKind::IPhone,
        FilterMode::IPhoneAndChat => {
            n.source_kind == NotificationSourceKind::IPhone
                || n.source_kind == NotificationSourceKind::Chat
        }
        FilterMode::All => true,
    }
}

pub fn create_demo_notification(idx: usize) -> IslandNotification {
    match idx % 4 {
        0 => IslandNotification {
            id: -100 - idx as i64,
            order: 0,
            arrival_local: Local::now(),
            primary_id: String::new(),
            app_name: "微信".to_string(),
            source_kind: NotificationSourceKind::IPhone,
            title: "陈屿".to_string(),
            body: "晚上七点老地方见，我把定位发你手机上了，看到回我一下～".to_string(),
            attribution: String::new(),
            launch_uri: Some("ms-phone:phonenotifications".to_string()),
            otp_code: None,
            accent_hex: "#30D158".to_string(),
            icon_kind: "chat".to_string(),
            is_demo: true,
        },
        1 => IslandNotification {
            id: -100 - idx as i64,
            order: 0,
            arrival_local: Local::now(),
            primary_id: String::new(),
            app_name: "信息".to_string(),
            source_kind: NotificationSourceKind::IPhone,
            title: "10690998".to_string(),
            body: "【Apple】您的登录验证码为 482916，5分钟内有效，请勿向他人泄露。".to_string(),
            attribution: String::new(),
            launch_uri: Some("ms-phone:messages".to_string()),
            otp_code: Some("482916".to_string()),
            accent_hex: "#34C759".to_string(),
            icon_kind: "sms".to_string(),
            is_demo: true,
        },
        2 => IslandNotification {
            id: -100 - idx as i64,
            order: 0,
            arrival_local: Local::now(),
            primary_id: String::new(),
            app_name: "Gmail".to_string(),
            source_kind: NotificationSourceKind::IPhone,
            title: "GitHub".to_string(),
            body: "New sign-in detected from Windows · Click to review security activity."
                .to_string(),
            attribution: String::new(),
            launch_uri: Some("ms-phone:phonenotifications".to_string()),
            otp_code: None,
            accent_hex: "#FF453A".to_string(),
            icon_kind: "mail".to_string(),
            is_demo: true,
        },
        _ => IslandNotification {
            id: -100 - idx as i64,
            order: 0,
            arrival_local: Local::now(),
            primary_id: String::new(),
            app_name: "美团".to_string(),
            source_kind: NotificationSourceKind::IPhone,
            title: "订单即将送达".to_string(),
            body: "骑手距离您还有 180 米，预计 2 分钟内送达，请留意来电。".to_string(),
            attribution: String::new(),
            launch_uri: Some("ms-phone:phonenotifications".to_string()),
            otp_code: None,
            accent_hex: "#FF9F0A".to_string(),
            icon_kind: "bag".to_string(),
            is_demo: true,
        },
    }
}
