# Microphone Utilities v0.9.4

**v0.9.4 is a large polish update for the native desktop app and its test-only browser preview.** The scrollbar is thinner, scrolling is slightly faster, the sidebar no longer shifts text when you click an item, headings use a bolder wide face with higher-contrast body text, spacing is roomier, recommendations save automatically, and the window has rounded corners when it is not maximized. The glitched Updates and Settings icons are redrawn from scratch. Audio processing, profiles, and update mechanics are unchanged.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.9.4-windows-x64.msi`** from the assets below.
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

`microphone-utilities-v0.9.4-windows-x64-setup.exe` is still available. Double-click it for the windowed WinForms setup wizard (install folder, shortcuts, and Start with Windows mode). It installs the same desktop app payload for the current user.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v0.9.4-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v0.9.4-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v0.9.4-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`; the checkbox on the wizard page sets it).

## What changed in v0.9.4

### Scrollbar, scrolling, and still preview

- The floating scrollbar is thinner: **3 px collapsed** (a minimal strip at rest) and **9 px on hover**, down from 5 px and 14 px. The collapsed handle is still visible and draggable.
- Mouse-wheel scrolling is slightly faster: native line scroll speed is 52 instead of 40, and the test preview multiplies wheel deltas by 1.25.
- The test-only browser preview no longer moves on its own: CSS transitions, animations, hover transforms, and the requestAnimationFrame scrollbar loop are removed, and no remote fonts are loaded.

### Typography, contrast, and alignment

- A dedicated bold heading family (Segoe UI Black `seguibl.ttf`, with `segoeuib.ttf` and `seguisb.ttf` fallbacks) drives page titles (28 px) and section titles. Headings are wider, sharper, and bolder than before.
- Body and muted text use stronger contrast in both light and dark themes (less gray), with whole-number font sizes and pixel-rounded text kept on.
- Sidebar items use the exact same semibold font in active and inactive states, so the label and icon no longer shift sideways when you select a tab.
- Sliders sit on separate rows with a fixed 156 px label column, and Auto-level (AGC) and Stereo presence are separated with a 32 px gap.

### Chrome, icons, and window shape

- **Updates icon fixed:** the refresh arrow is one continuous 295-degree arc with a joined arrowhead. The old floating arrowhead that looked broken after an in-app update is gone.
- **Settings icon fixed:** the cog is a clean 8-tooth polygon outline with a center hole, not overlapping circles and spokes.
- All-caps `WORKSPACE` and `SYSTEM` sidebar labels are removed. A subtle divider separates the main tabs from Settings.
- The window now has rounded corners (12 px) when it is not maximized and a matching rounded border. Corners return to square when the window is maximized. This uses a Win32 rounded window region, so it also works on Windows 10.

### Layout, controls, and behavior

- Everything has more room: larger card padding, larger page/section headings, wider device selectors, roomier toggle rows, taller startup choice rows, normal-case badges and stat labels, and extra space between cards.
- The long tip text next to **Refresh device list** is replaced by a small **Tip** pill. Hovering it shows a tooltip: "Pick a virtual audio cable input (for example VB-CABLE) as the output so apps can use the cleaned microphone."
- **Recommendations auto-save:** changing the enable switch, the unused-days threshold, or any **Never recommend uninstalling** checkbox saves immediately. The Save button is removed. The **Turn off recommendations** button stays.
- Features cards show explicit `Installed` / `Not installed` badges; disabled controls explain why; updates mode radios and descriptions have better spacing.

### Test-only web preview

- `web-test/` is a full HTML/CSS/JS prototype for browser testing and is not part of the app or any release asset.
- It now covers every tab: Home (hero, live stats, devices, sliders, checkboxes, toast, voice profile), Features (install/uninstall), Updates (auto toggle, install timing, check), Recommendations (dynamic cards, auto-save settings, Never list, turn off), and Settings (theme picker with mini previews, tray switch, startup choices).
- Browser checks performed here in the cloud browser: **v0.9.4** pill, no WORKSPACE/SYSTEM labels, no CSS transitions/animations, sidebar label/icon positions identical before and after tab clicks, scrollbar 3 px at rest and 9 px on hover, wheel scroll 100 -> 125, Tip tooltip on hover, recommendation changes show Saved with no Save button, turn-off button disables, theme picker switches light/dark, Features toast, and no console errors.
- Native Windows GUI rendering (rounded window corners, Segoe UI heading face, icons at 1x/1.25x DPI, native tooltips) could not be clicked through in this Linux build environment. Windows CI runs the Rust tests, builds all release assets, and smoke-tests the installers; please confirm the native window on a physical Windows desktop.

## Checksums

Each release asset has a matching `.sha256` file, and all assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v0.9.4-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v0.9.4-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.9.4-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v0.9.4-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v0.9.4-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v0.9.4-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for all release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The MSI and the setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's **Settings** tab after installation (the legacy setup EXE can still choose a startup mode during setup).
- This is still the DSP + enrolled-profile design, not a neural speaker-isolation model. See the README for honest expectations and limitations.

## History

v0.9.4 builds on v0.9.3 (indigo-accent modern GUI, hover-expanding scrollbar, throttled polling), v0.9.2 (scrollbar hover, whole-number text, Registry API auto-start, consistent icon), v0.9.1 (WiX v7 MSI installer, modern folder picker), v0.9.0 (custom titlebar, themes, Settings, tray helper, startup modes), and earlier releases. Audio DSP, profile format, IPC, and update mechanics are unchanged in v0.9.4.
