use crate::models::{
    format_relative_time, AgentKind, AgentRunState, AgentSnapshot, GpuSnapshot, IslandNotification,
    LayoutMode, MediaSnapshot, NotificationSourceKind, SubBotInfo, ThemeMode,
};
use std::mem::ManuallyDrop;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    ID2D1Geometry, ID2D1LinearGradientBrush, ID2D1SolidColorBrush, ID2D1StrokeStyle,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ARC_SIZE_SMALL,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_BRUSH_PROPERTIES, D2D1_BUFFER_PRECISION_8BPC_UNORM,
    D2D1_CAP_STYLE_ROUND, D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED, D2D1_COLOR_SPACE_SRGB,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LAYER_OPTIONS1_NONE, D2D1_LAYER_PARAMETERS1,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTextLayout,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows_numerics::{Matrix3x2, Vector2};

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

pub const WIN_DIP_W: f32 = 520.0;
pub const WIN_DIP_H: f32 = 780.0;
pub const DOCK_EDGE_PAD: f32 = 22.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualState {
    Hidden,
    SubtlePill,
    ToastCompact,
    ToastExpanded,
    Dashboard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DashboardTab {
    Agents,
    Messages,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HitAction {
    CapsuleBody,
    TabAgents,
    TabMessages,
    ToggleLayoutMode,
    OpenItemToggles,
    ToggleGrokSubbots,
    RefreshAgents,
    SendDemo,
    CloseDashboard,
    MediaPrev,
    MediaPlayPause,
    MediaNext,
    CopyOtp(String),
    DismissToast,
    OpenMessage(usize),
}

#[derive(Debug, Clone)]
pub struct HitZone {
    pub rect: D2D_RECT_F,
    pub action: HitAction,
}

pub struct RenderInput<'a> {
    pub state: VisualState,
    pub tab: DashboardTab,
    pub theme: ThemeMode,
    pub layout: LayoutMode,
    pub dock_on_left: bool,
    pub is_hovered: bool,
    pub dpi_scale: f32,
    pub cap_w: f32,
    pub cap_h: f32,
    pub cap_r: f32,
    pub cap_y: f32,
    pub opacity: f32,
    pub content_opacity: f32,
    pub content_scale: f32,
    pub glow_pulse: f32,
    pub pulse_alpha: f32,
    pub eq_phase: f32,
    pub tab_slide: f32,
    pub hovered_hit: Option<&'a HitAction>,
    pub pressed_hit: Option<&'a HitAction>,
    pub progress_frac: f32,
    pub otp_copied: bool,
    pub queue_count: usize,
    pub dash_scroll: f32,
    pub scroll_thumb_alpha: f32,
    pub toast_body_scroll: f32,
    pub show_grok_subbots: bool,
    pub show_recent_stream: bool,
    pub show_media: bool,
    pub show_gpu: bool,
    pub current_toast: Option<&'a IslandNotification>,
    pub media: &'a MediaSnapshot,
    pub gpu: &'a GpuSnapshot,
    pub agents: &'a [AgentSnapshot],
    pub history: &'a [IslandNotification],
}

pub struct RenderOutput {
    pub hits: Vec<HitZone>,
    pub cap_rect: D2D_RECT_F,
    pub dash_scrollable_height: f32,
    pub toast_body_scrollable_height: f32,
    pub desired_dashboard_height: f32,
    pub desired_pill_width: f32,
    pub desired_pill_height: f32,
}

struct Palette {
    bg_top: D2D1_COLOR_F,
    bg_bot: D2D1_COLOR_F,
    rim_top: D2D1_COLOR_F,
    rim_bot: D2D1_COLOR_F,
    sheen_top: D2D1_COLOR_F,
    shadow_alpha: f32,
    text_primary: D2D1_COLOR_F,
    text_body: D2D1_COLOR_F,
    text_muted: D2D1_COLOR_F,
    card_bg: D2D1_COLOR_F,
    card_border: D2D1_COLOR_F,
    pill_bg: D2D1_COLOR_F,
    tab_bg: D2D1_COLOR_F,
    tab_active_bg: D2D1_COLOR_F,
    track_bg: D2D1_COLOR_F,
    thumb_color: D2D1_COLOR_F,
    is_light: bool,
}

/// Hardware-accelerated D3D11 + Direct2D 1.1 + DirectComposition GPU renderer.
/// Delivers locked 165Hz / 280Hz VSync-synced rendering with zero CPU/GDI bitmap copies.
pub struct GpuRenderer {
    _d3d_device: ID3D11Device,
    factory: ID2D1Factory1,
    _d2d_device: ID2D1Device,
    dc: ID2D1DeviceContext,
    dwrite: IDWriteFactory,
    swapchain: IDXGISwapChain1,
    dcomp_device: IDCompositionDevice,
    _dcomp_target: IDCompositionTarget,
    _dcomp_visual: IDCompositionVisual,
    target_bitmap: Option<ID2D1Bitmap1>,
    cached_art_rev: u64,
    cached_art_bmp: Option<ID2D1Bitmap1>,
    solid_brush: ID2D1SolidColorBrush,
    round_stroke: ID2D1StrokeStyle,
    phys_w: u32,
    phys_h: u32,

    // Cached text formats
    fmt_bold_135: IDWriteTextFormat,
    fmt_bold_128: IDWriteTextFormat,
    fmt_bold_115: IDWriteTextFormat,
    fmt_med_115: IDWriteTextFormat,
    fmt_reg_125_nowrap: IDWriteTextFormat,
    fmt_reg_125_wrap: IDWriteTextFormat,
    fmt_reg_110: IDWriteTextFormat,
    fmt_reg_105: IDWriteTextFormat,
    fmt_bold_105: IDWriteTextFormat,
    fmt_reg_100: IDWriteTextFormat,
    fmt_num_bold_105: IDWriteTextFormat,
    fmt_num_reg_100: IDWriteTextFormat,
    fmt_num_center_95: IDWriteTextFormat,
    fmt_center_115: IDWriteTextFormat,
    fmt_center_105: IDWriteTextFormat,
    fmt_center_95: IDWriteTextFormat,
    fmt_center_85: IDWriteTextFormat,
    fmt_center_130: IDWriteTextFormat,
}

impl GpuRenderer {
    pub fn new(visual_hwnd: HWND, initial_scale: f32) -> windows::core::Result<Self> {
        unsafe {
            // 1. Create hardware D3D11 device with BGRA support for Direct2D 1.1 interop
            let mut d3d_dev: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d_dev),
                None,
                None,
            )?;
            let d3d_device = d3d_dev.unwrap();
            let dxgi_device: IDXGIDevice = d3d_device.cast()?;

            // 2. Create Direct2D 1.1 Factory, Device, and GPU DeviceContext
            let factory: ID2D1Factory1 =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = factory.CreateDevice(&dxgi_device)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

            // 3. Create Premultiplied-Alpha Flip-Model DXGI SwapChain for DirectComposition
            let phys_w = (WIN_DIP_W * initial_scale).round().max(100.0) as u32;
            let phys_h = (WIN_DIP_H * initial_scale).round().max(100.0) as u32;
            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: phys_w,
                Height: phys_h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: 0,
            };
            let swapchain = dxgi_factory.CreateSwapChainForComposition(&dxgi_device, &sc_desc, None)?;

            // 4. Bind SwapChain to HWND via DirectComposition (zero GDI copy!)
            let dcomp_device: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let dcomp_target = dcomp_device.CreateTargetForHwnd(visual_hwnd, true)?;
            let dcomp_visual = dcomp_device.CreateVisual()?;
            dcomp_visual.SetContent(&swapchain)?;
            dcomp_target.SetRoot(&dcomp_visual)?;
            dcomp_device.Commit()?;

            // 5. Create DirectWrite factory & cached text formats
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let fmt_bold_135 = make_fmt(&dwrite, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_bold_128 = make_fmt(&dwrite, 12.8, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_bold_115 = make_fmt(&dwrite, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_med_115 = make_fmt(&dwrite, 11.5, DWRITE_FONT_WEIGHT_MEDIUM, false, false)?;
            let fmt_reg_125_nowrap = make_fmt(&dwrite, 12.5, DWRITE_FONT_WEIGHT_NORMAL, false, false)?;
            let fmt_reg_125_wrap = make_fmt(&dwrite, 12.5, DWRITE_FONT_WEIGHT_NORMAL, true, false)?;
            let fmt_reg_110 = make_fmt(&dwrite, 11.0, DWRITE_FONT_WEIGHT_NORMAL, false, false)?;
            let fmt_reg_105 = make_fmt(&dwrite, 10.5, DWRITE_FONT_WEIGHT_NORMAL, false, false)?;
            let fmt_bold_105 = make_fmt(&dwrite, 10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, false)?;
            let fmt_reg_100 = make_fmt(&dwrite, 10.0, DWRITE_FONT_WEIGHT_NORMAL, false, false)?;
            let fmt_num_bold_105 = make_fmt_font(
                &dwrite,
                w!("Segoe UI"),
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                false,
                false,
            )?;
            let fmt_num_reg_100 = make_fmt_font(
                &dwrite,
                w!("Segoe UI"),
                10.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                false,
                false,
            )?;
            let fmt_num_center_95 = make_fmt_font(
                &dwrite,
                w!("Segoe UI"),
                9.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                false,
                true,
            )?;
            let fmt_center_115 = make_fmt(&dwrite, 11.5, DWRITE_FONT_WEIGHT_BOLD, false, true)?;
            let fmt_center_105 = make_fmt(&dwrite, 10.5, DWRITE_FONT_WEIGHT_BOLD, false, true)?;
            let fmt_center_95 = make_fmt(&dwrite, 9.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, false, true)?;
            let fmt_center_85 = make_fmt(&dwrite, 8.5, DWRITE_FONT_WEIGHT_BOLD, false, true)?;
            let fmt_center_130 = make_fmt(&dwrite, 13.5, DWRITE_FONT_WEIGHT_MEDIUM, false, true)?;

            let stroke_props = D2D1_STROKE_STYLE_PROPERTIES1 {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                ..Default::default()
            };
            let round_stroke: ID2D1StrokeStyle =
                factory.CreateStrokeStyle(&stroke_props, None)?.into();

            let solid_brush = dc.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                None,
            )?;

            let mut r = Self {
                _d3d_device: d3d_device,
                factory,
                _d2d_device: d2d_device,
                dc,
                dwrite,
                swapchain,
                dcomp_device,
                _dcomp_target: dcomp_target,
                _dcomp_visual: dcomp_visual,
                target_bitmap: None,
                cached_art_rev: 0,
                cached_art_bmp: None,
                solid_brush,
                round_stroke,
                phys_w,
                phys_h,
                fmt_bold_135,
                fmt_bold_128,
                fmt_bold_115,
                fmt_med_115,
                fmt_reg_125_nowrap,
                fmt_reg_125_wrap,
                fmt_reg_110,
                fmt_reg_105,
                fmt_bold_105,
                fmt_reg_100,
                fmt_num_bold_105,
                fmt_num_reg_100,
                fmt_num_center_95,
                fmt_center_115,
                fmt_center_105,
                fmt_center_95,
                fmt_center_85,
                fmt_center_130,
            };
            r.bind_backbuffer(initial_scale)?;
            Ok(r)
        }
    }

    unsafe fn bind_backbuffer(&mut self, dpi_scale: f32) -> windows::core::Result<()> {
        let surface: IDXGISurface = self.swapchain.GetBuffer(0)?;
        let dpi = 96.0 * dpi_scale;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: dpi,
            dpiY: dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            colorContext: ManuallyDrop::new(None),
        };
        let bmp = self.dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
        self.dc.SetTarget(&bmp);
        self.dc.SetDpi(dpi, dpi);
        self.target_bitmap = Some(bmp);
        Ok(())
    }

    pub fn ensure_dpi(&mut self, dpi_scale: f32) -> windows::core::Result<()> {
        let new_w = (WIN_DIP_W * dpi_scale).round().max(100.0) as u32;
        let new_h = (WIN_DIP_H * dpi_scale).round().max(100.0) as u32;
        if new_w == self.phys_w && new_h == self.phys_h && self.target_bitmap.is_some() {
            return Ok(());
        }
        unsafe {
            self.dc.SetTarget(None);
            self.target_bitmap = None;
            if let Ok(ctx) = self._d3d_device.GetImmediateContext() {
                ctx.ClearState();
                ctx.Flush();
            }
            self.swapchain.ResizeBuffers(
                2,
                new_w,
                new_h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0),
            )?;
            self.phys_w = new_w;
            self.phys_h = new_h;
            self.bind_backbuffer(dpi_scale)?;
            self.dcomp_device.Commit()?;
        }
        Ok(())
    }

    fn ensure_album_art_bitmap(&mut self, media: &MediaSnapshot) {
        if media.art_revision == self.cached_art_rev {
            return;
        }
        self.cached_art_rev = media.art_revision;
        self.cached_art_bmp = None;
        if media.art_w == 0
            || media.art_h == 0
            || media.art_pbgra.len() < (media.art_w * media.art_h * 4) as usize
        {
            return;
        }
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                colorContext: ManuallyDrop::new(None),
            };
            if let Ok(bmp) = self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: media.art_w,
                    height: media.art_h,
                },
                Some(media.art_pbgra.as_ptr() as *const _),
                media.art_w * 4,
                &props,
            ) {
                self.cached_art_bmp = Some(bmp);
            }
        }
    }

    pub fn render_and_present(&mut self, inp: &RenderInput<'_>) -> windows::core::Result<RenderOutput> {
        self.ensure_dpi(inp.dpi_scale)?;
        self.ensure_album_art_bitmap(inp.media);
        let pal = palette_for(inp.theme);

        let left = match inp.layout {
            LayoutMode::HorizontalTop => (WIN_DIP_W - inp.cap_w) * 0.5,
            LayoutMode::VerticalDock => {
                if inp.dock_on_left {
                    DOCK_EDGE_PAD
                } else {
                    WIN_DIP_W - DOCK_EDGE_PAD - inp.cap_w
                }
            }
        };
        let top = inp.cap_y;
        let cap_rect = D2D_RECT_F {
            left,
            top,
            right: left + inp.cap_w,
            bottom: top + inp.cap_h,
        };
        let r = inp.cap_r.min(inp.cap_w * 0.5).min(inp.cap_h * 0.5).max(4.0);
        let op = inp.opacity.clamp(0.0, 1.0);

        let mut out = RenderOutput {
            hits: Vec::new(),
            cap_rect,
            dash_scrollable_height: 0.0,
            toast_body_scrollable_height: 0.0,
            desired_dashboard_height: 430.0,
            desired_pill_width: 176.0,
            desired_pill_height: 248.0,
        };

        unsafe {
            self.dc.BeginDraw();
            self.dc.SetTransform(&Matrix3x2::identity());
            self.dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            if op > 0.01 && inp.state != VisualState::Hidden {
                // 1. Soft GPU multi-pass ambient drop shadow
                self.draw_soft_shadow(&cap_rect, r, pal.shadow_alpha * op)?;

                // 2. Main capsule fill (vertical gradient)
                let bg_brush = self.make_vgrad(
                    cap_rect.top,
                    cap_rect.bottom,
                    with_alpha(pal.bg_top, pal.bg_top.a * op),
                    with_alpha(pal.bg_bot, pal.bg_bot.a * op),
                )?;
                let rr = D2D1_ROUNDED_RECT {
                    rect: cap_rect,
                    radiusX: r,
                    radiusY: r,
                };
                self.dc.FillRoundedRectangle(&rr, &bg_brush);

                // 3. Clipped interior (top glass sheen + spring-scaled content)
                let clip_geom = self.factory.CreateRoundedRectangleGeometry(&rr)?;
                let clip_iface: ID2D1Geometry = clip_geom.cast()?;
                let layer = self.dc.CreateLayer(None)?;
                let mut layer_params = D2D1_LAYER_PARAMETERS1 {
                    contentBounds: cap_rect,
                    geometricMask: ManuallyDrop::new(Some(clip_iface)),
                    maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(),
                    opacity: op,
                    opacityBrush: ManuallyDrop::new(None),
                    layerOptions: D2D1_LAYER_OPTIONS1_NONE,
                };
                self.dc.PushLayer(&layer_params, &layer);

                // Subtle top specular sheen
                let sheen_rect = D2D_RECT_F {
                    left: cap_rect.left,
                    top: cap_rect.top,
                    right: cap_rect.right,
                    bottom: (cap_rect.top + 32.0).min(cap_rect.bottom),
                };
                let sheen_brush = self.make_vgrad(
                    sheen_rect.top,
                    sheen_rect.bottom,
                    pal.sheen_top,
                    D2D1_COLOR_F {
                        r: 1.0,
                        g: 1.0,
                        b: 1.0,
                        a: 0.0,
                    },
                )?;
                self.dc.FillRectangle(&sheen_rect, &sheen_brush);

                // Subtle living ambient color wash reflecting active music cover or running agent
                let ambient_col = pick_ambient_accent(inp);
                let wash_h = match inp.state {
                    VisualState::Dashboard => 86.0f32,
                    VisualState::SubtlePill if inp.layout == LayoutMode::VerticalDock => 58.0f32,
                    _ => 36.0f32,
                }
                .min(cap_rect.bottom - cap_rect.top);
                let wash_alpha = if pal.is_light { 0.065 } else { 0.115 };
                let wash_rect = D2D_RECT_F {
                    left: cap_rect.left,
                    top: cap_rect.top,
                    right: cap_rect.right,
                    bottom: cap_rect.top + wash_h,
                };
                let wash_b = self.make_vgrad(
                    wash_rect.top,
                    wash_rect.bottom,
                    with_alpha(ambient_col, wash_alpha * op),
                    with_alpha(ambient_col, 0.0),
                )?;
                self.dc.FillRectangle(&wash_rect, &wash_b);

                out.hits.push(HitZone {
                    rect: cap_rect,
                    action: HitAction::CapsuleBody,
                });

                // Apply subtle organic GPU scale transform around capsule center during open/morph
                let sc = inp.content_scale.clamp(0.86, 1.06);
                if (sc - 1.0).abs() > 0.001 {
                    let cx = (cap_rect.left + cap_rect.right) * 0.5;
                    let cy = (cap_rect.top + cap_rect.bottom) * 0.5;
                    let m = Matrix3x2 {
                        M11: sc,
                        M12: 0.0,
                        M21: 0.0,
                        M22: sc,
                        M31: cx - cx * sc,
                        M32: cy - cy * sc,
                    };
                    self.dc.SetTransform(&m);
                }

                let c_op = inp.content_opacity.clamp(0.0, 1.0);
                if c_op > 0.02 {
                    match inp.state {
                        VisualState::SubtlePill => {
                            if inp.layout == LayoutMode::VerticalDock {
                                out.desired_pill_height =
                                    self.draw_vertical_pill(&cap_rect, inp, &pal, c_op)?;
                            } else {
                                out.desired_pill_width =
                                    self.draw_idle_pill(&cap_rect, inp, &pal, c_op)?;
                            }
                        }
                        VisualState::ToastCompact | VisualState::ToastExpanded => {
                            if let Some(toast) = inp.current_toast {
                                out.toast_body_scrollable_height = self.draw_toast(
                                    &cap_rect,
                                    toast,
                                    inp,
                                    &pal,
                                    c_op,
                                    &mut out.hits,
                                )?;
                            }
                        }
                        VisualState::Dashboard => {
                            let (desired_h, scrollable) =
                                self.draw_dashboard(&cap_rect, inp, &pal, c_op, &mut out.hits)?;
                            out.desired_dashboard_height = desired_h;
                            out.dash_scrollable_height = scrollable;
                        }
                        VisualState::Hidden => {}
                    }
                }

                self.dc.SetTransform(&Matrix3x2::identity());
                self.dc.PopLayer();
                ManuallyDrop::drop(&mut layer_params.geometricMask);
                ManuallyDrop::drop(&mut layer_params.opacityBrush);

                // 4. Unified 1px top-lit glass rim
                let rim_brush = self.make_vgrad(
                    cap_rect.top,
                    cap_rect.bottom,
                    with_alpha(pal.rim_top, pal.rim_top.a * op),
                    with_alpha(pal.rim_bot, pal.rim_bot.a * op),
                )?;
                let rim_rr = D2D1_ROUNDED_RECT {
                    rect: inset(cap_rect, 0.5),
                    radiusX: (r - 0.5).max(1.0),
                    radiusY: (r - 0.5).max(1.0),
                };
                self.dc.DrawRoundedRectangle(&rim_rr, &rim_brush, 1.0, None);

                // 5. Arrival ambient accent rim pulse
                if inp.glow_pulse > 0.01 {
                    if let Some(toast) = inp.current_toast {
                        let ac = hex_color(&toast.accent_hex, 0.72 * inp.glow_pulse * op);
                        let glow_b = self.dc.CreateSolidColorBrush(&ac, None)?;
                        self.dc.DrawRoundedRectangle(&rim_rr, &glow_b, 1.35, None);
                    }
                }
            }

            let _ = self.dc.EndDraw(None, None);
            // Present immediately (VSync pacing is driven by DwmFlush so UI thread never blocks!)
            let _ = self.swapchain.Present(0, DXGI_PRESENT(0));
            let _ = self.dcomp_device.Commit();
        }

        Ok(out)
    }

    unsafe fn draw_soft_shadow(
        &self,
        rect: &D2D_RECT_F,
        r: f32,
        strength: f32,
    ) -> windows::core::Result<()> {
        for i in (1..=8).rev() {
            let f = i as f32;
            let spread = f * 2.0;
            let oy = 1.8 + f * 1.4;
            let alpha = strength * 0.135 * (-f * 0.34).exp();
            self.solid_brush.SetColor(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: alpha,
            });
            let sr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: rect.left - spread,
                    top: rect.top - spread * 0.35 + oy,
                    right: rect.right + spread,
                    bottom: rect.bottom + spread * 0.85 + oy,
                },
                radiusX: r + spread * 0.65,
                radiusY: r + spread * 0.65,
            };
            self.dc.FillRoundedRectangle(&sr, &self.solid_brush);
        }
        Ok(())
    }

    unsafe fn draw_idle_pill(
        &self,
        cap: &D2D_RECT_F,
        inp: &RenderInput<'_>,
        pal: &Palette,
        op: f32,
    ) -> windows::core::Result<f32> {
        let running: Vec<&AgentSnapshot> = inp
            .agents
            .iter()
            .filter(|a| a.state == AgentRunState::Running)
            .collect();
        let waiting: Vec<&AgentSnapshot> = inp
            .agents
            .iter()
            .filter(|a| a.state == AgentRunState::WaitingInput)
            .collect();
        let online: Vec<&AgentSnapshot> = inp
            .agents
            .iter()
            .filter(|a| {
                a.is_process_running
                    || a.state == AgentRunState::Running
                    || a.state == AgentRunState::Completed
            })
            .collect();

        let dot_agents: &[&AgentSnapshot] = if !running.is_empty() {
            &running
        } else if !waiting.is_empty() {
            &waiting
        } else {
            &online
        };

        // Multi-state Horizontal Pill: if music is actively playing (and no urgent approval waiting),
        // morph smoothly into an Apple Music + Agent split pill (cover art + track + live EQ + quota)!
        if inp.show_media && inp.media.is_playing && waiting.is_empty() {
            let cy = (cap.top + cap.bottom) * 0.5;
            let media_accent = hex_color(&inp.media.accent_hex, 1.0);
            let title_l = self.make_layout(&inp.media.title, &self.fmt_med_115, 134.0, 20.0)?;
            let title_w = layout_width(&title_l).min(134.0);
            let agy = inp.agents.iter().find(|a| a.kind == AgentKind::Antigravity);
            let codex = inp.agents.iter().find(|a| a.kind == AgentKind::Codex);
            let right_chip: Option<(String, D2D1_COLOR_F)> = if !running.is_empty() {
                Some((
                    format!("{} 运行", running.len()),
                    hex_color(&running[0].accent_hex, 1.0),
                ))
            } else if let Some(q) = agy.and_then(|a| a.primary_quota.as_ref()) {
                Some((
                    format!("AGY {:.0}%", q.remaining_percent),
                    remaining_color(q.remaining_percent),
                ))
            } else if let Some(q) = codex.and_then(|c| c.primary_quota.as_ref()) {
                Some((
                    format!("Cx {:.0}%", q.remaining_percent),
                    remaining_color(q.remaining_percent),
                ))
            } else {
                None
            };
            let chip_layout_w = if let Some((ref ct, _)) = right_chip {
                let l = self.make_layout(ct, &self.fmt_num_bold_105, 80.0, 18.0)?;
                Some((l.clone(), layout_width(&l) + 12.0))
            } else {
                None
            };

            let eq_w = 18.0f32;
            let art_sz = 20.0f32;
            let total_w = art_sz
                + 8.0
                + title_w
                + 8.0
                + eq_w
                + chip_layout_w.as_ref().map(|(_, w)| 7.0 + *w).unwrap_or(0.0);
            let desired_w = (total_w + 26.0).clamp(170.0, 356.0);
            let mut x = (cap.left + cap.right) * 0.5 - total_w * 0.5;

            let art_r = D2D_RECT_F {
                left: x,
                top: cy - art_sz * 0.5,
                right: x + art_sz,
                bottom: cy + art_sz * 0.5,
            };
            self.draw_rounded_art(&art_r, 6.0, media_accent, op)?;
            x += art_sz + 8.0;

            let txt_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
            let th = layout_height(&title_l);
            self.dc.DrawTextLayout(
                pt(x, cy - th * 0.5 - 0.5),
                &title_l,
                &txt_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            x += title_w + 8.0;

            self.draw_equalizer_bars(x, cy, eq_w, 13.0, inp.eq_phase, media_accent, op)?;
            x += eq_w;

            if let (Some((_, chip_col)), Some((cl, cw))) = (right_chip, chip_layout_w) {
                x += 7.0;
                let cr = D2D_RECT_F {
                    left: x,
                    top: cy - 9.0,
                    right: x + cw,
                    bottom: cy + 9.0,
                };
                let bg_b = self.dc.CreateSolidColorBrush(
                    &with_alpha(chip_col, if pal.is_light { 0.13 } else { 0.20 } * op),
                    None,
                )?;
                self.dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: cr,
                        radiusX: 9.0,
                        radiusY: 9.0,
                    },
                    &bg_b,
                );
                let fg_c = if pal.is_light {
                    darken(chip_col, 0.25)
                } else {
                    lighten(chip_col, 0.30)
                };
                let fg_b = self
                    .dc
                    .CreateSolidColorBrush(&with_alpha(fg_c, op), None)?;
                let cht = layout_height(&cl);
                self.dc.DrawTextLayout(
                    pt(cr.left + 6.0, cy - cht * 0.5 - 0.5),
                    &cl,
                    &fg_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }
            return Ok(desired_w);
        }

        let codex = inp.agents.iter().find(|a| a.kind == AgentKind::Codex);
        let agy = inp.agents.iter().find(|a| a.kind == AgentKind::Antigravity);
        let grok = inp.agents.iter().find(|a| a.kind == AgentKind::GrokBot);

        let build_quota_chip = || -> Option<(String, D2D1_COLOR_F)> {
            let agy_q = agy.and_then(|a| a.primary_quota.as_ref());
            let cx_q = codex.and_then(|c| c.primary_quota.as_ref());
            let gk_q = grok.and_then(|g| g.primary_quota.as_ref());
            match (agy_q, cx_q) {
                (Some(aq), Some(cq)) => {
                    let low = aq.remaining_percent.min(cq.remaining_percent);
                    Some((
                        format!("AGY {:.0}% · Cx {:.0}%", aq.remaining_percent, cq.remaining_percent),
                        remaining_color(low),
                    ))
                }
                (Some(aq), None) => Some((
                    format!("AGY {}剩{:.0}%", aq.label, aq.remaining_percent),
                    remaining_color(aq.remaining_percent),
                )),
                (None, Some(cq)) => Some((
                    format!("Codex {}剩{:.0}%", cq.label, cq.remaining_percent),
                    remaining_color(cq.remaining_percent),
                )),
                (None, None) => gk_q.map(|gq| {
                    (
                        format!("Grok {}剩{:.0}%", gq.label, gq.remaining_percent),
                        remaining_color(gq.remaining_percent),
                    )
                }),
            }
        };

        let (main_text, chip_opt): (String, Option<(String, D2D1_COLOR_F)>) =
            if inp.agents.is_empty() {
                ("SoftIsland · 点击展开".to_string(), None)
            } else if !waiting.is_empty() {
                (
                    format!("{} 等待确认", waiting[0].short_name),
                    Some(("待审批".to_string(), hex_color("#FF9F0A", 1.0))),
                )
            } else if running.len() == 1 {
                let r = running[0];
                let chip = if r.context_percent >= 0.0 {
                    Some((
                        format!("Ctx {:.0}%", r.context_percent),
                        usage_color(r.context_percent),
                    ))
                } else if let Some(ref q) = r.primary_quota {
                    Some((
                        format!("{}剩{:.0}%", q.label, q.remaining_percent),
                        remaining_color(q.remaining_percent),
                    ))
                } else {
                    None
                };
                (format!("{} · {}", r.short_name, r.activity_text), chip)
            } else if running.len() > 1 {
                (format!("{} 个 Agent 运行中", running.len()), build_quota_chip())
            } else {
                let chip = build_quota_chip().or_else(|| {
                    agy.filter(|a| a.context_percent >= 0.0).map(|a| {
                        (
                            format!("AGY {:.0}%", a.context_percent),
                            hex_color("#4285F4", 1.0),
                        )
                    })
                });
                (format!("Agents {}/{}", online.len(), inp.agents.len()), chip)
            };

        let main_layout = self.make_layout(&main_text, &self.fmt_med_115, 185.0, 22.0)?;
        let main_w = layout_width(&main_layout);
        let chip_layout_w = if let Some((ref ct, _)) = chip_opt {
            let l = self.make_layout(ct, &self.fmt_bold_105, 136.0, 20.0)?;
            Some((l.clone(), layout_width(&l) + 12.0))
        } else {
            None
        };

        let dot_cnt = dot_agents.len().clamp(1, 4);
        let dots_w = (dot_cnt as f32) * 11.0 - 4.0;
        let total_content_w = dots_w
            + 8.0
            + main_w
            + chip_layout_w
                .as_ref()
                .map(|(_, w)| 7.0 + *w)
                .unwrap_or(0.0);
        let desired_w = (total_content_w + 28.0).clamp(150.0, 356.0);

        let cy = (cap.top + cap.bottom) * 0.5;
        let mut x = (cap.left + cap.right) * 0.5 - total_content_w * 0.5;

        if dot_agents.is_empty() {
            let b = self
                .dc
                .CreateSolidColorBrush(&hex_color("#30D158", op), None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(x + 3.5, cy),
                    radiusX: 3.5,
                    radiusY: 3.5,
                },
                &b,
            );
        } else {
            for (i, a) in dot_agents.iter().take(4).enumerate() {
                let is_active =
                    a.state == AgentRunState::Running || a.state == AgentRunState::WaitingInput;
                let a_alpha = if is_active { inp.pulse_alpha * op } else { op };
                let col = if a.state == AgentRunState::WaitingInput {
                    hex_color("#FF9F0A", a_alpha)
                } else {
                    hex_color(&a.accent_hex, a_alpha)
                };
                let b = self.dc.CreateSolidColorBrush(&col, None)?;
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(x + 3.5 + (i as f32) * 11.0, cy),
                        radiusX: 3.5,
                        radiusY: 3.5,
                    },
                    &b,
                );
            }
        }
        x += dots_w + 8.0;

        let txt_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
        let main_h = layout_height(&main_layout);
        self.dc.DrawTextLayout(
            pt(x, cy - main_h * 0.5 - 0.5),
            &main_layout,
            &txt_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        x += main_w;

        if let (Some((_, chip_col)), Some((cl, cw))) = (chip_opt, chip_layout_w) {
            x += 7.0;
            let ch = 18.0;
            let cr = D2D_RECT_F {
                left: x,
                top: cy - ch * 0.5,
                right: x + cw,
                bottom: cy + ch * 0.5,
            };
            let bg_a = if pal.is_light { 0.13 } else { 0.20 };
            let bg_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(chip_col, bg_a * op), None)?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: cr,
                    radiusX: 9.0,
                    radiusY: 9.0,
                },
                &bg_b,
            );
            let fg_c = if pal.is_light {
                darken(chip_col, 0.25)
            } else {
                lighten(chip_col, 0.30)
            };
            let fg_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(fg_c, op), None)?;
            let ch_txt = layout_height(&cl);
            self.dc.DrawTextLayout(
                pt(cr.left + 6.0, cy - ch_txt * 0.5 - 0.5),
                &cl,
                &fg_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        Ok(desired_w)
    }

    unsafe fn draw_vertical_pill(
        &self,
        cap: &D2D_RECT_F,
        inp: &RenderInput<'_>,
        pal: &Palette,
        op: f32,
    ) -> windows::core::Result<f32> {
        let cx = (cap.left + cap.right) * 0.5;
        let cap_w = cap.right - cap.left;

        // Subtle directional edge highlight along the inward-facing glass side
        let edge_sheen_w = 14.0f32.min(cap_w * 0.35);
        let (sx0, sx1, sc0, sc1) = if inp.dock_on_left {
            (
                cap.right - edge_sheen_w,
                cap.right,
                D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.0 },
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: if pal.is_light { 0.22 } else { 0.065 } * op,
                },
            )
        } else {
            (
                cap.left,
                cap.left + edge_sheen_w,
                D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: if pal.is_light { 0.22 } else { 0.065 } * op,
                },
                D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.0 },
            )
        };
        let edge_b = self.make_hgrad(sx0, sx1, sc0, sc1)?;
        self.dc.FillRectangle(
            &D2D_RECT_F {
                left: sx0,
                top: cap.top,
                right: sx1,
                bottom: cap.bottom,
            },
            &edge_b,
        );

        // Top subtle hardware grip pill
        let grip_col = if pal.is_light {
            rgba(0, 0, 0, 0.16 * op)
        } else {
            rgba(255, 255, 255, 0.22 * op)
        };
        let grip_b = self.dc.CreateSolidColorBrush(&grip_col, None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - 8.5,
                    top: cap.top + 9.0,
                    right: cx + 8.5,
                    bottom: cap.top + 12.0,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            },
            &grip_b,
        );

        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;

        let show_media_node = inp.show_media && inp.media.is_playing;

        if inp.agents.is_empty() && !show_media_node {
            let cy = (cap.top + cap.bottom) * 0.5 - 4.0;
            let dot_b = self
                .dc
                .CreateSolidColorBrush(&hex_color("#0A84FF", op * inp.pulse_alpha), None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: 6.5,
                    radiusY: 6.5,
                },
                &dot_b,
            );
            let lbl = self.make_layout("展开", &self.fmt_center_95, cap_w - 6.0, 14.0)?;
            self.dc.DrawTextLayout(
                pt(cap.left + 3.0, cy + 14.0),
                &lbl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            return Ok(106.0);
        }

        let node_count = inp.agents.len().min(4);
        let node_pitch = 54.0f32;
        let media_block_h = if show_media_node { 60.0f32 } else { 0.0f32 };
        let top_pad = 22.0f32;
        let bot_pad = 26.0f32;
        let desired_h =
            (top_pad + media_block_h + (node_count as f32) * node_pitch + bot_pad).clamp(112.0, 340.0);

        let track_b = self.dc.CreateSolidColorBrush(
            &with_alpha(pal.track_bg, (pal.track_bg.a * 1.15).min(0.45) * op),
            None,
        )?;
        let ring_cutout_col = if pal.is_light {
            hex_color("#F5F6FA", op)
        } else {
            hex_color("#0E0F14", op)
        };
        let cutout_b = self.dc.CreateSolidColorBrush(&ring_cutout_col, None)?;

        let mut y = cap.top + top_pad;

        // Multi-state Vertical Dock Media Module: rounded album art + ambient glow + live 4-bar equalizer
        if show_media_node {
            let mac = hex_color(&inp.media.accent_hex, 1.0);
            let art_sz = 32.0f32;
            let art_r = D2D_RECT_F {
                left: cx - art_sz * 0.5,
                top: y + 1.0,
                right: cx + art_sz * 0.5,
                bottom: y + 1.0 + art_sz,
            };
            let halo_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(mac, 0.24 * op), None)?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: art_r.left - 3.0,
                        top: art_r.top - 3.0,
                        right: art_r.right + 3.0,
                        bottom: art_r.bottom + 3.0,
                    },
                    radiusX: 11.5,
                    radiusY: 11.5,
                },
                &halo_b,
            );
            self.draw_rounded_art(&art_r, 9.0, mac, op)?;
            self.draw_equalizer_bars(cx - 10.0, y + 43.0, 20.0, 11.0, inp.eq_phase, mac, op)?;

            if node_count > 0 {
                let div_b = self.dc.CreateSolidColorBrush(
                    &with_alpha(pal.card_border, pal.card_border.a * 1.15 * op),
                    None,
                )?;
                self.dc.DrawLine(
                    pt(cx - 12.0, y + 54.5),
                    pt(cx + 12.0, y + 54.5),
                    &div_b,
                    0.8,
                    None,
                );
            }
            y += media_block_h;
        }
        for a in inp.agents.iter().take(4) {
            let cy = y + 17.5;
            let is_active =
                a.state == AgentRunState::Running || a.state == AgentRunState::WaitingInput;
            let is_offline = a.state == AgentRunState::Offline;
            let node_op = if is_offline { op * 0.56 } else { op };

            // Determine outer circular ring metric & label
            let (ring_pct, ring_col, sub_txt, sub_col) = if let Some(ref q) = a.primary_quota {
                let c = remaining_color(q.remaining_percent);
                let txt_c = if q.remaining_percent < 30.0 {
                    if pal.is_light {
                        darken(c, 0.15)
                    } else {
                        lighten(c, 0.18)
                    }
                } else {
                    pal.text_body
                };
                (
                    q.remaining_percent,
                    c,
                    format!("{:.0}%", q.remaining_percent),
                    txt_c,
                )
            } else if a.context_percent >= 0.0 {
                let c = usage_color(a.context_percent);
                let txt = if is_offline {
                    "离线".to_string()
                } else {
                    format!("{:.0}%", a.context_percent)
                };
                (a.context_percent, c, txt, pal.text_muted)
            } else {
                let c = hex_color(&a.accent_hex, 1.0);
                (
                    if is_offline { 0.0 } else { 100.0 },
                    c,
                    state_label(a.state).to_string(),
                    pal.text_muted,
                )
            };

            // Soft breathing ambient aura behind actively running / waiting agents
            if is_active {
                let aura_col = if a.state == AgentRunState::WaitingInput {
                    hex_color("#FF9F0A", 0.19 * inp.pulse_alpha * op)
                } else {
                    hex_color(&a.accent_hex, 0.22 * inp.pulse_alpha * op)
                };
                let aura_b = self.dc.CreateSolidColorBrush(&aura_col, None)?;
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(cx, cy),
                        radiusX: 19.0,
                        radiusY: 19.0,
                    },
                    &aura_b,
                );
            }

            // Full 360-degree circular ring track
            let ring_r = 15.6f32;
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: ring_r,
                    radiusY: ring_r,
                },
                &track_b,
                2.3,
                None,
            );

            // Foreground quota/context circular progress arc (12 o'clock clockwise)
            if ring_pct > 1.0 {
                self.draw_ring_arc(
                    cx,
                    cy,
                    ring_r,
                    ring_pct,
                    2.35,
                    with_alpha(ring_col, node_op * 0.96),
                )?;
            }

            // Inner gradient agent avatar disc
            let accent = hex_color(&a.accent_hex, 1.0);
            let disc_r = 11.4f32;
            let disc_grad = self.make_vgrad(
                cy - disc_r,
                cy + disc_r,
                with_alpha(lighten(accent, 0.16), node_op),
                with_alpha(darken(accent, 0.18), node_op),
            )?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: disc_r,
                    radiusY: disc_r,
                },
                &disc_grad,
            );

            let mono = match a.kind {
                AgentKind::Antigravity => "A",
                AgentKind::Codex => "Cx",
                AgentKind::ClaudeCode => "Cl",
                AgentKind::GrokBot => "G",
            };
            let ml = self.make_layout(mono, &self.fmt_center_105, 24.0, 16.0)?;
            let wb = self.dc.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: node_op,
                },
                None,
            )?;
            self.dc.DrawTextLayout(
                pt(cx - 12.0, cy - 7.0),
                &ml,
                &wb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );

            // Live status indicator dot (bottom-right of disc)
            let st_col = state_color(a.state);
            let st_alpha = if is_active {
                inp.pulse_alpha * op
            } else {
                node_op
            };
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx + 10.2, cy + 9.6),
                    radiusX: 4.3,
                    radiusY: 4.3,
                },
                &cutout_b,
            );
            let st_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(st_col, st_alpha), None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx + 10.2, cy + 9.6),
                    radiusX: 3.1,
                    radiusY: 3.1,
                },
                &st_b,
            );

            // For Grok Bot: show live running/waiting sub-bot count badge at top-right!
            if a.kind == AgentKind::GrokBot {
                let busy_sub = a
                    .sub_bots
                    .iter()
                    .filter(|b| {
                        b.state == AgentRunState::Running || b.state == AgentRunState::WaitingInput
                    })
                    .count();
                if busy_sub > 0 {
                    let bx = cx + 11.8;
                    let by = cy - 11.2;
                    let badge_bg = self
                        .dc
                        .CreateSolidColorBrush(&hex_color("#0A84FF", op), None)?;
                    self.dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt(bx, by),
                            radiusX: 6.4,
                            radiusY: 6.4,
                        },
                        &cutout_b,
                    );
                    self.dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt(bx, by),
                            radiusX: 5.4,
                            radiusY: 5.4,
                        },
                        &badge_bg,
                    );
                    let cnt_s = if busy_sub > 9 {
                        "9+".to_string()
                    } else {
                        busy_sub.to_string()
                    };
                    let cl = self.make_layout(&cnt_s, &self.fmt_center_85, 14.0, 12.0)?;
                    let pure_w = self.dc.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: 1.0,
                            g: 1.0,
                            b: 1.0,
                            a: op,
                        },
                        None,
                    )?;
                    self.dc.DrawTextLayout(
                        pt(bx - 7.0, by - 5.8),
                        &cl,
                        &pure_w,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                }
            }

            // Crisp micro-percentage / state label underneath the ring (Segoe UI tabular numerals)
            let sub_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(sub_col, node_op * 0.94), None)?;
            let sub_fmt = if sub_txt.ends_with('%') {
                &self.fmt_num_center_95
            } else {
                &self.fmt_center_95
            };
            let sl = self.make_layout(&sub_txt, sub_fmt, cap_w - 6.0, 14.0)?;
            self.dc.DrawTextLayout(
                pt(cap.left + 3.0, cy + 17.5),
                &sl,
                &sub_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );

            y += node_pitch;
        }

        // Bottom hairline divider + directional hover-expand chevron
        let div_y = cap.bottom - 22.0;
        let div_b = self.dc.CreateSolidColorBrush(
            &with_alpha(pal.card_border, pal.card_border.a * 1.2 * op),
            None,
        )?;
        self.dc.DrawLine(
            pt(cx - 11.0, div_y),
            pt(cx + 11.0, div_y),
            &div_b,
            0.8,
            None,
        );

        let chev = if inp.dock_on_left { "›" } else { "‹" };
        let chev_col = if inp.is_hovered {
            with_alpha(pal.text_primary, op)
        } else {
            with_alpha(pal.text_muted, op * 0.85)
        };
        let chev_b = self.dc.CreateSolidColorBrush(&chev_col, None)?;
        let chev_l = self.make_layout(chev, &self.fmt_center_130, 20.0, 18.0)?;
        self.dc.DrawTextLayout(
            pt(cx - 10.0, div_y + 1.5),
            &chev_l,
            &chev_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        Ok(desired_h)
    }

    unsafe fn draw_ring_arc(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        pct: f64,
        stroke_w: f32,
        color: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let brush = self.dc.CreateSolidColorBrush(&color, None)?;
        let clamped = pct.clamp(0.0, 100.0);
        if clamped >= 99.5 {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx, cy),
                    radiusX: r,
                    radiusY: r,
                },
                &brush,
                stroke_w,
                None,
            );
            return Ok(());
        }
        let sweep_deg = (clamped / 100.0) * 360.0;
        let start_rad = -std::f64::consts::FRAC_PI_2;
        let end_rad = start_rad + sweep_deg.to_radians();
        let sx = cx + (r as f64 * start_rad.cos()) as f32;
        let sy = cy + (r as f64 * start_rad.sin()) as f32;
        let ex = cx + (r as f64 * end_rad.cos()) as f32;
        let ey = cy + (r as f64 * end_rad.sin()) as f32;

        let geom = self.factory.CreatePathGeometry()?;
        let sink = geom.Open()?;
        sink.BeginFigure(pt(sx, sy), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: pt(ex, ey),
            size: D2D_SIZE_F {
                width: r,
                height: r,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: if sweep_deg > 180.0 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        let geom_iface: ID2D1Geometry = geom.cast()?;
        self.dc
            .DrawGeometry(&geom_iface, &brush, stroke_w, Some(&self.round_stroke));
        Ok(())
    }

    unsafe fn draw_toast(
        &self,
        cap: &D2D_RECT_F,
        n: &IslandNotification,
        inp: &RenderInput<'_>,
        pal: &Palette,
        op: f32,
        hits: &mut Vec<HitZone>,
    ) -> windows::core::Result<f32> {
        let expanded = inp.state == VisualState::ToastExpanded;
        let accent = hex_color(&n.accent_hex, 1.0);
        let pad_l = 15.0;
        let pad_r = 20.0;
        let cy = (cap.top + cap.bottom) * 0.5 - 1.5;

        let av_cx = cap.left + pad_l + 22.0;
        let av_cy = if expanded { cap.top + 37.0 } else { cy };
        let av_grad = self.make_vgrad(
            av_cy - 22.0,
            av_cy + 22.0,
            with_alpha(lighten(accent, 0.18), op),
            with_alpha(darken(accent, 0.18), op),
        )?;
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(av_cx, av_cy),
                radiusX: 22.0,
                radiusY: 22.0,
            },
            &av_grad,
        );
        self.draw_avatar_glyph(av_cx, av_cy, &n.icon_kind, op)?;

        if n.source_kind == NotificationSourceKind::IPhone {
            let bx = av_cx + 15.5;
            let by = av_cy + 15.5;
            let ring_col = if pal.is_light {
                hex_color("#F5F6FA", op)
            } else {
                hex_color("#0E0F14", op)
            };
            let ring_b = self.dc.CreateSolidColorBrush(&ring_col, None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(bx, by),
                    radiusX: 8.5,
                    radiusY: 8.5,
                },
                &ring_b,
            );
            let dot_b = self
                .dc
                .CreateSolidColorBrush(&hex_color("#0A84FF", op), None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(bx, by),
                    radiusX: 6.8,
                    radiusY: 6.8,
                },
                &dot_b,
            );
            let wb = self
                .dc
                .CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: op }, None)?;
            self.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx - 2.4,
                        top: by - 3.6,
                        right: bx + 2.4,
                        bottom: by + 3.6,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                },
                &wb,
                1.1,
                None,
            );
        }

        let mut right_edge = cap.right - pad_r;
        if expanded {
            let cr = D2D_RECT_F {
                left: right_edge - 22.0,
                top: cap.top + 16.0,
                right: right_edge,
                bottom: cap.top + 38.0,
            };
            let cb = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.pill_bg, pal.pill_bg.a * op), None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cr.left + 11.0, cr.top + 11.0),
                    radiusX: 11.0,
                    radiusY: 11.0,
                },
                &cb,
            );
            let xb = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.text_body, op), None)?;
            let xl = self.make_layout("×", &self.fmt_center_130, 22.0, 22.0)?;
            self.dc.DrawTextLayout(
                pt(cr.left, cr.top + 1.5),
                &xl,
                &xb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            hits.push(HitZone {
                rect: cr,
                action: HitAction::DismissToast,
            });
            right_edge -= 28.0;
        }

        if let Some(ref otp) = n.otp_code {
            let label = if inp.otp_copied {
                "✓ 已复制".to_string()
            } else {
                format!("复制 {}", otp)
            };
            let ol = self.make_layout(&label, &self.fmt_bold_115, 110.0, 24.0)?;
            let ow = layout_width(&ol) + 20.0;
            let oh = 28.0;
            let oy = if expanded { cap.top + 23.0 } else { cy - oh * 0.5 };
            let or = D2D_RECT_F {
                left: right_edge - ow,
                top: oy,
                right: right_edge,
                bottom: oy + oh,
            };
            let ob_col = if inp.otp_copied {
                hex_color("#248A3D", op)
            } else {
                hex_color("#30D158", op)
            };
            let ob = self.dc.CreateSolidColorBrush(&ob_col, None)?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: or,
                    radiusX: 14.0,
                    radiusY: 14.0,
                },
                &ob,
            );
            let wb = self
                .dc
                .CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: op }, None)?;
            let oh_t = layout_height(&ol);
            self.dc.DrawTextLayout(
                pt(or.left + 10.0, or.top + (oh - oh_t) * 0.5 - 0.5),
                &ol,
                &wb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            hits.push(HitZone {
                rect: or,
                action: HitAction::CopyOtp(otp.clone()),
            });
            right_edge -= ow + 8.0;
        }

        if inp.queue_count > 0 {
            let qt = format!("+{}", inp.queue_count);
            let ql = self.make_layout(&qt, &self.fmt_bold_105, 40.0, 20.0)?;
            let qw = layout_width(&ql) + 12.0;
            let qr = D2D_RECT_F {
                left: right_edge - qw,
                top: av_cy - 10.0,
                right: right_edge,
                bottom: av_cy + 10.0,
            };
            let qb = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.pill_bg, pal.pill_bg.a * op), None)?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: qr,
                    radiusX: 10.0,
                    radiusY: 10.0,
                },
                &qb,
            );
            let tb = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.text_body, op), None)?;
            self.dc.DrawTextLayout(
                pt(qr.left + 6.0, qr.top + 2.5),
                &ql,
                &tb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            right_edge -= qw + 6.0;
        }

        let text_l = av_cx + 22.0 + 12.0;
        let text_w = (right_edge - text_l).max(80.0);
        let top_row_y = if expanded { cap.top + 15.0 } else { cy - 19.0 };

        let time_str = format_relative_time(n.arrival_local);
        let tl = self.make_layout(&time_str, &self.fmt_reg_105, 65.0, 18.0)?;
        let tw = layout_width(&tl);
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;
        self.dc.DrawTextLayout(
            pt(text_l + text_w - tw, top_row_y + 2.0),
            &tl,
            &muted_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let src_label = n.source_label();
        let sl = self.make_layout(&src_label, &self.fmt_bold_105, 110.0, 18.0)?;
        let sw = layout_width(&sl) + 12.0;

        let title_max_w = (text_w - tw - sw - 14.0).max(48.0);
        let title_str = if n.title.is_empty() {
            &n.app_name
        } else {
            &n.title
        };
        let ttl = self.make_layout(title_str, &self.fmt_bold_135, title_max_w, 20.0)?;
        let actual_title_w = layout_width(&ttl).min(title_max_w);
        let prim_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
        self.dc.DrawTextLayout(
            pt(text_l, top_row_y),
            &ttl,
            &prim_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let chip_x = text_l + actual_title_w + 6.0;
        if chip_x + sw <= text_l + text_w - tw - 4.0 {
            let cr = D2D_RECT_F {
                left: chip_x,
                top: top_row_y + 1.0,
                right: chip_x + sw,
                bottom: top_row_y + 18.0,
            };
            let cb = self.dc.CreateSolidColorBrush(
                &with_alpha(accent, if pal.is_light { 0.13 } else { 0.19 } * op),
                None,
            )?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: cr,
                    radiusX: 8.0,
                    radiusY: 8.0,
                },
                &cb,
            );
            let sfg = if pal.is_light {
                darken(accent, 0.25)
            } else {
                lighten(accent, 0.28)
            };
            let sfg_b = self.dc.CreateSolidColorBrush(&with_alpha(sfg, op), None)?;
            self.dc.DrawTextLayout(
                pt(cr.left + 6.0, cr.top + 1.5),
                &sl,
                &sfg_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        let body_str = if n.body.is_empty() {
            if n.attribution.is_empty() {
                "收到一条新消息".to_string()
            } else {
                n.attribution.clone()
            }
        } else {
            n.body.replace("\r\n", " ").replace('\n', " ")
        };
        let body_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_body, op), None)?;
        let body_y = top_row_y + 22.0;
        let mut body_scrollable = 0.0f32;

        if expanded {
            let avail_h = (cap.bottom - body_y - 26.0).max(24.0);
            let bl = self.make_layout(&body_str, &self.fmt_reg_125_wrap, text_w, 400.0)?;
            let full_h = layout_height(&bl);
            body_scrollable = (full_h - avail_h).max(0.0);

            let clip_r = D2D_RECT_F {
                left: text_l,
                top: body_y,
                right: text_l + text_w,
                bottom: body_y + avail_h,
            };
            self.dc
                .PushAxisAlignedClip(&clip_r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            self.dc.DrawTextLayout(
                pt(text_l, body_y - inp.toast_body_scroll.clamp(0.0, body_scrollable)),
                &bl,
                &body_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            self.dc.PopAxisAlignedClip();

            let hint = if n.source_kind == NotificationSourceKind::IPhone {
                "点击打开手机连接 · 滚轮翻阅 · 双击收起"
            } else {
                "点击展开 Agent 面板 · 滚轮翻阅 · 双击收起"
            };
            let hl = self.make_layout(hint, &self.fmt_reg_100, text_w, 16.0)?;
            self.dc.DrawTextLayout(
                pt(text_l, cap.bottom - 20.0),
                &hl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        } else {
            let bl = self.make_layout(&body_str, &self.fmt_reg_125_nowrap, text_w, 20.0)?;
            self.dc.DrawTextLayout(
                pt(text_l, body_y),
                &bl,
                &body_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        let bar_w = 56.0;
        let bar_x = (cap.left + cap.right) * 0.5 - bar_w * 0.5;
        let bar_y = cap.bottom - 7.0;
        let bar_alpha = if expanded { 0.25 } else { 0.85 } * op;
        let tr_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.track_bg, pal.track_bg.a * bar_alpha), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bar_x,
                    top: bar_y,
                    right: bar_x + bar_w,
                    bottom: bar_y + 2.4,
                },
                radiusX: 1.2,
                radiusY: 1.2,
            },
            &tr_b,
        );
        let fill_w = (bar_w * inp.progress_frac.clamp(0.0, 1.0)).max(2.4);
        let fl_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(accent, 0.65 * bar_alpha), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bar_x,
                    top: bar_y,
                    right: bar_x + fill_w,
                    bottom: bar_y + 2.4,
                },
                radiusX: 1.2,
                radiusY: 1.2,
            },
            &fl_b,
        );

        Ok(body_scrollable)
    }

    unsafe fn draw_dashboard(
        &self,
        cap: &D2D_RECT_F,
        inp: &RenderInput<'_>,
        pal: &Palette,
        op: f32,
        hits: &mut Vec<HitZone>,
    ) -> windows::core::Result<(f32, f32)> {
        let pad = 15.0;
        let inner_l = cap.left + pad;
        let inner_r = cap.right - pad;
        let top_y = cap.top + 13.0;
        let on_agents = inp.tab == DashboardTab::Agents;

        let tab_h = 28.0;
        let tab1_w = 78.0;
        let tab2_w = 70.0;
        let sw_rect = D2D_RECT_F {
            left: inner_l,
            top: top_y,
            right: inner_l + tab1_w + tab2_w + 6.0,
            bottom: top_y + tab_h,
        };
        let sw_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.tab_bg, pal.tab_bg.a * op), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: sw_rect,
                radiusX: 12.0,
                radiusY: 12.0,
            },
            &sw_b,
        );

        let r_tab1 = D2D_RECT_F {
            left: sw_rect.left + 2.5,
            top: sw_rect.top + 2.5,
            right: sw_rect.left + 2.5 + tab1_w,
            bottom: sw_rect.bottom - 2.5,
        };
        let r_tab2 = D2D_RECT_F {
            left: r_tab1.right + 1.0,
            top: sw_rect.top + 2.5,
            right: sw_rect.right - 2.5,
            bottom: sw_rect.bottom - 2.5,
        };
        // Liquid spring-animated segmented tab pill
        let t_slide = inp.tab_slide.clamp(0.0, 1.0);
        let active_pill = D2D_RECT_F {
            left: r_tab1.left + (r_tab2.left - r_tab1.left) * t_slide,
            top: r_tab1.top,
            right: r_tab1.right + (r_tab2.right - r_tab1.right) * t_slide,
            bottom: r_tab1.bottom,
        };
        let act_tab_b = self.dc.CreateSolidColorBrush(
            &with_alpha(pal.tab_active_bg, pal.tab_active_bg.a * op),
            None,
        )?;
        let active_rr = D2D1_ROUNDED_RECT {
            rect: active_pill,
            radiusX: 9.5,
            radiusY: 9.5,
        };
        self.dc.FillRoundedRectangle(&active_rr, &act_tab_b);
        let tab_rim_b = self.dc.CreateSolidColorBrush(
            &with_alpha(pal.rim_top, pal.rim_top.a * 0.45 * op),
            None,
        )?;
        self.dc.DrawRoundedRectangle(&active_rr, &tab_rim_b, 0.7, None);

        let prim_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;

        let tab1_hov = inp.hovered_hit == Some(&HitAction::TabAgents);
        let tab2_hov = inp.hovered_hit == Some(&HitAction::TabMessages);
        let l1 = self.make_layout("Agent 监控", &self.fmt_center_115, tab1_w, 20.0)?;
        self.dc.DrawTextLayout(
            pt(r_tab1.left, r_tab1.top + 3.5),
            &l1,
            if on_agents || tab1_hov { &prim_b } else { &muted_b },
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        let l2 = self.make_layout("最近消息", &self.fmt_center_115, tab2_w, 20.0)?;
        self.dc.DrawTextLayout(
            pt(r_tab2.left, r_tab2.top + 3.5),
            &l2,
            if !on_agents || tab2_hov { &prim_b } else { &muted_b },
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        hits.push(HitZone {
            rect: r_tab1,
            action: HitAction::TabAgents,
        });
        hits.push(HitZone {
            rect: r_tab2,
            action: HitAction::TabMessages,
        });

        // 4 ultra-clean 26x26 minimalist vector icon buttons with real hover & press micro-feedback
        let icon_sz = 26.0f32;
        let icon_gap = 5.0f32;
        let btn_top = top_y + (tab_h - icon_sz) * 0.5;

        let mut icon_actions: Vec<HitAction> = Vec::with_capacity(4);
        icon_actions.push(HitAction::ToggleLayoutMode);
        if on_agents {
            icon_actions.push(HitAction::OpenItemToggles);
        }
        icon_actions.push(if on_agents {
            HitAction::RefreshAgents
        } else {
            HitAction::SendDemo
        });
        icon_actions.push(HitAction::CloseDashboard);

        let total_btns_w =
            (icon_actions.len() as f32) * icon_sz + ((icon_actions.len().saturating_sub(1)) as f32) * icon_gap;
        let mut bx = inner_r - total_btns_w;

        for action in icon_actions {
            let rect = D2D_RECT_F {
                left: bx,
                top: btn_top,
                right: bx + icon_sz,
                bottom: btn_top + icon_sz,
            };
            let is_hov = inp.hovered_hit == Some(&action);
            let is_prs = inp.pressed_hit == Some(&action);
            let bg_mult = if is_prs {
                1.85
            } else if is_hov {
                1.55
            } else {
                0.85
            };
            let bg_col = with_alpha(pal.pill_bg, (pal.pill_bg.a * bg_mult).min(0.45) * op);
            let bg_b = self.dc.CreateSolidColorBrush(&bg_col, None)?;
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: 9.0,
                radiusY: 9.0,
            };
            self.dc.FillRoundedRectangle(&rr, &bg_b);
            if is_hov || is_prs {
                let bd_b = self.dc.CreateSolidColorBrush(
                    &with_alpha(pal.rim_top, pal.rim_top.a * 0.48 * op),
                    None,
                )?;
                self.dc.DrawRoundedRectangle(&rr, &bd_b, 0.75, None);
            }

            let fg_col = if is_hov || is_prs {
                with_alpha(pal.text_primary, op)
            } else {
                with_alpha(pal.text_body, op * 0.88)
            };
            let cx = (rect.left + rect.right) * 0.5;
            let cy = (rect.top + rect.bottom) * 0.5;
            match action {
                HitAction::ToggleLayoutMode => {
                    self.draw_icon_layout(cx, cy, inp.layout == LayoutMode::VerticalDock, fg_col)?;
                }
                HitAction::OpenItemToggles => {
                    self.draw_icon_sliders(cx, cy, fg_col)?;
                }
                HitAction::RefreshAgents => {
                    self.draw_icon_refresh(cx, cy, fg_col)?;
                }
                HitAction::SendDemo => {
                    self.draw_icon_spark(cx, cy, fg_col)?;
                }
                HitAction::CloseDashboard => {
                    self.draw_icon_collapse(cx, cy, inp.layout, inp.dock_on_left, fg_col)?;
                }
                _ => {}
            }
            hits.push(HitZone { rect, action });
            bx += icon_sz + icon_gap;
        }

        let mut list_top = top_y + tab_h + 9.0;

        if on_agents {
            let run_cnt = inp
                .agents
                .iter()
                .filter(|a| a.state == AgentRunState::Running)
                .count();
            let on_cnt = inp
                .agents
                .iter()
                .filter(|a| {
                    a.is_process_running
                        || a.state == AgentRunState::Running
                        || a.state == AgentRunState::Completed
                })
                .count();
            let today_sum: i64 = inp.agents.iter().map(|a| a.today_total_tokens).sum();
            let sum_str = if inp.agents.is_empty() {
                "已隐藏全部 Agent 条目 · 点右上角筛选图标重新开启".to_string()
            } else {
                format!(
                    "运行中 {}  ·  在线 {}/{}  ·  今日累计 {} tokens",
                    run_cnt,
                    on_cnt,
                    inp.agents.len(),
                    AgentSnapshot::format_tokens(today_sum)
                )
            };
            let sr = D2D_RECT_F {
                left: inner_l,
                top: list_top,
                right: inner_r,
                bottom: list_top + 25.0,
            };
            let sb = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.card_bg, pal.card_bg.a * 0.85 * op), None)?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: sr,
                    radiusX: 10.5,
                    radiusY: 10.5,
                },
                &sb,
            );
            let sl = self.make_layout(&sum_str, &self.fmt_num_reg_100, sr.right - sr.left - 20.0, 17.0)?;
            self.dc.DrawTextLayout(
                pt(sr.left + 11.0, sr.top + 5.0),
                &sl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            list_top = sr.bottom + 6.0;

            // Optional native NVML RTX GPU telemetry strip (0.00% overhead!)
            if inp.show_gpu && inp.gpu.available {
                let gr = D2D_RECT_F {
                    left: inner_l,
                    top: list_top,
                    right: inner_r,
                    bottom: list_top + 28.0,
                };
                self.draw_gpu_strip(&gr, inp.gpu, pal, op)?;
                list_top = gr.bottom + 7.0;
            } else {
                list_top += 2.0;
            }
        }

        let list_bottom = (cap.bottom - 14.0).max(list_top + 40.0);
        let viewport_h = list_bottom - list_top;
        let content_r = inner_r - 7.0;
        let content_w = (content_r - inner_l).max(100.0);

        let clip_rect = D2D_RECT_F {
            left: inner_l - 1.0,
            top: list_top,
            right: content_r + 1.0,
            bottom: list_bottom,
        };
        self.dc
            .PushAxisAlignedClip(&clip_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);

        let mut cursor_y = list_top - inp.dash_scroll;
        let content_start_y = cursor_y;
        let mut cards_h = 0.0f32;

        if on_agents {
            // Apple Music-style Mini Player Card at top of Dashboard whenever media session is active!
            if inp.show_media && inp.media.active {
                let mh = self.draw_media_card(
                    inner_l,
                    cursor_y,
                    content_w,
                    inp,
                    &clip_rect,
                    pal,
                    op,
                    hits,
                )?;
                cursor_y += mh + 7.0;
            }

            if inp.agents.is_empty() {
                if !(inp.show_media && inp.media.active) {
                    let empty = self.make_layout(
                        "所有 Agent 监控条目已关闭 · 点右上角筛选图标可自由勾选",
                        &self.fmt_reg_110,
                        content_w,
                        22.0,
                    )?;
                    let ew = layout_width(&empty);
                    self.dc.DrawTextLayout(
                        pt(inner_l + (content_w - ew) * 0.5, cursor_y + 18.0),
                        &empty,
                        &muted_b,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );
                    cursor_y += 56.0;
                }
                cards_h = cursor_y - content_start_y;
            } else {
                for a in inp.agents.iter() {
                    let h = self.draw_agent_card(
                        inner_l,
                        cursor_y,
                        content_w,
                        a,
                        inp,
                        &clip_rect,
                        pal,
                        op,
                        hits,
                    )?;
                    cursor_y += h + 7.0;
                }
                cards_h = cursor_y - content_start_y;
            }

            let recent: Vec<&IslandNotification> = if inp.show_recent_stream {
                inp.history.iter().take(8).collect()
            } else {
                Vec::new()
            };
            if !recent.is_empty() {
                cursor_y += 4.0;
                let hdr = self.make_layout(
                    "近期提醒流（滚轮可翻阅）",
                    &self.fmt_reg_105,
                    content_w,
                    16.0,
                )?;
                self.dc.DrawTextLayout(
                    pt(inner_l + 4.0, cursor_y),
                    &hdr,
                    &muted_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                cursor_y += 20.0;

                let card_b = self
                    .dc
                    .CreateSolidColorBrush(&with_alpha(pal.card_bg, pal.card_bg.a * 0.75 * op), None)?;
                let body_b = self
                    .dc
                    .CreateSolidColorBrush(&with_alpha(pal.text_body, op), None)?;

                for ev in recent {
                    let row_h = 30.0;
                    let rr = D2D_RECT_F {
                        left: inner_l,
                        top: cursor_y,
                        right: content_r,
                        bottom: cursor_y + row_h,
                    };
                    if rr.bottom >= list_top && rr.top <= list_bottom {
                        self.dc.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT {
                                rect: rr,
                                radiusX: 11.0,
                                radiusY: 11.0,
                            },
                            &card_b,
                        );
                        let tm = format_relative_time(ev.arrival_local);
                        let tml = self.make_layout(&tm, &self.fmt_reg_100, 60.0, 16.0)?;
                        let tmw = layout_width(&tml);
                        let line = if ev.body.is_empty() {
                            if ev.title.is_empty() {
                                ev.app_name.clone()
                            } else {
                                ev.title.clone()
                            }
                        } else {
                            format!(
                                "{} · {}",
                                if ev.title.is_empty() {
                                    &ev.app_name
                                } else {
                                    &ev.title
                                },
                                ev.body.replace("\r\n", " ").replace('\n', " ")
                            )
                        };
                        let ll = self.make_layout(
                            &line,
                            &self.fmt_reg_110,
                            (content_w - tmw - 28.0).max(60.0),
                            18.0,
                        )?;
                        self.dc.DrawTextLayout(
                            pt(rr.left + 10.0, rr.top + 7.5),
                            &ll,
                            &body_b,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                        self.dc.DrawTextLayout(
                            pt(rr.right - tmw - 10.0, rr.top + 8.0),
                            &tml,
                            &muted_b,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                    cursor_y += row_h + 5.0;
                }
            }
        } else {
            let items: Vec<&IslandNotification> = inp.history.iter().take(30).collect();
            if items.is_empty() {
                let empty = self.make_layout(
                    "暂无新消息 · iPhone 或 Agent 完成提醒会自动弹出",
                    &self.fmt_reg_110,
                    content_w,
                    22.0,
                )?;
                let ew = layout_width(&empty);
                self.dc.DrawTextLayout(
                    pt(inner_l + (content_w - ew) * 0.5, cursor_y + 18.0),
                    &empty,
                    &muted_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                cursor_y += 58.0;
            } else {
                for (i, n) in items.iter().enumerate() {
                    let row_h = 52.0;
                    let rr = D2D_RECT_F {
                        left: inner_l,
                        top: cursor_y,
                        right: content_r,
                        bottom: cursor_y + row_h,
                    };
                    if rr.bottom >= list_top && rr.top <= list_bottom {
                        let is_hov = inp.hovered_hit == Some(&HitAction::OpenMessage(i));
                        self.draw_message_row(&rr, n, is_hov, pal, op)?;
                        let vis_rect = D2D_RECT_F {
                            left: rr.left,
                            top: rr.top.max(list_top),
                            right: rr.right,
                            bottom: rr.bottom.min(list_bottom),
                        };
                        if vis_rect.bottom > vis_rect.top + 4.0 {
                            hits.push(HitZone {
                                rect: vis_rect,
                                action: HitAction::OpenMessage(i),
                            });
                        }
                    }
                    cursor_y += row_h + 6.0;
                }
            }
        }

        self.dc.PopAxisAlignedClip();

        let total_extent = (cursor_y - content_start_y).max(0.0);
        let scrollable = (total_extent - viewport_h).max(0.0);

        if scrollable > 1.0 && viewport_h > 20.0 {
            let track_h = viewport_h - 4.0;
            let thumb_h = (track_h * (viewport_h / total_extent)).clamp(24.0, track_h);
            let ratio = (inp.dash_scroll / scrollable).clamp(0.0, 1.0);
            let thumb_y = list_top + 2.0 + ratio * (track_h - thumb_h);
            let thumb_b = self.dc.CreateSolidColorBrush(
                &with_alpha(pal.thumb_color, pal.thumb_color.a * inp.scroll_thumb_alpha * op),
                None,
            )?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: inner_r - 3.2,
                        top: thumb_y,
                        right: inner_r,
                        bottom: thumb_y + thumb_h,
                    },
                    radiusX: 1.6,
                    radiusY: 1.6,
                },
                &thumb_b,
            );
        }

        let desired_h = if on_agents {
            let header_plus_summary = (list_top - cap.top) + 14.0;
            let body_target = if inp.agents.is_empty() && inp.show_recent_stream {
                total_extent.min(260.0)
            } else {
                cards_h
            };
            (header_plus_summary + body_target - 3.0).clamp(154.0, 690.0)
        } else {
            let header_h = (list_top - cap.top) + 14.0;
            (header_h + total_extent).clamp(240.0, 560.0)
        };

        Ok((desired_h, scrollable))
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_agent_card(
        &self,
        x: f32,
        y: f32,
        w: f32,
        a: &AgentSnapshot,
        inp: &RenderInput<'_>,
        clip_rect: &D2D_RECT_F,
        pal: &Palette,
        op: f32,
        hits: &mut Vec<HitZone>,
    ) -> windows::core::Result<f32> {
        let show_grok_subbots = inp.show_grok_subbots;
        let has_ctx = a.context_percent >= 0.0;
        let has_quota = a.primary_quota.is_some() || a.secondary_quota.is_some();
        let is_grok = a.kind == AgentKind::GrokBot;

        // Auto-compact offline agents (that have no active quota bars) into a sleek 44px 1-row card
        // so active agents get maximum visual breathing room!
        if a.state == AgentRunState::Offline && !has_quota && !is_grok {
            let h = 44.0f32;
            let rect = D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            };
            let bg_b = self.dc.CreateSolidColorBrush(
                &with_alpha(pal.card_bg, pal.card_bg.a * 0.72 * op),
                None,
            )?;
            let bd_b = self.dc.CreateSolidColorBrush(
                &with_alpha(pal.card_border, pal.card_border.a * 0.75 * op),
                None,
            )?;
            let rr = D2D1_ROUNDED_RECT {
                rect,
                radiusX: 14.0,
                radiusY: 14.0,
            };
            self.dc.FillRoundedRectangle(&rr, &bg_b);
            self.dc.DrawRoundedRectangle(&rr, &bd_b, 0.75, None);

            let pad_x = 11.0;
            let cy = y + h * 0.5;
            let accent = hex_color(&a.accent_hex, 1.0);
            let dim_op = op * 0.62;
            let bx = x + pad_x + 12.0;
            let bgrad = self.make_vgrad(
                cy - 12.0,
                cy + 12.0,
                with_alpha(lighten(accent, 0.10), dim_op),
                with_alpha(darken(accent, 0.18), dim_op),
            )?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(bx, cy),
                    radiusX: 12.0,
                    radiusY: 12.0,
                },
                &bgrad,
            );
            let mono = match a.kind {
                AgentKind::Antigravity => "A",
                AgentKind::Codex => "Cx",
                AgentKind::ClaudeCode => "Cl",
                AgentKind::GrokBot => "G",
            };
            let ml = self.make_layout(mono, &self.fmt_center_105, 24.0, 16.0)?;
            let wb = self.dc.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: dim_op,
                },
                None,
            )?;
            self.dc.DrawTextLayout(
                pt(bx - 12.0, cy - 7.0),
                &ml,
                &wb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );

            // Right side: compact "离线" pill + optional compact context badge
            let mut right_x = x + w - pad_x;
            let st_col = state_color(AgentRunState::Offline);
            let stl = self.make_layout("离线", &self.fmt_bold_105, 44.0, 16.0)?;
            let stw = layout_width(&stl) + 12.0;
            let st_r = D2D_RECT_F {
                left: right_x - stw,
                top: cy - 9.5,
                right: right_x,
                bottom: cy + 9.5,
            };
            let st_bg = self.dc.CreateSolidColorBrush(
                &with_alpha(st_col, if pal.is_light { 0.11 } else { 0.16 } * op),
                None,
            )?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: st_r,
                    radiusX: 9.0,
                    radiusY: 9.0,
                },
                &st_bg,
            );
            let muted_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.text_muted, op * 0.9), None)?;
            self.dc.DrawTextLayout(
                pt(st_r.left + 6.0, st_r.top + 2.5),
                &stl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            right_x = st_r.left - 6.0;

            if has_ctx {
                let ctx_txt = format!("Ctx {:.0}%", a.context_percent);
                let cl = self.make_layout(&ctx_txt, &self.fmt_num_bold_105, 68.0, 16.0)?;
                let cw = layout_width(&cl) + 12.0;
                let cr = D2D_RECT_F {
                    left: right_x - cw,
                    top: cy - 9.5,
                    right: right_x,
                    bottom: cy + 9.5,
                };
                let ccol = usage_color(a.context_percent);
                let cbg = self.dc.CreateSolidColorBrush(
                    &with_alpha(ccol, if pal.is_light { 0.10 } else { 0.14 } * op),
                    None,
                )?;
                self.dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: cr,
                        radiusX: 9.0,
                        radiusY: 9.0,
                    },
                    &cbg,
                );
                let cfg = if pal.is_light {
                    darken(ccol, 0.20)
                } else {
                    lighten(ccol, 0.22)
                };
                let cfg_b = self
                    .dc
                    .CreateSolidColorBrush(&with_alpha(cfg, op * 0.82), None)?;
                self.dc.DrawTextLayout(
                    pt(cr.left + 6.0, cr.top + 2.5),
                    &cl,
                    &cfg_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
                right_x = cr.left - 8.0;
            }

            let tx = x + pad_x + 32.0;
            let max_tw = (right_x - tx).max(60.0);
            let name_l = self.make_layout(&a.display_name, &self.fmt_bold_128, max_tw, 18.0)?;
            let nw = layout_width(&name_l).min(max_tw);
            let prim_dim = self
                .dc
                .CreateSolidColorBrush(&with_alpha(pal.text_primary, op * 0.78), None)?;
            self.dc.DrawTextLayout(
                pt(tx, cy - 8.5),
                &name_l,
                &prim_dim,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );

            let mut sub_parts = Vec::new();
            if !a.workspace_name.is_empty() {
                sub_parts.push(a.workspace_name.clone());
            }
            if let Some(dt) = a.last_updated_local {
                sub_parts.push(format_relative_time(dt));
            }
            if !sub_parts.is_empty() && max_tw - nw > 26.0 {
                let meta = format!(" · {}", sub_parts.join(" · "));
                let ml2 = self.make_layout(&meta, &self.fmt_num_reg_100, max_tw - nw, 16.0)?;
                self.dc.DrawTextLayout(
                    pt(tx + nw, cy - 6.5),
                    &ml2,
                    &muted_b,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                );
            }

            return Ok(h);
        }

        let has_grok_roster = is_grok && (a.total_sub_bots > 0 || !a.sub_bots.is_empty());
        let visible_sub_bots: &[SubBotInfo] = if is_grok && show_grok_subbots {
            &a.sub_bots[..a.sub_bots.len().min(6)]
        } else {
            &[]
        };

        let mut h = 52.0f32;
        if has_ctx {
            h += 25.0;
        }
        if has_quota {
            h += 26.0;
        } else if is_grok && !has_grok_roster {
            h += 19.0;
        }
        if has_grok_roster {
            h += 22.0; // Sub-bot header strip with quick expand/collapse toggle
            if !visible_sub_bots.is_empty() {
                h += (visible_sub_bots.len() as f32) * 25.0 + 4.0;
            }
        }

        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let bg_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.card_bg, pal.card_bg.a * op), None)?;
        let bd_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.card_border, pal.card_border.a * op), None)?;
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 16.0,
            radiusY: 16.0,
        };
        self.dc.FillRoundedRectangle(&rr, &bg_b);
        self.dc.DrawRoundedRectangle(&rr, &bd_b, 0.8, None);

        let accent = hex_color(&a.accent_hex, 1.0);
        let pad_x = 11.0;
        let pad_y = 9.0;

        let bx = x + pad_x + 15.0;
        let by = y + pad_y + 16.0;
        let bgrad = self.make_vgrad(
            by - 15.0,
            by + 15.0,
            with_alpha(lighten(accent, 0.14), op),
            with_alpha(darken(accent, 0.18), op),
        )?;
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(bx, by),
                radiusX: 15.0,
                radiusY: 15.0,
            },
            &bgrad,
        );
        let mono = match a.kind {
            AgentKind::Antigravity => "A",
            AgentKind::Codex => "Cx",
            AgentKind::ClaudeCode => "Cl",
            AgentKind::GrokBot => "G",
        };
        let ml = self.make_layout(mono, &self.fmt_center_115, 30.0, 20.0)?;
        let wb = self
            .dc
            .CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: op }, None)?;
        self.dc.DrawTextLayout(
            pt(bx - 15.0, by - 8.0),
            &ml,
            &wb,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let st_col = state_color(a.state);
        let ring_b = self.dc.CreateSolidColorBrush(
            &if pal.is_light {
                hex_color("#F5F6FA", op)
            } else {
                hex_color("#14151B", op)
            },
            None,
        )?;
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(bx + 11.0, by + 11.0),
                radiusX: 5.2,
                radiusY: 5.2,
            },
            &ring_b,
        );
        let st_dot_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(st_col, op), None)?;
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(bx + 11.0, by + 11.0),
                radiusX: 3.8,
                radiusY: 3.8,
            },
            &st_dot_b,
        );

        let st_txt = state_label(a.state);
        let stl = self.make_layout(st_txt, &self.fmt_bold_105, 60.0, 18.0)?;
        let stw = layout_width(&stl) + 14.0;
        let st_rect = D2D_RECT_F {
            left: x + w - pad_x - stw,
            top: by - 10.0,
            right: x + w - pad_x,
            bottom: by + 10.0,
        };
        let st_bg_b = self.dc.CreateSolidColorBrush(
            &with_alpha(st_col, if pal.is_light { 0.13 } else { 0.19 } * op),
            None,
        )?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: st_rect,
                radiusX: 9.5,
                radiusY: 9.5,
            },
            &st_bg_b,
        );
        let st_fg = if pal.is_light {
            darken(st_col, 0.25)
        } else {
            lighten(st_col, 0.25)
        };
        let st_fg_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(st_fg, op), None)?;
        self.dc.DrawTextLayout(
            pt(st_rect.left + 7.0, st_rect.top + 3.0),
            &stl,
            &st_fg_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let tx = x + pad_x + 39.0;
        let max_tw = (st_rect.left - tx - 8.0).max(80.0);

        let name_l = self.make_layout(&a.display_name, &self.fmt_bold_128, 120.0, 18.0)?;
        let name_w = layout_width(&name_l);
        let prim_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
        self.dc.DrawTextLayout(
            pt(tx, y + pad_y),
            &name_l,
            &prim_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let mut meta_parts = Vec::new();
        if !a.workspace_name.is_empty() {
            meta_parts.push(a.workspace_name.as_str());
        }
        if !a.model_name.is_empty() && !a.model_name.eq_ignore_ascii_case(&a.display_name) {
            meta_parts.push(a.model_name.as_str());
        }
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;
        if !meta_parts.is_empty() {
            let meta_str = format!(" · {}", meta_parts.join(" · "));
            let rem_w = (max_tw - name_w).max(20.0);
            let ml2 = self.make_layout(&meta_str, &self.fmt_reg_105, rem_w, 16.0)?;
            self.dc.DrawTextLayout(
                pt(tx + name_w, y + pad_y + 2.0),
                &ml2,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        let act_str = {
            let base = if a.activity_text.is_empty() {
                state_label(a.state).to_string()
            } else {
                a.activity_text.clone()
            };
            if let Some(dt) = a.last_updated_local {
                let rel = format_relative_time(dt);
                if a.step_count > 0 && a.kind == AgentKind::Antigravity {
                    format!("{} · 第{}步 · {}", base, a.step_count, rel)
                } else {
                    format!("{} · {}", base, rel)
                }
            } else {
                base
            }
        };
        let body_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_body, op), None)?;
        let al = self.make_layout(&act_str, &self.fmt_reg_110, max_tw, 17.0)?;
        self.dc.DrawTextLayout(
            pt(tx, y + pad_y + 19.0),
            &al,
            &body_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let mut row_y = y + 48.0;
        let inner_w = w - pad_x * 2.0;

        if has_ctx {
            let left_lbl = format!(
                "上下文 {:.0}%  ({}/{})",
                a.context_percent,
                AgentSnapshot::format_tokens(a.context_tokens),
                AgentSnapshot::format_tokens(a.context_window)
            );
            let right_lbl = format!(
                "{}{}{}",
                if a.today_total_tokens > 0 {
                    format!("今日 {}", AgentSnapshot::format_tokens(a.today_total_tokens))
                } else {
                    format!(
                        "会话 {}",
                        AgentSnapshot::format_tokens(a.session_total_tokens)
                    )
                },
                if a.cache_hit_percent >= 0.0 {
                    format!(" · 缓存 {:.0}%", a.cache_hit_percent)
                } else {
                    String::new()
                },
                if !a.extra_quota_note.is_empty() {
                    format!(" · {}", a.extra_quota_note)
                } else {
                    String::new()
                }
            );
            self.draw_progress_bar(
                x + pad_x,
                row_y,
                inner_w,
                &left_lbl,
                &right_lbl,
                a.context_percent,
                usage_color(a.context_percent),
                pal,
                op,
            )?;
            row_y += 25.0;
        }

        if has_quota {
            match (&a.primary_quota, &a.secondary_quota) {
                (Some(q1), Some(q2)) => {
                    let gap = 10.0;
                    let w1 = (inner_w - gap) * 0.50;
                    let w2 = inner_w - gap - w1;
                    let l1 = format!("{}剩余 {:.0}%", q1.label, q1.remaining_percent);
                    let r1 = q1.format_reset_countdown();
                    self.draw_progress_bar(
                        x + pad_x,
                        row_y,
                        w1,
                        &l1,
                        &r1,
                        q1.remaining_percent,
                        remaining_color(q1.remaining_percent),
                        pal,
                        op,
                    )?;
                    let l2 = format!("{}剩余 {:.0}%", q2.label, q2.remaining_percent);
                    let r2 = q2.format_reset_countdown();
                    self.draw_progress_bar(
                        x + pad_x + w1 + gap,
                        row_y,
                        w2,
                        &l2,
                        &r2,
                        q2.remaining_percent,
                        remaining_color(q2.remaining_percent),
                        pal,
                        op,
                    )?;
                }
                (Some(q1), None) => {
                    let l1 = if !a.plan_label.is_empty() {
                        format!("{} · {}剩余 {:.0}%", a.plan_label, q1.label, q1.remaining_percent)
                    } else {
                        format!("{}剩余 {:.0}%", q1.label, q1.remaining_percent)
                    };
                    let r1 = q1.format_reset_countdown();
                    self.draw_progress_bar(
                        x + pad_x,
                        row_y,
                        inner_w,
                        &l1,
                        &r1,
                        q1.remaining_percent,
                        remaining_color(q1.remaining_percent),
                        pal,
                        op,
                    )?;
                }
                (None, Some(q2)) => {
                    let l2 = format!("{}剩余 {:.0}%", q2.label, q2.remaining_percent);
                    let r2 = q2.format_reset_countdown();
                    self.draw_progress_bar(
                        x + pad_x,
                        row_y,
                        inner_w,
                        &l2,
                        &r2,
                        q2.remaining_percent,
                        remaining_color(q2.remaining_percent),
                        pal,
                        op,
                    )?;
                }
                (None, None) => {}
            }
            row_y += 26.0;
        } else if is_grok && !has_grok_roster {
            let gl = self.make_layout(
                "通知联动 · 实时监听桌面提醒",
                &self.fmt_reg_100,
                inner_w - 90.0,
                15.0,
            )?;
            self.dc.DrawTextLayout(
                pt(x + pad_x, row_y + 2.0),
                &gl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            let cnt_str = format!("今日提醒 {} 条", a.today_event_count);
            let cl = self.make_layout(&cnt_str, &self.fmt_bold_105, 95.0, 15.0)?;
            let cw = layout_width(&cl);
            let gb = self.dc.CreateSolidColorBrush(
                &if pal.is_light {
                    hex_color("#6B21A8", op)
                } else {
                    hex_color("#C084FC", op)
                },
                None,
            )?;
            self.dc.DrawTextLayout(
                pt(x + pad_x + inner_w - cw, row_y + 1.5),
                &cl,
                &gb,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        if has_grok_roster {
            // Subtle divider line above sub-bot section
            let div_b = self.dc.CreateSolidColorBrush(
                &with_alpha(pal.card_border, pal.card_border.a * 0.85 * op),
                None,
            )?;
            self.dc.DrawLine(
                pt(x + pad_x, row_y),
                pt(x + pad_x + inner_w, row_y),
                &div_b,
                0.7,
                None,
            );
            row_y += 4.0;

            let running_sub = a
                .sub_bots
                .iter()
                .filter(|b| b.state == AgentRunState::Running)
                .count();
            let waiting_sub = a
                .sub_bots
                .iter()
                .filter(|b| b.state == AgentRunState::WaitingInput)
                .count();
            let sub_hdr = if waiting_sub > 0 {
                format!(
                    "子 Bot：{} 待确认 · {} 运行中 · 共 {}",
                    waiting_sub, running_sub, a.total_sub_bots
                )
            } else if running_sub > 0 {
                format!(
                    "子 Bot：{} 运行中 · 近期活跃 {} · 共 {}",
                    running_sub, a.active_sub_bots, a.total_sub_bots
                )
            } else {
                format!(
                    "子 Bot：近期活跃 {} · 共 {} 个（按活跃排序）",
                    a.active_sub_bots, a.total_sub_bots
                )
            };

            let toggle_txt = if show_grok_subbots {
                "收起列表 ▴"
            } else {
                "展开列表 ▾"
            };
            let tgl_l = self.make_layout(toggle_txt, &self.fmt_bold_105, 86.0, 16.0)?;
            let tgl_w = layout_width(&tgl_l) + 12.0;
            let tgl_rect = D2D_RECT_F {
                left: x + pad_x + inner_w - tgl_w,
                top: row_y - 1.0,
                right: x + pad_x + inner_w,
                bottom: row_y + 16.0,
            };
            let tgl_hov = inp.hovered_hit == Some(&HitAction::ToggleGrokSubbots);
            let tgl_bg = self.dc.CreateSolidColorBrush(
                &with_alpha(
                    pal.pill_bg,
                    (pal.pill_bg.a * if tgl_hov { 1.65 } else { 0.9 }).min(0.42) * op,
                ),
                None,
            )?;
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: tgl_rect,
                    radiusX: 7.5,
                    radiusY: 7.5,
                },
                &tgl_bg,
            );
            let tgl_fg = self.dc.CreateSolidColorBrush(
                &if pal.is_light {
                    hex_color("#6B21A8", op)
                } else {
                    hex_color("#C084FC", op)
                },
                None,
            )?;
            self.dc.DrawTextLayout(
                pt(tgl_rect.left + 6.0, tgl_rect.top + 1.5),
                &tgl_l,
                &tgl_fg,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            let vis_tgl = D2D_RECT_F {
                left: tgl_rect.left.max(clip_rect.left),
                top: tgl_rect.top.max(clip_rect.top),
                right: tgl_rect.right.min(clip_rect.right),
                bottom: tgl_rect.bottom.min(clip_rect.bottom),
            };
            if vis_tgl.right > vis_tgl.left + 4.0 && vis_tgl.bottom > vis_tgl.top + 4.0 {
                hits.push(HitZone {
                    rect: vis_tgl,
                    action: HitAction::ToggleGrokSubbots,
                });
            }

            let shl = self.make_layout(
                &sub_hdr,
                &self.fmt_reg_100,
                (inner_w - tgl_w - 8.0).max(60.0),
                16.0,
            )?;
            self.dc.DrawTextLayout(
                pt(x + pad_x, row_y + 1.0),
                &shl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
            row_y += 20.0;

            if !visible_sub_bots.is_empty() {
                let row_bg_col = if pal.is_light {
                    rgba(0, 0, 0, 0.036 * op)
                } else {
                    rgba(255, 255, 255, 0.045 * op)
                };
                let row_bg_b = self.dc.CreateSolidColorBrush(&row_bg_col, None)?;

                for bot in visible_sub_bots {
                    let sub_r = D2D_RECT_F {
                        left: x + pad_x,
                        top: row_y,
                        right: x + pad_x + inner_w,
                        bottom: row_y + 22.0,
                    };
                    self.dc.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: sub_r,
                            radiusX: 7.5,
                            radiusY: 7.5,
                        },
                        &row_bg_b,
                    );

                    let dot_col = match bot.state {
                        AgentRunState::WaitingInput => hex_color("#FF9F0A", op),
                        AgentRunState::Running => hex_color("#0A84FF", op),
                        AgentRunState::Completed => hex_color("#30D158", op),
                        _ => hex_color(&bot.accent_hex, 0.85 * op),
                    };
                    let dot_b = self.dc.CreateSolidColorBrush(&dot_col, None)?;
                    self.dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: pt(sub_r.left + 9.0, sub_r.top + 11.0),
                            radiusX: 3.1,
                            radiusY: 3.1,
                        },
                        &dot_b,
                    );

                    let (tag_str, tag_col) = match bot.state {
                        AgentRunState::WaitingInput => {
                            ("等确认".to_string(), hex_color("#FF9F0A", op))
                        }
                        AgentRunState::Running => {
                            ("运行中".to_string(), hex_color("#0A84FF", op))
                        }
                        _ if bot.unread_count > 0 => (
                            format!("未读 {}", bot.unread_count),
                            if pal.is_light {
                                hex_color("#6B21A8", op)
                            } else {
                                hex_color("#C084FC", op)
                            },
                        ),
                        _ => (
                            bot.last_activity_local
                                .map(format_relative_time)
                                .unwrap_or_else(|| "待命".to_string()),
                            with_alpha(pal.text_muted, op),
                        ),
                    };
                    let tag_fmt = if matches!(
                        bot.state,
                        AgentRunState::WaitingInput | AgentRunState::Running
                    ) || bot.unread_count > 0
                    {
                        &self.fmt_bold_105
                    } else {
                        &self.fmt_reg_100
                    };
                    let tag_l = self.make_layout(&tag_str, tag_fmt, 70.0, 16.0)?;
                    let tag_w = layout_width(&tag_l);
                    let tag_b = self.dc.CreateSolidColorBrush(&tag_col, None)?;
                    self.dc.DrawTextLayout(
                        pt(sub_r.right - tag_w - 7.0, sub_r.top + 4.0),
                        &tag_l,
                        &tag_b,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );

                    let name_x = sub_r.left + 17.0;
                    let avail_w = (sub_r.right - tag_w - name_x - 14.0).max(50.0);
                    let name_max_w = (avail_w * 0.44).clamp(62.0, 128.0);
                    let bn_l = self.make_layout(&bot.name, &self.fmt_bold_105, name_max_w, 16.0)?;
                    let bn_w = layout_width(&bn_l).min(name_max_w);
                    self.dc.DrawTextLayout(
                        pt(name_x, sub_r.top + 4.0),
                        &bn_l,
                        &prim_b,
                        D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    );

                    let prev_w = avail_w - bn_w - 6.0;
                    if prev_w > 34.0 && !bot.preview.trim().is_empty() {
                        let prev_str = format!("· {}", bot.preview.trim());
                        let pl = self.make_layout(&prev_str, &self.fmt_reg_100, prev_w, 16.0)?;
                        self.dc.DrawTextLayout(
                            pt(name_x + bn_w + 5.0, sub_r.top + 4.5),
                            &pl,
                            &muted_b,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }

                    row_y += 25.0;
                }
            }
        }

        Ok(h)
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_progress_bar(
        &self,
        x: f32,
        y: f32,
        w: f32,
        left_text: &str,
        right_text: &str,
        pct: f64,
        bar_col: D2D1_COLOR_F,
        pal: &Palette,
        op: f32,
    ) -> windows::core::Result<()> {
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;
        let body_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_body, op * 0.9), None)?;

        let mut right_w = 0.0f32;
        if !right_text.is_empty() {
            let rl = self.make_layout(right_text, &self.fmt_num_reg_100, w * 0.64, 15.0)?;
            right_w = layout_width(&rl);
            self.dc.DrawTextLayout(
                pt(x + w - right_w, y),
                &rl,
                &muted_b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }

        let ll = self.make_layout(
            left_text,
            &self.fmt_num_reg_100,
            (w - right_w - 6.0).max(40.0),
            15.0,
        )?;
        self.dc
            .DrawTextLayout(pt(x, y), &ll, &body_b, D2D1_DRAW_TEXT_OPTIONS_CLIP);

        let bar_y = y + 16.0;
        let tr_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.track_bg, pal.track_bg.a * op), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: bar_y,
                    right: x + w,
                    bottom: bar_y + 4.4,
                },
                radiusX: 2.2,
                radiusY: 2.2,
            },
            &tr_b,
        );

        let fill_w = (w * (pct as f32 / 100.0).clamp(0.02, 1.0)).max(5.0);
        // Luminous horizontal gradient bar + soft specular tip glow
        let fl_grad = self.make_hgrad(
            x,
            x + fill_w,
            with_alpha(darken(bar_col, 0.14), op * 0.94),
            with_alpha(lighten(bar_col, 0.24), op),
        )?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: x,
                    top: bar_y,
                    right: x + fill_w,
                    bottom: bar_y + 4.4,
                },
                radiusX: 2.2,
                radiusY: 2.2,
            },
            &fl_grad,
        );
        if pct >= 6.0 {
            let tip_b = self
                .dc
                .CreateSolidColorBrush(&with_alpha(lighten(bar_col, 0.55), 0.72 * op), None)?;
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(x + fill_w - 2.2, bar_y + 2.2),
                    radiusX: 1.9,
                    radiusY: 1.9,
                },
                &tip_b,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_media_card(
        &self,
        x: f32,
        y: f32,
        w: f32,
        inp: &RenderInput<'_>,
        clip_rect: &D2D_RECT_F,
        pal: &Palette,
        op: f32,
        hits: &mut Vec<HitZone>,
    ) -> windows::core::Result<f32> {
        let m = inp.media;
        let h = 78.0f32;
        let rect = D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        };
        let accent = hex_color(&m.accent_hex, 1.0);
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: 16.0,
            radiusY: 16.0,
        };

        // Album-tinted horizontal frosted glass fill
        let tint_l = with_alpha(accent, if pal.is_light { 0.11 } else { 0.16 } * op);
        let tint_r = with_alpha(pal.card_bg, pal.card_bg.a * 1.05 * op);
        let bg_grad = self.make_hgrad(rect.left, rect.right, tint_l, tint_r)?;
        self.dc.FillRoundedRectangle(&rr, &bg_grad);
        let bd_b = self.dc.CreateSolidColorBrush(
            &with_alpha(accent, if pal.is_light { 0.22 } else { 0.26 } * op),
            None,
        )?;
        self.dc.DrawRoundedRectangle(&rr, &bd_b, 0.85, None);

        let pad_x = 11.0;
        let art_sz = 44.0f32;
        let art_r = D2D_RECT_F {
            left: x + pad_x,
            top: y + 10.0,
            right: x + pad_x + art_sz,
            bottom: y + 10.0 + art_sz,
        };
        // Soft ambient glow behind album cover
        let glow_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(accent, 0.22 * op), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: art_r.left - 2.0,
                    top: art_r.top - 2.0,
                    right: art_r.right + 2.0,
                    bottom: art_r.bottom + 2.0,
                },
                radiusX: 11.5,
                radiusY: 11.5,
            },
            &glow_b,
        );
        self.draw_rounded_art(&art_r, 10.0, accent, op)?;

        // Right-side interactive transport buttons: Prev (24), Play/Pause (28), Next (24)
        let ctrl_cy = y + 31.0;
        let next_r = D2D_RECT_F {
            left: x + w - pad_x - 24.0,
            top: ctrl_cy - 12.0,
            right: x + w - pad_x,
            bottom: ctrl_cy + 12.0,
        };
        let play_r = D2D_RECT_F {
            left: next_r.left - 5.0 - 28.0,
            top: ctrl_cy - 14.0,
            right: next_r.left - 5.0,
            bottom: ctrl_cy + 14.0,
        };
        let prev_r = D2D_RECT_F {
            left: play_r.left - 5.0 - 24.0,
            top: ctrl_cy - 12.0,
            right: play_r.left - 5.0,
            bottom: ctrl_cy + 12.0,
        };

        for (br, action, is_primary) in [
            (prev_r, HitAction::MediaPrev, false),
            (play_r, HitAction::MediaPlayPause, true),
            (next_r, HitAction::MediaNext, false),
        ] {
            let is_hov = inp.hovered_hit == Some(&action);
            let is_prs = inp.pressed_hit == Some(&action);
            let cx = (br.left + br.right) * 0.5;
            let cy = (br.top + br.bottom) * 0.5;
            let rad = (br.right - br.left) * 0.5;

            if is_primary {
                let c_top = if is_hov || is_prs {
                    lighten(accent, 0.26)
                } else {
                    lighten(accent, 0.12)
                };
                let c_bot = darken(accent, 0.14);
                let pb = self.make_vgrad(
                    br.top,
                    br.bottom,
                    with_alpha(c_top, op),
                    with_alpha(c_bot, op),
                )?;
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(cx, cy),
                        radiusX: rad,
                        radiusY: rad,
                    },
                    &pb,
                );
                let fg = D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: op,
                };
                self.draw_icon_play_pause(cx, cy, m.is_playing, fg)?;
            } else {
                let bg_a = if is_prs {
                    0.26
                } else if is_hov {
                    0.18
                } else {
                    0.07
                };
                let bg_b = self
                    .dc
                    .CreateSolidColorBrush(&with_alpha(pal.text_primary, bg_a * op), None)?;
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(cx, cy),
                        radiusX: rad,
                        radiusY: rad,
                    },
                    &bg_b,
                );
                let fg = with_alpha(
                    pal.text_primary,
                    if is_hov || is_prs { op } else { op * 0.85 },
                );
                self.draw_icon_skip(cx, cy, action == HitAction::MediaNext, fg)?;
            }

            let vis = D2D_RECT_F {
                left: br.left.max(clip_rect.left),
                top: br.top.max(clip_rect.top),
                right: br.right.min(clip_rect.right),
                bottom: br.bottom.min(clip_rect.bottom),
            };
            if vis.right > vis.left + 4.0 && vis.bottom > vis.top + 4.0 {
                hits.push(HitZone { rect: vis, action });
            }
        }

        // Track title + artist + source chip + live equalizer
        let tx = art_r.right + 11.0;
        let max_tw = (prev_r.left - tx - 8.0).max(70.0);
        let prim_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;

        let title_l = self.make_layout(&m.title, &self.fmt_bold_128, max_tw, 19.0)?;
        self.dc.DrawTextLayout(
            pt(tx, y + 12.0),
            &title_l,
            &prim_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let mut sub_x = tx;
        if m.is_playing {
            self.draw_equalizer_bars(sub_x, y + 40.0, 15.0, 10.0, inp.eq_phase, accent, op)?;
            sub_x += 20.0;
        }
        let sub_str = match (m.artist.is_empty(), m.source_app.is_empty()) {
            (false, false) => format!("{} · {}", m.artist, m.source_app),
            (false, true) => m.artist.clone(),
            (true, false) => m.source_app.clone(),
            (true, true) => if m.is_playing { "正在播放" } else { "已暂停" }.to_string(),
        };
        let sub_l = self.make_layout(&sub_str, &self.fmt_reg_110, (prev_r.left - sub_x - 8.0).max(40.0), 17.0)?;
        self.dc.DrawTextLayout(
            pt(sub_x, y + 32.0),
            &sub_l,
            &muted_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        // Bottom live playback progress bar + mm:ss timestamps
        let bar_y = y + 61.5;
        let pos_s = format_mmss(m.position_secs);
        let dur_s = if m.duration_secs > 1.0 {
            format_mmss(m.duration_secs)
        } else {
            "LIVE".to_string()
        };
        let pl = self.make_layout(&pos_s, &self.fmt_num_reg_100, 36.0, 14.0)?;
        let dl = self.make_layout(&dur_s, &self.fmt_num_reg_100, 36.0, 14.0)?;
        let pw = layout_width(&pl);
        let dw = layout_width(&dl);
        self.dc.DrawTextLayout(
            pt(x + pad_x, bar_y - 5.5),
            &pl,
            &muted_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        self.dc.DrawTextLayout(
            pt(x + w - pad_x - dw, bar_y - 5.5),
            &dl,
            &muted_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let track_l = x + pad_x + pw + 7.0;
        let track_r = x + w - pad_x - dw - 7.0;
        let track_w = (track_r - track_l).max(30.0);
        let tr_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.track_bg, pal.track_bg.a * op), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: track_l,
                    top: bar_y,
                    right: track_r,
                    bottom: bar_y + 3.4,
                },
                radiusX: 1.7,
                radiusY: 1.7,
            },
            &tr_b,
        );
        let frac = if m.duration_secs > 1.0 {
            (m.position_secs / m.duration_secs).clamp(0.02, 1.0) as f32
        } else if m.is_playing {
            1.0
        } else {
            0.05
        };
        let fill_w = (track_w * frac).max(4.0);
        let fl_g = self.make_hgrad(
            track_l,
            track_l + fill_w,
            with_alpha(accent, op * 0.9),
            with_alpha(lighten(accent, 0.32), op),
        )?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: track_l,
                    top: bar_y,
                    right: track_l + fill_w,
                    bottom: bar_y + 3.4,
                },
                radiusX: 1.7,
                radiusY: 1.7,
            },
            &fl_g,
        );

        Ok(h)
    }

    unsafe fn draw_gpu_strip(
        &self,
        r: &D2D_RECT_F,
        gpu: &GpuSnapshot,
        pal: &Palette,
        op: f32,
    ) -> windows::core::Result<()> {
        let bg_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.card_bg, pal.card_bg.a * 0.9 * op), None)?;
        let bd_b = self.dc.CreateSolidColorBrush(
            &with_alpha(pal.card_border, pal.card_border.a * 0.85 * op),
            None,
        )?;
        let rr = D2D1_ROUNDED_RECT {
            rect: *r,
            radiusX: 10.5,
            radiusY: 10.5,
        };
        self.dc.FillRoundedRectangle(&rr, &bg_b);
        self.dc.DrawRoundedRectangle(&rr, &bd_b, 0.7, None);

        let cy = (r.top + r.bottom) * 0.5;
        let vram_pct = if gpu.mem_total_mb > 0 {
            (gpu.mem_used_mb as f64 * 100.0 / gpu.mem_total_mb as f64).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let util_col = usage_color(gpu.gpu_util as f64);
        let vram_col = usage_color(vram_pct);

        // Glowing emerald/NVIDIA indicator dot
        let dot_col = if gpu.gpu_util >= 75 {
            util_col
        } else {
            hex_color("#76B900", 1.0)
        };
        let dot_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(dot_col, op), None)?;
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(r.left + 12.0, cy),
                radiusX: 3.3,
                radiusY: 3.3,
            },
            &dot_b,
        );

        let prim_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op * 0.95), None)?;
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;
        let body_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_body, op * 0.92), None)?;

        let name_l = self.make_layout(&gpu.name, &self.fmt_num_bold_105, 86.0, 16.0)?;
        let nw = layout_width(&name_l);
        self.dc.DrawTextLayout(
            pt(r.left + 20.0, cy - 7.0),
            &name_l,
            &prim_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let stats_s = if gpu.power_w > 0.5 {
            format!("GPU {}% · {}°C · {:.0}W", gpu.gpu_util, gpu.temp_c, gpu.power_w)
        } else {
            format!("GPU {}% · {}°C", gpu.gpu_util, gpu.temp_c)
        };
        let stats_l = self.make_layout(&stats_s, &self.fmt_num_reg_100, 140.0, 16.0)?;
        self.dc.DrawTextLayout(
            pt(r.left + 26.0 + nw, cy - 6.8),
            &stats_l,
            &body_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        // Right-aligned VRAM text + micro bar
        let bar_w = 50.0f32;
        let bar_r = r.right - 10.0;
        let bar_l = bar_r - bar_w;
        let tr_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.track_bg, pal.track_bg.a * op), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bar_l,
                    top: cy - 2.2,
                    right: bar_r,
                    bottom: cy + 2.2,
                },
                radiusX: 2.2,
                radiusY: 2.2,
            },
            &tr_b,
        );
        let fill_w = (bar_w * (vram_pct as f32 / 100.0).clamp(0.04, 1.0)).max(4.0);
        let vg = self.make_hgrad(
            bar_l,
            bar_l + fill_w,
            with_alpha(darken(vram_col, 0.1), op),
            with_alpha(lighten(vram_col, 0.22), op),
        )?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: bar_l,
                    top: cy - 2.2,
                    right: bar_l + fill_w,
                    bottom: cy + 2.2,
                },
                radiusX: 2.2,
                radiusY: 2.2,
            },
            &vg,
        );

        let vram_s = format!(
            "{:.1}/{:.0}G",
            gpu.mem_used_mb as f64 / 1024.0,
            gpu.mem_total_mb as f64 / 1024.0
        );
        let vl = self.make_layout(&vram_s, &self.fmt_num_reg_100, 66.0, 16.0)?;
        let vw = layout_width(&vl);
        self.dc.DrawTextLayout(
            pt(bar_l - vw - 7.0, cy - 6.8),
            &vl,
            &muted_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        Ok(())
    }

    unsafe fn draw_rounded_art(
        &self,
        rect: &D2D_RECT_F,
        radius: f32,
        accent: D2D1_COLOR_F,
        op: f32,
    ) -> windows::core::Result<()> {
        let rr = D2D1_ROUNDED_RECT {
            rect: *rect,
            radiusX: radius,
            radiusY: radius,
        };
        if let Some(ref bmp) = self.cached_art_bmp {
            let geom = self.factory.CreateRoundedRectangleGeometry(&rr)?;
            let geom_i: ID2D1Geometry = geom.cast()?;
            let layer = self.dc.CreateLayer(None)?;
            let mut lp = D2D1_LAYER_PARAMETERS1 {
                contentBounds: *rect,
                geometricMask: ManuallyDrop::new(Some(geom_i)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: op,
                opacityBrush: ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            self.dc.PushLayer(&lp, &layer);
            self.dc.DrawBitmap(
                bmp,
                Some(rect),
                1.0,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
            self.dc.PopLayer();
            ManuallyDrop::drop(&mut lp.geometricMask);
            ManuallyDrop::drop(&mut lp.opacityBrush);
        } else {
            let bg = self.make_vgrad(
                rect.top,
                rect.bottom,
                with_alpha(lighten(accent, 0.16), op),
                with_alpha(darken(accent, 0.22), op),
            )?;
            self.dc.FillRoundedRectangle(&rr, &bg);
            // Minimal music note glyph fallback
            let cx = (rect.left + rect.right) * 0.5;
            let cy = (rect.top + rect.bottom) * 0.5;
            let wb = self.dc.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: op * 0.92,
                },
                None,
            )?;
            let s = ((rect.right - rect.left) / 44.0).clamp(0.45, 1.0);
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx - 4.0 * s, cy + 5.0 * s),
                    radiusX: 3.6 * s,
                    radiusY: 2.8 * s,
                },
                &wb,
            );
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx + 5.0 * s, cy + 3.0 * s),
                    radiusX: 3.6 * s,
                    radiusY: 2.8 * s,
                },
                &wb,
            );
            self.dc.DrawLine(
                pt(cx - 0.8 * s, cy + 4.5 * s),
                pt(cx - 0.8 * s, cy - 7.0 * s),
                &wb,
                1.7 * s,
                Some(&self.round_stroke),
            );
            self.dc.DrawLine(
                pt(cx + 8.2 * s, cy + 2.5 * s),
                pt(cx + 8.2 * s, cy - 9.0 * s),
                &wb,
                1.7 * s,
                Some(&self.round_stroke),
            );
            self.dc.DrawLine(
                pt(cx - 0.8 * s, cy - 7.0 * s),
                pt(cx + 8.2 * s, cy - 9.0 * s),
                &wb,
                2.2 * s,
                Some(&self.round_stroke),
            );
        }
        let rim = self.dc.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 0.22 * op,
            },
            None,
        )?;
        self.dc.DrawRoundedRectangle(&rr, &rim, 0.8, None);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    unsafe fn draw_equalizer_bars(
        &self,
        x: f32,
        cy: f32,
        w: f32,
        max_h: f32,
        phase: f32,
        accent: D2D1_COLOR_F,
        op: f32,
    ) -> windows::core::Result<()> {
        let count = 4usize;
        let gap = 2.0f32;
        let bw = ((w - gap * (count as f32 - 1.0)) / count as f32).max(2.0);
        let col = with_alpha(lighten(accent, 0.22), op);
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        let freqs = [1.0f32, 1.45, 0.85, 1.25];
        let offsets = [0.0f32, 1.4, 2.7, 4.1];
        for i in 0..count {
            let wave = 0.28 + 0.72 * (0.5 + 0.5 * (phase * freqs[i] + offsets[i]).sin());
            let bh = (max_h * wave).max(3.0);
            let bx = x + (i as f32) * (bw + gap);
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: cy - bh * 0.5,
                        right: bx + bw,
                        bottom: cy + bh * 0.5,
                    },
                    radiusX: bw * 0.5,
                    radiusY: bw * 0.5,
                },
                &b,
            );
        }
        Ok(())
    }

    unsafe fn draw_icon_layout(
        &self,
        cx: f32,
        cy: f32,
        currently_vertical: bool,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        let r = D2D_RECT_F {
            left: cx - 6.0,
            top: cy - 5.2,
            right: cx + 6.0,
            bottom: cy + 5.2,
        };
        self.dc.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: r,
                radiusX: 2.2,
                radiusY: 2.2,
            },
            &b,
            1.25,
            None,
        );
        if currently_vertical {
            // Show horizontal top island icon (click to switch to HorizontalTop)
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 3.4,
                        top: r.top + 1.8,
                        right: cx + 3.4,
                        bottom: r.top + 3.8,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                },
                &b,
            );
        } else {
            // Show vertical side dock icon (click to switch to VerticalDock)
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: r.right - 3.8,
                        top: cy - 3.2,
                        right: r.right - 1.8,
                        bottom: cy + 3.2,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                },
                &b,
            );
        }
        Ok(())
    }

    unsafe fn draw_icon_sliders(
        &self,
        cx: f32,
        cy: f32,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        for (dy, knob_dx) in [(-3.8f32, -2.2f32), (0.0, 2.4), (3.8, -1.0)] {
            let y = cy + dy;
            self.dc.DrawLine(
                pt(cx - 5.6, y),
                pt(cx + 5.6, y),
                &b,
                1.25,
                Some(&self.round_stroke),
            );
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(cx + knob_dx, y),
                    radiusX: 1.85,
                    radiusY: 1.85,
                },
                &b,
            );
        }
        Ok(())
    }

    unsafe fn draw_icon_refresh(
        &self,
        cx: f32,
        cy: f32,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        self.draw_ring_arc(cx, cy, 4.9, 76.0, 1.35, col)?;
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        // Tiny directional arrowhead at top-left end of arc
        self.dc.DrawLine(
            pt(cx - 0.4, cy - 4.9),
            pt(cx - 3.0, cy - 6.6),
            &b,
            1.3,
            Some(&self.round_stroke),
        );
        self.dc.DrawLine(
            pt(cx - 0.4, cy - 4.9),
            pt(cx - 2.6, cy - 2.5),
            &b,
            1.3,
            Some(&self.round_stroke),
        );
        Ok(())
    }

    unsafe fn draw_icon_spark(
        &self,
        cx: f32,
        cy: f32,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        self.dc.DrawLine(
            pt(cx, cy - 5.4),
            pt(cx, cy + 5.4),
            &b,
            1.35,
            Some(&self.round_stroke),
        );
        self.dc.DrawLine(
            pt(cx - 5.4, cy),
            pt(cx + 5.4, cy),
            &b,
            1.35,
            Some(&self.round_stroke),
        );
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: 2.1,
                radiusY: 2.1,
            },
            &b,
        );
        Ok(())
    }

    unsafe fn draw_icon_collapse(
        &self,
        cx: f32,
        cy: f32,
        layout: LayoutMode,
        dock_on_left: bool,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        match layout {
            LayoutMode::HorizontalTop => {
                // Up chevron
                self.dc.DrawLine(
                    pt(cx - 4.2, cy + 1.8),
                    pt(cx, cy - 2.4),
                    &b,
                    1.5,
                    Some(&self.round_stroke),
                );
                self.dc.DrawLine(
                    pt(cx, cy - 2.4),
                    pt(cx + 4.2, cy + 1.8),
                    &b,
                    1.5,
                    Some(&self.round_stroke),
                );
            }
            LayoutMode::VerticalDock if dock_on_left => {
                // Left chevron (collapse toward left edge)
                self.dc.DrawLine(
                    pt(cx + 1.8, cy - 4.2),
                    pt(cx - 2.4, cy),
                    &b,
                    1.5,
                    Some(&self.round_stroke),
                );
                self.dc.DrawLine(
                    pt(cx - 2.4, cy),
                    pt(cx + 1.8, cy + 4.2),
                    &b,
                    1.5,
                    Some(&self.round_stroke),
                );
            }
            LayoutMode::VerticalDock => {
                // Right chevron (collapse toward right edge)
                self.dc.DrawLine(
                    pt(cx - 1.8, cy - 4.2),
                    pt(cx + 2.4, cy),
                    &b,
                    1.5,
                    Some(&self.round_stroke),
                );
                self.dc.DrawLine(
                    pt(cx + 2.4, cy),
                    pt(cx - 1.8, cy + 4.2),
                    &b,
                    1.5,
                    Some(&self.round_stroke),
                );
            }
        }
        Ok(())
    }

    unsafe fn draw_icon_play_pause(
        &self,
        cx: f32,
        cy: f32,
        is_playing: bool,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        if is_playing {
            // Crisp dual vertical pause bars
            for dx in [-2.6f32, 2.6] {
                self.dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: cx + dx - 1.4,
                            top: cy - 5.2,
                            right: cx + dx + 1.4,
                            bottom: cy + 5.2,
                        },
                        radiusX: 1.1,
                        radiusY: 1.1,
                    },
                    &b,
                );
            }
        } else {
            // Filled crisp right-pointing play triangle
            let geom = self.factory.CreatePathGeometry()?;
            let sink = geom.Open()?;
            sink.BeginFigure(pt(cx - 3.2, cy - 5.2), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(pt(cx + 5.2, cy));
            sink.AddLine(pt(cx - 3.2, cy + 5.2));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            let gi: ID2D1Geometry = geom.cast()?;
            self.dc.FillGeometry(&gi, &b, None);
        }
        Ok(())
    }

    unsafe fn draw_icon_skip(
        &self,
        cx: f32,
        cy: f32,
        is_next: bool,
        col: D2D1_COLOR_F,
    ) -> windows::core::Result<()> {
        let b = self.dc.CreateSolidColorBrush(&col, None)?;
        let geom = self.factory.CreatePathGeometry()?;
        let sink = geom.Open()?;
        if is_next {
            sink.BeginFigure(pt(cx - 4.4, cy - 4.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(pt(cx + 1.8, cy));
            sink.AddLine(pt(cx - 4.4, cy + 4.0));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            let gi: ID2D1Geometry = geom.cast()?;
            self.dc.FillGeometry(&gi, &b, None);
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx + 2.4,
                        top: cy - 4.0,
                        right: cx + 4.2,
                        bottom: cy + 4.0,
                    },
                    radiusX: 0.8,
                    radiusY: 0.8,
                },
                &b,
            );
        } else {
            sink.BeginFigure(pt(cx + 4.4, cy - 4.0), D2D1_FIGURE_BEGIN_FILLED);
            sink.AddLine(pt(cx - 1.8, cy));
            sink.AddLine(pt(cx + 4.4, cy + 4.0));
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            sink.Close()?;
            let gi: ID2D1Geometry = geom.cast()?;
            self.dc.FillGeometry(&gi, &b, None);
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx - 4.2,
                        top: cy - 4.0,
                        right: cx - 2.4,
                        bottom: cy + 4.0,
                    },
                    radiusX: 0.8,
                    radiusY: 0.8,
                },
                &b,
            );
        }
        Ok(())
    }

    unsafe fn draw_message_row(
        &self,
        rr: &D2D_RECT_F,
        n: &IslandNotification,
        is_hovered: bool,
        pal: &Palette,
        op: f32,
    ) -> windows::core::Result<()> {
        let bg_a = pal.card_bg.a * if is_hovered { 1.65 } else { 1.0 };
        let bg_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.card_bg, bg_a.min(0.28) * op), None)?;
        self.dc.FillRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: *rr,
                radiusX: 14.0,
                radiusY: 14.0,
            },
            &bg_b,
        );
        if is_hovered {
            let bd_b = self.dc.CreateSolidColorBrush(
                &with_alpha(pal.card_border, pal.card_border.a * 1.6 * op),
                None,
            )?;
            self.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: *rr,
                    radiusX: 14.0,
                    radiusY: 14.0,
                },
                &bd_b,
                0.75,
                None,
            );
        }

        let accent = hex_color(&n.accent_hex, 1.0);
        let cx = rr.left + 25.0;
        let cy = (rr.top + rr.bottom) * 0.5;
        let av_b = self.make_vgrad(
            cy - 16.0,
            cy + 16.0,
            with_alpha(lighten(accent, 0.14), op),
            with_alpha(darken(accent, 0.16), op),
        )?;
        self.dc.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: 16.0,
                radiusY: 16.0,
            },
            &av_b,
        );
        self.draw_avatar_glyph(cx, cy, &n.icon_kind, op)?;

        let right_txt = if let Some(ref otp) = n.otp_code {
            format!("复制 {}", otp)
        } else {
            format_relative_time(n.arrival_local)
        };
        let rl = self.make_layout(&right_txt, &self.fmt_bold_105, 86.0, 16.0)?;
        let rw = layout_width(&rl);
        let rb = self.dc.CreateSolidColorBrush(
            &if n.otp_code.is_some() {
                hex_color("#30D158", op)
            } else {
                with_alpha(pal.text_muted, op)
            },
            None,
        )?;
        self.dc.DrawTextLayout(
            pt(rr.right - rw - 10.0, cy - 7.0),
            &rl,
            &rb,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let tx = rr.left + 50.0;
        let max_w = (rr.right - rw - tx - 16.0).max(70.0);
        let title_str = if n.title.is_empty() {
            &n.app_name
        } else {
            &n.title
        };
        let ttl = self.make_layout(title_str, &self.fmt_bold_128, max_w * 0.62, 18.0)?;
        let tw = layout_width(&ttl).min(max_w * 0.62);
        let prim_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_primary, op), None)?;
        self.dc.DrawTextLayout(
            pt(tx, rr.top + 8.0),
            &ttl,
            &prim_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let src_str = format!("  {}", n.source_label());
        let sl = self.make_layout(&src_str, &self.fmt_reg_105, (max_w - tw).max(20.0), 16.0)?;
        let muted_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_muted, op), None)?;
        self.dc.DrawTextLayout(
            pt(tx + tw, rr.top + 10.0),
            &sl,
            &muted_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );

        let body_str = if n.body.is_empty() {
            "新消息".to_string()
        } else {
            n.body.replace("\r\n", " ").replace('\n', " ")
        };
        let bl = self.make_layout(&body_str, &self.fmt_reg_110, max_w, 17.0)?;
        let body_b = self
            .dc
            .CreateSolidColorBrush(&with_alpha(pal.text_body, op), None)?;
        self.dc.DrawTextLayout(
            pt(tx, rr.top + 27.5),
            &bl,
            &body_b,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
        Ok(())
    }

    unsafe fn draw_avatar_glyph(
        &self,
        cx: f32,
        cy: f32,
        kind: &str,
        op: f32,
    ) -> windows::core::Result<()> {
        let wb = self
            .dc
            .CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: op }, None)?;
        match kind {
            "chat" | "sms" => {
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(cx, cy - 0.8),
                        radiusX: 8.8,
                        radiusY: 7.0,
                    },
                    &wb,
                );
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(cx - 5.2, cy + 5.8),
                        radiusX: 2.3,
                        radiusY: 2.3,
                    },
                    &wb,
                );
            }
            "mail" => {
                let r = D2D_RECT_F {
                    left: cx - 8.0,
                    top: cy - 5.8,
                    right: cx + 8.0,
                    bottom: cy + 5.8,
                };
                self.dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &wb,
                    1.7,
                    None,
                );
                self.dc.DrawLine(
                    pt(r.left + 1.2, r.top + 1.5),
                    pt(cx, cy + 1.0),
                    &wb,
                    1.6,
                    None,
                );
                self.dc.DrawLine(
                    pt(cx, cy + 1.0),
                    pt(r.right - 1.2, r.top + 1.5),
                    &wb,
                    1.6,
                    None,
                );
            }
            "phone" => {
                let r = D2D_RECT_F {
                    left: cx - 5.2,
                    top: cy - 8.5,
                    right: cx + 5.2,
                    bottom: cy + 8.5,
                };
                self.dc.DrawRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: r,
                        radiusX: 2.0,
                        radiusY: 2.0,
                    },
                    &wb,
                    1.7,
                    None,
                );
                self.dc.DrawLine(
                    pt(cx - 1.8, r.bottom - 2.4),
                    pt(cx + 1.8, r.bottom - 2.4),
                    &wb,
                    1.5,
                    None,
                );
            }
            _ => {
                let r = D2D_RECT_F {
                    left: cx - 5.5,
                    top: cy - 5.5,
                    right: cx + 5.5,
                    bottom: cy + 5.5,
                };
                self.dc
                    .DrawLine(pt(cx, r.top - 2.0), pt(cx, r.bottom + 2.0), &wb, 2.0, None);
                self.dc
                    .DrawLine(pt(r.left - 2.0, cy), pt(r.right + 2.0, cy), &wb, 2.0, None);
                self.dc.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: pt(cx, cy),
                        radiusX: 3.4,
                        radiusY: 3.4,
                    },
                    &wb,
                );
            }
        }
        Ok(())
    }

    unsafe fn make_hgrad(
        &self,
        x0: f32,
        x1: f32,
        c0: D2D1_COLOR_F,
        c1: D2D1_COLOR_F,
    ) -> windows::core::Result<ID2D1LinearGradientBrush> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: c0,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: c1,
            },
        ];
        let coll = self.dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: pt(x0, 0.0),
            endPoint: pt(x1, 0.0),
        };
        let bprops = D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform: Matrix3x2::identity(),
        };
        self.dc
            .CreateLinearGradientBrush(&props, Some(&bprops), &coll)
    }

    unsafe fn make_vgrad(
        &self,
        y0: f32,
        y1: f32,
        c0: D2D1_COLOR_F,
        c1: D2D1_COLOR_F,
    ) -> windows::core::Result<ID2D1LinearGradientBrush> {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.0,
                color: c0,
            },
            D2D1_GRADIENT_STOP {
                position: 1.0,
                color: c1,
            },
        ];
        let coll = self.dc.CreateGradientStopCollection(
            &stops,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_COLOR_SPACE_SRGB,
            D2D1_BUFFER_PRECISION_8BPC_UNORM,
            D2D1_EXTEND_MODE_CLAMP,
            D2D1_COLOR_INTERPOLATION_MODE_PREMULTIPLIED,
        )?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: pt(0.0, y0),
            endPoint: pt(0.0, y1),
        };
        let bprops = D2D1_BRUSH_PROPERTIES {
            opacity: 1.0,
            transform: Matrix3x2::identity(),
        };
        self.dc
            .CreateLinearGradientBrush(&props, Some(&bprops), &coll)
    }

    unsafe fn make_layout(
        &self,
        text: &str,
        fmt: &IDWriteTextFormat,
        max_w: f32,
        max_h: f32,
    ) -> windows::core::Result<IDWriteTextLayout> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        self.dwrite
            .CreateTextLayout(&wide, fmt, max_w.max(10.0), max_h.max(10.0))
    }
}

