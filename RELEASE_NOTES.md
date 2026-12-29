# Microphone Utilities v0.7.0

**v0.7.0 is the first published release after v0.5.0.** v0.6.0 was built and merged, but it was not published as a separate release because v0.7.0 was made right after it. All v0.6.0 changes are included in this release.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.7.0-windows-x64-setup.exe`** from the assets below.
2. Run it. No administrator rights are needed (per-user install).
3. In the setup window, choose the install folder:
   - click **Browse...** to pick a folder in Windows Explorer (the picker also has **New Folder**), or
   - click **New folder...** to create a new folder inside the selected path and select it.
4. Choose Start Menu, Desktop, and sign-in auto-start options, then click **Install**.
5. After setup finishes, launch **Microphone Utilities** from the Start Menu or Desktop shortcut. The tray build starts in tray mode. Use `microphone-utilities enroll` in a terminal to train your voice profile, and set your output device to your virtual audio cable (for example VB-CABLE) so other apps can use the cleaned microphone.

To remove the app, use **Settings -> Apps -> Installed apps**, run `uninstall.cmd` in the install folder, or run `microphone-utilities --uninstall`. Your voice profile, settings, feature state, and learned noise profiles are kept.

## Highlights

### Native Rust UI (no browser)
- New native settings window built with Rust (egui/eframe): `microphone-utilities ui` (included in the tray build).
- Sections for **Updates** (status, Check for updates, auto-check toggle, install timing), **Features** (install/uninstall with last-used age), and **Uninstall recommendations** (suggested items, threshold, never-recommend list, save/turn off).
- The tray menu item **Features and recommendations...** opens this window directly. The old localhost browser Feature Manager is still available as a fallback (`features manage`).
- New window icon and a cleaner layout.

### Windows setup wizard with folder picker
- Double-clicking `setup.exe` now opens a Windows setup wizard instead of a console prompt.
- Choose the install folder with **Browse...** (Explorer folder picker with a New Folder button), type a path, or create a new folder in the same window with **New folder...** and select it.
- Start Menu, Desktop, and sign-in auto-start checkboxes are on the same screen, with **Install** and **Cancel**.
- The wizard title shows the version. Interactive setup shows a completion message box when it is done, and an error box if it fails. Silent mode (`/S`) never shows pop-ups.
- Silent and scripted flags are unchanged. `/NOUI` (or `--no-ui`) keeps console prompts. Setup reads the installed files from the embedded payload and verifies its checksum.

### Reliable self-uninstall
- New `microphone-utilities --uninstall` path: stops the live processor over IPC, waits for the single-instance lock, removes the auto-start entry and hidden launcher, Apps & Features registration, Start Menu/Desktop shortcuts, and staged updates, then runs a hidden PowerShell cleanup script from `%TEMP%` that waits for the uninstaller to exit and deletes the install folder with retries.
- `uninstall.cmd` changes to `%TEMP%` before calling the app, so the install folder is never the current working directory, and keeps a batch fallback if the app executable is missing.
- Installations write a `.mu-install` marker file. The uninstaller only deletes program files when `uninstall.cmd` or `.mu-install` exists, so running `--uninstall` from a portable download does not remove unrelated files.
- If you copy the lines out of `uninstall.cmd` by hand, run them in **Command Prompt**, not PowerShell.

### Automatic updates and performance (from v0.6.0, first shipped here)
- The `auto-update` feature checks GitHub Releases at startup and every 24 hours while the app runs.
- **Check for updates** button in the native UI, the browser Feature Manager, and the tray menu.
- Selectable install timing (`settings.toml` field `update_mode`): `immediate`, `background`, `on-exit`, or `next-launch` (default).
- Downloads use `curl.exe` over HTTPS, verify the zip against the release `SHA256SUMS.txt`, stage the new executable beside your profile, and swap it in after the app exits with a small hidden PowerShell helper.
- Performance fixes: settings hot-reload checks file size/mtime before reading, per-frame gain conversion is computed once, update downloads run on a background thread, and duplicate swap scheduling is prevented.
- A `0.6.0` build was prepared but never published separately; this release carries all of that work.

## Polish and debug

- Fixed the test-count and roadmap notes in `README.md`, `TODO.md`, and `AGENTS.md`; the roadmap now records v0.7.0 as the released native-UI/setup/uninstall version and lists profile workflows next.
- Setup wizard title now includes the version; setup writes `.mu-install`; auto-start setup helpers run without flashing a console window; interactive setup shows completion and error dialog boxes.
- Native UI now has a proper window icon.
- Added a Windows release workflow that tests, builds, packages, smoke-tests, and publishes the release assets from CI.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.7.0-windows-x64-setup.exe` | Per-user setup EXE with the graphical folder-picker wizard (tray build included). |
| `microphone-utilities-v0.7.0-windows-x64-tray.zip` | Portable tray build with README and LICENSE. |
| `microphone-utilities-v0.7.0-windows-x64-lean.zip` | Portable background-only build (no tray or GUI). |
| `SHA256SUMS.txt` | SHA-256 hashes for the three release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Validation and scope

- Built on `windows-latest` by the GitHub Actions release workflow.
- The workflow runs the test suite (default and `--features tray`), packages the assets, then silently installs the setup EXE to a temporary folder and checks that both `microphone-utilities.exe --uninstall` and `uninstall.cmd` delete the install folder.
- The graphical setup wizard, the native UI window, live audio devices, and self-update from v0.5.0 need a manual check on a Windows desktop; they are not run by the automated smoke test.
- This is still the DSP + enrolled-profile design (not a neural model). See the README for honest expectations and limitations.
