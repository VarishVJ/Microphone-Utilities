//! Tiny self-contained quantized neural inference for optional neural voice
//! isolation and neural VAD.
//!
//! The models are compact int8 multi-layer perceptrons (`MUML1`) with
//! preallocated activations, so inference is allocation-free and safe to run on
//! the real-time audio thread. Built-in models are trained by
//! `scripts/train_ai_models.py`; `--ml-model` / `--vad-model` can load another
//! compatible model. Any load failure falls back to the DSP path.

use anyhow::{anyhow, bail, Context, Result};

pub const ML_INPUTS: usize = 30;
pub const ML_MASK_BANDS: usize = 24;
const MAGIC: &[u8; 8] = b"MUML1\0\0\0";

pub const BUILTIN_SPEAKER_MODEL: &[u8] = include_bytes!("../assets/models/speaker_mask.muml");
pub const BUILTIN_VAD_MODEL: &[u8] = include_bytes!("../assets/models/vad.muml");

#[derive(Debug, Clone)]
struct Layer {
    in_dim: usize,
    out_dim: usize,
    activation: u8,
    scale: f32,
    weights: Vec<i8>,
    biases: Vec<f32>,
}

/// Quantized feed-forward network with reusable activation buffers.
#[derive(Debug, Clone)]
pub struct NeuralNet {
    layers: Vec<Layer>,
    activations: Vec<Vec<f32>>,
    input_dim: usize,
    output_dim: usize,
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut h = crc32fast::Hasher::new();
    h.update(bytes);
    h.finalize()
}

fn read_u32(bytes: &[u8], at: &mut usize) -> Result<u32> {
    if *at + 4 > bytes.len() {
        bail!("truncated model header");
    }
    let v = u32::from_le_bytes(bytes[*at..*at + 4].try_into().unwrap());
    *at += 4;
    Ok(v)
}

fn read_f32(bytes: &[u8], at: &mut usize) -> Result<f32> {
    Ok(f32::from_bits(read_u32(bytes, at)?))
}