unsafe fn make_fmt(
    dwrite: &IDWriteFactory,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    wrap: bool,
    center: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    make_fmt_font(dwrite, w!("Microsoft YaHei UI"), size, weight, wrap, center)
}

unsafe fn make_fmt_font(
    dwrite: &IDWriteFactory,
    font_name: PCWSTR,
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    wrap: bool,
    center: bool,
) -> windows::core::Result<IDWriteTextFormat> {
    let fmt = dwrite.CreateTextFormat(
        font_name,
        None,
        weight,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        size,
        w!("zh-CN"),
    )?;
    let _ = fmt.SetWordWrapping(if wrap {
        DWRITE_WORD_WRAPPING_WRAP
    } else {
        DWRITE_WORD_WRAPPING_NO_WRAP
    });
    let _ = fmt.SetTextAlignment(if center {
        DWRITE_TEXT_ALIGNMENT_CENTER
    } else {
        DWRITE_TEXT_ALIGNMENT_LEADING
    });
    if !wrap {
        if let Ok(sign) = dwrite.CreateEllipsisTrimmingSign(&fmt) {
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                delimiter: 0,
                delimiterCount: 0,
            };
            let _ = fmt.SetTrimming(&trim, Some(&sign));
        }
    }
    let _ = PCWSTR::null();
    Ok(fmt)
}

