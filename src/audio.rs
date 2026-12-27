use crate::dsp::Processor;
use crate::profile::{read_wav_mono, write_wav_mono, VoiceProfile};
use crate::{Cli, SharedState};
use anyhow::{anyhow, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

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
        let channels_ok = cfg.channels() >= 1;
        if !channels_ok { continue; }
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
        cpal::SampleFormat::I16 => 80,
        cpal::SampleFormat::U16 => 60,
        _ => 10,
    };
    rate_score + fmt_score
}

pub fn enroll(input: Option<&str>, profile: &mut VoiceProfile, seconds: u32, sample_out: Option<PathBuf>) -> Result<()> {
    let host = cpal::default_host();
    let device = pick_input(&host, input)?;
    let name = device.name().unwrap_or_else(|_| "<unknown>".into());
    let sup = supported_config_for_input(&device)?;
    let cfg = sup.config();
    let sample_rate = cfg.sample_rate.0;
    let channels = cfg.channels as usize;

    println!("Enrolling from input: {} ({} Hz, {} ch)", name, sample_rate, channels);
    println!("Speak normally for {} seconds. Try different distances/angles so the profile is robust.", seconds);
    println!("Recording starts in 2 seconds...");
    std::thread::sleep(Duration::from_secs(2));
    println!("Recording...");

    let captured: Arc<Mutex<Vec<f32>>> = Arc::new(Mutex::new(Vec::with_capacity(sample_rate as usize * seconds as usize)));
    let captured_cb = captured.clone();
    let err_fn = |e| eprintln!("[Microphone Utilities] input stream error: {}", e);

    let stream = match sup.sample_format() {
        cpal::SampleFormat::F32 => device.build_input_stream(&cfg, move |data: &[f32], _| push_mono(data, channels, &captured_cb), err_fn, None)?,
        cpal::SampleFormat::I16 => device.build_input_stream(&cfg, move |data: &[i16], _| { let v: Vec<f32> = data.iter().map(|&s| s as f32 / i16::MAX as f32).collect(); push_mono(&v, channels, &captured_cb); }, err_fn, None)?,
        cpal::SampleFormat::U16 => device.build_input_stream(&cfg, move |data: &[u16], _| { let v: Vec<f32> = data.iter().map(|&s| (s as f32 / u16::MAX as f32) * 2.0 - 1.0).collect(); push_mono(&v, channels, &captured_cb); }, err_fn, None)?,
        fmt => return Err(anyhow!("unsupported sample format: {:?}", fmt)),
    };
    stream.play()?;
    std::thread::sleep(Duration::from_secs(seconds as u64));
    drop(stream);

    let mono = captured.lock().clone();
    if mono.is_empty() {
        return Err(anyhow!("no audio captured"));
    }
    println!("Captured {} samples ({:.1}s). Learning profile...", mono.len(), mono.len() as f32 / sample_rate as f32);

    // Optionally save the raw sample
    if let Some(out) = sample_out {
        write_wav_mono(&out, sample_rate, &mono)?;
        println!("Saved sample to {}", out.display());
    }

    // Learn
    let mut proc = Processor::new(crate::config::Config::default(), profile.clone());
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
    *profile = proc.profile;
    println!("Learned {} voiced frames.", learned);
    if learned < 50 {
        println!("Warning: very few voiced frames detected. Try speaking louder/closer and re-run enroll.");
    }
    Ok(())
}

fn push_mono(data: &[f32], channels: usize, out: &Arc<Mutex<Vec<f32>>>) {
    let mut g = out.lock();
    if channels <= 1 {
        g.extend_from_slice(data);
    } else {
        for frame in data.chunks(channels) {
            let sum: f32 = frame.iter().copied().sum();
            g.push(sum / frame.len() as f32);
        }
    }
}

/// Stateful fractional-sample linear resampler with continuous phase across chunks.
pub struct Resampler {
    step: f64, // input_rate / output_rate
    phase: f64, // position in input-sample units, in [0, step)
}

impl Resampler {
    pub fn new(input_rate: u32, output_rate: u32) -> Self {
        let step = input_rate as f64 / output_rate as f64;
        Self { step, phase: 0.0 }
    }

