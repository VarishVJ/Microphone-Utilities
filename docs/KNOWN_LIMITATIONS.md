# Known limitations (v1.2.3)

Microphone Utilities ships as feature-complete; "complete" does not mean every
part is equally validated on every platform. This page states the exact
support boundaries so expectations stay honest.

## Voice isolation (v1.2.0 engine; numbers refreshed for v1.2.3)

- **Speech-like babble is still hard.** The v1.2.0 engine separates the enrolled
  voice from another single voice and from steady noise, but a loud TV with
  several overlapping voices sits in the same spectral range. On the
  `speech-b-tv` fixture enrolled mode beats the untrained path on every
  measure (ΔSI-SDR +1.41 vs +0.79 dB, ΔSNR +2.55 vs +1.67 dB, STOI-style 0.679
  vs 0.660), but its STOI-style score is still slightly below the noisy input
  (0.706), because some of the user's own frames are attenuated when TV sound
  wins the pitch estimate. A TV noise-only clip also lands closer to own-voice
  level (-3.3 dB for profile A) because its spectrum is speech-like. Label your
  TV as **NOT ME** and use the Calibration page to improve rejection.
- **One microphone cannot separate overlapping speech perfectly.** If two people
  talk at the same time through the same mic, both occupy the same signal. The
  profile gate, pitch gate, and band mask reduce another single voice by about
  8-12 dB and steady room noise by about 8-17 dB on the fixtures; they are not a
  source-separation neural network.
- **Enrolled vs untrained on steady noise:** on `speech-a-room` and `speech-a-white` the enrolled gate trails the near-passthrough untrained path
  by about 0.8 dB SNR and 1.3-1.4 dB SI-SDR while still improving over the noisy
  input. Own voice stays within 1 dB of the passthrough level.
- **Profiles migrated from v1.1.2 and older have default per-band variances.**
  They load and score, but separation is better after re-enrolling or adding a
  few ME / NOT ME labels. Export a backup first with `profile export`.
- **The benchmark fixtures are synthetic** (formant speech, room noise, white
  noise, TV-like babble), not recordings from real rooms. `bench` and
  `profile score` run on any WAV file you supply; test with your own voice and
  room before judging quality.
- **Pitch range assumptions:** the pitch gate trusts the enrolled pitch range
  (±3 sigma, clamped to 60-500 Hz). A speaker who sings, whispers, or speaks
  far outside their enrolled range may be attenuated. Re-enroll with varied
  speech or label those frames as ME.
- **AGC and isolation interact:** the benchmark disables AGC to compare raw
  gains. Live defaults enable AGC, which restores output level after the gate
  and can make residual noise more audible in pauses at low isolation settings.
- **Diagnostics run locally only.** `doctor` checks the default input device;
  it cannot verify that audio actually flows through a virtual cable.
- **Windows runtime still needs manual verification.** The v1.2.3 build was
  compiled and tested on Linux (161 main + 11 setup tests passed, benchmark,
  setup-stub tests, neural fixture checks, CLI smoke checks) and compile-checked
  for Windows (`cargo check --locked --target x86_64-pc-windows-gnu --features
  tray --bins --tests`); the native Windows GUI, installer/setup windows, tray,
  first-run auto-start, updater swap helper, and WASAPI audio were not run
  interactively in this environment.
- **v1.2.3 stop, updater, and scoring behavior:** stopping from the GUI, tray,
  uninstaller, or updater no longer needs `ipc-control`; it uses the same
  `processor.stop` request file the processor control loop polls each tick.
  The portable updater now stores the extracted EXE's SHA-256 (not the ZIP's)
  for the pre-swap re-check and verifies the archive's inner `SHA256SUMS.txt`
  when present. Scoring with NOT ME frames uses a sharper relative term: on the
  synthetic fixtures a profile trained on Voice A with NOT ME data scores own
  voice median 0.807 and TV median 0.040 (quality 81/100), but real-room
  results still need your own recordings. The `models test` command now uses
  real DSP features from deterministic synthetic speech and room noise instead
  of a synthetic band-power frame.

## AI / neural features

- **Neural speaker isolation** (`--ml`, `--ml-model <path>`) and **neural VAD**
  (`--neural-vad`, `--vad-model <path>`) use compact int8-quantized MLPs in the
  self-contained `MUML1` format (30 → 32 → 25 and 30 → 24 → 1). Since v1.2.2
  they are trained on real DSP features from the synthetic fixtures (clean
  speech, room/TV/white/pink noise, calibrated SNR mixes) by
  `scripts/train_ai_models.py`, not on synthetic band-power profiles. They are
  **not** ONNX Runtime / Silero VAD / ECAPA-TDNN models; the `ort` crate was
  unavailable in the offline build environment.
- The models are **opt-in** and default off (`ml_enabled = false`,
  `neural_vad = false`). Any model load or checksum error logs a message and
  falls back to the DSP path without stopping audio.
