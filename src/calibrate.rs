//! Interactive terminal calibration HUD: live voice probability, pitch vs the
//! enrolled range, and one-key `me` / `not-me` labeling without GUI deps.

use crate::audio::open_capture;
use crate::config::Config;
use crate::dsp::Processor;
use crate::profile::VoiceProfile;
use anyhow::{Context, Result};
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crossterm::{cursor, execute, terminal};
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

struct RawModeGuard;

impl RawModeGuard {
    fn enter() -> Result<Self> {
        terminal::enable_raw_mode().context("failed to enable terminal raw mode")?;
        Ok(Self)
    }
}

impl Drop for RawModeGuard {
    fn drop(&mut self) {
        let _ = terminal::disable_raw_mode();
        let _ = execute!(io::stdout(), cursor::Show);
    }
}

fn render(
    proc: &Processor,
    profile: &VoiceProfile,
    input: &str,
    sample_rate: u32,
    status: &str,
) -> Result<()> {
    let p = proc.last_voice_prob.clamp(0.0, 1.0);
    let width = 40usize;
    let filled = (p * width as f32).round() as usize;
    let bar: String = format!("{}{}", "#".repeat(filled), ".".repeat(width - filled));
    let (pmin, pmax) = profile.pitch_range();
    let pitch = proc.last_pitch;
    let in_range = pitch.map(|hz| hz >= pmin && hz <= pmax).unwrap_or(false);
    let pitch_str = match pitch {
        Some(hz) => format!("{:6.1} Hz {}", hz, if in_range { "[in range]" } else { "[out of range]" }),
        None => "  --   Hz [unvoiced]".to_string(),
    };

    let mut out = io::stdout();
    execute!(out, cursor::MoveTo(0, 0), terminal::Clear(terminal::ClearType::FromCursorDown))?;
    writeln!(out, "Microphone Utilities - Calibration HUD")?;
    writeln!(out, "Input: {} ({} Hz)", input, sample_rate)?;
    writeln!(out)?;
    writeln!(out, "Voice probability : [{}] {:.2}", bar, p)?;
    writeln!(out, "RMS               : {:.1} dBFS", proc.last_rms_dbfs)?;
    writeln!(out, "Detected pitch    : {}", pitch_str)?;
    writeln!(out, "Enrolled range    : {:.1} - {:.1} Hz", pmin, pmax)?;
    writeln!(out, "Output gain       : {:.2}x  (AGC={}, gain={:.1} dB)", proc.last_output_gain, proc.config.auto_level, proc.config.gain_db)?;
    writeln!(out, "Profile frames    : me={} not-me={}", profile.me_count, profile.not_me_count)?;
    writeln!(out)?;
    writeln!(out, "  [m] label last voiced frame as ME")?;
    writeln!(out, "  [n] label last voiced frame as NOT ME")?;
    writeln!(out, "  [s] save profile now")?;
    writeln!(out, "  [q] quit and save")?;
    writeln!(out)?;
    writeln!(out, "{}", status)?;
    out.flush()?;
    Ok(())
}

pub fn run_calibrate(input: Option<&str>, config: Config, profile: &mut VoiceProfile, profile_path: &Path) -> Result<()> {
    let _guard = RawModeGuard::enter()?;
    let (stream, captured, sample_rate, name) = open_capture(input, 48000 * 10)
        .context("failed to open input device for calibration")?;

    let mut proc = Processor::new(config, profile.clone());
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    let mut buf = vec![0.0f32; fft_len];
    let mut hop_out = vec![0.0f32; hop];
    let mut status = "Speak normally, then press m / n while you hear or see the target voice.".to_string();
    let mut last_render = std::time::Instant::now();

    loop {
        // Consume any captured frames.
        {
            let mut g = captured.lock();
            while g.len() >= fft_len {
                buf.copy_from_slice(&g[..fft_len]);
                proc.process_frame(&buf, sample_rate, &mut hop_out);
                g.drain(..hop);
            }
            if g.len() > 48000 * 10 {
                let excess = g.len() - 48000 * 10;
                g.drain(..excess);
            }
        }

        if event::poll(Duration::from_millis(0))? {
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('m') | KeyCode::Char('M') => {
                        if proc.mark_last_as_me() {
                            status = "Labeled last voiced frame as ME.".into();
                        } else {
                            status = "No voiced frame yet - speak into the mic first.".into();
                        }
                    }
                    KeyCode::Char('n') | KeyCode::Char('N') => {
                        if proc.mark_last_as_not_me() {
                            status = "Labeled last voiced frame as NOT ME.".into();
                        } else {
                            status = "No voiced frame yet - make some sound first.".into();
                        }
                    }
                    KeyCode::Char('s') | KeyCode::Char('S') => {
                        *profile = proc.profile.clone();
                        profile.save(profile_path)?;
                        status = format!("Saved profile to {}", profile_path.display());
                    }
                    KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => break,
                    KeyCode::Char('c') | KeyCode::Char('C')
                        if key.modifiers.contains(KeyModifiers::CONTROL) =>
                    {
                        break
                    }
                    _ => {}
                }
            }
        }

        if last_render.elapsed() >= Duration::from_millis(60) {
            render(&proc, &proc.profile, &name, sample_rate, &status)?;
            last_render = std::time::Instant::now();
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    drop(stream);
    *profile = proc.profile.clone();
    profile.save(profile_path)?;
    render(&proc, profile, &name, sample_rate, &format!("Saved profile to {}.", profile_path.display()))?;
    println!();
    Ok(())
}
