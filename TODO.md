# TODO

Tracking board for **Microphone Utilities**. See [README.md](README.md) for architecture and usage.

## Remaining product / feature TODO

### Core audio quality
- [ ] **Neural speaker isolation (optional `--ml` feature):** quantized ONNX speaker embedding (ECAPA/Silero-style) + small mask estimator via `ort`, with automatic fallback to the DSP path and a `--ml-model <path>` flag.
- [ ] **Acoustic echo cancellation (AEC):** subtract speaker/loopback leakage when the user monitors themselves through speakers.
- [ ] **Per-band adaptive noise floor:** replace the single broadband `noise_ema` with log-band EMAs so steady hum/fan noise is removed without gating speech formants.
- [ ] **Transient suppression:** detect keyboard clicks, door slams, and desk taps via spectral flux and attenuate them without clipping speech.
- [ ] **Dedicated VAD model:** optional Silero VAD for cleaner speech/noise decisions in reverberant rooms.
- [ ] **WASAPI loopback negative reference:** capture TV/PC speaker output as an automatic `not-me` reference for the profile.
- [ ] **Latency presets:** `--latency-ms low|normal|ultra` tuning FFT/hop size (e.g. 512/128 for low latency) with a documented CPU/latency tradeoff.
- [ ] **True-peak lookahead limiter:** oversampled/inter-sample peak detection so extreme gain cannot clip after DAC reconstruction.
- [ ] **Live stream recovery / device hot-swap:** re-open capture/playback when a device is unplugged or the default device changes, without restarting the process.

### Controls, UX & packaging
- [ ] **GUI calibration wizard:** `egui` window showing live voice probability, pitch vs enrolled range, and one-click `me` / `not-me` labeling (the terminal HUD is already available).
- [ ] **Multi-profile support:** switch between saved profiles (`--profile` / tray / IPC `profile <name>`) for different rooms or microphones.
- [ ] **Diagnostics recorder:** `--record-debug <dir>` writes raw + processed WAV snippets when voice probability is low for post-mortem tuning.
- [ ] **Rotating file log for `--daemon` (and auto-start):** detached processes have NUL stdio, so expose `--log-file` with rotation to make background failures diagnosable.
- [ ] **Single-instance guard:** named mutex or IPC probe so double-launch / logon auto-start cannot create two competing audio engines (second instance currently only disables its own IPC when the port is busy).
- [ ] **Hidden auto-start launcher:** HKCU Run launches a console-subsystem exe with `--daemon`; a generated VBS/shortcut wrapper would remove the brief logon console flash entirely.
- [ ] **Profile backup, version migration & import/export:** `profile export/import/reset` commands and guarded `version = 1` schema migration (atomic writes already in place).
- [ ] **Packaging:** MSI installer / winget / Scoop manifest and a Windows Service option.
- [ ] **Cross-platform verification:** macOS (CoreAudio) and Linux (PulseAudio/PipeWire) builds and CI matrix.
- [ ] **Localization & accessibility:** localized tray/status messages, clear tooltips, and documented keyboard shortcuts.

### Security, reliability & performance
- [ ] **Benchmark harness with real speech fixtures:** recorded WAV corpus + latency, CPU, and signal-quality metrics (SI-SDR / PESQ / STOI).
- [ ] **Windows named-pipe IPC with user DACL:** replace localhost TCP + token file with a per-user pipe, avoiding the fixed port entirely.
- [ ] **Configurable DSP frame/hop sizes:** plumb `fft_len`/`hop` through `Processor` and config (currently hardcoded to 1024/256); required for latency presets and low-latency tuning.
- [ ] **High-water-mark buffer telemetry:** track true max ring occupancy separately from the fixed 2 s capacity shown in `status` (`buf=used/capacity`).

## Completed (implemented on top of the v0.1 baseline)