unsafe fn layout_width(layout: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    if layout.GetMetrics(&mut m).is_ok() {
        m.widthIncludingTrailingWhitespace
    } else {
        40.0
    }
}

unsafe fn layout_height(layout: &IDWriteTextLayout) -> f32 {
    let mut m = DWRITE_TEXT_METRICS::default();
    if layout.GetMetrics(&mut m).is_ok() {
        m.height
    } else {
        16.0
    }
}

fn inset(r: D2D_RECT_F, d: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left + d,
        top: r.top + d,
        right: r.right - d,
        bottom: r.bottom - d,
    }
}

fn rgba(r: u8, g: u8, b: u8, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

fn hex_color(hex: &str, alpha: f32) -> D2D1_COLOR_F {
    let h = hex.trim_start_matches('#');
    if h.len() == 6 {
        let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(10);
        let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(132);
        let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(255);
        return rgba(r, g, b, alpha);
    }
    rgba(10, 132, 255, alpha)
}

fn with_alpha(mut c: D2D1_COLOR_F, a: f32) -> D2D1_COLOR_F {
    c.a = a.clamp(0.0, 1.0);
    c
}

fn lighten(c: D2D1_COLOR_F, amt: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (c.r + (1.0 - c.r) * amt).min(1.0),
        g: (c.g + (1.0 - c.g) * amt).min(1.0),
        b: (c.b + (1.0 - c.b) * amt).min(1.0),
        a: c.a,
    }
}

