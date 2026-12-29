# Microphone Utilities v0.9.0

**v0.9.0 is a major polish release for the native Windows app.** It adds a custom borderless titlebar, better fonts and typography, Light / Dark / System themes, a Settings tab, a fixed "Checking for updates..." message, minimize/close-to-tray that releases the UI process while the tray helper and audio processor keep running, and three Start with Windows choices (Off, core only, core with tray icon). The setup wizard is redesigned and can set either startup mode.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.9.0-windows-x64-setup.exe`** from the assets below.
2. Run it. No administrator rights are needed (per-user install). Setup is windowed, so no console window opens.
3. In the redesigned setup window:
   - choose the install folder (**Browse...** or **New folder...**),
   - choose shortcuts (Desktop, Start Menu),
   - choose **Start with Windows**: **Off**, **Core only** (background audio processor, no window, no tray icon), or **Core with tray icon** (lightweight tray helper that also starts the audio processor),
   - click **Install**.
4. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut. The app opens directly:
   - **Home**: choose your microphone and output device (a virtual audio cable such as VB-CABLE for other apps), click **Start**, and use **Enroll my voice** to train your profile.
   - **Features**: install or uninstall feature modules, including **Live IPC control** and **System tray controls**.
   - **Updates**: check for updates, enable automatic checks, and choose install timing.
   - **Recommendations**: review unused features and adjust recommendation settings.
   - **Settings**: choose **System**, **Light**, or **Dark** theme, toggle minimize/close to tray, and choose what starts with Windows.

The titlebar is drawn by the app itself: drag it to move the window, double-click it or use the titlebar buttons to maximize/restore or minimize, and use **X** to close. With **Minimize to tray when I minimize or close the window** enabled (the default), the app window exits to free its UI memory while the tray helper shows the tray icon and the audio processor keeps running. Turn that option off if you want the minimize button to use the taskbar and the close button to exit the app window (the background processor still keeps running when it was started). Quit the processor from the tray menu or the app when you want audio processing to stop.

To remove the app, use **Settings -> Apps -> Installed apps**, run `uninstall.cmd` in the install folder, or run `microphone-utilities --uninstall`. You are asked whether to remove the program folder (Yes removes, No keeps, Cancel aborts). Your voice profile, settings, feature state, and learned noise profiles are always kept. Scripted uninstall: `--uninstall --remove-files` or `--keep-files`; `uninstall.cmd /S` removes the folder and `uninstall.cmd /KEEP` keeps it.

## Highlights in v0.9.0

### Look and feel

- **Custom titlebar with no native Windows titlebar.** The window is borderless with an app-drawn titlebar: logo, app name, version badge, drag-to-move, double-click maximize/restore, and custom minimize / maximize-restore / close buttons with hover states. Maximize fills the monitor work area with the custom titlebar still on top; restore returns to the previous size.
- **Better fonts and sizes.** The app loads Windows' Segoe UI (`segoeui.ttf`, `seguisb.ttf`/`segoeuib.ttf`) for crisp native text and uses a semibold display family for headings and key controls. Text sizes, spacing, buttons, inputs and cards were retuned, with larger, clearer headings and secondary text.
- **Light, Dark, and System themes.** Pick a theme in **Settings**; **System** follows the Windows app theme (`AppsUseLightTheme`) and updates when Windows changes it. Both palettes are custom-designed with muted surfaces, softer borders, a tuned accent color, readable contrast, and subtle scrollbars.
- **Settings tab.** Theme cards, the close/minimize-to-tray checkbox with a short explanation, Start with Windows choices, and an About card with version and config folder path.
- **Cleaner screens.** Telemetry values use evenly spaced tiles that no longer wrap in narrow columns; device pickers size themselves to the window; theme cards have equal widths; cards, banners, badges and tip text wrap cleanly at the 820×600 minimum size and fill the window when maximized.

### Background behavior and lower memory

- **Close/minimize to tray releases the UI.** When the close-to-tray option is on, closing or minimizing the window starts a lightweight tray helper and exits the app window process entirely, releasing its UI memory (egui/OpenGL resources, fonts, and window buffers) instead of hiding a heavy window in memory. The tray helper does not create a window or load the UI.
- **Core processor keeps running.** If the processor was running, its separate background core process keeps processing audio; use the tray icon to open the app again, start/stop the processor, toggle bypass, auto-level or stereo presence, change voice gain by ±3 dB, label the last audio as ME / NOT ME, check for updates, or quit.
- **Tray helper is lightweight and single-instance.** It is a native tray icon with a status line and tooltip (for example "Microphone Utilities: processor running"), uses a named mutex so only one helper runs, and starts the core processor when launched at logon in tray mode.
- **Option to disable close-to-tray.** Turn off **Minimize to tray when I minimize or close the window** in Settings to use the taskbar minimize button and close the app window normally. The processor core still keeps running in the background if it was started.
- **App window is single-instance.** Opening the app again (for example from the tray) brings the existing window forward instead of opening a second copy.
- **Start with Windows modes.** In Settings (or setup) choose **Off**, **Core only - no tray icon** (hidden core only, no window, no tray), or **Core with tray icon** (hidden tray helper which also starts the core). Each mode uses a hidden VBScript launcher in HKCU Run, so no console window flashes at logon. Removing the option removes the Run entry and launcher.

### Fixes

- **"Checking for updates..." no longer sticks or follows you across tabs.** The busy/status text now lives only in the Updates page and always moves to the result (up to date, update found, or error). The app-wide banner is used only for short action results and clears itself after 8 seconds.
- **Maximizing keeps the custom titlebar.** Maximize uses the work area directly instead of the native maximize path, so no native titlebar appears and the window restores to its previous rectangle.
- **Update checks no longer leave stale global status** and failed checks show the error inside the Updates page only.
- **Tray helper startup is safe.** A second helper or app instance exits cleanly; closing to tray works even if the app is closed before the processor is started (the tray menu can start it).
- **Installer cleanup and startup.** Setup `/AUTOSTART` starts core-only, `/AUTOSTART_TRAY` (or `--autostart-tray`) starts core with tray icon, `/STARTUP=off|core|tray` (or `--startup <mode>`) picks any mode, and `/NOAUTOSTART` disables it. Uninstall removes the Run value and hidden launcher.

### Installer polish

- Redesigned WinForms setup window with a dark header, version badge, rounded-looking white cards on a light surface, flat primary/secondary buttons, three radio choices for Start with Windows, a footer note about keeping your profile, and the same folder picker (Explorer **Browse...** with New Folder) and **New folder...** dialog.
- New setup options: `/STARTUP=off|core|tray`, `/AUTOSTART_TRAY` / `--autostart-tray`, `/AUTOSTART` (core only, no tray), `/NOAUTOSTART`.
- New console prompts and wizard result handling for the startup choices; interactive and silent modes share the same modes.

## Validation

### Automated checks

- Linux tests: **65 main tests + 6 `mu-setup` tests pass** (`cargo test --locked`; `cargo test --locked --bin mu-setup`).
- Windows target checks: default (lean), `--features gui`, and `--features tray` compile with no warnings (`cargo check --locked --target x86_64-pc-windows-gnu ...`).
- GitHub Actions CI runs the full suites on Windows, Linux, and macOS plus the Windows tray suite. The release workflow runs default and tray tests on `windows-latest`, builds and packages the assets, smoke-tests setup/uninstall variants (now also `/STARTUP=core` and `/STARTUP=tray` Run/VBS contents and cleanup), and publishes the release with `SHA256SUMS.txt` and per-asset `.sha256` files.

### Manual check under Wine

The new build was checked on Linux with Wine, a Windows compatibility layer, using a copy of Liberation Sans installed as `segoeui.ttf`/`seguisb.ttf` to exercise the Segoe UI loading path:

- **Custom titlebar:** no native titlebar appears; logo/version/buttons render; close, minimize, maximize and restore work; maximize fills the 1280×900 screen with the custom titlebar; restore returns to 1060×800; the 820×600 minimum layout stays readable; a second app launch exits and leaves one window.
- **Fonts and themes:** the loaded font renders headings and body text with the tuned sizes. Light and Dark render correctly. System matched the Wine registry (`AppsUseLightTheme = 1` → light, `0` → dark). An old v0.8.1 `settings.toml` migrated to `theme = "system"` and `close_to_tray = true`.
- **Settings:** theme cards switch live; close-to-tray checkbox toggles and persists; startup radio choices wrote the expected HKCU Run value and `autostart-hidden.vbs` (`--daemon --autostarted` for core only, `--tray-helper --autostarted` for core with tray), and Off removed the Run value.
- **Close/minimize to tray:** with the option on, closing or minimizing exited the app window process, started one tray helper, and kept the core processor process running. The tray icon and its "processor running" tooltip appeared; there was no app window. With the option off, closing exited the app window, kept the running core processor, and did not start a tray helper.
- **Startup without a window:** `--tray-helper --autostarted` started the helper and the core processor with no app window; `--daemon --autostarted` started only the background core.
- **Updates page:** clicking **Check for updates** kept "Checking for updates..." inside the Updates page only, then replaced it with an error inside that page (Wine has no `curl.exe`, so the network check itself failed). Switching to Home showed no stale update text. The successful download path was not re-tested this round; it uses the unchanged updater from v0.8.1.
- **Live start:** clicking **Start** launched the core daemon and the running-state banner/telemetry rendered.

Not verified on physical Windows: real Segoe UI rendering, real Windows theme-change notifications, clicking every tray menu item (the Wine tray icon and tooltip worked, but Wine did not show the popup menu for scripted clicks), the WinForms installer window's visual layout (Wine lacks real PowerShell/.NET WinForms), real PowerShell shortcut/autostart script execution, and physical WASAPI audio with a real microphone. The release workflow smoke tests for the new startup flags will run on a real Windows runner when this release is published.

## History

v0.9.0 builds on v0.8.1 (desktop fixes for Start/Stop, theme enforcement, and layout), v0.8.0 (native desktop app, optional uninstall folder removal, Windows integration), v0.7.0 (first native UI, setup wizard, reliable uninstall, release automation), and v0.6.0 work (automatic updates and timing controls). The audio DSP, profile format, IPC, and update mechanics are unchanged in v0.9.0.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.9.0-windows-x64-setup.exe` | Per-user setup EXE with the redesigned graphical wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v0.9.0-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v0.9.0-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for the three release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The release workflow verifies the setup payload checksum and that the installed executable reports v0.9.0.
- This is still the DSP + enrolled-profile design, not a neural model. See the README for honest expectations and limitations.
- Settings additions: `theme = "system" | "light" | "dark"` and `close_to_tray = true | false` in `settings.toml`. Older settings files keep working with the defaults `system` and `true`.
