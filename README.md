# Microphone Utilities

A small, low-overhead Rust background microphone utility for Windows.

The goal: **only your voice gets through** — even when parents, roommates, or the TV are loud in the same room — with adjustable extreme gain boost or attenuation, automatic dynamic volume leveling (AGC), and a "talking directly to you" stereo presence effect from a mono microphone.

Launch the **native Rust desktop app** (a normal window with a custom titlebar, no terminal) to start and stop voice processing, see live telemetry, pick devices, enroll your voice, manage features, and switch themes; or use the **plain background process**, optional **system-tray mode**, or the CLI. The app window can minimize or close to a lightweight tray helper so its UI memory is released while the core processor keeps running. A Windows MSI installer (WiX v7), a self-extracting setup EXE, terminal calibration HUD, daemon detach, and per-user logon auto-start (core only, or core with tray icon) are included. Features are modular: pick just the voice-isolation segment at install time, add or remove features later, and optionally get recommendations for uninstalling features you have not used for a long time.

> **Honest expectations:** v1.0.0 completes the TODO list, including optional neural speaker isolation and neural VAD, acoustic echo cancellation with a Windows WASAPI loopback reference, live calibration, and named profiles. The neural stages use compact int8-quantized models embedded in the binary (trained on synthetic features, not ONNX/Silero/ECAPA), are **opt-in and off by default**, and fall back to the enrolled-profile DSP path on any model error. The core isolator is still lightweight DSP + an enrolled acoustic profile; a single mic physically capturing overlapping speech cannot be separated perfectly. See [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) for exact support boundaries and [AGENTS.md](AGENTS.md) for architecture and maintainer notes.

> **Release note (v1.0.3):** polish and bug-fix update across the whole project. Fixes setup/installer/uninstaller edge cases and wording, makes setup upgrades reuse the existing setup folder and refuse MSI folders, hardens updater staging/apply and shared settings locks, fixes tray/startup modes, GUI/localization/web-preview issues, and audio/DSP/loopback/ML edge cases; adds complete Windows file version metadata and refreshes docs, tests, and release assets. See [RELEASE_NOTES.md](RELEASE_NOTES.md).

> **Release note (v1.0.2):** security, reliability, and bug-fix update. Hardens the release workflow and installer/uninstaller argument and folder safety, fixes updater timeouts/locks/timing/status persistence, improves MSI wizard flow and STA folder picker, fixes GUI contrast/eyedropper/settings-merge/enrollment/recommendation/window-shape issues, moves slow live IPC off the UI thread, migrates legacy shortcuts, and preserves unknown settings keys. See [RELEASE_NOTES.md](RELEASE_NOTES.md).

> **Release note (v1.0.0):** v1.0.0 is the feature-complete release. It adds **Windows accent color** (follows your Windows accent automatically), **middle-click autoscroll**, a **Calibration** page with live meters and ME / NOT ME labeling, named voice profiles with live switching, neural isolation/VAD and AEC toggles, debug capture, a benchmark harness with CC0 fixtures, a per-user Windows named-pipe IPC transport, winget/Scoop manifests, a Windows Service option, and English/Spanish/German navigation and tray labels. See [RELEASE_NOTES.md](RELEASE_NOTES.md).

## Features