- **Safe blending:** the neural voice probability only attenuates non-voice
  frames (it cannot promote another speaker or TV over the enrolled-profile
  decision), and neural VAD scales the DSP VAD by 0.35..1.0 instead of
  replacing it. On the synthetic fixtures room noise now scores about 0.1 and
  speech scores high (including `speech-b-tv-noisy`, which scored 0.00 with the
  old models); the neural stage keeps the enrolled user's own voice within
  about 0.7 dB on the clean fixture. These are synthetic fixtures, not real
  recordings; treat the neural stages as experimental enhancements and the
  enrolled-profile DSP path as the core isolator.
- `--ml-model` / `--vad-model` custom files must use the `MUML1` format and the
  30-input feature layout.

## Echo cancellation and loopback

- **AEC** (`--aec`) is an NLMS adaptive filter (default 512 taps, ~10.7 ms at
  48 kHz) and is off by default.
- The far-end reference requires **Windows WASAPI loopback** capture of the
  default playback device. On Linux/macOS the loopback thread is not available;
  AEC still loads but has a silent reference (no cancellation).
- **Loopback negative-reference learning** (`--loopback-reference`) captures
  system audio and periodically adds frames as `not-me` to the active profile
  while the processor runs (Windows only). On non-Windows platforms it prints a
  message and continues without it.
- Real speaker echo paths and WASAPI loopback behavior were compile-checked for
  Windows but **not executed** on physical Windows hardware in the release
  environment; verify on your machine.

## IPC transport

- On Windows, IPC uses a **per-user named pipe** named
  `\\.\pipe\MicrophoneUtilities-<user SID>` with a protected DACL granting
  access only to the current user, plus the per-run authentication token.
  If named-pipe setup fails, the app falls back to the authenticated localhost
  port 47891.
- On non-Windows platforms IPC uses the authenticated localhost TCP transport.
- The Windows named-pipe code path is compile-checked on the Windows target and
  exercised by unit tests for naming/DACL construction; live pipe connections
  were not run in this Linux environment.

## Windows service and packaging

- `microphone-utilities service install|uninstall|status` drives `sc.exe` and
  requires an **Administrator** terminal. `--service-run` is the Service Control
  Manager entry point; the processor loop polls the service stop flag, so
  `sc.exe stop` shuts it down cleanly.
- The service is installed under the default **LocalSystem** account in
  **Session 0**. Windows audio endpoints belong to the interactive user session,
  so a Session 0 service may not see your desktop microphone. For normal desktop
  use, choose the per-user logon auto-start (core only, or core with tray) in the
  installer or Settings. If you need the service, change its logon account in
  `services.msc` to your user and verify the input/output devices.
- Service installation and runtime were compile-checked for Windows but not
  executed in the Linux release environment.
- Releases publish the self-extracting setup EXE, the MSI, the portable ZIP,
  one `.sha256` per asset, and `SHA256SUMS.txt`. Winget/Scoop manifest assets
  and separate tray/lean zips remain removed. The Feature Manager and CLI still
  keep the old feature-segment names.
- The MSI smoke test (`scripts/test-installer.ps1`) and the setup EXE silent
  install/uninstall smoke test run on Windows in the release workflow. The
  interactive installer/setup wizards and native GUI rendering were not viewed
  on a Windows desktop in this environment.
- **Core start and stop paths (v1.2.2/v1.2.3):** choosing "Tray only" or
  "Background processor only" starts the background processor right away, and
  Start/Stop/Restart run without the optional `ipc-control` feature (v1.2.3
  uses a `processor.stop` request file beside the profile, polled by the control
  loop). Startup waits up to 12 s. These paths were compile-checked for Windows
  and tested on Linux (daemon detach works on Unix, unit tests cover the stop /
  autostart helpers); they were not clicked through on a Windows desktop.
- Installs from older setup EXE releases are not migrated automatically: run
  the MSI installer once (it removes legacy setup uninstall files and
  registration from the same folder).

## App icon color, text rendering, and updates

- The app icon color (`icon_accent`) updates the in-app logo, the window icon,
  the taskbar button and Alt+Tab icon (both `ICON_SMALL` and `ICON_BIG` are set
  with `WM_SETICON`), the system tray icon, and the generated `.ico` file plus
  Start Menu and Desktop shortcut icon locations. Task Manager's process icon
  comes from the executable's embedded icon resource, which changes only when
  the executable files are replaced (for example by an MSI update or a
  reinstall). Windows may also cache shortcut icons until Explorer refreshes.
  The Alt+Tab/taskbar fix was compile-checked, not viewed on Windows.
- Text sharpness relies on egui 0.34's Skrifa + vello_cpu hinted glyph
  rasterization (grayscale antialiasing, not ClearType subpixel rendering). If
  text still looks soft on a specific PC, check Windows "Fix scaling for apps"
  compatibility overrides and GPU driver FXAA; the app itself is per-monitor
  DPI aware and renders at the display's physical pixel scale.
