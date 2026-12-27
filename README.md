# Microphone Utilities

A small, low-overhead Rust background microphone utility for Windows.

The goal: **only your voice gets through** — even when parents, roommates, or the TV are loud in the same room — with adjustable extreme gain boost or attenuation, automatic dynamic volume leveling (AGC), and a "talking directly to you" stereo presence effect from a mono microphone.

Choose between a **plain background process** (lowest overhead, no UI) or an optional **system-tray mode** with a menu for quick controls.

> **Honest expectations:** This is v0.1 built with lightweight DSP + an enrolled acoustic profile, **not** a neural source-separation model. It can strongly suppress voices that don't match your enrolled pitch/spectral signature and environmental noise, but a single mic physically capturing overlapping speech cannot be separated perfectly. See [TODO](#todo--notes-for-future-agents) for the planned ML upgrade path.

## Features

- **Your-voice isolation** — enroll ~20 s of your voice; the app builds a pitch + log-spaced spectral profile and gates out frames that don't match. You can explicitly teach it with `label ... --as me` / `--as not-me` when someone sounds similar to you.
- **Live correction from the tray** — "Label last audio: ME" and "Label last audio: NOT ME" adjust the profile on the fly and save it.
- **Extreme gain control** — `--gain-db` accepts large positive boosts (e.g. `+30`) or large negative attenuation (e.g. `-60`) on your voice only.
- **Automatic dynamic leveling (AGC)** — target RMS in dBFS (`--target-dbfs`, default `-16`); fast attack on loud voice, slow release so quiet speech comes up smoothly without clipping or pumping.
- **Stereo presence from mono** — subtle high-mid presence EQ (2–5 kHz) + stereo decorrelation/widening so a sideways mono mic sounds more direct and front-facing.
- **Two run modes** — `--mode background` (default, no GUI, smallest footprint) and `--mode tray` (requires `--features tray`).
- **Low CPU / small binary** — optimized Rust release build, 1024-point real FFT per 256-sample hop, no Python runtime, no model inference at runtime.

## How routing works

`Microphone Utilities` reads from a physical mic (WASAPI via `cpal`) and writes processed audio to an **output device**. For apps (Discord, Zoom, OBS, games) to receive the cleaned audio, point `--output` at a **virtual audio cable input**, then select that cable's playback endpoint as your microphone in those apps.

