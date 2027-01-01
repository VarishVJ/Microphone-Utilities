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
use crate::i18n;
use crate::ipc::{self, LiveStatus};
use crate::profile::VoiceProfile;
use crate::update::{self, UpdateView};
use anyhow::{anyhow, Result};
use eframe::egui;
use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(feature = "tray")]
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Build the window/taskbar icon tinted with `hex`.
fn app_icon_data(hex: &str) -> egui::IconData {
    egui::IconData {
        rgba: crate::app_icon::icon_64(hex),
        width: 64,
        height: 64,
    }
}

/// Resolved icon color from settings (`app`, Windows accent, monochrome or a
/// custom hex color), using the latest polled Windows accent value.
fn effective_icon_hex(cfg: &Config, win_hex: &str) -> String {
    match cfg.icon_accent.trim().to_ascii_lowercase().as_str() {
        "app" | "" => effective_accent_hex(&cfg.accent, win_hex),
        "windows" => {
            if win_hex.is_empty() {
                config::windows_accent_hex()
            } else {
                win_hex.to_string()
            }
        }
        "monochrome" => crate::app_icon::MONOCHROME_HEX.to_string(),
        other => config::normalize_hex_color(other)
            .unwrap_or_else(|| effective_accent_hex(&cfg.accent, win_hex)),
    }
}

/// Write the tinted artwork as both the big (Alt+Tab / taskbar) and small
/// (caption) window icons. winit's icon update only sets the small icon.
#[cfg(windows)]
fn apply_window_icons(hwnd: windows_sys::Win32::Foundation::HWND, rgba: &[u8]) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, SendMessageW, ICON_BIG, ICON_SMALL, LR_DEFAULTCOLOR, WM_SETICON,
    };
    let big = crate::app_icon::dib_entry(64, rgba);
    let small_rgba = crate::app_icon::downscale_rgba(rgba, 64, 2);
    let small = crate::app_icon::dib_entry(32, &small_rgba);
    unsafe {
        let big_icon = CreateIconFromResourceEx(
            big.as_ptr(),
            big.len() as u32,
            1,
            0x0003_0000,
            0,
            0,
            LR_DEFAULTCOLOR,
        );
        if !big_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, big_icon as isize);
        }
        let small_icon = CreateIconFromResourceEx(
            small.as_ptr(),
            small.len() as u32,
            1,
            0x0003_0000,
            0,
            0,
            LR_DEFAULTCOLOR,
        );
        if !small_icon.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small_icon as isize);
        }
    }
}

const GUI_MUTEX_NAME: &str = "Local\\Microphone Utilities ui";
const SCROLLBAR_COLLAPSED_WIDTH: f32 = 3.0;
const SCROLLBAR_EXPANDED_WIDTH: f32 = 9.0;
const LINE_SCROLL_SPEED: f32 = 52.0;
const WINDOW_CORNER_RADIUS: f32 = 12.0;
const DEVICE_TIP: &str = "Pick a virtual audio cable input (for example VB-CABLE) as the output so apps can use the cleaned microphone.";
const DEFAULT_ACCENT_HEX: &str = "#4f46e5";

/// Hex value shown in the Custom color field: when following the Windows
/// accent, show the resolved color instead of the literal word "windows".
fn effective_accent_hex(cfg_accent: &str, win_accent_hex: &str) -> String {
    if cfg_accent == "windows" && !win_accent_hex.is_empty() {
        win_accent_hex.to_string()
    } else {
        cfg_accent.to_string()
    }
}

/// Automatic update checks follow the persisted last-check time, not only the
/// current process start, so reopening the app does not check on every launch.
fn auto_update_check_due(last_checked: Option<u64>, now: u64, interval_secs: u64) -> bool {
    match last_checked {
        // A timestamp in the future (clock rollback) counts as due so a
        // backwards clock adjustment cannot disable automatic checks forever.
        Some(ts) => ts > now || now >= ts.saturating_add(interval_secs),
        None => true,
    }
}
const ACCENT_PRESETS: [(&str, &str); 10] = [
    ("Indigo", "#4f46e5"),
    ("Blue", "#2563eb"),
    ("Teal", "#0d9488"),
    ("Green", "#16a34a"),
    ("Amber", "#d97706"),
    ("Orange", "#ea580c"),
    ("Rose", "#e11d48"),
    ("Violet", "#7c3aed"),
    ("Monochrome", "#64748b"),
    ("Black", "#000000"),
];

/// Apply rounded corners to the borderless window with a Win32 window region.
/// Maximized windows use square corners. The system owns the region after
/// `SetWindowRgn`, so it must not be deleted here.
#[cfg(windows)]
fn apply_window_rounded_region(hwnd: windows_sys::Win32::Foundation::HWND, width: i32, height: i32, radius: i32) -> bool {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn};
    let region = if radius <= 0 {
        std::ptr::null_mut()
    } else {
        unsafe { CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2) }
    };
    if radius > 0 && region.is_null() {
        return false;
    }
    let ok = unsafe { SetWindowRgn(hwnd, region, 1) } != 0;
    if !ok && !region.is_null() {
        // SetWindowRgn only owns the region on success; free it on failure.
        unsafe {
            DeleteObject(region as windows_sys::Win32::Graphics::Gdi::HGDIOBJ);
        }
    }
    ok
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

/// Rewrite shortcuts from older releases that launched the tray helper via
/// `--mode tray`. Setup/MSI shortcuts now open the native app with no arguments.
#[cfg_attr(not(windows), allow(dead_code))]
fn legacy_shortcut_migration_script() -> &'static str {
    "$ErrorActionPreference='SilentlyContinue'; $w=New-Object -ComObject WScript.Shell; foreach ($f in @((Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities.lnk'), (Join-Path ([Environment]::GetFolderPath('Desktop')) 'Microphone Utilities.lnk'))) { if (Test-Path -LiteralPath $f) { $s=$w.CreateShortcut($f); if ($s.Arguments -match '(^|\\s)--(mode\\s+tray|tray-helper)') { $s.Arguments=''; $s.Save() } } }"
}

fn migrate_legacy_shortcuts(profile_path: &std::path::Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // Run the PowerShell shortcut rewrite at most once per data folder.
        // It is a migration for old `--mode tray` shortcuts, not a per-launch
        // step; spawning PowerShell on every window open slowed startup.
        let marker = profile_path.with_file_name("legacy-shortcuts.migrated");
        if marker.exists() {
            return;
        }
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            legacy_shortcut_migration_script(),
        ]);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(mut child) = cmd.spawn() {
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                    Err(_) => break,
                }
            }
            let _ = child.try_wait();
            if child.try_wait().ok().flatten().is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        let _ = std::fs::write(&marker, b"done");
    }
    #[cfg(not(windows))]
    {
        let _ = profile_path;
    }
}

pub fn run(profile_path: PathBuf) -> Result<()> {
    let Some(_ui_guard) = crate::instance::acquire(GUI_MUTEX_NAME)? else {
        focus_existing_window();
        return Ok(());
    };
    migrate_legacy_shortcuts(&profile_path);
    let initial_cfg = Config::load(&config::settings_path(&profile_path)).unwrap_or_default();
    let initial_icon_hex = crate::app_icon::resolve_icon_hex(&initial_cfg);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1060.0, 800.0])
            .with_min_inner_size([820.0, 600.0])
            .with_decorations(false)
            .with_resizable(true)
            .with_title("Microphone Utilities")
            .with_icon(Arc::new(app_icon_data(&initial_icon_hex))),
        // MSAA stays off: egui already feathers its own edges, and MSAA blurs
        // the font atlas. No depth or stencil buffers are needed for 2D.
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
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

/// Font used by page and card titles.
fn title_font(size: f32) -> egui::FontId {
    heading_font(size)
}

