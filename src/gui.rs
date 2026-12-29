//! Native Rust app window (egui/eframe) for Microphone Utilities.
//!
//! On Windows GUI builds this is the main application experience: launching
//! `microphone-utilities.exe` with no arguments (or a Start Menu shortcut)
//! opens this window with no terminal. It starts and stops the background
//! audio processor, shows live telemetry, lets you pick devices, enroll your
//! voice, and manage features, updates, settings, and recommendations.
//!
//! The window uses a custom borderless titlebar. Closing or minimizing it to
//! the tray exits the UI process (freeing egui/OpenGL memory) after starting a
//! lightweight tray helper; the audio processor keeps running in its own
//! headless process.
//!
//! Enabled in Windows builds with `--features gui` (also included by
//! `--features tray`). Run explicitly with `microphone-utilities ui`.

use crate::autostart::{self, StartupMode};
use crate::config::{self, Config};
use crate::features::{self, FeatureState};
use crate::ipc::{self, LiveStatus};
use crate::profile::VoiceProfile;
use crate::update::{self, UpdateView};
use anyhow::{anyhow, Result};
use eframe::egui;
use parking_lot::Mutex;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(feature = "tray")]
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// App icon pixels shared with the Windows icon resource (assets/icon.ico):
/// an indigo rounded tile with a white microphone. Keeping the same 64 px
/// RGBA data means the taskbar/window icon matches the EXE and shortcut icon.
const APP_ICON_RGBA: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/assets/icon_64.rgba"
));

fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: APP_ICON_RGBA.to_vec(),
        width: 64,
        height: 64,
    }
}

const GUI_MUTEX_NAME: &str = "Local\\Microphone Utilities ui";
const SCROLLBAR_COLLAPSED_WIDTH: f32 = 3.0;
const SCROLLBAR_EXPANDED_WIDTH: f32 = 9.0;
const LINE_SCROLL_SPEED: f32 = 52.0;
const WINDOW_CORNER_RADIUS: f32 = 12.0;
const DEVICE_TIP: &str = "Pick a virtual audio cable input (for example VB-CABLE) as the output so apps can use the cleaned microphone.";

/// Apply rounded corners to the borderless window with a Win32 window region.
/// Maximized windows use square corners. The system owns the region after
/// `SetWindowRgn`, so it must not be deleted here.
#[cfg(windows)]
fn apply_window_rounded_region(hwnd: windows_sys::Win32::Foundation::HWND, width: i32, height: i32, radius: i32) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
    let region = if radius <= 0 {
        std::ptr::null_mut()
    } else {
        unsafe { CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2) }
    };
    if radius > 0 && region.is_null() {
        return;
    }
    unsafe {
        SetWindowRgn(hwnd, region, 1);
    }
}

/// Bring an already-open app window to the front instead of opening a second
/// copy of the UI (for example when the tray icon is clicked twice).
fn focus_existing_window() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
        };
        let title: Vec<u16> = "Microphone Utilities"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                ShowWindow(hwnd, SW_SHOW);
                SetForegroundWindow(hwnd);
            }
        }
    }
}

pub fn run(profile_path: PathBuf) -> Result<()> {
    let Some(_ui_guard) = crate::instance::acquire(GUI_MUTEX_NAME)? else {
        focus_existing_window();
        return Ok(());
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1060.0, 800.0])
            .with_min_inner_size([820.0, 600.0])
            .with_decorations(false)
            .with_resizable(true)
            .with_title("Microphone Utilities")
            .with_icon(Arc::new(app_icon())),
        ..Default::default()
    };
    eframe::run_native(
        "Microphone Utilities",
        options,
        Box::new(move |cc| {
            configure_egui(&cc.egui_ctx);
            Ok(Box::new(GuiApp::new(profile_path, &cc.egui_ctx)))
        }),
    )
    .map_err(|e| anyhow!("failed to start the native app window: {e}"))
}

// ---------------------------------------------------------------------------
// Fonts, colors, and egui style
// ---------------------------------------------------------------------------

fn display_family() -> egui::FontFamily {
    egui::FontFamily::Name("mu-display".into())
}

fn heading_family() -> egui::FontFamily {
    egui::FontFamily::Name("mu-heading".into())
}

fn display_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, display_family())
}

fn heading_font(size: f32) -> egui::FontId {
    egui::FontId::new(size, heading_family())
}

/// Bold heading font for page titles, card titles, and section headings.
fn title_text(text: &str, size: f32, color: egui::Color32) -> egui::RichText {
    egui::RichText::new(text)
        .font(heading_font(size))
        .color(color)
}

fn read_font(fonts_dir: &Path, names: &[&str]) -> Option<Vec<u8>> {
    for name in names {
        let path = fonts_dir.join(name);
        if let Ok(bytes) = std::fs::read(&path) {
            if !bytes.is_empty() {
                return Some(bytes);
            }
        }
    }
    None
}

/// Load Windows' Segoe UI when present (sharp native text); otherwise keep
/// the built-in fonts as a safe fallback. Creates a semibold display family
/// for buttons/navigation and a bold heading family for titles.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = windir.join("Fonts");
    let regular = read_font(&fonts_dir, &["segoeui.ttf", "seguisb.ttf", "segoeuib.ttf"]);
    let display = read_font(&fonts_dir, &["seguisb.ttf", "segoeuib.ttf"])
        .or_else(|| regular.clone());
    let heading = read_font(&fonts_dir, &["seguibl.ttf", "segoeuib.ttf", "seguisb.ttf"])
        .or_else(|| display.clone())
        .or_else(|| regular.clone());

    if let Some(bytes) = regular {
        fonts.font_data.insert(
            "mu-ui".to_string(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
            list.insert(0, "mu-ui".to_string());
        }
    }
    let proportional = fonts
        .families
        .get(&egui::FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    if let Some(bytes) = display {
        fonts.font_data.insert(
            "mu-display".to_string(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        let mut list = vec!["mu-display".to_string()];
        list.extend(proportional.iter().cloned());
        fonts.families.insert(display_family(), list);
    }
    if let Some(bytes) = heading {
        fonts.font_data.insert(
            "mu-heading".to_string(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        let mut list = vec!["mu-heading".to_string()];
        if fonts.families.contains_key(&display_family()) {
            list.push("mu-display".to_string());
        }
        list.extend(proportional.iter().cloned());
        fonts.families.insert(heading_family(), list);
    }
    ctx.set_fonts(fonts);
}

#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    bg: egui::Color32,
    panel: egui::Color32,
    card: egui::Color32,
    border: egui::Color32,
    border_strong: egui::Color32,
    titlebar: egui::Color32,
    accent: egui::Color32,
    accent_hover: egui::Color32,
    accent_soft: egui::Color32,
    on_accent: egui::Color32,
    text: egui::Color32,
    muted: egui::Color32,
    faint: egui::Color32,
    input: egui::Color32,
    hover: egui::Color32,
    active: egui::Color32,
    success: egui::Color32,
    success_bg: egui::Color32,
    warning: egui::Color32,
    error: egui::Color32,
    error_bg: egui::Color32,
    close_hover: egui::Color32,
    close_hover_fg: egui::Color32,
}

impl Palette {
    fn dark() -> Self {
        Self {
            dark: true,
            bg: egui::Color32::from_rgb(11, 14, 21),
            panel: egui::Color32::from_rgb(17, 21, 32),
            card: egui::Color32::from_rgb(21, 26, 38),
            border: egui::Color32::from_rgb(40, 48, 68),
            border_strong: egui::Color32::from_rgb(58, 69, 94),
            titlebar: egui::Color32::from_rgb(13, 17, 26),
            accent: egui::Color32::from_rgb(139, 147, 255),
            accent_hover: egui::Color32::from_rgb(159, 166, 255),
            accent_soft: egui::Color32::from_rgba_unmultiplied(139, 147, 255, 40),
            on_accent: egui::Color32::from_rgb(11, 15, 28),
            text: egui::Color32::from_rgb(241, 245, 249),
            muted: egui::Color32::from_rgb(184, 194, 214),
            faint: egui::Color32::from_rgb(139, 151, 173),
            input: egui::Color32::from_rgb(27, 33, 48),
            hover: egui::Color32::from_rgb(34, 42, 59),
            active: egui::Color32::from_rgb(43, 53, 74),
            success: egui::Color32::from_rgb(78, 219, 164),
            success_bg: egui::Color32::from_rgba_unmultiplied(78, 219, 164, 31),
            warning: egui::Color32::from_rgb(242, 195, 107),
            error: egui::Color32::from_rgb(255, 123, 114),
            error_bg: egui::Color32::from_rgba_unmultiplied(255, 123, 114, 31),
            close_hover: egui::Color32::from_rgb(229, 72, 77),
            close_hover_fg: egui::Color32::WHITE,
        }
    }

    fn light() -> Self {
        Self {
            dark: false,
            bg: egui::Color32::from_rgb(245, 246, 250),
            panel: egui::Color32::from_rgb(255, 255, 255),
            card: egui::Color32::from_rgb(255, 255, 255),
            border: egui::Color32::from_rgb(226, 230, 239),
            border_strong: egui::Color32::from_rgb(203, 213, 225),
            titlebar: egui::Color32::from_rgb(255, 255, 255),
            accent: egui::Color32::from_rgb(79, 70, 229),
            accent_hover: egui::Color32::from_rgb(67, 56, 202),
            accent_soft: egui::Color32::from_rgba_unmultiplied(79, 70, 229, 26),
            on_accent: egui::Color32::WHITE,
            text: egui::Color32::from_rgb(15, 23, 42),
            muted: egui::Color32::from_rgb(71, 85, 105),
            faint: egui::Color32::from_rgb(100, 116, 139),
            input: egui::Color32::from_rgb(247, 248, 252),
            hover: egui::Color32::from_rgb(241, 243, 249),
            active: egui::Color32::from_rgb(232, 236, 247),
            success: egui::Color32::from_rgb(18, 128, 92),
            success_bg: egui::Color32::from_rgba_unmultiplied(18, 128, 92, 26),
            warning: egui::Color32::from_rgb(154, 100, 0),
            error: egui::Color32::from_rgb(190, 52, 52),
            error_bg: egui::Color32::from_rgba_unmultiplied(190, 52, 52, 23),
            close_hover: egui::Color32::from_rgb(229, 72, 77),
            close_hover_fg: egui::Color32::WHITE,
        }
    }

    fn for_theme(theme: egui::Theme) -> Self {
        match theme {
            egui::Theme::Dark => Self::dark(),
            egui::Theme::Light => Self::light(),
        }
    }

    fn card_shadow(&self) -> egui::epaint::Shadow {
        if self.dark {
            egui::epaint::Shadow {
                offset: [0, 2],
                blur: 12,
                spread: 0,
                color: egui::Color32::from_black_alpha(42),
            }
        } else {
            egui::epaint::Shadow {
                offset: [0, 3],
                blur: 16,
                spread: 0,
                color: egui::Color32::from_rgba_unmultiplied(17, 24, 39, 13),
            }
        }
    }
}
fn alpha(color: egui::Color32, a: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
}

fn visuals_for(p: &Palette) -> egui::Visuals {
    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.dark_mode = p.dark;
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.card;
    v.window_stroke = egui::Stroke::new(1.0_f32, p.border_strong);
    v.window_corner_radius = egui::CornerRadius::same(14);
    v.menu_corner_radius = egui::CornerRadius::same(10);
    v.faint_bg_color = p.input;
    v.extreme_bg_color = p.input;
    v.code_bg_color = p.card;
    v.hyperlink_color = p.accent;
    v.warn_fg_color = p.warning;
    v.error_fg_color = p.error;
    v.selection.bg_fill = p.accent;
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.on_accent);
    v.button_frame = true;
    v.striped = false;
    v.slider_trailing_fill = true;
    v.widgets.noninteractive.bg_fill = p.card;
    v.widgets.noninteractive.weak_bg_fill = p.card;
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::same(10);
    v.widgets.inactive.bg_fill = p.input;
    v.widgets.inactive.weak_bg_fill = p.input;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.border_strong);
    v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.corner_radius = egui::CornerRadius::same(10);
    v.widgets.hovered.bg_fill = p.hover;
    v.widgets.hovered.weak_bg_fill = p.hover;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.corner_radius = egui::CornerRadius::same(10);
    v.widgets.active.bg_fill = p.active;
    v.widgets.active.weak_bg_fill = p.active;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.active.corner_radius = egui::CornerRadius::same(10);
    v.widgets.open.bg_fill = p.hover;
    v.widgets.open.weak_bg_fill = p.hover;
    v.widgets.open.bg_stroke = egui::Stroke::new(1.0_f32, p.accent);
    v.widgets.open.fg_stroke = egui::Stroke::new(1.0_f32, p.text);
    v.widgets.open.corner_radius = egui::CornerRadius::same(10);
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 4],
        blur: 16,
        spread: 0,
        color: egui::Color32::from_black_alpha(80),
    };
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 10],
        blur: 28,
        spread: 0,
        color: egui::Color32::from_black_alpha(90),
    };
    v
}

