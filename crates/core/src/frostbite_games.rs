//! Curated allowlist of Steam App IDs for games built on the Frostbite
//! engine — i.e. games that can plausibly be patched with a `.fbmod` file.
//!
//! There is no reliable way to detect "is this a Frostbite game" from Steam
//! metadata alone (`appmanifest_*.acf` doesn't record the engine), so unlike
//! `steam`/`fbmod` this isn't something we can parse our way out of — see
//! `docs/ARCHITECTURE.md` §1 [OPEN]. This list was compiled by checking each
//! title's real Steam store page (App ID confirmed to resolve to that game's
//! store listing), not from memory, but it is necessarily a manually
//! maintained snapshot: it can go stale (delistings, new releases) and only
//! covers titles that ended up on Steam at all (many Frostbite EA Sports
//! titles are EA App-only and are deliberately left out here rather than
//! guessed). Extend by adding a verified `(app_id, name)` pair below.

/// `(Steam App ID, display name)` for known Frostbite-engine games on Steam.
const KNOWN_FROSTBITE_GAMES: &[(&str, &str)] = &[
    ("24960", "Battlefield: Bad Company 2"),
    ("1238820", "Battlefield 3"),
    ("1238860", "Battlefield 4"),
    ("1238880", "Battlefield Hardline"),
    ("1238840", "Battlefield 1"),
    ("1238810", "Battlefield V"),
    ("1517290", "Battlefield 2042"),
    ("1237980", "STAR WARS Battlefront"),
    ("1237950", "STAR WARS Battlefront II"),
    ("1222730", "STAR WARS: Squadrons"),
    ("1222680", "Need for Speed Heat"),
    ("1262580", "Need for Speed Payback"),
    ("1262600", "Need for Speed Rivals"),
    ("1846380", "Need for Speed Unbound"),
    ("1238000", "Mass Effect: Andromeda"),
    ("1222690", "Dragon Age Inquisition"),
    ("1845910", "Dragon Age: The Veilguard"),
    ("1233570", "Mirror's Edge Catalyst"),
    ("1693980", "Dead Space"),
    ("1922560", "Plants vs. Zombies Garden Warfare 2"),
];

/// Whether `app_id` is a Steam App ID for a known Frostbite-engine game.
pub fn is_known_frostbite_app_id(app_id: &str) -> bool {
    KNOWN_FROSTBITE_GAMES.iter().any(|(id, _)| *id == app_id)
}

/// Steam App IDs the install-engine actually supports. Every format detail
/// it relies on (`layout.toc`, superbundle layout, `-dataPath` launch) was
/// reverse-engineered and verified on NFS Heat only — other Frostbite games
/// are listed by [`filter_frostbite_games`] but can't have mods applied yet
/// (see `docs/ROADMAP.md`, Фаза 3).
///
/// Paired with the game's main executable's file name — what Wine keys
/// per-app settings by (see [`crate::proton`]).
const INSTALL_SUPPORTED: &[(&str, &str)] = &[("1222680", "NeedForSpeedHeat.exe")];

/// Whether [`crate::install`] supports this game.
pub fn is_install_supported(app_id: &str) -> bool {
    INSTALL_SUPPORTED.iter().any(|(id, _)| *id == app_id)
}

/// File name of the main executable of an install-supported game.
pub fn main_executable(app_id: &str) -> Option<&'static str> {
    INSTALL_SUPPORTED.iter().find(|(id, _)| *id == app_id).map(|(_, exe)| *exe)
}

/// Keeps only the games in `games` whose `app_id` is a known Frostbite game.
pub fn filter_frostbite_games(games: Vec<crate::steam::SteamGame>) -> Vec<crate::steam::SteamGame> {
    games
        .into_iter()
        .filter(|g| is_known_frostbite_app_id(&g.app_id))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::SteamGame;
    use std::path::PathBuf;

    #[test]
    fn recognizes_known_app_id() {
        assert!(is_known_frostbite_app_id("1222680")); // Need for Speed Heat
    }

    #[test]
    fn rejects_unknown_app_id() {
        assert!(!is_known_frostbite_app_id("570")); // Dota 2, not Frostbite
    }

    #[test]
    fn filters_out_non_frostbite_games() {
        let games = vec![
            SteamGame {
                app_id: "1222680".to_string(),
                name: "Need for Speed Heat".to_string(),
                install_dir: PathBuf::from("/games/nfsheat"),
            },
            SteamGame {
                app_id: "570".to_string(),
                name: "Dota 2".to_string(),
                install_dir: PathBuf::from("/games/dota2"),
            },
        ];
        let filtered = filter_frostbite_games(games);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].app_id, "1222680");
    }
}