    /// Push one chunk of input samples, append resampled samples to `out`.
    pub fn push(&mut self, chunk: &[f32], out: &mut Vec<f32>) {
        if self.step == 1.0 {
            out.extend_from_slice(chunk);
            return;
        }
        let n = chunk.len() as f64;
        while self.phase + 1.0 < n {
            let i = self.phase as usize;
            let frac = (self.phase - i as f64) as f32;
            let a = chunk[i];
            let b = *chunk.get(i + 1).unwrap_or(&a);
            out.push(a + (b - a) * frac);
            self.phase += self.step;
        }
        self.phase -= n;
        if self.phase < 0.0 || self.phase >= self.step {
            self.phase = self.phase.rem_euclid(self.step);
        }
    }
}

/// Offline WAV -> WAV processing using the exact same DSP pipeline as live audio.
pub fn process_wav(
    in_path: &PathBuf,
    out_path: &PathBuf,
    profile: &VoiceProfile,
    config: crate::config::Config,
) -> Result<()> {
    let (mono, in_rate) = read_wav_mono(in_path)?;
    const WORK_RATE: u32 = 48000;
    let mut to_work = Resampler::new(in_rate, WORK_RATE);
    let mut work = Vec::with_capacity(mono.len());
    to_work.push(&mono, &mut work);
    if work.len() < 1024 {
        return Err(anyhow!("input WAV is too short"));
    }

    let mut proc = Processor::new(config, profile.clone());
    let fft_len = proc.fft_len();
    let hop = proc.hop();
    let mut input = vec![0.0f32; fft_len];
    let mut out_hop = vec![0.0f32; hop];
    let mut processed: Vec<f32> = Vec::with_capacity(work.len() + fft_len);

    let mut i = 0usize;
    while i + fft_len <= work.len() {
        input.copy_from_slice(&work[i..i + fft_len]);
        proc.process_frame(&input, WORK_RATE, &mut out_hop);
        processed.extend_from_slice(&out_hop);
        i += hop;
    }
    // Pad to original length at work rate, then resample back to input rate.
    processed.resize(work.len(), 0.0);
    let mut back = Resampler::new(WORK_RATE, in_rate);
    let mut output = Vec::with_capacity(mono.len());
    back.push(&processed, &mut output);
    output.resize(mono.len(), 0.0);
    write_wav_mono(out_path, in_rate, &output)?;

    println!(
        "Processed {} -> {} ({} Hz, {} frames, avg {:.1} us/frame, last voice_prob={:.2})",
        in_path.display(), out_path.display(), in_rate,
        proc.frames_processed, proc.avg_processing_us, proc.last_voice_prob
    );
    Ok(())
}