fn configure_egui(ctx: &egui::Context) {
    install_fonts(ctx);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let palette = Palette::for_theme(theme);
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals_for(&palette);
            style.text_styles.insert(
                egui::TextStyle::Heading,
                egui::FontId::new(28.0, heading_family()),
            );
            style.text_styles.insert(
                egui::TextStyle::Body,
                egui::FontId::new(15.0, egui::FontFamily::Proportional),
            );
            style.text_styles.insert(
                egui::TextStyle::Button,
                egui::FontId::new(15.0, egui::FontFamily::Proportional),
            );
            style.text_styles.insert(
                egui::TextStyle::Small,
                egui::FontId::new(13.0, egui::FontFamily::Proportional),
            );
            style.text_styles.insert(
                egui::TextStyle::Monospace,
                egui::FontId::new(13.0, egui::FontFamily::Monospace),
            );
            style.spacing.item_spacing = egui::vec2(12.0, 10.0);
            style.spacing.button_padding = egui::vec2(16.0, 8.0);
            style.spacing.interact_size = egui::vec2(42.0, 34.0);
            style.spacing.combo_width = 320.0;
            style.spacing.slider_width = 200.0;
            style.spacing.indent = 20.0;
            // Always-visible minimal scrollbar strip on the right edge. It
            // widens from 3 px to 9 px on hover and stays draggable.
            style.spacing.scroll.floating = true;
            style.spacing.scroll.bar_width = SCROLLBAR_EXPANDED_WIDTH;
            style.spacing.scroll.floating_width = SCROLLBAR_COLLAPSED_WIDTH;
            style.spacing.scroll.floating_allocated_width = 12.0;
            style.spacing.scroll.foreground_color = true;
            style.spacing.scroll.bar_inner_margin = 2.0;
            style.spacing.scroll.bar_outer_margin = 1.0;
            style.spacing.scroll.dormant_handle_opacity = 0.55;
            style.spacing.scroll.active_handle_opacity = 0.72;
            style.spacing.scroll.interact_handle_opacity = 0.96;
            style.spacing.scroll.dormant_background_opacity = 0.0;
            style.spacing.scroll.active_background_opacity = 0.08;
            style.spacing.scroll.interact_background_opacity = 0.14;
            style.spacing.window_margin = egui::Margin::same(14);
            style.spacing.menu_margin = egui::Margin::same(8);
        });
    }
    // Keep glyphs on whole physical pixels so text stays crisp, and scroll a
    // little faster than the egui default (40 -> 52 points per wheel line).
    ctx.options_mut(|options| {
        options.tessellation_options.round_text_to_pixels = true;
        options.line_scroll_speed = LINE_SCROLL_SPEED;
    });
}

fn apply_theme_pref(ctx: &egui::Context, theme: &str) {
    let pref = match theme {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    };
    ctx.set_theme(pref);
}

// ---------------------------------------------------------------------------
// App state and actions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Features,
    Updates,
    Recommendations,
    Settings,
}

enum Action {
    StartProcessor,
    StopProcessor,
    ApplySound,
    Command(Vec<String>),
    RefreshDevices,
    StartEnroll,
    CheckUpdates,
    SaveUpdate {
        auto_update: Option<bool>,
        update_mode: Option<String>,
    },
    InstallFeature(String),
    UninstallFeature(String),
    AutoSaveRecommendations {
        enabled: bool,
        days: u32,
        never: Vec<String>,
    },
    DisableRecommendations,
    SetTheme(String),
    SetCloseToTray(bool),
    SetStartupMode(String),
}

impl Action {
    fn refreshes_forms(&self) -> bool {
        matches!(
            self,
            Action::ApplySound
                | Action::CheckUpdates
                | Action::SaveUpdate { .. }
                | Action::InstallFeature(_)
                | Action::UninstallFeature(_)
                | Action::AutoSaveRecommendations { .. }
                | Action::DisableRecommendations
                | Action::SetTheme(_)
                | Action::SetCloseToTray(_)
                | Action::SetStartupMode(_)
        )
    }
}

struct EnrollJob {
    started: Instant,
    seconds: u32,
    result: Arc<Mutex<Option<Result<String, String>>>>,
}

struct GuiApp {
    profile_path: PathBuf,
    settings_path: PathBuf,
    state: FeatureState,
    update: UpdateView,
    cfg: Config,
    tab: Tab,
    rec_enabled: bool,
    rec_days: u32,
    never: BTreeMap<String, bool>,
    status: Option<String>,
    status_time: Instant,
    error: Option<String>,
    live_running: bool,
    live_status: Option<LiveStatus>,
    live_message: Option<String>,
    devices_in: Vec<String>,
    devices_out: Vec<String>,
    devices_error: Option<String>,
    enroll_seconds: u32,
    enroll: Option<EnrollJob>,
    profile_summary: String,
    profile_trained: bool,
    last_refresh: Instant,
    initialized: bool,
    applied_theme: String,
    startup_mode: Option<StartupMode>,
    last_startup_refresh: Instant,
    allow_close: bool,
    /// Saved outer window rectangle while the borderless window is maximized
    /// with the custom caption button (never uses the native titlebar).
    maximized_rect: Option<(i32, i32, i32, i32)>,
    icon_tex: egui::TextureHandle,
    last_meta_refresh: Instant,
    last_window_shape: Option<(i32, i32, bool)>,
    #[cfg(windows)]
    window_hwnd: usize,
    rec_days_dirty: bool,
}

impl GuiApp {
    fn new(profile_path: PathBuf, ctx: &egui::Context) -> Self {
        let settings_path = config::settings_path(&profile_path);
        let cfg = Config::load(&settings_path).unwrap_or_default();
        let state = FeatureState::default();
        let update = update::view(&profile_path);
        let icon_image = egui::ColorImage::from_rgba_unmultiplied(
            [64, 64],
            APP_ICON_RGBA,
        );
        let icon_tex = ctx.load_texture(
            "mu_app_icon",
            icon_image,
            egui::TextureOptions::LINEAR,
        );
        let mut app = Self {
            profile_path,
            settings_path,
            state,
            update,
            cfg,
            tab: Tab::Home,
            rec_enabled: true,
            rec_days: 30,
            never: BTreeMap::new(),
            status: None,
            status_time: Instant::now(),
            error: None,
            live_running: false,
            live_status: None,
            live_message: None,
            devices_in: Vec::new(),
            devices_out: Vec::new(),
            devices_error: None,
            enroll_seconds: 20,
            enroll: None,
            profile_summary: String::new(),
            profile_trained: false,
            last_refresh: Instant::now() - Duration::from_secs(10),
            initialized: false,
            applied_theme: String::new(),
            startup_mode: autostart::current_mode(),
            last_startup_refresh: Instant::now(),
            allow_close: false,
            maximized_rect: None,
            icon_tex,
            last_meta_refresh: Instant::now() - Duration::from_secs(10),
            last_window_shape: None,
            #[cfg(windows)]
            window_hwnd: 0,
            rec_days_dirty: false,
        };
        app.refresh_devices();
        app.refresh(true);
        app.sync_theme(ctx);
        app
    }

    fn flash(&mut self, msg: String) {
        self.status = Some(msg);
        self.status_time = Instant::now();
    }

    fn sync_theme(&mut self, ctx: &egui::Context) {
        if self.applied_theme != self.cfg.theme {
            apply_theme_pref(ctx, &self.cfg.theme);
            self.applied_theme = self.cfg.theme.clone();
            ctx.request_repaint();
        }
    }

    fn refresh_devices(&mut self) {
        match crate::audio::device_names() {
            Ok((inputs, outputs)) => {
                self.devices_in = inputs;
                self.devices_out = outputs;
                self.devices_error = None;
            }
            Err(e) => {
                self.devices_error = Some(format!("Could not list audio devices: {:#}", e));
            }
        }
    }

    fn reload_cfg(&mut self) {
        match Config::load(&self.settings_path) {
            Ok(cfg) => self.cfg = cfg,
            Err(e) => {
                self.error = Some(format!("Could not read settings: {:#}", e));
                self.status = None;
            }
        }
    }

    fn reload_profile(&mut self) {
        match VoiceProfile::load_or_default(&self.profile_path) {
            Ok(profile) => {
                self.profile_trained = profile.is_trained();
                self.profile_summary = profile.summary(&self.profile_path);
            }
            Err(e) => {
                self.profile_trained = false;
                self.profile_summary.clear();
                self.error = Some(format!("Could not read voice profile: {:#}", e));
                self.status = None;
            }
        }
    }

    fn refresh(&mut self, reset_forms: bool) {
        // Pick up a finished background voice enrollment.
        let finished = self
            .enroll
            .as_ref()
            .and_then(|job| job.result.lock().take());
        if let Some(result) = finished {
            self.enroll = None;
            match result {
                Ok(msg) => {
                    self.flash(msg);
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.status = None;
                }
            }
            self.reload_profile();
        }

        let now = features::now_unix();
        let meta_due = reset_forms
            || !self.initialized
            || self.last_meta_refresh.elapsed() >= Duration::from_secs(5);
        if meta_due {
            match FeatureState::load_or_default(&self.profile_path, now) {
                Ok(s) => self.state = s,
                Err(e) => {
                    self.error = Some(format!("Could not read feature state: {:#}", e));
                    self.status = None;
                }
            }
            self.last_meta_refresh = Instant::now();
        }
        // Keep update progress responsive while a check/download is active, but
        // avoid re-reading settings and the pending-update file every tick.
        if meta_due || self.update.busy() || self.tab == Tab::Updates {
            self.update = update::view(&self.profile_path);
        }
        if reset_forms || !self.initialized {
            self.reload_cfg();
            self.reload_profile();
            self.sync_recommendation_form();
            self.initialized = true;
        }
        self.refresh_live();
        self.last_refresh = Instant::now();
    }

    /// Copy the persisted recommendation settings into the editable form
    /// fields. Called on refresh and after a failed auto-save so the dialog
    /// never shows values that were not saved.
    fn sync_recommendation_form(&mut self) {
        self.rec_enabled = self.state.recommendations.enabled;
        self.rec_days = self.state.recommendations.inactive_days;
        self.rec_days_dirty = false;
        self.never.clear();
        for f in features::catalog() {
            if f.available && !f.core && self.state.is_installed(f.id) {
                let flag = self
                    .state
                    .recommendations
                    .never_recommend
                    .iter()
                    .any(|x| x == f.id);
                self.never.insert(f.id.to_string(), flag);
            }
        }
    }

