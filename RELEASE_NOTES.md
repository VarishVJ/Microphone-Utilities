# Microphone Utilities v1.2.3

**v1.2.3 is a correctness and reliability release. It fixes many paths that were broken in v1.2.2 and earlier: stopping the processor without `ipc-control`, the portable ZIP update checksum re-check, setup EXE install-kind reporting, autostart mode, uninstall cleanup, enrollment geometry, settings cleanup, CSV output, the models test, NOT ME scoring, and the offline start fade. The update safety checks and the checksum files are kept, and the version/docs/test counts are consistent again.**

## Install

1. Download **`microphone-utilities-v1.2.3-windows-x64-setup.exe`** for the self-extracting windowed setup (install folder, Start Menu/Desktop shortcuts, Start with Windows mode, generated uninstallers). The install is per-user and needs no administrator rights.
2. Or download **`microphone-utilities-v1.2.3-windows-x64.msi`** from the assets below and double-click it. The MSI is **per-user**, installs under `%LOCALAPPDATA%\Programs\Microphone Utilities`, and creates a Start Menu shortcut plus an optional Desktop shortcut.
3. Or download **`microphone-utilities-v1.2.3-windows-x64.zip`** and extract it anywhere for a portable copy with no install.
4. Open **Microphone Utilities**. On first launch it asks for your setup: **Full app**, **Tray only**, or **Background processor only**. **Tray only** and **Background processor only** start the background processor immediately. You can change this later with **Change setup...** on the Features page; keys 1/2/3 also choose the option.

Upgrading from v1.2.2 is automatic: the MSI or setup EXE replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`. If you use the portable ZIP, replace the EXE in its folder yourself.

## What was broken and why (defects fixed in v1.2.3)

- **Stop, Restart, update, and uninstall did not work when `ipc-control` was not installed.** Every stop path sent an IPC `quit` command, but IPC is an optional feature. With it off or removed there was no working stop path, so the tray/GUI Stop button failed and update/uninstall could fail or time out waiting for the processor to exit. **Fix:** all of them now use one shared helper (`ipc::stop_processor`): it tries IPC `quit` when available, always writes a local `processor.stop` request file beside the profile, and waits for the single-instance mutex. The processor control loop checks that file each tick (about 250 ms) and exits. Removing `ipc-control` now stops only live IPC control; the processor keeps running.
- **The portable ZIP updater could fail its own pre-swap checksum check.** The updater stored the downloaded ZIP's SHA-256 in `pending.json`, but the swap helper re-hashed the extracted `microphone-utilities.exe` before replacing the app. The two hashes could never match, so a portable update could download correctly and then be rejected (or compare the wrong thing). **Fix:** the updater now verifies the extracted EXE against the ZIP's inner `SHA256SUMS.txt` when present and stores the EXE's own SHA-256 in `pending.json`; the helper still re-hashes the staged EXE before the swap. The old staged `.exe`/`.msi` files are now cleaned up, and legacy `pending.json` entries with an empty `kind` are correctly recognized as MSI from the `.msi` file name.
- **`update install` stopped the processor even when there was no newer staged update, and a failed GUI stop gave up until restart.** The old GUI set `update_close_scheduled` after a stop failure, so automatic installs stopped trying until the app restarted. **Fix:** `update install` skips the stop step when nothing newer is staged; after a failed processor-stop attempt the GUI waits 5 s (`update_retry_after`) before retrying instead of giving up. A later scheduling error still shows once until the next manual **Install update now**.
- **Setup EXE copies were mislabeled by `info`.** The updater and doctor already treated any non-empty `.mu-install` marker as installed, so this was a classification bug, not a failed update check: the setup stub writes `<version>#<pid>-<nanos>` in `.mu-install`, but `classify_install_marker` only accepted an exact `"setup"` or `"msi"`, so `info` reported the generic `installed` kind instead of `setup`. **Fix:** `classify_install_marker` accepts the `<version>#...` marker and maps it to `setup`; doctor now reuses the same classifier. The uninstall cleanup script and the setup stub's fallback cleanup also stop processes whose executable path is inside the install folder, so files are not left locked.
- **Autostart could launch the wrong mode or forget its mode.** Forwarded bare `ui`/`run` arguments could survive into the hidden launcher and open a window instead of running background; a damaged/missing VBS wrapper lost whether the user chose Core or Tray. **Fix:** `launch_parts` strips bare `ui`/`run`; `autostart-mode.txt` is written/removed on install/uninstall and used as a fallback by `current_mode`.
- **Enrollment and labeling ignored the configured FFT/hop geometry.** `enroll`, `label`, and live loopback learning used the default 1024/256 geometry instead of the user's `fft_len`/`hop`, so a profile could mismatch live audio at Low or Ultra latency. **Fix:** they take `&Config` (`audio::enroll(..., &cfg, ...)`, `learn_from_wav_with_config`, loopback frames use configured `fft_len`/`hop`).
- **Settings export and `--reset` kept unknown keys**, `settings --json --check` did not print JSON, `bench` still ran after `offline-processing` was uninstalled, and `process --csv` mixed progress/output text into stdout for single files and folders. **Fix:** `Config::write_clean` drops unknown keys on reset/export (smoke-checked: `future_key` appears 0 times), `--json --check` prints the check lines then JSON, `bench` is gated by `offline-processing`, and `--csv` writes only CSV rows to stdout.
- **`models test` did not test the models on real audio features.** It built a synthetic band-power frame and reported OK even if the model would fail on speech/noise; `models info` also said it tested a "synthetic speech-like frame". **Fix:** the test now runs the real DSP feature extraction on deterministic 1.5 s, 16 kHz synthetic speech and room-noise signals and fails if separation thresholds are not met. Measured: speaker voice probability 0.706 (speech) vs 0.113 (noise), mean mask 0.654 vs 0.142; VAD 0.673 vs 0.114; 90 frames each; JSON `separated: true`, `ok: true`.
- **NOT ME scoring did not use the not-me reference sharply enough.** The old spectral score treated own-voice fit and not-me evidence in a way that left a labeled other voice/TV too close to the decision boundary. The old with-not-me formula compared `x_not - x_me - 0.25` with slope 3 and did not multiply by the own-voice fit, so a labeled other voice/TV could still score generously. **Fix:** with not-me data, `spectral = sigmoid((1.5 - x_me)/0.24) * sigmoid((x_not - x_me + 0.05) * 8.0)` and band likeness uses `sigmoid((llr + 0.2) * 3.0)`. On the synthetic fixtures, a profile trained on Voice A with NOT ME data now scores own voice median 0.807 (p10 0.387, p90 0.920) and TV median 0.040 (p10 0.005, p90 0.486), quality 81/100 "excellent" (self 0.99, not-me 0.01); regression test `not_me_labels_keep_own_voice_high_and_reject_other_voice` added.
- **Offline WAV output faded in at the start.** The `fft_len - hop` pre-roll was real zero padding processed through the normal analysis path, which polluted the adaptive noise floor and profile state before the first real speech frame, so the opening frames were ducked. **Fix:** offline `process` and `bench` zero the pre-roll and process discarded boundary frames with `Processor::process_frame_preroll`, which uses the synthesis path (overlap-add + limiter) then restores all adaptive analysis state (noise floor, RMS window, band gates, smoothing, pitch hold, profile/ML state, frame counters). Regression test `process_wav_does_not_fade_in_the_start` added.
- **IPC, debug capture, loopback, and GUI edge cases:** `SwitchProfile` replied `ok` even when the named profile failed to load (now validated with `profiles::load_named` before replying); error-prefixed replies were treated as success (now errors); `ReloadSettings` did not start loopback when newly enabled (now spawns it); debug raw WAVs captured post-AEC audio instead of the raw microphone (now a pre-AEC `raw_accum` buffer); the loopback bit-depth log used the wrong value (now `state.bits`); legacy shortcut migration ran on every window open (now once via `legacy-shortcuts.migrated` with a bounded child wait); stale stop requests are cleared when a processor starts (`StopRequestGuard`), and the tray helper exits after `tray-ui` is uninstalled.
- **Stale docs, counts, and version text.** Doctor has 16 checks total, but the 16th (`ipc-live`) runs only when `ipc.token` exists (15 printed otherwise); docs now say so. The stale "8 s" debug-ring text was checked against the code (20 s ring) and docs/CLI wording for `models test` was corrected. Version numbers are bumped together in `Cargo.toml`, `Cargo.lock`, the WiX project, README assets/commands, this file, the issue template, and the web preview (`1.2.3`, next `1.2.4`). Test counts updated to 161 main + 11 setup (4 ignored).

