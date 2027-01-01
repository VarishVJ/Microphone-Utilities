# Audio quality evidence (v1.2.0 DSP; neural notes updated for v1.2.2)

This document records the measurable audio-quality and performance evidence that
ships with the app, including the v1.2.0 voice-isolation rewrite and the v1.2.2
neural retraining. The DSP results below were produced in the Linux build
environment with the commands shown, so they can be reproduced; see the neural
section for the v1.2.2 model sizes and fixture metrics.

## Reproduce

```bash
# Run the unit tests
cargo test --locked

# Run the built-in benchmark over the redistributable fixture folder
cargo run --locked --bin microphone-utilities -- bench --dir fixtures

# Machine-readable JSON (used by release reporting)
cargo run --locked --bin microphone-utilities -- bench --dir fixtures --json

# Score one WAV file against the active profile
cargo run --locked --bin microphone-utilities -- profile score fixtures/speech-a-room-clean.wav

# Synthetic fixture when no folder is available (4 seconds by default)
cargo run --locked --bin microphone-utilities -- bench --seconds 4
```

The fixture files are generated deterministically by
`scripts/generate_fixtures.py` and released under CC0-1.0. No recordings or
personal data are included:

| File | Content |
| --- | --- |
| `fixtures/speech-a-room-clean.wav` | Synthetic vowel/formant speech, voice A (f0 ~110 Hz, formants 700/1220/2600 Hz) |
| `fixtures/speech-a-room-noisy.wav` | Voice A mixed with room noise |
| `fixtures/speech-a-white-clean.wav` | Synthetic speech, voice A |
| `fixtures/speech-a-white-noisy.wav` | Voice A mixed with white noise |
| `fixtures/speech-b-tv-clean.wav` | Synthetic speech, voice B (f0 ~185 Hz, formants 500/1800/2900 Hz) |
| `fixtures/speech-b-tv-noisy.wav` | Voice B mixed with TV-like babble, music tones, and hum |
| `fixtures/noise-room.wav`, `fixtures/noise-tv.wav` | Noise-only references |

## Metrics

`bench` reports:

- **SI-SDR** (scale-invariant signal-to-distortion ratio, dB) between clean and
  processed speech, and its improvement over the noisy input.
- **SNR** (dB) and **segmental SNR** (mean of per-segment SNR values, dB).
  SNR is not gain-invariant: an output that is quieter than the clean reference
  loses SNR, which is why the gate is tuned to pass the enrolled voice at nearly
  full level.
- **STOI-style intelligibility** (in-project implementation with 15
  one-third-octave bands, 30-frame temporal correlation, 16 kHz internal rate;
  not the reference MATLAB STOI implementation).
- **CPU timing**: average DSP microseconds per frame and percent of one core
  used to process the audio faster than real time.

Each fixture is run in two modes:

- **generic** - untrained profile (the frame isolation gate is disabled; the
  per-band adaptive noise floor still runs).
- **enrolled** - profile trained on the matching clean voice file, then run on
  the noisy mixture.

**PESQ is not bundled** because the ITU-T P.862 reference implementation has
restrictive licensing. Use an external PESQ tool if your process requires it.

## Results from v1.2.0 (debug build, Linux x64)

The benchmark uses isolation 1.0, auto-level off, stereo presence off, and the
default 1024/256 FFT/hop. Measured on 2026-12-31 with `--dir fixtures --json`:

| Fixture | Mode | SI-SDR (dB) | Δ SI-SDR vs noisy (dB) | SNR (dB) | Δ SNR (dB) | SegSNR (dB) | STOI-style | Noisy STOI |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| speech-a-room | generic | 5.92 | +2.07 | 6.28 | +2.34 | 4.55 | 0.835 | 0.683 |
| speech-a-room | enrolled | 4.88 | +1.03 | 5.66 | +1.72 | 4.80 | 0.832 | 0.683 |
| speech-a-white | generic | 7.48 | +1.54 | 7.73 | +1.79 | 5.41 | 0.921 | 0.882 |
| speech-a-white | enrolled | 6.62 | +0.68 | 7.19 | +1.25 | 5.68 | 0.918 | 0.882 |
| speech-b-tv | generic | 4.40 | +0.58 | 5.35 | +1.55 | 5.33 | 0.660 | 0.706 |
| speech-b-tv | enrolled | 5.23 | +1.41 | 6.35 | +2.55 | 5.72 | 0.679 | 0.706 |

Frame cost was about 520-555 µs/frame (~3.3-3.5% of one core) in the unoptimized
debug build. The release build is faster; measure on your target hardware.

For comparison, the v1.1.2 isolation path (single generic mode, same fixtures)
produced ΔSI-SDR of -4.29, -4.73 and -4.07 dB and ΔSNR of -3.60, -5.72 and
-3.34 dB: it made every fixture worse. The v1.2.0 engine improves SNR, SI-SDR,
and STOI-style score on every fixture in both modes. Enrolled beats the untrained
path on all three measures on `speech-b-tv`; on `speech-a-room` and
`speech-a-white` (clean speech plus steady noise) the untrained path is nearly
passthrough and enrolled trails it by about 0.6 dB SNR and 1 dB SI-SDR because
the gate still ducks non-matching frames.

## Enrolled isolation contrast

The `bench` scores measure self-voice quality in noise. They do not show how
well *other* sound is rejected. `debug_isolation_contrast` (an ignored test in
`src/bench.rs`, run with `cargo test --locked -- --ignored debug_isolation_contrast --nocapture`)
trains a profile on one clean voice and measures the overall output level change
for four inputs with isolation 1.0:

