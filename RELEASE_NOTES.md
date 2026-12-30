# Microphone Utilities v1.1.1

**v1.1.1 is a fix release for the native Windows app, the updater, and the installer version.** It fixes the remaining border line over the close button, shows a listening-test error banner when audio cannot start, makes update timing and the install flow work from every entry point with an MSI install popup, adds an app icon color that can be set separately from the accent color, and updates the Installed apps version through the MSI. The README is now a feature guide without version release notes.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v1.1.1-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** -> **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want one; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** -> **Install** -> **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from an earlier version is automatic: the MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`.

### Setup EXE

`microphone-utilities-v1.1.1-windows-x64-setup.exe` is also available. Double-click it for the windowed setup (install folder, shortcuts, and Start with Windows mode). It refuses a non-empty folder that is not an existing Microphone Utilities install, and refuses a folder installed by the MSI (uninstall the MSI copy first). Upgrading an existing setup install reuses its folder; silent setup also updates that folder when `/DIR` is not given. Installed copies (MSI or setup) now update with the release MSI.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v1.1.1-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, startup entry, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept. For a setup install, run `microphone-utilities --uninstall` or `uninstall.cmd` in the install folder.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v1.1.1-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.1.1-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`).
- `msiexec` exit code `3010` (reboot required) is treated as success.

Setup EXE silent examples:

```powershell
.\microphone-utilities-v1.1.1-windows-x64-setup.exe /S
.\microphone-utilities-v1.1.1-windows-x64-setup.exe /S /DIR="D:\Apps\Microphone Utilities" /STARTUP=core /DESKTOP /STARTMENU
.\microphone-utilities-v1.1.1-windows-x64-setup.exe /S /AUTOSTART_TRAY /DESKTOP /STARTMENU
```

## What changed in v1.1.1

### Window border and the line above the close button

- **Root cause:** the rounded window border was painted in a foreground layer *after* the titlebar, one logical pixel wide. At 125%/150% Windows scaling that became 2 physical pixels and was drawn **on top of** the red close-button hover fill. The old skip rule (`caption_hovered`) also flickered off while the `Close` tooltip was visible, which is why a line still appeared above the X.
- **Fix:** the border is now exactly **one physical pixel** wide (`1.0 / pixels_per_point`) and uses the same corner radius as the rounded window region, so it fits the frame. Caption-button hover fills are inset by that border width and the close fill uses the matching rounded top-right corner, so the border runs around the red fill instead of across it. The border is always drawn while the window floats, so tooltips can no longer bring the line back. Maximized windows still hide the border.

### Listening test error banner

- A listening test whose audio stream fails now shows the red error banner with the audio error and stops the test, instead of staying on **Stop test** with no audio. Failures are captured from every stream reopen attempt inside the monitor supervisor, and an unexpected monitor thread exit is reported too. Device/setup errors before start keep showing the banner as before.

### Update timing, install button, MSI install and Installed apps version

- **Why the timing did not work:** the GUI only installed `immediate` updates when no processor was running, and never scheduled `background` or `on-exit` installs when the window closed. Normal window close, close-to-tray, and tray-helper quit skipped the exit hook, and the swap helper only waited for one PID, so a running GUI or processor kept the EXE locked.
- **Timing now works from every entry point:**
  - `immediate`: installs as soon as the update is staged. The GUI stops the live processor (needs `ipc-control`; otherwise it shows a banner), closes, installs and restarts.
  - `background`: installs when the app exits (GUI window close that is not a hide-to-tray, feature manager exit, tray-helper quit, processor exit) and restarts the app.
  - `on-exit`: installs at the same exits without restarting.
  - `next-launch`: stays staged and installs on the next app start.
- **Install update now:** the Updates page shows this button whenever an update is staged. It installs immediately regardless of the selected timing.
- **MSI updates for installed copies:** installed copies (MSI or setup, detected by `.mu-install`) download the release MSI plus `SHA256SUMS.txt`, verify the hash, and after every Microphone Utilities process exits run `msiexec /i <update>.msi /passive /norestart INSTALLFOLDER=<install folder>`. The passive progress popup shows while Windows Installer installs, the app files and the **Installed apps** version in Windows Settings are updated, and the app restarts when the timing asks for it. Portable ZIP copies keep the EXE swap.
- **Installed apps version:** it stayed at the old version because updates only replaced the EXE in place and never ran the MSI. MSI-based updates now upgrade the installed product, so Settings -> Apps shows the new version.