## Update safety checks (in plain words)

1. **Downloads are HTTPS-only.** The updater runs `curl.exe` with `--fail`, a maximum file size, and an HTTPS GitHub release URL.
2. **The checksum file is required.** It downloads the release's `SHA256SUMS.txt` and requires a matching SHA-256 line for the exact asset name; a missing line or missing file stops the update.
3. **The downloaded file is hashed before staging.** PowerShell `Get-FileHash` computes the downloaded ZIP or MSI hash and compares it with `SHA256SUMS.txt`; a mismatch discards the download.
4. **The portable ZIP has a second check inside.** When the ZIP contains `SHA256SUMS.txt` (our release ZIPs do), the extracted `microphone-utilities.exe` is also hashed and compared with that inner file before staging.
5. **The staged file's own hash is saved.** `pending.json` stores the SHA-256 of the actual staged payload: the extracted EXE for a portable ZIP (not the ZIP hash) or the MSI for an installed copy.
6. **The swap helper re-checks right before the swap.** Before running `msiexec` or copying the EXE, the hidden PowerShell helper hashes the staged file again and compares it with the stored hash. On a mismatch it logs `staged update checksum mismatch`, deletes the staged file and `pending.json`, releases the lock, and exits without installing anything. This catches tampering or bit rot after the download check.
7. **The swap waits and retries.** The helper waits for running Microphone Utilities processes to exit and retries the copy if the file is still busy. MSI exit codes 0, 3010, and 1641 count as success.
8. **Old staged files are removed** after a successful stage so stale EXE/MSI files cannot be picked up later.
9. **Nothing above was removed.** The checksum check, the inner ZIP check, the pre-swap re-check, and the publishing of `SHA256SUMS.txt` plus one `.sha256` per asset all remain.

## Verification (actual results from this release cycle)

- **Linux tests:** `cargo test --locked` passed: **161 main tests + 11 `mu-setup` tests, 0 failed, 4 ignored diagnostic tests**.
- **Windows cross-target check:** `cargo check --locked --target x86_64-pc-windows-gnu --features tray --bins --tests` passed (compile check only; includes the Windows GUI/tray/setup code paths).
- **Training check:** `python3 scripts/train_ai_models.py --check` passed.
- **Web preview syntax:** `node --check web-test/*.js` passed; preview version constants/title/self-test expectations updated to 1.2.3 / 1.2.4.
- **Models test:** speaker speech `voice_prob=0.706`, `mask_mean=0.654`; noise `voice_prob=0.113`, `mask_mean=0.142`; VAD speech `0.673`, noise `0.114`; 90 speech and 90 noise frames; JSON `separated: true`, `ok: true`.
- **Profile scoring with NOT ME:** own voice median 0.807 (p10 0.387, p90 0.920); TV median 0.040 (p10 0.005, p90 0.486); quality 81/100 "excellent" (self 0.99, not-me 0.01).
- **Benchmark (`bench --dir fixtures --json`, debug build):** `speech-a-room` generic ΔSI-SDR +2.40 dB, ΔSNR +2.53 dB, STOI 0.836; enrolled +1.03 dB, +1.72 dB, 0.832. `speech-a-white` generic +1.98 dB, +2.09 dB, 0.921; enrolled +0.68 dB, +1.25 dB, 0.918. `speech-b-tv` generic +0.79 dB, +1.67 dB, 0.660; enrolled +1.41 dB, +2.55 dB, 0.679. Noise-only suppression 10.22 dB (room) and 3.32 dB (TV). Frame cost 415-481 µs/frame (~2.6-3.1% of one core).
- **CLI smoke checks:** `info` reports portable/development; `settings --json --check` prints PASS + JSON including `setup_choice`; `--reset` and `--export` drop unknown `future_key` (0 hits); `process --csv` prints clean CSV rows for a single file and a folder; `bench` fails with a clear feature-not-installed error when `offline-processing` is uninstalled; `doctor` reports 12 passed / 3 warnings / 0 failed (15 checks without a token; the 16th `ipc-live` check appears when `ipc.token` exists); `models test` prints PASS with separation values above; `profile score` shows own median 0.807 vs TV 0.040.
- **Not verified here (no native Windows runtime in this environment):** the native Windows GUI window, tray icon/menu, MSI and setup wizard visuals, WASAPI audio, Start with Windows on a real logon, the PowerShell update swap helper, and the release-workflow Windows smoke tests were not run interactively here. They are compile-checked for Windows and covered by unit tests where possible; the release workflow runs the MSI and setup EXE smoke tests on Windows. Check the GitHub release assets and checksums after the workflow finishes.

