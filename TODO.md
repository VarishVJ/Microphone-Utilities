# TODO

Tracking board for **Microphone Utilities**. See [README.md](README.md) for architecture and usage.

## Remaining product / feature TODO

- [ ] **Neural speaker isolation (optional feature flag):** optional `--ml` backend using quantized ONNX speaker embedding + mask estimator (`ort`), keeping the DSP path as the zero-dependency fast path.
- [ ] **True spatial/direct stereo:** short ITD (Haas 10–30 µs) + mild HRTF-ish shelf + mono-compatibility check; expose `--presence-strength`.
- [ ] **Auto-start helper:** Windows scheduled task / startup shortcut installer, `--daemon` detach flag.
- [ ] **Cross-platform verification:** macOS (CoreAudio) and Linux (PulseAudio/PipeWire) via `cpal`.
- [ ] **Calibration wizard UI:** live voice probability and pitch vs enrolled range.
- [ ] **IPC authentication token:** localhost TCP control currently has no auth; require a per-run random token stored in a user-only file.
- [ ] **Higher-quality resampler:** replace fractional linear interpolation with windowed-sinc / polyphase for large rate mismatches.
- [ ] **End-to-end latency & underrun telemetry:** add capture-to-output latency and ring-buffer underrun counts to `--stats`.

## Completed (v0.1)

- [x] **Better TV/music rejection:** spectral-flatness penalty + out-of-range pitch gate in `VoiceProfile::score`.
- [x] **Background-mode live labeling IPC:** localhost TCP `send <command>` (me, not-me, bypass, gain, isolation, auto-level, presence, status, quit).
- [x] **Persistent settings config:** `settings.toml` with gain/target/isolation/limiter/device names, CLI overrides, `--save-settings`, and live hot reload.
- [x] **Brickwall limiter:** soft-knee ceiling after `--gain-db` to prevent clipping at extreme boosts.
- [x] **Telemetry & offline processing:** `--stats` (DSP µs/frame, gain, peak, frames) plus `process in.wav out.wav` using the same DSP pipeline.
- [x] Stateful fractional resampler (continuous phase across chunks, no drift).
- [x] Exact Hann COLA overlap-add normalization + unity-gain sine test.
- [x] AGC holds during silence instead of lifting the noise floor.
- [x] `ControlMsg` channel drained on a dedicated thread in both background and tray modes.
- [x] Unified feature extraction (`Processor::learn_frame`) for live, enrollment, offline labeling, and offline processing; removed Goertzel fallback.
- [x] Tray migrated from deprecated `EventLoop::run` to `ApplicationHandler` / `run_app`.
- [x] Unit test suite: 10 tests covering pitch, cosine similarity, profile scoring, unity gain, limiter, isolation gate, resampler, and IPC parsing.

---

## Notes for future agents / agent use

**File map:**
- `src/main.rs` — clap CLI (global options), `resolve_config`, `SharedState`, `ControlMsg`, `run_control_loop` with settings hot-reload, thread orchestration.
- `src/config.rs` — `Config` (`#[serde(default)]`, DSP params + optional device substrings), `load`/`save`/`apply_cli`, `settings_path`, `resolve_profile_path` (`%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (TOML via `serde`), 64 log-spaced spectral bands (60 Hz..min(8 kHz, nyquist)), energy-normalized autocorrelation pitch detector with parabolic interpolation (60–500 Hz), `score` with spectral similarity + out-of-range pitch gate, `learn_from_wav`, `read_wav_mono`/`write_wav_mono`.
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT / 256 hop, exact Hann COLA + OLA, noise-floor EMA, spectral-flatness penalty, VAD, smoothed voice gain, AGC hold, high-pass + 2–5 kHz presence shelf, soft-knee limiter, telemetry, pitch every 4th frame, live `mark_last_as_me/not_me`, `learn_frame`.
- `src/audio.rs` — `cpal` capture/playback, substring device selection (prefers f32/48 kHz), `enroll`, `Resampler`, `process_wav`, `run_live`, ring buffer, stereo widening.
- `src/ipc.rs` — localhost TCP server on `127.0.0.1:47891`, `parse_command`, `send_command`.
- `src/tray.rs` — optional `--features tray` (`tray-icon` 0.19, `winit` 0.30 `ApplicationHandler`).

**Constraints to preserve:**
- `--mode background` (default) must not pull in GUI crates; tray stays behind the Cargo `tray` feature.
- Keep `license = "GPL-3.0-or-later"` in `Cargo.toml`, full `LICENSE`, and the GPL notice in `README.md`.
- Keep `profile.toml` schema backward-compatible (`version = 1`); migrate in `VoiceProfile::load` if the feature vector changes.
- Keep optional ML/heavy dependencies feature-gated so default builds stay small and efficient.
- Keep `process`, `label`, and live audio on the same `Processor` feature-extraction path.

**Local build environment (important):**
- Default toolchain `stable-x86_64-pc-windows-msvc` has **no `link.exe`** (VS Build Tools absent), so MSVC linking fails.
- Use the GNU toolchain: `cargo +stable-x86_64-pc-windows-gnu build --release --features tray` with MinGW-w64 (`gcc`, `dlltool.exe`) on `PATH`. Portable WinLibs GCC was extracted locally under `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for verification — never commit machine-specific paths.
- Verified: `cargo test` (10 passed), both release variants build cleanly, CLI/IPC/offline processing smoke-tested.

**Verification commands:**
```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
.\target\release\microphone-utilities.exe settings --gain-db 6
.\target\release\microphone-utilities.exe send status
```
