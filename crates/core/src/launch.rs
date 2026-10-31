//! Launching a game through Steam — with or without the mod layer — and
//! telling whether it is already running.
//!
//! The mod layer is only read when the game is started with
//! `-dataPath ModData/Default` (see [`crate::install`]'s module docs and
//! `docs/ROADMAP.md`'s 2026-09-24 entry: without it the game reads vanilla
//! `Patch/` and never touches `ModData`). So "launch with mods" and "launch
//! vanilla" are the same Steam launch, differing only in that argument —
//! nothing on disk has to change to switch between them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Extra game arguments that make the game read the mod layer the
/// install-engine writes to `ModData/Default`. Relative to the game's
/// working directory, which Steam sets to the install folder.
pub const MOD_LAYER_ARGS: [&str; 2] = ["-dataPath", "ModData/Default"];

#[derive(Debug, thiserror::Error)]
pub enum LaunchError {
    #[error("failed to start {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },
}

/// Which way of reaching Steam [`launch_via_steam`] would use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamLauncher {
    /// A `steam` executable on `PATH`: `steam -applaunch <id> <args…>`.
    /// Hands the request to an already running client, or starts one.
    Binary(PathBuf),
    /// No `steam` on `PATH` (e.g. Flatpak Steam): the
    /// `steam://run/<id>//<args>/` URI through `xdg-open`.
    Uri,
}

fn find_in_path(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(program))
        .find(|candidate| candidate.is_file())
}

pub fn steam_launcher() -> SteamLauncher {
    find_in_path("steam").map_or(SteamLauncher::Uri, SteamLauncher::Binary)
}

/// The command that launches Steam app `app_id` with `game_args` passed
/// through to the game. Separate from [`launch_via_steam`] so it can be
/// inspected/tested without starting anything.
pub fn steam_launch_command(launcher: &SteamLauncher, app_id: &str, game_args: &[&str]) -> Command {
    match launcher {
        SteamLauncher::Binary(steam) => {
            let mut cmd = Command::new(steam);
            cmd.arg("-applaunch").arg(app_id).args(game_args);
            cmd
        }
        SteamLauncher::Uri => {
            let mut cmd = Command::new("xdg-open");
            // `steam://run/<id>//<args>/` — Steam's documented form for
            // passing launch arguments through the URI handler.
            let uri = if game_args.is_empty() {
                format!("steam://rungameid/{app_id}")
            } else {
                format!("steam://run/{app_id}//{}/", game_args.join(" "))
            };
            cmd.arg(uri);
            cmd
        }
    }
}

/// Starts the game through Steam and returns without waiting for it.
/// `with_mods` adds [`MOD_LAYER_ARGS`]; without it the game runs vanilla
/// regardless of what's in `ModData`.
///
/// The spawned process gets its own process group and no stdio, so a Steam
/// client that this call happens to start doesn't die with (or write into)
/// the caller; a background thread reaps it so it doesn't linger as a zombie.
pub fn launch_via_steam(app_id: &str, with_mods: bool) -> Result<(), LaunchError> {
    use std::os::unix::process::CommandExt;

    let args: &[&str] = if with_mods { &MOD_LAYER_ARGS } else { &[] };
    let mut cmd = steam_launch_command(&steam_launcher(), app_id, args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let program = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd.spawn().map_err(|source| LaunchError::Spawn { program, source })?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Lowercased file names of the `.exe`s directly in `game_root` — the
/// game's own executables (e.g. `needforspeedheat.exe`).
fn game_executables(game_root: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(game_root) else { return Vec::new() };
    entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_lowercase))
        .filter(|name| name.ends_with(".exe"))
        .collect()
}

