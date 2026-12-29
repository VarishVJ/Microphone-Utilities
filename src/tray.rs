use crate::dsp::Processor;
use crate::feature_ui::FeatureUiServer;
use crate::features;
use crate::{ControlMsg, SharedState};
use anyhow::Result;
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem,
};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

enum UserEvent {
    TrayIconEvent(TrayIconEvent),
    MenuEvent(MenuEvent),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FeatureUiFlags {
    auto_level_installed: bool,
    presence_installed: bool,
    voice_installed: bool,
    rec_enabled: bool,
    rec_count: usize,
}

fn feature_flags(state: &features::FeatureState, now: u64) -> FeatureUiFlags {
    FeatureUiFlags {
        auto_level_installed: state.is_installed("auto-level"),
        presence_installed: state.is_installed("stereo-presence"),
        voice_installed: state.is_installed("voice-isolation"),
        rec_enabled: state.recommendations.enabled,
        rec_count: state.recommendations(now).len(),
    }
}

fn manage_item_text(flags: &FeatureUiFlags) -> String {
    if flags.rec_enabled && flags.rec_count > 0 {
        format!("Features and recommendations ({} unused)…", flags.rec_count)
    } else {
        "Features and recommendations…".to_string()
    }
}

fn tray_tooltip(flags: &FeatureUiFlags) -> String {
    if flags.rec_enabled && flags.rec_count > 0 {
        format!(
            "Microphone Utilities: {} unused feature{} - right-click to review or turn off recommendations",
            flags.rec_count,
            if flags.rec_count == 1 { "" } else { "s" }
        )
    } else {
        "Microphone Utilities: voice isolated, auto-leveled".to_string()
    }
}

struct TrayApp {
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    profile_path: PathBuf,
    _config_path: PathBuf,
    processor: Arc<Mutex<Processor>>,
    bypass_item: CheckMenuItem,
    auto_level_item: CheckMenuItem,
    presence_item: CheckMenuItem,
    label_me_item: MenuItem,
    label_not_me_item: MenuItem,
    manage_item: MenuItem,
    rec_toggle_item: CheckMenuItem,
    rec_off_item: MenuItem,
    tray_icon: TrayIcon,
    ui_server: Option<FeatureUiServer>,
    last_feature_refresh: Instant,
    last_feature_flags: FeatureUiFlags,
    last_tooltip: String,
    gain_db: f32,
    last_bypass: bool,
    last_auto_level: bool,
    last_presence: bool,
    last_gain_db: f32,
}

impl TrayApp {
    fn open_feature_manager(&mut self) {
        if self.ui_server.is_none() {
            match FeatureUiServer::start(self.profile_path.clone(), "manage") {
                Ok(server) => {
                    if !server.open_browser() {
                        eprintln!(
                            "[Microphone Utilities] Feature Manager running at {}",
                            server.url()
                        );
                    }
                    self.ui_server = Some(server);
                }
                Err(e) => {
                    eprintln!(
                        "[Microphone Utilities] failed to start Feature Manager UI: {:#}",
                        e
                    );
                    return;
                }
            }
        } else if let Some(server) = &self.ui_server {
            if !server.open_browser() {
                eprintln!(
                    "[Microphone Utilities] Feature Manager running at {}",
                    server.url()
                );
            }
        }
        self.refresh_feature_ui(true);
    }

