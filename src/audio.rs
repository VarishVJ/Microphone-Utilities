use crate::aec::Aec;
use crate::config::Config;
use crate::dsp::{soft_limit, Processor};
use crate::noise_profile;
use crate::profile::{read_wav_mono, write_wav_mono, VoiceProfile};
use crate::{AudioTelemetry, SharedState};
use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Enumerate input/output device names for the native app's device pickers.
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
pub fn device_names() -> Result<(Vec<String>, Vec<String>)> {
    let host = cpal::default_host();
    let mut inputs = Vec::new();
    for d in host.input_devices()? {
        if let Ok(name) = d.name() {
            if !name.trim().is_empty() {
                inputs.push(name);
            }
        }
    }
    let mut outputs = Vec::new();
    for d in host.output_devices()? {
        if let Ok(name) = d.name() {
            if !name.trim().is_empty() {
                outputs.push(name);
            }
        }
    }
    Ok((inputs, outputs))
}

pub fn list_devices() -> Result<()> {
    let host = cpal::default_host();
    println!("Input devices:");
    for (i, d) in host.input_devices()?.enumerate() {
        let name = d.name().unwrap_or_else(|_| "<unknown>".into());
        let def = host.default_input_device().and_then(|x| x.name().ok());
        let mark = if def.as_deref() == Some(name.as_str()) { " (default)" } else { "" };
        println!("  [{}] {}{}", i, name, mark);
    }
    println!();
    println!("Output devices:");
    for (i, d) in host.output_devices()?.enumerate() {
        let name = d.name().unwrap_or_else(|_| "<unknown>".into());
        let def = host.default_output_device().and_then(|x| x.name().ok());
        let mark = if def.as_deref() == Some(name.as_str()) { " (default)" } else { "" };
        println!("  [{}] {}{}", i, name, mark);
    }
    println!();
    println!("Tip: for apps to hear this as a mic, set --output to a virtual cable input (e.g. 'CABLE Input').");
    Ok(())
}

fn pick_input(host: &cpal::Host, needle: Option<&str>) -> Result<cpal::Device> {
    if let Some(needle) = needle {
        let needle_l = needle.to_lowercase();
        for d in host.input_devices()? {
            let name = d.name().unwrap_or_default();
            if name.to_lowercase().contains(&needle_l) {
                return Ok(d);
            }
        }
        return Err(anyhow!("no input device matching '{}'", needle));
    }
    host.default_input_device().ok_or_else(|| anyhow!("no default input device"))
}

fn pick_output(host: &cpal::Host, needle: Option<&str>) -> Result<cpal::Device> {
    if let Some(needle) = needle {
        let needle_l = needle.to_lowercase();
        for d in host.output_devices()? {
            let name = d.name().unwrap_or_default();
            if name.to_lowercase().contains(&needle_l) {
                return Ok(d);
            }
        }
        return Err(anyhow!("no output device matching '{}'", needle));
    }
    host.default_output_device().ok_or_else(|| anyhow!("no default output device"))
}

fn supported_config_for_input(device: &cpal::Device) -> Result<cpal::SupportedStreamConfig> {
    // Prefer f32 mono at a reasonable rate.
    let mut best: Option<cpal::SupportedStreamConfig> = None;
    for cfg in device.supported_input_configs()? {
        if cfg.channels() < 1 { continue; }
        let sr = pick_rate(&cfg);
        let score = config_score(sr.0, cfg.sample_format());
        let candidate = cfg.with_sample_rate(sr);
        match &best {
            None => best = Some(candidate),
            Some(b) => {
                let bscore = config_score(b.sample_rate().0, b.sample_format());
                if score > bscore { best = Some(candidate); }
            }
        }
    }
    best.ok_or_else(|| anyhow!("no supported input config"))
}

fn supported_config_for_output(device: &cpal::Device, want_rate: u32, want_channels: u16) -> Result<cpal::SupportedStreamConfig> {
    let mut best: Option<cpal::SupportedStreamConfig> = None;
    for cfg in device.supported_output_configs()? {
        if cfg.channels() < want_channels { continue; }
        let min = cfg.min_sample_rate().0;
        let max = cfg.max_sample_rate().0;
        let sr = if want_rate >= min && want_rate <= max { cpal::SampleRate(want_rate) } else { pick_rate(&cfg) };
        let candidate = cfg.with_sample_rate(sr);
        let score = config_score(candidate.sample_rate().0, candidate.sample_format())
            - (candidate.channels() as i32 - want_channels as i32).abs() * 10;
        match &best {
            None => best = Some(candidate),
            Some(b) => {
                let bscore = config_score(b.sample_rate().0, b.sample_format())
                    - (b.channels() as i32 - want_channels as i32).abs() * 10;
                if score > bscore { best = Some(candidate); }
            }
        }
    }
    best.ok_or_else(|| anyhow!("no supported output config"))
}

fn pick_rate(range: &cpal::SupportedStreamConfigRange) -> cpal::SampleRate {
    for pref in [48000u32, 44100, 32000, 24000, 16000] {
        if pref >= range.min_sample_rate().0 && pref <= range.max_sample_rate().0 {
            return cpal::SampleRate(pref);
        }
    }
    range.max_sample_rate()
}

fn config_score(rate: u32, fmt: cpal::SampleFormat) -> i32 {
    let rate_score = match rate {
        48000 => 100,
        44100 => 90,
        32000 => 70,
        24000 => 60,
        16000 => 50,
        _ => 10,
    };
    let fmt_score = match fmt {
        cpal::SampleFormat::F32 => 100,
        cpal::SampleFormat::F64 => 90,
        cpal::SampleFormat::I16 => 80,
        cpal::SampleFormat::I32 => 70,
        cpal::SampleFormat::U16 => 60,
        cpal::SampleFormat::U32 => 50,
        _ => 10,
    };
    rate_score + fmt_score
}

/// Mono capture accumulator. Keeps partial multi-channel frame state across
/// callbacks so a buffer that is not a multiple of `channels` never loses or
/// desynchronizes samples.
pub struct CaptureBuffer {
    pub samples: Vec<f32>,
    partial_sum: f32,
    partial_ch: usize,
    /// Preallocated frame bound; callbacks drop excess frames instead of
    /// growing the Vec on the real-time thread.
    max_samples: usize,
}

impl std::ops::Deref for CaptureBuffer {
    type Target = Vec<f32>;
    fn deref(&self) -> &Vec<f32> {
        &self.samples
    }
}

impl std::ops::DerefMut for CaptureBuffer {
    fn deref_mut(&mut self) -> &mut Vec<f32> {
        &mut self.samples
    }
}

