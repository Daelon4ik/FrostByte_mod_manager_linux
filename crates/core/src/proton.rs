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
//! We don't depend on Frosty: `cryptbase/cryptbase.c` is our own proxy DLL
//! with the same effect (forwards cryptbase's exports to the real DLL and
//! makes `BCryptVerifySignature` always succeed), built by `build.rs` and
//! embedded here. [`ensure_signature_bypass`] puts it next to the game
//! executable — keeping a foreign `CryptBase.dll` (Frosty's works too) —
//! and sets the override per executable in the game's Proton prefix
//! registry (`user.reg`), so it applies to this game only and doesn't
//! depend on Steam launch options.

use std::fs;
use std::path::{Path, PathBuf};

/// The bypass DLL that has to sit next to the game's executable.
pub const SIGNATURE_BYPASS_DLL: &str = "CryptBase.dll";

/// Our bypass DLL, built from `cryptbase/cryptbase.c` by `build.rs`.
pub const BUNDLED_BYPASS_DLL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/CryptBase.dll"));

/// Marker compiled into every version of our DLL (`modmgr-cryptbase-v1`, ...),
/// which tells it from someone else's.
const BUNDLED_MARKER: &[u8] = b"modmgr-cryptbase-v";

/// The Wine DLL name the override is set for.
const OVERRIDE_DLL: &str = "cryptbase";

#[derive(Debug, thiserror::Error)]
pub enum BypassError {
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

/// What [`ensure_signature_bypass`] had to change; all `false` when the
/// bypass was already in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BypassOutcome {
    /// Our `CryptBase.dll` was written into the game folder (it was missing
    /// or an older version of ours).
    pub dll_installed: bool,
    /// The `cryptbase` override was written into the prefix.
    pub override_added: bool,
}

/// Puts our DLL at `path` unless it is already there or the file there is
/// someone else's bypass DLL. Returns whether it wrote the file.
fn install_bypass_dll(path: &Path) -> Result<bool, BypassError> {
    let io = |source| BypassError::Io { path: path.to_path_buf(), source };
    match fs::read(path) {
        Ok(existing) if existing == BUNDLED_BYPASS_DLL => return Ok(false),
        Ok(existing) if !contains(&existing, BUNDLED_MARKER) => return Ok(false),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let tmp = path.with_extension("dll.modmgr-tmp");
    fs::write(&tmp, BUNDLED_BYPASS_DLL).map_err(io)?;
    fs::rename(&tmp, path).map_err(io)?;
    Ok(true)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// The Proton prefix Steam keeps for `app_id`:
/// `<library>/steamapps/compatdata/<app_id>/pfx`, where `game_root` is
/// `<library>/steamapps/common/<install dir>`.
pub fn compat_prefix(game_root: &Path, app_id: &str) -> Option<PathBuf> {
    let steamapps = game_root.parent()?.parent()?;
    Some(steamapps.join("compatdata").join(app_id).join("pfx"))
}

/// Makes sure a modded launch of `app_id` will load a `CryptBase.dll`
/// bypass (see the module docs). Idempotent: writes the DLL only when it is
/// missing or an outdated copy of ours, and `user.reg` only when the
/// override is missing.
pub fn ensure_signature_bypass(game_root: &Path, app_id: &str) -> Result<BypassOutcome, BypassError> {
    let exe = crate::frostbite_games::main_executable(app_id)
        .ok_or_else(|| BypassError::UnknownGame(app_id.to_string()))?;
    let dll_installed = install_bypass_dll(&game_root.join(SIGNATURE_BYPASS_DLL))?;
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
        return Ok(BypassOutcome { dll_installed, override_added: false });
    };
    // A running wineserver holds the registry in memory and writes it back
    // over `user.reg` later, which would silently drop the edit.
    if prefix_in_use(&prefix) {
        return Err(BypassError::PrefixBusy);
    }
    let tmp = user_reg.with_extension("reg.modmgr-tmp");
    fs::write(&tmp, updated).map_err(io)?;
    fs::rename(&tmp, &user_reg).map_err(io)?;
    Ok(BypassOutcome { dll_installed, override_added: true })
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
    fn bundled_dll_is_a_marked_pe_with_cryptbase_exports() {
        assert_eq!(&BUNDLED_BYPASS_DLL[..2], b"MZ");
        assert!(contains(BUNDLED_BYPASS_DLL, b"modmgr-cryptbase-v1"));
        for n in ["001", "002", "003", "004", "005", "028", "029", "034", "036", "040", "041"] {
            assert!(contains(BUNDLED_BYPASS_DLL, format!("SystemFunction{n}").as_bytes()), "{n}");
        }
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

        let dll = root.join(SIGNATURE_BYPASS_DLL);

        // The DLL goes in even before the prefix exists.
        assert!(matches!(ensure_signature_bypass(&root, "1222680"), Err(BypassError::NoPrefix(_))));
        assert_eq!(fs::read(&dll).unwrap(), BUNDLED_BYPASS_DLL);
        fs::write(prefix.join("user.reg"), REG).unwrap();

        let set = BypassOutcome { dll_installed: false, override_added: true };
        assert_eq!(ensure_signature_bypass(&root, "1222680").unwrap(), set);
        let reg = fs::read_to_string(prefix.join("user.reg")).unwrap();
        assert!(reg.contains("\\\\NeedForSpeedHeat.exe\\\\DllOverrides]"));
        assert_eq!(ensure_signature_bypass(&root, "1222680").unwrap(), BypassOutcome::default());

        // An older version of ours is replaced...
        fs::write(&dll, b"MZ...modmgr-cryptbase-v0...").unwrap();
        assert!(ensure_signature_bypass(&root, "1222680").unwrap().dll_installed);
        assert_eq!(fs::read(&dll).unwrap(), BUNDLED_BYPASS_DLL);
        // ...someone else's (e.g. Frosty's) is kept.
        fs::write(&dll, b"MZ frosty").unwrap();
        assert!(!ensure_signature_bypass(&root, "1222680").unwrap().dll_installed);
        assert_eq!(fs::read(&dll).unwrap(), b"MZ frosty");
        assert!(matches!(ensure_signature_bypass(&root, "570"), Err(BypassError::UnknownGame(_))));
    }
}
