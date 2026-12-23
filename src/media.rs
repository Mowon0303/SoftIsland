use crate::models::MediaSnapshot;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaCommand {
    Previous,
    TogglePlayPause,
    Next,
}

pub struct MediaMonitor {
    stop: Arc<AtomicBool>,
    cmds: Arc<(Mutex<VecDeque<MediaCommand>>, Condvar)>,
}

impl MediaMonitor {
    pub fn start<F>(on_update: F) -> Self
    where
        F: Fn(MediaSnapshot) + Send + Sync + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let cmds = Arc::new((Mutex::new(VecDeque::<MediaCommand>::new()), Condvar::new()));

        let stop_bg = stop.clone();
        let cmds_bg = cmds.clone();
        thread::spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            run_media_loop(stop_bg, cmds_bg, on_update);
            unsafe {
                CoUninitialize();
            }
        });

        Self { stop, cmds }
    }

    pub fn send_command(&self, cmd: MediaCommand) {
        let (lock, cvar) = &*self.cmds;
        if let Ok(mut q) = lock.lock() {
            q.push_back(cmd);
            cvar.notify_one();
        }
    }
}

impl Drop for MediaMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let (_, cvar) = &*self.cmds;
        cvar.notify_all();
    }
}

fn run_media_loop<F>(
    stop: Arc<AtomicBool>,
    cmds: Arc<(Mutex<VecDeque<MediaCommand>>, Condvar)>,
    on_update: F,
) where
    F: Fn(MediaSnapshot) + Send + Sync + 'static,
{
    let wic: Option<IWICImagingFactory> = unsafe {
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()
    };

    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    let mut last_track_key = String::new();
    let mut cached_art_rev = 0u64;
    let mut cached_art: (u32, u32, Vec<u8>) = (0, 0, Vec::new());
    let mut cached_accent = "#FA2D48".to_string();
    let mut last_sig = String::new();
    let mut last_timeline_pos = 0.0f64;
    let mut last_timeline_at = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        if manager.is_none() {
            if let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() {
                if let Ok(m) = op.get() {
                    manager = Some(m);
                }
            }
        }

        // Drain any pending transport commands immediately
        let pending_cmds: Vec<MediaCommand> = {
            let (lock, _) = &*cmds;
            if let Ok(mut q) = lock.lock() {
                q.drain(..).collect()
            } else {
                Vec::new()
            }
        };

        let mut cmd_executed = false;
        if !pending_cmds.is_empty() {
            if let Some(ref mgr) = manager {
                if let Ok(sess) = mgr.GetCurrentSession() {
                    for c in pending_cmds {
                        match c {
                            MediaCommand::Previous => {
                                if let Ok(op) = sess.TrySkipPreviousAsync() {
                                    let _ = op.get();
                                }
                            }
                            MediaCommand::TogglePlayPause => {
                                if let Ok(op) = sess.TryTogglePlayPauseAsync() {
                                    let _ = op.get();
                                }
                            }
                            MediaCommand::Next => {
                                if let Ok(op) = sess.TrySkipNextAsync() {
                                    let _ = op.get();
                                }
                            }
                        }
                        cmd_executed = true;
                    }
                }
            }
            if cmd_executed {
                thread::sleep(Duration::from_millis(120));
            }
        }

        let mut snap = MediaSnapshot::default();
        if let Some(ref mgr) = manager {
            if let Ok(sess) = mgr.GetCurrentSession() {
                let raw_app = sess
                    .SourceAppUserModelId()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let source_app = friendly_media_app(&raw_app);

                let status = sess
                    .GetPlaybackInfo()
                    .and_then(|i| i.PlaybackStatus())
                    .unwrap_or(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed);
                let is_playing =
                    status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
                let is_paused =
                    status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused;

                if is_playing || is_paused {
                    if let Ok(prop_op) = sess.TryGetMediaPropertiesAsync() {
                        if let Ok(props) = prop_op.get() {
                            let title = props
                                .Title()
                                .map(|s| s.to_string())
                                .unwrap_or_default()
                                .trim()
                                .to_string();
                            let artist = props
                                .Artist()
                                .map(|s| s.to_string())
                                .unwrap_or_default()
                                .trim()
                                .to_string();

                            if !title.is_empty() {
                                let track_key = format!("{}|{}|{}", source_app, title, artist);
                                if track_key != last_track_key {
                                    last_track_key = track_key;
                                    cached_art = (0, 0, Vec::new());
                                    cached_accent = default_accent_for_app(&source_app).to_string();
                                    if let (Some(ref wic_f), Ok(thumb_ref)) =
                                        (&wic, props.Thumbnail())
                                    {
                                        if let Some((w, h, px)) =
                                            decode_thumbnail_pbgra(wic_f, &thumb_ref)
                                        {
                                            if let Some(hex) = extract_dominant_accent(&px, w, h) {
                                                cached_accent = hex;
                                            }
                                            cached_art = (w, h, px);
                                        }
                                    }
                                    cached_art_rev = cached_art_rev.wrapping_add(1).max(1);
                                }

                                let (mut pos_s, dur_s) = sess
                                    .GetTimelineProperties()
                                    .map(|tl| {
                                        let start =
                                            tl.StartTime().map(|t| t.Duration).unwrap_or(0);
                                        let end = tl.EndTime().map(|t| t.Duration).unwrap_or(0);
                                        let pos = tl.Position().map(|t| t.Duration).unwrap_or(0);
                                        let d = ((end - start).max(0) as f64) / 10_000_000.0;
                                        let p = ((pos - start).max(0) as f64) / 10_000_000.0;
                                        (p, d)
                                    })
                                    .unwrap_or((0.0, 0.0));

                                // Smoothly interpolate position between SMTC timeline updates while playing
                                if (pos_s - last_timeline_pos).abs() > 0.35 || !is_playing {
                                    last_timeline_pos = pos_s;
                                    last_timeline_at = Instant::now();
                                } else if is_playing && dur_s > 1.0 {
                                    pos_s = (last_timeline_pos
                                        + last_timeline_at.elapsed().as_secs_f64())
                                    .min(dur_s);
                                }

                                snap = MediaSnapshot {
                                    active: true,
                                    is_playing,
                                    title,
                                    artist,
                                    source_app,
                                    position_secs: pos_s,
                                    duration_secs: dur_s,
                                    accent_hex: cached_accent.clone(),
                                    art_revision: cached_art_rev,
                                    art_w: cached_art.0,
                                    art_h: cached_art.1,
                                    art_pbgra: cached_art.2.clone(),
                                };
                            }
                        }
                    }
                }
            }
        }

        let sig = format!(
            "{}:{}:{}:{}:{}:{}:{}",
            snap.active,
            snap.is_playing,
            snap.title,
            snap.artist,
            snap.art_revision,
            snap.position_secs.round() as i64,
            snap.duration_secs.round() as i64
        );
        if sig != last_sig {
            last_sig = sig;
            on_update(snap.clone());
        }

        let wait_ms = if snap.is_playing { 1000 } else { 2200 };
        let (lock, cvar) = &*cmds;
        if let Ok(g) = lock.lock() {
            if g.is_empty() && !stop.load(Ordering::Relaxed) {
                let _ = cvar.wait_timeout(g, Duration::from_millis(wait_ms));
            }
        }
    }
}

