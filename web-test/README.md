# Test-only web preview

This folder is a browser prototype of the v0.9.4 native GUI design. It is for visual and interaction testing only. It is not part of the shipped app and is not included in any release asset.

The preview is intentionally still: it has no CSS animations, no transitions, and no remote font loads. All tabs and visible controls work with local mock data.

Serve it locally:

```powershell
python -m http.server 3000
```

Open `http://localhost:3000/`. Optional query parameters: `?tab=settings&theme=dark&running=1&startup=tray`.
