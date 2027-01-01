//! Named voice profiles. The active profile always lives in `profile.toml`
//! (100% backwards compatible); named profiles are stored in
//! `profiles/<name>.toml` beside it and can be switched live over IPC.

use crate::profile::VoiceProfile;
use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

pub const MAX_NAME_LEN: usize = 32;

/// Validate a profile name: 1-32 chars, ASCII letters/digits plus `-` and `_`.
pub fn validate_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(anyhow!("profile name cannot be empty"));
    }
    if name.len() > MAX_NAME_LEN {
        return Err(anyhow!(
            "profile name is too long (maximum {} characters)",
            MAX_NAME_LEN
        ));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(anyhow!(
            "profile name '{}' may only contain letters, digits, '-' and '_'",
            name
        ));
    }
    if name.eq_ignore_ascii_case("default") || name.eq_ignore_ascii_case("active") {
        return Err(anyhow!(
            "'{}' is reserved; choose another profile name",
            name
        ));
    }
    Ok(name.to_string())
}

/// Resolve a profile spec used by CLI tools: `active`/`default` selects the
/// active `profile.toml`; a path that exists is used directly; anything else is
/// treated as a saved profile name.
pub fn resolve_profile_spec(profile_path: &Path, spec: &str) -> Result<(String, PathBuf)> {
    let spec = spec.trim();
    if spec.is_empty() || spec.eq_ignore_ascii_case("active") || spec.eq_ignore_ascii_case("default") {
        return Ok(("active".to_string(), profile_path.to_path_buf()));
    }
    let candidate = Path::new(spec);
    if candidate.is_file() {
        return Ok((spec.to_string(), candidate.to_path_buf()));
    }
    let name = validate_name(spec)?;
    let path = named_path(profile_path, &name)?;
    if !path.exists() {
        return Err(anyhow!(
            "profile '{}' does not exist (use `profile list` to see saved profiles, or pass a profile file path)",
            name
        ));
    }
    Ok((name, path))
}

pub fn profiles_dir(profile_path: &Path) -> PathBuf {
    profile_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("profiles")
}

pub fn named_path(profile_path: &Path, name: &str) -> Result<PathBuf> {
    let name = validate_name(name)?;
    Ok(profiles_dir(profile_path).join(format!("{name}.toml")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedProfile {
    pub name: String,
    pub trained: bool,
    pub me_count: u64,
    pub not_me_count: u64,
}

/// List saved named profiles, sorted by name. Corrupt files are skipped with a
/// warning rather than hiding the rest of the list.
pub fn list(profile_path: &Path) -> Result<Vec<NamedProfile>> {
    let dir = profiles_dir(profile_path);
    let mut out = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e).with_context(|| format!("failed to read {}", dir.display())),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("toml") {
            continue;
        }
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if validate_name(name).is_err() {
            continue;
        }
        match VoiceProfile::load(&path) {
            Ok(p) => out.push(NamedProfile {
                name: name.to_string(),
                trained: p.is_trained(),
                me_count: p.me_count,
                not_me_count: p.not_me_count,
            }),
            Err(e) => eprintln!(
                "[Microphone Utilities] skipping unreadable profile {}: {:#}",
                path.display(),
                e
            ),
        }
    }
    out.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
    Ok(out)
}

/// Save the current active profile under `name` (overwrites that named slot).
pub fn save_named(profile_path: &Path, name: &str) -> Result<NamedProfile> {
    let name = validate_name(name)?;
    let profile = VoiceProfile::load_or_default(profile_path)?;
    let dest = named_path(profile_path, &name)?;
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)?;
    }
    profile.save(&dest)?;
    Ok(NamedProfile {
        name,
        trained: profile.is_trained(),
        me_count: profile.me_count,
        not_me_count: profile.not_me_count,
    })
}

/// Load a named profile (validated) without touching the active profile.
pub fn load_named(profile_path: &Path, name: &str) -> Result<VoiceProfile> {
    let path = named_path(profile_path, name)?;
    if !path.exists() {
        return Err(anyhow!(
            "profile '{}' does not exist (use `profile list` to see saved profiles)",
            name
        ));
    }
    VoiceProfile::load(&path)
}

/// Activate a named profile: back up the current active profile to
/// `profile.toml.bak` and copy the named profile into `profile.toml`.
pub fn use_named(profile_path: &Path, name: &str) -> Result<VoiceProfile> {
    let profile = load_named(profile_path, name)?;
    let _backup = VoiceProfile::backup_existing(profile_path)?;
    profile.save(profile_path)?;
    Ok(profile)
}

pub fn remove_named(profile_path: &Path, name: &str) -> Result<()> {
    let path = named_path(profile_path, name)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(anyhow!("profile '{}' does not exist", name))
        }
        Err(e) => Err(e).with_context(|| format!("failed to remove {}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "mu_profiles_{}_{}_{}",
            tag,
            std::process::id(),
            crate::features::now_unix()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn name_validation_rejects_traversal_and_reserved_names() {
        assert_eq!(validate_name("  office  ").unwrap(), "office");
        assert_eq!(validate_name("Room-2_mic").unwrap(), "Room-2_mic");
        for bad in ["", "..", "a/b", "a\\b", "default", "ACTIVE", "has space", &"x".repeat(33)] {
            assert!(validate_name(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn save_list_use_remove_round_trip() {
        let dir = temp_dir("roundtrip");
        let active = dir.join("profile.toml");
        let mut p = VoiceProfile::default();
        p.me_count = 123;
        p.not_me_count = 7;
        p.me_mean[2] = 0.5;
        p.save(&active).unwrap();

        let saved = save_named(&active, "office").unwrap();
        assert_eq!(saved.me_count, 123);
        assert!(saved.trained);

        let listed = list(&active).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].name, "office");

        // Change active, then restore "office"; backup is created.
        let mut other = VoiceProfile::default();
        other.me_count = 900;
        other.not_me_count = 3;
        other.save(&active).unwrap();
        let restored = use_named(&active, "office").unwrap();
        assert_eq!(restored.me_count, 123);
        assert_eq!(VoiceProfile::load(&active).unwrap().me_count, 123);
        assert!(dir.join("profile.toml.bak").exists());

        remove_named(&active, "office").unwrap();
        assert!(list(&active).unwrap().is_empty());
        assert!(use_named(&active, "office").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_profile_spec_handles_active_named_and_paths() {
        let dir = temp_dir("spec");
        let active = dir.join("profile.toml");
        VoiceProfile::default().save(&active).unwrap();
        let (label, path) = resolve_profile_spec(&active, "active").unwrap();
        assert_eq!(label, "active");
        assert_eq!(path, active);
        save_named(&active, "office").unwrap();
        let (label, path) = resolve_profile_spec(&active, "office").unwrap();
        assert_eq!(label, "office");
        assert_eq!(path, named_path(&active, "office").unwrap());
        let other = dir.join("other.toml");
        VoiceProfile::default().save(&other).unwrap();
        let (_, path) = resolve_profile_spec(&active, other.to_str().unwrap()).unwrap();
        assert_eq!(path, other);
        assert!(resolve_profile_spec(&active, "missing").is_err());
        assert!(resolve_profile_spec(&active, "../bad").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_named_profile_is_reported_not_silently_replaced() {
        let dir = temp_dir("corrupt");
        let active = dir.join("profile.toml");
        std::fs::create_dir_all(profiles_dir(&active)).unwrap();
        std::fs::write(profiles_dir(&active).join("broken.toml"), "not = [valid").unwrap();
        assert!(load_named(&active, "broken").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