## Verify downloads

```powershell
Get-FileHash .\microphone-utilities-v1.2.3-windows-x64-setup.exe -Algorithm SHA256
Get-FileHash .\microphone-utilities-v1.2.3-windows-x64.msi -Algorithm SHA256
Get-FileHash .\microphone-utilities-v1.2.3-windows-x64.zip -Algorithm SHA256
```

Compare the values with `microphone-utilities-v1.2.3-windows-x64-setup.exe.sha256`, `microphone-utilities-v1.2.3-windows-x64.msi.sha256`, `microphone-utilities-v1.2.3-windows-x64.zip.sha256`, or `SHA256SUMS.txt`.

## Silent install examples

```powershell
# Setup EXE (per-user, silent)
.\microphone-utilities-v1.2.3-windows-x64-setup.exe /S /DIR="$env:LOCALAPPDATA\Programs\Microphone Utilities" /STARTUP=core /NODESKTOP

# MSI (per-user, silent)
msiexec /i .\microphone-utilities-v1.2.3-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.2.3-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v1.2.3-windows-x64.msi /qn /norestart
```

## Assets

| Asset | Purpose |
| --- | --- |
| `microphone-utilities-v1.2.3-windows-x64-setup.exe` | Self-extracting windowed setup EXE (per-user install, shortcuts, Start with Windows mode, generated uninstallers, silent flags). |
| `microphone-utilities-v1.2.3-windows-x64.msi` | Per-user WiX v7 MSI installer. Also used by the built-in updater for installed copies. |
| `microphone-utilities-v1.2.3-windows-x64.zip` | Portable full app (window + tray) with README, LICENSE, THIRD_PARTY.md, and inner checksums. |
| `microphone-utilities-v1.2.3-windows-x64-setup.exe.sha256`, `microphone-utilities-v1.2.3-windows-x64.msi.sha256`, `microphone-utilities-v1.2.3-windows-x64.zip.sha256`, `SHA256SUMS.txt` | Per-asset and combined SHA-256 checksums. |

---

# Microphone Utilities v1.2.2

**v1.2.2 is the neural and core-process reliability release, with the setup EXE back and 100+ additional improvements.** It retrains both neural models on real DSP features from the fixtures, makes the neural stages safe for your own voice, fixes the background processor start path (first-run Tray/Background choices now start it immediately), restores the self-extracting `setup.exe`, and adds many CLI, DSP, audio, diagnostics, GUI, and packaging improvements.

## Install

1. Download **`microphone-utilities-v1.2.2-windows-x64-setup.exe`** for the self-extracting windowed setup (install folder, Start Menu/Desktop shortcuts, Start with Windows mode, generated uninstallers). The install is per-user and needs no administrator rights.
2. Or download **`microphone-utilities-v1.2.2-windows-x64.msi`** from the assets below and double-click it. The MSI is **per-user**, installs under `%LOCALAPPDATA%\Programs\Microphone Utilities`, and creates a Start Menu shortcut plus an optional Desktop shortcut.
3. Or download **`microphone-utilities-v1.2.2-windows-x64.zip`** and extract it anywhere for a portable copy with no install.
4. Open **Microphone Utilities**. On first launch it asks for your setup: **Full app** (window, tray, and every feature), **Tray only** (tray controls and the core; extra modules stay off), or **Background processor only** (no tray or extra modules). **Tray only** and **Background processor only** now start the background processor immediately. You can change this later with **Change setup...** on the Features page; keys 1/2/3 also choose the option.

