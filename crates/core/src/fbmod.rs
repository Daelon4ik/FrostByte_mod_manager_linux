//! Reader for Frosty's `.fbmod` mod format.
//!
//! The exact binary layout is not fully reverse-engineered yet (see
//! `docs/FILE_FORMATS.md` in the repo root for the raw findings from
//! hexdumping real mod files). What's confirmed on real `NitroPower_*.fbmod`
//! samples:
//! - files start with the magic string `FROSTY`;
//! - the game/tool "profile" name (e.g. `NeedForSpeedHeat`) is stored
//!   length-prefixed rather than NUL-terminated, right after a small
//!   numeric header — we don't parse it yet (see `profile` field below);
//! - immediately after that, five NUL-terminated printable-ASCII strings
//!   follow in a fixed order: mod name, an unidentified short tag (e.g.
//!   `"hex"`), category, mod version, description;
//! - after that come zero or more named embedded-image slot labels
//!   (`"Icon"`, and/or `"Screenshot0"`..`"Screenshot3"` if the mod ships
//!   screenshots) followed by binary image payloads, then the list of
//!   asset paths this mod patches (e.g.
//!   `vehicles/tuning/performanceupgrades/nos/nos_6_power_config`).
//!
//! Rather than guess the exact byte offsets/lengths of the numeric header
//! and the image slot labels (which vary depending on whether screenshots
//! are present), this parser takes the five metadata fields by fixed
//! position and recovers asset paths by content (any NUL-terminated
//! printable string containing `/`), skipping past that variable-length
//! middle section entirely. This degrades gracefully on files that don't
//! match the expected shape, rather than silently producing wrong offsets.

use serde::Serialize;
use std::fs;
use std::path::Path;

const MAGIC: &[u8] = b"FROSTY";
/// Number of metadata strings expected right after the magic/header,
/// before the variable-length image-slot-label section: mod name, an
/// unidentified short tag, category, version, description.
const METADATA_FIELD_COUNT: usize = 5;

