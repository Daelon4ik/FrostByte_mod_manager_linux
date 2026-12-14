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

    /// Moves `mods[mod_index]` to `position` in load order (0 = loads
    /// first), clamped to the last slot. Every `order` is renumbered to
    /// 0..n-1, so duplicate or gapped values from a hand-edited TOML are
    /// normalized. Array positions (and so each mod's index) don't change.
    /// The caller checks `mod_index < mods.len()`.
    pub fn set_mod_position(&mut self, mod_index: usize, position: usize) {
        debug_assert!(mod_index < self.mods.len());
        let mut by_order: Vec<usize> = (0..self.mods.len()).collect();
        by_order.sort_by_key(|&i| self.mods[i].order);
        by_order.retain(|&i| i != mod_index);
        by_order.insert(position.min(by_order.len()), mod_index);
        for (rank, &i) in by_order.iter().enumerate() {
            self.mods[i].order = rank as u32;
        }
    }
}

/// How one enabled mod overlaps with the others. See [`analyze_conflicts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModConflicts {
    /// Positions (in the input) of the other mods touching at least one of
    /// the same assets.
    pub conflicts_with: Vec<usize>,
    /// How many of this mod's assets a later mod also patches — and so wins,
    /// since later mods win ties in the install-engine.
    pub overridden_assets: usize,
}

/// Asset-level overlap between mods, given each enabled mod's asset paths in
/// load order (as [`Profile::active_mods_in_order`] returns them).
pub fn analyze_conflicts<S: AsRef<str>>(asset_sets: &[Vec<S>]) -> Vec<ModConflicts> {
    use std::collections::{BTreeSet, HashMap, HashSet};

    let mut owners: HashMap<&str, Vec<usize>> = HashMap::new();
    for (i, assets) in asset_sets.iter().enumerate() {
        let unique: HashSet<&str> = assets.iter().map(AsRef::as_ref).collect();
        for asset in unique {
            owners.entry(asset).or_default().push(i);
        }
    }
    let mut out = vec![ModConflicts::default(); asset_sets.len()];
    let mut partners: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); asset_sets.len()];
    for mods in owners.values().filter(|m| m.len() > 1) {
        let last = *mods.iter().max().expect("non-empty");
        for &i in mods {
            if i != last {
                out[i].overridden_assets += 1;
            }
            partners[i].extend(mods.iter().copied().filter(|&j| j != i));
        }
    }
    for (o, p) in out.iter_mut().zip(partners) {
        o.conflicts_with = p.into_iter().collect();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conflicts_report_partners_and_assets_lost_to_later_mods() {
        let sets = vec![
            vec!["a", "b", "c", "a"],
            vec!["d"],
            vec!["b", "c", "e"],
            vec!["c"],
        ];
        let c = analyze_conflicts(&sets);
        assert_eq!(c[0], ModConflicts { conflicts_with: vec![2, 3], overridden_assets: 2 });
        assert_eq!(c[1], ModConflicts::default());
        assert_eq!(c[2], ModConflicts { conflicts_with: vec![0, 3], overridden_assets: 1 });
        assert_eq!(c[3], ModConflicts { conflicts_with: vec![0, 2], overridden_assets: 0 });
    }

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

    fn profile_with_orders(orders: &[u32]) -> Profile {
        Profile {
            game: GameRef {
                id: "nfs-heat".to_string(),
                path: PathBuf::from("/games/Need for Speed Heat"),
            },
            mods: orders
                .iter()
                .enumerate()
                .map(|(i, &order)| ModEntry {
                    id: format!("m{i}"),
                    source: PathBuf::from(format!("m{i}.fbmod")),
                    enabled: true,
                    order,
                })
                .collect(),
        }
    }

    fn ids_in_order(p: &Profile) -> Vec<&str> {
        let mut mods: Vec<&ModEntry> = p.mods.iter().collect();
        mods.sort_by_key(|m| m.order);
        mods.iter().map(|m| m.id.as_str()).collect()
    }

    #[test]
    fn set_mod_position_moves_down_and_up() {
        let mut p = profile_with_orders(&[0, 1, 2, 3]);
        p.set_mod_position(0, 2);
        assert_eq!(ids_in_order(&p), ["m1", "m2", "m0", "m3"]);
        p.set_mod_position(3, 0);
        assert_eq!(ids_in_order(&p), ["m3", "m1", "m2", "m0"]);
    }

    #[test]
    fn set_mod_position_normalizes_duplicate_and_gapped_orders() {
        let mut p = profile_with_orders(&[5, 5, 9, 2]); // m3, m0, m1, m2 (stable for ties)
        p.set_mod_position(2, 0);
        let mut orders: Vec<u32> = p.mods.iter().map(|m| m.order).collect();
        orders.sort();
        assert_eq!(orders, [0, 1, 2, 3]);
        assert_eq!(ids_in_order(&p), ["m2", "m3", "m0", "m1"]);
    }

    #[test]
    fn set_mod_position_clamps_past_end() {
        let mut p = profile_with_orders(&[0, 1, 2]);
        p.set_mod_position(0, 99);
        assert_eq!(ids_in_order(&p), ["m1", "m2", "m0"]);
    }
}