    fn refresh_live(&mut self) {
        // Enrollment also holds the profile-writer mutex; it is not a live processor.
        if self.enroll.is_some() {
            self.live_running = false;
            self.live_status = None;
            self.live_message = None;
            return;
        }
        let running = crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME);
        self.live_running = running;
        if !running {
            self.live_status = None;
            self.live_message = None;
            return;
        }
        if !self.state.is_installed("ipc-control") {
            self.live_status = None;
            self.live_message = Some(
                "The processor is running. Install 'Live IPC control' in Features to see telemetry and stop it from this app."
                    .to_string(),
            );
            return;
        }
        let token = config::ipc_token_path(&self.profile_path);
        match ipc::request_command(&["status".to_string()], &token, None) {
            Ok(line) => match ipc::parse_status_line(&line) {
                Some(status) => {
                    self.live_status = Some(status);
                    self.live_message = None;
                }
                None => {
                    self.live_status = None;
                    self.live_message = Some(line);
                }
            },
            Err(e) => {
                if self.live_status.is_none() {
                    self.live_message = Some(format!(
                        "Waiting for the processor control channel... ({:#})",
                        e
                    ));
                }
            }
        }
    }

    fn tray_available(&self) -> bool {
        cfg!(feature = "tray") && self.state.is_installed("tray-ui")
    }

    #[cfg(feature = "tray")]
    fn ensure_tray_helper(&self) -> Result<()> {
        let name = crate::tray::TRAY_HELPER_MUTEX_NAME;
        if crate::instance::exists(name) {
            return Ok(());
        }
        let exe = std::env::current_exe()
            .map_err(|e| anyhow!("failed to locate the application executable: {e}"))?;
        let mut cmd = Command::new(&exe);
        cmd.arg("--profile")
            .arg(&self.profile_path)
            .arg("--tray-helper");
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        cmd.spawn()
            .map_err(|e| anyhow!("could not start the tray helper: {e}"))?;
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && !crate::instance::exists(name) {
            std::thread::sleep(Duration::from_millis(80));
        }
        if crate::instance::exists(name) {
            Ok(())
        } else {
            Err(anyhow!(
                "The tray helper did not start. Check that 'System tray controls' is installed."
            ))
        }
    }

    #[cfg(not(feature = "tray"))]
    fn ensure_tray_helper(&self) -> Result<()> {
        Err(anyhow!("This build has no system tray support."))
    }

    /// If closing/minimizing to the tray is enabled, start the lightweight tray
    /// helper and allow the UI process to close. On failure, keep the window
    /// open and show the error.
    fn minimize_window(&mut self, ctx: &egui::Context) {
        if !(self.cfg.close_to_tray && self.tray_available()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            return;
        }
        match self.ensure_tray_helper() {
            Ok(()) => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(e) => {
                self.error = Some(format!("Could not minimize to the system tray: {:#}", e));
                self.status = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
    }

    fn handle_close_requested(&mut self, ctx: &egui::Context) {
        if self.allow_close || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.cfg.close_to_tray && self.tray_available() {
            match self.ensure_tray_helper() {
                Ok(()) => {
                    // No CancelClose: eframe closes this window and frees UI memory.
                    self.allow_close = true;
                }
                Err(e) => {
                    self.error =
                        Some(format!("Could not minimize to the system tray: {:#}", e));
                    self.status = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        } else {
            self.allow_close = true;
        }
    }

    fn start_processor(&mut self) -> Result<String> {
        if self.enroll.is_some() {
            return Err(anyhow!(
                "Voice enrollment is still recording. Wait for it to finish before starting the processor."
            ));
        }
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Ok("Microphone Utilities is already running.".to_string());
        }
        features::require_installed(&self.profile_path, "ipc-control")?;

        let mut cfg = self.cfg.clone();
        cfg.sanitize();
        cfg.save(&self.settings_path)?;
        self.cfg = cfg;

        let exe = std::env::current_exe()
            .map_err(|e| anyhow!("failed to locate the application executable: {e}"))?;
        let log_path = self
            .profile_path
            .parent()
            .map(|p| p.join("daemon.log"))
            .unwrap_or_else(|| PathBuf::from("daemon.log"));
        let mut cmd = Command::new(&exe);
        cmd.arg("--profile")
            .arg(&self.profile_path)
            .arg("--daemon")
            .arg("--log-file")
            .arg(&log_path);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let output = cmd
            .output()
            .map_err(|e| anyhow!("failed to start the background processor: {e}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let stdout = String::from_utf8_lossy(&output.stdout);
            let detail = if !stderr.trim().is_empty() {
                stderr.trim().to_string()
            } else {
                stdout.trim().to_string()
            };
            return Err(anyhow!(
                "could not start the background processor: {}",
                detail
            ));
        }

        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline
            && !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME)
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            Ok(
                "Processor started. It keeps running in the background when you minimize or close this window to the tray."
                    .to_string(),
            )
        } else {
            let tail = read_log_tail(&log_path);
            let detail = if tail.is_empty() {
                String::new()
            } else {
                format!("\n\nRecent log:\n{}", tail)
            };
            Err(anyhow!(
                "The processor did not start. Check your audio devices and try again.{}",
                detail
            ))
        }
    }

    fn stop_processor(&mut self) -> Result<String> {
        if !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Ok("The processor is not running.".to_string());
        }
        let token = config::ipc_token_path(&self.profile_path);
        ipc::request_command(&["quit".to_string()], &token, None).map_err(|e| {
            anyhow!(
                "Could not stop the processor: {:#}. If 'Live IPC control' is uninstalled, reinstall it in Features and try again.",
                e
            )
        })?;
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline
            && crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME)
        {
            std::thread::sleep(Duration::from_millis(120));
        }
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            Err(anyhow!(
                "The processor is still shutting down. Try Stop again in a moment."
            ))
        } else {
            self.live_status = None;
            self.live_message = None;
            Ok("Processor stopped.".to_string())
        }
    }

    fn apply_sound(&mut self) -> Result<String> {
        let mut cfg = self.cfg.clone();
        cfg.sanitize();
        cfg.save(&self.settings_path)?;
        self.cfg = cfg.clone();
        if !self.live_running {
            return Ok("Settings saved. Start the processor to use them.".to_string());
        }
        if !self.state.is_installed("ipc-control") {
            return Ok(
                "Settings saved. Install 'Live IPC control' to apply them without restarting."
                    .to_string(),
            );
        }
        let token = config::ipc_token_path(&self.profile_path);
        let commands: Vec<Vec<String>> = vec![
            vec!["gain".to_string(), format!("{}", cfg.gain_db)],
            vec!["isolation".to_string(), format!("{}", cfg.isolation)],
            vec![
                "presence-strength".to_string(),
                format!("{}", cfg.presence_strength),
            ],
            vec![
                "auto-level".to_string(),
                if cfg.auto_level { "on" } else { "off" }.to_string(),
            ],
            vec![
                "presence".to_string(),
                if cfg.presence { "on" } else { "off" }.to_string(),
            ],
        ];
        let mut applied = 0usize;
        for cmd in &commands {
            if ipc::request_command(cmd, &token, None).is_ok() {
                applied += 1;
            }
        }
        if applied == commands.len() {
            Ok("Settings saved and applied to the running processor.".to_string())
        } else {
            Ok(format!(
                "Settings saved; {}/{} live controls applied (the processor may be restarting audio).",
                applied,
                commands.len()
            ))
        }
    }

    fn live_command(&mut self, cmd: Vec<String>) -> Result<String> {
        if !self.live_running {
            return Err(anyhow!("The processor is not running."));
        }
        features::require_installed(&self.profile_path, "ipc-control")?;
        let token = config::ipc_token_path(&self.profile_path);
        let response = ipc::request_command(&cmd, &token, None)?;
        let label = cmd.join(" ");
        if response == "ok" {
            Ok(format!("Sent: {}", label))
        } else {
            Ok(response)
        }
    }

    fn start_enroll(&mut self) -> Result<String> {
        features::require_installed(&self.profile_path, "voice-isolation")?;
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Err(anyhow!("Stop the processor before enrolling your voice."));
        }
        if self.enroll.is_some() {
            return Ok("Voice enrollment is already recording.".to_string());
        }
        let seconds = self.enroll_seconds.clamp(5, 60);
        let profile_path = self.profile_path.clone();
        let result: Arc<Mutex<Option<Result<String, String>>>> = Arc::new(Mutex::new(None));
        let result_thread = result.clone();
        std::thread::Builder::new()
            .name("mu-gui-enroll".into())
            .spawn(move || {
                let outcome = (|| -> Result<String> {
                    let _guard = crate::acquire_profile_writer()?;
                    let settings_path = config::settings_path(&profile_path);
                    let cfg = Config::load(&settings_path)?;
                    let mut profile = VoiceProfile::load_or_default(&profile_path)?;
                    crate::audio::enroll(cfg.input.as_deref(), &mut profile, seconds, None)?;
                    profile.save(&profile_path)?;
                    features::mark_features_used(
                        &profile_path,
                        &["voice-isolation"],
                        features::now_unix(),
                    )?;
                    Ok(if profile.is_trained() {
                        format!("Voice profile saved ({} voiced frames).", profile.me_count)
                    } else {
                        format!(
                            "Voice profile saved, but only {} voiced frames were learned. Try again and speak louder or closer to the microphone.",
                            profile.me_count
                        )
                    })
                })();
                *result_thread.lock() = Some(outcome.map_err(|e| format!("{:#}", e)));
            })
            .map_err(|e| anyhow!("failed to start the enrollment thread: {e}"))?;
        self.enroll = Some(EnrollJob {
            started: Instant::now(),
            seconds,
            result,
        });
        Ok("Recording started. Speak normally until the timer finishes.".to_string())
    }

    fn handle(&mut self, action: Action) {
        let now = features::now_unix();
        let refresh_forms = action.refreshes_forms();
        let result: Result<String> = match action {
            Action::StartProcessor => self.start_processor(),
            Action::StopProcessor => self.stop_processor(),
            Action::ApplySound => self.apply_sound(),
            Action::Command(cmd) => self.live_command(cmd),
            Action::RefreshDevices => {
                self.refresh_devices();
                Ok("Device list refreshed.".to_string())
            }
            Action::StartEnroll => self.start_enroll(),
            Action::CheckUpdates => (|| {
                features::require_installed(&self.profile_path, "auto-update")?;
                // The update panel shows progress from UpdateView. Do not copy the
                // transient "Checking for updates..." text into the global status.
                let _ = update::request_check(&self.profile_path)?;
                features::mark_features_used(&self.profile_path, &["auto-update"], now)?;
                Ok(String::new())
            })(),
            Action::SaveUpdate {
                auto_update,
                update_mode,
            } => update::save_preferences(&self.profile_path, auto_update, update_mode.as_deref()),
            Action::InstallFeature(id) => {
                features::install_features(&self.profile_path, &[id], now)
            }
            Action::UninstallFeature(id) => {
                features::uninstall_features(&self.profile_path, &[id], now)
            }
            Action::AutoSaveRecommendations {
                enabled,
                days,
                never,
            } => features::update_recommendation_settings(
                &self.profile_path,
                Some(enabled),
                Some(days),
                Some(never),
                false,
                now,
            )
            .map(|_| String::new()),
            Action::DisableRecommendations => features::update_recommendation_settings(
                &self.profile_path,
                Some(false),
                None,
                None,
                false,
                now,
            ),
            Action::SetTheme(theme) => (|| {
                let normalized = theme.trim().to_ascii_lowercase();
                if !matches!(normalized.as_str(), "system" | "light" | "dark") {
                    return Err(anyhow!("unknown theme '{}'", theme));
                }
                let mut cfg = self.cfg.clone();
                cfg.theme = normalized;
                cfg.sanitize();
                cfg.save(&self.settings_path)?;
                self.cfg = cfg;
                Ok(String::new())
            })(),
            Action::SetCloseToTray(enabled) => (|| {
                if enabled && !self.tray_available() {
                    return Err(anyhow!(
                        "System tray controls are not installed. Install 'System tray controls' on the Features page first."
                    ));
                }
                let mut cfg = self.cfg.clone();
                cfg.close_to_tray = enabled;
                cfg.sanitize();
                cfg.save(&self.settings_path)?;
                self.cfg = cfg;
                Ok(String::new())
            })(),
            Action::SetStartupMode(id) => (|| {
                if id == "off" {
                    autostart::uninstall_silent()?;
                    self.startup_mode = autostart::current_mode();
                    return Ok("Start with Windows is off.".to_string());
                }
                let mode = StartupMode::from_id(&id)
                    .ok_or_else(|| anyhow!("unknown startup mode '{}'", id))?;
                if !self.state.is_installed("autostart") {
                    features::install_features(&self.profile_path, &["autostart".to_string()], now)?;
                }
                autostart::install_mode(mode)?;
                features::mark_features_used(&self.profile_path, &["autostart"], now)?;
                self.startup_mode = autostart::current_mode();
                Ok(match mode {
                    StartupMode::Core => {
                        "Start with Windows set to core only, with no tray icon.".to_string()
                    }
                    StartupMode::Tray => {
                        "Start with Windows set to core with a tray icon.".to_string()
                    }
                })
            })(),
        };
        match result {
            Ok(msg) => {
                if msg.is_empty() {
                    self.status = None;
                } else {
                    self.flash(msg);
                }
                self.error = None;
                if refresh_forms {
                    self.refresh(true);
                } else {
                    self.refresh_live();
                }
            }
            Err(e) => {
                self.error = Some(format!("{:#}", e));
                self.status = None;
                // Realign the recommendation form with persisted settings so
                // an auto-save failure cannot leave the UI out of sync.
                self.sync_recommendation_form();
                self.refresh_live();
            }
        }
    }

    // -----------------------------------------------------------------------
    // Titlebar and navigation
    // -----------------------------------------------------------------------

    /// Keep the borderless window clipped to rounded corners while it is
    /// floating, and square while maximized. The region is updated only when
    /// the window size or maximized state changes.
    fn update_window_shape(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowRect};
            let title: Vec<u16> = "Microphone Utilities"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let hwnd = if self.window_hwnd != 0 {
                    self.window_hwnd as windows_sys::Win32::Foundation::HWND
                } else {
                    let found = FindWindowW(std::ptr::null(), title.as_ptr());
                    if found.is_null() {
                        return;
                    }
                    self.window_hwnd = found as usize;
                    found
                };
                let mut wr: RECT = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut wr) == 0 {
                    return;
                }
                let width = (wr.right - wr.left).max(1);
                let height = (wr.bottom - wr.top).max(1);
                let maximized = self.maximized_rect.is_some();
                if self.last_window_shape == Some((width, height, maximized)) {
                    return;
                }
                let radius = if maximized {
                    0
                } else {
                    (WINDOW_CORNER_RADIUS * ctx.pixels_per_point()).round() as i32
                };
                apply_window_rounded_region(hwnd, width, height, radius);
                self.last_window_shape = Some((width, height, maximized));
            }
        }
        #[cfg(not(windows))]
        let _ = ctx;
    }

    /// Fill the monitor work area with the borderless window, or restore the
    /// previous rectangle. Using the work area directly keeps the custom
    /// titlebar on top and avoids a native caption appearing when maximized.
    fn toggle_maximize(&mut self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::RECT;
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                FindWindowW, GetWindowRect, SetWindowPos, SystemParametersInfoW,
                SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOREPOSITION, SWP_NOZORDER,
            };
            let title: Vec<u16> = "Microphone Utilities"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            unsafe {
                let hwnd = FindWindowW(std::ptr::null(), title.as_ptr());
                if hwnd.is_null() {
                    return;
                }
                if let Some((x, y, w, h)) = self.maximized_rect.take() {
                    SetWindowPos(
                        hwnd,
                        std::ptr::null_mut(),
                        x,
                        y,
                        w,
                        h,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                } else {
                    let mut wr: RECT = std::mem::zeroed();
                    let mut wa: RECT = std::mem::zeroed();
                    if GetWindowRect(hwnd, &mut wr) != 0
                        && SystemParametersInfoW(
                            SPI_GETWORKAREA,
                            0,
                            &mut wa as *mut RECT as *mut std::ffi::c_void,
                            0,
                        ) != 0
                    {
                        self.maximized_rect =
                            Some((wr.left, wr.top, wr.right - wr.left, wr.bottom - wr.top));
                        SetWindowPos(
                            hwnd,
                            std::ptr::null_mut(),
                            wa.left,
                            wa.top,
                            wa.right - wa.left,
                            wa.bottom - wa.top,
                            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOREPOSITION,
                        );
                    }
                }
            }
        }
    }

    fn draw_titlebar(&mut self, ctx: &egui::Context, p: &Palette) {
        let icon_id = self.icon_tex.id();
        egui::TopBottomPanel::top("mu_titlebar")
            .exact_height(50.0)
            .frame(
                egui::Frame::new()
                    .fill(p.titlebar)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let controls_w = 3.0 * 46.0;
                let drag_rect = egui::Rect::from_min_max(
                    full.min,
                    egui::pos2(full.max.x - controls_w, full.max.y),
                );
                let resp = ui.interact(
                    drag_rect,
                    ui.id().with("mu_title_drag"),
                    egui::Sense::click_and_drag(),
                );
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if self.maximized_rect.is_some() {
                        // Restore first; the next drag can move the window.
                        self.toggle_maximize();
                    } else {
                        ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                }
                if resp.double_clicked() {
                    self.toggle_maximize();
                }

                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(drag_rect.shrink2(egui::vec2(16.0, 0.0))),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 9.0;
                        ui.horizontal_centered(|ui| {
                            let (logo_rect, _) = ui.allocate_exact_size(
                                egui::vec2(28.0, 28.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().image(
                                icon_id,
                                logo_rect,
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                            ui.label(title_text("Microphone Utilities", 15.0, p.text));
                            let vtext = format!("v{}", self.update.current_version);
                            let font = egui::FontId::new(
                                12.0,
                                egui::FontFamily::Proportional,
                            );
                            let galley =
                                ui.painter()
                                    .layout_no_wrap(vtext.clone(), font.clone(), p.muted);
                            let pill = egui::vec2(galley.size().x + 20.0, 24.0);
                            let (prect, _) =
                                ui.allocate_exact_size(pill, egui::Sense::hover());
                            ui.painter().rect(
                                prect,
                                egui::CornerRadius::same(12),
                                p.input,
                                egui::Stroke::new(1.0_f32, p.border_strong),
                                egui::StrokeKind::Inside,
                            );
                            ui.painter().text(
                                prect.center(),
                                egui::Align2::CENTER_CENTER,
                                &vtext,
                                font,
                                p.muted,
                            );
                        });
                    },
                );

                let ctrl_rect = egui::Rect::from_min_max(
                    egui::pos2(full.max.x - controls_w, full.min.y),
                    full.max,
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(ctrl_rect), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if caption_button(
                            ui,
                            p,
                            CaptionIcon::Close,
                            p.close_hover,
                            p.close_hover_fg,
                        )
                        .on_hover_text("Close")
                        .clicked()
                        {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        let maximized = self.maximized_rect.is_some();
                        let (icon, tip) = if maximized {
                            (CaptionIcon::Restore, "Restore")
                        } else {
                            (CaptionIcon::Maximize, "Maximize")
                        };
                        if caption_button(ui, p, icon, p.hover, p.text)
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.toggle_maximize();
                        }
                        let min_tip = if self.cfg.close_to_tray && self.tray_available() {
                            "Minimize to tray"
                        } else {
                            "Minimize"
                        };
                        if caption_button(ui, p, CaptionIcon::Minimize, p.hover, p.text)
                            .on_hover_text(min_tip)
                            .clicked()
                        {
                            self.minimize_window(ctx);
                        }
                    });
                });

                let border_rect = egui::Rect::from_min_max(
                    egui::pos2(full.min.x, full.max.y - 1.0),
                    full.max,
                );
                ui.painter()
                    .rect_filled(border_rect, egui::CornerRadius::ZERO, p.border);
            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, p: &Palette) {
        egui::SidePanel::left("mu_nav")
            .resizable(false)
            .exact_width(236.0)
            .frame(
                egui::Frame::new()
                    .fill(p.panel)
                    .inner_margin(egui::Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| {
                ui.add_space(4.0);
                for (tab, icon, label) in [
                    (Tab::Home, NavIcon::Home, "Home"),
                    (Tab::Features, NavIcon::Features, "Features"),
                    (Tab::Updates, NavIcon::Updates, "Updates"),
                    (Tab::Recommendations, NavIcon::Recommendations, "Recommendations"),
                ] {
                    if nav_item(ui, p, self.tab == tab, icon, label).clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(4.0);
                }
                ui.add_space(8.0);
                sidebar_divider(ui, p);
                ui.add_space(8.0);
                if nav_item(ui, p, self.tab == Tab::Settings, NavIcon::Settings, "Settings").clicked() {
                    self.tab = Tab::Settings;
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(4.0);
                    let file_name = self
                        .profile_path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("profile.toml");
                    let folder = self
                        .profile_path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    ui.label(
                        egui::RichText::new(format!("Profile: {}", file_name))
                            .size(12.0)
                            .color(p.muted),
                    )
                    .on_hover_text(format!("Profile and settings folder:\n{}", folder));
                    ui.add_space(10.0);
                    egui::Frame::new()
                        .fill(p.card)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(egui::CornerRadius::same(13))
                        .inner_margin(egui::Margin::symmetric(12, 11))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 14.0),
                                    egui::Sense::hover(),
                                );
                                let color = if self.live_running {
                                    p.success
                                } else {
                                    p.faint
                                };
                                if self.live_running {
                                    ui.painter().circle_filled(
                                        rect.center(),
                                        6.0,
                                        alpha(p.success, 38),
                                    );
                                }
                                ui.painter().circle_filled(rect.center(), 4.5, color);
                                ui.label(
                                    egui::RichText::new(if self.live_running {
                                        "Processor running"
                                    } else {
                                        "Processor stopped"
                                    })
                                    .size(13.0)
                                    .color(if self.live_running { p.text } else { p.muted }),
                                );
                            });
                        });
                });
            });
    }

    // -----------------------------------------------------------------------
    // Pages
    // -----------------------------------------------------------------------

    fn draw_home(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
    ) {
        page_heading(
            ui,
            p,
            "Voice processing",
            "Control your microphone cleanup and see live status.",
        );

        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 22.0), egui::Sense::hover());
                let dot_color = if self.live_running {
                    p.success
                } else {
                    p.faint
                };
                if self.live_running {
                    ui.painter()
                        .circle_filled(dot_rect.center(), 8.0, alpha(p.success, 32));
                }
                ui.painter().circle_filled(dot_rect.center(), 4.5, dot_color);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.label(title_text(
                        if self.live_running {
                            "Processor is running"
                        } else {
                            "Processor is stopped"
                        },
                        18.0,
                        p.text,
                    ));
                    ui.label(
                        egui::RichText::new(if self.live_running {
                            "Voice cleanup is active in the background."
                        } else {
                            "Pick your devices below, then click Start."
                        })
                        .size(14.0)
                        .color(p.muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let can_stop = self.live_running
                        && self.state.is_installed("ipc-control");
                    let can_start = !self.live_running
                        && self.enroll.is_none()
                        && self.state.is_installed("ipc-control");
                    if secondary_button(ui, p, "Stop", can_stop).clicked() {
                        actions.push(Action::StopProcessor);
                    }
                    if primary_button(ui, p, "Start", can_start).clicked() {
                        actions.push(Action::StartProcessor);
                    }
                });
            });
            if !self.state.is_installed("ipc-control") {
                ui.add_space(10.0);
                ui.colored_label(
                    p.warning,
                    "Install 'Live IPC control' in Features to start and stop voice processing from this app.",
                );
            } else if self.live_running {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(
                        "You can minimize or close this window to the tray at any time. The processor keeps running in the background.",
                    )
                    .size(14.0)
                    .color(p.muted),
                );
            }
            if let Some(msg) = &self.live_message {
                ui.add_space(10.0);
                ui.colored_label(p.warning, msg);
            }
            if let Some(st) = self.live_status.clone() {
                ui.add_space(18.0);
                ui.separator();
                ui.add_space(18.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                let stats: [(&str, String); 8] = [
                    ("Voice probability", format!("{:.0}%", st.voice_prob * 100.0)),
                    ("Input level", format!("{:.1} dBFS", st.rms_dbfs)),
                    ("Output gain", format!("{:.1} dB", st.gain_db)),
                    ("Latency", format!("{:.0} ms", st.lat_ms)),
                    ("DSP time", format!("{:.1} us", st.dsp_us)),
                    ("Buffer", st.buffer.clone()),
                    ("Peak buffer", format!("{}", st.peak_buf)),
                    ("Underruns", format!("{}", st.underruns)),
                ];
                for (row_idx, chunk) in stats.chunks(4).enumerate() {
                    if row_idx > 0 {
                        ui.add_space(10.0);
                    }
                    ui.columns(4, |cols| {
                        for (col_idx, (label, value)) in chunk.iter().enumerate() {
                            stat_tile(&mut cols[col_idx], p, label, value);
                        }
                    });
                }
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                    let bypass_label = if st.bypass {
                        "Bypass: ON"
                    } else {
                        "Bypass: off"
                    };
                    if compact_button(ui, p, bypass_label, true).clicked() {
                        actions.push(Action::Command(vec!["bypass".to_string()]));
                    }
                    let auto_label = if st.auto_level {
                        "Auto-level: ON"
                    } else {
                        "Auto-level: off"
                    };
                    if compact_button(
                        ui,
                        p,
                        auto_label,
                        self.state.is_installed("auto-level"),
                    )
                    .clicked()
                    {
                        self.cfg.auto_level = !st.auto_level;
                        actions.push(Action::Command(vec![
                            "auto-level".to_string(),
                            if st.auto_level { "off" } else { "on" }.to_string(),
                        ]));
                    }
                    let pres_label = if st.presence {
                        "Presence: ON"
                    } else {
                        "Presence: off"
                    };
                    if compact_button(
                        ui,
                        p,
                        pres_label,
                        self.state.is_installed("stereo-presence"),
                    )
                    .clicked()
                    {
                        self.cfg.presence = !st.presence;
                        actions.push(Action::Command(vec![
                            "presence".to_string(),
                            if st.presence { "off" } else { "on" }.to_string(),
                        ]));
                    }
                });
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                    if compact_button(
                        ui,
                        p,
                        "This is me",
                        self.state.is_installed("voice-isolation"),
                    )
                    .clicked()
                    {
                        actions.push(Action::Command(vec!["me".to_string()]));
                    }
                    if compact_button(
                        ui,
                        p,
                        "Not me",
                        self.state.is_installed("voice-isolation"),
                    )
                    .clicked()
                    {
                        actions.push(Action::Command(vec!["not-me".to_string()]));
                    }
                    if compact_button(ui, p, "Reset noise floor", true).clicked() {
                        actions.push(Action::Command(vec!["noise-reset".to_string()]));
                    }
                });
            }
        });

        section_heading(ui, p, "Devices and sound");
        card(ui, p, |ui| {
            if let Some(err) = &self.devices_error {
                ui.colored_label(p.error, err);
            }
            let inputs = self.devices_in.clone();
            let outputs = self.devices_out.clone();
            let mut cfg_input = self.cfg.input.clone();
            let mut cfg_output = self.cfg.output.clone();
            let combo_w = (ui.available_width() - 200.0).clamp(240.0, 500.0);

            egui::Grid::new("mu_device_grid")
                .num_columns(2)
                .spacing([18.0, 14.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Input microphone").size(14.0).color(p.text));
                    let label = cfg_input
                        .clone()
                        .unwrap_or_else(|| "System default".to_string());
                    egui::ComboBox::from_id_salt("mu_input_device")
                        .width(combo_w)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(cfg_input.is_none(), "System default")
                                .clicked()
                            {
                                cfg_input = None;
                            }
                            for name in &inputs {
                                let selected = cfg_input.as_deref() == Some(name.as_str());
                                if ui.selectable_label(selected, name).clicked() {
                                    cfg_input = Some(name.clone());
                                }
                            }
                            if let Some(cur) = &cfg_input {
                                if !inputs.iter().any(|n| n == cur) {
                                    ui.label(format!("Custom: {}", cur));
                                }
                            }
                        });
                    ui.end_row();
                    ui.label(egui::RichText::new("Output (virtual cable)").size(14.0).color(p.text));
                    let label = cfg_output
                        .clone()
                        .unwrap_or_else(|| "System default".to_string());
                    egui::ComboBox::from_id_salt("mu_output_device")
                        .width(combo_w)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(cfg_output.is_none(), "System default")
                                .clicked()
                            {
                                cfg_output = None;
                            }
                            for name in &outputs {
                                let selected =
                                    cfg_output.as_deref() == Some(name.as_str());
                                if ui.selectable_label(selected, name).clicked() {
                                    cfg_output = Some(name.clone());
                                }
                            }
                            if let Some(cur) = &cfg_output {
                                if !outputs.iter().any(|n| n == cur) {
                                    ui.label(format!("Custom: {}", cur));
                                }
                            }
                        });
                    ui.end_row();
                });
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if compact_button(ui, p, "Refresh device list", true).clicked() {
                    actions.push(Action::RefreshDevices);
                }
                tip_bubble(ui, p, DEVICE_TIP);
            });
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(16.0);
            ui.spacing_mut().slider_width = 210.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(156.0, 34.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(egui::RichText::new("Voice gain").size(14.0).color(p.text));
                    },
                );
                ui.add_sized(
                    [96.0, 34.0],
                    egui::DragValue::new(&mut self.cfg.gain_db)
                        .range(-120.0..=120.0)
                        .speed(0.5)
                        .suffix(" dB"),
                );
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(156.0, 34.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(egui::RichText::new("Isolation").size(14.0).color(p.text));
                    },
                );
                ui.add(
                    egui::Slider::new(&mut self.cfg.isolation, 0.0..=1.0)
                        .fixed_decimals(2),
                );
            });
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(156.0, 34.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new("Presence strength")
                                .size(14.0)
                                .color(p.text),
                        );
                    },
                );
                ui.add(
                    egui::Slider::new(&mut self.cfg.presence_strength, 0.0..=1.0)
                        .fixed_decimals(2),
                );
            });
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 32.0;
                ui.add_enabled(
                    self.state.is_installed("auto-level"),
                    egui::Checkbox::new(&mut self.cfg.auto_level, "Auto-level (AGC)"),
                );
                ui.add_enabled(
                    self.state.is_installed("stereo-presence"),
                    egui::Checkbox::new(&mut self.cfg.presence, "Stereo presence"),
                );
            });
            ui.add_space(18.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if primary_button(ui, p, "Save and apply", true).clicked() {
                    actions.push(Action::ApplySound);
                }
                if self.cfg.gain_db.abs() > 24.0 {
                    ui.colored_label(
                        p.warning,
                        "High gain can amplify background noise; the limiter protects peaks.",
                    );
                }
            });
            if !self.state.is_installed("auto-level")
                || !self.state.is_installed("stereo-presence")
                || !self.state.is_installed("voice-isolation")
            {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "Some controls are disabled because their feature modules are not installed.",
                    )
                    .size(13.0)
                    .color(p.muted),
                );
            }
            self.cfg.input = cfg_input;
            self.cfg.output = cfg_output;
        });

        section_heading(ui, p, "Voice profile");
        card(ui, p, |ui| {
            if self.enroll.is_some() {
                if let Some(job) = &self.enroll {
                    let total = (job.seconds + 3) as f32;
                    let elapsed = job.started.elapsed().as_secs_f32();
                    let frac = (elapsed / total).clamp(0.0, 1.0);
                    ui.label(title_text(
                        "Recording your voice... keep talking normally.",
                        16.0,
                        p.text,
                    ));
                    ui.add_space(12.0);
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .show_percentage()
                            .fill(p.accent),
                    );
                    ui.label(format!(
                        "About {:.0} seconds remaining.",
                        (total - elapsed).max(0.0)
                    ));
                }
            } else {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    ui.allocate_ui_with_layout(
                        egui::vec2(156.0, 34.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(
                                egui::RichText::new("Sample length")
                                    .size(14.0)
                                    .color(p.text),
                            );
                        },
                    );
                    let mut seconds = self.enroll_seconds;
                    ui.add_enabled_ui(self.enroll.is_none(), |ui| {
                        ui.add(
                            egui::DragValue::new(&mut seconds)
                                .range(5..=60)
                                .suffix(" s"),
                        );
                    });
                    self.enroll_seconds = seconds;
                    let can_enroll =
                        self.state.is_installed("voice-isolation") && !self.live_running;
                    if primary_button(ui, p, "Enroll my voice", can_enroll).clicked() {
                        actions.push(Action::StartEnroll);
                    }
                    if self.live_running {
                        ui.label(
                            egui::RichText::new("Stop the processor before enrolling.")
                                .size(13.0)
                                .color(p.muted),
                        );
                    } else if !self.state.is_installed("voice-isolation") {
                        ui.label(
                            egui::RichText::new("Voice isolation is not installed.")
                                .size(13.0)
                                .color(p.muted),
                        );
                    }
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(
                        "Speak naturally for the chosen time. This builds your pitch and voice profile for better isolation.",
                    )
                    .size(14.0)
                    .color(p.muted),
                );
            }
            ui.add_space(16.0);
            ui.separator();
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if self.profile_trained {
                    egui::Frame::new()
                        .fill(p.success_bg)
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 5))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("Voice profile is trained.")
                                    .size(14.0)
                                    .color(p.success),
                            );
                        });
                } else {
                    egui::Frame::new()
                        .fill(p.input)
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(
                                    "No trained voice profile yet. Use Enroll my voice for best isolation.",
                                )
                                .size(14.0)
                                .color(p.warning),
                            );
                        });
                }
            });
            let profile_details: Vec<&str> = self
                .profile_summary
                .lines()
                .filter(|line| !line.starts_with("Voice profile:"))
                .collect();
            if !profile_details.is_empty() {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(profile_details.join("\n"))
                        .monospace()
                        .size(13.0)
                        .color(p.muted),
                )
                .on_hover_text(format!("Profile file:\n{}", self.profile_path.display()));
            }
        });
    }

    fn draw_features(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
        rec_ids: &[String],
    ) {
        let now = features::now_unix();
        page_heading(
            ui,
            p,
            "Features",
            "Install or uninstall feature modules. The running processor picks up changes within about a second.",
        );
        for f in features::catalog() {
            let installed = self.state.is_installed(f.id);
            card(ui, p, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(title_text(f.name, 17.0, p.text));
                    ui.label(
                        egui::RichText::new(format!("({})", f.id))
                            .size(12.0)
                            .color(p.muted),
                    );
                    if f.core {
                        badge(ui, p, "Core", p.input, p.muted);
                    }
                    if installed {
                        badge(ui, p, "Installed", p.success_bg, p.success);
                    }
                    if !installed {
                        badge(ui, p, "Not installed", p.input, p.muted);
                    }
                    if !f.available {
                        badge(ui, p, "Not available in this build", p.input, p.muted);
                    }
                    if rec_ids.iter().any(|id| id == f.id) {
                        badge(ui, p, "Unused", p.input, p.warning);
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(f.description)
                        .size(14.0)
                        .color(p.muted),
                );
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if installed {
                        let last = self
                            .state
                            .last_used
                            .get(f.id)
                            .copied()
                            .unwrap_or(now);
                        ui.label(
                            egui::RichText::new(format!(
                                "Last used {}.",
                                features::format_age(now, last)
                            ))
                            .size(13.0)
                            .color(p.muted),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if secondary_button(ui, p, "Uninstall", true).clicked() {
                                    actions.push(Action::UninstallFeature(f.id.to_string()));
                                }
                            },
                        );
                    } else if f.available {
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if primary_button(ui, p, "Install", true).clicked() {
                                    actions.push(Action::InstallFeature(f.id.to_string()));
                                }
                            },
                        );
                    }
                });
            });
            ui.add_space(18.0);
        }
    }

    fn draw_updates(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let now = features::now_unix();
        page_heading(
            ui,
            p,
            "Updates",
            "Keep Microphone Utilities up to date from GitHub Releases.",
        );
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.label(title_text("Update status", 17.0, p.text));
                if let Some(v) = &self.update.latest_version {
                    ui.label(
                        egui::RichText::new(format!("Latest release: v{}", v))
                            .size(13.0)
                            .color(p.muted),
                    );
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                if self.update.busy() {
                    ui.spinner();
                }
                ui.label(
                    egui::RichText::new(&self.update.message)
                        .size(14.0)
                        .color(if self.update.busy() { p.accent } else { p.text }),
                );
            });
            if let Some(v) = &self.update.pending_version {
                ui.add_space(12.0);
                egui::Frame::new()
                    .fill(p.success_bg)
                    .stroke(egui::Stroke::new(1.0_f32, alpha(p.success, 110)))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(format!(
                                "Update v{} is downloaded and staged. It installs using the timing below.",
                                v
                            ))
                            .size(13.0)
                            .color(p.text),
                        );
                    });
            }
            if let Some(ts) = self.update.last_checked {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Last checked: {}",
                        features::format_age(now, ts)
                    ))
                    .size(13.0)
                    .color(p.muted),
                );
            }
            let auto_feature = self.state.is_installed("auto-update");
            if !auto_feature {
                ui.add_space(4.0);
                ui.colored_label(
                    p.warning,
                    "Install the 'Automatic updates' feature on the Features page to check for updates and change update settings.",
                );
            }
            ui.add_space(16.0);
            let busy = self.update.busy();
            if primary_button(
                ui,
                p,
                "Check for updates",
                auto_feature && !busy,
            )
            .clicked()
            {
                actions.push(Action::CheckUpdates);
            }
        });

        section_heading(ui, p, "Update preferences");
        card(ui, p, |ui| {
            let mut auto = self.update.auto_update;
            let mut chosen = self.update.update_mode.clone();
            let auto_feature = self.state.is_installed("auto-update");
            if toggle_row(
                ui,
                p,
                auto,
                auto_feature,
                "Check for updates automatically",
                "Look at GitHub Releases for new versions while the app is open.",
            )
            .clicked()
            {
                auto = !auto;
            }
            ui.add_space(16.0);
            ui.add_enabled_ui(auto_feature, |ui| {
                ui.label(
                    egui::RichText::new("When to install an update:")
                        .size(14.0)
                        .color(p.text),
                );
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                for (id, label, _desc) in &self.update.modes {
                    ui.radio_value(&mut chosen, id.clone(), label.clone());
                }
            });
            if let Some((_, _, desc)) = self
                .update
                .modes
                .iter()
                .find(|(id, _, _)| *id == chosen)
            {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(desc)
                        .size(14.0)
                        .color(p.muted),
                );
            }
            if auto != self.update.auto_update || chosen != self.update.update_mode {
                actions.push(Action::SaveUpdate {
                    auto_update: if auto != self.update.auto_update {
                        Some(auto)
                    } else {
                        None
                    },
                    update_mode: if chosen != self.update.update_mode {
                        Some(chosen)
                    } else {
                        None
                    },
                });
            }
        });
    }

    fn draw_recommendations(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
        recs: &[features::Recommendation],
    ) {
        page_heading(
            ui,
            p,
            "Uninstall recommendations",
            "Uninstalling removes a feature module and turns off its related settings.",
        );
        if !recs.is_empty() {
            for r in recs {
                card(ui, p, |ui| {
                    ui.label(title_text(
                        &format!("Uninstall unused feature: {}?", r.name),
                        17.0,
                        p.text,
                    ));
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(format!("Not used for {} days.", r.days_unused))
                            .size(14.0)
                            .color(p.muted),
                    );
                    ui.add_space(12.0);
                    if secondary_button(ui, p, "Uninstall", true).clicked() {
                        actions.push(Action::UninstallFeature(r.id.clone()));
                    }
                });
                ui.add_space(18.0);
            }
        }
        card(ui, p, |ui| {
            ui.label(title_text("Recommendation settings", 17.0, p.text));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(
                    "Choose when the app suggests removing unused modules. Changes save automatically.",
                )
                .size(14.0)
                .color(p.muted),
            );
            ui.add_space(14.0);
            let rec_enabled = self.rec_enabled;
            let mut changed = false;
            if toggle_row(
                ui,
                p,
                rec_enabled,
                true,
                "Recommend uninstalling unused features",
                "Suggest feature modules that were not used for a long time.",
            )
            .clicked()
            {
                self.rec_enabled = !rec_enabled;
                changed = true;
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(egui::RichText::new("Unused after").size(14.0).color(p.text));
                let days_resp = ui.add_enabled(
                    rec_enabled,
                    egui::DragValue::new(&mut self.rec_days)
                        .range(1..=3650)
                        .suffix(" days without use"),
                );
                if days_resp.changed() {
                    // Do not write the profile on every drag tick: mark dirty
                    // while dragging and save once on release (or immediately
                    // for keyboard edits).
                    self.rec_days_dirty = true;
                    if !days_resp.dragged() {
                        changed = true;
                    }
                }
                if days_resp.drag_stopped() && self.rec_days_dirty {
                    self.rec_days_dirty = false;
                    changed = true;
                }
            });
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new("Never recommend uninstalling:")
                    .size(14.0)
                    .color(p.text),
            );
            ui.add_space(6.0);
            for f in features::catalog() {
                if f.available && !f.core && self.state.is_installed(f.id) {
                    let flag = self.never.entry(f.id.to_string()).or_insert(false);
                    if ui
                        .add_enabled(rec_enabled, egui::Checkbox::new(flag, f.name))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.add_space(2.0);
                }
            }
            if changed {
                let never: Vec<String> = self
                    .never
                    .iter()
                    .filter(|(_, checked)| **checked)
                    .map(|(id, _)| id.clone())
                    .collect();
                actions.push(Action::AutoSaveRecommendations {
                    enabled: self.rec_enabled,
                    days: self.rec_days,
                    never,
                });
            }
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                if secondary_button(
                    ui,
                    p,
                    "Turn off recommendations",
                    self.rec_enabled,
                )
                .clicked()
                {
                    actions.push(Action::DisableRecommendations);
                }
            });
        });
    }

    fn draw_settings(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
    ) {
        page_heading(
            ui,
            p,
            "Settings",
            "Appearance, startup, and background behavior.",
        );

        card(ui, p, |ui| {
            ui.label(title_text("Theme", 17.0, p.text));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(
                    "Choose how the app looks. System follows your Windows app theme.",
                )
                .size(14.0)
                .color(p.muted),
            );
            ui.add_space(14.0);
            let current = self.cfg.theme.clone();
            let theme_w = ((ui.available_width() - 24.0) / 3.0).max(140.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let system_preview = if p.dark {
                    ThemePreview::Dark
                } else {
                    ThemePreview::Light
                };
                for (id, title, desc, preview) in [
                    ("system", "System", "Follow Windows", system_preview),
                    ("light", "Light", "Bright surfaces", ThemePreview::Light),
                    ("dark", "Dark", "Low light", ThemePreview::Dark),
                ] {
                    let selected = current == id;
                    if theme_choice(ui, p, theme_w, selected, title, desc, preview).clicked() {
                        actions.push(Action::SetTheme(id.to_string()));
                    }
                }
            });
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text("Window and tray", 17.0, p.text));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new("Control what happens when you minimize or close the app window.")
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(16.0);
            let tray_ok = self.tray_available();
            if toggle_row(
                ui,
                p,
                self.cfg.close_to_tray,
                tray_ok,
                "Minimize to tray when I minimize or close the window",
                "The app window closes to free UI memory, while the tray icon and audio processor stay available. Turn this off to use the taskbar and close the window normally.",
            )
            .clicked()
            {
                actions.push(Action::SetCloseToTray(!self.cfg.close_to_tray));
            }
            if !tray_ok {
                ui.add_space(8.0);
                ui.colored_label(
                    p.warning,
                    "Install 'System tray controls' on the Features page to use tray mode.",
                );
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text("Start with Windows", 17.0, p.text));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new("Choose what runs when you sign in. No app window opens at sign-in.")
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            let current = self.startup_mode;
            let options: [(Option<StartupMode>, &str, &str); 3] = [
                (
                    None,
                    "Off",
                    "Do not start anything at sign-in.",
                ),
                (
                    Some(StartupMode::Core),
                    "Core only - no tray icon",
                    "Runs the audio processor in the background. No window and no tray icon.",
                ),
                (
                    Some(StartupMode::Tray),
                    "Core with tray icon",
                    "Runs the audio processor and shows a lightweight tray icon for quick controls.",
                ),
            ];
            for (mode_opt, title, desc) in options {
                let selected = match (current, mode_opt) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                };
                let id = mode_opt.map(|m| m.id()).unwrap_or("off");
                if choice_row(ui, p, selected, title, desc).clicked() {
                    actions.push(Action::SetStartupMode(id.to_string()));
                }
                ui.add_space(8.0);
            }
            if !self.state.is_installed("autostart") {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("Selecting a mode installs the 'Logon auto-start' feature.")
                        .size(13.0)
                        .color(p.muted),
                );
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text("About", 17.0, p.text));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(format!(
                    "Microphone Utilities v{}. Background voice isolation, auto-leveling, and stereo presence.",
                    self.update.current_version
                ))
                .size(14.0)
                .color(p.muted),
            );
            ui.add_space(8.0);
            let folder = self
                .profile_path
                .parent()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("Profile and settings folder: {}", folder))
                        .size(13.0)
                        .monospace()
                        .color(p.muted),
                )
                .wrap(),
            );
        });
    }
}

