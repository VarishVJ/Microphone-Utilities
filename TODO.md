# TODO

Tracking board for **Microphone Utilities**. See [README.md](README.md) for usage and [AGENTS.md](AGENTS.md) for agent notes, architecture, invariants, and verification recipes.

## v1.2.3 correctness and release-honesty fixes (complete; publish tracked below)

v1.2.3 fixes broken stop/update/uninstall/setup paths, updater checksum staging, enrollment geometry, settings/CSV/CLI behavior, the models test, NOT ME scoring, and the offline start fade. It also brings all version numbers, counts, docs, and the web preview to 1.2.3 and updates AGENTS.md and docs/RELEASE_CHECKLIST.md. All code items are implemented and checked; the GitHub release publish item is marked when the workflow completes.

### Stop, update, uninstall, setup, autostart

- [x] **Unified stop without `ipc-control`:** `processor.stop` request file beside the profile, polled by the control loop; `ipc::stop_processor` tries IPC quit + writes the stop file + waits for the mutex; GUI, tray, updater, uninstaller, and setup use it; `StopRequestGuard` clears stale requests. Removing `ipc-control` keeps the processor running.
- [x] **Portable ZIP updater hash fixed:** verifies the ZIP, verifies the extracted EXE against the inner `SHA256SUMS.txt` when present, stores the EXE's own SHA-256 in `pending.json` (not the ZIP hash), and keeps the pre-swap re-check in the PowerShell helper.
- [x] **Updater cleanup and metadata:** old staged `.exe`/`.msi` files are removed after a successful stage; `is_msi` accepts `.msi` file names for legacy entries; `update install` skips stopping the processor when no newer staged update exists; failed GUI processor-stop attempts use 5 s retry backoff (scheduling errors show once until manual Install update now).
- [x] **Setup EXE install-kind reporting:** `.mu-install` marker `<version>#<pid>-<nanos>` classifies as `setup`; `info` reports `setup` instead of generic `installed` (updater/doctor already treated any non-empty marker as installed; doctor now reuses the classifier).
- [x] **Uninstall cleanup:** uninstall cleanup script and setup fallback kill processes whose `ExecutablePath` starts with the install dir.
- [x] **Autostart fixes:** launch args strip bare `ui`/`run`; `autostart-mode.txt` marker is written/removed and used as `current_mode` fallback.
- [x] **Tray/GUI fixes:** tray Start/Stop/Restart work without IPC; tray helper exits after `tray-ui` is uninstalled; legacy shortcut migration runs once (`legacy-shortcuts.migrated`) with a bounded child wait; diagnostics test version strings updated.

### Audio, profile, models, IPC

- [x] **Enrollment/label geometry:** `audio::enroll`, `learn_from_wav_with_config`, and live loopback learning use the configured `fft_len`/`hop`.
- [x] **NOT ME scoring:** relative not-me term `sigmoid((1.5 - x_me)/0.24) * sigmoid((x_not - x_me + 0.05) * 8.0)` and band-likeness not-me term `sigmoid((llr + 0.2) * 3.0)`; regression test `not_me_labels_keep_own_voice_high_and_reject_other_voice`; own median 0.807 vs TV 0.040, quality 81/100.
- [x] **Offline pre-roll fade fixed:** zero pre-roll for `process`/`bench`; `Processor::process_frame_preroll` runs the synthesis path for boundary frames and restores adaptive analysis state; regression test `process_wav_does_not_fade_in_the_start`; bench tests updated.
- [x] **Models test rewritten:** real DSP features from deterministic synthetic speech and room noise with separation assertions; `models info` wording updated; output values 0.706/0.654 vs 0.113/0.142 (speaker) and 0.673 vs 0.114 (VAD), 90 frames each.
- [x] **IPC fixes:** `SwitchProfile` validates target with `profiles::load_named`; `finish_response` errors on `error:` replies; `ReloadSettings` spawns loopback when newly enabled.
- [x] **Debug capture/loopback:** pre-AEC `raw_accum` feeds debug raw WAVs; loopback bit-depth log uses `state.bits`.

### CLI, settings, docs, versions, tests

- [x] **Settings cleanup:** `Config::write_clean` used by `settings --reset` and `--export` (unknown keys dropped; `future_key` 0 hits); `settings --json --check` prints checks and JSON.
- [x] **CLI gating/output:** `bench` requires `offline-processing`; `process --csv` quiet single-file and folder CSV rows only.
- [x] **Version consistency:** Cargo.toml/Cargo.lock/installer project/README/RELEASE_NOTES/issue template/web preview/docs/scripts at 1.2.3; web preview demo 1.2.3 with next 1.2.4 and self-test expectations updated.
- [x] **Docs consistency:** AGENTS.md v1.2.3 addendum; docs/RELEASE_CHECKLIST.md expanded with version-bump, updater-safety, checksum-publishing, and Windows-runtime checks; README doctor (15 normally / 16th `ipc-live` when token exists), models test, stop-without-IPC, and updater checksum wording; docs/AUDIO_QUALITY.md refreshed v1.2.3 numbers; docs/KNOWN_LIMITATIONS.md updated; TODO.md updated.
- [x] **Checks:** Linux `cargo test --locked` = 161 main + 11 setup passed, 0 failed, 4 ignored; Windows cross-target `cargo check --locked --target x86_64-pc-windows-gnu --features tray --bins --tests` passed; `python3 scripts/train_ai_models.py --check` passed; `node --check web-test/*.js` passed; CLI smoke checks passed (`info`, `settings --json --check`, `settings --reset`/`--export`, `process --csv`, `models test`, `profile score`, `bench` gate, `doctor` 12 passed/3 warnings/0 failed); bench numbers refreshed; ignored `debug_isolation_contrast` passed.
- [x] **Publish verified:** pushed `main` (commit `cd77607`); GitHub Release workflow run `53107975804` completed successfully on Windows (default + tray tests, release build, setup stub, MSI, packaging, setup EXE smoke tests, MSI smoke tests, publish). All 7 v1.2.3 assets were downloaded from the GitHub release and their SHA-256 hashes match `SHA256SUMS.txt` and the three per-asset `.sha256` files; the ZIP's inner `SHA256SUMS.txt` matches the extracted `microphone-utilities.exe`.

## v1.2.2 neural fixes, core-process fixes, setup EXE, and 100+ improvements (complete)

v1.2.2 fixes the two broken areas reported by users — the neural isolation/VAD stages and the core background processor start path — restores the self-extracting `setup.exe` alongside the MSI and portable ZIP, retrains both neural models on real DSP fixture features, and adds a large batch of CLI, DSP, audio, GUI, packaging, and diagnostics improvements. All items below are implemented; the publish item is marked when the release workflow completes.

### Neural isolation and VAD (retrained on real features)

- [x] **Retrained both built-in neural models on real DSP features from the audio fixtures instead of synthetic band-power profiles.**
- [x] **New speaker-mask network topology 30 -> 32 -> 25 (ReLU hidden, sigmoid output); new VAD network 30 -> 24 -> 1.**
- [x] **Neural voice probability is now a noise prior that only attenuates non-voice frames; it can no longer promote another speaker or a TV voice over the enrolled-profile decision.**
- [x] **Neural VAD no longer replaces the DSP VAD; it scales it by 0.35..1.0, so a wrong neural frame cannot erase the user's own speech.**
- [x] **Speaker-mask training targets now come from observed mixed-frame band energies (keep dominant speech bands, 0.06 floor for non-voice frames).**
- [x] **Noise-only frames now score low (room noise mean neural probability/VAD about 0.1) while speech frames score high on clean, room-noisy, white-noisy and TV-noisy fixtures.**
- [x] **Neural stage preserves the enrolled user's own voice within about 0.7 dB on the clean fixture and keeps room noise suppressed.**
- [x] **New real-fixture regression test `neural_models_separate_real_speech_from_room_noise` (replaces the synthetic-vector check).**
- [x] **New DSP regression test `neural_stage_preserves_own_voice_and_reduces_noise`.**
- [x] **Ignored diagnostic test `debug_dump_ml_fixture_features` dumps exact feature vectors and clean targets for all fixtures.**
- [x] **`Processor::ml_input` made public for diagnostics and tests.**
- [x] **Rewrote `scripts/train_ai_models.py` (Python standard library only):** exact Rust feature replica, real fixture dataset with 12/8/4 dB SNR mixes, TV treated as voice-like, mini-batch Adam, weighted MSE, int8 quantization, deterministic seeds, about 61 s full run.
- [x] **Training script `--check` mode evaluates the written models on every fixture (voice probability, VAD, mask means) with a pure-stdlib forward pass.**
- [x] **Training script CLI options:** `--out-dir`, `--fixtures`, `--only`, `--epochs`, `--hidden-speaker`, `--hidden-vad`, `--lr`, `--batch`, `--seed`.
- [x] **Regenerated `assets/models/speaker_mask.muml` (2026 B) and `assets/models/vad.muml` (882 B) with the new script and the same MUML1 format.**

### Core process and startup fixes

- [x] **Choosing "Background processor only" or "Tray only" in first-run setup now starts the background processor immediately instead of leaving nothing running.**
- [x] **Start processor no longer requires the optional `ipc-control` feature; IPC only enables live control.**
- [x] **GUI processor-start wait raised from 4 s to 12 s so slow audio/model startup is not reported as failure.**
- [x] **Tray helper processor-start wait raised from 4 s to 12 s and failure messages now include the recent daemon log tail.**
- [x] **Tray helper wait for its own instance raised from 3 s to 8 s.**
- [x] **`--daemon` now detaches on Linux/macOS too (new process group, optional log redirection), so GUI/tray start does not hang on non-Windows.**
- [x] **Home page shows a running/stopped processor badge, Start/Stop tooltips, and a hint that the processor runs without Live IPC control.**
- [x] **Tray helper adds a "Restart processor" menu item and shows the daemon log path in its tooltip.**
- [x] **Setup dialog accepts number keys 1/2/3 for Full app / Tray only / Background processor only and explains that Tray/Core start the processor immediately.**

### CLI, settings, profiles, diagnostics, IPC