/// Heading font for page titles, card titles, and section headings.
fn title_text(text: &str, size: f32, color: egui::Color32) -> egui::RichText {
    egui::RichText::new(text)
        .font(title_font(size))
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
/// for buttons/navigation and a Segoe UI Bold heading family for titles. Segoe
/// UI Black was too heavy and harsh on large titles, so headings use Bold now.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let windir = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let fonts_dir = windir.join("Fonts");
    let regular = read_font(&fonts_dir, &["segoeui.ttf", "seguisb.ttf", "segoeuib.ttf"]);
    // Body, navigation, and button text use Segoe UI Regular. Rendering the
    // Semibold face at 13-14 px with egui's grayscale, unhinted glyph
    // rasterizer makes the thicker stems look soft and blurry, while native
    // Windows uses Regular for UI text and reserves Semibold/Bold for titles.
    let display = read_font(&fonts_dir, &["segoeui.ttf", "seguisb.ttf"])
        .or_else(|| regular.clone());
    let heading = read_font(&fonts_dir, &["segoeuib.ttf", "seguisb.ttf", "segoeui.ttf"])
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
    /// Slightly softer title color so large headings are easier on the eyes.
    heading: egui::Color32,
    /// High-contrast text for the selected sidebar item.
    nav_active_fg: egui::Color32,
    /// Opaque text-selection background that keeps text readable.
    selection_bg: egui::Color32,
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
        Self::dark_with_accent(egui::Color32::from_rgb(79, 70, 229))
    }

    fn light() -> Self {
        Self::light_with_accent(egui::Color32::from_rgb(79, 70, 229))
    }

    fn dark_with_accent(requested: egui::Color32) -> Self {
        let bg = egui::Color32::from_rgb(11, 14, 21);
        let panel = egui::Color32::from_rgb(17, 21, 32);
        let card = egui::Color32::from_rgb(21, 26, 38);
        let input = egui::Color32::from_rgb(27, 33, 48);
        let surfaces = [bg, panel, card, input];
        let text = ensure_contrast_all(egui::Color32::from_rgb(241, 245, 249), &surfaces, 7.0);
        let heading = ensure_contrast_all(egui::Color32::from_rgb(211, 220, 235), &surfaces, 7.0);
        let muted = ensure_contrast_all(egui::Color32::from_rgb(184, 194, 214), &surfaces, 4.5);
        let faint = ensure_contrast_all(egui::Color32::from_rgb(139, 151, 173), &surfaces, 3.0);
        let alpha_frac = 46.0 / 255.0;
        let accent = ensure_contrast_all(requested, &surfaces, 4.5);
        let on_accent = best_on_color(accent);
        let accent_soft = alpha(accent, 46);
        let soft_bg = mix(panel, accent, alpha_frac);
        let soft_card = mix(card, accent, alpha_frac);
        Self {
            dark: true,
            bg,
            panel,
            card,
            border: egui::Color32::from_rgb(40, 48, 68),
            border_strong: egui::Color32::from_rgb(58, 69, 94),
            titlebar: egui::Color32::from_rgb(13, 17, 26),
            accent,
            accent_hover: mix(accent, egui::Color32::WHITE, 0.12),
            accent_soft,
            on_accent,
            text,
            heading,
            nav_active_fg: ensure_contrast_all(
                mix(accent, egui::Color32::WHITE, 0.55),
                &[soft_bg, soft_card],
                4.5,
            ),
            selection_bg: mix(bg, accent, 0.30),
            muted,
            faint,
            input,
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

    fn light_with_accent(requested: egui::Color32) -> Self {
        let bg = egui::Color32::from_rgb(245, 246, 250);
        let card = egui::Color32::WHITE;
        let input = egui::Color32::from_rgb(247, 248, 252);
        let surfaces = [bg, card, input];
        let text = ensure_contrast_all(egui::Color32::from_rgb(15, 23, 42), &surfaces, 7.0);
        let heading = ensure_contrast_all(egui::Color32::from_rgb(27, 38, 58), &surfaces, 7.0);
        let muted = ensure_contrast_all(egui::Color32::from_rgb(71, 85, 105), &surfaces, 4.5);
        let faint = ensure_contrast_all(egui::Color32::from_rgb(100, 116, 139), &surfaces, 3.0);
        let alpha_frac = 26.0 / 255.0;
        let accent = ensure_contrast_all(requested, &surfaces, 4.5);
        let on_accent = best_on_color(accent);
        let accent_soft = alpha(accent, 26);
        let soft_bg = mix(card, accent, alpha_frac);
        Self {
            dark: false,
            bg,
            panel: card,
            card,
            border: egui::Color32::from_rgb(226, 230, 239),
            border_strong: egui::Color32::from_rgb(203, 213, 225),
            titlebar: card,
            accent,
            accent_hover: mix(accent, egui::Color32::BLACK, 0.12),
            accent_soft,
            on_accent,
            text,
            heading,
            nav_active_fg: ensure_contrast(accent, soft_bg, 4.5),
            // 0.18 keeps muted text readable on the selection even for a
            // pure black accent (0.24 gave only 4.25:1 against muted text).
            selection_bg: mix(card, accent, 0.18),
            muted,
            faint,
            input,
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

    /// Full grayscale theme. Dark/light follows the Windows app theme when
    /// Monochrome is picked: the accent is black in light mode and white in
    /// dark mode, and it changes live when Windows switches theme.
    fn monochrome(dark: bool) -> Self {
        if dark {
            let bg = egui::Color32::from_rgb(12, 12, 12);
            let accent = egui::Color32::WHITE;
            Self {
                dark: true,
                bg,
                panel: egui::Color32::from_rgb(20, 20, 20),
                card: egui::Color32::from_rgb(25, 25, 25),
                border: egui::Color32::from_rgb(46, 46, 46),
                border_strong: egui::Color32::from_rgb(70, 70, 70),
                titlebar: egui::Color32::from_rgb(16, 16, 16),
                accent,
                accent_hover: egui::Color32::from_rgb(226, 226, 226),
                accent_soft: alpha(accent, 44),
                on_accent: egui::Color32::from_rgb(12, 12, 12),
                text: egui::Color32::from_rgb(241, 241, 241),
                heading: egui::Color32::from_rgb(210, 210, 210),
                nav_active_fg: egui::Color32::from_rgb(242, 242, 242),
                selection_bg: mix(bg, accent, 0.26),
                muted: egui::Color32::from_rgb(188, 188, 188),
                faint: egui::Color32::from_rgb(140, 140, 140),
                input: egui::Color32::from_rgb(33, 33, 33),
                hover: egui::Color32::from_rgb(43, 43, 43),
                active: egui::Color32::from_rgb(56, 56, 56),
                success: accent,
                success_bg: alpha(accent, 34),
                warning: egui::Color32::from_rgb(230, 230, 230),
                error: egui::Color32::from_rgb(230, 230, 230),
                error_bg: alpha(accent, 34),
                close_hover: egui::Color32::from_rgb(63, 63, 63),
                close_hover_fg: egui::Color32::WHITE,
            }
        } else {
            let accent = egui::Color32::BLACK;
            Self {
                dark: false,
                bg: egui::Color32::from_rgb(244, 244, 244),
                panel: egui::Color32::WHITE,
                card: egui::Color32::WHITE,
                border: egui::Color32::from_rgb(226, 226, 226),
                border_strong: egui::Color32::from_rgb(200, 200, 200),
                titlebar: egui::Color32::WHITE,
                accent,
                accent_hover: egui::Color32::from_rgb(31, 31, 31),
                accent_soft: alpha(accent, 24),
                on_accent: egui::Color32::WHITE,
                text: egui::Color32::from_rgb(23, 23, 23),
                heading: egui::Color32::from_rgb(45, 45, 45),
                nav_active_fg: egui::Color32::from_rgb(39, 39, 39),
                selection_bg: mix(egui::Color32::WHITE, accent, 0.22),
                muted: egui::Color32::from_rgb(82, 82, 82),
                faint: egui::Color32::from_rgb(113, 113, 113),
                input: egui::Color32::from_rgb(246, 246, 246),
                hover: egui::Color32::from_rgb(239, 239, 239),
                active: egui::Color32::from_rgb(230, 230, 230),
                success: accent,
                success_bg: alpha(accent, 24),
                warning: accent,
                error: accent,
                error_bg: alpha(accent, 22),
                close_hover: accent,
                close_hover_fg: egui::Color32::WHITE,
            }
        }
    }

    /// Custom theme built from a background, a card/panel color, and an accent.
    /// Text, borders, and hover surfaces are derived from the background.
    fn custom(bg: egui::Color32, card: egui::Color32, requested: egui::Color32) -> Self {
        let dark = relative_luminance(bg) < 0.45;
        let bg = constrain_custom_surface(bg, dark);
        // Keep the card on the same light/dark side as the background so one
        // text color stays readable on every surface.
        let card = if dark && relative_luminance(card) >= 0.45 {
            mix(bg, egui::Color32::WHITE, 0.12)
        } else if !dark && relative_luminance(card) < 0.45 {
            mix(bg, egui::Color32::WHITE, 0.7)
        } else {
            card
        };
        let card = constrain_custom_surface(card, dark);
        let panel = constrain_custom_surface(mix(bg, card, 0.55), dark);
        let base_text = if dark {
            egui::Color32::from_rgb(241, 245, 249)
        } else {
            egui::Color32::from_rgb(15, 23, 42)
        };
        let input = constrain_custom_surface(
            mix(card, base_text, if dark { 0.06 } else { 0.035 }),
            dark,
        );
        let surfaces = [bg, panel, card, input];
        let text = ensure_contrast_all(base_text, &surfaces, 7.0);
        let input = constrain_custom_surface(
            mix(card, text, if dark { 0.06 } else { 0.035 }),
            dark,
        );
        let surfaces = [bg, panel, card, input];
        let text = ensure_contrast_all(text, &surfaces, 7.0);
        let heading = ensure_contrast_all(mix(text, bg, 0.12), &surfaces, 7.0);
        let muted = ensure_contrast_all(mix(text, bg, 0.22), &surfaces, 4.5);
        let faint = ensure_contrast_all(mix(text, bg, 0.38), &surfaces, 3.0);
        let alpha_val = if dark { 44.0 } else { 26.0 };
        let alpha_frac = alpha_val / 255.0;
        let accent = ensure_contrast_all(requested, &surfaces, 4.5);
        let on_accent = best_on_color(accent);
        let accent_soft = alpha(accent, alpha_val as u8);
        let soft_card = mix(card, accent, alpha_frac);
        let soft_panel = mix(panel, accent, alpha_frac);
        let base_success = if dark {
            egui::Color32::from_rgb(78, 219, 164)
        } else {
            egui::Color32::from_rgb(18, 128, 92)
        };
        let base_warning = if dark {
            egui::Color32::from_rgb(242, 195, 107)
        } else {
            egui::Color32::from_rgb(154, 100, 0)
        };
        let base_error = if dark {
            egui::Color32::from_rgb(255, 123, 114)
        } else {
            egui::Color32::from_rgb(190, 52, 52)
        };
        let success = ensure_contrast_all(base_success, &surfaces, 4.5);
        let warning = ensure_contrast_all(base_warning, &surfaces, 4.5);
        let error = ensure_contrast_all(base_error, &surfaces, 4.5);
        let success_bg = alpha(success, 31);
        let error_bg = alpha(error, 31);
        let nav_active_fg = if dark {
            ensure_contrast_all(
                mix(accent, egui::Color32::WHITE, 0.55),
                &[soft_panel, soft_card],
                4.5,
            )
        } else {
            ensure_contrast_all(accent, &[soft_panel, soft_card], 4.5)
        };
        Self {
            dark,
            bg,
            panel,
            card,
            border: mix(card, text, if dark { 0.14 } else { 0.12 }),
            border_strong: mix(card, text, if dark { 0.26 } else { 0.22 }),
            titlebar: mix(bg, card, 0.40),
            accent,
            accent_hover: mix(accent, if dark { egui::Color32::WHITE } else { egui::Color32::BLACK }, 0.12),
            accent_soft,
            on_accent,
            text,
            heading,
            nav_active_fg,
            selection_bg: if dark {
                mix(bg, accent, 0.30)
            } else {
                mix(card, accent, 0.24)
            },
            muted,
            faint,
            input,
            hover: mix(card, text, if dark { 0.11 } else { 0.07 }),
            active: mix(card, text, if dark { 0.17 } else { 0.11 }),
            success,
            success_bg,
            warning,
            error,
            error_bg,
            close_hover: egui::Color32::from_rgb(229, 72, 77),
            close_hover_fg: egui::Color32::WHITE,
        }
    }

    /// Build the active palette from settings. `system_theme` is the resolved
    /// Windows app theme for System/Monochrome preferences.
    fn from_config(cfg: &Config, system_theme: egui::Theme) -> Self {
        let accent = parse_hex_color(&config::resolve_accent(&cfg.accent)).unwrap_or_else(default_accent);
        let system_dark = system_theme == egui::Theme::Dark;
        match cfg.theme.as_str() {
            "monochrome" => Self::monochrome(system_dark),
            "custom" => Self::custom(
                parse_hex_color(&cfg.custom_bg).unwrap_or(egui::Color32::from_rgb(245, 246, 250)),
                parse_hex_color(&cfg.custom_card).unwrap_or(egui::Color32::WHITE),
                accent,
            ),
            "light" => Self::light_with_accent(accent),
            "dark" => Self::dark_with_accent(accent),
            _ => {
                if system_dark {
                    Self::dark_with_accent(accent)
                } else {
                    Self::light_with_accent(accent)
                }
            }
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

fn default_accent() -> egui::Color32 {
    parse_hex_color(DEFAULT_ACCENT_HEX).unwrap_or(egui::Color32::from_rgb(79, 70, 229))
}

fn parse_hex_color(input: &str) -> Option<egui::Color32> {
    let normalized = config::normalize_hex_color(input)?;
    let bytes = normalized.as_bytes();
    let r = u8::from_str_radix(std::str::from_utf8(&bytes[1..3]).ok()?, 16).ok()?;
    let g = u8::from_str_radix(std::str::from_utf8(&bytes[3..5]).ok()?, 16).ok()?;
    let b = u8::from_str_radix(std::str::from_utf8(&bytes[5..7]).ok()?, 16).ok()?;
    Some(egui::Color32::from_rgb(r, g, b))
}

fn color_to_hex(color: egui::Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r(), color.g(), color.b())
}

/// Opaque blend of two colors (`t` = 0 gives `a`, `t` = 1 gives `b`).
fn mix(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let c = |x: u8, y: u8| -> u8 { (x as f32 * (1.0 - t) + y as f32 * t).round() as u8 };
    egui::Color32::from_rgb(c(a.r(), b.r()), c(a.g(), b.g()), c(a.b(), b.b()))
}

/// Keep a custom surface far enough from the midtone band where neither white
/// nor black reaches 4.5:1 contrast, so text and accent colors can always be
/// adjusted to a readable value.
fn constrain_custom_surface(color: egui::Color32, dark: bool) -> egui::Color32 {
    let target = if dark { egui::Color32::BLACK } else { egui::Color32::WHITE };
    let limit = if dark { 0.16 } else { 0.20 };
    if (dark && relative_luminance(color) <= limit) || (!dark && relative_luminance(color) >= limit) {
        return color;
    }
    for step in 1..=100 {
        let candidate = mix(color, target, step as f32 / 100.0);
        if (dark && relative_luminance(candidate) <= limit)
            || (!dark && relative_luminance(candidate) >= limit)
        {
            return candidate;
        }
    }
    target
}

fn relative_luminance(color: egui::Color32) -> f32 {
    let channel = |v: u8| -> f32 {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
}

fn contrast_ratio(a: egui::Color32, b: egui::Color32) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

fn best_on_color(background: egui::Color32) -> egui::Color32 {
    let white = egui::Color32::WHITE;
    let ink = egui::Color32::BLACK;
    if contrast_ratio(white, background) >= contrast_ratio(ink, background) {
        white
    } else {
        ink
    }
}

/// Shift `color` toward whichever of white or black gives the higher contrast
/// against `background` until it reaches `min_ratio`. Choosing the endpoint by
/// actual contrast (not a fixed luminance cutoff) keeps midtone backgrounds
/// readable where the old 0.5 cutoff moved text the wrong way.
fn ensure_contrast(color: egui::Color32, background: egui::Color32, min_ratio: f32) -> egui::Color32 {
    if contrast_ratio(color, background) >= min_ratio {
        return color;
    }
    let white = egui::Color32::WHITE;
    let black = egui::Color32::BLACK;
    let target = if contrast_ratio(white, background) >= contrast_ratio(black, background) {
        white
    } else {
        black
    };
    for step in 1..=100 {
        let candidate = mix(color, target, step as f32 / 100.0);
        if contrast_ratio(candidate, background) >= min_ratio {
            return candidate;
        }
    }
    target
}

/// Ensure `color` is readable on every surface in `surfaces` by mixing toward
/// a single endpoint (white or black). Returns `color` unchanged when it
/// already meets `min_ratio` on all surfaces.
fn ensure_contrast_all(color: egui::Color32, surfaces: &[egui::Color32], min_ratio: f32) -> egui::Color32 {
    if surfaces
        .iter()
        .all(|surface| contrast_ratio(color, *surface) >= min_ratio)
    {
        return color;
    }
    let targets = [egui::Color32::WHITE, egui::Color32::BLACK];
    for target in targets {
        for step in 1..=100 {
            let candidate = mix(color, target, step as f32 / 100.0);
            if surfaces
                .iter()
                .all(|surface| contrast_ratio(candidate, *surface) >= min_ratio)
            {
                return candidate;
            }
        }
    }
    let worst = |endpoint: egui::Color32| {
        surfaces
            .iter()
            .map(|surface| contrast_ratio(endpoint, *surface))
            .fold(f32::INFINITY, f32::min)
    };
    if worst(egui::Color32::WHITE) >= worst(egui::Color32::BLACK) {
        egui::Color32::WHITE
    } else {
        egui::Color32::BLACK
    }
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
    // Text selection keeps a readable opaque tint instead of solid accent, so
    // both body and muted text stay high-contrast when highlighted. The stroke
    // color remains the accent for focused text-field borders.
    v.selection.bg_fill = p.selection_bg;
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.accent);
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

fn apply_style_spacing(style: &mut egui::Style) {
    style.text_styles.insert(
        egui::TextStyle::Heading,
        egui::FontId::new(27.0, heading_family()),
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
    // Always-visible minimal scrollbar strip on the right edge. It widens
    // from 3 px to 9 px on hover and stays draggable.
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
    style.spacing.tooltip_width = 320.0;
    // Show hover descriptions immediately instead of waiting for the pointer
    // to rest for half a second.
    style.interaction.tooltip_delay = 0.0;
    style.interaction.tooltip_grace_time = 0.0;
    style.interaction.show_tooltips_only_when_still = false;
}

fn configure_egui(ctx: &egui::Context) {
    install_fonts(ctx);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let palette = Palette::for_theme(theme);
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals_for(&palette);
            apply_style_spacing(style);
        });
    }
    // Keep glyphs on whole physical pixels so text stays crisp, and scroll a
    // little faster than the egui default (40 -> 52 points per wheel line).
    // egui 0.34 rasterizes text with Skrifa + vello_cpu and font hinting on by
    // default (TextOptions::font_hinting = true), which is what makes small UI
    // text sharp on Windows; do not turn hinting off.
    ctx.options_mut(|options| {
        options.tessellation_options.round_text_to_pixels = true;
        options.input_options.line_scroll_speed = LINE_SCROLL_SPEED;
    });
}

/// Re-apply widget visuals for both base themes whenever the theme, accent, or
/// custom colors change. Everything else in the style stays as configured.
fn apply_config_style(ctx: &egui::Context, cfg: &Config) {
    for base in [egui::Theme::Light, egui::Theme::Dark] {
        let palette = Palette::from_config(cfg, base);
        let theme = if palette.dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        };
        ctx.style_mut_of(theme, |style| {
            style.visuals = visuals_for(&palette);
        });
    }
}

fn theme_preference(cfg: &Config, system_dark: bool) -> egui::ThemePreference {
    match cfg.theme.as_str() {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        "custom" => {
            let bg = parse_hex_color(&cfg.custom_bg)
                .unwrap_or(egui::Color32::from_rgb(245, 246, 250));
            if relative_luminance(bg) < 0.45 {
                egui::ThemePreference::Dark
            } else {
                egui::ThemePreference::Light
            }
        }
        // System and Monochrome follow the polled Windows app theme directly so
        // a live Windows light/dark switch always repaints the right palette.
        _ => {
            if system_dark {
                egui::ThemePreference::Dark
            } else {
                egui::ThemePreference::Light
            }
        }
    }
}

fn apply_theme_pref(ctx: &egui::Context, cfg: &Config, system_dark: bool) {
    ctx.set_theme(theme_preference(cfg, system_dark));
}

// ---------------------------------------------------------------------------
// App state and actions
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Calibration,
    Features,
    Updates,
    Recommendations,
    Settings,
}

enum Action {
    StartProcessor,
    StopProcessor,
    StartMonitor,
    StopMonitor,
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
    ChooseSetup(String),
    ReopenSetup,
    SetAccent(String),
    SetIconAccent(String),
    InstallUpdateNow,
    SetCustomBg(String),
    SetCustomCard(String),
    SetCloseToTray(bool),
    SetStartupMode(String),
    SetMl(bool),
    SetMlStrength(f32),
    SetNeuralVad(bool),
    SetAec(bool),
    SetAecTaps(usize),
    SetLoopback(bool),
    SetLanguage(String),
    SaveProfile(String),
    UseProfile(String),
    ReloadProfile,
    InstallAllFeatures,
    RemoveOptionalFeatures,
    ResetSoundSettings,
    ApplyPreset(String),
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
                | Action::ChooseSetup(_)
                | Action::ReopenSetup
                | Action::SetAccent(_)
                | Action::SetIconAccent(_)
                | Action::InstallUpdateNow
                | Action::SetCustomBg(_)
                | Action::SetCustomCard(_)
                | Action::SetCloseToTray(_)
                | Action::SetStartupMode(_)
                | Action::SetMl(_)
                | Action::SetMlStrength(_)
                | Action::SetNeuralVad(_)
                | Action::SetAec(_)
                | Action::SetAecTaps(_)
                | Action::SetLoopback(_)
                | Action::SetLanguage(_)
                | Action::SaveProfile(_)
                | Action::UseProfile(_)
                | Action::ReloadProfile
                | Action::InstallAllFeatures
                | Action::RemoveOptionalFeatures
                | Action::ResetSoundSettings
                | Action::ApplyPreset(_)
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickTarget {
    Accent,
    Icon,
    Bg,
    Card,
}

/// Active middle-click autoscroll: scroll speed is proportional to the cursor
/// offset from the anchor point, like Windows/browser autoscroll.
#[derive(Clone, Copy)]
struct AutoScroll {
    origin: egui::Pos2,
    /// egui input time of the previous frame, for an exact frame delta.
    last_time: f64,
}

const AUTOSCROLL_DEADZONE: f32 = 10.0;
const AUTOSCROLL_GAIN: f32 = 34.0;
const AUTOSCROLL_MAX_SPEED: f32 = 6400.0;

/// Signed scroll speed in points per second for a vertical cursor offset from
/// the autoscroll anchor. Positive means scroll down (pointer below the anchor).
/// Zero inside the dead zone, capped at max speed. Callers pass `-speed * dt`
/// to `Ui::scroll_with_delta`, where positive Y moves content down.
fn autoscroll_velocity(offset_y: f32) -> f32 {
    let mag = offset_y.abs();
    if mag <= AUTOSCROLL_DEADZONE || !mag.is_finite() {
        return 0.0;
    }
    let speed = ((mag - AUTOSCROLL_DEADZONE) * AUTOSCROLL_GAIN).min(AUTOSCROLL_MAX_SPEED);
    speed.copysign(offset_y)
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
    profile_pitch_min: f32,
    profile_pitch_max: f32,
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
    /// Current resolved icon color and the value whose `.ico`/shortcuts were
    /// already refreshed.
    icon_hex: String,
    synced_icon_hex: String,
    last_meta_refresh: Instant,
    last_window_shape: Option<(i32, i32, bool)>,
    #[cfg(windows)]
    window_hwnd: usize,
    /// Icon color currently applied as the native large/small window icon.
    native_icon_hex: String,
    /// Last polled Windows app theme (true = dark mode).
    system_dark: bool,
    last_system_theme_refresh: Instant,
    rec_days_dirty: bool,
    accent_hex: String,
    icon_accent_hex: String,
    custom_bg_hex: String,
    custom_card_hex: String,
    pick_target: Option<PickTarget>,
    pick_wait_release: bool,
    pick_color: Option<egui::Color32>,
    /// Active middle-click autoscroll anchor, if any.
    autoscroll: Option<AutoScroll>,
    /// Active listening test (processed mic to default playback), if any.
    monitor: Option<crate::audio::MonitorHandle>,
    /// Last resolved Windows accent hex (for live updates when accent = "windows").
    win_accent_hex: String,
    autoscroll_eat_click: bool,
    last_win_accent_refresh: Instant,
    profile_name_input: String,
    named_profiles: Vec<crate::profiles::NamedProfile>,
    /// Recent live voice-probability values for the Home sparkline.
    live_history: std::collections::VecDeque<f32>,
    /// Recent live VAD and isolation-gain values for the Home timeline.
    live_vad_history: std::collections::VecDeque<f32>,
    live_gain_history: std::collections::VecDeque<f32>,
    /// Cached profile quality (score, grade) from the last profile reload.
    profile_quality: Option<(u8, &'static str)>,
    /// F1 keyboard-shortcuts overlay open.
    help_open: bool,
    /// Session-only reduced-motion preference (no persisted Config field).
    reduced_motion: bool,
    /// Features page search filter.
    feature_filter: String,
    /// Two-click confirmation for "Reset sound settings".
    confirm_reset_settings: bool,
    /// Scrollable content rectangle from the previous frame (autoscroll hit test).
    scroll_rect: Option<egui::Rect>,
    /// Recommendation values last loaded into the form, used to submit only
    /// fields the user actually changed (so newer external values survive).
    rec_loaded_enabled: bool,
    rec_loaded_days: u32,
    rec_loaded_never: BTreeSet<String>,
    /// Background work (start/stop, live IPC commands) kept off the UI thread.
    bg_busy: Arc<AtomicBool>,
    bg_result: Arc<Mutex<Option<Result<String, String>>>>,
    /// Background live status poll so a slow IPC server cannot freeze the UI.
    status_busy: Arc<AtomicBool>,
    status_result: Arc<Mutex<Option<Result<String, String>>>>,
    last_gui_update_check: Instant,
    update_close_scheduled: bool,
    /// Earliest time to retry an automatic immediate update install after a
    /// failure (so a still-stopping processor does not block every frame).
    update_retry_after: Option<Instant>,
    /// Set by the "Install update now" button: install the staged update as
    /// soon as possible regardless of the selected timing.
    install_update_now: bool,
}

impl GuiApp {
    fn new(profile_path: PathBuf, ctx: &egui::Context) -> Self {
        let settings_path = config::settings_path(&profile_path);
        let cfg = Config::load(&settings_path).unwrap_or_default();
        let state = FeatureState::default();
        let update = update::view(&profile_path);
        let win_accent_hex = config::windows_accent_hex();
        let icon_hex = effective_icon_hex(&cfg, &win_accent_hex);
        let icon_image = egui::ColorImage::from_rgba_unmultiplied(
            [64, 64],
            &crate::app_icon::icon_64(&icon_hex),
        );
        let icon_tex = ctx.load_texture(
            "mu_app_icon",
            icon_image,
            egui::TextureOptions::LINEAR,
        );
        // Keep the generated .ico and shortcut icons in sync with the setting.
        let _ = crate::app_icon::apply_icon(&profile_path, &icon_hex);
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
            profile_pitch_min: 85.0,
            profile_pitch_max: 320.0,
            last_refresh: Instant::now() - Duration::from_secs(10),
            initialized: false,
            applied_theme: String::new(),
            startup_mode: autostart::current_mode(),
            last_startup_refresh: Instant::now(),
            allow_close: false,
            maximized_rect: None,
            icon_tex,
            icon_hex: icon_hex.clone(),
            synced_icon_hex: icon_hex,
            last_meta_refresh: Instant::now() - Duration::from_secs(10),
            last_window_shape: None,
            #[cfg(windows)]
            window_hwnd: 0,
            native_icon_hex: String::new(),
            system_dark: config::windows_dark_mode().unwrap_or(false),
            last_system_theme_refresh: Instant::now(),
            rec_days_dirty: false,
            accent_hex: String::new(),
            icon_accent_hex: String::new(),
            custom_bg_hex: String::new(),
            custom_card_hex: String::new(),
            pick_target: None,
            pick_wait_release: false,
            pick_color: None,
            autoscroll: None,
            monitor: None,
            win_accent_hex,
            autoscroll_eat_click: false,
            last_win_accent_refresh: Instant::now(),
            profile_name_input: String::new(),
            named_profiles: Vec::new(),
            live_history: std::collections::VecDeque::new(),
            live_vad_history: std::collections::VecDeque::new(),
            live_gain_history: std::collections::VecDeque::new(),
            profile_quality: None,
            help_open: false,
            reduced_motion: false,
            feature_filter: String::new(),
            confirm_reset_settings: false,
            scroll_rect: None,
            rec_loaded_enabled: true,
            rec_loaded_days: 30,
            rec_loaded_never: BTreeSet::new(),
            bg_busy: Arc::new(AtomicBool::new(false)),
            bg_result: Arc::new(Mutex::new(None)),
            status_busy: Arc::new(AtomicBool::new(false)),
            status_result: Arc::new(Mutex::new(None)),
            last_gui_update_check: Instant::now() - Duration::from_secs(60),
            update_close_scheduled: false,
            update_retry_after: None,
            install_update_now: false,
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

    /// Read the latest settings from disk, apply one change, sanitize, and save.
    /// This avoids overwriting newer fields written by the processor or CLI with
    /// the GUI's cached copy.
    fn update_settings(&mut self, mutate: impl FnOnce(&mut Config)) -> Result<()> {
        // Use the shared cross-process settings lock so the GUI cannot overwrite
        // a concurrent save from the live processor, tray helper, or CLI.
        let _lock = crate::instance::lock_wait(crate::config::SETTINGS_LOCK_NAME, 2000)
            .ok()
            .flatten();
        let mut cfg = Config::load(&self.settings_path).unwrap_or_else(|_| self.cfg.clone());
        mutate(&mut cfg);
        cfg.sanitize();
        cfg.save(&self.settings_path)?;
        self.cfg = cfg;
        Ok(())
    }

    fn merge_ui_sound_fields(&self, cfg: &mut Config) {
        cfg.input = self.cfg.input.clone();
        cfg.output = self.cfg.output.clone();
        cfg.gain_db = self.cfg.gain_db;
        if self.state.is_installed("voice-isolation") {
            cfg.isolation = self.cfg.isolation;
        }
        if self.state.is_installed("stereo-presence") {
            cfg.presence_strength = self.cfg.presence_strength;
            cfg.presence = self.cfg.presence;
        }
        if self.state.is_installed("auto-level") {
            cfg.auto_level = self.cfg.auto_level;
        }
    }

    fn save_merged_ui_cfg(&mut self) -> Result<()> {
        let _lock = crate::instance::lock_wait(crate::config::SETTINGS_LOCK_NAME, 2000)
            .ok()
            .flatten();
        let mut cfg = Config::load(&self.settings_path).unwrap_or_else(|_| self.cfg.clone());
        self.merge_ui_sound_fields(&mut cfg);
        cfg.sanitize();
        cfg.save(&self.settings_path)?;
        self.cfg = cfg;
        Ok(())
    }

    fn spawn_bg(&self, name: &'static str, job: impl FnOnce() -> Result<String> + Send + 'static) {
        if self.bg_busy.swap(true, Ordering::SeqCst) {
            return;
        }
        let out = self.bg_result.clone();
        let tracked = self.bg_busy.clone();
        let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
            *out.lock() = Some(job().map_err(|e| format!("{:#}", e)));
        });
        if spawned.is_err() {
            tracked.store(false, Ordering::SeqCst);
        }
    }

    fn recommendations_action(&self) -> Action {
        let never: Vec<String> = self
            .never
            .iter()
            .filter(|(_, checked)| **checked)
            .map(|(id, _)| id.clone())
            .collect();
        Action::AutoSaveRecommendations {
            enabled: self.rec_enabled,
            days: self.rec_days,
            never,
        }
    }

    fn appearance_key(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}",
            self.cfg.theme,
            self.cfg.accent,
            self.cfg.custom_bg,
            self.cfg.custom_card,
            self.system_dark,
            if self.cfg.accent == "windows" {
                self.win_accent_hex.as_str()
            } else {
                ""
            }
        )
    }

    fn sync_theme(&mut self, ctx: &egui::Context) {
        let key = self.appearance_key();
        if self.applied_theme != key {
            apply_theme_pref(ctx, &self.cfg, self.system_dark);
            apply_config_style(ctx, &self.cfg);
            self.applied_theme = key;
            ctx.request_repaint();
        }
    }

    fn sync_appearance_form(&mut self) {
        self.accent_hex = effective_accent_hex(&self.cfg.accent, &self.win_accent_hex);
        self.icon_accent_hex = effective_icon_hex(&self.cfg, &self.win_accent_hex);
        self.custom_bg_hex = self.cfg.custom_bg.clone();
        self.custom_card_hex = self.cfg.custom_card.clone();
    }

    /// Follow the icon color setting: update the in-app logo texture, the
    /// window/taskbar icon, and the generated `.ico` + shortcuts.
    fn sync_icon(&mut self, ctx: &egui::Context) {
        let desired = effective_icon_hex(&self.cfg, &self.win_accent_hex);
        if desired != self.icon_hex {
            self.icon_hex = desired.clone();
            let rgba = crate::app_icon::icon_64(&desired);
            let image = egui::ColorImage::from_rgba_unmultiplied([64, 64], &rgba);
            self.icon_tex
                .set(image, egui::TextureOptions::LINEAR);
            ctx.send_viewport_cmd(egui::ViewportCommand::Icon(Some(Arc::new(
                egui::IconData {
                    rgba,
                    width: 64,
                    height: 64,
                },
            ))));
            ctx.request_repaint();
        }
        // winit only writes ICON_SMALL, which is the window/taskbar icon. The
        // Alt+Tab (and taskbar button) icon is ICON_BIG, so write both with a
        // tinted HICON whenever the color changes (and once the window exists).
        #[cfg(windows)]
        {
            if self.native_icon_hex != self.icon_hex {
                let hwnd = self.ensure_window_hwnd();
                if hwnd != 0 {
                    let rgba = crate::app_icon::icon_64(&self.icon_hex);
                    apply_window_icons(
                        hwnd as windows_sys::Win32::Foundation::HWND,
                        &rgba,
                    );
                    self.native_icon_hex = self.icon_hex.clone();
                }
            }
        }
        if self.icon_hex != self.synced_icon_hex {
            match crate::app_icon::apply_icon(&self.profile_path, &self.icon_hex) {
                Ok(_) => self.synced_icon_hex = self.icon_hex.clone(),
                Err(e) => {
                    eprintln!("[Microphone Utilities] could not update the app icon: {:#}", e);
                    self.synced_icon_hex = self.icon_hex.clone();
                }
            }
        }
    }

    /// Find and cache the HWND of the app window (for Win32 icon/region calls).
    #[cfg(windows)]
    fn ensure_window_hwnd(&mut self) -> usize {
        use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
        if self.window_hwnd != 0 {
            return self.window_hwnd;
        }
        let title: Vec<u16> = "Microphone Utilities"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let found = FindWindowW(std::ptr::null(), title.as_ptr());
            if !found.is_null() {
                self.window_hwnd = found as usize;
            }
        }
        self.window_hwnd
    }

    fn save_color_setting(&mut self, which: PickTarget, value: &str) -> Result<()> {
        let lower = value.trim().to_ascii_lowercase();
        let normalized = match (which, lower.as_str()) {
            (PickTarget::Accent, "windows") => "windows".to_string(),
            (PickTarget::Icon, "app" | "accent" | "same") => "app".to_string(),
            (PickTarget::Icon, "windows") => "windows".to_string(),
            (PickTarget::Icon, "monochrome" | "mono" | "black" | "black-white") => {
                "monochrome".to_string()
            }
            _ => config::normalize_hex_color(value)
                .ok_or_else(|| anyhow!("invalid color '{}' - use #rrggbb", value))?,
        };
        if normalized == "windows" {
            config::invalidate_windows_accent_cache();
            self.win_accent_hex = config::windows_accent_hex();
        }
        // Load the latest file and change only this color so a concurrent
        // setting change from another process is not reverted.
        self.update_settings(|cfg| match which {
            PickTarget::Accent => cfg.accent = normalized,
            PickTarget::Icon => cfg.icon_accent = normalized,
            PickTarget::Bg => cfg.custom_bg = normalized,
            PickTarget::Card => cfg.custom_card = normalized,
        })?;
        self.sync_appearance_form();
        Ok(())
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
            Ok(cfg) => {
                self.cfg = cfg;
                self.sync_appearance_form();
            }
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
                let quality = profile.quality();
                self.profile_quality = if self.profile_trained {
                    Some((quality.score, quality.grade))
                } else {
                    None
                };
                self.profile_pitch_min = profile.me_pitch_min;
                self.profile_pitch_max = profile.me_pitch_max;
            }
            Err(e) => {
                self.profile_trained = false;
                self.profile_quality = None;
                self.profile_summary.clear();
                self.profile_pitch_min = 85.0;
                self.profile_pitch_max = 320.0;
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
        if reset_forms || self.tab == Tab::Calibration {
            self.named_profiles = crate::profiles::list(&self.profile_path).unwrap_or_default();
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
        self.rec_loaded_enabled = self.rec_enabled;
        self.rec_loaded_days = self.rec_days;
        self.rec_loaded_never = self
            .state
            .recommendations
            .never_recommend
            .iter()
            .cloned()
            .collect();
    }

    fn refresh_live(&mut self) {
        // Pick up a completed background status poll (never block the UI thread).
        let completed = self.status_result.lock().take();
        if completed.is_some() {
            self.status_busy.store(false, Ordering::SeqCst);
        }
        // Enrollment also holds the profile-writer mutex; it is not a live processor.
        if self.enroll.is_some() {
            self.live_running = false;
            self.live_status = None;
            self.live_message = None;
            self.live_history.clear();
            self.live_vad_history.clear();
            self.live_gain_history.clear();
            return;
        }
        let running = crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME);
        self.live_running = running;
        if !running {
            self.live_status = None;
            self.live_message = None;
            self.live_history.clear();
            self.live_vad_history.clear();
            self.live_gain_history.clear();
            return;
        }
        if !self.state.is_installed("ipc-control") {
            self.live_status = None;
            self.live_message = Some(
                "The processor is running. Install 'Live IPC control' in Features to see live telemetry and live controls. Stop still works without it."
                    .to_string(),
            );
            return;
        }
        if let Some(outcome) = completed {
            match outcome {
                Ok(line) => match ipc::parse_status_line(&line) {
                    Some(status) => {
                        self.live_history.push_back(status.voice_prob.clamp(0.0, 1.0));
                        self.live_vad_history.push_back(status.vad.clamp(0.0, 1.0));
                        self.live_gain_history.push_back(status.iso_gain.clamp(0.0, 1.0));
                        for history in [
                            &mut self.live_history,
                            &mut self.live_vad_history,
                            &mut self.live_gain_history,
                        ] {
                            while history.len() > 96 {
                                history.pop_front();
                            }
                        }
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
                            "Waiting for the processor control channel... ({})",
                            e
                        ));
                    }
                }
            }
        }
        if !self.status_busy.swap(true, Ordering::SeqCst) {
            let token = config::ipc_token_path(&self.profile_path);
            let result = self.status_result.clone();
            let spawned = std::thread::Builder::new()
                .name("mu-gui-status".into())
                .spawn(move || {
                    let outcome = ipc::request_command(&["status".to_string()], &token, None)
                        .map_err(|e| format!("{:#}", e));
                    *result.lock() = Some(outcome);
                });
            if spawned.is_err() {
                self.status_busy.store(false, Ordering::SeqCst);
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
        let deadline = Instant::now() + Duration::from_secs(8);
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
        let close_to_tray = self.cfg.close_to_tray && self.tray_available();
        if !close_to_tray {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            return;
        }
        if self.enrollment_in_progress() {
            // Closing the UI exits this process and would abort the detached
            // enrollment thread before the profile is saved. Minimize to the
            // taskbar keeps the process and recording alive.
            self.error = Some(
                "Voice enrollment is still recording. Wait for it to finish before minimizing to the tray.".to_string(),
            );
            self.status = None;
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

    /// True while the enrollment thread is still recording/saving. Once it has
    /// stored its result the profile is already saved, even if the UI has not
    /// consumed the result yet.
    fn enrollment_in_progress(&self) -> bool {
        self.enroll
            .as_ref()
            .is_some_and(|job| job.result.lock().is_none())
    }

    fn finish_tab_change(&mut self, old_tab: Tab, enrollment_finished_this_frame: bool) {
        if old_tab == Tab::Recommendations && self.rec_days_dirty {
            self.rec_days_dirty = false;
            self.handle(self.recommendations_action());
        }
        self.cancel_picker();
        if !enrollment_finished_this_frame {
            self.status = None;
            self.error = None;
        }
        if self.tab == Tab::Settings {
            self.startup_mode = autostart::current_mode();
            self.last_startup_refresh = Instant::now();
        }
    }

    /// Surface a failed listening-test audio stream as an error banner instead
    /// of leaving the test stuck on "Stop".
    fn poll_monitor(&mut self) {
        let Some(handle) = self.monitor.as_ref() else {
            return;
        };
        if let Some(err) = handle.take_error() {
            self.stop_monitor_silent();
            self.error = Some(format!(
                "The listening test could not start its audio stream: {}. Check that your microphone and speakers are connected, then try again.",
                err
            ));
            self.status = None;
        } else if self
            .monitor
            .as_mut()
            .is_some_and(|handle| handle.is_finished())
        {
            self.stop_monitor_silent();
            self.error = Some(
                "The listening test audio stream stopped unexpectedly. Try again.".to_string(),
            );
            self.status = None;
        }
    }

    /// Stop the live processor (if running) before installing an update so the
    /// executable and install folder are unlocked for the swap or MSI install.
    fn stop_processor_for_update(&mut self) -> Result<()> {
        let core_running = crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME);
        if !self.live_running && !core_running {
            return Ok(());
        }
        // Works with or without the optional ipc-control feature: the helper
        // tries IPC quit and also writes the local stop-request file.
        ipc::stop_processor(&self.profile_path, Duration::from_secs(12)).map_err(|e| {
            anyhow!(
                "The processor is still shutting down. Try installing the update again in a moment. ({:#})",
                e
            )
        })?;
        self.live_running = false;
        Ok(())
    }

    /// Install a staged update now (immediate timing or the "Install update
    /// now" button), close this window so the helper/MSI installer can run,
    /// and report failures as an error banner.
    fn try_install_now(&mut self, ctx: &egui::Context) {
        if self.update_close_scheduled {
            return;
        }
        if self.update_retry_after.is_some_and(|t| Instant::now() < t) {
            return;
        }
        if !self.state.is_installed("auto-update") || self.update.pending_version.is_none() {
            return;
        }
        if !(self.install_update_now || self.update.update_mode == "immediate") {
            return;
        }
        if self.enrollment_in_progress()
            || self.bg_busy.load(Ordering::SeqCst)
            || self.update.busy()
        {
            return;
        }
        if let Err(e) = self.stop_processor_for_update() {
            // Keep trying on a short back-off instead of giving up until restart.
            self.update_retry_after = Some(Instant::now() + Duration::from_secs(5));
            self.error = Some(format!("Could not install update: {:#}", e));
            self.status = None;
            return;
        }
        let restart = self.update.update_mode != "on-exit";
        match update::apply_pending_after_exit(&self.profile_path, restart) {
            Ok(true) => {
                self.update_close_scheduled = true;
                self.install_update_now = false;
                self.update_retry_after = None;
                self.stop_monitor_silent();
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Ok(false) => {
                self.update_close_scheduled = true;
            }
            Err(e) => {
                self.update_close_scheduled = true;
                self.error = Some(format!("Could not install update: {:#}", e));
                self.status = None;
            }
        }
    }

    /// Schedule a staged update when the window/app is closing normally (not
    /// hiding to the tray). Returns false when the window must stay open so
    /// the error banner can be read.
    fn schedule_close_update(&mut self) -> bool {
        if !self.state.is_installed("auto-update") || self.update.pending_version.is_none() {
            return true;
        }
        let mode = self.update.update_mode.clone();
        let immediate = self.install_update_now || mode == "immediate";
        match mode.as_str() {
            "immediate" | "background" | "on-exit" => {}
            _ => return true,
        }
        if self.enrollment_in_progress()
            || self.bg_busy.load(Ordering::SeqCst)
            || self.update.busy()
        {
            return false;
        }
        if let Err(e) = self.stop_processor_for_update() {
            self.error = Some(format!(
                "Could not {} the update: {:#}",
                if immediate { "install" } else { "schedule" },
                e
            ));
            self.status = None;
            return false;
        }
        let restart = immediate || mode == "background";
        match update::apply_pending_after_exit(&self.profile_path, restart) {
            Ok(_) => {
                self.update_close_scheduled = true;
                self.install_update_now = false;
                self.stop_monitor_silent();
                true
            }
            Err(e) => {
                self.error = Some(format!("Could not schedule update install: {:#}", e));
                self.status = None;
                false
            }
        }
    }

    fn handle_close_requested(&mut self, ctx: &egui::Context) {
        if self.allow_close || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if self.enrollment_in_progress() {
            self.error = Some(
                "Voice enrollment is still recording. Wait for it to finish before closing the app."
                    .to_string(),
            );
            self.status = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            return;
        }
        // Installing an update now (immediate timing or the button) exits the
        // GUI even when close-to-tray is on, so the installer can run.
        let install_on_close = self.state.is_installed("auto-update")
            && self.update.pending_version.is_some()
            && (self.install_update_now || self.update.update_mode == "immediate");
        if self.cfg.close_to_tray && self.tray_available() && !install_on_close {
            match self.ensure_tray_helper() {
                Ok(()) => {
                    // No CancelClose: eframe closes this window and frees UI memory.
                    self.stop_monitor_silent();
                    self.allow_close = true;
                }
                Err(e) => {
                    self.error =
                        Some(format!("Could not minimize to the system tray: {:#}", e));
                    self.status = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                }
            }
        } else if self.schedule_close_update() {
            self.allow_close = true;
        } else {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
    }

    /// Start a listening test so the processed microphone is played through the
    /// default output device.
    fn start_monitor_session(&mut self) -> Result<()> {
        if self.monitor.is_some() {
            return Ok(());
        }
        if self.enroll.is_some() {
            return Err(anyhow!(
                "Voice enrollment is still recording. Wait for it to finish before testing."
            ));
        }
        let profile = VoiceProfile::load_or_default(&self.profile_path)?;
        let mut cfg = self.cfg.clone();
        // The listening test must play through normal speakers/headphones, not
        // the virtual cable configured for app routing.
        cfg.output = None;
        cfg.sanitize();
        features::apply_gates(&mut cfg, &self.state);
        let handle = crate::audio::start_monitor(self.profile_path.clone(), cfg, profile)?;
        self.monitor = Some(handle);
        Ok(())
    }

    fn stop_monitor_silent(&mut self) {
        if let Some(mut handle) = self.monitor.take() {
            handle.stop();
        }
    }

    fn start_processor(&mut self) -> Result<String> {
        if self.enroll.is_some() {
            return Err(anyhow!(
                "Voice enrollment is still recording. Wait for it to finish before starting the processor."
            ));
        }
        self.stop_monitor_silent();
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Ok("Microphone Utilities is already running.".to_string());
        }
        // IPC is optional for the audio engine: it only enables live control.
        // Never block Start processor on the ipc-control feature.
        if self.bg_busy.load(Ordering::SeqCst) {
            return Ok("Please wait for the current operation to finish.".to_string());
        }
        self.save_merged_ui_cfg()?;
        let profile_path = self.profile_path.clone();
        self.spawn_bg("mu-gui-start", move || {
            run_start_processor(&profile_path)
        });
        Ok("Starting processor...".to_string())
    }

    fn stop_processor(&mut self) -> Result<String> {
        if !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Ok("The processor is not running.".to_string());
        }
        if self.bg_busy.load(Ordering::SeqCst) {
            return Ok("Please wait for the current operation to finish.".to_string());
        }
        let profile_path = self.profile_path.clone();
        self.spawn_bg("mu-gui-stop", move || run_stop_processor(&profile_path));
        Ok("Stopping processor...".to_string())
    }

    fn apply_sound(&mut self) -> Result<String> {
        self.save_merged_ui_cfg()?;
        let had_monitor = self.monitor.is_some();
        if had_monitor {
            self.stop_monitor_silent();
            self.start_monitor_session()?;
        }
        let cfg = self.cfg.clone();
        if !self.live_running {
            return Ok(if had_monitor {
                "Settings saved and applied to the listening test.".to_string()
            } else {
                "Settings saved. Start the processor to use them.".to_string()
            });
        }
        if !self.state.is_installed("ipc-control") {
            return Ok(
                "Settings saved. Install 'Live IPC control' to apply them without restarting."
                    .to_string(),
            );
        }
        if self.bg_busy.load(Ordering::SeqCst) {
            return Ok("Settings saved. Please wait for the current operation to finish before applying live controls.".to_string());
        }
        let mut commands: Vec<Vec<String>> = vec![vec![
            "gain".to_string(),
            format!("{}", cfg.gain_db),
        ]];
        if self.state.is_installed("voice-isolation") {
            commands.push(vec!["isolation".to_string(), format!("{}", cfg.isolation)]);
        }
        if self.state.is_installed("stereo-presence") {
            commands.push(vec![
                "presence-strength".to_string(),
                format!("{}", cfg.presence_strength),
            ]);
            commands.push(vec![
                "presence".to_string(),
                if cfg.presence { "on" } else { "off" }.to_string(),
            ]);
        }
        if self.state.is_installed("auto-level") {
            commands.push(vec![
                "auto-level".to_string(),
                if cfg.auto_level { "on" } else { "off" }.to_string(),
            ]);
        }
        let token = config::ipc_token_path(&self.profile_path);
        self.spawn_bg("mu-gui-apply", move || {
            let total = commands.len();
            let mut applied = 0usize;
            for cmd in &commands {
                if ipc::request_command(cmd, &token, None).is_ok() {
                    applied += 1;
                }
            }
            if applied == total {
                Ok("Settings saved and applied to the running processor.".to_string())
            } else {
                Ok(format!(
                    "Settings saved; {}/{} live controls applied (the processor may be restarting audio).",
                    applied, total
                ))
            }
        });
        Ok(if had_monitor {
            "Settings saved and applied to the listening test; applying live controls...".to_string()
        } else {
            "Settings saved; applying live controls...".to_string()
        })
    }

    fn live_command(&mut self, cmd: Vec<String>) -> Result<String> {
        if !self.live_running {
            return Err(anyhow!("The processor is not running."));
        }
        features::require_installed(&self.profile_path, "ipc-control")?;
        if self.bg_busy.load(Ordering::SeqCst) {
            return Ok("Please wait for the current operation to finish.".to_string());
        }
        let token = config::ipc_token_path(&self.profile_path);
        let label = cmd.join(" ");
        let cmd_for_job = cmd.clone();
        self.spawn_bg("mu-gui-command", move || {
            let response = ipc::request_command(&cmd_for_job, &token, None)?;
            if response == "ok" {
                Ok(format!("Sent: {}", cmd_for_job.join(" ")))
            } else {
                Ok(response)
            }
        });
        Ok(format!("Sending: {}...", label))
    }

    fn start_enroll(&mut self) -> Result<String> {
        features::require_installed(&self.profile_path, "voice-isolation")?;
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            return Err(anyhow!("Stop the processor before enrolling your voice."));
        }
        if self.enroll.is_some() {
            return Ok("Voice enrollment is already recording.".to_string());
        }
        // Enrollment needs the microphone, so end a listening test first.
        self.stop_monitor_silent();
        // Save the currently selected microphone (merged with the newest file)
        // before the enrollment thread reloads settings from disk.
        self.save_merged_ui_cfg()?;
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
                    crate::audio::enroll(cfg.input.as_deref(), &cfg, &mut profile, seconds, None)?;
                    profile.save(&profile_path)?;
                    features::mark_features_used(
                        &profile_path,
                        &["voice-isolation"],
                        features::now_unix(),
                    )?;
                    Ok(if profile.is_trained() {
                        format!(
                            "Voice profile saved ({} {}).",
                            profile.me_count,
                            if profile.me_count == 1 {
                                "voiced frame"
                            } else {
                                "voiced frames"
                            }
                        )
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
        // Commands that change labels, the active profile, or live toggles need a
        // full refresh so the profile summary and saved settings stay in sync.
        let after_command_refresh = matches!(&action, Action::Command(cmd) if matches!(
            cmd.first().map(String::as_str),
            Some("me" | "not-me" | "profile" | "profile-save" | "auto-level" | "presence" | "noise-reset")
        ));
        let resync_monitor = self.monitor.is_some()
            && matches!(
                &action,
                Action::SetMl(_)
                    | Action::SetMlStrength(_)
                    | Action::SetNeuralVad(_)
                    | Action::SetAec(_)
                    | Action::SetAecTaps(_)
                    | Action::SetLoopback(_)
            );
        let result: Result<String> = match action {
            Action::StartProcessor => self.start_processor(),
            Action::StopProcessor => self.stop_processor(),
            Action::StartMonitor => (|| {
                self.start_monitor_session()?;
                Ok("Listening test started. You are hearing the processed microphone through your default output device.".to_string())
            })(),
            Action::StopMonitor => (|| {
                if self.monitor.is_none() {
                    return Ok("The listening test is not running.".to_string());
                }
                self.stop_monitor_silent();
                Ok("Listening test stopped.".to_string())
            })(),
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
            } => (|| {
                // Submit only fields the user changed since the form loaded so
                // a newer external recommendation setting is preserved.
                let never_set: BTreeSet<String> = never.iter().cloned().collect();
                let enabled_arg = (enabled != self.rec_loaded_enabled).then_some(enabled);
                let days_arg = (days != self.rec_loaded_days).then_some(days);
                let never_arg = (never_set != self.rec_loaded_never).then_some(never);
                if enabled_arg.is_none() && days_arg.is_none() && never_arg.is_none() {
                    return Ok(String::new());
                }
                features::update_recommendation_settings(
                    &self.profile_path,
                    enabled_arg,
                    days_arg,
                    never_arg,
                    false,
                    now,
                )
                .map(|_| String::new())
            })(),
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
                if !matches!(
                    normalized.as_str(),
                    "system" | "light" | "dark" | "monochrome" | "custom"
                ) {
                    return Err(anyhow!("unknown theme '{}'", theme));
                }
                self.update_settings(|cfg| cfg.theme = normalized)?;
                Ok(String::new())
            })(),
            Action::SetIconAccent(value) => self
                .save_color_setting(PickTarget::Icon, &value)
                .map(|_| String::new()),
            Action::InstallUpdateNow => (|| {
                features::require_installed(&self.profile_path, "auto-update")?;
                if self.update.pending_version.is_none() {
                    return Ok("No update is ready to install yet.".to_string());
                }
                self.install_update_now = true;
                self.update_close_scheduled = false;
                self.update_retry_after = None;
                Ok("Installing update...".to_string())
            })(),
            Action::SetAccent(hex) => self
                .save_color_setting(PickTarget::Accent, &hex)
                .map(|_| {
                    if hex.eq_ignore_ascii_case("windows") {
                        format!("Accent now follows the Windows accent color ({}).", config::windows_accent_hex())
                    } else {
                        String::new()
                    }
                }),
            Action::SetMl(on) => (|| {
                if on && !self.state.is_installed("neural-isolation") {
                    return Err(anyhow!("Install 'Neural speaker isolation' on the Features page first."));
                }
                self.update_settings(|cfg| cfg.ml_enabled = on)?;
                Ok(if self.live_running {
                    format!("Neural speaker isolation {}.", if on { "on" } else { "off" })
                } else {
                    String::new()
                })
            })(),
            Action::SetMlStrength(v) => (|| {
                if !v.is_finite() {
                    return Err(anyhow!("invalid neural strength"));
                }
                if !self.state.is_installed("neural-isolation") {
                    return Err(anyhow!("Install 'Neural speaker isolation' on the Features page first."));
                }
                self.update_settings(|cfg| cfg.ml_strength = v.clamp(0.0, 1.0))?;
                Ok(if self.live_running {
                    format!("Neural strength set to {:.2}.", self.cfg.ml_strength)
                } else {
                    String::new()
                })
            })(),
            Action::SetAecTaps(taps) => (|| {
                if !self.state.is_installed("echo-cancellation") {
                    return Err(anyhow!("Install 'Echo cancellation' on the Features page first."));
                }
                self.update_settings(|cfg| cfg.aec_taps = taps)?;
                Ok(if self.live_running {
                    format!(
                        "Echo canceller length set to {} taps. The running processor restarts audio to apply it.",
                        self.cfg.aec_taps
                    )
                } else {
                    format!("Echo canceller length set to {} taps.", self.cfg.aec_taps)
                })
            })(),
            Action::SetNeuralVad(on) => (|| {
                if on && !self.state.is_installed("neural-vad") {
                    return Err(anyhow!("Install 'Neural voice detection' on the Features page first."));
                }
                self.update_settings(|cfg| cfg.neural_vad = on)?;
                Ok(if self.live_running {
                    format!("Neural VAD {}.", if on { "on" } else { "off" })
                } else {
                    String::new()
                })
            })(),
            Action::SetAec(on) => (|| {
                if on && !self.state.is_installed("echo-cancellation") {
                    return Err(anyhow!("Install 'Echo cancellation' on the Features page first."));
                }
                self.update_settings(|cfg| cfg.aec_enabled = on)?;
                Ok(if self.live_running {
                    format!("Echo cancellation {}. The running processor reopens audio if needed.", if on { "on" } else { "off" })
                } else {
                    String::new()
                })
            })(),
            Action::SetLoopback(on) => (|| {
                if on && !self.state.is_installed("loopback-reference") {
                    return Err(anyhow!("Install 'WASAPI loopback reference' on the Features page first."));
                }
                self.update_settings(|cfg| cfg.loopback_reference = on)?;
                Ok(if on {
                    "Loopback reference on. System audio is learned as 'not me' while the processor runs (Windows).".to_string()
                } else {
                    String::new()
                })
            })(),
            Action::SetLanguage(code) => (|| {
                let normalized = code.trim().to_ascii_lowercase();
                if !matches!(normalized.as_str(), "en" | "es" | "de") {
                    return Err(anyhow!("unknown language '{}'", code));
                }
                self.update_settings(|cfg| cfg.language = normalized.clone())?;
                Ok(format!("Language set to {}.", i18n::Lang::parse(&normalized).label()))
            })(),
            Action::SaveProfile(name) => (|| {
                features::require_installed(&self.profile_path, "voice-isolation")?;
                let clean = crate::profiles::validate_name(&name)?;
                if self.live_running {
                    if self.bg_busy.load(Ordering::SeqCst) {
                        return Ok("Please wait for the current operation to finish.".to_string());
                    }
                    let token = config::ipc_token_path(&self.profile_path);
                    let cmd_name = clean.clone();
                    self.spawn_bg("mu-gui-profile-save", move || {
                        ipc::request_command(
                            &["profile-save".to_string(), cmd_name.clone()],
                            &token,
                            None,
                        )?;
                        Ok(format!("Saved active profile as '{}'.", cmd_name))
                    });
                    self.profile_name_input.clear();
                    Ok("Saving active profile...".to_string())
                } else {
                    let _guard = crate::acquire_profile_writer()?;
                    let saved = crate::profiles::save_named(&self.profile_path, &clean)?;
                    let _ = self.update_settings(|cfg| cfg.profile_name = saved.name.clone());
                    self.profile_name_input.clear();
                    Ok(format!(
                        "Saved active profile as '{}' ({} me frames) and set it active.",
                        saved.name, saved.me_count
                    ))
                }
            })(),
            Action::UseProfile(name) => (|| {
                features::require_installed(&self.profile_path, "voice-isolation")?;
                let clean = crate::profiles::validate_name(&name)?;
                if self.live_running {
                    if self.bg_busy.load(Ordering::SeqCst) {
                        return Ok("Please wait for the current operation to finish.".to_string());
                    }
                    let token = config::ipc_token_path(&self.profile_path);
                    let cmd_name = clean.clone();
                    self.spawn_bg("mu-gui-profile-use", move || {
                        ipc::request_command(
                            &["profile".to_string(), cmd_name.clone()],
                            &token,
                            None,
                        )?;
                        Ok(format!("Switched to profile '{}'.", cmd_name))
                    });
                    Ok("Switching profile...".to_string())
                } else {
                    let _guard = crate::acquire_profile_writer()?;
                    let profile = crate::profiles::use_named(&self.profile_path, &clean)?;
                    let _ = self.update_settings(|cfg| cfg.profile_name = clean.clone());
                    self.reload_profile();
                    Ok(format!(
                        "Activated profile '{}' ({} me frames, {} not-me frames).",
                        clean, profile.me_count, profile.not_me_count
                    ))
                }
            })(),
            Action::ChooseSetup(choice) => (|| {
                let available = features::available_ids();
                let wanted: &[&str] = match choice.as_str() {
                    "full" => &[],
                    "tray" => &["voice-isolation", "ipc-control", "tray-ui", "autostart"],
                    "core" => &["voice-isolation", "ipc-control", "autostart"],
                    other => return Err(anyhow!("unknown setup choice '{}'", other)),
                };
                let keep: Vec<String> = if choice == "full" {
                    available.clone()
                } else {
                    wanted
                        .iter()
                        .filter(|id| available.iter().any(|a| a == *id))
                        .map(|id| id.to_string())
                        .collect()
                };
                features::set_installed_features(&self.profile_path, &keep, now)?;
                let choice_owned = choice.clone();
                self.update_settings(|cfg| {
                    cfg.setup_choice = choice_owned.clone();
                    if choice_owned == "tray" {
                        cfg.close_to_tray = true;
                    }
                })?;
                // Refresh the installed set now: the Start processor path reads
                // the feature state and must see the new preset immediately.
                self.state = features::FeatureState::load_or_default(&self.profile_path, now)?;
                let label = match choice.as_str() {
                    "full" => "full app",
                    "tray" => "tray only",
                    _ => "background processor only",
                };
                // The core and tray presets both run the background processor,
                // so start it right away. Without this the user closes the
                // window after setup and nothing processes audio.
                if matches!(choice_owned.as_str(), "core" | "tray") {
                    match self.start_processor() {
                        Ok(start_msg) => Ok(format!("Setup mode set to {label}. {start_msg}")),
                        Err(e) => Ok(format!(
                            "Setup mode set to {label}, but the processor could not start yet: {e:#}. Use Start processor on the Home page after fixing the issue."
                        )),
                    }
                } else {
                    Ok(format!("Setup mode set to {label}."))
                }
            })(),
            Action::ReopenSetup => self
                .update_settings(|cfg| cfg.setup_choice.clear())
                .map(|_| String::new()),
            Action::SetCustomBg(hex) => self
                .save_color_setting(PickTarget::Bg, &hex)
                .map(|_| String::new()),
            Action::SetCustomCard(hex) => self
                .save_color_setting(PickTarget::Card, &hex)
                .map(|_| String::new()),
            Action::SetCloseToTray(enabled) => (|| {
                if enabled && !self.tray_available() {
                    return Err(anyhow!(
                        "System tray controls are not installed. Install 'System tray controls' on the Features page first."
                    ));
                }
                self.update_settings(|cfg| cfg.close_to_tray = enabled)?;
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
            Action::ReloadProfile => (|| {
                self.reload_profile();
                Ok("Reloaded the voice profile from disk.".to_string())
            })(),
            Action::InstallAllFeatures => (|| {
                let ids: Vec<String> = features::available_ids();
                let msg = features::install_features(&self.profile_path, &ids, now)?;
                Ok(msg)
            })(),
            Action::RemoveOptionalFeatures => (|| {
                let keep: Vec<String> = features::catalog()
                    .iter()
                    .filter(|f| f.available && f.core && self.state.is_installed(f.id))
                    .map(|f| f.id.to_string())
                    .collect();
                let msg = features::set_installed_features(&self.profile_path, &keep, now)?;
                Ok(msg)
            })(),
            Action::ResetSoundSettings => (|| {
                self.confirm_reset_settings = false;
                let fresh = Config::default();
                self.update_settings(|cfg| {
                    let keep_language = cfg.language.clone();
                    let keep_theme = cfg.theme.clone();
                    let keep_accent = cfg.accent.clone();
                    let keep_icon = cfg.icon_accent.clone();
                    let keep_bg = cfg.custom_bg.clone();
                    let keep_card = cfg.custom_card.clone();
                    let keep_profile = cfg.profile_name.clone();
                    let keep_setup = cfg.setup_choice.clone();
                    let keep_close = cfg.close_to_tray;
                    *cfg = fresh.clone();
                    cfg.language = keep_language;
                    cfg.theme = keep_theme;
                    cfg.accent = keep_accent;
                    cfg.icon_accent = keep_icon;
                    cfg.custom_bg = keep_bg;
                    cfg.custom_card = keep_card;
                    cfg.profile_name = keep_profile;
                    cfg.setup_choice = keep_setup;
                    cfg.close_to_tray = keep_close;
                })?;
                if self.live_running
                    && self.state.is_installed("ipc-control")
                    && ipc::request_command(
                        &["reload".to_string()],
                        &config::ipc_token_path(&self.profile_path),
                        None,
                    )
                    .is_ok()
                {
                    Ok("Sound settings reset to defaults and applied to the running processor.".to_string())
                } else {
                    Ok("Sound settings reset to defaults.".to_string())
                }
            })(),
            Action::ApplyPreset(id) => (|| {
                let (label, isolation, noise_strength, ml_strength) = preset_values(&id)
                    .ok_or_else(|| anyhow!("unknown preset '{}'", id))?;
                self.update_settings(|cfg| {
                    cfg.isolation = isolation;
                    cfg.adaptive_noise_floor = true;
                    cfg.adaptive_noise_strength = noise_strength;
                    cfg.ml_strength = ml_strength;
                })?;
                let applied = self.live_running
                    && self.state.is_installed("ipc-control")
                    && ipc::request_command(
                        &["reload".to_string()],
                        &config::ipc_token_path(&self.profile_path),
                        None,
                    )
                    .is_ok();
                if applied {
                    Ok(format!("Preset '{label}' applied to the running processor."))
                } else {
                    Ok(format!("Preset '{label}' saved."))
                }
            })(),
        };
        // Neural/AEC/loopback controls save automatically, so apply them to a
        // running listening test immediately instead of waiting for Apply.
        let result = match result {
            Ok(msg) if resync_monitor => {
                self.stop_monitor_silent();
                match self.start_monitor_session() {
                    Ok(()) => Ok(msg),
                    Err(e) => Err(anyhow!(
                        "The listening test stopped and could not restart: {:#}",
                        e
                    )),
                }
            }
            other => other,
        };
        match result {
            Ok(msg) => {
                if msg.is_empty() {
                    self.status = None;
                } else {
                    self.flash(msg);
                }
                self.error = None;
                if refresh_forms || after_command_refresh {
                    self.refresh(true);
                } else {
                    self.refresh_live();
                }
            }
            Err(e) => {
                self.error = Some(format!("{:#}", e));
                self.status = None;
                // Realign editable forms with persisted settings so a failed
                // save cannot leave the UI out of sync.
                self.sync_recommendation_form();
                self.sync_appearance_form();
                self.refresh_live();
            }
        }
    }

    /// True when the custom titlebar thinks the window is maximized or Windows
    /// itself snapped/maximized it (for example Win+Up or snap layouts).
    fn window_is_maximized(&self) -> bool {
        #[cfg(windows)]
        {
            if self.maximized_rect.is_some() {
                return true;
            }
            if self.window_hwnd != 0 {
                return unsafe {
                    windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(
                        self.window_hwnd as windows_sys::Win32::Foundation::HWND,
                    ) != 0
                };
            }
            false
        }
        #[cfg(not(windows))]
        {
            self.maximized_rect.is_some()
        }
    }

    fn cancel_picker(&mut self) {
        if self.pick_target.is_some() {
            self.set_window_topmost(false);
        }
        self.pick_target = None;
        self.pick_wait_release = false;
        self.pick_color = None;
    }

    /// Keep the app visible over other windows while the eyedropper is active
    /// so its live color preview banner can be seen while sampling the screen.
    #[cfg(windows)]
    fn set_window_topmost(&self, topmost: bool) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            FindWindowW, SetWindowPos, HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE,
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
            let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
            SetWindowPos(
                hwnd,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    #[cfg(not(windows))]
    fn set_window_topmost(&self, _topmost: bool) {}

    /// Poll the desktop while the eyedropper is active. After the Start click
    /// is released, the next left click on any screen pixel picks that color;
    /// right-click or Esc cancels.
    fn poll_screen_picker(&mut self, ctx: &egui::Context) -> Option<Action> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::POINT;
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
            };
            use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
            let mut pt = POINT { x: 0, y: 0 };
            unsafe {
                GetCursorPos(&mut pt);
            }
            let is_down = |vk: u16| -> bool {
                unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
            };
            let lmb = is_down(VK_LBUTTON);
            let cancel = is_down(VK_RBUTTON) || is_down(VK_ESCAPE);
            // Check cancel first so a quick Esc/right-click during the initial
            // button hold is not missed.
            if cancel {
                self.cancel_picker();
                ctx.request_repaint();
                return None;
            }
            if self.pick_wait_release {
                self.set_window_topmost(true);
                if lmb {
                    ctx.request_repaint_after(Duration::from_millis(30));
                    return None;
                }
                self.pick_wait_release = false;
            }
            if !lmb {
                if let Some(color) = screen_pixel_color(pt.x, pt.y) {
                    self.pick_color = Some(color);
                }
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                ctx.request_repaint_after(Duration::from_millis(30));
                return None;
            }
            let Some(color) = screen_pixel_color(pt.x, pt.y) else {
                // Do not fall back to an older hover sample: the user clicked a
                // specific pixel, so keep the picker active and ask for a retry.
                self.pick_color = None;
                self.pick_wait_release = true;
                self.error = Some(
                    "Could not read the screen color at that point. Click again, or press Esc to cancel."
                        .to_string(),
                );
                self.status = None;
                ctx.request_repaint();
                return None;
            };
            let hex = color_to_hex(color);
            let target = self.pick_target?;
            self.cancel_picker();
            ctx.request_repaint();
            Some(match target {
                PickTarget::Accent => Action::SetAccent(hex),
                PickTarget::Icon => Action::SetIconAccent(hex),
                PickTarget::Bg => Action::SetCustomBg(hex),
                PickTarget::Card => Action::SetCustomCard(hex),
            })
        }
        #[cfg(not(windows))]
        {
            let _ = ctx;
            self.cancel_picker();
            None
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
                let maximized = self.maximized_rect.is_some()
                    || windows_sys::Win32::UI::WindowsAndMessaging::IsZoomed(hwnd) != 0;
                if self.last_window_shape == Some((width, height, maximized)) {
                    return;
                }
                let radius = if maximized {
                    0
                } else {
                    (WINDOW_CORNER_RADIUS * ctx.pixels_per_point()).round() as i32
                };
                if apply_window_rounded_region(hwnd, width, height, radius) {
                    self.last_window_shape = Some((width, height, maximized));
                } else {
                    // Retry on the next frame instead of caching a stale shape.
                    self.last_window_shape = None;
                }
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
                FindWindowW, GetWindowRect, IsZoomed, SetWindowPos, ShowWindow,
                SystemParametersInfoW, SPI_GETWORKAREA, SWP_NOACTIVATE, SWP_NOREPOSITION,
                SWP_NOZORDER, SW_RESTORE,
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
                } else if IsZoomed(hwnd) != 0 {
                    // Maximized/snapped by Windows itself (Win+Up, snap layout,
                    // double-clicked native caption). Restore instead of
                    // treating the full work area as the previous rectangle.
                    ShowWindow(hwnd, SW_RESTORE);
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
        let lang = self.cfg.language.clone();
        let icon_id = self.icon_tex.id();
        egui::TopBottomPanel::top("mu_titlebar")
            .exact_height(50.0)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(p.titlebar)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let maximized_now = self.window_is_maximized();
                let border_px = (1.0 / ctx.pixels_per_point()).max(0.5);
                let border_rect = egui::Rect::from_min_max(
                    egui::pos2(full.min.x, full.max.y - border_px),
                    full.max,
                );
                ui.painter()
                    .rect_filled(border_rect, egui::CornerRadius::ZERO, p.border);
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
                    if self.window_is_maximized() {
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

                // Caption buttons are placed from the exact titlebar rect so
                // they touch the top/right window edges and the hover fill
                // covers the whole button. No layout centering can push them
                // outside the window or leave a gap above the icon.
                let btn_w = 46.0;
                let btn_h = full.height();
                let button_rect = |index: f32| {
                    egui::Rect::from_min_size(
                        egui::pos2(
                            full.max.x - btn_w * index,
                            full.min.y,
                        ),
                        egui::vec2(btn_w, btn_h),
                    )
                };
                let close_rect = button_rect(1.0);
                // Hover fills stay inside the window border: inset by the
                // physical border width and round the outer top-right corner
                // like the window itself. That keeps the border fitted around
                // the button instead of drawing a line across the red fill
                // when the Close tooltip is visible.
                let edge = if maximized_now { 0.0 } else { border_px };
                let close_fill_rect = egui::Rect::from_min_max(
                    egui::pos2(close_rect.min.x, close_rect.min.y + edge),
                    egui::pos2(close_rect.max.x - edge, close_rect.max.y - edge),
                );
                let close_fill_radius = egui::CornerRadius {
                    nw: 0,
                    ne: ((WINDOW_CORNER_RADIUS - edge).round().max(0.0)) as u8,
                    sw: 0,
                    se: 0,
                };
                let close_resp = caption_button(
                    ui,
                    p,
                    CaptionIcon::Close,
                    close_rect,
                    close_fill_rect,
                    close_fill_radius,
                    p.close_hover,
                    p.close_hover_fg,
                )
                .on_hover_text(i18n::t(&lang, "window.close"));
                if close_resp.clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let (icon, tip) = if maximized_now {
                    (CaptionIcon::Restore, i18n::t(&lang, "window.restore"))
                } else {
                    (CaptionIcon::Maximize, i18n::t(&lang, "window.maximize"))
                };
                let max_rect = button_rect(2.0);
                let max_fill_rect = egui::Rect::from_min_max(
                    egui::pos2(max_rect.min.x, max_rect.min.y + edge),
                    egui::pos2(max_rect.max.x, max_rect.max.y - edge),
                );
                let max_resp = caption_button(
                    ui,
                    p,
                    icon,
                    max_rect,
                    max_fill_rect,
                    egui::CornerRadius::ZERO,
                    p.hover,
                    p.text,
                )
                .on_hover_text(tip);
                if max_resp.clicked() {
                    self.toggle_maximize();
                }
                let min_tip = if self.cfg.close_to_tray && self.tray_available() {
                    i18n::t(&lang, "window.minimize_tray")
                } else {
                    i18n::t(&lang, "window.minimize")
                };
                let min_rect = button_rect(3.0);
                let min_fill_rect = egui::Rect::from_min_max(
                    egui::pos2(min_rect.min.x, min_rect.min.y + edge),
                    egui::pos2(min_rect.max.x, min_rect.max.y - edge),
                );
                let min_resp = caption_button(
                    ui,
                    p,
                    CaptionIcon::Minimize,
                    min_rect,
                    min_fill_rect,
                    egui::CornerRadius::ZERO,
                    p.hover,
                    p.text,
                )
                .on_hover_text(min_tip);
                if min_resp.clicked() {
                    self.minimize_window(ctx);
                }

            });
    }

    fn draw_sidebar(&mut self, ctx: &egui::Context, p: &Palette, actions: &mut Vec<Action>) {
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
                let lang = self.cfg.language.clone();
                for (tab, icon, label) in [
                    (Tab::Home, NavIcon::Home, i18n::t(&lang, "nav.home")),
                    (Tab::Calibration, NavIcon::Calibration, i18n::t(&lang, "nav.calibration")),
                    (Tab::Features, NavIcon::Features, i18n::t(&lang, "nav.features")),
                    (Tab::Updates, NavIcon::Updates, i18n::t(&lang, "nav.updates")),
                    (Tab::Recommendations, NavIcon::Recommendations, i18n::t(&lang, "nav.recommendations")),
                ] {
                    if nav_item(ui, p, self.tab == tab, icon, label).clicked() {
                        self.tab = tab;
                    }
                    ui.add_space(4.0);
                }
                ui.add_space(8.0);
                sidebar_divider(ui, p);
                ui.add_space(8.0);
                if nav_item(ui, p, self.tab == Tab::Settings, NavIcon::Settings, i18n::t(&lang, "nav.settings")).clicked() {
                    self.tab = Tab::Settings;
                }

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(2.0);
                    let file_name = if self.cfg.profile_name.is_empty() {
                        self.profile_path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("profile.toml")
                            .to_string()
                    } else {
                        self.cfg.profile_name.clone()
                    };
                    let folder = self
                        .profile_path
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default();
                    // Match the status card with a compact profile pill so the
                    // active profile looks intentional instead of floating text.
                    let profile_pill = egui::Frame::new()
                        .fill(p.input)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(egui::CornerRadius::same(11))
                        .inner_margin(egui::Margin::symmetric(11, 9))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    egui::RichText::new(i18n::t(&lang, "home.profile_name"))
                                        .size(12.0)
                                        .color(p.muted),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&file_name)
                                                    .font(display_font(13.0))
                                                    .color(p.text),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                            });
                        });
                    profile_pill.response.on_hover_text(i18n::fmt(
                        &lang,
                        "settings.folder",
                        &[("path", &format!("\n{}", folder))],
                    ));
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(p.card)
                        .stroke(egui::Stroke::new(1.0_f32, p.border))
                        .corner_radius(egui::CornerRadius::same(13))
                        .inner_margin(egui::Margin::symmetric(12, 10))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::vec2(12.0, 16.0),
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
                                    egui::RichText::new(i18n::t(
                                        &lang,
                                        if self.live_running {
                                            "status.running"
                                        } else {
                                            "status.stopped"
                                        },
                                    ))
                                    .font(display_font(13.0))
                                    .color(if self.live_running { p.text } else { p.muted }),
                                );
                            });
                        });
                    ui.add_space(10.0);
                    let test_active = self.monitor.is_some();
                    let test_label = i18n::t(
                        &lang,
                        if test_active {
                            "home.test_mode_stop"
                        } else {
                            "home.test_mode"
                        },
                    );
                    let test_resp = sidebar_test_button(ui, p, test_label, test_active)
                        .on_hover_text(i18n::t(&lang, "home.test_mode_hint"));
                    if test_resp.clicked() {
                        actions.push(if test_active {
                            Action::StopMonitor
                        } else {
                            Action::StartMonitor
                        });
                    }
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
        let lang = self.cfg.language.clone();
        page_heading(
            ui,
            p,
            i18n::t(&lang, "home.title"),
            i18n::t(&lang, "home.subtitle"),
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
                        i18n::t(
                            &lang,
                            if self.live_running {
                                "home.running_title"
                            } else {
                                "home.stopped_title"
                            },
                        ),
                        18.0,
                        p.heading,
                    ));
                    ui.label(
                        egui::RichText::new(i18n::t(
                            &lang,
                            if self.live_running {
                                "home.running_sub"
                            } else {
                                "home.stopped_sub"
                            },
                        ))
                        .size(14.0)
                        .color(p.muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let can_stop = self.live_running;
                    // The audio processor can start without Live IPC control; IPC
                    // only adds live telemetry and live controls. Stop uses the
                    // local stop-request file when IPC is unavailable.
                    let can_start = !self.live_running && self.enroll.is_none();
                    if secondary_button(ui, p, i18n::t(&lang, "common.stop"), can_stop)
                        .on_hover_text("Stop the background processor.")
                        .clicked()
                    {
                        actions.push(Action::StopProcessor);
                    }
                    if primary_button(ui, p, i18n::t(&lang, "common.start"), can_start)
                        .on_hover_text("Start the background audio processor with the current settings.")
                        .clicked()
                    {
                        actions.push(Action::StartProcessor);
                    }
                });
            });
            if !self.state.is_installed("ipc-control") {
                ui.add_space(10.0);
                ui.colored_label(p.warning, i18n::t(&lang, "home.start_hint_no_ipc"));
            } else if self.live_running {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "home.tray_hint"))
                        .size(14.0)
                        .color(p.muted),
                );
            }
            if let Some(msg) = &self.live_message {
                ui.add_space(10.0);
                ui.colored_label(p.warning, msg);
            }
            ui.add_space(14.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "home.presets"))
                    .size(13.5)
                    .color(p.muted),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for (id, key, tip) in [
                    ("noisy", "home.preset_noisy", "Isolation 0.75, noise gate 0.90, neural 0.80"),
                    ("voices", "home.preset_voices", "Isolation 1.00, noise gate 0.85, neural 0.90"),
                    ("quiet", "home.preset_quiet", "Isolation 0.45, noise gate 0.35, neural 0.50"),
                ] {
                    if compact_button(ui, p, i18n::t(&lang, key), true)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        actions.push(Action::ApplyPreset(id.to_string()));
                    }
                }
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "home.preset_hint"))
                    .size(12.5)
                    .color(p.faint),
            );
            if let Some(st) = self.live_status.clone() {
                ui.add_space(18.0);
                ui.separator();
                ui.add_space(18.0);
                ui.spacing_mut().item_spacing.x = 10.0;
                let stats: [(&str, String); 8] = [
                    (i18n::t(&lang, "calibration.voice_prob"), format!("{:.0}%", st.voice_prob * 100.0)),
                    (i18n::t(&lang, "calibration.rms"), format!("{:.1} dBFS", st.rms_dbfs)),
                    (i18n::t(&lang, "home.output_gain"), format!("{:.1} dB", st.gain_db)),
                    (i18n::t(&lang, "home.latency"), format!("{:.0} ms", st.lat_ms)),
                    (i18n::t(&lang, "home.dsp_time"), format!("{:.1} us", st.dsp_us)),
                    (i18n::t(&lang, "home.buffer"), st.buffer.clone()),
                    (i18n::t(&lang, "home.peak_buffer"), format!("{}", st.peak_buf)),
                    (i18n::t(&lang, "home.underruns"), format!("{}", st.underruns)),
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
                ui.add_space(14.0);
                meter_bar(
                    ui,
                    p,
                    i18n::t(&lang, "calibration.voice_prob"),
                    st.voice_prob.clamp(0.0, 1.0),
                    p.accent,
                    &format!("{:.0}%", st.voice_prob * 100.0),
                );
                ui.add_space(8.0);
                let level = ((st.rms_dbfs + 60.0) / 60.0).clamp(0.0, 1.0);
                meter_bar(
                    ui,
                    p,
                    i18n::t(&lang, "calibration.rms"),
                    level,
                    if level > 0.88 { p.warning } else { p.success },
                    &format!("{:.1} dBFS", st.rms_dbfs),
                );
                ui.add_space(8.0);
                timeline_sparkline(
                    ui,
                    p,
                    &self.live_history,
                    &self.live_vad_history,
                    &self.live_gain_history,
                    i18n::t(&lang, "home.timeline"),
                );
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    let feature_chip = |ui: &mut egui::Ui, name: &str, on: bool| {
                        let (fill, fg) = if on {
                            (p.success_bg, p.success)
                        } else {
                            (p.input, p.faint)
                        };
                        badge(ui, p, &format!("{} {}", name, if on { "ON" } else { "off" }), fill, fg);
                    };
                    feature_chip(ui, i18n::t(&lang, "home.neural_mask"), st.ml_active);
                    feature_chip(ui, i18n::t(&lang, "home.neural_vad"), st.neural_vad);
                    feature_chip(
                        ui,
                        &if st.aec { format!("AEC {:.0} dB", st.erle_db) } else { "AEC".to_string() },
                        st.aec,
                    );
                    if st.pitch_hz > 0.0 {
                        badge(
                            ui,
                            p,
                            &format!("{} {:.0} Hz", i18n::t(&lang, "home.pitch"), st.pitch_hz),
                            p.accent_soft,
                            p.text,
                        );
                    }
                    if !st.profile.is_empty() && st.profile != "default" {
                        badge(
                            ui,
                            p,
                            &format!("{} {}", i18n::t(&lang, "home.profile_name"), st.profile),
                            p.accent_soft,
                            p.text,
                        );
                    }
                });
                ui.add_space(16.0);
                ui.separator();
                ui.add_space(14.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                    let bypass_label = format!(
                        "{}: {}",
                        i18n::t(&lang, "home.bypass"),
                        if st.bypass { "ON" } else { "off" }
                    );
                    let bypass_label = bypass_label.as_str();
                    if compact_button(ui, p, bypass_label, true).clicked() {
                        actions.push(Action::Command(vec!["bypass".to_string()]));
                    }
                    let auto_label = format!(
                        "{}: {}",
                        i18n::t(&lang, "home.auto_level"),
                        if st.auto_level { "ON" } else { "off" }
                    );
                    let auto_label = auto_label.as_str();
                    if compact_button(
                        ui,
                        p,
                        auto_label,
                        self.state.is_installed("auto-level"),
                    )
                    .clicked()
                    {
                        actions.push(Action::Command(vec![
                            "auto-level".to_string(),
                            if st.auto_level { "off" } else { "on" }.to_string(),
                        ]));
                    }
                    let pres_label = format!(
                        "{}: {}",
                        i18n::t(&lang, "home.presence"),
                        if st.presence { "ON" } else { "off" }
                    );
                    let pres_label = pres_label.as_str();
                    if compact_button(
                        ui,
                        p,
                        pres_label,
                        self.state.is_installed("stereo-presence"),
                    )
                    .clicked()
                    {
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
                        i18n::t(&lang, "home.this_is_me"),
                        self.state.is_installed("voice-isolation"),
                    )
                    .clicked()
                    {
                        actions.push(Action::Command(vec!["me".to_string()]));
                    }
                    if compact_button(
                        ui,
                        p,
                        i18n::t(&lang, "home.not_me"),
                        self.state.is_installed("voice-isolation"),
                    )
                    .clicked()
                    {
                        actions.push(Action::Command(vec!["not-me".to_string()]));
                    }
                    if compact_button(ui, p, i18n::t(&lang, "home.reset_noise"), true).clicked() {
                        actions.push(Action::Command(vec!["noise-reset".to_string()]));
                    }
                });
            }
        });

        section_heading(ui, p, i18n::t(&lang, "home.devices_section"));
        card(ui, p, |ui| {
            if let Some(err) = &self.devices_error {
                ui.colored_label(p.error, err);
            }
            let inputs = self.devices_in.clone();
            let outputs = self.devices_out.clone();
            let mut cfg_input = self.cfg.input.clone();
            let mut cfg_output = self.cfg.output.clone();

            // Two centered rows instead of a Grid: fixed-width label columns
            // keep the labels and combo boxes vertically centered and aligned.
            device_combo_row(
                ui,
                p,
                &lang,
                i18n::t(&lang, "home.input_device"),
                "mu_input_device",
                &mut cfg_input,
                &inputs,
            );
            ui.add_space(12.0);
            device_combo_row(
                ui,
                p,
                &lang,
                i18n::t(&lang, "home.output_device"),
                "mu_output_device",
                &mut cfg_output,
                &outputs,
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if compact_button(ui, p, i18n::t(&lang, "home.refresh_devices"), true).clicked() {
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
                        ui.label(
                            egui::RichText::new(i18n::t(&lang, "home.voice_gain"))
                                .size(14.0)
                                .color(p.text),
                        );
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
                        ui.label(
                            egui::RichText::new(i18n::t(&lang, "home.isolation"))
                                .size(14.0)
                                .color(p.text),
                        );
                    },
                );
                ui.add_enabled(
                    self.state.is_installed("voice-isolation"),
                    egui::Slider::new(&mut self.cfg.isolation, 0.0..=1.0).fixed_decimals(2),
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
                            egui::RichText::new(i18n::t(&lang, "home.presence_strength"))
                                .size(14.0)
                                .color(p.text),
                        );
                    },
                );
                ui.add_enabled(
                    self.state.is_installed("stereo-presence"),
                    egui::Slider::new(&mut self.cfg.presence_strength, 0.0..=1.0).fixed_decimals(2),
                );
            });
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 32.0;
                ui.add_enabled(
                    self.state.is_installed("auto-level"),
                    egui::Checkbox::new(
                        &mut self.cfg.auto_level,
                        i18n::t(&lang, "home.auto_level"),
                    ),
                );
                ui.add_enabled(
                    self.state.is_installed("stereo-presence"),
                    egui::Checkbox::new(
                        &mut self.cfg.presence,
                        i18n::t(&lang, "home.presence"),
                    ),
                );
            });
            ui.add_space(18.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if primary_button(ui, p, i18n::t(&lang, "home.save_apply"), true).clicked() {
                    actions.push(Action::ApplySound);
                }
                if self.cfg.gain_db.abs() > 24.0 {
                    ui.colored_label(
                        p.warning,
                        i18n::t(&lang, "home.high_gain_warning"),
                    );
                }
            });
            if !self.state.is_installed("auto-level")
                || !self.state.is_installed("stereo-presence")
                || !self.state.is_installed("voice-isolation")
            {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "home.gated_hint"))
                        .size(13.0)
                        .color(p.muted),
                );
            }
            self.cfg.input = cfg_input;
            self.cfg.output = cfg_output;
        });

        section_heading(ui, p, i18n::t(&lang, "home.profile_section"));
        card(ui, p, |ui| {
            if self.enroll.is_some() {
                if let Some(job) = &self.enroll {
                    let total = (job.seconds + 3) as f32;
                    let elapsed = job.started.elapsed().as_secs_f32();
                    let frac = (elapsed / total).clamp(0.0, 1.0);
                    ui.label(title_text(
                        i18n::t(&lang, "home.enroll_progress"),
                        16.0,
                        p.heading,
                    ));
                    ui.add_space(12.0);
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .show_percentage()
                            .fill(p.accent),
                    );
                    let remaining = format!("{:.0}", (total - elapsed).max(0.0));
                    ui.label(i18n::fmt(
                        &lang,
                        "home.enroll_remaining",
                        &[("n", &remaining)],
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
                                egui::RichText::new(i18n::t(&lang, "home.sample_length"))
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
                    if primary_button(ui, p, i18n::t(&lang, "home.enroll"), can_enroll).clicked() {
                        actions.push(Action::StartEnroll);
                    }
                    if self.live_running {
                        ui.label(
                            egui::RichText::new(i18n::t(&lang, "home.stop_before_enroll"))
                                .size(13.0)
                                .color(p.muted),
                        );
                    } else if !self.state.is_installed("voice-isolation") {
                        ui.label(
                            egui::RichText::new(i18n::t(&lang, "home.voice_not_installed"))
                                .size(13.0)
                                .color(p.muted),
                        );
                    }
                });
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "home.enroll_hint"))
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
                                egui::RichText::new(i18n::t(&lang, "home.profile_trained"))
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
                                egui::RichText::new(i18n::t(&lang, "home.profile_untrained"))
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

    /// First-run setup choice shown once after install: full app, tray only,
    /// or background processor only. The choice is stored in settings.
    fn draw_setup_dialog(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let lang = self.cfg.language.clone();
        egui::Modal::new(egui::Id::new("mu_setup_dialog"))
            .backdrop_color(egui::Color32::from_black_alpha(120))
            .frame(
                egui::Frame::new()
                    .fill(p.card)
                    .stroke(egui::Stroke::new(1.0_f32, p.border_strong))
                    .corner_radius(egui::CornerRadius::same(14))
                    .inner_margin(egui::Margin::same(24)),
            )
            .show(ctx, |ui| {
                ui.set_width(560.0);
                // Number keys choose a setup mode without a mouse.
                let key_choice = if ui.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Num1)
                }) {
                    Some("full")
                } else if ui.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Num2)
                }) {
                    Some("tray")
                } else if ui.input_mut(|i| {
                    i.consume_key(egui::Modifiers::NONE, egui::Key::Num3)
                }) {
                    Some("core")
                } else {
                    None
                };
                if let Some(choice) = key_choice {
                    actions.push(Action::ChooseSetup(choice.to_string()));
                }
                ui.label(title_text(i18n::t(&lang, "setup.title"), 22.0, p.heading));
                ui.add_space(6.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(i18n::t(&lang, "setup.desc"))
                            .size(14.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                ui.add_space(16.0);
                for (index, (id, title_key, desc_key, recommended)) in [
                    ("full", "setup.full", "setup.full_desc", true),
                    ("tray", "setup.tray", "setup.tray_desc", false),
                    ("core", "setup.core", "setup.core_desc", false),
                ]
                .into_iter()
                .enumerate()
                {
                    let frame = egui::Frame::new()
                        .fill(p.input)
                        .stroke(egui::Stroke::new(1.0_f32, p.border_strong))
                        .corner_radius(egui::CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(14));
                    let inner = frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 10.0;
                            badge(ui, p, &format!("{}", index + 1), p.accent_soft, p.text);
                            ui.label(title_text(i18n::t(&lang, title_key), 16.0, p.heading));
                            if recommended {
                                badge(
                                    ui,
                                    p,
                                    i18n::t(&lang, "setup.recommended"),
                                    p.success_bg,
                                    p.success,
                                );
                            }
                        });
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(i18n::t(&lang, desc_key))
                                    .size(13.5)
                                    .color(p.muted),
                            )
                            .wrap(),
                        );
                    });
                    let click = ui
                        .interact(
                            inner.response.rect,
                            ui.id().with(("mu_setup_option", id)),
                            egui::Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if click.hovered() {
                        ui.painter().rect_stroke(
                            inner.response.rect,
                            egui::CornerRadius::same(10),
                            egui::Stroke::new(1.5_f32, p.accent),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if click.clicked() {
                        actions.push(Action::ChooseSetup(id.to_string()));
                    }
                    ui.add_space(8.0);
                }
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "setup.shortcuts_hint"))
                        .size(13.0)
                        .color(p.muted),
                );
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
        let lang = self.cfg.language.clone();
        page_heading(
            ui,
            p,
            i18n::t(&lang, "features.title"),
            i18n::t(&lang, "features.subtitle"),
        );
        card(ui, p, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.label(title_text(i18n::t(&lang, "features.setup_title"), 16.0, p.heading));
                let mode_key = match self.cfg.setup_choice.as_str() {
                    "full" => "features.setup_value_full",
                    "tray" => "features.setup_value_tray",
                    "core" => "features.setup_value_core",
                    _ => "features.setup_value_unset",
                };
                ui.label(
                    egui::RichText::new(i18n::t(&lang, mode_key))
                        .size(14.0)
                        .color(p.muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_button(ui, p, i18n::t(&lang, "setup.change"), true).clicked() {
                        actions.push(Action::ReopenSetup);
                    }
                });
            });
        });
        ui.add_space(14.0);
        card(ui, p, |ui| {
            let all = features::catalog();
            let available_count = all.iter().filter(|f| f.available).count();
            let installed_count = all
                .iter()
                .filter(|f| f.available && self.state.is_installed(f.id))
                .count();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.feature_filter)
                        .hint_text(i18n::t(&lang, "features.filter_hint"))
                        .desired_width(260.0),
                );
                ui.label(
                    egui::RichText::new(i18n::fmt(
                        &lang,
                        "features.count",
                        &[
                            ("installed", &installed_count.to_string()),
                            ("total", &available_count.to_string()),
                        ],
                    ))
                    .size(13.0)
                    .color(p.muted),
                );
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                if compact_button(
                    ui,
                    p,
                    i18n::t(&lang, "features.install_all"),
                    installed_count < available_count,
                )
                .clicked()
                {
                    actions.push(Action::InstallAllFeatures);
                }
                let optional_installed = all
                    .iter()
                    .any(|f| f.available && !f.core && self.state.is_installed(f.id));
                if compact_button(
                    ui,
                    p,
                    i18n::t(&lang, "features.remove_optional"),
                    optional_installed,
                )
                .clicked()
                {
                    actions.push(Action::RemoveOptionalFeatures);
                }
            });
        });
        ui.add_space(18.0);
        let filter = self.feature_filter.trim().to_ascii_lowercase();
        let mut shown = 0usize;
        for f in features::catalog() {
            if !filter.is_empty() {
                let hay = format!("{} {} {}", f.name, f.id, f.description).to_ascii_lowercase();
                if !hay.contains(&filter) {
                    continue;
                }
            }
            shown += 1;
            let installed = self.state.is_installed(f.id);
            card(ui, p, |ui| {
                // Title and identifier on their own line, badges on a separate
                // row, then description and footer. This keeps the Features
                // section open and readable instead of cramming everything
                // onto one crowded line.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    ui.label(title_text(f.name, 17.0, p.heading));
                    ui.label(
                        egui::RichText::new(format!("({})", f.id))
                            .size(13.0)
                            .color(p.faint),
                    );
                });
                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
                    if f.core {
                        badge(ui, p, i18n::t(&lang, "features.core"), p.input, p.muted);
                    }
                    if installed {
                        badge(ui, p, i18n::t(&lang, "features.installed"), p.success_bg, p.success);
                    }
                    if !installed {
                        badge(ui, p, i18n::t(&lang, "features.not_installed"), p.input, p.muted);
                    }
                    if !f.available {
                        badge(
                            ui,
                            p,
                            i18n::t(&lang, "features.not_available"),
                            p.input,
                            p.muted,
                        );
                    }
                    if rec_ids.iter().any(|id| id == f.id) {
                        badge(ui, p, i18n::t(&lang, "features.unused"), p.input, p.warning);
                    }
                });
                ui.add_space(14.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(f.description)
                            .size(14.0)
                            .color(p.muted),
                    )
                    .wrap(),
                );
                if installed && matches!(f.id, "neural-isolation" | "neural-vad" | "echo-cancellation" | "loopback-reference") {
                    ui.add_space(14.0);
                    ui.separator();
                    ui.add_space(14.0);
                    feature_audio_controls(ui, p, &lang, f.id, &mut self.cfg, actions);
                }
                ui.add_space(18.0);
                ui.separator();
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if installed {
                        let last = self
                            .state
                            .last_used
                            .get(f.id)
                            .copied()
                            .unwrap_or(now);
                        let age = features::format_age(now, last);
                        ui.label(
                            egui::RichText::new(i18n::fmt(
                                &lang,
                                "features.last_used",
                                &[("age", &age)],
                            ))
                            .size(13.0)
                            .color(p.muted),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if secondary_button(ui, p, i18n::t(&lang, "features.uninstall"), true).clicked() {
                                    actions.push(Action::UninstallFeature(f.id.to_string()));
                                }
                            },
                        );
                    } else if f.available {
                        ui.label(
                            egui::RichText::new(i18n::t(&lang, "features.not_installed_yet"))
                                .size(13.0)
                                .color(p.muted),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if primary_button(ui, p, i18n::t(&lang, "features.install"), true).clicked() {
                                    actions.push(Action::InstallFeature(f.id.to_string()));
                                }
                            },
                        );
                    } else {
                        ui.label(
                            egui::RichText::new(i18n::t(&lang, "features.not_available_build"))
                                .size(13.0)
                                .color(p.muted),
                        );
                    }
                });
            });
            ui.add_space(16.0);
        }
        if shown == 0 {
            card(ui, p, |ui| {
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "features.none_match"))
                        .size(14.0)
                        .color(p.muted),
                );
            });
        }
    }

    fn draw_updates(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let now = features::now_unix();
        let lang = self.cfg.language.clone();
        page_heading(
            ui,
            p,
            i18n::t(&lang, "updates.title"),
            i18n::t(&lang, "updates.subtitle"),
        );
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "updates.status"), 17.0, p.heading));
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(i18n::fmt(
                    &lang,
                    "updates.current",
                    &[("v", &self.update.current_version)],
                ))
                .size(13.0)
                .color(p.muted),
            );
            ui.label(
                egui::RichText::new(i18n::t(&lang, "updates.channel"))
                    .size(13.0)
                    .color(p.muted),
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if self.update.busy() {
                    ui.spinner();
                }
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.update.message)
                            .size(14.0)
                            .color(if self.update.busy() { p.accent } else { p.text }),
                    )
                    .wrap(),
                );
            });
            if let Some(v) = &self.update.pending_version {
                ui.add_space(12.0);
                let install_enabled = self.state.is_installed("auto-update") && !self.update.busy();
                egui::Frame::new()
                    .fill(p.success_bg)
                    .stroke(egui::Stroke::new(1.0_f32, alpha(p.success, 110)))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(14, 10))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            egui::RichText::new(i18n::fmt(
                                &lang,
                                "updates.staged",
                                &[("v", v)],
                            ))
                            .size(13.0)
                            .color(p.text),
                        );
                        ui.add_space(8.0);
                        if primary_button(
                            ui,
                            p,
                            i18n::t(&lang, "updates.install_now"),
                            install_enabled,
                        )
                        .clicked()
                        {
                            actions.push(Action::InstallUpdateNow);
                        }
                    });
            }
            if let Some(ts) = self.update.last_checked {
                ui.add_space(8.0);
                let age = features::format_age(now, ts);
                ui.label(
                    egui::RichText::new(i18n::fmt(
                        &lang,
                        "updates.last_checked",
                        &[("age", &age)],
                    ))
                    .size(13.0)
                    .color(p.muted),
                );
            }
            let auto_feature = self.state.is_installed("auto-update");
            if !auto_feature {
                ui.add_space(4.0);
                ui.colored_label(p.warning, i18n::t(&lang, "updates.feature_missing"));
            }
            ui.add_space(16.0);
            let busy = self.update.busy();
            if primary_button(
                ui,
                p,
                i18n::t(&lang, "updates.check"),
                auto_feature && !busy,
            )
            .clicked()
            {
                actions.push(Action::CheckUpdates);
            }
        });

        section_heading(ui, p, i18n::t(&lang, "updates.preferences"));
        card(ui, p, |ui| {
            let mut auto = self.update.auto_update;
            let mut chosen = self.update.update_mode.clone();
            let auto_feature = self.state.is_installed("auto-update");
            if toggle_row(
                ui,
                p,
                auto,
                auto_feature,
                i18n::t(&lang, "updates.auto_check"),
                i18n::t(&lang, "updates.auto_check_desc"),
            )
            .clicked()
            {
                auto = !auto;
            }
            ui.add_space(16.0);
            ui.add_enabled_ui(auto_feature, |ui| {
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "updates.when_install"))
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
        let lang = self.cfg.language.clone();
        page_heading(
            ui,
            p,
            i18n::t(&lang, "recs.title"),
            i18n::t(&lang, "recs.subtitle"),
        );
        if !recs.is_empty() {
            for r in recs {
                card(ui, p, |ui| {
                    ui.label(title_text(
                        &i18n::fmt(&lang, "recs.uninstall_unused", &[("name", &r.name)]),
                        17.0,
                        p.heading,
                    ));
                    ui.add_space(4.0);
                    let days_unused = r.days_unused.to_string();
                    ui.label(
                        egui::RichText::new(i18n::fmt(
                            &lang,
                            "recs.unused_days",
                            &[("n", &days_unused)],
                        ))
                        .size(14.0)
                        .color(p.muted),
                    );
                    ui.add_space(12.0);
                    if secondary_button(ui, p, i18n::t(&lang, "common.uninstall"), true).clicked() {
                        actions.push(Action::UninstallFeature(r.id.clone()));
                    }
                });
                ui.add_space(18.0);
            }
        }
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "recs.settings"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "recs.intro"))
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
                i18n::t(&lang, "recs.toggle"),
                i18n::t(&lang, "recs.toggle_desc"),
            )
            .clicked()
            {
                self.rec_enabled = !rec_enabled;
                changed = true;
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "recs.days_label"))
                        .size(14.0)
                        .color(p.text),
                );
                let days_resp = ui.add_enabled(
                    rec_enabled,
                    egui::DragValue::new(&mut self.rec_days)
                        .range(1..=3650)
                        .suffix(format!(" {}", i18n::t(&lang, "recs.days_suffix"))),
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
                egui::RichText::new(i18n::t(&lang, "recs.never"))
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
                actions.push(self.recommendations_action());
            }
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                if secondary_button(
                    ui,
                    p,
                    i18n::t(&lang, "recs.off"),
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
        let lang = self.cfg.language.clone();
        page_heading(
            ui,
            p,
            i18n::t(&lang, "settings.title"),
            i18n::t(&lang, "settings.subtitle"),
        );

        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.theme"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.theme_desc"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            let current = self.cfg.theme.clone();
            let theme_w = ((ui.available_width() - 24.0) / 3.0).max(140.0);
            let accent = parse_hex_color(&config::resolve_accent(&self.cfg.accent)).unwrap_or_else(default_accent);
            let light_p = Palette::light_with_accent(accent);
            let dark_p = Palette::dark_with_accent(accent);
            let mono_p = Palette::monochrome(self.system_dark);
            let custom_p = Palette::custom(
                parse_hex_color(&self.cfg.custom_bg).unwrap_or(light_p.bg),
                parse_hex_color(&self.cfg.custom_card).unwrap_or(light_p.card),
                accent,
            );
            let preview_of = |pal: &Palette| ThemePreview {
                bg: pal.bg,
                panel: pal.card,
                border: pal.border,
                accent: pal.accent,
                line: pal.border_strong,
            };
            let system_theme = if self.system_dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            };
            let system_p = Palette::from_config(
                &Config {
                    theme: "system".to_string(),
                    ..self.cfg.clone()
                },
                system_theme,
            );
            let cards: [(&str, &str, &str, ThemePreview); 5] = [
                (
                    "system",
                    i18n::t(&lang, "theme.system"),
                    i18n::t(&lang, "theme.system_desc"),
                    preview_of(&system_p),
                ),
                (
                    "light",
                    i18n::t(&lang, "theme.light"),
                    i18n::t(&lang, "theme.light_desc"),
                    preview_of(&light_p),
                ),
                (
                    "dark",
                    i18n::t(&lang, "theme.dark"),
                    i18n::t(&lang, "theme.dark_desc"),
                    preview_of(&dark_p),
                ),
                (
                    "monochrome",
                    i18n::t(&lang, "theme.monochrome"),
                    i18n::t(&lang, "theme.monochrome_desc"),
                    preview_of(&mono_p),
                ),
                (
                    "custom",
                    i18n::t(&lang, "theme.custom"),
                    i18n::t(&lang, "theme.custom_desc"),
                    preview_of(&custom_p),
                ),
            ];
            for row in cards.chunks(3) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for (id, title, desc, preview) in row {
                        let selected = current == *id;
                        if theme_choice(ui, p, theme_w, selected, title, desc, *preview).clicked() {
                            actions.push(Action::SetTheme(id.to_string()));
                        }
                    }
                });
                ui.add_space(8.0);
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.accent"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.accent_desc"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            let current_accent = self.cfg.accent.clone();
            let win_hex = if self.cfg.accent == "windows" && !self.win_accent_hex.is_empty() {
                self.win_accent_hex.clone()
            } else {
                config::windows_accent_hex()
            };
            let win_color = parse_hex_color(&win_hex).unwrap_or_else(default_accent);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                let win_selected = current_accent == "windows";
                let win_label =
                    i18n::fmt(&lang, "settings.accent_follows", &[("hex", &win_hex)]);
                if accent_swatch(ui, p, win_color, win_selected)
                    .on_hover_text(&win_label)
                    .clicked()
                {
                    actions.push(Action::SetAccent("windows".to_string()));
                }
                let win_resp = if win_selected {
                    primary_button(ui, p, &win_label, true)
                } else {
                    secondary_button(ui, p, &win_label, true)
                };
                if win_resp
                    .on_hover_text(i18n::t(&lang, "settings.windows_accent_hint"))
                    .clicked()
                {
                    actions.push(Action::SetAccent("windows".to_string()));
                }
                for (name, hex) in ACCENT_PRESETS {
                    let color = parse_hex_color(hex)
                        .unwrap_or_else(|| egui::Color32::from_rgb(79, 70, 229));
                    let selected = current_accent.eq_ignore_ascii_case(hex);
                    if accent_swatch(ui, p, color, selected)
                        .on_hover_text(name)
                        .clicked()
                        {
                            actions.push(Action::SetAccent(hex.to_string()));
                        }
                }
            });
            ui.add_space(16.0);
            let saved_accent_hex =
                effective_accent_hex(&self.cfg.accent, &self.win_accent_hex);
            color_setting_row(
                ui,
                p,
                i18n::t(&lang, "settings.custom_color"),
                &mut self.accent_hex,
                &saved_accent_hex,
                PickTarget::Accent,
                &mut self.pick_target,
                &mut self.pick_wait_release,
                &mut self.pick_color,
                actions,
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.pick_hint"))
                    .size(13.0)
                    .color(p.muted),
            );
            if self.cfg.theme == "monochrome" {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "settings.mono_note"))
                        .size(13.0)
                        .color(p.warning),
                );
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.icon_color"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.icon_color_desc"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            let current_icon = self.cfg.icon_accent.clone();
            let resolved_icon = effective_icon_hex(&self.cfg, &self.win_accent_hex);
            let icon_color = parse_hex_color(&resolved_icon).unwrap_or_else(default_accent);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                accent_swatch(ui, p, icon_color, true).on_hover_text(i18n::fmt(
                    &lang,
                    "settings.icon_current",
                    &[("hex", &resolved_icon)],
                ));
                let options = [
                    ("app", i18n::t(&lang, "settings.icon_match_accent")),
                    ("windows", i18n::t(&lang, "settings.icon_windows_accent")),
                    ("monochrome", i18n::t(&lang, "settings.icon_monochrome")),
                ];
                for (id, label) in options {
                    let selected = current_icon == id;
                    let clicked = if selected {
                        primary_button(ui, p, label, true).clicked()
                    } else {
                        secondary_button(ui, p, label, true).clicked()
                    };
                    if clicked && !selected {
                        actions.push(Action::SetIconAccent(id.to_string()));
                    }
                }
            });
            ui.add_space(16.0);
            color_setting_row(
                ui,
                p,
                i18n::t(&lang, "settings.icon_custom"),
                &mut self.icon_accent_hex,
                &resolved_icon,
                PickTarget::Icon,
                &mut self.pick_target,
                &mut self.pick_wait_release,
                &mut self.pick_color,
                actions,
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.icon_note"))
                    .size(13.0)
                    .color(p.muted),
            );
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.language"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.language_desc"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for lang in [crate::i18n::Lang::En, crate::i18n::Lang::Es, crate::i18n::Lang::De] {
                    let selected = crate::i18n::Lang::parse(&self.cfg.language) == lang;
                    let label = lang.label();
                    let clicked = if selected {
                        primary_button(ui, p, label, true).clicked()
                    } else {
                        secondary_button(ui, p, label, true).clicked()
                    };
                    if clicked && !selected {
                        actions.push(Action::SetLanguage(lang.id().to_string()));
                    }
                }
            });
        });

        if self.cfg.theme == "custom" {
            ui.add_space(18.0);
            card(ui, p, |ui| {
                ui.label(title_text(i18n::t(&lang, "settings.custom_colors_title"), 17.0, p.heading));
                ui.add_space(5.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "settings.custom_colors_desc"))
                        .size(14.0)
                        .color(p.muted),
                );
                ui.add_space(16.0);
                color_setting_row(
                    ui,
                    p,
                    i18n::t(&lang, "settings.bg"),
                    &mut self.custom_bg_hex,
                    &self.cfg.custom_bg,
                    PickTarget::Bg,
                    &mut self.pick_target,
                    &mut self.pick_wait_release,
                    &mut self.pick_color,
                    actions,
                );
                ui.add_space(12.0);
                color_setting_row(
                    ui,
                    p,
                    i18n::t(&lang, "settings.card"),
                    &mut self.custom_card_hex,
                    &self.cfg.custom_card,
                    PickTarget::Card,
                    &mut self.pick_target,
                    &mut self.pick_wait_release,
                    &mut self.pick_color,
                    actions,
                );
            });
        }

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.window_tray"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.window_tray_desc"))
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
                i18n::t(&lang, "settings.close_to_tray"),
                i18n::t(&lang, "settings.close_to_tray_desc"),
            )
            .clicked()
            {
                actions.push(Action::SetCloseToTray(!self.cfg.close_to_tray));
            }
            if !tray_ok {
                ui.add_space(8.0);
                ui.colored_label(p.warning, i18n::t(&lang, "settings.tray_missing"));
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.startup_title"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.startup_desc"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            let current = self.startup_mode;
            let options: [(Option<StartupMode>, &str, &str); 3] = [
                (
                    None,
                    i18n::t(&lang, "settings.startup_off"),
                    i18n::t(&lang, "settings.startup_off_desc"),
                ),
                (
                    Some(StartupMode::Core),
                    i18n::t(&lang, "settings.startup_core"),
                    i18n::t(&lang, "settings.startup_core_desc"),
                ),
                (
                    Some(StartupMode::Tray),
                    i18n::t(&lang, "settings.startup_tray"),
                    i18n::t(&lang, "settings.startup_tray_desc"),
                ),
            ];
            for (mode_opt, title, desc) in options {
                let selected = match (current, mode_opt) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                };
                let id = mode_opt.map(|m| m.id()).unwrap_or("off");
                if choice_row(ui, p, selected, title, desc).clicked() && !selected {
                    actions.push(Action::SetStartupMode(id.to_string()));
                }
                ui.add_space(8.0);
            }
            if !self.state.is_installed("autostart") {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "settings.startup_install_note"))
                        .size(13.0)
                        .color(p.muted),
                );
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.diagnostics_title"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.diagnostics_desc"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(14.0);
            let data_dir = self
                .profile_path
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| PathBuf::from("."));
            let log_path = data_dir.join("daemon.log");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                if compact_button(ui, p, i18n::t(&lang, "settings.open_data_folder"), true)
                    .clicked()
                {
                    if let Err(e) = open_path_in_file_manager(&data_dir) {
                        self.error = Some(format!("Could not open the data folder: {e:#}"));
                    }
                }
                if compact_button(ui, p, i18n::t(&lang, "settings.open_log"), log_path.exists())
                    .clicked()
                {
                    if let Err(e) = open_path_in_file_manager(&log_path) {
                        self.error = Some(format!("Could not open the daemon log: {e:#}"));
                    }
                }
                if compact_button(
                    ui,
                    p,
                    i18n::t(&lang, "settings.copy_diagnostics"),
                    true,
                )
                .clicked()
                {
                    let summary = diagnostics_summary(
                        &self.cfg,
                        &self.update.current_version,
                        self.live_running,
                        self.profile_trained,
                        self.profile_quality,
                        &self.state,
                    );
                    ui.ctx().copy_text(summary);
                    let msg = i18n::t(&lang, "settings.diagnostics_copied").to_string();
                    self.flash(msg);
                }
                if compact_button(ui, p, i18n::t(&lang, "settings.keyboard_help"), true)
                    .clicked()
                {
                    self.help_open = true;
                }
            });
            ui.add_space(14.0);
            if toggle_row(
                ui,
                p,
                self.reduced_motion,
                true,
                i18n::t(&lang, "settings.reduced_motion"),
                i18n::t(&lang, "settings.reduced_motion_desc"),
            )
            .clicked()
            {
                self.reduced_motion = !self.reduced_motion;
            }
            ui.add_space(14.0);
            ui.separator();
            ui.add_space(12.0);
            let confirm = self.confirm_reset_settings;
            let label = if confirm {
                i18n::t(&lang, "settings.reset_confirm")
            } else {
                i18n::t(&lang, "settings.reset_sound")
            };
            if secondary_button(ui, p, label, true).clicked() {
                if confirm {
                    actions.push(Action::ResetSoundSettings);
                } else {
                    self.confirm_reset_settings = true;
                }
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.reset_sound_desc"))
                    .size(13.0)
                    .color(p.muted),
            );
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "settings.about"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::fmt(
                    &lang,
                    "settings.about_text",
                    &[("v", &self.update.current_version)],
                ))
                .size(14.0)
                .color(p.muted),
            );
            if let Some((score, grade)) = self.profile_quality {
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(i18n::fmt(
                        &lang,
                        "calibration.quality",
                        &[("score", &score.to_string()), ("grade", grade)],
                    ))
                    .size(13.0)
                    .color(p.muted),
                );
            }
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "settings.credits_text"))
                    .size(13.0)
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
                    egui::RichText::new(i18n::fmt(
                        &lang,
                        "settings.folder",
                        &[("path", &folder)],
                    ))
                    .size(13.0)
                    .monospace()
                    .color(p.muted),
                )
                .wrap(),
            );
            ui.add_space(10.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}: {}",
                    i18n::t(&lang, "settings.shortcuts"),
                    i18n::t(&lang, "settings.shortcuts_hint")
                ))
                .size(13.0)
                .color(p.muted),
            );
        });
    }

    fn draw_calibration(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        actions: &mut Vec<Action>,
    ) {
        let lang = self.cfg.language.clone();
        page_heading(
            ui,
            p,
            i18n::t(&lang, "calibration.title"),
            i18n::t(&lang, "calibration.subtitle"),
        );
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "calibration.voice_prob"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "calibration.intro"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(10.0);
            match self.profile_quality {
                Some((score, grade)) => {
                    ui.label(
                        egui::RichText::new(i18n::fmt(
                            &lang,
                            "calibration.quality",
                            &[("score", &score.to_string()), ("grade", grade)],
                        ))
                        .size(14.0)
                        .color(if score >= 60 { p.success } else { p.warning }),
                    );
                }
                None => {
                    ui.label(
                        egui::RichText::new(i18n::t(&lang, "calibration.quality_none"))
                            .size(14.0)
                            .color(p.muted),
                    );
                }
            }
            ui.add_space(14.0);
            if let Some(st) = self.live_status.clone() {
                let prob = st.voice_prob.clamp(0.0, 1.0);
                meter_bar(
                    ui,
                    p,
                    i18n::t(&lang, "calibration.voice_prob"),
                    prob,
                    p.accent,
                    &format!("{:.0}%", prob * 100.0),
                );
                ui.add_space(8.0);
                let level = ((st.rms_dbfs + 60.0) / 60.0).clamp(0.0, 1.0);
                meter_bar(
                    ui,
                    p,
                    i18n::t(&lang, "calibration.rms"),
                    level,
                    if level > 0.88 { p.warning } else { p.success },
                    &format!("{:.1} dBFS", st.rms_dbfs),
                );
                ui.add_space(14.0);
                ui.columns(4, |cols| {
                    stat_tile(
                        &mut cols[0],
                        p,
                        i18n::t(&lang, "calibration.voice_prob"),
                        &format!("{:.0}%", prob * 100.0),
                    );
                    stat_tile(
                        &mut cols[1],
                        p,
                        i18n::t(&lang, "calibration.rms"),
                        &format!("{:.1} dBFS", st.rms_dbfs),
                    );
                    stat_tile(
                        &mut cols[2],
                        p,
                        i18n::t(&lang, "calibration.pitch"),
                        &if st.pitch_hz > 0.0 {
                            format!("{:.0} Hz", st.pitch_hz)
                        } else {
                            i18n::t(&lang, "calibration.none").to_string()
                        },
                    );
                    stat_tile(
                        &mut cols[3],
                        p,
                        i18n::t(&lang, "home.profile_name"),
                        if st.profile.is_empty() {
                            i18n::t(&lang, "calibration.default")
                        } else {
                            &st.profile
                        },
                    );
                });
                ui.add_space(12.0);
                let (pmin, pmax) = (self.profile_pitch_min, self.profile_pitch_max);
                ui.label(
                    egui::RichText::new(i18n::fmt(
                        &lang,
                        "calibration.profile_range",
                        &[("min", &format!("{:.0}", pmin)), ("max", &format!("{:.0}", pmax))],
                    ))
                    .size(13.0)
                    .color(p.muted),
                );
                ui.add_space(8.0);
                pitch_range_bar(
                    ui,
                    p,
                    pmin,
                    pmax,
                    if st.pitch_hz > 0.0 { Some(st.pitch_hz) } else { None },
                );
                if st.pitch_hz > 0.0 {
                    let in_range = st.pitch_hz >= pmin && st.pitch_hz <= pmax;
                    ui.add_space(6.0);
                    badge(
                        ui,
                        p,
                        if in_range {
                            i18n::t(&lang, "calibration.pitch_in_range")
                        } else {
                            i18n::t(&lang, "calibration.pitch_out_range")
                        },
                        if in_range { p.success_bg } else { p.error_bg },
                        if in_range { p.success } else { p.error },
                    );
                }
                ui.add_space(16.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(10.0, 10.0);
                    if primary_button(ui, p, i18n::t(&lang, "calibration.me"), true).clicked() {
                        actions.push(Action::Command(vec!["me".to_string()]));
                    }
                    if secondary_button(ui, p, i18n::t(&lang, "calibration.not_me"), true).clicked() {
                        actions.push(Action::Command(vec!["not-me".to_string()]));
                    }
                    ui.label(
                        egui::RichText::new(i18n::t(&lang, "calibration.labels_hint"))
                            .size(13.0)
                            .color(p.muted),
                    );
                });
            } else {
                ui.colored_label(p.warning, i18n::t(&lang, "calibration.need_processor"));
            }
        });

        ui.add_space(18.0);
        card(ui, p, |ui| {
            ui.label(title_text(i18n::t(&lang, "calibration.profiles_title"), 17.0, p.heading));
            ui.add_space(5.0);
            ui.label(
                egui::RichText::new(i18n::t(&lang, "calibration.profiles_intro"))
                    .size(14.0)
                    .color(p.muted),
            );
            ui.add_space(10.0);
            if compact_button(ui, p, i18n::t(&lang, "calibration.reload_profile"), true).clicked() {
                actions.push(Action::ReloadProfile);
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add(
                    egui::TextEdit::singleline(&mut self.profile_name_input)
                        .hint_text(i18n::t(&lang, "calibration.profile_name_hint"))
                        .desired_width(240.0)
                        .char_limit(crate::profiles::MAX_NAME_LEN),
                );
                let can_save = !self.profile_name_input.trim().is_empty();
                if primary_button(ui, p, i18n::t(&lang, "calibration.save_profile"), can_save).clicked() {
                    actions.push(Action::SaveProfile(self.profile_name_input.trim().to_string()));
                }
            });
            ui.add_space(12.0);
            ui.label(
                egui::RichText::new(&self.profile_summary)
                    .size(13.0)
                    .color(p.muted),
            );
            ui.add_space(10.0);
            if self.named_profiles.is_empty() {
                ui.label(
                    egui::RichText::new(i18n::t(&lang, "calibration.no_profiles"))
                        .size(13.0)
                        .color(p.faint),
                );
            } else {
                let profiles_now = self.named_profiles.clone();
                for np in &profiles_now {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let active = self.cfg.profile_name.eq_ignore_ascii_case(&np.name);
                        badge(
                            ui,
                            p,
                            &np.name,
                            if active { p.accent_soft } else { p.input },
                            if active { p.nav_active_fg } else { p.text },
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{}me {} / not-me {}",
                                if np.trained { "" } else { "untrained, " },
                                np.me_count,
                                np.not_me_count
                            ))
                            .size(13.0)
                            .color(p.muted),
                        );
                        if active {
                            badge(ui, p, i18n::t(&lang, "profiles.active"), p.success_bg, p.success);
                        } else if secondary_button(ui, p, i18n::t(&lang, "profiles.use"), true).clicked() {
                            actions.push(Action::UseProfile(np.name.clone()));
                        }
                    });
                    ui.add_space(4.0);
                }
            }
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
            ui.add(egui::Label::new(title_text(value, 19.0, p.heading)).truncate());
        });
}

