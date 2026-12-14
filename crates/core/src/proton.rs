//! Making a mod layer loadable under Proton: the `.toc` signature bypass.
//!
//! Every `toc`-format file the game reads (`layout.toc`, each superbundle's
//! `.toc`) carries a signature in its header, and the game quits ~9s into
//! startup — before opening any game data, exit code 0, no crash dump — if
//! one doesn't verify. A mod layer can't carry valid ones: [`crate::install`]
//! (like Frosty) rewrites those files and blanks the block. Frosty's answer
//! is `CryptBase.dll` in the game folder (`FrostyModSupport/ThirdParty`),
//! which hooks `BCryptVerifySignature`; on Windows the game picks it up over
//! the system DLL by the usual DLL search order.
//!
//! Under Proton it doesn't: `cryptbase` is one of Wine's builtin DLLs, and
//! Wine prefers its builtin over a native DLL next to the executable unless
//! told otherwise. So the bypass is dead and every modded launch dies, while
//! a vanilla one works. Verified on NFS Heat (2026-11-01): with
//! `-dataPath` the game dies on our layer — even an empty one — but loads
//! the same layer once `cryptbase` is overridden to `native,builtin`.
//!
//! [`ensure_signature_bypass`] sets that override per executable in the
//! game's Proton prefix registry (`user.reg`), so it applies to this game
//! only and doesn't depend on Steam launch options.

use std::fs;
use std::path::{Path, PathBuf};

/// The bypass DLL that has to sit next to the game's executable.
pub const SIGNATURE_BYPASS_DLL: &str = "CryptBase.dll";

/// The Wine DLL name the override is set for.
const OVERRIDE_DLL: &str = "cryptbase";

#[derive(Debug, thiserror::Error)]
pub enum BypassError {
    #[error(
        "в папке игры нет {SIGNATURE_BYPASS_DLL} — без него игра отвергает изменённые файлы и закрывается. \
         Положите туда CryptBase.dll из Frosty Mod Manager (ThirdParty/CryptBase.dll)"
    )]
    MissingDll,
    #[error(
        "Proton-префикс игры ещё не создан ({0}) — запустите игру один раз без модов"
    )]
    NoPrefix(PathBuf),
    #[error(
        "Proton-префикс игры сейчас используется (игра или EA App ещё не закрылись) — \
         подождите несколько секунд и попробуйте снова"
    )]
    PrefixBusy,
    #[error("неизвестна игра {0}")]
    UnknownGame(String),
    #[error("ошибка ввода-вывода ({path}): {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BypassOutcome {
    /// The override was already in place.
    AlreadySet,
    /// The override was just written.
    Added,
}

/// The Proton prefix Steam keeps for `app_id`:
/// `<library>/steamapps/compatdata/<app_id>/pfx`, where `game_root` is
/// `<library>/steamapps/common/<install dir>`.
pub fn compat_prefix(game_root: &Path, app_id: &str) -> Option<PathBuf> {
    let steamapps = game_root.parent()?.parent()?;
    Some(steamapps.join("compatdata").join(app_id).join("pfx"))
}

/// Makes sure a modded launch of `app_id` will load Frosty's
/// `CryptBase.dll` (see the module docs). Idempotent; only touches
/// `user.reg` when the override is missing.
pub fn ensure_signature_bypass(game_root: &Path, app_id: &str) -> Result<BypassOutcome, BypassError> {
    let exe = crate::frostbite_games::main_executable(app_id)
        .ok_or_else(|| BypassError::UnknownGame(app_id.to_string()))?;
    if !game_root.join(SIGNATURE_BYPASS_DLL).is_file() {
        return Err(BypassError::MissingDll);
    }
    let prefix = compat_prefix(game_root, app_id).ok_or_else(|| BypassError::NoPrefix(game_root.to_path_buf()))?;
    let user_reg = prefix.join("user.reg");
    if !user_reg.is_file() {
        return Err(BypassError::NoPrefix(prefix));
    }
    let io = |source| BypassError::Io { path: user_reg.clone(), source };
    let current = fs::read_to_string(&user_reg).map_err(io)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let Some(updated) = with_native_dll_override(&current, exe, OVERRIDE_DLL, now) else {
        return Ok(BypassOutcome::AlreadySet);
    };
    // A running wineserver holds the registry in memory and writes it back
    // over `user.reg` later, which would silently drop the edit.
    if prefix_in_use(&prefix) {
        return Err(BypassError::PrefixBusy);
    }
    let tmp = user_reg.with_extension("reg.modmgr-tmp");
    fs::write(&tmp, updated).map_err(io)?;
    fs::rename(&tmp, &user_reg).map_err(io)?;
    Ok(BypassOutcome::Added)
}