- [x] **`profile score DIR` batch-scores every WAV in a folder.**
- [x] **`profile score --csv` prints an RFC-4180 CSV table (single file or batch).**
- [x] **Score text/JSON adds `duration_seconds` and the same fields for batch entries.**
- [x] **`profile compare A B [--json]` compares two profiles (mean absolute difference, cosine, pitch overlap, counts).**
- [x] **`profile export` backs up an existing destination file to `<name>.bak` before writing.**
- [x] **New `noise status [--json]` command lists saved per-device noise floors with the active key, learned bands, EMA and age.**
- [x] **New `noise reset [--all] [--json]` command removes the active or all saved noise floors, backs up the store, and explains the live IPC reset.**
- [x] **New `models info [--json]` command shows runtime source/active state and built-in model dimensions, activations and scales.**
- [x] **New `models test [--model FILE] [--vad-model FILE] [--json]` command validates model checksum/header and runs inference on real DSP features (rewritten in v1.2.3; see above).**
- [x] **New `info [--json]` command prints version, OS/arch, compiled capabilities, install kind, executable and data paths.**
- [x] **`doctor` adds a `daemon-log` check (size and recent error lines).**
- [x] **`doctor` adds a `profile-dir` writability check.**
- [x] **`doctor` adds a `latency` geometry check (FFT, hop, overlap, lookahead).**
- [x] **`doctor` adds an `autostart` state check (core/tray/off).**
- [x] **`doctor` adds a live IPC `ping` probe when a token exists (16th check; 15 checks print without a token).**
- [x] **Doctor debug-capture check now reports snippet count and bytes through `diagnostics::debug_snippet_summary`.**
- [x] **`settings --path` prints all settings, profile, features, noise, token and debug paths.**
- [x] **`settings --export FILE` writes validated effective settings.**
- [x] **`settings --import FILE` validates, sanitizes, reports clamped/unknown keys, backs up the old file, and refuses the same or a bad file.**
- [x] **`settings --reset` backs up settings and restores built-in defaults.**
- [x] **`config::backup_file` helper with unit tests.**
- [x] **`features list --json` prints a feature-state JSON snapshot.**
- [x] **`features explain [ID]` shows description, availability, install state, timestamps, recommendation status and uninstall side effects.**
- [x] **`features audit [--fix]` detects stale schema/ids/timestamps/never-recommend/unknown keys and optionally normalizes while preserving unknown keys.**
- [x] **`features recommend --json` prints recommendation JSON including the preview threshold.**
- [x] **IPC `ping` and `version` commands.**
- [x] **IPC `latency`, `features-list` and `help` commands, with updated usage/unknown-command text.**
- [x] **IPC `bypass on|off` via new `ControlMsg::SetBypass(bool)`.**
- [x] **IPC `reload` / `reload-settings` via new `ControlMsg::ReloadSettings` (re-applies gates and hot-applies or queues a stream restart).**
- [x] **`profiles::resolve_profile_spec` resolves `active`, saved names and file paths (with test).**
- [x] **Global `--quiet` flag suppresses "Saved settings" and the running banner.**

### Audio, profile, noise, AEC, loopback and bench

- [x] **Float WAV sanitization:** non-finite float samples become 0.0 on read.
- [x] **Added regression test for 24-bit and 32-bit PCM stereo decode/downmix.**
- [x] **New `ProfileQuality` and `VoiceProfile::quality()` (0..100 score, grade, self match, not-me gap, pitch frames).**
- [x] **`profile info` (profile summary) prints the quality line.**
- [x] **Calibration report shows pitch frame count, not-me reference and signed self/not-me gap.**
- [x] **Quality score unit test (untrained = 0, `me`-only and `me`+`not-me` scoring).**
- [x] **`NoiseProfileStore::save` keeps a one-generation `.bak` backup.**
- [x] **Corrupt noise-profile recovery:** quarantine as `.corrupt` and restore from `.bak`; live load/save use the recovering loader.
- [x] **Noise-profile store helpers:** `len`, `is_empty`, `device_keys`, `latest_updated`, `remove_device`, `clear_devices`, `export_to`, `import_from` (newer-wins merge), `backup_path`.
- [x] **AEC double-talk telemetry:** `is_double_talk()`, `frozen_samples()`, `adapt_updates()`.
- [x] **AEC `weight_energy()` for convergence diagnostics.**
- [x] **AEC parameter tests:** NaN/inf step size and out-of-range taps clamp cleanly; short reference handled.
- [x] **Far-end ring stats:** `FarEndStats` and `FarEndBuffer::stats()` (buffered, capacity, pushed, dropped).
- [x] **Far-end helpers:** `latest()` and `drain_to_vec()`.
- [x] **Loopback platform test:** non-Windows `spawn_loopback` returns `None`; non-finite reference samples stored as silence.
- [x] **Enrollment rejects silent recordings (zero voiced frames) and keeps the existing profile.**
- [x] **Resampler `flush()` emits the sinc look-ahead tail; `process_wav` uses it both ways.**
- [x] **Recursive batch processing:** `BatchOptions { recursive }` + `process_wav_directory_with` mirrors sub-folders and skips the output folder.
- [x] **Batch summary CSV:** `BatchSummary::to_csv()` with quoting, one row per file.
- [x] **Stream-stall watchdog:** live processor reopens streams after 3 s with no input or no output callbacks.
- [x] **Stereo partial-frame regression test for split interleaved frames.**
- [x] **Bench per-frame timing percentiles (`frame_us_p50`, `frame_us_p95`, `frame_us_max`) in outcome, JSON and text table.**
- [x] **Bench noise-only attenuation:** loads `noise-*.wav` and reports enrolled-profile noise suppression (new text lines, JSON `noise-only` rows, `noise_suppression_db`).
- [x] **Bench CSV output:** `bench::run_bench_csv` with 18 columns including noise rows.
- [x] **Bench synthetic fixture hardening:** clamps bad sample rate/duration (NaN/0/huge).
- [x] **Bench tests:** percentile ordering, fixture clamping, noise reduction, CSV column consistency.
- [x] **Instance non-Windows tests for `acquire`, `exists` and `lock_wait` stub semantics.**
- [x] **`process --recursive` and `process --csv` CLI flags wired to the new batch API.**
- [x] **`bench --csv` CLI flag wired to the new CSV table output.**

### GUI, tray, localization

- [x] **Live isolation timeline on Home plots voice probability, VAD and isolation gain (last 96 polls).**
- [x] **Home quick presets:** Noisy room, Other voices or TV, Quiet room (set isolation, noise-gate strength and neural strength, then hot-apply via IPC `reload`).
- [x] **Settings "Tools and diagnostics" card with Open data folder and Open daemon log buttons.**
- [x] **"Copy diagnostics summary" button copies version, running state, profile quality, key settings, devices and installed features (no audio or tokens).**
- [x] **"Reset sound settings to defaults" with two-click confirmation, preserving theme/accent/icon/language/profile/setup choice/close-to-tray.**
- [x] **Session-only "Reduce motion" toggle (halves autoscroll speed, lowers repaint rate).**
- [x] **Features page search/filter box, installed/total count, Install all and Remove optional (keep core).**
- [x] **Features page empty-filter message.**
- [x] **Calibration page shows profile quality score/grade and has a "Reload profile from disk" button.**
- [x] **About card shows profile quality grade.**
- [x] **Updates page shows installed version and the stable GitHub Releases channel.**
- [x] **F1 opens a keyboard-shortcuts overlay (Ctrl+1..6, F5, Esc, middle-click autoscroll); Esc closes it.**
- [x] **All new visible strings localized in English, Spanish and German, with placeholder-consistency tests in i18n.rs.**
- [x] **New GUI-only unit tests for preset values, diagnostics summary and missing-path rejection (compile-checked for Windows).**

### Setup EXE and packaging

- [x] **Restored `src/bin/mu-setup.rs` (self-extracting setup EXE with MUPK0001 payload, CRC validation, `/S`, `/DIR=`, `/NOADDREMOVE`, `/NOSTARTMENU`, `/NODESKTOP`, `/NOAUTOSTART`, `/STARTUP=off|core|tray`, generated uninstallers) with its 11 unit tests.**
- [x] **`scripts/package-release.ps1` builds `microphone-utilities-v1.2.2-windows-x64-setup.exe` from the release exe + setup stub, README, LICENSE and THIRD_PARTY.md, and writes its `.sha256` plus `SHA256SUMS.txt`.**
- [x] **Release workflow builds the setup stub (`cargo build --release --locked --bin mu-setup`), passes it to packaging, and uploads the setup EXE and checksum next to the MSI and ZIP.**
- [x] **Release workflow adds the setup EXE smoke test:** silent install, folder refusals, Start Menu/Desktop flags, startup mode checks and silent uninstallers.
- [x] **Publish job requires the setup EXE and its `.sha256` as well as the MSI, ZIP and checksums before publishing.**
- [x] **MSI project default version set to 1.2.2; Cargo.toml and Cargo.lock root package set to 1.2.2.**
- [x] **`scripts/package-release.ps1` default setup stub path `target\release\mu-setup.exe`; no winget/Scoop manifests or tray/lean zips added.**

### Docs and release

- [x] **README updated for v1.2.2:** setup EXE restored in the asset table and install section, new CLI commands and flags, neural model architecture and training, core-mode auto-start, `--daemon` on Unix.
- [x] **RELEASE_NOTES.md rewritten for v1.2.2 with install steps, highlights, asset table and checksum verification.**
- [x] **TODO.md adds the complete v1.2.2 board section.**
- [x] **docs/KNOWN_LIMITATIONS.md updated for v1.2.2 (neural accuracy scope, setup EXE restored, core auto-start, remaining Windows manual checks).**
- [x] **docs/RELEASE_CHECKLIST.md updated for the setup EXE + MSI + ZIP asset set.**
- [x] **AGENTS.md adds v1.2.2 notes (neural model contract and safe blend, daemon detach on Unix, setup packaging, new CLI commands).**
- [x] **docs/IDEAS.md removes ideas implemented in v1.2.2 and keeps the rest.**
- [x] **Bug report issue template placeholder version updated to 1.2.2.**
- [x] **web-test preview labels clarified:** the preview README states that the in-browser preview reflects the v1.2.0/v1.2.1 demo data, while the application is v1.2.2.
- [x] **Verified:** `cargo test --locked` (155 main + 11 setup tests passed), Windows cross-target check passed, fixtures neural regression passed, setup stub tests passed.
- [x] **Publish v1.2.2:** push main, wait for the release workflow, verify MSI, ZIP, setup.exe, per-asset `.sha256` files and `SHA256SUMS.txt` on the GitHub release page.

## v1.2.1 install, sharpness, and comfort fixes (complete)

v1.2.1 reduces the downloads to the MSI and one portable ZIP, moves the tray/lean choice into a first-run setup dialog, sharpens UI text, fixes the Alt+Tab icon color, smooths middle-click autoscroll, and makes Monochrome follow the Windows theme with black/white accents.

- [x] **Release assets:** publish only `microphone-utilities-v1.2.1-windows-x64.msi`, `microphone-utilities-v1.2.1-windows-x64.zip`, per-asset `.sha256`, and `SHA256SUMS.txt`.
- [x] **Remove setup.exe:** deleted `src/bin/mu-setup.rs` and the self-extracting payload packaging from `scripts/package-release.ps1`.
- [x] **Remove separate tray/lean builds:** the single release build uses `--features tray` (window + tray) for both the MSI and the ZIP.
- [x] **Remove manifest assets:** the release workflow no longer generates or uploads winget/Scoop manifests.
- [x] **Release workflow cleanup:** dropped the setup smoke test and lean/stub build steps; kept tests, MSI build, MSI smoke test, and publish.
- [x] **First-run setup choice:** new modal dialog asks Full app / Tray only / Background processor only on first launch.
- [x] **Setup persistence:** new `Config::setup_choice` field (normalized in `Config::sanitize`, default empty) with a unit test.
- [x] **Tray-only preset:** installs voice-isolation, ipc-control, tray-ui, autostart and turns on minimize-to-tray.
- [x] **Core-only preset:** installs voice-isolation, ipc-control, autostart and leaves tray controls and extra modules off.
- [x] **Change setup later:** Features page shows the current setup mode with a Change setup... button that reopens the dialog.
- [x] **MSI UI note:** Destination Folder page explains the first-launch setup choice.
- [x] **Localized setup text:** new English, Spanish, and German strings for the setup dialog and Features card.
- [x] **Updater asset selection:** portable updates select the single `...-windows-x64.zip` asset; tests updated.
- [x] **Text sharpness:** upgraded egui/eframe from 0.31 to 0.34.3 (Skrifa + vello_cpu hinted glyph rasterizer); removed the old unhinted `ab_glyph` path.
- [x] **0.34 migration:** `App::update` moved to `App::ui`, wheel speed moved to `input_options.line_scroll_speed`, removed deprecated `screen_rect` calls, kept `round_text_to_pixels = true`.
- [x] **MSAA off explicitly:** `NativeOptions` sets `multisampling: 0`, `depth_buffer: 0`, `stencil_buffer: 0` so the font atlas is not blurred.
- [x] **Alt+Tab icon color:** added Win32 `apply_window_icons` using `CreateIconFromResourceEx` + `WM_SETICON` for both `ICON_BIG` and `ICON_SMALL`, re-applied on startup and on every accent/icon change.
- [x] **Autoscroll animation off:** middle-click autoscroll uses `scroll_with_delta_animation(..., ScrollAnimation::none())` to remove the 100-300 ms lag.
- [x] **Autoscroll timing:** speed uses the real egui frame-clock delta and requests a repaint every frame instead of a 16 ms timer.
- [x] **Monochrome dynamic accent:** Monochrome uses black in light mode and white in dark mode.
- [x] **Windows theme polling:** app reads `AppsUseLightTheme` every 2 seconds and re-applies the palette and style when it changes.
- [x] **Black accent preset:** added `Black` (`#000000`) to the accent presets; contrast tests cover it.
- [x] **Docs:** README, RELEASE_NOTES, RELEASE_CHECKLIST, KNOWN_LIMITATIONS, TODO, and AGENTS updated for v1.2.1.
- [x] **Version:** 1.2.1 in Cargo.toml, Cargo.lock root package, wixproj default, and bug report template.
- [x] **Publish v1.2.1:** the release workflow publishes after this commit is pushed; verify the MSI, ZIP, and checksums on the release page.

