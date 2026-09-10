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
}
