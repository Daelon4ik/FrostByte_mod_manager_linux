//! Steam library detection: parsing `libraryfolders.vdf` and
//! `appmanifest_*.acf` to find installed games without the user typing a
//! path by hand.
//!
//! These are Valve's public "VDF"/KeyValues text format — not something
//! specific to Frostbite, so unlike `fbmod`/`FILE_FORMATS.md` this doesn't
//! need a research spike: the format is simple and stable enough to parse
//! fully rather than heuristically.

use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum SteamError {
    #[error("failed to read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to parse VDF file {path}: {reason}")]
    Parse { path: PathBuf, reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SteamGame {
    pub app_id: String,
    pub name: String,
    pub install_dir: PathBuf,
}

/// Common locations for the Steam install root across native package
/// managers, the official install script, and Flatpak. Returns the first
/// one that exists.
pub fn default_steam_root() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    [
        home.join(".steam/steam"),
        home.join(".local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
    .into_iter()
    .find(|p| p.is_dir())
}

/// Library artwork Steam has cached for a game — the GUI shows it as the
/// game's cover, background and logo. Only ever read from the user's own
/// disk at runtime, never bundled (see CONTRIBUTING, «Легальные рамки»).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GameArt {
    /// Portrait cover, `library_600x900.jpg`.
    pub cover: Option<PathBuf>,
    /// Wide background, `library_hero.jpg`.
    pub hero: Option<PathBuf>,
    /// Transparent logo, `logo.png`.
    pub logo: Option<PathBuf>,
}

pub fn library_cache_dir(steam_root: &Path) -> PathBuf {
    steam_root.join("appcache/librarycache")
}

/// Looks up `app_id`'s artwork in Steam's library cache. Steam has used
/// three layouts, tried in this order: `<cache>/<app_id>/<name>`, flat
/// `<cache>/<app_id>_<name>`, and `<cache>/<app_id>/<hash>/<name>` (newest
/// file wins when several hash folders have it). Anything but a plain
/// numeric AppID finds nothing, so the id can't steer the lookup out of
/// the cache directory.
pub fn find_game_art(steam_root: &Path, app_id: &str) -> GameArt {
    if app_id.is_empty() || !app_id.bytes().all(|b| b.is_ascii_digit()) {
        return GameArt::default();
    }
    let cache = library_cache_dir(steam_root);
    let app_dir = cache.join(app_id);
    let subdirs: Vec<PathBuf> = fs::read_dir(&app_dir)
        .map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    let find = |name: &str| {
        [app_dir.join(name), cache.join(format!("{app_id}_{name}"))]
            .into_iter()
            .find(|p| p.is_file())
            .or_else(|| {
                subdirs
                    .iter()
                    .map(|d| d.join(name))
                    .filter_map(|p| Some((fs::metadata(&p).ok().filter(|m| m.is_file())?.modified().ok()?, p)))
                    .max_by_key(|(modified, _)| *modified)
                    .map(|(_, p)| p)
            })
    };
    GameArt {
        cover: find("library_600x900.jpg"),
        hero: find("library_hero.jpg"),
        logo: find("logo.png"),
    }
}

pub fn find_library_folders(steam_root: &Path) -> Result<Vec<PathBuf>, SteamError> {
    let vdf_path = steam_root.join("steamapps/libraryfolders.vdf");
    let value = parse_vdf_file(&vdf_path)?;

    let mut folders = Vec::new();
    if let Some(VdfValue::Obj(entries)) = value.get("libraryfolders") {
        for (_, entry) in entries {
            if let VdfValue::Obj(fields) = entry {
                if let Some(VdfValue::Str(path)) = get(fields, "path") {
                    folders.push(PathBuf::from(path));
                }
            }
        }
    }
    Ok(folders)
}

pub fn list_installed_games(steam_root: &Path) -> Result<Vec<SteamGame>, SteamError> {
    let mut games = Vec::new();
    for library in find_library_folders(steam_root)? {
        let steamapps = library.join("steamapps");
        let entries = match fs::read_dir(&steamapps) {
            Ok(e) => e,
            Err(_) => continue, // library listed but not readable/mounted; skip, don't fail the whole scan
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let is_manifest = path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.starts_with("appmanifest_") && n.ends_with(".acf"))
                .unwrap_or(false);
            if !is_manifest {
                continue;
            }
            if let Some(game) = parse_appmanifest(&path, &steamapps)? {
                games.push(game);
            }
        }
    }
    Ok(games)
}

fn parse_appmanifest(path: &Path, steamapps: &Path) -> Result<Option<SteamGame>, SteamError> {
    let value = parse_vdf_file(path)?;
    let Some(VdfValue::Obj(fields)) = value.get("AppState") else {
        return Ok(None);
    };
    let app_id = get_str(fields, "appid");
    let name = get_str(fields, "name");
    let installdir = get_str(fields, "installdir");
    Ok(match (app_id, name, installdir) {
        (Some(app_id), Some(name), Some(installdir)) => Some(SteamGame {
            app_id: app_id.to_string(),
            name: name.to_string(),
            install_dir: steamapps.join("common").join(installdir),
        }),
        _ => None,
    })
}

fn get<'a>(fields: &'a [(String, VdfValue)], key: &str) -> Option<&'a VdfValue> {
    fields
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v)
}

