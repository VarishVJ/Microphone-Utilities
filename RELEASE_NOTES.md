# Microphone Utilities v1.0.3

**v1.0.3 is a full-project polish and bug-fix update.** It fixes setup, installer, uninstaller, updater, settings, tray, GUI, localization, web-preview, audio, loopback, and ML issues, and makes the docs, tests, version strings, and release assets consistent. All TODO action items are complete.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v1.0.3-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** -> **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** -> **Install** -> **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from an earlier version is automatic: the new MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`.

### Setup EXE

`microphone-utilities-v1.0.3-windows-x64-setup.exe` is also available. Double-click it for the windowed setup (install folder, shortcuts, and Start with Windows mode). It refuses a non-empty folder that is not an existing Microphone Utilities install, and refuses a folder installed by the MSI (uninstall the MSI copy first). Upgrading an existing setup install reuses its folder; silent setup also updates that folder when `/DIR` is not given.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v1.0.3-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, startup entry, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept. MSI uninstall also clears the app's HKCU startup entry and staged updates. For a setup install, run `microphone-utilities --uninstall` or `uninstall.cmd` in the install folder.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v1.0.3-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.0.3-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`).
- `msiexec` exit code `3010` (reboot required) is treated as success.

Setup EXE silent examples:

```powershell
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S /DIR="D:\Apps\Microphone Utilities" /STARTUP=core /DESKTOP /STARTMENU
.\microphone-utilities-v1.0.3-windows-x64-setup.exe /S /AUTOSTART_TRAY /DESKTOP /STARTMENU
```

Run setup with `--help` for all options (`/S`, `/DIR=<path>` or `/D=<path>`, `/NOUI`, `/STARTUP=off|core|tray`, `/AUTOSTART`, `/AUTOSTART_TRAY`, `/NOAUTOSTART`, `/DESKTOP`, `/NODESKTOP`, `/STARTMENU`, `/NOSTARTMENU`, `/NOADDREMOVE`). Silent setup defaults to startup Off, no Desktop shortcut, and a Start Menu shortcut.

## What changed in v1.0.3

### Setup, MSI, and uninstaller

- Setup detects an existing setup install from Apps & Features and upgrades that folder instead of installing a second copy in the default location. `/DIR` still overrides it.
- Setup and manual uninstall refuse a folder installed by the MSI (`.mu-install` marker `msi`) and explain how to remove it from Settings > Apps > Installed apps.
- Install and wizard folder validation is consistent: rejects files, non-empty unmarked folders, relative/empty/missing-base paths, invalid folder names, and trailing dots/spaces; supports quoted `/DIR` and `/D=`; centers prompts and keeps the wizard usable at higher DPI.
- Reinstall cleans old owned shortcuts that were unticked, removes the old auto-start entry when startup is set to Off, and removes a stale Apps & Features entry when `/NOADDREMOVE` is set. Uninstall removes only shortcuts that point at its own install folder.
- Tray start-with-Windows now installs the `tray-ui` feature with `autostart`, so the tray icon actually appears. An auto-start failure warns after installation instead of failing silently.
- The `.mu-install` marker has a unique nonce and is written first, so an old asynchronous cleanup cannot delete a fresh reinstall.
- `uninstall.cmd` works with install paths containing `!` (no delayed expansion) and exits on the same compound line, avoiding cmd.exe read errors after it deletes itself. `/S`, `/KEEP`, `/REMOVE`, `--silent`, and related switches are classified from the parent command line without expanding arguments in batch.
- Publisher, Manufacturer, and URLInfoAbout are aligned to `VarishVJ` and the GitHub repository. The setup EXE and app now carry complete Windows version metadata: CompanyName, LegalCopyright, FileVersion, and ProductVersion (from `Cargo.toml`).
- The MSI wizard wording/help matches the setup wizard, accepts `msiexec` exit code 3010, and tests verify the `msi` marker and Publisher. Installer and release smoke tests cover more of the above.

### Core, updater, features, and IPC

- Settings saves use the shared cross-process settings lock (`Config::update_settings` / `SETTINGS_LOCK_NAME`) in the GUI, CLI, tray, live processor, feature side effects, and update preferences. The GUI fallbacks keep the same lock, so concurrent edits from two processes no longer overwrite each other.
- Fixed the `update mode <MODE>` command crashing because its clap argument id collided with the global `--mode` flag. `install --no-open` requires `--ui`. `--save-settings` and update timing changes save under the shared settings lock.
- Update exit scheduling honors the CLI `--update-mode` and live mode; update status transitions, feature checks, restart arguments with options, and Windows x64 asset selection are fixed; preference saves work without overwriting other settings.
- The update swap helper re-verifies the staged executable's SHA-256 right before replacing the app. A mismatch logs `staged executable checksum mismatch`, removes the bad staged file and pending metadata, and does not swap.
- Feature state rejects newer schemas, preserves unknown keys, and uses side-effect locking. The Feature Manager uses locked settings updates, constant-time token checks, and security headers.
- IPC preserves profile-name case, rejects newlines, and writes the token file atomically. Auto-start values flatten options and CR/LF. Diagnostics use `try_lock`. Benchmark JSON escapes non-finite values and strings. Service wording is corrected.

