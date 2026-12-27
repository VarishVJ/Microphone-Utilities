use crate::dsp::Processor;
use crate::{ControlMsg, SharedState};
use anyhow::Result;
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem};
use tray_icon::{Icon, TrayIconBuilder, TrayIconEvent};
use winit::event::{Event, StartCause, WindowEvent};
use winit::event_loop::EventLoop;

enum UserEvent {
    TrayIconEvent(TrayIconEvent),
    MenuEvent(MenuEvent),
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

    let bypass_item = CheckMenuItem::new("Bypass", true, state.bypass.load(Ordering::SeqCst), None);
    let auto_level_item = CheckMenuItem::new(
        "Auto-level (AGC)",
        true,
        processor.lock().config.auto_level,
        None,
    );
    let presence_item = CheckMenuItem::new(
        "Stereo presence",
        true,
        processor.lock().config.presence,
        None,
    );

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

    let _tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Microphone Utilities: voice isolated, auto-leveled")
        .with_icon(make_icon()?)
        .build()?;

    #[allow(deprecated)]
    event_loop.run(move |event, el| match event {
        Event::UserEvent(UserEvent::MenuEvent(e)) => {
            let id = e.id.0.as_str();
            match id {
                "quit" => {
                    state.running.store(false, Ordering::SeqCst);
                    let _ = tx.send(ControlMsg::Quit);
                    el.exit();
                }
                "gain_up" | "gain_down" => {
                    let delta = if id == "gain_up" { 3.0 } else { -3.0 };
                    let mut p = processor.lock();
                    p.config.gain_db = (p.config.gain_db + delta).clamp(-60.0, 60.0);
                    let _ = tx.send(ControlMsg::SetGainDb(p.config.gain_db));
                }
                "label_me" => {
                    let mut p = processor.lock();
                    p.mark_last_as_me();
                    let _ = p.profile.save(&config_path);
                }
                "label_not_me" => {
                    let mut p = processor.lock();
                    p.mark_last_as_not_me();
                    let _ = p.profile.save(&config_path);
                }
                _ => {
                    if bypass_item.id().0.as_str() == id {
                        let prev = state.bypass.fetch_xor(true, Ordering::SeqCst);
                        bypass_item.set_checked(!prev);
                    } else if auto_level_item.id().0.as_str() == id {
                        let v = !auto_level_item.is_checked();
                        processor.lock().config.auto_level = v;
                        auto_level_item.set_checked(v);
                    } else if presence_item.id().0.as_str() == id {
                        let v = !presence_item.is_checked();
                        processor.lock().config.presence = v;
                        presence_item.set_checked(v);
                    }
                }
            }
        }
        Event::UserEvent(UserEvent::TrayIconEvent(e)) => {
            if matches!(e, TrayIconEvent::DoubleClick { .. }) {
                // Double-click toggles bypass quickly.
                let prev = state.bypass.fetch_xor(true, Ordering::SeqCst);
                bypass_item.set_checked(!prev);
            }
        }
        Event::NewEvents(StartCause::Init) => {}
        Event::WindowEvent {
            event: WindowEvent::CloseRequested,
            ..
        } => el.exit(),
        _ => {}
    })?;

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