/// Whether one process's argv (as NUL-separated `/proc/<pid>/cmdline`)
/// names one of `exes`. Under Proton the game shows up with a Windows-style
/// path (`Z:\…\Game.exe`), and Steam's wrappers (`reaper`, `proton
/// waitforexitandrun …`) carry the Unix path as a later argument — so every
/// argument is checked, by its last path component, case-insensitively.
fn cmdline_names_any(cmdline: &[u8], exes: &[String]) -> bool {
    cmdline
        .split(|&b| b == 0)
        .filter(|arg| !arg.is_empty())
        .any(|arg| {
            let arg = String::from_utf8_lossy(arg).to_lowercase();
            let last = arg.rsplit(['/', '\\']).next().unwrap_or(&arg);
            exes.iter().any(|exe| exe == last)
        })
}

/// PIDs of running processes that are (or wrap) one of the game's own
/// executables. Used to refuse rewriting the mod layer under a running
/// game, which has those files open.
pub fn running_game_processes(game_root: &Path) -> Vec<u32> {
    let exes = game_executables(game_root);
    if exes.is_empty() {
        return Vec::new();
    }
    let own_pid = std::process::id();
    let Ok(proc_entries) = fs::read_dir("/proc") else { return Vec::new() };
    proc_entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()))
        .filter(|&pid| pid != own_pid)
        .filter(|pid| {
            fs::read(Path::new("/proc").join(pid.to_string()).join("cmdline"))
                .is_ok_and(|cmdline| cmdline_names_any(&cmdline, &exes))
        })
        .collect()
}

pub fn is_game_running(game_root: &Path) -> bool {
    !running_game_processes(game_root).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

fn command_line(cmd: &Command) -> Vec<String> {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(OsStr::to_string_lossy)
        .map(|s| s.into_owned())
        .collect()
}

    #[test]
    fn binary_launch_passes_mod_layer_args_through_applaunch() {
        let cmd = steam_launch_command(&SteamLauncher::Binary("/usr/bin/steam".into()), "1222680", &MOD_LAYER_ARGS);
        assert_eq!(
            command_line(&cmd),
            ["/usr/bin/steam", "-applaunch", "1222680", "-dataPath", "ModData/Default"]
        );
    }

    #[test]
    fn uri_launch_encodes_args_in_run_uri_and_plain_launch_uses_rungameid() {
        let cmd = steam_launch_command(&SteamLauncher::Uri, "1222680", &MOD_LAYER_ARGS);
        assert_eq!(
            command_line(&cmd),
            ["xdg-open", "steam://run/1222680//-dataPath ModData/Default/"]
        );
        let cmd = steam_launch_command(&SteamLauncher::Uri, "1222680", &[]);
        assert_eq!(command_line(&cmd), ["xdg-open", "steam://rungameid/1222680"]);
    }

    #[test]
    fn detects_game_exe_in_proton_and_wrapper_cmdlines() {
        let exes = vec!["needforspeedheat.exe".to_string()];
        let wine = b"Z:\\home\\u\\steamapps\\common\\Need for Speed Heat\\NeedForSpeedHeat.exe\0-dataPath\0ModData/Default\0";
        assert!(cmdline_names_any(wine, &exes));
        let proton = b"python3\0/x/proton\0waitforexitandrun\0/home/u/Need for Speed Heat/NeedForSpeedHeat.exe\0";
        assert!(cmdline_names_any(proton, &exes));
        let trial = b"/home/u/Need for Speed Heat/NeedForSpeedHeatTrial.exe\0";
        assert!(!cmdline_names_any(trial, &exes));
        let steam = b"/usr/bin/steam\0-applaunch\x001222680\0";
        assert!(!cmdline_names_any(steam, &exes));
    }

    #[test]
    fn finds_game_executables_case_insensitively_top_level_only() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("Game.EXE"), b"").unwrap();
        fs::write(dir.path().join("readme.txt"), b"").unwrap();
        fs::create_dir(dir.path().join("__Installer")).unwrap();
        fs::write(dir.path().join("__Installer/setup.exe"), b"").unwrap();
        assert_eq!(game_executables(dir.path()), ["game.exe"]);
        assert!(!is_game_running(dir.path()));
    }
}