### App icon color (separate from the accent color)

- New **Settings -> App icon color** card: **App accent**, **Windows accent**, **Black and white**, or a custom hex color with the screen eyedropper. The setting is stored as `icon_accent` in `settings.toml` (`"app"`, `"windows"`, `"monochrome"`, or `#rrggbb`), independent of `accent`.
- The icon color updates live in the **top-left of the app**, the **window/taskbar icon**, the **system tray icon** (tray and tray helper), and the generated `.ico` plus Start Menu and Desktop shortcut icon locations. The white microphone stays white; the colored tile is recolored and a black-and-white icon is fully neutral gray.

### Text sharpness

- **Root cause found:** egui/epaint 0.31 already rounds glyph rasterization to whole pixels and pixel-snaps each glyph quad, so font sizes and window scaling were not the cause. The softness came from two things: egui rasterizes text with grayscale, **unhinted** anti-aliasing (no ClearType or grid fitting; ClearType cannot be represented by the single-channel font atlas), and the app used **Segoe UI Semibold** as the font for every navigation label and button at 13-14 px, where the thicker stems look soft and heavy compared with native Windows.
- **Fix:** body, navigation, and button text now use **Segoe UI Regular** (the native Windows UI weight); **Segoe UI Bold** stays for headings and page titles. Truly hinted/ClearType rendering needs a newer egui or a custom text renderer and is listed in known limitations.

### README and docs

- The README no longer has per-version release-note blocks or the versioned completed TODO list at the end. It is now: summary and scope, feature list, detailed sections (features, updates, routing, quick start, CLI reference, settings, IPC, assets), and a short development/release docs pointer.
- Version 1.1.1 in Cargo, the lockfile, WiX project, README, docs, issue template, and web preview; test counts updated (117 main + 9 setup-stub).

## Honest limitations (read before relying on the AI features)

- Neural isolation/VAD are compact quantized MLPs trained on synthetic features, **not** production speech models. They are optional and off by default; treat them as experimental.
- AEC needs the Windows WASAPI loopback reference; on non-Windows it runs with a silent reference. Real echo paths and loopback capture were not executed on physical Windows hardware in the release environment.
- Native Windows GUI rendering, listening-test audio output, tray menu clicks, WASAPI loopback reconnect, Windows accent live refresh, named-pipe IPC, PowerShell uninstall helpers, and the installers' interactive visuals are compile-checked and/or unit-tested here but should be confirmed on a Windows desktop.
- The MSI, its passive install popup, and the Installed apps version update were not executed on Windows in this Linux environment.
- Icon color: the window/taskbar icon, tray icon, in-app logo, and generated `.ico` shortcuts follow the setting. Task Manager's process icon comes from the EXE's embedded icon resource and changes only when the app files are replaced (for example by an MSI update or reinstall); Windows may cache old shortcuts until Explorer refreshes.
- Text rendering: egui 0.31 uses grayscale, unhinted glyph rasterization with a linear-filtered font atlas. Text is pixel-snapped at every DPI, but it cannot match ClearType-sharp native text completely.
- The MSI and setup EXE share the same default install folder. MSI install removes legacy setup files/registration; setup refuses a folder installed by the MSI. Uninstall the MSI copy before installing setup there.
- Localization covers navigation, main pages, tray, and key status text; some long descriptions and status messages stay in English.
- Full details: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

## Checksums

Each release asset has a matching `.sha256` file, and the main packaged assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v1.1.1-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.1.1-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v1.1.1-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. Also used by the built-in updater for installed copies. |
| `microphone-utilities-v1.1.1-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v1.1.1-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v1.1.1-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt`, `*.sha256` | SHA-256 hashes for the release assets. |
| `VarishVJ.MicrophoneUtilities*.yaml` | winget manifests (version, installer, en-US locale) with the MSI SHA-256. |
| `microphone-utilities.json` | Scoop manifest pointing at the tray ZIP with its SHA-256. |

## Notes

- The MSI and setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's Settings tab after installation.
- `microphone-utilities.exe --help` lists all commands and flags (`bench`, `service`, `profile save|use|list|remove`, `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`).
- Release history: see the previous release notes in the GitHub Releases page.