    fn refresh_feature_ui(&mut self, force: bool) {
        if !force && self.last_feature_refresh.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_feature_refresh = Instant::now();
        let now = features::now_unix();
        let state = match features::FeatureState::load_or_default(&self.profile_path, now) {
            Ok(s) => s,
            Err(e) => {
                eprintln!(
                    "[Microphone Utilities] tray could not read feature state: {:#}",
                    e
                );
                return;
            }
        };
        let flags = feature_flags(&state, now);
        if !force && flags == self.last_feature_flags {
            return;
        }
        self.last_feature_flags = flags.clone();
        self.auto_level_item.set_enabled(flags.auto_level_installed);
        self.presence_item.set_enabled(flags.presence_installed);
        self.label_me_item.set_enabled(flags.voice_installed);
        self.label_not_me_item.set_enabled(flags.voice_installed);
        self.rec_toggle_item.set_checked(flags.rec_enabled);
        self.rec_off_item
            .set_enabled(flags.rec_enabled && flags.rec_count > 0);
        self.manage_item.set_text(manage_item_text(&flags));
        let tooltip = tray_tooltip(&flags);
        if tooltip != self.last_tooltip {
            let _ = self.tray_icon.set_tooltip(Some(tooltip.as_str()));
            self.last_tooltip = tooltip;
        }
    }
}

impl ApplicationHandler<UserEvent> for TrayApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Wake periodically to mirror IPC/settings changes into the menu and to
        // notice shutdown; no need to spin at 100% CPU with ControlFlow::Poll.
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(200),
        ));
        if !self.state.running.load(Ordering::SeqCst) {
            event_loop.exit();
            return;
        }
        // Reflect feature install/uninstall changes and recommendation counts.
        self.refresh_feature_ui(false);
        // Reflect IPC/settings-driven changes in the menu.
        let (bypass, auto_level, presence, gain_db) = {
            let p = self.processor.lock();
            (
                self.state.bypass.load(Ordering::SeqCst),
                p.config.auto_level,
                p.config.presence,
                p.config.gain_db,
            )
        };
        if bypass != self.last_bypass {
            self.bypass_item.set_checked(bypass);
            self.last_bypass = bypass;
        }
        if auto_level != self.last_auto_level {
            self.auto_level_item.set_checked(auto_level);
            self.last_auto_level = auto_level;
        }
        if presence != self.last_presence {
            self.presence_item.set_checked(presence);
            self.last_presence = presence;
        }
        if gain_db != self.last_gain_db {
            self.gain_db = gain_db;
            self.last_gain_db = gain_db;
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::MenuEvent(e) => {
                let id = e.id.0.as_str();
                let mut control: Option<ControlMsg> = None;
                match id {
                    "quit" => {
                        self.state.running.store(false, Ordering::SeqCst);
                        control = Some(ControlMsg::Quit);
                        event_loop.exit();
                    }
                    "gain_up" | "gain_down" => {
                        let delta = if id == "gain_up" { 3.0 } else { -3.0 };
                        // Match the clamp used by CLI/config/IPC.
                        self.gain_db = (self.gain_db + delta).clamp(-120.0, 120.0);
                        control = Some(ControlMsg::SetGainDb(self.gain_db));
                    }
                    "label_me" => control = Some(ControlMsg::LabelMe),
                    "label_not_me" => control = Some(ControlMsg::LabelNotMe),
                    "features_manage" => self.open_feature_manager(),
                    "update_check" => {
                        let installed = features::FeatureState::load_or_default(
                            &self.profile_path,
                            features::now_unix(),
                        )
                        .map(|s| s.is_installed("auto-update"))
                        .unwrap_or(false);
                        if installed {
                            match crate::update::request_check(&self.profile_path) {
                                Ok(msg) => eprintln!("[Microphone Utilities] {}", msg),
                                Err(e) => eprintln!(
                                    "[Microphone Utilities] update check failed: {:#}",
                                    e
                                ),
                            }
                        } else {
                            eprintln!("[Microphone Utilities] update check ignored: 'auto-update' feature is not installed.");
                        }
                    }
                    "rec_toggle" => {
                        // Native check items are toggled by the menu before the
                        // event reaches us, so read the new state directly.
                        let next = self.rec_toggle_item.is_checked();
                        let now = features::now_unix();
                        if let Err(e) = features::update_recommendation_settings(
                            &self.profile_path,
                            Some(next),
                            None,
                            None,
                            false,
                            now,
                        ) {
                            eprintln!(
                                "[Microphone Utilities] failed to update recommendation settings: {:#}",
                                e
                            );
                        }
                        self.refresh_feature_ui(true);
                    }
                    "rec_off" => {
                        let now = features::now_unix();
                        if let Err(e) = features::update_recommendation_settings(
                            &self.profile_path,
                            Some(false),
                            None,
                            None,
                            false,
                            now,
                        ) {
                            eprintln!(
                                "[Microphone Utilities] failed to turn off recommendations: {:#}",
                                e
                            );
                        }
                        self.refresh_feature_ui(true);
                    }
                    _ => {
                        if self.bypass_item.id().0.as_str() == id {
                            // CheckMenuItem already toggled itself; sync the DSP
                            // to the new checked state (about_to_wait mirrors it).
                            control = Some(ControlMsg::ToggleBypass);
                        } else if self.auto_level_item.id().0.as_str() == id {
                            let next = self.auto_level_item.is_checked();
                            control = Some(ControlMsg::SetAutoLevel(next));
                        } else if self.presence_item.id().0.as_str() == id {
                            let next = self.presence_item.is_checked();
                            control = Some(ControlMsg::SetPresence(next));
                        }
                    }
                }
                if let Some(msg) = control {
                    let _ = self.tx.send(msg);
                }
            }
            UserEvent::TrayIconEvent(e) => {
                if matches!(e, TrayIconEvent::DoubleClick { .. }) {
                    let next = !self.bypass_item.is_checked();
                    self.bypass_item.set_checked(next);
                    let _ = self.tx.send(ControlMsg::ToggleBypass);
                }
            }
        }
    }
}