// ---------------------------------------------------------------------------
// Painting helpers
// ---------------------------------------------------------------------------

fn stat_tile(ui: &mut egui::Ui, p: &Palette, label: &str, value: &str) {
    egui::Frame::new()
        .fill(p.input)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(42.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(label).size(12.0).color(p.muted),
                )
                .truncate(),
            );
            ui.add_space(3.0);
            ui.add(egui::Label::new(title_text(value, 19.0, p.text)).truncate());
        });
}

fn tip_bubble(ui: &mut egui::Ui, p: &Palette, tip: &str) -> egui::Response {
    let font = display_font(12.0);
    let galley = ui
        .painter()
        .layout_no_wrap("Tip".to_string(), font.clone(), p.muted);
    let size = egui::vec2(24.0 + galley.size().x + 12.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let hovered = resp.hovered();
    let fill = if hovered { p.accent_soft } else { p.input };
    let stroke_color = if hovered { p.accent } else { p.border_strong };
    let fg = if hovered { p.accent } else { p.muted };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(14),
        fill,
        egui::Stroke::new(1.0_f32, stroke_color),
        egui::StrokeKind::Inside,
    );
    let ic = egui::pos2(rect.min.x + 13.0, rect.center().y);
    painter.circle_stroke(ic, 6.2, egui::Stroke::new(1.4_f32, fg));
    painter.circle_filled(egui::pos2(ic.x, ic.y - 2.8), 0.95, fg);
    painter.line_segment(
        [egui::pos2(ic.x, ic.y - 0.7), egui::pos2(ic.x, ic.y + 2.9)],
        egui::Stroke::new(1.4_f32, fg),
    );
    painter.text(
        egui::pos2(rect.min.x + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Tip",
        font,
        fg,
    );
    let tip = tip.to_string();
    let text_color = p.text;
    resp.on_hover_ui(move |ui| {
        ui.set_max_width(310.0);
        ui.label(
            egui::RichText::new(&tip)
                .size(13.0)
                .color(text_color),
        );
    })
}

fn card<R>(ui: &mut egui::Ui, p: &Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(p.card)
        .stroke(egui::Stroke::new(1.0_f32, p.border))
        .corner_radius(egui::CornerRadius::same(16))
        .inner_margin(egui::Margin::symmetric(24, 22))
        .shadow(p.card_shadow())
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn page_heading(ui: &mut egui::Ui, p: &Palette, title: &str, subtitle: &str) {
    ui.label(title_text(title, 28.0, p.text));
    ui.add_space(5.0);
    ui.label(
        egui::RichText::new(subtitle)
            .size(15.0)
            .color(p.muted),
    );
    ui.add_space(22.0);
}

fn section_heading(ui: &mut egui::Ui, p: &Palette, title: &str) {
    ui.add_space(26.0);
    ui.label(title_text(title, 17.0, p.text));
    ui.add_space(12.0);
}

fn badge(ui: &mut egui::Ui, p: &Palette, text: &str, fill: egui::Color32, fg: egui::Color32) {
    let _ = p;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(11))
        .inner_margin(egui::Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(12.0).color(fg));
        });
}

