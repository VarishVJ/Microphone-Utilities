# Test-only web preview

This folder is a browser prototype of the v0.9.5 native GUI design. It is for visual and interaction testing only. It is not part of the shipped app and is not included in any release asset.

The preview is intentionally still: it has no CSS animations, no transitions, and no remote font loads. All tabs and visible controls work with local mock data. Settings includes the System / Light / Dark / Monochrome / Custom themes, accent presets, custom color fields, and a **Pick from screen** button that uses the browser EyeDropper API when available.

Serve it locally:

```powershell
python -m http.server 3000
```

Open `http://localhost:3000/`. Optional query parameters: `?tab=settings&theme=dark&accent=%230d9488&running=1&startup=tray`. Theme values: `system`, `light`, `dark`, `monochrome`, `custom`.