### GUI, tray, localization, and web preview

- More English/Spanish/German strings, with a parity test for placeholders. Singular/plural fixes in status text.
- Fixed the Home meter label, accent display and follow behavior, auto-update `last_checked` throttling, keyboard flush while Recommendations are dirty, F5 and color-picker guards, startup-mode re-click, folder-picker cancel ordering, and native maximized/titlebar restore.
- Neural and AEC controls are gated by installed features and are disabled/not persisted when unavailable. Profile save and profile use run asynchronously through IPC. Enrollment blocks close-to-tray and immediate update.
- Tray helper: fixed feature gating, update enablement, language handling, and profile handling.
- Web test preview now matches the app's feature gates, side effects, profiles, enrollment, and disabled controls.

### Audio, DSP, loopback, and ML

- DSP guards for non-finite input, spectral flatness, soft limiting, neural masks, window edges, and bypass transitions, with regression tests.
- Bypass preserves the noise floor and clears far-end samples. Capture buffering is bounded and sanitizes non-finite samples. Fixed a NaN ITD bug. AEC double-talk handling improved.
- ML models are validated before use; failures fall back safely to DSP.
- WASAPI loopback uses proper COM/format lifetime handling (RAII), the full subformat GUID, supports 24-bit and 32-bit formats, sanitizes RMS, and reads unaligned fields safely.
- Noise-profile storage evicts the oldest entry. The fixture generator now creates deterministic non-silent noise files (about -20 dBFS RMS), and `fixtures/README.md` documents them.

### Docs and tests

- Version 1.0.3 in Cargo, the lockfile, WiX project, README, docs, issue template, and web preview.
- `TODO.md` now lists only completed work; unscheduled ideas moved to `docs/IDEAS.md`.
- Known limitations, release checklist, and audio-quality measurements are refreshed.
- Linux tests: **107 main + 9 setup-stub tests pass**. Windows cross-target check with `--features tray --bins --tests` passes.

## Honest limitations (read before relying on the AI features)

- Neural isolation/VAD are compact quantized MLPs trained on synthetic features, **not** production speech models. They are optional and off by default; treat them as experimental.
- AEC needs the Windows WASAPI loopback reference; on non-Windows it runs with a silent reference. Real echo paths and loopback capture were not executed on physical Windows hardware in the release environment.
- Native Windows GUI rendering, tray menu clicks, WASAPI loopback reconnect, Windows accent live refresh, named-pipe IPC, PowerShell uninstall helpers, and the installers' interactive visuals are compile-checked and/or unit-tested here but should be confirmed on a Windows desktop.
- The MSI and setup EXE share the same default install folder. MSI install removes legacy setup files/registration; setup refuses a folder installed by the MSI. Uninstall the MSI copy before installing setup there.
- Localization covers navigation, main pages, tray, and key status text; some long descriptions and status messages stay in English.
- Full details: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Checksums

Each release asset has a matching `.sha256` file, and the main packaged assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v1.0.3-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.0.3-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v1.0.3-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v1.0.3-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v1.0.3-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v1.0.3-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt`, `*.sha256` | SHA-256 hashes for the release assets. |
| `VarishVJ.MicrophoneUtilities*.yaml` | winget manifests (version, installer, en-US locale) with the MSI SHA-256. |
| `microphone-utilities.json` | Scoop manifest pointing at the tray ZIP with its SHA-256. |

## Notes

- The MSI and setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's Settings tab after installation.
- `microphone-utilities.exe --help` lists all commands and flags (`bench`, `service`, `profile save|use|list|remove`, `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`).

## History

v1.0.3 builds on v1.0.2 (security, reliability, and review-fix update), v1.0.1 (localization, visual polish, bypass/loopback/profile/IPC fixes), v1.0.0 (feature-complete release: neural AI opt-in, AEC, loopback reference, Calibration page, named profiles, Windows accent, autoscroll, debug capture, benchmark, named-pipe IPC, winget/Scoop, service, localization), v0.9.5 (five themes, accent presets, eyedropper, readable selection tint, Segoe UI Bold headings), v0.9.4 (thin scrollbar, still preview, auto-save recommendations, rounded corners), v0.9.3 (modern GUI polish), v0.9.1 (WiX v7 MSI installer), v0.9.0 (custom titlebar, tray helper, startup modes), and earlier releases.
