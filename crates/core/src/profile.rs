//! Modlist "profile" store: which mods are active for a game, in what
//! order, serialized as human-readable TOML so it can be committed to git
//! or shared — see `docs/ARCHITECTURE.md` §4 and `docs/FILE_FORMATS.md`.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("failed to read profile: {0}")]
    Io(#[from] std::io::Error),
    #[error("failed to parse profile TOML: {0}")]
    Deserialize(#[from] toml::de::Error),
    #[error("failed to serialize profile TOML: {0}")]
    Serialize(#[from] toml::ser::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameRef {
    /// Our own identifier for the game, e.g. a Steam AppID or a slug like
    /// "nfs-heat". Not yet standardized — see ARCHITECTURE.md §1.
    pub id: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModEntry {
    pub id: String,
    pub source: PathBuf,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Load order — lower loads first, later entries win on conflicting
    /// asset patches (matches Frosty's "last one wins" behaviour, see
    /// ARCHITECTURE.md "Обработка конфликтов модов").
    pub order: u32,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub game: GameRef,
    #[serde(default)]
    pub mods: Vec<ModEntry>,
}

impl Profile {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ProfileError> {
        let text = fs::read_to_string(path)?;
        Ok(toml::from_str(&text)?)
    }

    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ProfileError> {
        let text = toml::to_string_pretty(self)?;
        fs::write(path, text)?;
        Ok(())
    }

    /// Enabled mods, sorted by load order (ascending — later entries win
    /// on conflicts when the install-engine applies them).
    pub fn active_mods_in_order(&self) -> Vec<&ModEntry> {
        let mut mods: Vec<&ModEntry> = self.mods.iter().filter(|m| m.enabled).collect();
        mods.sort_by_key(|m| m.order);
        mods
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_through_toml() {
        let profile = Profile {
            game: GameRef {
                id: "nfs-heat".to_string(),
                path: PathBuf::from("/games/Need for Speed Heat"),
            },
            mods: vec![
                ModEntry {
                    id: "nitro-power-2x".to_string(),
                    source: PathBuf::from("NitroPower_2x.fbmod"),
                    enabled: true,
                    order: 0,
                },
                ModEntry {
                    id: "disabled-mod".to_string(),
                    source: PathBuf::from("Disabled.fbmod"),
                    enabled: false,
                    order: 1,
                },
            ],
        };

        let tmp = tempfile::NamedTempFile::new().unwrap();
        profile.save(tmp.path()).unwrap();
        let loaded = Profile::load(tmp.path()).unwrap();
        assert_eq!(profile, loaded);
    }

    #[test]
    fn active_mods_in_order_skips_disabled_and_sorts() {
        let profile = Profile {
            game: GameRef {
                id: "nfs-heat".to_string(),
                path: PathBuf::from("/games/Need for Speed Heat"),
            },
            mods: vec![
                ModEntry {
                    id: "second".to_string(),
                    source: PathBuf::from("b.fbmod"),
                    enabled: true,
                    order: 1,
                },
                ModEntry {
                    id: "off".to_string(),
                    source: PathBuf::from("c.fbmod"),
                    enabled: false,
                    order: 0,
                },
                ModEntry {
                    id: "first".to_string(),
                    source: PathBuf::from("a.fbmod"),
                    enabled: true,
                    order: 0,
                },
            ],
        };

        let active: Vec<&str> = profile
            .active_mods_in_order()
            .into_iter()
            .map(|m| m.id.as_str())
            .collect();
        assert_eq!(active, vec!["first", "second"]);
    }
}
