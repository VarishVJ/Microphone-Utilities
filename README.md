# Microphone Utilities

A small, low-overhead Rust background microphone utility for Windows.

The goal: **only your voice gets through** — even when parents, roommates, or the TV are loud in the same room — with adjustable extreme gain boost or attenuation, automatic dynamic volume leveling (AGC), and a "talking directly to you" stereo presence effect from a mono microphone.

Launch the **native Rust desktop app** (a normal window with a custom titlebar, no terminal) to start and stop voice processing, see live telemetry, pick devices, enroll your voice, manage features, and switch themes; or use the **plain background process**, optional **system-tray mode**, or the CLI. The app window can minimize or close to a lightweight tray helper so its UI memory is released while the core processor keeps running. The release ships a per-user Windows MSI installer (WiX v7), a self-extracting setup EXE, and a portable ZIP; a first-run choice selects the full app, tray only, or background processor only (Tray and Background modes start the processor immediately). Terminal calibration HUD, daemon detach (Windows and Unix), and per-user logon auto-start (core only, or core with tray icon) are included. Features are modular: add or remove feature segments later, and optionally get recommendations for uninstalling features you have not used for a long time.

> **Scope and limits:** the neural speaker-isolation and neural VAD stages use compact int8-quantized models embedded in the binary (trained on real DSP fixture features, not ONNX/Silero/ECAPA), are **opt-in and off by default**, and fall back to the enrolled-profile DSP path on any model error. The core isolator is lightweight DSP plus an enrolled acoustic profile; a single mic that captures overlapping speech cannot be separated perfectly. See [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) for support boundaries and [AGENTS.md](AGENTS.md) for architecture and maintainer notes. Release history lives in [RELEASE_NOTES.md](RELEASE_NOTES.md).

## Features