/// Run the live input->process->output loop.
pub fn run_live(cli: Cli, cfg: crate::config::Config, processor: Arc<Mutex<Processor>>, state: Arc<SharedState>) -> Result<()> {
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
    let out_sup = supported_config_for_output(&out_dev, in_rate, want_out_channels)?;
    let out_cfg = out_sup.config();
    let out_rate = out_cfg.sample_rate.0;
    let out_channels = out_cfg.channels as usize;

    eprintln!("[Microphone Utilities] input : {} ({} Hz, {} ch, {:?})", in_name, in_rate, in_channels, in_sup.sample_format());
    eprintln!("[Microphone Utilities] output: {} ({} Hz, {} ch, {:?})", out_name, out_rate, out_channels, out_sup.sample_format());
    if out_rate != in_rate {
        eprintln!("[Microphone Utilities] NOTE: input/output sample rates differ ({} vs {}). Basic linear resampling will be used.", in_rate, out_rate);
    }
    eprintln!("[Microphone Utilities] Tip: set --output to a virtual cable (e.g. 'CABLE Input' / VB-CABLE) and select that cable as your mic in apps.");

    // Ring buffer between input and output callbacks.
    let rb = Arc::new(Mutex::new(std::collections::VecDeque::<f32>::with_capacity(out_rate as usize)));
    let rb_in = rb.clone();
    let rb_out = rb.clone();

    // Processing state owned by input side
    let proc = processor.clone();
    let st_in = state.clone();
    let fft_len = proc.lock().fft_len();
    let hop = proc.lock().hop();
    let mut in_accum: Vec<f32> = Vec::with_capacity(fft_len * 2);
    let mut frame_buf: Vec<f32> = vec![0.0; fft_len];
    let mut hop_out: Vec<f32> = vec![0.0; hop];
    let mut resampler = Resampler::new(in_rate, out_rate);

    let err_fn = |e| eprintln!("[Microphone Utilities] stream error: {}", e);

    // Input stream: capture -> mono -> process -> push stereo (or mono) samples at input rate into ring
    let in_stream = match in_sup.sample_format() {
        cpal::SampleFormat::F32 => in_dev.build_input_stream(&in_cfg, move |data: &[f32], _| {
            handle_input(data, in_channels, &mut in_accum, fft_len, hop, &mut frame_buf, &mut hop_out, &proc, &st_in, in_rate, out_channels, &rb_in, &mut resampler);
        }, err_fn, None)?,
        cpal::SampleFormat::I16 => in_dev.build_input_stream(&in_cfg, move |data: &[i16], _| {
            let tmp: Vec<f32> = data.iter().map(|&s| s as f32 / i16::MAX as f32).collect();
            handle_input(&tmp, in_channels, &mut in_accum, fft_len, hop, &mut frame_buf, &mut hop_out, &proc, &st_in, in_rate, out_channels, &rb_in, &mut resampler);
        }, err_fn, None)?,
        cpal::SampleFormat::U16 => in_dev.build_input_stream(&in_cfg, move |data: &[u16], _| {
            let tmp: Vec<f32> = data.iter().map(|&s| (s as f32 / u16::MAX as f32) * 2.0 - 1.0).collect();
            handle_input(&tmp, in_channels, &mut in_accum, fft_len, hop, &mut frame_buf, &mut hop_out, &proc, &st_in, in_rate, out_channels, &rb_in, &mut resampler);
        }, err_fn, None)?,
        fmt => return Err(anyhow!("unsupported input sample format: {:?}", fmt)),
    };

    // Output stream: pop from ring buffer
    let out_stream = match out_sup.sample_format() {
        cpal::SampleFormat::F32 => out_dev.build_output_stream(&out_cfg, move |data: &mut [f32], _| {
            fill_output_f32(data, &rb_out);
        }, err_fn, None)?,
        cpal::SampleFormat::I16 => out_dev.build_output_stream(&out_cfg, move |data: &mut [i16], _| {
            fill_output_i16(data, &rb_out);
        }, err_fn, None)?,
        cpal::SampleFormat::U16 => out_dev.build_output_stream(&out_cfg, move |data: &mut [u16], _| {
            fill_output_u16(data, &rb_out);
        }, err_fn, None)?,
        fmt => return Err(anyhow!("unsupported output sample format: {:?}", fmt)),
    };

    in_stream.play()?;
    out_stream.play()?;

    // Status line
    let mut last_status = Instant::now();
    while state.running.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(100));
        let interval = if cli.stats { Duration::from_secs(1) } else { Duration::from_secs(5) };
        if last_status.elapsed() >= interval {
            let p = processor.lock();
            eprintln!(
                "[Microphone Utilities] voice_prob={:.2} rms={:.1} dBFS pitch={:?} gain={:.2}x peak={:.1} dBFS frames={} dsp={:.1} us/frame bypass={}",
                p.last_voice_prob, p.last_rms_dbfs, p.last_pitch.map(|x| x.round() as i32),
                p.last_output_gain, crate::profile::linear_to_db(p.last_peak),
                p.frames_processed, p.avg_processing_us, state.bypass.load(Ordering::Relaxed)
            );
            last_status = Instant::now();
        }
    }

    drop(in_stream);
    drop(out_stream);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn handle_input(
    data: &[f32],
    in_channels: usize,
    in_accum: &mut Vec<f32>,
    fft_len: usize,
    hop: usize,
    frame_buf: &mut Vec<f32>,
    hop_out: &mut Vec<f32>,
    proc: &Arc<Mutex<Processor>>,
    state: &Arc<SharedState>,
    in_rate: u32,
    out_channels: usize,
    rb: &Arc<Mutex<std::collections::VecDeque<f32>>>,
    resampler: &mut Resampler,
) {
    // Mix to mono and accumulate
    if in_channels <= 1 {
        in_accum.extend_from_slice(data);
    } else {
        for frame in data.chunks(in_channels) {
            let sum: f32 = frame.iter().copied().sum();
            in_accum.push(sum / frame.len() as f32);
        }
    }

    let bypass = state.bypass.load(Ordering::Relaxed);

    while in_accum.len() >= fft_len {
        // Copy frame
        frame_buf.copy_from_slice(&in_accum[..fft_len]);

        if bypass {
            // Pass through the hop portion unprocessed (mono)
            hop_out.copy_from_slice(&in_accum[..hop]);
        } else {
            let mut p = proc.lock();
            p.process_frame(frame_buf, in_rate, hop_out);
        }

        // Push to ring buffer as stereo (with presence widening) or mono, with resampling
        push_processed_to_rb(hop_out, out_channels, rb, resampler, proc, bypass);

        // Advance by hop
        in_accum.drain(..hop);
    }
}