## v1.2.0 isolation rewrite, diagnostics, and web self-tests (complete)

v1.2.0 rebuilds the core voice-isolation engine so enrolled isolation actually separates the user's voice from other voices and noise, adds diagnostic commands (`doctor`, `profile score`, `settings --json/--check`), exposes isolation telemetry over IPC, and replaces the browser preview with a v1.2.0 build that includes an Isolation Lab, Diagnostics view, and an in-page self-test suite.

### Isolation engine and voice profile
- [x] **Feature floor:** log-band features are floored 40 dB below the loudest band of the same frame instead of at an absolute `1e-12`; sounds are no longer near-identical one-hot vectors.
- [x] **Active-envelope normalization:** z-score statistics are computed only over bands within 25 dB of the frame peak; quiet bands collapse to a fixed low value, so noise in the floor bands does not change the speaker's feature shape.
- [x] **Band power averaging:** each of the 64 log-spaced bands holds mean power (not sum) so band width does not skew the vector.
- [x] **Per-band variance model:** the profile records running `me_var` and `not_me_var` for every band while training and labeling.
- [x] **Variance prior and sigma:** distance normalization uses `sqrt(mean(var) + prior)` with a variance floor so a single under-sampled band cannot dominate.
- [x] **Schema v3:** profiles now save per-band variances; `PROFILE_VERSION = 3`.
- [x] **v3 checksum:** the embedded CRC32 now covers the variance arrays and all pitch metadata.
- [x] **v2 checksum verification:** a v2 file's old checksum is verified before migrating, so tampered v2 files are still rejected.
- [x] **Automatic migration:** v0/v1 files migrate as before and v2 files migrate to v3 with variance defaults; newer versions are still refused.
- [x] **Save preparation:** `prepared_for_save` fills or repairs finite variances and writes canonical v3 TOML.
- [x] **Training thresholds:** `is_trained()` needs 50 me frames and `match_ready()` needs 20, matching the live gate behavior.
- [x] **Calibrated distance score (me only):** own-voice frames score through a sigmoid around one sigma from the enrolled centroid, with a sharp falloff for other voices and noise.
- [x] **Standardized not-me comparison:** when not-me data exists, the two standardized distances are compared with a bias against ambiguous frames.
- [x] **Calibration report:** `summary()` and `calibration_report()` report variance and self-match quality.
- [x] **Pitch gate:** in-range pitch scores 1.0, out-of-range pitch falls off exponentially from 0.06, and missing pitch stays permissive (0.80) for unvoiced consonants.
- [x] **Pitch hold:** the live path bridges up to 120 ms of unvoiced gaps with the last reliable pitch.
- [x] **Unbiased autocorrelation:** pitch detection uses energy-normalized autocorrelation with O(1) incremental segment energies.
- [x] **Octave fix:** the smallest local peak within 90% of the strongest peak is chosen, avoiding octave-down (subharmonic) errors.
- [x] **Parabolic interpolation:** pitch lag is refined to sub-sample accuracy before conversion to Hz.
- [x] **Lower pitch threshold:** the confidence threshold dropped to 0.35 so noisy voiced frames still produce a pitch; noise-only files still produce none.
- [x] **Per-band likeness mask:** `band_likeness()` scores each of the 64 bands from its distance to the me/not-me distributions.
- [x] **Untrained score:** an untrained/partial profile returns a neutral 0.5 score instead of a meaningless cosine value.
- [x] **WAV reader validation:** rejects zero/oversized sample rates, zero or >32 channels, non-32-bit float samples, and unsupported integer bit depths.
- [x] **WAV writer hardening:** validates the sample rate, replaces non-finite samples with zero, creates parent folders, and writes atomically with a unique temp file and rename retries.
- [x] **Calibration advice:** the profile calibration report recommends labeling lookalike voices/TV as not-me when only me data exists.
- [x] **Quiet-frame gate in scoring:** `profile score` skips frames that fail the shared enrollment loudness gate and reports how many were skipped.

### Isolation DSP
- [x] **64-band profile mask:** profile gain is applied per FFT bin through a log-band map matching feature extraction.
- [x] **Smoothed mask:** the mask is smoothed at 0.30 per frame to avoid zipper artifacts.
- [x] **Match-scaled mask boost:** the mask backs off when the frame is a confident match so phoneme variation is preserved.
- [x] **Untrained pass-through:** with no trained profile the frame isolation gate is disabled (the adaptive noise floor still runs), ending speech pumping.
- [x] **Minimum-statistics noise floor:** a 1.5 s window of recent frame RMS values estimates the background from its quietest frames; speech can never raise the floor.
- [x] **Floor bias compensation:** the window minimum is multiplied by 1.15 to approximate average noise RMS.
- [x] **Filled-slot tracking:** the window only reads slots that hold real frames, fixing noise learning on short streams and right after reset.
- [x] **Voice-evidence guard:** the noise floor is never learned from a frame with an explicit in-range pitched voice at speaking level.
- [x] **Near-floor band learning:** per-band noise powers are learned only from frames within 1.6x the floor, so noisy speech cannot train the band gates to suppress the speaker.
- [x] **Slower band learning:** per-band learning uses half the broadband rate, clamped to 0.0005..0.1.
- [x] **dB-SNR VAD:** noise at the learned floor scores 0, and 2 dB above it is fully open; the old linear curve collapsed in moderate noise.
- [x] **Tonal continuous-speech fallback:** a loud, low-flatness, pitched frame counts as voiced even when the window contains only that sound (continuous speech or a sustained vowel).
- [x] **Soft smoothstep gate:** voiced probability maps through a smoothstep (0.15..0.42) so confident voice passes at full level, non-voice is attenuated, and the transition is smooth.
- [x] **Single smoothing stage:** the frame gate uses the per-frame probability and relies on the gain smoother; the old double smoothing that pumped syllables was removed.
- [x] **Gain attack/release:** attack is 0.50 and release 0.12, so the first syllable after a pause is not swallowed and noise tails close quickly.
- [x] **Telemetry split:** `last_voice_prob` reports the smoothed probability while the gain path uses the raw gate.
- [x] **Band-gate backoff:** on a confident own-voice match the per-band noise gates drop to nearly unity; non-matching frames keep full attenuation.
- [x] **Frame noise-gate floor:** the frame noise gate is `0.6 + 0.4 * noise_gate`, keeping voice levels stable.
- [x] **Flatness penalty tuning:** the flatness penalty is reduced for confident voice matches (noise mixed into speech no longer penalizes it fully).
- [x] **Band gate knee:** per-band pass curve retuned to `(band_snr - 1.2) / 1.6` so speech formants stay open.
- [x] **Pitch-continuity guard:** when a competing sound (TV) wins the detector with an out-of-range pitch right after the user spoke, scoring keeps the last explicit in-range pitch for up to 120 ms (`pitch_user_hold`); a voice that never produces in-range pitch is still rejected. Raised `speech-b-tv` STOI-style from 0.669 to 0.683+ and beats the untrained path on all metrics.
- [x] **Unity own-voice pass-through:** broadband gain target changed to `1 - isolation * (1 - gate)^2`, so a confident match passes at unity instead of being shaved by a noise-gate multiplier, while clear non-voice is still ducked.
- [x] **Post-audit gain smoothing:** instant attack (1.0) preserves word starts, slow release (0.06) preserves word tails, and the band gates/profile mask open fast (0.80) on voice while closing quickly (0.55/0.50) on non-voice. Own-voice gain improved from -2.7 dB to -1.8/-2.1 dB (passthrough baseline is -1.6 dB).
- [x] **Mask strength retune:** profile mask boost is `1 - gate_p` (full mask on non-voice, zero on confident match).
- [x] **Noise reset completeness:** `reset_noise_floor()` and `reset()` also clear the minimum-statistics window.
- [x] **New telemetry fields:** `last_vad`, `last_noise_dbfs`, `last_noise_gate`, `last_profile_score`, `last_profile_spectral`, `last_isolation_gain`, `last_profile_gain`, and `last_output_gain`.

### Benchmark and tests
- [x] **Dual-mode benchmark:** `bench` runs both the generic untrained path and an enrolled profile trained on the matching clean fixture.
- [x] **Profile training helper:** `train_profile_from_clean` shares the live learning-frame path.
- [x] **Pipeline helper:** `run_pipeline_with_profile` runs the real `Processor` with an optional profile.
- [x] **Benchmark JSON:** rows add `mode` and `trained_frames`.
- [x] **Isolation contrast test:** `enrolled_profile_separates_own_voice_from_others` asserts own voice > -6 dB and other voice/room noise at least 8 dB below own voice.
- [x] **Fixture quality test:** `enrolled_profile_improves_quality_on_speech_fixtures` asserts positive enrolled SNR improvement on all three fixtures and that enrolled beats the untrained path on dSI-SDR, dSNR, and STOI for `speech-b-tv`.
- [x] **Own-voice level test:** `enrolled_pipeline_preserves_own_voice_level` asserts enrolled gain stays within 1 dB of the isolation=0 passthrough baseline on clean speech.
- [x] **Contrast test threshold:** `enrolled_profile_separates_own_voice_from_others` now requires own gain above -3 dB (with an explanatory comment about the -1.6 dB high-pass baseline) while keeping the 8 dB separation assertions.
- [x] **Trace diagnostics:** ignored tests `debug_pipeline_trace_on_fixture`, `debug_isolation_contrast`, and `debug_enrolled_scores_on_fixtures` print component-by-component traces for tuning.
- [x] **Bench help fix:** fixture naming hint uses the real `-clean.wav` / `-noisy.wav` hyphen format.
- [x] **Bench table header:** the results table adds a Mode column and the summary counts fixtures x modes.
- [x] **Bench header docs:** the module doc comment describes both modes and the JSON fields.
- [x] **DSP unit suite:** all existing AGC, noise-floor, limiter, reconfiguration, and profile tests pass with the new engine (122 main + 11 setup tests).

