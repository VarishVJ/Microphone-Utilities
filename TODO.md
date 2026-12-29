# TODO

Tracking board for **Microphone Utilities**. See [README.md](README.md) for usage and [AGENTS.md](AGENTS.md) for agent notes, architecture, invariants, and verification recipes.

## Path to v1.0.0-beta.1

The 0.5.0 milestone is halfway by version number, not a claim that the product is halfway through validation. v0.7.0 added the first native Rust UI, setup wizard, and a working self-uninstall; v0.8.0 turns it into a real standalone desktop app and makes program-folder removal on uninstall optional. The beta gate is based on measurable reliability and user-facing readiness:

- [x] **v0.5.0 — CI baseline:** configure the automated test suite for Windows, Linux, and macOS plus the optional Windows tray build.
- [x] **v0.6.0 — Automatic updates (shipped in v0.7.0):** verified GitHub Releases auto-updates, a Feature Manager Updates panel with a Check for updates button, and selectable install timing (immediate, background, on exit, next launch). The 0.6.0 build was not published as a separate release because 0.7.0 was made right after it.
- [x] **v0.7.0 — Native Rust UI, setup wizard, reliable uninstall, published release:** egui settings window, Windows folder-picker setup wizard, `--uninstall` cleanup path, and the release workflow that builds/packages/smoke-tests Windows assets.
- [x] **v0.8.1 — Desktop app polish and fixes:** visible Start/Stop buttons, enforced dark theme, readable sidebar footer, stale status clearing, aligned device pickers, full-width cards, compact profile details; manual check under Wine with virtual audio; published release with checksums.
- [x] **v0.8.0 — Native desktop app + optional uninstall removal:** GUI-subsystem EXE opens a full Rust/egui app (Home, Features, Updates, Recommendations) with Start/Stop, live telemetry, devices, and enrollment; Windows-native setup/uninstall integration; uninstall asks whether to remove the program folder and supports `--remove-files`/`--keep-files` and `uninstall.cmd /S`/`/KEEP`; published release with checksums.
- [ ] **Next — Audio quality evidence:** add a redistributable, consented speech/noise fixture set and report latency, CPU, and objective quality metrics.
- [ ] **v0.9.0 — Profile workflows:** support multiple named profiles with explicit import/export, live switching, and backward-compatible migration tests.
- [ ] **v0.9.0 — Diagnostics and recovery:** add opt-in, bounded debug capture with clear privacy controls and tests for disk-full/interrupted writes.
- [ ] **v0.10.0 — Release candidate hardening:** verify upgrade/uninstall behavior, checksums, profile migration, and documented support boundaries on each supported platform.
- [ ] **v1.0.0-beta.1 — Beta readiness:** publish known limitations, collect reproducible issue reports, and require the release checklist and CI to pass before tagging.

## Remaining product / feature TODO

### Core audio quality
- [ ] **Neural speaker isolation (optional `--ml` feature):** quantized ONNX speaker embedding (ECAPA/Silero-style) + small mask estimator via `ort`, with automatic fallback to the DSP path and a `--ml-model <path>` flag.
- [ ] **Acoustic echo cancellation (AEC):** subtract speaker/loopback leakage when the user monitors themselves through speakers.
- [ ] **Dedicated VAD model:** optional Silero VAD for cleaner speech/noise decisions in reverberant rooms.
- [ ] **WASAPI loopback negative reference:** capture TV/PC speaker output as an automatic `not-me` reference for the profile.

### Controls, UX & packaging
- [ ] **GUI calibration wizard:** `egui` window showing live voice probability, pitch vs enrolled range, and one-click `me` / `not-me` labeling (the terminal HUD is already available).
- [ ] **Multi-profile support:** switch between saved profiles (`--profile` / tray / IPC `profile <name>`) for different rooms or microphones.
- [ ] **Diagnostics recorder:** `--record-debug <dir>` writes raw + processed WAV snippets when voice probability is low for post-mortem tuning.
- [ ] **Packaging:** MSI installer / winget / Scoop manifest and a Windows Service option (the self-extracting per-user setup EXE ships in v0.3).
- [ ] **Cross-platform verification:** exercise real CoreAudio and PulseAudio/PipeWire devices, document per-platform support boundaries, and fix any platform-specific runtime gaps found by CI.
- [ ] **Localization & accessibility:** localized tray/status messages, clear tooltips, and documented keyboard shortcuts.