Upgrading from v1.2.1 is automatic: the MSI or setup EXE replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`. The setup question appears once after the upgrade; pick **Full app** to keep everything as it was.

## What changed in v1.2.2

### Neural isolation and neural VAD now work on real speech

- **Both built-in models were retrained on real DSP features** taken from the audio fixtures (clean speech, room/TV/white/pink noise, calibrated 12/8/4 dB SNR mixes) instead of synthetic band-power samples. The old models scored room noise like speech and scored `speech-b-tv-noisy` at 0.00, which suppressed the user's own voice when `--ml`/`--neural-vad` were on.
- **New topologies:** `speaker_mask.muml` is 30 -> 32 -> 25 (ReLU hidden, sigmoid output, 2,026 bytes) and `vad.muml` is 30 -> 24 -> 1 (882 bytes), still in the same CRC-32-checked `MUML1` format.
- **Safe blending:** the neural voice probability now only attenuates non-voice frames (it can lower `raw_prob` for noise but never raises another speaker or TV over the enrolled-profile decision), and neural VAD scales the DSP VAD by `0.35 + 0.65 * p` instead of replacing it. With neural stages on, own-voice output on the clean fixture is within about 0.7 dB of the DSP-only level and room noise stays suppressed.
- **Fixture results:** room noise `noise-room.wav` now has mean neural probability/VAD around 0.1; speech fixtures (`speech-a-room-clean`, `speech-a-room-noisy`, `speech-a-white-noisy`, `speech-b-tv-noisy`) score high on active frames, including `speech-b-tv-noisy` which was 0.00 before.
- **New tests:** real-fixture neural separation test (`neural_models_separate_real_speech_from_room_noise`) and a DSP regression test for own-voice preservation and noise reduction when neural stages are enabled.
- **Training script rewritten** (`scripts/train_ai_models.py`, Python standard library only): exact replica of the live feature pipeline, real-fixture dataset with noise mixing, deterministic mini-batch Adam training, int8 quantization, and a `--check` mode that evaluates the models on every fixture.

### Core background processor start fixed

- **First-run Tray/Background choices now start the processor immediately.** Before, choosing "Background processor only" or "Tray only" saved the feature set but left no processor running when the window closed, so nothing processed audio.
- **Start processor no longer requires the optional `ipc-control` feature.** IPC only enables live control; the audio engine starts without it.
- **Longer startup wait:** the GUI and tray helper wait up to 12 s (was 4 s) for a new processor, and tray failure messages include the recent daemon log tail. The tray helper waits up to 8 s (was 3 s) for its own instance.
- **`--daemon` works on Linux/macOS too:** it starts a background child in a new process group with null or log-file stdio instead of running in the foreground, so the GUI/tray start path no longer hangs on non-Windows.
- **Tray helper additions:** a **Restart processor** menu item and the daemon log path in the tooltip. The Home page shows a running/stopped badge, Start/Stop tooltips, and a hint that the processor runs without Live IPC control.

### Setup EXE restored

- **`src/bin/mu-setup.rs` is back** as the self-extracting setup stub (MUPK0001 payload, CRC validation, `/S`, `/DIR=`, `/STARTUP=off|core|tray`, `/DESKTOP`, `/STARTMENU`, `/NOADDREMOVE`, `/NOAUTOSTART`, `/NOUI`, generated `uninstall.cmd`/`uninstall.ps1`) with its 11 unit tests.
- **Release assets now include `microphone-utilities-v1.2.2-windows-x64-setup.exe`** (plus `.sha256`) next to the MSI, the portable ZIP, their `.sha256` files, and `SHA256SUMS.txt`. The Windows workflow builds the stub, packages the setup EXE, and smoke-tests silent install/uninstall, folder refusals, shortcuts, and startup modes.
- Winget/Scoop manifests and separate tray/lean ZIPs remain removed.

### 100+ additional fixes and improvements

The full checklist is in [TODO.md](TODO.md). Highlights:

- **CLI and diagnostics:** `info [--json]`, `noise status|reset`, `models info|test`, `profile score DIR --csv`, `profile compare A B`, `settings --path|--export|--import|--reset`, `features list --json|explain|audit|recommend --json`, `bench --csv`, `process --recursive|--csv`, global `--quiet`, and new `doctor` checks (daemon log, profile-directory writability, latency geometry, auto-start state, live IPC ping, debug snippet summary).
- **IPC:** `ping`, `version`, `latency`, `features-list`, `help`, `reload`/`reload-settings`, and explicit `bypass on|off`.
- **Audio and profiles:** profile quality score/grade, 24/32-bit PCM WAV regression test, float WAV sanitization, noise-profile backups and corrupt-file recovery, noise-profile export/import/clear helpers, AEC double-talk/weight-energy telemetry, far-end ring stats, silent-enrollment rejection, resampler tail flush, recursive batch processing, batch CSV, and a 3 s live-stream stall watchdog.
- **Benchmark:** frame-time percentiles (p50/p95/max), noise-only attenuation rows, CSV output, and hardened synthetic fixture clamps.
- **GUI and tray:** Home isolation timeline (voice probability, VAD, gain), quick presets (Noisy room, Other voices or TV, Quiet room), Features search/filter with Install all and Remove optional, profile quality score on Calibration/About, Tools and diagnostics card (open data folder, open daemon log, copy diagnostics summary, reset sound settings, reduce motion), pending update info, F1 keyboard-shortcuts overlay, and English/Spanish/German strings for all new UI text.

## Verification

- Linux tests: `cargo test --locked` passed (155 main tests + 11 `mu-setup` tests; 4 ignored diagnostic tests).
- Windows cross-target check: `cargo check --locked --features tray --target x86_64-pc-windows-gnu --bins --tests` passed.
- Neural fixtures: real-fixture neural regression tests pass (room noise mean probability/VAD about 0.1; speech fixtures high; own-voice delta -0.64 dB with neural on).
- Setup stub tests: `cargo test --locked --bin mu-setup` passed (11 passed).
- **Not verified here:** the Windows GUI, installer windows, setup wizard, tray interaction, WASAPI audio, and first-run auto-start were compile-checked on Linux for the Windows target, not viewed or run on a Windows desktop. The setup EXE, MSI, and ZIP packaging and the Windows smoke tests run in the release workflow; check the release artifacts on Windows if anything looks wrong.

## Verify downloads

```powershell
Get-FileHash .\microphone-utilities-v1.2.2-windows-x64-setup.exe -Algorithm SHA256
Get-FileHash .\microphone-utilities-v1.2.2-windows-x64.msi -Algorithm SHA256
Get-FileHash .\microphone-utilities-v1.2.2-windows-x64.zip -Algorithm SHA256
```

Compare the values with `microphone-utilities-v1.2.2-windows-x64-setup.exe.sha256`, `microphone-utilities-v1.2.2-windows-x64.msi.sha256`, `microphone-utilities-v1.2.2-windows-x64.zip.sha256`, or `SHA256SUMS.txt`.

## Silent install examples

```powershell
# Setup EXE (per-user, silent)
.\microphone-utilities-v1.2.2-windows-x64-setup.exe /S /DIR="$env:LOCALAPPDATA\Programs\Microphone Utilities" /STARTUP=core /NODESKTOP