impl NeuralNet {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 16 || &bytes[..8] != MAGIC {
            bail!("not a MUML model (bad magic)");
        }
        if bytes.len() < 12 {
            bail!("truncated model");
        }
        let payload = &bytes[..bytes.len() - 4];
        let stored_crc = u32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap());
        if crc32(payload) != stored_crc {
            bail!("model checksum mismatch");
        }
        let mut at = 8usize;
        let layer_count = read_u32(bytes, &mut at)? as usize;
        let input_dim = read_u32(bytes, &mut at)? as usize;
        let hidden_dim = read_u32(bytes, &mut at)? as usize;
        let output_dim = read_u32(bytes, &mut at)? as usize;
        if at + 2 > payload.len() {
            bail!("truncated model header");
        }
        let act_hidden = bytes[at];
        let act_out = bytes[at + 1];
        at += 2;
        let scale_hidden = read_f32(bytes, &mut at)?;
        let scale_out = read_f32(bytes, &mut at)?;
        let dims = [layer_count, input_dim, output_dim, hidden_dim];
        if dims.iter().any(|&d| d == 0 || d > 512) || layer_count > 8 {
            bail!("unsupported model dimensions");
        }
        for (name, s) in [("hidden", scale_hidden), ("output", scale_out)] {
            if !s.is_finite() || s <= 0.0 || s > 1000.0 {
                bail!("invalid {name} weight scale");
            }
        }
        let mut layers = Vec::with_capacity(layer_count);
        let mut prev = input_dim;
        for layer_idx in 0..layer_count {
            let (out_dim, act, scale) = if layer_idx + 1 < layer_count {
                (hidden_dim, act_hidden, scale_hidden)
            } else {
                (output_dim, act_out, scale_out)
            };
            if act > 3 {
                bail!("unsupported activation function {act}");
            }
            if layer_idx + 1 < layer_count && out_dim != hidden_dim {
                bail!("inconsistent hidden dimensions");
            }
            let w_count = prev.saturating_mul(out_dim);
            if at + w_count + out_dim * 4 > payload.len() {
                bail!("truncated model weights");
            }
            let weights: Vec<i8> = bytes[at..at + w_count].iter().map(|&b| b as i8).collect();
            at += w_count;
            let mut biases = Vec::with_capacity(out_dim);
            for _ in 0..out_dim {
                let b = read_f32(bytes, &mut at)?;
                if !b.is_finite() || b.abs() > 1e6 {
                    bail!("invalid model bias");
                }
                biases.push(b);
            }
            layers.push(Layer {
                in_dim: prev,
                out_dim,
                activation: act,
                scale,
                weights,
                biases,
            });
            prev = out_dim;
        }
        if at != payload.len() {
            bail!("unexpected trailing model bytes");
        }
        let activations = layers.iter().map(|l| vec![0.0f32; l.out_dim]).collect();
        Ok(Self {
            layers,
            activations,
            input_dim,
            output_dim,
        })
    }

    pub fn input_dim(&self) -> usize {
        self.input_dim
    }

    pub fn output_dim(&self) -> usize {
        self.output_dim
    }

    /// Layer count excluding the input.
    pub fn depth(&self) -> usize {
        self.layers.len()
    }

    /// Run inference. Returns false when `input`/`out` have wrong lengths.
    /// Never allocates: activation buffers are preallocated in `from_bytes`.
    pub fn forward(&mut self, input: &[f32], out: &mut [f32]) -> bool {
        if input.len() != self.input_dim || out.len() != self.output_dim {
            return false;
        }
        let n_layers = self.layers.len();
        for idx in 0..n_layers {
            let (prev_acts, rest) = self.activations.split_at_mut(idx);
            let act = &mut rest[0];
            let current: &[f32] = if idx == 0 { input } else { &prev_acts[idx - 1] };
            let layer = &self.layers[idx];
            let in_dim = layer.in_dim;
            let current_len = current.len().min(in_dim);
            for neuron in 0..layer.out_dim {
                let wrow = &layer.weights[neuron * in_dim..(neuron + 1) * in_dim];
                let mut sum = layer.biases[neuron];
                for i in 0..current_len {
                    sum += (wrow[i] as f32) * layer.scale * current[i];
                }
                act[neuron] = match layer.activation {
                    1 => sum.max(0.0),
                    2 => 1.0 / (1.0 + (-sum).exp()),
                    3 => sum.tanh(),
                    _ => sum,
                };
            }
        }
        let last = self.activations.last().unwrap();
        out.copy_from_slice(&last[..self.output_dim]);
        true
    }

    /// Copy the last hidden-layer activations (the model's embedding).
    pub fn embedding(&self) -> &[f32] {
        if self.activations.len() >= 2 {
            &self.activations[self.activations.len() - 2]
        } else {
            &[]
        }
    }
}

#[derive(Debug, Clone)]
pub struct MlOutput {
    pub mask: [f32; ML_MASK_BANDS],
    pub voice_prob: f32,
}

/// Runtime wrapper for the optional speaker/mask model.
#[derive(Debug, Clone)]
pub struct MlRuntime {
    net: Option<NeuralNet>,
    outputs: Vec<f32>,
    source: String,
}

impl MlRuntime {
    /// Load from `path` when given, otherwise use the built-in quantized model.
    /// Returns an inactive runtime (DSP fallback) and logs on failure.
    pub fn speaker(path: Option<&str>) -> Self {
        let (net, source) = match load_net(path, BUILTIN_SPEAKER_MODEL, ML_MASK_BANDS + 1) {
            Ok(net) => (Some(net), path.unwrap_or("built-in").to_string()),
            Err(e) => {
                eprintln!("[Microphone Utilities] neural isolation unavailable ({e:#}); using DSP fallback.");
                (None, "fallback".to_string())
            }
        };
        let outputs = vec![0.0f32; ML_MASK_BANDS + 1];
        Self { net, outputs, source }
    }

