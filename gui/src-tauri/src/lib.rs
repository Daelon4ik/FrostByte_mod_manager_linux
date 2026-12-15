//! Tauri IPC layer: thin wrappers over `modmgr-core` (see
//! `docs/VISION.md`, "CLI + GUI, CLI — источник истины"). The contract with
//! the frontend is `gui/src/lib/types.ts`.
//!
//! Anything that reads `.fbmod` files or the game's data runs off the main
//! thread (`#[tauri::command(async)]` / `spawn_blocking`) — community packs
//! are ~100MB and a sync command would freeze the window.

use modmgr_core::applied::{self, AppliedState, LayerStatus};
use modmgr_core::install::InstallProgress;
use modmgr_core::profile::{GameRef, ModEntry, Profile};
use modmgr_core::steam::SteamGame;
use modmgr_core::{camera_toolkit, fbmod, frostbite_games, launch, proton};
use serde::Serialize;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use tauri::{Emitter, Manager};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ---------------------------------------------------------------- games

#[derive(Serialize)]
struct GameInfo {
    #[serde(flatten)]
    game: SteamGame,
    install_supported: bool,
}

#[tauri::command(async)]
fn list_games() -> CmdResult<Vec<GameInfo>> {
    let steam_root = modmgr_core::steam::default_steam_root().ok_or("Steam не найден")?;
    let games = modmgr_core::steam::list_installed_games(&steam_root).map_err(err)?;
    Ok(frostbite_games::filter_frostbite_games(games)
        .into_iter()
        .map(|game| GameInfo {
            install_supported: frostbite_games::is_install_supported(&game.app_id),
            game,
        })
        .collect())
}

#[tauri::command(async)]
fn game_art(app_id: String) -> modmgr_core::steam::GameArt {
    modmgr_core::steam::default_steam_root()
        .map(|root| modmgr_core::steam::find_game_art(&root, &app_id))
        .unwrap_or_default()
}

#[derive(Serialize)]
struct GameStatus {
    install_supported: bool,
    running: bool,
    layer_present: bool,
    applied: Option<AppliedState>,
    foreign_layer: bool,
}

#[tauri::command(async)]
fn game_status(game_path: String, app_id: String) -> GameStatus {
    let root = Path::new(&game_path);
    let (layer_present, applied, foreign_layer) = match applied::layer_status(root) {
        LayerStatus::None => (false, None, false),
        LayerStatus::Ours(state) => (true, Some(state), false),
        LayerStatus::Foreign => (true, None, true),
    };
    GameStatus {
        install_supported: frostbite_games::is_install_supported(&app_id),
        running: launch::is_game_running(root),
        layer_present,
        applied,
        foreign_layer,
    }
}

#[tauri::command(async)]
fn launch_game(app_id: String, game_path: String, with_mods: bool) -> CmdResult<()> {
    let root = Path::new(&game_path);
    if launch::is_game_running(root) {
        return Err("игра уже запущена".into());
    }
    if with_mods && applied::layer_status(root) == LayerStatus::None {
        return Err("мод-слой не создан — сначала примените профиль".into());
    }
    if with_mods {
        proton::ensure_signature_bypass(root, &app_id).map_err(err)?;
    }
    launch::launch_via_steam(&app_id, with_mods).map_err(err)
}

#[tauri::command(async)]
fn remove_mod_layer(game_path: String) -> CmdResult<()> {
    let _guard = APPLY_LOCK.try_lock().map_err(|_| "идёт применение модов — дождитесь окончания")?;
    applied::remove_layer(Path::new(&game_path)).map_err(err)
}

// ------------------------------------------------------- Camera Toolkit

fn camera_dir(app: &tauri::AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_data_dir().map_err(err)?.join("CamToolKitV2"))
}