fn darken(c: D2D1_COLOR_F, amt: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (c.r * (1.0 - amt)).max(0.0),
        g: (c.g * (1.0 - amt)).max(0.0),
        b: (c.b * (1.0 - amt)).max(0.0),
        a: c.a,
    }
}

fn state_color(s: AgentRunState) -> D2D1_COLOR_F {
    match s {
        AgentRunState::Running => hex_color("#0A84FF", 1.0),
        AgentRunState::WaitingInput => hex_color("#FF9F0A", 1.0),
        AgentRunState::Completed => hex_color("#30D158", 1.0),
        AgentRunState::Error => hex_color("#FF453A", 1.0),
        AgentRunState::Idle => hex_color("#64D2FF", 1.0),
        AgentRunState::Offline => hex_color("#636366", 1.0),
    }
}

fn state_label(s: AgentRunState) -> &'static str {
    match s {
        AgentRunState::Running => "运行中",
        AgentRunState::WaitingInput => "等确认",
        AgentRunState::Completed => "已完成",
        AgentRunState::Error => "出错",
        AgentRunState::Idle => "待命",
        AgentRunState::Offline => "离线",
    }
}

fn usage_color(pct: f64) -> D2D1_COLOR_F {
    if pct >= 88.0 {
        hex_color("#FF453A", 1.0)
    } else if pct >= 70.0 {
        hex_color("#FF9F0A", 1.0)
    } else {
        hex_color("#30D158", 1.0)
    }
}

