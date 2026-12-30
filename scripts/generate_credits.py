#!/usr/bin/env python3
"""Generate docs/THIRD_PARTY.md from Cargo.lock / cargo metadata and the
local Cargo registry sources.

Usage (from the repository root, after `cargo fetch` with the lockfile):
    python scripts/generate_credits.py

The generated file lists every crate compiled into the Windows release
(direct, optional, or platform specific) with its version, license, authors,
and repository, followed by the full texts of the licenses in use and the
bundled egui default-font notices. It uses only the Python standard library.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "THIRD_PARTY.md"

# Direct dependencies (Cargo.toml) get a short "used for" note in the table.
DIRECT_USE = {
    "anyhow": "Error handling",
    "clap": "Command-line interface",
    "cpal": "Audio capture and playback",
    "crossbeam-channel": "Worker channels",
    "parking_lot": "Locks and mutexes",
    "realfft": "Real FFT",
    "rustfft": "FFT",
    "serde": "Settings and profile serialization",
    "toml": "TOML parsing and writing",
    "directories": "Per-user config folders",
    "ctrlc": "Ctrl+C handling",
    "hound": "WAV reading and writing",
    "rand": "Random IPC token",
    "crossterm": "Terminal calibration HUD",
    "crc32fast": "Checksums (profiles, icons, setup payload)",
    "tray-icon": "System tray icon and menu",
    "winit": "Native window event loop",
    "image": "Icon PNG decoding",
    "windows-sys": "Windows API bindings",
    "eframe": "Native desktop app (egui/eframe)",
    "winresource": "Windows EXE icon and version resource",
}

# Crates that need a specific attribution note beyond the table row.
EXTRA_NOTES = {
    "eframe": "egui/eframe by Emil Ernerfeldt and contributors. MIT OR Apache-2.0.",
    "egui": "egui by Emil Ernerfeldt and contributors. MIT OR Apache-2.0.",
    "epaint_default_fonts": "Bundles the default egui fonts (Ubuntu Light, Hack, Noto Emoji, emoji-icon-font). Font notices are reproduced below.",
}

WIX_LICENSE_TEXT = """Copyright (c) .NET Foundation and contributors.
This software is released under the Microsoft Reciprocal License (MS-RL) (the "License"); you may not use the software except in compliance with the License.

The text of the Microsoft Reciprocal License (MS-RL) can be found online at:
 http://opensource.org/licenses/ms-rl


Microsoft Reciprocal License (MS-RL)

This license governs use of the accompanying software. If you use the software, you accept this license. If you do not accept the license, do not use the software.

1. Definitions
 The terms "reproduce," "reproduction," "derivative works," and "distribution" have the same meaning here as under U.S. copyright law.
 A "contribution" is the original software, or any additions or changes to the software.
 A "contributor" is any person that distributes its contribution under this license.
 "Licensed patents" are a contributor's patent claims that read directly on its contribution.

2. Grant of Rights
 (A) Copyright Grant- Subject to the terms of this license, including the license conditions and limitations in section 3, each contributor grants you a non-exclusive, worldwide, royalty-free copyright license to reproduce its contribution, prepare derivative works of its contribution, and distribute its contribution or any derivative works that you create.
 (B) Patent Grant- Subject to the terms of this license, including the license conditions and limitations in section 3, each contributor grants you a non-exclusive, worldwide, royalty-free license under its licensed patents to make, have made, use, sell, offer for sale, import, and/or otherwise dispose of its contribution in the software or derivative works of the contribution in the software.

