# Audio quality evidence (v1.1.0)

This document records the measurable audio-quality and performance evidence that
ships with v1.1.0 (the DSP pipeline is unchanged from the v1.0.3 measurements below). All numbers below were produced in the Linux build environment
with the commands shown, so they can be reproduced.

## Reproduce

```bash
# Run the unit tests
cargo test --locked

# Run the built-in benchmark over the redistributable fixture folder
cargo run --locked --bin microphone-utilities -- bench --dir fixtures

# Machine-readable JSON (used by release reporting)
cargo run --locked --bin microphone-utilities -- bench --dir fixtures --json

# Synthetic fixture when no folder is available (4 seconds by default)
cargo run --locked --bin microphone-utilities -- bench --seconds 4
```

The fixture files are generated deterministically by
`scripts/generate_fixtures.py` and released under CC0-1.0. No recordings or
personal data are included:

| File | Content |
| --- | --- |
| `fixtures/speech-a-room-clean.wav` | Synthetic vowel/formant speech, voice A |
| `fixtures/speech-a-room-noisy.wav` | Voice A mixed with room noise |
| `fixtures/speech-a-white-clean.wav` | Synthetic speech, voice A |
| `fixtures/speech-a-white-noisy.wav` | Voice A mixed with white noise |
| `fixtures/speech-b-tv-clean.wav` | Synthetic speech, voice B |
| `fixtures/speech-b-tv-noisy.wav` | Voice B mixed with TV-like babble, music tones, and hum |
| `fixtures/noise-room.wav`, `fixtures/noise-tv.wav` | Noise-only references (generated at about -20 dBFS RMS so the noise is audible in the mixed files) |

## Metrics

`bench` reports:

- **SI-SDR** (scale-invariant signal-to-distortion ratio, dB) between clean and
  processed speech, and its improvement over the noisy input.
- **SNR** (dB) and **segmental SNR** (mean of per-segment SNR values, dB).
- **STOI-style intelligibility** (short-time objective intelligibility inspired
  metric: 15 one-third-octave bands, 30-frame temporal correlation, 16 kHz
  internal rate). This is an in-project implementation, not the reference MATLAB
  STOI implementation.
- **CPU timing**: average DSP microseconds per frame and percent of one core
  used to process the audio faster than real time.

**PESQ is not bundled** because the ITU-T P.862 reference implementation has
restrictive licensing. Use an external PESQ tool if your process requires it.

## Results from v1.0.3 (debug build, Linux x64)

The benchmark uses the default untrained generic profile with DSP isolation
at full strength (`isolation = 1.0`), auto-level off, stereo presence off, and
the default 1024/256 FFT/hop. Measured on 2026-12-30 with
`--dir fixtures --json`:

| Fixture | SI-SDR (dB) | Δ SI-SDR vs noisy (dB) | SNR (dB) | Δ SNR (dB) | SegSNR (dB) | STOI-style | Noisy STOI | µs/frame |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| speech-a-room | -0.44 | -4.29 | 0.34 | -3.60 | 2.74 | 0.647 | 0.683 | 537.3 |
| speech-a-white | 1.21 | -4.73 | 0.22 | -5.72 | 2.72 | 0.791 | 0.882 | 632.9 |
| speech-b-tv | -0.25 | -4.07 | 0.46 | -3.34 | 2.79 | 0.613 | 0.706 | 634.9 |

Average: ~602 µs/frame, ~3.76% of one CPU core at 16 kHz on this machine
(debug build, no optimization). The release build is faster; measure on your
target hardware for release numbers.

### How to read these results honestly

- These fixtures are **synthetic tones/formants**, not real recordings. They
  exercise the pipeline deterministically but do not replace listening tests on
  real microphones.
- With the **untrained generic profile**, the benchmarked DSP path does not
  improve SI-SDR/STOI over the noisy input on this synthetic corpus. The
  isolation gate is tuned to suppress non-voice sound for an enrolled voice
  profile; enroll your voice and label lookalike audio for real-world benefit.
- Metrics are computed on the first `min(clean, produced)` samples; the
  frame-by-frame pipeline has one FFT frame of algorithmic lookahead (16 ms at
  1024/256, 48 kHz).
- These numbers say nothing by themselves about speaker separation; use your
  own recordings and the `me` / `not-me` labels to judge subjective quality.

## Neural model evidence

- Models: `assets/models/speaker_mask.muml` (30 → 18 → 25, 1,200 bytes) and
  `assets/models/vad.muml` (30 → 12 → 1, 462 bytes), both int8-quantized MLPs in
  the self-contained `MUML1` format with CRC-32 integrity check.
- Trained by `scripts/train_ai_models.py` (Python standard library only) on
  synthetic feature distributions; reported synthetic training-set accuracy:
  100% for both models.
- Unit tests verify that the built-in models load, run without allocation, that
  speech-like features score higher than flat noise, and that corrupt models
  fail safely to the DSP path.
- **Limitation:** these are compact models trained on synthetic features, not
  Silero VAD or ECAPA-TDNN speaker embeddings from ONNX. Accuracy on real speech
  is not claimed.

## AEC evidence

- Unit test `aec::tests::cancels_synthetic_echo_with_good_erle` measures echo
  reduction of a synthetic delayed/filtered echo with NLMS (256 taps, µ = 0.35):
  it requires > 15 dB reduction after convergence, and passes.
- NLMS is allocation-free per sample after construction. Double-talk detection
  freezes adaptation so near-end voice does not train the filter.
- The far-end reference comes from WASAPI loopback on Windows. On other platforms
  the AEC runs with a silent reference (no-op) and reports that the reference is
  unavailable.

## Not measured in this environment

- Real Windows audio latency, WASAPI loopback capture, and hardware echo paths.
- Real CoreAudio (macOS) and PulseAudio/PipeWire (Linux) device round-trips.
- Perceptual quality scores from human listeners.
