# Microphone Utilities

A small, low-overhead Rust background microphone utility for Windows.

The goal: **only your voice gets through** — even when parents, roommates, or the TV are loud in the same room — with adjustable extreme gain boost or attenuation, automatic dynamic volume leveling (AGC), and a "talking directly to you" stereo presence effect from a mono microphone.

Choose between a **plain background process** (lowest overhead, no UI) or an optional **system-tray mode** with a menu for quick controls.

> **Honest expectations:** This is v0.1 built with lightweight DSP + an enrolled acoustic profile, **not** a neural source-separation model. It can strongly suppress voices that don't match your enrolled pitch/spectral signature and environmental noise, but a single mic physically capturing overlapping speech cannot be separated perfectly. See [TODO](#todo-and-notes-for-future-agents) for the planned ML upgrade path.

## Features

- **Your-voice isolation** — enroll ~20 s of your voice; the app builds a pitch + log-spaced spectral profile and gates out frames that don't match. Explicit `me` / `not-me` labeling teaches it about lookalike voices or the TV.
- **Live correction** — label the most recent audio from the tray menu or from any script/hotkey via localhost IPC (`microphone-utilities send me`, `send not-me`).
- **Extreme gain control** — `--gain-db` accepts large positive boosts (e.g. `+30`) or large negative attenuation (e.g. `-60`) on your voice only; a soft-knee brickwall limiter prevents clipping at extreme boosts.
- **Automatic dynamic leveling (AGC)** — target RMS in dBFS (`--target-dbfs`, default `-16`); fast attack on loud voice, slow release so quiet speech comes up smoothly. AGC holds during pauses so it never lifts the noise floor.
- **Stereo presence from mono** — subtle high-mid presence EQ (2–5 kHz) + stereo decorrelation/widening so a sideways mono mic sounds more direct and front-facing.
- **Persistent settings + hot reload** — `settings.toml` next to `profile.toml` stores gain, AGC target, isolation, limiter ceiling, and device names. Editing it while running takes effect immediately.
- **Offline WAV processing** — `process in.wav out.wav` runs the exact same DSP pipeline without audio hardware; handy for testing and batch cleanup.
- **Two run modes** — `--mode background` (default, no GUI, smallest footprint) and `--mode tray` (requires `--features tray`).
- **Low CPU** — optimized Rust release build, 1024-point real FFT per 256-sample hop with 4x pitch decimation; ~100–150 µs/frame (~2% of one core) on typical hardware, no Python runtime, no model inference.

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

The binary is at `target\release\microphone-utilities.exe`. Omit `--features tray` if you only want the lean background process. Run `cargo test` for the unit test suite.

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

Offline processing also uses the same feature extraction as live audio:

```powershell
microphone-utilities process parent.wav cleaned.wav --gain-db 6 --no-auto-level
```

While running, you can label the last voiced frame without tray mode:

```powershell
microphone-utilities send me
microphone-utilities send not-me
```

### 4. Run

```powershell
# Efficient background process:
microphone-utilities --output "CABLE Input"

# With tray controls:
microphone-utilities --mode tray --output "CABLE Input"

# Save current settings as defaults for future runs:
microphone-utilities --gain-db 6 --output "CABLE Input" --save-settings
```

Check the profile and resolved settings anytime:

```powershell
microphone-utilities profile-info
microphone-utilities settings
```

## CLI reference

Global options may appear before or after the subcommand.

