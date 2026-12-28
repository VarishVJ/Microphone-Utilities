# Microphone Utilities

A small, low-overhead Rust background microphone utility for Windows.

The goal: **only your voice gets through** — even when parents, roommates, or the TV are loud in the same room — with adjustable extreme gain boost or attenuation, automatic dynamic volume leveling (AGC), and a "talking directly to you" stereo presence effect from a mono microphone.

Choose between a **plain background process** (lowest overhead, no UI) or an optional **system-tray mode** with a menu for quick controls. A terminal calibration HUD, daemon detach, and per-user logon auto-start are included. Features are modular: pick just the voice-isolation segment at install time, add or remove features later, and optionally get recommendations for uninstalling features you have not used for a long time.

> **Honest expectations:** This is v0.1 built with lightweight DSP + an enrolled acoustic profile, **not** a neural source-separation model. It can strongly suppress voices that don't match your enrolled pitch/spectral signature and environmental noise, but a single mic physically capturing overlapping speech cannot be separated perfectly. See [TODO.md](TODO.md) for the planned ML upgrade path and [AGENTS.md](AGENTS.md) for architecture and maintainer notes.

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
- **Background friendly** — `--daemon` detaches cleanly (`CreateProcessW` with an explicit handle list, so shells/pipes don't hang), `--log-file <PATH>` captures daemon stdout/stderr with 5 MB rotation to `<path>.old`, and `--install-autostart` / `--uninstall-autostart` manage a per-user HKCU Run entry with no admin rights. A single-instance guard prevents two live processors from competing for the mic, and profile-editing commands refuse to overwrite a running instance's profile.
- **Offline WAV processing** — `process in.wav out.wav` runs the exact same DSP pipeline without audio hardware; handy for testing and batch cleanup.
- **Two run modes** — `--mode background` (default, no GUI, smallest footprint) and `--mode tray` (requires `--features tray`).
- **Low CPU** — optimized Rust release build, 1024-point real FFT per 256-sample hop with 4x pitch decimation and zero audio-thread allocations; DSP costs roughly 20–50 µs per frame on typical hardware (~0.5–1% of one core), no Python runtime, no model inference.
- **Modular features + Feature Manager** — install/uninstall feature segments during setup or later (CLI or the local browser UI), track feature usage, and surface uninstall recommendations for features unused for a long time (with a one-click off switch and a settings gear right on the recommendation).

## Modular features & Feature Manager

The app ships as one binary; **installing a feature** enables its segment in `features.toml` (stored beside `profile.toml`/`settings.toml`) and **uninstalling** disables it, turns off related settings, and removes related side effects.

| Feature id | What it adds |
| --- | --- |
| `voice-isolation` | Core voice profile, isolation gate, enrollment and live `me`/`not-me` labeling (never recommended for uninstall) |
| `auto-level` | Automatic dynamic leveling (AGC) |
| `stereo-presence` | Stereo ITD/ILD widening and 2–5 kHz presence lift |
| `calibration` | Interactive terminal calibration HUD (`calibrate`) |
| `ipc-control` | Authenticated localhost IPC (`send ...`, `ipc.token`) |
| `offline-processing` | Batch WAV cleanup (`process in.wav out.wav`) |
| `tray-ui` | System tray menu (only in builds with `--features tray`) |
| `autostart` | Per-user HKCU Run logon entry (`--install-autostart`, Windows only) |

- **Choose features at install time:**
  ```powershell
  microphone-utilities install                         # install everything available
  microphone-utilities install --only voice-isolation  # minimal voice-isolation install
  microphone-utilities install --only voice-isolation,ipc-control
  microphone-utilities install --ui                    # browser-based picker (with a "Voice isolation only" preset)
  ```
  `install --only` replaces the installed set and applies uninstall side effects for everything not selected (e.g. minimal install writes `auto_level = false` and `presence = false` to `settings.toml`). If `features.toml` does not exist yet, the default is all available features installed, so existing users keep everything.
- **Add/remove features later:**
  ```powershell
  microphone-utilities features list
  microphone-utilities features install auto-level,offline-processing
  microphone-utilities features uninstall stereo-presence
  microphone-utilities features manage
  ```
- **Gating:** commands and live paths for an uninstalled segment are rejected or turned off. Uninstalling `auto-level` or `stereo-presence` takes effect live (and updates `settings.toml`); uninstalling `ipc-control` stops the live IPC server and removes `ipc.token`; without `tray-ui`, `--mode tray` falls back to background mode; `--install-autostart` requires `autostart` and removing `autostart` removes the HKCU Run entry.
- **Usage tracking & recommendations:** the live processor and one-shot commands record last-used timestamps. By default a non-core installed feature unused for **30 days** is recommended for uninstall (shown at startup, in `features list`, in the tray menu, and in the Feature Manager UI). Core features are never recommended.
  ```powershell
  microphone-utilities features recommend                       # show current recommendations
  microphone-utilities features recommend --days 7              # preview a different threshold (does not change settings)
  microphone-utilities features recommend --off                 # master off switch
  microphone-utilities features recommend --on --days 45
  microphone-utilities features recommend --never auto-level    # never recommend one feature
  microphone-utilities features recommend --clear-never
  microphone-utilities features recommend --reset-usage         # reset all usage timestamps to now
  ```
- **Feature Manager UI:** `features manage` (or `manage`, or the tray menu's "Features and recommendations…") starts a small token-protected localhost server and opens your browser. The random per-session token protects actions from other local pages; press Ctrl+C in the terminal to stop the server. Each recommendation card has a **cancel icon** (hover: *"Turn off these recommendations"*) that turns recommendations off everywhere, and a **gear icon** that opens detailed settings (master toggle, inactivity threshold in days, per-feature never-recommend, reset usage). The header gear opens the same settings dialog at any time. Installer mode (`install --ui --no-open` prints the URL without launching a browser) shows the feature picker and presets.
- **Auto-start usage:** the HKCU Run entry launches the app with `--daemon --autostarted`; the hidden `--autostarted` flag marks the `autostart` feature as used so it is not recommended for removal.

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

The binary is at `target\release\microphone-utilities.exe`. Omit `--features tray` if you only want the lean background process. Run `cargo test` for the unit test suite (32 tests; `--features tray` also passes). After building, choose features with `microphone-utilities install` (all available), `install --only voice-isolation` (minimal), or `install --ui` (browser picker).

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

# Same, with daemon logs appended to a file (rotated to <path>.old above 5 MB):
microphone-utilities --daemon --log-file "%LOCALAPPDATA%\Microphone Utilities\daemon.log" --output "CABLE Input"

# Save current settings as defaults for future runs:
microphone-utilities --gain-db 6 --output "CABLE Input" --save-settings

# Start automatically at next Windows logon (per-user HKCU Run entry, no admin):
microphone-utilities --install-autostart --output "CABLE Input"
microphone-utilities --uninstall-autostart
```

The auto-start entry stores the executable plus your flags (always including `--daemon --autostarted`) so it launches detached in the background and records `autostart` feature usage. The `autostart` feature must be installed first (`microphone-utilities features install autostart`). Prefer an absolute `--profile` path if you customize it; relative paths would resolve from the logon working directory.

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
| `--log-file <path>` | Append daemon stdout/stderr to this file with 5 MB rotation to `<path>.old` (only with `--daemon`; ignored in foreground) |
| `--install-autostart` / `--uninstall-autostart` | Add/remove the per-user HKCU Run logon entry |
| `--token <token>` | IPC auth token override for `send` (else `MU_IPC_TOKEN`, else `ipc.token`) |
| `--profile <path>` | Custom profile TOML path (settings/token live in the same folder) |
| `list-devices` | List input/output devices |
| `enroll --seconds N [--sample-out FILE]` | Record and learn your voice |
| `label FILE --as me\|not-me` | Train on an existing WAV sample |
| `profile-info` | Print profile stats |
| `settings` | Print resolved settings and config paths |
| `send <command>` | Send a live control command over authenticated localhost IPC |
| `process IN_WAV OUT_WAV` | Offline WAV → WAV processing (requires `offline-processing`) |
| `calibrate` | Interactive terminal calibration HUD (requires `calibration`) |
| `run` | Run the live processor (default if no subcommand given) |
| `install [--only FEATURE,...] [--ui] [--no-open]` | Install all available features, a chosen subset, or open the browser feature picker |
| `features [list]` | Show installed/available features, usage, and uninstall recommendations |
| `features install FEATURE,...` / `features uninstall FEATURE,...` | Add/remove feature segments; uninstall applies related side effects |
| `features recommend [--days N] [--off\|--on] [--never FEATURE,...] [--clear-never] [--reset-usage]` | View/preview or configure unused-feature uninstall recommendations |
| `features manage [--no-open]` / `manage [--no-open]` | Start the local Feature Manager UI (print URL with `--no-open`) |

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
- Uninstalling `auto-level`, `stereo-presence`, or `voice-isolation` persists the corresponding `settings.toml` fields as off (`false`/`0.0`), even if `settings.toml` did not exist yet. Reloading settings keeps uninstalled segments off.
- `features.toml` (same folder) stores the installed feature list, per-feature installed/last-used timestamps, and recommendation settings; `ipc.token` is the per-run IPC token.

### Live IPC commands

When the `ipc-control` feature is installed, the running instance listens on `127.0.0.1:47891` (localhost only) and requires a per-run token. On startup it writes a random token to `ipc.token` next to `profile.toml`; `send` reads it automatically, or pass `--token <TOKEN>` / set `MU_IPC_TOKEN`:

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
bypass=false voice_prob=0.00 rms_dbfs=-42.1 gain_db=6.0 target_dbfs=-16.0 auto_level=true isolation=0.92 presence=true frames=589 dsp_us=25.0 lat_ms=52 buf=2656/96000 peak_buf=2740 underruns=0
```

Wrong tokens return `TCP authentication failed` (`auth failed` from the server); `status` and `send` use a simple `auth <token>` → `ok` → command → response protocol. The token file is removed when the process exits. `buf=used/capacity` shows current ring occupancy against the fixed 2 s capacity, while `peak_buf` tracks the observed high-water occupancy (useful for tuning jitter-buffer health).

A second live instance fails immediately (`Microphone Utilities is already running`) instead of competing for devices; `enroll`, `label`, and `calibrate` also refuse to run while a live instance is active (use `send me` / `send not-me` to label live). Corrupt or wrong-sized profile files are reported as errors instead of being silently replaced with defaults.

## How the current pipeline works

1. `cpal` captures input, decodes `f32`/`f64`/`i16`/`i32`/`u16`/`u32` consistently, mixes to mono, and feeds 1024-sample Hann-windowed frames with a 256-sample hop. Buffers and scratch state are preallocated once; callbacks do not allocate. Output falls back to a mono device if no stereo configuration exists (stereo widening disabled).
2. Raw (unwindowed) frame RMS drives VAD/AGC/telemetry. `realfft` computes magnitudes → 64 log-spaced bands → z-scored feature vector (identical for live, enrollment, offline labeling, and offline processing).
3. Energy-normalized autocorrelation with parabolic interpolation estimates fundamental pitch (60–500 Hz) every 4th frame.
4. `VoiceProfile::score` blends cosine similarity against enrolled `me` / `not-me` means with an out-of-range pitch gate.
5. Noise-floor EMA, spectral-flatness penalty, and profile score produce a smoothed voice probability and gain envelope.
6. AGC drives post-gate RMS toward `--target-dbfs` while holding during silence, then applies `--gain-db`, a high-pass filter, and a 2–5 kHz presence shelf.
7. Exact Hann COLA overlap-add → soft-knee brickwall limiter → windowed-sinc resampler with PI drift correction against ring occupancy (~50 ms jitter buffer) → stereo ITD/ILD widener scaled by voice probability → preallocated ring buffer → `cpal` output stream. Bypass resets OLA/filter/resampler/widener state to switch click-free.

## License

GNU General Public License v3.0 (or any later version). See [LICENSE](LICENSE).

---

## TODO

See [TODO.md](TODO.md) for the full tracking board and [AGENTS.md](AGENTS.md) for architecture, invariants, and agent/maintainer notes. Summary of what remains:

- [ ] **Neural speaker isolation (optional `--ml` feature):** quantized ONNX speaker embedding + mask estimator via `ort`, with automatic fallback to the DSP path.
- [ ] **Audio-quality upgrades:** acoustic echo cancellation, per-band adaptive noise floor, spectral-flux transient suppression, Silero VAD option, WASAPI loopback `not-me` reference, latency presets (`--latency-ms`), true-peak lookahead limiter, live device hot-swap without restart.
- [ ] **Controls & packaging:** GUI calibration wizard (`egui`), multi-profile switching, diagnostics recorder, hidden VBS/shortcut autostart wrapper to avoid the brief logon console flash, profile export/import + schema migration, MSI/winget/Scoop packaging, macOS/Linux verification, localization/accessibility.
- [ ] **Security, reliability & benchmarks:** Windows named-pipe IPC with user DACL, configurable FFT/hop sizes, speech-fixture benchmark harness (SI-SDR / PESQ / STOI).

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
- [x] Per-user HKCU Run auto-start (`--install-autostart` / `--uninstall-autostart`) + `CreateProcessW` handle-list `--daemon` detach + `--log-file` append logging with 5 MB `<path>.old` rotation.
- [x] Single-instance named-mutex guard (live processor + profile-writing commands), true high-water ring telemetry (`peak_buf`), AGC gain reset when auto-level is disabled, profile corruption validation (`load_or_default`), mono output fallback, `i32`/`u32`/`f64` live formats, and WAV decode error propagation.
- [x] **Modular feature management + Feature Manager UI:** install-time feature selection (`install`, `install --only`, `install --ui`), post-install install/uninstall (`features install/uninstall`, browser UI), `features.toml` state beside the profile, runtime gates for audio segments/CLI commands/IPC/tray/auto-start, per-feature usage tracking, unused-feature uninstall recommendations (default 30 days), cancel icon ("Turn off these recommendations") and gear settings dialog, and cross-process feature-state locking with usage-merge on flush.
- [x] Unit test suite (32 tests covering pitch, features, profile scoring/corruption handling, unity gain, limiter, raw RMS, AGC disable reset, isolation gate, windowed-sinc resampler/chunk invariance, drift servo, spatial mono compatibility, 8-bit/16-bit/float WAV, config sanitize, IPC parse/token, Windows arg quoting, single-instance mutex, feature catalog/install/uninstall/gates/recommendations, usage-tracker merge, and Feature Manager HTTP actions).

### Agent notes

Architecture, threading/locking contract, IPC details, auto-start/daemon notes, DSP invariants, sample conversions, local build environment tips, verification commands, and the smoke-test recipe live in [AGENTS.md](AGENTS.md).
