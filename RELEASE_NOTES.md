# Microphone Utilities v0.8.1

**v0.8.1 is a polish and bug-fix release for the native Windows desktop app.** It fixes the missing Start/Stop buttons, the ignored dark theme, the clipped profile footer, stale status messages after errors, misaligned device pickers, and uneven cards. Audio processing, the command line, updates, and uninstall behavior are unchanged from v0.8.0.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.8.1-windows-x64-setup.exe`** from the assets below.
2. Run it. No administrator rights are needed (per-user install). Setup is a windowed program, so double-clicking it does not open a console window.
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

## Fixes in v0.8.1

- **Start and Stop buttons are visible and work.** The scroll content used a fixed 900 px width, so the right-aligned buttons were drawn outside the visible panel. Cards now use the available width, and the buttons stay visible at the default size and the minimum window size.
- **Dark theme is enforced.** The app sets egui's dark theme explicitly, so a light Windows theme cannot override it.
- **Sidebar footer is readable.** It shows `Profile: profile.toml`; hover shows the full profile and settings folder.
- **Errors replace stale success messages.** A failed enrollment or action now clears the previous green status line.
- **Device pickers align.** Input and output combo boxes share a two-column grid.
- **Cards and tips fit small windows.** Card borders fill the content width, the device tip wraps, and the profile card hides the long file path (hover shows it).
- **Tab switches clear old messages.** Status and error text from one tab does not follow you to another tab.

## Validation

Manual check of the fixed build on Linux with Wine (a Windows compatibility layer) and virtual audio devices:

- **No-terminal launch:** launching with no arguments opened only the app window; no console window appeared.
- **Start/Stop with live audio:** virtual input and output streams opened, the telemetry updated, and Bypass, Presence, This is me, Not me, Reset noise floor, and Save and apply worked. Stop closed the daemon cleanly.
- **Device pickers:** both pickers listed devices, closed after selection, and saved the names to `settings.toml`.
- **Enrollment:** a missing device showed only the red error. With virtual audio, the 20-second progress bar completed, `profile.toml` was saved, and the app warned that 0 voiced frames were learned. Real speech training was not tested.
- **Uninstall Yes/No/Cancel:** the dialog appeared with No selected by default. Cancel changed nothing. No kept the program files and removed registration. Yes removed the install folder after exit, removed registration and the temporary cleanup script, and kept the user profile. Wine has no working PowerShell script engine, so a native stand-in ran the cleanup script.
- **Setup EXE:** `--help`, silent install, `/NOUI` console prompts, cancel, automatic console fallback, and the wizard-result completion dialog worked. The WinForms wizard window itself did not render because Wine lacks real PowerShell and .NET WinForms.

Not verified on physical Windows: WASAPI audio with a real microphone, real voice-profile training, shortcut creation by PowerShell, and the graphical WinForms setup window.

Automated checks:

- Linux tests: 63 main tests and 6 setup tests pass.
- Windows target checks: default, `gui`, and `tray` pass with no warnings.
- The GitHub Actions release workflow runs the default and tray test suites on `windows-latest`, builds and packages the assets, smoke-tests setup and uninstall variants, and publishes the release with `SHA256SUMS.txt` and per-asset `.sha256` files.

## History

v0.8.1 builds on v0.8.0. v0.8.0 turned the Windows app into a native Rust desktop application with no terminal, added optional program-folder removal on uninstall (Yes/No/Cancel), and added Windows-native setup and uninstall integration. v0.8.0 followed v0.7.0 (the first published release after v0.5.0, which included all v0.6.0 work).

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.8.1-windows-x64-setup.exe` | Per-user setup EXE with the graphical folder-picker wizard; installs the full native desktop app build. |
| `microphone-utilities-v0.8.1-windows-x64-tray.zip` | Portable build with the native app and tray menu. |
| `microphone-utilities-v0.8.1-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for the three release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The release workflow verifies the setup payload checksum and that the installed executable reports v0.8.1.
- This is still the DSP + enrolled-profile design, not a neural model. See the README for honest expectations and limitations.
