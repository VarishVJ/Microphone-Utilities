# Test-only web preview (v1.2.3 demo version; v1.2.0 design baseline)

This folder is a browser prototype of the native GUI design. It is for visual and interaction testing only. It is not part of the shipped app and is not included in any release asset. The preview shows the v1.2.0 design with demo data, labeled with the current release version: the update demo advances from v1.2.3 to v1.2.4. It does not include the v1.2.2 or v1.2.3 native GUI additions, CLI commands, or the v1.2.3 scoring/update behavior; those are covered by the Rust app and tests. The current application release is v1.2.3.

The preview is intentionally still: it has no CSS animations, no transitions, and no remote font loads. All tabs and visible controls work with local mock data. The title bar shows **v1.2.3**. Settings includes the System / Light / Dark / Monochrome / Custom themes, accent presets, custom color fields, the **App icon color** card (App accent, Windows accent, Black and white, or custom), and a **Pick from screen** button that uses the browser EyeDropper API when available. The title bar icon is an inline SVG tinted live by the icon color.

## Pages

| Page | What it previews |
| --- | --- |
| **Home** | Start/Stop the processor, live telemetry (voice probability, **profile score**, **VAD**, **isolation gain**, input level, output gain, latency, buffer), live toggles (`me` / `not-me`), device pickers, voice gain, isolation and presence sliders, enrollment with progress, schema **v3** voice profile line. |
| **Calibration** | Live meters, pitch range 88–135 Hz, ME / NOT ME labeling, and named profile save/use. |
| **Isolation Lab** | New in v1.2.0: an interactive simulation of the new isolation engine (see below). |
| **Features** | All 14 modules: install/uninstall, per-feature AI switches (neural isolation, neural VAD, echo cancellation, loopback reference), and uninstall side effects that turn related settings off. |
| **Updates** | The full update flow: **Check for updates** -> staged -> **Install update now** -> **Installing update...** -> done (demo version v1.2.4; the current app release is v1.2.3), auto-check switch, and the four install timings. |
| **Recommendations** | Unused-module suggestions, threshold in days, never-recommend list, and the master off switch. |
| **Diagnostics** | New in v1.2.0: mock of the `doctor` command with PASS/WARN/FAIL checks for version, settings file, profile (schema v3, checksum, pitch range), feature state, neural models, audio devices, install marker, debug capture, update status, and a failed listening-test stream. **Run checks** shows a running state and then the summary counts. |
| **Settings** | Themes, accent colors + Windows accent, App icon color card, language (English / Español / Deutsch), window and tray switch, Start with Windows cards, About with v1.2.3 and Ctrl+1..8 shortcuts. |

The sidebar **Test microphone** button shows a running listening-test banner with a **Simulate stream error** control that demonstrates the red error banner. Keyboard shortcuts work in the preview: **Ctrl+1..8** switch pages (1 Home, 2 Calibration, 3 Features, 4 Updates, 5 Recommendations, 6 Settings, 7 Isolation Lab, 8 Diagnostics) and **F5** refreshes.

## Isolation Lab (browser simulation)

The Isolation Lab visualizes why isolation now works in v1.2.0. It is an **honest browser simulation — not the Rust DSP output**: `isolation-sim.js` synthesizes band-power frames for voice A (enrolled voice: f0 110 Hz, formants 700 / 1220 / 2600 Hz), voice B (other person: f0 185 Hz, formants 500 / 1800 / 2900 Hz), room noise, and TV noise (babble + 220 Hz tone + 60 Hz hum), then runs a JavaScript port of the new scoring and gate path:

1. 64 log-spaced features relative to the loudest band of the frame (40 dB floor), normalized over the loudest 25 dB; quiet bands become -1.5.
2. Enrollment stores the per-band mean, per-band variance, and pitch statistics.
3. Score = calibrated sigmoid over the distance to the enrolled mean (about 1.5 sigma at the midpoint; variance sigma clamped 0.30–1.25), multiplied by the pitch factor (in range 1.0, out of range 0.06 + 0.94·exp(-dist/22), unknown 0.8).
4. VAD from the dB SNR over a minimum-statistics noise floor (quietest frame in the window × 1.15) plus a tonal/pitched boost.
5. Soft gate: smoothstep(0.15, 0.42) on the voiced probability, a frame noise gate, and a 24-band noise-floor factor, smoothed with attack 0.5 / release 0.12. Untrained profiles pass audio through.

Click **Enroll synthetic voice** (profile A or B), then choose a scenario: Own voice, Other voice, Room noise, TV noise, Own voice + room noise, Own voice + TV noise. The page shows the target gain, mean profile score, VAD, noise floor, spectral match, pitch factor, live meters, a 64-band feature graph, a score-history sparkline, and a six-scenario comparison table. Typical simulated results (profile A): own voice about 0 dB, other voice about -17 dB, room noise about -26 dB, TV noise about -5 dB with profile A but about -23 dB with profile B (TV babble pitch sits in voice A's range). The real Rust numbers on the synthetic fixtures are in `docs/AUDIO_QUALITY.md` (`microphone-utilities bench --dir fixtures`).

## Self-test harness

`tests.html` hosts the real preview in the same page and runs `selftest.js` against it. It contains **297 tests / 445 assertions** across 15 groups: helpers and color math, version and catalog, navigation and shortcuts, Home and controls, calibration and profiles, Features, Updates, Recommendations, Settings/themes/accent/icon/language, listening test and banners, the Isolation Lab simulation (own voice vs other voice vs noise, pitch gate, variance, determinism, TV leakage), Isolation Lab UI, Diagnostics, query parameters, and state management.

- Click **Run self-tests** (or **Copy report** to copy a PASS/FAIL list).
- Open `tests.html?autorun=1` to run automatically and render a plain list of every test.
- Tests reset the preview state before each case, click the real buttons in the preview window above the panel, and call the exported helpers on `window.MUPreview` / `window.MUSim`.

## Serve locally

```powershell
python -m http.server 3000
```

Open `http://localhost:3000/` for the preview and `http://localhost:3000/tests.html?autorun=1` for the self-tests.

## Query parameters

| Parameter | Values | Effect |
| --- | --- | --- |
| `tab` | `home`, `calibration`, `features`, `updates`, `recommendations`, `settings`, `isolation`, `diagnostics` | Opening page |
| `theme` | `system`, `light`, `dark`, `monochrome`, `custom` | Theme preference |
| `accent` | `windows` or hex (`%230d9488`) | Accent color |
| `icon` | `app`, `windows`, `monochrome`, or hex (`%23ff0000`) | App icon color |
| `lang` | `en`, `es`, `de` | Navigation language |
| `bg`, `card` | hex colors (`%23101118`) | Custom theme background and card colors |
| `running` | `1` | Start with the processor running (live telemetry) |
| `startup` | `off`, `core`, `tray` | Start with Windows selection |
| `testerror` | `1` | Show the listening-test error banner |
| `update` | `ready` | Start with a staged demo update (v1.2.4) and **Install update now** visible |
| `lab` | `own`, `other`, `room`, `tv`, `own-room`, `own-tv` | Isolation Lab scenario |
| `profile` | `A`, `B` | Isolation Lab synthetic voice profile |
| `enroll` | `1` | Start the Isolation Lab with its profile already enrolled |

On `tests.html`, add `autorun=1` to run the self-tests on load.

Files: `index.html`, `tests.html`, `styles.css`, `app.js` (preview state, views, controls), `views-extra.js` (Isolation Lab and Diagnostics views), `isolation-sim.js` (pure simulation), `exports.js` (`window.MUPreview`), `selftest.js` (297 tests), `README.md`.
