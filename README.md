# Microphone Utilities

A small, low-overhead Rust background microphone utility for Windows.

The goal: **only your voice gets through** — even when parents, roommates, or the TV are loud in the same room — with adjustable extreme gain boost or attenuation, automatic dynamic volume leveling (AGC), and a "talking directly to you" stereo presence effect from a mono microphone.

Choose between a **plain background process** (lowest overhead, no UI) or an optional **system-tray mode** with a menu for quick controls. A terminal calibration HUD, daemon detach, and per-user logon auto-start are included.

> **Honest expectations:** This is v0.1 built with lightweight DSP + an enrolled acoustic profile, **not** a neural source-separation model. It can strongly suppress voices that don't match your enrolled pitch/spectral signature and environmental noise, but a single mic physically capturing overlapping speech cannot be separated perfectly. See [TODO](#todo-and-notes-for-future-agents) for the planned ML upgrade path.

## Features

- **Your-voice isolation** — enroll ~20 s of your voice; the app builds a pitch + log-spaced spectral profile and gates out frames that don't match. Explicit `me` / `not-me` labeling teaches it about lookalike voices or the TV.
- **Live correction** — label the most recent audio from the tray menu, the calibration HUD, or any script/hotkey via authenticated localhost IPC (`microphone-utilities send me`, `send not-me`).
- **Extreme gain control** — `--gain-db` accepts large positive boosts or attenuation (clamped ±120 dB) on your voice only; a soft-knee brickwall limiter prevents clipping at extreme boosts.
- **Automatic dynamic leveling (AGC)** — target RMS in dBFS (`--target-dbfs`, default `-16`); fast attack on loud voice, slow release so quiet speech comes up smoothly. AGC holds during pauses so it never lifts the noise floor.
- **Stereo presence from mono** — subtle high-mid presence EQ (2–5 kHz) plus a short interaural time difference (`--spatial-itd-us`, default 20 µs) and complementary level difference (`--presence-strength`, default 0.7) so a sideways mono mic sounds more direct and front-facing. Mono-compatible (L+R ≈ 2·mono).
- **Calibration HUD** — `microphone-utilities calibrate` shows live voice probability, RMS, detected pitch vs. your enrolled range, and `m` / `n` / `s` / `q` hotkeys.
- **Robust live audio path** — windowed-sinc resampler with continuous phase, PI drift correction for mismatched capture/playback clocks, jitter-buffer prefill, latency/underrun telemetry, and zero-allocation real-time callbacks.
- **Persistent settings + hot reload** — `settings.toml` next to `profile.toml` stores gain, AGC target, isolation, presence, limiter ceiling, and device names. Editing DSP fields while running takes effect immediately; live changes are saved back one field at a time.
- **Authenticated localhost IPC** — `send` commands are gated by a per-run random token stored beside the profile (`ipc.token`); override with `--token` or `MU_IPC_TOKEN`.
- **Background friendly** — `--daemon` detaches cleanly (`CreateProcessW` with an explicit handle list, so shells/pipes don't hang), and `--install-autostart` / `--uninstall-autostart` manage a per-user HKCU Run entry with no admin rights.
- **Offline WAV processing** — `process in.wav out.wav` runs the exact same DSP pipeline without audio hardware; handy for testing and batch cleanup.
- **Two run modes** — `--mode background` (default, no GUI, smallest footprint) and `--mode tray` (requires `--features tray`).
- **Low CPU** — optimized Rust release build, 1024-point real FFT per 256-sample hop with 4x pitch decimation and zero audio-thread allocations; DSP costs roughly 20–50 µs per frame on typical hardware (~0.5–1% of one core), no Python runtime, no model inference.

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

The binary is at `target\release\microphone-utilities.exe`. Omit `--features tray` if you only want the lean background process. Run `cargo test` for the unit test suite (20 tests; `--features tray` also passes).

### 2. Enroll your voice

```powershell
microphone-utilities enroll --seconds 20
```

Speak naturally at different volumes and distances. `--seconds` is clamped to 1–300. Optionally save the raw sample for review:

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

Or tune live in a terminal with the calibration HUD (program-specific `--profile` / `--input` flags are honored):

```powershell
microphone-utilities calibrate
# [m] label last voiced frame as ME
# [n] label last voiced frame as NOT ME
# [s] save profile now
# [q] quit and save (Ctrl+C also exits and saves)
```

### 4. Run

```powershell
# Efficient background process:
microphone-utilities --output "CABLE Input"

# With tray controls:
microphone-utilities --mode tray --output "CABLE Input"

# Detach into a clean background process and return to the shell immediately:
microphone-utilities --daemon --output "CABLE Input"

# Save current settings as defaults for future runs:
microphone-utilities --gain-db 6 --output "CABLE Input" --save-settings

# Start automatically at next Windows logon (per-user HKCU Run entry, no admin):
microphone-utilities --install-autostart --output "CABLE Input"
microphone-utilities --uninstall-autostart
```

The auto-start entry stores the executable plus your flags (always including `--daemon`) so it launches detached in the background. Prefer an absolute `--profile` path if you customize it; relative paths would resolve from the logon working directory.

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
| `--input <substr>` | Input device to capture (default device if omitted); `--input ""` clears a saved choice |
| `--output <substr>` | Output device (use a virtual cable to act as a mic); `--output ""` clears a saved choice |
| `--gain-db <f32>` | Extra dB gain on your voice; extreme positive/negative values allowed, clamped ±120 (use `--gain-db=-12` or `--gain-db -12`) |
| `--target-dbfs <f32>` | AGC target loudness, lower is quieter (default `-16`, clamped -60..0) |
| `--auto-level` / `--no-auto-level` | Force AGC on/off, overriding `settings.toml` |
| `--isolation <0..1>` | Strength of non-matching voice suppression (default `0.92`) |
| `--presence` / `--no-presence` | Force stereo presence enhancement on/off |
| `--presence-strength <0..1>` | Spatial widening strength (default `0.7`) |
| `--spatial-itd-us <0..60>` | Interaural time difference for the front-facing image in microseconds (default `20`) |
| `--limiter-dbfs <f32>` | Brickwall peak ceiling in dBFS (default `-0.5`, clamped -60..-0.1) |
| `--stats` | Print DSP/CPU/latency telemetry every 1 s instead of 5 s |
| `--save-settings` | Persist effective settings (including CLI overrides) to `settings.toml` |
| `--daemon` | Detach into a clean background process and return immediately (Windows) |
| `--install-autostart` / `--uninstall-autostart` | Add/remove the per-user HKCU Run logon entry |
| `--token <token>` | IPC auth token override for `send` (else `MU_IPC_TOKEN`, else `ipc.token`) |
| `--profile <path>` | Custom profile TOML path (settings/token live in the same folder) |
| `list-devices` | List input/output devices |
| `enroll --seconds N [--sample-out FILE]` | Record and learn your voice |
| `label FILE --as me\|not-me` | Train on an existing WAV sample |
| `profile-info` | Print profile stats |
| `settings` | Print resolved settings and config paths |
| `send <command>` | Send a live control command over authenticated localhost IPC |
| `process IN_WAV OUT_WAV` | Offline WAV → WAV processing |
| `calibrate` | Interactive terminal calibration HUD |
| `run` | Run the live processor (default if no subcommand given) |

### Settings file

`settings.toml` lives beside `profile.toml` (`%APPDATA%\Microphone Utilities\Microphone Utilities\config\settings.toml`):

```toml
gain_db = 0.0
target_dbfs = -16.0
auto_level = true
isolation = 0.92
presence = true
presence_strength = 0.7
spatial_itd_us = 20.0
noise_floor_dbfs = -55.0
max_agc_gain_db = 36.0
limiter_dbfs = -0.5
input = "HP Webcam"          # optional device substring
output = "CABLE Input"       # optional device substring
```

- Explicit CLI flags override the file for that run; they are **not** written on exit. Use `--save-settings` to commit them.
- Editing DSP fields in the file while running hot-reloads immediately; malformed files are ignored with a log message and numeric values are sanitized/clamped (NaN/inf replaced). Device name changes (`input`/`output`) take effect on the next start.
- Live changes from `send` or the tray (gain, isolation, auto-level, presence, presence strength) are saved immediately to `settings.toml` by updating only that field.
- Writes are atomic (temp file + rename) so a crash cannot leave half-written settings or profile files.

### Live IPC commands

The running instance listens on `127.0.0.1:47891` (localhost only) and requires a per-run token. On startup it writes a random token to `ipc.token` next to `profile.toml`; `send` reads it automatically, or pass `--token <TOKEN>` / set `MU_IPC_TOKEN`:

```powershell
microphone-utilities send status
microphone-utilities send stats
microphone-utilities send me
microphone-utilities send not-me
microphone-utilities send bypass
microphone-utilities send gain 6
microphone-utilities send gain -12
microphone-utilities send isolation 0.8
microphone-utilities send auto-level off
microphone-utilities send presence on
microphone-utilities send presence-strength 0.5
microphone-utilities send quit
```

`status` returns one line, e.g.:

```text
bypass=false voice_prob=0.00 rms_dbfs=-42.1 gain_db=6.0 target_dbfs=-16.0 auto_level=true isolation=0.92 presence=true frames=589 dsp_us=25.0 lat_ms=52 buf=2656/96000 underruns=0
```

Wrong tokens return `TCP authentication failed` (`auth failed` from the server); `status` and `send` use a simple `auth <token>` → `ok` → command → response protocol. The token file is removed when the process exits.

## How the current pipeline works

1. `cpal` captures input, decodes `f32`/`i16`/`u16` consistently, mixes to mono, and feeds 1024-sample Hann-windowed frames with a 256-sample hop. Buffers and scratch state are preallocated once; callbacks do not allocate.
2. Raw (unwindowed) frame RMS drives VAD/AGC/telemetry. `realfft` computes magnitudes → 64 log-spaced bands → z-scored feature vector (identical for live, enrollment, offline labeling, and offline processing).
3. Energy-normalized autocorrelation with parabolic interpolation estimates fundamental pitch (60–500 Hz) every 4th frame.
4. `VoiceProfile::score` blends cosine similarity against enrolled `me` / `not-me` means with an out-of-range pitch gate.
5. Noise-floor EMA, spectral-flatness penalty, and profile score produce a smoothed voice probability and gain envelope.
6. AGC drives post-gate RMS toward `--target-dbfs` while holding during silence, then applies `--gain-db`, a high-pass filter, and a 2–5 kHz presence shelf.
7. Exact Hann COLA overlap-add → soft-knee brickwall limiter → windowed-sinc resampler with PI drift correction against ring occupancy (~50 ms jitter buffer) → stereo ITD/ILD widener scaled by voice probability → preallocated ring buffer → `cpal` output stream. Bypass resets OLA/filter/resampler/widener state to switch click-free.

## License

GNU General Public License v3.0 (or any later version). See [LICENSE](LICENSE).

---

## TODO (and notes for future agents)

See [TODO.md](TODO.md) for the full tracking board. Summary of what remains:

- [ ] **Neural speaker isolation (optional `--ml` feature):** quantized ONNX speaker embedding + mask estimator via `ort`, with automatic fallback to the DSP path.
- [ ] **Audio-quality upgrades:** acoustic echo cancellation, per-band adaptive noise floor, spectral-flux transient suppression, Silero VAD option, WASAPI loopback `not-me` reference, latency presets (`--latency-ms`), true-peak lookahead limiter, live device hot-swap without restart.
- [ ] **Controls & packaging:** GUI calibration wizard (`egui`), multi-profile switching, diagnostics recorder, rotating log file for `--daemon` (detached stdio is NUL), single-instance guard, hidden VBS/shortcut autostart wrapper to avoid the brief logon console flash, profile export/import + schema migration, MSI/winget/Scoop packaging, macOS/Linux verification, localization/accessibility.
- [ ] **Security, reliability & benchmarks:** Windows named-pipe IPC with user DACL, configurable FFT/hop sizes, true high-water-mark buffer telemetry, speech-fixture benchmark harness (SI-SDR / PESQ / STOI).

### Completed (v0.1)

- [x] Exact Hann COLA overlap-add normalization + unity-gain sine test.
- [x] Unified spectral feature extraction for live, enrollment, offline labeling, and offline processing.
- [x] AGC hold during silence + spectral-flatness noise penalty + out-of-range pitch gating; raw unwindowed RMS for VAD/AGC/telemetry.
- [x] Soft-knee brickwall limiter after extreme gain; windowed-sinc resampler (chunk-invariant) + PI drift servo + jitter-buffer prefill.
- [x] True spatial/direct stereo: short ITD/ILD widener with `--presence-strength` / `--spatial-itd-us`, mono-compatible and bypass-reset.
- [x] Zero-allocation real-time callbacks, iterator-based input decoding, evict-before-push ring buffer, latency/underrun telemetry in `--stats` and IPC `status`.
- [x] 8-bit WAV centering, consistent `i16`/`u16` sample scaling, labeling feedback, and `enroll --seconds` clamp.
- [x] `ApplicationHandler` / `run_app` tray migration + `WaitUntil` state sync, threaded control loop shared with background mode.
- [x] Terminal calibration HUD (`calibrate`) with `m`/`n`/`s`/`q` and Ctrl+C.
- [x] `settings.toml` persistence, atomic writes, sanitize/clamp on load/hot-reload, CLI overrides, live one-field persistence, offline `process`, and `--stats` telemetry.
- [x] Authenticated localhost IPC (per-run token, constant-time compare, clean thread shutdown/token removal, non-finite rejection).
- [x] Per-user HKCU Run auto-start (`--install-autostart` / `--uninstall-autostart`) + `CreateProcessW` handle-list `--daemon` detach.
- [x] Unit test suite (20 tests covering pitch, features, profile scoring, unity gain, limiter, raw RMS, isolation gate, windowed-sinc resampler/chunk invariance, drift servo, spatial mono compatibility, 8-bit/16-bit/float WAV, config sanitize, IPC parse/token, Windows arg quoting).

### Notes for future agents

**Architecture (start here):**
- `src/main.rs` — clap CLI (global options + subcommands), `resolve_config`, `SharedState`/`AudioTelemetry`, `ControlMsg`, `run_processor`, `run_control_loop` (with settings hot-reload), `handle_live_label`, thread orchestration/joins.
- `src/config.rs` — `Config` (`#[serde(default)]`, DSP params + optional device substrings), `Config::load`/`sanitize`/`save`/`apply_cli`, `write_atomic`, `settings_path`, `ipc_token_path`, `resolve_profile_path` (`directories` → `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (serde TOML, atomic save), `FEATURE_BINS = 64`, `compute_features_from_spectrum`, `detect_pitch`, `score`, `learn_from_wav`, `read_wav_mono`/`write_wav_mono`, tests.
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT, 256 hop, Hann + exact COLA OLA, raw RMS, noise EMA, flatness penalty, VAD, profile scoring, smoothed gain, AGC hold, high-pass + presence shelf, soft limiter, telemetry, `reset`, `mark_last_as_me/not_me` (bool), `learn_frame`, tests.
- `src/audio.rs` — `cpal` device selection/format conversion, `open_capture`/`push_capture`, `enroll`, windowed-sinc `Resampler` + drift PI servo, `SpatialWidener`, `AudioRing` telemetry, `process_wav`, `run_live`, `InputChain`, zero-alloc `handle_input`, `push_processed_to_rb`, tests.
- `src/ipc.rs` — localhost TCP control server (`127.0.0.1:47891`), per-run token file + `auth` handshake, `parse_command`, `send_command`, `start_server` → `Option<JoinHandle<()>>`, tests.
- `src/autostart.rs` — HKCU Run install/uninstall via `reg`, Windows `quote_arg`/`launch_command`, `--daemon` `CreateProcessW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` detach, tests.
- `src/calibrate.rs` — crossterm raw-mode calibration HUD with profile save on `s`/quit.
- `src/tray.rs` — optional (`--features tray`) `tray-icon` 0.19 + `winit` 0.30 `ApplicationHandler` menu; forwards all actions through `ControlMsg`.

**Invariants & conventions:**
- Keep `--mode background` free of GUI dependencies; tray stays behind the `tray` Cargo feature. `--mode background` is the default and must not link tray crates.
- Preserve GPL-3.0-or-later licensing (`Cargo.toml` `license`, `LICENSE` file, README notice).
- Profile TOML schema must stay backward-compatible (`version = 1`); migrate in `VoiceProfile::load` if the feature vector changes. `Config` uses `#[serde(default)]` so new fields can be added safely; add new numeric fields to `Config::sanitize`.
- Any new ML dependency must be optional behind a feature so default builds stay small and fast.
- `process`, `label`, `enroll`, and live processing must share `Processor::learn_frame` / `process_frame` so features never drift. Never reintroduce a separate offline DFT path.
- Audio callbacks must not allocate, lock long, or perform I/O; all control messages go through `ControlMsg` and `run_control_loop`. `Processor` is locked only for `process_frame`/short config reads; profile clone + disk write happen after releasing the lock.
- `SharedState.running` is the single shutdown flag; CPAL error callbacks set it false, and every loop (audio status, control, IPC accept, tray wait) observes it. Main joins the IPC thread (removing the token) and, in tray mode, the control thread.
- Tray `about_to_wait` uses `WaitUntil(200 ms)` to mirror state and notice shutdown — do not switch back to `Poll`.
- Settings live edits persist only the changed field atomically; CLI overrides stay run-scoped unless `--save-settings`. Hot-reload ignores invalid TOML and sanitizes valid TOML; device changes require restart.
- IPC protocol: client sends `auth <token>\n`, server replies `ok\n` only on a constant-time match, then one command → one response line. Accepted sockets must call `set_nonblocking(false)` (Windows inheritance quirk). Token precedence: `--token` > `MU_IPC_TOKEN` > `ipc.token`.
- Auto-start uses HKCU Run (no admin; Task Scheduler root folder hits Access Denied and `/TR` has a 261-char limit). Installed command always appends `--daemon`; daemon detach must use `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (plain `Command` inherits caller stdout pipes and hangs shells). Daemon stdio is NUL, so logs are currently invisible (see TODO).
- DSP invariants: RMS is unwindowed; AGC holds when `voice_prob <= 0.45`; limiter is the last stage per hop; resampler outputs anchor to absolute input sample coordinates with 16-sample lookahead and PI drift correction called once per hop using ring occupancy; `InputChain::scratch` capacity assumes up-to-1.05x upsampling + `SINC_TAPS*2 + 16`; shrinking it risks audio-thread reallocations.
- Sample conversions: live `i16` → `/32768.0`, `u16` → `/32768.0 - 1.0`; WAV 8-bit signed-centered → `/128.0`, 16/24/32-bit → `/2^(bits-1)`; float direct; multi-channel averaged to mono. Outputs clamp then scale/round.
- `clap` global option IDs must not collide with positional args; negative numeric flags need `allow_hyphen_values = true`.

**Build environment gotcha (this machine):**
- Default Rust toolchain is `stable-x86_64-pc-windows-msvc`, but Visual Studio's `link.exe` is **not installed**, so MSVC builds fail at link time. Use `cargo +stable-x86_64-pc-windows-gnu` with MinGW-w64 on `PATH` (a portable WinLibs GCC was extracted under `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for local verification; don't commit that path).
- Verified state: 20 tests pass both with and without `--features tray`; both release variants build cleanly. Live smoke tests use `Steam Streaming Microphone` (reports 44.1 kHz, delivers ~43.4 k samples/s) → `Voicemod` and show `underruns=0` with stable ~2000-frame buffer; `--daemon` launcher returns in ~40–160 ms, token auth/cleanup and live settings persistence verified.

**Useful verification commands:**
```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu test --features tray
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
.\target\release\microphone-utilities.exe settings --gain-db 6
.\target\release\microphone-utilities.exe process in.wav out.wav
.\target\release\microphone-utilities.exe calibrate
.\target\release\microphone-utilities.exe --profile <abs profile.toml> send status
```