### Security, reliability & performance
- [ ] **Benchmark harness with real speech fixtures:** recorded WAV corpus + latency, CPU, and signal-quality metrics (SI-SDR / PESQ / STOI).
- [ ] **Windows named-pipe IPC with user DACL:** replace localhost TCP + token file with a per-user pipe, avoiding the fixed port entirely.

## Completed (implemented on top of the v0.1 baseline)

### v0.8 native desktop app, optional uninstall removal & Windows integration
- [x] **Real native desktop app (Windows GUI subsystem):** the installed EXE is a windowed Rust app (no terminal). No arguments or shortcuts open the full egui/eframe window: Home (Start/Stop background processor, live telemetry and controls, input/output device pickers, sound settings, voice profile summary, background enrollment with progress), Features, Updates, and Recommendations. CLI arguments still attach the console; `ui` opens the window explicitly; closing the window leaves the background processor running.
- [x] **Optional program-folder removal on uninstall:** bare `--uninstall` asks with a native Yes/No/Cancel dialog (Yes removes the folder, No keeps files, Cancel aborts); `--remove-files` and `--keep-files` are explicit flags; `uninstall.cmd /S` removes and `/KEEP` keeps; the batch fallback respects KEEP; portable copies are never deleted.
- [x] **Windows-native setup/uninstall integration:** `mu-setup.exe` and the app are GUI-subsystem programs with parent-console attach when run with arguments; shortcuts launch the app with no arguments; Apps & Features `UninstallString` runs the app's uninstall prompt and `QuietUninstallString` runs silent removal; added `InstallDate` and `EstimatedSize`; setup completion text and shortcut output updated.
- [x] **Tray/polish:** tray double-click opens the app window; menu text is **Open Microphone Utilities…**; IPC `request_command` + `LiveStatus` parsing; audio device enumeration; clean warnings across default/gui/tray builds.
- [x] **Release workflow smoke tests:** Start-Process-based GUI-exe output capture; tests `--version`, `--uninstall --remove-files`, `--uninstall --keep-files` then remove, `uninstall.cmd /S`, and `uninstall.cmd /KEEP` then `/S`.
- [x] **Tests:** 63 main + 6 setup-stub tests on Linux/macOS, plus the Windows-only mutex test and Windows tray GUI tests on Windows.

### v0.7 native UI, setup wizard, uninstall & release
- [x] **Native Rust UI:** egui/eframe window (`microphone-utilities ui`, feature `gui`, included by `tray`) with Updates, Features, and Uninstall recommendations sections; tray opens the native window instead of a browser (browser Feature Manager remains as fallback); programmatic window icon.
- [x] **Reliable self-uninstall:** `microphone-utilities --uninstall` stops the live processor, clears auto-start, Apps & Features, shortcuts, and staged updates, then removes the install folder from a `%TEMP%` PowerShell helper after the process exits; `uninstall.cmd` runs from `%TEMP%` and calls it with a batch fallback; installer writes a `.mu-install` marker so portable copies are not deleted.
- [x] **Windows setup wizard:** WinForms folder-selection wizard with Explorer folder browsing, same-window new-folder creation, shortcut/auto-start checkboxes, silent/CLI flags preserved, `/NOUI` console fallback, versioned title, and interactive completion/error message boxes.
- [x] **Release automation:** `.github/workflows/release.yml` runs the tests (default and tray), builds lean + tray + setup assets, packages them with `scripts/package-release.ps1`, smoke-tests silent setup with `--uninstall` and `uninstall.cmd`, and publishes the GitHub release from `RELEASE_NOTES.md`. v0.7.0 is the first release after v0.5.0; the 0.6.0 work was never released separately.
- [x] **Tests:** 62 main + 5 setup stub on Linux/macOS, plus the Windows-only mutex test on Windows.