/// Whether any process runs with `WINEPREFIX` set to `prefix` — Proton
/// exports it to everything it starts, wineserver included.
fn prefix_in_use(prefix: &Path) -> bool {
    let canonical = prefix.canonicalize().unwrap_or_else(|_| prefix.to_path_buf());
    let wanted: Vec<Vec<u8>> = [prefix.to_path_buf(), canonical]
        .iter()
        .map(|p| {
            let mut v = b"WINEPREFIX=".to_vec();
            v.extend_from_slice(p.as_os_str().as_encoded_bytes());
            v
        })
        .collect();
    let Ok(entries) = fs::read_dir("/proc") else { return false };
    entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit())))
        .filter_map(|e| fs::read(e.path().join("environ")).ok())
        .any(|environ| {
            environ.split(|&b| b == 0).any(|var| {
                let var = var.strip_suffix(b"/").unwrap_or(var);
                wanted.iter().any(|w| w.as_slice() == var)
            })
        })
}

/// `reg` (the text of a Wine `user.reg`) with `dll` overridden to
/// `native,builtin` for executable `exe`, or `None` if it already is
/// native-first. Key and value names compare case-insensitively, as in the
/// Windows registry.
fn with_native_dll_override(reg: &str, exe: &str, dll: &str, now: u64) -> Option<String> {
    let header = format!("[Software\\\\Wine\\\\AppDefaults\\\\{exe}\\\\DllOverrides]");
    let header_lc = header.to_lowercase();
    let value_line = format!("\"{dll}\"=\"native,builtin\"");
    let value_prefix_lc = format!("\"{}\"=", dll.to_lowercase());

    let lines: Vec<&str> = reg.lines().collect();
    let Some(key_at) = lines.iter().position(|l| l.to_lowercase().starts_with(&header_lc)) else {
        let mut out = reg.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("\n{header} {now}\n{value_line}\n"));
        return Some(out);
    };

    let body_end = lines[key_at + 1..]
        .iter()
        .position(|l| l.starts_with('['))
        .map_or(lines.len(), |i| key_at + 1 + i);
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match (key_at + 1..body_end).find(|&i| lines[i].to_lowercase().starts_with(&value_prefix_lc)) {
        Some(i) => {
            let value = lines[i][value_prefix_lc.len()..].trim().to_lowercase();
            if value.starts_with("\"n") {
                return None;
            }
            out[i] = value_line;
        }
        None => {
            // After the key's `#time=` metadata line, if it has one.
            let insert_at = if lines.get(key_at + 1).is_some_and(|l| l.starts_with("#time=")) {
                key_at + 2
            } else {
                key_at + 1
            };
            out.insert(insert_at, value_line);
        }
    }
    let mut text = out.join("\n");
    if reg.ends_with('\n') {
        text.push('\n');
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const REG: &str = "WINE REGISTRY Version 2\n;; All keys relative to \\\\User\\\\S-1-5-21-0-0-0-1000\n\n\
[Software\\\\Wine\\\\AppDefaults\\\\Avengers.exe\\\\DllOverrides] 1788504968\n#time=1dd3c3a76abbc12\n\"atiadlxx\"=\"builtin\"\n\n\
[Software\\\\Wine\\\\DllOverrides] 1788504968\n#time=1dd3c3a76aaa1f6\n\"d3d11\"=\"native\"\n";

    #[test]
    fn appends_a_new_app_key_when_missing() {
        let out = with_native_dll_override(REG, "NeedForSpeedHeat.exe", "cryptbase", 42).unwrap();
        assert!(out.starts_with(REG));
        assert!(out.ends_with(
            "\n[Software\\\\Wine\\\\AppDefaults\\\\NeedForSpeedHeat.exe\\\\DllOverrides] 42\n\"cryptbase\"=\"native,builtin\"\n"
        ));
        // Idempotent.
        assert_eq!(with_native_dll_override(&out, "NeedForSpeedHeat.exe", "cryptbase", 43), None);
    }

    #[test]
    fn adds_value_into_an_existing_key_case_insensitively() {
        let out = with_native_dll_override(REG, "avengers.EXE", "cryptbase", 42).unwrap();
        assert!(out.contains(
            "DllOverrides] 1788504968\n#time=1dd3c3a76abbc12\n\"cryptbase\"=\"native,builtin\"\n\"atiadlxx\"=\"builtin\"\n"
        ));
        assert_eq!(out.lines().count(), REG.lines().count() + 1);
        // The global key is untouched.
        assert!(out.contains("[Software\\\\Wine\\\\DllOverrides] 1788504968\n#time=1dd3c3a76aaa1f6\n\"d3d11\"=\"native\"\n"));
    }

    #[test]
    fn replaces_a_builtin_first_value_and_keeps_a_native_first_one() {
        let reg = "[Software\\\\Wine\\\\AppDefaults\\\\Game.exe\\\\DllOverrides] 1\n\"CryptBase\"=\"builtin\"\n";
        let out = with_native_dll_override(reg, "Game.exe", "cryptbase", 2).unwrap();
        assert_eq!(out, "[Software\\\\Wine\\\\AppDefaults\\\\Game.exe\\\\DllOverrides] 1\n\"cryptbase\"=\"native,builtin\"\n");
        let reg = "[Software\\\\Wine\\\\AppDefaults\\\\Game.exe\\\\DllOverrides] 1\n\"cryptbase\"=\"n,b\"\n";
        assert_eq!(with_native_dll_override(reg, "Game.exe", "cryptbase", 2), None);
    }

    #[test]
    fn compat_prefix_is_beside_common() {
        let root = Path::new("/lib/steamapps/common/Need for Speed Heat");
        assert_eq!(
            compat_prefix(root, "1222680").unwrap(),
            Path::new("/lib/steamapps/compatdata/1222680/pfx")
        );
    }

    #[test]
    fn ensure_writes_once_then_reports_already_set() {
        let lib = tempfile::tempdir().unwrap();
        let root = lib.path().join("steamapps/common/Need for Speed Heat");
        let prefix = lib.path().join("steamapps/compatdata/1222680/pfx");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&prefix).unwrap();

        assert!(matches!(ensure_signature_bypass(&root, "1222680"), Err(BypassError::MissingDll)));
        fs::write(root.join(SIGNATURE_BYPASS_DLL), b"MZ").unwrap();
        assert!(matches!(ensure_signature_bypass(&root, "1222680"), Err(BypassError::NoPrefix(_))));
        fs::write(prefix.join("user.reg"), REG).unwrap();

        assert_eq!(ensure_signature_bypass(&root, "1222680").unwrap(), BypassOutcome::Added);
        let reg = fs::read_to_string(prefix.join("user.reg")).unwrap();
        assert!(reg.contains("\\\\NeedForSpeedHeat.exe\\\\DllOverrides]"));
        assert_eq!(ensure_signature_bypass(&root, "1222680").unwrap(), BypassOutcome::AlreadySet);
        assert!(matches!(ensure_signature_bypass(&root, "570"), Err(BypassError::UnknownGame(_))));
    }
}