| Profile | Own voice | Other voice | Room noise | TV noise |
| --- | ---: | ---: | ---: | ---: |
| Voice A (`speech-a-room-clean.wav`) | -1.8 dB | -10.0 dB | -10.2 dB | -3.3 dB |
| Voice B (`speech-b-tv-clean.wav`) | -2.1 dB | -11.9 dB | -17.4 dB | -13.4 dB |

The own-voice figure includes about -1.6 dB of room high-pass/frame-edge loss
that also applies to the untrained passthrough path (isolation = 0), so the gate
itself removes less than 0.5 dB from the enrolled speaker. The unit tests
`bench::tests::enrolled_profile_separates_own_voice_from_others` (own voice
above -3 dB; another voice and room noise at least 8 dB below own voice),
`bench::tests::enrolled_pipeline_preserves_own_voice_level` (own-voice level
within 1 dB of the passthrough baseline), and
`bench::tests::enrolled_profile_improves_quality_on_speech_fixtures` (positive
enrolled SNR improvement on all fixtures; enrolled beats the untrained path on
all measures for `speech-b-tv`) lock these properties.

`profile score` on the same fixtures with a profile trained on Voice A:

```text
speech-a-room-clean.wav (own voice) : median 0.93, verdict "likely your voice"
speech-b-tv-clean.wav   (other)     : median 0.22, verdict "likely not your voice"
noise-room.wav          (noise)     : 0 pitched frames, verdict "no pitched voice detected"
```

## How to read these results honestly

- These fixtures are **synthetic tones/formants**, not real recordings. They
  exercise the pipeline deterministically but do not replace listening tests on
  real microphones.
- The v1.2.0 engine fixes the v1.1.2 defects (absolute feature floor, cosine
  scoring without a noise model, linear VAD that collapsed in moderate noise,
  noise floor learned from speech frames, and gating with an untrained profile).
  See `RELEASE_NOTES.md` for the full list.
- **TV-like babble remains hard.** It is speech-like, sits in the same spectral
  range as the user, and can win the pitch estimate. Enrolled mode now beats
  the untrained path on `speech-b-tv` (ΔSI-SDR +1.41 vs +0.58 dB, ΔSNR +2.55 vs
  +1.55 dB, STOI-style 0.679 vs 0.660), but its STOI-style score is still
  slightly below the noisy input (0.706) because some of the user's own frames
  are attenuated when TV sound wins the pitch estimate. A TV noise-only clip
  also lands closer to own-voice level (-3.3 dB for profile A) because its
  spectrum is speech-like; labeling the TV as NOT ME improves rejection.
- **Enrolled vs untrained on steady noise:** on `speech-a-room` and
  `speech-a-white` the enrolled gate trails the near-passthrough untrained path
  by about 0.6 dB SNR and 1 dB SI-SDR while still improving over the noisy
  input. The gate keeps your own voice within 0.5 dB of the passthrough level.
- A migrated profile from v1.1.2 has default variance estimates; re-enroll or
  label a few frames for best separation.
- Metrics are computed on the first `min(clean, produced)` samples; the
  frame-by-frame pipeline has one FFT frame of algorithmic lookahead (16 ms at
  1024/256, 48 kHz).
- Default live audio enables AGC (auto-level), which restores the output level
  after the isolation gate; the benchmark disables AGC to compare raw gains.

## Neural model evidence (v1.2.2)

- Models: `assets/models/speaker_mask.muml` (30 → 32 → 25, 2,026 bytes) and
  `assets/models/vad.muml` (30 → 24 → 1, 882 bytes), both int8-quantized MLPs in
  the self-contained `MUML1` format with CRC-32 integrity check.
- Trained by `scripts/train_ai_models.py` (Python standard library only), which
  replicates the live DSP feature pipeline in Python and builds its dataset from
  the synthetic fixtures (clean speech, room/TV/white/pink noise at 12/8/4 dB
  SNR mixes, noise-only and TV-only frames). `python3 scripts/train_ai_models.py --check`
  reproduces the fixture metrics.
- v1.2.2 safe blend: the speaker model's voice probability only attenuates
  non-voice frames, and neural VAD scales the DSP VAD by `0.35 + 0.65 * p`;
  neither stage can promote another speaker/TV over the enrolled-profile
  decision or replace the DSP VAD.
- Fixture results on the built-in models (16 kHz fixtures, `--check` / the Rust
  neural tests): `noise-room.wav` mean voice probability/VAD about 0.1; active
  speech frames on `speech-a-room-clean`, `speech-a-room-noisy`,
  `speech-a-white-noisy`, and `speech-b-tv-noisy` score high (about 0.6–0.98
  mean probability/VAD, with `speech-b-tv-noisy` at 0.98/0.94 where the old
  models scored 0.00). With neural stages enabled on the clean fixture, own
  voice changes by about -0.64 dB versus DSP-only and room noise stays
  suppressed. The old v1.2.1 models scored `speech-b-tv-noisy` at 0.00 and
  room noise at 0.29.
- Unit tests verify that the built-in models load, separate real speech from
  room noise on the fixtures
  (`ml::tests::neural_models_separate_real_speech_from_room_noise`), preserve
  own voice while reducing noise
  (`dsp::tests::neural_stage_preserves_own_voice_and_reduces_noise`), and that
  corrupt or wrong-dimension models fail safely to the DSP path.
- **Limitation:** these are compact models trained on synthetic fixture features,
  not Silero VAD or ECAPA-TDNN speaker embeddings from ONNX. Real-world accuracy
  is not claimed; treats them as experimental opt-in enhancements.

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
- Real-room speaker separation with overlapping live voices.
