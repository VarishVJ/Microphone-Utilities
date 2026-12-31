# Ideas backlog (not scheduled)

These are brainstormed ideas for future releases. They are **not** part of the TODO board and are not promised for any release. See [TODO.md](../TODO.md) for completed work.

- [ ] **Modern folder picker in the setup EXE:** replace the Windows tree folder dialog with the same Explorer `IFileOpenDialog` folder picker that the MSI uses.
- [ ] **Localized installer UI:** Spanish and German setup wizard and MSI dialogs to match the app languages.
- [ ] **MSI launch-on-finish option:** add a "Launch Microphone Utilities" checkbox to the MSI Exit dialog (with a safe silent default).
- [ ] **Signed installers and updates:** Authenticode-sign the MSI/setup/EXE and verify signatures in the updater; add optional SHA-256 pinning for update checks.
- [ ] **Delta/incremental updates:** download only changed blocks or compressed executables to cut update size, with rollback to the previous version.
- [ ] **Stable/beta update channels:** let users pick a release channel and pin or skip a version.
- [ ] **Per-application audio routing:** remember input/output/settings per calling app or game and switch profiles automatically.
- [ ] **Virtual microphone driver:** optional native virtual audio device so users do not need a third-party cable.
- [ ] **Global push-to-talk / push-to-mute / push-to-bypass hotkeys:** system-wide shortcuts with configurable key combinations.
- [ ] **Scene noise profiles:** named noise-floor and EQ presets for rooms, headsets, and noisy environments.
- [ ] **Opt-in production speech models:** downloadable quantized ONNX/ML speech-isolation and VAD models with local verification and fallback.
- [ ] **Accessibility pass:** screen-reader labels for all controls, high-contrast theme, full keyboard navigation, and reduced-motion mode.
- [ ] **More localizations:** French, Italian, Portuguese (Brazil), Japanese, Korean, and Chinese, plus RTL layout support.
- [ ] **Encrypted profile export/import UI:** passphrase-protected backup files and optional profile sync between devices.
- [ ] **Local quality dashboard:** chart latency, underruns, AEC ERLE, and CPU over time with CSV export; opt-in crash/diagnostic bundle (never uploaded automatically).
- [ ] **UI and installer snapshot tests in Windows CI:** capture and compare rendered GUI screens, MSI wizard pages, and tray menus.
- [ ] **Adaptive latency/power mode:** automatically pick ultra-low latency when plugged in and lower CPU when on battery.
- [ ] **Automation API:** documented local CLI/IPC scripting recipes and a small Rust/Python client library.
- [ ] **Batch profile score report:** run `profile score` over a folder of WAVs and emit one JSON/CSV table for enrollment quality comparisons.
- [ ] **Two-candidate pitch scoring:** keep the top two autocorrelation peaks and score both against the enrolled range with harmonic consistency checks to survive TV tones without subharmonic false positives.
- [ ] **Per-band noise/tone classifier for babble:** detect speech-like babble (modulation spectrum) separately from steady noise so the band mask can duck it more safely.
- [ ] **Live isolation timeline in the native app:** plot score, VAD, and gain over the last 10 seconds using the new IPC telemetry fields.
- [ ] **Dual-microphone array support:** let users select two input devices and use delay/level differences for better separation.
- [ ] **Profile variance refresh:** let `profile refresh` adapt variances slowly from confidently matched live frames while keeping means fixed.