fn primary_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    enabled: bool,
) -> egui::Response {
    styled_button(ui, p, label, true, enabled)
}

fn secondary_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    enabled: bool,
) -> egui::Response {
    styled_button(ui, p, label, false, enabled)
}

fn styled_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    primary: bool,
    enabled: bool,
) -> egui::Response {
    styled_button_sized(ui, p, label, primary, enabled, 40.0, 14.0, 36.0, 84.0)
}

/// Compact secondary button used for inline actions and live toggles.
fn compact_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    enabled: bool,
) -> egui::Response {
    styled_button_sized(ui, p, label, false, enabled, 34.0, 13.0, 28.0, 64.0)
}

fn styled_button_sized(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    primary: bool,
    enabled: bool,
    height: f32,
    font_size: f32,
    padding_x: f32,
    min_width: f32,
) -> egui::Response {
    let font = display_font(font_size);
    let text_color = if !enabled {
        p.muted
    } else if primary {
        p.on_accent
    } else {
        p.text
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), text_color);
    let size = egui::vec2((galley.size().x + padding_x).max(min_width), height);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let fill = if primary {
        if !enabled {
            alpha(p.accent, 70)
        } else if resp.hovered() {
            p.accent_hover
        } else {
            p.accent
        }
    } else if !enabled {
        p.input
    } else if resp.hovered() {
        p.hover
    } else {
        p.input
    };
    let stroke_color = if primary {
        egui::Color32::TRANSPARENT
    } else if !enabled {
        p.border
    } else if resp.hovered() {
        p.accent
    } else {
        p.border_strong
    };
    let radius = if height <= 32.0 { 9 } else { 10 };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(radius),
        fill,
        egui::Stroke::new(1.0_f32, stroke_color),
        egui::StrokeKind::Inside,
    );
    if primary && enabled {
        // Subtle top highlight gives primary buttons a polished, raised look.
        let hi = egui::Rect::from_min_max(
            egui::pos2(rect.min.x + 1.0, rect.min.y + 1.0),
            egui::pos2(rect.max.x - 1.0, rect.min.y + 1.5),
        );
        painter.rect_filled(
            hi,
            egui::CornerRadius::same(1),
            egui::Color32::from_white_alpha(42),
        );
    }
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        text_color,
    );
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn sidebar_divider(ui: &mut egui::Ui, p: &Palette) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let width = (ui.available_width() - 8.0).max(1.0);
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(width, 1.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(rect, egui::CornerRadius::ZERO, p.border);
    });
}

