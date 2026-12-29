//! Native Rust app window (egui/eframe) for Microphone Utilities.
//!
//! On Windows GUI builds this is the main application experience: launching
//! `microphone-utilities.exe` with no arguments (or a Start Menu shortcut)
//! opens this window with no terminal. It starts and stops the background
//! audio processor, shows live telemetry, lets you pick devices, enroll your
//! voice, and manage features, updates, and recommendations.
//!
//! Enabled in Windows builds with `--features gui` (also included by
//! `--features tray`). Run explicitly with `microphone-utilities ui`.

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
use std::sync::Arc;
use std::time::{Duration, Instant};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Small programmatic app icon (indigo tile with a white microphone) so the
/// native window does not show a generic placeholder in the taskbar.
fn app_icon() -> egui::IconData {
    let size = 64u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let half = size as f32 / 2.0;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = (fx - half).abs();
            let dy = (fy - half).abs();
            let corner = 14.0;
            let inside = if dx > half - corner && dy > half - corner {
                let cx = dx - (half - corner);
                let cy = dy - (half - corner);
                cx * cx + cy * cy <= corner * corner
            } else {
                true
            };
            let mut color = [0u8, 0, 0, 0];
            if inside {
                let t = fy / size as f32;
                color = [
                    (64.0 + 64.0 * t) as u8,
                    (52.0 + 38.0 * t) as u8,
                    (192.0 + 30.0 * t) as u8,
                    255,
                ];
                let white = [245u8, 247, 255, 255];
                // Microphone capsule.
                let capsule = ((fx - 32.0).abs() <= 8.0 && (fy - 25.0).abs() <= 13.0)
                    || ((((fx - 32.0) / 8.0).powi(2) + ((fy - 25.0) / 13.0).powi(2)) <= 1.0);
                if capsule && fy <= 39.0 {
                    color = white;
                }
                // Cradle arc under the capsule.
                let dist = ((fx - 32.0).powi(2) + (fy - 38.0).powi(2)).sqrt();
                if (12.0..=15.0).contains(&dist) && fy >= 38.0 {
                    color = white;
                }
                // Stem and base.
                if (fx - 32.0).abs() <= 2.2 && (39.0..=58.0).contains(&fy) {
                    color = white;
                }
                if (fx - 32.0).abs() <= 9.0 && (56.0..=59.0).contains(&fy) {
                    color = white;
                }
            }
            let idx = ((y * size + x) * 4) as usize;
            rgba[idx..idx + 4].copy_from_slice(&color);
        }
    }
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