# MSI (per-user, silent)
msiexec /i .\microphone-utilities-v1.2.2-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.2.2-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v1.2.2-windows-x64.msi /qn /norestart
```

## Assets

| Asset | Purpose |
| --- | --- |
| `microphone-utilities-v1.2.2-windows-x64-setup.exe` | Self-extracting windowed setup EXE (per-user install, shortcuts, Start with Windows mode, generated uninstallers, silent flags). |
| `microphone-utilities-v1.2.2-windows-x64.msi` | Per-user WiX v7 MSI installer. Also used by the built-in updater for installed copies. |
| `microphone-utilities-v1.2.2-windows-x64.zip` | Portable full app (window + tray) with README, LICENSE, THIRD_PARTY.md, and inner checksums. |
| `*.sha256`, `SHA256SUMS.txt` | Per-asset (`...setup.exe.sha256`, `...windows-x64.msi.sha256`, `...windows-x64.zip.sha256`) and combined SHA-256 checksums. |

---

# Microphone Utilities v1.2.1

**v1.2.1 is the install, sharpness, and comfort release.** It replaces the extra downloads with one MSI and one portable ZIP, asks on first launch which setup you want, makes text sharp with a newer egui text engine, fixes the Alt+Tab icon color, makes middle-click autoscroll smooth, and makes the Monochrome theme follow the Windows light/dark theme with a true black or white accent.

## Install

1. Download **`microphone-utilities-v1.2.1-windows-x64.msi`** from the assets below and double-click it. The MSI is **per-user** (no administrator rights needed), installs under `%LOCALAPPDATA%\Programs\Microphone Utilities`, and creates a Start Menu shortcut plus an optional Desktop shortcut.
2. Or download **`microphone-utilities-v1.2.1-windows-x64.zip`** and extract it anywhere for a portable copy with no install.
3. Open **Microphone Utilities**. On first launch it asks for your setup: **Full app** (window, tray, and every feature), **Tray only** (tray controls and the core; extra modules stay off), or **Background processor only** (no tray or extra modules). You can change this later with **Change setup...** on the Features page.

Upgrading from v1.2.0 is automatic: the MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`. The setup question appears once after the upgrade; pick **Full app** to keep everything as it was.

## What changed in v1.2.1

### One installer and one portable ZIP

- **Release assets are now only the MSI, the portable ZIP, and checksums** (`SHA256SUMS.txt` plus one `.sha256` per asset). The `setup.exe`, the separate `-tray.zip` and `-lean.zip` downloads, and the winget/Scoop manifest assets are gone.
- **One executable does all modes.** The MSI and ZIP both contain the full app (window + tray). The "other versions" are now a first-run choice inside the app, saved as `setup_choice` in `settings.toml`:
  - **Full app** installs every feature.
  - **Tray only** keeps voice isolation, live IPC control, system tray controls, and logon auto-start, turns on minimize-to-tray, and turns the extra modules off until you add them on the Features page.
  - **Background processor only** keeps voice isolation, live IPC control, and auto-start, and turns off the tray icon and extra modules.
- **The MSI Destination Folder page** now notes that this choice appears on first launch.
- **The built-in updater** downloads the single `...-windows-x64.zip` asset for portable copies (MSI installs still update through the MSI).
- `mu-setup.exe` and the self-extracting setup bundle code were removed.

### Sharper text

- **Upgraded the window renderer from egui/eframe 0.31 to 0.34.3.** egui 0.34 replaced the old `ab_glyph` grayscale rasterizer with **Skrifa + vello_cpu**, which uses real font hinting. The previous engine had no hinting and no ClearType, so small Segoe UI text always looked soft on Windows. Font hinting is on by default in 0.34 and stays on.
- Text still snaps to whole physical pixels (`round_text_to_pixels = true`), and MSAA, depth, and stencil buffers are explicitly off so nothing softens the font atlas.
- The app stays per-monitor DPI aware (winit default on Windows), so Windows does not bitmap-stretch the window at 125% or 150%.
- Known limit: without a custom ClearType filter, glyph edges are grayscale-antialiased, not subpixel-antialiased. If text still looks soft, check that Windows "Fix scaling for apps" compatibility overrides and NVIDIA FXAA are off for the executable.

### Alt+Tab and taskbar icon now follow the accent color

- **Root cause:** winit's icon update (used by egui's viewport icon command) only sets the small window icon (`ICON_SMALL`). Windows uses the large icon (`ICON_BIG`) for the Alt+Tab switcher and taskbar button, so it kept the old color.
- The app now builds tinted 64 px and 32 px icon bitmaps and writes both with `WM_SETICON` (`ICON_BIG` and `ICON_SMALL`) on startup and every time the accent or icon color changes. Alt+Tab, the taskbar button, and the window icon now use the same tinted artwork.

### Smooth, responsive middle-click autoscroll

- **Root cause 1:** autoscroll called `ui.scroll_with_delta`, which starts egui's 100-300 ms scroll animation on every frame. Each new delta moved a moving target, so the page lagged behind the pointer and looked choppy. Autoscroll now uses `scroll_with_delta_animation(..., ScrollAnimation::none())`, so the offset moves exactly with the pointer.
- **Root cause 2:** scroll speed was computed from egui's smoothed frame time and the page woke on a 16 ms timer, which Windows quantizes unevenly. Speed now uses the real egui frame-clock delta, and the window requests a repaint every frame while autoscrolling, so frames are paced by the display refresh.

### Monochrome theme and the new Black accent

- **Monochrome now uses a true black accent in light mode and a true white accent in dark mode** (it used mid grays before).
- **It changes live with Windows.** The app reads the Windows app theme (`AppsUseLightTheme`) every 2 seconds, in addition to egui theme events, and re-applies the palette when it changes. Switching Windows between light and dark mode updates the Monochrome window, controls, and preview cards within about 2 seconds.
- **New Black accent preset** (`#000000`) in Settings, next to Indigo, Blue, Teal, Green, Amber, Orange, Rose, Violet, and Monochrome. In dark themes a black accent is automatically lightened until text and buttons stay readable.