#[derive(Clone, Copy)]
enum NavIcon {
    Home,
    Features,
    Updates,
    Recommendations,
    Settings,
}

fn draw_nav_icon(
    painter: &egui::Painter,
    icon: NavIcon,
    center: egui::Pos2,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.8_f32, color);
    match icon {
        NavIcon::Home => {
            let roof = vec![
                center + egui::vec2(-7.2, -0.4),
                center + egui::vec2(0.0, -6.9),
                center + egui::vec2(7.2, -0.4),
            ];
            painter.add(egui::Shape::line(roof, stroke));
            let walls = vec![
                center + egui::vec2(-5.2, -1.8),
                center + egui::vec2(-5.2, 6.6),
                center + egui::vec2(5.2, 6.6),
                center + egui::vec2(5.2, -1.8),
            ];
            painter.add(egui::Shape::line(walls, stroke));
            let door = vec![
                center + egui::vec2(-1.9, 6.6),
                center + egui::vec2(-1.9, 1.7),
                center + egui::vec2(1.9, 1.7),
                center + egui::vec2(1.9, 6.6),
            ];
            painter.add(egui::Shape::line(door, stroke));
        }
        NavIcon::Features => {
            for (x, y) in [(-5.7, -5.7), (5.7, -5.7), (-5.7, 5.7), (5.7, 5.7)] {
                painter.rect_stroke(
                    egui::Rect::from_center_size(
                        center + egui::vec2(x, y),
                        egui::vec2(7.4, 7.4),
                    ),
                    egui::CornerRadius::same(2),
                    stroke,
                    egui::StrokeKind::Inside,
                );
            }
        }
        NavIcon::Updates => {
            // Circular refresh arrow: one continuous 295-degree arc with a
            // joined corner arrowhead at the top-right (same geometry as the
            // web preview icon) so the arrowhead never floats off the arc.
            let radius = 7.1_f32;
            let mut pts = Vec::new();
            let start = 0.35_f32;
            let sweep = 5.15_f32;
            for i in 0..=40 {
                let a = start + sweep * (i as f32 / 40.0);
                pts.push(center + egui::vec2(a.cos() * radius, a.sin() * radius));
            }
            let arc_end = *pts.last().unwrap_or(&center);
            let corner = center + egui::vec2(8.0, -1.7);
            painter.add(egui::Shape::line(pts, stroke));
            painter.line_segment([arc_end, corner], stroke);
            painter.line_segment([center + egui::vec2(8.0, -6.1), corner], stroke);
            painter.line_segment([corner, center + egui::vec2(3.7, -1.7)], stroke);
        }
        NavIcon::Recommendations => {
            let mut pts = Vec::new();
            for i in 0..10 {
                let angle = -std::f32::consts::FRAC_PI_2
                    + i as f32 * std::f32::consts::PI / 5.0;
                let r = if i % 2 == 0 { 7.4 } else { 3.4 };
                pts.push(center + egui::vec2(angle.cos() * r, angle.sin() * r));
            }
            pts.push(pts[0]);
            painter.add(egui::Shape::line(pts, stroke));
        }
        NavIcon::Settings => {
            // Clean 8-tooth cog outline with a center hole. Drawing it as one
            // closed polygon avoids the double-ring look of separate spokes.
            let mut pts = Vec::new();
            let tooth_half = 0.18_f32;
            let valley_half = std::f32::consts::PI / 8.0;
            for i in 0..8 {
                let base = i as f32 * std::f32::consts::PI / 4.0;
                for (delta, r) in [
                    (-valley_half, 6.1),
                    (-tooth_half, 8.0),
                    (tooth_half, 8.0),
                    (valley_half, 6.1),
                ] {
                    let a = base + delta;
                    pts.push(center + egui::vec2(a.cos() * r, a.sin() * r));
                }
            }
            pts.push(pts[0]);
            painter.add(egui::Shape::line(pts, stroke));
            painter.circle_stroke(center, 2.5, egui::Stroke::new(1.7_f32, color));
        }
    }
}
fn nav_item(
    ui: &mut egui::Ui,
    p: &Palette,
    selected: bool,
    icon: NavIcon,
    label: &str,
) -> egui::Response {
    let height = 42.0;
    let width = ui.available_width();
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hovered = resp.hovered();
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, egui::CornerRadius::same(11), p.accent_soft);
        let bar = egui::Rect::from_min_size(
            rect.min + egui::vec2(0.0, 11.0),
            egui::vec2(3.0, height - 22.0),
        );
        painter.rect_filled(bar, egui::CornerRadius::same(2), p.accent);
    } else if hovered {
        painter.rect_filled(rect, egui::CornerRadius::same(11), p.hover);
    }
    let color = if selected { p.accent } else { p.text };
    let icon_color = if selected { p.accent } else { p.muted };
    let icon_center = egui::pos2(rect.min.x + 22.0, rect.center().y);
    draw_nav_icon(painter, icon, icon_center, icon_color);
    // Keep the exact same semibold font in both states. Changing the font on
    // selection made the label and icon row look like it shifted sideways.
    painter.text(
        egui::pos2(rect.min.x + 40.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        display_font(14.0),
        color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[derive(Clone, Copy)]
enum CaptionIcon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

fn caption_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: CaptionIcon,
    hover_fill: egui::Color32,
    hover_fg: egui::Color32,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(46.0, 50.0), egui::Sense::click());
    let hovered = resp.hovered();
    let fg = if hovered { hover_fg } else { p.muted };
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, egui::CornerRadius::ZERO, hover_fill);
    }
    let c = rect.center();
    let stroke = egui::Stroke::new(1.4_f32, fg);
    match icon {
        CaptionIcon::Minimize => {
            painter.line_segment(
                [
                    egui::pos2(c.x - 5.0, c.y),
                    egui::pos2(c.x + 5.0, c.y),
                ],
                stroke,
            );
        }
        CaptionIcon::Maximize => {
            painter.rect_stroke(
                egui::Rect::from_center_size(c, egui::vec2(10.0, 10.0)),
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
        }
        CaptionIcon::Restore => {
            let front = egui::Rect::from_min_size(
                egui::pos2(c.x - 5.0, c.y - 3.0),
                egui::vec2(8.0, 8.0),
            );
            let back = egui::Rect::from_min_size(
                egui::pos2(c.x - 3.0, c.y - 5.0),
                egui::vec2(8.0, 8.0),
            );
            painter.rect_stroke(
                back,
                egui::CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    egui::pos2(front.min.x, front.min.y),
                    egui::pos2(front.max.x, front.min.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(front.min.x, front.min.y),
                    egui::pos2(front.min.x, front.max.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(front.max.x, front.min.y),
                    egui::pos2(front.max.x, front.max.y),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(front.min.x, front.max.y),
                    egui::pos2(front.max.x, front.max.y),
                ],
                stroke,
            );
        }
        CaptionIcon::Close => {
            painter.line_segment(
                [
                    egui::pos2(c.x - 4.5, c.y - 4.5),
                    egui::pos2(c.x + 4.5, c.y + 4.5),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(c.x + 4.5, c.y - 4.5),
                    egui::pos2(c.x - 4.5, c.y + 4.5),
                ],
                stroke,
            );
        }
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[derive(Clone, Copy)]
enum ThemePreview {
    Light,
    Dark,
}

fn theme_choice(
    ui: &mut egui::Ui,
    p: &Palette,
    width: f32,
    selected: bool,
    title: &str,
    desc: &str,
    preview: ThemePreview,
) -> egui::Response {
    let height = 120.0;
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hovered = resp.hovered();
    let fill = if selected {
        p.accent_soft
    } else if hovered {
        p.hover
    } else {
        p.input
    };
    let stroke = egui::Stroke::new(
        if selected { 1.5_f32 } else { 1.0_f32 },
        if selected { p.accent } else { p.border },
    );
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(14),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let (prev_bg, prev_panel, prev_border, prev_accent, prev_line) = match preview {
        ThemePreview::Light => (
            egui::Color32::from_rgb(245, 246, 250),
            egui::Color32::WHITE,
            egui::Color32::from_rgb(229, 232, 240),
            egui::Color32::from_rgb(79, 70, 229),
            egui::Color32::from_rgb(211, 217, 230),
        ),
        ThemePreview::Dark => (
            egui::Color32::from_rgb(11, 14, 21),
            egui::Color32::from_rgb(21, 26, 38),
            egui::Color32::from_rgb(35, 42, 58),
            egui::Color32::from_rgb(124, 131, 255),
            egui::Color32::from_rgb(49, 58, 79),
        ),
    };
    let preview_rect = egui::Rect::from_min_size(
        rect.min + egui::vec2(10.0, 10.0),
        egui::vec2(rect.width() - 20.0, 54.0),
    );
    painter.rect(
        preview_rect,
        egui::CornerRadius::same(9),
        prev_bg,
        egui::Stroke::new(1.0_f32, prev_border),
        egui::StrokeKind::Inside,
    );
    let side_w = preview_rect.width() * 0.27;
    let side_rect = egui::Rect::from_min_size(
        preview_rect.min,
        egui::vec2(side_w, preview_rect.height()),
    );
    painter.rect_filled(
        side_rect,
        egui::CornerRadius {
            nw: 8,
            ne: 0,
            sw: 8,
            se: 0,
        },
        prev_panel,
    );
    painter.line_segment(
        [
            egui::pos2(side_rect.max.x, side_rect.min.y + 1.0),
            egui::pos2(side_rect.max.x, side_rect.max.y - 1.0),
        ],
        egui::Stroke::new(1.0_f32, prev_border),
    );
    let sx = side_rect.min.x + 7.0;
    let sy = side_rect.min.y + 8.0;
    painter.rect(
        egui::Rect::from_min_size(egui::pos2(sx, sy), egui::vec2(7.0, 7.0)),
        egui::CornerRadius::same(2),
        prev_accent,
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(sx, sy + 12.0), egui::vec2((side_w - 15.0).max(6.0), 3.0)),
        egui::CornerRadius::same(2),
        prev_accent,
    );
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(sx, sy + 19.0), egui::vec2((side_w - 20.0).max(6.0), 3.0)),
        egui::CornerRadius::same(2),
        alpha(prev_line, 190),
    );
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(sx, sy + 25.0), egui::vec2((side_w - 17.0).max(6.0), 3.0)),
        egui::CornerRadius::same(2),
        alpha(prev_line, 190),
    );
    let main_x = side_rect.max.x + 8.0;
    let main_right = preview_rect.max.x - 8.0;
    let main_w = (main_right - main_x).max(10.0);
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(main_x, preview_rect.min.y + 8.0), egui::vec2(main_w * 0.42, 4.0)),
        egui::CornerRadius::same(2),
        alpha(prev_line, 230),
    );
    let card1 = egui::Rect::from_min_max(
        egui::pos2(main_x, preview_rect.min.y + 16.0),
        egui::pos2(main_right, preview_rect.min.y + 32.0),
    );
    let card2 = egui::Rect::from_min_max(
        egui::pos2(main_x, preview_rect.min.y + 35.0),
        egui::pos2(main_right, preview_rect.min.y + 42.0),
    );
    for card_rect in [card1, card2] {
        painter.rect(
            card_rect,
            egui::CornerRadius::same(4),
            prev_panel,
            egui::Stroke::new(1.0_f32, prev_border),
            egui::StrokeKind::Inside,
        );
    }

    let meta_y = preview_rect.max.y + 12.0;
    painter.text(
        egui::pos2(rect.min.x + 12.0, meta_y + 8.0),
        egui::Align2::LEFT_CENTER,
        title,
        display_font(14.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.min.x + 12.0, meta_y + 26.0),
        egui::Align2::LEFT_CENTER,
        desc,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        p.muted,
    );
    let check_center = egui::pos2(rect.max.x - 18.0, meta_y + 8.0);
    if selected {
        painter.circle_filled(check_center, 8.5, p.accent);
        let c = check_center;
        painter.line_segment(
            [c + egui::vec2(-4.0, 0.2), c + egui::vec2(-1.2, 3.0)],
            egui::Stroke::new(2.0_f32, p.on_accent),
        );
        painter.line_segment(
            [c + egui::vec2(-1.2, 3.0), c + egui::vec2(4.2, -3.0)],
            egui::Stroke::new(2.0_f32, p.on_accent),
        );
    } else {
        painter.circle_stroke(
            check_center,
            8.5,
            egui::Stroke::new(1.4_f32, p.border_strong),
        );
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// A full-width switch row with a modern sliding toggle and wrapped description.
/// Returns a clickable response over the whole row.
fn toggle_row(
    ui: &mut egui::Ui,
    p: &Palette,
    on: bool,
    enabled: bool,
    title: &str,
    desc: &str,
) -> egui::Response {
    let width = ui.available_width();
    let pad_x = 16.0;
    let switch_w = 42.0;
    let switch_h = 24.0;
    let text_w = (width - pad_x * 2.0 - switch_w - 20.0).max(140.0);
    let title_galley = ui
        .painter()
        .layout_no_wrap(title.to_string(), display_font(14.0), p.text);
    let desc_galley = ui.painter().layout(
        desc.to_string(),
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        p.muted,
        text_w,
    );
    let title_h = title_galley.size().y;
    let desc_h = desc_galley.size().y;
    let height = (16.0 + title_h + 4.0 + desc_h + 16.0).max(68.0);
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), sense);
    let hovered = enabled && resp.hovered();
    let fill = if hovered { p.hover } else { p.input };
    let stroke = if hovered { p.border_strong } else { p.border };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(12),
        fill,
        egui::Stroke::new(1.0_f32, stroke),
        egui::StrokeKind::Inside,
    );
    let text_left = rect.min.x + pad_x;
    let ty = rect.min.y + (height - (title_h + 4.0 + desc_h)) * 0.5;
    painter.galley(
        egui::pos2(text_left, ty),
        title_galley,
        if enabled { p.text } else { p.muted },
    );
    painter.galley(
        egui::pos2(text_left, ty + title_h + 4.0),
        desc_galley,
        p.muted,
    );
    let switch_rect = egui::Rect::from_min_size(
        egui::pos2(
            rect.max.x - pad_x - switch_w,
            rect.center().y - switch_h * 0.5,
        ),
        egui::vec2(switch_w, switch_h),
    );
    let t = ui
        .ctx()
        .animate_bool_with_time(resp.id.with("mu_toggle"), on && enabled, 0.16);
    let track = if t > 0.5 {
        if enabled {
            p.accent
        } else {
            alpha(p.accent, 70)
        }
    } else {
        p.border_strong
    };
    painter.rect_filled(
        switch_rect,
        egui::CornerRadius::same(12),
        track,
    );
    let knob_x = switch_rect.min.x + 3.0 + t * (switch_w - 6.0 - 18.0) + 9.0;
    let knob_center = egui::pos2(knob_x, switch_rect.center().y);
    painter.circle_filled(knob_center, 10.0, egui::Color32::from_black_alpha(36));
    painter.circle_filled(knob_center, 9.0, egui::Color32::WHITE);
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn choice_row(
    ui: &mut egui::Ui,
    p: &Palette,
    selected: bool,
    title: &str,
    desc: &str,
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, 68.0), egui::Sense::click());
    let hovered = resp.hovered();
    let fill = if selected {
        p.accent_soft
    } else if hovered {
        p.hover
    } else {
        p.input
    };
    let stroke = egui::Stroke::new(
        if selected { 1.4_f32 } else { 1.0_f32 },
        if selected { p.accent } else if hovered { p.accent } else { p.border },
    );
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(12),
        fill,
        stroke,
        egui::StrokeKind::Inside,
    );
    let center = egui::pos2(rect.min.x + 22.0, rect.center().y);
    painter.circle_stroke(
        center,
        8.5,
        egui::Stroke::new(
            1.5_f32,
            if selected { p.accent } else { p.border_strong },
        ),
    );
    if selected {
        painter.circle_filled(center, 4.4, p.accent);
    }
    painter.text(
        egui::pos2(rect.min.x + 42.0, rect.center().y - 10.5),
        egui::Align2::LEFT_CENTER,
        title,
        display_font(14.0),
        p.text,
    );
    painter.text(
        egui::pos2(rect.min.x + 42.0, rect.center().y + 10.5),
        egui::Align2::LEFT_CENTER,
        desc,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        p.muted,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

fn draw_banner(ui: &mut egui::Ui, p: &Palette, text: &str, error: bool) {
    let (fill, color) = if error {
        (p.error_bg, p.error)
    } else {
        (p.success_bg, p.success)
    };
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0_f32, alpha(color, 80)))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(14, 11))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 14.0), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 4.5, color);
                ui.label(egui::RichText::new(text).size(14.0).color(p.text));
            });
        });
}