fn remaining_color(rem_pct: f64) -> D2D1_COLOR_F {
    if rem_pct < 12.0 {
        hex_color("#FF453A", 1.0)
    } else if rem_pct < 30.0 {
        hex_color("#FF9F0A", 1.0)
    } else {
        hex_color("#30D158", 1.0)
    }
}

fn format_mmss(secs: f64) -> String {
    let total = secs.max(0.0).floor() as i64;
    let m = total / 60;
    let s = total % 60;
    format!("{:02}:{:02}", m, s)
}

fn pick_ambient_accent(inp: &RenderInput<'_>) -> D2D1_COLOR_F {
    if inp.show_media && inp.media.is_playing {
        return hex_color(&inp.media.accent_hex, 1.0);
    }
    if let Some(w) = inp
        .agents
        .iter()
        .find(|a| a.state == AgentRunState::WaitingInput)
    {
        let _ = w;
        return hex_color("#FF9F0A", 1.0);
    }
    if let Some(r) = inp.agents.iter().find(|a| a.state == AgentRunState::Running) {
        return hex_color(&r.accent_hex, 1.0);
    }
    if inp.show_media && inp.media.active {
        return hex_color(&inp.media.accent_hex, 1.0);
    }
    hex_color("#5E8BFF", 1.0)
}