### CLI, IPC, config, and polish
- [x] **`doctor` command:** 11 PASS/WARN/FAIL checks (version/features, profile, settings, feature state, noise profiles, models, audio input, IPC token, install kind, updates, debug capture).
- [x] **`doctor --json`:** machine-readable check list with counts.
- [x] **Doctor exit status:** exits 1 when any check fails.
- [x] **Doctor noise-profile check:** reports how many per-device noise floors are saved (or that none are saved yet).
- [x] **Doctor model check:** reports active/inactive speaker and VAD models, honoring custom model paths from settings.
- [x] **Doctor install check:** reads the `.mu-install` marker to tell an installed copy (msi/setup) from a portable/development copy.
- [x] **Agent notes addendum:** `AGENTS.md` records the new scoring, DSP, CLI, and IPC contracts.
- [x] **`profile score FILE`:** prints score distribution (p10/median/p90/mean), spectral-only median, pitch counts, frame shares, and a verdict.
- [x] **`profile score --json`:** machine-readable score report with file, profile, trained flag, sample rate, score percentiles, pitch counts, frame shares, and verdict.
- [x] **IPC compatibility:** older status lines without the new keys still parse (fields default to zero).
- [x] **Score verdicts:** own voice, other voice, mixed/noisy, untrained profile, silent file, and no-pitched-voice cases.
- [x] **`settings --json`:** effective settings as pretty JSON with escaped strings.
- [x] **`settings --check`:** validates `settings.toml`, listing clamped/normalized values and unknown keys; exits 1 on parse errors.
- [x] **Unknown-key report:** preserved settings keys are listed as warnings instead of being silently ignored.
- [x] **Normalized-value report:** values changed by sanitization are listed by key.
- [x] **IPC `status` score fields:** `score` and `spectral` added to the status line.
- [x] **IPC `status` VAD/noise fields:** `vad`, `noise_dbfs`, and `noise_gate` added.
- [x] **IPC `status` gain fields:** `iso_gain`, `profile_gain`, and `out_gain` added.
- [x] **IPC `spectral` parsed:** `LiveStatus.spectral` and the parser arm added; the status test asserts it so no printed field is dropped.
- [x] **`LiveStatus` parser:** new fields parsed with defaults for older servers; test updated.
- [x] **Profile name sanitization:** control characters stripped, length capped at 64, blank names fall back to `default`.
- [x] **`settings --check` ordering fix:** the checker now runs before `resolve_config`, so a parse error prints `[FAIL] settings: parse error ...` and `settings check: ... 1 failed` and exits 1 instead of a bare load error.
- [x] **`settings --json --check` combo:** prints the check lines first and then the effective JSON when the check passes.
- [x] **Dead-code cleanup:** removed the unused legacy `cosine_similarity` helper; annotated test-only `VoiceProfile::score`, `BenchOutcome.output` so the bin build no longer adds new warnings.
- [x] **Config tests:** profile-name cleanup and settings JSON escaping/key-uniqueness tests added.
- [x] **CLI parse tests:** `doctor`, `settings --json/--check`, and `profile score --json` covered.
- [x] **Version bump:** 1.2.0 in `Cargo.toml`, `Cargo.lock` (root package), `installer/MicrophoneUtilities.wixproj`, and the issue template.

### Browser preview, Isolation Lab, Tests, and Diagnostics
- [x] **Preview version:** `web-test/` shows v1.2.0 and profile schema v3.
- [x] **Preview About/credits:** About card and credits text show v1.2.0.
- [x] **Preview layout fit:** sidebar items are 40 px with 3 px gaps so all eight tabs fit the 560 px minimum window.
- [x] **Self-test autorun and report:** `tests.html?autorun=1` runs on load and the page provides a copyable report.
- [x] **Isolation Lab page:** new lab view visualizing the v1.2.0 isolation path with an explicit simulation disclaimer.
- [x] **Feature-extractor simulation:** JavaScript port of the relative 40 dB floor, active 25 dB z-score, band variance, distance score, pitch gate, VAD, and soft gate.
- [x] **Lab enrollment:** enroll synthetic Voice A or Voice B frames in the browser.
- [x] **Lab scenarios:** own voice, other voice, room noise, TV noise, own + room, own + TV.
- [x] **Lab meters:** profile score, VAD, soft gate, isolation gain, noise floor, and pitch state.
- [x] **Lab visuals:** 64-band bars, score sparkline, and a six-scenario comparison table.
- [x] **Diagnostics view:** mock `doctor` checklist with Run checks action and PASS/WARN/FAIL summary.
- [x] **Self-test page:** `web-test/tests.html` loads the real preview and runs `selftest.js` against the DOM and exported pure functions.
- [x] **Self-test coverage:** 297 tests / 445 assertions in 15 groups covering tabs, controls, themes, profiles, enrollment, features, updates, settings, language, lab scoring, diagnostics, query parameters, About, and shortcuts.
- [x] **New query parameters:** `lab`, `profile`, `enroll` documented in `web-test/README.md`.
- [x] **Keyboard shortcuts:** Ctrl+1..8 switch the eight preview pages.
- [x] **Preview README:** rewritten for v1.2.0 pages, lab, diagnostics, query parameters, and test instructions.
- [x] **Preview syntax and self-tests:** `node --check` passes on all preview JS; jsdom run reports 297/297 passed.
- [x] **Preview visual check:** opened the preview and `tests.html?autorun=1` in the hosted cloud browser; screenshots confirmed the Home window and Isolation Lab (A/B enrollment, schema v3 badge, six scenario rows), console had 0 errors, and the self-test page first exposed one false failure from a proxy-injected analytics script.
- [x] **Proxy-safe remote-resource test:** the no-remote-resources self-test now ignores the Cloudflare beacon injected by the hosted preview proxy; after the fix the real browser reports 297/297 tests, 445 assertions, 0 failed.

### Docs, review, and release
- [x] **README features:** updated isolation description (within/falloff, min-statistics floor, schema v3) and new commands.
- [x] **README isolation bullet:** the "Your-voice isolation" feature bullet now explains relative-band features, calibrated distance scoring, the pitch gate, pitch hold, the band mask, and the minimum-statistics floor.
- [x] **README profile bullet:** the profile backup bullet now describes schema v3, variance fields, v2 checksum verification before migration, and the re-enroll hint.
- [x] **README stale schema fixes:** remaining schema v2 mentions in the migrate example, profile paragraph, and CLI table updated to v3.
- [x] **README status example:** the IPC `status` sample line now includes `score`, `spectral`, `vad`, `noise_dbfs`, `noise_gate`, `iso_gain`, `profile_gain`, and `out_gain` with an explanation.
- [x] **README commands:** `doctor`, `profile score`, `settings --json/--check` documented.
- [x] **Release notes:** `RELEASE_NOTES.md` rewritten for v1.2.0 with root causes, changes, tables, assets, and caveats.
- [x] **Audio quality evidence:** `docs/AUDIO_QUALITY.md` refreshed with dual-mode bench results, isolation contrast table, `profile score` examples, and honest TV-babble caveat.
- [x] **Known limitations:** v1.2.0 section added (TV babble, migrated profile variances, synthetic fixtures, unverified Windows runtime).
- [x] **Agent notes:** `AGENTS.md` addendum records the v1.2.0 profile/DSP/CLI contract changes.
- [x] **Ideas backlog:** implemented ideas removed and new isolation ideas added.
- [x] **Release checklist:** `docs/RELEASE_CHECKLIST.md` updated to v1.2.0 with new checks (`doctor`, `profile score`, preview self-tests).
- [x] **Auditor review:** one full review pass completed; findings fixed: isolation quality regression (gain target, smoothing, pitch-continuity hold, new non-inferiority tests), stale README schema v2 lines, IPC `spectral` drop, `settings --check` parse ordering, dead legacy cosine helper, documentation honesty about enrolled vs generic and TV STOI.
- [x] **Final checks:** Linux tests pass (122 main + 11 setup), Windows cross-target check passes, preview self-tests pass 297/297 in jsdom and in the hosted cloud browser, and `node --check` passes on all preview JS.
- [ ] **Publish:** commit, push `main`, release workflow publishes v1.2.0 with setup EXE, MSI, ZIPs, checksums, and manifests.

## v1.1.2 credits, installer polish, and web preview release (complete)

v1.1.2 adds full third-party credits and license notices to the README and installed files, polishes the setup EXE and MSI installers, and brings the browser UI preview up to date with the native app.

- [x] **README Credits and third-party licenses:** added a Credits section covering the author, Rust/Cargo, Python scripts, direct Rust crates with authors and licenses, bundled egui default fonts with their notices, WiX Toolset v7 (exact MS-RL copyright line), .NET SDK, Visual Studio/Windows SDK, MinGW-w64/WinLibs, Windows PowerShell/Forms, Windows Installer/curl/reg/wscript, GitHub Actions, models/fixtures, and referenced VB-CABLE/Voicemod links. Added `scripts/generate_credits.py` and generated `docs/THIRD_PARTY.md` with all 432 crates (version, license, authors or license copyright lines, repository, used-for), 15 crate/font license notice texts, and the full WiX Toolset MS-RL license text.
- [x] **Notices ship with the app:** MSI installs `THIRD_PARTY.md`; setup EXE bundle/extraction installs it; tray and lean ZIPs include it with an inner `SHA256SUMS.txt`; test-installer and release smoke tests check it.
- [x] **Setup EXE polish:** new Setup complete window with summary and "Launch Microphone Utilities now" checkbox; app logo in wizard/finish headers; right-aligned per-user badge; flat button hover/pressed colors; inline folder validation (errors under the path box, cleared on edit); upgrade note for existing setup installs; finish-dialog parser and tests.
- [x] **MSI polish and fixes:** Installed apps icon (`ARPPRODUCTICON`) plus comments and help link; Desktop shortcut choice preserved across MSI upgrades/repairs via a raw HKCU registry search (`DESKTOP_SHORTCUT_SAVED`); `scripts/test-installer.ps1` checks icon table, ARP metadata, `THIRD_PARTY.md`, and shortcut preference persistence.
- [x] **Updater fix:** the MSI helper trims a trailing backslash from `INSTALLFOLDER` before calling `msiexec` while keeping drive roots valid (`D:\\`); test asserts the generated script.
- [x] **Browser UI preview:** App icon color card and live tinted SVG title-bar icon; simulated update status flow (checking, staged, "Install update now", Installing, done) with aligned timing descriptions; listening-test error banner preview; working Ctrl+1..6 and F5 shortcuts; About credits and v1.1.2; new query params (`icon`, `testerror`, `update`).
- [x] **Native About card:** credits line added with English, Spanish, and German translations.
- [x] **Docs and release:** version 1.1.2 across Cargo, lockfile, WiX project, README, docs, issue template, and web preview; updated release notes, known limitations, release checklist, and ideas; Linux tests pass (117 main + 11 setup-stub); Windows cross-target check passes; the release workflow publishes the 4 packaged assets, 4 `.sha256` files, `SHA256SUMS.txt`, 3 winget manifests, and 1 Scoop manifest (13 assets).

## v1.1.1 fix release (complete)

v1.1.1 fixes the native Windows app border/close overlay, listening-test errors, update timing/install flow with MSI updates, Installed apps version, app icon color, and README structure.

