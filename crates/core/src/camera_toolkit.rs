//! Local Camera Toolkit 2.1.2 integration for Steam NFS Heat.
//! The author's files stay in the user's data directory, outside ModData.
use crate::{launch, proton, steam};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const APP_ID: &str = "1222680";
const EXE: &str = "CamToolKitV2.exe";
const DLL: &str = "CamToolKitV2.dll";
const INI: &str = "CamToolKitV2.ini";
const ARCHIVE_HASH: &str = "de42d65429fad5a0947ee4576f0bb44168500e9ab7cc1b7bc983030ff8af47ad";
const EXE_HASH: &str = "3547dbdcc5b23cc3a86f34b149bf5f6e162bc45c5ccfb678f4b09e0e917c1aff";
const DLL_HASH: &str = "dcb62bd35efc20ebe8795e51c5171b230dc22e47e1a67ba06958b3d1a6ceef89";

fn io_error(e: std::io::Error) -> String {
    format!("Camera Toolkit: {e}")
}

fn verify(path: &Path, hash: &str) -> Result<(), String> {
    let meta = path.symlink_metadata().map_err(io_error)?;
    if !meta.is_file()
        || meta.len() > 1024 * 1024
        || format!("{:x}", Sha256::digest(fs::read(path).map_err(io_error)?)) != hash
    {
        return Err(format!(
            "Файл {} не соответствует Camera Toolkit 2.1.2",
            path.display()
        ));
    }
    Ok(())
}

pub fn load(dir: &Path) -> Result<String, String> {
    verify(&dir.join(EXE), EXE_HASH)?;
    verify(&dir.join(DLL), DLL_HASH)?;
    let ini = dir.join(INI);
    let meta = ini.symlink_metadata().map_err(io_error)?;
    if !meta.is_file() || meta.len() > 65536 {
        return Err("Некорректный CamToolKitV2.ini".into());
    }
    fs::read_to_string(ini).map_err(io_error)
}

/// Extract only the three known files from a verified local copy. Publish
/// the directory together, so a failed import never leaves a partial install.
pub fn import(dir: &Path, archive: &Path) -> Result<String, String> {
    let parent = dir.parent().ok_or("Не задана папка Camera Toolkit")?;
    fs::create_dir_all(parent).map_err(io_error)?;
    let stage = tempfile::tempdir_in(parent).map_err(io_error)?;
    let rar = stage.path().join("toolkit.rar");
    if !archive.is_file() || archive.metadata().map_err(io_error)?.len() != 436817 {
        return Err("Выберите исходный RAR-архив Camera Toolkit 2.1.2 для NFS Heat".into());
    }
    fs::copy(archive, &rar).map_err(io_error)?;
    verify(&rar, ARCHIVE_HASH)?;
    let target = stage.path().join("CamToolKitV2");
    fs::create_dir(&target).map_err(io_error)?;
    let status = Command::new("unrar")
        .current_dir(&target)
        .args(["e", "-cfg-", "-inul", "-p-", "-o-"])
        .arg(&rar)
        .args([EXE, DLL, INI].map(|name| format!("CamToolKitV2/{name}")))
        .stdin(Stdio::null())
        .status()
        .map_err(|e| format!("Для импорта RAR нужен unrar: {e}"))?;
    if !status.success() {
        return Err(format!("Не удалось распаковать архив ({status})"));
    }
    let settings = load(&target)?;
    fs::rename(target, dir).map_err(io_error)?;
    Ok(settings)
}

pub fn save(dir: &Path, original: &str, updated: &str) -> Result<(), String> {
    if updated.is_empty() || updated.len() > 65536 || updated.contains('\0') {
        return Err("Некорректный CamToolKitV2.ini".into());
    }
    if load(dir)? != original {
        return Err("Настройки изменились на диске. Откройте Camera Toolkit заново.".into());
    }
    let temp = tempfile::NamedTempFile::new_in(dir).map_err(io_error)?;
    fs::write(temp.path(), updated).map_err(io_error)?;
    temp.persist(dir.join(INI)).map_err(|e| io_error(e.error))?;
    Ok(())
}

// Proton records its fonts and library directories in config_info when
// creating/updating a prefix. Never use an unrelated system Wine or select
// a different Proton by version number.
fn proton_path(info: &str) -> Option<PathBuf> {
    let lib = Path::new(info.lines().nth(2)?);
    if !lib.is_absolute() || !lib.ends_with("files/lib") {
        return None;
    }
    Some(lib.parent()?.parent()?.join("proton"))
}

// AppRun sets PYTHONHOME to its own usr/ even though it doesn't ship
// Python. Proton is a host Python script and fails before starting Wine
// if it tries to import the standard library from the mounted AppImage.
fn host_environment(cmd: &mut Command, app_dir: &Path) {
    cmd.env_remove("PYTHONHOME").env_remove("PYTHONPATH");
    for key in ["PATH", "LD_LIBRARY_PATH"] {
        if let Some(paths) = std::env::var_os(key) {
            let host = std::env::split_paths(&paths)
                .filter(|p| !p.as_os_str().is_empty() && !p.starts_with(app_dir));
            if let Ok(value) = std::env::join_paths(host) {
                if value.is_empty() {
                    cmd.env_remove(key);
                } else {
                    cmd.env(key, value);
                }
            }
        }
    }
}

