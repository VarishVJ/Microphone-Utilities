# Microphone Utilities v0.8.0

**v0.8.0 turns the Windows app into a real desktop application.** Double-clicking the installed app or its Start Menu shortcut now opens a native Rust window (no terminal), with a Home dashboard that can start and stop voice processing, show live telemetry, pick audio devices, and enroll your voice. Uninstalling now asks whether to remove the program folder, and the Windows install/uninstall integration is native.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.8.0-windows-x64-setup.exe`** from the assets below.
2. Run it. No administrator rights are needed (per-user install). Setup is now a windowed program, so double-clicking it does not open a console window.
3. In the setup window, choose the install folder:
   - click **Browse...** to pick a folder in Windows Explorer (the picker also has **New Folder**), or
   - click **New folder...** to create a new folder inside the selected path and select it.
4. Choose Start Menu, Desktop, and sign-in auto-start options, then click **Install**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut. It opens the app window directly:
   - **Home**: choose your microphone and output device (a virtual audio cable such as VB-CABLE for other apps), click **Start**, and use **Enroll my voice** to train your profile.
   - **Features**: install or uninstall feature modules, including **Live IPC control** (needed for in-app Start/Stop and telemetry).
   - **Updates**: check for updates, enable automatic checks, and choose install timing.
   - **Recommendations**: review unused features and adjust recommendation settings.

Closing the window does not stop voice processing; use **Stop** in the app or quit the processor when you want it to stop.

To remove the app, use **Settings -> Apps -> Installed apps**, run `uninstall.cmd` in the install folder, or run `microphone-utilities --uninstall`. You are asked whether to remove the program folder:

- **Yes**: remove the program folder and installed files.
- **No**: keep the program files and remove only shortcuts, startup, and Windows registration.
- **Cancel**: stop the uninstall and change nothing.

Your voice profile, settings, feature state, and learned noise profiles are always kept. For scripted uninstall, use `--uninstall --remove-files` or `--uninstall --keep-files`; `uninstall.cmd /S` removes the folder and `uninstall.cmd /KEEP` keeps it.

## Highlights

### A real native desktop app (Rust, no terminal)
- The Windows app is now a GUI-subsystem executable built with Rust and egui/eframe. Opening the EXE or a shortcut with no arguments shows the native window directly, with no console window and no terminal.
- The app is a full workspace, not just a settings dialog:
  - **Home**: Start/Stop the background processor, live status and telemetry (voice probability, level, gain, latency, DSP time, buffer, peak buffer, underruns), live controls (bypass, auto-level, presence, This is me / Not me, reset noise floor), input/output device pickers, voice gain/isolation/presence-strength sliders, Save and apply, voice profile summary, and background voice enrollment with a progress bar.
  - **Features**: install/uninstall modules with descriptions, usage age, and unused badges.
  - **Updates**: current version, latest release, staged update, check button, automatic-check toggle, and install timing.
  - **Recommendations**: suggested uninstall cards, threshold, never-recommend list, save, and turn off.
- The app launches the background processor as a hidden detached child (`--daemon --log-file ...`) and talks to it over authenticated local IPC (`status`, `bypass`, `auto-level`, `presence`, `me`, `not-me`, `noise-reset`, `quit`). The processor keeps running when the window is closed.
- The app polls status about twice per second while the processor is running, and only once per second when idle, so it stays light on CPU.
- Existing command-line use still works: `microphone-utilities --version`, `--help`, `send ...`, `enroll`, `update ...`, and all other flags keep their terminal output (the app attaches to the parent console when started with arguments).
- `microphone-utilities ui` still opens the app window explicitly; the tray build includes it.

### Optional program-folder removal on uninstall
- New `--keep-files` and `--remove-files` global flags for `--uninstall` (mutually exclusive).
- Bare `microphone-utilities --uninstall` from an installed copy shows a native Windows Yes/No/Cancel question (default **No**): Yes removes the program folder, No keeps the files, Cancel aborts.
- `uninstall.cmd` now understands `/S` / `--silent` / `/REMOVE` (remove files silently) and `/KEEP` / `--keep-files` (keep files). With no switch it opens the app's question dialog. The batch fallback (used if the executable cannot run) removes registration, startup, and shortcuts, and respects **KEEP** by leaving the program files in place.
- Portable copies (no `.mu-install` marker) are never deleted automatically, even with `--remove-files`.
- Registration, shortcuts, startup entry, staged updates, IPC, and the running processor are always cleaned up; your profile and settings are always preserved.

### Windows-native install and uninstall integration
- `microphone-utilities-setup.exe` is also a GUI-subsystem program, so double-clicking setup no longer flashes a console window. When started with arguments (for example `--help` or `/S` from a terminal or CI), it attaches to the parent console or keeps redirected handles so output is still captured.
- Start Menu and Desktop shortcuts now launch the app with no arguments, opening the native app window instead of tray mode.
- Apps & Features registration now uses Windows-native entries:
  - `UninstallString` runs the installed app directly with `--uninstall` (shows the optional-folder question).
  - `QuietUninstallString` runs `--uninstall --remove-files` for silent removal.
  - Added `InstallDate` (`YYYYMMDD`) and `EstimatedSize` (KB), alongside the existing display metadata.
- The setup wizard completion dialog tells you to launch the app from the shortcut to open the app window.

### Tray and polish
- Double-clicking the tray icon now opens the app window (standard Windows tray behavior). Right-click still has the full menu, including Bypass.
- The tray menu item now reads **Open Microphone Utilities…** (with unused-feature count when applicable) and opens the app window.
- Structured live IPC status parsing in the client (`LiveStatus`) plus a non-printing `request_command` helper used by the app; device enumeration for the app's pickers.
- Fixed compile warnings across feature combinations (default/lean, `gui`, `tray`) and kept the lean build free of eframe/GUI dependencies.
- The release workflow smoke tests now wait for and capture output from GUI-subsystem executables properly and cover all uninstall paths:
  1. `--uninstall --remove-files` deletes the installed folder.
  2. `--uninstall --keep-files` keeps the executable, and a later `--remove-files` removes the folder.
  3. `uninstall.cmd /S` removes the folder from another working directory.
  4. `uninstall.cmd /KEEP` keeps the executable, and a later `/S` removes the folder.

## History note

v0.7.0 was the first published release after v0.5.0 and included all v0.6.0 work (v0.6.0 was not published separately). v0.8.0 follows v0.7.0 and includes the full native desktop app, optional uninstall removal, and Windows-native setup/uninstall integration.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.8.0-windows-x64-setup.exe` | Per-user setup EXE with the graphical folder-picker wizard; installs the full native desktop app build. |
| `microphone-utilities-v0.8.0-windows-x64-tray.zip` | Portable build with the native app and tray menu. |
| `microphone-utilities-v0.8.0-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for the three release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Validation and scope

- Built on `windows-latest` by the GitHub Actions release workflow, which runs the default and tray test suites, packages the assets, then smoke-tests setup and all uninstall variants as listed above.
- The workflow also verifies the setup payload checksum and that the installed executable reports v0.8.0.
- The native app window, its Start/Stop and live audio controls, device pickers, voice enrollment from the app, the Yes/No/Cancel uninstall dialog, and the graphical setup wizard still need a manual check on a Windows desktop; the automated smoke tests cannot open interactive windows.
- This is still the DSP + enrolled-profile design (not a neural model). See the README for honest expectations and limitations.