- [x] **Window border:** border is one physical pixel, matches the rounded window region, and caption hover fills are inset so no line crosses the close button (even with the tooltip visible).
- [x] **Listening test:** failed audio stream start shows the red error banner and stops the test.
- [x] **Updates:** timing works on GUI close, immediate install, tray-helper quit, and processor exit; "Install update now" button; installed copies use the release MSI with a passive progress popup and update the Installed apps version; portable copies keep the EXE swap.
- [x] **Icon color:** separate `icon_accent` setting (app accent, Windows accent, black and white, or custom hex/eyedropper) for the in-app logo, window/taskbar icon, tray icon, and shortcut `.ico`.
- [x] **Text sharpness:** body/navigation/button text switched from Segoe UI Semibold to Regular (headings stay Bold); root cause documented (unhinted grayscale rasterization in egui 0.31).
- [x] **README:** removed per-version release notes and the versioned completed list; summary, features, and detailed sections remain.
- [x] **Release:** version 1.1.1 across Cargo, lockfile, WiX project, README, docs, issue template, web preview, and release notes; Linux tests pass (117 main + 9 setup-stub); Windows cross-target check passes.

## v1.1.0 UI/UX release (complete)

v1.1.0 is a focused UI/UX update for the native Windows app and its web preview. It adds a microphone listening-test mode, moves all neural/audio-intelligence controls to the Features page, and fixes tooltip delay, alignment, wrapping, settings-card overflow, autoscroll speed and click swallowing, the close-button hover overlay, the maximized top edge, and the active-profile label.

- [x] **Instant tooltips and cleaner typography:** hover descriptions show immediately; tooltip spacing and wrapping tuned; Tip bubble matches the compact button height; fractional font sizes removed; device rows use centered aligned rows.
- [x] **Neural controls on Features:** neural speaker isolation, neural VAD, echo cancellation, loopback reference, neural strength, and echo-canceller length are rendered inside their matching Features cards; the Settings Audio intelligence card is removed.
- [x] **Updates and Settings layout:** removed the tiny inline latest-release label next to Update status; wrapped long text and locked card widths so Settings cards keep rounded corners and fit inside the window.
- [x] **Autoscroll:** faster ceiling and responsiveness; removed the "autoscroll active" hint; a full-window guard stays active during autoscroll so the first click only stops it, and the next click interacts normally. Web preview mirrors speed and click swallowing.
- [x] **Window chrome:** the window border is skipped when maximized and while caption buttons are hovered, removing the close-button line overlay and the maximized top line.
- [x] **Listening test:** new sidebar button starts/stops a processed-microphone monitor routed to the default speakers/headphones; settings apply live while testing; test stops before processor start or enrollment and on window close.
- [x] **Sidebar polish:** styled active-profile pill with folder tooltip; status text and test button aligned.
- [x] **Docs and release:** version 1.1.0 across Cargo, lockfile, WiX project, README, docs, issue template, web preview, and release notes; Linux tests and Windows cross-target check pass; release workflow publishes the full asset set and checksums.

## v1.0.3 polish and bug-fix release (complete)

v1.0.3 is a full-project polish and bug-fix update. It fixes setup/installer/uninstaller edge cases, updater and settings-lock races, tray/startup-mode bugs, GUI/localization/web-preview issues, and audio/DSP/loopback/ML edge cases, then publishes the MSI, setup EXE, zips, checksums, and manifests. All items are complete; unscheduled ideas live in [docs/IDEAS.md](docs/IDEAS.md).

- [x] **Setup, MSI, and uninstaller polish:** setup refuses a folder installed by the MSI (`.mu-install` marker `msi`) and upgrades/reuses an existing setup install folder instead of creating a second copy; wizard folder validation, empty/missing/trailing-dot/rooted-path checks, hidden-base fallback, dialog centering, and DPI/click fixes; reinstall cleans old owned shortcuts, auto-start, and stale Apps & Features entries or removes ARP with `/NOADDREMOVE`; tray start-with-Windows installs the `tray-ui` feature; auto-start failures warn after install instead of hiding; unique nonce marker written first; completion text and console summary match the chosen options; `uninstall.cmd` supports paths containing `!` (no delayed expansion) and exits on the same compound line; `/DIR` trims quotes; help defaults updated; Publisher/Manufacturer/URLInfoAbout aligned to `VarishVJ`; uninstaller removes only owned shortcuts; MSI accepts `msiexec` exit 3010; setup/app Windows version metadata now includes CompanyName, LegalCopyright, FileVersion, and ProductVersion; installer tests verify marker `msi` and Publisher; release smoke tests expanded.
- [x] **Core, updater, and settings:** shared cross-process settings lock (`Config::update_settings` / `SETTINGS_LOCK_NAME`) used by GUI, CLI, tray, live processor, feature side effects, and update preference saves; GUI cached-save fallbacks hold the same lock; exit update timing honors CLI/live `update_mode`; `install --no-open` requires `--ui`; `update mode <MODE>` no longer collides with the global `--mode` flag; `--save-settings` uses the same lock; update status transitions, feature checks, option-aware restart arguments, Windows x64 asset preference, and staged executable SHA-256 re-verification right before the swap helper copies it; feature state rejects newer schema, preserves unknown keys, and uses side-effect locking; Feature Manager UI uses locked settings, constant-time token check, and security headers; IPC preserves profile-name case, rejects newlines, and writes the token atomically; auto-start values flatten options/CR-LF; diagnostics use `try_lock`; benchmark JSON escapes non-finite values; service wording corrected.
- [x] **GUI, tray, localization, and web preview:** expanded English/Spanish/German strings with placeholder parity tests; Home meter label fixed; Neural/AEC controls gated by installed features and disabled state not persisted; auto-update `last_checked` throttling; accent display/follow behavior fixed; keyboard flush with dirty Recommendations and F5/picker guards; startup-mode re-click fixed; folder-picker cancel ordering fixed; native maximized/titlebar restore fixed; async profile save/use via IPC; enrollment blocks close-to-tray and immediate update; singular/plural fixes; tray feature gating, update enablement, language, and profile fixes; web preview feature gates, side effects, profiles, enrollment, and controls aligned with the app.
- [x] **Audio, DSP, loopback, and ML:** finite-input, flatness, soft-limit, neural-mask, window, and bypass guards with tests; bypass preserves the noise floor and clears far-end samples; bounded capture buffer and non-finite sample sanitization; NaN ITD fix; AEC double-talk improvement; ML model validation; loopback COM/format RAII, full subformat GUID, 24/32-bit support, RMS sanitization, and unaligned-safe fields; noise-profile oldest eviction; deterministic fixture generator with fixed silent-noise fixtures and rounding; fixture README.
- [x] **Docs, tests, and release:** version 1.0.3 across Cargo, lockfile, WiX project, README, docs, issue template, and web preview; refreshed `RELEASE_NOTES.md`; moved unscheduled ideas out of `TODO.md` to `docs/IDEAS.md` so every TODO action item is complete; updated known limitations and audio-quality measurements; Linux tests pass (107 main + 9 setup-stub); Windows cross-target check passes; release workflow publishes MSI, setup EXE, tray/lean zips, SHA-256 checksums, winget, and Scoop manifests. Native Windows interactive installer/GUI visuals remain manual checks on Windows hardware.

## v1.0.2 security, reliability, and review-fix release (complete)

v1.0.2 fixes the findings from the Sourcery AI reviews of earlier pull requests and merges, tightens installer/updater/release security, and completes the remaining hardening TODO list.

- [x] **Release workflow security:** read-only default token, `persist-credentials: false` on checkout, write permission only on the publish job, `GH_TOKEN` only on `gh` steps; manual runs restricted to `main`; tags and commits must be on `main`; tag must match `Cargo.toml`; all release runs serialized with a global concurrency group; existing release verified against the commit and the explicit 13 asset filenames; retries repair only missing assets; concurrent creation handled.
- [x] **Setup/uninstaller security:** removed `%~1` batch argument injection (generated `uninstall.cmd` launches a PowerShell helper that reads switches safely); rejects non-empty unmarked install folders; MSI/manual uninstall requires `.mu-install`; cleanup aborts if the live processor does not exit and stops deleting if the marker changes; portable copies never touch shared shortcuts/startup/registration/updates; MSI copies delegate to `msiexec /x` and clean startup/updates through `--cleanup-autostart`; setup does not silently install without a terminal; ask-mode batch fallback does not delete files without consent.
- [x] **MSI installer:** added `InstallUISequence` (Welcome dialog and maintenance flow), `.mu-install` marker component, legacy setup cleanup on install, uninstall custom action; folder picker runs on a dedicated STA thread; installer test matches the exact MSI ProductCode.
- [x] **Updater:** child-process timeouts and kill; cross-process check/stage/discard locks; atomic version-specific staging that keeps the previous stage on failure and rechecks the feature; startup/exit timing honors `update_mode` and CLI override; arguments preserved across restarts; schedule state resets on failure; swap failures logged and pending update kept for retry; update status persisted across processes; `auto-update` usage marked on check/save; all available non-core features installed by state migration; settings hot-reload signature race fixed; `ipc-control` removal stops the processor; `update install` stops the live processor; standalone Feature Manager and tray honor update availability/timing.
- [x] **GUI, tray, and preview fixes:** contrast picks black/white by actual contrast (midtones) and enforces readable text/accents/nav rows for all themes and custom colors; picker rejects invalid pixel reads and blocks control clicks; GUI settings saves merge latest disk state; enrollment saves the selected device; recommendations submit only changed fields and flush on tab change; gated sliders disabled and not persisted; IPC polling/start/stop/apply run off the UI thread; snapped/maximized window shape uses `IsZoomed` and only caches successful regions; legacy `--mode tray` shortcuts migrate on GUI startup; GUI runs automatic update checks without a processor and applies immediate updates; web preview enrollment completes/cancels and contrast matches.
- [x] **Settings:** `Config::save` preserves unknown top-level keys for forward compatibility; add test coverage.
- [x] **Tests/docs/release:** added contrast, picker, settings-merge, heading/scroll, unknown-key, and updater/uninstaller script tests; version 1.0.2 in Cargo, lockfile, WiX project, docs, issue template, README, and web preview; refreshed `RELEASE_NOTES.md`; release workflow publishes MSI, setup EXE, tray/lean zips, checksums, winget, and Scoop manifests. Native Windows interactive installer/GUI behavior remains a manual check on Windows hardware; legacy setup over an MSI copy is unsupported (MSI removes legacy setup files/registration on install).

## v1.0.1 polish and bug-fix release (complete)

v1.0.1 fixes bugs found after v1.0.0, adds visual polish, completes localization of the main pages and tray, and keeps the release assets (MSI, setup EXE, zips, checksums, manifests).

- [x] **Visual polish:** Home live voice-probability sparkline; Calibration pitch-range bar (60-500 Hz) with current pitch marker; autoscroll hint pill and scroll-area hit test; smooth enrollment progress refresh.
- [x] **Localization:** expanded English/Spanish/German strings with a placeholder formatter; Home, Calibration, Settings, Features, Updates, Recommendations, titlebar, sidebar, autoscroll hint, and tray helper menu/status/tooltips localized; tray reloads language from settings without restart; fixed double `Processor:` status prefix.
- [x] **Audio fixes:** bypass now passes raw mic audio when AEC is enabled while keeping the filter warm; loopback learning extracts frames unlocked and applies them under the processor lock (no lost live labels); WASAPI loopback retries and reopens on device/format failure.
- [x] **Profiles and live control:** `profile save` marks the saved name active; CLI `profile save`/`profile use` route through live IPC when the processor runs with live control installed, and file writes are guarded by the profile-writer lock; live label/profile/toggle commands refresh GUI state; autosaved Neural strength and Echo canceller length sliders.
- [x] **IPC, diagnostics, defaults:** named-pipe client falls back to localhost immediately when no pipe exists; `profiles` list filters valid names; debug ring covers the full 10 s snippet window and pruning only removes `mu-debug-*.wav`; defaults aligned to docs (`ml_strength = 0.85`, `aec_taps = 512`); training-script docstring and benchmark comment corrected.
- [x] **Release:** version 1.0.1 across Cargo, docs, issue template, and web test preview; release workflow publishes MSI, setup EXE, tray/lean zips, SHA-256 checksums, winget, and Scoop manifests. Native Windows runtime visuals/audio/tray/WASAPI remain manual checks on Windows hardware.