pub fn run(profile_path: PathBuf) -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([980.0, 780.0])
            .with_min_inner_size([760.0, 560.0])
            .with_title("Microphone Utilities")
            .with_icon(Arc::new(app_icon())),
        ..Default::default()
    };
    eframe::run_native(
        "Microphone Utilities",
        options,
        Box::new(move |cc| {
            // Force the dark theme: egui otherwise follows the Windows theme
            // and can override set_visuals() after startup.
            cc.egui_ctx.set_theme(egui::ThemePreference::Dark);
            cc.egui_ctx
                .set_visuals_of(egui::Theme::Dark, egui::Visuals::dark());
            Ok(Box::new(GuiApp::new(profile_path)))
        }),
    )
    .map_err(|e| anyhow!("failed to start the native app window: {e}"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Home,
    Features,
    Updates,
    Recommendations,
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
    SaveRecommendations {
        enabled: bool,
        days: u32,
        never: Vec<String>,
    },
    DisableRecommendations,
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
                | Action::SaveRecommendations { .. }
                | Action::DisableRecommendations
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
}

impl GuiApp {
    fn new(profile_path: PathBuf) -> Self {
        let settings_path = config::settings_path(&profile_path);
        let cfg = Config::load(&settings_path).unwrap_or_default();
        let state = FeatureState::default();
        let update = update::view(&profile_path);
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
        };
        app.refresh_devices();
        app.refresh(true);
        app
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
        let finished = self.enroll.as_ref().and_then(|job| job.result.lock().take());
        if let Some(result) = finished {
            self.enroll = None;
            match result {
                Ok(msg) => {
                    self.status = Some(msg);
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
        match FeatureState::load_or_default(&self.profile_path, now) {
            Ok(s) => self.state = s,
            Err(e) => {
                self.error = Some(format!("Could not read feature state: {:#}", e));
                self.status = None;
            }
        }
        self.update = update::view(&self.profile_path);
        if reset_forms || !self.initialized {
            self.reload_cfg();
            self.reload_profile();
            self.rec_enabled = self.state.recommendations.enabled;
            self.rec_days = self.state.recommendations.inactive_days;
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
            self.initialized = true;
        }
        self.refresh_live();
        self.last_refresh = Instant::now();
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
                    self.live_message = Some(format!("Waiting for the processor control channel... ({:#})", e));
                }
            }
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
            return Err(anyhow!("could not start the background processor: {}", detail));
        }

        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline
            && !crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME)
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        if crate::instance::exists(crate::instance::INSTANCE_MUTEX_NAME) {
            Ok("Processor started. It keeps running in the background when you close this window.".to_string())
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
            return Ok("Settings saved. Install 'Live IPC control' to apply them without restarting.".to_string());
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
                let msg = update::request_check(&self.profile_path)?;
                features::mark_features_used(&self.profile_path, &["auto-update"], now)?;
                Ok(msg)
            })(),
            Action::SaveUpdate {
                auto_update,
                update_mode,
            } => update::save_preferences(
                &self.profile_path,
                auto_update,
                update_mode.as_deref(),
            ),
            Action::InstallFeature(id) => {
                features::install_features(&self.profile_path, &[id], now)
            }
            Action::UninstallFeature(id) => {
                features::uninstall_features(&self.profile_path, &[id], now)
            }
            Action::SaveRecommendations {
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
            ),
            Action::DisableRecommendations => features::update_recommendation_settings(
                &self.profile_path,
                Some(false),
                None,
                None,
                false,
                now,
            ),
        };
        match result {
            Ok(msg) => {
                self.status = Some(msg);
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
                self.refresh_live();
            }
        }
    }

    fn draw_home(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let ok_green = egui::Color32::from_rgb(90, 220, 160);
        let warn_yellow = egui::Color32::from_rgb(240, 195, 109);
        let muted = egui::Color32::from_gray(145);

        ui.heading("Voice processing");
        ui.add_space(4.0);

        // ---------------- Processor card ----------------
        ui.group(|ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(if self.live_running {
                        "Processor is running"
                    } else {
                        "Processor is stopped"
                    })
                    .strong()
                    .size(17.0),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_stop = self.live_running && self.state.is_installed("ipc-control");
                    let can_start = !self.live_running
                        && self.enroll.is_none()
                        && self.state.is_installed("ipc-control");
                    if ui
                        .add_enabled(can_stop, egui::Button::new("Stop"))
                        .clicked()
                    {
                        actions.push(Action::StopProcessor);
                    }
                    if ui
                        .add_enabled(can_start, egui::Button::new("Start"))
                        .clicked()
                    {
                        actions.push(Action::StartProcessor);
                    }
                });
            });
            if !self.state.is_installed("ipc-control") {
                ui.colored_label(
                    warn_yellow,
                    "Install 'Live IPC control' in Features to start and stop voice processing from this app.",
                );
            } else if self.live_running {
                ui.label("Voice processing runs in the background. You can close this window at any time; the processor keeps running.");
            } else {
                ui.label("Pick your devices below, then click Start. The processor runs in the background if you close this window.");
            }
            if let Some(msg) = &self.live_message {
                ui.colored_label(warn_yellow, msg);
            }
            if let Some(st) = self.live_status.clone() {
                ui.add_space(6.0);
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    stat(ui, "Voice probability", &format!("{:.0}%", st.voice_prob * 100.0));
                    stat(ui, "Input level", &format!("{:.1} dBFS", st.rms_dbfs));
                    stat(ui, "Output gain", &format!("{:.1} dB", st.gain_db));
                    stat(ui, "Latency", &format!("{:.0} ms", st.lat_ms));
                    stat(ui, "DSP time", &format!("{:.1} us", st.dsp_us));
                    stat(ui, "Buffer", &st.buffer);
                    stat(ui, "Peak buffer", &format!("{}", st.peak_buf));
                    stat(ui, "Underruns", &format!("{}", st.underruns));
                });
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    let bypass_label = if st.bypass {
                        "Bypass: ON"
                    } else {
                        "Bypass: off"
                    };
                    if ui.button(bypass_label).clicked() {
                        actions.push(Action::Command(vec!["bypass".to_string()]));
                    }
                    let auto_label = if st.auto_level {
                        "Auto-level: ON"
                    } else {
                        "Auto-level: off"
                    };
                    if ui
                        .add_enabled(
                            self.state.is_installed("auto-level"),
                            egui::Button::new(auto_label),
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
                    if ui
                        .add_enabled(
                            self.state.is_installed("stereo-presence"),
                            egui::Button::new(pres_label),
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
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            self.state.is_installed("voice-isolation"),
                            egui::Button::new("This is me"),
                        )
                        .clicked()
                    {
                        actions.push(Action::Command(vec!["me".to_string()]));
                    }
                    if ui
                        .add_enabled(
                            self.state.is_installed("voice-isolation"),
                            egui::Button::new("Not me"),
                        )
                        .clicked()
                    {
                        actions.push(Action::Command(vec!["not-me".to_string()]));
                    }
                    if ui.button("Reset noise floor").clicked() {
                        actions.push(Action::Command(vec!["noise-reset".to_string()]));
                    }
                });
            }
        });

        ui.add_space(10.0);

        // ---------------- Devices and sound card ----------------
        ui.heading("Devices and sound");
        ui.group(|ui| {
            ui.set_min_width(ui.available_width());
            if let Some(err) = &self.devices_error {
                ui.colored_label(egui::Color32::from_rgb(255, 120, 110), err);
            }
            let inputs = self.devices_in.clone();
            let outputs = self.devices_out.clone();
            let mut cfg_input = self.cfg.input.clone();
            let mut cfg_output = self.cfg.output.clone();

            egui::Grid::new("mu_device_grid")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Input microphone:");
                    let label = cfg_input
                        .clone()
                        .unwrap_or_else(|| "System default".to_string());
                    egui::ComboBox::from_id_salt("mu_input_device")
                        .width(380.0)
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
                    ui.label("Output (virtual cable):");
                    let label = cfg_output
                        .clone()
                        .unwrap_or_else(|| "System default".to_string());
                    egui::ComboBox::from_id_salt("mu_output_device")
                        .width(380.0)
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(cfg_output.is_none(), "System default")
                                .clicked()
                            {
                                cfg_output = None;
                            }
                            for name in &outputs {
                                let selected = cfg_output.as_deref() == Some(name.as_str());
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
            ui.horizontal_wrapped(|ui| {
                if ui.button("Refresh device list").clicked() {
                    actions.push(Action::RefreshDevices);
                }
                ui.colored_label(
                    muted,
                    "Tip: pick a virtual audio cable input (for example VB-CABLE) as the output so apps can use the cleaned microphone.",
                );
            });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Voice gain:");
                ui.add(
                    egui::DragValue::new(&mut self.cfg.gain_db)
                        .range(-120.0..=120.0)
                        .speed(0.5)
                        .suffix(" dB"),
                );
                ui.add_space(8.0);
                ui.label("Isolation:");
                ui.add(egui::Slider::new(&mut self.cfg.isolation, 0.0..=1.0));
            });
            ui.horizontal(|ui| {
                ui.label("Presence strength:");
                ui.add(egui::Slider::new(&mut self.cfg.presence_strength, 0.0..=1.0));
                ui.add_space(8.0);
                ui.add_enabled(
                    self.state.is_installed("auto-level"),
                    egui::Checkbox::new(&mut self.cfg.auto_level, "Auto-level (AGC)"),
                );
                ui.add_enabled(
                    self.state.is_installed("stereo-presence"),
                    egui::Checkbox::new(&mut self.cfg.presence, "Stereo presence"),
                );
            });
            ui.horizontal(|ui| {
                if ui.button("Save and apply").clicked() {
                    actions.push(Action::ApplySound);
                }
                if self.cfg.gain_db.abs() > 24.0 {
                    ui.colored_label(
                        warn_yellow,
                        "High gain can amplify background noise; the limiter protects peaks.",
                    );
                }
            });
            if !self.state.is_installed("auto-level")
                || !self.state.is_installed("stereo-presence")
                || !self.state.is_installed("voice-isolation")
            {
                ui.colored_label(
                    muted,
                    "Some controls are disabled because their feature modules are not installed.",
                );
            }
            self.cfg.input = cfg_input;
            self.cfg.output = cfg_output;
        });

        ui.add_space(10.0);

        // ---------------- Voice profile card ----------------
        ui.heading("Voice profile");
        ui.group(|ui| {
            ui.set_min_width(ui.available_width());
            if self.enroll.is_some() {
                if let Some(job) = &self.enroll {
                    let total = (job.seconds + 3) as f32;
                    let elapsed = job.started.elapsed().as_secs_f32();
                    let frac = (elapsed / total).clamp(0.0, 1.0);
                    ui.label(
                        egui::RichText::new("Recording your voice... keep talking normally.")
                            .strong(),
                    );
                    ui.add(egui::ProgressBar::new(frac).show_percentage());
                    ui.label(format!(
                        "About {:.0} seconds remaining.",
                        (total - elapsed).max(0.0)
                    ));
                }
            } else {
                ui.horizontal(|ui| {
                    ui.label("Sample length:");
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
                    if ui
                        .add_enabled(can_enroll, egui::Button::new("Enroll my voice"))
                        .clicked()
                    {
                        actions.push(Action::StartEnroll);
                    }
                    if self.live_running {
                        ui.colored_label(muted, "Stop the processor before enrolling.");
                    } else if !self.state.is_installed("voice-isolation") {
                        ui.colored_label(muted, "Voice isolation is not installed.");
                    }
                });
                ui.label("Speak naturally for the chosen time. This builds your pitch and voice profile for better isolation.");
            }
            ui.add_space(4.0);
            if self.profile_trained {
                ui.colored_label(ok_green, "Voice profile is trained.");
            } else {
                ui.colored_label(
                    warn_yellow,
                    "No trained voice profile yet. Use Enroll my voice for best isolation.",
                );
            }
            let profile_details: Vec<&str> = self
                .profile_summary
                .lines()
                .filter(|line| !line.starts_with("Voice profile:"))
                .collect();
            if !profile_details.is_empty() {
                ui.label(
                    egui::RichText::new(profile_details.join("\n"))
                        .monospace()
                        .small()
                        .color(muted),
                )
                .on_hover_text(format!("Profile file:\n{}", self.profile_path.display()));
            }
        });
    }

    fn draw_features(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>, rec_ids: &[String]) {
        let now = features::now_unix();
        ui.heading("Features");
        ui.label("Install or uninstall feature modules. The running processor picks up changes within about a second.");
        ui.add_space(4.0);
        for f in features::catalog() {
            let installed = self.state.is_installed(f.id);
            ui.group(|ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(f.name).strong());
                    ui.label(format!("({})", f.id));
                    if f.core {
                        ui.label("core");
                    }
                    if !f.available {
                        ui.label("not available in this build");
                    }
                    if rec_ids.iter().any(|id| id == f.id) {
                        ui.colored_label(egui::Color32::from_rgb(240, 195, 109), "unused");
                    }
                });
                ui.label(f.description);
                if installed {
                    let last = self
                        .state
                        .last_used
                        .get(f.id)
                        .copied()
                        .unwrap_or(now);
                    ui.label(format!(
                        "Installed. Last used {}.",
                        features::format_age(now, last)
                    ));
                    if ui.button("Uninstall").clicked() {
                        actions.push(Action::UninstallFeature(f.id.to_string()));
                    }
                } else if f.available && ui.button("Install").clicked() {
                    actions.push(Action::InstallFeature(f.id.to_string()));
                }
            });
            ui.add_space(4.0);
        }
    }

    fn draw_updates(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let now = features::now_unix();
        ui.heading("Updates");
        ui.add_space(4.0);
        ui.group(|ui| {
            ui.set_min_width(ui.available_width());
            ui.label(&self.update.message);
            if let Some(v) = &self.update.latest_version {
                ui.label(format!("Latest release: v{}", v));
            }
            if let Some(v) = &self.update.pending_version {
                ui.label(format!(
                    "Update v{} is downloaded and staged. It installs using the timing below.",
                    v
                ));
            }
            if let Some(ts) = self.update.last_checked {
                ui.label(format!(
                    "Last checked: {}",
                    features::format_age(now, ts)
                ));
            }
            let auto_feature = self.state.is_installed("auto-update");
            if !auto_feature {
                ui.label("Install the 'Automatic updates' feature on the Features page to check for updates and change update settings.");
            }
            let busy = self.update.busy();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        auto_feature && !busy,
                        egui::Button::new("Check for updates"),
                    )
                    .clicked()
                {
                    actions.push(Action::CheckUpdates);
                }
                if busy {
                    ui.label("Working...");
                }
            });
            let mut auto = self.update.auto_update;
            let mut chosen = self.update.update_mode.clone();
            ui.add_enabled_ui(auto_feature, |ui| {
                ui.checkbox(&mut auto, "Check for updates automatically");
                ui.label("When to install an update:");
                for (id, label, _desc) in &self.update.modes {
                    ui.radio_value(&mut chosen, id.clone(), label.clone());
                }
            });
            if let Some((_, _, desc)) = self.update.modes.iter().find(|(id, _, _)| *id == chosen) {
                ui.label(desc.clone());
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
        actions: &mut Vec<Action>,
        recs: &[features::Recommendation],
    ) {
        ui.heading("Uninstall recommendations");
        ui.label("Uninstalling removes a feature module and turns off its related settings.");
        ui.add_space(4.0);
        if !recs.is_empty() {
            for r in recs {
                ui.group(|ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(
                        egui::RichText::new(format!("Uninstall unused feature: {}?", r.name))
                            .strong(),
                    );
                    ui.label(format!("Not used for {} days.", r.days_unused));
                    if ui.button("Uninstall").clicked() {
                        actions.push(Action::UninstallFeature(r.id.clone()));
                    }
                });
                ui.add_space(4.0);
            }
        }
        ui.group(|ui| {
            ui.set_min_width(ui.available_width());
            ui.checkbox(
                &mut self.rec_enabled,
                "Recommend uninstalling unused features",
            );
            ui.add_enabled(
                self.rec_enabled,
                egui::DragValue::new(&mut self.rec_days)
                    .range(1..=3650)
                    .suffix(" days without use"),
            );
            ui.label("Never recommend uninstalling:");
            for f in features::catalog() {
                if f.available && !f.core && self.state.is_installed(f.id) {
                    let flag = self.never.entry(f.id.to_string()).or_insert(false);
                    ui.checkbox(flag, f.name);
                }
            }
            ui.horizontal(|ui| {
                if ui.button("Save recommendation settings").clicked() {
                    let never: Vec<String> = self
                        .never
                        .iter()
                        .filter(|(_, checked)| **checked)
                        .map(|(id, _)| id.clone())
                        .collect();
                    actions.push(Action::SaveRecommendations {
                        enabled: self.rec_enabled,
                        days: self.rec_days,
                        never,
                    });
                }
                if ui
                    .add_enabled(
                        self.state.recommendations.enabled,
                        egui::Button::new("Turn off recommendations"),
                    )
                    .clicked()
                {
                    actions.push(Action::DisableRecommendations);
                }
            });
        });
    }
}