### Other changes

- `Config` gains `setup_choice` (default empty, normalized to `full`, `tray`, `core`, or empty in `Config::sanitize`).
- New localized setup strings in English, Spanish, and German.
- README, release checklist, known limitations, TODO, and agent notes updated for the new release model.

## Verification

- Linux tests: `cargo test --locked` passed (123 passed, 0 failed, 3 ignored). The 11 old setup-stub tests were removed with `src/bin/mu-setup.rs`.
- Windows cross-target check: `cargo check --locked --target x86_64-pc-windows-gnu --features tray --bins --tests` passed.
- **Not verified here:** the Windows GUI, installer windows, Alt+Tab/taskbar icon, text sharpness, autoscroll feel, and the first-run dialog were compile-checked on Linux for the Windows target, not viewed on a Windows desktop. Check them on a real Windows PC.

## Verify downloads

```powershell
Get-FileHash .\microphone-utilities-v1.2.1-windows-x64.msi -Algorithm SHA256
Get-FileHash .\microphone-utilities-v1.2.1-windows-x64.zip -Algorithm SHA256
```

Compare the values with `microphone-utilities-v1.2.1-windows-x64.msi.sha256`, `microphone-utilities-v1.2.1-windows-x64.zip.sha256`, or `SHA256SUMS.txt`.

## Silent install examples

```powershell
msiexec /i .\microphone-utilities-v1.2.1-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.2.1-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v1.2.1-windows-x64.msi /qn /norestart
```

## Assets

| Asset | Purpose |
| --- | --- |
| `microphone-utilities-v1.2.1-windows-x64.msi` | Per-user WiX v7 MSI installer. Also used by the built-in updater for installed copies. |
| `microphone-utilities-v1.2.1-windows-x64.zip` | Portable full app (window + tray) with README, LICENSE, THIRD_PARTY.md, and inner checksums. |
| `*.sha256`, `SHA256SUMS.txt` | Per-asset and combined SHA-256 checksums. |

---

# Microphone Utilities v1.2.0

**v1.2.0 is the voice-isolation release.** It rebuilds the core isolation engine so that enrolling your voice actually separates it from other people, the TV, and background noise. It also adds diagnostics commands (`doctor`, `profile score`, `settings --check/--json`), live telemetry fields, and a browser preview with an Isolation Lab, a Diagnostics view, and an in-page self-test suite.

## Install

1. Download **`microphone-utilities-v1.2.0-windows-x64.msi`** from the assets below and double-click it. The MSI is **per-user** (no administrator rights needed), installs under `%LOCALAPPDATA%\Programs\Microphone Utilities`, and creates a Start Menu shortcut plus an optional Desktop shortcut.
2. Or download **`microphone-utilities-v1.2.0-windows-x64-setup.exe`** for the self-extracting windowed setup (install folder, shortcuts, Start with Windows mode).
3. Launch **Microphone Utilities** from the Start Menu, open **Calibration**, and enroll your voice (about 20 seconds). Label lookalike voices or your TV with **NOT ME** if you want sharper rejection.

Upgrading from an earlier version is automatic: the MSI replaces the older installed version and keeps your voice profile, settings, feature state, and noise profiles in `%APPDATA%`. Older profile files (`version = 0/1/2`) are migrated to the new schema v3 automatically on load. Profiles from v1.1.2 and older do not have per-band variance data, so **re-enroll or add a few ME / NOT ME labels after upgrading** to get the full benefit of the new scoring. Keep a backup with `microphone-utilities profile export backup.toml` if you want to be safe.

## Why isolation was broken in v1.1.2

The old engine had four root causes:

1. **Floor bug in the features:** every log-spaced band was floored at an absolute `1e-12`, so quiet bands all had the same value. Every sound became almost the same shape after normalization, and cosine similarity could not tell voices apart.
2. **Uncalibrated scoring:** cosine similarity has no scale or noise model, so there was no meaningful pass/fail threshold for "my voice".
3. **Linear SNR VAD:** the voice-activity curve needed more than 6 dB above the learned floor before speech counted as speech. In a real room (4-6 dB SNR) it collapsed to zero and the gate stayed closed.
4. **Frame gating with an untrained profile:** without a trained profile the gate still applied voice probabilities, which pumped and chopped ordinary speech. And the noise floor was learned from frames that already contained speech, so the band gates closed on the user's own formants.

## What changed in v1.2.0

### Isolation engine (core rewrite)