## v1.0.0 milestone (complete)

v1.0.0 finishes every item that was open on the v1.0.0-beta.1 roadmap and the
product TODO list. Each entry below states what shipped and what was verified
(the release environment was Linux; Windows runtime checks run in CI and on
your desktop — see [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md)).

- [x] **Audio quality evidence:** redistributable CC0 synthetic speech/noise fixture set in `fixtures/` (`scripts/generate_fixtures.py`), `bench` command reporting SI-SDR, SNR, segmented SNR, in-project STOI-style metric, frame timing, and CPU share, with results and caveats in [docs/AUDIO_QUALITY.md](docs/AUDIO_QUALITY.md). PESQ is not bundled (licensing).
- [x] **Profile workflows:** named profiles in `profiles/<name>.toml`; `profile save|use|list|remove`, live IPC `profile NAME` / `profile-save NAME`, tray Profiles submenu, and Calibration page save/use controls. Backups remain compatible with existing profile schema v2.
- [x] **Diagnostics and recovery:** opt-in `--record-debug` with privacy-bounded WAV snippets in `debug-capture/` beside the profile (max files, snippet seconds, cooldown, atomic writes, pruning, temp cleanup, disk-full auto-disable), gated by the `debug-capture` feature.
- [x] **Release candidate hardening:** version 1.0.0 across Cargo, WiX, docs and preview; upgrade/uninstall/checksum/profile migration rechecked by CI smoke tests; support boundaries documented in `docs/KNOWN_LIMITATIONS.md`; release checklist in `docs/RELEASE_CHECKLIST.md`. Real Windows GUI/tray/installer visuals and physical audio hot-swap remain manual checks on Windows hardware.
- [x] **Beta readiness:** [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md), [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md), `.github/ISSUE_TEMPLATE/bug_report.yml`, and release CI gates (tests default + tray, Windows builds, installers, smoke tests, manifests).

## Remaining product / feature TODO

Nothing open. Every action item on this board is complete as of v1.1.2. Unscheduled ideas are kept separately in [docs/IDEAS.md](docs/IDEAS.md), not on the TODO board.

### Core audio quality
- [x] **Neural speaker isolation (`--ml`):** self-contained quantized int8 MLP runtime (`src/ml.rs`, `MUML1` format with CRC-32) with embedded `assets/models/speaker_mask.muml` (30 → 18 → 25, 1,200 bytes), `--ml`/`--no-ml`, `--ml-strength`, `--ml-model <path>`, feature gate `neural-isolation`, and automatic DSP fallback on any model error. Trained by `scripts/train_ai_models.py` (stdlib only). This replaces ONNX/`ort` (unavailable in the offline build environment) — documented honestly.
- [x] **Acoustic echo cancellation (AEC):** allocation-free NLMS adaptive filter (`src/aec.rs`) with double-talk freeze and ERLE telemetry, `--aec`/`--no-aec`/`--aec-taps`, fed by the WASAPI loopback far-end ring; unit test verifies >15 dB synthetic echo reduction.
- [x] **Dedicated VAD model:** embedded `assets/models/vad.muml` (30 → 12 → 1, 462 bytes), `--neural-vad`/`--no-neural-vad`/`--vad-model`, feature gate `neural-vad`, blended with the DSP voice probability and falling back safely.
- [x] **WASAPI loopback negative reference:** Windows WASAPI shared-mode loopback capture (`src/loopback.rs`) resampled to the input rate, feeding AEC and periodically learning system audio as `not-me` when `--loopback-reference` is on (feature gate `loopback-reference`); non-Windows continues without it.

### Controls, UX & packaging
- [x] **GUI calibration wizard:** native **Calibration** page with live voice-probability and input-level meters, pitch vs the enrolled profile range, ME / NOT ME buttons, and named-profile save/use controls; Ctrl+1..6 page shortcuts and the terminal HUD remain.
- [x] **Multi-profile support:** named profile storage, CLI save/use/list/remove, live IPC switching/saving, tray Profiles submenu, and GUI controls; `--profile` still selects a custom profile file.
- [x] **Diagnostics recorder:** `--record-debug` with `--debug-max-files` and `--debug-seconds`; see above.
- [x] **Packaging:** winget and Scoop manifest templates in `packaging/` filled with real version/hashes at release time by `scripts/write-package-manifests.ps1` and uploaded with the release; Windows Service support via `service install|uninstall|status` (`sc.exe`) and hidden `--service-run` dispatcher (`src/service.rs`); WiX v7 MSI, setup EXE, and portable zips still ship.
- [x] **Cross-platform verification:** Linux unit tests and ALSA build verified (107 main + 9 setup stub at v1.0.3; 93 + 6 at v1.0.0); Windows compile check (`--target x86_64-pc-windows-gnu --features tray --bins --tests`) and Windows CI build/test pass; per-platform boundaries documented in `docs/KNOWN_LIMITATIONS.md`. Real CoreAudio/PulseAudio/PipeWire hardware runs remain manual.
- [x] **Localization & accessibility:** English/Spanish/German navigation, tray labels, and key status strings (`src/i18n.rs`), language selector in Settings, localized tray helper; tooltips and documented keyboard/middle-click shortcuts.

### Security, reliability & performance
- [x] **Benchmark harness with real speech fixtures:** see Audio quality evidence above (synthetic CC0 corpus; SI-SDR / SNR / SegSNR / STOI-style; external PESQ if needed).
- [x] **Windows named-pipe IPC with user DACL:** per-user pipe `\\.\pipe\MicrophoneUtilities-<SID>` created with a protected DACL (`D:P(A;;GA;;;<SID>)`) via `ConvertStringSecurityDescriptorToSecurityDescriptorW`, plus the per-run token; authenticated localhost port 47891 remains only as a fallback. Extended `status` reports pitch, neural/VAD/AEC state, ERLE, and active profile.

### v1.0.0 UX polish
- [x] **Windows accent color:** Settings > Accent color has a **Windows accent** swatch and button; `accent = "windows"` reads `HKCU\Software\Microsoft\Windows\DWM\AccentColor` (ABGR DWORD) via `RegGetValueW`, refreshes every 2 seconds while active, keeps contrast via `ensure_contrast`, and falls back to `#4f46e5` off-Windows (or `MU_WINDOWS_ACCENT`).
- [x] **Middle-click autoscroll:** middle-click in the content area anchors an autoscroll point; moving the pointer away scrolls proportionally with a dead zone and speed cap; any other click or Esc stops it; overlay ring, direction chevrons, cursor change, and repeat-while-active repaint. Mirrored in the browser test preview.
- [x] **Visual polish:** live meter bars for voice probability and input level, AI/AEC/pitch/profile status chips on Home, Calibration page, audio-intelligence and language cards in Settings, Windows accent control, and version 1.0.0 preview updates.
- [x] **Performance and correctness fixes:** NLMS update corrected (no extra reference factor), STOI correlation normalization fixed, neural model CRC/byte-weight serialization fixed and regenerated, AI stages off by default, settings hot-reload uses `reconfigure` (reloads models) and restarts streams for AEC/tap changes, loopback started lazily when AEC/loopback is enabled, and debug capture copies into preallocated rings only when enabled.

## Completed (implemented on top of the v0.1 baseline)

### v1.0.0 — Complete TODO, AI, Windows accent, autoscroll, packaging
- [x] **AI stack:** `src/ml.rs` (`MUML1` int8 MLP runtime, `MlRuntime`, `VadRuntime`, feature builder, no per-frame allocation), embedded trained models, `src/aec.rs` NLMS AEC, `src/loopback.rs` WASAPI loopback capture + `FarEndBuffer` + not-me learning. All gated by feature segments (`neural-isolation`, `neural-vad`, `echo-cancellation`, `loopback-reference`, `debug-capture`) installed automatically by the v1→v2 feature-state migration; defaults off for DSP compatibility.
- [x] **New modules:** `src/profiles.rs`, `src/diagnostics.rs`, `src/i18n.rs`, `src/bench.rs`, `src/service.rs`; new CLI commands `bench`, `service install|uninstall|status`, `profile save|use|list|remove`, new flags `--ml`, `--neural-vad`, `--aec`, `--loopback-reference`, `--record-debug`, and related tuning flags.
- [x] **IPC:** per-user Windows named pipe with protected DACL and token auth, TCP fallback on Windows/non-Windows, `profile NAME`, `profile-save NAME`, `profiles`, and richer `status` fields (all parsed by `LiveStatus` for GUI/tray).
- [x] **GUI/tray:** Calibration tab, Windows accent option, middle-click autoscroll with overlay and velocity curve, AI toggles, language selector, named-profile controls, live meters and chips, keyboard shortcuts, localized tray helper with Profiles submenu.
- [x] **Docs & packaging:** `fixtures/` + `scripts/generate_fixtures.py`, `scripts/train_ai_models.py`, `docs/AUDIO_QUALITY.md`, `docs/KNOWN_LIMITATIONS.md`, `docs/RELEASE_CHECKLIST.md`, `.github/ISSUE_TEMPLATE/bug_report.yml`, `packaging/winget` + `packaging/scoop` templates + `scripts/write-package-manifests.ps1` wired into the release workflow.
- [x] **Tests:** 107 main + 9 setup stub tests pass on Linux at v1.0.3 (93 main + 6 setup stub at v1.0.0); Windows tray/default target checks pass; release workflow builds MSI, setup EXE, zips, checksums, and manifests.

### v0.9.1 WiX v7 MSI installer
- [x] **MSI package:** SDK-style `installer/MicrophoneUtilities.wixproj` (`WixToolset.Sdk/7.0.1`, `WixToolset.UI.wixext/7.0.1`, WiX v4+ schema, `<AcceptEula>wix7</AcceptEula>`), `installer/MicrophoneUtilities.wxs` (per-user scope, UpgradeCode + MajorUpgrade, embedded CAB, LocalAppData default path, app/README/LICENSE components, Start Menu shortcut, conditional Desktop shortcut, ARP metadata), and `installer/UI.wxs` (custom WixUI dialog set with standard dialogs and `MuInstallDirDlg`, path validation via `WixUIValidatePath_X64`).
- [x] **Modern Explorer folder picker:** `installer/customaction/BrowseFolder.c` compiled to an x64 DLL custom action (`MuBrowseForFolder`) that opens `IFileOpenDialog` with `FOS_PICKFOLDERS` (Quick Access, address bar, New folder) and sets the directory property named by `WIXUI_INSTALLDIR`; the legacy folder-tree `BrowseDlg` is not included.
- [x] **Build, test, release automation:** `scripts/build-wix-installer.ps1` (MSVC via vswhere, compile custom action, dotnet build WiX project, SHA-256 output), `scripts/test-installer.ps1` (MSI table assertions + silent install/uninstall/ARP/shortcut/default+custom-dir checks), `scripts/package-release.ps1 -Msi` (adds MSI to assets/checksums), release workflow triggers on `main` and `v*` tags with tag/version check and MSI smoke tests, CI `installer` job on windows-latest.
- [x] **Validation:** local WiX 7.0.1 compile/link on Linux passes (MSI bind needs Windows `msi.dll`); C custom action compiles cleanly with export; PowerShell/YAML/XML checks pass; Windows CI builds the MSI and runs the install/uninstall tests. Interactive folder-picker appearance is a manual check on Windows 11.

