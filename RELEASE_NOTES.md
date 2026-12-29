# Microphone Utilities v0.9.2

**v0.9.2 fixes the native desktop GUI and makes the app icon consistent everywhere.** It adds a visible right-side scrollbar that widens when you hover over it, sharpens text rendering, fixes Settings-tab freezes/crashes and phantom process restarts, and stops headless terminal windows from opening while the app is open but not active. The EXE, shortcut, MSI/setup installer and setup wizard now use the same indigo microphone icon.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.9.2-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** → **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker. Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** → **Install** → **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

Upgrading from an older version is automatic: the new MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`.

### Legacy setup EXE

`microphone-utilities-v0.9.2-windows-x64-setup.exe` is still available. Double-click it for the windowed WinForms setup wizard (install folder, shortcuts, and Start with Windows mode). It installs the same desktop app payload for the current user.

### Uninstall

Use **Settings → Apps → Installed apps → Microphone Utilities → Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v0.9.2-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v0.9.2-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v0.9.2-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`; the checkbox on the wizard page sets it).

## What changed in v0.9.2

### GUI scrollbar and sharper text

- The scroll area now shows a thin floating scrollbar at the right edge. It is visible when the page scrolls, widens from 5 px to 14 px when the pointer moves over it, and stays draggable. Both light and dark themes get matching handle and background opacity values.
- All GUI font sizes are whole numbers (11–24 px) instead of fractional values, with pixel-rounded text enabled and slightly stronger muted-text contrast. This avoids blurry fractional glyph sizes on 100% and scaled displays.

### Settings freeze, crashes, and phantom process restarts

- The Settings tab used to call `autostart::current_mode()` every 2 seconds. That function launched `reg.exe` as a child process, which blocked the UI thread and created hidden console/`reg.exe` process churn.
- `src/autostart.rs` now reads, writes, and deletes the HKCU Run value directly through the Windows Registry API (`RegGetValueW`, `RegCreateKeyExW`, `RegSetValueExW`, `RegDeleteValueW`). No child process is created, so the GUI no longer freezes, restarts, or flashes terminal windows while it is in the background.

### No headless terminal windows when the GUI is inactive

- The periodic `reg.exe` query above was the source of the console flashes after Alt+Tab. Removing it stops those child console processes completely. Other background launches (daemon, tray helper) already use `CREATE_NO_WINDOW`.

### Consistent app icon

- New `assets/icon.ico` contains 16, 24, 32, 48, 64, 128, and 256 px frames of the indigo rounded tile with a white microphone.
- `build.rs` embeds `assets/icon.ico` into both `microphone-utilities.exe` and `mu-setup.exe` on Windows builds, so shortcuts (which use the EXE icon) and the files themselves show the same icon as the taskbar window.
- `assets/icon_64.rgba` stores the matching 64 px pixels used by `app_icon()` for the window/taskbar icon.
- The WinForms setup wizard loads the setup EXE icon with `ExtractAssociatedIcon`, so the setup window and its New Folder dialog also show the icon.
- Version bumped to `0.9.2` in `Cargo.toml`, `Cargo.lock`, `installer/MicrophoneUtilities.wixproj`, and docs.

## Checksums

Each release asset has a matching `.sha256` file, and all assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v0.9.2-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v0.9.2-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.9.2-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v0.9.2-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v0.9.2-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v0.9.2-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for all release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The MSI and the setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's **Settings** tab after installation (the legacy setup EXE can still choose a startup mode during setup).
- GUI appearance and hover behavior were built and checked by compilation and unit tests, not clicked through in a desktop session here. Please confirm the scrollbar hover, sharper text, and icon on a physical Windows desktop.
- This is still the DSP + enrolled-profile design, not a neural speaker-isolation model. See the README for honest expectations and limitations.

## History

v0.9.2 builds on v0.9.1 (WiX v7 MSI installer, modern folder picker), v0.9.0 (custom titlebar, themes, Settings, tray helper, startup modes), v0.8.1, v0.8.0, v0.7.0, and v0.6.0. Audio DSP, profile format, IPC, and update mechanics are unchanged in v0.9.2.