#[tauri::command(async)]
fn load_camera_toolkit(app: tauri::AppHandle, archive: Option<PathBuf>) -> CmdResult<Option<String>> {
    let dir = camera_dir(&app)?;
    if dir.exists() {
        return camera_toolkit::load(&dir).map(Some);
    }
    // On first open, recognize the original download in the XDG downloads
    // folder. Import verifies the exact archive before extracting any files.
    let candidate = archive.or_else(|| {
        let path = app.path().download_dir().ok()?.join("122e33-[NFSH]CamToolKitV2.1.2.rar");
        path.is_file().then_some(path)
    });
    candidate.map(|path| camera_toolkit::import(&dir, &path)).transpose()
}

#[tauri::command(async)]
fn save_camera_settings(app: tauri::AppHandle, original: String, updated: String) -> CmdResult<()> {
    camera_toolkit::save(&camera_dir(&app)?, &original, &updated)
}

#[tauri::command]
async fn launch_camera_toolkit(app: tauri::AppHandle) -> CmdResult<()> {
    static LAUNCH_LOCK: Mutex<()> = Mutex::new(());
    let dir = camera_dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = LAUNCH_LOCK.try_lock().map_err(|_| "Camera Toolkit уже запускается")?;
        camera_toolkit::launch(&dir)
    })
    .await
    .map_err(err)?
}

// ------------------------------------------------------------- profiles

#[derive(Serialize)]
struct ProfileSummary {
    name: String,
    path: String,
}

fn profiles_root(app: &tauri::AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_data_dir().map_err(err)?.join("profiles"))
}

fn profiles_dir(app: &tauri::AppHandle, game_id: &str) -> CmdResult<PathBuf> {
    let dir = profiles_root(app)?.join(sanitize_file_name(game_id));
    fs::create_dir_all(&dir).map_err(err)?;
    Ok(dir)
}

fn sanitize_file_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_') { c } else { '_' })
        .collect()
}

fn profile_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("profile")
        .to_string()
}

