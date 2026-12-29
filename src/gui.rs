//! Native Rust settings window (egui/eframe) for updates, features, and
//! recommendations. Enabled in Windows builds with `--features gui` (also
//! included by `--features tray`). Run with `microphone-utilities ui`.

use crate::features::{self, FeatureState};
use crate::update::{self, UpdateView};
use anyhow::{anyhow, Result};
use eframe::egui;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
            .with_inner_size([820.0, 700.0])
            .with_min_inner_size([620.0, 480.0])
            .with_title("Microphone Utilities")
            .with_icon(Arc::new(app_icon())),
        ..Default::default()
    };
    eframe::run_native(
        "Microphone Utilities",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            Ok(Box::new(GuiApp::new(profile_path)))
        }),
    )
    .map_err(|e| anyhow!("failed to start the native UI: {e}"))
}

enum Action {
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

struct GuiApp {
    profile_path: PathBuf,
    state: FeatureState,
    update: UpdateView,
    rec_enabled: bool,
    rec_days: u32,
    never: BTreeMap<String, bool>,
    status: Option<String>,
    error: Option<String>,
    last_refresh: Instant,
    initialized: bool,
}

impl GuiApp {
    fn new(profile_path: PathBuf) -> Self {
        let state = FeatureState::default();
        let update = update::view(&profile_path);
        let mut app = Self {
            profile_path,
            state,
            update,
            rec_enabled: true,
            rec_days: 30,
            never: BTreeMap::new(),
            status: None,
            error: None,
            last_refresh: Instant::now() - Duration::from_secs(10),
            initialized: false,
        };
        app.refresh(true);
        app
    }

    fn refresh(&mut self, reset_forms: bool) {
        let now = features::now_unix();
        match FeatureState::load_or_default(&self.profile_path, now) {
            Ok(s) => self.state = s,
            Err(e) => self.error = Some(format!("Could not read feature state: {:#}", e)),
        }
        self.update = update::view(&self.profile_path);
        if reset_forms || !self.initialized {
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
        self.last_refresh = Instant::now();
    }

    fn handle(&mut self, action: Action) {
        let now = features::now_unix();
        let result: Result<String> = match action {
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
                self.refresh(true);
            }
            Err(e) => {
                self.error = Some(format!("{:#}", e));
            }
        }
    }
}

impl eframe::App for GuiApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.last_refresh.elapsed() >= Duration::from_millis(700) {
            self.refresh(false);
        }
        let now = features::now_unix();
        let recs = self.state.recommendations(now);
        let rec_ids: Vec<String> = recs.iter().map(|r| r.id.clone()).collect();
        let mut actions: Vec<Action> = Vec::new();

        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_max_width(900.0);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.heading("Microphone Utilities");
                        ui.label(format!("v{}", self.update.current_version));
                    });
                    ui.label("Native settings window: updates, feature modules, and usage recommendations.");
                    ui.add_space(4.0);
                    if let Some(err) = &self.error {
                        ui.colored_label(egui::Color32::from_rgb(255, 120, 110), err);
                    }
                    if let Some(msg) = &self.status {
                        ui.colored_label(egui::Color32::from_rgb(80, 210, 150), msg);
                    }
                    ui.separator();

                    // ---------------- Updates ----------------
                    ui.heading("Updates");
                    ui.add_space(4.0);
                    ui.group(|ui| {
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
                            ui.label("Install the 'Automatic updates' feature below to check for updates and change update settings.");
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
                        if let Some((_, _, desc)) =
                            self.update.modes.iter().find(|(id, _, _)| *id == chosen)
                        {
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

                    ui.add_space(8.0);
                    ui.separator();

                    // ---------------- Features ----------------
                    ui.heading("Features");
                    ui.label("Install or uninstall feature modules. The running app picks up changes immediately.");
                    ui.add_space(4.0);
                    for f in features::catalog() {
                        let installed = self.state.is_installed(f.id);
                        ui.group(|ui| {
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
                                    ui.colored_label(
                                        egui::Color32::from_rgb(240, 195, 109),
                                        "unused",
                                    );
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

                    ui.separator();

                    // ---------------- Recommendations ----------------
                    ui.heading("Uninstall recommendations");
                    ui.label("Uninstalling removes a feature module and turns off its related settings.");
                    if !recs.is_empty() {
                        ui.add_space(4.0);
                        for r in &recs {
                            ui.group(|ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Uninstall unused feature: {}?",
                                        r.name
                                    ))
                                    .strong(),
                                );
                                ui.label(format!(
                                    "Not used for {} days.",
                                    r.days_unused
                                ));
                                if ui.button("Uninstall").clicked() {
                                    actions.push(Action::UninstallFeature(r.id.clone()));
                                }
                            });
                            ui.add_space(4.0);
                        }
                    }
                    ui.add_space(4.0);
                    ui.group(|ui| {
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
                                let flag = self
                                    .never
                                    .entry(f.id.to_string())
                                    .or_insert(false);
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

                    ui.add_space(10.0);
                    ui.separator();
                    ui.label(format!(
                        "Profile and settings: {}",
                        self.profile_path.display()
                    ));
                });
        });

        for action in actions {
            self.handle(action);
        }
        if self.update.busy() {
            ctx.request_repaint_after(Duration::from_millis(400));
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }
}