fn launch_command(dir: &Path, game: &Path, steam_root: &Path) -> Result<Command, String> {
    let prefix = proton::compat_prefix(game, APP_ID).ok_or("Не найден префикс NFS Heat")?;
    let compat = prefix.parent().unwrap();
    let info = fs::read_to_string(compat.join("config_info")).map_err(io_error)?;
    let proton = proton_path(&info)
        .filter(|p| p.is_file())
        .ok_or("Не удалось определить версию Proton для NFS Heat")?;
    let mut cmd = Command::new(proton);
    if let Some(app_dir) = std::env::var_os("APPDIR") {
        host_environment(&mut cmd, Path::new(&app_dir));
    }
    cmd.current_dir(dir)
        .env("STEAM_COMPAT_DATA_PATH", compat)
        .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", steam_root)
        .env("SteamAppId", APP_ID)
        .env("SteamGameId", APP_ID)
        .env("WINEDEBUG", "err+all")
        .arg("runinprefix")
        .arg(dir.join(EXE))
        .stdin(Stdio::null())
        .stdout(Stdio::null());
    Ok(cmd)
}

pub fn launch(dir: &Path) -> Result<(), String> {
    let steam_root = steam::default_steam_root().ok_or("Steam не найден")?;
    let game = steam::list_installed_games(&steam_root)
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|g| g.app_id == APP_ID)
        .ok_or("NFS Heat не найдена в Steam")?;
    if !launch::is_game_running(&game.install_dir) {
        return Err("Сначала запустите NFS Heat и дождитесь загрузки игры".into());
    }
    load(dir)?;
    let output = launch_command(dir, &game.install_dir, &steam_root)?
        .output()
        .map_err(io_error)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty() && !line.trim().starts_with('<'))
            .unwrap_or("Проверьте, что NFS Heat полностью загрузилась.")
            .chars()
            .take(400)
            .collect::<String>();
        return Err(format!(
            "Ошибка запуска Camera Toolkit через Proton ({}).\n{detail}",
            output.status
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appimage_does_not_redirect_protons_python_to_the_bundle() {
        let mut cmd = Command::new("python3");
        let app_dir = Path::new("/tmp/.mount_EA ModTest");
        cmd.env("PYTHONHOME", app_dir.join("usr"))
            .env("PYTHONPATH", app_dir.join("usr/share/pyshared"));
        host_environment(&mut cmd, app_dir);
        let output = cmd.args(["-c", "import encodings, os; assert 'PYTHONHOME' not in os.environ and 'PYTHONPATH' not in os.environ"])
            .output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn uses_games_proton_and_prefix_even_on_another_drive() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let game = root.join("other library/steamapps/common/Need for Speed Heat");
        let compat = root.join("other library/steamapps/compatdata/1222680");
        let proton = root.join("steam/steamapps/common/Proton 11.0");
        let dir = root.join("Мои инструменты/CamToolKitV2");
        fs::create_dir_all(&compat).unwrap();
        fs::create_dir_all(&proton).unwrap();
        fs::write(proton.join("proton"), "").unwrap();
        fs::write(
            compat.join("config_info"),
            format!("11.0-100\nfonts\n{}/files/lib/\n", proton.display()),
        )
        .unwrap();
        let cmd = launch_command(&dir, &game, root).unwrap();
        assert_eq!(cmd.get_program(), proton.join("proton"));
        assert_eq!(cmd.get_current_dir(), Some(dir.as_path()));
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            ["runinprefix".as_ref(), dir.join(EXE).as_os_str()]
        );
        assert!(cmd.get_envs().any(
            |(key, value)| key == "STEAM_COMPAT_DATA_PATH" && value == Some(compat.as_os_str())
        ));
        assert_eq!(proton_path("version\nfonts\nrelative/files/lib/"), None);
        assert_eq!(proton_path("version\nfonts\n/tmp/elsewhere"), None);
    }

    #[test]
    fn rejects_other_archives_before_unpacking() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("CamToolKitV2");
        let archive = temp.path().join("test.rar");
        fs::write(&archive, vec![0; 436817]).unwrap();
        assert!(import(&dir, &archive).unwrap_err().contains("2.1.2"));
        assert!(!dir.exists());
    }

    #[test]
    #[ignore = "set CAMERA_TOOLKIT_RAR to a local 2.1.2 archive"]
    fn imports_user_archive_and_preserves_local_edits() {
        let archive = PathBuf::from(std::env::var_os("CAMERA_TOOLKIT_RAR").unwrap());
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("Мои инструменты/CamToolKitV2");
        let ini = import(&dir, &archive).unwrap();
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        assert!(ini.contains("ToggleUI = 112"));
        let edited = ini.replace("ToggleUI = 112", "ToggleUI = 115");
        save(&dir, &ini, &edited).unwrap();
        assert!(save(&dir, &ini, &ini).is_err());
        assert!(import(&dir, &archive).is_err());
        assert_eq!(load(&dir).unwrap(), edited);
        fs::write(dir.join(DLL), b"changed").unwrap();
        assert!(load(&dir).is_err());
    }
}