Examples on Windows:
- [VB-CABLE](https://vb-audio.com/Cable/) → output device named `CABLE Input`
- Voicemod Virtual Audio Device → `Line (Voicemod Virtual Audio Device (WDM))`
- VoiceMeeter → `VoiceMeeter Input`

List your devices first:

```powershell
microphone-utilities list-devices
```

Typical launch:

```powershell
microphone-utilities --input "HP Webcam" --output "CABLE Input" --gain-db 6
```

Tray mode:

```powershell
microphone-utilities --mode tray --output "CABLE Input"
```

## Quick start

### 1. Build

With Visual Studio Build Tools (MSVC linker) installed:

```powershell
cargo build --release --features tray
```

If you don't have MSVC Build Tools, use the GNU Windows toolchain (MinGW-w64 / [WinLibs](https://winlibs.com/) with `gcc` + `dlltool.exe` on `PATH`):

```powershell
rustup target add x86_64-pc-windows-gnu
rustup toolchain install stable-x86_64-pc-windows-gnu --profile minimal
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
```

The binary is at `target\release\microphone-utilities.exe`. Omit `--features tray` if you only want the lean background process.

### 2. Enroll your voice

```powershell
microphone-utilities enroll --seconds 20
```

Speak naturally at different volumes and distances. Optionally save the raw sample for review:

```powershell
microphone-utilities enroll --seconds 20 --sample-out my_voice.wav
```

The profile is stored in `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml` (override with `--profile PATH`).

### 3. Teach it about lookalike voices

Record a clip of the person who sounds similar (or the TV), then label it:

```powershell
microphone-utilities label parent.wav --as not-me
```

And add more of your own voice when needed:

```powershell
microphone-utilities label me_quiet.wav --as me
```

In tray mode you can also click **Label last audio: ME / NOT ME** right after hearing a false rejection or false acceptance.

### 4. Run

```powershell
# Efficient background process:
microphone-utilities --output "CABLE Input"

# With tray controls:
microphone-utilities --mode tray --output "CABLE Input"
```

Check the profile anytime:

```powershell
microphone-utilities profile-info
```

## CLI reference

| Option / command | Description |
| --- | --- |
| `--mode background\|tray` | No-UI process (default) or system tray menu |
| `--input <substr>` | Input device to capture (default device if omitted) |
| `--output <substr>` | Output device (use a virtual cable to act as a mic) |
| `--gain-db <f32>` | Extra dB gain on your voice; large positive or negative values allowed (default `0`) |
| `--target-dbfs <f32>` | AGC target loudness, lower is quieter (default `-16`, typical `-18` to `-12`) |
| `--no-auto-level` | Turn off AGC (on by default) |
| `--isolation <0..1>` | Strength of non-matching voice suppression (default `0.92`) |
| `--no-presence` | Turn off stereo presence enhancement (on by default) |
| `--profile <path>` | Custom profile TOML path |
| `list-devices` | List input/output devices |
| `enroll --seconds N [--sample-out FILE]` | Record and learn your voice |
| `label FILE --as me\|not-me` | Train on an existing WAV sample |
| `profile-info` | Print profile stats |

## How the current pipeline works

1. `cpal` captures input, mixes to mono, and feeds 1024-sample Hann-windowed frames with a 256-sample hop.
2. `realfft` computes magnitudes → 64 log-spaced bands → L2-normalized feature vector.
3. Autocorrelation estimates fundamental pitch (60–500 Hz).
4. `VoiceProfile::score` blends cosine similarity against enrolled `me` / `not-me` means with a pitch-range match (soft falloff outside your pitch distribution).
5. A noise-floor tracker + profile score produce a smoothed voice probability and gain envelope (fast attack, slower release to avoid choppiness).
6. AGC drives post-gate RMS toward `--target-dbfs`, then applies `--gain-db` and a high-pass + presence shelf.
7. Inverse FFT + overlap-add → linear resampling → subtle stereo widening → output ring buffer → `cpal` output stream.

## License

GNU General Public License v3.0 (or any later version). See [LICENSE](LICENSE).

---

## TODO (and notes for future agents)

### Product / feature TODO

- [ ] **Neural speaker isolation (optional feature flag):** integrate a lightweight speaker-embedding + mask estimator (e.g. Silero VAD / SpeechBrain-style ECAPA embedding + small GRU/CNN mask, or `ort` / ONNX Runtime with a quantized model) as an optional `--ml` backend while keeping the DSP path as the zero-dependency fast path.
- [ ] **Better non-voice rejection:** TV/music often has wideband spectra; add a dedicated music/noise classifier or spectral-flatness + harmonicity features so TV speech and music are rejected even at high volume.
- [ ] **True spatial/direct stereo:** replace the current amplitude-imbalance widening with short ITD (Haas delay, ~10–30 µs) + mild HRTF-ish shelf and mono-compatibility check; expose `--presence-strength`.
- [ ] **Real-time labeling FIFO/IPC:** let external scripts/hotkeys send `ControlMsg::LabelMe` / `LabelNotMe` while running in background mode (currently only tray mode has live buttons).
- [ ] **Auto-start on login + Windows service / scheduled task helper** and a `--daemon` flag that detaches cleanly.
- [ ] **Config file for persistent settings** (gain, target dBFS, isolation, device names) separate from `profile.toml`; hot-reload on change.
- [ ] **Clipping/limiter stage** after `--gain-db` so extreme boosts can't distort downstream apps.
- [ ] **Latency and CPU telemetry** (`--stats`) plus an benchmark harness with recorded WAV fixtures.
- [ ] **Cross-platform support:** macOS (CoreAudio) and Linux (PulseAudio/PipeWire) via `cpal`, plus a CPU-only/offline WAV processor mode (`microphone-utilities process in.wav out.wav`) that doesn't require audio hardware.
- [ ] **GUI calibration wizard** showing live voice probability and pitch vs enrolled range.

### Known issues to fix first

- [ ] `audio.rs::push_processed_to_rb` resampling: the phase bookkeeping (`resamp_phase` carried across hops) is approximate. At `in_rate == out_rate` it works cleanly; at mismatched rates it can drift or drop samples. Replace with a proper fractional-delay / sinc resampler or force device rates to match.
- [ ] `dsp.rs::process_frame` inverse-FFT normalization uses an approximate Hann COLA constant; verify unity gain with a sine-wave test and derive the exact factor (`1 / sum(window^2) * hop` style constant).
- [ ] AGC decay toward `1.0` during silence multiplies the noise floor; gate AGC update properly when `p < 0.45` and hold instead of decaying.
- [ ] `ControlMsg` channel (`tx`/`rx`) is only consumed in background mode; tray mode sends `SetGainDb` into an unconsumed channel. Either run `run_control_loop` on a thread in tray mode or apply control messages directly inside `tray.rs` (gain already applied directly; other variants need wiring).
- [ ] `profile.rs::compute_features` (Goertzel fallback used by `learn_from_wav`) and `dsp.rs::compute_features_from_spectrum` compute different scalings per band; unify them so offline labeling and live scoring use identical features.
- [ ] `tray.rs` uses deprecated `EventLoop::run`; migrate to `ApplicationHandler` / `run_app` when convenient.
- [ ] No unit tests yet. Add tests for `detect_pitch`, `compute_features_from_spectrum`, `VoiceProfile::score`, and the DSP unity-gain / gate attenuation behavior.

### Notes for future agents

**Architecture (start here):**
- `src/main.rs` — clap CLI, `SharedState`, `ControlMsg`, thread orchestration, `run_control_loop`.
- `src/config.rs` — `Config` (runtime DSP params) + `resolve_profile_path` (`directories` crate → `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (serde TOML), `FEATURE_BINS = 64` log-spaced bands 60 Hz..min(8 kHz, nyquist), `cosine_similarity`, `detect_pitch` (normalized autocorrelation, 60–500 Hz), `compute_features` (Goertzel, offline) and `compute_features_from_spectrum` (live), `learn_from_wav` (hound).
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT, 256 hop, Hann window, overlap-add, VAD/noise-EMA, profile scoring, smoothed gain, AGC, frequency-domain gain + presence EQ, `mark_last_as_me/not_me` for live labeling.
- `src/audio.rs` — `cpal` device selection (`pick_input`/`pick_output`, substring match, prefer f32/48 kHz), `enroll`, `run_live`, ring buffer, stereo widening, resampling.
- `src/tray.rs` — optional (`--features tray`) `tray-icon` 0.19 + `muda` 0.15 + `winit` 0.30 event loop with `UserEvent` forwarding.

**Invariants & conventions:**
- Keep `--mode background` free of GUI dependencies; tray is behind the `tray` Cargo feature.
- Preserve GPL-3.0-or-later licensing (`Cargo.toml` `license`, `LICENSE` file, README notice).
- Profile TOML schema must stay backward-compatible (`version = 1` field); if feature layout changes, bump `version` and migrate in `VoiceProfile::load`.
- Any new ML dependency must be optional behind a feature so default builds stay small and fast.

**Build environment gotcha (this machine):**
- Default Rust toolchain is `stable-x86_64-pc-windows-msvc`, but Visual Studio's `link.exe` is **not installed**, so MSVC builds fail at link time. Use `cargo +stable-x86_64-pc-windows-gnu build --release --features tray` with MinGW-w64 on `PATH` (a portable WinLibs GCC was extracted to `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for local verification; don't commit that path).
- Verified working: `cargo +stable-x86_64-pc-windows-gnu build --release --features tray` produces `target\release\microphone-utilities.exe`; `--help` and `list-devices` run cleanly.

**Useful verification commands:**
```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
```
