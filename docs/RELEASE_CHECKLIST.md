# Release checklist

Use this checklist before tagging or publishing a release. The v1.2.3 release
workflow (`.github/workflows/release.yml`) automates the Windows build, tests,
setup-stub build, packaging, smoke tests, and publish steps; this list covers
the checks that need human review. Do not skip a failing smoke test to "make
it pass": read the failure and fix the cause. Keep the workflow's log-capture
and error-reporting steps.

## Before the release

- [ ] Bump the version in one main place (`Cargo.toml`), then check every
      other place: `Cargo.lock` root package, `installer/MicrophoneUtilities.wixproj`
      default `<Version>`, `README.md` asset names/commands, `RELEASE_NOTES.md`,
      `.github/ISSUE_TEMPLATE/bug_report.yml` placeholder, the web preview
      (`web-test/app.js` `APP_VERSION`/`NEXT_VERSION`, `index.html`,
      `tests.html`, `selftest.js`, `web-test/README.md`), `TODO.md`,
      `docs/KNOWN_LIMITATIONS.md`, `docs/AUDIO_QUALITY.md`, `AGENTS.md`, and
      `scripts/package-release.ps1` comments. Run a search for the old version
      number before pushing; only historical release notes and dependency
      versions should still match.
- [ ] `RELEASE_NOTES.md` top section describes the user-visible changes,
      defects fixed with root causes, update safety checks in plain words,
      assets, install steps, actual verification results, and known limitations
      for this version. It is used as the GitHub release body.
- [ ] `python scripts/generate_credits.py` was run after any dependency change,
      and `docs/THIRD_PARTY.md` and the README Credits section are current.
- [ ] `TODO.md` reflects completed and open items honestly.
- [ ] `docs/KNOWN_LIMITATIONS.md` and `docs/AUDIO_QUALITY.md` match what was
      actually verified in this cycle (refresh benchmark and profile-score
      numbers when DSP or scoring changes).
- [ ] `cargo test --locked` passes (default features, including the 11
      `mu-setup` tests; expect 4 ignored diagnostic tests).
- [ ] `cargo test --locked --bin mu-setup` passes and `cargo build --release --locked --bin mu-setup`
      produces `target/release/mu-setup.exe` on Windows.
- [ ] `cargo test --locked --features tray` passes on Windows CI and
      `cargo check --locked --target x86_64-pc-windows-gnu --features tray --bins --tests`
      passes locally (compile check when a Linux host is used).
- [ ] `cargo test --locked update::` covers the updater. Check `src/update.rs`:
      downloads use HTTPS `curl.exe`, `SHA256SUMS.txt` is required and matched,
      the downloaded ZIP/MSI hash is verified, the portable ZIP's inner
      `SHA256SUMS.txt` is verified when present, `pending.json` stores the
      staged payload's own SHA-256 (EXE hash for portable ZIP, MSI hash for
      installed copies), and the generated swap script re-hashes the staged
      payload before swapping and aborts on mismatch. Do not remove these checks.
- [ ] Release packaging still writes `SHA256SUMS.txt` and one `.sha256` per
      asset (setup EXE, MSI, ZIP); `.github/workflows/release.yml` still
      requires and publishes all seven assets and keeps the smoke tests,
      log-capture, and error-reporting steps.
- [ ] Neural fixture tests pass (`cargo test --locked neural_`),
      `microphone-utilities models test` passes on real DSP features from
      synthetic speech and room noise (speech probability/VAD clearly above
      room noise), and `python3 scripts/train_ai_models.py --check` reports
      passing metrics.
- [ ] `cargo test --locked -- --ignored debug_isolation_contrast --nocapture`
      and `microphone-utilities bench --dir fixtures --json` run and the numbers
      in `docs/AUDIO_QUALITY.md` are refreshed if the DSP changed.
- [ ] `microphone-utilities doctor` reports 0 failed checks on a working setup
      (15 checks normally; the 16th `ipc-live` check runs only when `ipc.token`
      exists), and `microphone-utilities settings --check` exits 0.
- [ ] `microphone-utilities profile score <wav>` gives a sensible verdict for own
      voice, another voice, and background noise (with NOT ME data: own voice
      high, other voice/TV low).
- [ ] `microphone-utilities info`, `models info|test`, `settings --json --check`,
      `settings --reset`/`--export` (unknown keys dropped), `process --csv`
      (clean CSV on stdout for one file and a folder), and `bench` without
      `offline-processing` installed (fails with a clear feature error) were
      smoke-checked if those code paths changed.
