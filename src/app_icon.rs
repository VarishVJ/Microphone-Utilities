//! Dynamic app icon colors.
//!
//! The icon artwork is a 64x64 RGBA tile (purple gradient with a white
//! microphone). The tile color can follow the app accent, the Windows accent,
//! a fixed black-and-white style, or a custom hex color while the white
//! microphone stays unchanged. The same tinted artwork feeds the in-app logo,
//! the window/taskbar icon, the system tray icon, and the shortcut `.ico`.

use crate::config::{self, Config};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// Raw 64x64 RGBA icon artwork (indigo tile + white microphone).
pub const ICON_RGBA_64: &[u8] = include_bytes!("../assets/icon_64.rgba");
pub const ICON_SIZE: usize = 64;
/// Fixed monochrome icon color (black tile, white microphone).
pub const MONOCHROME_HEX: &str = "#111111";
pub const ICON_FILE_NAME: &str = "microphone-utilities.ico";

/// Resolve the icon color setting to a concrete lower-case `#rrggbb`.
pub fn resolve_icon_hex(cfg: &Config) -> String {
    match cfg.icon_accent.trim().to_ascii_lowercase().as_str() {
        "app" | "" => config::resolve_accent(&cfg.accent),
        "windows" => config::windows_accent_hex(),
        "monochrome" => MONOCHROME_HEX.to_string(),
        other => config::normalize_hex_color(other)
            .unwrap_or_else(|| config::resolve_accent(&cfg.accent)),
    }
}

