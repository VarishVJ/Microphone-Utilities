# Microphone Utilities v1.0.1

**v1.0.1 is a polish, reliability, and visual-polish update for the feature-complete v1.0.0 release.** It fixes bugs found in live control, audio bypass, loopback learning/capture, profile activation, IPC fallback, and diagnostics; completes localization for the main app pages and tray; and adds small visual improvements on Home and Calibration.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v1.0.1-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** -> **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** -> **Install** -> **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from v1.0.0 or older is automatic: the new MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`.

### Legacy setup EXE

`microphone-utilities-v1.0.1-windows-x64-setup.exe` is also available. Double-click it for the windowed setup wizard (install folder, shortcuts, and Start with Windows mode).

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v1.0.1-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v1.0.1-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.0.1-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`).

## What changed in v1.0.1

### Visual polish and UI

- **Home sparkline**: a small live voice-probability history graph draws under the meters while the processor runs.
- **Calibration pitch bar**: a 60-500 Hz scale bar highlights the trained profile pitch range and marks the current detected pitch.
- **Autoscroll hint**: while middle-click autoscroll is active, a small pill near the anchor shows the hint (localized) and the hit test now uses the real scroll area.
- **Autosaved audio-intelligence sliders**: Neural strength and Echo canceller length save automatically when released, and apply live through the existing hot-reload path. Echo canceller length now has a slider (64-2048 taps).
- **Broader localization**: Home, Calibration, Settings, Features, Updates, Recommendations, titlebar tooltips, sidebar status/profile text, and autoscroll hint now follow the selected language (English, Español, Deutsch). Added a localized string formatter for placeholders.
- **Tray localization**: the tray helper menu, status line, tooltips, profile list and active marker follow the selected language and reload when the language changes in the app. Fixed the initial status label showing `Processor: Processor: stopped`.
- **Faster enrollment updates**: the UI refreshes more often while a voice enrollment is recording so the countdown and progress bar stay smooth.
- **Cleaner sidebar**: shows the active profile name instead of `(named: ...)` duplicate text.

### Bug fixes and reliability

- **Bypass with AEC**: with echo cancellation enabled, Bypass now passes the raw microphone signal through unchanged while keeping the adaptive filter state warm (previously AEC still altered the signal in bypass).
- **Loopback learning no longer loses live labels**: system-audio "not me" frames are extracted outside the lock and applied under the processor lock, so a concurrent live label or profile switch is not overwritten by a stale profile clone.
- **WASAPI loopback reconnect**: the loopback capture thread retries every 3 seconds when the endpoint is unavailable, and reopens the stream when packet/buffer calls fail (device unplugged, disabled, or format changed) instead of reading silence forever. COM is initialized once on the capture thread.
- **Active profile tracking**: saving a named profile now marks it active (`profile save NAME` and live `profile-save NAME` update settings and the running processor). `profile save` and `profile use` route through IPC while the processor is running with live control installed, so the in-memory profile is saved/switched instead of being overwritten on exit. CLI file writes are now guarded by the profile-writer instance lock.
- **Live controls stay in sync**: after ME / NOT ME labels, profile save/use, auto-level, presence, and noise reset commands, the app refreshes profile and settings state. Removed manual optimistic toggles on Home that could disagree with the processor.
- **IPC named-pipe fallback**: when no named pipe exists, the client stops waiting immediately and falls back to the localhost port instead of blocking for 1.5 seconds. The `profiles` list filters names to valid profile names.
- **Diagnostics ring length**: the debug recorder buffer now covers the full 10-second maximum snippet, and pruning only removes `mu-debug-*.wav` snippets.
- **Defaults match the docs**: `ml_strength = 0.85` and `aec_taps = 512` (previous defaults were 0.65 and 256, which disagreed with CLI help, README, and the docs).
- **Small fixes**: removed a misleading benchmark comment, corrected the training script docstring (30 features), and marked non-Windows service constants to avoid dead-code warnings.

## Honest limitations (read before relying on the AI features)

- Neural isolation/VAD are compact quantized MLPs trained on synthetic features, **not** production speech models. They are optional and off by default; treat them as experimental.
- AEC needs the Windows WASAPI loopback reference; on non-Windows it runs with a silent reference. Real echo paths and loopback capture were not executed on physical Windows hardware in the release environment.
- Native Windows GUI rendering, tray menu clicks, WASAPI loopback reconnect, Windows accent live refresh, named-pipe IPC, and the installers' interactive visuals are compile-checked and/or unit-tested here but should be confirmed on a Windows desktop.
- Localization covers navigation, main pages, tray, and key status text; some long descriptions and status messages stay in English.
- Full details: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Checksums

Each release asset has a matching `.sha256` file, and the main packaged assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v1.0.1-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.0.1-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v1.0.1-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v1.0.1-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v1.0.1-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v1.0.1-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt`, `*.sha256` | SHA-256 hashes for the release assets. |
| `VarishVJ.MicrophoneUtilities*.yaml` | winget manifests (version, installer, en-US locale) with the MSI SHA-256. |
| `microphone-utilities.json` | Scoop manifest pointing at the tray ZIP with its SHA-256. |

## Notes

- The MSI and setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's Settings tab after installation.
- `microphone-utilities.exe --help` lists all commands and flags (`bench`, `service`, `profile save|use|list|remove`, `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`).

## History

v1.0.1 builds on v1.0.0 (feature-complete release: neural AI opt-in, AEC, loopback reference, Calibration page, named profiles, Windows accent, autoscroll, debug capture, benchmark, named-pipe IPC, winget/Scoop, service, localization), v0.9.5 (five themes, accent presets, eyedropper, readable selection tint, Segoe UI Bold headings), v0.9.4 (thin scrollbar, still preview, auto-save recommendations, rounded corners), v0.9.3 (modern GUI polish), v0.9.1 (WiX v7 MSI installer), v0.9.0 (custom titlebar, tray helper, startup modes), and earlier releases.