/// Open a mono-capturing input stream whose samples accumulate in `captured`.
/// The caller owns the returned `Stream` and must keep it alive while reading.
pub fn open_capture(input: Option<&str>, capacity_frames: usize) -> Result<(cpal::Stream, Arc<Mutex<CaptureBuffer>>, u32, String)> {
    let host = cpal::default_host();
    let device = pick_input(&host, input)?;
    let name = device.name().unwrap_or_else(|_| "<unknown>".into());
    let sup = supported_config_for_input(&device)?;
    let cfg = sup.config();
    let sample_rate = cfg.sample_rate.0;
    let channels = cfg.channels as usize;
    // Callers size capture buffers for 48 kHz; scale for the actual device
    // rate so higher-rate devices never trigger a callback allocation.
    let max_samples = ((capacity_frames as u64)
        .saturating_mul(sample_rate as u64)
        / 48_000)
        .max(1) as usize;

    let captured = Arc::new(Mutex::new(CaptureBuffer {
        samples: Vec::with_capacity(max_samples),
        partial_sum: 0.0,
        partial_ch: 0,
        max_samples,
    }));
    let captured_cb = captured.clone();
    let err_fn = |e| eprintln!("[Microphone Utilities] input stream error: {}", e);

    let stream = match sup.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(
            &cfg,
            move |data: &[f32], _| push_capture(data.iter().copied(), channels, &captured_cb),
            err_fn,
            None,
        )?,
        cpal::SampleFormat::I16 => device.build_input_stream(
            &cfg,
            move |data: &[i16], _| {
                push_capture(data.iter().map(|&s| s as f32 / 32768.0), channels, &captured_cb)
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::U16 => device.build_input_stream(
            &cfg,
            move |data: &[u16], _| {
                push_capture(data.iter().map(|&s| s as f32 / 32768.0 - 1.0), channels, &captured_cb)
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::I32 => device.build_input_stream(
            &cfg,
            move |data: &[i32], _| {
                push_capture(data.iter().map(|&s| s as f32 / 2_147_483_648.0), channels, &captured_cb)
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::U32 => device.build_input_stream(
            &cfg,
            move |data: &[u32], _| {
                push_capture(data.iter().map(|&s| s as f32 / 2_147_483_648.0 - 1.0), channels, &captured_cb)
            },
            err_fn,
            None,
        )?,
        cpal::SampleFormat::F64 => device.build_input_stream(
            &cfg,
            move |data: &[f64], _| {
                push_capture(data.iter().map(|&s| s as f32), channels, &captured_cb)
            },
            err_fn,
            None,
        )?,
        fmt => return Err(anyhow!("unsupported sample format: {:?}", fmt)),
    };
    stream.play()?;
    Ok((stream, captured, sample_rate, name))
}

pub fn enroll(
    input: Option<&str>,
    cfg: &Config,
    profile: &mut VoiceProfile,
    seconds: u32,
    sample_out: Option<PathBuf>,
) -> Result<()> {
    // Guard against a 0-second or many-hour capture request.
    let seconds = seconds.clamp(1, 300);
    println!("Enrolling from default/best input device...");
    println!("Speak normally for {} seconds. Try different distances/angles so the profile is robust.", seconds);
    println!("Recording starts in 2 seconds...");
    std::thread::sleep(Duration::from_secs(2));
    println!("Recording...");

    let (stream, captured, sample_rate, name) = open_capture(input, 48000 * seconds as usize)?;
    println!("Capturing from: {} ({} Hz)", name, sample_rate);
    std::thread::sleep(Duration::from_secs(seconds as u64));
    drop(stream);

    let mono = captured.lock().samples.clone();
    if mono.is_empty() {
        return Err(anyhow!("no audio captured"));
    }
    println!("Captured {} samples ({:.1}s). Learning profile...", mono.len(), mono.len() as f32 / sample_rate as f32);

    if let Some(out) = sample_out {
        write_wav_mono(&out, sample_rate, &mono)?;
        println!("Saved sample to {}", out.display());
    }

    // Use the configured FFT geometry so enrolled features match live ones.
    let mut proc = Processor::new(cfg.clone(), profile.clone());
    let frame = proc.fft_len();
    let hop = proc.hop();
    let mut i = 0usize;
    let mut learned = 0u64;
    while i + frame <= mono.len() {
        let before = proc.profile.me_count;
        proc.learn_frame(&mono[i..i + frame], sample_rate, true);
        if proc.profile.me_count > before { learned += 1; }
        i += hop;
    }
    if learned == 0 {
        return Err(anyhow!(
            "no voiced frames were detected in the recording; check the microphone level and input device, then run enroll again (the existing profile was kept)"
        ));
    }
    *profile = proc.profile;
    println!("Learned {} voiced frames.", learned);
    if learned < 50 {
        println!("Warning: very few voiced frames detected. Try speaking louder/closer and re-run enroll.");
    }
    Ok(())
}

/// Mix interleaved input samples down to mono, locking the capture buffer once
/// per callback rather than once per frame. Partial channel groups carry over
/// to the next callback.
fn push_capture<I: Iterator<Item = f32>>(samples: I, channels: usize, out: &Arc<Mutex<CaptureBuffer>>) {
    let ch = channels.max(1);
    let mut g = out.lock();
    let max = g.max_samples;
    if ch == 1 {
        for s in samples {
            if g.samples.len() >= max {
                break;
            }
            g.samples.push(if s.is_finite() { s } else { 0.0 });
        }
        return;
    }
    if g.samples.len() >= max {
        return;
    }
    for s in samples {
        g.partial_sum += if s.is_finite() { s } else { 0.0 };
        g.partial_ch += 1;
        if g.partial_ch == ch {
            let avg = g.partial_sum / ch as f32;
            g.samples.push(avg);
            g.partial_sum = 0.0;
            g.partial_ch = 0;
            if g.samples.len() >= max {
                break;
            }
        }
    }
}

const SINC_TAPS: usize = 32;
const SINC_HALF: usize = SINC_TAPS / 2;

/// Band-limited windowed-sinc resampler with continuous phase across chunks.
/// Uses a Blackman window and a short input history so interpolation never
/// breaks at chunk boundaries (unlike per-chunk linear resampling).
pub struct Resampler {
    base_step: f64,      // nominal input_rate / output_rate
    step: f64,           // effective step incl. drift correction
    integ_corr: f64,     // integral term of the buffer-occupancy servo
    next_out_pos: f64,   // absolute input-sample coordinate of the next output
    cutoff: f64,         // normalized low-pass cutoff in cycles/input-sample (<= 0.5)
    history: Vec<f32>,   // input samples starting at absolute index `history_start`
    history_start: i64,
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        // Defensive: a zero rate would produce a zero/infinite step and an
        // infinite output loop.
        let step = input_rate.max(1) as f64 / output_rate.max(1) as f64;
        Self {
            base_step: step,
            step,
            next_out_pos: 0.0,
            integ_corr: 0.0,
            cutoff: 0.5 / step.max(1.0),
            history: Vec::with_capacity(4096),
            history_start: 0,
        }
    }

    /// PI servo on the output ring buffer occupancy.
    /// Real capture and playback devices have independent clocks (and virtual
    /// devices can be off by >1%), so without this the buffer slowly drains
    /// (underruns) or overflows (dropped frames). The integral term removes
    /// steady-state error so the jitter buffer stays at `target_frames`.
    pub fn set_drift_correction(&mut self, occupancy_frames: usize, target_frames: usize) {
        let target = target_frames.max(1) as f64;
        let err = ((occupancy_frames as f64 - target) / target).clamp(-2.0, 2.0);
        // Positive error (too full) => larger step => fewer output frames per input frame.
        self.integ_corr = (self.integ_corr + err * 0.002).clamp(-0.03, 0.03);
        let corr = (err * 0.015 + self.integ_corr).clamp(-0.03, 0.03);
        self.step = self.base_step * (1.0 + corr);
    }

    /// Flush the sinc look-ahead by feeding silence, so the last few input
    /// samples produce their outputs instead of being dropped at end-of-file.
    pub fn flush(&mut self, out: &mut Vec<f32>) {
        let pad = [0.0f32; SINC_TAPS];
        self.push(&pad, out);
    }

    /// Append resampled samples to `out` (does not clear `out`).
    /// Outputs are anchored to absolute input-sample coordinates, so the result
    /// is identical regardless of how the input is split into chunks.
    pub fn push(&mut self, chunk: &[f32], out: &mut Vec<f32>) {
        self.history
            .extend(chunk.iter().map(|&s| if s.is_finite() { s } else { 0.0 }));
        let total_in = self.history_start + self.history.len() as i64;
        while self.next_out_pos + SINC_HALF as f64 <= total_in as f64 {
            let base = self.next_out_pos.floor() as i64;
            let frac = self.next_out_pos - base as f64;
            let mut acc = 0.0f64;
            let mut wsum = 0.0f64;
            for k in -(SINC_HALF as i64)..(SINC_HALF as i64) {
                let abs = base + k;
                if abs < 0 { continue; }
                let w = self.kernel(k as f64 - frac);
                acc += self.history[(abs - self.history_start) as usize] as f64 * w;
                wsum += w;
            }
            out.push((acc / wsum.max(1e-9)) as f32);
            self.next_out_pos += self.step;
        }
        // Retain only history that future outputs may still reference.
        let keep_abs = (self.next_out_pos.floor() as i64) - SINC_HALF as i64;
        let drop = (keep_abs - self.history_start).max(0) as usize;
        if drop > 0 {
            self.history.drain(..drop);
            self.history_start += drop as i64;
        }
    }

    pub fn reset(&mut self) {
        self.history.clear();
        self.history_start = 0;
        self.next_out_pos = 0.0;
        self.integ_corr = 0.0;
        self.step = self.base_step;
    }

    fn kernel(&self, x: f64) -> f64 {
        let ax = x.abs();
        if ax >= SINC_HALF as f64 { return 0.0; }
        let a = 2.0 * self.cutoff;
        let u = a * x;
        let sinc = if u.abs() < 1e-9 {
            1.0
        } else {
            (std::f64::consts::PI * u).sin() / (std::f64::consts::PI * u)
        };
        let t = ax / SINC_HALF as f64;
        let win = 0.42
            + 0.5 * (std::f64::consts::PI * t).cos()
            + 0.08 * (2.0 * std::f64::consts::PI * t).cos();
        a * sinc * win
    }
}

/// Sub-millisecond interaural time difference + complementary level difference
/// for a "talking directly to you" stereo image from a mono source.
/// L + R stays close to 2*s, preserving mono compatibility.
///
/// Uses a fixed circular delay line (no allocation on the audio thread) and
/// linear fractional-delay interpolation. The ITD can be updated live when the
/// configuration hot-reloads.
pub struct SpatialWidener {
    buffer: Vec<f32>,
    write_pos: usize,
    sample_rate: u32,
    delay_samples: f32,
}

impl SpatialWidener {
    const MAX_DELAY_SAMPLES: usize = 64;

    pub fn new(sample_rate: u32, itd_us: f32) -> Self {
        let mut s = Self {
            buffer: vec![0.0f32; Self::MAX_DELAY_SAMPLES],
            write_pos: 0,
            sample_rate,
            delay_samples: 0.0,
        };
        s.set_itd_us(itd_us);
        s
    }

    /// Update the fractional delay without reallocating (safe from callbacks).
    pub fn set_itd_us(&mut self, itd_us: f32) {
        let max_delay = (Self::MAX_DELAY_SAMPLES - 3) as f32;
        let itd_us = if itd_us.is_finite() {
            itd_us.clamp(0.0, 60.0)
        } else {
            0.0
        };
        let samples = itd_us * self.sample_rate as f32 / 1_000_000.0;
        self.delay_samples = samples.clamp(0.0, max_delay);
    }

    pub fn process(&mut self, s: f32, width: f32, ceiling: f32, out_l: &mut f32, out_r: &mut f32) {
        let s = if s.is_finite() { s } else { 0.0 };
        let len = self.buffer.len();
        self.buffer[self.write_pos] = s;
        let d = self.delay_samples;
        let i0 = d.floor() as usize;
        let frac = d - i0 as f32;
        let newer = self.buffer[(self.write_pos + len - (i0 % len)) % len];
        let older = self.buffer[(self.write_pos + len - ((i0 + 1) % len)) % len];
        let delayed = newer + (older - newer) * frac;
        self.write_pos = (self.write_pos + 1) % len;
        // With zero width (bypass, presence off, or unvoiced) emit raw
        // dual-mono with no ITD delay so bypass is truly transparent.
        if !(width > 0.0) {
            *out_l = s;
            *out_r = s;
            return;
        }
        let w = (width * 0.18).clamp(0.0, 0.25);
        // Presence gain runs after the DSP limiter, so soft-limit each channel
        // to the configured ceiling instead of hard-clipping at digital full scale.
        *out_l = soft_limit(s * (1.0 + w), ceiling);
        *out_r = soft_limit(delayed * (1.0 - w), ceiling);
    }

    pub fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.write_pos = 0;
    }
}

/// Summary returned by batch directory processing.
#[derive(Debug, Default)]
pub struct BatchSummary {
    pub total: usize,
    pub succeeded: usize,
    pub failed: Vec<(PathBuf, String)>,
    /// Input -> output pairs for every successfully processed file.
    pub processed: Vec<(PathBuf, PathBuf)>,
}

/// Options for batch directory processing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BatchOptions {
    /// Walk sub-folders (output files keep their relative folder structure).
    pub recursive: bool,
    /// Suppress per-file progress lines on stdout (used with `--csv` so output
    /// is machine-readable).
    pub quiet: bool,
}

impl BatchSummary {
    /// CSV report with one row per attempted file: `input,output,status,error`.
    /// Output paths are empty for failed files; errors are empty for successes.
    pub fn to_csv(&self) -> String {
        fn esc(s: &str) -> String {
            if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        }
        let mut out = String::from("input,output,status,error\n");
        for (input, output) in &self.processed {
            out.push_str(&format!(
                "{},{},ok,\n",
                esc(&input.to_string_lossy()),
                esc(&output.to_string_lossy())
            ));
        }
        for (input, err) in &self.failed {
            // Replace newlines in the error so each record stays on one line.
            let flat = err.replace(['\r', '\n'], " ");
            out.push_str(&format!(
                "{},,failed,{}\n",
                esc(&input.to_string_lossy()),
                esc(&flat)
            ));
        }
        out
    }
}

/// Pick a non-overwriting output path inside `out_dir` for `input_file`.
/// If the plain filename already exists (including when input and output are the
/// same directory), use `<stem>.processed.wav`, `<stem>.processed.2.wav`, ...
pub fn unique_batch_output_path(out_dir: &Path, input_file: &Path) -> PathBuf {
    let file_name = input_file
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_else(|| std::ffi::OsString::from("output.wav"));
    let plain = out_dir.join(&file_name);
    if !plain.exists() {
        return plain;
    }
    let stem = input_file
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let ext = input_file
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("wav");
    let first = out_dir.join(format!("{}.processed.{}", stem, ext));
    if !first.exists() {
        return first;
    }
    let mut n = 2usize;
    loop {
        let candidate = out_dir.join(format!("{}.processed.{}.{}", stem, n, ext));
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Collect `.wav` files under `dir`, optionally recursing into sub-folders.
/// Files inside `skip_dir` (the output folder) are never collected, so
/// recursive batches cannot reprocess their own output.
fn collect_wav_files(dir: &Path, recursive: bool, skip_dir: Option<&Path>) -> Result<Vec<PathBuf>> {
    let skip_canon = skip_dir.and_then(|p| std::fs::canonicalize(p).ok());
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        if let Some(skip) = &skip_canon {
            if std::fs::canonicalize(&current).ok().as_ref() == Some(skip) {
                continue;
            }
        }
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&current)?
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .collect();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                if recursive {
                    stack.push(path);
                }
            } else if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("wav"))
                    .unwrap_or(false)
            {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Batch-process every top-level `.wav` file in `in_dir` into `out_dir`.
/// Individual failures are collected so the rest of the batch still completes.
pub fn process_wav_directory(
    in_dir: &Path,
    out_dir: &Path,
    profile: &VoiceProfile,
    config: Config,
) -> Result<BatchSummary> {
    process_wav_directory_with(in_dir, out_dir, profile, config, BatchOptions::default())
}

/// Batch-process `.wav` files with options. In recursive mode the relative
/// folder layout is mirrored under `out_dir`, and the output folder itself is
/// skipped when it lives inside the input folder.
pub fn process_wav_directory_with(
    in_dir: &Path,
    out_dir: &Path,
    profile: &VoiceProfile,
    config: Config,
    options: BatchOptions,
) -> Result<BatchSummary> {
    if !in_dir.is_dir() {
        return Err(anyhow!("input is not a directory: {}", in_dir.display()));
    }
    if out_dir.exists() && !out_dir.is_dir() {
        return Err(anyhow!(
            "batch output must be a directory when input is a directory: {}",
            out_dir.display()
        ));
    }
    std::fs::create_dir_all(out_dir)?;
    let files = collect_wav_files(in_dir, options.recursive, Some(out_dir))?;
    if files.is_empty() {
        return Err(anyhow!("no .wav files found in {}", in_dir.display()));
    }
    let total = files.len();
    let mut summary = BatchSummary {
        total,
        ..BatchSummary::default()
    };
    for (idx, file) in files.iter().enumerate() {
        // In recursive mode mirror sub-folders under out_dir; top-level files
        // behave exactly like non-recursive mode.
        let target_dir = if options.recursive {
            match file.parent().and_then(|p| p.strip_prefix(in_dir).ok()) {
                Some(rel) if !rel.as_os_str().is_empty() => out_dir.join(rel),
                _ => out_dir.to_path_buf(),
            }
        } else {
            out_dir.to_path_buf()
        };
        if let Err(e) = std::fs::create_dir_all(&target_dir) {
            summary.failed.push((file.clone(), format!("{:#}", e)));
            continue;
        }
        let target = unique_batch_output_path(&target_dir, file);
        if !options.quiet {
            println!("[{}/{}] {}", idx + 1, total, file.file_name().unwrap_or_default().to_string_lossy());
        }
        match process_wav_with_options(file, &target, profile, config.clone(), options.quiet) {
            Ok(()) => {
                summary.succeeded += 1;
                summary.processed.push((file.clone(), target));
            }
            Err(e) => {
                eprintln!("[Microphone Utilities] batch failed for {}: {:#}", file.display(), e);
                summary.failed.push((file.clone(), format!("{:#}", e)));
            }
        }
    }
    Ok(summary)
}

/// Offline WAV -> WAV processing using the exact same DSP pipeline as live audio.
pub fn process_wav(
    in_path: &PathBuf,
    out_path: &PathBuf,
    profile: &VoiceProfile,
    config: Config,
) -> Result<()> {
    process_wav_with_options(in_path, out_path, profile, config, false)
}

/// Like [`process_wav`], with an option to suppress the progress line (used
/// by `process --csv` so stdout stays valid CSV).
pub fn process_wav_with_options(
    in_path: &PathBuf,
    out_path: &PathBuf,
    profile: &VoiceProfile,
    config: Config,
    quiet: bool,
) -> Result<()> {
    let (mono, in_rate) = read_wav_mono(in_path)?;
    const WORK_RATE: u32 = 48000;
    let mut proc = Processor::new(config, profile.clone());
    let fft_len = proc.fft_len();
    let hop = proc.hop();

    // Resample to the 48 kHz working rate, padding with silence so the resampler's
    // lookahead flushes the final samples instead of truncating the tail.
    let mut to_work = Resampler::new(in_rate, WORK_RATE);
    let expected_work =
        ((mono.len() as f64) * (WORK_RATE as f64) / (in_rate as f64)).round() as usize;
    let mut work = Vec::with_capacity(expected_work + SINC_TAPS);
    to_work.push(&mono, &mut work);
    to_work.flush(&mut work);
    work.truncate(expected_work);
    // Check length at the 48 kHz working rate (what the FFT frames use).
    if work.len() < fft_len {
        return Err(anyhow!(
            "input WAV is too short ({} samples at {} Hz -> {} samples at {} Hz; need at least {})",
            mono.len(),
            in_rate,
            work.len(),
            WORK_RATE,
            fft_len
        ));
    }

    let mut input = vec![0.0f32; fft_len];
    let mut out_hop = vec![0.0f32; hop];

    // Pre-roll with `fft_len - hop` zeros so the overlap-add pipeline is warmed
    // up before the first real sample. Without this the first `fft_len - hop`
    // output samples fade in from silence (768 samples at the default 1024/256).
    // The warm-up samples are dropped again, and the last partial frame is
    // zero-padded so the whole input tail is processed.
    let warmup = fft_len.saturating_sub(hop);
    let mut padded = Vec::with_capacity(warmup + work.len());
    padded.resize(warmup, 0.0f32);
    padded.extend_from_slice(&work);
    let mut processed: Vec<f32> = Vec::with_capacity(padded.len() + hop);
    let mut i = 0usize;
    while i < padded.len() {
        let n = (padded.len() - i).min(fft_len);
        input[..n].copy_from_slice(&padded[i..i + n]);
        input[n..].fill(0.0);
        if i < warmup {
            // Zero-padded boundary frame: warm the overlap-add only, without
            // letting the artificial silence skew noise-floor learning.
            proc.process_frame_preroll(&input, WORK_RATE, &mut out_hop);
        } else {
            proc.process_frame(&input, WORK_RATE, &mut out_hop);
        }
        processed.extend_from_slice(&out_hop);
        i += hop;
    }
    processed.drain(0..warmup.min(processed.len()));
    processed.truncate(work.len());

    let mut back = Resampler::new(WORK_RATE, in_rate);
    let mut output = Vec::with_capacity(mono.len() + SINC_TAPS);
    back.push(&processed, &mut output);
    back.flush(&mut output);
    output.truncate(mono.len());
    write_wav_mono(out_path, in_rate, &output)?;

    if !quiet {
        println!(
            "Processed {} -> {} ({} Hz, {} frames, avg {:.1} us/frame, last voice_prob={:.2})",
            in_path.display(), out_path.display(), in_rate,
            proc.frames_processed, proc.avg_processing_us, proc.last_voice_prob
        );
    }
    Ok(())
}

/// Ring buffer plus latency/underrun accounting shared between the audio callbacks.
struct AudioRing {
    samples: VecDeque<f32>,
    stamps: VecDeque<(u64, Instant)>,
    channels: usize,
    max_frames: usize,
    frames_written: u64,
    frames_read: u64,
    frames_dropped: u64,
    underruns: u64,
    underrun_run: usize,
}

impl AudioRing {
    fn new(channels: usize, sample_rate: u32) -> Self {
        // 2 s ceiling at the output device's actual sample rate.
        let max_frames = (sample_rate as usize).saturating_mul(2).max(4800);
        Self {
            samples: VecDeque::with_capacity(max_frames * channels),
            stamps: VecDeque::with_capacity(256),
            channels: channels.max(1),
            max_frames,
            frames_written: 0,
            frames_read: 0,
            frames_dropped: 0,
            underruns: 0,
            underrun_run: 0,
        }
    }

    /// Record frames already pushed into `samples`: timestamp for latency
    /// accounting, enforce the ring ceiling, and publish telemetry.
    fn finish_write(&mut self, frames: usize, telemetry: &AudioTelemetry) {
        // Pop before pushing so the preallocated timestamp deque never reallocates
        // on the real-time input thread. The stamp marks the batch *end* so it
        // stays until all frames from the batch are consumed or dropped.
        if self.stamps.len() >= 256 {
            self.stamps.pop_front();
        }
        let end = self.frames_written + frames as u64;
        self.stamps.push_back((end, Instant::now()));
        self.frames_written = end;
        telemetry.produced_frames.fetch_add(frames as u64, Ordering::Relaxed);
        let max_samples = self.max_frames * self.channels;
        while self.samples.len() > max_samples {
            for _ in 0..self.channels { self.samples.pop_front(); }
            self.frames_dropped += 1;
        }
        let used = self.samples.len() / self.channels;
        telemetry.buffered_frames.store(used, Ordering::Relaxed);
        telemetry.peak_buffered_frames.fetch_max(used, Ordering::Relaxed);
        telemetry.max_buffered_frames.store(self.max_frames, Ordering::Relaxed);
    }

    fn take(&mut self) -> f32 {
        match self.samples.pop_front() {
            Some(v) => {
                self.underrun_run = 0;
                v
            }
            None => {
                // Count missing output frames (not per-channel samples): a
                // stereo underrun of N frames is N underruns, not 2N.
                if self.underrun_run % self.channels == 0 {
                    self.underruns += 1;
                }
                self.underrun_run += 1;
                0.0
            }
        }
    }

    fn after_read(&mut self, frames: usize, telemetry: &AudioTelemetry) {
        self.frames_read += frames as u64;
        let oldest_unread = self.frames_read + self.frames_dropped;
        while let Some(&(end_idx, _)) = self.stamps.front() {
            if end_idx <= oldest_unread { self.stamps.pop_front(); } else { break; }
        }
        let latency_us = self.stamps.front()
            .map(|&(_, ts)| ts.elapsed().as_micros().min(u32::MAX as u128) as u32)
            .unwrap_or(0);
        telemetry.underruns.store(self.underruns, Ordering::Relaxed);
        telemetry.latency_us.store(latency_us, Ordering::Relaxed);
        telemetry.buffered_frames.store(self.samples.len() / self.channels, Ordering::Relaxed);
    }
}

/// All per-stream scratch state for the input callback; allocated once before streaming.
struct InputChain {
    in_accum: Vec<f32>,
    /// Pre-AEC mono samples kept in step with `in_accum`, so debug capture's
    /// `*-raw.wav` really is the raw microphone signal.
    raw_accum: Vec<f32>,
    frame_buf: Vec<f32>,
    hop_out: Vec<f32>,
    scratch: Vec<f32>,
    resampler: Resampler,
    spatial: SpatialWidener,
    target_frames: usize,
    partial_sum: f32,
    partial_ch: usize,
    was_bypass: bool,
    /// Optional acoustic echo canceller with a preallocated far-end pull buffer.
    aec: Option<Aec>,
    ref_buf: Vec<f32>,
    ref_pos: usize,
}

/// Handle to a running listening test (processed microphone -> default playback
/// device). Dropping or calling [`Self::stop`] ends the test and closes the
/// audio streams.
pub struct MonitorHandle {
    state: Arc<SharedState>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl MonitorHandle {
    /// Take the latest audio stream failure reported by the listening test, if
    /// any. The GUI turns this into an error banner.
    pub fn take_error(&self) -> Option<String> {
        self.state.monitor_error.lock().take()
    }

    /// True once the listening-test audio thread has ended.
    pub fn is_finished(&mut self) -> bool {
        self.join
            .as_ref()
            .map(|join| join.is_finished())
            .unwrap_or(true)
    }

    /// Stop the listening test and wait for its audio thread to close the
    /// streams. Safe to call more than once.
    pub fn stop(&mut self) {
        self.state.running.store(false, Ordering::SeqCst);
        self.state.audio_restart.store(true, Ordering::SeqCst);
        self.state.loopback_stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        // The loopback thread observes loopback_stop and exits on its own; do
        // not join here so a slow WASAPI read cannot block the UI thread.
    }
}

impl Drop for MonitorHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start a listening test using the same capture -> DSP -> output path as the
/// live processor, but routed to the default playback device instead of the
/// configured virtual-cable output. This lets the user hear the processed
/// microphone while tuning isolation and other settings.
#[cfg_attr(not(all(windows, feature = "gui")), allow(dead_code))]
pub fn start_monitor(
    profile_path: PathBuf,
    mut cfg: Config,
    profile: VoiceProfile,
) -> Result<MonitorHandle> {
    cfg.output = None;
    cfg.sanitize();
    // Check the hardware before spawning so an unavailable device reaches the
    // UI as a normal error instead of starting a silent retry loop.
    {
        let host = cpal::default_host();
        pick_input(&host, cfg.input.as_deref())?;
        pick_output(&host, None)?;
    }
    let want_loopback = cfg.aec_enabled || cfg.loopback_reference;
    let processor = Arc::new(Mutex::new(Processor::new(cfg, profile)));
    let state = SharedState::new(profile_path.clone());
    // AEC and loopback learning need the system-audio reference, just like the
    // normal processor. On non-Windows spawn_loopback is a no-op.
    if want_loopback && !state.loopback_started.swap(true, Ordering::SeqCst) {
        if crate::loopback::spawn_loopback(
            state.far_end.clone(),
            state.far_history.clone(),
            state.input_rate.clone(),
            state.loopback_stop.clone(),
        )
        .is_none()
        {
            state.loopback_started.store(false, Ordering::SeqCst);
        }
    }
    let thread_state = state.clone();
    let join = std::thread::Builder::new()
        .name("mu-monitor-audio".into())
        .spawn(move || {
            if let Err(e) = run_live(false, profile_path, processor, thread_state.clone()) {
                eprintln!("[Microphone Utilities] listening test audio error: {:#}", e);
                *thread_state.monitor_error.lock() = Some(format!("{:#}", e));
                thread_state.running.store(false, Ordering::SeqCst);
            } else if thread_state.running.load(Ordering::SeqCst) {
                // The supervisor returned while still marked running; report
                // the stale failure text if a stream never opened.
                if thread_state.monitor_error.lock().is_none() {
                    *thread_state.monitor_error.lock() =
                        Some("the audio stream stopped unexpectedly".to_string());
                }
            }
        })
        .map_err(|e| anyhow!("failed to start listening test thread: {e}"))?;
    Ok(MonitorHandle {
        state,
        join: Some(join),
    })
}

/// Run the live input->process->output loop. Supervises the stream lifecycle so
/// stream errors / unplugged devices trigger a reopen with backoff, and queued
/// live config changes (FFT/hop geometry or input/output device switch) are
/// applied by reopening the streams without restarting the whole process.
/// Per-input-device adaptive noise-floor snapshots are loaded on start/switch
/// and saved when leaving a device.
pub fn run_live(
    stats: bool,
    profile_path: PathBuf,
    processor: Arc<Mutex<Processor>>,
    state: Arc<SharedState>,
) -> Result<()> {
    let mut active_key: Option<String> = None;
    let mut backoff = Duration::from_millis(250);
    let mut ever_started = false;
    while state.running.load(Ordering::SeqCst) {
        // Clear any stale restart request before (re)opening streams.
        state.audio_restart.store(false, Ordering::SeqCst);
        let pending = state.pending_config.lock().take();
        let cfg = match pending {
            Some(new_cfg) => {
                let new_key = noise_profile::device_key(new_cfg.input.as_deref());
                let switching = active_key.as_deref() != Some(new_key.as_str());
                // Load the destination device snapshot before locking the DSP
                // processor (never hold the DSP lock across disk I/O).
                let new_entry = if switching {
                    noise_profile::load_device_entry(&profile_path, &new_key)
                } else {
                    None
                };
                let old_saved = {
                    let mut p = processor.lock();
                    let old_key = active_key.clone();
                    let export = if switching {
                        Some(p.export_noise_state())
                    } else {
                        None
                    };
                    p.reconfigure(new_cfg.clone());
                    if switching {
                        // Swap the noise floor in the same critical section so
                        // the control loop's periodic save never pairs the old
                        // device's bands with the new device's config key.
                        match &new_entry {
                            Some(entry) => {
                                p.import_noise_state(&entry.bands, entry.noise_ema_dbfs)
                            }
                            None => p.reset_noise_floor(),
                        }
                    }
                    old_key.zip(export)
                };
                if let Some((old_key, (bands, ema))) = old_saved {
                    if let Err(e) = noise_profile::save_device_entry(
                        &profile_path,
                        &old_key,
                        &bands,
                        ema,
                        crate::features::now_unix(),
                    ) {
                        eprintln!(
                            "[Microphone Utilities] failed to save adaptive noise profile for '{}': {:#}",
                            old_key, e
                        );
                    }
                }
                if switching {
                    eprintln!(
                        "[Microphone Utilities] adaptive noise profile for input '{}' ({})",
                        new_key,
                        if new_entry.is_some() { "restored" } else { "fresh" }
                    );
                }
                active_key = Some(new_key);
                new_cfg
            }
            None => processor.lock().config.clone(),
        };
        // Initial start: restore a persisted snapshot for the configured input
        // selector if one exists.
        if active_key.is_none() {
            let key = noise_profile::device_key(cfg.input.as_deref());
            let entry = noise_profile::load_device_entry(&profile_path, &key);
            {
                let mut p = processor.lock();
                match &entry {
                    Some(entry) => p.import_noise_state(&entry.bands, entry.noise_ema_dbfs),
                    None => p.reset_noise_floor(),
                }
            }
            if entry.is_some() {
                eprintln!(
                    "[Microphone Utilities] restored adaptive noise profile for input '{}'",
                    key
                );
            }
            active_key = Some(key);
        }

        // Start from clean stream/OLA/smoothing/limiter state for the new
        // stream while preserving the (possibly just imported) noise floor.
        processor.lock().reset_stream_state();
        let started = Instant::now();
        match run_live_once(stats, &cfg, &processor, &state) {
            Ok(()) => {
                backoff = Duration::from_millis(250);
                ever_started = true;
                // A stream opened and then closed/reopened cleanly; clear any
                // earlier start error so the UI does not report a stale one.
                *state.monitor_error.lock() = None;
                // If a stream failed immediately, avoid a tight reopen loop.
                if state.running.load(Ordering::SeqCst)
                    && started.elapsed() < Duration::from_millis(100)
                {
                    sleep_interruptible(&state, Duration::from_millis(100));
                }
            }
            Err(e) => {
                if !state.running.load(Ordering::SeqCst) {
                    break;
                }
                // Report failures to start right away. A stream that already
                // ran only reports after repeated failures (backoff >= 2 s), so
                // a single transient reopen does not end the listening test.
                if !ever_started || backoff >= Duration::from_secs(2) {
                    *state.monitor_error.lock() = Some(format!(
                        "audio stream unavailable: {:#}",
                        e
                    ));
                }
                eprintln!(
                    "[Microphone Utilities] audio stream unavailable: {:#}; retrying in {} ms",
                    e,
                    backoff.as_millis()
                );
                sleep_interruptible(&state, backoff);
                backoff = (backoff * 2).min(Duration::from_secs(5));
            }
        }
    }
    Ok(())
}

/// True when a stream has gone `elapsed` without any callback progress.
fn stream_stalled(elapsed: Duration, limit: Duration) -> bool {
    elapsed >= limit
}

/// Sleep up to `dur`, waking early on shutdown or a pending audio restart.
fn sleep_interruptible(state: &SharedState, dur: Duration) {
    let deadline = Instant::now() + dur;
    while Instant::now() < deadline {
        if !state.running.load(Ordering::SeqCst) || state.audio_restart.load(Ordering::SeqCst) {
            break;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        std::thread::sleep(remaining.min(Duration::from_millis(25)));
    }
}

/// Open one capture/output stream pair and run until shutdown or a restart is
/// requested (`state.audio_restart`). Streams are dropped before returning so
/// the caller can safely reconfigure the processor geometry.
fn run_live_once(
    stats: bool,
    cfg: &Config,
    processor: &Arc<Mutex<Processor>>,
    state: &Arc<SharedState>,
) -> Result<()> {
    let host = cpal::default_host();
    let in_dev = pick_input(&host, cfg.input.as_deref())?;
    let in_name = in_dev.name().unwrap_or_else(|_| "<unknown>".into());
    let in_sup = supported_config_for_input(&in_dev)?;
    let in_cfg = in_sup.config();
    let in_rate = in_cfg.sample_rate.0;
    let in_channels = in_cfg.channels as usize;

    // Output: prefer stereo for presence effect; match sample rate.
    let out_dev = pick_output(&host, cfg.output.as_deref())?;
    let out_name = out_dev.name().unwrap_or_else(|_| "<unknown>".into());
    let want_out_channels: u16 = 2;
    // Prefer stereo for the presence effect, but fall back to mono devices
    // instead of failing to start on mono-only outputs.
    let out_sup = supported_config_for_output(&out_dev, in_rate, want_out_channels)
        .or_else(|_| supported_config_for_output(&out_dev, in_rate, 1))?;
    let out_cfg = out_sup.config();
    let out_rate = out_cfg.sample_rate.0;
    let out_channels = out_cfg.channels as usize;

    eprintln!("[Microphone Utilities] input : {} ({} Hz, {} ch, {:?})", in_name, in_rate, in_channels, in_sup.sample_format());
    eprintln!("[Microphone Utilities] output: {} ({} Hz, {} ch, {:?})", out_name, out_rate, out_channels, out_sup.sample_format());
    if out_rate != in_rate {
        eprintln!("[Microphone Utilities] NOTE: input/output sample rates differ ({} vs {}). Windowed-sinc resampling will be used.", in_rate, out_rate);
    }
    if out_channels < 2 {
        eprintln!("[Microphone Utilities] NOTE: output device has only one channel; stereo presence widening is disabled.");
    }
    eprintln!("[Microphone Utilities] Tip: set --output to a virtual cable (e.g. 'CABLE Input' / VB-CABLE) and select that cable as your mic in apps.");
    state.input_rate.store(in_rate, Ordering::Relaxed);
    crate::diagnostics::set_recorder_sample_rate(in_rate);
    if cfg.aec_enabled {
        eprintln!(
            "[Microphone Utilities] echo cancellation enabled ({} taps, NLMS){}",
            cfg.aec_taps,
            if cfg.loopback_reference || cfg!(windows) { "" } else { " (reference stream unavailable on this platform)" }
        );
    }

    // Reset per-stream telemetry counters (counters for this stream pair).
    {
        let t = &state.telemetry;
        t.underruns.store(0, Ordering::Relaxed);
        t.latency_us.store(0, Ordering::Relaxed);
        t.buffered_frames.store(0, Ordering::Relaxed);
        t.max_buffered_frames.store(0, Ordering::Relaxed);
        t.peak_buffered_frames.store(0, Ordering::Relaxed);
    }
    let ring = Arc::new(Mutex::new(AudioRing::new(out_channels, out_rate)));
    let ring_in = ring.clone();
    let ring_out = ring.clone();

    let fft_len = processor.lock().fft_len();
    let hop = processor.lock().hop();
    // Jitter buffer target: ~50 ms of output audio (absorb callback phase
    // mismatch; adaptive drift correction keeps occupancy near this level).
    let target_frames = (out_rate as usize / 20).max(512);
    // Size the resampled scratch for upsampling plus the ±3% drift servo margin
    // so the audio callback never reallocates.
    let scratch_cap = ((hop as f64) * (out_rate as f64 * 1.05 / in_rate as f64)).ceil() as usize
        + SINC_TAPS * 2
        + 16;
    let mut chain = InputChain {
        in_accum: Vec::with_capacity(fft_len + 1),
        raw_accum: Vec::with_capacity(fft_len + 1),
        frame_buf: vec![0.0; fft_len],
        hop_out: vec![0.0; hop],
        scratch: Vec::with_capacity(scratch_cap),
        resampler: Resampler::new(in_rate, out_rate),
        spatial: SpatialWidener::new(out_rate, cfg.spatial_itd_us),
        target_frames,
        partial_sum: 0.0,
        partial_ch: 0,
        was_bypass: false,
        aec: if cfg.aec_enabled {
            Some(Aec::new(cfg.aec_taps, 0.2))
        } else {
            None
        },
        ref_buf: vec![0.0; 4096],
        ref_pos: 4096,
    };

    let proc = processor.clone();
    let st_in = state.clone();
    let make_err_fn = || {
        let st = state.clone();
        move |e: cpal::StreamError| {
            eprintln!(
                "[Microphone Utilities] stream error: {}; restarting audio stream",
                e
            );
            // Ask the audio supervisor to tear down and reopen the streams
            // (e.g. after a device unplug/replug or endpoint format change).
            st.audio_restart.store(true, Ordering::SeqCst);
        }
    };

    // Input stream: capture -> mono -> process -> resample -> stereo -> ring.
    // Each arm streams samples directly into `handle_input` with no conversion
    // buffer allocation on the real-time thread.
    let err_in = make_err_fn();
    let in_stream = match in_sup.sample_format() {
        cpal::SampleFormat::F32 => in_dev.build_input_stream(&in_cfg, move |data: &[f32], _| {
            handle_input(data.iter().copied(), in_channels, fft_len, hop, &proc, &st_in, in_rate, out_channels, &ring_in, &mut chain);
        }, err_in, None)?,
        cpal::SampleFormat::I16 => in_dev.build_input_stream(&in_cfg, move |data: &[i16], _| {
            handle_input(data.iter().map(|&s| s as f32 / 32768.0), in_channels, fft_len, hop, &proc, &st_in, in_rate, out_channels, &ring_in, &mut chain);
        }, err_in, None)?,
        cpal::SampleFormat::U16 => in_dev.build_input_stream(&in_cfg, move |data: &[u16], _| {
            handle_input(data.iter().map(|&s| s as f32 / 32768.0 - 1.0), in_channels, fft_len, hop, &proc, &st_in, in_rate, out_channels, &ring_in, &mut chain);
        }, err_in, None)?,
        cpal::SampleFormat::I32 => in_dev.build_input_stream(&in_cfg, move |data: &[i32], _| {
            handle_input(data.iter().map(|&s| s as f32 / 2_147_483_648.0), in_channels, fft_len, hop, &proc, &st_in, in_rate, out_channels, &ring_in, &mut chain);
        }, err_in, None)?,
        cpal::SampleFormat::U32 => in_dev.build_input_stream(&in_cfg, move |data: &[u32], _| {
            handle_input(data.iter().map(|&s| s as f32 / 2_147_483_648.0 - 1.0), in_channels, fft_len, hop, &proc, &st_in, in_rate, out_channels, &ring_in, &mut chain);
        }, err_in, None)?,
        cpal::SampleFormat::F64 => in_dev.build_input_stream(&in_cfg, move |data: &[f64], _| {
            handle_input(data.iter().map(|&s| s as f32), in_channels, fft_len, hop, &proc, &st_in, in_rate, out_channels, &ring_in, &mut chain);
        }, err_in, None)?,
        fmt => return Err(anyhow!("unsupported input sample format: {:?}", fmt)),
    };

    // Output stream: pop from ring buffer
    let err_out = make_err_fn();
    let tel_out = state.telemetry.clone();
    let out_stream = match out_sup.sample_format() {
        cpal::SampleFormat::F32 => out_dev.build_output_stream(&out_cfg, move |data: &mut [f32], _| {
            let mut g = ring_out.lock();
            for s in data.iter_mut() { *s = g.take(); }
            let frames = data.len() / g.channels;
            tel_out.out_frames.fetch_add(frames as u64, Ordering::Relaxed);
            g.after_read(frames, &tel_out);
        }, err_out, None)?,
        cpal::SampleFormat::I16 => out_dev.build_output_stream(&out_cfg, move |data: &mut [i16], _| {
            let mut g = ring_out.lock();
            for s in data.iter_mut() {
                *s = (g.take().clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            }
            let frames = data.len() / g.channels;
            tel_out.out_frames.fetch_add(frames as u64, Ordering::Relaxed);
            g.after_read(frames, &tel_out);
        }, err_out, None)?,
        cpal::SampleFormat::U16 => out_dev.build_output_stream(&out_cfg, move |data: &mut [u16], _| {
            let mut g = ring_out.lock();
            for s in data.iter_mut() {
                *s = (((g.take().clamp(-1.0, 1.0) * 0.5) + 0.5) * u16::MAX as f32).round() as u16;
            }
            let frames = data.len() / g.channels;
            tel_out.out_frames.fetch_add(frames as u64, Ordering::Relaxed);
            g.after_read(frames, &tel_out);
        }, err_out, None)?,
        cpal::SampleFormat::I32 => out_dev.build_output_stream(&out_cfg, move |data: &mut [i32], _| {
            let mut g = ring_out.lock();
            for s in data.iter_mut() {
                *s = (g.take().clamp(-1.0, 1.0) * 2_147_483_647.0).round() as i32;
            }
            let frames = data.len() / g.channels;
            tel_out.out_frames.fetch_add(frames as u64, Ordering::Relaxed);
            g.after_read(frames, &tel_out);
        }, err_out, None)?,
        cpal::SampleFormat::U32 => out_dev.build_output_stream(&out_cfg, move |data: &mut [u32], _| {
            let mut g = ring_out.lock();
            for s in data.iter_mut() {
                *s = (((g.take().clamp(-1.0, 1.0) * 0.5) + 0.5) * 4_294_967_295.0).round() as u32;
            }
            let frames = data.len() / g.channels;
            tel_out.out_frames.fetch_add(frames as u64, Ordering::Relaxed);
            g.after_read(frames, &tel_out);
        }, err_out, None)?,
        cpal::SampleFormat::F64 => out_dev.build_output_stream(&out_cfg, move |data: &mut [f64], _| {
            let mut g = ring_out.lock();
            for s in data.iter_mut() {
                *s = g.take().clamp(-1.0, 1.0) as f64;
            }
            let frames = data.len() / g.channels;
            tel_out.out_frames.fetch_add(frames as u64, Ordering::Relaxed);
            g.after_read(frames, &tel_out);
        }, err_out, None)?,
        fmt => return Err(anyhow!("unsupported output sample format: {:?}", fmt)),
    };

    if state.audio_restart.load(Ordering::SeqCst) {
        return Ok(());
    }
    // Drop stale far-end samples buffered while no input stream was consuming
    // them (startup/backoff); otherwise AEC would align echo against old audio.
    state.far_end.clear();
    in_stream.play()?;
    // Pre-fill the ring so the first output callbacks don't underrun while the
    // input stream is still spinning up.
    let prefill_deadline = Instant::now() + Duration::from_millis(600);
    while Instant::now() < prefill_deadline
        && state.running.load(Ordering::SeqCst)
        && !state.audio_restart.load(Ordering::SeqCst)
    {
        if ring.lock().samples.len() / out_channels >= target_frames {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    out_stream.play()?;

    const STREAM_STALL_TIMEOUT: Duration = Duration::from_secs(3);
    let mut last_status = Instant::now();
    let mut prev_in = state.telemetry.in_frames.load(Ordering::Relaxed);
    let mut prev_out = state.telemetry.out_frames.load(Ordering::Relaxed);
    let mut prev_status = last_status;
    // Stream-stall watchdog: if the OS keeps our stream objects alive but stops
    // delivering callbacks (driver hang, endpoint sleep, vanished device), the
    // process would sit silent forever. Reopen the streams after 3 s of no
    // progress instead.
    let mut watched_in = prev_in;
    let mut watched_out = prev_out;
    let mut last_in_change = Instant::now();
    let mut last_out_change = Instant::now();
    while state.running.load(Ordering::SeqCst) && !state.audio_restart.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
        let watched_in_now = state.telemetry.in_frames.load(Ordering::Relaxed);
        let watched_out_now = state.telemetry.out_frames.load(Ordering::Relaxed);
        if watched_in_now != watched_in {
            watched_in = watched_in_now;
            last_in_change = Instant::now();
        } else if stream_stalled(last_in_change.elapsed(), STREAM_STALL_TIMEOUT) {
            eprintln!(
                "[Microphone Utilities] no input audio for {} s; reopening audio streams",
                last_in_change.elapsed().as_secs()
            );
            state.audio_restart.store(true, Ordering::SeqCst);
            drop(in_stream);
            drop(out_stream);
            return Err(anyhow!("input stream stopped delivering audio (watchdog timeout)"));
        }
        if watched_out_now != watched_out {
            watched_out = watched_out_now;
            last_out_change = Instant::now();
        } else if stream_stalled(last_out_change.elapsed(), STREAM_STALL_TIMEOUT) {
            eprintln!(
                "[Microphone Utilities] no output callbacks for {} s; reopening audio streams",
                last_out_change.elapsed().as_secs()
            );
            state.audio_restart.store(true, Ordering::SeqCst);
            drop(in_stream);
            drop(out_stream);
            return Err(anyhow!("output stream stopped requesting audio (watchdog timeout)"));
        }
        let interval = if stats { Duration::from_secs(1) } else { Duration::from_secs(5) };
        if last_status.elapsed() >= interval {
            // Snapshot under the lock, print after releasing it so the audio
            // callback is never blocked on stderr I/O.
            let (voice_prob, rms, pitch, gain, peak, frames, dsp_us) = {
                let p = processor.lock();
                (
                    p.last_voice_prob,
                    p.last_rms_dbfs,
                    p.last_pitch,
                    p.last_output_gain,
                    p.last_peak,
                    p.frames_processed,
                    p.avg_processing_us,
                )
            };
            let t = &state.telemetry;
            let now = Instant::now();
            let elapsed = now.duration_since(prev_status).as_secs_f64().max(1e-3);
            let in_total = t.in_frames.load(Ordering::Relaxed);
            let out_total = t.out_frames.load(Ordering::Relaxed);
            let in_rate = (in_total - prev_in) as f64 / elapsed;
            let out_rate = (out_total - prev_out) as f64 / elapsed;
            prev_in = in_total;
            prev_out = out_total;
            prev_status = now;
            eprintln!(
                "[Microphone Utilities] voice_prob={:.2} rms={:.1} dBFS pitch={:?} gain={:.2}x peak={:.1} dBFS frames={} dsp={:.1} us/frame lat={:.0} ms buf={}/{} peak_buf={} undrr={} in={:.0}/s out={:.0}/s bypass={}",
                voice_prob, rms, pitch.map(|x| x.round() as i32),
                gain, crate::profile::linear_to_db(peak),
                frames, dsp_us,
                t.latency_us.load(Ordering::Relaxed) as f32 / 1000.0,
                t.buffered_frames.load(Ordering::Relaxed),
                t.max_buffered_frames.load(Ordering::Relaxed),
                t.peak_buffered_frames.load(Ordering::Relaxed),
                t.underruns.load(Ordering::Relaxed),
                in_rate, out_rate,
                state.bypass.load(Ordering::Relaxed)
            );
            last_status = Instant::now();
        }
    }

    drop(in_stream);
    drop(out_stream);
    Ok(())
}

/// Stream interleaved input samples (already converted to f32) into mono
/// frames, DSP hops, resampling, and the output ring. Performs no allocation:
/// `in_accum` never grows past `fft_len` and `scratch` is pre-sized.
fn handle_input<I: Iterator<Item = f32>>(
    samples: I,
    in_channels: usize,
    fft_len: usize,
    hop: usize,
    proc: &Arc<Mutex<Processor>>,
    state: &Arc<SharedState>,
    in_rate: u32,
    out_channels: usize,
    ring: &Arc<Mutex<AudioRing>>,
    chain: &mut InputChain,
) {
    let ch = in_channels.max(1);
    for s in samples {
        let s = if s.is_finite() { s } else { 0.0 };
        chain.partial_sum += s;
        chain.partial_ch += 1;
        if chain.partial_ch < ch {
            continue;
        }
        let raw_mono = chain.partial_sum / ch as f32;
        chain.partial_sum = 0.0;
        chain.partial_ch = 0;
        state.telemetry.in_frames.fetch_add(1, Ordering::Relaxed);
        // Optional AEC: pull far-end reference samples in chunks (one short
        // lock per 4096 samples, never per sample) and subtract estimated echo.
        // When bypass is on, keep the filter state warm but pass the raw mic
        // signal through untouched.
        let bypass_now = state.bypass.load(Ordering::Relaxed);
        let mono = if let Some(aec) = chain.aec.as_mut() {
            if chain.ref_pos >= chain.ref_buf.len() {
                let n = state.far_end.pop_into(&mut chain.ref_buf);
                if n < chain.ref_buf.len() {
                    chain.ref_buf[n..].fill(0.0);
                }
                chain.ref_pos = 0;
            }
            let reference = chain.ref_buf[chain.ref_pos];
            chain.ref_pos += 1;
            let cleaned = aec.process_sample(raw_mono, reference);
            if bypass_now {
                raw_mono
            } else {
                cleaned
            }
        } else {
            raw_mono
        };
        chain.in_accum.push(mono);
        // Keep the pre-AEC signal so debug-capture raw WAVs are the real mic input.
        chain.raw_accum.push(raw_mono);

        if chain.in_accum.len() == fft_len {
            let bypass = state.bypass.load(Ordering::Relaxed);
            if bypass != chain.was_bypass {
                // Clear buffered overlap-add and smoothing state so the transition is
                // click-free, but keep the learned adaptive noise floor and profile.
                proc.lock().reset_stream_state();
                chain.resampler.reset();
                chain.spatial.reset();
                chain.was_bypass = bypass;
            }
            if bypass {
                chain.hop_out.copy_from_slice(&chain.in_accum[..hop]);
            } else {
                chain.frame_buf.copy_from_slice(&chain.in_accum[..fft_len]);
                proc.lock().process_frame(&chain.frame_buf, in_rate, &mut chain.hop_out);
            }

            if let Some(aec) = chain.aec.as_ref() {
                state.aec_erle_db.store(aec.erle_db().to_bits(), Ordering::Relaxed);
            }
            // Opt-in debug capture: copy the raw (pre-AEC) / processed hop into
            // in-memory rings.
            if let Some(debug) = state.debug.lock().as_ref() {
                debug.push_hop(&chain.raw_accum[..hop], &chain.hop_out);
            }
            let occupied = state.telemetry.buffered_frames.load(Ordering::Relaxed);
            chain.resampler.set_drift_correction(occupied, chain.target_frames);
            chain.scratch.clear();
            chain.resampler.push(&chain.hop_out, &mut chain.scratch);
            push_processed_to_rb(&chain.scratch, out_channels, ring, proc, &mut chain.spatial, bypass, &state.telemetry);
            chain.in_accum.drain(..hop);
            chain.raw_accum.drain(..hop);
        }
    }
}

fn push_processed_to_rb(
    produced: &[f32],
    out_channels: usize,
    ring: &Arc<Mutex<AudioRing>>,
    proc: &Arc<Mutex<Processor>>,
    spatial: &mut SpatialWidener,
    bypass: bool,
    telemetry: &AudioTelemetry,
) {
    let (presence, presence_strength, voice_prob, ceiling) = if bypass {
        (false, 0.0, 0.0, 1.0)
    } else {
        let p = proc.lock();
        // Reflect settings hot-reloads of the spatial ITD without reallocating.
        spatial.set_itd_us(p.config.spatial_itd_us);
        let ceiling = crate::profile::db_to_linear(p.config.limiter_dbfs).clamp(0.1, 0.999);
        (p.config.presence, p.config.presence_strength, p.last_voice_prob, ceiling)
    };

    let mut g = ring.lock();
    let max_samples = g.max_frames * g.channels;
    for &s in produced {
        // Evict before pushing so the preallocated VecDeque never grows on the
        // real-time thread (even under sustained output backpressure).
        if g.samples.len() + g.channels > max_samples {
            for _ in 0..g.channels {
                g.samples.pop_front();
            }
            g.frames_dropped += 1;
        }
        if out_channels >= 2 {
            let width = if presence { presence_strength * voice_prob } else { 0.0 };
            let mut l = 0.0;
            let mut r = 0.0;
            spatial.process(s, width, ceiling, &mut l, &mut r);
            g.samples.push_back(l);
            g.samples.push_back(r);
            for _ in 2..out_channels { g.samples.push_back(s); }
        } else {
            g.samples.push_back(s);
        }
    }
    // One output frame per input sample (across all output channels).
    g.finish_write(produced.len(), telemetry);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampler_preserves_samples_at_equal_rates() {
        let mut r = Resampler::new(48000, 48000);
        let mut out = Vec::new();
        let input: Vec<f32> = (0..1024).map(|i| i as f32 / 1024.0).collect();
        for chunk in input.chunks(256) {
            r.push(chunk, &mut out);
        }
        // The windowed-sinc interpolator needs SINC_HALF look-ahead samples, but
        // output sample k still aligns with input sample k.
        assert_eq!(out.len(), input.len() - SINC_HALF + 1);
        for (i, (a, b)) in input.iter().zip(out.iter()).enumerate() {
            assert!((a - b).abs() < 1e-5, "sample {}: {} vs {}", i, a, b);
        }
    }

    #[test]
    fn resampler_changes_rate_without_drift() {
        let mut r = Resampler::new(48000, 44100);
        let mut out = Vec::new();
        let input = vec![0.5f32; 48000 * 2]; // 2 s @ 48k -> ~88200 @ 44.1k
        for chunk in input.chunks(256) {
            r.push(chunk, &mut out);
        }
        assert!(out.len() > 87000 && out.len() < 89000, "got {} output samples", out.len());
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-4));
    }

    #[test]
    fn resampler_is_chunk_size_invariant() {
        let n = 48000;
        let input: Vec<f32> = (0..n)
            .map(|i| 0.4 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48000.0).sin())
            .collect();
        let mut a = Vec::new();
        let mut r1 = Resampler::new(48000, 44100);
        for chunk in input.chunks(37) { r1.push(chunk, &mut a); }
        let mut b = Vec::new();
        let mut r2 = Resampler::new(48000, 44100);
        for chunk in input.chunks(1024) { r2.push(chunk, &mut b); }
        assert_eq!(a.len(), b.len());
        let common = a.len().min(b.len());
        // Skip startup transient (first SINC_TAPS samples).
        for i in SINC_TAPS..common.saturating_sub(SINC_TAPS) {
            assert!((a[i] - b[i]).abs() < 1e-5, "chunk boundary mismatch at {}: {} vs {}", i, a[i], b[i]);
        }
    }

    #[test]
    fn drift_correction_moves_in_the_right_direction() {
        // Too full => larger step => fewer output frames; too empty => more.
        let produce = |occ: usize| {
            let mut r = Resampler::new(44100, 48000);
            r.set_drift_correction(occ, 2400);
            let mut out = Vec::new();
            for _ in 0..20 {
                r.push(&vec![0.0f32; 441], &mut out);
            }
            out.len()
        };
        assert!(produce(4800) < produce(1200), "expected fuller buffer to produce fewer frames");
    }

    #[test]
    fn spatial_widener_zero_itd_has_no_sample_delay() {
        let mut sp = SpatialWidener::new(48000, 0.0);
        // Width 0 emits raw dual-mono.
        for i in 0..64 {
            let s = (i as f32 / 64.0) - 0.5;
            let (mut l, mut r) = (0.0, 0.0);
            sp.process(s, 0.0, 1.0, &mut l, &mut r);
            assert!((l - s).abs() < 1e-6, "L sample {i}: {l} vs {s}");
            assert!((r - s).abs() < 1e-6, "R sample {i}: {r} vs {s}");
        }
        // With width > 0 and ITD = 0, R has no sample delay (only level gain).
        let w = (1.0f32 * 0.18).clamp(0.0, 0.25);
        for i in 0..16 {
            let s = (i as f32 / 16.0) - 0.5;
            let (mut l, mut r) = (0.0, 0.0);
            sp.process(s, 1.0, 1.0, &mut l, &mut r);
            assert!((l - s * (1.0 + w)).abs() < 1e-6, "L sample {i}: {l}");
            assert!((r - s * (1.0 - w)).abs() < 1e-6, "R sample {i}: {r} vs {}", s * (1.0 - w));
        }
        // Width 0 (bypass / presence off) emits raw dual-mono with no delay
        // even when ITD is configured.
        sp.set_itd_us(60.0);
        for i in 0..16 {
            let s = (i as f32 / 16.0) - 0.5;
            let (mut l, mut r) = (0.0, 0.0);
            sp.process(s, 0.0, 1.0, &mut l, &mut r);
            assert!((l - s).abs() < 1e-6 && (r - s).abs() < 1e-6, "width 0 should bypass ITD");
        }
        // Live ITD updates take effect without rebuilding the widener when width > 0.
        let mut r_last = 0.0;
        for _ in 0..64 {
            let (mut l, mut r) = (0.0, 0.0);
            sp.process(1.0, 1.0, 1.0, &mut l, &mut r);
            r_last = r;
        }
        assert!(r_last > 0.8, "expected full sample delay to pass signal, got {r_last}");
    }

    #[test]
    fn process_wav_preserves_length_and_tail_samples() {
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        let in_path = dir.join(format!("mu_process_wav_in_{pid}.wav"));
        let out_path = dir.join(format!("mu_process_wav_out_{pid}.wav"));
        let rate = 48000u32;
        let n = rate as usize / 2;
        let input: Vec<f32> = (0..n)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin())
            .collect();
        write_wav_mono(&in_path, rate, &input).unwrap();
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            gain_db: 0.0,
            adaptive_noise_floor: false,
            fft_len: 512,
            hop: 128,
            ..Config::default()
        };
        process_wav(&in_path, &out_path, &VoiceProfile::default(), cfg).unwrap();
        let (output, out_rate) = read_wav_mono(&out_path).unwrap();
        let _ = std::fs::remove_file(&in_path);
        let _ = std::fs::remove_file(&out_path);
        assert_eq!(out_rate, rate);
        assert_eq!(output.len(), input.len(), "offline processing must not truncate output");
        let tail: Vec<f32> = output[output.len() - 4800..].to_vec();
        let rms = (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt();
        assert!(rms > 0.1, "tail was truncated or silent: tail RMS {rms:.4}");
    }

    #[test]
    fn process_wav_does_not_fade_in_the_start() {
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        let in_path = dir.join(format!("mu_process_wav_start_in_{pid}.wav"));
        let out_path = dir.join(format!("mu_process_wav_start_out_{pid}.wav"));
        let rate = 48000u32;
        let n = rate as usize / 2;
        let input: Vec<f32> = (0..n)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).cos())
            .collect();
        write_wav_mono(&in_path, rate, &input).unwrap();
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            gain_db: 0.0,
            adaptive_noise_floor: false,
            transient_suppression: false,
            true_peak_limiter: false,
            fft_len: 512,
            hop: 128,
            ..Config::default()
        };
        process_wav(&in_path, &out_path, &VoiceProfile::default(), cfg).unwrap();
        let (output, _) = read_wav_mono(&out_path).unwrap();
        let _ = std::fs::remove_file(&in_path);
        let _ = std::fs::remove_file(&out_path);
        let rms = |s: &[f32]| (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt();
        // Old code had no pre-roll: the first fft_len-hop (384) samples faded
        // in from silence. With the zero pre-roll the start stays at full level.
        let start_out = rms(&output[..512]);
        let start_in = rms(&input[..512]);
        assert!(
            start_out > 0.85 * start_in,
            "first 512 samples faded in: output RMS {start_out:.4} vs input {start_in:.4}"
        );
    }

    #[test]
    fn process_wav_resamples_without_truncating_rate_or_tail() {
        let dir = std::env::temp_dir();
        let pid = std::process::id();
        let in_path = dir.join(format!("mu_process_wav_rate_in_{pid}.wav"));
        let out_path = dir.join(format!("mu_process_wav_rate_out_{pid}.wav"));
        let rate = 44100u32;
        let n = rate as usize / 2;
        let input: Vec<f32> = (0..n)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin())
            .collect();
        write_wav_mono(&in_path, rate, &input).unwrap();
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            gain_db: 0.0,
            adaptive_noise_floor: false,
            transient_suppression: false,
            fft_len: 512,
            hop: 128,
            ..Config::default()
        };
        process_wav(&in_path, &out_path, &VoiceProfile::default(), cfg).unwrap();
        let (output, out_rate) = read_wav_mono(&out_path).unwrap();
        let _ = std::fs::remove_file(&in_path);
        let _ = std::fs::remove_file(&out_path);
        assert_eq!(out_rate, rate);
        assert_eq!(output.len(), input.len(), "resampled output length changed");
        let tail = &output[output.len() - 2205..];
        let rms = (tail.iter().map(|x| x * x).sum::<f32>() / tail.len() as f32).sqrt();
        assert!(rms > 0.1, "resampled tail was truncated or silent: {rms:.4}");
    }

    #[test]
    fn batch_output_paths_never_overwrite_existing_files() {
        let dir = std::env::temp_dir().join(format!("mu_batch_paths_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("take.wav");
        std::fs::write(&input, b"x").unwrap();
        // Same directory as input: plain name exists, so use .processed.
        let first = unique_batch_output_path(&dir, &input);
        assert_eq!(first.file_name().unwrap().to_string_lossy(), "take.processed.wav");
        std::fs::write(&first, b"x").unwrap();
        let second = unique_batch_output_path(&dir, &input);
        assert_eq!(second.file_name().unwrap().to_string_lossy(), "take.processed.2.wav");
        // Separate empty directory: keep the plain name.
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let plain = unique_batch_output_path(&out, &input);
        assert_eq!(plain, out.join("take.wav"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn spatial_widener_preserves_mono_compatibility() {
        let mut sp = SpatialWidener::new(48000, 20.0);
        let mut sum_diff = 0.0f32;
        let mut max_ild = 0.0f32;
        for i in 0..1000 {
            let s = 0.5 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 48000.0).sin();
            let (mut l, mut r) = (0.0, 0.0);
            sp.process(s, 1.0, 1.0, &mut l, &mut r);
            sum_diff = sum_diff.max((l + r - 2.0 * s).abs());
            max_ild = max_ild.max((l - r).abs());
        }
        assert!(sum_diff < 0.06, "mono sum drift {:.4}", sum_diff);
        assert!(max_ild > 0.01, "expected stereo widening, got {:.4}", max_ild);
    }

    #[test]
    fn spatial_widener_respects_configured_ceiling() {
        let ceiling = 0.94f32;
        let mut sp = SpatialWidener::new(48000, 20.0);
        for _ in 0..64 {
            let (mut l, mut r) = (0.0, 0.0);
            sp.process(0.9, 1.0, ceiling, &mut l, &mut r);
            assert!(l <= ceiling + 1e-6 && r <= ceiling + 1e-6, "L={l} R={r} ceiling={ceiling}");
        }
    }

    #[test]
    fn resampler_rejects_zero_rates_without_hanging() {
        let mut r = Resampler::new(0, 48000);
        let mut out = Vec::new();
        r.push(&[0.0f32; 16], &mut out);
        assert!(out.len() <= 16);
    }

    #[test]
    fn capture_buffer_carries_partial_channels_across_callbacks() {
        let cap = Arc::new(Mutex::new(CaptureBuffer {
            samples: Vec::with_capacity(2),
            partial_sum: 0.0,
            partial_ch: 0,
            max_samples: 2,
        }));
        push_capture([1.0f32, 3.0].into_iter(), 2, &cap);
        assert_eq!(cap.lock().samples, vec![2.0]);
        // Split stereo frame across two callbacks.
        push_capture([2.0f32].into_iter(), 2, &cap);
        push_capture([4.0f32].into_iter(), 2, &cap);
        assert_eq!(cap.lock().samples, vec![2.0, 3.0]);
        // The preallocated bound drops extra frames instead of reallocating,
        // and non-finite samples are sanitized.
        let before = cap.lock().samples.capacity();
        push_capture([f32::NAN, 1.0, 2.0, 3.0, 4.0].into_iter(), 1, &cap);
        let g = cap.lock();
        assert_eq!(g.samples.len(), 2);
        assert_eq!(g.samples.capacity(), before);
    }

    #[test]
    fn resampler_sanitizes_non_finite_input() {
        let mut r = Resampler::new(44100, 48000);
        let mut out = Vec::new();
        r.push(&[0.5f32; 32], &mut out);
        r.push(&[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.25], &mut out);
        r.push(&[0.25f32; 64], &mut out);
        assert!(out.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn bypass_transition_preserves_learned_noise_floor() {
        let cfg = Config {
            fft_len: 256,
            hop: 64,
            aec_enabled: false,
            ..Config::default()
        };
        let fft_len = 256usize;
        let hop = cfg.hop;
        let itd = cfg.spatial_itd_us;
        let processor = Arc::new(Mutex::new(Processor::new(cfg, VoiceProfile::default())));
        {
            let mut p = processor.lock();
            p.import_noise_state(&[0.125f32; crate::dsp::NOISE_BANDS], -38.0);
        }
        let state = crate::SharedState::new(PathBuf::from("unused-profile.toml"));
        state.bypass.store(true, Ordering::Relaxed);
        let ring = Arc::new(Mutex::new(AudioRing::new(2, 48_000)));
        let mut chain = InputChain {
            in_accum: Vec::with_capacity(fft_len + 1),
            raw_accum: Vec::with_capacity(fft_len + 1),
            frame_buf: vec![0.0; fft_len],
            hop_out: vec![0.0; hop],
            scratch: Vec::with_capacity(512),
            resampler: Resampler::new(48_000, 48_000),
            spatial: SpatialWidener::new(48_000, itd),
            target_frames: 1024,
            partial_sum: 0.0,
            partial_ch: 0,
            was_bypass: false,
            aec: None,
            ref_buf: vec![0.0; 128],
            ref_pos: 128,
        };
        let samples = vec![0.1f32; fft_len + hop];
        handle_input(
            samples.into_iter(),
            1,
            fft_len,
            hop,
            &processor,
            &state,
            48_000,
            2,
            &ring,
            &mut chain,
        );
        let snap = processor.lock().noise_snapshot();
        assert_eq!(snap.learned_bands, crate::dsp::NOISE_BANDS);
        assert!((snap.noise_ema_dbfs + 38.0).abs() < 0.1, "ema={}", snap.noise_ema_dbfs);
    }

    #[test]
    fn resampler_flush_emits_lookahead_tail() {
        let mut r = Resampler::new(48000, 48000);
        let mut out = Vec::new();
        let input: Vec<f32> = (0..256).map(|i| (i as f32 / 256.0).sin()).collect();
        r.push(&input, &mut out);
        assert_eq!(out.len(), input.len() - SINC_HALF + 1);
        r.flush(&mut out);
        assert!(out.len() >= input.len(), "flush must cover the full input: {}", out.len());
        for (i, (a, b)) in input.iter().zip(out.iter()).enumerate() {
            assert!((a - b).abs() < 1e-5, "sample {i}: {a} vs {b}");
        }
        // Flushing twice is harmless (the extra silence only yields zeros).
        let len_before = out.len();
        r.flush(&mut out);
        assert!(out.len() > len_before);
        assert!(out[len_before..].iter().all(|v| v.abs() < 1e-5));
        r.reset();
        let mut fresh = Vec::new();
        r.push(&[0.25f32; 64], &mut fresh);
        assert_eq!(fresh.len(), 64 - SINC_HALF + 1);
    }

    #[test]
    fn stream_stall_helper_uses_inclusive_timeout() {
        let limit = Duration::from_secs(3);
        assert!(!stream_stalled(Duration::from_millis(0), limit));
        assert!(!stream_stalled(Duration::from_millis(2999), limit));
        assert!(stream_stalled(Duration::from_secs(3), limit));
        assert!(stream_stalled(Duration::from_secs(10), limit));
    }

    #[test]
    fn batch_csv_escapes_fields_and_keeps_one_row_per_file() {
        let mut summary = BatchSummary {
            total: 2,
            succeeded: 1,
            ..BatchSummary::default()
        };
        summary.processed.push((
            PathBuf::from("in/a, one.wav"),
            PathBuf::from("out/a, one.wav"),
        ));
        summary.failed.push((
            PathBuf::from("in/b.wav"),
            "bad \"fmt\"\nsecond line".to_string(),
        ));
        let csv = summary.to_csv();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines.len(), 3, "header + 2 rows: {csv}");
        assert_eq!(lines[0], "input,output,status,error");
        assert_eq!(lines[1], "\"in/a, one.wav\",\"out/a, one.wav\",ok,");
        assert_eq!(lines[2], "in/b.wav,,failed,\"bad \"\"fmt\"\" second line\"");
        let empty = BatchSummary::default().to_csv();
        assert_eq!(empty, "input,output,status,error\n");
    }

    #[test]
    fn recursive_batch_mirrors_folders_and_skips_output_dir() {
        let dir = std::env::temp_dir().join(format!("mu_batch_recursive_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let input_dir = dir.join("in");
        let sub = input_dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let rate = 16000u32;
        let samples: Vec<f32> = (0..3200)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / rate as f32).sin())
            .collect();
        write_wav_mono(&input_dir.join("a.wav"), rate, &samples).unwrap();
        write_wav_mono(&sub.join("b.wav"), rate, &samples).unwrap();
        std::fs::write(sub.join("notes.txt"), b"ignore me").unwrap();
        let out_dir = input_dir.join("processed");
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: false,
            transient_suppression: false,
            fft_len: 512,
            hop: 128,
            ..Config::default()
        };
        let profile = VoiceProfile::default();
        let summary = process_wav_directory_with(
            &input_dir,
            &out_dir,
            &profile,
            cfg.clone(),
            BatchOptions { recursive: true, quiet: false },
        )
        .unwrap();
        assert_eq!(summary.total, 2, "output folder must be skipped");
        assert_eq!(summary.succeeded, 2);
        assert_eq!(summary.failed.len(), 0);
        assert_eq!(summary.processed.len(), 2);
        assert!(out_dir.join("a.wav").exists());
        assert!(out_dir.join("sub").join("b.wav").exists());
        let csv = summary.to_csv();
        assert_eq!(csv.lines().count(), 3);
        assert!(csv.lines().skip(1).all(|l| l.contains(",ok,")));

        // A second run must ignore the already-created output folder and any
        // processed files inside the input folder.
        let summary2 = process_wav_directory_with(
            &input_dir,
            &out_dir,
            &profile,
            cfg,
            BatchOptions { recursive: true, quiet: false },
        )
        .unwrap();
        assert_eq!(summary2.total, 2);
        assert_eq!(summary2.succeeded, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handle_input_carries_partial_stereo_frames() {
        let (fft_len, hop) = (256usize, 64usize);
        let cfg = Config {
            fft_len,
            hop,
            aec_enabled: false,
            ..Config::default()
        };
        let itd = cfg.spatial_itd_us;
        let processor = Arc::new(Mutex::new(Processor::new(cfg, VoiceProfile::default())));
        let state = crate::SharedState::new(PathBuf::from("unused-profile.toml"));
        state.bypass.store(true, Ordering::Relaxed);
        let ring = Arc::new(Mutex::new(AudioRing::new(2, 48_000)));
        let mut chain = InputChain {
            in_accum: Vec::with_capacity(fft_len + 1),
            raw_accum: Vec::with_capacity(fft_len + 1),
            frame_buf: vec![0.0; fft_len],
            hop_out: vec![0.0; hop],
            scratch: Vec::with_capacity(512),
            resampler: Resampler::new(48_000, 48_000),
            spatial: SpatialWidener::new(48_000, itd),
            target_frames: 1024,
            partial_sum: 0.0,
            partial_ch: 0,
            was_bypass: false,
            aec: None,
            ref_buf: vec![0.0; 128],
            ref_pos: 128,
        };
        // Stereo interleaved samples split in the middle of a frame (chunk size
        // 5 is not a multiple of 2): every L/R pair must yield exactly one mono
        // frame, so 600 interleaved samples produce 300 mono input frames.
        let interleaved: Vec<f32> = (0..600)
            .map(|i| 0.2 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / 48_000.0).sin())
            .collect();
        for chunk in interleaved.chunks(5) {
            handle_input(
                chunk.iter().copied(),
                2,
                fft_len,
                hop,
                &processor,
                &state,
                48_000,
                2,
                &ring,
                &mut chain,
            );
        }
        assert_eq!(state.telemetry.in_frames.load(Ordering::Relaxed), 300);
        assert_eq!(chain.partial_ch, 0);
        // Several full hops were processed and resampled into the output ring.
        assert!(ring.lock().frames_written > 0);
        assert!(chain.in_accum.len() < fft_len);
    }
}