- **v1.0.0 — Neural AI (opt-in):** `--ml` blends a compact quantized int8 speaker-mask model with the DSP path, `--neural-vad` blends a neural voice-activity probability, and `--ml-strength` / `--ml-model` / `--vad-model` tune them. Both models are embedded (`assets/models/*.muml`, CRC-32 checked) and any load error falls back to DSP. Feature segments `neural-isolation` and `neural-vad` gate them; both default off.
- **v1.0.0 — Echo cancellation and loopback reference:** `--aec` runs an allocation-free NLMS adaptive echo canceller (double-talk freeze, ERLE telemetry) using Windows WASAPI loopback as the far-end reference. `--loopback-reference` also learns system audio as `not-me` while running. Feature segments `echo-cancellation` and `loopback-reference`.
- **v1.0.0 — Windows accent color and middle-click autoscroll:** the accent picker has a **Windows accent** swatch that reads the current Windows accent from the registry, updates automatically when Windows changes it, and keeps contrast readable. Middle-click the content area to start autoscroll; move the pointer away from the click point to scroll, and click again or press Esc to stop (ring and direction chevrons show the anchor).
- **v1.0.0 — Calibration page and named profiles:** native **Calibration** tab with live voice-probability and input-level meters, pitch vs the enrolled profile range, ME / NOT ME buttons, and named profile save/use. Named profiles live in `profiles/<name>.toml`: `profile save NAME`, `profile use NAME`, `profile list`, `profile remove NAME`, live IPC `profile NAME` / `profile-save NAME`, and a tray **Profiles** submenu.
- **v1.0.0 — Diagnostics, benchmark, service, and packaging:** opt-in `--record-debug` writes privacy-bounded raw/processed WAV snippets beside the profile (feature segment `debug-capture`); `bench --dir fixtures [--json]` reports SI-SDR, SNR, SegSNR, STOI-style intelligibility, frame timing, and CPU share ([docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md)); `service install|uninstall|status` manages a Windows Service; winget/Scoop manifest templates are filled with real hashes at release time; Windows IPC uses a per-user named pipe with a protected DACL plus the token, with localhost TCP only as a fallback.
- **Your-voice isolation** — enroll ~20 s of your voice; the app builds a pitch + log-spaced spectral profile and gates out frames that don't match. Explicit `me` / `not-me` labeling teaches it about lookalike voices or the TV.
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
- **Profile backup, transfer & integrity** — `profile export`, `profile import`, `profile reset`, and `profile migrate` make it easy to back up a trained voice or move it to another machine. Import/reset/migrate back up the previous profile to `profile.toml.bak`. Profiles use schema `version = 2` with an explicit 64-bin layout marker and embedded CRC32 checksum: legacy v0/v1 profiles migrate automatically on load, tampered or checksum-missing v2 files are rejected, and newer versions are refused instead of being silently overwritten.
- **Authenticated localhost IPC** — `send` commands are gated by a per-run random token stored beside the profile (`ipc.token`); override with `--token` or `MU_IPC_TOKEN`.
- **Background friendly** — `--daemon` detaches cleanly (`CreateProcessW` with an explicit handle list, so shells/pipes don't hang), `--log-file <PATH>` captures daemon stdout/stderr with 5 MB rotation to `<path>.old`, and `--install-autostart` / `--uninstall-autostart` manage a per-user HKCU Run entry with no admin rights. Logon can start **core only** (`--daemon --autostarted`, no window, no tray) or **core with tray icon** (`--autostart-tray`; the hidden tray helper starts the core); both use a generated hidden VBScript wrapper (`autostart-hidden.vbs`, run via `wscript.exe //B //Nologo`) so logon has no console flash. Uninstall removes both the registry value and wrapper script. If the executable moves while auto-start is installed, the next live run self-heals a missing/stale wrapper and registry pointer for the current executable (without creating an entry if you never opted in). A single-instance guard prevents two live processors from competing for the mic, and profile-editing commands refuse to overwrite a running instance's profile.
- **Offline WAV processing** — `process in.wav out.wav` runs the exact same DSP pipeline without audio hardware, zero-pads the final partial frame, flushes the resampler tail on both resampling passes, and preserves the exact input length. Batch mode accepts a directory of top-level `.wav` files and an output directory, prints per-file progress, continues past individual failures, and never overwrites existing output files (`name.processed.wav`, `name.processed.2.wav`, ...).
- **Windows setup & portable builds** — the release ships a self-extracting setup EXE with a redesigned Windows graphical wizard: dark header with version badge, card sections for the install folder (Explorer `Browse...` or same-window `New folder...`), shortcuts, and three **Start with Windows** choices (Off, Core only, Core with tray icon), flat buttons, and Install/Cancel. Silent/scripted flags still work, including `/STARTUP=off|core|tray`, `/AUTOSTART` (core only, no tray), `/AUTOSTART_TRAY`, and `/NOAUTOSTART`. Start Menu/Desktop shortcuts open the native app window directly, a Windows-native Apps & Features uninstaller, and embedded `README.md`/`LICENSE` are included, plus portable tray and lean zip builds with SHA-256 checksums.
- **Native Rust desktop app** — on Windows, launching the installed EXE (or a shortcut) with no arguments opens a complete native app window built with Rust (egui/eframe, Windows GUI subsystem, no terminal) with a **custom borderless titlebar** (drag, double-click maximize/restore, custom minimize/maximize/close buttons), **Segoe UI typography**, and **System / Light / Dark / Monochrome / Custom** themes with accent presets, custom colors, and a screen eyedropper that sync with Windows. Tabs: Home (Start/Stop the background processor, live telemetry, meters, AI status chips, controls, device pickers, sound settings, voice enrollment), Calibration (live probability/level meters, pitch vs profile range, ME / NOT ME labeling, named profiles), Features, Updates, Recommendations, and Settings (theme, accent presets + **Windows accent**, audio-intelligence toggles, language, minimize/close-to-tray, Start with Windows mode, About with shortcuts). Closing or minimizing with the tray option enabled exits the app window to free UI memory, leaves the lightweight tray helper and running core processor active, and can be disabled in Settings. The same window opens with `microphone-utilities ui` and from the tray menu; the local browser Feature Manager remains available via `features manage`.
- **Automatic updates** — checks GitHub Releases automatically (at startup and every 24 hours) and offers a **Check for updates** button in the native UI, the browser Feature Manager, and the tray menu. Choose when updates install: **immediately**, **in the background**, **when the app is closed**, or **on the next launch**. Downloads use `curl.exe`, are verified against the release's `SHA256SUMS.txt`, staged beside your profile, and swapped in by a small hidden PowerShell helper that waits for the app to exit (and optionally restarts it). Disable automatic checks or change the timing in the UI, `settings.toml`, or with `microphone-utilities update ...`.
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
- **Gating:** commands and live paths for an uninstalled segment are rejected or turned off. Uninstalling `auto-level` or `stereo-presence` takes effect live (and updates `settings.toml`); uninstalling `ipc-control` stops the live IPC server and removes `ipc.token`; without `tray-ui`, `--mode tray` falls back to background mode; `--install-autostart` requires `autostart` and removing `autostart` removes the HKCU Run entry; `update` commands and automatic checks require `auto-update`, and removing `auto-update` discards any staged update.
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

The updater picks the tray zip for tray-enabled builds (lean zip otherwise) from the release assets, downloads it and `SHA256SUMS.txt` with `curl.exe`, verifies the SHA-256 hash, extracts `microphone-utilities.exe`, and stages it under `updates/` beside `profile.toml` (`pending.json`). A generated hidden PowerShell helper waits for the running process to exit, copies the new executable over the old one with retries, removes the staged copy, and optionally relaunches the app with the same arguments. A restart is scheduled at most once per process. `--install-update` is not needed: staging happens automatically; startup applies any staged newer version before audio or IPC starts. Set `MU_UPDATE_REPO=owner/repo` to point checks at a fork. Updates require Windows with `curl.exe` and PowerShell available (included with supported Windows versions).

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

Download `microphone-utilities-v1.0.3-windows-x64.msi` from [GitHub Releases](https://github.com/VarishVJ/Microphone-Utilities/releases) and double-click it. The MSI is **per-user**: it installs to `%LOCALAPPDATA%\Programs\Microphone Utilities` by default and needs no administrator rights. That is the right scope for this app: settings and profiles live in `%APPDATA%`, Start with Windows is a per-user HKCU entry, and the built-in updater replaces the EXE in the user's own folder. A per-machine `C:\Program Files` install would require elevation for updates and auto-start.

The standard WiX v7 wizard shows Welcome, License (GPL-3.0), Destination Folder, Ready to Install, Progress, and Finish. On **Destination Folder**:

- click **Browse...** to open the modern Windows 11 File Explorer folder picker (Quick Access, the address bar, and **New folder** are available inside the picker) instead of the legacy folder-tree popup;
- tick **Create a Desktop shortcut** if you want one (a Start Menu shortcut is always created);
- click **Next** to validate the folder and continue.

The app is registered under **Settings → Apps → Installed apps** (Add or Remove Programs). Uninstall from there, or run the command below; it removes the installed files and both shortcuts. Voice profiles, settings, and feature state in `%APPDATA%` are kept.

Silent/scripted MSI examples:

```powershell
msiexec /i .\microphone-utilities-v1.0.3-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.0.3-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v1.0.3-windows-x64.msi /qn /norestart
```

#### Install from the setup EXE (still included)

Download `microphone-utilities-v1.0.3-windows-x64-setup.exe` from [GitHub Releases](https://github.com/VarishVJ/Microphone-Utilities/releases). Double-click to install for the current user (no admin rights needed); setup is windowed, so no console appears. The setup window lets you choose the install folder: type a path, click **Browse...** to pick a folder in the Windows folder picker (the dialog also has **New Folder**), or click **New folder...** to create a folder inside the selected path and select it. Tick Start Menu/Desktop shortcuts, choose **Start with Windows** (Off, Core only, or Core with tray icon), then click **Install**. The app installs to `%LOCALAPPDATA%\Programs\Microphone Utilities` by default; upgrading an existing setup install reuses its folder. Setup creates shortcuts that open the native app window, and registers under **Settings → Apps → Installed apps** using the app's own uninstaller (or run `uninstall.cmd` in the install folder, or `microphone-utilities --uninstall`). Setup refuses a folder installed by the MSI installer; uninstall the MSI copy first or choose another folder. Uninstall in the setup's fallback mode removes only shortcuts that point inside its own install folder. Uninstalling always removes shortcuts, the auto-start entry, and registration, asks whether to remove the program folder (Yes removes, No keeps, Cancel aborts), and always keeps your voice profile, settings, and feature state. Scripted: `--uninstall --remove-files` or `--keep-files`, and `uninstall.cmd /S` or `/KEEP`.

Silent/scripted install examples:

```powershell
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S /DIR="D:\Apps\Microphone Utilities" /STARTUP=core /DESKTOP /STARTMENU
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S /DIR="D:\Apps\Microphone Utilities" /AUTOSTART_TRAY /DESKTOP /STARTMENU
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S /NOADDREMOVE /NOSTARTMENU /NODESKTOP
```

Run the setup with `--help` for all options (`/S` or `--silent`, `/DIR=<path>` or `--dir <path>`, `/NOUI` or `--no-ui` for console prompts instead of the graphical wizard, `/STARTUP=off|core|tray` or `--startup <mode>`, `/AUTOSTART` (core only, no tray), `/AUTOSTART_TRAY` or `--autostart-tray` (core with tray icon), `/NOAUTOSTART`, `/DESKTOP`, `/NODESKTOP`, `/STARTMENU`, `/NOSTARTMENU`, `/NOADDREMOVE`). Silent install defaults to startup Off and no Desktop shortcut, with a Start Menu shortcut. You can change the startup mode later in the app's **Settings** tab. Prefer a portable copy? The release also includes `...-windows-x64-tray.zip` and `...-windows-x64-lean.zip` (no tray), plus `SHA256SUMS.txt` and per-asset `.sha256` files.

#### Build the Windows MSI locally (Windows 10/11 x64)

Prerequisites: Rust stable on the MSVC toolchain, Visual Studio 2022 (or Build Tools for Visual Studio) with the **Desktop development with C++** workload (for `cl.exe` and `vcvars64.bat`), and the .NET 8 SDK. WiX Toolset 7.0.1 comes from NuGet as `WixToolset.Sdk/7.0.1` and `WixToolset.UI.wixext/7.0.1`; no separate WiX setup is needed.

From a PowerShell prompt in the repository root:

```powershell
cargo build --release --locked --features tray
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-wix-installer.ps1 -Version 1.0.3
Get-FileHash .\target\wix\microphone-utilities-v1.0.3-windows-x64.msi -Algorithm SHA256
```

The script finds MSVC with `vswhere.exe`, compiles `installer\customaction\BrowseFolder.c` into `installer\customaction\BrowseFolder.dll`, and runs `dotnet build installer\MicrophoneUtilities.wixproj -c Release -p:Version=1.0.3 -p:AcceptEula=wix7`. The project sets `<AcceptEula>wix7</AcceptEula>` so automated builds accept the WiX v7 OSMF EULA and do not wait for input. If you call the WiX CLI directly, pass `-acceptEula wix7`; you can also run `wix eula accept wix7` once on the machine.

To run the same steps manually (no script), open **x64 Native Tools Command Prompt for VS 2022** for the C step:

```bat
cd /d C:\path\to\Microphone-Utilities
cl /nologo /LD /O2 /W4 /DUNICODE /D_UNICODE /Fe:installer\customaction\BrowseFolder.dll installer\customaction\BrowseFolder.c /link /NOLOGO ole32.lib msi.lib shell32.lib uuid.lib user32.lib
```

Then in PowerShell:

```powershell
cargo build --release --locked --features tray
dotnet build .\installer\MicrophoneUtilities.wixproj -c Release -p:Version=1.0.3 -p:AcceptEula=wix7
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\test-installer.ps1 -Msi .\target\wix\microphone-utilities-v1.0.3-windows-x64.msi -Version 1.0.3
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

The binary is at `target\release\microphone-utilities.exe`. Omit `--features tray` if you only want the lean background process. Run `cargo test` for the unit test suite (107 main + 9 setup-stub tests run on Linux/macOS; Windows adds OS-only tests such as the mutex and app tests; `--features tray` also passes on Windows and runs the app tests). GitHub Actions runs the default suite on Windows, Linux, and macOS, the tray suite on Windows, and a Windows installer job that builds the WiX v7 MSI and runs the MSI install/uninstall checks. Pushing to `main` or pushing a `v*` tag runs `.github/workflows/release.yml`, which tests, builds the app and WiX v7 MSI, packages all assets, smoke-tests the MSI, the setup EXE, and the uninstallers, and publishes the versioned GitHub release when that version has no release yet. The release workflow rejects a pushed tag whose name does not equal `v<Cargo.toml version>`. After building, choose features with `microphone-utilities install` (all available), `install --only voice-isolation` (minimal), or `install --ui` (browser picker).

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
microphone-utilities profile migrate                           # backup + rewrite active profile as schema v2
microphone-utilities profile migrate D:\backups\my-voice.toml  # migrate a profile file in place
```

`profile export` requires an existing profile; `import`, `reset`, and `migrate` require the `voice-isolation` feature and refuse to write while a live processor is running. Import validates the source profile (feature vector, finiteness, schema version, embedded checksum) before backing up/replacing the current profile. Profiles use schema v2 with an explicit `feature_bins = 64` layout marker and a `checksum = "crc32:…"` over the numeric payload; legacy v0/v1 profiles migrate on load and `profile migrate` rewrites them explicitly (backing up to `.bak`). A v2 profile with a missing or mismatched checksum is rejected as corrupt/tampered, and `profile-info` reports the schema/bin layout/checksum status.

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

Each file prints progress. Existing outputs are never overwritten: `take.wav` becomes `take.processed.wav`, then `take.processed.2.wav`, and so on. A single-file `process input.wav out_dir\` also picks a unique name inside an existing output directory. Individual file failures are reported while the rest of the batch continues, and the command exits non-zero if any file failed.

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
| `--ml` / `--no-ml`, `--ml-strength <0..1>`, `--ml-model <path>` | Optional neural speaker-isolation blend and custom `.muml` model (default off) |
| `--neural-vad` / `--no-neural-vad`, `--vad-model <path>` | Optional neural voice-activity detector blend (default off) |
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
| `--save-settings` | Persist effective settings (including CLI overrides) to `settings.toml` |
| `--daemon` | Detach into a clean background process and return immediately (Windows) |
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
| `profile-info` | Print profile stats |
| `profile export FILE` / `profile import FILE` / `profile reset` | Export/import/reset the voice profile (`import`/`reset` back up to `profile.toml.bak`) |
| `profile migrate [FILE]` | Rewrite the active (or given) profile as schema v2 with checksum, backing it up first |
| `profile save NAME` / `profile use NAME` / `profile list` / `profile remove NAME` | Save the active profile under a name, activate a saved profile, list saved profiles, or delete one |
| `bench [--dir DIR] [--json] [--seconds S]` | Measure SI-SDR, SNR, SegSNR, STOI-style score, timing, and CPU on `*-clean.wav`/`*-noisy.wav` pairs or a synthetic fixture |
| `service install` / `service uninstall` / `service status` | Manage the optional Windows background service (Administrator required) |
| `settings` | Print resolved settings and config paths |
| `send <command>` | Send a live control command over authenticated localhost IPC |
| `process IN_WAV OUT_WAV` | Offline WAV → WAV processing; directories are batch-processed into an output directory (requires `offline-processing`) |
| `calibrate` | Interactive terminal calibration HUD (requires `calibration`) |
| `run` | Run the live processor (default if no subcommand given) |
| `install [--only FEATURE,...] [--ui] [--no-open]` | Install all available features, a chosen subset, or open the browser feature picker |
| `features [list]` | Show installed/available features, usage, and uninstall recommendations |
| `features install FEATURE,...` / `features uninstall FEATURE,...` | Add/remove feature segments; uninstall applies related side effects |
| `features recommend [--days N] [--off\|--on] [--never FEATURE,...] [--clear-never] [--reset-usage]` | View/preview or configure unused-feature uninstall recommendations |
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
- New in v1.0.0: `language`, `profile_name`, `ml_enabled`, `ml_strength`, `ml_model`, `neural_vad`, `vad_model`, `aec_enabled`, `aec_taps`, and `loopback_reference` load with safe defaults when missing (AI/AEC/loopback default off). `accent = "windows"` is accepted and resolved at display time.
- `features.toml` (same folder) stores the installed feature list, per-feature installed/last-used timestamps, and recommendation settings; `noise_profiles.toml` stores learned adaptive noise-floor snapshots keyed by the configured input selector (`<default>` when no `input` is set); `ipc.token` is the per-run IPC token. All of these use atomic writes.

### Live IPC commands

When the `ipc-control` feature is installed, the running instance serves authenticated local control commands. On **Windows** it creates a per-user named pipe `\\.\pipe\MicrophoneUtilities-<user SID>` with a protected DACL that allows only the current user (the per-run token is still required). If the pipe cannot be created, and on non-Windows platforms, it falls back to an authenticated localhost listener on `127.0.0.1:47891`. The random token is written to `ipc.token` next to `profile.toml`; `send` reads it automatically, or pass `--token <TOKEN>` / set `MU_IPC_TOKEN`:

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
microphone-utilities send noise-status
microphone-utilities send noise-reset
microphone-utilities send profile office     # switch to a saved named profile live
microphone-utilities send profile-save desk  # save the active profile under a name live
microphone-utilities send profiles           # list saved named profiles
microphone-utilities send quit
```

`status` returns one line, e.g.:

```text
bypass=false voice_prob=0.00 rms_dbfs=-42.1 pitch=0 gain_db=6.0 target_dbfs=-16.0 auto_level=true isolation=0.92 presence=true frames=589 dsp_us=25.0 lat_ms=52 buf=2656/96000 peak_buf=2740 underruns=0 ml=false ml_prob=0.00 neural_vad=false aec=false erle_db=0.0 profile=default
```

`pitch=0` means no voiced pitch was detected. `ml`, `ml_prob`, `neural_vad`, `aec`, and `erle_db` report the optional stages; `profile` is the active named profile. `noise-status` (alias `noise-snapshot`) reports the learned adaptive noise-floor state without changing it. `noise-reset` clears the learned per-band noise floor, reopens all band gates (without touching stream smoothing/OLA state), and removes the persisted `noise_profiles.toml` entry for the active input device so a stale snapshot is not revived on the next start.

Wrong tokens return `TCP authentication failed` (`auth failed` from the server); `send` uses a simple `auth <token>` → `ok` → command → response protocol. The token file is removed when the process exits. `noise_ema_dbfs` initializes at `-60` dBFS when no noise has been learned. `buf=used/capacity` shows current ring occupancy against the 2 s capacity at the actual output sample rate, while `peak_buf` tracks the observed high-water occupancy (useful for tuning jitter-buffer health). The GUI and tray use the same client (`ipc::request_command`) to poll status and switch/save profiles.

A second live instance fails immediately (`Microphone Utilities is already running`) instead of competing for devices; `enroll`, `label`, `calibrate`, `profile import`, `profile reset`, and `profile migrate` also refuse to run while a live instance is active (use `send me` / `send not-me` to label live). Corrupt, wrong-sized, checksum-failing, or newer-schema-version profile files are reported as errors instead of being silently replaced with defaults.

### Named profiles, calibration, and diagnostics

- **Named profiles:** `profiles/<name>.toml` beside `profile.toml` holds snapshots of the voice profile. Save with `profile save NAME` (or IPC `profile-save NAME` while running, or the Calibration page), activate with `profile use NAME` (or IPC `profile NAME`, tray Profiles submenu, or Calibration page), list with `profile list`, delete with `profile remove NAME`. Switching while running saves the in-memory profile first, loads the named profile, resets stream-only DSP state, and updates `profile_name` in `settings.toml`. Names are 1-32 chars of letters, digits, `-`, `_`.
- **Calibration page:** native tab showing live voice probability, input-level meter, RMS, pitch vs the enrolled pitch range (`me_pitch_min..me_pitch_max`), one-click ME / NOT ME buttons (IPC `me` / `not-me`), and profile save/use controls. The terminal `calibrate` HUD still works over SSH/scripts.
- **Debug capture:** `--record-debug` (feature `debug-capture`) writes WAV pairs into `debug-capture/` next to the profile folder only when the live processor reports low voice probability with signal present. The audio callback only copies hops into preallocated rings that cover 20 s at 48 kHz (10 s at 96 kHz, the full `--debug-seconds` range); a background writer saves snippets of `--debug-seconds` (0.5-10, default 3), up to `--debug-max-files` (default 20), with a cooldown, via temp file + rename. Stale temp files are cleaned on start; repeated write failures disable recording. Nothing is uploaded. Delete the folder when done.

### Neural and echo-cancellation options

- **Neural speaker isolation (`--ml` / `ml_enabled`):** loads the embedded `assets/models/speaker_mask.muml` (30 inputs -> 18 ReLU -> 25 sigmoid mask bands, int8 weights) or a custom `.muml` file. Each frame builds 30 small features (RMS, flatness, voiced/voice probability, normalized pitch, band energies/ratios) and blends the model's mask with the DSP band gains by `ml_strength` (default 0.85). Errors (bad magic, CRC mismatch, bad dimensions) log a message and leave the DSP path active.
- **Neural VAD (`--neural-vad` / `neural_vad`):** loads `assets/models/vad.muml` (30 -> 12 -> 1) and blends its probability with the DSP voice probability. Safe fallback on error.
- **Echo cancellation (`--aec` / `aec_enabled`):** NLMS filter (`--aec-taps`, 64..2048, default 512) processing each input sample against the far-end reference ring filled by the Windows WASAPI loopback thread; adaptation freezes during likely double-talk. `erle_db` appears in `status` and `--stats`/debug data. On non-Windows there is no loopback reference, so AEC runs as a no-op with a warning.
- **Loopback negative reference (`--loopback-reference`):** when enabled, the control loop takes a 2 s window of system audio every 10 s (if louder than -48 dBFS RMS), learns up to 90 frames as `not-me` into the active profile, saves it, and marks `loopback-reference` used.
- **Models** are trained offline by `scripts/train_ai_models.py` (Python standard library only, deterministic synthetic data). See [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md) and [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) for evidence and limits.

### Release assets and package manifests

The release workflow publishes the MSI, setup EXE, portable tray/lean zips, checksums, and generated **winget** and **Scoop** manifests. `scripts/write-package-manifests.ps1 -Version <v> -Msi <msi> -TrayZip <zip> -OutputDir <dir>` fills the templates in `packaging/winget/` and `packaging/scoop/` with the release version and real SHA-256 hashes. `microphone-utilities service install|uninstall|status` manages the optional Windows service (`sc.exe`, Administrator required); `--service-run` is the SCM dispatcher body that runs the normal processor loop with default configuration and stops cleanly when the service is stopped. The service installs as `LocalSystem` in Session 0, which may not see interactive desktop audio endpoints; for a desktop microphone prefer the per-user logon auto-start (core or tray), or set the service logon account to your user in `services.msc`.

## How the current pipeline works

1. `cpal` captures input, decodes `f32`/`f64`/`i16`/`i32`/`u16`/`u32` consistently, mixes to mono, and feeds Hann-windowed frames using the configured `fft_len`/`hop` (default 1024/256; `--latency-ms` selects 512/128 or 256/64 for lower lookahead). Buffers, pitch scratch, and scratch state are preallocated once; callbacks do not allocate. Output falls back to a mono device if no stereo configuration exists (stereo widening disabled).
2. Raw (unwindowed) frame RMS drives VAD/AGC/telemetry. `realfft` computes magnitudes → 64 log-spaced bands → z-scored feature vector (identical for live, enrollment, offline labeling, and offline processing) plus 24 log-band powers for the adaptive noise floor.
3. Energy-normalized autocorrelation with parabolic interpolation estimates fundamental pitch (60–500 Hz) every 4th frame using preallocated scratch (no per-frame heap allocation).
4. `VoiceProfile::score` blends cosine similarity against enrolled `me` / `not-me` means with an out-of-range pitch gate.
5. Broadband noise-floor EMA + per-band adaptive noise floor (noise-only bands smoothly attenuated, scaled by `isolation` and `adaptive_noise_strength`, learned at `adaptive_noise_attack`; steady low-flux non-pitched untrained noise can also be learned, transient frames are excluded), spectral-flux transient suppression, spectral-flatness penalty, and profile score produce a smoothed voice probability and gain envelope.
6. AGC drives post-gate RMS toward `--target-dbfs` while holding during silence, then applies `--gain-db`, a high-pass filter, and a 2–5 kHz presence shelf.
7. Exact Hann COLA overlap-add (normalization recomputed for the active frame/hop) → soft-knee brickwall limiter with 4× Catmull-Rom true-peak inter-sample reduction → windowed-sinc resampler with PI drift correction against ring occupancy (~50 ms jitter buffer; ring capacity = 2 s at the actual output rate) → stereo ITD/ILD fractional-delay widener (ceiling-limited, scaled by voice probability) → preallocated ring buffer → `cpal` output stream. Bypass resets OLA/filter/resampler/widener state to switch click-free. An audio supervisor reopens streams with exponential backoff on stream errors/unplugs and applies live FFT/hop/device changes by reconfiguring the processor and swapping per-device noise profiles without restarting the process.

## License

GNU General Public License v3.0 (or any later version). See [LICENSE](LICENSE).

---

## TODO

See [TODO.md](TODO.md) for the full tracking board and [AGENTS.md](AGENTS.md) for architecture, invariants, and agent/maintainer notes. **Every item on the v1.0.0 TODO list is complete.** Verified boundaries are documented in [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md), with the release procedure in [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md).

### Completed (v1.0.0)

- [x] **Neural speaker isolation and neural VAD (opt-in):** embedded quantized int8 MLP models (`MUML1` format, CRC-32) with a self-contained runtime, feature gates, CLI/config flags, DSP fallback, and synthetic training script. Not ONNX/Silero/ECAPA — documented honestly.
- [x] **Echo cancellation and WASAPI loopback reference:** NLMS AEC with double-talk freeze and ERLE telemetry; Windows loopback capture feeds AEC and periodic not-me learning, with graceful non-Windows behavior.
- [x] **Windows accent color:** Settings swatch/button follows `HKCU\Software\Microsoft\Windows\DWM\AccentColor`, refreshes while active, keeps contrast, and resolves `accent = "windows"`.
- [x] **Middle-click autoscroll:** anchor + proportional scroll with dead zone and cap, click/Esc stop, overlay ring and chevrons, mirrored in the browser test preview.
- [x] **Calibration page and named profiles:** live meters, pitch vs profile range, ME/NOT ME buttons, named profile save/use; CLI, IPC, tray, and GUI switching.
- [x] **Diagnostics recorder:** opt-in, bounded, atomic debug capture (`--record-debug`, `debug-capture` feature).
- [x] **Named-pipe IPC, Windows Service, winget/Scoop manifests:** per-user pipe with protected DACL + token; `service install|uninstall|status`; generated manifests uploaded with the release.
- [x] **Audio quality evidence and localization/accessibility:** CC0 synthetic fixture corpus, `bench` command and [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md); English/Spanish/German navigation, tray, and status strings; tooltips and shortcuts.
- [x] **Release hardening and docs:** v1.0.0 versions, smoke tests, known limitations, release checklist, bug-report template, and updated test preview.

### Completed (v0.9.5)

- [x] **MSI setup text:** the Destination Folder hint is shortened to "Opens the Windows folder picker." so it fits without being cut off.
- [x] **Features spacing:** each Features card now has a title/ID row, a separate badge row, a roomier description, a divider, and a footer row with the feature action.
- [x] **Headings and selection contrast:** headings use Segoe UI Bold (`segoeuib.ttf`) with a softer heading color instead of heavy Segoe UI Black; text selection uses an opaque tint (`selection_bg`) so both body and muted text stay readable when highlighted.
- [x] **Buttons and caption chrome:** removed the top highlight line from primary buttons; caption buttons are placed edge-to-edge in the titlebar with full-size hover fills; the Restore icon draws a filled front window clearly over the back window.
- [x] **Sidebar contrast:** selected sidebar text and icons use a dedicated high-contrast color in dark and light themes.
- [x] **Themes, accents, eyedropper:** added Monochrome and Custom themes, nine accent presets (including Monochrome), a custom hex field, and **Pick from screen** using a Win32 desktop eyedropper (left-click picks, right-click or Esc cancels). Custom background/card colors derive readable text, borders, hover, and selection colors automatically.
- [x] **Test preview:** `web-test/` mirrors the v0.9.5 themes, accent swatches, custom colors, browser EyeDropper, readable selection tint, heading style, sidebar contrast, and Features spacing.
- [x] **v0.9.5 release:** version bump in `Cargo.toml`, `Cargo.lock`, WiX project, and docs; MSI, setup EXE, tray/lean zips, `SHA256SUMS.txt`, and per-asset `.sha256` files.

### Completed (v0.9.4)

- [x] **Scrollbar, scrolling and motion:** floating scrollbar reduced to 3 px collapsed (minimal strip) and 9 px hovered; native line scroll speed raised from 40 to 52 and the test preview wheel scroll is 1.25x; the preview has no CSS transitions, animations, or requestAnimationFrame loop.
- [x] **Typography and alignment:** dedicated bold heading family (Segoe UI Black `seguibl.ttf`, fallback `segoeuib.ttf` / `seguisb.ttf`) for page and section titles, whole-number sizes with pixel-rounded text, stronger body/muted contrast on light and dark themes, fixed-width label columns for sliders, and the same nav font in active and inactive states (no sidebar text shift).
- [x] **Icons and chrome:** Updates icon redrawn as one continuous refresh arc with joined arrowhead; Settings icon redrawn as an 8-tooth cog outline with center hole; removed all-caps WORKSPACE/SYSTEM sidebar labels in favor of a subtle divider; rounded window corners (12 px GDI region, square when maximized) with a rounded border.
- [x] **Layout and controls:** roomier cards/headings, device combo width, tip bubble with hover tooltip next to Refresh device list, sliders on separate rows, Auto-level (AGC) and Stereo presence spaced apart, normal-case badges/stat labels, and theme/startup/update spacing polish.
- [x] **Recommendations auto-save:** changes to enable/disable, unused-days threshold, and Never list save automatically through `AutoSaveRecommendations`; the Save button is removed and Turn off recommendations stays.
- [x] **Test preview:** complete v0.9.4 browser preview covering Home (hero, stats, devices, sliders, checks, toast, voice profile), Features, Updates, Recommendations (auto-save, dynamic cards, Never list, turn off), and Settings (theme, tray, startup); verified in the cloud browser with screenshots.
- [x] **v0.9.4 release:** version bump in `Cargo.toml`, `Cargo.lock`, WiX project, and docs; MSI, setup EXE, tray/lean zips, `SHA256SUMS.txt`, and per-asset `.sha256` files.

### Completed (v0.9.3)

- [x] **Modern native GUI:** indigo accent, icon titlebar/sidebar navigation, soft-shadow cards with 16 px corners, stat tiles, theme mini-preview cards, toggle switches, radio-style startup/tray choices, styled buttons, and cleaner headings across Home, Features, Updates, Recommendations, and Settings.
- [x] **Scrollbar and performance:** scroll area uses `AlwaysVisible` with the floating scrollbar that widens on hover; feature/update metadata refresh is throttled to 5 s, and the Settings auto-start registry check runs on tab entry or every 30 s instead of every 2 s.
- [x] **Test-only web preview:** `web-test/` reproduces the GUI design in HTML/CSS/JS for browser checks (theme cards, toggle switches, startup choices, scrollbar hover/drag); it is not packaged or shipped.
- [x] **Setup wizard palette:** WinForms setup window colors aligned with the new light theme tokens and existing icon retained.
- [x] **v0.9.3 release:** version bump in `Cargo.toml`, `Cargo.lock`, WiX project, and docs; MSI/setup/portable assets with `SHA256SUMS.txt` and per-asset `.sha256` files.

### Completed (v0.9.2)

- [x] **Scrollbar:** always-visible thin floating scrollbar on the right edge that widens from 5 px to 14 px on hover and stays draggable; handle/background opacities tuned for both themes.
- [x] **Sharper text:** whole-number font sizes across the GUI, `round_text_to_pixels = true`, and slightly stronger muted-text contrast on light and dark themes.
- [x] **Settings freeze/crash and phantom restarts fixed:** `src/autostart.rs` now reads/writes/deletes the HKCU Run entry through the Windows Registry API (`RegGetValueW`, `RegCreateKeyExW`, `RegSetValueExW`, `RegDeleteValueW`) instead of spawning `reg.exe` every 2 seconds on the UI thread. This removes the UI stalls, process churn, and headless console windows that appeared while the GUI was open in the background.
- [x] **Consistent app icon:** new `assets/icon.ico` (16–256 px) embedded into `microphone-utilities.exe` and `mu-setup.exe` through `build.rs` (`winresource`), with `assets/icon_64.rgba` driving the window/taskbar icon; shortcuts keep using the EXE icon and the WinForms setup wizard now shows the same icon.
- [x] **v0.9.3 release:** version bump in `Cargo.toml`, `Cargo.lock`, WiX project and docs; new MSI/setup/zip assets with `SHA256SUMS.txt` and per-asset `.sha256` files.

### Completed (v0.9.1)

- [x] **WiX v7 MSI installer:** modern SDK-style `installer/MicrophoneUtilities.wixproj` (`WixToolset.Sdk/7.0.1`, `WixToolset.UI.wixext/7.0.1`, WiX v4+ schema, explicit `<AcceptEula>wix7</AcceptEula>`), per-user MSI with default `%LOCALAPPDATA%\Programs\Microphone Utilities`, upgrade handling, Installed apps registration, Start Menu shortcut, optional Desktop shortcut checkbox (`DESKTOP_SHORTCUT`), and clean uninstall.
- [x] **Modern Windows 11 folder picker:** custom WixUI-based destination dialog (`installer/UI.wxs`) whose **Browse...** button runs the `MuBrowseForFolder` C custom action (`installer/customaction/BrowseFolder.c`), opening `IFileOpenDialog` with `FOS_PICKFOLDERS` (Quick Access, address bar, New folder) and writing the selected path to the directory property named by `WIXUI_INSTALLDIR`; the legacy `BrowseDlg` is not included.
- [x] **Build and release automation:** `scripts/build-wix-installer.ps1` compiles the custom action with MSVC and builds the MSI; `scripts/test-installer.ps1` checks MSI tables and silent install/uninstall/ARP/shortcuts/default+custom paths; `scripts/package-release.ps1` accepts `-Msi`; `.github/workflows/release.yml` also triggers on `v*` tags, builds the MSI with .NET 8, smoke-tests it, and uploads it with `SHA256SUMS.txt` and `.sha256` files; `.github/workflows/ci.yml` adds a Windows MSI installer job.
- [x] **Verification:** local WiX 7.0.1 compile/link on Linux reaches MSI database binding (compile and link pass with no warnings; MSI creation itself needs Windows `msi.dll`); custom action compiles to x64 DLL with the `MuBrowseForFolder` export; PowerShell scripts parse; workflow YAML parses. Windows CI builds, installs, and uninstalls the MSI (silent) and verifies tables/shortcuts/ARP/default and custom folders. The interactive folder-picker dialog is not clicked automatically; check it manually on Windows 11.

### Completed (v0.9.0)

- [x] **Custom titlebar and polished look:** borderless app window with an app-drawn titlebar (logo, version badge, drag, double-click maximize/restore, custom minimize/maximize/close buttons), no native Windows titlebar; maximize fills the monitor work area and restores the previous rectangle; Segoe UI font loading with a semibold display family for headings; retuned text sizes, spacing, cards, banners, inputs, and adaptive device pickers.
- [x] **Themes and Settings:** Light, Dark, and System themes (System follows Windows `AppsUseLightTheme`); Settings tab with theme cards, minimize/close-to-tray toggle, Start with Windows choices, and About. Settings persist as `theme` and `close_to_tray` in `settings.toml`; older settings files migrate with defaults (System, enabled).
- [x] **Tray helper and UI deload:** with close-to-tray enabled, minimizing or closing starts a lightweight tray helper (no GUI/window) and exits the app window process to release UI memory; the running core processor stays alive, the tray helper provides Open, status, Start/Stop, bypass, auto-level, presence, gain ±3 dB, ME / NOT ME labels, update check, and Quit, and uses a single-instance mutex. Disable close-to-tray to use the taskbar minimize and close normally; the app window also has a single-instance guard that focuses the existing window.
- [x] **Start with Windows modes:** Off, Core only - no tray icon (`--daemon --autostarted`), and Core with tray icon (`--tray-helper --autostarted`), stored via HKCU Run and a hidden VBS launcher; both background modes start without a window; tray mode starts the core automatically at logon.
- [x] **Fixes:** "Checking for updates..." stays inside the Updates page and always clears when the check finishes; global action banners auto-clear after 8 seconds; telemetry values use fixed-width tiles with no wrapping; theme cards have equal widths; scrollbars use the theme palette; maximized borderless windows keep the custom titlebar.
- [x] **Installer polish:** redesigned flat WinForms wizard with dark header, version badge, card layout, flat buttons, and three Start with Windows radio choices; new setup options `/STARTUP=off|core|tray`, `/AUTOSTART` (core only), `/AUTOSTART_TRAY`, `/NOAUTOSTART`; release workflow smoke-tests both startup modes and cleanup.
- [x] **Verification:** 65 main + 6 setup tests pass on Linux; Windows target checks pass clean; checked the UI, themes, custom titlebar/maximize, update message, close/minimize-to-tray, startup registry/launcher entries, and autostart modes under Wine; published v0.9.0 with assets and checksums.

### Completed (v0.8.1)

- [x] **Desktop app fixes:** visible Start/Stop buttons (removed fixed 900 px scroll width), enforced dark theme, readable sidebar profile footer with full-folder hover, error messages that clear stale success messages, aligned input/output device pickers, full-width cards, wrapping device tip, and compact profile details with the full path on hover.
- [x] **Polish and verification:** switching tabs clears old status/error messages. Checked the fixed build under Wine with virtual audio devices: no-terminal launch, live Start/Stop and telemetry, device selection, enrollment progress/error states, uninstall Yes/No/Cancel, and setup EXE flows. Published v0.8.1 with assets and checksums.

### Completed (v0.8.0)

- [x] **Standalone native desktop app:** Windows builds with `gui` (including `tray`) use the Windows GUI subsystem, so double-clicking the installed EXE or a shortcut opens the Rust/egui app with no terminal. No-argument launches show the full app: Home (Start/Stop background processor, live telemetry and controls, device pickers, sound settings, profile summary, background enrollment), Features, Updates, and Recommendations. CLI arguments attach the parent console and keep terminal behavior; `ui` opens the app explicitly; closing the window leaves the processor running.
- [x] **Optional program-folder removal on uninstall:** bare `--uninstall` asks with a native Yes/No/Cancel dialog (Yes removes the folder, No keeps files, Cancel aborts); `--remove-files` and `--keep-files` skip the prompt; `uninstall.cmd /S` removes and `/KEEP` keeps; the batch fallback respects KEEP; portable copies are never deleted; profile/settings/noise profiles are always kept.
- [x] **Windows-native install/uninstall integration:** setup EXE and app are GUI-subsystem programs with parent-console attach when run with arguments; Start Menu/Desktop shortcuts open the app window with no arguments; Apps & Features `UninstallString` runs the app's uninstall prompt and `QuietUninstallString` runs `--uninstall --remove-files`; added `InstallDate` and `EstimatedSize`; setup completion and shortcut output updated.
- [x] **Tray/polish and bugs:** tray double-click opens the app window; menu wording is **Open Microphone Utilities…**; IPC `request_command`/`LiveStatus` status parsing; audio device enumeration; compile warnings fixed across default/gui/tray builds.
- [x] **Release workflow:** smoke tests capture GUI-subsystem output with `Start-Process -Wait -RedirectStandardOutput` and verify `--version`, `--uninstall --remove-files`, `--uninstall --keep-files` followed by removal, `uninstall.cmd /S`, and `uninstall.cmd /KEEP` followed by `/S`.
- [x] **Tests:** 63 main + 6 setup-stub tests on Linux/macOS; the Windows-only mutex test adds one on Windows, and the tray suite also runs the app tests.

### Completed (v0.7.0)

- [x] **Native Rust UI:** new egui/eframe window (`microphone-utilities ui`, Cargo feature `gui`, included in `tray`) with Updates (status, Check for updates, auto-check, install timing), Features (install/uninstall with descriptions and last-used age), and Uninstall recommendations (suggested items, threshold, never-recommend list, save/turn off). The tray menu opens this window in a subprocess instead of launching a browser; the browser Feature Manager stays available via `features manage`.
- [x] **Working self-uninstall:** new `microphone-utilities --uninstall` (used by `uninstall.cmd` and Apps & Features) runs from the app itself: stops the live processor via IPC, waits for the instance mutex, removes HKCU Run/VBS, HKCU Uninstall key, shortcuts, and staged updates, then launches a hidden PowerShell cleanup script from `%TEMP%` that waits for the uninstaller PID and deletes the install folder with retries. `uninstall.cmd` changes to `%TEMP%` before launching the app so the install directory is never the current working directory, and keeps a batch fallback if the app executable is missing.
- [x] **Windows setup wizard:** interactive `setup.exe` now shows a WinForms wizard where you choose the install folder via **Browse...** (`FolderBrowserDialog` with `ShowNewFolderButton`), or create a new folder in the same window with **New folder...**, alongside auto-start/Desktop/Start Menu checkboxes and Install/Cancel. Silent and CLI flags are unchanged; `/NOUI` (or `--no-ui`) keeps console prompts, and console fallback runs if PowerShell/WinForms is unavailable.
- [x] **Polish and release automation:** the saved `.mu-install` marker, versioned setup wizard title, completion/error message boxes in interactive setup, hidden auto-start helper commands, and a window icon for the native UI. Added `.github/workflows/release.yml` (Windows build, packaging, silent install + `--uninstall` and `uninstall.cmd` smoke tests, then GitHub release with `RELEASE_NOTES.md`) and corrected the roadmap/test-count notes.
- [x] **Tests:** 62 main + 5 `mu-setup` tests on Linux/macOS, plus the Windows-only mutex test on Windows; adds uninstall marker/cleanup-script tests and setup wizard script/output parsing tests.

### v0.6.0 updates & performance

- [x] **Automatic updates + Check for updates button:** GitHub Releases checks on startup and every 24 hours while the live processor runs; Feature Manager **Updates** panel with a **Check for updates** button, automatic-checks toggle, and timing selector; tray **Check for updates** item; `update check|install|status|mode` CLI commands and `--auto-update`/`--no-auto-update`/`--update-mode` flags; `auto-update` feature gate.
- [x] **Selectable install timing:** `update_mode` in `settings.toml` supports `immediate`, `background`, `on-exit`, and `next-launch`; updates are downloaded with `curl.exe`, verified against the release `SHA256SUMS.txt` hash, extracted, and staged under `updates/` beside the profile; a hidden PowerShell helper swaps the executable after exit and restarts when requested; staged updates apply on startup; removal of the `auto-update` feature discards staged files.
- [x] **Debug and performance improvements:** settings hot-reload now checks file size/mtime before reading `settings.toml` (no more four disk reads per second while idle); per-frame manual gain conversion in the DSP is computed once instead of twice; the update swap helper is scheduled at most once per process even when both the control loop and exit path request it; update downloads and network checks run on a background thread and control-loop polling of the staging file is throttled to every 2 seconds.
- [x] **Tests:** 64 total (61 main + 3 setup stub): adds release JSON parsing/asset selection, semver comparison, checksum parsing, update-mode/config sanitization, restart argument quoting, and staged-update/status JSON tests; Feature Manager UI tests cover the `/api/update` endpoint and the Check for updates button.

### Completed (v0.5.0)

- [x] **Cross-platform CI baseline:** GitHub Actions runs the default test suite on Windows, Linux, and macOS; Windows additionally tests the optional tray feature. Linux CI installs the ALSA development headers required by `cpal`.
- [x] **Versioned release baseline:** crate/package metadata and user-facing release instructions are aligned on v0.5.0; this is a halfway version milestone, not a claim of feature completeness or beta readiness.

### Completed (v0.4)

- [x] **Live stream recovery & live reconfiguration:** audio supervisor (`run_live`/`run_live_once`) reopens capture/output streams with interruptible exponential backoff (250 ms..5 s) on stream errors/device unplug; live settings changes to `fft_len`/`hop` or `input`/`output` queue a pending config and reopen the streams through `Processor::reconfigure` (FFT plans/windows/COLA/buffers rebuilt, noise/profile preserved) instead of waiting for restart; stream error callbacks request a restart rather than killing the process.
- [x] **Per-input-device noise profiles + speech-preservation fixtures:** `noise_profiles.toml` persists learned adaptive noise-floor snapshots per configured input selector (`<default>` when unset), restored at startup, saved every ~60 s/on exit, saved old/loaded-or-reset on device switch, and cleared by `noise-reset`; regression tests cover store round-trip/sanitization, noise-state export/import, trained-voice preservation over a saved noise profile, and a strength/attack sweep speech-preservation fixture.
- [x] **Transient suppression:** spectral-flux click/tap detection with instant attack and smooth release, configurable via `transient_suppression` / `--transient-suppression` / `--no-transient-suppression` (default on); transient frames are excluded from noise learning.
- [x] **True-peak lookahead limiter:** 4× Catmull-Rom inter-sample peak detection and smoothed per-hop gain reduction after the soft-knee ceiling, configurable via `true_peak_limiter` / `--true-peak-limiter` / `--no-true-peak-limiter` (default on); `SpatialWidener` output is also ceiling-limited.
- [x] **Reliability & audit fixes:** partial multi-channel capture frames carry across callbacks; `Resampler` zero-rate guard; `AudioRing` monotonic timestamps/underrun fixes; `SpatialWidener` raw dual-mono/no-ITD at width 0; `write_atomic` unique sibling temp+fsync+rename retries with no direct-write fallback; settings device whitespace trimming; `load_or_init` state lock; empty `set_installed`/blank lists rejected; recommendation days clamped; feature UI URL quoting via `raw_arg`; IPC stale-token cleanup/per-connection workers/timeouts/usage only after non-empty authenticated command; autostart option-aware arg stripping and VBS target-aware self-heal; setup uninstaller `%`-escaping/cleanup retries; packager semver validation/footer rejection/stream disposal; profile pitch-metadata repair and unrealistic WAV sample-rate rejection; batch `process` marks usage only on success.
- [x] **Tests:** 58 total (55 main + 3 setup stub).

### Completed (v0.3)

- [x] **Adaptive noise-floor tuning & reset/snapshot controls:** `adaptive_noise_strength` (0..1, default 0.9) and `adaptive_noise_attack` (0.001..0.25, default 0.02) in `settings.toml` plus `--noise-gate-strength` / `--noise-gate-attack`; IPC `noise-status`/`noise-snapshot` reports learned bands, mean gate, and noise EMA; `noise-reset` clears learned bands and reopens band gates without resetting stream state.
- [x] **Profile schema v2 migration & checksum:** explicit `feature_bins = 64` layout marker and embedded CRC32 (`crc32:…`) over the numeric payload; v0/v1 profiles migrate on load; missing/mismatched v2 checksums are rejected; `profile migrate [FILE]` rewrites with `.bak` backup; `profile-info` shows schema/checksum.
- [x] **Batch offline processing:** `process IN_DIR OUT_DIR` processes all top-level `.wav` files sorted, reports per-file progress and failures, continues past individual errors, and uses non-overwriting names (`stem.processed.wav`, `stem.processed.2.wav`, ...); single-file output into a directory uses the same unique naming.
- [x] **Autostart self-heal:** `run_processor` repairs a missing/stale hidden VBS wrapper or Run registry pointer for the moved executable when the `autostart` feature is installed and a Run entry already exists; never creates auto-start for users who did not opt in.
- [x] **Windows setup EXE & release packaging:** self-extracting per-user installer (`mu-setup` stub + embedded payload with CRC32 footer), silent/interactive options, Start Menu/Desktop shortcuts in tray mode, optional auto-start, Apps & Features uninstaller, plus `scripts/package-release.ps1` producing tray/lean zips, setup EXE, and SHA-256 checksums.
- [x] **Tests:** 46 total (43 main + 3 setup stub): adds adaptive noise strength/reset controls, batch output path non-overwrite, profile v2 checksum/tampering, hidden launcher self-heal detection, and setup payload/flag/uninstall-script tests.

### Completed (v0.2)

- [x] **Per-band adaptive noise floor:** 24 log-spaced band EMAs track steady hum/fan noise and smoothly gate noise-only bands through `isolation`; toggle with `adaptive_noise_floor` / `--adaptive-noise` / `--no-adaptive-noise`; reset with processor state.
- [x] **Configurable frame/hop + latency presets:** `fft_len`/`hop` in `settings.toml` (validated power-of-two frame 256..4096, exact divisor, 2x..8x overlap), `--latency-ms low|normal|ultra` (512/128, 1024/256, 256/64), exact COLA for every geometry, shared across live/enroll/label/process.
- [x] **Profile backup/export/import/reset:** `profile export|import|reset`, automatic `profile.toml.bak`, guarded `version = 1` schema (legacy missing/0 migrates; newer rejected).
- [x] **Hidden auto-start launcher:** generated `autostart-hidden.vbs` in the config directory launched via `wscript.exe //B //Nologo` removes the logon console flash; uninstall removes both the HKCU Run value and wrapper script; feature-uninstall side effects uninstall silently.
- [x] **Real-time bug fixes:** `detect_pitch_with_scratch` removes per-frame heap allocation on the audio path; `SpatialWidener` circular fractional-delay line fixes ITD=0 latency and supports live ITD updates; ring buffer sized from actual output rate; offline `process_wav` zero-pads the final partial frame, flushes resampler tails, and preserves exact input length; settings hot-reload defers FFT/hop and device changes to restart instead of mismatching live state.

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
- [x] Unit test suite (32 tests covering pitch, features, profile scoring/corruption handling, unity gain, limiter, raw RMS, AGC disable reset, isolation gate, windowed-sinc resampler/chunk invariance, drift servo, spatial mono compatibility, 8-bit/16-bit/float WAV, config sanitize, IPC parse/token, Windows arg quoting, single-instance mutex, feature catalog/install/uninstall/gates/recommendations, usage-tracker merge, and Feature Manager HTTP actions). v0.2 adds 7 more (39 total): FFT/hop geometry validation, pitch scratch equivalence, per-geometry COLA unity gain, per-band noise-floor attenuation, spatial zero-ITD delay/live ITD update, offline WAV length/tail preservation, and hidden VBScript escaping. v0.3/v0.4 bring the suite to 58 tests (55 main + 3 setup stub); v0.6 adds 6 update tests (64 total: 61 main + 3 setup stub); v0.7 adds 2 uninstall and 2 setup-wizard tests (67 tests on Linux/macOS: 62 main + 5 setup stub; 68 on Windows with the mutex test).

### Agent notes

Architecture, threading/locking contract, IPC details, auto-start/daemon notes, DSP invariants, sample conversions, local build environment tips, verification commands, and the smoke-test recipe live in [AGENTS.md](AGENTS.md).