    pub fn active(&self) -> bool {
        self.net.is_some()
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn predict(&mut self, input: &[f32], out: &mut MlOutput) {
        let Some(net) = self.net.as_mut() else {
            return;
        };
        if net.output_dim() != self.outputs.len() || !net.forward(input, &mut self.outputs) {
            // A failed prediction must not leave a stale mask or probability.
            out.mask.fill(1.0);
            out.voice_prob = 0.0;
            return;
        }
        for (m, &v) in out.mask.iter_mut().zip(self.outputs.iter()) {
            *m = if v.is_finite() { v.clamp(0.0, 1.0) } else { 1.0 };
        }
        let p = self.outputs[ML_MASK_BANDS];
        out.voice_prob = if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 };
    }
}

/// Runtime wrapper for the optional dedicated neural VAD model.
#[derive(Debug, Clone)]
pub struct VadRuntime {
    net: Option<NeuralNet>,
    outputs: Vec<f32>,
    source: String,
}

impl VadRuntime {
    pub fn new(path: Option<&str>) -> Self {
        let (net, source) = match load_net(path, BUILTIN_VAD_MODEL, 1) {
            Ok(net) => (Some(net), path.unwrap_or("built-in").to_string()),
            Err(e) => {
                eprintln!("[Microphone Utilities] neural VAD unavailable ({e:#}); using DSP VAD.");
                (None, "fallback".to_string())
            }
        };
        let outputs = vec![0.0f32; 1];
        Self { net, outputs, source }
    }

