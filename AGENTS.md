# Agent Notes — Microphone Utilities

Working notes for agents and maintainers. User-facing usage lives in [README.md](README.md); the product tracking board lives in [TODO.md](TODO.md).

## Architecture / file map

- `src/main.rs` — clap CLI (global options + `enroll`, `label`, `profile-info`, `settings`, `send`, `process`, `calibrate`, `run`, `install`, `features`, `manage`; hidden `--autostarted`), `resolve_config`, `SharedState`/`AudioTelemetry` (+ `ipc_enabled`/`ipc_used`), `ControlMsg`, `run_processor` (single-instance guard, feature gates, startup recommendation hint, IPC start gate, `startup_used`), `run_control_loop` (live persistence + settings/feature hot reload, `UsageTracker`, startup/heartbeat/IPC usage marks, `apply_gates_live`), `run_feature_ui`, `print_recommendation_list`, `handle_live_label`, `acquire_profile_writer`, tray/IPC/audio thread orchestration and joins, feature-gated subcommands and `--install-autostart`.
- `src/config.rs` — `Config` (`#[serde(default)]`, DSP params + `presence_strength`/`spatial_itd_us` + optional device substrings), `load`/`sanitize`/`save`/`apply_cli`, `write_atomic` (sibling `.tmp` then rename, direct-write fallback), `settings_path`, `ipc_token_path`, `resolve_profile_path` (`directories` → `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml`).
- `src/profile.rs` — `VoiceProfile` (TOML via `serde`, atomic save, `load_or_default`, validation of feature vector size/finiteness and pitch metadata repair), `FEATURE_BINS = 64` log-spaced bands (60 Hz..min(8 kHz, nyquist)), energy-normalized autocorrelation pitch detector 60–500 Hz with parabolic interpolation, `score` (spectral + pitch gate), `learn_from_wav`, `read_wav_mono` (decode errors propagate) /`write_wav_mono`, WAV/profile tests.
- `src/dsp.rs` — `Processor`: 1024-pt `realfft` FFT / 256 hop, raw-input RMS, noise-floor EMA, spectral-flatness penalty, VAD, smoothed voice gain, AGC hold (reset to 1.0 when `auto_level` is disabled), high-pass + 2–5 kHz presence shelf, spectrum gain + soft-knee limiter, telemetry, pitch every 4th frame, `reset`, `mark_last_as_me/not_me` (return bool), `learn_frame`, tests.
- `src/audio.rs` — `cpal` device picking/format conversion (`F32`, `F64`, `I16`, `I32`, `U16`, `U32`; mono output fallback when no stereo config exists), `open_capture` + `push_capture` (single lock per callback), `enroll` (seconds clamped 1..300), `Resampler` (windowed-sinc + PI drift servo), `SpatialWidener`, `AudioRing` (latency/underrun telemetry, peak occupancy via `fetch_max`, prefill aborts when `running` clears), `process_wav`, `run_live`, `InputChain`, `handle_input` (iterator-based zero-alloc path), `push_processed_to_rb`, tests.
- `src/ipc.rs` — localhost TCP server on `127.0.0.1:47891`, per-run token file + constant-time auth handshake, `parse_command`, `send_command`, `start_server` returns `Option<JoinHandle<()>>`; accept loop exits when `SharedState.ipc_enabled` clears and sets `ipc_used` after authenticated commands; tests.
- `src/instance.rs` — single-instance guard: session-local Windows named mutex `Local\Microphone Utilities live processor` (`CreateMutexW` + `ERROR_ALREADY_EXISTS`), released by the kernel on crash; short-lived cross-process `NamedLock`/`lock_wait(name, timeout_ms)` (`WaitForSingleObject` + `ReleaseMutex`) used with `FEATURE_STATE_LOCK_NAME = Local\Microphone Utilities feature state`; no-op on non-Windows; unit test.
- `src/features.rs` — feature catalog (`voice-isolation` core, `auto-level`, `stereo-presence`, `calibration`, `ipc-control`, `offline-processing`, `tray-ui` only with `--features tray`, `autostart` only on Windows), `FeatureState` (`features.toml`, `version = 1`, `installed`, `installed_at`, `last_used`, `recommendations { enabled, inactive_days, never_recommend }`), `load_or_default`/`load_or_init`, `normalize`, `install`/`uninstall`, `set_installed_features`, `update_recommendation_settings`, `apply_uninstall_side_effects`, `apply_gates`/`require_installed`, `mark_features_used`, `UsageTracker` (`reload_if_changed`, `mark_used`, throttled `maybe_flush`/`flush`, Drop flush), `state_json`, `format_state_summary`; 7 unit tests.
- `src/feature_ui.rs` — token-protected localhost Feature Manager HTTP server (`127.0.0.1:0`, `OsRng` 24-byte hex token in `/?token=...&mode=install|manage`), routes `GET /`, `GET /api/state`, `POST /api/action` (`install`, `uninstall`, `set_installed`, `recommendations`), `open_browser` (`cmd /C start` on Windows), `FeatureUiServer` Drop joins server thread; tests.
- `assets/feature_manager.html` — embedded single-file Feature Manager UI (installer picker/presets, installed/available cards, recommendation cards with Uninstall button, cancel icon tooltip "Turn off these recommendations", gear settings dialog, header gear).
- `src/autostart.rs` — HKCU Run install/uninstall (`reg add`/`query`/`delete`), `launch_command`/`quote_arg` for Windows command-line quoting, `--daemon` detach via raw `CreateProcessW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` (NUL stdio, or `--log-file` append handle with 5 MB `.old` rotation), argument stripping of `--daemon`/`--log-file`/`--log-file=`/`--autostarted`, appends `--daemon --autostarted` for the auto-start entry, tests.
- `src/calibrate.rs` — crossterm raw-mode terminal HUD; restores cursor/raw mode via `RawModeGuard`; saves profile on `s` / quit.
- `src/tray.rs` — optional (`--features tray`) `tray-icon` 0.19 + `winit` 0.30 `ApplicationHandler` menu; forwards all actions through `ControlMsg`; feature-aware menu ("Features and recommendations (N unused)…", "Recommend uninstalling unused features", "Turn off these recommendations"), tooltip/count refresh (~1 s), disables controls for uninstalled features, holds a reusable `FeatureUiServer` for `features_manage`.

