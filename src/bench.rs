//! Offline audio-quality benchmark harness.
//!
//! Runs the exact live DSP pipeline (`Processor`) over WAV fixtures and reports
//! objective quality (SI-SDR, SNR improvement, segmented SNR, STOI) plus DSP
//! latency and CPU cost. PESQ is not bundled because the ITU-T P.862 reference
//! implementation has licensing restrictions; use an external PESQ tool if you
//! need that number.

use crate::config::Config;
use crate::profile::{read_wav_mono, VoiceProfile};
use crate::dsp::Processor;
use anyhow::{anyhow, Context, Result};
use realfft::RealFftPlanner;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default)]
pub struct QualityMetrics {
    pub si_sdr_db: f32,
    pub si_sdr_improvement_db: f32,
    pub snr_db: f32,
    pub snr_improvement_db: f32,
    pub seg_snr_db: f32,
    pub stoi: f32,
}

fn dot(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b.iter()).map(|(&x, &y)| x as f64 * y as f64).sum()
}

/// Scale-invariant signal-to-distortion ratio in dB.
pub fn si_sdr(reference: &[f32], estimate: &[f32]) -> f32 {
    let n = reference.len().min(estimate.len());
    if n == 0 {
        return 0.0;
    }
    let r = &reference[..n];
    let e = &estimate[..n];
    let ref_energy = dot(r, r);
    let est_energy = dot(e, e);
    if ref_energy <= 1e-12 {
        return 0.0;
    }
    if est_energy <= 1e-12 {
        return -100.0;
    }
    // Remove DC so a bias does not dominate the score.
    let rm = r.iter().map(|&v| v as f64).sum::<f64>() / n as f64;
    let em = e.iter().map(|&v| v as f64).sum::<f64>() / n as f64;
    let r0: Vec<f32> = r.iter().map(|&v| (v as f64 - rm) as f32).collect();
    let e0: Vec<f32> = e.iter().map(|&v| (v as f64 - em) as f32).collect();
    let r0e = dot(&r0, &r0);
    if r0e <= 1e-12 {
        return 0.0;
    }
    let alpha = dot(&e0, &r0) / r0e;
    let mut target_e = 0.0f64;
    let mut noise_e = 0.0f64;
    for i in 0..n {
        let t = alpha * r0[i] as f64;
        let err = e0[i] as f64 - t;
        target_e += t * t;
        noise_e += err * err;
    }
    (10.0 * ((target_e + 1e-12) / (noise_e + 1e-12)).log10()) as f32
}

/// Plain SNR in dB using the reference as the desired signal.
pub fn snr_db(reference: &[f32], estimate: &[f32]) -> f32 {
    let n = reference.len().min(estimate.len());
    if n == 0 {
        return 0.0;
    }
    let mut sig = 0.0f64;
    let mut err = 0.0f64;
    for i in 0..n {
        let s = reference[i] as f64;
        let d = estimate[i] as f64 - s;
        sig += s * s;
        err += d * d;
    }
    (10.0 * ((sig + 1e-12) / (err + 1e-12)).log10()) as f32
}

/// Segmental SNR averaged per 20 ms block, clamped to +-10 dB (standard range).
pub fn segmental_snr(reference: &[f32], estimate: &[f32], sample_rate: u32) -> f32 {
    let n = reference.len().min(estimate.len());
    let block = ((sample_rate as usize / 50).max(64)).min(n.max(1));
    if n == 0 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    let mut count = 0usize;
    let mut start = 0;
    while start < n {
        let end = (start + block).min(n);
        let mut sig = 0.0f64;
        let mut err = 0.0f64;
        for i in start..end {
            let s = reference[i] as f64;
            let d = estimate[i] as f64 - s;
            sig += s * s;
            err += d * d;
        }
        let db = if sig <= 1e-10 {
            10.0
        } else {
            (10.0 * (sig / (err + 1e-12)).log10()) as f32
        };
        sum += db.clamp(-10.0, 10.0);
        count += 1;
        start = end;
    }
    if count > 0 { sum / count as f32 } else { 0.0 }
}

fn resample_linear(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos.floor() as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input.get(idx).copied().unwrap_or(0.0);
        let b = input.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
    out
}

/// Short-time objective intelligibility (STOI-style) estimate, 0..1.
///
/// Uses 16 kHz, 25 ms Hann frames with 10 ms hop, 15 one-third-octave bands
/// from 150 Hz to 4.3 kHz, and normalized 30-frame correlation per band. This
/// is a clean-room implementation of the published STOI idea, not the official
/// reference binary.
pub fn stoi(clean: &[f32], processed: &[f32], sample_rate: u32) -> f32 {
    let clean = resample_linear(clean, sample_rate, 16_000);
    let proc = resample_linear(processed, sample_rate, 16_000);
    let n = clean.len().min(proc.len());
    if n < 400 {
        return 0.0;
    }
    let clean = &clean[..n];
    let proc = &proc[..n];
    const FRAME: usize = 400;
    const HOP: usize = 160;
    const BANDS: usize = 15;
    const SEG: usize = 30;
    let frames = 1 + (n - FRAME) / HOP;
    if frames < 2 {
        return 0.0;
    }
    let edges: Vec<f32> = (0..=BANDS)
        .map(|i| 150.0 * (4300.0f32 / 150.0).powf(i as f32 / BANDS as f32))
        .collect();
    let mut planner = RealFftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FRAME);
    let window: Vec<f32> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FRAME as f32 - 1.0)).cos())
        .collect();
    let bin_edges: Vec<usize> = edges
        .iter()
        .map(|&hz| ((hz / 8000.0) * (FRAME / 2) as f32).round() as usize)
        .collect();
    let band_energy = |frame: &[f32], fft: &std::sync::Arc<dyn realfft::RealToComplex<f32>>| -> [f32; BANDS] {
        let mut buf: Vec<f32> = frame.iter().zip(window.iter()).map(|(&s, &w)| s * w).collect();
        let mut spec = fft.make_output_vec();
        let mut out = [0.0f32; BANDS];
        if fft.process(&mut buf, &mut spec).is_err() {
            return out;
        }
        for b in 0..BANDS {
            let lo = bin_edges[b].min(spec.len().saturating_sub(1));
            let hi = bin_edges[b + 1].max(lo + 1).min(spec.len());
            let mut sum = 0.0f32;
            for c in &spec[lo..hi] {
                sum += c.re * c.re + c.im * c.im;
            }
            out[b] = sum.sqrt();
        }
        out
    };
    let mut x_env = vec![[0.0f32; BANDS]; frames];
    let mut y_env = vec![[0.0f32; BANDS]; frames];
    for f in 0..frames {
        let start = f * HOP;
        x_env[f] = band_energy(&clean[start..start + FRAME], &fft);
        y_env[f] = band_energy(&proc[start..start + FRAME], &fft);
    }
    let mut total = 0.0f32;
    let mut count = 0usize;
    let seg = SEG.min(frames);
    for start in 0..=(frames - seg) {
        for b in 0..BANDS {
            let x: Vec<f32> = (start..start + seg).map(|f| x_env[f][b]).collect();
            let y: Vec<f32> = (start..start + seg).map(|f| y_env[f][b]).collect();
            let xm = x.iter().sum::<f32>() / seg as f32;
            let ym = y.iter().sum::<f32>() / seg as f32;
            let xn = (x.iter().map(|v| (v - xm).powi(2)).sum::<f32>()).sqrt();
            let yn = (y.iter().map(|v| (v - ym).powi(2)).sum::<f32>()).sqrt();
            if xn <= 1e-8 || yn <= 1e-8 {
                continue;
            }
            let mut corr = 0.0f32;
            for i in 0..seg {
                let xv = (x[i] - xm) / xn;
                let yv = (((y[i] - ym) / yn) + 15.0).clamp(0.0, 30.0) - 15.0;
                corr += xv * yv;
            }
            // x and y are already normalized, so sum(xv*yv) is the Pearson
            // correlation coefficient in [-1, 1]; do not divide by seg again.
            total += corr;
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        (total / count as f32).clamp(-1.0, 1.0)
    }
}