/// Live Home timeline sparkline: voice probability (accent), VAD (green), and
/// isolation gain (amber) over the last ~10 seconds of status polls.
fn timeline_sparkline(
    ui: &mut egui::Ui,
    p: &Palette,
    voice: &std::collections::VecDeque<f32>,
    vad: &std::collections::VecDeque<f32>,
    gain: &std::collections::VecDeque<f32>,
    label: &str,
) {
    if voice.len() < 2 && vad.len() < 2 && gain.len() < 2 {
        return;
    }
    ui.label(egui::RichText::new(label).size(13.0).color(p.muted));
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(120.0), 48.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(8), p.input);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(8),
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let draw_series = |history: &std::collections::VecDeque<f32>, color: egui::Color32| {
        if history.len() < 2 {
            return;
        }
        let n = history.len();
        let mut points = Vec::with_capacity(n);
        for (i, value) in history.iter().enumerate() {
            let x =
                rect.left() + 4.0 + (rect.width() - 8.0) * (i as f32 / (n - 1) as f32);
            let y = rect.bottom() - 4.0 - (rect.height() - 8.0) * value.clamp(0.0, 1.0);
            points.push(egui::pos2(x, y));
        }
        painter.add(egui::Shape::line(
            points,
            egui::Stroke::new(1.8_f32, color),
        ));
    };
    draw_series(gain, p.warning);
    draw_series(vad, p.success);
    draw_series(voice, p.accent);
}