    pub fn active(&self) -> bool {
        self.net.is_some()
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn predict(&mut self, input: &[f32]) -> f32 {
        let Some(net) = self.net.as_mut() else {
            return 0.0;
        };
        if net.output_dim() != 1 || !net.forward(input, &mut self.outputs) {
            return 0.0;
        }
        let p = self.outputs[0];
        if p.is_finite() { p.clamp(0.0, 1.0) } else { 0.0 }
    }
}

fn load_net(path: Option<&str>, builtin: &[u8], expected_outputs: usize) -> Result<NeuralNet> {
    let (bytes, label) = match path {
        Some(p) => (
            std::fs::read(p).with_context(|| format!("failed to read model {}", p))?,
            p.to_string(),
        ),
        None => (builtin.to_vec(), "built-in model".to_string()),
    };
    let net = NeuralNet::from_bytes(&bytes)
        .with_context(|| format!("failed to parse {}", label))?;
    if net.input_dim() != ML_INPUTS {
        return Err(anyhow!(
            "model {} expects {} inputs, this build provides {}",
            label,
            net.input_dim(),
            ML_INPUTS
        ));
    }
    if net.output_dim() != expected_outputs {
        return Err(anyhow!(
            "model {} has {} outputs, this runtime expects {}",
            label,
            net.output_dim(),
            expected_outputs
        ));
    }
    Ok(net)
}

/// Build the 30 neural input features from the current spectral frame.
/// Feature layout matches `scripts/train_ai_models.py`: 24 normalized log band
/// powers (40 Hz..8 kHz), RMS level, spectral flatness, flux, pitched flag,
/// pitch/500, and transient flag.
pub fn build_features(
    band_energy: &[f32; ML_MASK_BANDS],
    rms_dbfs: f32,
    flatness: f32,
    flux: f32,
    pitch_hz: Option<f32>,
    transient_gain: f32,
    out: &mut [f32; ML_INPUTS],
) {
    let mut peak = f32::NEG_INFINITY;
    for &p in band_energy.iter() {
        peak = peak.max((p + 1e-12).ln());
    }
    if !peak.is_finite() {
        peak = 0.0;
    }
    for i in 0..ML_MASK_BANDS {
        let v = (band_energy[i] + 1e-12).ln();
        out[i] = ((v - peak) / 5.0).clamp(-1.0, 1.0);
    }
    out[24] = ((rms_dbfs + 60.0) / 60.0).clamp(-1.0, 1.0);
    out[25] = if flatness.is_finite() { flatness.clamp(0.0, 1.0) } else { 0.0 };
    out[26] = if flux.is_finite() { flux.clamp(0.0, 1.0) } else { 0.0 };
    out[27] = if pitch_hz.is_some() { 1.0 } else { 0.0 };
    out[28] = pitch_hz.unwrap_or(0.0).clamp(0.0, 500.0) / 500.0;
    out[29] = if transient_gain < 0.9 { 1.0 } else { 0.0 };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn speech_bands(seed: u32) -> [f32; ML_MASK_BANDS] {
        let mut out = [1e-6f32; ML_MASK_BANDS];
        let f0 = 120.0 + (seed % 7) as f32 * 12.0;
        for b in 0..ML_MASK_BANDS {
            let hz = 40.0 * (200.0f32).powf((b as f32 + 0.5) / ML_MASK_BANDS as f32);
            let mut p = 0.0f32;
            for h in 1..40 {
                let f = f0 * h as f32;
                if f < hz * 0.72 || f > hz * 1.4 {
                    continue;
                }
                let f1 = (-((f - 500.0) / 140.0).powi(2)).exp();
                let f2 = (-((f - 1500.0) / 260.0).powi(2)).exp() * 0.6;
                p += (0.4 + f1 + f2) / h as f32;
            }
            out[b] = p.max(1e-6);
        }
        out
    }

    #[test]
    fn builtin_models_load_and_run_within_range() {
        let mut rt = MlRuntime::speaker(None);
        assert!(rt.active());
        let mut feat = [0.0f32; ML_INPUTS];
        build_features(&speech_bands(1), -20.0, 0.2, 0.1, Some(140.0), 1.0, &mut feat);
        let mut out = MlOutput { mask: [0.0; ML_MASK_BANDS], voice_prob: 0.0 };
        rt.predict(&feat, &mut out);
        assert!(out.voice_prob.is_finite() && (0.0..=1.0).contains(&out.voice_prob));
        for m in out.mask {
            assert!((0.0..=1.0).contains(&m));
        }
        let mut vad = VadRuntime::new(None);
        assert!(vad.active());
        let p = vad.predict(&feat);
        assert!(p.is_finite() && (0.0..=1.0).contains(&p));
    }

    fn fixture_frames(name: &str) -> Vec<[f32; ML_INPUTS]> {
        use crate::config::Config;
        use crate::dsp::Processor;
        use crate::profile::{read_wav_mono, VoiceProfile};
        let path = std::path::Path::new("fixtures").join(name);
        let (signal, rate) = read_wav_mono(&path).expect("fixture wav");
        let cfg = Config {
            isolation: 0.0,
            auto_level: false,
            presence: false,
            adaptive_noise_floor: false,
            transient_suppression: true,
            true_peak_limiter: false,
            ml_enabled: true,
            neural_vad: true,
            ..Config::default()
        };
        let mut proc = Processor::new(cfg, VoiceProfile::default());
        let fft = proc.fft_len();
        let hop = proc.hop();
        let mut out = vec![0.0f32; hop];
        let mut frames = Vec::new();
        let mut k = 0usize;
        while k * hop + fft <= signal.len() {
            proc.process_frame(&signal[k * hop..k * hop + fft], rate, &mut out);
            frames.push(proc.ml_input);
            k += 1;
        }
        assert!(!frames.is_empty(), "no frames for {name}");
        frames
    }

    #[test]
    fn neural_models_separate_real_speech_from_room_noise() {
        let mut rt = MlRuntime::speaker(None);
        let mut vad = VadRuntime::new(None);
        assert!(rt.active() && vad.active(), "built-in neural models must load");
        let mut probs = Vec::new();
        let mut vads = Vec::new();
        for (name, is_speech) in [
            ("speech-a-room-clean.wav", true),
            ("speech-a-room-noisy.wav", true),
            ("speech-b-tv-noisy.wav", true),
            ("noise-room.wav", false),
        ] {
            let frames = fixture_frames(name);
            let mean_p: f32 = frames
                .iter()
                .map(|f| {
                    let mut o = MlOutput { mask: [0.0; ML_MASK_BANDS], voice_prob: 0.0 };
                    rt.predict(f, &mut o);
                    o.voice_prob
                })
                .sum::<f32>()
                / frames.len() as f32;
            let mean_v: f32 = frames.iter().map(|f| vad.predict(f)).sum::<f32>() / frames.len() as f32;
            probs.push((name, is_speech, mean_p));
            vads.push((name, is_speech, mean_v));
        }
        for (name, is_speech, p) in &probs {
            if *is_speech {
                assert!(*p > 0.55, "neural speech prob on {name} too low: {p}");
            } else {
                assert!(*p < 0.2, "neural speech prob on noise {name} too high: {p}");
            }
        }
        for (name, is_speech, v) in &vads {
            if *is_speech {
                assert!(*v > 0.5, "neural VAD on {name} too low: {v}");
            } else {
                assert!(*v < 0.2, "neural VAD on noise {name} too high: {v}");
            }
        }
    }

    #[test]
    fn corrupt_or_missing_models_fall_back_cleanly() {
        assert!(NeuralNet::from_bytes(b"not a model at all").is_err());
        let mut bytes = BUILTIN_VAD_MODEL.to_vec();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        assert!(NeuralNet::from_bytes(&bytes).is_err());
        let rt = MlRuntime::speaker(Some("/definitely/not/a/model.muml"));
        assert!(!rt.active());
        let vad = VadRuntime::new(Some("/definitely/not/a/vad.muml"));
        assert!(!vad.active());
    }

    fn minimal_model(output_dim: usize, act_out: u8) -> Vec<u8> {
        let hidden = 4usize;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&(ML_INPUTS as u32).to_le_bytes());
        bytes.extend_from_slice(&(hidden as u32).to_le_bytes());
        bytes.extend_from_slice(&(output_dim as u32).to_le_bytes());
        bytes.push(1);
        bytes.push(act_out);
        bytes.extend_from_slice(&0.01f32.to_le_bytes());
        bytes.extend_from_slice(&0.01f32.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0u8, ML_INPUTS * hidden));
        bytes.extend(std::iter::repeat_n(0.0f32.to_le_bytes(), hidden).flatten());
        bytes.extend(std::iter::repeat_n(0u8, hidden * output_dim));
        bytes.extend(std::iter::repeat_n(0.0f32.to_le_bytes(), output_dim).flatten());
        let crc = crc32(&bytes);
        bytes.extend_from_slice(&crc.to_le_bytes());
        bytes
    }

    #[test]
    fn wrong_output_dims_and_unknown_activations_are_rejected() {
        let good = minimal_model(2, 2);
        assert!(NeuralNet::from_bytes(&good).is_ok());
        let dir = std::env::temp_dir().join(format!("mu_ml_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wrong_out = dir.join("wrong_output.muml");
        std::fs::write(&wrong_out, &good).unwrap();
        let speaker = MlRuntime::speaker(Some(wrong_out.to_str().unwrap()));
        assert!(!speaker.active(), "speaker model with the wrong output size must fall back");
        let vad = VadRuntime::new(Some(wrong_out.to_str().unwrap()));
        assert!(!vad.active(), "VAD model with the wrong output size must fall back");
        let mut wrong_act = minimal_model(ML_MASK_BANDS + 1, 9);
        assert!(NeuralNet::from_bytes(&wrong_act).is_err());
        // Valid CRC with an unknown activation code must still fail cleanly.
        let payload_len = wrong_act.len() - 4;
        let crc = crc32(&wrong_act[..payload_len]);
        wrong_act[payload_len..].copy_from_slice(&crc.to_le_bytes());
        assert!(NeuralNet::from_bytes(&wrong_act).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn wrong_input_length_is_rejected_without_panicking() {
        let mut net = NeuralNet::from_bytes(BUILTIN_VAD_MODEL).unwrap();
        assert_eq!(net.input_dim(), ML_INPUTS);
        let mut out = [0.0f32; 1];
        assert!(!net.forward(&[0.0; 3], &mut out));
        assert!(!net.forward(&[0.0; ML_INPUTS], &mut [0.0; 2]));
    }
}