- **Features relative to the frame peak:** each of the 64 log-spaced bands is floored 40 dB below the loudest band of the same frame, never at an absolute constant. Silent bands no longer dominate the vector.
- **Active-envelope normalization:** the z-score is computed only over bands within 25 dB of the frame peak; quieter bands collapse to a fixed low value. The same voice therefore looks nearly the same in a noisy room as in a quiet one.
- **Per-band variance model:** the profile now tracks `me_var` and `not_me_var` (schema v3). Distance to the enrolled speaker is normalized by the speaker's own spread.
- **Calibrated distance scoring:** own-voice frames sit near one sigma from their centroid. The score is a sigmoid of the standardized distance; when `not-me` data exists, the two standardized distances are compared with a bias against ambiguous audio. No more raw cosine similarity.
- **Pitch gate:** in-range pitch passes (factor 1.0), out-of-range pitch falls off exponentially from 0.06, and missing pitch stays at 0.80 so unvoiced consonants are not cut. A 120 ms pitch hold bridges short unvoiced gaps, and a pitch-continuity guard keeps using your last in-range pitch for scoring for up to 120 ms when a competing sound (TV) wins the pitch detector; a voice that never produces an in-range pitch is still rejected.
- **Better pitch detector:** unbiased energy-normalized autocorrelation with O(1) incremental energies, "smallest strong peak" selection to avoid octave-down errors, a lower 0.35 confidence threshold, and sub-sample parabolic interpolation.
- **Per-band profile isolation mask:** a 64-band likeness mask (mapped per FFT bin) ducks bands that do not match the enrolled voice and backs off to zero boost on a confident match, so formants stay intact. The mask opens fast (0.80) on voice and closes quickly (0.50) on non-voice.
- **Minimum-statistics noise floor:** a 1.5 s window of frame RMS values finds the quietest background level. Pauses set the floor; speech can never drag it up. Short streams only use real filled slots.
- **Noise learning guard:** the floor is never learned from a frame with an explicit in-range pitched voice, and per-band noise is only learned from frames near the floor. This fixes the old feedback loop where noisy speech trained the band gates to suppress the speaker.
- **dB-SNR VAD:** noise at the learned floor scores 0, 2 dB above it is fully open. A loud tonal pitched frame counts as voiced even without pauses.
- **Soft gate with one smoothing stage:** voiced probability maps through a smoothstep (confident voice passes at full level, non-voice is attenuated, transition is smooth). The frame gain target is `1 - isolation * (1 - gate)^2`: a confident match stays at unity, clear non-voice is ducked fully, and uncertain frames keep most of their level because the band mask already rejects their mismatching spectrum. Gain attacks instantly (1.0) so word starts are not swallowed and releases slowly (0.06) so word tails stay intact; the old double smoothing that pumped speech is gone.
- **Band gates back off for your voice:** on a confident match the frame gate passes the voice and the band gates drop to unity (opening at 0.80) so consonants and formants are not hollowed out. Non-matching frames get the full per-band attenuation (closing at 0.55).
- **Untrained profiles pass audio through:** with no trained profile the frame gate is disabled (the adaptive noise floor still works) instead of pumping every syllable.
- **Live telemetry:** new fields on `Processor` (`last_profile_score`, `last_profile_spectral`, `last_vad`, `last_noise_dbfs`, `last_noise_gate`, `last_isolation_gain`, `last_profile_gain`) and in the IPC `status` line (`score`, `spectral`, `vad`, `noise_dbfs`, `noise_gate`, `iso_gain`, `profile_gain`, `out_gain`).
- **Schema v3:** profiles store per-band variance with an embedded CRC32 that covers the variances and pitch metadata. v0/v1/v2 files migrate automatically; a v2 checksum is verified before migration; newer versions are still refused.
- **Safer WAV I/O:** the WAV reader rejects bad sample rates, channel counts, and unsupported bit depths with clear errors; the writer validates the sample rate, substitutes zero for non-finite samples, creates parent folders, and writes atomically through a unique temp file with rename retries.

### Measured results

Fixture benchmark (`bench --dir fixtures`, Linux debug build, isolation 1.0, AGC and presence off):

| Fixture | Mode | ΔSI-SDR (dB) | ΔSNR (dB) | STOI-style | Noisy STOI |
| --- | --- | ---: | ---: | ---: | ---: |
| speech-a-room | generic | +2.07 | +2.34 | 0.835 | 0.683 |
| speech-a-room | enrolled | +1.03 | +1.72 | 0.832 | 0.683 |
| speech-a-white | generic | +1.54 | +1.79 | 0.921 | 0.882 |
| speech-a-white | enrolled | +0.68 | +1.25 | 0.918 | 0.882 |
| speech-b-tv | generic | +0.58 | +1.55 | 0.660 | 0.706 |
| speech-b-tv | enrolled | +1.41 | +2.55 | 0.679 | 0.706 |

Before v1.2.0 the same isolation path made every fixture worse (ΔSI-SDR -4.07 to -4.73 dB, ΔSNR -3.34 to -5.72 dB). Now every mode improves SNR, SI-SDR, and STOI-style score on every fixture. On the TV-babble fixture the enrolled path beats the untrained path on all three measures. On the two clean-speech-plus-steady-noise fixtures the enrolled path trails the untrained path by about 0.6 dB SNR and 1 dB SI-SDR because the untrained path is nearly passthrough there, while the enrolled gate still ducks non-matching frames (and rejects other sounds).

Enrolled isolation contrast on the same fixtures (output level change for each input class):

| Profile | Own voice | Other voice | Room noise | TV noise |
| --- | ---: | ---: | ---: | ---: |
| Voice A (speech-a-room) | -1.8 dB | -10.0 dB | -10.2 dB | -3.3 dB |
| Voice B (speech-b-tv) | -2.1 dB | -11.9 dB | -17.4 dB | -13.4 dB |

Your own voice stays within 0.5 dB of the untrained passthrough baseline (about -1.6 dB is the rumble high-pass and frame edges, not the gate); another voice is 8-10 dB below your own voice, and steady room noise is 8-15 dB below it. TV-like babble is the hardest case: it is speech-like and can interfere with pitch detection, and a TV noise-only clip lands closer to the own-voice level because its spectral shape is speech-like. Label your TV as **NOT ME** or use the Calibration page to sharpen rejection. See [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md) and [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md) for honest caveats.

### New diagnostic and settings commands

- **`microphone-utilities doctor [--json]`** - 11 PASS/WARN/FAIL checks: version and compiled features, profile schema/checksum/training, settings parse and normalization, feature state, learned noise profiles, neural models, default audio input, live IPC token, install marker, staged update, and debug-capture snippets. Exits 1 if any check fails.
- **`microphone-utilities profile score FILE.wav [--json]`** - scores every voiced frame of a WAV file against the active profile and prints the score distribution (p10/median/p90/mean), spectral-only median, pitch in-range/out-of-range/unknown counts, frame shares, and a plain verdict ("likely your voice", "likely not your voice", "mixed or noisy...", "no pitched voice detected..."). Use it to test enrollment quality without a microphone.
- **`microphone-utilities settings --json`** - prints the effective settings as JSON for scripts.
- **`microphone-utilities settings --check`** - validates `settings.toml` and reports clamped/normalized values and unknown keys. Exits 1 on a parse or type error, and prints the failure summary before the full config is resolved. `--json --check` prints the check lines and then the effective JSON when the check passes.
- **`bench` prints two rows per fixture** - the generic untrained path and the enrolled path trained on the matching clean voice. JSON output adds `mode` and `trained_frames`.
- **Settings polish:** the profile display name is stripped of control characters, capped at 64 characters, and falls back to `default` when empty.
- **IPC `status`** now reports the isolation telemetry (`score`, `spectral`, `vad`, `noise_dbfs`, `noise_gate`, `iso_gain`, `profile_gain`, `out_gain`) so scripts and the native app can show why a frame passed or was attenuated.