3. Conditions and Limitations
 (A) Reciprocal Grants- For any file you distribute that contains code from the software (in source code or binary format), you must provide recipients the source code to that file along with a copy of this license, which license will govern that file. You may license other files that are entirely your own work and do not contain code from the software under any terms you choose.
 (B) No Trademark License- This license does not grant you rights to use any contributors' name, logo, or trademarks.
 (C) If you bring a patent claim against any contributor over patents that you claim are infringed by the software, your patent license from such contributor to the software ends automatically.
 (D) If you distribute any portion of the software, you must retain all copyright, patent, trademark, and attribution notices that are present in the software.
 (E) If you distribute any portion of the software in source code form, you may do so only under this license by including a complete copy of this license with your distribution. If you distribute any portion of the software in compiled or object code form, you may only do so under a license that complies with this license.
 (F) The software is licensed "as-is." You bear the risk of using it. The contributors give no express warranties, guarantees or conditions. You may have additional consumer rights under your local laws which this license cannot change. To the extent permitted under your local laws, the contributors exclude the implied warranties of merchantability, fitness for a particular purpose and non-infringement."""

LEGACY_LICENSE_URLS = {
    "Apache-2.0 WITH LLVM-exception": "https://spdx.org/licenses/LLVM-exception.html",
    "LGPL-2.1-or-later": "https://spdx.org/licenses/LGPL-2.1-or-later.html",
}


def run_metadata() -> dict:
    out = subprocess.check_output(
        [
            "cargo",
            "metadata",
            "--locked",
            "--offline",
            "--all-features",
            "--format-version",
            "1",
        ],
        cwd=ROOT,
    )
    return json.loads(out)


def find_license_texts(rows: list[dict]) -> dict[str, tuple[str, str]]:
    """Return {label: (source, text)} for the standard license texts."""
    texts: dict[str, tuple[str, str]] = {}

    def remember(label: str, path: Path, crate: str) -> None:
        try:
            text = path.read_text(encoding="utf-8", errors="replace").strip()
        except OSError:
            return
        if len(text) < 200:
            return
        low_text = text.lower()
        if label in texts:
            # Prefer a complete MIT text that includes a copyright line.
            if label != "MIT" or "copyright" in texts[label][1].lower() or "copyright" not in low_text:
                return
        texts[label] = (f"{crate} ({path.name})", text)

    for row in rows:
        src = Path(row["dir"])
        crate = f"{row['name']} {row['version']}"
        files = []
        for pattern in ("LICENSE*", "COPYING*", "NOTICE*", "UNLICENSE*"):
            files.extend(sorted(src.glob(pattern)))
        for path in files:
            if not path.is_file():
                continue
            try:
                text = path.read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            flat = re.sub(r"\s+", " ", text)
            low = text.lower()
            if "apache license" in low and "version 2.0, january 2004" in low:
                remember("Apache-2.0", path, crate)
            elif "mozilla public license version 2.0" in low:
                remember("MPL-2.0", path, crate)
            elif "boost software license - version 1.0" in low:
                remember("BSL-1.0", path, crate)
            elif "unicode license v3" in low:
                remember("Unicode-3.0", path, crate)
            elif "this is free and unencumbered software released into the public domain" in low:
                remember("Unlicense", path, crate)
            elif "Permission to use, copy, modify, and/or distribute this software for any" in flat and "THE SOFTWARE IS PROVIDED" in flat:
                if "provided that the above copyright notice" in flat:
                    remember("ISC", path, crate)
                else:
                    remember("0BSD", path, crate)
            elif "Redistribution and use in source and binary forms" in flat:
                if "Neither the name" in flat:
                    remember("BSD-3-Clause", path, crate)
                else:
                    remember("BSD-2-Clause", path, crate)
            elif "'as-is', without any express or implied warranty" in low and "altered source versions" in low:
                remember("Zlib", path, crate)
            elif "Permission is hereby granted, free of charge" in flat and "Apache License" not in flat:
                # Hack's notice combines MIT with the Bitstream Vera license.
                remember("MIT", path, crate)

    # epaint_default_fonts ships the font notices in fonts/, not LICENSE*.
    font_crate = next((r for r in rows if r["name"] == "epaint_default_fonts"), None)
    if font_crate:
        fonts = Path(font_crate["dir"]) / "fonts"
        for name, label in (
            ("OFL.txt", "SIL Open Font License 1.1"),
            ("UFL.txt", "Ubuntu Font Licence 1.0"),
            ("Hack-Regular.txt", "Hack / Bitstream Vera notice"),
            ("emoji-icon-font-mit-license.txt", "emoji-icon-font MIT notice"),
        ):
            path = fonts / name
            if path.is_file():
                remember(
                    label,
                    path,
                    f"epaint_default_fonts {font_crate['version']}",
                )
    return texts


def copyright_holders(src: Path) -> list[str]:
    """Extract short Copyright lines from a crate's license/notice files."""
    holders: list[str] = []
    seen: set[str] = set()
    for pattern in ("LICENSE*", "COPYING*", "NOTICE*", "UNLICENSE*"):
        for path in sorted(src.glob(pattern)):
            if not path.is_file():
                continue
            try:
                text = path.read_text(encoding="utf-8", errors="replace")
            except OSError:
                continue
            for raw in text.splitlines():
                line = re.sub(r"\s+", " ", raw).strip()
                if not re.match(r"(?i)^(?:portions\s+)?copyright\s*(?:\(c\)\s*|©\s*)?(\d{4}|[A-Za-z])", line):
                    continue
                low_line = line.lower()
                if len(line) > 120 or any(
                    bad in low_line
                    for bad in (
                        "copyright notice",
                        "license to",
                        "applicable law",
                        "copyright owner",
                        "copyright holder",
                        "copyright and related",
                    )
                ):
                    continue
                line = line.rstrip(" .;,")
                if line.lower() not in seen:
                    seen.add(line.lower())
                    holders.append(line)
    return holders[:4]


def format_authors(authors: list[str]) -> str:
    if not authors:
        return "Not stated in crate metadata or license files"
    cleaned = [a.replace("|", "\\|").strip() for a in authors if a.strip()]
    if not cleaned:
        return "Not stated in crate metadata or license files"
    return "; ".join(cleaned)


