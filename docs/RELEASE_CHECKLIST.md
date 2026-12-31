# Release checklist

Use this checklist before tagging or publishing a release. The v1.2.0 release
workflow (`.github/workflows/release.yml`) automates the Windows build, tests,
packaging, smoke tests, and publish steps; this list covers the checks that need
human review.

## Before the release

- [ ] `Cargo.toml` version matches the intended tag (`v<version>`) and
      `Cargo.lock` has the same root package version.
- [ ] `installer/MicrophoneUtilities.wixproj` default `<Version>` matches.
- [ ] `RELEASE_NOTES.md` describes the user-visible changes, assets, install
      steps, and known limitations for this version.
- [ ] `python scripts/generate_credits.py` was run after any dependency change,
      and `docs/THIRD_PARTY.md` and the README Credits section are current.
- [ ] `TODO.md` reflects completed and open items honestly.
- [ ] `docs/KNOWN_LIMITATIONS.md` and `docs/AUDIO_QUALITY.md` match what was
      actually verified in this cycle.
- [ ] `cargo test --locked` passes (default features).
- [ ] `cargo test --locked --features tray` passes on Windows CI.
- [ ] `cargo check --locked --target x86_64-pc-windows-gnu --features tray --bins --tests`
      passes locally (compile check when a Linux host is used).
- [ ] `microphone-utilities bench --dir fixtures --json` runs and the numbers in
      `docs/AUDIO_QUALITY.md` are refreshed if the DSP changed.
- [ ] `microphone-utilities doctor` reports 0 failed checks on a working setup,
      and `microphone-utilities settings --check` exits 0.
- [ ] `microphone-utilities profile score <wav>` gives a sensible verdict for own
      voice, another voice, and background noise.
- [ ] `node --check web-test/*.js` passes and `web-test/tests.html?autorun=1`
      reports 0 failures in a browser.
- [ ] A v1.1.2 profile file migrates to schema v3 on load (and `profile migrate`
      rewrites it canonically).
- [ ] No untracked build artifacts, logs, or `.manual-check/` content are
      committed; `fixtures/`, `assets/models/`, and `web-test/` are current.

## On a physical Windows desktop (when available)

- [ ] MSI installs per-user without elevation, creates Start Menu shortcut,
      shows the app icon in Installed apps, keeps the Desktop shortcut choice
      on upgrade, and uninstalls cleanly while keeping `%APPDATA%` data.
- [ ] Setup EXE wizard (logo, inline validation, upgrade note, hover colors),
      Setup complete window, and its Launch Microphone Utilities now checkbox
      look right at 100% and 150% DPI.
- [ ] Setup EXE installs, uninstalls, and cleans up startup entries, and
      installs `README.md`, `LICENSE`, and `THIRD_PARTY.md`.
- [ ] Native window: themes, Windows accent swatch, custom colors, eyedropper,
      caption buttons, and Settings cards look correct at 100% and 150% DPI.
- [ ] Middle-click autoscroll starts in the content area, scrolls with pointer
      offset, and stops on click or Esc.
- [ ] Calibration page shows live probability, input level, pitch, ME/NOT ME
      buttons, and named profile save/use.
- [ ] Tray menu: Open, Start/Stop, Bypass, Auto-level, Presence, gain, ME /
      NOT ME, Profiles submenu, and Quit work against the running processor.
- [ ] `service install`, `service status`, `service uninstall` in an elevated
      terminal; audio runs after `sc.exe start MicrophoneUtilities`.
- [ ] `--aec`, `--ml`, `--neural-vad`, and `--loopback-reference` behave as
      expected with real speakers/headphones.

## Publishing

- [ ] Push to `main` (or push tag `v<version>`); the release workflow runs and
      publishes `v<version>` with MSI, setup EXE, tray/lean zips, checksum
      files, and generated winget/Scoop manifests.
- [ ] Verify the release page lists all assets and spot-check one SHA-256 hash.
- [ ] Download the MSI/setup EXE on a clean Windows VM profile and install.

## Rollback / hotfix

- If a broken asset is found after publish, draft a new patch version rather
  than replacing files under an existing tag. Keep `%APPDATA%` profile/settings
  migrations backward compatible.