- [ ] Stopping the processor works without `ipc-control`: GUI/tray/uninstaller/
      updater use the shared stop helper (`processor.stop` request file beside
      the profile plus IPC quit when available); removing `ipc-control` stops
      live control but leaves the processor running.
- [ ] Autostart mode marker (`autostart-mode.txt`), launch-argument stripping,
      install-marker classification for setup EXE installs, and uninstall
      process cleanup (processes whose executable path is under the install
      folder) are checked when those paths change.
- [ ] `node --check web-test/*.js` passes and `web-test/tests.html?autorun=1`
      reports 0 failures in a browser; the preview version labels match the
      release (demo version v1.2.3, next version v1.2.4).
- [ ] A v1.1.2 profile file migrates to schema v3 on load (and `profile migrate`
      rewrites it canonically).
- [ ] No untracked build artifacts, logs, or `.manual-check/` content are
      committed; `fixtures/`, `assets/models/`, and `web-test/` are current.

## On a physical Windows desktop (when available)

- [ ] MSI installs per-user without elevation, creates Start Menu shortcut,
      shows the app icon in Installed apps, keeps the Desktop shortcut choice
      on upgrade, and uninstalls cleanly while keeping `%APPDATA%` data.
- [ ] Setup EXE installs per-user (windowed wizard and `/S` silent mode),
      creates the selected shortcuts, Start with Windows mode, and generated
      `uninstall.cmd`/`uninstall.ps1`; uninstalling keeps `%APPDATA%` data and
      stops a running processor from the install folder.
- [ ] First launch after MSI/setup EXE install shows the setup dialog (Full app
      / Tray only / Background processor only); keys 1/2/3 work; Tray and
      Background choices start the background processor immediately and
      `daemon.log` shows the running processor; the choice can be changed with
      Change setup... on the Features page.
- [ ] Start/Stop/Restart work from the GUI and tray with `ipc-control`
      uninstalled (stop-request file path), and the tray helper exits after
      `tray-ui` is uninstalled.
- [ ] Auto-update from v1.2.2 to v1.2.3 works for an installed MSI/setup copy and
      for a portable ZIP copy; the swap helper refuses a tampered staged payload
      (change one byte and confirm the pending update is discarded). Keep
      `SHA256SUMS.txt` and `.sha256` downloads alongside.
- [ ] Native window: text is sharp at 100%, 125%, and 150% display scaling;
      themes, Windows accent swatch, custom colors, eyedropper, caption
      buttons, and Settings cards look correct.
- [ ] Monochrome theme shows a black accent in Windows light mode and a white
      accent in dark mode, and switches within about 2 seconds when Windows
      changes theme. The Black accent preset is present and readable.
- [ ] Alt+Tab and the taskbar button show the accent-colored icon, and it
      updates when the accent or icon color changes.
- [ ] Middle-click autoscroll starts in the content area, moves smoothly with
      pointer offset, and stops on click or Esc.
- [ ] Calibration page shows live probability, input level, pitch, ME/NOT ME
      buttons, and named profile save/use.
- [ ] Tray menu: Open, Start/Stop, Bypass, Auto-level, Presence, gain, ME /
      NOT ME, Profiles submenu, and Quit work against the running processor.
- [ ] `service install`, `service status`, `service uninstall` in an elevated
      terminal; audio runs after `sc.exe start MicrophoneUtilities`.
- [ ] `--aec`, `--ml`, `--neural-vad`, and `--loopback-reference` behave as
      expected with real speakers/headphones.

## Publishing

- [ ] Push to `main` (or push tag `v<version>`); the release workflow runs the
      tests, builds the setup stub/MSI/app, packages the setup EXE, MSI, ZIP,
      per-asset `.sha256` files and `SHA256SUMS.txt`, smoke-tests the MSI and
      setup EXE, and publishes `v<version>`. Do not bypass a failing workflow
      step or delete its log-capture/error-reporting steps.
- [ ] Verify the release page lists all seven assets: setup EXE, MSI, portable
      ZIP, their three `.sha256` files, and `SHA256SUMS.txt` (and no
      winget/Scoop manifests or tray/lean zips). Download the assets, recompute
      their SHA-256 hashes, and compare them with `SHA256SUMS.txt` and the
      per-asset `.sha256` files.
- [ ] Download the setup EXE, MSI, and ZIP on a clean Windows VM profile and
      install/open them; verify the setup EXE silent flags and uninstallers.

## Rollback / hotfix

- If a broken asset is found after publish, draft a new patch version rather
  than replacing files under an existing tag. Keep `%APPDATA%` profile/settings
  migrations backward compatible.
