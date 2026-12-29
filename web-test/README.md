# Test-only web preview

This folder is a browser prototype of the v0.9.3 native GUI design. It is for visual and interaction testing only. It is not part of the shipped app and is not included in any release asset.

Serve it locally:

```powershell
python -m http.server 3000
```

Open `http://localhost:3000/`. Optional query parameters: `?tab=settings&theme=dark&running=1&startup=tray`.