fn stat(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.label(egui::RichText::new(value).strong().size(16.0));
        ui.label(
            egui::RichText::new(label)
                .small()
                .color(egui::Color32::from_gray(145)),
        );
    });
    ui.add_space(16.0);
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
        let now = features::now_unix();
        let recs = self.state.recommendations(now);
        let rec_ids: Vec<String> = recs.iter().map(|r| r.id.clone()).collect();
        let mut actions: Vec<Action> = Vec::new();

        egui::TopBottomPanel::top("mu_header").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("Microphone Utilities");
                ui.label(format!("v{}", self.update.current_version));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let (label, color) = if self.live_running {
                        ("Processor: running", egui::Color32::from_rgb(90, 220, 160))
                    } else {
                        ("Processor: stopped", egui::Color32::from_gray(170))
                    };
                    ui.colored_label(color, label);
                });
            });
            ui.add_space(2.0);
        });

        let tab_before = self.tab;
        egui::SidePanel::left("mu_nav")
            .resizable(false)
            .exact_width(184.0)
            .show(ctx, |ui| {
                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("APP")
                        .small()
                        .color(egui::Color32::from_gray(140)),
                );
                ui.add_space(4.0);
                ui.selectable_value(&mut self.tab, Tab::Home, "Home");
                ui.selectable_value(&mut self.tab, Tab::Features, "Features");
                ui.selectable_value(&mut self.tab, Tab::Updates, "Updates");
                ui.selectable_value(&mut self.tab, Tab::Recommendations, "Recommendations");
                if self.tab != tab_before && !enrollment_finished_this_frame {
                    self.status = None;
                    self.error = None;
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.add_space(10.0);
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
                            .small()
                            .color(egui::Color32::from_gray(140)),
                    )
                    .on_hover_text(format!("Profile and settings folder:\n{}", folder));
                });
            });

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(6.0);
                    if let Some(err) = &self.error {
                        ui.colored_label(egui::Color32::from_rgb(255, 120, 110), err);
                        ui.add_space(4.0);
                    }
                    if let Some(msg) = &self.status {
                        ui.colored_label(egui::Color32::from_rgb(80, 210, 150), msg);
                        ui.add_space(4.0);
                    }
                    match self.tab {
                        Tab::Home => self.draw_home(ui, &mut actions),
                        Tab::Features => self.draw_features(ui, &mut actions, &rec_ids),
                        Tab::Updates => self.draw_updates(ui, &mut actions),
                        Tab::Recommendations => {
                            self.draw_recommendations(ui, &mut actions, &recs)
                        }
                    }
                });
        });

        for action in actions {
            self.handle(action);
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
}