fn decode_thumbnail_pbgra(
    wic: &IWICImagingFactory,
    thumb: &windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<(u32, u32, Vec<u8>)> {
    let stream = thumb.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()? as usize;
    if size == 0 || size > 12 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()? as usize;
    if loaded == 0 {
        return None;
    }
    let mut raw = vec![0u8; loaded];
    reader.ReadBytes(&mut raw).ok()?;

    unsafe {
        let wic_stream = wic.CreateStream().ok()?;
        wic_stream.InitializeFromMemory(&raw).ok()?;
        let decoder = wic
            .CreateDecoderFromStream(&wic_stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut src_w = 0u32;
        let mut src_h = 0u32;
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
        if src_w == 0 || src_h == 0 {
            return None;
        }

        // Scale cleanly to square-ish max 96px thumbnail for sharp HiDPI cover art with tiny RAM
        let max_dim = 96u32;
        let (dst_w, dst_h) = if src_w > max_dim || src_h > max_dim {
            if src_w >= src_h {
                (max_dim, ((src_h * max_dim) / src_w).max(1))
            } else {
                (((src_w * max_dim) / src_h).max(1), max_dim)
            }
        } else {
            (src_w, src_h)
        };

        let scaler = wic.CreateBitmapScaler().ok()?;
        scaler
            .Initialize(&frame, dst_w, dst_h, WICBitmapInterpolationModeFant)
            .ok()?;

        let conv = wic.CreateFormatConverter().ok()?;
        conv.Initialize(
            &scaler,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
        .ok()?;

        let stride = dst_w * 4;
        let mut pixels = vec![0u8; (stride * dst_h) as usize];
        conv.CopyPixels(std::ptr::null(), stride, &mut pixels).ok()?;
        Some((dst_w, dst_h, pixels))
    }
}

/// Extract a vivid, dark-UI-friendly dominant accent color from premultiplied BGRA album art.
fn extract_dominant_accent(pbgra: &[u8], w: u32, h: u32) -> Option<String> {
    if w == 0 || h == 0 || pbgra.len() < (w * h * 4) as usize {
        return None;
    }
    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_w = 0.0f64;

    let step = ((w * h) / 400).max(1) as usize;
    let total = (w * h) as usize;
    for i in (0..total).step_by(step) {
        let o = i * 4;
        let a = pbgra[o + 3] as f64 / 255.0;
        if a < 0.4 {
            continue;
        }
        let b = (pbgra[o] as f64 / a).min(255.0) / 255.0;
        let g = (pbgra[o + 1] as f64 / a).min(255.0) / 255.0;
        let r = (pbgra[o + 2] as f64 / a).min(255.0) / 255.0;

        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let sat = if max_c > 0.01 {
            (max_c - min_c) / max_c
        } else {
            0.0
        };
        let luma = 0.299 * r + 0.587 * g + 0.114 * b;
        // Prefer vibrant, mid-bright colors that glow beautifully on dark glass
        if luma < 0.14 || luma > 0.92 {
            continue;
        }
        let weight = 0.15 + sat * sat * 3.0;
        sum_r += r * weight;
        sum_g += g * weight;
        sum_b += b * weight;
        sum_w += weight;
    }

    if sum_w < 0.1 {
        return None;
    }
    let mut r = sum_r / sum_w;
    let mut g = sum_g / sum_w;
    let mut b = sum_b / sum_w;

    // Gentle lift so dark album covers still produce a luminous accent on obsidian dark glass
    let peak = r.max(g).max(b).max(0.01);
    if peak < 0.62 {
        let boost = 0.72 / peak;
        r = (r * boost).min(1.0);
        g = (g * boost).min(1.0);
        b = (b * boost).min(1.0);
    }

    Some(format!(
        "#{:02X}{:02X}{:02X}",
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8
    ))
}

fn friendly_media_app(raw: &str) -> String {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("spotify") {
        "Spotify".to_string()
    } else if lower.contains("cloudmusic") || lower.contains("netease") {
        "网易云音乐".to_string()
    } else if lower.contains("qqmusic") {
        "QQ 音乐".to_string()
    } else if lower.contains("applemusic") || lower.contains("appleinc.applemusic") {
        "Apple Music".to_string()
    } else if lower.contains("bilibili") {
        "哔哩哔哩".to_string()
    } else if lower.contains("chrome") {
        "Chrome".to_string()
    } else if lower.contains("msedge") || lower.contains("edge") {
        "Edge".to_string()
    } else if lower.contains("firefox") {
        "Firefox".to_string()
    } else if lower.contains("potplayer") {
        "PotPlayer".to_string()
    } else if lower.contains("vlc") {
        "VLC".to_string()
    } else if lower.contains("foobar") {
        "foobar2000".to_string()
    } else if lower.contains("lx-music") {
        "落雪音乐".to_string()
    } else if lower.contains("yesplay") {
        "YesPlayMusic".to_string()
    } else {
        let clean = raw
            .rsplit('\\')
            .next()
            .unwrap_or(raw)
            .split('!')
            .next()
            .unwrap_or(raw);
        let stem = clean.strip_suffix(".exe").unwrap_or(clean);
        if stem.is_empty() {
            "媒体".to_string()
        } else {
            stem.chars().take(14).collect()
        }
    }
}

fn default_accent_for_app(app: &str) -> &'static str {
    match app {
        "Spotify" => "#1DB954",
        "网易云音乐" => "#E60026",
        "QQ 音乐" => "#31C27C",
        "Apple Music" => "#FA2D48",
        "哔哩哔哩" => "#FB7299",
        "Chrome" | "Edge" => "#38BDF8",
        _ => "#FA2D48",
    }
}
