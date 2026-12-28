# TODO

Tracking board for **Microphone Utilities**. See [README.md](README.md) for usage and [AGENTS.md](AGENTS.md) for agent notes, architecture, invariants, and verification recipes.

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
- [ ] **Hidden auto-start launcher:** HKCU Run launches a console-subsystem exe with `--daemon`; a generated VBS/shortcut wrapper would remove the brief logon console flash entirely.
- [ ] **Profile backup, version migration & import/export:** `profile export/import/reset` commands and guarded `version = 1` schema migration (atomic writes already in place).
- [ ] **Packaging:** MSI installer / winget / Scoop manifest and a Windows Service option.
- [ ] **Cross-platform verification:** macOS (CoreAudio) and Linux (PulseAudio/PipeWire) builds and CI matrix.
- [ ] **Localization & accessibility:** localized tray/status messages, clear tooltips, and documented keyboard shortcuts.

### Security, reliability & performance
- [ ] **Benchmark harness with real speech fixtures:** recorded WAV corpus + latency, CPU, and signal-quality metrics (SI-SDR / PESQ / STOI).
- [ ] **Windows named-pipe IPC with user DACL:** replace localhost TCP + token file with a per-user pipe, avoiding the fixed port entirely.
- [ ] **Configurable DSP frame/hop sizes:** plumb `fft_len`/`hop` through `Processor` and config (currently hardcoded to 1024/256); required for latency presets and low-latency tuning.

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
- [x] **Auto-start helper + `--daemon` detach + rotating log file:** per-user HKCU Run entry via `reg add` (no admin needed; avoids Task Scheduler access/261-char issues) with `--install-autostart` / `--uninstall-autostart`; detached child launched via `CreateProcessW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` so caller pipes are not held open. Auto-start entry includes `--daemon` so no foreground console is left behind. `--daemon --log-file <PATH>` redirects child stdout/stderr to an append handle (rotates to `<PATH>.old` above 5 MB); launch-control flags are stripped from the child command line.
- [x] **Single-instance guard + profile write protection:** session-local named mutex (`Local\Microphone Utilities live processor`) rejects a second live processor before it touches audio devices/IPC; `enroll`/`label`/`calibrate` also take the mutex so external profile writers cannot clobber a running instance's in-memory profile.
- [x] **True high-water ring telemetry:** `peak_buffered_frames` (`peak_buf=`) tracks observed max ring occupancy via `fetch_max`, separate from the fixed 2 s capacity (`buf=used/capacity`), in both `--stats` and IPC `status`.
- [x] **Robustness fixes:** AGC gain resets to 1.0 when `auto_level` is disabled; corrupt/wrong-size/non-finite profiles are hard errors instead of silently resetting to defaults (`load_or_default`) with legacy pitch metadata repaired; WAV decode errors propagate; profile writes round to i16; mono-only output devices fall back to 1 channel; `i32`/`u32`/`f64` live audio formats supported; daemon log-file rotation and profile-path resolution ordering fixed.
- [x] **Terminal calibration HUD:** `microphone-utilities calibrate` shows voice probability bar, RMS, detected pitch vs enrolled range, live hotkeys `m`/`n`/`s`/`q` (+ Ctrl+C).
- [x] **IPC authentication token:** per-run `OsRng` token stored beside profile (`ipc.token`), constant-time comparison, `auth <token>` → `ok` handshake, `--token` / `MU_IPC_TOKEN` overrides, rejected non-finite args, token removed deterministically when the joined IPC thread exits.
- [x] **End-to-end latency & underrun telemetry:** ring-buffer timestamps report `lat_ms`, `buf=used/capacity`, and `underruns` in both `--stats` and IPC `status`.
- [x] **IPC server clean shutdown + socket handling:** non-blocking accept loop; accepted sockets forced back to blocking mode (Windows nonblocking inheritance bug) with 2 s read/write timeouts; IPC thread joined on exit.
- [x] **Tray checkbox synchronization:** tray mirrors processor state every `WaitUntil` wake (200 ms, no busy `Poll` loop); tray gain clamp matches config/CLI/IPC (±120 dB).
- [x] **Config hygiene:** `--input ""` / `--output ""` clears persisted devices; `Config::sanitize` clamps and repairs NaN/inf/out-of-range TOML values on load and hot-reload; atomic temp+rename writes for settings/profile; live control changes persist only the changed field immediately (one-off CLI flags are not baked into `settings.toml`); invalid hot-reload edits are ignored.
- [x] **Labeling feedback:** live `me` / `not-me` (IPC, tray) reports when no voiced frame is available, reports save failures, and saves a cloned profile outside the DSP lock.
- [x] **Modular feature install/uninstall + Feature Manager UI + usage recommendations:** single binary with per-feature gates stored in `features.toml` beside the profile; install-time selection (`install`, `install --only`, `install --ui` browser picker with a minimal preset), post-install `features install/uninstall` (CLI or localhost token-protected browser UI), side effects (turn off settings, remove HKCU Run entry when `autostart` is removed), gated commands/IPC/tray/audio segments, per-feature usage tracking (live heartbeat, IPC, one-shot commands, `--autostarted` for autostart), unused-feature uninstall recommendations (default 30 days, core excluded, per-feature never-recommend, reset usage), recommendation cancel icon ("Turn off these recommendations") and gear settings dialog, and cross-process feature-state locking with merge on flush.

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
- [x] Unit test suite (now **32 tests** across pitch, features, profile scoring/corruption handling, unity gain, limiter, raw RMS, AGC disable reset, isolation gate, resamplers, monotonic spatial widening, drift servo, 8-bit/16-bit/float WAV, sanitize, IPC parsing/token, argument quoting, single-instance mutex, feature catalog/install/uninstall/gates/recommendations, usage-tracker merge under concurrent CLI writes, and Feature Manager HTTP actions).

---

## Agent notes

Architecture, threading/locking, IPC, auto-start/daemon, DSP invariants, sample conversions, build environment, verification commands, and smoke-test recipes now live in [AGENTS.md](AGENTS.md).