### v0.9 desktop polish, themes, tray helper, startup modes & installer
- [x] **Custom titlebar and typography:** borderless window drawn with an app-owned titlebar (logo, version badge, drag, double-click maximize/restore, custom minimize/maximize/close buttons) and no native Windows titlebar; maximize fills the monitor work area and restores the previous rectangle; Segoe UI loaded from the Windows fonts folder with a semibold display family and built-in fallback; retuned text sizes, spacing, buttons, inputs, cards, banners, badges, scrollbars, and adaptive device widths.
- [x] **Themes and Settings:** Light, Dark, and System themes (System follows Windows `AppsUseLightTheme`); Settings tab with equal-width theme cards, minimize/close-to-tray toggle with explanation, Start with Windows radio cards (Off / Core only / Core with tray icon), and About card with config path. `theme` and `close_to_tray` persist in `settings.toml`; old settings files load with defaults (`system`, `true`).
- [x] **Tray helper and UI deload:** close-to-tray starts a lightweight tray helper (`--tray-helper`, no window or UI loading) and exits the app window process; helper single-instance mutex; core processor keeps running; helper controls Open, status, Start/Stop, bypass, auto-level, presence, gain ±3 dB, ME / NOT ME labels, update check, and Quit; tray icon tooltip reflects processor state. Disabling close-to-tray uses normal taskbar minimize and exits the app window on close while the core stays up; GUI window single-instance guard focuses an existing window.
- [x] **Start with Windows modes:** hidden VBScript launcher in HKCU Run for core only (`--daemon --autostarted`, no window, no tray) or core with tray icon (`--tray-helper --autostarted`, tray helper starts core), plus Off; GUI/CLI/setup changes update the same entry; logs start without an app window.
- [x] **Bug fixes:** "Checking for updates..." now lives only inside the Updates page and clears when the check completes; global action status clears after 8 s; telemetry tiles no longer wrap; theme cards equal width; scrollbars match palette; maximized borderless window keeps the custom titlebar; second GUI launch exits.
- [x] **Installer:** redesigned modern WinForms wizard (dark header, version badge, cards, flat buttons, startup radio choices), `/STARTUP=off|core|tray`, `/AUTOSTART` (core only), `/AUTOSTART_TRAY`/`--autostart-tray`, `/NOAUTOSTART`; release workflow smoke-tests both startup modes and verifies Run value/VBS content and cleanup.
- [x] **Checks:** Linux 65 main + 6 `mu-setup` tests pass; Windows default/`gui`/`tray` target checks clean; manual Wine checks of titlebar/maximize, fonts, themes (System switching via registry), Settings/startup modes, close/minimize-to-tray, startup helper/core launches, update message, and installed layout; release assets with checksums. Real Windows installer visuals, real Segoe UI/theme change events, popup tray menu clicks, and physical audio need a real Windows check.

### v0.8 native desktop app, optional uninstall removal & Windows integration
- [x] **Real native desktop app (Windows GUI subsystem):** the installed EXE is a windowed Rust app (no terminal). No arguments or shortcuts open the full egui/eframe window: Home (Start/Stop background processor, live telemetry and controls, input/output device pickers, sound settings, voice profile summary, background enrollment with progress), Features, Updates, and Recommendations. CLI arguments still attach the console; `ui` opens the window explicitly; closing the window leaves the background processor running.
- [x] **Optional program-folder removal on uninstall:** bare `--uninstall` asks with a native Yes/No/Cancel dialog (Yes removes the folder, No keeps files, Cancel aborts); `--remove-files` and `--keep-files` are explicit flags; `uninstall.cmd /S` removes and `/KEEP` keeps; the batch fallback respects KEEP; portable copies are never deleted.
- [x] **Windows-native setup/uninstall integration:** `mu-setup.exe` and the app are GUI-subsystem programs with parent-console attach when run with arguments; shortcuts launch the app with no arguments; Apps & Features `UninstallString` runs the app's uninstall prompt and `QuietUninstallString` runs silent removal; added `InstallDate` and `EstimatedSize`; setup completion text and shortcut output updated.
- [x] **Tray/polish:** tray double-click opens the app window; menu text is **Open Microphone Utilities…**; IPC `request_command` + `LiveStatus` parsing; audio device enumeration; clean warnings across default/gui/tray builds.
- [x] **Release workflow smoke tests:** Start-Process-based GUI-exe output capture; tests `--version`, `--uninstall --remove-files`, `--uninstall --keep-files` then remove, `uninstall.cmd /S`, and `uninstall.cmd /KEEP` then `/S`.
- [x] **Tests:** 63 main + 6 setup-stub tests on Linux/macOS, plus the Windows-only mutex test and Windows tray GUI tests on Windows.

### v0.7 native UI, setup wizard, uninstall & release
- [x] **Native Rust UI:** egui/eframe window (`microphone-utilities ui`, feature `gui`, included by `tray`) with Updates, Features, and Uninstall recommendations sections; tray opens the native window instead of a browser (browser Feature Manager remains as fallback); programmatic window icon.
- [x] **Reliable self-uninstall:** `microphone-utilities --uninstall` stops the live processor, clears auto-start, Apps & Features, shortcuts, and staged updates, then removes the install folder from a `%TEMP%` PowerShell helper after the process exits; `uninstall.cmd` runs from `%TEMP%` and calls it with a batch fallback; installer writes a `.mu-install` marker so portable copies are not deleted.
- [x] **Windows setup wizard:** WinForms folder-selection wizard with Explorer folder browsing, same-window new-folder creation, shortcut/auto-start checkboxes, silent/CLI flags preserved, `/NOUI` console fallback, versioned title, and interactive completion/error message boxes.
- [x] **Release automation:** `.github/workflows/release.yml` runs the tests (default and tray), builds lean + tray + setup assets, packages them with `scripts/package-release.ps1`, smoke-tests silent setup with `--uninstall` and `uninstall.cmd`, and publishes the GitHub release from `RELEASE_NOTES.md`. v0.7.0 is the first release after v0.5.0; the 0.6.0 work was never released separately.
- [x] **Tests:** 62 main + 5 setup stub on Linux/macOS, plus the Windows-only mutex test on Windows.

### v0.6 features, updates & performance
- [x] **Automatic updates:** new `auto-update` feature checks GitHub Releases at startup and every 24 hours while running, downloads the matching tray/lean Windows zip plus `SHA256SUMS.txt` with `curl.exe`, verifies the SHA-256 checksum, extracts `microphone-utilities.exe`, and stages it under `updates/` beside the profile.
- [x] **Check for updates button:** Feature Manager UI **Updates** panel with a **Check for updates** button, automatic-checks toggle, status text, and install-timing selector; tray menu **Check for updates** item; CLI `update check|install|status|mode`; `/api/update` state endpoint and token-protected update actions.
- [x] **Selectable install timing:** `update_mode` in `settings.toml` (and `--update-mode`, UI radio buttons, `update mode`) supports `immediate` (install and restart now), `background` (download silently; install at next exit and reopen automatically), `on-exit` (install when closed, no reopen), and `next-launch` (default; stage and apply at next start). A hidden PowerShell swap helper waits for process exit, copies with retries, removes the staged copy, and optionally relaunches with the original arguments; scheduling is idempotent per process and staged updates apply on startup; uninstalling `auto-update` discards staged files.
- [x] **Debug and performance improvements:** settings hot-reload uses file size/mtime before reading `settings.toml` (no four reads per second while idle); per-frame manual gain conversion in the DSP is computed once instead of twice; the update control-loop poll is throttled to every 2 seconds while network/staging work runs on a background thread; immediate-install and exit paths cannot schedule duplicate swap helpers.
- [x] **Tests:** 64 total (61 main + 3 setup stub): adds release JSON parsing/asset selection, semver comparison, checksum parsing, update-mode/config sanitization, restart argument quoting, staged metadata/status JSON, and `/api/update` + Check for updates button coverage.

### v0.4 features & reliability
- [x] **Per-input-device noise profiles + speech-preservation fixtures:** learned adaptive noise-floor snapshots persist in `noise_profiles.toml` keyed by the configured input selector (`<default>` when unset), restore on startup, save periodically (~60 s) and on exit, save-old/load-or-reset on live device switch, and are cleared by `noise-reset`; regression tests cover store round-trip/sanitization, noise-state export/import, trained-voice preservation over a saved noise profile, and a strength/attack sweep speech-preservation fixture.
- [x] **Transient suppression:** per-frame spectral-flux click/tap detection with instant attack and smooth release, enabled by default via `transient_suppression` / `--transient-suppression` / `--no-transient-suppression`; transient frames are excluded from noise learning.
- [x] **True-peak lookahead limiter:** 4× Catmull-Rom inter-sample peak detection and smoothed per-hop gain reduction after the soft-knee ceiling, enabled by default via `true_peak_limiter` / `--true-peak-limiter` / `--no-true-peak-limiter`; stereo widener output is ceiling-limited.
- [x] **Live stream recovery / device hot-swap:** audio supervisor reopens capture/playback streams with interruptible exponential backoff (250 ms..5 s) on stream errors or unplug; stream error callbacks request a restart instead of exiting the process.
- [x] **Live FFT/hop and device switching:** live `settings.toml` edits to `fft_len`/`hop` or `input`/`output` queue a pending config and reopen streams automatically via `Processor::reconfigure` (FFT plans/windows/COLA/buffers rebuilt, noise/profile preserved), swapping per-device noise profiles on input change; scalar DSP edits still apply immediately.
- [x] **Audit fixes:** partial capture-frame carry across callbacks, `Resampler` zero-rate guard, `AudioRing` timestamp/underrun fixes, `SpatialWidener` raw dual-mono at width 0, atomic write unique temp+fsync+retries with no direct-write fallback, settings device trimming, state-lock in `load_or_init`, empty feature-list rejection, recommendation day clamping, Windows `raw_arg` URL launch, IPC stale-token cleanup/worker threads/timeouts/usage gating, option-aware autostart arg stripping and VBS target-aware self-heal, setup uninstaller `%` escaping/cleanup retries, packager semver/footer/stream fixes, profile pitch-metadata repair and WAV sample-rate checks, batch usage mark only on success.
- [x] **Tests:** 58 total (55 main + 3 setup stub).

