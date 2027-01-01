//! Acoustic echo cancellation (AEC) for speaker/loopback leakage.
//!
//! A small normalized least-mean-squares (NLMS) adaptive filter subtracts the
//! far-end reference (what the speakers are playing) from the microphone
//! signal. The filter is allocation-free after construction and can run on the
//! real-time audio thread. Adaptation freezes during double-talk (when the
//! near-end voice is much louder than the estimated echo) so the user's voice
//! does not train the filter.

#[cfg(test)]
use std::f32::consts::PI;


pub struct Aec {
    taps: usize,
    weights: Vec<f32>,
    history: Vec<f32>,
    pos: usize,
    mu: f32,
    /// Smoothed powers for double-talk detection and ERLE telemetry.
    mic_power: f32,
    out_power: f32,
    echo_power: f32,
    last_erle_db: f32,
    frames: u64,
    /// True when the last processed sample was classified as double-talk.
    double_talk: bool,
    /// Samples where adaptation was frozen by double-talk detection.
    frozen_samples: u64,
    /// Samples that updated the filter weights.
    adapt_updates: u64,
}

impl Aec {
    /// Create an echo canceller. `taps` is the filter length in samples
    /// (typically 128-512, covering 3-11 ms at 48 kHz; double it for larger
    /// rooms/speaker latency). `mu` is the normalised step size (0.01..0.5).
    pub fn new(taps: usize, mu: f32) -> Self {
        let taps = taps.clamp(16, 4096);
        let mu = if mu.is_finite() { mu.clamp(0.001, 1.0) } else { 0.15 };
        Self {
            taps,
            weights: vec![0.0; taps],
            history: vec![0.0; taps],
            pos: 0,
            mu,
            mic_power: 1e-6,
            out_power: 1e-6,
            echo_power: 1e-6,
            last_erle_db: 0.0,
            frames: 0,
            double_talk: false,
            frozen_samples: 0,
            adapt_updates: 0,
        }
    }

    pub fn reset(&mut self) {
        self.weights.fill(0.0);
        self.history.fill(0.0);
        self.pos = 0;
        self.mic_power = 1e-6;
        self.out_power = 1e-6;
        self.echo_power = 1e-6;
        self.last_erle_db = 0.0;
        self.frames = 0;
        self.double_talk = false;
        self.frozen_samples = 0;
        self.adapt_updates = 0;
    }

    pub fn taps(&self) -> usize {
        self.taps
    }