#[allow(clippy::too_many_arguments)]
fn push_processed_to_rb(
    hop_out: &[f32],
    out_channels: usize,
    rb: &Arc<Mutex<std::collections::VecDeque<f32>>>,
    resampler: &mut Resampler,
    proc: &Arc<Mutex<Processor>>,
    bypass: bool,
) {
    let mut produced: Vec<f32> = Vec::with_capacity(hop_out.len() + 8);
    resampler.push(hop_out, &mut produced);

    // Stereo presence: slight decorrelation for "direct/front" feel.
    let (presence, voice_prob) = if bypass {
        (false, 0.0)
    } else {
        let p = proc.lock();
        (p.config.presence, p.last_voice_prob)
    };

    let mut g = rb.lock();
    for s in produced {
        if out_channels >= 2 {
            // Small Haas-like stereo widening: delay one side by 1 sample worth via simple phase offset
            // and a tiny complementary EQ feel approximated by mixing. Keep it subtle and mono-safe.
            let width = if presence { 0.08 * voice_prob } else { 0.0 };
            let l = (s * (1.0 + width)).clamp(-1.0, 1.0);
            let r = (s * (1.0 - width)).clamp(-1.0, 1.0);
            g.push_back(l);
            g.push_back(r);
            // fill any extra channels
            for _ in 2..out_channels {
                g.push_back(s);
            }
        } else {
            g.push_back(s);
        }
    }
    // Prevent unbounded growth if output stalls
    let max = 48000 * out_channels * 2;
    while g.len() > max {
        g.pop_front();
    }
}

fn fill_output_f32(data: &mut [f32], rb: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
    let mut g = rb.lock();
    for s in data.iter_mut() {
        *s = g.pop_front().unwrap_or(0.0);
    }
}

fn fill_output_i16(data: &mut [i16], rb: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
    let mut g = rb.lock();
    for s in data.iter_mut() {
        let v = g.pop_front().unwrap_or(0.0);
        *s = (v.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
    }
}

fn fill_output_u16(data: &mut [u16], rb: &Arc<Mutex<std::collections::VecDeque<f32>>>) {
    let mut g = rb.lock();
    for s in data.iter_mut() {
        let v = g.pop_front().unwrap_or(0.0);
        let u = ((v.clamp(-1.0, 1.0) * 0.5) + 0.5) * u16::MAX as f32;
        *s = u as u16;
    }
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
        assert_eq!(out.len(), input.len());
        for (a, b) in input.iter().zip(out.iter()) {
            assert!((a - b).abs() < 1e-6);
        }
    }

    #[test]
    fn resampler_changes_rate_without_drift() {
        let mut r = Resampler::new(48000, 44100);
        let mut out = Vec::new();
        let input = vec![0.5f32; 48000 * 2]; // 2 seconds @ 48k -> ~88200 @ 44.1k
        for chunk in input.chunks(256) {
            r.push(chunk, &mut out);
        }
        assert!(out.len() > 87000 && out.len() < 89000, "got {} output samples", out.len());
        assert!(out.iter().all(|&s| (s - 0.5).abs() < 1e-5));
    }
}
