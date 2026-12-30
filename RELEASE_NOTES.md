# Microphone Utilities v1.0.2

**v1.0.2 is a security, reliability, and bug-fix update.** It fixes issues raised by automated code reviews across earlier pull requests: release-workflow hardening, installer/uninstaller safety and argument handling, updater races and timeout handling, MSI wizard flow, GUI contrast/eyedropper/settings-merge bugs, and more.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v1.0.2-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** -> **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** -> **Install** -> **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from v1.0.0 or v1.0.1 is automatic: the new MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`.

### Legacy setup EXE

`microphone-utilities-v1.0.2-windows-x64-setup.exe` is also available. Double-click it for the windowed setup wizard (install folder, shortcuts, and Start with Windows mode). It refuses a non-empty folder that is not an existing Microphone Utilities install.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v1.0.2-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, startup entry, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept. MSI uninstall also clears the app's HKCU startup entry and staged updates.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v1.0.2-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.0.2-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`).

## What changed in v1.0.2

### Security

- **Release workflow**: the checkout no longer persists the GitHub token; the token is read-only by default with write access only for publishing; manual runs are limited to `main`; every release commit must be reachable from `main` and tags must match `Cargo.toml`; all release runs are serialized; existing releases are checked against the explicit 13 expected asset names; retries upload only missing assets.
- **Installer/uninstaller**:
  - Removed command injection through `uninstall.cmd` arguments. The generated `.cmd` now launches a companion PowerShell helper without expanding user arguments in the batch line; the helper classifies `/S`, `/KEEP`, and related switches from the parent command line.
  - Installer refuses to write into a non-empty folder unless it already has the `.mu-install` marker. Uninstall only deletes folders with the matching marker, aborts if the live processor does not exit, and never deletes portable copies.
  - Portable copies no longer remove shared shortcuts, auto-start entries, registration, or staged updates.
  - MSI installs are detected and uninstalled through `msiexec`; MSI uninstall runs the app with `--cleanup-autostart` to remove HKCU startup and staged updates.
  - MSI adds the `.mu-install` marker and removes legacy setup uninstall files/registration on install.
  - The MSI folder picker now runs on a dedicated STA thread even when invoked from an MTA custom-action thread.
  - The setup wizard no longer falls back to unattended console installs when no terminal is available; batch fallback in ask mode does not delete files without consent.
- **Settings**: saving `settings.toml` now preserves unknown top-level keys written by newer versions.

### Updater and feature management

- Child processes used for update checks/downloads now have a timeout and are killed if hung; the checking state always clears.
- Update checks, staging, and application take cross-process locks; staged executables use version-specific names and are published atomically; old stages stay intact on failure; uninstalling `auto-update` discards all staged files and script.
- Startup application respects `update_mode` (does not auto-install `on-exit` updates at launch); exit handling honors the CLI `--update-mode` override.
- Version arguments are preserved across restarts; scheduled-update state resets on every failure; swap failures are logged to `apply-update.log` and keep the pending update for retry.
- Update status is persisted so the GUI/tray sees check results from the background processor.
- `auto-update` feature usage is marked on checks and preference saves; old feature-state migration installs all available non-core features, including `auto-update`, `ipc-control`, `autostart`, `tray-ui`, `offline-processing`, and `calibration`.
- The standalone Feature Manager disables update controls when `auto-update` is uninstalled and honors update timing.
- The GUI schedules automatic update checks even without a running processor and applies immediate updates when no processor is active.
- `ipc-control` removal while the processor runs stops the processor cleanly instead of leaving it uncontrollable; `update install` stops the running processor before scheduling the swap.
- Settings hot-reload no longer caches a signature when the read fails.

### GUI, tray, and web preview

- **Contrast**: `ensure_contrast` chooses black or white by actual contrast (fixes midtone colors); custom themes and all presets enforce readable text, headings, muted text, accents, and selected navigation rows on background, card, and input surfaces.
- **Eyedropper**: invalid pixel reads no longer apply a stale color; clicks while picking no longer activate Settings controls.
- **Settings safety**: GUI saves reload the latest `settings.toml` and change only edited fields, so concurrent changes from the CLI/processor are not overwritten. Enrollment saves the selected microphone first.
- **Recommendations**: auto-save submits only changed fields; dirty day thresholds flush when leaving the tab.
- **Gated controls**: Isolation and Presence strength sliders are disabled when their features are uninstalled and are not applied/persisted.
- **Responsiveness**: live status polling, Start/Stop, Apply Sound, and live commands run on background threads instead of blocking the UI thread.
- **Window shape**: native snapped/maximized windows get square corners; failed region updates do not poison the cache.
- **Legacy shortcuts**: shortcuts from older releases that launched `--mode tray` are rewritten on GUI startup to open the app normally.
- **Web preview**: mock enrollment now completes or can be cancelled; contrast helper matches the app.
- **Tests**: added tests for unknown settings keys, midtone/custom/accent/nav contrast, rendered heading font, line scroll speed, recommendation merging, and picker guard behavior.

### MSI installer

- Added the missing `InstallUISequence` so the Welcome dialog launches for interactive installs and repairs enter the maintenance flow.
- `scripts/test-installer.ps1` now matches the MSI product by its actual ProductCode instead of any product named Microphone Utilities.
- Added the `.mu-install` marker component and uninstall startup cleanup action.

## Honest limitations (read before relying on the AI features)

- Neural isolation/VAD are compact quantized MLPs trained on synthetic features, **not** production speech models. They are optional and off by default; treat them as experimental.
- AEC needs the Windows WASAPI loopback reference; on non-Windows it runs with a silent reference. Real echo paths and loopback capture were not executed on physical Windows hardware in the release environment.
- Native Windows GUI rendering, tray menu clicks, WASAPI loopback reconnect, Windows accent live refresh, named-pipe IPC, PowerShell uninstall helpers, and the installers' interactive visuals are compile-checked and/or unit-tested here but should be confirmed on a Windows desktop.
- The MSI and legacy setup coordinate shared-folder ownership one way: MSI install removes legacy setup files/registration. Installing legacy setup over an MSI copy is not supported and leaves the MSI registration in place.
- Localization covers navigation, main pages, tray, and key status text; some long descriptions and status messages stay in English.
- Full details: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Checksums

Each release asset has a matching `.sha256` file, and the main packaged assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v1.0.2-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.0.2-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v1.0.2-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v1.0.2-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v1.0.2-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v1.0.2-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt`, `*.sha256` | SHA-256 hashes for the release assets. |
| `VarishVJ.MicrophoneUtilities*.yaml` | winget manifests (version, installer, en-US locale) with the MSI SHA-256. |
| `microphone-utilities.json` | Scoop manifest pointing at the tray ZIP with its SHA-256. |

## Notes

- The MSI and setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's Settings tab after installation.
- `microphone-utilities.exe --help` lists all commands and flags (`bench`, `service`, `profile save|use|list|remove`, `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`).

## History

v1.0.2 builds on v1.0.1 (localization, visual polish, bypass/loopback/profile/IPC fixes), v1.0.0 (feature-complete release: neural AI opt-in, AEC, loopback reference, Calibration page, named profiles, Windows accent, autoscroll, debug capture, benchmark, named-pipe IPC, winget/Scoop, service, localization), v0.9.5 (five themes, accent presets, eyedropper, readable selection tint, Segoe UI Bold headings), v0.9.4 (thin scrollbar, still preview, auto-save recommendations, rounded corners), v0.9.3 (modern GUI polish), v0.9.1 (WiX v7 MSI installer), v0.9.0 (custom titlebar, tray helper, startup modes), and earlier releases.