/// Horizontal pitch scale (60-500 Hz) that highlights the trained profile's
/// pitch range and marks the current detected pitch.
fn pitch_range_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    profile_min: f32,
    profile_max: f32,
    current: Option<f32>,
) {
    const SCALE_MIN: f32 = 60.0;
    const SCALE_MAX: f32 = 500.0;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(120.0), 40.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, egui::CornerRadius::same(10), p.input);
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(10),
        egui::Stroke::new(1.0_f32, p.border),
        egui::StrokeKind::Inside,
    );
    let x_of = |hz: f32| {
        rect.left()
            + 12.0
            + (rect.width() - 24.0)
                * ((hz.clamp(SCALE_MIN, SCALE_MAX) - SCALE_MIN) / (SCALE_MAX - SCALE_MIN))
    };
    let lo = profile_min.clamp(SCALE_MIN, SCALE_MAX);
    let hi = profile_max.clamp(SCALE_MIN, SCALE_MAX);
    if hi > lo {
        let band = egui::Rect::from_min_max(
            egui::pos2(x_of(lo), rect.top() + 12.0),
            egui::pos2(x_of(hi), rect.bottom() - 12.0),
        );
        painter.rect_filled(band, egui::CornerRadius::same(4), alpha(p.accent, 80));
        painter.rect_stroke(
            band,
            egui::CornerRadius::same(4),
            egui::Stroke::new(1.0_f32, p.accent),
            egui::StrokeKind::Inside,
        );
    }
    let tick_font = egui::FontId::new(10.0, egui::FontFamily::Monospace);
    painter.text(
        egui::pos2(rect.left() + 4.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "60",
        tick_font.clone(),
        p.faint,
    );
    painter.text(
        egui::pos2(rect.right() - 4.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        "500 Hz",
        tick_font,
        p.faint,
    );
    if let Some(hz) = current {
        let x = x_of(hz);
        painter.line_segment(
            [egui::pos2(x, rect.top() + 4.0), egui::pos2(x, rect.bottom() - 4.0)],
            egui::Stroke::new(2.0_f32, p.text),
        );
        painter.circle_filled(egui::pos2(x, rect.center().y), 4.0, p.text);
    }
}

/// Horizontal rounded meter bar with a soft accent fill, used for live voice
/// probability and input level meters.
fn meter_bar(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    fraction: f32,
    color: egui::Color32,
    value: &str,
) {
    let frac = fraction.clamp(0.0, 1.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.allocate_ui_with_layout(
            egui::vec2(150.0, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(egui::RichText::new(label).size(13.0).color(p.muted));
            },
        );
        let avail = (ui.available_width() - 74.0).max(60.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, 12.0), egui::Sense::hover());
        let painter = ui.painter();
        painter.rect_filled(rect, egui::CornerRadius::same(6), p.input);
        painter.rect_stroke(
            rect,
            egui::CornerRadius::same(6),
            egui::Stroke::new(1.0_f32, p.border),
            egui::StrokeKind::Inside,
        );
        if frac > 0.002 {
            let fill_w = (rect.width() * frac).max(6.0);
            let fill = egui::Rect::from_min_size(rect.min, egui::vec2(fill_w, rect.height()));
            painter.rect_filled(fill, egui::CornerRadius::same(6), color);
        }
        ui.label(
            egui::RichText::new(value)
                .size(13.0)
                .color(p.text)
                .family(egui::FontFamily::Monospace),
        );
    });
}

