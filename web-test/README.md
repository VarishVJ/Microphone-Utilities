# Test-only web preview

This folder is a browser prototype of the native GUI design. It is for visual and interaction testing only. It is not part of the shipped app and is not included in any release asset.

The preview is intentionally still: it has no CSS animations, no transitions, and no remote font loads. All tabs and visible controls work with local mock data. Settings includes the System / Light / Dark / Monochrome / Custom themes, accent presets, custom color fields, the **App icon color** card (App accent, Windows accent, Black and white, or custom), and a **Pick from screen** button that uses the browser EyeDropper API when available. The title bar icon is an inline SVG tinted live by the icon color.

The **Updates** tab previews the full update flow: **Check for updates** -> staged -> **Install update now** -> **Installing update...** -> done, with the same timing descriptions as the app. The sidebar **Test microphone** button shows a running listening-test banner with a **Simulate stream error** control that demonstrates the red error banner. Keyboard shortcuts work in the preview: Ctrl+1..6 switch pages and F5 refreshes.

Serve it locally:

```powershell
python -m http.server 3000
```

Open `http://localhost:3000/`. Optional query parameters: `?tab=settings&theme=dark&accent=%230d9488&running=1&startup=tray`. Theme values: `system`, `light`, `dark`, `monochrome`, `custom`. Other preview parameters: `icon=app|windows|monochrome|%23rrggbb` (app icon color), `testerror=1` (show the listening-test error banner), `update=ready` (start with a staged update and **Install update now** visible), `lang=en|es|de`, `bg=%23rrggbb`, and `card=%23rrggbb` for the custom theme.
