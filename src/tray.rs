use crate::config;
use crate::dsp::Processor;
use crate::features;
use crate::instance::{self, InstanceGuard};
use crate::ipc::{self, LiveStatus};
use crate::update;
use crate::{ControlMsg, SharedState};
use anyhow::{anyhow, Result};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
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
    update_installed: bool,
    rec_enabled: bool,
    rec_count: usize,
}

fn feature_flags(state: &features::FeatureState, now: u64) -> FeatureUiFlags {
    FeatureUiFlags {
        auto_level_installed: state.is_installed("auto-level"),
        presence_installed: state.is_installed("stereo-presence"),
        voice_installed: state.is_installed("voice-isolation"),
        update_installed: state.is_installed("auto-update"),
        rec_enabled: state.recommendations.enabled,
        rec_count: state.recommendations(now).len(),
    }
}

fn manage_item_text(flags: &FeatureUiFlags, lang: &str) -> String {
    if flags.rec_enabled && flags.rec_count > 0 {
        if flags.rec_count == 1 {
            crate::i18n::t(lang, "tray.open_unused_one").to_string()
        } else {
            crate::i18n::fmt(
                lang,
                "tray.open_unused_many",
                &[("n", &flags.rec_count.to_string())],
            )
        }
    } else {
        crate::i18n::t(lang, "tray.open").to_string()
    }
}

fn tray_tooltip(flags: &FeatureUiFlags, lang: &str) -> String {
    if flags.rec_enabled && flags.rec_count > 0 {
        let key = if flags.rec_count == 1 {
            "tray.tooltip_unused_one"
        } else {
            "tray.tooltip_unused_many"
        };
        crate::i18n::fmt(lang, key, &[("n", &flags.rec_count.to_string())])
    } else {
        crate::i18n::t(lang, "tray.tooltip_running").to_string()
    }
}

struct TrayApp {
    _last_profile_refresh: Instant,
    last_profile_sig: String,
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    profile_path: PathBuf,
    config_path: PathBuf,
    processor: Arc<Mutex<Processor>>,
    lang: crate::i18n::Lang,
    bypass_item: CheckMenuItem,
    auto_level_item: CheckMenuItem,
    presence_item: CheckMenuItem,
    gain_up_item: MenuItem,
    gain_down_item: MenuItem,
    label_me_item: MenuItem,
    label_not_me_item: MenuItem,
    manage_item: MenuItem,
    rec_toggle_item: CheckMenuItem,
    rec_off_item: MenuItem,
    update_check_item: MenuItem,
    quit_item: MenuItem,
    profile_submenu: Submenu,
    tray_icon: TrayIcon,
    /// Last tray icon color applied from settings.
    icon_hex: String,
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
    fn open_native_ui(&mut self) {
        let exe = match std::env::current_exe() {
            Ok(e) => e,
            Err(e) => {
                eprintln!(
                    "[Microphone Utilities] failed to locate executable for the native UI: {:#}",
                    e
                );
                return;
            }
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--profile").arg(&self.profile_path).arg("ui");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        if let Err(e) = cmd.spawn() {
            eprintln!(
                "[Microphone Utilities] failed to open the native UI: {:#}",
                e
            );
        }
        let _ = features::mark_features_used(
            &self.profile_path,
            &["tray-ui"],
            features::now_unix(),
        );
        self.refresh_feature_ui(true);
    }

    fn apply_language_labels(&mut self, flags: &FeatureUiFlags) {
        let lang = self.lang.id();
        let tr = |key: &str| crate::i18n::t(lang, key);
        self.bypass_item.set_text(tr("tray.bypass"));
        self.auto_level_item.set_text(tr("tray.auto_level"));
        self.presence_item.set_text(tr("tray.presence"));
        self.gain_up_item.set_text(tr("tray.gain_up"));
        self.gain_down_item.set_text(tr("tray.gain_down"));
        self.label_me_item.set_text(tr("tray.label_me"));
        self.label_not_me_item.set_text(tr("tray.label_not_me"));
        self.manage_item.set_text(manage_item_text(flags, lang));
        self.rec_toggle_item.set_text(tr("tray.rec_toggle"));
        self.rec_off_item.set_text(tr("tray.rec_off"));
        self.update_check_item.set_text(tr("tray.check_updates"));
        self.quit_item.set_text(tr("tray.quit"));
        self.profile_submenu.set_text(tr("tray.profiles"));
        self.last_profile_sig.clear();
    }

    fn refresh_profiles_menu(&mut self, force: bool) {
        if !force && self._last_profile_refresh.elapsed() < Duration::from_secs(1) {
            return;
        }
        self._last_profile_refresh = Instant::now();
        let active = config::Config::load(&self.config_path)
            .ok()
            .map(|c| c.profile_name)
            .filter(|n| !n.is_empty());
        refresh_profile_submenu(
            &self.profile_submenu,
            "profile",
            &self.profile_path,
            self.lang.id(),
            active.as_deref(),
            &mut self.last_profile_sig,
        );
    }