/// Draw the middle-click autoscroll ring at the anchor plus direction chevrons.
/// No text popup is shown: the ring is enough, and the first click stops the
/// autoscroll without activating anything under the pointer.
fn draw_autoscroll_overlay(
    ctx: &egui::Context,
    p: &Palette,
    origin: egui::Pos2,
    pointer: egui::Pos2,
) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("mu_autoscroll_overlay"),
    ));
    painter.circle_filled(origin, 17.0, alpha(p.bg, 210));
    painter.circle_stroke(origin, 17.0, egui::Stroke::new(2.0_f32, p.accent));
    painter.circle_filled(origin, 4.5, p.accent);
    let dy = pointer.y - origin.y;
    let dir = if dy > AUTOSCROLL_DEADZONE {
        1.0_f32
    } else if dy < -AUTOSCROLL_DEADZONE {
        -1.0_f32
    } else {
        0.0
    };
    if dir != 0.0 {
        let strength = ((dy.abs() - AUTOSCROLL_DEADZONE) * AUTOSCROLL_GAIN / AUTOSCROLL_MAX_SPEED).clamp(0.25, 1.0);
        let stroke = egui::Stroke::new(2.2_f32, alpha(p.accent, (strength * 235.0) as u8));
        for i in 0..2 {
            let y = origin.y + dir * (26.0 + i as f32 * 7.0);
            let half = 6.0 - i as f32 * 1.5;
            let tip = egui::pos2(origin.x, y + dir * 4.0);
            painter.line_segment([egui::pos2(origin.x - half, y - dir * 2.0), tip], stroke);
            painter.line_segment([egui::pos2(origin.x + half, y - dir * 2.0), tip], stroke);
        }
    }
}

