//! What the launcher last installed into a game's mod layer, and the
//! apply/rollback operations built around that record.
//!
//! Applying a large profile takes tens of seconds (see `docs/ROADMAP.md`),
//! so re-running it before every launch is wasteful. [`apply_profile`]
//! skips the install when the layer on disk already holds exactly the
//! requested mod set — decided by a [`fingerprint`] over the mod files and
//! the game's own `layout.toc` (so a game update also invalidates it), and
//! recorded in `ModData/modmgr-applied.json` *outside* the data root the
//! game reads (`ModData/Default`).
//!
//! The record is trusted only while `ModData/Default/patch/mods.json` still
//! has the modification time we saw right after writing it: anything else
//! that rewrites the layer (Frosty Mod Manager, a manual edit) changes it,
//! and the layer is then reported as [`LayerStatus::Foreign`].

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};

use crate::install::{self, InstallError, InstallProgress, ModSource};
use crate::profile::{ModEntry, Profile};
use crate::{fbmod, frostbite_games, launch};

/// Bumped whenever the install-engine's output for the same inputs changes,
/// so layers written by an older build get re-applied instead of skipped.
pub const ENGINE_REVISION: u32 = 1;

const STATE_FILE: &str = "ModData/modmgr-applied.json";
const LAYER_DIR: &str = "ModData/Default";
const MODS_JSON: &str = "ModData/Default/patch/mods.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedState {
    pub profile_path: PathBuf,
    pub profile_name: String,
    pub fingerprint: String,
    /// Unix seconds.
    pub applied_at: u64,
    /// Display names of the applied mods, in load order.
    pub mods: Vec<String>,
    pub assets_patched: usize,
    pub superbundles_patched: Vec<String>,
    pub content_unresolved: Vec<String>,
    /// `mods.json`'s mtime right after the install wrote it; see module docs.
    pub layer_stamp: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerStatus {
    /// No `ModData/Default` at all.
    None,
    /// The layer is the one this launcher recorded.
    Ours(AppliedState),
    /// A layer exists, but it isn't (or is no longer) the one we recorded.
    Foreign,
}