pub fn parse_hex(hex: &str) -> Option<(u8, u8, u8)> {
    let hex = config::normalize_hex_color(hex)?;
    let r = u8::from_str_radix(&hex[1..3], 16).ok()?;
    let g = u8::from_str_radix(&hex[3..5], 16).ok()?;
    let b = u8::from_str_radix(&hex[5..7], 16).ok()?;
    Some((r, g, b))
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let r = r as f32 / 255.0;
    let g = g as f32 / 255.0;
    let b = b as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let delta = max - min;
    if delta <= f32::EPSILON {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };
    let h = if max == r {
        ((g - b) / delta) % 6.0
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    let h = (h * 60.0 + 360.0) % 360.0;
    (h, s, l)
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = ((h % 360.0) + 360.0) % 360.0 / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let to_u8 = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    (to_u8(r1), to_u8(g1), to_u8(b1))
}

/// How strongly a pixel belongs to the colored tile (0 = white/neutral,
/// 1 = fully colored artwork). The artwork's tile is blue-dominated, while the
/// microphone is near-white.
fn tile_weight(px: &[u8]) -> f32 {
    let b = px[2] as f32 / 255.0;
    let r = px[0] as f32 / 255.0;
    // Near-white microphone pixels have b-r <= 0.094; the purple tile
    // (including its light gradient) has b-r >= 0.19.
    let blue_dom = (b - r - 0.095) / 0.09;
    blue_dom.clamp(0.0, 1.0)
}

fn recolor_pixel(px: &mut [u8], ah: f32, asat: f32, al: f32, mono: bool) {
    if px[3] == 0 {
        return;
    }
    let weight = tile_weight(px);
    if weight <= 0.0 {
        return;
    }
    let (_, _s, l) = rgb_to_hsl(px[0], px[1], px[2]);
    if mono {
        // Black-and-white icon: fully neutral gray. The colored tile becomes
        // a dark gray gradient, the microphone stays light, and antialiased
        // edges keep their luminance without any color tint.
        let lum = if weight >= 0.5 {
            (0.06 + (l - 0.55) * 0.35).clamp(0.02, 0.55)
        } else {
            l
        };
        let g = (lum.clamp(0.0, 1.0) * 255.0).round() as u8;
        px[0] = g;
        px[1] = g;
        px[2] = g;
        return;
    }
    let (new_s, new_l) = (
        (asat * 0.9).clamp(0.0, 0.9),
        (al + (l - 0.55) * 0.55).clamp(0.05, 0.92),
    );
    let (r, g, b) = hsl_to_rgb(ah, new_s, new_l);
    let mix = |orig: u8, new: u8| -> u8 {
        (orig as f32 + (new as f32 - orig as f32) * weight).round() as u8
    };
    px[0] = mix(px[0], r);
    px[1] = mix(px[1], g);
    px[2] = mix(px[2], b);
}

/// Recolor the 64x64 icon artwork with `hex` (tile only; the mic stays white).
pub fn tint_icon_rgba(rgba: &[u8], hex: &str) -> Vec<u8> {
    let (ar, ag, ab) = parse_hex(hex).unwrap_or((79, 70, 229));
    let (ah, asat_raw, al) = rgb_to_hsl(ar, ag, ab);
    let mono = asat_raw < 0.05;
    let asat = asat_raw;
    let mut out = rgba.to_vec();
    for px in out.chunks_exact_mut(4) {
        recolor_pixel(px, ah, asat, al, mono);
    }
    out
}

/// Tinted 64x64 icon RGBA at full size.
pub fn icon_64(hex: &str) -> Vec<u8> {
    tint_icon_rgba(ICON_RGBA_64, hex)
}

/// Box-downsample an RGBA square image by an integer factor, averaging in
/// premultiplied alpha so transparent corners do not darken the edges.
pub fn downscale_rgba(rgba: &[u8], size: usize, factor: usize) -> Vec<u8> {
    let out_size = size / factor;
    let mut out = vec![0u8; out_size * out_size * 4];
    for y in 0..out_size {
        for x in 0..out_size {
            let mut a_sum = 0u32;
            let mut r_sum = 0u32;
            let mut g_sum = 0u32;
            let mut b_sum = 0u32;
            let mut count = 0u32;
            for dy in 0..factor {
                for dx in 0..factor {
                    let i = ((y * factor + dy) * size + (x * factor + dx)) * 4;
                    let a = rgba[i + 3] as u32;
                    a_sum += a;
                    if a > 0 {
                        r_sum += rgba[i] as u32 * a;
                        g_sum += rgba[i + 1] as u32 * a;
                        b_sum += rgba[i + 2] as u32 * a;
                        count += a;
                    }
                }
            }
            let o = (y * out_size + x) * 4;
            let a_out = (a_sum as f32 / (factor * factor) as f32).round() as u8;
            out[o + 3] = a_out;
            if count > 0 {
                out[o] = (r_sum as f32 / count as f32).round() as u8;
                out[o + 1] = (g_sum as f32 / count as f32).round() as u8;
                out[o + 2] = (b_sum as f32 / count as f32).round() as u8;
            }
        }
    }
    out
}

/// Tinted 32x32 icon RGBA (tray icon).
pub fn icon_32(hex: &str) -> Vec<u8> {
    let full = icon_64(hex);
    downscale_rgba(&full, ICON_SIZE, 2)
}

/// Build a multi-size `.ico` file (16, 32, 64 px) from the tinted artwork.
pub fn ico_bytes(hex: &str) -> Vec<u8> {
    let full = icon_64(hex);
    let sizes = [
        (16usize, downscale_rgba(&full, ICON_SIZE, 4)),
        (32usize, downscale_rgba(&full, ICON_SIZE, 2)),
        (64usize, full),
    ];
    let mut entries: Vec<(u8, Vec<u8>)> = Vec::new();
    for (size, rgba) in sizes {
        entries.push((size as u8, dib_entry(size, &rgba)));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&0u16.to_le_bytes()); // reserved
    out.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * entries.len();
    for (w, data) in &entries {
        out.push(*w); // width
        out.push(*w); // height
        out.push(0); // palette colors
        out.push(0); // reserved
        out.extend_from_slice(&1u16.to_le_bytes()); // planes
        out.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += data.len();
    }
    for (_, data) in &entries {
        out.extend_from_slice(data);
    }
    out
}

/// One ICO entry with a 32-bit BGRA bottom-up DIB and an all-zero AND mask.
pub fn dib_entry(size: usize, rgba: &[u8]) -> Vec<u8> {
    let mask_row = ((size + 31) / 32) * 4;
    let mask_len = mask_row * size;
    let pixel_len = size * size * 4;
    let mut out = Vec::with_capacity(40 + pixel_len + mask_len);
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&((size as i32) * 2).to_le_bytes()); // biHeight (XOR + AND)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&((pixel_len + mask_len) as u32).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]); // resolution + colors
    for y in (0..size).rev() {
        for x in 0..size {
            let i = (y * size + x) * 4;
            out.push(rgba[i + 2]);
            out.push(rgba[i + 1]);
            out.push(rgba[i]);
            out.push(rgba[i + 3]);
        }
    }
    out.resize(out.len() + mask_len, 0);
    out
}

/// Where the generated icon file is stored (beside the profile).
pub fn icon_file_path(profile_path: &Path) -> PathBuf {
    profile_path
        .parent()
        .map(|p| p.join("icon"))
        .unwrap_or_else(|| PathBuf::from("icon"))
        .join(ICON_FILE_NAME)
}

/// Write the `.ico` for `hex` and refresh existing Microphone Utilities
/// shortcuts so Explorer shows the new icon color. Returns the icon path.
pub fn apply_icon(profile_path: &Path, hex: &str) -> Result<PathBuf> {
    let path = icon_file_path(profile_path);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create icon directory {}", parent.display()))?;
    }
    let bytes = ico_bytes(hex);
    let up_to_date = std::fs::read(&path)
        .map(|current| current == bytes)
        .unwrap_or(false);
    if !up_to_date {
        config::write_atomic_bytes(&path, &bytes)
            .with_context(|| format!("failed to write {}", path.display()))?;
    }
    // Always refresh shortcuts: an MSI upgrade or repair may have recreated
    // them with the embedded EXE icon even when the .ico file is unchanged.
    let exe = std::env::current_exe().ok();
    if let Some(exe) = exe.as_deref() {
        refresh_shortcut_icons(exe, &path);
    }
    Ok(path)
}

