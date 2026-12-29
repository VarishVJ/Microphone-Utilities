# Microphone Utilities v0.9.3

**v0.9.3 gives the native desktop app a modern look and makes it lighter while idle.** The window now has an indigo accent, an icon titlebar and sidebar, soft-shadow cards, stat tiles, theme preview cards, toggle switches, and radio-style startup choices. The right-side scrollbar stays visible and widens when you hover over it. GUI metadata and registry polling are throttled. The v0.9.2 fixes for Settings freezes, sharp whole-number text, and the shared indigo app/shortcut/setup icon are kept.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.9.3-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** -> **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** -> **Install** -> **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from an older version is automatic: the new MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`.

### Legacy setup EXE

`microphone-utilities-v0.9.3-windows-x64-setup.exe` is still available. Double-click it for the windowed WinForms setup wizard (install folder, shortcuts, and Start with Windows mode). It installs the same desktop app payload for the current user.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v0.9.3-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v0.9.3-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v0.9.3-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`; the checkbox on the wizard page sets it).

## What changed in v0.9.3

### Modern visual design

- New indigo accent palette for light and dark themes, tuned surfaces, borders, muted text, and semantic colors.
- Icon-led 48 px titlebar with the actual app icon, a version pill, and larger window controls; 232 px sidebar with icon navigation, section labels, and a live status card.
- Home hero card with a status halo, 2 x 4 stat tiles for live telemetry, compact live-control buttons, cleaner device and voice-profile cards.
- Settings now has theme cards with mini window previews, a real toggle switch for close-to-tray, and radio-style startup cards. Features, Updates, and Recommendations use the same card and heading styles.

### Scrollbar, sharp text, and icons

- The vertical scroll area uses `AlwaysVisible` with the floating scrollbar: normally thin, widening from 5 px to 14 px when hovered, and draggable.
- Whole-number font sizes and pixel-rounded text stay enabled.
- The indigo microphone icon is still shared by the EXE, shortcuts, MSI/setup, titlebar, and WinForms setup wizard. The setup wizard palette now matches the new light tokens.

### Lower idle overhead

- Live status polling stays on each tick while the processor runs, but feature-state and update metadata reads only refresh every 5 seconds (while an update is busy, the Updates view still refreshes every tick).
- The Settings auto-start registry check now runs when you open Settings or every 30 seconds, not every 2 seconds. Auto-start uses direct Windows Registry APIs, never `reg.exe`.

### Test-only web preview

- `web-test/` is an HTML/CSS/JS prototype of the new design for browser testing. It is not part of the shipped app or any release asset.
- Browser checks performed here: light/dark Settings screenshots, scrollbar hover 5 px -> 14 px, sidebar theme switch, close-to-tray switch, startup radio choice, and scrollbar drag all worked in the prototype.
- Native Windows GUI rendering and physical MSI/EXE installation could not be clicked through in this Linux build environment. Windows CI runs the Rust tests, builds and smoke-tests the installers; please confirm the native window on a physical Windows desktop.

## Checksums

Each release asset has a matching `.sha256` file, and all assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v0.9.3-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v0.9.3-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.9.3-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v0.9.3-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v0.9.3-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v0.9.3-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for all release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The MSI and the setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's **Settings** tab after installation (the legacy setup EXE can still choose a startup mode during setup).
- This is still the DSP + enrolled-profile design, not a neural speaker-isolation model. See the README for honest expectations and limitations.

## History

v0.9.3 builds on v0.9.2 (scrollbar hover, whole-number text, Registry API auto-start, consistent icon), v0.9.1 (WiX v7 MSI installer, modern folder picker), v0.9.0 (custom titlebar, themes, Settings, tray helper, startup modes), and earlier releases. Audio DSP, profile format, IPC, and update mechanics are unchanged in v0.9.3.