    fn refresh_feature_ui(&mut self, force: bool) {
        if !force && self.last_feature_refresh.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_feature_refresh = Instant::now();
        // Follow the language selected in the app without a tray restart.
        // Keep the current language if the settings file is momentarily unreadable.
        let loaded_cfg = config::Config::load(&self.config_path).ok();
        let loaded_lang = loaded_cfg
            .as_ref()
            .map(|c| crate::i18n::Lang::parse(&c.language));
        if let Some(cfg) = loaded_cfg.as_ref() {
            let icon_hex = config_icon_hex(cfg);
            if icon_hex != self.icon_hex {
                if let Ok(icon) = make_icon(&icon_hex) {
                    let _ = self.tray_icon.set_icon(Some(icon));
                    self.icon_hex = icon_hex;
                }
            }
        }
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
        let lang_changed = loaded_lang.is_some_and(|parsed| parsed != self.lang);
        if let Some(parsed) = loaded_lang {
            if lang_changed {
                self.lang = parsed;
            }
        }
        if lang_changed {
            self.apply_language_labels(&flags);
        }
        if !force && !lang_changed && flags == self.last_feature_flags {
            return;
        }
        self.last_feature_flags = flags.clone();
        self.auto_level_item.set_enabled(flags.auto_level_installed);
        self.presence_item.set_enabled(flags.presence_installed);
        self.label_me_item.set_enabled(flags.voice_installed);
        self.label_not_me_item.set_enabled(flags.voice_installed);
        self.update_check_item.set_enabled(flags.update_installed);
        self.rec_toggle_item.set_checked(flags.rec_enabled);
        self.rec_off_item
            .set_enabled(flags.rec_enabled && flags.rec_count > 0);
        self.manage_item
            .set_text(manage_item_text(&flags, self.lang.id()));
        let tooltip = tray_tooltip(&flags, self.lang.id());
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
        self.refresh_profiles_menu(false);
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
                    other if other.starts_with("profile:") => {
                        let name = other.trim_start_matches("profile:").to_string();
                        if name != "none" && crate::profiles::validate_name(&name).is_ok() {
                            control = Some(ControlMsg::SwitchProfile(name));
                        }
                    }
                    "features_manage" => self.open_native_ui(),
                    "update_check" => {
                        let installed = features::FeatureState::load_or_default(
                            &self.profile_path,
                            features::now_unix(),
                        )
                        .map(|s| s.is_installed("auto-update"))
                        .unwrap_or(false);
                        if installed {
                            let _ = features::mark_features_used(
                                &self.profile_path,
                                &["auto-update"],
                                features::now_unix(),
                            );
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
                    // Double-clicking a tray icon opens the app window (standard Windows behavior).
                    self.open_native_ui();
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
    let _ = features::mark_features_used(&profile_path, &["tray-ui"], now);
    let lang_id = config::Config::load(&config_path)
        .map(|c| c.language)
        .unwrap_or_else(|_| "en".to_string());
    let lang = crate::i18n::Lang::parse(&lang_id);
    let tr = |key: &str| crate::i18n::t(lang.id(), key);

    let p = processor.lock();
    let bypass_item = CheckMenuItem::new(
        tr("tray.bypass"),
        true,
        state.bypass.load(Ordering::SeqCst),
        None,
    );
    let auto_level_item = CheckMenuItem::new(
        tr("tray.auto_level"),
        flags.auto_level_installed,
        p.config.auto_level,
        None,
    );
    let presence_item = CheckMenuItem::new(
        tr("tray.presence"),
        flags.presence_installed,
        p.config.presence,
        None,
    );
    let gain_db = p.config.gain_db;
    let active_profile = p.config.profile_name.clone();
    drop(p);

    let gain_up_item = MenuItem::with_id("gain_up", tr("tray.gain_up"), true, None);
    let gain_down_item = MenuItem::with_id("gain_down", tr("tray.gain_down"), true, None);
    let label_me_item = MenuItem::with_id("label_me", tr("tray.label_me"), flags.voice_installed, None);
    let label_not_me_item = MenuItem::with_id(
        "label_not_me",
        tr("tray.label_not_me"),
        flags.voice_installed,
        None,
    );
    let manage_item = MenuItem::with_id(
        "features_manage",
        manage_item_text(&flags, lang.id()),
        true,
        None,
    );
    let rec_toggle_item = CheckMenuItem::new(
        tr("tray.rec_toggle"),
        true,
        flags.rec_enabled,
        None,
    );
    let rec_off_item = MenuItem::with_id(
        "rec_off",
        tr("tray.rec_off"),
        flags.rec_enabled && flags.rec_count > 0,
        None,
    );
    let initial_tooltip = tray_tooltip(&flags, lang.id());

    // Named voice profiles submenu (saved with `profile save NAME` or the app).
    let saved_profiles = crate::profiles::list(&profile_path).unwrap_or_default();
    let profile_items: Vec<MenuItem> = saved_profiles
        .iter()
        .map(|np| {
            let id = format!("profile:{}", np.name);
            let label = if np.name == active_profile {
                format!("{} ({})", np.name, tr("profiles.active"))
            } else {
                np.name.clone()
            };
            MenuItem::with_id(id, label, true, None)
        })
        .collect();
    let profile_refs: Vec<&dyn tray_icon::menu::IsMenuItem> = profile_items
        .iter()
        .map(|i| i as &dyn tray_icon::menu::IsMenuItem)
        .collect();
    let profile_submenu = if profile_refs.is_empty() {
        let hint = MenuItem::with_id("profile:none", tr("tray.no_profiles"), false, None);
        Submenu::with_items(tr("tray.profiles"), true, &[&hint])?
    } else {
        Submenu::with_items(tr("tray.profiles"), true, &profile_refs)?
    };

    let update_check_item = MenuItem::with_id(
        "update_check",
        tr("tray.check_updates"),
        flags.update_installed,
        None,
    );
    let quit_item = MenuItem::with_id("quit", tr("tray.quit"), true, None);
    let menu = Menu::with_items(&[
        &bypass_item,
        &auto_level_item,
        &presence_item,
        &gain_up_item,
        &gain_down_item,
        &label_me_item,
        &label_not_me_item,
        &profile_submenu,
        &PredefinedMenuItem::separator(),
        &manage_item,
        &rec_toggle_item,
        &rec_off_item,
        &PredefinedMenuItem::separator(),
        &update_check_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])?;

    let initial_icon_hex = config::Config::load(&config_path)
        .map(|c| config_icon_hex(&c))
        .unwrap_or_else(|_| crate::app_icon::MONOCHROME_HEX.to_string());
    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip(initial_tooltip.as_str())
        .with_icon(make_icon(&initial_icon_hex)?)
        .build()?;

    let last_bypass = state.bypass.load(Ordering::SeqCst);
    let last_auto_level = auto_level_item.is_checked();
    let last_presence = presence_item.is_checked();
    let mut app = TrayApp {
        state,
        tx,
        profile_path,
        config_path,
        processor,
        lang,
        bypass_item,
        auto_level_item,
        presence_item,
        gain_up_item,
        gain_down_item,
        label_me_item,
        label_not_me_item,
        manage_item,
        rec_toggle_item,
        rec_off_item,
        update_check_item,
        quit_item,
        profile_submenu,
        tray_icon,
        icon_hex: initial_icon_hex,
        _last_profile_refresh: Instant::now(),
        last_profile_sig: String::new(),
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

/// Rebuild a Profiles submenu when the saved profile list or active profile
/// changes, so profiles saved from the app or CLI appear without a tray restart.
fn refresh_profile_submenu(
    submenu: &Submenu,
    prefix: &str,
    profile_path: &Path,
    lang: &str,
    active: Option<&str>,
    last_sig: &mut String,
) {
    let names: Vec<String> = crate::profiles::list(profile_path)
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.name)
        .collect();
    let sig = format!("{}|{}|{}", names.join("\n"), active.unwrap_or(""), lang);
    if !last_sig.is_empty() && *last_sig == sig {
        return;
    }
    *last_sig = sig;
    while !submenu.items().is_empty() {
        let _ = submenu.remove_at(0);
    }
    if names.is_empty() {
        let hint = MenuItem::with_id(
            format!("{prefix}:none"),
            crate::i18n::t(lang, "tray.no_profiles"),
            false,
            None,
        );
        let _ = submenu.append(&hint);
        return;
    }
    for name in &names {
        let label = if active == Some(name.as_str()) {
            format!("{} ({})", name, crate::i18n::t(lang, "profiles.active"))
        } else {
            name.clone()
        };
        let item = MenuItem::with_id(format!("{prefix}:{name}"), label, true, None);
        let _ = submenu.append(&item);
    }
}

fn make_icon(hex: &str) -> Result<Icon> {
    let rgba = crate::app_icon::icon_32(hex);
    Ok(Icon::from_rgba(rgba, 32, 32)?)
}

fn config_icon_hex(cfg: &config::Config) -> String {
    crate::app_icon::resolve_icon_hex(cfg)
}

// ---------------------------------------------------------------------------
// Lightweight tray helper
// ---------------------------------------------------------------------------
//
// The native GUI closes when the user minimizes/closes it to the tray. This
// helper keeps only a tray icon + IPC status polling alive; the audio processor
// runs in its own headless `--daemon` process. Closing the egui/OpenGL window
// releases the UI memory (fonts, textures, GL buffers) while the core stays up.

pub const TRAY_HELPER_MUTEX_NAME: &str = "Local\\Microphone Utilities tray helper";
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct HelperFlags {
    auto_level_installed: bool,
    presence_installed: bool,
    voice_installed: bool,
    ipc_installed: bool,
    update_installed: bool,
    rec_enabled: bool,
    rec_count: usize,
}

fn helper_flags(state: &features::FeatureState, now: u64) -> HelperFlags {
    HelperFlags {
        auto_level_installed: state.is_installed("auto-level"),
        presence_installed: state.is_installed("stereo-presence"),
        voice_installed: state.is_installed("voice-isolation"),
        ipc_installed: state.is_installed("ipc-control"),
        update_installed: state.is_installed("auto-update"),
        rec_enabled: state.recommendations.enabled,
        rec_count: state.recommendations(now).len(),
    }
}

#[derive(Clone, PartialEq)]
struct HelperSnapshot {
    status_text: String,
    start_text: String,
    start_enabled: bool,
    restart_enabled: bool,
    controls_enabled: bool,
    auto_level_enabled: bool,
    presence_enabled: bool,
    voice_enabled: bool,
    bypass_checked: bool,
    auto_level_checked: bool,
    presence_checked: bool,
    update_enabled: bool,
    rec_toggle_enabled: bool,
    rec_toggle_checked: bool,
    rec_off_enabled: bool,
    tooltip: String,
}

fn spawn_core_daemon(
    profile_path: &Path,
    autostarted: bool,
    log_file: Option<&Path>,
) -> Result<()> {
    if instance::exists(instance::INSTANCE_MUTEX_NAME) {
        return Ok(());
    }
    let exe = std::env::current_exe()
        .map_err(|e| anyhow!("failed to locate the application executable: {}", e))?;
    let default_log = profile_path
        .parent()
        .map(|p| p.join("daemon.log"))
        .unwrap_or_else(|| PathBuf::from("daemon.log"));
    let log_path = log_file.unwrap_or(&default_log);
    let mut cmd = Command::new(&exe);
    cmd.arg("--profile")
        .arg(profile_path)
        .arg("--daemon")
        .arg("--log-file")
        .arg(log_path);
    if autostarted {
        cmd.arg("--autostarted");
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let output = cmd
        .output()
        .map_err(|e| anyhow!("failed to start the background processor: {}", e))?;
    if !output.status.success() {
        let out = String::from_utf8_lossy(&output.stdout);
        let err = String::from_utf8_lossy(&output.stderr);
        let detail = if !err.trim().is_empty() {
            err.trim().to_string()
        } else {
            out.trim().to_string()
        };
        return Err(anyhow!("could not start the background processor: {}", detail));
    }
    let deadline = Instant::now() + Duration::from_secs(12);
    while Instant::now() < deadline
        && !instance::exists(instance::INSTANCE_MUTEX_NAME)
    {
        std::thread::sleep(Duration::from_millis(100));
    }
    if instance::exists(instance::INSTANCE_MUTEX_NAME) {
        Ok(())
    } else {
        let tail = std::fs::read_to_string(log_path)
            .map(|text| {
                let chars: Vec<char> = text.chars().collect();
                let start = chars.len().saturating_sub(600);
                chars[start..].iter().collect::<String>()
            })
            .unwrap_or_default();
        let detail = if tail.trim().is_empty() {
            String::new()
        } else {
            format!("\n\nRecent log:\n{}", tail.trim())
        };
        Err(anyhow!(
            "The processor did not start. Open the app to check your audio devices.{detail}"
        ))
    }
}

fn open_gui(profile_path: &Path) {
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => {
            eprintln!(
                "[Microphone Utilities] failed to locate executable for the native UI: {:#}",
                e
            );
            return;
        }
    };
    let mut cmd = Command::new(exe);
    cmd.arg("--profile").arg(profile_path).arg("ui");
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if let Err(e) = cmd.spawn() {
        eprintln!(
            "[Microphone Utilities] failed to open the native UI: {:#}",
            e
        );
    }
}

struct TrayHelperApp {
    last_profile_refresh: Instant,
    last_profile_sig: String,
    profile_path: PathBuf,
    lang: crate::i18n::Lang,
    open_item: MenuItem,
    quit_item: MenuItem,
    flags: HelperFlags,
    running: bool,
    status: Option<LiveStatus>,
    gain_db: f32,
    status_item: MenuItem,
    start_stop_item: MenuItem,
    restart_item: MenuItem,
    bypass_item: CheckMenuItem,
    auto_level_item: CheckMenuItem,
    presence_item: CheckMenuItem,
    gain_up_item: MenuItem,
    gain_down_item: MenuItem,
    label_me_item: MenuItem,
    label_not_me_item: MenuItem,
    update_item: MenuItem,
    rec_toggle_item: CheckMenuItem,
    rec_off_item: MenuItem,
    profile_submenu: Submenu,
    tray_icon: TrayIcon,
    /// Last tray icon color applied from settings.
    icon_hex: String,
    last_feature_refresh: Instant,
    last_poll: Instant,
    last_snapshot: Option<HelperSnapshot>,
    /// False once the optional tray-ui feature is uninstalled; the event loop
    /// then exits so no invisible helper stays running.
    tray_ui_installed: bool,
}

impl TrayHelperApp {
    fn refresh_profiles_menu(&mut self, force: bool) {
        if !force && self.last_profile_refresh.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_profile_refresh = Instant::now();
        let active = self
            .status
            .as_ref()
            .map(|s| s.profile.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| {
                config::Config::load(&config::settings_path(&self.profile_path))
                    .ok()
                    .map(|c| c.profile_name)
                    .filter(|n| !n.is_empty())
            });
        refresh_profile_submenu(
            &self.profile_submenu,
            "helper_profile",
            &self.profile_path,
            self.lang.id(),
            active.as_deref(),
            &mut self.last_profile_sig,
        );
    }

    /// Relabel every tray menu item for the current language. Called once at
    /// startup and again when settings.toml changes the language.
    fn apply_language_labels(&mut self) {
        let tr = |key: &str| crate::i18n::t(self.lang.id(), key);
        self.open_item.set_text(tr("tray.open"));
        self.status_item.set_text(tr("tray.processor_stopped"));
        self.start_stop_item.set_text(tr("tray.start"));
        self.restart_item.set_text(tr("tray.restart"));
        self.bypass_item.set_text(tr("tray.bypass"));
        self.auto_level_item.set_text(tr("tray.auto_level"));
        self.presence_item.set_text(tr("tray.presence"));
        self.gain_up_item.set_text(tr("tray.gain_up"));
        self.gain_down_item.set_text(tr("tray.gain_down"));
        self.label_me_item.set_text(tr("tray.label_me"));
        self.label_not_me_item.set_text(tr("tray.label_not_me"));
        self.profile_submenu.set_text(tr("tray.profiles"));
        self.rec_toggle_item.set_text(tr("tray.rec_toggle"));
        self.rec_off_item.set_text(tr("tray.rec_off"));
        self.update_item.set_text(tr("tray.check_updates"));
        self.quit_item.set_text(tr("tray.quit"));
        self.last_profile_sig.clear();
        self.last_snapshot = None;
    }

    fn refresh_flags(&mut self, force: bool) {
        if !force && self.last_feature_refresh.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.last_feature_refresh = Instant::now();
        // Follow the language selected in the app without a tray restart.
        // Keep the current language if the settings file is momentarily unreadable.
        if let Ok(cfg) = config::Config::load(&config::settings_path(&self.profile_path)) {
            let parsed = crate::i18n::Lang::parse(&cfg.language);
            if parsed != self.lang {
                self.lang = parsed;
                self.apply_language_labels();
            }
            let icon_hex = config_icon_hex(&cfg);
            if icon_hex != self.icon_hex {
                if let Ok(icon) = make_icon(&icon_hex) {
                    let _ = self.tray_icon.set_icon(Some(icon));
                    self.icon_hex = icon_hex;
                }
            }
        }
        let now = features::now_unix();
        match features::FeatureState::load_or_default(&self.profile_path, now) {
            Ok(state) => {
                self.tray_ui_installed = state.is_installed("tray-ui");
                let flags = helper_flags(&state, now);
                if force || flags != self.flags {
                    self.flags = flags;
                    self.last_snapshot = None;
                }
            }
            Err(e) => {
                eprintln!(
                    "[Microphone Utilities] tray helper could not read feature state: {:#}",
                    e
                );
            }
        }
    }

    fn poll_status(&mut self, force: bool) {
        if !force && self.last_poll.elapsed() < Duration::from_millis(600) {
            return;
        }
        self.last_poll = Instant::now();
        let running = instance::exists(instance::INSTANCE_MUTEX_NAME);
        self.running = running;
        if !running {
            self.status = None;
            return;
        }
        if !self.flags.ipc_installed {
            self.status = None;
            return;
        }
        let token = config::ipc_token_path(&self.profile_path);
        match ipc::request_command(&["status".to_string()], &token, None) {
            Ok(line) => {
                if let Some(st) = ipc::parse_status_line(&line) {
                    self.gain_db = st.gain_db;
                    self.status = Some(st);
                } else {
                    self.status = None;
                }
            }
            Err(_) => {
                // The processor may still be opening its IPC listener; try again next tick.
                self.status = None;
            }
        }
    }

    fn snapshot(&self) -> HelperSnapshot {
        let lang = self.lang.id();
        let tr = |key: &str| crate::i18n::t(lang, key);
        let running = self.running;
        let control = running && self.flags.ipc_installed && self.status.is_some();
        let st = self.status.as_ref();
        let status_text = if !running {
            tr("tray.processor_stopped").to_string()
        } else if !self.flags.ipc_installed {
            tr("tray.no_control").to_string()
        } else if st.is_none() {
            tr("tray.starting").to_string()
        } else {
            tr("tray.processor_running").to_string()
        };
        let rec_count = self.flags.rec_count;
        let mut tooltip = if self.flags.rec_enabled && rec_count > 0 {
            let key = if rec_count == 1 {
                "tray.tooltip_unused_one"
            } else {
                "tray.tooltip_unused_many"
            };
            crate::i18n::fmt(lang, key, &[("n", &rec_count.to_string())])
        } else if running {
            tr("tray.tooltip_running").to_string()
        } else {
            tr("tray.tooltip_stopped").to_string()
        };
        let log_path = self
            .profile_path
            .parent()
            .map(|p| p.join("daemon.log").display().to_string())
            .unwrap_or_else(|| "daemon.log".to_string());
        tooltip.push('\n');
        tooltip.push_str(&crate::i18n::fmt(lang, "tray.log_path", &[("path", &log_path)]));
        HelperSnapshot {
            status_text,
            start_text: if running { tr("tray.stop") } else { tr("tray.start") }.to_string(),
            // Start and Stop work with or without live IPC control: Stop uses
            // the local stop-request file.
            start_enabled: true,
            restart_enabled: running,
            controls_enabled: control,
            auto_level_enabled: control && self.flags.auto_level_installed,
            presence_enabled: control && self.flags.presence_installed,
            voice_enabled: control && self.flags.voice_installed,
            bypass_checked: st.map(|s| s.bypass).unwrap_or(false),
            auto_level_checked: st.map(|s| s.auto_level).unwrap_or(false),
            presence_checked: st.map(|s| s.presence).unwrap_or(false),
            update_enabled: self.flags.update_installed,
            rec_toggle_enabled: true,
            rec_toggle_checked: self.flags.rec_enabled,
            rec_off_enabled: self.flags.rec_enabled && rec_count > 0,
            tooltip,
        }
    }

    fn apply_snapshot(&mut self, force: bool) {
        let snap = self.snapshot();
        if !force && self.last_snapshot.as_ref() == Some(&snap) {
            return;
        }
        self.status_item.set_text(snap.status_text.as_str());
        self.start_stop_item.set_text(snap.start_text.as_str());
        self.start_stop_item.set_enabled(snap.start_enabled);
        self.restart_item.set_enabled(snap.restart_enabled);
        self.bypass_item.set_enabled(snap.controls_enabled);
        self.bypass_item.set_checked(snap.bypass_checked);
        self.auto_level_item.set_enabled(snap.auto_level_enabled);
        self.auto_level_item.set_checked(snap.auto_level_checked);
        self.presence_item.set_enabled(snap.presence_enabled);
        self.presence_item.set_checked(snap.presence_checked);
        self.gain_up_item.set_enabled(snap.controls_enabled);
        self.gain_down_item.set_enabled(snap.controls_enabled);
        self.label_me_item.set_enabled(snap.voice_enabled);
        self.label_not_me_item.set_enabled(snap.voice_enabled);
        self.update_item.set_enabled(snap.update_enabled);
        self.rec_toggle_item.set_enabled(snap.rec_toggle_enabled);
        self.rec_toggle_item.set_checked(snap.rec_toggle_checked);
        self.rec_off_item.set_enabled(snap.rec_off_enabled);
        let _ = self.tray_icon.set_tooltip(Some(snap.tooltip.as_str()));
        self.last_snapshot = Some(snap);
    }

    fn send_command(&mut self, args: &[&str]) {
        if !self.flags.ipc_installed {
            return;
        }
        let token = config::ipc_token_path(&self.profile_path);
        let owned: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        if let Err(e) = ipc::request_command(&owned, &token, None) {
            eprintln!("[Microphone Utilities] tray command failed: {:#}", e);
        }
        let _ = features::mark_features_used(
            &self.profile_path,
            &["tray-ui"],
            features::now_unix(),
        );
        // Refresh the menu from the real status on the next tick.
        self.last_poll = Instant::now() - Duration::from_secs(1);
        self.last_snapshot = None;
    }

    fn stop_core_and_wait(&mut self) {
        if !instance::exists(instance::INSTANCE_MUTEX_NAME) {
            return;
        }
        if let Err(e) = ipc::stop_processor(&self.profile_path, Duration::from_secs(4)) {
            eprintln!("[Microphone Utilities] tray helper could not stop the processor: {:#}", e);
        }
    }

    fn open_app(&mut self) {
        let _ = features::mark_features_used(
            &self.profile_path,
            &["tray-ui"],
            features::now_unix(),
        );
        open_gui(&self.profile_path);
    }

    fn toggle_processor(&mut self) {
        if self.running {
            self.stop_core_and_wait();
        } else if let Err(e) = spawn_core_daemon(&self.profile_path, false, None) {
            eprintln!("[Microphone Utilities] tray helper could not start the processor: {:#}", e);
        }
        self.last_poll = Instant::now() - Duration::from_secs(1);
        self.last_snapshot = None;
    }

    fn stop_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        self.stop_core_and_wait();
        self.schedule_exit_update();
        event_loop.exit();
    }

    /// Install or stage a ready update according to its timing when the tray
    /// helper quits (after the core processor has stopped).
    fn schedule_exit_update(&mut self) {
        if !self.flags.update_installed
            || !update::has_newer_staged_update(&self.profile_path)
        {
            return;
        }
        let cfg = config::Config::load(&config::settings_path(&self.profile_path))
            .unwrap_or_default();
        let restart = match update::UpdateMode::from_config(&cfg) {
            update::UpdateMode::Immediate | update::UpdateMode::Background => true,
            update::UpdateMode::OnExit => false,
            update::UpdateMode::NextLaunch => return,
        };
        if let Err(e) = update::apply_pending_after_exit(&self.profile_path, restart) {
            eprintln!(
                "[Microphone Utilities] tray helper could not schedule staged update: {:#}",
                e
            );
        }
    }
}

impl ApplicationHandler<UserEvent> for TrayHelperApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WindowEvent,
    ) {
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + Duration::from_millis(200),
        ));
        self.refresh_flags(false);
        if !self.tray_ui_installed {
            // The tray-ui feature was uninstalled while the helper was running.
            event_loop.exit();
            return;
        }
        self.poll_status(false);
        self.apply_snapshot(false);
        self.refresh_profiles_menu(false);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::MenuEvent(e) => {
                let id = e.id.0.as_str();
                match id {
                    "helper_open" => self.open_app(),
                    "helper_toggle" => self.toggle_processor(),
                    "helper_restart" => {
                        self.stop_core_and_wait();
                        // Give the old processor a moment to release the instance
                        // mutex before launching the replacement.
                        let deadline = Instant::now() + Duration::from_secs(4);
                        while Instant::now() < deadline
                            && instance::exists(instance::INSTANCE_MUTEX_NAME)
                        {
                            std::thread::sleep(Duration::from_millis(80));
                        }
                        if let Err(e) = spawn_core_daemon(&self.profile_path, false, None) {
                            eprintln!(
                                "[Microphone Utilities] tray helper could not restart the processor: {:#}",
                                e
                            );
                        }
                        self.last_poll = Instant::now() - Duration::from_secs(1);
                        self.last_snapshot = None;
                    }
                    "helper_quit" => {
                        self.stop_and_exit(event_loop);
                        return;
                    }
                    "helper_update" => {
                        if self.flags.update_installed {
                            let _ = features::mark_features_used(
                                &self.profile_path,
                                &["auto-update"],
                                features::now_unix(),
                            );
                            match update::request_check(&self.profile_path) {
                                Ok(msg) => eprintln!("[Microphone Utilities] {}", msg),
                                Err(e) => eprintln!(
                                    "[Microphone Utilities] update check failed: {:#}",
                                    e
                                ),
                            }
                        }
                    }
                    "helper_gain_up" | "helper_gain_down" => {
                        let delta = if id == "helper_gain_up" { 3.0 } else { -3.0 };
                        let next = (self.gain_db + delta).clamp(-120.0, 120.0);
                        let value = format!("{:.2}", next);
                        self.send_command(&["gain", value.as_str()]);
                    }
                    "helper_label_me" => self.send_command(&["me"]),
                    "helper_label_not_me" => self.send_command(&["not-me"]),
                    other if other.starts_with("helper_profile:") => {
                        let name = other.trim_start_matches("helper_profile:").to_string();
                        if name != "none" && crate::profiles::validate_name(&name).is_ok() {
                            self.send_command(&["profile", name.as_str()]);
                        }
                    }
                    "helper_rec_toggle" => {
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
                        self.refresh_flags(true);
                        self.last_snapshot = None;
                        return;
                    }
                    "helper_rec_off" => {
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
                        self.refresh_flags(true);
                        self.last_snapshot = None;
                        return;
                    }
                    _ => {
                        if self.bypass_item.id().0.as_str() == id {
                            self.send_command(&["bypass"]);
                        } else if self.auto_level_item.id().0.as_str() == id {
                            let next = self.auto_level_item.is_checked();
                            self.send_command(&["auto-level", if next { "on" } else { "off" }]);
                        } else if self.presence_item.id().0.as_str() == id {
                            let next = self.presence_item.is_checked();
                            self.send_command(&["presence", if next { "on" } else { "off" }]);
                        }
                    }
                }
                // Menu item checks are mirrored from live status on the next tick.
                self.last_poll = Instant::now() - Duration::from_secs(1);
                self.last_snapshot = None;
            }
            UserEvent::TrayIconEvent(e) => {
                if matches!(e, TrayIconEvent::DoubleClick { .. }) {
                    self.open_app();
                }
            }
        }
    }
}