- The middle-click autoscroll smoothness fix (no scroll animation plus a
  per-frame repaint and real frame-time delta) was compile-checked; actual
  feel on a Windows display was not measured here.
- egui 0.31 renders text with grayscale, unhinted glyph anti-aliasing and a
  linear-filtered font atlas. Glyphs are rounded to whole pixels and
  pixel-snapped at every DPI, and the app uses Segoe UI Regular for UI text and
  Segoe UI Bold for titles, but text cannot match ClearType-sharp native
  Windows rendering without a newer text rasterizer.
- Installed copies (`.mu-install` marker) update with the release MSI through
  `msiexec /passive`, which shows the Windows Installer progress popup and
  updates the Installed apps version. The live processor must be stopped first
  (the GUI does this when `ipc-control` is installed; otherwise it shows an
  error banner). Portable ZIP copies keep the executable swap and do not have
  an Installed apps entry to update.
- The MSI-based update path, its passive popup, the pre-swap hash check, and
  the Installed apps version refresh were compile-checked and unit-tested here
  but not run on a Windows desktop in this environment. The portable ZIP swap
  helper was not executed on Windows either; only its safety rules were checked
  by source review and unit tests.

## Credits, setup window, and MSI changes (v1.1.2)

- The setup EXE wizard, its Setup complete window, inline folder validation,
  and hover styling are compile-checked, unit-tested as generated script text,
  and run by the Windows release smoke test (silent modes), but the visual
  wizard and finish window were not viewed on a Windows desktop in this
  environment. The setup EXE was restored in v1.2.2 and still uses the Windows
  folder tree dialog for Browse, not the modern Explorer picker that the MSI
  uses.
- The MSI Installed apps icon (`ARPPRODUCTICON`), `ARPCOMMENTS`, and Desktop
  shortcut preference registry search are built and checked by
  `scripts/test-installer.ps1` on Windows CI; they were not executed locally
  in this Linux release environment.
- `docs/THIRD_PARTY.md` is generated from `Cargo.lock`/`cargo metadata` and
  lists every locked crate, including optional and non-Windows crates that are
  not compiled into the Windows release binary. Regenerate it with
  `python scripts/generate_credits.py` after dependency changes.
- The setup wizard and MSI installer dialogs are English only; translations
  cover the app navigation, tray, and key status strings.

## Cross-platform support

- Automated unit tests pass on Linux x64 (161 main + 11 setup stub in the
  release environment; 4 diagnostic tests are ignored).
- Windows builds are compile-checked with `--features tray --bins --tests` and
  built/tested by the Windows CI workflow.
- Real CoreAudio (macOS) and PulseAudio/PipeWire (Linux) audio I/O, device
  hot-swap on physical hardware, and macOS builds were **not** exercised here.
  On non-Windows platforms the setup EXE, MSI, tray, Windows service, Windows
  accent registry lookup, and WASAPI loopback are unavailable by design; the CLI
  and offline processing build and run.

## Localization and accessibility

- English, Spanish, and German are included for navigation, tray labels, key
  status/calibration strings, and the new v1.2.2/v1.2.3 GUI text (`src/i18n.rs`). Most
  remaining settings descriptions and CLI messages are English; unknown keys
  fall back to English.
- Keyboard shortcuts: Ctrl+1..6 switch pages, F5 refreshes, F1 opens the
  keyboard-shortcuts overlay, Esc closes overlays or cancels color picking /
  autoscroll, and keys 1/2/3 pick an option in the first-run setup dialog.
  Middle-click the page to start autoscroll; click again to stop. Tooltips are
  present on key controls.
- Middle-click autoscroll, the isolation timeline, quick presets, F1 overlay,
  and the new calibration/profile-quality controls were compiled and
  unit-tested for logic; they were not clicked through in a native Windows
  window in this environment.

## Audio quality measurement

- `bench` reports SI-SDR, SNR, segmented SNR, and an in-project STOI-style
  metric, plus frame-time percentiles, noise-only attenuation rows, and CSV
  output (`--csv`). It does not bundle PESQ (ITU-T P.862 licensing).
- Fixtures are synthetic CC0 files, not real recordings. See
  [AUDIO_QUALITY.md](AUDIO_QUALITY.md) for measured numbers and caveats.

## Diagnostics capture

- `--record-debug` is off by default, requires the `debug-capture` feature, and
  only writes short snippets when voice probability is low. Files are bounded by
  count (`--debug-max-files`, default 20), duration (`--debug-seconds`, default
  3 s, range 0.5–10 s), and a cooldown; writes go through temp files + rename.
  Nothing is uploaded; the debug folder is beside the profile directory.
- Disk-full and interrupted-write behavior is covered by unit tests; real
  full-disk runs were not performed.

## Core audio limitation (unchanged)

A single microphone physically capturing overlapping speech cannot be separated
perfectly. The enrolled profile strongly suppresses voices that do not match
your pitch/spectral signature and steady noise, but it is not a generative
source separator.