fn palette_for(mode: ThemeMode) -> Palette {
    match mode {
        ThemeMode::PorcelainLight => Palette {
            bg_top: rgba(252, 252, 254, 0.96),
            bg_bot: rgba(240, 243, 248, 0.94),
            rim_top: rgba(255, 255, 255, 1.0),
            rim_bot: rgba(0, 0, 0, 0.14),
            sheen_top: rgba(255, 255, 255, 0.45),
            shadow_alpha: 0.24,
            text_primary: hex_color("#1C1C1E", 1.0),
            text_body: hex_color("#3A3A3C", 1.0),
            text_muted: hex_color("#8E8E93", 1.0),
            card_bg: rgba(0, 0, 0, 0.055),
            card_border: rgba(0, 0, 0, 0.075),
            pill_bg: rgba(0, 0, 0, 0.08),
            tab_bg: rgba(0, 0, 0, 0.07),
            tab_active_bg: rgba(255, 255, 255, 0.94),
            track_bg: rgba(0, 0, 0, 0.09),
            thumb_color: rgba(0, 0, 0, 0.36),
            is_light: true,
        },
        ThemeMode::FrostedDark => Palette {
            bg_top: rgba(27, 29, 38, 0.89),
            bg_bot: rgba(16, 18, 24, 0.86),
            rim_top: rgba(255, 255, 255, 0.34),
            rim_bot: rgba(255, 255, 255, 0.09),
            sheen_top: rgba(255, 255, 255, 0.11),
            shadow_alpha: 0.40,
            text_primary: hex_color("#F5F5F7", 1.0),
            text_body: hex_color("#D1D1D6", 1.0),
            text_muted: hex_color("#8E8E93", 1.0),
            card_bg: rgba(255, 255, 255, 0.075),
            card_border: rgba(255, 255, 255, 0.085),
            pill_bg: rgba(255, 255, 255, 0.11),
            tab_bg: rgba(255, 255, 255, 0.08),
            tab_active_bg: rgba(255, 255, 255, 0.19),
            track_bg: rgba(255, 255, 255, 0.11),
            thumb_color: rgba(255, 255, 255, 0.46),
            is_light: false,
        },
        ThemeMode::Obsidian => Palette {
            bg_top: rgba(11, 12, 16, 0.97),
            bg_bot: rgba(17, 18, 24, 0.96),
            rim_top: rgba(255, 255, 255, 0.25),
            rim_bot: rgba(255, 255, 255, 0.06),
            sheen_top: rgba(255, 255, 255, 0.08),
            shadow_alpha: 0.50,
            text_primary: hex_color("#F5F5F7", 1.0),
            text_body: hex_color("#D1D1D6", 1.0),
            text_muted: hex_color("#8E8E93", 1.0),
            card_bg: rgba(255, 255, 255, 0.07),
            card_border: rgba(255, 255, 255, 0.08),
            pill_bg: rgba(255, 255, 255, 0.10),
            tab_bg: rgba(255, 255, 255, 0.08),
            tab_active_bg: rgba(255, 255, 255, 0.18),
            track_bg: rgba(255, 255, 255, 0.11),
            thumb_color: rgba(255, 255, 255, 0.46),
            is_light: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, WNDCLASSEXW,
        WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    unsafe extern "system" fn test_wnd_proc(
        h: HWND,
        m: u32,
        w: WPARAM,
        l: LPARAM,
    ) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    #[test]
    fn test_dpi_resize_buffers_roundtrip() {
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap();
            let cls = w!("SoftIslandGpuResizeTestCls");
            RegisterClassExW(&WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(test_wnd_proc),
                hInstance: hinst.into(),
                lpszClassName: cls,
                ..Default::default()
            });
            let hwnd = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW,
                cls,
                w!("Test"),
                WS_POPUP,
                0,
                0,
                650,
                925,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .unwrap();
            let mut r = GpuRenderer::new(hwnd, 1.25).expect("GpuRenderer::new failed");
            for i in 0..20 {
                let scale = if i % 2 == 0 { 1.0 } else { 1.25 };
                let inp = RenderInput {
                    state: VisualState::SubtlePill,
                    tab: DashboardTab::Agents,
                    theme: ThemeMode::Obsidian,
                    layout: LayoutMode::VerticalDock,
                    dock_on_left: false,
                    is_hovered: false,
                    dpi_scale: scale,
                    cap_w: 240.0,
                    cap_h: 30.0,
                    cap_r: 15.0,
                    cap_y: 10.0,
                    opacity: 1.0,
                    content_opacity: 1.0,
                    content_scale: 1.0,
                    glow_pulse: 0.0,
                    pulse_alpha: 1.0,
                    eq_phase: 0.0,
                    tab_slide: 0.0,
                    hovered_hit: None,
                    pressed_hit: None,
                    progress_frac: 1.0,
                    otp_copied: false,
                    queue_count: 0,
                    dash_scroll: 0.0,
                    scroll_thumb_alpha: 0.0,
                    toast_body_scroll: 0.0,
                    show_grok_subbots: true,
                    show_recent_stream: true,
                    show_media: true,
                    show_gpu: true,
                    current_toast: None,
                    media: &MediaSnapshot::default(),
                    gpu: &GpuSnapshot::default(),
                    agents: &[],
                    history: &[],
                };
                r.render_and_present(&inp)
                    .unwrap_or_else(|e| panic!("render_and_present failed at iter {i} scale={scale}: {e:?}"));
            }
            let _ = DestroyWindow(hwnd);
        }
    }
}