pub fn compare(clean: &[f32], noisy: &[f32], processed: &[f32], sample_rate: u32) -> QualityMetrics {
    let noisy_sdr = si_sdr(clean, noisy);
    let proc_sdr = si_sdr(clean, processed);
    let noisy_snr = snr_db(clean, noisy);
    let proc_snr = snr_db(clean, processed);
    QualityMetrics {
        si_sdr_db: proc_sdr,
        si_sdr_improvement_db: proc_sdr - noisy_sdr,
        snr_db: proc_snr,
        snr_improvement_db: proc_snr - noisy_snr,
        seg_snr_db: segmental_snr(clean, processed, sample_rate),
        stoi: stoi(clean, processed, sample_rate),
    }
}

pub struct BenchOutcome {
    pub metrics: QualityMetrics,
    pub noisy_stoi: f32,
    pub avg_frame_us: f32,
    /// Per-frame processing time percentiles (microseconds), useful for spotting
    /// scheduling spikes that the mean hides.
    pub frame_us_p50: f32,
    pub frame_us_p95: f32,
    pub frame_us_max: f32,
    pub cpu_percent: f32,
    pub frames: u64,
    #[allow(dead_code)] // kept for tests and callers that inspect processed audio
    pub output: Vec<f32>,
}

fn percentile(sorted: &[f32], p: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() - 1) as f32 * p.clamp(0.0, 1.0)).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

/// Run the real DSP pipeline with the generic untrained profile.
pub fn run_pipeline(clean: &[f32], noisy: &[f32], sample_rate: u32, cfg: Config) -> BenchOutcome {
    run_pipeline_with_profile(clean, noisy, sample_rate, cfg, VoiceProfile::default())
}

/// Enroll a profile from a clean speech fixture using the exact enrollment
/// path (`Processor::learn_frame` over overlapping frames).
pub fn train_profile_from_clean(clean: &[f32], sample_rate: u32, cfg: &Config) -> VoiceProfile {
    let mut cfg = cfg.clone();
    cfg.ml_enabled = false;
    cfg.neural_vad = false;
    let mut proc = Processor::new(cfg, VoiceProfile::default());
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    if clean.len() < fft_len {
        return proc.profile;
    }
    let mut frame = vec![0.0f32; fft_len];
    let mut i = 0usize;
    while i + fft_len <= clean.len() {
        frame.copy_from_slice(&clean[i..i + fft_len]);
        proc.learn_frame(&frame, sample_rate, true);
        i += hop;
    }
    proc.profile
}

/// Run the real DSP pipeline over `noisy` with a given voice profile and
/// measure quality and speed.
pub fn run_pipeline_with_profile(
    clean: &[f32],
    noisy: &[f32],
    sample_rate: u32,
    cfg: Config,
    profile: VoiceProfile,
) -> BenchOutcome {
    let mut cfg = cfg;
    // Neutral benchmark profile: workload reflects the core voice-isolation
    // pipeline (AGC/limiter still on according to defaults unless configured).
    cfg.ml_enabled = false;
    cfg.neural_vad = false;
    let mut proc = Processor::new(cfg, profile);
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    if noisy.len() < fft_len {
        return BenchOutcome {
            metrics: QualityMetrics::default(),
            noisy_stoi: 0.0,
            avg_frame_us: 0.0,
            frame_us_p50: 0.0,
            frame_us_p95: 0.0,
            frame_us_max: 0.0,
            cpu_percent: 0.0,
            frames: 0,
            output: Vec::new(),
        };
    }
    // Pre-roll with `fft_len - hop` zeros so overlap-add is warmed up before
    // the first real sample (matching offline processing). The warm-up samples
    // are dropped afterwards; without it the first 768 output samples fade in.
    let warmup = fft_len.saturating_sub(hop);
    let padded_len = warmup + noisy.len();
    let frames = ((padded_len - fft_len) / hop) + 1;
    let mut out = vec![0.0f32; hop];
    // Process each overlapping frame once and keep only `hop` new samples per frame.
    let mut all = Vec::with_capacity(padded_len + hop);
    let mut work = vec![0.0f32; fft_len];
    let mut frame_times_us: Vec<f32> = Vec::with_capacity(frames);
    let started = Instant::now();
    for k in 0..frames {
        let start = k * hop;
        for (j, slot) in work.iter_mut().enumerate() {
            let pos = start + j;
            *slot = if pos >= warmup && pos - warmup < noisy.len() {
                noisy[pos - warmup]
            } else {
                0.0
            };
        }
        let frame_start = Instant::now();
        if start < warmup {
            proc.process_frame_preroll(&work, sample_rate, &mut out);
        } else {
            proc.process_frame(&work, sample_rate, &mut out);
        }
        frame_times_us.push(frame_start.elapsed().as_secs_f64() as f32 * 1e6);
        all.extend_from_slice(&out);
    }
    let elapsed = started.elapsed();
    frame_times_us.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut produced = if all.len() > warmup {
        all.split_off(warmup)
    } else {
        Vec::new()
    };
    produced.truncate(noisy.len());
    let clean_n = clean.len().min(produced.len());
    let noisy_n = noisy.len().min(produced.len());
    let metrics = compare(
        &clean[..clean_n],
        &noisy[..noisy_n],
        &produced[..clean_n],
        sample_rate,
    );
    let audio_secs = noisy_n as f64 / sample_rate as f64;
    let wall_secs = elapsed.as_secs_f64().max(1e-9);
    BenchOutcome {
        metrics,
        noisy_stoi: stoi(&clean[..clean_n], &noisy[..noisy_n], sample_rate),
        avg_frame_us: (elapsed.as_secs_f64() * 1e6 / frames.max(1) as f64) as f32,
        frame_us_p50: percentile(&frame_times_us, 0.50),
        frame_us_p95: percentile(&frame_times_us, 0.95),
        frame_us_max: frame_times_us.last().copied().unwrap_or(0.0),
        cpu_percent: (wall_secs / audio_secs * 100.0) as f32,
        frames: frames as u64,
        output: produced,
    }
}