### v0.6 features, updates & performance
- [x] **Automatic updates:** new `auto-update` feature checks GitHub Releases at startup and every 24 hours while running, downloads the matching tray/lean Windows zip plus `SHA256SUMS.txt` with `curl.exe`, verifies the SHA-256 checksum, extracts `microphone-utilities.exe`, and stages it under `updates/` beside the profile.
- [x] **Check for updates button:** Feature Manager UI **Updates** panel with a **Check for updates** button, automatic-checks toggle, status text, and install-timing selector; tray menu **Check for updates** item; CLI `update check|install|status|mode`; `/api/update` state endpoint and token-protected update actions.
- [x] **Selectable install timing:** `update_mode` in `settings.toml` (and `--update-mode`, UI radio buttons, `update mode`) supports `immediate` (install and restart now), `background` (download silently; install at next exit and reopen automatically), `on-exit` (install when closed, no reopen), and `next-launch` (default; stage and apply at next start). A hidden PowerShell swap helper waits for process exit, copies with retries, removes the staged copy, and optionally relaunches with the original arguments; scheduling is idempotent per process and staged updates apply on startup; uninstalling `auto-update` discards staged files.
- [x] **Debug and performance improvements:** settings hot-reload uses file size/mtime before reading `settings.toml` (no four reads per second while idle); per-frame manual gain conversion in the DSP is computed once instead of twice; the update control-loop poll is throttled to every 2 seconds while network/staging work runs on a background thread; immediate-install and exit paths cannot schedule duplicate swap helpers.
- [x] **Tests:** 64 total (61 main + 3 setup stub): adds release JSON parsing/asset selection, semver comparison, checksum parsing, update-mode/config sanitization, restart argument quoting, staged metadata/status JSON, and `/api/update` + Check for updates button coverage.

### v0.4 features & reliability
- [x] **Per-input-device noise profiles + speech-preservation fixtures:** learned adaptive noise-floor snapshots persist in `noise_profiles.toml` keyed by the configured input selector (`<default>` when unset), restore on startup, save periodically (~60 s) and on exit, save-old/load-or-reset on live device switch, and are cleared by `noise-reset`; regression tests cover store round-trip/sanitization, noise-state export/import, trained-voice preservation over a saved noise profile, and a strength/attack sweep speech-preservation fixture.
- [x] **Transient suppression:** per-frame spectral-flux click/tap detection with instant attack and smooth release, enabled by default via `transient_suppression` / `--transient-suppression` / `--no-transient-suppression`; transient frames are excluded from noise learning.
- [x] **True-peak lookahead limiter:** 4× Catmull-Rom inter-sample peak detection and smoothed per-hop gain reduction after the soft-knee ceiling, enabled by default via `true_peak_limiter` / `--true-peak-limiter` / `--no-true-peak-limiter`; stereo widener output is ceiling-limited.
- [x] **Live stream recovery / device hot-swap:** audio supervisor reopens capture/playback streams with interruptible exponential backoff (250 ms..5 s) on stream errors or unplug; stream error callbacks request a restart instead of exiting the process.
- [x] **Live FFT/hop and device switching:** live `settings.toml` edits to `fft_len`/`hop` or `input`/`output` queue a pending config and reopen streams automatically via `Processor::reconfigure` (FFT plans/windows/COLA/buffers rebuilt, noise/profile preserved), swapping per-device noise profiles on input change; scalar DSP edits still apply immediately.
- [x] **Audit fixes:** partial capture-frame carry across callbacks, `Resampler` zero-rate guard, `AudioRing` timestamp/underrun fixes, `SpatialWidener` raw dual-mono at width 0, atomic write unique temp+fsync+retries with no direct-write fallback, settings device trimming, state-lock in `load_or_init`, empty feature-list rejection, recommendation day clamping, Windows `raw_arg` URL launch, IPC stale-token cleanup/worker threads/timeouts/usage gating, option-aware autostart arg stripping and VBS target-aware self-heal, setup uninstaller `%` escaping/cleanup retries, packager semver/footer/stream fixes, profile pitch-metadata repair and WAV sample-rate checks, batch usage mark only on success.
- [x] **Tests:** 58 total (55 main + 3 setup stub).