#[tauri::command(async)]
fn list_profiles(app: tauri::AppHandle, game_id: String) -> CmdResult<Vec<ProfileSummary>> {
    let dir = profiles_dir(&app, &game_id)?;
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir).map_err(err)? {
        let path = entry.map_err(err)?.path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml") {
            out.push(ProfileSummary {
                name: profile_name(&path),
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[tauri::command(async)]
fn create_profile(app: tauri::AppHandle, game_id: String, game_path: String, name: String) -> CmdResult<ProfileSummary> {
    let name = name.trim();
    if name.is_empty() {
        return Err("пустое имя профиля".into());
    }
    let dir = profiles_dir(&app, &game_id)?;
    let path = dir.join(format!("{}.toml", sanitize_file_name(name)));
    if path.exists() {
        return Err("профиль с таким именем уже существует".into());
    }
    let profile = Profile {
        game: GameRef {
            id: game_id,
            path: PathBuf::from(game_path),
        },
        mods: Vec::new(),
    };
    profile.save(&path).map_err(err)?;
    Ok(ProfileSummary {
        name: profile_name(&path),
        path: path.to_string_lossy().into_owned(),
    })
}

/// Deletes a profile file — only `.toml`s inside our own profiles directory,
/// so a crafted path can't make this delete anything else.
#[tauri::command(async)]
fn delete_profile(app: tauri::AppHandle, path: String) -> CmdResult<()> {
    let root = fs::canonicalize(profiles_root(&app)?).map_err(err)?;
    let target = fs::canonicalize(&path).map_err(err)?;
    if !target.starts_with(&root) || target.extension().and_then(|e| e.to_str()) != Some("toml") {
        return Err("это не файл профиля".into());
    }
    fs::remove_file(&target).map_err(err)
}

// ------------------------------------------------------- mod info cache

/// What the profile screen shows about one `.fbmod`. Parsing reads the whole
/// file, so results are cached per path until its size/mtime change.
#[derive(Clone)]
struct ModInfo {
    name: Option<String>,
    version: Option<String>,
    category: Option<String>,
    description: Option<String>,
    asset_paths: Arc<Vec<String>>,
    parse_error: Option<String>,
}

type FileStamp = (u64, Option<SystemTime>);

#[derive(Default)]
struct ModInfoCache(Mutex<HashMap<PathBuf, (FileStamp, ModInfo)>>);

impl ModInfoCache {
    /// `None` if the file doesn't exist.
    fn get(&self, path: &Path) -> Option<ModInfo> {
        let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
        let stamp = (meta.len(), meta.modified().ok());
        if let Some((cached_stamp, info)) = self.0.lock().unwrap().get(path) {
            if *cached_stamp == stamp {
                return Some(info.clone());
            }
        }
        let info = match fbmod::parse(path) {
            Ok(m) => ModInfo {
                name: m.name,
                version: m.mod_version,
                category: m.category,
                description: m.description,
                asset_paths: Arc::new(m.asset_paths),
                parse_error: None,
            },
            Err(e) => ModInfo {
                name: None,
                version: None,
                category: None,
                description: None,
                asset_paths: Arc::new(Vec::new()),
                parse_error: Some(match e {
                    fbmod::FbModError::InvalidMagic => "не похоже на .fbmod (нет сигнатуры FROSTY)".to_string(),
                    other => other.to_string(),
                }),
            },
        };
        self.0.lock().unwrap().insert(path.to_path_buf(), (stamp, info.clone()));
        Some(info)
    }
}

// --------------------------------------------------------- profile view

#[derive(Serialize)]
struct ModView {
    index: usize,
    id: String,
    source: String,
    enabled: bool,
    order: u32,
    file_exists: bool,
    name: Option<String>,
    version: Option<String>,
    category: Option<String>,
    description: Option<String>,
    asset_count: usize,
    parse_error: Option<String>,
    conflicts_with: Vec<String>,
    overridden_assets: usize,
}

#[derive(Serialize)]
struct ProfileView {
    name: String,
    path: String,
    game: GameRef,
    mods: Vec<ModView>,
    fingerprint: String,
}

fn build_view(cache: &ModInfoCache, path: &Path, profile: Profile) -> ProfileView {
    let mut order: Vec<usize> = (0..profile.mods.len()).collect();
    order.sort_by_key(|&i| profile.mods[i].order);

    let infos: Vec<Option<ModInfo>> = profile.mods.iter().map(|m| cache.get(&m.source)).collect();
    let display_name = |i: usize| {
        infos[i]
            .as_ref()
            .and_then(|info| info.name.clone())
            .unwrap_or_else(|| profile.mods[i].id.clone())
    };

    // Conflicts among enabled mods only, in load order.
    let enabled: Vec<usize> = order.iter().copied().filter(|&i| profile.mods[i].enabled).collect();
    let asset_sets: Vec<Vec<String>> = enabled
        .iter()
        .map(|&i| infos[i].as_ref().map(|info| (*info.asset_paths).clone()).unwrap_or_default())
        .collect();
    let conflicts = modmgr_core::profile::analyze_conflicts(&asset_sets);
    let mut conflicts_by_index: HashMap<usize, (Vec<String>, usize)> = HashMap::new();
    for (pos, c) in conflicts.into_iter().enumerate() {
        let names = c.conflicts_with.iter().map(|&p| display_name(enabled[p])).collect();
        conflicts_by_index.insert(enabled[pos], (names, c.overridden_assets));
    }

    let mods = order
        .iter()
        .map(|&i| {
            let m: &ModEntry = &profile.mods[i];
            let info = infos[i].as_ref();
            let (conflicts_with, overridden_assets) = conflicts_by_index.remove(&i).unwrap_or_default();
            ModView {
                index: i,
                id: m.id.clone(),
                source: m.source.to_string_lossy().into_owned(),
                enabled: m.enabled,
                order: m.order,
                file_exists: info.is_some(),
                name: info.and_then(|x| x.name.clone()),
                version: info.and_then(|x| x.version.clone()),
                category: info.and_then(|x| x.category.clone()),
                description: info.and_then(|x| x.description.clone()),
                asset_count: info.map_or(0, |x| x.asset_paths.len()),
                parse_error: info.and_then(|x| x.parse_error.clone()),
                conflicts_with,
                overridden_assets,
            }
        })
        .collect();

    let fingerprint = applied::fingerprint(&profile.game.path, &profile.active_mods_in_order());
    ProfileView {
        name: profile_name(path),
        path: path.to_string_lossy().into_owned(),
        game: profile.game,
        mods,
        fingerprint,
    }
}

/// Loads the profile at `path`, applies `edit`, saves it if `edit` changed
/// anything, and returns the fresh view.
fn edit_profile(
    cache: &ModInfoCache,
    path: &str,
    edit: impl FnOnce(&mut Profile) -> CmdResult<()>,
) -> CmdResult<ProfileView> {
    let path = Path::new(path);
    let mut profile = Profile::load(path).map_err(err)?;
    let before = profile.clone();
    edit(&mut profile)?;
    if profile != before {
        profile.save(path).map_err(err)?;
    }
    Ok(build_view(cache, path, profile))
}

#[tauri::command(async)]
fn load_profile_view(cache: tauri::State<'_, ModInfoCache>, path: String) -> CmdResult<ProfileView> {
    edit_profile(&cache, &path, |_| Ok(()))
}

#[tauri::command(async)]
fn add_mods_to_profile(
    cache: tauri::State<'_, ModInfoCache>,
    path: String,
    fbmod_paths: Vec<String>,
) -> CmdResult<ProfileView> {
    // Validate everything first so a bad file in a multi-select adds nothing.
    let mut new_entries = Vec::new();
    for source in &fbmod_paths {
        let info = cache.get(Path::new(source)).ok_or_else(|| format!("файл не найден: {source}"))?;
        if let Some(e) = info.parse_error {
            return Err(format!("{source}: {e}"));
        }
        let fallback = Path::new(source)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("mod")
            .to_string();
        new_entries.push((PathBuf::from(source), info.name.unwrap_or(fallback)));
    }
    edit_profile(&cache, &path, |profile| {
        for (source, id) in new_entries {
            if profile.mods.iter().any(|m| m.source == source) {
                continue; // already in the profile
            }
            let order = profile.mods.iter().map(|m| m.order).max().map_or(0, |o| o + 1);
            profile.mods.push(ModEntry {
                id,
                source,
                enabled: true,
                order,
            });
        }
        Ok(())
    })
}

fn check_index(profile: &Profile, mod_index: usize) -> CmdResult<()> {
    if mod_index < profile.mods.len() {
        Ok(())
    } else {
        Err("некорректный индекс мода".into())
    }
}

#[tauri::command(async)]
fn remove_mod_from_profile(cache: tauri::State<'_, ModInfoCache>, path: String, mod_index: usize) -> CmdResult<ProfileView> {
    edit_profile(&cache, &path, |profile| {
        check_index(profile, mod_index)?;
        profile.mods.remove(mod_index);
        Ok(())
    })
}

#[tauri::command(async)]
fn set_mod_enabled(
    cache: tauri::State<'_, ModInfoCache>,
    path: String,
    mod_index: usize,
    enabled: bool,
) -> CmdResult<ProfileView> {
    edit_profile(&cache, &path, |profile| {
        check_index(profile, mod_index)?;
        profile.mods[mod_index].enabled = enabled;
        Ok(())
    })
}

/// Swaps `mod_index`'s load order with its neighbour in the given direction
/// (-1 = move earlier, 1 = move later), ranked by current `order`. Only the
/// two `order` values swap — array positions (and so every other mod's
/// `index`) stay put.
#[tauri::command(async)]
fn move_mod(cache: tauri::State<'_, ModInfoCache>, path: String, mod_index: usize, direction: i32) -> CmdResult<ProfileView> {
    edit_profile(&cache, &path, |profile| {
        check_index(profile, mod_index)?;
        let mut by_order: Vec<usize> = (0..profile.mods.len()).collect();
        by_order.sort_by_key(|&i| profile.mods[i].order);
        // Normalize first, so duplicate `order` values (hand-edited TOML)
        // can't make a swap a no-op.
        for (rank, &i) in by_order.iter().enumerate() {
            profile.mods[i].order = rank as u32;
        }
        let pos = by_order.iter().position(|&i| i == mod_index).expect("index checked");
        let neighbour = if direction < 0 { pos.checked_sub(1) } else { Some(pos + 1) };
        if let Some(&other) = neighbour.and_then(|p| by_order.get(p)) {
            let tmp = profile.mods[mod_index].order;
            profile.mods[mod_index].order = profile.mods[other].order;
            profile.mods[other].order = tmp;
        }
        Ok(())
    })
}

/// Moves `mod_index` to `position` in load order (drag-and-drop in the mods
/// panel); see `Profile::set_mod_position`.
#[tauri::command(async)]
fn set_mod_position(
    cache: tauri::State<'_, ModInfoCache>,
    path: String,
    mod_index: usize,
    position: usize,
) -> CmdResult<ProfileView> {
    edit_profile(&cache, &path, |profile| {
        check_index(profile, mod_index)?;
        profile.set_mod_position(mod_index, position);
        Ok(())
    })
}

// ---------------------------------------------------------------- apply

/// One apply/remove at a time: both rewrite the same `ModData`, and the
/// Oodle binding underneath isn't thread-safe (see `crates/oodle`).
static APPLY_LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
struct ApplyReport {
    skipped: bool,
    state: AppliedState,
}

#[derive(Serialize, Clone)]
struct ApplyProgress {
    stage: String,
    current: usize,
    total: usize,
    detail: Option<String>,
}

fn describe(p: InstallProgress<'_>) -> ApplyProgress {
    let (stage, current, total, detail) = match p {
        InstallProgress::ParsingMod { index, total, name } => ("Разбор модов", index, total, Some(name.to_string())),
        InstallProgress::LocatingAssets { assets } => {
            ("Поиск ассетов в файлах игры", 0, 0, Some(format!("{assets} ассет(ов)")))
        }
        InstallProgress::WritingSuperbundle { index, total, name } => {
            ("Запись супербандлов", index, total, Some(name.to_string()))
        }
        InstallProgress::WritingLayer => ("Запись мод-слоя", 0, 0, None),
        InstallProgress::LinkingGameFiles => ("Связывание файлов игры", 0, 0, None),
    };
    ApplyProgress {
        stage: stage.to_string(),
        current,
        total,
        detail,
    }
}

#[tauri::command]
async fn apply_profile(app: tauri::AppHandle, profile_path: String, force: bool) -> CmdResult<ApplyReport> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = APPLY_LOCK.try_lock().map_err(|_| "применение уже идёт")?;
        let _ = app.emit(
            "apply-progress",
            ApplyProgress {
                stage: "Подготовка".into(),
                current: 0,
                total: 0,
                detail: None,
            },
        );
        let path = Path::new(&profile_path);
        let profile = Profile::load(path).map_err(err)?;
        let outcome = applied::apply_profile(&profile, path, force, |p| {
            let _ = app.emit("apply-progress", describe(p));
        })
        .map_err(err)?;
        Ok(ApplyReport {
            skipped: outcome.skipped,
            state: outcome.state,
        })
    })
    .await
    .map_err(err)?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            // Let the webview load game artwork — from Steam's library cache
            // and nowhere else (see `game_art`).
            if let Some(root) = modmgr_core::steam::default_steam_root() {
                app.asset_protocol_scope()
                    .allow_directory(modmgr_core::steam::library_cache_dir(&root), true)?;
            }
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            Ok(())
        })
        .manage(ModInfoCache::default())
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            list_games,
            game_art,
            game_status,
            launch_game,
            load_camera_toolkit,
            save_camera_settings,
            launch_camera_toolkit,
            remove_mod_layer,
            list_profiles,
            create_profile,
            delete_profile,
            load_profile_view,
            add_mods_to_profile,
            remove_mod_from_profile,
            set_mod_enabled,
            move_mod,
            set_mod_position,
            apply_profile,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