/// Amount by which the pipeline attenuates a noise-only clip (dB, positive =
/// quieter). Uses the exact `Processor` frame path like the benchmark, with an
/// optional enrolled profile; returns `None` for clips shorter than one FFT frame.
pub fn measure_noise_reduction(
    noise: &[f32],
    sample_rate: u32,
    cfg: Config,
    profile: Option<VoiceProfile>,
) -> Option<f32> {
    let mut cfg = cfg;
    cfg.ml_enabled = false;
    cfg.neural_vad = false;
    let mut proc = Processor::new(cfg, profile.unwrap_or_default());
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    if noise.len() < fft_len || sample_rate == 0 {
        return None;
    }
    // Same zero pre-roll as run_pipeline_with_profile / process_wav.
    let warmup = fft_len.saturating_sub(hop);
    let padded_len = warmup + noise.len();
    let frames = ((padded_len - fft_len) / hop) + 1;
    let mut out = vec![0.0f32; hop];
    let mut all = Vec::with_capacity(padded_len + hop);
    let mut work = vec![0.0f32; fft_len];
    for k in 0..frames {
        let start = k * hop;
        for (j, slot) in work.iter_mut().enumerate() {
            let pos = start + j;
            *slot = if pos >= warmup && pos - warmup < noise.len() {
                noise[pos - warmup]
            } else {
                0.0
            };
        }
        if start < warmup {
            proc.process_frame_preroll(&work, sample_rate, &mut out);
        } else {
            proc.process_frame(&work, sample_rate, &mut out);
        }
        all.extend_from_slice(&out);
    }
    let mut produced = if all.len() > warmup {
        all.split_off(warmup)
    } else {
        Vec::new()
    };
    produced.truncate(noise.len());
    let in_rms = crate::profile::frame_rms(noise);
    let out_rms = crate::profile::frame_rms(&produced);
    if in_rms <= 1e-9 {
        return None;
    }
    Some(crate::profile::linear_to_db(in_rms / out_rms.max(1e-9)))
}

#[derive(Debug, Clone)]
pub struct Fixture {
    pub name: String,
    pub clean: Vec<f32>,
    pub noisy: Vec<f32>,
    pub sample_rate: u32,
}

/// Load single noise-only WAV files named `noise-*.wav` from a fixture folder.
/// Used by the benchmark to report how much steady background noise the
/// pipeline removes with a trained profile.
pub fn load_noise_fixtures(dir: &Path) -> Result<Vec<(String, Vec<f32>, u32)>> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("failed to read fixture folder {}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("noise-")
                && p.extension().and_then(|e| e.to_str()) == Some("wav")
        })
        .collect();
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("noise")
            .to_string();
        let (samples, rate) = read_wav_mono(&path)?;
        out.push((name, samples, rate));
    }
    Ok(out)
}

/// Load `*-clean.wav` / `*-noisy.wav` pairs from a fixture folder.
pub fn load_fixtures(dir: &Path) -> Result<Vec<Fixture>> {
    let mut names: Vec<String> = Vec::new();
    for entry in std::fs::read_dir(dir)
        .with_context(|| format!("failed to read fixture folder {}", dir.display()))?
        .flatten()
    {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("wav") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(base) = stem.strip_suffix("-clean") {
            names.push(base.to_string());
        }
    }
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let clean_path = dir.join(format!("{name}-clean.wav"));
        let noisy_path = dir.join(format!("{name}-noisy.wav"));
        if !noisy_path.exists() {
            continue;
        }
        let (clean, rate) = read_wav_mono(&clean_path)?;
        let (noisy, rate2) = read_wav_mono(&noisy_path)?;
        if rate != rate2 {
            return Err(anyhow!(
                "fixture {} sample rates differ ({} vs {})",
                name,
                rate,
                rate2
            ));
        }
        out.push(Fixture {
            name,
            clean,
            noisy,
            sample_rate: rate,
        });
    }
    if out.is_empty() {
        return Err(anyhow!(
            "no *-clean.wav / *-noisy.wav fixture pairs found in {}",
            dir.display()
        ));
    }
    Ok(out)
}