/// Update the Start Menu and Desktop shortcuts that point at this executable
/// so their icon follows the chosen icon color. Runs hidden and best-effort.
#[cfg_attr(not(windows), allow(dead_code, unused_variables))]
pub fn refresh_shortcut_icons(exe: &Path, icon: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = shortcut_icon_script(exe, icon);
        let mut cmd = Command::new("powershell");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-Command",
            &script,
        ]);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.spawn();
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// PowerShell snippet that rewrites `IconLocation` on matching shortcuts.
#[cfg_attr(not(windows), allow(dead_code))]
fn shortcut_icon_script(exe: &Path, icon: &Path) -> String {
    let exe = ps_quote(&exe.to_string_lossy());
    let icon = ps_quote(&icon.to_string_lossy());
    format!(
        "$ErrorActionPreference='SilentlyContinue'; \
         $exe={exe}; $icon={icon}; \
         $dirs=@([Environment]::GetFolderPath('Programs'), [Environment]::GetFolderPath('Desktop')); \
         $dirs += (Join-Path ([Environment]::GetFolderPath('Programs')) 'Microphone Utilities'); \
         $shell=New-Object -ComObject WScript.Shell; \
         foreach ($d in $dirs) {{ if (-not (Test-Path -LiteralPath $d)) {{ continue }}; \
           Get-ChildItem -LiteralPath $d -Filter '*.lnk' -File | ForEach-Object {{ \
             $s=$shell.CreateShortcut($_.FullName); \
             if ($s.TargetPath -and ($s.TargetPath -ieq $exe)) {{ $s.IconLocation=\"$icon,0\"; $s.Save() }} \
           }} \
         }}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_artwork_is_64x64() {
        assert_eq!(ICON_RGBA_64.len(), ICON_SIZE * ICON_SIZE * 4);
    }

    #[test]
    fn tint_keeps_white_mic_and_alpha() {
        let tinted = icon_64("#00a859");
        assert_eq!(tinted.len(), ICON_RGBA_64.len());
        let mut recolored = 0usize;
        for (old, new) in ICON_RGBA_64
            .chunks_exact(4)
            .zip(tinted.chunks_exact(4))
        {
            assert_eq!(old[3], new[3], "alpha must not change");
            if old[3] == 0 {
                continue;
            }
            let old_is_mic = old[0] > 220 && old[1] > 220 && old[2] > 240;
            let new_is_mic = new[0] > 220 && new[1] > 220 && new[2] > 240;
            if old_is_mic {
                assert!(new_is_mic, "white microphone pixels must stay white");
            }
            if old != new {
                recolored += 1;
            }
        }
        assert!(recolored > 1000, "tile pixels should change color");
    }

    #[test]
    fn monochrome_icon_is_grayscale() {
        let mono = icon_64(MONOCHROME_HEX);
        let mut changed = 0usize;
        for (old, px) in ICON_RGBA_64
            .chunks_exact(4)
            .zip(mono.chunks_exact(4))
        {
            assert_eq!(old[3], px[3]);
            if old == px {
                continue;
            }
            changed += 1;
            assert!(
                px[0] == px[1] && px[1] == px[2],
                "pixel {:?} should be neutral gray",
                px
            );
        }
        assert!(changed > 1000, "the colored tile should be recolored");
    }

    #[test]
    fn resolve_icon_hex_follows_settings() {
        let mut cfg = Config::default();
        cfg.accent = "#123456".to_string();
        cfg.icon_accent = "app".to_string();
        assert_eq!(resolve_icon_hex(&cfg), "#123456");
        cfg.icon_accent = "monochrome".to_string();
        assert_eq!(resolve_icon_hex(&cfg), MONOCHROME_HEX);
        cfg.icon_accent = "#abcdef".to_string();
        assert_eq!(resolve_icon_hex(&cfg), "#abcdef");
        cfg.icon_accent = "windows".to_string();
        assert_eq!(
            resolve_icon_hex(&cfg),
            config::windows_accent_hex()
        );
    }

    #[test]
    fn downscale_and_ico_have_expected_shapes() {
        let tinted = icon_64("#4f46e5");
        let small = downscale_rgba(&tinted, ICON_SIZE, 2);
        assert_eq!(small.len(), 32 * 32 * 4);
        let ico = ico_bytes("#4f46e5");
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        assert_eq!(count, 3);
        let mut total = 0usize;
        for i in 0..count {
            let e = &ico[6 + i * 16..6 + i * 16 + 16];
            assert_eq!(e[0], e[1]);
            let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let off = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            assert_eq!(off, 6 + count * 16 + total);
            assert_eq!(len, 40 + (e[0] as usize).pow(2) * 4 + (((e[0] as usize + 31) / 32) * 4 * e[0] as usize));
            assert_eq!(&ico[off..off + 4], &40u32.to_le_bytes());
            total += len;
        }
        assert_eq!(ico.len(), 6 + count * 16 + total);
    }

    #[test]
    fn shortcut_script_quotes_apostrophes() {
        let script = shortcut_icon_script(Path::new("C:\\O'Brien\\app.exe"), Path::new("C:\\x\\a.ico"));
        assert!(script.contains("'C:\\O''Brien\\app.exe'"));
        assert!(script.contains("IconLocation"));
    }
}