### v0.3 features & packaging
- [x] **Adaptive noise-floor tuning & reset/snapshot controls:** `adaptive_noise_strength` (0..1, default 0.9) and `adaptive_noise_attack` (0.001..0.25, default 0.02) in `settings.toml`, `--noise-gate-strength` / `--noise-gate-attack` CLI overrides, IPC `noise-status`/`noise-snapshot` telemetry (learned bands, mean gate, noise EMA), and `noise-reset` to clear learned bands and reopen band gates without resetting stream/OLA state.
- [x] **Profile schema v2 migration & checksum:** `PROFILE_VERSION = 2`, `feature_bins = 64` layout marker, embedded CRC32 `checksum` over the numeric payload; legacy v0/v1 profiles migrate on load, v2 files require a valid layout and matching checksum (tampering/missing checksum rejected), `profile migrate [FILE]` backs up to `.bak` and rewrites, and `profile-info` reports schema/checksum status.
- [x] **Batch offline processing:** `process IN_DIR OUT_DIR` processes all top-level `.wav` files in sorted order with per-file progress, continues after individual failures and exits non-zero if any failed, and uses non-overwriting output names (`stem.processed.wav`, `stem.processed.2.wav`, ...); single-file processing into a directory uses the same unique naming.
- [x] **Autostart self-heal:** when the `autostart` feature is installed and a Run entry already exists, the next live run detects a missing/empty/garbage wrapper or a wrapper not targeting the current exe and regenerates `autostart-hidden.vbs` plus the `wscript.exe` Run pointer; never creates auto-start for users who did not opt in.
- [x] **Windows setup EXE + release packaging:** `mu-setup` stub binary with embedded payload (CRC32 footer), per-user install to `%LOCALAPPDATA%\Programs\Microphone Utilities`, interactive/silent options, Start Menu/Desktop tray shortcuts, optional auto-start, Apps & Features uninstaller (`uninstall.cmd`) that preserves profile/settings, and `scripts/package-release.ps1` producing setup EXE + tray/lean zips + SHA-256 checksums.
- [x] **Tests:** 46 total (43 main + 3 setup stub): adds adaptive noise strength/reset controls, batch output path non-overwrite, profile v2 checksum/tampering, hidden launcher self-heal detection, and setup payload/flag/uninstall-script tests.

### v0.2 features & bug fixes
- [x] **Configurable DSP frame/hop sizes + latency presets:** `fft_len`/`hop` in `settings.toml` validated as power-of-two 256..4096 with exact divisor and 2x..8x overlap, `--latency-ms low|normal|ultra` (512/128, 1024/256, 256/64), exact COLA recomputed for every geometry, shared by live/enroll/label/offline processing; hot-reload defers geometry/device changes to restart with a log instead of mismatching the live stream.
- [x] **Per-band adaptive noise floor:** 24 log-spaced band EMAs track steady noise when frames are noise-like or spectrally flat; noise-only bands receive smoothed attenuation scaled by `isolation`; `--adaptive-noise`/`--no-adaptive-noise` and `adaptive_noise_floor` toggle it; reset clears learned bands/gates.
- [x] **Profile backup, export/import/reset + schema guard:** `profile export|import|reset`, automatic `profile.toml.bak`, `version = 1` (missing/0 migrates, newer rejected), import/reset require `voice-isolation` and the profile-writer mutex.
- [x] **Hidden auto-start launcher:** generated `autostart-hidden.vbs` launched by `wscript.exe //B //Nologo` removes the logon console flash; VBS quoting escaped; uninstall (including feature side effect, silent variant) removes registry value and script.
- [x] **Real-time DSP/offline bug fixes:** per-frame pitch detection uses preallocated scratch (`detect_pitch_with_scratch`) so audio callbacks do not allocate; `SpatialWidener` fixed circular fractional-delay line removes the unintended 1-sample delay at ITD=0 and supports live ITD updates; `process_wav` uses active `fft_len`, zero-pads the final partial frame, flushes resampler lookahead on both passes, and preserves exact input length/tail; `AudioRing` capacity derives from actual output sample rate.
- [x] **Tests:** 39 total (7 added for v0.2): FFT/hop sanitize geometry, pitch scratch equivalence, per-geometry COLA unity gain, per-band floor attenuation, spatial zero-ITD/live update, offline WAV length/tail, hidden VBScript escaping.

### Audio & DSP
- [x] **True spatial/direct stereo:** `SpatialWidener` applies a short interaural time difference (default 20 µs, `--spatial-itd-us` 0..60) plus complementary ILD, scaled by `--presence-strength` and live voice probability; L+R ≈ 2·mono (mono-compatibility test).
- [x] **Higher-quality resampler:** 32-tap Blackman-windowed sinc resampler anchored to absolute input coordinates, continuous phase across chunks, chunk-size-invariant test.
- [x] **Drift correction + jitter buffer:** PI servo on ring-buffer occupancy (~50 ms target, ±3% clamp) compensates independent capture/playback clocks (verified on a virtual device reporting 44.1 kHz but delivering ~43.4 k samples/s).
- [x] **Zero-allocation real-time callbacks:** preallocated `InputChain` scratch buffers, iterator-based input streaming, no per-callback conversion buffers, evict-before-push ring buffer and pop-before-push timestamp deque so preallocated containers never grow on audio threads.
- [x] **Bypass state hygiene:** toggling bypass resets `Processor` overlap-add/smoothing, resampler, and widener state to avoid transition clicks.
- [x] **8-bit WAV support fix:** `read_wav_mono` divides signed-centered 8-bit samples by 128; covered by a WAV test.
- [x] **Consistent sample conversion + true RMS:** live `i16` decode uses `/32768.0`, `u16` uses `/32768.0 - 1.0`; windowed-sinc output rounded on encode; VAD/AGC/telemetry RMS is computed on the unwindowed frame (Hann window previously under-reported by ~3 dB).

### Controls, UX & reliability
- [x] **Auto-start helper + `--daemon` detach + rotating log file:** per-user HKCU Run entry via `reg add` (no admin needed; avoids Task Scheduler access/261-char issues) with `--install-autostart` / `--uninstall-autostart`; detached child launched via `CreateProcessW` + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` so caller pipes are not held open. Auto-start entry includes `--daemon` so no foreground console is left behind. `--daemon --log-file <PATH>` redirects child stdout/stderr to an append handle (rotates to `<PATH>.old` above 5 MB); launch-control flags are stripped from the child command line.
- [x] **Single-instance guard + profile write protection:** session-local named mutex (`Local\Microphone Utilities live processor`) rejects a second live processor before it touches audio devices/IPC; `enroll`/`label`/`calibrate` also take the mutex so external profile writers cannot clobber a running instance's in-memory profile.
- [x] **True high-water ring telemetry:** `peak_buffered_frames` (`peak_buf=`) tracks observed max ring occupancy via `fetch_max`, separate from the fixed 2 s capacity (`buf=used/capacity`), in both `--stats` and IPC `status`.
- [x] **Robustness fixes:** AGC gain resets to 1.0 when `auto_level` is disabled; corrupt/wrong-size/non-finite profiles are hard errors instead of silently resetting to defaults (`load_or_default`) with legacy pitch metadata repaired; WAV decode errors propagate; profile writes round to i16; mono-only output devices fall back to 1 channel; `i32`/`u32`/`f64` live audio formats supported; daemon log-file rotation and profile-path resolution ordering fixed.
- [x] **Terminal calibration HUD:** `microphone-utilities calibrate` shows voice probability bar, RMS, detected pitch vs enrolled range, live hotkeys `m`/`n`/`s`/`q` (+ Ctrl+C).
- [x] **IPC authentication token:** per-run `OsRng` token stored beside profile (`ipc.token`), constant-time comparison, `auth <token>` → `ok` handshake, `--token` / `MU_IPC_TOKEN` overrides, rejected non-finite args, token removed deterministically when the joined IPC thread exits.
- [x] **End-to-end latency & underrun telemetry:** ring-buffer timestamps report `lat_ms`, `buf=used/capacity`, and `underruns` in both `--stats` and IPC `status`.
- [x] **IPC server clean shutdown + socket handling:** non-blocking accept loop; accepted sockets forced back to blocking mode (Windows nonblocking inheritance bug) with 2 s read/write timeouts; IPC thread joined on exit.
- [x] **Tray checkbox synchronization:** tray mirrors processor state every `WaitUntil` wake (200 ms, no busy `Poll` loop); tray gain clamp matches config/CLI/IPC (±120 dB).
- [x] **Config hygiene:** `--input ""` / `--output ""` clears persisted devices; `Config::sanitize` clamps and repairs NaN/inf/out-of-range TOML values on load and hot-reload; atomic temp+rename writes for settings/profile; live control changes persist only the changed field immediately (one-off CLI flags are not baked into `settings.toml`); invalid hot-reload edits are ignored.
- [x] **Labeling feedback:** live `me` / `not-me` (IPC, tray) reports when no voiced frame is available, reports save failures, and saves a cloned profile outside the DSP lock.
- [x] **Modular feature install/uninstall + Feature Manager UI + usage recommendations:** single binary with per-feature gates stored in `features.toml` beside the profile; install-time selection (`install`, `install --only`, `install --ui` browser picker with a minimal preset), post-install `features install/uninstall` (CLI or localhost token-protected browser UI), side effects (turn off settings, remove HKCU Run entry when `autostart` is removed), gated commands/IPC/tray/audio segments, per-feature usage tracking (live heartbeat, IPC, one-shot commands, `--autostarted` for autostart), unused-feature uninstall recommendations (default 30 days, core excluded, per-feature never-recommend, reset usage), recommendation cancel icon ("Turn off these recommendations") and gear settings dialog, and cross-process feature-state locking with merge on flush.

### Known baseline items (from the original v0.1 list)
- [x] **Better TV/music rejection:** spectral-flatness penalty + out-of-range pitch gate in `VoiceProfile::score`.
- [x] **Background-mode live labeling IPC:** localhost TCP `send <command>` (me, not-me, bypass, gain, isolation, auto-level, presence, presence-strength, status, quit).
- [x] **Persistent settings config:** `settings.toml` with gain/target/isolation/limiter/device names, CLI overrides, `--save-settings`, and live hot reload.
- [x] **Brickwall limiter:** soft-knee ceiling after `--gain-db` to prevent clipping at extreme boosts.
- [x] **Telemetry & offline processing:** `--stats` (DSP µs/frame, gain, peak, frames) plus `process in.wav out.wav` using the same DSP pipeline.
- [x] Exact Hann COLA overlap-add normalization + unity-gain sine test.
- [x] AGC holds during silence instead of lifting the noise floor.
- [x] `ControlMsg` channel drained on a dedicated thread in both background and tray modes.
- [x] Unified feature extraction (`Processor::learn_frame`) for live, enrollment, offline labeling, and offline processing.
- [x] Tray migrated to `ApplicationHandler` / `run_app`.
- [x] Unit test suite (was **58 tests** at v0.4; now **116 tests**: 107 main + 9 `mu-setup` stub at v1.0.3; 99 tests: 93 main + 6 setup at v1.0.2; originally 55 main + 3 `mu-setup` stub across pitch, scratch parity, feature extraction, profile scoring/corruption/schema handling and v2 checksums, unity gain across frame geometries, limiter, true-peak limiting, transient suppression preservation, raw RMS, AGC disable reset, isolation gate, per-band adaptive floor strength/attack/reset, noise-profile state round-trip and device store, reconfigure/stream-reset preservation, speech-preservation fixture sweeps, batch output path non-overwrite, resamplers, monotonic spatial widening/zero-ITD delay/live ITD, capture partial-channel carry, drift servo, offline WAV length/tail, 8-bit/16-bit/float WAV, config sanitize/FFT-hop validation, IPC parsing/token, option-aware argument/VBS quoting and autostart self-heal detection, single-instance mutex, feature catalog/install/uninstall/gates/recommendations, usage-tracker merge under concurrent CLI writes, Feature Manager HTTP actions, and setup payload parsing/CRC/flags/uninstaller generation).

---

## Agent notes

Architecture, threading/locking, IPC, auto-start/daemon, DSP invariants, sample conversions, build environment, verification commands, and smoke-test recipes now live in [AGENTS.md](AGENTS.md).