/// Deterministic built-in synthetic fixture used when no fixture folder exists.
pub fn synthetic_fixture(seconds: f32, sample_rate: u32) -> Fixture {
    // Guard against zero/huge sample rates and NaN durations from CLI args.
    let sample_rate = sample_rate.clamp(8000, 192_000);
    let seconds = if seconds.is_finite() { seconds.clamp(0.5, 30.0) } else { 4.0 };
    let n = ((seconds * sample_rate as f32) as usize).max(8192);
    let mut state = 0x1234_5678u32;
    let mut clean = Vec::with_capacity(n);
    let mut noisy = Vec::with_capacity(n);
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / sample_rate as f32;
        // Pitch contour 120-180 Hz with syllable amplitude envelope.
        let f0 = 140.0 + 25.0 * (2.0 * std::f32::consts::PI * 0.7 * t).sin();
        phase += 2.0 * std::f32::consts::PI * f0 / sample_rate as f32;
        let syllable = 0.55 + 0.45 * (2.0 * std::f32::consts::PI * 2.2 * t).sin();
        let source = if phase.sin() > 0.0 { phase.sin().powf(2.0) } else { 0.0 };
        let mut s = 0.0f32;
        // First three harmonics with vowel-like weights are cheap formant-like content.
        for (h, w) in [(1.0f32, 0.5f32), (2.0, 0.32), (3.0, 0.24), (4.0, 0.12), (5.0, 0.08)] {
            s += w * (phase * h).sin();
        }
        clean.push(0.28 * syllable * (if source > 0.0 { 1.0 } else { 0.0 }) * s);
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let white = ((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.09;
        let hum = 0.025 * (2.0 * std::f32::consts::PI * 100.0 * t).sin();
        noisy.push(clean[i] + white + hum);
    }
    Fixture {
        name: "synthetic".to_string(),
        clean,
        noisy,
        sample_rate,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BenchMode {
    Generic,
    Enrolled,
}

impl BenchMode {
    fn label(self) -> &'static str {
        match self {
            BenchMode::Generic => "generic",
            BenchMode::Enrolled => "enrolled",
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// One measured fixture/mode result.
struct BenchRow {
    fixture: String,
    sample_rate: u32,
    mode: BenchMode,
    trained_frames: usize,
    outcome: BenchOutcome,
}

/// Noise-only attenuation check using the enrolled profile of the first fixture.
struct NoiseRow {
    fixture: String,
    sample_rate: u32,
    trained_frames: usize,
    reduction_db: f32,
}

struct BenchData {
    fixture_count: usize,
    rows: Vec<BenchRow>,
    noise_rows: Vec<NoiseRow>,
}

fn collect_bench_data(dir: Option<&Path>, seconds: f32) -> Result<BenchData> {
    let seconds = if seconds.is_finite() { seconds } else { 4.0 };
    let noise_dir: Option<PathBuf> = match dir {
        Some(d) => Some(d.to_path_buf()),
        None => {
            let default_dir = PathBuf::from("fixtures");
            default_dir.is_dir().then_some(default_dir)
        }
    };
    let fixtures = match dir {
        Some(d) => load_fixtures(d)?,
        None => match &noise_dir {
            Some(d) => load_fixtures(d)?,
            None => vec![synthetic_fixture(seconds.clamp(1.0, 30.0), 16_000)],
        },
    };
    let cfg = Config {
        isolation: 1.0,
        auto_level: false,
        presence: false,
        ..Config::default()
    };
    let mut rows: Vec<BenchRow> = Vec::new();
    let mut enrolled_profile: Option<(VoiceProfile, usize)> = None;
    for fx in &fixtures {
        let outcome = run_pipeline(&fx.clean, &fx.noisy, fx.sample_rate, cfg.clone());
        rows.push(BenchRow {
            fixture: fx.name.clone(),
            sample_rate: fx.sample_rate,
            mode: BenchMode::Generic,
            trained_frames: 0,
            outcome,
        });
        // Isolation needs a trained voice profile. Train on the clean fixture
        // with the exact enrollment path, then process the noisy mixture.
        let profile = train_profile_from_clean(&fx.clean, fx.sample_rate, &cfg);
        let trained_frames = profile.me_count as usize;
        let outcome = run_pipeline_with_profile(
            &fx.clean,
            &fx.noisy,
            fx.sample_rate,
            cfg.clone(),
            profile.clone(),
        );
        rows.push(BenchRow {
            fixture: fx.name.clone(),
            sample_rate: fx.sample_rate,
            mode: BenchMode::Enrolled,
            trained_frames,
            outcome,
        });
        if enrolled_profile.is_none() {
            enrolled_profile = Some((profile, trained_frames));
        }
    }
    // Noise-only clips: report how much the enrolled gate attenuates steady
    // background noise (a positive dB value means quieter output).
    let mut noise_rows = Vec::new();
    if let (Some(d), Some((profile, trained_frames))) = (&noise_dir, &enrolled_profile) {
        if let Ok(noise_fixtures) = load_noise_fixtures(d) {
            for (name, samples, rate) in noise_fixtures {
                if let Some(reduction_db) = measure_noise_reduction(
                    &samples,
                    rate,
                    cfg.clone(),
                    Some(profile.clone()),
                ) {
                    noise_rows.push(NoiseRow {
                        fixture: name,
                        sample_rate: rate,
                        trained_frames: *trained_frames,
                        reduction_db,
                    });
                }
            }
        }
    }
    Ok(BenchData {
        fixture_count: fixtures.len(),
        rows,
        noise_rows,
    })
}

fn csv_field(s: &str) -> String {
    if s.contains(',') || s.contains('"') || s.contains('\n') || s.contains('\r') {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// Entry point for the `bench` subcommand.
pub fn run_bench(dir: Option<&Path>, json: bool, seconds: f32) -> Result<()> {
    let data = collect_bench_data(dir, seconds)?;
    if json {
        let mut rows = Vec::new();
        for r in &data.rows {
            let o = &r.outcome;
            rows.push(format!(
                "{{\"fixture\":\"{}\",\"mode\":\"{}\",\"trained_frames\":{},\"sample_rate\":{},\"frames\":{},\"si_sdr_db\":{:.2},\"si_sdr_improvement_db\":{:.2},\"snr_db\":{:.2},\"snr_improvement_db\":{:.2},\"seg_snr_db\":{:.2},\"stoi\":{:.3},\"noisy_stoi\":{:.3},\"avg_frame_us\":{:.1},\"frame_us_p50\":{:.1},\"frame_us_p95\":{:.1},\"frame_us_max\":{:.1},\"cpu_percent\":{:.2}}}",
                json_escape(&r.fixture),
                r.mode.label(),
                r.trained_frames,
                r.sample_rate,
                o.frames,
                o.metrics.si_sdr_db,
                o.metrics.si_sdr_improvement_db,
                o.metrics.snr_db,
                o.metrics.snr_improvement_db,
                o.metrics.seg_snr_db,
                o.metrics.stoi,
                o.noisy_stoi,
                o.avg_frame_us,
                o.frame_us_p50,
                o.frame_us_p95,
                o.frame_us_max,
                o.cpu_percent
            ));
        }
        for n in &data.noise_rows {
            rows.push(format!(
                "{{\"fixture\":\"{}\",\"mode\":\"noise-only\",\"trained_frames\":{},\"sample_rate\":{},\"noise_suppression_db\":{:.2}}}",
                json_escape(&n.fixture),
                n.trained_frames,
                n.sample_rate,
                n.reduction_db
            ));
        }
        println!("[{}]", rows.join(",\n "));
    } else {
        println!(
            "{:<16} {:<9} {:>9} {:>9} {:>8} {:>8} {:>7} {:>7} {:>9} {:>7} {:>7}",
            "fixture", "mode", "SI-SDR", "dSI-SDR", "SNR", "dSNR", "SegSNR", "STOI", "noisySTOI", "us/frame", "p95us"
        );
        for r in &data.rows {
            let o = &r.outcome;
            println!(
                "{:<16} {:<9} {:>9.2} {:>9.2} {:>8.2} {:>8.2} {:>7.2} {:>7.3} {:>9.3} {:>7.1} {:>7.1}",
                r.fixture,
                r.mode.label(),
                o.metrics.si_sdr_db,
                o.metrics.si_sdr_improvement_db,
                o.metrics.snr_db,
                o.metrics.snr_improvement_db,
                o.metrics.seg_snr_db,
                o.metrics.stoi,
                o.noisy_stoi,
                o.avg_frame_us,
                o.frame_us_p95
            );
        }
        for n in &data.noise_rows {
            println!(
                "{:<16} {:<9} {:>9.2} dB noise-only attenuation (enrolled profile of the first fixture, {} frames)",
                n.fixture, "noise-only", n.reduction_db, n.trained_frames
            );
        }
        let avg_cpu: f32 = data.rows.iter().map(|r| r.outcome.cpu_percent).sum::<f32>()
            / data.rows.len().max(1) as f32;
        let avg_us: f32 = data.rows.iter().map(|r| r.outcome.avg_frame_us).sum::<f32>()
            / data.rows.len().max(1) as f32;
        println!(
            "\n{} fixture(s) x 2 modes (generic untrained, enrolled on the clean voice), {:.1} us/frame average, {:.2}% of one core during processing.",
            data.fixture_count,
            avg_us,
            avg_cpu
        );
        println!("PESQ is not bundled (ITU-T P.862 licensing); use an external PESQ tool if required.");
    }
    Ok(())
}

/// CSV form of the benchmark for spreadsheets and CI artifacts. One row per
/// fixture/mode plus one `noise-only` row per noise clip (see `noise_suppression_db`).
pub fn run_bench_csv(dir: Option<&Path>, seconds: f32) -> Result<String> {
    let data = collect_bench_data(dir, seconds)?;
    let mut out = String::from(
        "fixture,mode,trained_frames,sample_rate,frames,si_sdr_db,si_sdr_improvement_db,snr_db,snr_improvement_db,seg_snr_db,stoi,noisy_stoi,avg_frame_us,frame_us_p50,frame_us_p95,frame_us_max,cpu_percent,noise_suppression_db\n",
    );
    for r in &data.rows {
        let o = &r.outcome;
        out.push_str(&format!(
            "{},{},{},{},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.3},{:.3},{:.1},{:.1},{:.1},{:.1},{:.2},\n",
            csv_field(&r.fixture),
            r.mode.label(),
            r.trained_frames,
            r.sample_rate,
            o.frames,
            o.metrics.si_sdr_db,
            o.metrics.si_sdr_improvement_db,
            o.metrics.snr_db,
            o.metrics.snr_improvement_db,
            o.metrics.seg_snr_db,
            o.metrics.stoi,
            o.noisy_stoi,
            o.avg_frame_us,
            o.frame_us_p50,
            o.frame_us_p95,
            o.frame_us_max,
            o.cpu_percent
        ));
    }
    for n in &data.noise_rows {
        // Columns 5..17 are blank for noise-only rows; column 18 holds the dB value.
        out.push_str(&format!(
            "{},noise-only,{},{}{}{:.2}\n",
            csv_field(&n.fixture),
            n.trained_frames,
            n.sample_rate,
            ",".repeat(14),
            n.reduction_db
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, rate: u32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                0.4 * (2.0 * std::f32::consts::PI * 220.0 * i as f32 / rate as f32).sin()
            })
            .collect()
    }

    #[test]
    fn json_escape_handles_quotes_and_controls() {
        assert_eq!(json_escape("a\"b\\c\nd\u{1}"), "a\\\"b\\\\c\\nd\\u0001");
    }

    #[test]
    fn si_sdr_is_high_for_perfect_and_low_for_noisy() {
        let rate = 16_000;
        let clean = tone(rate as usize, rate);
        let perfect = si_sdr(&clean, &clean);
        assert!(perfect > 50.0, "perfect SI-SDR was {perfect}");
        let noisy: Vec<f32> = clean
            .iter()
            .enumerate()
            .map(|(i, &s)| s + 0.15 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0))
            .collect();
        let degraded = si_sdr(&clean, &noisy);
        assert!(degraded < perfect - 10.0, "degraded SI-SDR was {degraded}");
        assert_eq!(si_sdr(&[0.0; 10], &[0.0; 10]), 0.0);
        assert!(si_sdr(&clean, &vec![0.0; clean.len()]) < -50.0);
    }

    #[test]
    fn stoi_prefers_clean_over_noisy_and_ranges_zero_to_one() {
        let rate = 16_000;
        // Speech-like amplitude modulation gives the per-band envelopes real
        // frame-to-frame variation (a steady sine is nearly constant).
        let clean: Vec<f32> = tone(rate as usize, rate)
            .into_iter()
            .enumerate()
            .map(|(i, s)| {
                let t = i as f32 / rate as f32;
                s * (0.55 + 0.45 * (2.0 * std::f32::consts::PI * 3.0 * t).sin())
            })
            .collect();
        let mut state = 0x9e37_79b9u32;
        let noisy: Vec<f32> = clean
            .iter()
            .map(|&s| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                s + ((state >> 8) as f32 / 16_777_216.0 - 0.5) * 0.6
            })
            .collect();
        let clean_score = stoi(&clean, &clean, rate);
        let noisy_score = stoi(&clean, &noisy, rate);
        assert!(clean_score > 0.95, "clean STOI {clean_score}");
        assert!(noisy_score < clean_score, "noisy {noisy_score} vs clean {clean_score}");
        assert!((0.0..=1.0).contains(&noisy_score));
    }

    #[test]
    fn benchmark_pipeline_runs_and_reports_metrics() {
        let fx = synthetic_fixture(1.5, 16_000);
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let out = run_pipeline(&fx.clean, &fx.noisy, fx.sample_rate, cfg);
        assert!(out.frames > 10);
        assert!(out.metrics.si_sdr_db.is_finite());
        assert!(out.metrics.stoi.is_finite());
        assert!(out.avg_frame_us > 0.0);
        // With the zero pre-roll (768 samples) the pipeline processes more
        // frames, drops the warm-up output, and emits one hop per remaining
        // frame; its output is still at most one FFT frame shorter than input.
        let warmup = 1024 - 256;
        let expected_frames = ((warmup + fx.noisy.len() - 1024) / 256 + 1) as u64;
        assert_eq!(out.frames, expected_frames);
        assert_eq!(out.output.len(), out.frames as usize * 256 - warmup);
        assert!(out.output.len() <= fx.noisy.len());
        assert!(out.output.len() >= fx.noisy.len() - 1024);
    }

    #[test]
    fn enrolled_profile_separates_own_voice_from_others() {
        let dir = Path::new("fixtures");
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let (own, rate) = read_wav_mono(&dir.join("speech-a-room-clean.wav")).unwrap();
        let (other, _) = read_wav_mono(&dir.join("speech-b-tv-clean.wav")).unwrap();
        let (room, _) = read_wav_mono(&dir.join("noise-room.wav")).unwrap();
        let profile = train_profile_from_clean(&own, rate, &cfg);
        assert!(profile.is_trained(), "clean fixture should enroll a trained profile");
        let gain_db = |samples: &[f32]| -> f32 {
            let run = run_pipeline_with_profile(samples, samples, rate, cfg.clone(), profile.clone());
            crate::profile::linear_to_db(
                crate::profile::frame_rms(&run.output) / crate::profile::frame_rms(samples).max(1e-9),
            )
        };
        let own_gain = gain_db(&own);
        let other_gain = gain_db(&other);
        let room_gain = gain_db(&room);
        // Passthrough (isolation = 0) already loses ~1.6 dB on this fixture
        // because of the rumble high-pass and frame edges, so own voice must
        // stay close to that baseline rather than being gated further.
        assert!(own_gain > -3.0, "own voice should pass nearly untouched, got {own_gain:.1} dB");
        assert!(
            own_gain - other_gain > 8.0,
            "another voice should be at least 8 dB below own voice: own={own_gain:.1} dB other={other_gain:.1} dB"
        );
        assert!(
            own_gain - room_gain > 8.0,
            "background noise should be at least 8 dB below own voice: own={own_gain:.1} dB room={room_gain:.1} dB"
        );
    }

    #[test]
    fn enrolled_profile_improves_quality_on_speech_fixtures() {
        let dir = Path::new("fixtures");
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        for name in ["speech-a-room", "speech-a-white", "speech-b-tv"] {
            let (clean, rate) = read_wav_mono(&dir.join(format!("{name}-clean.wav"))).unwrap();
            let (noisy, _) = read_wav_mono(&dir.join(format!("{name}-noisy.wav"))).unwrap();
            let profile = train_profile_from_clean(&clean, rate, &cfg);
            let run = run_pipeline_with_profile(&clean, &noisy, rate, cfg.clone(), profile);
            assert!(
                run.metrics.snr_improvement_db > 0.0,
                "{name}: enrolled isolation must improve SNR, got {:.2} dB",
                run.metrics.snr_improvement_db
            );
            // Against competing speech (TV babble) the enrolled gate must beat
            // the untrained path on every quality measure, not just SNR.
            if name == "speech-b-tv" {
                let generic = run_pipeline(&clean, &noisy, rate, cfg.clone());
                assert!(
                    run.metrics.si_sdr_improvement_db > generic.metrics.si_sdr_improvement_db,
                    "b-tv: enrolled dSI-SDR {:.2} should beat generic {:.2}",
                    run.metrics.si_sdr_improvement_db,
                    generic.metrics.si_sdr_improvement_db
                );
                assert!(
                    run.metrics.snr_improvement_db > generic.metrics.snr_improvement_db,
                    "b-tv: enrolled dSNR {:.2} should beat generic {:.2}",
                    run.metrics.snr_improvement_db,
                    generic.metrics.snr_improvement_db
                );
                assert!(
                    run.metrics.stoi > generic.metrics.stoi,
                    "b-tv: enrolled STOI {:.3} should beat generic {:.3}",
                    run.metrics.stoi,
                    generic.metrics.stoi
                );
            }
        }
    }

    #[test]
    fn enrolled_pipeline_preserves_own_voice_level() {
        let dir = Path::new("fixtures");
        let base_cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let (own, rate) = read_wav_mono(&dir.join("speech-a-room-clean.wav")).unwrap();
        let profile = train_profile_from_clean(&own, rate, &base_cfg);
        let enrolled = run_pipeline_with_profile(&own, &own, rate, base_cfg.clone(), profile.clone());
        let passthrough = run_pipeline_with_profile(
            &own,
            &own,
            rate,
            Config { isolation: 0.0, ..base_cfg },
            profile,
        );
        let enrolled_gain = crate::profile::linear_to_db(
            crate::profile::frame_rms(&enrolled.output) / crate::profile::frame_rms(&own).max(1e-9),
        );
        let baseline_gain = crate::profile::linear_to_db(
            crate::profile::frame_rms(&passthrough.output) / crate::profile::frame_rms(&own).max(1e-9),
        );
        assert!(
            enrolled_gain > baseline_gain - 1.0,
            "enrolled own-voice gain {enrolled_gain:.2} dB should stay within 1 dB of the {baseline_gain:.2} dB passthrough baseline"
        );
    }

    #[test]
    #[ignore]
    fn debug_pipeline_trace_on_fixture() {
        for fixture in ["speech-a-room", "speech-a-white", "speech-b-tv"] {
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let dir = Path::new("fixtures");
        println!("=== {fixture} ===");
        let (clean, rate) = read_wav_mono(&dir.join(format!("{fixture}-clean.wav"))).unwrap();
        let (noisy, _) = read_wav_mono(&dir.join(format!("{fixture}-noisy.wav"))).unwrap();
        let profile = train_profile_from_clean(&clean, rate, &cfg);
        let mut proc = Processor::new(cfg.clone(), profile);
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        let mut frame = vec![0.0f32; fft_len];
        let mut out = vec![0.0f32; hop];
        let mut rows: Vec<[f32; 13]> = Vec::new();
        let mut i = 0usize;
        while i + fft_len <= noisy.len() {
            frame.copy_from_slice(&noisy[i..i + fft_len]);
            let clean_rms = crate::profile::frame_rms(&clean[i..i + fft_len.min(clean.len().saturating_sub(i))]);
            let noisy_rms = crate::profile::frame_rms(&frame);
            proc.process_frame(&frame, rate, &mut out);
            let out_rms = crate::profile::frame_rms(&out);
            let n = proc.noise_snapshot();
            rows.push([
                crate::profile::linear_to_db(clean_rms),
                crate::profile::linear_to_db(noisy_rms),
                crate::profile::linear_to_db(out_rms),
                proc.last_profile_score,
                proc.last_voice_prob,
                proc.last_isolation_gain,
                proc.last_profile_gain,
                n.mean_gate,
                proc.last_vad,
                proc.last_noise_dbfs,
                proc.last_noise_gate,
                proc.last_transient_gain,
                proc.last_output_gain,
            ]);
            i += hop;
        }
        let mut speech = vec![0.0f32; 13];
        let mut pause = vec![0.0f32; 13];
        let mut ns = 0usize;
        let mut np = 0usize;
        let mut sp_gain = 0.0f32;
        let mut pa_gain = 0.0f32;
        for r in &rows {
            let gain_db = r[2] - r[1];
            if r[0] > -25.0 {
                for k in 0..13 { speech[k] += r[k]; }
                ns += 1;
                sp_gain += gain_db;
            } else if r[0] < -45.0 {
                for k in 0..13 { pause[k] += r[k]; }
                np += 1;
                pa_gain += gain_db;
            }
        }
        println!("frames={} speech={} pause={}", rows.len(), ns, np);
        if ns > 0 {
            for v in speech.iter_mut() { *v /= ns as f32; }
            println!("speech: clean={:.1} noisy={:.1} out={:.1} score={:.2} p={:.2} iso_gain={:.2} profile_gain={:.2} band_gate={:.2} gain_db={:.1} | vad={:.2} noise_dbfs={:.1} frame_noise_gate={:.2} transient={:.2} out_gain={:.2}", speech[0], speech[1], speech[2], speech[3], speech[4], speech[5], speech[6], speech[7], sp_gain / ns as f32, speech[8], speech[9], speech[10], speech[11], speech[12]);
        }
        if np > 0 {
            for v in pause.iter_mut() { *v /= np as f32; }
            println!("pause : clean={:.1} noisy={:.1} out={:.1} score={:.2} p={:.2} iso_gain={:.2} profile_gain={:.2} band_gate={:.2} gain_db={:.1} | vad={:.2} noise_dbfs={:.1} frame_noise_gate={:.2} transient={:.2} out_gain={:.2}", pause[0], pause[1], pause[2], pause[3], pause[4], pause[5], pause[6], pause[7], pa_gain / np as f32, pause[8], pause[9], pause[10], pause[11], pause[12]);
        }
        }
    }

    #[test]
    #[ignore]
    fn debug_isolation_contrast() {
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let dir = Path::new("fixtures");
        let (clean_a, rate) = read_wav_mono(&dir.join("speech-a-room-clean.wav")).unwrap();
        let (clean_b, _) = read_wav_mono(&dir.join("speech-b-tv-clean.wav")).unwrap();
        let (noise_room, _) = read_wav_mono(&dir.join("noise-room.wav")).unwrap();
        let (noise_tv, _) = read_wav_mono(&dir.join("noise-tv.wav")).unwrap();
        let profile_a = train_profile_from_clean(&clean_a, rate, &cfg);
        let profile_b = train_profile_from_clean(&clean_b, rate, &cfg);
        let passthrough = Config { isolation: 0.0, ..cfg.clone() };
        let base = run_pipeline_with_profile(&clean_a, &clean_a, rate, passthrough, profile_a.clone());
        println!(
            "isolation=0 on own A: gain={:.1} dB (highpass/presence baseline)",
            crate::profile::linear_to_db(crate::profile::frame_rms(&base.output) / crate::profile::frame_rms(&clean_a).max(1e-9))
        );
        for (pname, profile, own, other) in [
            ("A", &profile_a, &clean_a, &clean_b),
            ("B", &profile_b, &clean_b, &clean_a),
        ] {
            for (name, samples) in [
                ("own", own),
                ("other", other),
                ("noise-room", &noise_room),
                ("noise-tv", &noise_tv),
            ] {
                let run = run_pipeline_with_profile(samples, samples, rate, cfg.clone(), profile.clone());
                let in_rms = crate::profile::frame_rms(samples);
                let out_rms = crate::profile::frame_rms(&run.output);
                println!(
                    "profile {pname} on {name}: gain={:.1} dB (in={:.1} dBFS out={:.1} dBFS)",
                    crate::profile::linear_to_db(out_rms / in_rms.max(1e-9)),
                    crate::profile::linear_to_db(in_rms),
                    crate::profile::linear_to_db(out_rms)
                );
            }
        }
    }

    #[test]
    #[ignore]
    fn debug_enrolled_scores_on_fixtures() {
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let dir = Path::new("fixtures");
        let (clean, rate) = read_wav_mono(&dir.join("speech-a-room-clean.wav")).unwrap();
        let (noisy, _) = read_wav_mono(&dir.join("speech-a-room-noisy.wav")).unwrap();
        let (other, _) = read_wav_mono(&dir.join("speech-b-tv-clean.wav")).unwrap();
        let (noise, _) = read_wav_mono(&dir.join("noise-room.wav")).unwrap();
        let profile = train_profile_from_clean(&clean, rate, &cfg);
        println!(
            "profile: me={} var={:?} pitch_n={} pitch_mean={} range={:?} report={}",
            profile.me_count,
            profile.me_var.iter().sum::<f32>() / profile.me_var.len() as f32,
            profile.me_pitch_n,
            profile.me_pitch_mean,
            profile.pitch_range(),
            profile.calibration_report()
        );
        let mut proc = Processor::new(cfg.clone(), profile.clone());
        let fft_len = proc.fft_len();
        let hop = proc.hop();
        let summarize = |name: &str, samples: &[f32], proc: &mut Processor| {
            let mut scores = Vec::new();
            let mut spectral = Vec::new();
            let mut dme = Vec::new();
            let mut dmah = Vec::new();
            let mut pitches = 0;
            let mut in_range = 0;
            let (pmin, pmax) = profile.pitch_range();
            let mut i = 0usize;
            let mut count = 0usize;
            while i + fft_len <= samples.len() && count < 400 {
                if let Some((feat, pitch)) = proc.extract_learning_frame(&samples[i..i + fft_len], rate) {
                    let b = profile.score_breakdown(&feat, pitch);
                    scores.push(b.score);
                    spectral.push(b.spectral);
                    dme.push(b.distance_me);
                    let mah: f32 = feat
                        .iter()
                        .zip(profile.me_mean.iter())
                        .zip(profile.me_var.iter())
                        .map(|((f, m), v)| (f - m) * (f - m) / v.clamp(0.04, 4.0))
                        .sum::<f32>()
                        / feat.len() as f32;
                    dmah.push(mah.sqrt());
                    if let Some(p) = pitch {
                        pitches += 1;
                        if p >= pmin && p <= pmax {
                            in_range += 1;
                        }
                    }
                }
                i += hop;
                count += 1;
            }
            for v in [&mut scores, &mut spectral, &mut dme, &mut dmah] {
                v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            }
            let n = scores.len();
            if n > 0 {
                println!(
                    "{name}: n={n} score p10={:.2} p50={:.2} p90={:.2} mean={:.3} | spectral p10={:.2} p50={:.2} p90={:.2} | d_me p50={:.2} | d_mah p10={:.2} p50={:.2} p90={:.2} | pitched={pitches} in_range={in_range}",
                    scores[n / 10], scores[n / 2], scores[n * 9 / 10],
                    scores.iter().sum::<f32>() / n as f32,
                    spectral[n / 10], spectral[n / 2], spectral[n * 9 / 10],
                    dme[n / 2],
                    dmah[n / 10], dmah[n / 2], dmah[n * 9 / 10]
                );
            }
        };
        summarize("clean-a", &clean, &mut proc);
        summarize("noisy-a", &noisy, &mut proc);
        summarize("clean-b", &other, &mut proc);
        summarize("noise-room", &noise, &mut proc);
        let (noisy_b, _) = read_wav_mono(&dir.join("speech-b-tv-noisy.wav")).unwrap();
        let profile_b = train_profile_from_clean(&other, rate, &cfg);
        println!("profile-b: range={:?} report={}", profile_b.pitch_range(), profile_b.calibration_report());
        let mut proc_b = Processor::new(cfg.clone(), profile_b.clone());
        let mut learn_b = |name: &str, samples: &[f32]| {
            let mut scores = Vec::new();
            let mut pitches = 0usize;
            let (pmin, pmax) = profile_b.pitch_range();
            let mut in_range = 0usize;
            let mut i = 0usize;
            while i + fft_len <= samples.len() {
                if let Some((feat, pitch)) = proc_b.extract_learning_frame(&samples[i..i + fft_len], rate) {
                    let b = profile_b.score_breakdown(&feat, pitch);
                    scores.push(b.spectral * if pitch.is_some() { 1.0 } else { 0.0 });
                    scores.pop();
                    scores.push(b.score);
                    if let Some(p) = pitch { pitches += 1; if p >= pmin && p <= pmax { in_range += 1; } }
                }
                i += hop;
            }
            scores.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let n = scores.len();
            if n > 0 {
                println!("{name}: n={n} score p10={:.2} p50={:.2} p90={:.2} mean={:.3} pitched={pitches} in_range={in_range}", scores[n / 10], scores[n / 2], scores[n * 9 / 10], scores.iter().sum::<f32>() / n as f32);
            }
        };
        learn_b("clean-b2", &other);
        learn_b("noisy-b-tv", &noisy_b);
        learn_b("clean-a-vs-b", &clean);
    }

    #[test]
    fn frame_time_percentiles_are_ordered_and_finite() {
        let fx = synthetic_fixture(1.0, 16_000);
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let out = run_pipeline(&fx.clean, &fx.noisy, fx.sample_rate, cfg);
        for v in [out.avg_frame_us, out.frame_us_p50, out.frame_us_p95, out.frame_us_max] {
            assert!(v.is_finite() && v > 0.0, "frame timing {v}");
        }
        assert!(out.frame_us_p50 <= out.frame_us_p95, "p50 {} > p95 {}", out.frame_us_p50, out.frame_us_p95);
        assert!(out.frame_us_p95 <= out.frame_us_max, "p95 {} > max {}", out.frame_us_p95, out.frame_us_max);
    }

    #[test]
    fn synthetic_fixture_clamps_bad_rate_and_duration() {
        let fx = synthetic_fixture(f32::NAN, 0);
        assert_eq!(fx.sample_rate, 8000);
        assert!(fx.clean.len() >= 8192);
        assert!(fx.clean.iter().all(|v| v.is_finite()));
        assert!(fx.noisy.iter().all(|v| v.is_finite()));
        let huge = synthetic_fixture(1e9, 1_000_000);
        assert_eq!(huge.sample_rate, 192_000);
        assert_eq!(huge.clean.len(), 30 * 192_000);
    }

    #[test]
    fn noise_only_reduction_is_positive_for_trained_profile() {
        let dir = Path::new("fixtures");
        let noise = match load_noise_fixtures(dir) {
            Ok(n) if !n.is_empty() => n,
            _ => return,
        };
        let cfg = Config {
            isolation: 1.0,
            auto_level: false,
            presence: false,
            ..Config::default()
        };
        let (clean, rate) = read_wav_mono(&dir.join("speech-a-room-clean.wav")).unwrap();
        let profile = train_profile_from_clean(&clean, rate, &cfg);
        let (name, samples, noise_rate) = &noise[0];
        assert!(name.starts_with("noise-"));
        let trained = measure_noise_reduction(samples, *noise_rate, cfg.clone(), Some(profile))
            .expect("long enough noise clip");
        let generic = measure_noise_reduction(samples, *noise_rate, cfg, None).unwrap();
        // Both paths suppress steady noise via the adaptive band gates; the
        // enrolled path adds the profile/frame gate on top.
        assert!(trained.is_finite() && trained > 5.0, "trained noise attenuation {trained:.2} dB");
        assert!(generic.is_finite() && generic > 0.0, "generic noise attenuation {generic:.2} dB");
        assert!(
            trained >= generic - 0.5,
            "trained attenuation {trained:.2} dB should not trail generic {generic:.2} dB"
        );
        // Too-short clips and silence return None instead of a bogus number.
        assert!(measure_noise_reduction(&[0.0; 10], 16_000, Config::default(), None).is_none());
        let silence = vec![0.0f32; 32_000];
        assert!(measure_noise_reduction(&silence, 16_000, Config::default(), None).is_none());
    }

    #[test]
    fn bench_csv_has_consistent_columns_and_noise_rows() {
        let dir = Path::new("fixtures");
        if !dir.join("speech-a-room-clean.wav").exists() {
            return;
        }
        let csv = run_bench_csv(Some(dir), 1.0).unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert!(lines[0].starts_with("fixture,mode,trained_frames,sample_rate,frames,"));
        assert!(lines[0].ends_with("noise_suppression_db"));
        assert!(lines.len() >= 7, "header + 6 fixture rows + noise rows: {}", lines.len());
        for line in &lines {
            assert_eq!(line.split(',').count(), 18, "bad column count: {line}");
        }
        assert!(lines.iter().any(|l| l.starts_with("speech-a-room,generic,")));
        assert!(lines.iter().any(|l| l.starts_with("speech-a-room,enrolled,")));
        assert!(lines.iter().any(|l| l.starts_with("noise-") && l.contains("noise-only")));
    }
}