fn read_log_tail(path: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(path) else {
        return String::new();
    };
    let tail: String = text
        .chars()
        .rev()
        .take(800)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    tail.trim().to_string()
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_close_requested(ctx);
        if self
            .status
            .as_ref()
            .is_some_and(|_| self.status_time.elapsed() > Duration::from_secs(8))
        {
            self.status = None;
        }
        // Refresh auto-start state when the Settings tab is opened or every
        // 30 seconds while it is visible. The direct registry read is cheap and
        // never spawns a process, but polling less often keeps the UI smoother.
        if self.tab == Tab::Settings
            && self.last_startup_refresh.elapsed() > Duration::from_secs(30)
        {
            self.startup_mode = autostart::current_mode();
            self.last_startup_refresh = Instant::now();
        }
        let due_refresh = self.last_refresh.elapsed() >= Duration::from_millis(450);
        let enrollment_finished_this_frame = due_refresh
            && self
                .enroll
                .as_ref()
                .map(|job| job.result.lock().is_some())
                .unwrap_or(false);
        if due_refresh {
            self.refresh(false);
        }
        self.sync_theme(ctx);
        let p = Palette::for_theme(ctx.theme());
        let now = features::now_unix();
        let recs = self.state.recommendations(now);
        let rec_ids: Vec<String> = recs.iter().map(|r| r.id.clone()).collect();
        let mut actions: Vec<Action> = Vec::new();

        self.draw_titlebar(ctx, &p);

        let tab_before = self.tab;
        self.draw_sidebar(ctx, &p);
        if self.tab != tab_before {
            if self.tab == Tab::Settings {
                self.startup_mode = autostart::current_mode();
                self.last_startup_refresh = Instant::now();
            }
            if !enrollment_finished_this_frame {
                self.status = None;
                self.error = None;
            }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                    )
                    .show(ui, |ui| {
                        ui.add_space(26.0);
                        let avail = ui.available_width().max(1.0);
                        let content_w = ((avail - 64.0).clamp(320.0, 960.0)).floor();
                        let pad = ((avail - content_w) * 0.5).floor().max(24.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            ui.add_space(pad);
                            ui.vertical(|ui| {
                                ui.set_width(content_w);
                                if let Some(err) = &self.error {
                                    draw_banner(ui, &p, err, true);
                                    ui.add_space(10.0);
                                }
                                if let Some(msg) = &self.status {
                                    draw_banner(ui, &p, msg, false);
                                    ui.add_space(10.0);
                                }
                                match self.tab {
                                    Tab::Home => self.draw_home(ui, &p, &mut actions),
                                    Tab::Features => {
                                        self.draw_features(ui, &p, &mut actions, &rec_ids)
                                    }
                                    Tab::Updates => self.draw_updates(ui, &p, &mut actions),
                                    Tab::Recommendations => {
                                        self.draw_recommendations(
                                            ui, &p, &mut actions, &recs,
                                        )
                                    }
                                    Tab::Settings => self.draw_settings(ui, &p, &mut actions),
                                }
                                ui.add_space(12.0);
                            });
                        });
                        ui.add_space(18.0);
                    });
            });

        // Rounded border around the floating window. Maximized windows use
        // square corners to match the work area.
        self.update_window_shape(ctx);
        let screen = ctx.screen_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("mu_window_border"),
        ));
        let border_radius = if self.maximized_rect.is_some() {
            0
        } else {
            WINDOW_CORNER_RADIUS.round() as u8
        };
        painter.rect_stroke(
            screen.shrink(0.5),
            egui::CornerRadius::same(border_radius),
            egui::Stroke::new(1.0_f32, p.border_strong),
            egui::StrokeKind::Inside,
        );

        for action in actions {
            self.handle(action);
        }
        if self.applied_theme != self.cfg.theme {
            self.sync_theme(ctx);
        }
        let busy = self.live_running || self.enroll.is_some() || self.update.busy();
        ctx.request_repaint_after(Duration::from_millis(if busy { 500 } else { 1000 }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_has_expected_dimensions() {
        let icon = app_icon();
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert!(icon.rgba.chunks_exact(4).any(|px| px[3] == 255));
    }

    #[test]
    fn scrollbar_expands_on_hover_and_font_sizes_are_whole() {
        let ctx = egui::Context::default();
        configure_egui(&ctx);
        let style = ctx.style_of(egui::Theme::Dark);
        assert!(style.spacing.scroll.floating);
        assert_eq!(style.spacing.scroll.floating_width, SCROLLBAR_COLLAPSED_WIDTH);
        assert_eq!(style.spacing.scroll.bar_width, SCROLLBAR_EXPANDED_WIDTH);
        assert!(
            style.spacing.scroll.bar_width > style.spacing.scroll.floating_width,
            "scrollbar should widen on hover"
        );
        assert_eq!(SCROLLBAR_COLLAPSED_WIDTH, 3.0);
        assert_eq!(SCROLLBAR_EXPANDED_WIDTH, 9.0);
        assert!(LINE_SCROLL_SPEED > 40.0 && LINE_SCROLL_SPEED < 60.0);
        assert!(style.spacing.scroll.dormant_handle_opacity > 0.0);
        for font in style.text_styles.values() {
            assert_eq!(
                font.size,
                font.size.round(),
                "font size {} should be a whole number",
                font.size
            );
        }
    }

    #[test]
    fn recommendation_actions_refresh_forms() {
        let auto = Action::AutoSaveRecommendations {
            enabled: true,
            days: 45,
            never: vec!["auto-level".to_string()],
        };
        assert!(auto.refreshes_forms());
        assert!(Action::DisableRecommendations.refreshes_forms());
        assert!(!Action::StartProcessor.refreshes_forms());
    }

    #[test]
    fn headings_use_the_dedicated_bold_family() {
        assert_eq!(
            heading_font(28.0).family,
            egui::FontFamily::Name("mu-heading".into())
        );
        assert_eq!(heading_font(28.0).size, 28.0);
        assert_eq!(WINDOW_CORNER_RADIUS, 12.0);
    }

    #[test]
    fn status_line_parses_for_the_app() {
        let st = parse_live_for_test("bypass=true voice_prob=0.5 rms_dbfs=-30 gain_db=2 isolation=0.5 presence=false auto_level=true frames=10 dsp_us=12.5 lat_ms=40 buf=100/96000 peak_buf=200 underruns=0").unwrap();
        assert!(st.bypass);
        assert!(st.auto_level);
        assert!(!st.presence);
        assert_eq!(st.frames, 10);
        assert!((st.voice_prob - 0.5).abs() < 1e-6);
    }

    fn parse_live_for_test(line: &str) -> Option<LiveStatus> {
        ipc::parse_status_line(line)
    }

    #[test]
    fn palettes_are_distinct_and_have_contrast() {
        let dark = Palette::dark();
        let light = Palette::light();
        assert!(dark.dark && !light.dark);
        assert_ne!(dark.bg, light.bg);
        assert_ne!(dark.text, dark.bg);
        assert_ne!(light.text, light.bg);
        // Accent differs from text on both themes so active items stay readable.
        assert_ne!(dark.accent, dark.text);
        assert_ne!(light.accent, light.text);
    }
}