### v0.3 features & packaging
- [x] **Adaptive noise-floor tuning & reset/snapshot controls:** `adaptive_noise_strength` (0..1, default 0.9) and `adaptive_noise_attack` (0.001..0.25, default 0.02) in `settings.toml`, `--noise-gate-strength` / `--noise-gate-attack` CLI overrides, IPC `noise-status`/`noise-snapshot` telemetry (learned bands, mean gate, noise EMA), and `noise-reset` to clear learned bands and reopen band gates without resetting stream/OLA state.
- [x] **Profile schema v2 migration & checksum:** `PROFILE_VERSION = 2`, `feature_bins = 64` layout marker, embedded CRC32 `checksum` over the numeric payload; legacy v0/v1 profiles migrate on load, v2 files require a valid layout and matching checksum (tampering/missing checksum rejected), `profile migrate [FILE]` backs up to `.bak` and rewrites, and `profile-info` reports schema/checksum status.
- [x] **Batch offline processing:** `process IN_DIR OUT_DIR` processes all top-level `.wav` files in sorted order with per-file progress, continues after individual failures and exits non-zero if any failed, and uses non-overwriting output names (`stem.processed.wav`, `stem.processed.2.wav`, ...); single-file processing into a directory uses the same unique naming.
- [x] **Autostart self-heal:** when the `autostart` feature is installed and a Run entry already exists, the next live run detects a missing/empty/garbage wrapper or a wrapper not targeting the current exe and regenerates `autostart-hidden.vbs` plus the `wscript.exe` Run pointer; never creates auto-start for users who did not opt in.
- [x] **Windows setup EXE + release packaging:** `mu-setup` stub binary with embedded payload (CRC32 footer), per-user install to `%LOCALAPPDATA%\Programs\Microphone Utilities`, interactive/silent options, Start Menu/Desktop tray shortcuts, optional auto-start, Apps & Features uninstaller (`uninstall.cmd`) that preserves profile/settings, and `scripts/package-release.ps1` producing setup EXE + tray/lean zips + SHA-256 checksums.
- [x] **Tests:** 46 total (43 main + 3 setup stub): adds adaptive noise strength/reset controls, batch output path non-overwrite, profile v2 checksum/tampering, hidden launcher self-heal detection, and setup payload/flag/uninstall-script tests.

### v0.2 features & bug fixes
- [x] **Configurable DSP frame/hop sizes + latency presets:** `fft_len`/`hop` in `settings.toml` validated as power-of-two 256..4096 with exact divisor and 2x..8x overlap, `--latency-ms low|normal|ultra` (512/128, 1024/256, 256/64), exact COLA recomputed for every geometry, shared by live/enroll/label/offline processing; hot-reload defers geometry/device changes to restart with a log instead of mismatching the live stream.
- [x] **Per-band adaptive noise floor:** 24 log-spaced band EMAs track steady noise when frames are noise-like or spectrally flat; noise-only bands receive smoothed attenuation scaled by `isolation`; `--adaptive-noise`/`--no-adaptive-noise` and `adaptive_noise_floor` toggle it; reset clears learned bands/gates.
- [x] **Profile backup, export/import/reset + schema guard:** `profile export|import|reset`, automatic `profile.toml.bak`, `version = 1` (missing/0 migrates, newer rejected), import/reset require `voice-isolation` and the profile-writer mutex.
- [x] **Hidden auto-start launcher:** generated `autostart-hidden.vbs` launched by `wscript.exe //B //Nologo` removes the logon console flash; VBS quoting escaped; uninstall (including feature side effect, silent variant) removes registry value and script.
- [x] **Real-time DSP/offline bug fixes:** per-frame pitch detection uses preallocated scratch (`detect_pitch_with_scratch`) so audio callbacks do not allocate; `SpatialWidener` fixed circular fractional-delay line removes the unintended 1-sample delay at ITD=0 and supports live ITD updates; `process_wav` uses active `fft_len`, zero-pads the final partial frame, flushes resampler lookahead on both passes, and preserves exact input length/tail; `AudioRing` capacity derives from actual output sample rate.
- [x] **Tests:** 39 total (7 added for v0.2): FFT/hop sanitize geometry, pitch scratch equivalence, per-geometry COLA unity gain, per-band floor attenuation, spatial zero-ITD/live update, offline WAV length/tail, hidden VBScript escaping.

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
- [x] Unit test suite (now **58 tests**: 55 main + 3 `mu-setup` stub across pitch, scratch parity, feature extraction, profile scoring/corruption/schema handling and v2 checksums, unity gain across frame geometries, limiter, true-peak limiting, transient suppression preservation, raw RMS, AGC disable reset, isolation gate, per-band adaptive floor strength/attack/reset, noise-profile state round-trip and device store, reconfigure/stream-reset preservation, speech-preservation fixture sweeps, batch output path non-overwrite, resamplers, monotonic spatial widening/zero-ITD delay/live ITD, capture partial-channel carry, drift servo, offline WAV length/tail, 8-bit/16-bit/float WAV, config sanitize/FFT-hop validation, IPC parsing/token, option-aware argument/VBS quoting and autostart self-heal detection, single-instance mutex, feature catalog/install/uninstall/gates/recommendations, usage-tracker merge under concurrent CLI writes, Feature Manager HTTP actions, and setup payload parsing/CRC/flags/uninstaller generation).

---

## Agent notes

Architecture, threading/locking, IPC, auto-start/daemon, DSP invariants, sample conversions, build environment, verification commands, and smoke-test recipes now live in [AGENTS.md](AGENTS.md).