### Browser preview, Isolation Lab, Tests, and Diagnostics

- **v1.2.0 preview:** `web-test/` is updated to v1.2.0 with the new schema v3 profile label and About text.
- **Isolation Lab page:** enrolls synthetic Voice A / Voice B frames in the browser and runs an honest JavaScript simulation of the v1.2.0 scoring path (relative 40 dB floor, active 25 dB z-score, variance-aware distance score, pitch gate, minimum-statistics VAD, smoothstep soft gate, pitch hold). It shows the 64-band feature bars, profile score, VAD, soft gate, isolation gain, noise floor, pitch state, score sparkline, and a six-scenario comparison table (own voice, other voice, room noise, TV noise, own + room, own + TV). It is labeled as a browser simulation, not Rust DSP output.
- **Diagnostics page:** mirrors `doctor` with a mock PASS/WARN/FAIL checklist and a Run checks button, including the model, device, install, update, and stream-failure checks.
- **Self-test harness (`web-test/tests.html`):** 297 tests / 445 assertions in 15 groups covering every tab, control, theme, accent, icon color, profile, enrollment, listening test, feature install/uninstall, update flow, settings, language, Isolation Lab scoring (own > other, own > noise), Diagnostics, query parameters, About, and keyboard shortcuts. Run it with the button or `tests.html?autorun=1`.
- **New preview query parameters:** `lab=own|other|room|tv|own-room|own-tv`, `profile=a|b`, `enroll=1`; Ctrl+1..8 now switch the eight pages; the preview stays static (no remote fonts, no CSS animations).
- **Tests verified:** the self-test suite passed 297/297 (445 assertions) in jsdom, in the hosted cloud browser (`?autorun=1`, 0 console errors), and `node --check` passed on all preview JavaScript files. The remote-resource self-test ignores the analytics beacon that the hosted preview proxy injects at serve time. See `web-test/README.md`.

### Docs and release

- Version 1.2.0 across `Cargo.toml`, `Cargo.lock` (root package only), `installer/MicrophoneUtilities.wixproj`, README, docs, issue template, and web preview.
- Refreshed `README.md`, `RELEASE_NOTES.md`, `docs/AUDIO_QUALITY.md`, `docs/KNOWN_LIMITATIONS.md`, `docs/RELEASE_CHECKLIST.md`, `docs/IDEAS.md`, `TODO.md`, and `AGENTS.md`.
- Linux tests: 122 main tests + 11 setup-stub tests pass. Windows cross-target check (`cargo check --locked --offline --target x86_64-pc-windows-gnu --features tray --bins --tests`) passes. Windows runtime behavior (GUI, tray, installer windows, WASAPI audio) is not verified on this Linux machine.

## Verify downloads

```powershell
Get-FileHash .\microphone-utilities-v1.2.0-windows-x64.msi -Algorithm SHA256
```

Compare the value with `microphone-utilities-v1.2.0-windows-x64.msi.sha256` or `SHA256SUMS.txt`.

## Silent install examples

```powershell
msiexec /i .\microphone-utilities-v1.2.0-windows-x64.msi /qn /norestart
msiexec /i .\microphone-utilities-v1.2.0-windows-x64.msi /qn /norestart INSTALLFOLDER="D:\Apps\Microphone Utilities" DESKTOP_SHORTCUT=1
msiexec /x .\microphone-utilities-v1.2.0-windows-x64.msi /qn /norestart
```

## Assets

| Asset | Purpose |
| --- | --- |
| `microphone-utilities-v1.2.0-windows-x64.msi` | Per-user WiX v7 MSI installer. Also used by the built-in updater for installed copies. |
| `microphone-utilities-v1.2.0-windows-x64-setup.exe` | Per-user self-extracting setup EXE with the windowed wizard. |
| `microphone-utilities-v1.2.0-windows-x64-tray.zip` | Portable build with the native app, tray helper, core processor, README, LICENSE, and THIRD_PARTY.md. |
| `microphone-utilities-v1.2.0-windows-x64-lean.zip` | Portable background/CLI-only build (no window or tray). |
| `*.sha256`, `SHA256SUMS.txt` | Per-asset and combined SHA-256 checksums. |
| Winget and Scoop manifests | Package-manager manifests generated from the release hashes. |

## Known limitations

- Speech-like babble (a loud TV with several voices) overlaps the user's own spectral range. Enrolled isolation now beats the untrained path on that fixture (ΔSI-SDR +1.41 vs +0.58 dB, ΔSNR +2.55 vs +1.55 dB, STOI-style 0.679 vs 0.660), but its STOI-style score is still slightly below the noisy input (0.706) because some of the user's own frames are attenuated when TV sound wins the pitch estimate. Steady noise and single competing voices work better.
- A profile migrated from v1.1.2 has default variance estimates. Re-enroll or label a little audio for best separation.
- The fixtures are synthetic speech-like signals, not real microphone recordings. Run `bench` and `profile score` on your own WAV files to judge your room.
- The neural models are compact synthetic-trained int8 MLPs, opt-in and off by default; they are not ONNX speaker embeddings.
- Native Windows GUI, installer windows, tray, and real WASAPI audio were built and compile-checked, but were not run interactively in this Linux environment.
