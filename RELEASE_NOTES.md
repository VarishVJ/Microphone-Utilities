# Microphone Utilities v0.9.5

**v0.9.5 is an appearance, theme, and polish update for the native desktop app and its test-only browser preview.** Settings now has five themes (System, Light, Dark, Monochrome, Custom), accent color presets with a Monochrome option, custom hex colors, and a **Pick from screen** eyedropper that samples any pixel on your desktop. Headings use a calmer Segoe UI Bold face with a softer heading color, text selection keeps its contrast when highlighted, selected sidebar text is readable in dark mode, the small line at the top of primary buttons is gone, caption buttons fit the window edge-to-edge, and the Restore icon has two clearly layered windows. The Features cards have a roomier layout, and the MSI destination page hint is shortened so it no longer gets cut off. Audio processing, profiles, and update mechanics are unchanged.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.9.5-windows-x64.msi`** from the assets below.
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

`microphone-utilities-v0.9.5-windows-x64-setup.exe` is still available. Double-click it for the windowed WinForms setup wizard (install folder, shortcuts, and Start with Windows mode). It installs the same desktop app payload for the current user.

### Uninstall

Use **Settings -> Apps -> Installed apps -> Microphone Utilities -> Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v0.9.5-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files, shortcuts, and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v0.9.5-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v0.9.5-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`; the checkbox on the wizard page sets it).

## What changed in v0.9.5

### MSI setup and Features section

- The **Destination Folder** hint next to **Browse...** is now **"Opens the Windows folder picker."** It fits on one line and no longer gets cut off.
- **Features cards** have a roomier layout: feature name and ID on their own row, badges on a separate row with 8 px gaps, more space before the description, a divider, and a footer row with the last-used text and the Install/Uninstall button. Cards are separated with more space.

### Typography and text selection

- Headings now use **Segoe UI Bold** (`segoeuib.ttf`, with `seguisb.ttf` fallback) instead of heavy Segoe UI Black. Page titles are 27 px. A dedicated heading color (slightly softer than body text) reduces the harsh brightness in dark mode.
- **Text selection** now paints a readable tint behind selected text instead of solid accent. Body and muted text both keep contrast when highlighted; the same tint is used in the browser preview.
- Selected sidebar items use a dedicated high-contrast text color (`nav_active_fg`) so the active row is clearly readable in dark mode and light mode.

### Buttons, caption chrome, and icons

- Removed the small top highlight line on primary buttons (Start, Check for updates, Save and apply, Install). The stray line at the top left/right is gone.
- Caption buttons (Minimize, Maximize/Restore, Close) are positioned from the exact titlebar rectangle, so their hover fill reaches the window edges and the icon is centered inside the button. The close hover fill is fully inside the window.
- The **Restore** icon draws a filled front window clearly over the back window, so the two squares no longer look tangled.

### Themes, accent colors, and eyedropper

- **New themes:** System, Light, Dark, **Monochrome**, and **Custom**. Monochrome follows Windows light/dark mode but removes all color and uses grays only. Custom uses your own window background and card color; text, borders, hover surfaces, accent contrast, and selection tint are derived automatically.
- **Accent presets:** Indigo (default), Blue, Teal, Green, Amber, Orange, Rose, Violet, and **Monochrome**. Accent colors are adjusted for contrast so accent text, button labels, selected sidebar rows, and selections stay readable in both light and dark themes.
- **Custom color:** type any `#rrggbb` value (or pick from a color box in the browser preview).
- **Pick from screen (eyedropper):** a Win32 desktop color picker. Click **Pick from screen**, move the pointer to any pixel on your desktop, and left-click to pick it. A floating banner shows the live color preview and instructions, and the app stays on top while picking so the banner remains visible; right-click or Esc cancels. It works for accent, custom background, and custom card colors. Hex fields save when you press Enter or leave the field, so typing a 6-digit color is not interrupted.
- Appearance is stored in `settings.toml` as `theme`, `accent`, `custom_bg`, and `custom_card`.

### Test-only web preview

- `web-test/` mirrors the v0.9.5 changes: five theme cards, nine accent swatches, custom hex fields and color boxes, a **Pick from screen** button (browser EyeDropper API), Monochrome and Custom themes, the Readable selection tint, heading weight/color, selected sidebar contrast, and the new Features card layout.
- Browser checks performed here in the cloud browser: **v0.9.5** pill; 5 theme cards and 9 swatches; Monochrome produces grayscale tokens with 5.69:1 muted selection contrast and 9.57:1 body selection contrast; Light + Teal accent gives 4.94:1 button text, 4.57:1 accent text, 5.44:1 muted selection contrast, and 4.54:1 selected sidebar contrast; Custom dark background/card with a yellow accent derives 13.71:1 button contrast, 10.03:1 muted card contrast, and 5.30:1 muted selection contrast; hex input updates the accent; Features cards show the new gaps and divider; no horizontal overflow.
- Native Windows GUI rendering (Segoe UI Bold metrics, the Win32 screen eyedropper, caption hover shapes, and the MSI page at real DPI) could not be clicked through in this Linux build environment. Windows CI runs the Rust tests, builds all release assets, and smoke-tests the installers; please confirm the native window on a physical Windows desktop.

## Checksums

Each release asset has a matching `.sha256` file, and all assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v0.9.5-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v0.9.5-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.9.5-windows-x64.msi` | Per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v0.9.5-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v0.9.5-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v0.9.5-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for all release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The MSI and the setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's **Settings** tab after installation (the legacy setup EXE can still choose a startup mode during setup).
- This is still the DSP + enrolled-profile design, not a neural speaker-isolation model. See the README for honest expectations and limitations.

## History

v0.9.5 builds on v0.9.4 (thin scrollbar, still test preview, redrawn Updates/Settings icons, auto-save recommendations, rounded window corners), v0.9.3 (indigo-accent modern GUI, hover-expanding scrollbar, throttled polling), v0.9.2 (scrollbar hover, whole-number text, Registry API auto-start, consistent icon), v0.9.1 (WiX v7 MSI installer, modern folder picker), v0.9.0 (custom titlebar, themes, Settings, tray helper, startup modes), and earlier releases. Audio DSP, profile format, IPC, and update mechanics are unchanged in v0.9.5.