pub fn run_tray_helper(
    profile_path: PathBuf,
    autostarted: bool,
    log_file: Option<PathBuf>,
) -> Result<()> {
    let _guard: InstanceGuard = match instance::acquire(TRAY_HELPER_MUTEX_NAME)? {
        Some(g) => g,
        None => return Ok(()),
    };
    let now = features::now_unix();
    let feature_state = features::FeatureState::load_or_default(&profile_path, now)
        .unwrap_or_else(|e| {
            eprintln!(
                "[Microphone Utilities] tray helper could not read feature state: {:#}",
                e
            );
            features::FeatureState::default_all(now)
        });
    if !feature_state.is_installed("tray-ui") {
        // No tray feature: at logon still start the core so the chosen startup
        // mode keeps processing audio; otherwise just exit.
        if autostarted {
            let _ = spawn_core_daemon(&profile_path, true, log_file.as_deref());
        }
        return Ok(());
    }
    let _ = features::mark_features_used(&profile_path, &["tray-ui"], now);
    if autostarted {
        if let Err(e) = spawn_core_daemon(&profile_path, true, log_file.as_deref()) {
            eprintln!(
                "[Microphone Utilities] tray helper could not start the processor: {:#}",
                e
            );
        }
    }

    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    TrayIconEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::TrayIconEvent(e));
    }));
    let proxy = event_loop.create_proxy();
    MenuEvent::set_event_handler(Some(move |e| {
        let _ = proxy.send_event(UserEvent::MenuEvent(e));
    }));

    let flags = helper_flags(&feature_state, now);
    let lang_id = config::Config::load(&config::settings_path(&profile_path))
        .map(|c| c.language)
        .unwrap_or_else(|_| "en".to_string());
    let lang = crate::i18n::Lang::parse(&lang_id);
    let tr = |key: &str| crate::i18n::t(lang_id.as_str(), key);
    let open_item = MenuItem::with_id("helper_open", tr("tray.open"), true, None);
    let status_item = MenuItem::with_id(
        "helper_status",
        tr("tray.processor_stopped"),
        false,
        None,
    );
    let start_stop_item = MenuItem::with_id("helper_toggle", tr("tray.start"), true, None);
    let restart_item = MenuItem::with_id("helper_restart", tr("tray.restart"), false, None);
    let bypass_item = CheckMenuItem::new(tr("tray.bypass"), false, false, None);
    let auto_level_item = CheckMenuItem::new(tr("tray.auto_level"), flags.auto_level_installed, true, None);
    let presence_item = CheckMenuItem::new(tr("tray.presence"), flags.presence_installed, true, None);
    let gain_up_item = MenuItem::with_id("helper_gain_up", tr("tray.gain_up"), false, None);
    let gain_down_item = MenuItem::with_id("helper_gain_down", tr("tray.gain_down"), false, None);
    let label_me_item = MenuItem::with_id("helper_label_me", tr("tray.label_me"), false, None);
    let label_not_me_item = MenuItem::with_id("helper_label_not_me", tr("tray.label_not_me"), false, None);
    let update_item = MenuItem::with_id("helper_update", tr("tray.check_updates"), flags.update_installed, None);

    // Named voice profiles submenu for quick switching from the tray.
    let saved_profiles = crate::profiles::list(&profile_path).unwrap_or_default();
    let helper_profile_items: Vec<MenuItem> = saved_profiles
        .iter()
        .map(|np| MenuItem::with_id(format!("helper_profile:{}", np.name), &np.name, true, None))
        .collect();
    let helper_profile_refs: Vec<&dyn tray_icon::menu::IsMenuItem> = helper_profile_items
        .iter()
        .map(|i| i as &dyn tray_icon::menu::IsMenuItem)
        .collect();
    let profile_submenu = if helper_profile_refs.is_empty() {
        let hint = MenuItem::with_id("helper_profile:none", tr("tray.no_profiles"), false, None);
        Submenu::with_items(tr("tray.profiles"), true, &[&hint])?
    } else {
        Submenu::with_items(tr("tray.profiles"), true, &helper_profile_refs)?
    };
    let rec_toggle_item = CheckMenuItem::new(
        tr("tray.rec_toggle"),
        true,
        flags.rec_enabled,
        None,
    );
    let rec_off_item = MenuItem::with_id(
        "helper_rec_off",
        tr("tray.rec_off"),
        flags.rec_enabled && flags.rec_count > 0,
        None,
    );
    let quit_item = MenuItem::with_id("helper_quit", tr("tray.quit"), true, None);
    let menu = Menu::with_items(&[
        &open_item,
        &status_item,
        &PredefinedMenuItem::separator(),
        &start_stop_item,
        &restart_item,
        &bypass_item,
        &auto_level_item,
        &presence_item,
        &gain_up_item,
        &gain_down_item,
        &label_me_item,
        &label_not_me_item,
        &profile_submenu,
        &PredefinedMenuItem::separator(),
        &rec_toggle_item,
        &rec_off_item,
        &PredefinedMenuItem::separator(),
        &update_item,
        &PredefinedMenuItem::separator(),
        &quit_item,
    ])?;

    let initial_icon_hex = config::Config::load(&config::settings_path(&profile_path))
        .map(|c| config_icon_hex(&c))
        .unwrap_or_else(|_| crate::app_icon::MONOCHROME_HEX.to_string());
    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Microphone Utilities")
        .with_icon(make_icon(&initial_icon_hex)?)
        .build()?;

    let mut app = TrayHelperApp {
        profile_path,
        icon_hex: initial_icon_hex,
        lang,
        open_item,
        quit_item,
        flags,
        running: false,
        status: None,
        gain_db: 0.0,
        status_item,
        start_stop_item,
        restart_item,
        bypass_item,
        auto_level_item,
        presence_item,
        gain_up_item,
        gain_down_item,
        label_me_item,
        label_not_me_item,
        update_item,
        rec_toggle_item,
        rec_off_item,
        profile_submenu,
        tray_icon,
        last_profile_refresh: Instant::now(),
        last_profile_sig: String::new(),
        last_feature_refresh: Instant::now(),
        last_poll: Instant::now() - Duration::from_secs(1),
        last_snapshot: None,
        tray_ui_installed: true,
    };
    app.poll_status(true);
    app.apply_snapshot(true);
    event_loop.run_app(&mut app)?;
    drop(_guard);
    Ok(())
}
