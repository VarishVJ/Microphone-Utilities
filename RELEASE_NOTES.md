# Microphone Utilities v0.9.1

**v0.9.1 adds a standard Windows MSI installer built with WiX Toolset 7.0.1.** The installer is per-user, uses the modern Windows 11 File Explorer folder picker on **Browse...**, creates a Start Menu shortcut plus an optional Desktop shortcut, registers in **Installed apps** with a clean uninstaller, and accepts the WiX v7 OSMF EULA in the project file so automated builds do not hang. The release workflow now also runs when a `v*` release tag is pushed. The app itself (audio processing, profiles, desktop app, tray helper, startup modes, updater) is unchanged from v0.9.0.

## Download and install (Windows 10/11 x64)

1. Download **`microphone-utilities-v0.9.1-windows-x64.msi`** from the assets below.
2. Verify the checksum if you want (see [Checksums](#checksums)).
3. Double-click the `.msi`. No administrator rights are needed.
4. Follow the standard installer wizard:
   - **Welcome** → **Next**
   - **License Agreement**: read the GPL-3.0 license, tick **I accept the terms in the License Agreement**, click **Next**
   - **Destination Folder**: accept the default or click **Browse...** to open the native Windows 11 File Explorer folder picker (Quick Access, address bar, and **New folder** are available there). Tick **Create a Desktop shortcut** if you want a Desktop shortcut; a Start Menu shortcut is always created. Click **Next**.
   - **Ready to Install** → **Install** → **Finish**.
5. Launch **Microphone Utilities** from the Start Menu or Desktop shortcut.

### Why per-user (LocalAppData) instead of `C:\Program Files`

The default path is `%LOCALAPPDATA%\Programs\Microphone Utilities` (normally `C:\Users\<you>\AppData\Local\Programs\Microphone Utilities`). That matches the app's design:

- settings, voice profiles, feature state, and learned noise profiles live in `%APPDATA%`,
- **Start with Windows** is a per-user HKCU Run entry and hidden launcher,
- the built-in updater replaces `microphone-utilities.exe` in the user's own install folder.

A per-machine `C:\Program Files` install would require UAC elevation for installation, self-updates, and some auto-start operations. The per-user MSI needs no admin rights, is registered in the current user's **Installed apps** (Add or Remove Programs), and supports clean upgrades (newer versions replace older ones; downgrades are blocked).

### Uninstall

Use **Settings → Apps → Installed apps → Microphone Utilities → Uninstall**, or run:

```powershell
msiexec /x .\microphone-utilities-v0.9.1-windows-x64.msi /qn /norestart
```

Uninstall removes the installed files (`microphone-utilities.exe`, `README.md`, `LICENSE`), the Start Menu shortcut, the Desktop shortcut (if created), and the Installed apps entry. Your voice profile, settings, feature state, and noise profiles in `%APPDATA%` are kept.

### Silent / scripted install

```powershell
msiexec /i .\microphone-utilities-v0.9.1-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v0.9.1-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v0.9.1-windows-x64.msi /qn /norestart
```

- `INSTALLFOLDER=<path>` sets a custom install folder in silent mode.
- `DESKTOP_SHORTCUT=1` creates the Desktop shortcut (default is `0`; the checkbox on the wizard page sets it).
- The legacy self-extracting **setup EXE** (`microphone-utilities-v0.9.1-windows-x64-setup.exe`) and portable zips are still included in the assets for users who prefer them.

## What changed in v0.9.1

### WiX v7 MSI installer

- `installer/MicrophoneUtilities.wixproj` — modern SDK-style project using `WixToolset.Sdk/7.0.1`, `WixToolset.UI.wixext/7.0.1`, and the WiX v4+ schema `http://wixtoolset.org/schemas/v4/wxs`. It sets `<AcceptEula>wix7</AcceptEula>` so automated builds explicitly accept the WiX v7 OSMF EULA and do not wait for input.
- `installer/MicrophoneUtilities.wxs` — per-user MSI (`Scope="perUser"`), UpgradeCode, `MajorUpgrade` (older versions are replaced; newer-version downgrade is blocked), embedded CAB, default `%LOCALAPPDATA%\Programs\Microphone Utilities`, app executable + README + LICENSE, Start Menu shortcut, conditional Desktop shortcut (`DESKTOP_SHORTCUT = 1`), ARP metadata (`ARPNOMODIFY`, project URL, product/version/publisher), and the folder-picker custom action.
- `installer/UI.wxs` — custom WixUI dialog set based on `WixUI_InstallDir`, retaining the standard Welcome, License, VerifyReady, Progress, Exit, maintenance, and error dialogs from `WixToolset.UI.wixext`. The destination page is a custom `MuInstallDirDlg` with **Browse...**, the Desktop shortcut checkbox, and the standard path validation (`WixUIValidatePath_X64` + `InvalidDirDlg`). The legacy folder-tree `BrowseDlg` is not included in the MSI.
- `installer/customaction/BrowseFolder.c` — small C custom action DLL (`MuBrowseForFolder`) that opens `IFileOpenDialog` with `FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR`: the native modern Windows 11 File Explorer folder picker with Quick Access, address bar, and New folder. It reads the directory property named by `WIXUI_INSTALLDIR` (`INSTALLFOLDER`) and writes the selected folder back to that property, matching the stock WixUI contract. The DLL is compiled during the build from source; no binary is committed.
- `installer/License.rtf` — GPL-3.0 license text in RTF for the wizard's License Agreement page.

### Build and automation

- `scripts/build-wix-installer.ps1` — local/CI build helper: reads the version from `Cargo.toml` (or `-Version`), locates MSVC with `vswhere.exe`, compiles the custom action DLL to x64, and runs `dotnet build installer\MicrophoneUtilities.wixproj -c Release -p:Version=<v> -p:AcceptEula=wix7`. It prints the MSI path and SHA-256.
- `scripts/test-installer.ps1` — MSI verification helper used by CI and the release workflow: reads the MSI tables with the Windows Installer COM API (custom destination dialog present, legacy `BrowseDlg` absent, `MuBrowseForFolder` DLL custom action (type 65: binary DLL + continue on error) + binary stream + Browse `DoAction`, per-user scope, `WIXUI_INSTALLDIR`, `DESKTOP_SHORTCUT` default, shortcut rows, conditional Desktop component), then performs silent install/uninstall cycles for the default per-user folder and for a custom folder + `DESKTOP_SHORTCUT=1`, checking files, Start Menu/Desktop shortcuts, Installed apps registration/version, `microphone-utilities.exe --version`, and cleanup.
- `scripts/package-release.ps1` — accepts optional `-Msi <path>` and includes `microphone-utilities-v<version>-windows-x64.msi` in the release assets, `SHA256SUMS.txt`, and its per-asset `.sha256` file.
- `.github/workflows/release.yml` — now triggers on pushes to `main`, pushes of tags matching `v*`, and manual dispatch. For a tag push it verifies the tag equals `v<Cargo.toml version>` before building. It installs .NET 8, builds the WiX v7 MSI, packages all assets, smoke-tests the setup EXE and the MSI (silent install/uninstall), and publishes the GitHub Release with the MSI, setup EXE, portable zips, and checksums.
- `.github/workflows/ci.yml` — new `installer` job on `windows-latest` that builds the tray release, builds the WiX v7 MSI, and runs `scripts/test-installer.ps1`, so the MSI build and silent install/uninstall are checked on pull requests before release.
- `Cargo.toml`, `Cargo.lock` — version bumped to `0.9.1`.

## Local Windows build (step by step)

Prerequisites: Rust stable on the MSVC toolchain, Visual Studio 2022 (or Build Tools) with the **Desktop development with C++** workload, and the .NET 8 SDK. WiX Toolset 7.0.1 is restored from NuGet as `WixToolset.Sdk` and `WixToolset.UI.wixext`; no separate WiX installation is required.

From a PowerShell prompt in the repository root:

```powershell
cargo build --release --locked --features tray
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\build-wix-installer.ps1 -Version 0.9.1
Get-FileHash .\target\wix\microphone-utilities-v0.9.1-windows-x64.msi -Algorithm SHA256
```

Optional local checks:

```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File .\scripts\test-installer.ps1 -Msi .\target\wix\microphone-utilities-v0.9.1-windows-x64.msi -Version 0.9.1
```

To run the steps without the helper script, open **x64 Native Tools Command Prompt for VS 2022** and compile the custom action:

```bat
cd /d C:\path\to\Microphone-Utilities
cl /nologo /LD /O2 /W4 /DUNICODE /D_UNICODE /Fe:installer\customaction\BrowseFolder.dll installer\customaction\BrowseFolder.c /link /NOLOGO ole32.lib msi.lib shell32.lib uuid.lib user32.lib
```

Then in PowerShell:

```powershell
cargo build --release --locked --features tray
dotnet build .\installer\MicrophoneUtilities.wixproj -c Release -p:Version=0.9.1 -p:AcceptEula=wix7
```

If you invoke the WiX CLI directly instead of MSBuild, add `-acceptEula wix7`; alternatively run `wix eula accept wix7` once on the machine. The `.wixproj` already contains `<AcceptEula>wix7</AcceptEula>` for MSBuild builds.

## Checksums

Each release asset has a matching `.sha256` file and all assets are listed in `SHA256SUMS.txt`. Verify the MSI from PowerShell with:

```powershell
Get-FileHash .\microphone-utilities-v0.9.1-windows-x64.msi -Algorithm SHA256
```

and compare the value with `microphone-utilities-v0.9.1-windows-x64.msi.sha256` or `SHA256SUMS.txt`. The exact MSI SHA-256 value is also printed in the release workflow log and shown with the release announcement.

## Validation

### Automated checks (GitHub Actions, windows-latest)

The release workflow runs these checks before it publishes the release:

- `cargo test --locked` and `cargo test --locked --features tray`.
- Builds the WiX v7 MSI with `WixToolset.Sdk/7.0.1` and `WixToolset.UI.wixext/7.0.1` using explicit `<AcceptEula>wix7</AcceptEula>` / `-acceptEula wix7`.
- Runs `scripts/test-installer.ps1`, which verifies:
  - `MuInstallDirDlg` exists and the legacy `BrowseDlg` does not;
  - `MuBrowseForFolder` is a type-1 custom action using binary `MuBrowseDll`, and the `Browse` button publishes `DoAction` `MuBrowseForFolder`;
  - per-user scope (`Scope="perUser"` / limited privileges, no `ALLUSERS=1`), `WIXUI_INSTALLDIR=INSTALLFOLDER`, `DESKTOP_SHORTCUT=0` default, product name/version, Start Menu shortcut row, Desktop shortcut row and `DESKTOP_SHORTCUT` component condition;
  - default silent install to `%LOCALAPPDATA%\Programs\Microphone Utilities`: files present, Start Menu shortcut present, no Desktop shortcut, Installed apps entry with correct `DisplayVersion` and non-empty `UninstallString`, installed `--version` reports `0.9.1`;
  - uninstall removes the install folder, shortcuts, and Installed apps entry;
  - custom-folder silent install with `INSTALLFOLDER` and `DESKTOP_SHORTCUT=1`: files in the custom folder, Desktop and Start Menu shortcuts present, default folder not created, then clean uninstall.
- Existing smoke tests for the legacy setup EXE and its uninstallers still run and pass.

### Local validation before publish

- WiX Toolset 7.0.1 compile and link of `installer/MicrophoneUtilities.wxs` + `installer/UI.wxs` (including the UI extension and `WixUIValidatePath_X64` reference) succeeded with no warnings on Linux via the cross-platform WiX tool; MSI database creation itself requires Windows `msi.dll` and runs in GitHub Actions.
- `installer/customaction/BrowseFolder.c` compiled cleanly with `-Wall -Wextra` to an x64 DLL exporting `MuBrowseForFolder`.
- PowerShell scripts parse without syntax errors; workflow YAML parses; XML files are well-formed.

### Not verified automatically

- The visual appearance of the modern Explorer folder picker and clicking through Quick Access, the address bar, or **New folder** cannot be automated in this headless environment. The dialog is implemented with `IFileOpenDialog` + `FOS_PICKFOLDERS` and compiled into the MSI; please confirm it on a physical Windows 11 desktop when you first click **Browse...**.
- Physical Windows audio and the rest of the app UI are unchanged from v0.9.0. Voice profiles, settings, and feature state are not touched by the MSI.

## History

v0.9.1 builds on v0.9.0 (custom titlebar, themes, Settings, tray helper, startup modes, redesigned setup wizard), v0.8.1 (desktop fixes), v0.8.0 (native desktop app, optional uninstall folder removal), v0.7.0 (first native UI, setup wizard, reliable uninstall, release automation), and v0.6.0 (automatic updates and timing controls). Audio DSP, profile format, IPC, and update mechanics are unchanged in v0.9.1.

## Assets

| Asset | Description |
| --- | --- |
| `microphone-utilities-v0.9.1-windows-x64.msi` | **New:** per-user WiX v7 MSI installer with standard wizard, modern Explorer folder picker, Start Menu + optional Desktop shortcut, Installed apps registration, and clean uninstall. |
| `microphone-utilities-v0.9.1-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the WinForms wizard (install folder, shortcuts, Start with Windows mode); installs the full native desktop app build. |
| `microphone-utilities-v0.9.1-windows-x64-tray.zip` | Portable build with the native app, tray helper, and core processor. |
| `microphone-utilities-v0.9.1-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `SHA256SUMS.txt` | SHA-256 hashes for all release assets. |
| `*.sha256` | One SHA-256 file per release asset. |

## Notes

- The MSI and the setup EXE both install for the current user without admin rights and use the same app payload (`microphone-utilities.exe` from the tray release, plus `README.md` and `LICENSE`).
- The MSI does not create a Start with Windows entry; set it in the app's **Settings** tab after installation (the legacy setup EXE can still choose a startup mode during setup).
- This is still the DSP + enrolled-profile design, not a neural speaker-isolation model. See the README for honest expectations and limitations.