fn get_str<'a>(fields: &'a [(String, VdfValue)], key: &str) -> Option<&'a str> {
    match get(fields, key) {
        Some(VdfValue::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

/// A parsed VDF/KeyValues document. Duplicate keys (Steam uses numeric
/// indices like "0", "1" for library entries) are preserved as a plain
/// list of pairs rather than collapsed into a map.
#[derive(Debug, Clone, PartialEq, Eq)]
enum VdfValue {
    Str(String),
    Obj(Vec<(String, VdfValue)>),
}

impl VdfValue {
    fn get(&self, key: &str) -> Option<&VdfValue> {
        match self {
            VdfValue::Obj(fields) => get(fields, key),
            VdfValue::Str(_) => None,
        }
    }
}

fn parse_vdf_file(path: &Path) -> Result<VdfValue, SteamError> {
    let text = fs::read_to_string(path).map_err(|source| SteamError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let mut parser = VdfParser::new(&text);
    let root = parser
        .parse_object_body()
        .map_err(|reason| SteamError::Parse {
            path: path.to_path_buf(),
            reason,
        })?;
    Ok(VdfValue::Obj(root))
}

struct VdfParser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl<'a> VdfParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            chars: input.chars().peekable(),
        }
    }

    fn skip_whitespace_and_comments(&mut self) {
        loop {
            while matches!(self.chars.peek(), Some(c) if c.is_whitespace()) {
                self.chars.next();
            }
            if self.chars.peek() == Some(&'/') {
                let mut lookahead = self.chars.clone();
                lookahead.next();
                if lookahead.peek() == Some(&'/') {
                    while let Some(&c) = self.chars.peek() {
                        if c == '\n' {
                            break;
                        }
                        self.chars.next();
                    }
                    continue;
                }
            }
            break;
        }
    }

    fn parse_quoted_string(&mut self) -> Result<String, String> {
        if self.chars.next() != Some('"') {
            return Err("expected opening quote".to_string());
        }
        let mut s = String::new();
        loop {
            match self.chars.next() {
                Some('"') => return Ok(s),
                Some('\\') => match self.chars.next() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some(c) => s.push(c),
                    None => return Err("unexpected EOF in escape sequence".to_string()),
                },
                Some(c) => s.push(c),
                None => return Err("unexpected EOF in quoted string".to_string()),
            }
        }
    }

    /// Parses the contents of an object (top level, or inside `{ }`) as a
    /// flat list of `"key" (value | { ... })` pairs, until EOF or `}`.
    fn parse_object_body(&mut self) -> Result<Vec<(String, VdfValue)>, String> {
        let mut fields = Vec::new();
        loop {
            self.skip_whitespace_and_comments();
            match self.chars.peek() {
                None | Some('}') => return Ok(fields),
                Some('"') => {
                    let key = self.parse_quoted_string()?;
                    self.skip_whitespace_and_comments();
                    match self.chars.peek() {
                        Some('"') => {
                            let value = self.parse_quoted_string()?;
                            fields.push((key, VdfValue::Str(value)));
                        }
                        Some('{') => {
                            self.chars.next();
                            let obj = self.parse_object_body()?;
                            self.skip_whitespace_and_comments();
                            if self.chars.next() != Some('}') {
                                return Err(format!("expected '}}' closing object for key {key}"));
                            }
                            fields.push((key, VdfValue::Obj(obj)));
                        }
                        other => {
                            return Err(format!("expected value after key {key}, found {other:?}"))
                        }
                    }
                }
                other => return Err(format!("unexpected token {other:?}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders_vdf() {
        let text = r#"
        "libraryfolders"
        {
            "0"
            {
                "path"      "/home/user/.steam/steam"
                "label"     ""
                "apps"
                {
                    "1222680"       "12345678"
                }
            }
            "1"
            {
                "path"      "/mnt/games/SteamLibrary"
            }
        }
        "#;
        let mut parser = VdfParser::new(text);
        let root = VdfValue::Obj(parser.parse_object_body().unwrap());
        let VdfValue::Obj(entries) = root.get("libraryfolders").unwrap() else {
            panic!("expected object");
        };
        assert_eq!(entries.len(), 2);
        let VdfValue::Obj(first) = &entries[0].1 else {
            panic!()
        };
        assert_eq!(get_str(first, "path"), Some("/home/user/.steam/steam"));
    }

    #[test]
    fn parses_appmanifest_acf() {
        let text = r#"
        "AppState"
        {
            "appid"     "1222680"
            "universe"      "1"
            "name"      "Need for Speed Heat"
            "installdir"        "Need for Speed Heat"
        }
        "#;
        let mut parser = VdfParser::new(text);
        let root = VdfValue::Obj(parser.parse_object_body().unwrap());
        let VdfValue::Obj(fields) = root.get("AppState").unwrap() else {
            panic!()
        };
        assert_eq!(get_str(fields, "appid"), Some("1222680"));
        assert_eq!(get_str(fields, "name"), Some("Need for Speed Heat"));
    }

    #[test]
    fn full_pipeline_with_temp_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let steam_root = tmp.path();
        fs::create_dir_all(steam_root.join("steamapps")).unwrap();
        fs::write(
            steam_root.join("steamapps/libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "0" {{ "path" "{}" }} }}"#,
                steam_root.display()
            ),
        )
        .unwrap();
        fs::create_dir_all(steam_root.join("steamapps/common/Need for Speed Heat")).unwrap();
        fs::write(
            steam_root.join("steamapps/appmanifest_1222680.acf"),
            r#""AppState" { "appid" "1222680" "name" "Need for Speed Heat" "installdir" "Need for Speed Heat" }"#,
        )
        .unwrap();

        let games = list_installed_games(steam_root).unwrap();
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].app_id, "1222680");
        assert_eq!(games[0].name, "Need for Speed Heat");
        assert!(games[0].install_dir.ends_with("Need for Speed Heat"));
    }

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"").unwrap();
    }

    #[test]
    fn finds_art_in_per_app_layout() {
        let dir = tempfile::tempdir().unwrap();
        let cache = library_cache_dir(dir.path());
        for name in ["library_600x900.jpg", "library_hero.jpg", "logo.png"] {
            touch(&cache.join("1222680").join(name));
        }
        let art = find_game_art(dir.path(), "1222680");
        assert_eq!(art.cover, Some(cache.join("1222680/library_600x900.jpg")));
        assert_eq!(art.hero, Some(cache.join("1222680/library_hero.jpg")));
        assert_eq!(art.logo, Some(cache.join("1222680/logo.png")));
    }

    #[test]
    fn finds_art_in_flat_layout() {
        let dir = tempfile::tempdir().unwrap();
        let cache = library_cache_dir(dir.path());
        for name in ["library_600x900.jpg", "library_hero.jpg", "logo.png"] {
            touch(&cache.join(format!("1222680_{name}")));
        }
        let art = find_game_art(dir.path(), "1222680");
        assert_eq!(art.cover, Some(cache.join("1222680_library_600x900.jpg")));
        assert_eq!(art.hero, Some(cache.join("1222680_library_hero.jpg")));
        assert_eq!(art.logo, Some(cache.join("1222680_logo.png")));
    }

    #[test]
    fn per_app_layout_wins_and_missing_files_are_none() {
        let dir = tempfile::tempdir().unwrap();
        let cache = library_cache_dir(dir.path());
        touch(&cache.join("1222680/library_hero.jpg"));
        touch(&cache.join("1222680_library_hero.jpg"));
        touch(&cache.join("1222680_logo.png"));
        let art = find_game_art(dir.path(), "1222680");
        assert_eq!(art.hero, Some(cache.join("1222680/library_hero.jpg")));
        assert_eq!(art.logo, Some(cache.join("1222680_logo.png")));
        assert_eq!(art.cover, None);
    }

    #[test]
    fn rejects_non_numeric_app_ids() {
        let dir = tempfile::tempdir().unwrap();
        let cache = library_cache_dir(dir.path());
        // What "../librarycache" would resolve to if it were joined blindly.
        touch(&cache.join("librarycache/library_hero.jpg"));
        touch(&cache.join("../librarycache/library_hero.jpg"));
        for id in ["", "../librarycache", "12a", "1/2"] {
            assert_eq!(find_game_art(dir.path(), id), GameArt::default(), "id {id:?}");
        }
    }

    #[test]
    fn finds_art_in_hashed_subfolders_newest_first() {
        let dir = tempfile::tempdir().unwrap();
        let cache = library_cache_dir(dir.path());
        let old = cache.join("1517290/aaaa/library_hero.jpg");
        let new = cache.join("1517290/bbbb/library_hero.jpg");
        touch(&old);
        touch(&new);
        let past = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        fs::File::options().write(true).open(&old).unwrap().set_modified(past).unwrap();
        touch(&cache.join("1517290/cccc/library_600x900.jpg"));
        let art = find_game_art(dir.path(), "1517290");
        assert_eq!(art.hero, Some(new));
        assert_eq!(art.cover, Some(cache.join("1517290/cccc/library_600x900.jpg")));
        assert_eq!(art.logo, None);
    }

    #[test]
    fn direct_file_wins_over_hashed_subfolder() {
        let dir = tempfile::tempdir().unwrap();
        let cache = library_cache_dir(dir.path());
        touch(&cache.join("1222680/library_hero.jpg"));
        touch(&cache.join("1222680/ffff/library_hero.jpg"));
        assert_eq!(find_game_art(dir.path(), "1222680").hero, Some(cache.join("1222680/library_hero.jpg")));
    }
}