### Audio & DSP
- [x] **True spatial/direct stereo:** `SpatialWidener` applies a short interaural time difference (default 20 µs, `--spatial-itd-us` 0..60) plus complementary ILD, scaled by `--presence-strength` and live voice probability; L+R ≈ 2·mono (mono-compatibility test).
- [x] **Higher-quality resampler:** 32-tap Blackman-windowed sinc resampler anchored to absolute input coordinates, continuous phase across chunks, chunk-size-invariant test.
- [x] **Drift correction + jitter buffer:** PI servo on ring-buffer occupancy (~50 ms target, ±3% clamp) compensates independent capture/playback clocks (verified on a virtual device reporting 44.1 kHz but delivering ~43.4 k samples/s).
- [x] **Zero-allocation real-time callbacks:** preallocated `InputChain` scratch buffers, iterator-based input streaming, no per-callback conversion buffers, evict-before-push ring buffer and pop-before-push timestamp deque so preallocated containers never grow on audio threads.
- [x] **Bypass state hygiene:** toggling bypass resets `Processor` overlap-add/smoothing, resampler, and widener state to avoid transition clicks.
- [x] **8-bit WAV support fix:** `read_wav_mono` divides signed-centered 8-bit samples by 128; covered by a WAV test.
- [x] **Consistent sample conversion + true RMS:** live `i16` decode uses `/32768.0`, `u16` uses `/32768.0 - 1.0`; windowed-sinc output rounded on encode; VAD/AGC/telemetry RMS is computed on the unwindowed frame (Hann window previously under-reported by ~3 dB).

### Controls, UX & reliability
- [x] **Auto-start helper + `--daemon` detach:** per-user HKCU Run entry via `reg add` (no admin needed; avoids Task Scheduler access/261-char issues) with `--install-autostart` / `--uninstall-autostart`; detached child launched via `CreateProcessW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` so caller pipes are not held open. Auto-start entry includes `--daemon` so no foreground console is left behind.
- [x] **Terminal calibration HUD:** `microphone-utilities calibrate` shows voice probability bar, RMS, detected pitch vs enrolled range, live hotkeys `m`/`n`/`s`/`q` (+ Ctrl+C).
- [x] **IPC authentication token:** per-run `OsRng` token stored beside profile (`ipc.token`), constant-time comparison, `auth <token>` → `ok` handshake, `--token` / `MU_IPC_TOKEN` overrides, rejected non-finite args, token removed deterministically when the joined IPC thread exits.
- [x] **End-to-end latency & underrun telemetry:** ring-buffer timestamps report `lat_ms`, `buf=used/capacity`, and `underruns` in both `--stats` and IPC `status`.
- [x] **IPC server clean shutdown + socket handling:** non-blocking accept loop; accepted sockets forced back to blocking mode (Windows nonblocking inheritance bug) with 2 s read/write timeouts; IPC thread joined on exit.
- [x] **Tray checkbox synchronization:** tray mirrors processor state every `WaitUntil` wake (200 ms, no busy `Poll` loop); tray gain clamp matches config/CLI/IPC (±120 dB).
- [x] **Config hygiene:** `--input ""` / `--output ""` clears persisted devices; `Config::sanitize` clamps and repairs NaN/inf/out-of-range TOML values on load and hot-reload; atomic temp+rename writes for settings/profile; live control changes persist only the changed field immediately (one-off CLI flags are not baked into `settings.toml`); invalid hot-reload edits are ignored.
- [x] **Labeling feedback:** live `me` / `not-me` (IPC, tray) reports when no voiced frame is available, reports save failures, and saves a cloned profile outside the DSP lock.

### Known baseline items (from the original v0.1 list)
- [x] **Better TV/music rejection:** spectral-flatness penalty + out-of-range pitch gate in `VoiceProfile::score`.
- [x] **Background-mode live labeling IPC:** localhost TCP `send <command>` (me, not-me, bypass, gain, isolation, auto-level, presence, presence-strength, status, quit).
- [x] **Persistent settings config:** `settings.toml` with gain/target/isolation/limiter/device names, CLI overrides, `--save-settings`, and live hot reload.
- [x] **Brickwall limiter:** soft-knee ceiling after `--gain-db` to prevent clipping at extreme boosts.
- [x] **Telemetry & offline processing:** `--stats` (DSP µs/frame, gain, peak, frames) plus `process in.wav out.wav` using the same DSP pipeline.
- [x] Exact Hann COLA overlap-add normalization + unity-gain sine test.
- [x] AGC holds during silence instead of lifting the noise floor.
- [x] `ControlMsg` channel drained on a dedicated thread in both background and tray modes.
- [x] Unified feature extraction (`Processor::learn_frame`) for live, enrollment, offline labeling, and offline processing.
- [x] Tray migrated to `ApplicationHandler` / `run_app`.
- [x] Unit test suite (now **20 tests** across pitch, features, profile scoring, unity gain, limiter, raw RMS, isolation gate, resamplers, monotonic spatial widening, drift servo, 8-bit/16-bit/float WAV, sanitize, IPC parsing/token, argument quoting).