fn tip_bubble(ui: &mut egui::Ui, p: &Palette, tip: &str) -> egui::Response {
    let font = display_font(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap("Tip".to_string(), font.clone(), p.muted);
    let size = egui::vec2(26.0 + galley.size().x + 14.0, 34.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    let hovered = resp.hovered();
    let fill = if hovered { p.accent_soft } else { p.input };
    let stroke_color = if hovered { p.accent } else { p.border_strong };
    let fg = if hovered { p.nav_active_fg } else { p.muted };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(17),
        fill,
        egui::Stroke::new(1.0_f32, stroke_color),
        egui::StrokeKind::Inside,
    );
    let ic = egui::pos2(rect.min.x + 15.0, rect.center().y);
    painter.circle_stroke(ic, 6.4, egui::Stroke::new(1.5_f32, fg));
    painter.circle_filled(egui::pos2(ic.x, ic.y - 2.9), 0.95, fg);
    painter.line_segment(
        [egui::pos2(ic.x, ic.y - 0.7), egui::pos2(ic.x, ic.y + 3.0)],
        egui::Stroke::new(1.5_f32, fg),
    );
    painter.text(
        egui::pos2(rect.min.x + 28.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Tip",
        font,
        fg,
    );
    let tip = tip.to_string();
    let text_color = p.text;
    resp.on_hover_ui(move |ui| {
        ui.set_max_width(300.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(&tip)
                    .size(14.0)
                    .color(text_color),
            )
            .wrap(),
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
            // Lock the inner width to the card's own content area so a wide
            // child cannot stretch the frame past the right window edge.
            let inner_w = ui.available_width();
            ui.set_width(inner_w);
            add(ui)
        })
        .inner
}

fn page_heading(ui: &mut egui::Ui, p: &Palette, title: &str, subtitle: &str) {
    ui.label(title_text(title, 27.0, p.heading));
    ui.add_space(5.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(subtitle)
                .size(15.0)
                .color(p.muted),
        )
        .wrap(),
    );
    ui.add_space(22.0);
}

fn section_heading(ui: &mut egui::Ui, p: &Palette, title: &str) {
    ui.add_space(26.0);
    ui.label(title_text(title, 17.0, p.heading));
    ui.add_space(12.0);
}

fn badge(ui: &mut egui::Ui, p: &Palette, text: &str, fill: egui::Color32, fg: egui::Color32) {
    let _ = p;
    egui::Frame::new()
        .fill(fill)
        .corner_radius(egui::CornerRadius::same(11))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text).size(12.0).color(fg));
        });
}