    /// Last measured echo-return-loss-enhancement estimate in dB.
    pub fn erle_db(&self) -> f32 {
        self.last_erle_db
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// True when the most recent sample was treated as double-talk (adaptation
    /// slowed or frozen so the user's voice does not corrupt the filter).
    pub fn is_double_talk(&self) -> bool {
        self.double_talk
    }

    /// Number of samples where adaptation was frozen by double-talk.
    pub fn frozen_samples(&self) -> u64 {
        self.frozen_samples
    }

    /// Number of samples that updated the filter weights.
    pub fn adapt_updates(&self) -> u64 {
        self.adapt_updates
    }

    /// Sum of squared filter weights (grows during convergence, reset to zero
    /// by `reset`). Handy for diagnostics and convergence plots.
    pub fn weight_energy(&self) -> f32 {
        self.weights.iter().map(|w| w * w).sum()
    }

    /// Cancel echo for one sample. Allocation-free. Returns the cleaned
    /// near-end signal (microphone minus estimated echo).
    #[inline]
    pub fn process_sample(&mut self, mic: f32, reference: f32) -> f32 {
        let mic = if mic.is_finite() { mic } else { 0.0 };
        let reference = if reference.is_finite() { reference } else { 0.0 };
        // Store the newest reference sample at `pos`.
        self.history[self.pos] = reference;
        // y = sum_k w[k] * x[n-k]; weights index k reads history[(pos - k) mod taps].
        let mut echo = 0.0f32;
        let mut ref_energy = 0.0f32;
        let mut idx = self.pos;
        for w in self.weights.iter() {
            let x = self.history[idx];
            echo += *w * x;
            ref_energy += x * x;
            idx = if idx == 0 { self.taps - 1 } else { idx - 1 };
        }
        let err = mic - echo;
        self.frames += 1;

        // Normalized LMS update. Freeze during double-talk: updating on a loud
        // near-end voice (especially after the filter has converged) would
        // train the echo path on the user's speech and corrupt the filter.
        // The smoothed mic/echo power ratio catches near-end speech that the
        // instantaneous 6x test misses; skip the ratio check during the first
        // ~85 ms so a cold filter can converge from zero weights.
        let instant_talk = mic * mic > 6.0 * echo * echo + 1e-4 && echo * echo > 1e-8;
        let smoothed_talk = self.frames > 4096
            && self.mic_power > 1.6 * self.echo_power + 1e-5;
        // Strong instantaneous double-talk freezes fully. Mild suspected
        // double-talk (or an echo-path gain change) slows adaptation instead
        // of freezing forever, so the filter can still re-converge.
        let step_scale = if instant_talk {
            0.0
        } else if smoothed_talk {
            0.1
        } else {
            1.0
        };
        self.double_talk = step_scale < 1.0;
        if step_scale > 0.0 && ref_energy > 1e-9 {
            // NLMS: w_k += mu * err * x_k / (||x||^2 + eps). The error already
            // contains the current reference, so no extra reference factor.
            let step = step_scale * self.mu * err / (ref_energy + 1e-6);
            idx = self.pos;
            for w in self.weights.iter_mut() {
                let x = self.history[idx];
                *w = (*w + step * x).clamp(-2.0, 2.0);
                idx = if idx == 0 { self.taps - 1 } else { idx - 1 };
            }
            self.adapt_updates += 1;
        } else if step_scale == 0.0 && ref_energy > 1e-9 {
            self.frozen_samples += 1;
        }
        self.pos = if self.pos == 0 { self.taps - 1 } else { self.pos - 1 };

        // Smoothed telemetry (~1 s at 48 kHz).
        let a = 0.0005f32;
        self.mic_power += a * (mic * mic - self.mic_power);
        self.out_power += a * (err * err - self.out_power);
        self.echo_power += a * (echo * echo - self.echo_power);
        if self.frames > 2048 {
            self.last_erle_db =
                10.0 * ((self.mic_power + 1e-12) / (self.out_power + 1e-12)).log10();
        }
        if err.is_finite() { err } else { 0.0 }
    }
}

/// Offline helper used by tests and diagnostics: run `taps`/`mu` NLMS over a
/// whole microphone/reference pair and return the cleaned signal.
pub fn cancel_echo(mic: &[f32], reference: &[f32], taps: usize, mu: f32) -> Vec<f32> {
    let mut aec = Aec::new(taps, mu);
    let mut out = Vec::with_capacity(mic.len());
    for i in 0..mic.len() {
        let r = reference.get(i).copied().unwrap_or(0.0);
        out.push(aec.process_sample(mic[i], r));
    }
    out
}

/// Synthetic echo for tests/bench: delayed, filtered, attenuated reference.
pub fn synthesize_echo(reference: &[f32], delay: usize, gain: f32) -> Vec<f32> {
    let mut out = vec![0.0f32; reference.len()];
    for i in 0..reference.len() {
        let d0 = reference.get(i.wrapping_sub(delay)).copied().unwrap_or(0.0);
        let d1 = reference.get(i.wrapping_sub(delay + 7)).copied().unwrap_or(0.0);
        let d2 = reference.get(i.wrapping_sub(delay + 19)).copied().unwrap_or(0.0);
        out[i] = gain * (0.75 * d0 + 0.18 * d1 - 0.07 * d2);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(n: usize, rate: f32) -> Vec<f32> {
        (0..n)
            .map(|i| {
                let t = i as f32 / rate;
                0.35 * (2.0 * PI * 440.0 * t).sin()
                    + 0.2 * (2.0 * PI * 880.0 * t + 0.4).sin()
                    + 0.08 * (2.0 * PI * 1760.0 * t).sin()
            })
            .collect()
    }

    #[test]
    fn cancels_synthetic_echo_with_good_erle() {
        let rate = 48000.0;
        let reference = signal(48000, rate);
        let echo = synthesize_echo(&reference, 9, 0.5);
        let mut aec = Aec::new(256, 0.35);
        let mut mic_energy = 0.0f32;
        let mut out_energy = 0.0f32;
        // Skip initial convergence when measuring.
        for i in 0..reference.len() {
            let y = aec.process_sample(echo[i], reference[i]);
            if i >= 24000 {
                mic_energy += echo[i] * echo[i];
                out_energy += y * y;
            }
        }
        let reduction_db = 10.0 * (mic_energy / out_energy.max(1e-12)).log10();
        assert!(
            reduction_db > 15.0,
            "expected >15 dB echo reduction, got {reduction_db:.1} dB (telemetry {:.1})",
            aec.erle_db()
        );
    }

    #[test]
    fn freezes_adaptation_during_double_talk() {
        let rate = 48000.0;
        let reference = signal(144_000, rate);
        let echo = synthesize_echo(&reference, 9, 0.5);
        let voice: Vec<f32> = (0..reference.len())
            .map(|i| {
                let t = i as f32 / rate;
                0.22 * (2.0 * PI * 520.0 * t).sin()
                    + 0.12 * (2.0 * PI * 1040.0 * t + 0.7).sin()
            })
            .collect();
        let mut aec = Aec::new(256, 0.35);
        // Echo-only convergence.
        for i in 0..48_000 {
            aec.process_sample(echo[i], reference[i]);
        }
        // Double-talk: near-end voice at a similar level to the echo.
        for i in 48_000..96_000 {
            aec.process_sample(echo[i] + voice[i], reference[i]);
        }
        // Echo-only again: a frozen filter should still cancel well.
        let mut mic_e = 0.0f32;
        let mut out_e = 0.0f32;
        for i in 96_000..144_000 {
            let y = aec.process_sample(echo[i], reference[i]);
            mic_e += echo[i] * echo[i];
            out_e += y * y;
        }
        let reduction_db = 10.0 * (mic_e / out_e.max(1e-12)).log10();
        assert!(
            reduction_db > 12.0,
            "near-end speech corrupted the filter: {reduction_db:.1} dB"
        );
    }

    #[test]
    fn passes_near_end_when_reference_is_silent() {
        let mut aec = Aec::new(128, 0.2);
        let voice = signal(4800, 48000.0);
        for &s in &voice {
            let out = aec.process_sample(s, 0.0);
            assert!((out - s).abs() < 1e-7);
        }
    }

    #[test]
    fn handles_non_finite_input_without_poisoning_filter() {
        let mut aec = Aec::new(64, 0.2);
        let mut out = 0.0;
        for i in 0..500 {
            out = aec.process_sample(if i == 3 { f32::NAN } else { 0.1 }, if i == 7 { f32::INFINITY } else { 0.2 });
        }
        assert!(out.is_finite());
        assert!(aec.weights.iter().all(|w| w.is_finite()));
    }

    #[test]
    fn telemetry_tracks_adaptation_double_talk_and_reset() {
        let rate = 48000.0;
        let reference = signal(96_000, rate);
        let echo = synthesize_echo(&reference, 9, 0.5);
        let voice: Vec<f32> = (0..reference.len())
            .map(|i| 0.35 * (2.0 * PI * 620.0 * i as f32 / rate).sin())
            .collect();
        let mut aec = Aec::new(128, 0.35);
        for i in 0..24_000 {
            aec.process_sample(echo[i], reference[i]);
        }
        assert!(aec.weight_energy() > 0.0, "filter should learn the echo path");
        assert!(aec.adapt_updates() > 0);
        // A cold filter freezes a few early updates while its echo estimate is
        // still small, but most samples must adapt.
        let frozen_before = aec.frozen_samples();
        assert!(frozen_before < 6_000, "too many frozen updates during convergence: {frozen_before}");

        // A loud near-end voice on top of the echo must be flagged as double-talk.
        let mut saw_double_talk = false;
        for i in 24_000..30_000 {
            aec.process_sample(echo[i] + 4.0 * voice[i], reference[i]);
            saw_double_talk |= aec.is_double_talk();
        }
        assert!(saw_double_talk, "loud near-end speech should trigger double-talk");
        assert!(aec.frozen_samples() > frozen_before, "double-talk should freeze more updates");

        // Cancelling again still works and telemetry is finite.
        for i in 30_000..48_000 {
            let y = aec.process_sample(echo[i], reference[i]);
            assert!(y.is_finite());
        }
        assert!(aec.erle_db().is_finite());

        let frames_before = aec.frames();
        aec.reset();
        assert_eq!(aec.frames(), 0);
        assert_eq!(aec.frozen_samples(), 0);
        assert_eq!(aec.adapt_updates(), 0);
        assert_eq!(aec.weight_energy(), 0.0);
        assert!(!aec.is_double_talk());
        assert_eq!(frames_before, 48_000);
        assert_eq!(aec.taps(), 128);
    }

    #[test]
    fn invalid_parameters_are_clamped() {
        let aec = Aec::new(0, f32::NAN);
        assert_eq!(aec.taps(), 16);
        let aec = Aec::new(100_000, f32::INFINITY);
        assert_eq!(aec.taps(), 4096);
        // cancel_echo tolerates a shorter reference than microphone buffer.
        let mic = vec![0.1f32; 32];
        let out = cancel_echo(&mic, &[0.0; 8], 64, 0.2);
        assert_eq!(out.len(), mic.len());
        assert!(out.iter().all(|v| v.is_finite()));
    }
}