---

## Notes for future agents / agent use

**File map:**
- `src/main.rs` — clap CLI (global options + `enroll`, `label`, `profile-info`, `settings`, `send`, `process`, `calibrate`, `run`), `resolve_config`, `SharedState`/`AudioTelemetry`, `ControlMsg`, `run_processor`, `run_control_loop` (live persistence + hot reload), `handle_live_label`, tray/IPC/audio thread orchestration and joins.
- `src/config.rs` — `Config` (`#[serde(default)]`, DSP params + `presence_strength`/`spatial_itd_us` + optional device substrings), `load`/`sanitize`/`save`/`apply_cli`, `write_atomic` (sibling `.tmp` then rename, direct-write fallback), `settings_path`, `ipc_token_path`, `resolve_profile_path` (`directories` → `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (TOML via `serde`, atomic save), `FEATURE_BINS = 64` log-spaced bands (60 Hz..min(8 kHz, nyquist)), energy-normalized autocorrelation pitch detector 60–500 Hz with parabolic interpolation, `score` (spectral + pitch gate), `learn_from_wav`, `read_wav_mono`/`write_wav_mono`, WAV tests.
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT / 256 hop, raw-input RMS, noise-floor EMA, spectral-flatness penalty, VAD, smoothed voice gain, AGC hold, high-pass + 2–5 kHz presence shelf, spectrum gain + soft-knee limiter, telemetry, pitch every 4th frame, `reset`, `mark_last_as_me/not_me` (return bool), `learn_frame`.
- `src/audio.rs` — `cpal` device picking/format conversion, `open_capture` + `push_capture` (single lock per callback), `enroll` (seconds clamped 1..300), `Resampler` (windowed-sinc + PI drift servo), `SpatialWidener`, `AudioRing` (latency/underrun telemetry), `process_wav`, `run_live`, `InputChain`, `handle_input` (iterator-based zero-alloc path), `push_processed_to_rb`.
- `src/ipc.rs` — localhost TCP server on `127.0.0.1:47891`, per-run token file + constant-time auth handshake, `parse_command`, `send_command`, `start_server` returns `Option<JoinHandle<()>>`.
- `src/autostart.rs` — HKCU Run install/uninstall (`reg add`/`query`/`delete`), `launch_command`/`quote_arg` for Windows command-line quoting, `--daemon` detach via raw `CreateProcessW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (NUL stdio only).
- `src/calibrate.rs` — crossterm raw-mode terminal HUD; restores cursor/raw mode via `RawModeGuard`; saves profile on `s` / quit.
- `src/tray.rs` — optional (`--features tray`) `tray-icon` 0.19 + `winit` 0.30 `ApplicationHandler` menu; forwards all actions through `ControlMsg`.

**Threading & locking contract:**
- Audio callbacks must never allocate or block: `InputChain` buffers, `Resampler::history`, `SpatialWidener::delay`, ring `samples`, and timestamp `stamps` are all preallocated and must stay capacity-safe. Never add grows/`format!`/I/O inside `handle_input`, `push_processed_to_rb`, or CPAL callbacks.
- `Processor` is behind `parking_lot::Mutex`; audio callbacks lock it only for `process_frame` (and briefly for config reads); the control thread clones the profile and releases the lock before writing `profile.toml`. Never held across disk I/O on audio thread.
- `SharedState.running` is the single shutdown flag. CPAL stream error callbacks set it to `false` so device failures exit cleanly instead of leaving silent processes. Every loop (audio status, control loop, IPC accept, tray `about_to_wait`) observes it.
- Control changes flow through `ControlMsg` → `run_control_loop` → `processor.lock().config`. Never mutate `processor.config` from audio callbacks.
- Background mode runs `run_control_loop` on the main thread. Tray mode runs it on `mu-control` and joins it after the event loop stops. `mu-ipc` is joined in `main`; normal exit removes `ipc.token`, with a fallback remove if join panics.
- Tray uses `ControlFlow::WaitUntil(now + 200 ms)` in `about_to_wait`; do not revert to `Poll` (busy-burns CPU). `run_tray` must own the main thread on Windows.

**IPC contract:**
- Client connects to `127.0.0.1:47891`, sends `auth <token>\n`; server replies `ok\n` only after valid constant-time comparison. Client then sends one command line; server replies one response line (for `quit`, control loop may process asynchronously — response is `ok` after enqueue).
- Token precedence: `--token` > `MU_IPC_TOKEN` > `<profile dir>/ipc.token` written by the server on start (`OsRng`, 24 random bytes hex). If port bind fails, IPC is disabled, no token is written, and `main` omits the token path log line.
- Accepted sockets must be forced `set_nonblocking(false)` on Windows (they can inherit non-blocking from the listener). Timeouts are 2 s.
- Commands: `me`/`label me`, `not-me`/`label not-me`, `bypass`/`toggle`, `gain N`, `isolation N`, `auto-level on|off`, `presence on|off`, `presence-strength N`, `status`/`stats`, `quit`/`stop`. Non-finite numeric args are rejected by `parse_command`; control loop clamps gain ±120 dB, isolation/presence-strength 0..1, spatial ITD 0..60 µs, limiter -60..-0.1 dBFS.
- `status` fields: `bypass voice_prob rms_dbfs gain_db target_dbfs auto_level isolation presence frames dsp_us lat_ms buf=used/capacity underruns`. `max_buffered_frames` telemetry currently stores ring capacity (96 000 frames = 2 s @ 48 k), not a high-water mark.

**Persistence, config & profile invariants:**
- `Config::load` and hot-reload both call `Config::sanitize()` (non-finite → default, out-of-range clamped, blank device names cleared). Keep new numeric fields clamped there too; `Config` uses `#[serde(default)]` for backward compatibility.
- CLI overrides apply for that run only and are **not** written on exit. `--save-settings` persists the effective config immediately. Live IPC/tray changes do read-modify-write of only their field in `settings.toml` (atomic) so unrelated CLI overrides are not baked in.
- Hot-reload in `run_control_loop` compares file text, ignores parse errors with a log, and only updates `processor.config` DSP params; device name changes take effect on next restart. Audio stream is not reopened live.
- Profile saves (`save`, live labels, calibrate `s`/quit, exit) are atomic (`write_atomic`). Profile schema is `version = 1` with `FEATURE_BINS = 64`; changing the bin layout requires a migration in `VoiceProfile::load`.
- Settings/profile/tokens live beside the profile file: `settings.toml`, `ipc.token`.

**DSP invariants & tuning pitfalls:**
- Analysis and synthesis use the same Hann window; exact COLA normalization is `1 / (fft_len * mean(sum_k window[(i + k*hop) % fft_len]^2))`. Changing `fft_len`/`hop` requires recomputing `cola_norm` (done in `Processor::new`); currently hardcoded 1024/256 (see remaining TODO).
- `realfft` inverse FFT is unnormalized; do not add another 1/N.
- RMS/VAD/AGC use raw unwindowed input; do not switch back to `inbuf` RMS (Hann lowers RMS ~3 dB and skews target levels).
- Feature extraction MUST remain shared for live, `enroll`, `label`, and `process` via `Processor::learn_frame` / `process_frame` → `compute_features_from_spectrum`. Never add a separate offline DFT path.
- AGC holds (does not decay) when `voice_prob <= 0.45`; decaying toward 1.0 during silence lifts the noise floor. `learn_frame` gates on raw RMS >= -50 dBFS, not VAD/profile, so enrollment includes any sufficiently loud frame.
- Keep `--gain-db` capable of extreme values (±120 clamp); soft limiter (`soft_limit`, asymptote 1.0, ceiling from `limiter_dbfs`) is the last DSP stage per hop before resampling.
- Resampler outputs are anchored to absolute input coordinates and need `SINC_TAPS/2 = 16` samples of lookahead before emitting; `handle_input` calls `set_drift_correction(occupancy, target)` once per hop using ring occupancy, with integral term clamped ±0.03 (assert chunk-size invariance when changing kernel/drain logic).
- `InputChain::scratch` capacity assumes upsampling + 1.05 drift margin + `SINC_TAPS*2 + 16`; recalculate if resampler ratio/clamp changes.
- Bypass transition resets Processor OLA/smoothing, resampler, and widener. In bypass, input hops pass through raw (still resampled/sent to stereo ring).
- `SpatialWidener` keeps L+R ≈ 2·s for mono compatibility; width per sample = `presence_strength * voice_prob` (zero in bypass), ILD factor = `(width * 0.18).clamp(0, 0.25)`.
- Avoid acoustic feedback: when routing to a virtual cable, do not monitor that cable through speakers while using a physical mic in the same room.

**Auto-start / daemon notes (Windows):**
- Auto-start uses per-user `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value name `Microphone Utilities`; no admin rights required. Task Scheduler root folder fails with Access Denied in this environment, and `/TR` has a 261-char limit, which is why HKCU Run is used instead. Uninstall treats a missing value as success.
- Auto-start command line is rebuilt from current exe + all CLI args (minus `--daemon`/`--install-autostart`/`--uninstall-autostart`) and always appends `--daemon`. Note: relative `--profile` paths are stored as given; pass an absolute `--profile` path if you rely on auto-start.
- `--daemon` uses `CreateProcessW` with `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` listing only a NUL handle; plain `std::process::Command` inherits the caller's stdout/stderr pipe handles and makes shells/scripts hang until the daemon exits. `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` is a `usize` attribute constant in `windows-sys 0.59`. Verify daemon returns quickly and child survives parent exit.
- Detached child stdio is NUL, so daemon logs are not visible; see remaining TODO for file logging. `--install-autostart` with `--daemon` also present is fine (`--daemon` is filtered then re-appended once).

**Sample conversion checklist:**
- Live/input: `i16` → `/32768.0`; `u16` → `x / 32768.0 - 1.0`; `f32` direct.
- Live output: `i16` → `(clamp(x,-1,1) * 32767.0).round()`; `u16` → `(((clamp(x,-1,1) * 0.5) + 0.5) * 65535.0).round()`; `f32` direct from ring.
- WAV read: 8-bit PCM via hound is already signed-centered (-128..127) → `/128.0`; 16/24/32-bit int → `/2^(bits-1)`; float direct; multi-channel → average to mono. WAV write: clamp → `* i16::MAX` 16-bit mono.
- `clap` global options must not collide with subcommand positional names; negative values need `allow_hyphen_values = true`.

**Local build environment (important):**
- Default toolchain `stable-x86_64-pc-windows-msvc` has **no `link.exe`** (VS Build Tools absent), so MSVC linking fails.
- Use GNU toolchain: `cargo +stable-x86_64-pc-windows-gnu ...` with MinGW-w64 (`gcc`, `dlltool.exe`) on `PATH`. Portable WinLibs GCC was extracted locally under `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for verification — never commit machine-specific paths.
- Tray deps (`tray-icon`, `winit`, `image`) are behind Cargo feature `tray`; default release build stays GUI-free.
- Verified state: **20 tests pass** with and without `--features tray`; both release variants build cleanly.

**Verification commands:**
```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu test --features tray
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
.\target\release\microphone-utilities.exe settings --gain-db 6
.\target\release\microphone-utilities.exe process in.wav out.wav --gain-db 6 --no-auto-level
.\target\release\microphone-utilities.exe calibrate
.\target\release\microphone-utilities.exe --daemon --profile <abs profile.toml> --input <in> --output <out>
.\target\release\microphone-utilities.exe --profile <abs profile.toml> send status
.\target\release\microphone-utilities.exe --profile <abs profile.toml> send quit
.\target\release\microphone-utilities.exe --install-autostart --profile <abs profile.toml>
.\target\release\microphone-utilities.exe --uninstall-autostart
```

**Smoke-test recipe used on this machine (audio hardware varies):**
- Use `%TEMP%\opencode\mu_smoke*` for profile/settings and test output device `Voicemod`; input `Steam Streaming Microphone` reports 44.1 kHz but delivers ~43.4 k samples/s, which the drift PI servo corrects (expect `underruns=0` and stable `buf` near ~2000 frames over several seconds).
- `--daemon` launcher should return in well under 1 s (observed ~36–160 ms), write `ipc.token` beside profile shortly after, accept `status`/`gain`/`presence-strength`, reject wrong tokens with `auth failed`, persist live changes to `settings.toml`, and remove the token on `quit` with no leftover `microphone-utilities` process.
- Verify `--install-autostart` registry value with `reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v "Microphone Utilities"` and that its command ends with `--daemon`; verify uninstall is idempotent.
- Never commit local MinGW paths or test artifacts.