fn color_preview(ui: &mut egui::Ui, p: &Palette, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
    ui.painter().rect(
        rect.shrink(1.0),
        egui::CornerRadius::same(9),
        color,
        egui::Stroke::new(1.0_f32, p.border_strong),
        egui::StrokeKind::Inside,
    );
}

fn accent_swatch(
    ui: &mut egui::Ui,
    p: &Palette,
    color: egui::Color32,
    selected: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(38.0, 38.0), egui::Sense::click());
    let painter = ui.painter();
    let fill_rect = rect.shrink(if selected { 5.0 } else { 2.0 });
    painter.rect(
        fill_rect,
        egui::CornerRadius::same(9),
        color,
        egui::Stroke::new(1.0_f32, p.border_strong),
        egui::StrokeKind::Inside,
    );
    if selected {
        painter.rect_stroke(
            rect.shrink(1.0),
            egui::CornerRadius::same(11),
            egui::Stroke::new(2.0_f32, p.text),
            egui::StrokeKind::Inside,
        );
        let ink = best_on_color(color);
        let c = fill_rect.center();
        painter.line_segment(
            [c + egui::vec2(-5.0, 0.4), c + egui::vec2(-1.6, 3.8)],
            egui::Stroke::new(2.0_f32, ink),
        );
        painter.line_segment(
            [c + egui::vec2(-1.6, 3.8), c + egui::vec2(5.2, -3.6)],
            egui::Stroke::new(2.0_f32, ink),
        );
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn color_setting_row(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    hex: &mut String,
    saved_hex: &str,
    target: PickTarget,
    pick_target: &mut Option<PickTarget>,
    pick_wait_release: &mut bool,
    pick_color: &mut Option<egui::Color32>,
    actions: &mut Vec<Action>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.allocate_ui_with_layout(
            egui::vec2(156.0, 34.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(egui::RichText::new(label).size(14.0).color(p.text));
            },
        );
        let resp = ui.add(
            egui::TextEdit::singleline(hex)
                .desired_width(84.0)
                .char_limit(7)
                .font(egui::FontId::monospace(13.0)),
        );
        // Commit only when editing ends (Enter, Tab, or click away) so typing
        // a 6-digit value does not get rewritten after the 3rd digit by the
        // form refresh that follows a save.
        if resp.lost_focus() {
            match config::normalize_hex_color(hex) {
                Some(normalized) => {
                    *hex = normalized.clone();
                    if normalized != saved_hex {
                        match target {
                            PickTarget::Accent => actions.push(Action::SetAccent(normalized)),
                            PickTarget::Icon => actions.push(Action::SetIconAccent(normalized)),
                            PickTarget::Bg => actions.push(Action::SetCustomBg(normalized)),
                            PickTarget::Card => actions.push(Action::SetCustomCard(normalized)),
                        }
                    }
                }
                None => {
                    *hex = saved_hex.to_string();
                }
            }
        }
        let preview = parse_hex_color(hex)
            .or_else(|| parse_hex_color(saved_hex))
            .unwrap_or(p.accent);
        color_preview(ui, p, preview);
        if secondary_button(ui, p, "Pick from screen", true)
            .on_hover_text("Use an eyedropper to pick any color you can see on your desktop.")
            .clicked()
        {
            *pick_target = Some(target);
            *pick_wait_release = true;
            *pick_color = None;
        }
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

/// Neural/audio-intelligence controls rendered inside their matching feature
/// cards on the Features page. The Settings page no longer hosts these.
fn feature_audio_controls(
    ui: &mut egui::Ui,
    p: &Palette,
    lang: &str,
    feature_id: &str,
    cfg: &mut Config,
    actions: &mut Vec<Action>,
) {
    match feature_id {
        "neural-isolation" => {
            if toggle_row(
                ui,
                p,
                cfg.ml_enabled,
                true,
                i18n::t(lang, "settings.ai_ml"),
                i18n::t(lang, "settings.ai_ml_desc"),
            )
            .clicked()
            {
                actions.push(Action::SetMl(!cfg.ml_enabled));
            }
            ui.add_space(12.0);
            let mut resp = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(156.0, 34.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new(i18n::t(lang, "settings.neural_strength"))
                                .size(14.0)
                                .color(p.text),
                        );
                    },
                );
                ui.spacing_mut().slider_width = 210.0;
                resp = Some(ui.add(
                    egui::Slider::new(&mut cfg.ml_strength, 0.0..=1.0).fixed_decimals(2),
                ));
            });
            if let Some(resp) = resp {
                if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                    actions.push(Action::SetMlStrength(cfg.ml_strength));
                }
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(lang, "settings.neural_strength_hint"))
                        .size(13.0)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
        "neural-vad" => {
            if toggle_row(
                ui,
                p,
                cfg.neural_vad,
                true,
                i18n::t(lang, "settings.ai_vad"),
                i18n::t(lang, "settings.ai_vad_desc"),
            )
            .clicked()
            {
                actions.push(Action::SetNeuralVad(!cfg.neural_vad));
            }
        }
        "echo-cancellation" => {
            if toggle_row(
                ui,
                p,
                cfg.aec_enabled,
                true,
                i18n::t(lang, "settings.ai_aec"),
                i18n::t(lang, "settings.ai_aec_desc"),
            )
            .clicked()
            {
                actions.push(Action::SetAec(!cfg.aec_enabled));
            }
            ui.add_space(12.0);
            let mut resp = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.allocate_ui_with_layout(
                    egui::vec2(156.0, 34.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.label(
                            egui::RichText::new(i18n::t(lang, "settings.aec_taps"))
                                .size(14.0)
                                .color(p.text),
                        );
                    },
                );
                ui.spacing_mut().slider_width = 210.0;
                resp = Some(ui.add(
                    egui::Slider::new(&mut cfg.aec_taps, 64..=2048)
                        .logarithmic(true)
                        .fixed_decimals(0),
                ));
            });
            if let Some(resp) = resp {
                if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                    actions.push(Action::SetAecTaps(cfg.aec_taps));
                }
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(i18n::t(lang, "settings.aec_taps_hint"))
                        .size(13.0)
                        .color(p.muted),
                )
                .wrap(),
            );
        }
        "loopback-reference" => {
            if toggle_row(
                ui,
                p,
                cfg.loopback_reference,
                true,
                i18n::t(lang, "settings.ai_loopback"),
                i18n::t(lang, "settings.ai_loopback_desc"),
            )
            .clicked()
            {
                actions.push(Action::SetLoopback(!cfg.loopback_reference));
            }
        }
        _ => {}
    }
}

/// Centered label + device combo row. The label column has a shared width so
/// the input and output rows line up, and the combo width always fits inside
/// the card instead of overflowing to the right.
fn device_combo_row(
    ui: &mut egui::Ui,
    p: &Palette,
    lang: &str,
    label: &str,
    id_salt: &str,
    selected: &mut Option<String>,
    options: &[String],
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        let avail = ui.available_width();
        let label_w = (avail * 0.36).clamp(132.0, 196.0);
        ui.allocate_ui_with_layout(
            egui::vec2(label_w, 34.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(label)
                            .size(14.0)
                            .color(p.text),
                    )
                    .truncate(),
                );
            },
        );
        let combo_w = (avail - label_w - 14.0).clamp(140.0, 520.0);
        let selected_label = selected
            .clone()
            .unwrap_or_else(|| i18n::t(lang, "home.system_default").to_string());
        egui::ComboBox::from_id_salt(id_salt)
            .width(combo_w)
            .selected_text(selected_label)
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(selected.is_none(), i18n::t(lang, "home.system_default"))
                    .clicked()
                {
                    *selected = None;
                }
                for name in options {
                    let is_selected = selected.as_deref() == Some(name.as_str());
                    if ui.selectable_label(is_selected, name).clicked() {
                        *selected = Some(name.clone());
                    }
                }
                if let Some(cur) = selected {
                    if !options.iter().any(|n| n == cur) {
                        ui.label(i18n::fmt(
                            lang,
                            "home.custom_device",
                            &[("name", cur)],
                        ));
                    }
                }
            });
    });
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

/// Standalone sidebar listening-test button. Shows a headphone glyph and
/// switches to the soft accent style while the test is active.
fn sidebar_test_button(
    ui: &mut egui::Ui,
    p: &Palette,
    label: &str,
    active: bool,
) -> egui::Response {
    let height = 38.0;
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
    let hovered = resp.hovered();
    let fill = if active {
        p.accent_soft
    } else if hovered {
        p.hover
    } else {
        p.input
    };
    let stroke = if active || hovered {
        p.accent
    } else {
        p.border_strong
    };
    let fg = if active {
        p.nav_active_fg
    } else if hovered {
        p.text
    } else {
        p.text
    };
    let icon_color = if active { p.nav_active_fg } else { p.muted };
    let painter = ui.painter();
    painter.rect(
        rect,
        egui::CornerRadius::same(11),
        fill,
        egui::Stroke::new(1.0_f32, stroke),
        egui::StrokeKind::Inside,
    );
    let c = egui::pos2(rect.min.x + 20.0, rect.center().y);
    let stroke_pen = egui::Stroke::new(1.6_f32, icon_color);
    // Headphone arc and ear cups.
    let mut arc = Vec::with_capacity(13);
    for i in 0..=12 {
        let a = std::f32::consts::PI + std::f32::consts::PI * (i as f32 / 12.0);
        arc.push(c + egui::vec2(a.cos() * 7.0, a.sin() * 6.6 + 0.6));
    }
    painter.add(egui::Shape::line(arc, stroke_pen));
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(c.x - 7.8, c.y + 1.2), egui::vec2(3.2, 6.0)),
        egui::CornerRadius::same(1),
        icon_color,
    );
    painter.rect_filled(
        egui::Rect::from_min_size(egui::pos2(c.x + 4.6, c.y + 1.2), egui::vec2(3.2, 6.0)),
        egui::CornerRadius::same(1),
        icon_color,
    );
    painter.text(
        egui::pos2(rect.min.x + 38.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        display_font(13.0),
        fg,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

#[derive(Clone, Copy)]
enum NavIcon {
    Home,
    Calibration,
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
        NavIcon::Calibration => {
            // Vertical level bars with a center microphone line.
            for (i, h) in [5.0_f32, 9.0, 6.0, 11.0, 7.5].iter().enumerate() {
                let x = center.x - 8.0 + i as f32 * 4.0;
                painter.line_segment(
                    [
                        egui::pos2(x, center.y - h / 2.0),
                        egui::pos2(x, center.y + h / 2.0),
                    ],
                    egui::Stroke::new(1.7_f32, color),
                );
            }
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
    let color = if selected { p.nav_active_fg } else { p.text };
    let icon_color = if selected { p.nav_active_fg } else { p.muted };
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

impl CaptionIcon {
    fn id_key(self) -> &'static str {
        match self {
            CaptionIcon::Minimize => "minimize",
            CaptionIcon::Maximize => "maximize",
            CaptionIcon::Restore => "restore",
            CaptionIcon::Close => "close",
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn caption_button(
    ui: &mut egui::Ui,
    p: &Palette,
    icon: CaptionIcon,
    rect: egui::Rect,
    fill_rect: egui::Rect,
    fill_radius: egui::CornerRadius,
    hover_fill: egui::Color32,
    hover_fg: egui::Color32,
) -> egui::Response {
    let resp = ui.interact(
        rect,
        ui.id().with(("mu_caption", icon.id_key())),
        egui::Sense::click(),
    );
    let hovered = resp.hovered();
    let fg = if hovered { hover_fg } else { p.muted };
    let painter = ui.painter();
    let idle_bg = p.titlebar;
    if hovered {
        painter.rect_filled(fill_rect, fill_radius, hover_fill);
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
            // Two clearly layered windows: the back window sits up-right, the
            // front window sits down-left and is filled with the titlebar/hover
            // color so it hides the back window's overlapping lines.
            let gap = 1.75_f32;
            let size = 7.5_f32;
            let back = egui::Rect::from_min_size(
                egui::pos2(c.x - size * 0.5 + gap, c.y - size * 0.5 - gap),
                egui::vec2(size, size),
            );
            let front = egui::Rect::from_min_size(
                egui::pos2(c.x - size * 0.5 - gap, c.y - size * 0.5 + gap),
                egui::vec2(size, size),
            );
            painter.rect(
                back,
                egui::CornerRadius::same(1),
                if hovered { hover_fill } else { idle_bg },
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.rect(
                front,
                egui::CornerRadius::same(1),
                if hovered { hover_fill } else { idle_bg },
                stroke,
                egui::StrokeKind::Inside,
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
struct ThemePreview {
    bg: egui::Color32,
    panel: egui::Color32,
    border: egui::Color32,
    accent: egui::Color32,
    line: egui::Color32,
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
    let ThemePreview {
        bg: prev_bg,
        panel: prev_panel,
        border: prev_border,
        accent: prev_accent,
        line: prev_line,
    } = preview;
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
    let text_w = (width - pad_x * 2.0 - switch_w - 20.0).max(40.0);
    let title_galley = ui
        .painter()
        .layout(title.to_string(), display_font(14.0), p.text, text_w);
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
    let text_left = 42.0;
    let text_w = (width - text_left - 16.0).max(40.0);
    let title_galley = ui
        .painter()
        .layout(title.to_string(), display_font(14.0), p.text, text_w);
    let desc_galley = ui.painter().layout(
        desc.to_string(),
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        p.muted,
        text_w,
    );
    let title_h = title_galley.size().y;
    let desc_h = desc_galley.size().y;
    let content_h = title_h + 4.0 + desc_h;
    let height = (content_h + 24.0).max(60.0);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), egui::Sense::click());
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
    let ty = rect.min.y + (height - content_h) * 0.5;
    painter.galley(
        egui::pos2(rect.min.x + text_left, ty),
        title_galley,
        p.text,
    );
    painter.galley(
        egui::pos2(rect.min.x + text_left, ty + title_h + 4.0),
        desc_galley,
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
                ui.add(
                    egui::Label::new(egui::RichText::new(text).size(14.0).color(p.text))
                        .wrap(),
                );
            });
        });
}

#[cfg(windows)]
fn screen_pixel_color(x: i32, y: i32) -> Option<egui::Color32> {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        if hdc.is_null() {
            return None;
        }
        let pixel = GetPixel(hdc, x, y);
        ReleaseDC(std::ptr::null_mut(), hdc);
        if pixel == u32::MAX {
            return None;
        }
        let r = (pixel & 0xff) as u8;
        let g = ((pixel >> 8) & 0xff) as u8;
        let b = ((pixel >> 16) & 0xff) as u8;
        Some(egui::Color32::from_rgb(r, g, b))
    }
}

fn draw_eyedropper_overlay(
    ctx: &egui::Context,
    p: &Palette,
    target: PickTarget,
    preview: Option<egui::Color32>,
) {
    let label = match target {
        PickTarget::Accent => "accent color",
        PickTarget::Icon => "icon color",
        PickTarget::Bg => "background color",
        PickTarget::Card => "card color",
    };
    egui::Area::new(egui::Id::new("mu_eyedropper"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 64.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(p.card)
                .stroke(egui::Stroke::new(1.0_f32, p.border_strong))
                .corner_radius(egui::CornerRadius::same(12))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .shadow(p.card_shadow())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(22.0, 22.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().rect(
                            rect,
                            egui::CornerRadius::same(6),
                            preview.unwrap_or(p.input),
                            egui::Stroke::new(1.0_f32, p.border_strong),
                            egui::StrokeKind::Inside,
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "Eyedropper: click to pick the {} color. Right-click or Esc to cancel.",
                                label
                            ))
                            .size(13.0)
                            .color(p.text),
                        );
                    });
                });
        });
}

fn run_start_processor(profile_path: &Path) -> Result<String> {
    let exe = std::env::current_exe()
        .map_err(|e| anyhow!("failed to locate the application executable: {e}"))?;
    let log_path = profile_path
        .parent()
        .map(|p| p.join("daemon.log"))
        .unwrap_or_else(|| PathBuf::from("daemon.log"));
    let mut cmd = Command::new(&exe);
    cmd.arg("--profile")
        .arg(profile_path)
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
    // First launch (opening the audio device, loading models, reading the
    // profile) can take longer than a few seconds on a busy or slow PC, so wait
    // up to 12 s before reporting failure.
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline && !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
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

fn run_stop_processor(profile_path: &Path) -> Result<String> {
    if !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
        return Ok("The processor is not running.".to_string());
    }
    // Works with or without the optional ipc-control feature: tries IPC quit
    // and also writes the local stop-request file.
    ipc::stop_processor(profile_path, Duration::from_secs(6)).map_err(|e| {
        anyhow!("Could not stop the processor: {:#}. Try Stop again in a moment.", e)
    })?;
    Ok("Processor stopped.".to_string())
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
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx();
        self.handle_close_requested(ctx);
        self.poll_monitor();
        // Deliver a completed background operation (start/stop, live controls).
        let bg_outcome = self.bg_result.lock().take();
        if let Some(outcome) = bg_outcome {
            self.bg_busy.store(false, Ordering::SeqCst);
            match outcome {
                Ok(msg) => {
                    if msg.is_empty() {
                        self.status = None;
                    } else {
                        self.flash(msg);
                    }
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(e);
                    self.status = None;
                }
            }
            self.refresh(true);
        }

        // Middle-click autoscroll: middle click in the content area anchors the
        // scroll point; moving the pointer away scrolls proportionally; any
        // other click or Esc stops it.
        let pointer_pos = ctx.input(|i| i.pointer.latest_pos());
        let middle_pressed = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Middle));
        let stop_pressed = ctx.input(|i| {
            i.pointer.button_pressed(egui::PointerButton::Primary)
                || i.pointer.button_pressed(egui::PointerButton::Secondary)
                || i.key_pressed(egui::Key::Escape)
        });
        let stop_down = ctx.input(|i| {
            i.pointer.button_down(egui::PointerButton::Primary)
                || i.pointer.button_down(egui::PointerButton::Secondary)
        });
        if self.autoscroll.is_some() && stop_pressed {
            self.autoscroll = None;
            // Clicking to stop autoscroll must not also press the control that
            // happens to be under the cursor. A full-window foreground guard
            // swallows this press/release pair, then clears itself.
            if stop_down {
                self.autoscroll_eat_click = true;
            }
        }
        if middle_pressed && self.pick_target.is_none() {
            if let Some(pos) = pointer_pos {
                let screen = ctx.content_rect();
                let over_content = match self.scroll_rect {
                    Some(rect) => {
                        rect.contains(pos)
                            && pos.y > 52.0
                            && pos.y < screen.bottom() - 6.0
                            && pos.x < screen.right() - 6.0
                    }
                    None => {
                        pos.x > 236.0
                            && pos.y > 56.0
                            && pos.y < screen.bottom() - 6.0
                            && pos.x < screen.right() - 6.0
                    }
                };
                if over_content {
                    self.autoscroll = Some(AutoScroll {
                        origin: pos,
                        last_time: ctx.input(|i| i.time),
                    });
                }
            }
        }
        let mut autoscroll_dy = 0.0_f32;
        if let (Some(scroll), Some(pos)) = (self.autoscroll.as_mut(), pointer_pos) {
            // Use the real frame delta from egui's input clock so the speed is
            // even when frames arrive at uneven intervals.
            let now_time = ctx.input(|i| i.time);
            let dt = (now_time - scroll.last_time).clamp(0.0, 0.1);
            scroll.last_time = now_time;
            let speed_scale = if self.reduced_motion { 0.5 } else { 1.0 };
            autoscroll_dy = autoscroll_velocity(pos.y - scroll.origin.y) * dt as f32 * speed_scale;
            if autoscroll_dy.abs() > 0.001 {
                ctx.request_repaint();
            }
        }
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
        // Automatic update checks also run while the app window is open and no
        // live processor exists (the processor control loop handles its own).
        if self.state.is_installed("auto-update")
            && self.cfg.auto_update
            && !self.live_running
            && !self.update.busy()
            && self.last_gui_update_check.elapsed() >= Duration::from_secs(60)
            && auto_update_check_due(
                self.update.last_checked,
                features::now_unix(),
                update::auto_check_interval().as_secs(),
            )
        {
            self.last_gui_update_check = Instant::now();
            if update::request_check(&self.profile_path).is_ok() {
                let _ = features::mark_features_used(
                    &self.profile_path,
                    &["auto-update"],
                    features::now_unix(),
                );
                self.update = update::view(&self.profile_path);
            }
        }
        // Immediate install timing (or the "Install update now" button):
        // stop the processor, schedule the install/restart, and close the GUI
        // so the swap helper or MSI installer can replace the app.
        self.try_install_now(ctx);
        // Follow Windows accent changes while the app accent or the icon color
        // follows the native Windows accent (poll every 2 seconds, not every
        // frame).
        if (self.cfg.accent == "windows" || self.cfg.icon_accent == "windows")
            && self.last_win_accent_refresh.elapsed() >= Duration::from_secs(2)
        {
            self.last_win_accent_refresh = Instant::now();
            let current = config::windows_accent_hex();
            if current != self.win_accent_hex {
                let showed_resolved = self.accent_hex.eq_ignore_ascii_case(&self.win_accent_hex);
                self.win_accent_hex = current;
                if self.cfg.accent == "windows" && showed_resolved {
                    self.accent_hex = self.win_accent_hex.clone();
                }
            }
        }
        // Follow Windows light/dark theme changes (used by System and
        // Monochrome, including the black/white monochrome accent).
        if self.last_system_theme_refresh.elapsed() >= Duration::from_secs(2) {
            self.last_system_theme_refresh = Instant::now();
            if let Some(dark) = config::windows_dark_mode() {
                self.system_dark = dark;
            }
        }
        self.sync_icon(ctx);
        self.sync_theme(ctx);
        let p = Palette::from_config(&self.cfg, ctx.theme());
        let now = features::now_unix();
        let recs = self.state.recommendations(now);
        let rec_ids: Vec<String> = recs.iter().map(|r| r.id.clone()).collect();
        let mut actions: Vec<Action> = Vec::new();
        if self.pick_target.is_some() {
            if let Some(action) = self.poll_screen_picker(ctx) {
                actions.push(action);
            }
        }

        // Keep the full-window click guard in place during the whole autoscroll
        // session, not only after the stopping click. That way the first click
        // lands on the guard (because hit-testing uses the previous frame) and
        // cannot press a button, toggle, or slider underneath.
        if self.autoscroll.is_some() || self.autoscroll_eat_click {
            let screen = ctx.content_rect();
            egui::Area::new(egui::Id::new("mu_autoscroll_click_guard"))
                .order(egui::Order::Foreground)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    ui.interact(
                        egui::Rect::from_min_size(screen.min, screen.size()),
                        ui.id().with("guard"),
                        egui::Sense::click_and_drag(),
                    );
                });
        }
        // While the eyedropper is active, swallow clicks on app controls so a
        // sample click on Settings cannot also toggle a preset or button.
        if self.pick_target.is_some() {
            let screen = ctx.content_rect();
            egui::Area::new(egui::Id::new("mu_picker_click_guard"))
                .order(egui::Order::Foreground)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    ui.interact(
                        egui::Rect::from_min_size(screen.min, screen.size()),
                        ui.id().with("picker_guard"),
                        egui::Sense::click_and_drag(),
                    );
                });
        }
        self.draw_titlebar(ctx, &p);

        let tab_before = self.tab;
        self.draw_sidebar(ctx, &p, &mut actions);
        if self.tab != tab_before {
            self.finish_tab_change(tab_before, enrollment_finished_this_frame);
        }

        // F1 opens the keyboard-shortcut overlay; Esc closes it. Esc still stops
        // an active autoscroll or color picker elsewhere in this frame.
        if self.pick_target.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F1))
        {
            self.help_open = !self.help_open;
        }
        if self.help_open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.help_open = false;
        }
        // Keyboard shortcuts: Ctrl+1..6 switch pages, F5 refreshes.
        if self.pick_target.is_none() {
            let page_keys = [
                (egui::Key::Num1, Tab::Home),
                (egui::Key::Num2, Tab::Calibration),
                (egui::Key::Num3, Tab::Features),
                (egui::Key::Num4, Tab::Updates),
                (egui::Key::Num5, Tab::Recommendations),
                (egui::Key::Num6, Tab::Settings),
            ];
            let keyboard_tab_before = self.tab;
            for (key, tab) in page_keys {
                if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key)) {
                    self.tab = tab;
                }
            }
            if self.tab != keyboard_tab_before {
                self.finish_tab_change(keyboard_tab_before, enrollment_finished_this_frame);
            }
        }
        if self.pick_target.is_none()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5))
        {
            if self.tab == Tab::Recommendations && self.rec_days_dirty {
                self.rec_days_dirty = false;
                self.handle(self.recommendations_action());
            }
            self.refresh(true);
        }

        let mut central_rect: Option<egui::Rect> = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                central_rect = Some(ui.max_rect());
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::AlwaysVisible,
                    )
                    .show(ui, |ui| {
                        if autoscroll_dy.abs() > 0.001 {
                            // `scroll_with_delta_animation` moves the content:
                            // positive Y moves content down (scrolls up). The
                            // pointer below the anchor has positive velocity
                            // (scroll down), so pass the negated delta. The
                            // scroll animation must be off: the default
                            // 100-300 ms animation makes continuous autoscroll
                            // lag behind the pointer and look choppy.
                            ui.scroll_with_delta_animation(
                                egui::vec2(0.0, -autoscroll_dy),
                                egui::style::ScrollAnimation::none(),
                            );
                        }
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
                                    Tab::Calibration => {
                                        self.draw_calibration(ui, &p, &mut actions)
                                    }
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
        if let Some(rect) = central_rect {
            self.scroll_rect = Some(rect);
        }

        // Rounded border around the floating window. It is exactly one
        // physical pixel wide and follows the same rounded region that clips
        // the window, so it fits the frame at every Windows display scale.
        // Caption-button hover fills are inset by the same border width (see
        // draw_titlebar), so the border never draws a line across the close
        // button. Maximized or snapped windows use square corners to match the
        // work area and show no border.
        self.update_window_shape(ctx);
        let screen = ctx.content_rect();
        let maximized = self.window_is_maximized();
        if !maximized {
            let px = (1.0 / ctx.pixels_per_point()).max(0.5);
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::new("mu_window_border"),
            ));
            painter.rect_stroke(
                screen,
                egui::CornerRadius::same(WINDOW_CORNER_RADIUS.round() as u8),
                egui::Stroke::new(px, p.border_strong),
                egui::StrokeKind::Inside,
            );
        }

        if let Some(scroll) = self.autoscroll {
            if let Some(pos) = ctx.input(|i| i.pointer.latest_pos()) {
                draw_autoscroll_overlay(ctx, &p, scroll.origin, pos);
                ctx.set_cursor_icon(egui::CursorIcon::AllScroll);
            }
        }

        if self.cfg.setup_choice.is_empty() {
            self.draw_setup_dialog(ctx, &p, &mut actions);
        }
        if self.help_open {
            self.help_open = draw_help_overlay(ctx, &p, &self.cfg.language);
        }
        if let Some(target) = self.pick_target {
            draw_eyedropper_overlay(ctx, &p, target, self.pick_color);
        }
        if self.autoscroll_eat_click && !stop_down {
            self.autoscroll_eat_click = false;
        }

        for action in actions {
            self.handle(action);
        }
        if self.applied_theme != self.appearance_key() {
            self.sync_theme(ctx);
        }
        let busy = self.live_running
            || self.enroll.is_some()
            || self.update.busy()
            || self.pick_target.is_some();
        if self.autoscroll.is_some() {
            // Repaint immediately every frame (vsync-paced) so autoscroll is
            // smooth; a 16 ms timer wakes at uneven Windows timer ticks.
            ctx.request_repaint();
        } else if self.enroll.is_some() {
            // Keep the enrollment countdown and progress bar smooth.
            ctx.request_repaint_after(Duration::from_millis(120));
        } else {
            let interval = if self.reduced_motion {
                if busy { 750 } else { 1500 }
            } else if busy {
                500
            } else {
                1000
            };
            ctx.request_repaint_after(Duration::from_millis(interval));
        }
    }

}

