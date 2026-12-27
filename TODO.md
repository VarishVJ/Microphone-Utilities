# TODO

Tracking board for **Microphone Utilities**. See [README.md](README.md) for architecture and usage.

## Product / feature TODO

- [ ] **Neural speaker isolation (optional feature flag):** optional `--ml` backend using quantized ONNX speaker embedding + mask estimator (`ort`), keeping the current DSP path as the zero-dependency fast path.
- [ ] **Better TV/music rejection:** add spectral-flatness / harmonicity features or a non-speech classifier so music and TV audio are suppressed even when loud.
- [ ] **True spatial/direct stereo:** short ITD (Haas 10–30 µs) + mild HRTF-ish shelf + mono-compatibility check; expose `--presence-strength`.
- [ ] **Background-mode live labeling IPC:** FIFO/named-pipe/hotkey to send `LabelMe` / `LabelNotMe` without tray mode.
- [ ] **Auto-start helper:** Windows scheduled task / startup shortcut installer, `--daemon` detach flag.
- [ ] **Persistent settings config:** separate settings TOML for gain, target dBFS, isolation, device names; hot reload.
- [ ] **Brickwall limiter** after `--gain-db` to prevent clipping at extreme boosts.
- [ ] **Telemetry & benchmarks:** `--stats` for latency/CPU and WAV fixture test harness.
- [ ] **Cross-platform & offline mode:** macOS/Linux via `cpal`, plus `process in.wav out.wav` offline mode.
- [ ] **Calibration wizard UI:** live voice probability and pitch vs enrolled range.

## Known issues to fix first

- [ ] `audio.rs::push_processed_to_rb` resampling phase is approximate at mismatched input/output rates; use a proper fractional resampler or lock both device rates.
- [ ] `dsp.rs::process_frame` inverse-FFT overlap-add normalization is approximate; derive exact Hann COLA constant and test unity gain with a sine wave.
- [ ] AGC decays toward 1.0 during silence and can lift the noise floor; hold/freeze AGC below voice threshold.
- [ ] `ControlMsg` channel is only drained in background mode; wire tray controls through the same loop or apply directly.
- [ ] Unify feature scaling between `profile.rs::compute_features` (Goertzel, offline) and `compute_features_from_spectrum` (live FFT).
- [ ] Migrate `tray.rs` from deprecated `winit::EventLoop::run` to `ApplicationHandler`/`run_app`.
- [ ] Add unit tests for pitch detection, spectral features, profile scoring, and DSP gain behavior.

---

## Notes for future agents / agent use

**File map:**
- `src/main.rs` — CLI (`clap`), `SharedState`, `ControlMsg`, background control loop.
- `src/config.rs` — `Config` and profile path resolution (`%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (TOML via `serde`), 64 log-spaced spectral bands (60 Hz..min(8 kHz, nyquist)), normalized autocorrelation pitch detector (60–500 Hz), `score` blending `me` vs `not-me` cosine similarity with pitch range, `learn_from_wav` via `hound`.
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT / 256 hop, Hann + OLA, noise-floor EMA, VAD, smoothed voice gain, AGC, high-pass + 2–5 kHz presence shelf, live `mark_last_as_me/not_me`.
- `src/audio.rs` — `cpal` capture/playback, substring device selection (prefers f32/48 kHz), `enroll`, `run_live`, ring buffer, resampling, stereo widening.
- `src/tray.rs` — optional `--features tray` (`tray-icon` 0.19, `muda` 0.15, `winit` 0.30).

**Constraints to preserve:**
- `--mode background` (default) must not pull in GUI crates; tray stays behind the Cargo `tray` feature.
- Keep `license = "GPL-3.0-or-later"` in `Cargo.toml`, full `LICENSE`, and the GPL notice in `README.md`.
- Keep `profile.toml` schema backward-compatible (`version = 1`); migrate in `VoiceProfile::load` if the feature vector changes.
- Keep optional ML/heavy dependencies feature-gated so default builds stay small and efficient.

**Local build environment (important):**
- Default toolchain `stable-x86_64-pc-windows-msvc` has **no `link.exe`** (VS Build Tools absent), so MSVC linking fails.
- Use the GNU toolchain: `cargo +stable-x86_64-pc-windows-gnu build --release --features tray` with MinGW-w64 (`gcc`, `dlltool.exe`) on `PATH`. Portable WinLibs GCC was extracted locally under `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for verification — never commit machine-specific paths.
- Verified: release binary builds, `--help` and `list-devices` run cleanly.

**Verification commands:**
```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
```
