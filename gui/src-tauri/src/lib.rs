use modmgr_core::profile::{GameRef, ModEntry, Profile};
use modmgr_core::steam::SteamGame;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::Manager;

#[tauri::command]
fn list_games() -> Result<Vec<SteamGame>, String> {
    let steam_root =
        modmgr_core::steam::default_steam_root().ok_or("Steam installation not found")?;
    let games =
        modmgr_core::steam::list_installed_games(&steam_root).map_err(|e| e.to_string())?;
    Ok(modmgr_core::frostbite_games::filter_frostbite_games(games))
}

#[derive(Serialize)]
struct ProfileSummary {
    name: String,
    path: String,
}

fn profiles_dir(app: &tauri::AppHandle, game_id: &str) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("profiles")
        .join(game_id);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn sanitize_file_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[tauri::command]
fn list_profiles(app: tauri::AppHandle, game_id: String) -> Result<Vec<ProfileSummary>, String> {
    let dir = profiles_dir(&app, &game_id)?;
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.extension().and_then(|e| e.to_str()) == Some("toml") {
            let name = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("profile")
                .to_string();
            out.push(ProfileSummary {
                name,
                path: path.to_string_lossy().into_owned(),
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

#[tauri::command]
fn create_profile(
    app: tauri::AppHandle,
    game_id: String,
    game_path: String,
    name: String,
) -> Result<ProfileSummary, String> {
    let dir = profiles_dir(&app, &game_id)?;
    let path = dir.join(format!("{}.toml", sanitize_file_name(&name)));
    if path.exists() {
        return Err("профиль с таким именем уже существует".to_string());
    }
    let profile = Profile {
        game: GameRef {
            id: game_id,
            path: PathBuf::from(game_path),
        },
        mods: Vec::new(),
    };
    profile.save(&path).map_err(|e| e.to_string())?;
    Ok(ProfileSummary {
        name,
        path: path.to_string_lossy().into_owned(),
    })
}

#[tauri::command]
fn load_profile(path: String) -> Result<Profile, String> {
    Profile::load(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn add_mod_to_profile(path: String, fbmod_path: String) -> Result<Profile, String> {
    let mut profile = Profile::load(&path).map_err(|e| e.to_string())?;
    let manifest = modmgr_core::fbmod::parse(&fbmod_path).map_err(|e| e.to_string())?;
    let fallback_id = Path::new(&fbmod_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("mod")
        .to_string();
    let next_order = profile.mods.iter().map(|m| m.order).max().map_or(0, |o| o + 1);
    profile.mods.push(ModEntry {
        id: manifest.name.unwrap_or(fallback_id),
        source: PathBuf::from(fbmod_path),
        enabled: true,
        order: next_order,
    });
    profile.save(&path).map_err(|e| e.to_string())?;
    Ok(profile)
}

#[tauri::command]
fn remove_mod_from_profile(path: String, mod_index: usize) -> Result<Profile, String> {
    let mut profile = Profile::load(&path).map_err(|e| e.to_string())?;
    if mod_index >= profile.mods.len() {
        return Err("некорректный индекс мода".to_string());
    }
    profile.mods.remove(mod_index);
    profile.save(&path).map_err(|e| e.to_string())?;
    Ok(profile)
}

#[tauri::command]
fn set_mod_enabled(path: String, mod_index: usize, enabled: bool) -> Result<Profile, String> {
    let mut profile = Profile::load(&path).map_err(|e| e.to_string())?;
    let entry = profile
        .mods
        .get_mut(mod_index)
        .ok_or("некорректный индекс мода")?;
    entry.enabled = enabled;
    profile.save(&path).map_err(|e| e.to_string())?;
    Ok(profile)
}

/// Swaps `mod_index`'s load order with its neighbour in the given direction
/// (-1 = move earlier, 1 = move later), ranked by current `order`.
#[tauri::command]
fn move_mod(path: String, mod_index: usize, direction: i32) -> Result<Profile, String> {
    let mut profile = Profile::load(&path).map_err(|e| e.to_string())?;
    if mod_index >= profile.mods.len() {
        return Err("некорректный индекс мода".to_string());
    }
    let mut by_order: Vec<usize> = (0..profile.mods.len()).collect();
    by_order.sort_by_key(|&i| profile.mods[i].order);
    let pos = by_order
        .iter()
        .position(|&i| i == mod_index)
        .expect("mod_index is in range");
    let neighbour_pos = if direction < 0 {
        pos.checked_sub(1)
    } else {
        Some(pos + 1)
    };
    if let Some(neighbour_pos) = neighbour_pos {
        if let Some(&neighbour_idx) = by_order.get(neighbour_pos) {
            profile.mods.swap(mod_index, neighbour_idx);
            let tmp = profile.mods[mod_index].order;
            profile.mods[mod_index].order = profile.mods[neighbour_idx].order;
            profile.mods[neighbour_idx].order = tmp;
        }
    }
    profile.save(&path).map_err(|e| e.to_string())?;
    Ok(profile)
}

/// Launches the game through Steam's `rungameid` URI, i.e. the normal Steam
/// launch path. Mods aren't actually applied yet — see `docs/ROADMAP.md`
/// phase 1 (install-engine not implemented) — this only launches the base
/// game.
#[tauri::command]
fn launch_game(app_id: String) -> Result<(), String> {
    std::process::Command::new("xdg-open")
        .arg(format!("steam://rungameid/{app_id}"))
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            Ok(())
        })
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            list_games,
            list_profiles,
            create_profile,
            load_profile,
            add_mod_to_profile,
            remove_mod_from_profile,
            set_mod_enabled,
            move_mod,
            launch_game,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