| Option / command | Description |
| --- | --- |
| `--mode background\|tray` | No-UI process (default) or system tray menu |
| `--input <substr>` | Input device to capture (default device if omitted) |
| `--output <substr>` | Output device (use a virtual cable to act as a mic) |
| `--gain-db <f32>` | Extra dB gain on your voice; large positive or negative values allowed (can be negative, e.g. `--gain-db -12`) |
| `--target-dbfs <f32>` | AGC target loudness, lower is quieter (default `-16`, typical `-18` to `-12`) |
| `--auto-level` / `--no-auto-level` | Force AGC on/off, overriding `settings.toml` |
| `--isolation <0..1>` | Strength of non-matching voice suppression (default `0.92`) |
| `--presence` / `--no-presence` | Force stereo presence enhancement on/off |
| `--limiter-dbfs <f32>` | Brickwall peak ceiling in dBFS (default `-0.5`) |
| `--stats` | Print DSP/CPU telemetry every 1 s instead of 5 s |
| `--save-settings` | Persist effective settings to `settings.toml` |
| `--profile <path>` | Custom profile TOML path |
| `list-devices` | List input/output devices |
| `enroll --seconds N [--sample-out FILE]` | Record and learn your voice |
| `label FILE --as me\|not-me` | Train on an existing WAV sample |
| `profile-info` | Print profile stats |
| `settings` | Print resolved settings and config paths |
| `send <command>` | Send a live control command over localhost IPC |
| `process IN_WAV OUT_WAV` | Offline WAV → WAV processing |
| `run` | Run the live processor (default if no subcommand given) |

### Settings file

`settings.toml` lives beside `profile.toml` (`%APPDATA%\Microphone Utilities\Microphone Utilities\config\settings.toml`):

```toml
gain_db = 0.0
target_dbfs = -16.0
auto_level = true
isolation = 0.92
presence = true
noise_floor_dbfs = -55.0
max_agc_gain_db = 36.0
limiter_dbfs = -0.5
input = "HP Webcam"          # optional device substring
output = "CABLE Input"       # optional device substring
```

Explicit CLI flags override the file for that run. Edit the file while running to hot-reload settings; live `send` / tray changes are saved back to `settings.toml` on exit.

### Live IPC commands

The running instance listens on `127.0.0.1:47891` (localhost only):

```powershell
microphone-utilities send status
microphone-utilities send me
microphone-utilities send not-me
microphone-utilities send bypass
microphone-utilities send gain 6
microphone-utilities send gain -12
microphone-utilities send isolation 0.8
microphone-utilities send auto-level off
microphone-utilities send presence on
microphone-utilities send quit
```

## How the current pipeline works

1. `cpal` captures input, mixes to mono, and feeds 1024-sample Hann-windowed frames with a 256-sample hop.
2. `realfft` computes magnitudes → 64 log-spaced bands → z-scored feature vector (identical for live, enrollment, offline labeling, and offline processing).
3. Energy-normalized autocorrelation with parabolic interpolation estimates fundamental pitch (60–500 Hz) every 4th frame.
4. `VoiceProfile::score` blends cosine similarity against enrolled `me` / `not-me` means with an out-of-range pitch gate.
5. Noise-floor EMA, spectral-flatness penalty, and profile score produce a smoothed voice probability and gain envelope.
6. AGC drives post-gate RMS toward `--target-dbfs` (holding during silence), then applies `--gain-db` and a high-pass + presence shelf.
7. Exact Hann COLA overlap-add → soft-knee brickwall limiter → stateful fractional linear resampling → subtle stereo widening → ring buffer → `cpal` output stream.

## License

GNU General Public License v3.0 (or any later version). See [LICENSE](LICENSE).

---

## TODO (and notes for future agents)

### Remaining product / feature TODO

- [ ] **Neural speaker isolation (optional feature flag):** integrate a lightweight speaker-embedding + mask estimator (e.g. Silero VAD / SpeechBrain-style ECAPA embedding + small GRU/CNN mask, or `ort` / ONNX Runtime with a quantized model) as an optional `--ml` backend while keeping the DSP path as the zero-dependency fast path.
- [ ] **True spatial/direct stereo:** replace the current amplitude-imbalance widening with short ITD (Haas delay, ~10–30 µs) + mild HRTF-ish shelf and mono-compatibility check; expose `--presence-strength`.
- [ ] **Auto-start on login + Windows service / scheduled task helper** and a `--daemon` flag that detaches cleanly.
- [ ] **Cross-platform verification:** macOS (CoreAudio) and Linux (PulseAudio/PipeWire) via `cpal` (code is largely portable but only Windows WASAPI has been built/tested).
- [ ] **GUI calibration wizard** showing live voice probability and pitch vs enrolled range.
- [ ] **IPC authentication token:** localhost TCP currently has no auth; any local process can send control commands. Add a per-run random token written to a user-only file and required by `send`.
- [ ] **Higher-quality resampler:** current stateful fractional linear resampler is continuous but not band-limited; consider a windowed-sinc / polyphase resampler when input/output rates differ substantially.
- [ ] **End-to-end latency & underrun telemetry:** current `--stats` reports DSP µs/frame; add measured capture-to-output latency and ring-buffer underrun counts.