/// F1 quick-help overlay. Rendered as a floating window over the active page;
/// returns false when the Close button was clicked so the caller can hide it.
fn draw_help_overlay(ctx: &egui::Context, p: &Palette, lang: &str) -> bool {
    let mut close = false;
    egui::Window::new(i18n::t(lang, "help.title"))
        .id(egui::Id::new("mu_help_overlay"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.set_width(430.0);
            for key in [
                "help.line_tabs",
                "help.line_refresh",
                "help.line_escape",
                "help.line_autoscroll",
                "help.line_setup",
                "help.line_preset",
            ] {
                ui.label(
                    egui::RichText::new(format!("• {}", i18n::t(lang, key)))
                        .size(14.0)
                        .color(p.text),
                );
                ui.add_space(4.0);
            }
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(i18n::t(lang, "help.close"))
                    .size(13.0)
                    .color(p.muted),
            );
            ui.add_space(6.0);
            if compact_button(ui, p, i18n::t(lang, "window.close"), true).clicked() {
                close = true;
            }
        });
    !close
}

/// Preset name plus (isolation, adaptive noise strength, neural strength) for
/// the Home quick-preset buttons.
fn preset_values(id: &str) -> Option<(&'static str, f32, f32, f32)> {
    match id {
        "noisy" => Some(("Noisy room", 0.75, 0.90, 0.80)),
        "voices" => Some(("Other voices / TV", 1.0, 0.85, 0.90)),
        "quiet" => Some(("Quiet room", 0.45, 0.35, 0.50)),
        _ => None,
    }
}

/// Launch the platform file manager for a file or folder. Only spawns the
/// viewer; errors surface in the UI banner.
fn open_path_in_file_manager(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(anyhow!("path does not exist: {}", path.display()));
    }
    #[cfg(windows)]
    {
        Command::new("explorer").arg(path).spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(path).spawn()?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}

/// Short plain-text diagnostics summary for the "Copy diagnostics summary"
/// button. Never includes audio, profile frames, or tokens.
fn diagnostics_summary(
    cfg: &Config,
    version: &str,
    live_running: bool,
    profile_trained: bool,
    quality: Option<(u8, &'static str)>,
    state: &FeatureState,
) -> String {
    use std::fmt::Write as _;
    let installed: Vec<String> = features::catalog()
        .iter()
        .filter(|f| f.available && state.is_installed(f.id))
        .map(|f| f.id.to_string())
        .collect();
    let mut out = String::new();
    let _ = writeln!(out, "Microphone Utilities diagnostics");
    let _ = writeln!(out, "version: {version}");
    let _ = writeln!(out, "processor_running: {live_running}");
    let _ = writeln!(out, "profile_trained: {profile_trained}");
    match quality {
        Some((score, grade)) => {
            let _ = writeln!(out, "profile_quality: {score}/100 ({grade})");
        }
        None => {
            let _ = writeln!(out, "profile_quality: not available");
        }
    }
    let _ = writeln!(out, "isolation: {:.2}", cfg.isolation);
    let _ = writeln!(out, "gain_db: {:.1}", cfg.gain_db);
    let _ = writeln!(out, "auto_level: {}", cfg.auto_level);
    let _ = writeln!(out, "presence: {} ({:.2})", cfg.presence, cfg.presence_strength);
    let _ = writeln!(
        out,
        "adaptive_noise_floor: {} (strength {:.2})",
        cfg.adaptive_noise_floor, cfg.adaptive_noise_strength
    );
    let _ = writeln!(
        out,
        "ml_enabled: {} (strength {:.2}); neural_vad: {}",
        cfg.ml_enabled, cfg.ml_strength, cfg.neural_vad
    );
    let _ = writeln!(
        out,
        "aec_enabled: {} (taps {}); loopback_reference: {}",
        cfg.aec_enabled, cfg.aec_taps, cfg.loopback_reference
    );
    let _ = writeln!(
        out,
        "input: {}",
        cfg.input.as_deref().unwrap_or("system default")
    );
    let _ = writeln!(
        out,
        "output: {}",
        cfg.output.as_deref().unwrap_or("system default")
    );
    let _ = writeln!(out, "language: {}; theme: {}", cfg.language, cfg.theme);
    let _ = writeln!(out, "setup_choice: {}", cfg.setup_choice);
    let _ = writeln!(
        out,
        "installed_features ({}): {}",
        installed.len(),
        installed.join(", ")
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_has_expected_dimensions() {
        let icon = app_icon_data("#4f46e5");
        assert_eq!(icon.width, 64);
        assert_eq!(icon.height, 64);
        assert_eq!(icon.rgba.len(), 64 * 64 * 4);
        assert!(icon.rgba.chunks_exact(4).any(|px| px[3] == 255));
    }

    #[test]
    fn effective_icon_hex_follows_mode() {
        let mut cfg = Config::default();
        cfg.accent = "#123456".to_string();
        cfg.icon_accent = "app".to_string();
        assert_eq!(effective_icon_hex(&cfg, "#abcdef"), "#123456");
        cfg.icon_accent = "monochrome".to_string();
        assert_eq!(
            effective_icon_hex(&cfg, "#abcdef"),
            crate::app_icon::MONOCHROME_HEX
        );
        cfg.icon_accent = "windows".to_string();
        assert_eq!(effective_icon_hex(&cfg, "#abcdef"), "#abcdef");
        cfg.icon_accent = "#00ff00".to_string();
        assert_eq!(effective_icon_hex(&cfg, "#abcdef"), "#00ff00");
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
        assert!(
            (ctx.options(|o| o.input_options.line_scroll_speed) - LINE_SCROLL_SPEED).abs() < 0.001,
            "configure_egui must apply the wheel scroll speed"
        );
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
        assert!(Action::SaveProfile("desk".into()).refreshes_forms());
        assert!(Action::UseProfile("desk".into()).refreshes_forms());
        assert!(Action::SetMlStrength(0.7).refreshes_forms());
        assert!(Action::SetAecTaps(512).refreshes_forms());
        assert!(!Action::StartProcessor.refreshes_forms());
    }

    #[test]
    fn headings_use_the_dedicated_bold_family() {
        assert_eq!(
            heading_font(28.0).family,
            egui::FontFamily::Name("mu-heading".into())
        );
        assert_eq!(heading_font(28.0).size, 28.0);
        // Rendered titles use the same heading font helper.
        assert_eq!(
            title_font(28.0).family,
            egui::FontFamily::Name("mu-heading".into())
        );
        assert_eq!(title_font(17.0).size, 17.0);
        assert_eq!(WINDOW_CORNER_RADIUS, 12.0);
    }

    #[test]
    fn accent_form_and_auto_update_schedule_helpers() {
        assert_eq!(effective_accent_hex("windows", "#0078d4"), "#0078d4");
        assert_eq!(effective_accent_hex("windows", ""), "windows");
        assert_eq!(effective_accent_hex("#4f46e5", "#0078d4"), "#4f46e5");

        assert!(auto_update_check_due(None, 1_000, 86_400));
        assert!(!auto_update_check_due(Some(1_000), 1_000 + 86_399, 86_400));
        assert!(auto_update_check_due(Some(1_000), 1_000 + 86_400, 86_400));
        // Clock rollback or a future timestamp must not disable checks forever.
        assert!(auto_update_check_due(Some(2_000), 1_000, 86_400));
    }

    #[test]
    fn contrast_helper_handles_midtone_backgrounds() {
        // Midtone backgrounds where black gives more contrast than white (the
        // old luminance cutoff picked white and failed the ratio).
        let mid = egui::Color32::from_rgb(150, 150, 150);
        let adjusted = ensure_contrast(egui::Color32::from_rgb(130, 130, 130), mid, 4.5);
        assert!(contrast_ratio(adjusted, mid) >= 4.5);
        let mid2 = egui::Color32::from_rgb(128, 128, 128);
        let adjusted2 = ensure_contrast(egui::Color32::from_rgb(140, 140, 140), mid2, 4.5);
        assert!(contrast_ratio(adjusted2, mid2) >= 4.5);
        // Multi-surface helper keeps text readable on differing surfaces.
        let surfaces = [
            egui::Color32::from_rgb(20, 20, 28),
            egui::Color32::from_rgb(190, 190, 200),
        ];
        let color = ensure_contrast_all(egui::Color32::from_rgb(140, 140, 150), &surfaces, 3.0);
        for surface in surfaces {
            assert!(contrast_ratio(color, surface) >= 3.0);
        }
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

        for p in [
            dark,
            light,
            Palette::monochrome(false),
            Palette::monochrome(true),
        ] {
            assert!(contrast_ratio(p.text, p.bg) >= 7.0);
            assert!(contrast_ratio(p.heading, p.bg) >= 7.0);
            assert!(contrast_ratio(p.muted, p.bg) >= 4.5);
            assert!(contrast_ratio(p.selection_bg, p.text) >= 4.5);
            assert!(
                contrast_ratio(p.selection_bg, p.muted) >= 4.5,
                "selected muted text must stay readable"
            );
            assert!(contrast_ratio(p.on_accent, p.accent) >= 4.5);
            for surface in [p.bg, p.card, p.input] {
                assert!(
                    contrast_ratio(p.text, surface) >= 4.5,
                    "body text must stay readable on every surface"
                );
                assert!(
                    contrast_ratio(p.heading, surface) >= 4.5,
                    "heading text must stay readable on every surface"
                );
                assert!(
                    contrast_ratio(p.muted, surface) >= 4.5,
                    "muted text must stay readable on every surface"
                );
                assert!(
                    contrast_ratio(p.accent, surface) >= 4.5,
                    "accent text must stay readable on every surface"
                );
            }
            let frac = p.accent_soft.a() as f32 / 255.0;
            let soft_bg = mix(p.panel, p.accent, frac);
            let soft_card = mix(p.card, p.accent, frac);
            assert!(
                contrast_ratio(p.nav_active_fg, soft_bg) >= 4.5,
                "selected sidebar text must stay readable"
            );
            assert!(
                contrast_ratio(p.nav_active_fg, soft_card) >= 4.5,
                "selected badge text must stay readable"
            );
        }

        // Every preset accent keeps readable buttons, selected rows, and
        // selections in both light and dark mode.
        for (name, hex) in ACCENT_PRESETS {
            let accent = parse_hex_color(hex).unwrap();
            for p in [
                Palette::light_with_accent(accent),
                Palette::dark_with_accent(accent),
            ] {
                assert!(
                    contrast_ratio(p.on_accent, p.accent) >= 4.5,
                    "button text contrast for {name}"
                );
                assert!(
                    contrast_ratio(p.accent, p.bg) >= 4.5,
                    "accent text contrast for {name}"
                );
                for surface in [p.bg, p.card, p.input] {
                    assert!(
                        contrast_ratio(p.accent, surface) >= 4.5,
                        "accent text contrast on every surface for {name}"
                    );
                }
                let frac = p.accent_soft.a() as f32 / 255.0;
                let soft_bg = mix(p.panel, p.accent, frac);
                assert!(
                    contrast_ratio(p.nav_active_fg, soft_bg) >= 4.5,
                    "nav contrast for {name}"
                );
                assert!(
                    contrast_ratio(p.selection_bg, p.muted) >= 4.5,
                    "selection contrast for {name}"
                );
            }
        }

        // Monochrome theme keeps every key color strictly grayscale.
        for p in [Palette::monochrome(false), Palette::monochrome(true)] {
            for color in [
                p.bg,
                p.panel,
                p.card,
                p.titlebar,
                p.border,
                p.border_strong,
                p.accent,
                p.accent_hover,
                p.text,
                p.heading,
                p.muted,
                p.faint,
                p.input,
                p.hover,
                p.active,
                p.success,
                p.warning,
                p.error,
                p.close_hover,
                p.selection_bg,
                p.nav_active_fg,
            ] {
                assert!(
                    color.r() == color.g() && color.g() == color.b(),
                    "monochrome color is not gray: {color:?}"
                );
            }
        }

        // Custom themes derive readable surfaces from arbitrary user colors,
        // including backgrounds near the 0.45 cutoff and cards that differ
        // strongly in brightness from the background.
        for (bg, card, requested) in [
            (
                egui::Color32::from_rgb(10, 10, 20),
                egui::Color32::from_rgb(20, 20, 35),
                egui::Color32::from_rgb(255, 235, 59),
            ),
            (
                egui::Color32::from_rgb(250, 245, 235),
                egui::Color32::from_rgb(255, 255, 250),
                egui::Color32::from_rgb(255, 235, 59),
            ),
            (
                egui::Color32::from_rgb(115, 115, 115),
                egui::Color32::from_rgb(125, 125, 125),
                egui::Color32::from_rgb(230, 230, 230),
            ),
            (
                egui::Color32::from_rgb(230, 230, 230),
                egui::Color32::from_rgb(70, 70, 70),
                egui::Color32::from_rgb(30, 120, 200),
            ),
        ] {
            let p = Palette::custom(bg, card, requested);
            assert!(contrast_ratio(p.on_accent, p.accent) >= 4.5);
            for surface in [p.bg, p.panel, p.card, p.input] {
                assert!(
                    contrast_ratio(p.text, surface) >= 4.5,
                    "custom text contrast on {surface:?}"
                );
                assert!(
                    contrast_ratio(p.heading, surface) >= 4.5,
                    "custom heading contrast on {surface:?}"
                );
                assert!(
                    contrast_ratio(p.muted, surface) >= 4.5,
                    "custom muted contrast on {surface:?}"
                );
                assert!(
                    contrast_ratio(p.accent, surface) >= 4.5,
                    "custom accent contrast on {surface:?}"
                );
            }
            let frac = p.accent_soft.a() as f32 / 255.0;
            let soft_bg = mix(p.panel, p.accent, frac);
            let soft_card = mix(p.card, p.accent, frac);
            assert!(contrast_ratio(p.nav_active_fg, soft_bg) >= 4.5);
            assert!(contrast_ratio(p.nav_active_fg, soft_card) >= 4.5);
        }

        // Config selection maps to the right palette families.
        let mut cfg = Config::default();
        cfg.theme = "monochrome".into();
        assert!(Palette::from_config(&cfg, egui::Theme::Light).dark == false);
        cfg.theme = "custom".into();
        cfg.custom_bg = "#0a0a14".into();
        assert!(Palette::from_config(&cfg, egui::Theme::Light).dark);

        // The native Windows accent option resolves to a readable palette and
        // never falls back to an invalid hex string.
        cfg.theme = "dark".into();
        cfg.accent = "windows".into();
        let resolved = config::resolve_accent(&cfg.accent);
        assert!(resolved.starts_with('#') && resolved.len() == 7);
        let win_p = Palette::from_config(&cfg, egui::Theme::Dark);
        assert!(win_p.dark);
        assert!(contrast_ratio(win_p.on_accent, win_p.accent) >= 4.5);
        assert!(contrast_ratio(win_p.accent, win_p.bg) >= 4.5);
    }

    #[test]
    fn autoscroll_velocity_is_centered_and_capped() {
        assert_eq!(autoscroll_velocity(0.0), 0.0);
        assert_eq!(autoscroll_velocity(10.0), 0.0);
        assert_eq!(autoscroll_velocity(-AUTOSCROLL_DEADZONE), 0.0);
        assert!(autoscroll_velocity(40.0) > 0.0);
        assert!(autoscroll_velocity(-40.0) < 0.0);
        assert_eq!(autoscroll_velocity(10_000.0), AUTOSCROLL_MAX_SPEED);
        assert_eq!(autoscroll_velocity(-10_000.0), -AUTOSCROLL_MAX_SPEED);
        assert_eq!(autoscroll_velocity(f32::NAN), 0.0);
        // Symmetric response around the dead zone.
        assert!((autoscroll_velocity(60.0) + autoscroll_velocity(-60.0)).abs() < 1e-6);
    }

    #[test]
    fn calibration_tab_has_distinct_identity() {
        assert!(Tab::Calibration != Tab::Home);
        assert!(Tab::Calibration != Tab::Settings);
    }

    #[test]
    fn preset_values_cover_three_modes_and_are_ordered() {
        let noisy = preset_values("noisy").expect("noisy preset");
        let voices = preset_values("voices").expect("voices preset");
        let quiet = preset_values("quiet").expect("quiet preset");
        assert_eq!(noisy.0, "Noisy room");
        assert_eq!(voices.0, "Other voices / TV");
        assert_eq!(quiet.0, "Quiet room");
        assert!(voices.1 >= noisy.1 && noisy.1 > quiet.1, "isolation ordering");
        assert!(voices.3 >= noisy.3 && noisy.3 > quiet.3, "neural ordering");
        assert!(preset_values("unknown").is_none());
        for (_, isolation, noise, ml) in [noisy, voices, quiet] {
            assert!((0.0..=1.0).contains(&isolation));
            assert!((0.0..=1.0).contains(&noise));
            assert!((0.0..=1.0).contains(&ml));
        }
    }

    #[test]
    fn diagnostics_summary_has_no_audio_or_tokens() {
        let mut cfg = Config::default();
        cfg.isolation = 0.75;
        cfg.language = "en".into();
        let state = FeatureState::default();
        let text = diagnostics_summary(
            &cfg,
            "1.2.3",
            true,
            true,
            Some((82, "good")),
            &state,
        );
        assert!(text.contains("version: 1.2.3"));
        assert!(text.contains("processor_running: true"));
        assert!(text.contains("profile_quality: 82/100 (good)"));
        assert!(text.contains("isolation: 0.75"));
        assert!(text.contains("installed_features"));
        assert!(!text.to_lowercase().contains("token"));
    }

    #[test]
    fn open_path_rejects_missing_paths() {
        let missing = std::env::temp_dir().join(format!(
            "mu-missing-path-{}-does-not-exist",
            std::process::id()
        ));
        assert!(open_path_in_file_manager(&missing).is_err());
    }
}