#[derive(Debug, thiserror::Error)]
pub enum ApplyError {
    #[error("установка модов для этой игры (Steam App ID {0}) пока не поддерживается — только Need for Speed Heat")]
    Unsupported(String),
    #[error("игра запущена — закройте её перед изменением мод-слоя")]
    GameRunning,
    #[error("файл мода не найден: {0}")]
    ModFileMissing(PathBuf),
    #[error("не удалось прочитать мод {path}: {source}")]
    FbMod {
        path: PathBuf,
        #[source]
        source: fbmod::FbModError,
    },
    #[error(transparent)]
    Install(#[from] InstallError),
    #[error("ошибка ввода-вывода ({path}): {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

fn io_err(path: &Path, source: io::Error) -> ApplyError {
    ApplyError::Io { path: path.to_path_buf(), source }
}

fn mtime_stamp(meta: &fs::Metadata) -> String {
    match meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()) {
        Some(d) => format!("{}.{:09}", d.as_secs(), d.subsec_nanos()),
        None => String::new(),
    }
}

fn file_stamp(path: &Path) -> Option<String> {
    fs::metadata(path).ok().map(|m| format!("{}:{}", m.len(), mtime_stamp(&m)))
}

/// Identifies "this game install + this enabled mod set, in this order":
/// each mod's absolute path, size and mtime, plus the game's own
/// `layout.toc` (rewritten by every game update). Content isn't hashed —
/// community packs are ~100MB and this runs on every status refresh.
pub fn fingerprint(game_root: &Path, active_mods: &[&ModEntry]) -> String {
    let mut h = Sha1::new();
    h.update(format!("engine:{ENGINE_REVISION}\n"));
    for base in ["Data", "Patch"] {
        let layout = game_root.join(base).join("layout.toc");
        h.update(format!("{base}:{}\n", file_stamp(&layout).unwrap_or_default()));
    }
    for m in active_mods {
        let path = fs::canonicalize(&m.source).unwrap_or_else(|_| m.source.clone());
        h.update(format!("mod:{}:{}\n", path.display(), file_stamp(&path).unwrap_or_default()));
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn layer_dir(game_root: &Path) -> PathBuf {
    game_root.join(LAYER_DIR)
}

fn state_path(game_root: &Path) -> PathBuf {
    game_root.join(STATE_FILE)
}

fn current_layer_stamp(game_root: &Path) -> Option<String> {
    fs::metadata(game_root.join(MODS_JSON)).ok().map(|m| mtime_stamp(&m))
}

/// What is installed in `game_root`'s mod layer right now.
pub fn layer_status(game_root: &Path) -> LayerStatus {
    if layer_dir(game_root).symlink_metadata().is_err() {
        return LayerStatus::None;
    }
    let recorded = fs::read(state_path(game_root))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<AppliedState>(&bytes).ok());
    match (recorded, current_layer_stamp(game_root)) {
        (Some(state), Some(stamp)) if state.layer_stamp == stamp => LayerStatus::Ours(state),
        _ => LayerStatus::Foreign,
    }
}

/// Outcome of [`apply_profile`].
#[derive(Debug, Clone)]
pub struct ApplyOutcome {
    /// The layer already matched; nothing was written.
    pub skipped: bool,
    pub state: AppliedState,
}

fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn profile_name(profile_path: &Path) -> String {
    profile_path
        .file_stem()
        .map_or_else(|| "profile".to_string(), |s| s.to_string_lossy().into_owned())
}

/// Installs `profile`'s enabled mods into its game's mod layer and records
/// it — unless the layer already holds exactly this mod set and `force` is
/// false, in which case nothing is touched. Refuses while the game runs.
pub fn apply_profile(
    profile: &Profile,
    profile_path: &Path,
    force: bool,
    progress: impl FnMut(InstallProgress<'_>),
) -> Result<ApplyOutcome, ApplyError> {
    let game_root = profile.game.path.as_path();
    if !frostbite_games::is_install_supported(&profile.game.id) {
        return Err(ApplyError::Unsupported(profile.game.id.clone()));
    }
    if launch::is_game_running(game_root) {
        return Err(ApplyError::GameRunning);
    }

    let active = profile.active_mods_in_order();
    let fp = fingerprint(game_root, &active);
    if !force {
        if let LayerStatus::Ours(state) = layer_status(game_root) {
            if state.fingerprint == fp {
                return Ok(ApplyOutcome { skipped: true, state });
            }
        }
    }

    let mut sources = Vec::with_capacity(active.len());
    for entry in &active {
        if !entry.source.is_file() {
            return Err(ApplyError::ModFileMissing(entry.source.clone()));
        }
        let manifest = fbmod::parse(&entry.source).map_err(|source| ApplyError::FbMod {
            path: entry.source.clone(),
            source,
        })?;
        sources.push(ModSource {
            fbmod_path: entry.source.clone(),
            name: manifest.name.unwrap_or_else(|| entry.id.clone()),
            version: manifest.mod_version.unwrap_or_default(),
            category: manifest.category.unwrap_or_default(),
            link: String::new(),
        });
    }

    // Drop the old record *before* touching the layer: if the install fails
    // halfway, a surviving record whose stamp still matches the untouched
    // mods.json would vouch for a layer that's actually half-rewritten.
    let state_file = state_path(game_root);
    if state_file.exists() {
        fs::remove_file(&state_file).map_err(|e| io_err(&state_file, e))?;
    }

    let report = install::install_mods_with_progress(game_root, &sources, progress)?;

    let state = AppliedState {
        profile_path: profile_path.to_path_buf(),
        profile_name: profile_name(profile_path),
        fingerprint: fp,
        applied_at: now_unix(),
        mods: sources.iter().map(|s| s.name.clone()).collect(),
        assets_patched: report.assets_patched,
        superbundles_patched: report.superbundles_patched,
        content_unresolved: report.content_unresolved,
        layer_stamp: current_layer_stamp(game_root).unwrap_or_default(),
    };
    let json = serde_json::to_vec_pretty(&state).expect("plain struct serializes");
    fs::write(&state_file, json).map_err(|e| io_err(&state_file, e))?;
    Ok(ApplyOutcome { skipped: false, state })
}

/// Deletes the whole mod layer (`ModData/Default`, whoever wrote it) and our
/// record of it — the on-disk rollback to vanilla. The layer only holds
/// generated files and symlinks *into* the game's `Data`/`Patch`;
/// `remove_dir_all` removes symlinks without following them, so the game's
/// own files are never touched. Refuses while the game runs.
pub fn remove_layer(game_root: &Path) -> Result<(), ApplyError> {
    if launch::is_game_running(game_root) {
        return Err(ApplyError::GameRunning);
    }
    let dir = layer_dir(game_root);
    if dir.symlink_metadata().is_ok() {
        if dir.symlink_metadata().map_err(|e| io_err(&dir, e))?.is_dir() {
            fs::remove_dir_all(&dir).map_err(|e| io_err(&dir, e))?;
        } else {
            fs::remove_file(&dir).map_err(|e| io_err(&dir, e))?;
        }
    }
    let state_file = state_path(game_root);
    if state_file.exists() {
        fs::remove_file(&state_file).map_err(|e| io_err(&state_file, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(source: &Path) -> ModEntry {
        ModEntry {
            id: "m".into(),
            source: source.to_path_buf(),
            enabled: true,
            order: 0,
        }
    }

    #[test]
    fn fingerprint_tracks_mod_set_order_and_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path().join("game");
        fs::create_dir_all(game.join("Patch")).unwrap();
        fs::write(game.join("Patch/layout.toc"), b"v1").unwrap();
        let a = dir.path().join("a.fbmod");
        let b = dir.path().join("b.fbmod");
        fs::write(&a, b"aaaa").unwrap();
        fs::write(&b, b"bb").unwrap();
        let (ea, eb) = (entry(&a), entry(&b));

        let ab = fingerprint(&game, &[&ea, &eb]);
        assert_eq!(ab, fingerprint(&game, &[&ea, &eb]), "stable");
        assert_ne!(ab, fingerprint(&game, &[&eb, &ea]), "order matters");
        assert_ne!(ab, fingerprint(&game, &[&ea]), "set matters");
        assert_ne!(fingerprint(&game, &[]), fingerprint(&dir.path().join("other"), &[]));

        fs::write(&b, b"bbb").unwrap();
        assert_ne!(ab, fingerprint(&game, &[&ea, &eb]), "mod file change");
        let ab2 = fingerprint(&game, &[&ea, &eb]);
        fs::write(game.join("Patch/layout.toc"), b"v2-update").unwrap();
        assert_ne!(ab2, fingerprint(&game, &[&ea, &eb]), "game update");
    }

    #[test]
    fn layer_status_trusts_record_only_while_mods_json_is_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path();
        assert_eq!(layer_status(game), LayerStatus::None);

        fs::create_dir_all(game.join("ModData/Default/patch")).unwrap();
        fs::write(game.join(MODS_JSON), b"[]").unwrap();
        assert_eq!(layer_status(game), LayerStatus::Foreign, "no record = someone else's layer");

        let state = AppliedState {
            profile_path: "/p/x.toml".into(),
            profile_name: "x".into(),
            fingerprint: "f".into(),
            applied_at: 1,
            mods: vec![],
            assets_patched: 0,
            superbundles_patched: vec![],
            content_unresolved: vec![],
            layer_stamp: current_layer_stamp(game).unwrap(),
        };
        fs::write(state_path(game), serde_json::to_vec(&state).unwrap()).unwrap();
        assert_eq!(layer_status(game), LayerStatus::Ours(state));

        // Something else rewrites the layer.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(game.join(MODS_JSON), b"[{}]").unwrap();
        assert_eq!(layer_status(game), LayerStatus::Foreign);
    }

    #[test]
    fn remove_layer_deletes_layer_and_record_but_not_symlink_targets() {
        let dir = tempfile::tempdir().unwrap();
        let game = dir.path();
        fs::create_dir_all(game.join("Data")).unwrap();
        fs::write(game.join("Data/keep.sb"), b"vanilla").unwrap();
        fs::create_dir_all(game.join("ModData/Default/patch")).unwrap();
        std::os::unix::fs::symlink(game.join("Data"), game.join("ModData/Default/data")).unwrap();
        std::os::unix::fs::symlink(game.join("Data/keep.sb"), game.join("ModData/Default/patch/keep.sb")).unwrap();
        fs::write(state_path(game), b"{}").unwrap();

        remove_layer(game).unwrap();
        assert!(!game.join("ModData/Default").exists());
        assert!(!state_path(game).exists());
        assert_eq!(fs::read(game.join("Data/keep.sb")).unwrap(), b"vanilla");
        assert_eq!(layer_status(game), LayerStatus::None);
    }

    #[test]
    fn apply_refuses_unsupported_games_before_touching_anything() {
        let profile = Profile {
            game: crate::profile::GameRef {
                id: "1237950".into(),
                path: "/nonexistent".into(),
            },
            mods: vec![],
        };
        let err = apply_profile(&profile, Path::new("/p/x.toml"), false, |_| {}).unwrap_err();
        assert!(matches!(err, ApplyError::Unsupported(_)));
    }
}