- **Neural speaker isolation and VAD (opt-in):** `--ml` uses the compact quantized int8 speaker-mask model (30 -> 32 -> 25) and `--neural-vad` uses the VAD model (30 -> 24 -> 1); `--ml-strength` / `--ml-model` / `--vad-model` tune them. The neural voice probability is a noise prior that only attenuates non-voice frames (it never promotes another voice over the enrolled-profile decision), and neural VAD scales the DSP VAD by 0.35..1.0 instead of replacing it. Both models are embedded (`assets/models/*.muml`, CRC-32 checked) and any load error falls back to DSP. Feature segments `neural-isolation` and `neural-vad` gate them; both default off.
- **Echo cancellation and loopback reference:** `--aec` runs an allocation-free NLMS adaptive echo canceller (double-talk freeze, ERLE telemetry) using Windows WASAPI loopback as the far-end reference. `--loopback-reference` also learns system audio as `not-me` while running. Feature segments `echo-cancellation` and `loopback-reference`.
- **Windows accent color, app icon color, and middle-click autoscroll:** the accent picker has a **Windows accent** swatch that reads the current Windows accent from the registry, updates automatically when Windows changes it, and keeps contrast readable. The **App icon color** card sets the icon color separately: it can follow the app accent, follow the Windows accent, be **black and white**, or use a custom color or eyedropper sample. Middle-click the content area to start autoscroll; move the pointer away from the click point to scroll, and click again or press Esc to stop (ring and direction chevrons show the anchor).
- **Calibration page and named profiles:** native **Calibration** tab with live voice-probability and input-level meters, pitch vs the enrolled profile range, ME / NOT ME buttons, and named profile save/use. Named profiles live in `profiles/<name>.toml`: `profile save NAME`, `profile use NAME`, `profile list`, `profile remove NAME`, live IPC `profile NAME` / `profile-save NAME`, and a tray **Profiles** submenu.
- **Diagnostics, benchmark, service, and packaging:** opt-in `--record-debug` writes privacy-bounded raw/processed WAV snippets beside the profile (feature segment `debug-capture`); `bench --dir fixtures [--json]` reports SI-SDR, SNR, SegSNR, STOI-style intelligibility, frame timing, and CPU share ([docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md)); `service install|uninstall|status` manages a Windows Service; releases ship one MSI installer, one self-extracting setup EXE, one portable ZIP, `SHA256SUMS.txt`, and one `.sha256` file per asset; Windows IPC uses a per-user named pipe with a protected DACL plus the token, with localhost TCP only as a fallback.
- **Your-voice isolation (rewritten in v1.2.0)** — enroll ~20 s of your voice; the app builds a pitch + log-spaced spectral profile (schema v3: per-band means and variances) and gates out frames that don't match. Features are relative to each frame's loudest band (no absolute floor), normalized over the active spectral envelope, and scored with a calibrated distance model instead of cosine similarity. A pitch gate with a 120 ms hold rejects other voices, a per-band profile mask ducks mismatching bands, and a minimum-statistics noise floor is learned only from pauses so speech can never drag it up. With no trained profile the frame gate passes audio through (the adaptive noise floor still runs). Explicit `me` / `not-me` labeling teaches it about lookalike voices or the TV; v1.2.3 uses NOT ME frames in the spectral score and band likeness so labeled NOT ME improves rejection. In the fixtures, own voice stays within 1 dB of the untrained passthrough baseline (about -1.5 dB is the rumble high-pass, not the gate), another voice is about 8-12 dB below own voice, and steady room noise is about 8-17 dB below it. Label the TV as NOT ME for sharper rejection of speech-like babble.
- **Live correction** — label the most recent audio from the tray menu, the calibration HUD, or any script/hotkey via authenticated localhost IPC (`microphone-utilities send me`, `send not-me`).
- **Extreme gain control** — `--gain-db` accepts large positive boosts or attenuation (clamped ±120 dB) on your voice only; a soft-knee brickwall limiter prevents clipping at extreme boosts.
- **Automatic dynamic leveling (AGC)** — target RMS in dBFS (`--target-dbfs`, default `-16`); fast attack on loud voice, slow release so quiet speech comes up smoothly. AGC holds during pauses so it never lifts the noise floor.
- **Per-band adaptive noise floor** — 24 log-spaced bands learn steady hum/fan noise and smoothly attenuate noise-only bands (scaled by `--isolation`), so broadband noise and tonal hum are reduced without gating speech formants. Toggle with `--adaptive-noise` / `--no-adaptive-noise` or `adaptive_noise_floor` in `settings.toml`; tune the maximum attenuation with `--noise-gate-strength` (0..1, default 0.9) and the EMA learning rate with `--noise-gate-attack` (0.001..0.25, default 0.02). Inspect the learned state over IPC with `send noise-status` and clear it with `send noise-reset`. Learned noise-floor snapshots are **persisted per configured input device** in `noise_profiles.toml` (restored on start/device switch, saved every ~60 s and on exit, and the stored entry is cleared by `noise-reset`), so a known room/microphone starts with a useful floor and switching `--input` swaps the remembered profile.
- **Transient suppression** — per-frame spectral flux detects clicks, keyboard taps, and sharp knocks and ducks them quickly while releasing smoothly so sustained speech and tones are preserved (`--transient-suppression` / `--no-transient-suppression`, default on).
- **4× oversampled true-peak limiter** — a soft-knee ceiling after extreme gain plus Catmull-Rom inter-sample peak detection with smoothed gain reduction keeps reconstructed peaks under `--limiter-dbfs` (`--true-peak-limiter` / `--no-true-peak-limiter`, default on).
- **Latency presets** — `--latency-ms normal` (default 1024/256, ~16 ms lookahead), `low` (512/128, ~8 ms), or `ultra` (256/64, ~4 ms, highest CPU, coarsest spectral resolution). The same geometry is used consistently by live processing, enrollment, calibration, and offline WAV processing.
- **Stereo presence from mono** — subtle high-mid presence EQ (2–5 kHz) plus a short interaural time difference (`--spatial-itd-us`, default 20 µs) and complementary level difference (`--presence-strength`, default 0.7) so a sideways mono mic sounds more direct and front-facing. Mono-compatible (L+R ≈ 2·mono), with fractional-delay interpolation that is sample-accurate at 0 µs and updates live on settings reload.
- **Calibration HUD** — `microphone-utilities calibrate` shows live voice probability, RMS, detected pitch vs. your enrolled range, and `m` / `n` / `s` / `q` hotkeys.
- **Robust live audio path + recovery** — windowed-sinc resampler with continuous phase, PI drift correction for mismatched capture/playback clocks, jitter-buffer prefill, latency/underrun telemetry, and zero-allocation real-time callbacks. A supervisor reopens the capture/output streams with backoff when a stream errors or a device is unplugged/reconfigured, so the process and IPC stay alive instead of silently dying; multi-channel capture buffers carry partial frames across callbacks.
- **Persistent settings + live hot reload** — `settings.toml` next to `profile.toml` stores gain, AGC target, isolation, presence, limiter ceiling, transient/true-peak toggles, FFT/hop geometry, adaptive noise floor, and device names. Editing scalar DSP fields while running takes effect immediately; changing `fft_len`/`hop` or `input`/`output` **reconfigures the DSP and reopens the audio streams live** (swapping the per-device noise profile if the input changed), with a fallback retry/backoff if the new device is unavailable. Live changes are saved back one field at a time.
- **Profile backup, transfer & integrity** — `profile export`, `profile import`, `profile reset`, and `profile migrate` make it easy to back up a trained voice or move it to another machine. Import/reset/migrate back up the previous profile to `profile.toml.bak`. Profiles use schema `version = 3` with an explicit 64-bin layout marker, per-band means and variances, and an embedded CRC32 checksum that covers them: legacy v0/v1 profiles migrate automatically on load, v2 profiles have their old checksum verified before migrating to v3, tampered or checksum-missing files are rejected, and newer versions are refused instead of being silently overwritten. Profiles migrated from older versions start with default variance estimates; re-enroll or add ME / NOT ME labels for best separation.
- **Diagnostics commands** — `doctor [--json]` runs up to 16 PASS/WARN/FAIL checks (version, profile schema/checksum/training, settings, feature state, learned noise profiles, neural models, default audio input, IPC token, install kind, staged update, debug snippet summary, daemon log, profile-directory writability, latency geometry, auto-start state, and a live IPC ping check that runs only when `ipc.token` exists; 15 checks print when it does not); `profile score FILE|DIR [--json] [--csv]` scores every voiced frame of a WAV (or every WAV in a folder) against the active profile and prints the distribution plus a plain verdict; `profile compare A B [--json]` compares two profiles; `info [--json]` prints version, capabilities, install kind and data paths; `noise status|reset` inspects or resets saved per-device noise floors; `models info|test` inspects the `.muml` models and tests them on real DSP features extracted from deterministic synthetic speech and room noise (speech/noise separation must pass); `settings --json` prints effective settings for scripts; `settings --check` reports clamped values and unknown keys; `settings --path|--export|--import|--reset` manage settings files with backups. `bench` runs both the generic and enrolled paths and supports `--json` and `--csv`, and the IPC `status` line reports `score`, `vad`, noise floor, isolation gain, profile-mask gain, and output gain.
- **Authenticated localhost IPC** — `send` commands are gated by a per-run random token stored beside the profile (`ipc.token`); override with `--token` or `MU_IPC_TOKEN`. Live control requires the optional `ipc-control` feature; stopping the background processor (GUI, tray, uninstaller, updater) works without it through a `processor.stop` request file beside the profile that the control loop checks each tick.
- **Background friendly** — `--daemon` detaches cleanly on Windows (`CreateProcessW` with an explicit handle list, so shells/pipes don't hang) and on Linux/macOS (new process group with redirected stdio), `--log-file <PATH>` captures daemon stdout/stderr with 5 MB rotation to `<path>.old`, and `--install-autostart` / `--uninstall-autostart` manage a per-user HKCU Run entry with no admin rights. Logon can start **core only** (`--daemon --autostarted`, no window, no tray) or **core with tray icon** (`--autostart-tray`; the hidden tray helper starts the core); both use a generated hidden VBScript wrapper (`autostart-hidden.vbs`, run via `wscript.exe //B //Nologo`) so logon has no console flash. Uninstall removes both the registry value and wrapper script. If the executable moves while auto-start is installed, the next live run self-heals a missing/stale wrapper and registry pointer for the current executable (without creating an entry if you never opted in). A single-instance guard prevents two live processors from competing for the mic, and profile-editing commands refuse to overwrite a running instance's profile.
- **Offline WAV processing** — `process in.wav out.wav` runs the exact same DSP pipeline without audio hardware, zero-pads the final partial frame, flushes the resampler tail on both resampling passes, and preserves the exact input length. Batch mode accepts a directory of `.wav` files and an output directory (add `--recursive` to include sub-folders and mirror their layout, `--csv` for a machine-readable report), prints per-file progress, continues past individual failures, and never overwrites existing output files (`name.processed.wav`, `name.processed.2.wav`, ...).
- **Windows installer, portable ZIP, setup EXE, and first-run setup** — the release ships a per-user MSI installer, a self-extracting `setup.exe`, and one portable ZIP with SHA-256 checksums. The WiX v7 MSI wizard has a modern Windows folder picker, a Destination Folder note, a Start Menu shortcut, and an optional Desktop shortcut. The setup EXE offers the same per-user install, Start with Windows mode, and generated uninstallers, with silent flags for scripts. The first time the app opens, it asks for **Full app**, **Tray only**, or **Background processor only** and saves the choice; Tray and Background choices start the processor immediately, and the dialog also accepts keys 1/2/3. Change it later with **Change setup...** on the Features page. The app updates itself from the release MSI (installed copies) or the ZIP (portable copies). Winget/Scoop manifest assets and separate tray/lean ZIPs remain removed.
- **Native Rust desktop app** — on Windows, launching the installed EXE (or a shortcut) with no arguments opens a complete native app window built with Rust (egui/eframe, Windows GUI subsystem, no terminal) with a **custom borderless titlebar** (drag, double-click maximize/restore, custom minimize/maximize/close buttons), **Segoe UI typography**, and **System / Light / Dark / Monochrome / Custom** themes with accent presets, custom colors, and a screen eyedropper that sync with Windows. The app icon follows the accent color, or its own color setting, in the in-app logo, window/taskbar icon, system tray, and Start menu shortcut. The listening test shows an error banner when its audio stream cannot start. Tabs: Home (Start/Stop the background processor with a running/stopped badge, live telemetry, a three-series isolation timeline for voice probability/VAD/gain, meters, AI status chips, quick presets for Noisy room / Other voices or TV / Quiet room, controls, device pickers, sound settings, voice enrollment), Calibration (live probability/level meters, pitch vs profile range, profile quality score/grade, ME / NOT ME labeling, named profiles, reload from disk), Features (search/filter, Install all / Remove optional, setup mode), Updates (installed version, stable channel, pending update info), Recommendations, and Settings (theme, accent presets + **Windows accent**, audio-intelligence toggles, language, minimize/close-to-tray, Start with Windows mode, Tools and diagnostics card with open data folder / open daemon log / copy diagnostics summary / reset sound settings / reduce motion, About with shortcuts). F1 opens a keyboard-shortcuts overlay; Esc closes overlays and eyedroppers. Closing or minimizing with the tray option enabled exits the app window to free UI memory, leaves the lightweight tray helper and running core processor active, and can be disabled in Settings. The tray helper also offers **Restart processor** and shows the daemon log path in its tooltip. The same window opens with `microphone-utilities ui` and from the tray menu; the local browser Feature Manager remains available via `features manage`.
- **Automatic updates** — checks GitHub Releases automatically (at startup and every 24 hours) and offers a **Check for updates** button in the native UI, the browser Feature Manager, and the tray menu. Choose when updates install: **immediately**, **in the background**, **when the app is closed**, or **on the next launch**. Downloads use `curl.exe` over HTTPS, require the release's `SHA256SUMS.txt`, verify the downloaded ZIP/MSI hash, verify the extracted EXE against the archive's inner `SHA256SUMS.txt` when present, record the staged payload's own SHA-256, and swap it in with a small hidden PowerShell helper that waits for the app to exit (and optionally restarts it). The swap helper re-hashes the staged payload before replacing the app and aborts on a mismatch; old staged EXE/MSI files are removed after a successful stage. Disable automatic checks or change the timing in the UI, `settings.toml`, or with `microphone-utilities update ...`.
- **Run as app, background, or tray** — no arguments on Windows opens the native app; command-line arguments keep console behavior. `--mode background` runs without a UI (smallest footprint) and `--mode tray` adds a system-tray menu (requires `--features tray`).
- **Low CPU** — optimized Rust release build, default 1024-point real FFT per 256-sample hop with 4x pitch decimation, preallocated allocation-free pitch scratch buffers, and zero audio-thread allocations. DSP costs roughly 20–50 µs per frame at normal latency on typical hardware (~0.5–1% of one core); choose `--latency-ms ultra` only when the extra CPU is acceptable. No Python runtime is needed. Optional neural inference uses tiny embedded int8 models and is off by default; `bench` measures the pipeline on your machine.
- **Modular features + native UI** — install/uninstall feature segments during setup or later (CLI, native Rust UI, or the local browser UI), track feature usage, and surface uninstall recommendations for features unused for a long time (with a one-click off switch in the UI).
- **Reliable self-uninstall with optional folder removal** — uninstall from **Settings → Apps → Installed apps**, `uninstall.cmd`, or `microphone-utilities --uninstall`. The app stops the live processor, removes shortcuts, auto-start, Apps & Features registration, and staged updates. Removing the program folder is optional: a native Yes/No/Cancel question lets you remove the folder, keep the files, or cancel; use `--remove-files` / `--keep-files` (or `uninstall.cmd /S` / `/KEEP`) for scripts. If you choose to remove files, a helper running in `%TEMP%` deletes the install folder after the app exits (the install directory is never the current working directory). Your profile, settings, feature state, and noise profiles are always kept. If you copy the commands out of `uninstall.cmd`, run them in **Command Prompt**, not PowerShell.

## Modular features & native UI

The app ships as one binary; **installing a feature** enables its segment in `features.toml` (stored beside `profile.toml`/`settings.toml`) and **uninstalling** disables it, turns off related settings, and removes related side effects.

| Feature id | What it adds |
| --- | --- |
| `voice-isolation` | Core voice profile, isolation gate, enrollment and live `me`/`not-me` labeling (never recommended for uninstall) |
| `auto-level` | Automatic dynamic leveling (AGC) |
| `stereo-presence` | Stereo ITD/ILD widening and 2–5 kHz presence lift |
| `calibration` | Interactive terminal calibration HUD (`calibrate`) |
| `ipc-control` | Authenticated localhost IPC (`send ...`, `ipc.token`) |
| `offline-processing` | Offline WAV cleanup and batch folder processing (`process in.wav out.wav` or `process in_dir out_dir`) |
| `tray-ui` | System tray menu (only in builds with `--features tray`) |
| `autostart` | Per-user HKCU Run logon entry (`--install-autostart`, Windows only) |
| `auto-update` | Automatic GitHub Releases checks, Check for updates button, and selectable install timing (Windows only) |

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
- **Gating:** commands and live paths for an uninstalled segment are rejected or turned off. Uninstalling `auto-level` or `stereo-presence` takes effect live (and updates `settings.toml`); uninstalling `ipc-control` stops the live IPC server and removes `ipc.token` (the processor keeps running, and GUI/tray/uninstaller/updater stop requests still work through the `processor.stop` file); without `tray-ui`, `--mode tray` falls back to background mode; `--install-autostart` requires `autostart` and removing `autostart` removes the HKCU Run entry; `update` commands and automatic checks require `auto-update`, and removing `auto-update` discards any staged update.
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
- **Native Rust desktop app:** on Windows, launching `microphone-utilities.exe` with no arguments (or a Start Menu/Desktop shortcut) opens the native egui/eframe app with no terminal; `microphone-utilities ui` opens it explicitly (also included in the tray build). The window uses a custom borderless titlebar, Segoe UI fonts, System/Light/Dark/Monochrome/Custom themes with accent colors and an eyedropper, and a single-instance guard (opening it again focuses the existing window). Tabs: **Home** (Start/Stop the background processor, live telemetry and controls, device pickers, voice gain/isolation/presence controls, voice profile and background enrollment), **Features** (install/uninstall with descriptions and last-used age), **Updates** (status, Check for updates, auto-check toggle, install timing; busy/result text stays in this page), **Recommendations** (suggested items, threshold, never-recommend list, save/turn off), and **Settings** (theme cards, "Minimize to tray when I minimize or close the window", Start with Windows radio cards, About). With close-to-tray enabled, the app window exits and a lightweight tray helper takes over the tray icon and core-process controls; turn it off to minimize to the taskbar and close the window normally. Double-clicking the tray icon or using **Open Microphone Utilities…** opens the app window; the local browser Feature Manager remains available via `features manage`.
- **Browser Feature Manager (fallback):** `features manage` (or `manage`) starts a small token-protected localhost server and opens your browser. The random per-session token protects actions from other local pages; press Ctrl+C in the terminal to stop the server. Each recommendation card has a **cancel icon** (hover: *"Turn off these recommendations"*) that turns recommendations off everywhere, and a **gear icon** that opens detailed settings (master toggle, inactivity threshold in days, per-feature never-recommend, reset usage). The header gear opens the same settings dialog at any time. Installer mode (`install --ui --no-open` prints the URL without launching a browser) shows the feature picker and presets.
- **Auto-start usage and modes:** the Settings tab (and setup) lets you choose **Off**, **Core only - no tray icon** (hidden `--daemon --autostarted`, no window, no tray), or **Core with tray icon** (hidden `--tray-helper --autostarted`; the lightweight tray helper starts the core processor and shows the tray icon). Both modes use a hidden VBScript launcher in HKCU Run and never open the app window at logon. The hidden `--autostarted` flag marks the `autostart` feature as used so it is not recommended for removal; the tray mode also marks `tray-ui` used when the tray runs.

## Automatic updates

When the `auto-update` feature is installed (Windows), the app checks the latest [GitHub Release](https://github.com/VarishVJ/Microphone-Utilities/releases/latest) at startup and every 24 hours while running. The **native UI** (`microphone-utilities ui`) and browser **Feature Manager** have an **Updates** panel with a **Check for updates** button, an automatic-checks toggle, and the install timing selector; the tray menu also has **Check for updates**. `microphone-utilities update check|install|status|mode <MODE>` works from the CLI.

| Timing (`update_mode`) | Behavior |
| --- | --- |
| `immediate` | Install as soon as the update is downloaded and restart the app. |
| `background` | Download silently while the app runs; install at the next app exit and reopen the new version automatically. |
| `on-exit` | Install when the app is closed; it does not reopen automatically. |
| `next-launch` (default) | Keep the update staged and apply it the next time the app starts. |

Installed copies (MSI or setup EXE, detected by the `.mu-install` marker beside the executable) update with the release **MSI**. The updater records the MSI SHA-256 in `pending.json`. After the app exits, a hidden PowerShell helper waits for every Microphone Utilities process to stop, re-hashes the staged MSI and verifies it against that stored hash before doing anything (a mismatch aborts and discards the pending update), trims a trailing backslash from the install folder (a drive root such as `D:\` keeps one so the quote stays intact), and runs `msiexec /i <update>.msi /passive /norestart INSTALLFOLDER=<install folder>`. The MSI upgrade keeps an existing Desktop shortcut choice and the Installed apps version is updated. The passive Windows Installer progress popup shows while it installs, the installed app files and the **Installed apps** version in Windows Settings are updated, and the app restarts when the timing asks for it. Portable copies (the single Windows x64 ZIP) keep the lightweight update: the updater downloads the Windows x64 ZIP and `SHA256SUMS.txt` with `curl.exe`, verifies the ZIP's SHA-256 hash, extracts `microphone-utilities.exe`, verifies the extracted EXE against the ZIP's inner `SHA256SUMS.txt` when present, stores the extracted EXE's own SHA-256 (not the ZIP's) in `updates/pending.json` beside `profile.toml`, and a hidden PowerShell helper re-hashes the staged EXE and checks it against that stored hash before copying it over the old executable after the app exits (with process-exit wait and copy retries).

The **Updates** page also has an **Install update now** button for a staged update, and the GUI installs staged updates for `immediate`, `background`, and `on-exit` timing when its window closes normally (not when it only hides to the tray). Before installing, the GUI stops the live processor with the shared stop helper (IPC quit when available, plus the `processor.stop` request file; no `ipc-control` feature required); if the processor is still running, an error banner asks you to stop it first. After a failed processor-stop attempt the GUI waits 5 s (`update_retry_after`) before retrying; a scheduling error shows once until the next manual **Install update now**. A restart is scheduled at most once per process. `update install` skips the stop step when there is no newer staged update. Startup applies any staged newer version before audio or IPC starts. Set `MU_UPDATE_REPO=owner/repo` to point checks at a fork. Updates require Windows with `curl.exe`, PowerShell, and `msiexec.exe` available (included with supported Windows versions).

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

### 1. Install or build

#### Install from the Windows MSI (recommended)

Download `microphone-utilities-v1.2.3-windows-x64.msi` from [GitHub Releases](https://github.com/VarishVJ/Microphone-Utilities/releases) and double-click it. The MSI is **per-user**: it installs to `%LOCALAPPDATA%\Programs\Microphone Utilities` by default and needs no administrator rights. That is the right scope for this app: settings and profiles live in `%APPDATA%`, Start with Windows is a per-user HKCU entry, and the built-in updater replaces the EXE in the user's own folder. A per-machine `C:\Program Files` install would require elevation for updates and auto-start.

The standard WiX v7 wizard shows Welcome, License (GPL-3.0), Destination Folder, Ready to Install, Progress, and Finish. The MSI installs the app icon for the **Installed apps** entry, keeps your **Create a Desktop shortcut** choice across MSI upgrades and repairs, and installs `README.md`, `LICENSE`, and `THIRD_PARTY.md` (third-party credits and license texts) beside the app. On **Destination Folder**:

- click **Browse...** to open the modern Windows 11 File Explorer folder picker (Quick Access, the address bar, and **New folder** are available inside the picker) instead of the legacy folder-tree popup;
- tick **Create a Desktop shortcut** if you want one (a Start Menu shortcut is always created);
- click **Next** to validate the folder and continue.

The app is registered under **Settings → Apps → Installed apps** (Add or Remove Programs). Uninstall from there, or run the command below; it removes the installed files and both shortcuts. Voice profiles, settings, and feature state in `%APPDATA%` are kept.

Silent/scripted MSI examples:

```powershell
msiexec /i .\microphone-utilities-v1.2.3-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.2.3-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v1.2.3-windows-x64.msi /qn /norestart
```

#### Self-extracting setup EXE

Download `microphone-utilities-v1.2.3-windows-x64-setup.exe` and double-click it for the windowed setup wizard: install folder, Start Menu/Desktop shortcuts, Start with Windows mode (off, core only, or core with tray icon), and Apps & Features registration. Silent and scripted flags: `/S` (silent install), `/DIR=<path>`, `/STARTUP=off|core|tray`, `/DESKTOP` / `/NODESKTOP`, `/STARTMENU` / `/NOSTARTMENU`, `/NOADDREMOVE`, `/NOAUTOSTART`, `/NOUI`, and `/?, --help`. The install is per-user and generates `uninstall.cmd` and `uninstall.ps1` beside the app; data in `%APPDATA%` is kept on uninstall.

#### Portable ZIP (no install)

Download `microphone-utilities-v1.2.3-windows-x64.zip` from [GitHub Releases](https://github.com/VarishVJ/Microphone-Utilities/releases) and extract it to any folder. It contains `microphone-utilities.exe` (the full app with window and tray), `README.md`, `LICENSE`, `THIRD_PARTY.md`, and an inner `SHA256SUMS.txt`. Double-click `microphone-utilities.exe` to open the app. There is no setup program, no registry entry, and no admin rights. To remove it, delete the folder.

#### First-run setup choice (after the MSI install)

The first time you open the installed app, it asks how you want to use it:

- **Full app** (recommended) - window, system tray controls, voice isolation, and every feature.
- **Tray only** - keep the system tray icon for quick controls and keep the window out of the way. Extra modules stay off until you add them on the Features page.
- **Background processor only** - run voice isolation without tray controls or extra modules; open the app from its shortcut when you need the window.

The **Tray only** and **Background processor only** choices start the background processor immediately, so audio processing works as soon as the dialog closes. Your choice is saved in `settings.toml`. Change it later with **Change setup...** on the **Features** page. The same single executable supports every choice, so there are no separate tray-only or lean downloads.

#### Release assets

Each release contains:

| Asset | Purpose |
| --- | --- |
| `microphone-utilities-v1.2.3-windows-x64-setup.exe` | Self-extracting windowed setup EXE (install folder, shortcuts, Start with Windows mode, uninstallers, silent flags). |
| `microphone-utilities-v1.2.3-windows-x64.msi` | Per-user WiX v7 MSI installer (full app). Also used by the built-in updater for installed copies. |
| `microphone-utilities-v1.2.3-windows-x64.zip` | Portable full app (window + tray) with README, LICENSE, THIRD_PARTY.md, and inner checksums. |
| `*.sha256`, `SHA256SUMS.txt` | Per-asset and combined SHA-256 checksums. |

Start with Windows can still be set in the app's **Settings** tab (Off, Core only, or Core with tray icon). Separate tray/lean ZIP downloads and winget/Scoop manifest assets remain removed.

#### Build the Windows MSI locally (Windows 10/11 x64)

Prerequisites: Rust stable on the MSVC toolchain, Visual Studio 2022 (or Build Tools for Visual Studio) with the **Desktop development with C++** workload (for `cl.exe` and `vcvars64.bat`), and the .NET 8 SDK. WiX Toolset 7.0.1 comes from NuGet as `WixToolset.Sdk/7.0.1` and `WixToolset.UI.wixext/7.0.1`; no separate WiX setup is needed.

From a PowerShell prompt in the repository root:

```powershell
cargo build --release --locked --features tray
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-wix-installer.ps1 -Version 1.2.3
Get-FileHash .\target\wix\microphone-utilities-v1.2.3-windows-x64.msi -Algorithm SHA256
```

The script finds MSVC with `vswhere.exe`, compiles `installer\customaction\BrowseFolder.c` into `installer\customaction\BrowseFolder.dll`, and runs `dotnet build installer\MicrophoneUtilities.wixproj -c Release -p:Version=1.2.3 -p:AcceptEula=wix7`. The project sets `<AcceptEula>wix7</AcceptEula>` so automated builds accept the WiX v7 OSMF EULA and do not wait for input. If you call the WiX CLI directly, pass `-acceptEula wix7`; you can also run `wix eula accept wix7` once on the machine.

To run the same steps manually (no script), open **x64 Native Tools Command Prompt for VS 2022** for the C step:

```bat
cd /d C:\path\to\Microphone-Utilities
cl /nologo /LD /O2 /W4 /DUNICODE /D_UNICODE /Fe:installer\customaction\BrowseFolder.dll installer\customaction\BrowseFolder.c /link /NOLOGO ole32.lib msi.lib shell32.lib uuid.lib user32.lib
```

Then in PowerShell:

```powershell
cargo build --release --locked --features tray
dotnet build .\installer\MicrophoneUtilities.wixproj -c Release -p:Version=1.2.3 -p:AcceptEula=wix7
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\test-installer.ps1 -Msi .\target\wix\microphone-utilities-v1.2.3-windows-x64.msi -Version 1.2.3
```

To build the self-extracting setup EXE and all release assets locally (after the release exe and MSI exist):

```powershell
cargo build --release --locked --bin mu-setup
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\package-release.ps1 -Version 1.2.3 -Exe .\target\release\microphone-utilities.exe -Msi .\target\wix\microphone-utilities-v1.2.3-windows-x64.msi -SetupStub .\target\release\mu-setup.exe -OutputDir .\target\release-assets
```

`scripts\test-installer.ps1` inspects the MSI tables (custom destination dialog, modern-picker custom action, no legacy `BrowseDlg`, per-user scope, Start Menu/Desktop shortcuts), silently installs to the default per-user folder, checks files, shortcuts, Installed apps registration and `--version`, uninstalls and verifies cleanup, then repeats with a custom install folder and `DESKTOP_SHORTCUT=1`. Click through the wizard once on a Windows 11 desktop to check the **Browse...** picker visually.

#### Build from source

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

The binary is at `target\release\microphone-utilities.exe`. Omit `--features tray` for a build without the window and tray (background/CLI only). Run `cargo test` for the unit test suite (161 main tests + 11 `mu-setup` tests pass on Linux, with 4 ignored diagnostic tests; Windows adds OS-only tests such as the mutex and app tests; `--features tray` also passes on Windows and runs the app tests). GitHub Actions runs the default suite on Windows, Linux, and macOS, the tray suite on Windows, and a Windows installer job that builds the WiX v7 MSI and runs the MSI install/uninstall checks. Pushing to `main` or pushing a `v*` tag runs `.github/workflows/release.yml`, which tests, builds the full app, the setup stub, and the WiX v7 MSI, packages the setup EXE, MSI, portable ZIP, and checksums, smoke-tests the MSI and setup EXE install/uninstall, and publishes the versioned GitHub release when that version has no release yet. The release workflow rejects a pushed tag whose name does not equal `v<Cargo.toml version>`. After building, choose features with `microphone-utilities install` (all available), `install --only voice-isolation` (minimal), or `install --ui` (browser picker).

### 2. Enroll your voice

```powershell
microphone-utilities enroll --seconds 20
```

Speak naturally at different volumes and distances. `--seconds` is clamped to 1–300. Optionally save the raw sample for review:

```powershell
microphone-utilities enroll --seconds 20 --sample-out my_voice.wav
```

The profile is stored in `%APPDATA%\Microphone Utilities\Microphone Utilities\config\profile.toml` (override with `--profile PATH`). Back it up, move it to another machine, or start over at any time:

```powershell
microphone-utilities profile export D:\backups\my-voice.toml   # save a portable copy
microphone-utilities profile import D:\backups\my-voice.toml   # backs up current profile to profile.toml.bak
microphone-utilities profile reset                             # back up + reset to untrained default
microphone-utilities profile migrate                           # backup + rewrite active profile as schema v3
microphone-utilities profile migrate D:\backups\my-voice.toml  # migrate a profile file in place
```

`profile export` requires an existing profile; `import`, `reset`, and `migrate` require the `voice-isolation` feature and refuse to write while a live processor is running. Import validates the source profile (feature vector, finiteness, schema version, embedded checksum) before backing up/replacing the current profile. Profiles use schema v3 with an explicit `feature_bins = 64` layout marker, per-band means and variances, and a `checksum = "crc32:…"` over the numeric payload and pitch metadata; legacy v0/v1 profiles migrate on load, v2 profiles have their old checksum verified before migrating, and `profile migrate` rewrites any older profile explicitly (backing up to `.bak`). A profile with a missing or mismatched checksum is rejected as corrupt/tampered, and `profile-info` reports the schema/bin layout/checksum status plus match variance and calibration status. Profiles migrated from v2 start with neutral variance defaults, so re-enroll or add ME / NOT ME labels for best separation.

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

Batch mode processes every top-level `.wav` file in an input directory, sorted by name, and writes into the output directory (created if needed):

```powershell
microphone-utilities process .\raw_clips .\cleaned --gain-db 6 --no-auto-level
```

Each file prints progress. Add `--recursive` to include WAV files in sub-folders (the relative folder layout is mirrored in the output folder, and the output folder is skipped when it sits inside the input folder) and `--csv` to print a `input,output,status,error` report. Existing outputs are never overwritten: `take.wav` becomes `take.processed.wav`, then `take.processed.2.wav`, and so on. A single-file `process input.wav out_dir\` also picks a unique name inside an existing output directory. Individual file failures are reported while the rest of the batch continues, and the command exits non-zero if any file failed.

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

The auto-start entry launches a generated hidden VBScript wrapper (`autostart-hidden.vbs`, stored in the app config directory and invoked as `wscript.exe //B //Nologo ...`) which runs the executable plus your flags with a hidden window, so logon has no console flash. By default it starts the core only (`--daemon --autostarted`); pass `--autostart-tray` to `--install-autostart` (or choose **Core with tray icon** in Settings) to start the lightweight tray helper instead (`--tray-helper --autostarted`), which starts the core and shows the tray icon. The wrapper contains the exact launch command; `--uninstall-autostart` (or uninstalling the `autostart` feature) removes both the HKCU Run value and the wrapper script. If the executable moves or the wrapper is deleted/corrupted while a Run entry exists, the next live run with the `autostart` feature installed self-heals the wrapper and registry pointer for the current executable automatically (re-running `--install-autostart` still works too). It never creates an auto-start entry for users who did not opt in. The `autostart` feature must be installed first (`microphone-utilities features install autostart`). Prefer an absolute `--profile` path if you customize it; relative paths would resolve from the logon working directory.

Check the profile and resolved settings anytime:

```powershell
microphone-utilities profile-info
microphone-utilities settings
```

## CLI reference

Global options may appear before or after the subcommand.

| Option / command | Description |
| --- | --- |
| `--mode background\|tray` | No-UI process or system tray menu (on Windows with `--features gui`, no arguments opens the app window) |
| `--input <substr>` | Input device to capture (default device if omitted); `--input ""` clears a saved choice |
| `--output <substr>` | Output device (use a virtual cable to act as a mic); `--output ""` clears a saved choice |
| `--gain-db <f32>` | Extra dB gain on your voice; extreme positive/negative values allowed, clamped ±120 (use `--gain-db=-12` or `--gain-db -12`) |
| `--target-dbfs <f32>` | AGC target loudness, lower is quieter (default `-16`, clamped -60..0) |
| `--auto-level` / `--no-auto-level` | Force AGC on/off, overriding `settings.toml` |
| `--isolation <0..1>` | Strength of non-matching voice suppression (default `0.92`) |
| `--presence` / `--no-presence` | Force stereo presence enhancement on/off |
| `--presence-strength <0..1>` | Spatial widening strength (default `0.7`) |
| `--spatial-itd-us <0..60>` | Interaural time difference for the front-facing image in microseconds (default `20`) |
| `--ml` / `--no-ml`, `--ml-strength <0..1>`, `--ml-model <path>` | Optional neural speaker-isolation mask/noise prior and custom `.muml` model (30 -> 32 -> 25; default off) |
| `--neural-vad` / `--no-neural-vad`, `--vad-model <path>` | Optional neural voice-activity detector (30 -> 24 -> 1; scales DSP VAD, default off) |
| `--aec` / `--no-aec`, `--aec-taps <64..2048>` | NLMS echo cancellation; requires Windows loopback reference for real cancellation |
| `--loopback-reference` / `--no-loopback-reference` | Learn Windows system audio as `not-me` while running |
| `--record-debug`, `--debug-max-files <n>`, `--debug-seconds <0.5..10>` | Opt-in privacy-bounded raw/processed WAV debug snippets (requires `debug-capture`) |
| `--service-run` | Hidden: Windows Service Control Manager entry point |
| `--limiter-dbfs <f32>` | Brickwall peak ceiling in dBFS (default `-0.5`, clamped -60..-0.1) |
| `--latency-ms low\|normal\|ultra` | FFT/hop latency preset: `normal` 1024/256 (~16 ms lookahead, default), `low` 512/128 (~8 ms), `ultra` 256/64 (~4 ms, highest CPU) |
| `--adaptive-noise` / `--no-adaptive-noise` | Force the 24-band adaptive noise-floor attenuation on/off, overriding `settings.toml` |
| `--noise-gate-strength <0..1>` | Maximum per-band adaptive noise attenuation multiplier (default `0.9`) |
| `--noise-gate-attack <0.001..0.25>` | EMA learning rate for the adaptive noise floor (default `0.02`; higher adapts faster) |
| `--transient-suppression` / `--no-transient-suppression` | Force spectral-flux transient (click/tap) suppression on/off, overriding `settings.toml` (default on) |
| `--true-peak-limiter` / `--no-true-peak-limiter` | Force the 4× oversampled inter-sample true-peak limiter on/off, overriding `settings.toml` (default on) |
| `--auto-update` / `--no-auto-update` | Force automatic update checks on/off |
| `--update-mode immediate\|background\|on-exit\|next-launch` | When downloaded updates install (default `next-launch`) |
| `--stats` | Print DSP/CPU/latency telemetry every 1 s instead of 5 s |
| `-q`, `--quiet` | Suppress informational console messages where possible |
| `--save-settings` | Persist effective settings (including CLI overrides) to `settings.toml` |
| `--daemon` | Detach into a clean background process and return immediately (Windows: `CreateProcessW` with explicit handles; Unix: new process group) |
| `--log-file <path>` | Append daemon stdout/stderr to this file with 5 MB rotation to `<path>.old` (only with `--daemon`; ignored in foreground) |
| `--install-autostart` / `--uninstall-autostart` | Add/remove the per-user HKCU Run logon entry; with `--autostart-tray` it starts core with the tray helper, otherwise core only |
| `--tray-helper` | Hidden: run the lightweight tray helper (no window); used by tray startup mode and close-to-tray |
| `--uninstall` | Self-uninstall: stop the app, remove shortcuts/auto-start/registry/staged updates; asks whether to remove the program folder (keeps profile/settings) |
| `--remove-files` / `--keep-files` | With `--uninstall`: delete the installed program folder without prompting, or keep the program files (removes only shortcuts/startup/registration) |
| `--token <token>` | IPC auth token override for `send` (else `MU_IPC_TOKEN`, else `ipc.token`) |
| `--profile <path>` | Custom profile TOML path (settings/token live in the same folder) |
| `list-devices` | List input/output devices |
| `enroll --seconds N [--sample-out FILE]` | Record and learn your voice |
| `label FILE --as me\|not-me` | Train on an existing WAV sample |
| `info [--json]` | Print version, OS/arch, compiled capabilities, install kind, executable, and data paths |
| `doctor [--json]` | Run up to 16 health checks (profile, settings, features, models, audio, IPC token, install, update, daemon log, profile-dir writability, latency, auto-start, debug snippets, plus a live IPC ping check only when `ipc.token` exists; 15 checks normally); exits 1 on failure |
| `noise status [--json]` / `noise reset [--all] [--json]` | Inspect saved per-device noise floors, or remove the active/all saved floors (backs up the store and mentions the live IPC reset) |
| `models info [--json]` / `models test [--model FILE] [--vad-model FILE] [--json]` | Show model dimensions/source and test inference on real DSP features from deterministic synthetic speech and room noise (speech/noise separation must pass) |
| `profile-info` | Print profile stats and quality score/grade |
| `profile score FILE\|DIR [--json] [--csv]` | Score a WAV or every WAV in a folder against the active profile |
| `profile compare A B [--json]` | Compare two profiles (`active`, a saved name, or a file path): mean absolute difference, cosine, pitch overlap, counts |
| `profile export FILE` / `profile import FILE` / `profile reset` | Export/import/reset the voice profile (`export` backs up an existing destination; `import`/`reset` back up to `profile.toml.bak`) |
| `profile migrate [FILE]` | Rewrite the active (or given) profile as schema v3 with checksum, backing it up first |
| `profile save NAME` / `profile use NAME` / `profile list` / `profile remove NAME` | Save the active profile under a name, activate a saved profile, list saved profiles, or delete one |
| `bench [--dir DIR] [--json] [--csv] [--seconds S]` | Measure SI-SDR, SNR, SegSNR, STOI-style score, timing percentiles, CPU, and noise-only attenuation on `*-clean.wav`/`*-noisy.wav` pairs or a synthetic fixture |
| `service install` / `service uninstall` / `service status` | Manage the optional Windows background service (Administrator required) |
| `settings [--json] [--check] [--path] [--export FILE] [--import FILE] [--reset]` | Print resolved settings; validate, print paths, export/import with validation and backup, or reset to defaults |
| `send <command>` | Send a live control command over authenticated localhost IPC (`ping`, `version`, `latency`, `features-list`, `help`, `reload`, `bypass on|off`, ...) |
| `process IN_WAV OUT_WAV [--recursive] [--csv]` | Offline WAV → WAV processing; directories are batch-processed into an output directory, with optional recursive traversal and CSV report (requires `offline-processing`) |
| `calibrate` | Interactive terminal calibration HUD (requires `calibration`) |
| `run` | Run the live processor (default if no subcommand given) |
| `install [--only FEATURE,...] [--ui] [--no-open]` | Install all available features, a chosen subset, or open the browser feature picker |
| `features [list] [--json]` | Show installed/available features, usage, and uninstall recommendations (or a JSON snapshot) |
| `features install FEATURE,...` / `features uninstall FEATURE,...` | Add/remove feature segments; uninstall applies related side effects |
| `features recommend [--days N] [--off\|--on] [--never FEATURE,...] [--clear-never] [--reset-usage] [--json]` | View/preview or configure unused-feature uninstall recommendations (JSON includes the preview threshold) |
| `features explain [ID]` / `features audit [--fix]` | Explain a feature's status/timestamps/uninstall effects; check `features.toml` for stale entries and optionally normalize it while preserving unknown keys |
| `features manage [--no-open]` / `manage [--no-open]` | Start the local browser Feature Manager (print URL with `--no-open`) |
| `ui` | Open the native Rust app window on Windows (Home, Calibration, Features, Updates, Recommendations, Settings); the installed EXE opens it with no arguments |
| `update [status]` | Show update status, current/staged versions, and settings |
| `update check` | Check GitHub Releases now (downloads and verifies a newer release, then stages it) |
| `update install` | Stage/check and install the update now, then restart the app |
| `update mode immediate\|background\|on-exit\|next-launch` | Save when updates install in `settings.toml` |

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
fft_len = 1024               # 256..4096 power of two
hop = 256                    # must divide fft_len; overlap 2x..8x
adaptive_noise_floor = true
adaptive_noise_strength = 0.9  # max per-band attenuation multiplier, 0..1
adaptive_noise_attack = 0.02   # noise-floor EMA rate, 0.001..0.25
transient_suppression = true   # spectral-flux click/tap suppression
true_peak_limiter = true       # 4x oversampled inter-sample limiter
auto_update = true             # check GitHub Releases automatically
update_mode = "next-launch"    # immediate | background | on-exit | next-launch
theme = "system"               # system | light | dark | monochrome | custom
accent = "#4f46e5"             # any #rrggbb, or "windows" to follow the Windows accent color
icon_accent = "app"            # "app" (follow accent), "windows", "monochrome", or any #rrggbb
custom_bg = "#f5f6fa"          # used by the custom theme
custom_card = "#ffffff"        # used by the custom theme
close_to_tray = true           # true: minimize/close exits the UI to the tray helper; false: taskbar minimize and normal close
profile_name = "default"       # active named profile (informational; profile data lives in profile.toml)
language = "en"                # en | es | de (navigation, tray labels, key status strings)
ml_enabled = false             # optional neural speaker isolation (--ml)
ml_strength = 0.85
# ml_model = "C:\\path\\custom.muml"
neural_vad = false             # optional neural VAD (--neural-vad)
aec_enabled = false            # NLMS echo cancellation (--aec)
aec_taps = 512
loopback_reference = false     # learn Windows loopback audio as not-me (--loopback-reference)
input = "HP Webcam"          # optional device substring
output = "CABLE Input"       # optional device substring
```

- Explicit CLI flags override the file for that run; they are **not** written on exit. Use `--save-settings` to commit them. `--latency-ms` writes the corresponding `fft_len`/`hop` pair when saved; `--noise-gate-strength`/`--noise-gate-attack` override `adaptive_noise_strength`/`adaptive_noise_attack`; `--transient-suppression`/`--no-transient-suppression` and `--true-peak-limiter`/`--no-true-peak-limiter` override the two booleans; `--auto-update`/`--no-auto-update` and `--update-mode <MODE>` override the update fields. Older `settings.toml` files get `auto_update = true`, `update_mode = "next-launch"`, `theme = "system"`, and `close_to_tray = true`.
- Editing DSP fields in the file while running hot-reloads immediately; malformed files are ignored with a log message and numeric values are sanitized/clamped (NaN/inf replaced, blank device names cleared, invalid FFT/hop geometry repaired). Changing `input`/`output` or `fft_len`/`hop` **reconfigures the processor and reopens the audio streams live** (logs `live FFT frame/hop change ...` / `live audio device change ...` and `reopening audio stream`), with retry/backoff if a device is temporarily unavailable; a live input switch saves the old device's learned noise profile and restores/resets for the new one. Older `settings.toml` files without the new fields get the defaults (`adaptive_noise_strength = 0.9`, `adaptive_noise_attack = 0.02`, `transient_suppression = true`, `true_peak_limiter = true`).
- Live changes from `send` or the tray (gain, isolation, auto-level, presence, presence strength) are saved immediately to `settings.toml` by updating only that field.
- Writes are atomic (temp file + rename) so a crash cannot leave half-written settings or profile files.
- Uninstalling `auto-level`, `stereo-presence`, or `voice-isolation` persists the corresponding `settings.toml` fields as off (`false`/`0.0`), even if `settings.toml` did not exist yet. Reloading settings keeps uninstalled segments off.
- Optional settings: `language`, `profile_name`, `ml_enabled`, `ml_strength`, `ml_model`, `neural_vad`, `vad_model`, `aec_enabled`, `aec_taps`, and `loopback_reference` load with safe defaults when missing (AI/AEC/loopback default off). `accent = "windows"` is accepted and resolved at display time.
- `features.toml` (same folder) stores the installed feature list, per-feature installed/last-used timestamps, and recommendation settings; `noise_profiles.toml` stores learned adaptive noise-floor snapshots keyed by the configured input selector (`<default>` when no `input` is set); `ipc.token` is the per-run IPC token. All of these use atomic writes.

### Live IPC commands

When the `ipc-control` feature is installed, the running instance serves authenticated local control commands. On **Windows** it creates a per-user named pipe `\\.\pipe\MicrophoneUtilities-<user SID>` with a protected DACL that allows only the current user (the per-run token is still required). If the pipe cannot be created, and on non-Windows platforms, it falls back to an authenticated localhost listener on `127.0.0.1:47891`. Uninstalling `ipc-control` stops only the IPC server and keeps the processor running. The random token is written to `ipc.token` next to `profile.toml`; `send` reads it automatically, or pass `--token <TOKEN>` / set `MU_IPC_TOKEN`:

```powershell
microphone-utilities send status
microphone-utilities send stats
microphone-utilities send ping
microphone-utilities send version
microphone-utilities send latency
microphone-utilities send help
microphone-utilities send features-list
microphone-utilities send me
microphone-utilities send not-me
microphone-utilities send bypass
microphone-utilities send bypass on              # explicit on/off form
microphone-utilities send gain 6
microphone-utilities send gain -12
microphone-utilities send isolation 0.8
microphone-utilities send auto-level off
microphone-utilities send presence on
microphone-utilities send presence-strength 0.5
microphone-utilities send noise-status
microphone-utilities send noise-reset
microphone-utilities send reload              # reload settings.toml and re-apply gates live
microphone-utilities send profile office     # switch to a saved named profile live
microphone-utilities send profile-save desk  # save the active profile under a name live
microphone-utilities send profiles           # list saved named profiles
microphone-utilities send quit
```

`status` returns one line, e.g.:

```text
bypass=false voice_prob=0.00 rms_dbfs=-42.1 pitch=0 gain_db=6.0 target_dbfs=-16.0 auto_level=true isolation=0.92 presence=true frames=589 dsp_us=25.0 lat_ms=52 buf=2656/96000 peak_buf=2740 underruns=0 ml=false ml_prob=0.00 neural_vad=false aec=false erle_db=0.0 score=0.00 spectral=0.00 vad=0.00 noise_dbfs=-60.0 noise_gate=0.00 iso_gain=1.00 profile_gain=1.00 out_gain=1.00 profile=default
```

`pitch=0` means no voiced pitch was detected. `ml`, `ml_prob`, `neural_vad`, `aec`, and `erle_db` report the optional stages; `score` and `spectral` are the calibrated profile match score and its spectral-only component, `vad` is the voice activity probability, `noise_dbfs`/`noise_gate` are the learned background floor and noise gate, and `iso_gain`/`profile_gain`/`out_gain` are the isolation frame gain, profile band-mask mean, and final output gain. `profile` is the active named profile. `noise-status` (alias `noise-snapshot`) reports the learned adaptive noise-floor state without changing it. `noise-reset` clears the learned per-band noise floor, reopens all band gates (without touching stream smoothing/OLA state), and removes the persisted `noise_profiles.toml` entry for the active input device so a stale snapshot is not revived on the next start.

Wrong tokens return `TCP authentication failed` (`auth failed` from the server); `send` uses a simple `auth <token>` → `ok` → command → response protocol. The token file is removed when the process exits. `noise_ema_dbfs` initializes at `-60` dBFS when no noise has been learned. `buf=used/capacity` shows current ring occupancy against the 2 s capacity at the actual output sample rate, while `peak_buf` tracks the observed high-water occupancy (useful for tuning jitter-buffer health). The GUI and tray use the same client (`ipc::request_command`) to poll status and switch/save profiles.

A second live instance fails immediately (`Microphone Utilities is already running`) instead of competing for devices; `enroll`, `label`, `calibrate`, `profile import`, `profile reset`, and `profile migrate` also refuse to run while a live instance is active (use `send me` / `send not-me` to label live). Corrupt, wrong-sized, checksum-failing, or newer-schema-version profile files are reported as errors instead of being silently replaced with defaults.

### Named profiles, calibration, and diagnostics

- **Named profiles:** `profiles/<name>.toml` beside `profile.toml` holds snapshots of the voice profile. Save with `profile save NAME` (or IPC `profile-save NAME` while running, or the Calibration page), activate with `profile use NAME` (or IPC `profile NAME`, tray Profiles submenu, or Calibration page), list with `profile list`, delete with `profile remove NAME`. Switching while running saves the in-memory profile first, loads the named profile, resets stream-only DSP state, and updates `profile_name` in `settings.toml`. Names are 1-32 chars of letters, digits, `-`, `_`.
- **Calibration page:** native tab showing live voice probability, input-level meter, RMS, pitch vs the enrolled pitch range (`me_pitch_min..me_pitch_max`), one-click ME / NOT ME buttons (IPC `me` / `not-me`), and profile save/use controls. The terminal `calibrate` HUD still works over SSH/scripts.
- **Debug capture:** `--record-debug` (feature `debug-capture`) writes WAV pairs into `debug-capture/` next to the profile folder only when the live processor reports low voice probability with signal present. The audio callback only copies hops into preallocated rings that cover 20 s at 48 kHz (10 s at 96 kHz, the full `--debug-seconds` range); a background writer saves snippets of `--debug-seconds` (0.5-10, default 3), up to `--debug-max-files` (default 20), with a cooldown, via temp file + rename. Stale temp files are cleaned on start; repeated write failures disable recording. Nothing is uploaded. Delete the folder when done.

### Neural and echo-cancellation options

- **Neural speaker isolation (`--ml` / `ml_enabled`):** loads the embedded `assets/models/speaker_mask.muml` (30 inputs -> 32 ReLU -> 25 sigmoid mask bands + voice probability, int8 weights) or a custom `.muml` file. Each frame builds 30 features from the live spectrum (24 normalized band powers, RMS, flatness, flux, pitched flag, normalized pitch, transient flag). The per-band mask blends into the DSP band gates by `ml_strength` (default 0.85). The voice probability is a generic speech/noise prior that only attenuates non-voice frames: it can lower `raw_prob` (noise) but never raises another speaker or TV voice above the enrolled-profile decision. Errors (bad magic, CRC mismatch, bad dimensions) log a message and leave the DSP path active.
- **Neural VAD (`--neural-vad` / `neural_vad`):** loads `assets/models/vad.muml` (30 -> 24 -> 1) and scales the DSP VAD by `0.35 + 0.65 * neural_vad`, so clear voice stays at full level and noise frames are gated down instead of the neural stage replacing the DSP VAD. Safe fallback on error.
- **Echo cancellation (`--aec` / `aec_enabled`):** NLMS filter (`--aec-taps`, 64..2048, default 512) processing each input sample against the far-end reference ring filled by the Windows WASAPI loopback thread; adaptation freezes during likely double-talk. `erle_db` appears in `status` and `--stats`/debug data. On non-Windows there is no loopback reference, so AEC runs as a no-op with a warning.
- **Loopback negative reference (`--loopback-reference`):** when enabled, the control loop takes a 2 s window of system audio every 10 s (if louder than -48 dBFS RMS), learns up to 90 frames as `not-me` into the active profile, saves it, and marks `loopback-reference` used.
- **Models** are trained offline by `scripts/train_ai_models.py` (Python standard library only, deterministic): it replicates the live feature pipeline in Python, builds a dataset from the redistributable fixtures (clean speech, room/TV/white/pink noise at 12/8/4 dB SNR mixes, noise-only and TV-only frames), trains both int8 networks, and writes the `MUML1` files. `python3 scripts/train_ai_models.py --check` evaluates the models on every fixture. See [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md) and [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) for evidence and limits.

### Release assets and package manifests

The release workflow publishes the self-extracting setup EXE, the MSI, the portable ZIP, and the SHA-256 checksum files (one `.sha256` per asset plus `SHA256SUMS.txt`). Winget/Scoop manifest assets and separate tray/lean zips remain removed; the legacy templates under `packaging/` and `scripts/write-package-manifests.ps1` are not used by the release workflow. `microphone-utilities service install|uninstall|status` manages the optional Windows service (`sc.exe`, Administrator required); `--service-run` is the SCM dispatcher body that runs the normal processor loop with default configuration and stops cleanly when the service is stopped. The service installs as `LocalSystem` in Session 0, which may not see interactive desktop audio endpoints; for a desktop microphone prefer the per-user logon auto-start (core or tray), or set the service logon account to your user in `services.msc`.

## How the current pipeline works

1. `cpal` captures input, decodes `f32`/`f64`/`i16`/`i32`/`u16`/`u32` consistently, mixes to mono, and feeds Hann-windowed frames using the configured `fft_len`/`hop` (default 1024/256; `--latency-ms` selects 512/128 or 256/64 for lower lookahead). Buffers, pitch scratch, and scratch state are preallocated once; callbacks do not allocate. Output falls back to a mono device if no stereo configuration exists (stereo widening disabled).
2. Raw (unwindowed) frame RMS drives VAD/AGC/telemetry. `realfft` computes magnitudes → 64 log-spaced bands → z-scored feature vector (identical for live, enrollment, offline labeling, and offline processing) plus 24 log-band powers for the adaptive noise floor.
3. Energy-normalized autocorrelation with parabolic interpolation estimates fundamental pitch (60–500 Hz) every 4th frame using preallocated scratch (no per-frame heap allocation).
4. `VoiceProfile::score` blends cosine similarity against enrolled `me` / `not-me` means with an out-of-range pitch gate.
5. Broadband noise-floor EMA + per-band adaptive noise floor (noise-only bands smoothly attenuated, scaled by `isolation` and `adaptive_noise_strength`, learned at `adaptive_noise_attack`; steady low-flux non-pitched untrained noise can also be learned, transient frames are excluded), spectral-flux transient suppression, spectral-flatness penalty, and profile score produce a smoothed voice probability and gain envelope.
6. AGC drives post-gate RMS toward `--target-dbfs` while holding during silence, then applies `--gain-db`, a high-pass filter, and a 2–5 kHz presence shelf.
7. Exact Hann COLA overlap-add (normalization recomputed for the active frame/hop) → soft-knee brickwall limiter with 4× Catmull-Rom true-peak inter-sample reduction → windowed-sinc resampler with PI drift correction against ring occupancy (~50 ms jitter buffer; ring capacity = 2 s at the actual output rate) → stereo ITD/ILD fractional-delay widener (ceiling-limited, scaled by voice probability) → preallocated ring buffer → `cpal` output stream. Bypass resets OLA/filter/resampler/widener state to switch click-free. An audio supervisor reopens streams with exponential backoff on stream errors/unplugs and applies live FFT/hop/device changes by reconfiguring the processor and swapping per-device noise profiles without restarting the process.

## Credits

Microphone Utilities is free software under the GNU GPL v3.0 or later (see [LICENSE](LICENSE)). It is built with open-source software and tools from many people and organizations. Thank you to all of them. The complete list of every Rust crate in the Windows release (versions, licenses, authors, and repositories) plus the full license texts and font notices is in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md). That file is generated by `scripts/generate_credits.py` from `Cargo.lock`.

### Author and project

- **Microphone Utilities** — created and maintained by **VarishVJ** and contributors, licensed GPL-3.0-or-later. Source: <https://github.com/VarishVJ/Microphone-Utilities>.

### Language and development tools

- **Rust** and **Cargo** — Copyright (c) Rust Project Developers, licensed MIT OR Apache-2.0. Rust is a trademark of the Rust Foundation. <https://www.rust-lang.org/>
- **Python** (standard library only) — used by `scripts/train_ai_models.py`, `scripts/generate_fixtures.py`, and `scripts/generate_credits.py`. Copyright (c) Python Software Foundation, PSF License Agreement. <https://www.python.org/>

### Rust crates

Direct dependencies (authors and full crate list in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md)):

| Crate | Author / copyright holder | License | Used for |
| --- | --- | --- | --- |
| `eframe`, `egui` | Emil Ernerfeldt and contributors | MIT OR Apache-2.0 | Native desktop app |
| `winit` | The winit contributors, Pierre Krieger | Apache-2.0 | Native window event loop |
| `tray-icon` | Tauri programme contributors | MIT OR Apache-2.0 | System tray icon and menu |
| `image` | The image-rs Developers | MIT OR Apache-2.0 | Icon PNG decoding |
| `windows-sys` | Microsoft | MIT OR Apache-2.0 | Windows API bindings |
| `winresource` | Max Resch | MIT | EXE icon and version resource |
| `cpal` | RustAudio contributors | Apache-2.0 | Audio capture and playback |
| `realfft` | Henrik Enquist | MIT | Real FFT |
| `rustfft` | Allen Welkie, Elliott Mahler and contributors | MIT OR Apache-2.0 | FFT |
| `hound` | Ruud van Asseldonk | Apache-2.0 | WAV reading and writing |
| `clap` | clap-rs contributors | MIT OR Apache-2.0 | Command-line interface |
| `serde` | Erick Tryzelaar, David Tolnay | MIT OR Apache-2.0 | Serialization |
| `toml` | Alex Crichton and contributors | MIT OR Apache-2.0 | TOML parsing and writing |
| `directories` | Simon Ochsenreither | MIT OR Apache-2.0 | Per-user config folders |
| `option-ext` | Simon Ochsenreither | MPL-2.0 | `directories` helper (source at <https://github.com/soc/option-ext>) |
| `anyhow` | David Tolnay | MIT OR Apache-2.0 | Error handling |
| `parking_lot` | Amanieu d'Antras and contributors | MIT OR Apache-2.0 | Locks and mutexes |
| `crossbeam-channel` | The Crossbeam Project Developers | MIT OR Apache-2.0 | Worker channels |
| `ctrlc` | ctrlc contributors | MIT OR Apache-2.0 | Ctrl+C handling |
| `crossterm` | T. Post | MIT | Terminal calibration HUD |
| `crc32fast` | Sam Rijs, Alex Crichton | MIT OR Apache-2.0 | Checksums |
| `rand` | The Rand Project Developers, The Rust Project Developers | MIT OR Apache-2.0 | Random IPC token |

Every transitive crate is listed in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md) with its version, license, authors, and repository. When a crate offers a choice of licenses, Microphone Utilities uses it under the MIT option where available. The MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, 0BSD, Unlicense, Zlib, BSL-1.0, MPL-2.0, Unicode-3.0, and MS-RL (WiX Toolset) license texts are reproduced in full in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md).

### Bundled egui default fonts

When Segoe UI is not installed, the app falls back to the fonts bundled with `egui`/`epaint_default_fonts`. Their notices travel with `docs/THIRD_PARTY.md`:

- **Ubuntu Light** — Copyright 2011 Canonical Ltd., licensed under the Ubuntu Font Licence 1.0. <https://ubuntu.com/legal/font-licence>
- **Hack** — Copyright 2018 Source Foundry Authors, MIT License; DejaVu changes are public domain; Bitstream Vera Sans Mono Copyright 2003 Bitstream Inc., Bitstream Vera License. <https://github.com/source-foundry/Hack>
- **Noto Emoji** — Copyright 2013 Google Inc., licensed under the SIL Open Font License 1.1. <https://fonts.google.com/noto>
- **emoji-icon-font** — Copyright (c) 2014 John Slegers, MIT License. <https://github.com/jslegers/emoji-icon-font>

The app normally uses the **Segoe UI** font that is installed with Windows; it does not redistribute that font. Segoe is a Microsoft trademark.

### Installer and build tools

- **WiX Toolset v7** (`WixToolset.Sdk` 7.0.1 and `WixToolset.UI.wixext` 7.0.1) — Copyright (c) .NET Foundation and contributors. This software is released under the Microsoft Reciprocal License (MS-RL). <https://wixtoolset.org/>; source: <https://github.com/wixtoolset/wix>; license: <https://github.com/wixtoolset/wix/blob/main/LICENSE.TXT>. The full MS-RL license text is reproduced in [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md). The MSI package is built with the WiX Toolset. WiX is a trademark of the WiX Toolset project; this project is not endorsed by or affiliated with the WiX Toolset project or the .NET Foundation. Binary release use is subject to the WiX Open Source Maintenance Fee EULA: <https://github.com/wixtoolset/wix/blob/main/OSMFEULA.txt>.
- **.NET SDK 8** and MSBuild — Copyright (c) .NET Foundation and contributors, MIT License. <https://dotnet.microsoft.com/>
- **Microsoft Visual C++ Build Tools and Windows SDK** — used to compile `installer/customaction/BrowseFolder.c` into the small folder-picker helper DLL embedded in the MSI. Microsoft software license terms; the Windows SDK is not redistributed. <https://learn.microsoft.com/windows/win32/>
- **MinGW-w64, GCC, and WinLibs** (optional GNU Windows toolchain for cross-builds) — MinGW-w64 project, GCC contributors, and WinLibs. See <https://www.mingw-w64.org/>, <https://gcc.gnu.org/>, and <https://winlibs.com/>. Not included in release assets.
- **Windows PowerShell, .NET Framework Windows Forms and System.Drawing** — Microsoft. Used by the setup wizard and finish window, shortcut helpers, and update helper scripts. They are part of Windows and are not redistributed.
- **Windows Installer (`msiexec.exe`), `curl.exe`, `reg.exe`, `wscript.exe`** — Microsoft Windows components used at runtime. Not redistributed.
- **GitHub** (hosting, Actions, Releases) — GitHub, Inc. GitHub is a trademark of GitHub, Inc. The workflows use `actions/checkout@v4` and `actions/setup-dotnet@v4` (MIT License, GitHub, Inc.) and `dtolnay/rust-toolchain@stable` (MIT License, David Tolnay and contributors).

### Models, fixtures, and referenced tools

- The neural model files in `assets/models/` and the test audio in `fixtures/` are generated by this project's own scripts using only the Python standard library. No third-party datasets are included.
- **VB-CABLE** by VB-Audio Software and **Voicemod** are third-party virtual audio tools. They are only named as routing examples; they are not bundled or affiliated with this project. Their names and trademarks belong to their owners.

### Keeping these notices

When you redistribute Microphone Utilities or a modified build, keep `LICENSE`, `README.md` (including this Credits section), and `THIRD_PARTY.md` with the binaries. Release assets already include them: the MSI installs all three files beside the app, and the portable ZIP contains all three files with an inner `SHA256SUMS.txt`.

## License

GNU General Public License v3.0 (or any later version). See [LICENSE](LICENSE).

---

## Development and release docs

See [TODO.md](TODO.md) for the tracking board, [AGENTS.md](AGENTS.md) for architecture, invariants, and contributor notes, [docs/THIRD_PARTY.md](docs/THIRD_PARTY.md) for the full third-party crate list and license texts (regenerate with `python scripts/generate_credits.py` when dependencies change), [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) for verified support boundaries, and [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md) for the release procedure. Release history lives in [RELEASE_NOTES.md](RELEASE_NOTES.md).