## Threading & locking contract

- Audio callbacks must never allocate or block: `InputChain` buffers, `Resampler::history`, `SpatialWidener::delay`, ring `samples`, and timestamp `stamps` are all preallocated and must stay capacity-safe. Never add grows/`format!`/I/O inside `handle_input`, `push_processed_to_rb`, or CPAL callbacks.
- `Processor` is behind `parking_lot::Mutex`; audio callbacks lock it only for `process_frame` (and briefly for config reads); the control thread clones the profile and releases the lock before writing `profile.toml`. Never held across disk I/O on audio thread.
- `SharedState.running` is the single shutdown flag. CPAL stream error callbacks set it to `false` so device failures exit cleanly instead of leaving silent processes. Every loop (audio status, control loop, IPC accept, tray `about_to_wait`, jitter prefill) observes it.
- Control changes flow through `ControlMsg` → `run_control_loop` → `processor.lock().config`. Never mutate `processor.config` from audio callbacks.
- Background mode runs `run_control_loop` on the main thread. Tray mode runs it on `mu-control` and joins it after the event loop stops. `mu-ipc` is joined in `main`; normal exit removes `ipc.token`, with a fallback remove if join panics.
- Tray uses `ControlFlow::WaitUntil(now + 200 ms)` in `about_to_wait`; do not revert to `Poll` (busy-burns CPU). `run_tray` must own the main thread on Windows.

## Single-instance & profile write guard

