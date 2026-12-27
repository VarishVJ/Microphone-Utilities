use crate::dsp::Processor;
use crate::{ControlMsg, SharedState};
use anyhow::Result;
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

enum UserEvent {
    TrayIconEvent(TrayIconEvent),
    MenuEvent(MenuEvent),
}

struct TrayApp {
    state: Arc<SharedState>,
    tx: Sender<ControlMsg>,
    _config_path: PathBuf,
    processor: Arc<Mutex<Processor>>,
    bypass_item: CheckMenuItem,
    auto_level_item: CheckMenuItem,
    presence_item: CheckMenuItem,
    gain_db: f32,
    last_bypass: bool,
    last_auto_level: bool,
    last_presence: bool,
    last_gain_db: f32,
    _tray_icon: TrayIcon,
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
        if !self.state.running.load(std::sync::atomic::Ordering::SeqCst) {
            event_loop.exit();
            return;
        }
        // Reflect IPC/settings-driven changes in the menu.
        let (bypass, auto_level, presence, gain_db) = {
            let p = self.processor.lock();
            (
                self.state.bypass.load(std::sync::atomic::Ordering::SeqCst),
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
                        self.state.running.store(false, std::sync::atomic::Ordering::SeqCst);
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
                    _ => {
                        if self.bypass_item.id().0.as_str() == id {
                            let next = !self.bypass_item.is_checked();
                            self.bypass_item.set_checked(next);
                            control = Some(ControlMsg::ToggleBypass);
                        } else if self.auto_level_item.id().0.as_str() == id {
                            let next = !self.auto_level_item.is_checked();
                            self.auto_level_item.set_checked(next);
                            control = Some(ControlMsg::SetAutoLevel(next));
                        } else if self.presence_item.id().0.as_str() == id {
                            let next = !self.presence_item.is_checked();
                            self.presence_item.set_checked(next);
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

    let p = processor.lock();
    let bypass_item = CheckMenuItem::new("Bypass", true, state.bypass.load(std::sync::atomic::Ordering::SeqCst), None);
    let auto_level_item = CheckMenuItem::new("Auto-level (AGC)", true, p.config.auto_level, None);
    let presence_item = CheckMenuItem::new("Stereo presence", true, p.config.presence, None);
    let gain_db = p.config.gain_db;
    drop(p);

    let menu = Menu::with_items(&[
        &bypass_item,
        &auto_level_item,
        &presence_item,
        &MenuItem::with_id("gain_up", "Voice gain +3 dB", true, None),
        &MenuItem::with_id("gain_down", "Voice gain -3 dB", true, None),
        &MenuItem::with_id("label_me", "Label last audio: ME", true, None),
        &MenuItem::with_id("label_not_me", "Label last audio: NOT ME", true, None),
        &MenuItem::with_id("quit", "Quit", true, None),
    ])?;

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Microphone Utilities: voice isolated, auto-leveled")
        .with_icon(make_icon()?)
        .build()?;

    let last_bypass = state.bypass.load(std::sync::atomic::Ordering::SeqCst);
    let last_auto_level = auto_level_item.is_checked();
    let last_presence = presence_item.is_checked();
    let mut app = TrayApp {
        state,
        tx,
        processor,
        _config_path: config_path,
        bypass_item,
        auto_level_item,
        presence_item,
        gain_db,
        last_bypass,
        last_auto_level,
        last_presence,
        last_gain_db: gain_db,
        _tray_icon: tray_icon,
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