### Completed (v0.1)

- [x] Exact Hann COLA normalization + unity-gain sine test.
- [x] Unified spectral feature extraction for live, enrollment, and offline labeling.
- [x] AGC hold during silence (no noise-floor lifting).
- [x] Spectral-flatness noise penalty + out-of-range pitch gating.
- [x] Soft-knee brickwall limiter after extreme gain.
- [x] Stateful fractional resampler (no phase drift across hops).
- [x] `ApplicationHandler` / `run_app` tray migration + threaded control loop shared with background mode.
- [x] `settings.toml` persistence, CLI overrides, and hot reload.
- [x] Localhost IPC control (`send <command>`) including live `me` / `not-me` labeling.
- [x] Offline `process IN_WAV OUT_WAV` mode and `--stats` telemetry.
- [x] Unit test suite (pitch, features, profile scoring, unity gain, limiter, gate, resampler, IPC parsing).

### Notes for future agents

**Architecture (start here):**
- `src/main.rs` — clap CLI (global options), `resolve_config`, `SharedState`, `ControlMsg`, `run_control_loop` (with settings hot-reload), thread orchestration.
- `src/config.rs` — `Config` (runtime DSP params + optional device substrings), `Config::load`/`save`/`apply_cli`, `settings_path`, `resolve_profile_path` (`directories` → `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (serde TOML), `FEATURE_BINS = 64`, `compute_features_from_spectrum`, `detect_pitch`, `score`, `learn_from_wav`, `read_wav_mono`/`write_wav_mono`, tests.
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT, 256 hop, Hann + exact COLA OLA, noise EMA, flatness penalty, VAD, profile scoring, smoothed gain, AGC hold, high-pass + presence shelf, soft limiter, telemetry, `mark_last_as_me/not_me`, `learn_frame`, tests.
- `src/audio.rs` — `cpal` device selection, `enroll`, `Resampler`, `process_wav`, `run_live`, ring buffer, stereo widening, tests.
- `src/ipc.rs` — localhost TCP control server (`127.0.0.1:47891`), `parse_command`, `send_command`, tests.
- `src/tray.rs` — optional (`--features tray`) `tray-icon` 0.19 + `winit` 0.30 `ApplicationHandler` menu; forwards all actions through `ControlMsg`.

**Invariants & conventions:**
- Keep `--mode background` free of GUI dependencies; tray is behind the `tray` Cargo feature.
- Preserve GPL-3.0-or-later licensing (`Cargo.toml` `license`, `LICENSE` file, README notice).
- Profile TOML schema must stay backward-compatible (`version = 1`); if feature layout changes, bump `version` and migrate in `VoiceProfile::load`. `Config` uses `#[serde(default)]` so new fields can be added safely.
- Any new ML dependency must be optional behind a feature so default builds stay small and fast.
- `process`, `label`, and live processing must share `Processor::learn_frame` / `process_frame` so features never drift.

**Build environment gotcha (this machine):**
- Default Rust toolchain is `stable-x86_64-pc-windows-msvc`, but Visual Studio's `link.exe` is **not installed**, so MSVC builds fail at link time. Use `cargo +stable-x86_64-pc-windows-gnu` with MinGW-w64 on `PATH` (a portable WinLibs GCC was extracted under `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for local verification; don't commit that path).

**Useful verification commands:**
```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
.\target\release\microphone-utilities.exe settings --gain-db 6
.\target\release\microphone-utilities.exe process in.wav out.wav
```
