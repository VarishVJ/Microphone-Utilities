# Microphone Utilities v1.1.0

**v1.1.0 is a UI/UX release.** It makes hover tips instant, moves all neural and echo-cancellation controls to the Features page, fixes text alignment and settings-card overflow, speeds up autoscroll and stops its first click from pressing controls, cleans up the close-button and maximized window edges, adds a live microphone listening test, and restyles the active-profile label.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v1.1.0-windows-x64.msi`** from the assets below.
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

`microphone-utilities-v1.1.0-windows-x64-setup.exe` is also available. Double-click it for the windowed setup (install folder, shortcuts, and Start with Windows mode). It refuses a non-empty folder that is not an existing Microphone Utilities install, and refuses a folder installed by the MSI (uninstall the MSI copy first). Upgrading an existing setup install reuses its folder; silent setup also updates that folder when `/DIR` is not given.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v1.1.0-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, startup entry, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept. MSI uninstall also clears the app's HKCU startup entry and staged updates. For a setup install, run `microphone-utilities --uninstall` or `uninstall.cmd` in the install folder.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v1.1.0-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.1.0-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`).
- `msiexec` exit code `3010` (reboot required) is treated as success.

Setup EXE silent examples:

```powershell
.\microphone-utilities-v1.1.0-windows-x64-setup.exe /S
.\microphone-utilities-v1.1.0-windows-x64-setup.exe /S /DIR="D:\Apps\Microphone Utilities" /STARTUP=core /DESKTOP /STARTMENU
.\microphone-utilities-v1.1.0-windows-x64-setup.exe /S /AUTOSTART_TRAY /DESKTOP /STARTMENU
```

Run setup with `--help` for all options (`/S`, `/DIR=<path>` or `/D=<path>`, `/NOUI`, `/STARTUP=off|core|tray`, `/AUTOSTART`, `/AUTOSTART_TRAY`, `/NOAUTOSTART`, `/DESKTOP`, `/NODESKTOP`, `/STARTMENU`, `/NOSTARTMENU`, `/NOADDREMOVE`). Silent setup defaults to startup Off, no Desktop shortcut, and a Start Menu shortcut.

## What changed in v1.1.0

### UI and interaction

- **Instant hover tips:** tooltips open with no delay and no stillness requirement. The Tip bubble matches the compact button height and its description wraps cleanly.
- **Alignment and typography:** Home device selectors use centered rows with a shared label column; fractional font sizes were removed; wrapping was added to headings, cards, toggle rows, choice rows, and banners so text no longer pushes cards off the right edge.
- **Neural controls moved to Features:** neural speaker isolation, neural voice detection, echo cancellation, and WASAPI loopback reference switches now live inside their matching Features cards, along with the neural-strength and echo-canceller-length sliders. The Settings page no longer has the Audio intelligence card.
- **Update status:** removed the tiny inline "Latest release" text next to the Update status heading and added clean spacing above the status message.
- **Settings cards:** card inner width is locked and long rows wrap, so Audio intelligence, Language, Window and tray, Start with Windows, and About keep their rounded corners and stay inside the window at all widths.
- **Autoscroll:** higher maximum speed and faster response. The "autoscroll active" popup is gone (only the ring and direction chevrons remain). A full-window guard is active for the whole autoscroll session, so the first click only stops autoscroll; the next click interacts normally with buttons, sliders, and theme cards.
- **Window chrome:** the rounded window border is not drawn while maximized and while a caption button is hovered. This removes the line overlay on the red close hover and the thin line below the top edge when maximized.
- **Listening test:** a new **Test microphone** button above the processor status card on the left starts a separate monitor stream. It runs the same capture -> DSP -> output path and plays the processed microphone through your default speakers or headphones. Click **Stop test** to end it. Save and apply, and the auto-saved neural/AEC/loopback controls on Features, restart the test so changes are audible right away; loopback capture starts for the test when AEC or the loopback reference is on. Starting the processor or voice enrollment stops the test first, and closing the window stops it.
- **Active profile:** the bottom-left "Profile: ..." line is now a styled pill with a muted label and a semibold truncating name; hover shows the settings folder.
- **Web preview:** mirrors the moved neural controls, listening-test button, profile pill, faster autoscroll with first-click swallowing, and version 1.1.0.

### Docs, tests, and release

- Version 1.1.0 in Cargo, the lockfile, WiX project, README, docs, issue template, web preview, and these release notes.
- Linux unit tests pass (main + setup-stub); Windows cross-target check with `--features tray --bins --tests` passes.
- The release workflow publishes the MSI, setup EXE, tray and lean ZIPs, SHA-256 checksums, winget manifests, and Scoop manifest.

## Honest limitations (read before relying on the AI features)

- Neural isolation/VAD are compact quantized MLPs trained on synthetic features, **not** production speech models. They are optional and off by default; treat them as experimental.
- AEC needs the Windows WASAPI loopback reference; on non-Windows it runs with a silent reference. Real echo paths and loopback capture were not executed on physical Windows hardware in the release environment.
- Native Windows GUI rendering, listening-test audio output, tray menu clicks, WASAPI loopback reconnect, Windows accent live refresh, named-pipe IPC, PowerShell uninstall helpers, and the installers' interactive visuals are compile-checked and/or unit-tested here but should be confirmed on a Windows desktop.
- The MSI and setup EXE share the same default install folder. MSI install removes legacy setup files/registration; setup refuses a folder installed by the MSI. Uninstall the MSI copy before installing setup there.
- Localization covers navigation, main pages, tray, and key status text; some long descriptions and status messages stay in English.
- Full details: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Checksums

Each release asset has a matching `.sha256` file, and the main packaged assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v1.1.0-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.1.0-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v1.1.0-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v1.1.0-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v1.1.0-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v1.1.0-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt`, `*.sha256` | SHA-256 hashes for the release assets. |
| `VarishVJ.MicrophoneUtilities*.yaml` | winget manifests (version, installer, en-US locale) with the MSI SHA-256. |
| `microphone-utilities.json` | Scoop manifest pointing at the tray ZIP with its SHA-256. |

## Notes

- The MSI and setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's Settings tab after installation.
- `microphone-utilities.exe --help` lists all commands and flags (`bench`, `service`, `profile save|use|list|remove`, `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`).

## History

v1.1.0 builds on v1.0.3 (polish and bug-fix release), v1.0.2 (security, reliability, and review-fix update), v1.0.1 (localization, visual polish, bypass/loopback/profile/IPC fixes), v1.0.0 (feature-complete release: neural AI opt-in, AEC, loopback reference, Calibration page, named profiles, Windows accent, autoscroll, debug capture, benchmark, named-pipe IPC, winget/Scoop, service, localization), v0.9.5 (five themes, accent presets, eyedropper, readable selection tint, Segoe UI Bold headings), v0.9.4 (thin scrollbar, still preview, auto-save recommendations, rounded corners), v0.9.3 (modern GUI polish), v0.9.1 (WiX v7 MSI installer), v0.9.0 (custom titlebar, tray helper, startup modes), and earlier releases.