- `run_processor` acquires the named mutex before opening audio devices or touching the IPC port/token; a second live instance fails fast with a pointer to `send status`.
- Profile-writing CLI commands (`enroll`, `label`, `calibrate`) also acquire the same mutex via `acquire_profile_writer()`, so they cannot overwrite a profile held in memory by a live processor (the live instance saves its clone on exit). Live labeling (`send me` / `send not-me`) is the intended path while running.
- The mutex is per-session (`Local\`); the kernel releases it if a process dies.

## Feature state, locks, usage & recommendations

- Missing `features.toml` means the backwards-compatible **default full install** of every available feature with `installed_at`/`last_used = now`. `load_or_default` is read-only; `load_or_init` persists the default. `install --only`/installer `set_installed` start from `load_or_default`, so features not selected are treated as uninstalled and receive side effects. `install_features` uses `load_or_init` to add on top of the current set.
- `features.toml` lives beside `profile.toml` (`config::settings_path` sibling). `FeatureState::normalize` drops unknown/unavailable entries, repairs missing timestamps, clamps `inactive_days` 1..3650, and prunes `never_recommend` to installed non-core features. `version` is currently `1`.
- Uninstall side effects (`apply_uninstall_side_effects`): removing `auto-level`/`stereo-presence`/`voice-isolation` persists the corresponding `settings.toml` fields off (`auto_level=false`, `presence=false`, `isolation=0.0`) **even when `settings.toml` does not exist yet**, because otherwise a later live RMW settings write would resurrect defaults. Removing `autostart` calls `autostart::uninstall()` (idempotent when the Run value is missing).
- **Cross-process state lock:** every `features.toml` read-modify-write path (`mark_features_used`, `install_features`, `uninstall_features`, `set_installed_features`, `update_recommendation_settings`, `UsageTracker::flush`) wraps its whole load→modify→save in `lock_state()` (`instance::lock_wait(FEATURE_STATE_LOCK_NAME, 5000)`). On timeout/failure it logs and proceeds best-effort; on non-Windows the lock is a no-op. Do not add a new RMW writer without taking this lock.
- `UsageTracker` is owned by `run_control_loop`. Startup marks from `startup_used` (`autostart` when hidden `--autostarted` is set; `tray-ui` when tray mode actually runs the tray) happen before the loop. `reload_if_changed` compares file text, remembers bad text to log a parse error once, merges newer dirty in-memory `last_used` timestamps, and replaces state. `flush` re-reads disk under the state lock, merges newer timestamps, saves atomically, and updates `last_text`. Flush runs every 60 s when dirty, at loop exit, and on `Drop`. This merge is required because `send` persists `ipc-control` usage right after sending a command and can race a daemon exit flush (regression test: `usage_tracker_preserves_startup_mark_over_concurrent_cli_write`).
- Usage marks: one-shot commands call `mark_features_used` after success (`enroll`/`label` → `voice-isolation`; `calibrate` → `calibration`; `process` → `offline-processing` plus active gated `auto-level`/`stereo-presence`/`voice-isolation`; `--install-autostart` → `autostart`). Live control loop: `ipc_used` after authenticated IPC commands → `ipc-control`; toggling auto-level/presence on → that feature; heartbeat every 300 s marks `voice-isolation` and enabled `auto-level`/`stereo-presence`.
- Runtime gates (`apply_gates`/`require_installed`): uninstalled `voice-isolation` forces `isolation=0.0`; `auto-level` forces `auto_level=false`; `stereo-presence` forces `presence=false`. Gates run on startup config and every settings reload, plus `apply_gates_live` on feature hot reload. Live `SetAutoLevel(true)`/`SetPresence(true)`/`SetIsolation(>0)` and `LabelMe`/`LabelNotMe` are ignored with a log when their feature is missing. Gated commands: `process` needs `offline-processing`, `calibrate` needs `calibration`, `send` needs `ipc-control`, `enroll`/`label` need `voice-isolation`, `--install-autostart` needs `autostart`. IPC server is skipped when `ipc-control` is missing and live feature reload clears `ipc_enabled` so the IPC thread exits and removes `ipc.token`. `--mode tray` falls back to background mode when `tray-ui` is missing or the build lacks `--features tray`.
- Recommendations: `RecommendationSettings { enabled: true, inactive_days: 30, never_recommend: [] }`. `recommendations_with(now, days_override)` returns installed, available, non-core features not in `never_recommend` whose `now - last_used >= threshold` (longest unused first); master `enabled=false` makes it empty everywhere (including previews, which only note recommendations are off). CLI `features recommend --days N` previews without persisting; `--off/--on/--never/--clear-never/--reset-usage` call `update_recommendation_settings`. In the UI, the recommendation cancel icon posts `recommendations&enabled=false` (turns off everywhere); the gear dialog edits master toggle, threshold days, per-feature never-recommend, and reset usage.
- Feature Manager UI (`feature_ui.rs`): binds an ephemeral `127.0.0.1:0` port, generates a 24-byte `OsRng` hex token, serves the embedded HTML only when `/?token=<token>` matches, and requires `X-MU-Token` header (or query token) for `/api/state` and `/api/action`. Action requests are form-urlencoded (≤64 KiB) and call the same locked `features::*` helpers as the CLI. `FeatureUiServer` stops/joins its thread on Drop; `run_feature_ui` waits for Ctrl+C. Tests seed a state without `autostart` so UI tests never touch the real HKCU Run key.
- Tray: native `CheckMenuItem` items toggle themselves before `MenuEvent` is delivered — handlers must read `is_checked()` directly for auto-level/presence/rec_toggle instead of flipping again; bypass uses `ToggleBypass` xor (about_to_wait mirrors state). `refresh_feature_ui` reads state at most once per second, updates enabled flags, menu text/count, recommendation checkbox, and tooltip. Tray checkboxes reflect live config changes and IPC commands on the 200 ms wake.
- Auto-start usage: `autostart::launch_parts` strips `--autostarted` from forwarded args and appends `--daemon --autostarted`; `main` requires the `autostart` feature for `--install-autostart`, and `run_processor` passes `startup_used` into the control loop so logon launches mark `autostart` used. `--daemon` detach strips only the launch-control flags, preserving `--autostarted`.

## IPC contract

- Client connects to `127.0.0.1:47891`, sends `auth <token>\n`; server replies `ok\n` only after valid constant-time comparison. Client then sends one command line; server replies one response line (for `quit`, control loop may process asynchronously — response is `ok` after enqueue).
- Token precedence: `--token` > `MU_IPC_TOKEN` > `<profile dir>/ipc.token` written by the server on start (`OsRng`, 24 random bytes hex). If the `ipc-control` feature is uninstalled, IPC is skipped with a log and no token is written; if port bind fails, IPC is disabled, no token is written, and `main` omits the token path log line. Live uninstall of `ipc-control` stops the accept loop and removes the token.
- Accepted sockets must be forced `set_nonblocking(false)` on Windows (they can inherit non-blocking from the listener). Timeouts are 2 s.
- Commands: `me`/`label me`, `not-me`/`label not-me`, `bypass`/`toggle`, `gain N`, `isolation N`, `auto-level on|off`, `presence on|off`, `presence-strength N`, `status`/`stats`, `quit`/`stop`. Non-finite numeric args are rejected by `parse_command`; control loop clamps gain ±120 dB, isolation/presence-strength 0..1, spatial ITD 0..60 µs, limiter -60..-0.1 dBFS.
- `status` fields: `bypass voice_prob rms_dbfs gain_db target_dbfs auto_level isolation presence frames dsp_us lat_ms buf=used/capacity peak_buf=N underruns`. `max_buffered_frames` is the fixed ring capacity (2 s at the buffer's design rate); `peak_buffered_frames` (`peak_buf`) is the true high-water occupancy observed (`fetch_max`).

## Persistence, config & profile invariants

- `Config::load` and hot-reload both call `Config::sanitize()` (non-finite → default, out-of-range clamped, blank device names cleared). Keep new numeric fields clamped there too; `Config` uses `#[serde(default)]` for backward compatibility.
- CLI overrides apply for that run only and are **not** written on exit. `--save-settings` persists the effective config immediately. Live IPC/tray changes do read-modify-write of only their field in `settings.toml` (atomic) so unrelated CLI overrides are not baked in.
- Hot-reload in `run_control_loop` compares file text, ignores parse errors with a log, and only updates `processor.config` DSP params; device name changes take effect on next restart. Audio stream is not reopened live.
- Profile loads use `VoiceProfile::load_or_default`: only a missing file yields a fresh default; a corrupt/unparseable profile, wrong feature-vector length, or non-finite feature value is a hard error so a trained profile is never silently overwritten. Legacy/partial pitch metadata is repaired on load.
- Profile saves (`save`, live labels, calibrate `s`/quit, exit) are atomic (`write_atomic`). Profile schema is `version = 1` with `FEATURE_BINS = 64`; changing the bin layout requires a migration in `VoiceProfile::load`.
- Settings/profile/features/tokens live beside the profile file: `settings.toml`, `features.toml`, `ipc.token`. Feature state writes use the same `write_atomic` helper, and the cross-process `FEATURE_STATE_LOCK_NAME` mutex serializes `features.toml` read-modify-write cycles (see feature section). Never modify feature state with an unlocked load+save.
- `main` resolves the profile path only after the autostart and `--daemon` detach branches, so those commands work without touching the profile directory. `--log-file` without `--daemon` warns and is ignored (foreground logs go to stderr).

## DSP invariants & tuning pitfalls

- Analysis and synthesis use the same Hann window; exact COLA normalization is `1 / (fft_len * mean(sum_k window[(i + k*hop) % fft_len]^2))`. Changing `fft_len`/`hop` requires recomputing `cola_norm` (done in `Processor::new`); currently hardcoded 1024/256 (see TODO).
- `realfft` inverse FFT is unnormalized; do not add another 1/N.
- RMS/VAD/AGC use raw unwindowed input; do not switch back to `inbuf` RMS (Hann lowers RMS ~3 dB and skews target levels).
- Feature extraction MUST remain shared for live, `enroll`, `label`, and `process` via `Processor::learn_frame` / `process_frame` → `compute_features_from_spectrum`. Never add a separate offline DFT path.
- AGC holds (does not decay) when `voice_prob <= 0.45` or during silence; decaying toward 1.0 during silence lifts the noise floor. When `auto_level` is disabled, `agc_gain` resets to 1.0 so a previously learned boost does not leak into bypassed-AGC output. `learn_frame` gates on raw RMS >= -50 dBFS, not VAD/profile, so enrollment includes any sufficiently loud frame.
- Keep `--gain-db` capable of extreme values (±120 clamp); soft limiter (`soft_limit`, asymptote 1.0, ceiling from `limiter_dbfs`) is the last DSP stage per hop before resampling.
- Resampler outputs are anchored to absolute input coordinates and need `SINC_TAPS/2 = 16` samples of lookahead before emitting; `handle_input` calls `set_drift_correction(occupancy, target)` once per hop using ring occupancy, with integral term clamped ±0.03 (assert chunk-size invariance when changing kernel/drain logic).
- `InputChain::scratch` capacity assumes upsampling + 1.05 drift margin + `SINC_TAPS*2 + 16`; recalculate if resampler ratio/clamp changes.
- Bypass transition resets Processor OLA/smoothing, resampler, and widener. In bypass, input hops pass through raw (still resampled/sent to stereo ring).
- `SpatialWidener` keeps L+R ≈ 2·s for mono compatibility; width per sample = `presence_strength * voice_prob` (zero in bypass), ILD factor = `(width * 0.18).clamp(0, 0.25)`.
- Mono-only output devices are supported: the output config falls back to 1 channel and stereo widening is skipped with a log note.
- Avoid acoustic feedback: when routing to a virtual cable, do not monitor that cable through speakers while using a physical mic in the same room.

## Auto-start / daemon notes (Windows)

- Auto-start uses per-user `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`, value name `Microphone Utilities`; no admin rights required. Task Scheduler root folder fails with Access Denied in this environment, and `/TR` has a 261-char limit, which is why HKCU Run is used instead. Uninstall treats a missing value as success.
- Auto-start command line is rebuilt from current exe + all CLI args (minus `--daemon`/`--install-autostart`/`--uninstall-autostart`/`--autostarted`) and always appends `--daemon --autostarted`. Note: relative `--profile` paths are stored as given; pass an absolute `--profile` path if you rely on auto-start. `--install-autostart` requires the `autostart` feature to be installed and marks it used; uninstalling `autostart` removes the HKCU Run entry.
- `--daemon` uses `CreateProcessW` with `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` listing only the handles the child needs (NUL, or NUL + `--log-file` append handle); plain `std::process::Command` inherits the caller's stdout/stderr pipe handles and makes shells/scripts hang until the daemon exits. `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` is a `usize` attribute constant in `windows-sys 0.59` (`HANDLE` is `*mut c_void`; compare with `.is_null()`). Verify daemon returns quickly and child survives parent exit.
- `--log-file <PATH>` opens the file with `FILE_APPEND_DATA` + `OPEN_ALWAYS` and passes it as both stdout/stderr of the detached child, so banner/progress/error output is captured. If the existing file is > 5 MB it is rotated to `<PATH>.old` (old copy replaced) before launch. Parent-side launch errors go to stderr. The launch flags (`--daemon`, `--log-file PATH`, `--log-file=PATH`) are stripped from the child command line.
- `--install-autostart` with `--daemon` also present is fine (`--daemon` is filtered then re-appended once). Include `--log-file` in the autostart command if daemon logging is wanted at logon.
- Remaining autostart polish: hidden VBS/shortcut wrapper to remove the brief logon console flash.

## Sample conversion checklist

- Live/input: `i16` → `/32768.0`; `u16` → `x / 32768.0 - 1.0`; `i32` → `/2_147_483_648.0`; `u32` → `x / 2_147_483_648.0 - 1.0`; `f32`/`f64` direct.
- Live/output: `i16` → `(clamp(x,-1,1) * 32767.0).round()`; `u16` → `(((clamp(x,-1,1) * 0.5) + 0.5) * 65535.0).round()`; `i32` → `* 2_147_483_647.0` round; `u32` → `(((clamp(x,-1,1) * 0.5) + 0.5) * 4_294_967_295.0).round()`; `f32`/`f64` direct from ring.
- Format preference score for output configs: `F32` 100, `F64` 90, `I16` 80, `I32` 70, `U16` 60, `U32` 50, other 10 (higher sample rates/channels dominate).
- WAV read: 8-bit PCM via hound is already signed-centered (-128..127) → `/128.0`; 16/24/32-bit int → `/2^(bits-1)`; float direct; multi-channel → average to mono; decode errors propagate. WAV write: clamp → `* i16::MAX` rounded 16-bit mono.
- `clap` global options must not collide with subcommand positional names; negative values need `allow_hyphen_values = true`.

## Local build environment (important)

- Default toolchain `stable-x86_64-pc-windows-msvc` has **no `link.exe`** (VS Build Tools absent), so MSVC linking fails.
- Use GNU toolchain: `cargo +stable-x86_64-pc-windows-gnu ...` with MinGW-w64 (`gcc`, `dlltool.exe`) on `PATH`. Portable WinLibs GCC was extracted locally under `C:\Users\Vboys.V4ALIENWARE\AppData\Local\Temp\opencode\mingw\mingw64\bin` for verification — never commit machine-specific paths.
- Tray deps (`tray-icon`, `winit`, `image`) are behind Cargo feature `tray`; default release build stays GUI-free.
- Verified state: **32 tests pass** with and without `--features tray`; both release variants build cleanly. Feature UI tests seed `features.toml` without `autostart` so `cargo test` never touches the real HKCU Run key.

## Verification commands

```powershell
cargo +stable-x86_64-pc-windows-gnu test
cargo +stable-x86_64-pc-windows-gnu test --features tray
cargo +stable-x86_64-pc-windows-gnu build --release
cargo +stable-x86_64-pc-windows-gnu build --release --features tray
.\target\release\microphone-utilities.exe list-devices
.\target\release\microphone-utilities.exe profile-info
.\target\release\microphone-utilities.exe settings --gain-db 6
.\target\release\microphone-utilities.exe --profile <abs profile.toml> install
.\target\release\microphone-utilities.exe --profile <abs profile.toml> install --only voice-isolation
.\target\release\microphone-utilities.exe --profile <abs profile.toml> features list
.\target\release\microphone-utilities.exe --profile <abs profile.toml> features install auto-level
.\target\release\microphone-utilities.exe --profile <abs profile.toml> features uninstall auto-level
.\target\release\microphone-utilities.exe --profile <abs profile.toml> features recommend --days 7
.\target\release\microphone-utilities.exe --profile <abs profile.toml> features recommend --off
.\target\release\microphone-utilities.exe --profile <abs profile.toml> features manage --no-open
.\target\release\microphone-utilities.exe --profile <abs profile.toml> install --ui --no-open
.\target\release\microphone-utilities.exe process in.wav out.wav --gain-db 6 --no-auto-level
.\target\release\microphone-utilities.exe calibrate
.\target\release\microphone-utilities.exe --daemon --log-file <log.txt> --profile <abs profile.toml> --input <in> --output <out>
.\target\release\microphone-utilities.exe --profile <abs profile.toml> send status
.\target\release\microphone-utilities.exe --profile <abs profile.toml> send quit
.\target\release\microphone-utilities.exe --profile <abs profile.toml> --install-autostart
.\target\release\microphone-utilities.exe --profile <abs profile.toml> --uninstall-autostart
```

## Smoke-test recipe used on this machine (audio hardware varies)

- Use `%TEMP%\opencode\mu_smoke*` for profile/settings and test output device `Voicemod`; input `Steam Streaming Microphone` reports 44.1 kHz but delivers ~43.4 k samples/s, which the drift PI servo corrects (expect `underruns=0` and stable `buf` near ~2000 frames over several seconds).
- `--daemon` launcher should return in well under 1 s (observed ~36–160 ms), write `ipc.token` beside profile shortly after, accept `status`/`gain`/`presence-strength`, reject wrong tokens with `auth failed`, persist live changes to `settings.toml`, and remove the token on `quit` with no leftover `microphone-utilities` process.
- `--daemon --log-file <path>` should create/append `<path>` with the startup banner and device lines; launching a second live instance while the first runs should fail immediately with the already-running message; `enroll`/`label`/`calibrate` should fail while a live instance holds the mutex; `status` should include `peak_buf=`.
- Verify `--install-autostart` registry value with `reg query "HKCU\Software\Microsoft\Windows\CurrentVersion\Run" /v "Microphone Utilities"` and that its command ends with `--daemon --autostarted`; verify uninstall is idempotent and that uninstalling the `autostart` feature removes the registry value.
- Feature flows: `install --only voice-isolation` on a fresh profile dir writes `features.toml` with only `voice-isolation` installed and `settings.toml` with `auto_level = false`, `presence = false`; `features list` shows per-feature status/usage/recommendations; gated `process`/`send`/`calibrate`/`--install-autostart` fail with a message pointing at `features install`/`features manage`. `features recommend --never`, `--off/--on`, `--days`, and `--reset-usage` update/display recommendations as documented.
- Live feature hot reload: start daemon/tray, `features uninstall auto-level,stereo-presence` and confirm `send status` flips `auto_level=false presence=false` within ~1 s (and `settings.toml` updates); `features uninstall ipc-control` makes the daemon stop IPC and remove `ipc.token`, and `send` then reports the feature is not installed. Tray mode smoke: verify `--mode tray` starts, status/quit work, and no `microphone-utilities` process is left behind.
- Feature Manager smoke: `features manage --no-open` / `install --ui --no-open` print a `http://127.0.0.1:<port>/?token=<64 hex>&mode=...` URL; the page loads with the token (200) and without it returns 403; `/api/state` works only with `X-MU-Token` (401/403 without). Confirm the page includes the "Turn off these recommendations" tooltip text and recommendation settings gear. `install --ui --no-open` should not create `features.toml` until an action is submitted.
- Usage race check on Windows: write a ~40-day-old `autostart` timestamp in `features.toml`, launch `--daemon --autostarted` (or link via `--install-autostart`), send a command/quit shortly after, and confirm the final `features.toml` has a fresh `autostart` last-used timestamp (the `send` CLI's `ipc-control` mark must not clobber the daemon's startup mark).
- Never commit local MinGW paths or test artifacts.