pub fn run_tray(
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    processor: Arc<Mutex<Processor>>,
    config_path: PathBuf,
    profile_path: PathBuf,
) -> Result<()> {
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::TrayIconEvent(e));
    }));
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::MenuEvent(e));
    }));

    let now = features::now_unix();
    let feature_state = features::FeatureState::load_or_default(&profile_path, now).unwrap_or_else(|e| {
        eprintln!(
            "[Microphone Utilities] tray could not read feature state: {:#}",
            e
        );
        features::FeatureState::default_all(now)
    });
    let flags = feature_flags(&feature_state, now);

    let p = processor.lock();
    let bypass_item = CheckMenuItem::new("Bypass", true, state.bypass.load(Ordering::SeqCst), None);
    let auto_level_item = CheckMenuItem::new(
        "Auto-level (AGC)",
        flags.auto_level_installed,
        p.config.auto_level,
        None,
    );
    let presence_item = CheckMenuItem::new(
        "Stereo presence",
        flags.presence_installed,
        p.config.presence,
        None,
    );
    let gain_db = p.config.gain_db;
    drop(p);

    let label_me_item = MenuItem::with_id("label_me", "Label last audio: ME", flags.voice_installed, None);
    let label_not_me_item = MenuItem::with_id(
        "label_not_me",
        "Label last audio: NOT ME",
        flags.voice_installed,
        None,
    );
    let manage_item = MenuItem::with_id("features_manage", manage_item_text(&flags), true, None);
    let rec_toggle_item = CheckMenuItem::new(
        "Recommend uninstalling unused features",
        true,
        flags.rec_enabled,
        None,
    );
    let rec_off_item = MenuItem::with_id(
        "rec_off",
        "Turn off these recommendations",
        flags.rec_enabled && flags.rec_count > 0,
        None,
    );
    let initial_tooltip = tray_tooltip(&flags);

    let menu = Menu::with_items(&[
        &bypass_item,
        &auto_level_item,
        &presence_item,
        &MenuItem::with_id("gain_up", "Voice gain +3 dB", true, None),
        &MenuItem::with_id("gain_down", "Voice gain -3 dB", true, None),
        &label_me_item,
        &label_not_me_item,
        &PredefinedMenuItem::separator(),
        &manage_item,
        &rec_toggle_item,
        &rec_off_item,
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("update_check", "Check for updates", true, None),
        &PredefinedMenuItem::separator(),
        &MenuItem::with_id("quit", "Quit", true, None),
    ])?;

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(initial_tooltip.as_str())
        .with_icon(make_icon()?)
        .build()?;

    let last_bypass = state.bypass.load(Ordering::SeqCst);
    let last_auto_level = auto_level_item.is_checked();
    let last_presence = presence_item.is_checked();
    let mut app = TrayApp {
        state,
        tx,
        profile_path,
        processor,
        _config_path: config_path,
        bypass_item,
        auto_level_item,
        presence_item,
        label_me_item,
        label_not_me_item,
        manage_item,
        rec_toggle_item,
        rec_off_item,
        tray_icon,
        ui_server: None,
        last_feature_refresh: Instant::now(),
        last_feature_flags: flags,
        last_tooltip: initial_tooltip,
        gain_db,
        last_bypass,
        last_auto_level,
        last_presence,
        last_gain_db: gain_db,
    };
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn make_icon() -> Result<Icon> {
    use image::{Rgba, RgbaImage};
    let mut img = RgbaImage::new(32, 32);
    for y in 0..32 {
        for x in 0..32 {
            let inside = (x as f32 - 16.0).powi(2) + (y as f32 - 16.0).powi(2) <= 13.0 * 13.0;
            let color = if inside {
                Rgba([64, 200, 140, 255])
            } else {
                Rgba([0, 0, 0, 0])
            };
            img.put_pixel(x, y, color);
        }
    }
    // Draw a simple mic capsule silhouette
    for y in 8..21 {
        for x in 13..19 {
            img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
        }
    }
    for y in 21..25 {
        for x in 11..21 {
            let dx = (x as f32 - 16.0).abs();
            let dy = (y - 21) as f32;
            if dx + dy <= 6.0 {
                img.put_pixel(x, y, Rgba([255, 255, 255, 255]));
            }
        }
    }
    Ok(Icon::from_rgba(img.into_raw(), 32, 32)?)
}