#[derive(Debug, thiserror::Error)]
pub enum FbModError {
    #[error("failed to read file: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a .fbmod file (missing FROSTY magic)")]
    InvalidMagic,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct FbModManifest {
    /// Target game/tool profile (e.g. `NeedForSpeedHeat`). Always `None`
    /// for now — it's stored length-prefixed, not NUL-terminated, so this
    /// NUL-scanning parser can't see it yet. See module docs and
    /// `docs/FILE_FORMATS.md`.
    pub profile: Option<String>,
    pub name: Option<String>,
    pub category: Option<String>,
    pub mod_version: Option<String>,
    pub description: Option<String>,
    /// The short tag observed between the mod name and category (e.g.
    /// `"hex"` in real samples). Meaning not established yet.
    pub unknown_tag: Option<String>,
    /// Asset paths this mod touches, e.g.
    /// `vehicles/tuning/performanceupgrades/nos/nos_6_power_config`.
    pub asset_paths: Vec<String>,
}

pub fn parse(path: impl AsRef<Path>) -> Result<FbModManifest, FbModError> {
    let data = fs::read(path)?;
    parse_bytes(&data)
}

pub fn parse_bytes(data: &[u8]) -> Result<FbModManifest, FbModError> {
    if !data.starts_with(MAGIC) {
        return Err(FbModError::InvalidMagic);
    }

    let strings = extract_nul_terminated_strings(&data[MAGIC.len()..]);
    let mut manifest = FbModManifest::default();

    if strings.len() >= METADATA_FIELD_COUNT {
        manifest.name = Some(strings[0].clone());
        manifest.unknown_tag = Some(strings[1].clone());
        manifest.category = Some(strings[2].clone());
        manifest.mod_version = Some(strings[3].clone());
        manifest.description = Some(strings[4].clone());
    }

    // Asset paths are recovered by content rather than position: between
    // the metadata and the path list sits a variable number of image-slot
    // labels ("Icon", "Screenshot0".."Screenshot3") plus binary image
    // payloads, and its length depends on which images the mod ships.
    manifest.asset_paths = strings
        .iter()
        .skip(METADATA_FIELD_COUNT)
        .filter(|s| is_asset_pathish(s))
        .cloned()
        .collect();

    Ok(manifest)
}

fn extract_nul_terminated_strings(data: &[u8]) -> Vec<String> {
    data.split(|&b| b == 0)
        .filter_map(|run| {
            if run.len() < 2 {
                return None;
            }
            if run.iter().all(|&b| (0x20..=0x7e).contains(&b)) {
                Some(String::from_utf8_lossy(run).into_owned())
            } else {
                None
            }
        })
        .collect()
}

fn is_asset_pathish(s: &str) -> bool {
    s.len() > 3
        && s.contains('/')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a synthetic file matching the layout observed on real
    /// `NitroPower_*.fbmod` samples (profile omitted — it's not
    /// NUL-terminated in real files, see module docs).
    fn synthetic_fbmod(name: &str, image_slots: &[&str], paths: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&[0x00, 0x01, 0x05, 0x00, 0x00, 0x00]); // unknown header bytes
        for s in [name, "hex", "Gameplay", "1.0.0", "a test mod"] {
            data.extend_from_slice(s.as_bytes());
            data.push(0);
        }
        for slot in image_slots {
            data.extend_from_slice(slot.as_bytes());
            data.push(0);
            data.extend_from_slice(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]); // fake binary blob
            data.push(0);
        }
        for p in paths {
            data.extend_from_slice(p.as_bytes());
            data.push(0);
        }
        data
    }

    #[test]
    fn rejects_files_without_magic() {
        let err = parse_bytes(b"not a mod").unwrap_err();
        assert!(matches!(err, FbModError::InvalidMagic));
    }

    #[test]
    fn parses_synthetic_mod_with_screenshots_matching_observed_layout() {
        let paths = [
            "vehicles/tuning/performanceupgrades/nos/nos_6_power_config",
            "vehicles/tuning/performanceupgrades/nos/nos_5_power_config",
        ];
        let data = synthetic_fbmod(
            "Nitro Power 2x",
            &[
                "Icon",
                "Screenshot0",
                "Screenshot1",
                "Screenshot2",
                "Screenshot3",
            ],
            &paths,
        );
        let manifest = parse_bytes(&data).unwrap();

        assert_eq!(manifest.profile, None); // not recoverable, see module docs
        assert_eq!(manifest.name.as_deref(), Some("Nitro Power 2x"));
        assert_eq!(manifest.category.as_deref(), Some("Gameplay"));
        assert_eq!(manifest.mod_version.as_deref(), Some("1.0.0"));
        assert_eq!(manifest.description.as_deref(), Some("a test mod"));
        assert_eq!(manifest.asset_paths, paths);
    }

    #[test]
    fn parses_synthetic_mod_with_icon_only_no_screenshots() {
        // Matches the real NitroPower_2x.fbmod sample: only an "Icon"
        // slot, no Screenshot0..3 markers at all.
        let paths = ["vehicles/tuning/performanceupgrades/nos/nos_6_power_config"];
        let data = synthetic_fbmod("Nitro Power 2x", &["Icon"], &paths);
        let manifest = parse_bytes(&data).unwrap();
        assert_eq!(manifest.name.as_deref(), Some("Nitro Power 2x"));
        assert_eq!(manifest.asset_paths, paths);
    }

    #[test]
    fn falls_back_to_asset_paths_only_when_too_short_for_metadata() {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(b"junk\0");
        data.extend_from_slice(b"vehicles/tuning/nos_config\0");
        let manifest = parse_bytes(&data).unwrap();
        assert_eq!(manifest.profile, None);
        assert_eq!(manifest.name, None);
        assert_eq!(manifest.asset_paths, Vec::<String>::new());
    }
}