def main() -> int:
    meta = run_metadata()
    rows = []
    for pkg in meta["packages"]:
        if not pkg.get("source"):
            continue
        manifest = Path(pkg["manifest_path"])
        authors = pkg.get("authors") or []
        if not authors:
            authors = copyright_holders(manifest.parent)
        rows.append(
            {
                "name": pkg["name"],
                "version": pkg["version"],
                "license": pkg.get("license") or "see repository",
                "authors": authors,
                "repository": pkg.get("repository")
                or pkg.get("homepage")
                or "",
                "dir": str(manifest.parent),
            }
        )
    rows.sort(key=lambda r: (r["name"].lower(), r["version"]))

    texts = find_license_texts(rows)

    lines: list[str] = []
    lines.append("# Third-party credits and licenses")
    lines.append("")
    lines.append(
        "This file lists the third-party software used by Microphone Utilities. "
        "It is generated by `scripts/generate_credits.py`; see the "
        "[Credits](../README.md#credits) section of the README for the main "
        "projects, tools, and how to credit them."
    )
    lines.append("")
    lines.append(
        f"The list below has **{len(rows)} Rust crates** from `Cargo.lock` "
        "(direct, optional, and Windows-only dependencies). Each crate is used "
        "under the license shown. When a crate offers a choice of licenses "
        "(for example `MIT OR Apache-2.0`), Microphone Utilities uses it under "
        "the MIT license where that option exists. Copyright in each crate "
        "remains with its authors."
    )
    lines.append("")
    lines.append("## Rust crates")
    lines.append("")
    lines.append("| Crate | Version | License | Authors / copyright holders | Repository | Used for |")
    lines.append("| --- | --- | --- | --- | --- | --- |")
    for r in rows:
        repo = r["repository"]
        repo_cell = f"[{repo}]({repo})" if repo.startswith("http") else (repo or "-")
        used = DIRECT_USE.get(r["name"], "")
        note = EXTRA_NOTES.get(r["name"], "")
        used_cell = "; ".join(x for x in (used, note) if x) or "-"
        lic = r["license"].replace("|", "\\|")
        lines.append(
            f"| `{r['name']}` | {r['version']} | {lic} | {format_authors(r['authors'])} | {repo_cell} | {used_cell} |"
        )
    lines.append("")
    lines.append("## License texts")
    lines.append("")
    lines.append(
        "The full text of each license in use is reproduced below. For "
        "licenses that are not included here (for example the LLVM exception "
        "or LGPL-2.1-or-later, which Microphone Utilities does not choose when "
        "another option is offered), see the SPDX license list."
    )
    lines.append("")
    order = [
        "MIT",
        "Apache-2.0",
        "BSD-3-Clause",
        "BSD-2-Clause",
        "ISC",
        "0BSD",
        "Unlicense",
        "Zlib",
        "BSL-1.0",
        "MPL-2.0",
        "Unicode-3.0",
        "SIL Open Font License 1.1",
        "Ubuntu Font Licence 1.0",
        "Hack / Bitstream Vera notice",
        "emoji-icon-font MIT notice",
    ]
    for label in order:
        if label not in texts:
            print(f"warning: no license text found for {label}", file=sys.stderr)
            continue
        source, text = texts[label]
        lines.append(f"### {label}")
        lines.append("")
        if label == "MIT":
            lines.append(
                "Standard MIT License text. The copyright holders for each crate "
                "are listed in the table above."
            )
            lines.append("")
            lines.append("```text")
            lines.append("MIT License")
            lines.append("")
            lines.append("Copyright (c) <year> <copyright holders>")
            lines.append("")
            lines.append(text.replace("```", chr(39) * 3))
        else:
            lines.append(f"Source notice: {source}.")
            lines.append("")
            lines.append("```text")
            lines.append(text.replace("```", chr(39) * 3))
        lines.append("```")
        lines.append("")
    for label, url in LEGACY_LICENSE_URLS.items():
        lines.append(f"- {label}: {url}")
    lines.append("")
    lines.append("## WiX Toolset (installer build tool)")
    lines.append("")
    lines.append(
        "The MSI installer is built with WiX Toolset v7 (`WixToolset.Sdk` 7.0.1 and "
        "`WixToolset.UI.wixext` 7.0.1), Copyright (c) .NET Foundation and contributors, "
        "released under the Microsoft Reciprocal License (MS-RL). WiX is a trademark "
        "of the WiX Toolset project; Microphone Utilities is not endorsed by or "
        "affiliated with the WiX Toolset project or the .NET Foundation. Binary "
        "release use is subject to the WiX Open Source Maintenance Fee EULA: "
        "<https://github.com/wixtoolset/wix/blob/main/OSMFEULA.txt>."
    )
    lines.append("")
    lines.append(
        "Source notice: WiX Toolset `LICENSE.TXT` "
        "(<https://github.com/wixtoolset/wix/blob/main/LICENSE.TXT>)."
    )
    lines.append("")
    lines.append("```text")
    lines.append(WIX_LICENSE_TEXT.replace("```", chr(39) * 3))
    lines.append("```")
    lines.append("")

    OUT.write_text("\n".join(lines), encoding="utf-8")
    print(f"wrote {OUT.relative_to(ROOT)} ({len(rows)} crates, {len(texts)} license texts)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
