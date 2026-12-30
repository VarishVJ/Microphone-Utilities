# Microphone Utilities v1.0.0

**v1.0.0 is the feature-complete release.** It finishes every item on the project TODO list: optional neural speaker isolation and neural VAD, acoustic echo cancellation with a Windows WASAPI loopback reference, a native Calibration page, named voice profiles with live switching, a privacy-bounded debug recorder, winget/Scoop manifests, a Windows Service option, localized navigation/tray strings, a benchmark harness with redistributable fixtures, and a per-user Windows named-pipe IPC transport. It also adds the new **Windows accent color** option and **middle-click autoscroll**, live meters, and AI status chips.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v1.0.0-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** -> **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** -> **Install** -> **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from v0.9.5 or older is automatic: the new MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`. The feature state migrates from schema v1 to v2 and installs the new feature segments automatically.

### Legacy setup EXE

`microphone-utilities-v1.0.0-windows-x64-setup.exe` is also available. Double-click it for the windowed setup wizard (install folder, shortcuts, and Start with Windows mode).

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v1.0.0-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v1.0.0-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.0.0-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`).

## What changed in v1.0.0

### AI and audio quality (all opt-in, DSP remains the core)

- **Neural speaker isolation (`--ml`)** and **neural VAD (`--neural-vad`)**: embedded compact int8-quantized MLP models (`assets/models/speaker_mask.muml` 30→18→25 and `vad.muml` 30→12→1) in a self-contained `MUML1` format with CRC-32 integrity checks. The DSP path stays active and any model error falls back automatically. They are trained on synthetic features (`scripts/train_ai_models.py`), not ONNX/Silero/ECAPA models — see the honest limits below.
- **Acoustic echo cancellation (`--aec`)**: allocation-free NLMS adaptive filter with double-talk freeze and ERLE telemetry, fed by the Windows loopback reference.
- **WASAPI loopback negative reference (`--loopback-reference`)**: captures system audio on Windows, feeds AEC, and periodically learns it as `not-me` so speaker playback is rejected.
- **Feature migration**: v1 feature state upgrades to schema v2 and installs `neural-isolation`, `neural-vad`, `echo-cancellation`, `loopback-reference`, and `debug-capture`. New feature ids appear on the Features page.
- **Benchmark harness**: `microphone-utilities bench --dir fixtures [--json]` reports SI-SDR, SNR, segmented SNR, in-project STOI-style intelligibility, frame timing, and CPU share. CC0 synthetic fixtures are in `fixtures/`. Results and caveats: [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md). PESQ is not bundled (ITU licensing).

### Look, feel, and controls

- **Windows accent color**: Settings > Accent color now has a **Windows accent** swatch and button. It reads your Windows accent from the registry, updates automatically when Windows changes it, and keeps text contrast readable. It works in Light, Dark, System, and Custom themes.
- **Middle-click autoscroll**: middle-click the content area to start autoscrolling. Move the pointer away from the click point to scroll faster (up or down); any other click or Esc stops it. A ring and direction chevrons show the anchor.
- **Calibration page**: live voice-probability and input-level meters, pitch vs your profile's pitch range, one-click **ME** / **NOT ME** labels, and named profile save/use controls.
- **Named voice profiles**: save the active profile under a name, switch profiles live (CLI, tray Profiles submenu, IPC, and the app), or remove them. Stored as `profiles/<name>.toml` beside `profile.toml`.
- **Audio intelligence card** in Settings with switches for neural isolation, neural VAD, echo cancellation, and loopback reference, plus neural strength.
- **Language**: English, Español, and Deutsch for navigation, tray labels, and key status strings. Other text stays English.
- **Shortcuts**: Ctrl+1..6 switch pages, F5 refreshes, Esc cancels color picking or autoscroll.
- **Live polish**: meter bars and AI/AEC/pitch/profile chips on Home, plus a localized tray helper with a Profiles submenu.

### Diagnostics, IPC, service, and packaging

- **Debug capture**: `--record-debug` (with `--debug-max-files`, `--debug-seconds`) writes raw/processed WAV snippets only when voice probability is low. Bounded file count, snippet length, and cooldown; atomic writes; temp cleanup; auto-disable on write failure; nothing is uploaded. Requires the `debug-capture` feature.
- **Named-pipe IPC (Windows)**: per-user pipe `\\.\pipe\MicrophoneUtilities-<SID>` with a protected DACL for the current user plus the per-run token, avoiding the fixed localhost port. Localhost TCP remains as a fallback. `status` now also reports pitch, neural/VAD/AEC state, ERLE, and active profile; new `profile NAME`, `profile-save NAME`, and `profiles` commands.
- **Windows Service**: `microphone-utilities service install|uninstall|status` (Administrator required) using `sc.exe`; `--service-run` is the Service Control Manager entry point.
- **Winget / Scoop manifests**: generated with the real version and SHA-256 hashes at release time (`scripts/write-package-manifests.ps1`) and uploaded with the release.
- **Docs**: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md), [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md), [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md), and a bug-report issue template.

### Fixes and performance

- Corrected the NLMS weight update (removed an extra reference factor that made echo cancellation diverge).
- Fixed STOI-style correlation normalization and refreshed the synthetic-model serialization (CRC-32 and int8 weight packing).
- Settings hot-reload now reloads neural models through `Processor::reconfigure` and restarts the audio stream for AEC/tap changes; loopback starts lazily only when AEC or loopback is enabled.
- Debug capture copies into preallocated rings only while enabled, keeping the audio callback allocation-free.

## Honest limitations (read before relying on the AI features)

- Neural isolation/VAD are compact quantized MLPs trained on synthetic features, **not** production speech models. They are optional and off by default; treat them as experimental.
- AEC needs the Windows WASAPI loopback reference; on non-Windows it runs with a silent reference. Real echo paths and loopback capture were not executed on physical Windows hardware in the release environment.
- Named-pipe IPC, the Windows Service, native GUI rendering, middle-click autoscroll, Windows accent live refresh, and the installers' interactive visuals are compile-checked and/or unit-tested here but should be confirmed on a Windows desktop.
- Localization covers navigation, tray labels, and key status strings; most descriptive text stays English.
- Full details: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Checksums

Each release asset has a matching `.sha256` file, and the main packaged assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v1.0.0-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.0.0-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v1.0.0-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v1.0.0-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v1.0.0-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v1.0.0-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt`, `*.sha256` | SHA-256 hashes for the release assets. |
| `VarishVJ.MicrophoneUtilities*.yaml` | winget manifests (version, installer, en-US locale) with the MSI SHA-256. |
| `microphone-utilities.json` | Scoop manifest pointing at the tray ZIP with its SHA-256. |

## Notes

- The MSI and setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's Settings tab after installation.
- `microphone-utilities.exe --help` lists all new commands and flags (`bench`, `service`, `profile save|use|list|remove`, `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`).

## History

v1.0.0 builds on v0.9.5 (five themes, accent presets, eyedropper, readable selection tint, Segoe UI Bold headings), v0.9.4 (thin scrollbar, still preview, auto-save recommendations, rounded corners), v0.9.3 (modern GUI polish), v0.9.1 (WiX v7 MSI installer), v0.9.0 (custom titlebar, tray helper, startup modes), and earlier releases.
