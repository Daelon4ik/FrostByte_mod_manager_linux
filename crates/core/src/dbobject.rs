//! Reader for `DbObject`, the binary tagged property-list format used by
//! Frostbite's `layout.toc` (see `docs/FILE_FORMATS.md`, "`DbObject` —
//! формат `layout.toc`"). Not used for the per-superbundle `.toc`/`.sb`
//! content — that's a different, fixed binary layout handled by
//! [`crate::superbundle`].
//!
//! The body starts right after the common `toc`-file header (see
//! `superbundle::TOC_HEADER_SIZE` — duplicated here as [`TOC_HEADER_SIZE`]
//! since both files share the same magic/header convention but are
//! otherwise unrelated formats).
//!
//! One correction versus the first-pass doc write-up, found while porting
//! the validated research script to Rust: the terminating `Null` byte for a
//! `List`/`Dict` is a bare `0x00`, and a `Null` tag *never* reads a
//! following name, regardless of the `0x80` anonymous bit's literal state —
//! treating `0x00` as "anonymous bit clear, so read a name" desyncs the
//! parser immediately after the first nested dict. This was confirmed by
//! parsing the real `Patch/layout.toc` end-to-end (2138 of 2138 body bytes
//! consumed, no leftover).

use std::collections::HashMap;

use crate::superbundle::TOC_HEADER_SIZE;

const TOC_MAGIC: [u8; 4] = [0x00, 0xD1, 0xCE, 0x01];

#[derive(Debug, thiserror::Error)]
pub enum DbObjectError {
    #[error("not a .toc file (missing 00 D1 CE 01 magic)")]
    InvalidMagic,
    #[error("file too short: expected at least {expected} bytes, got {actual}")]
    TooShort { expected: usize, actual: usize },
    #[error("unexpected end of data at offset {0}")]
    UnexpectedEof(usize),
    #[error("unknown DbObject type {0:#x} at offset {1}")]
    UnknownType(u8, usize),
    #[error("malformed string table: no NUL terminator at offset {0}")]
    UnterminatedString(usize),
    #[error("expected a dict/list/root value, found {0:?}")]
    UnexpectedShape(&'static str),
}

/// A parsed `DbObject` value. Lists and dicts keep their child order (a
/// dict's entries may repeat keys in theory, so this isn't a `HashMap` at
/// this layer — see [`Value::into_dict`] for a lossy convenience
/// conversion).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    List(Vec<Value>),
    Dict(Vec<(String, Value)>),
    Bool(bool),
    String(String),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Guid([u8; 16]),
    Sha1([u8; 20]),
    Blob(Vec<u8>),
}

impl Value {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_dict(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Dict(entries) => Some(entries),
            _ => None,
        }
    }

    /// Looks up a key in a `Dict` value; `None` if this isn't a dict or the
    /// key is absent. Frostbite's `DbObject` dicts aren't required to be
    /// key-unique, so this returns the *first* match, matching how a naive
    /// reader would consume the stream.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_dict()?.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }

    fn byte(&mut self) -> Result<u8, DbObjectError> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or(DbObjectError::UnexpectedEof(self.pos))?;
        self.pos += 1;
        Ok(b)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], DbObjectError> {
        let end = self.pos + len;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or(DbObjectError::UnexpectedEof(self.pos))?;
        self.pos = end;
        Ok(slice)
    }

    fn cstr(&mut self) -> Result<String, DbObjectError> {
        let start = self.pos;
        let end = self.data[start..]
            .iter()
            .position(|&b| b == 0)
            .ok_or(DbObjectError::UnterminatedString(start))?
            + start;
        let s = String::from_utf8_lossy(&self.data[start..end]).into_owned();
        self.pos = end + 1;
        Ok(s)
    }

    /// .NET-style `Read7BitEncodedInt`: 7 bits of value per byte,
    /// low-to-high, MSB of each byte = "more bytes follow". `max_bytes` is 5
    /// for the 32-bit variant, 10 for the 64-bit one (matching the widest
    /// values seen: list/dict sizes use the 64-bit form, string/blob
    /// lengths the 32-bit form — see FILE_FORMATS.md).
    fn var7bit(&mut self, max_bytes: usize) -> Result<u64, DbObjectError> {
        let mut result: u64 = 0;
        let mut shift = 0;
        for _ in 0..max_bytes {
            let b = self.byte()?;
            result |= ((b & 0x7F) as u64) << shift;
            shift += 7;
            if b & 0x80 == 0 {
                break;
            }
        }
        Ok(result)
    }

    fn value(&mut self) -> Result<(Option<String>, Value), DbObjectError> {
        let start = self.pos;
        let tag = self.byte()?;
        let anonymous = tag & 0x80 != 0;
        let type_id = tag & 0x7F;

        // A bare Null tag is the List/Dict terminator sentinel and never
        // carries a name, regardless of the anonymous bit's literal state
        // (see module docs for how this differs from the first-pass
        // FILE_FORMATS.md description).
        let name = if type_id != 0 && !anonymous {
            Some(self.cstr()?)
        } else {
            None
        };

        let value = match type_id {
            0 => Value::Null,
            1 | 2 => {
                let _size = self.var7bit(10)?; // informational, not needed to parse
                let mut items = Vec::new();
                let mut dict_entries = Vec::new();
                loop {
                    let (child_name, child_value) = self.value()?;
                    if matches!(child_value, Value::Null) && child_name.is_none() {
                        break;
                    }
                    if type_id == 1 {
                        items.push(child_value);
                    } else {
                        dict_entries.push((child_name.unwrap_or_default(), child_value));
                    }
                }
                if type_id == 1 {
                    Value::List(items)
                } else {
                    Value::Dict(dict_entries)
                }
            }
            6 => Value::Bool(self.byte()? != 0),
            7 => {
                let len = self.var7bit(5)? as usize;
                let bytes = self.take(len)?;
                let s = bytes
                    .strip_suffix(&[0])
                    .unwrap_or(bytes);
                Value::String(String::from_utf8_lossy(s).into_owned())
            }
            8 => Value::Int(i32::from_le_bytes(self.take(4)?.try_into().unwrap())),
            9 => Value::Long(i64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            11 => Value::Float(f32::from_le_bytes(self.take(4)?.try_into().unwrap())),
            12 => Value::Double(f64::from_le_bytes(self.take(8)?.try_into().unwrap())),
            15 => Value::Guid(self.take(16)?.try_into().unwrap()),
            16 => Value::Sha1(self.take(20)?.try_into().unwrap()),
            19 => {
                let len = self.var7bit(5)? as usize;
                Value::Blob(self.take(len)?.to_vec())
            }
            other => return Err(DbObjectError::UnknownType(other, start)),
        };
        Ok((name, value))
    }
}

/// Parses a `DbObject`-formatted `.toc` file (e.g. `layout.toc`) into its
/// root value (always a `Dict` in practice). `data` is the whole file,
/// including the common `toc` header.
pub fn parse(data: &[u8]) -> Result<Value, DbObjectError> {
    if data.len() < 4 || data[0..4] != TOC_MAGIC {
        return Err(DbObjectError::InvalidMagic);
    }
    if data.len() < TOC_HEADER_SIZE {
        return Err(DbObjectError::TooShort {
            expected: TOC_HEADER_SIZE,
            actual: data.len(),
        });
    }
    let mut reader = Reader::new(&data[TOC_HEADER_SIZE..]);
    let (_, value) = reader.value()?;
    Ok(value)
}

/// One entry of `installManifest.installChunks` — the table mapping a
/// numeric install-chunk index (this entry's position in the list) to the
/// on-disk directory holding its `cas_NN.cas` files, and which superbundles
/// draw their asset data from it. See `docs/FILE_FORMATS.md` "От метаданных
/// бандла к реальному `.cas`-файлу" for how `CasFileIdentifier.install_chunk`
/// (an index into this same list) is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallChunk {
    pub name: String,
    /// Relative path (e.g. `Win32/configurations/superbundleinstallpackage`)
    /// under `Data/`, `Patch/`, or `ModData/Default/patch/` where this
    /// chunk's `cas_NN.cas` files live.
    pub install_bundle: String,
    /// Superbundle names (e.g. `Win32/vehicles1`) that resolve their
    /// `isPatch`/install-chunk-indexed asset references into this chunk.
    pub superbundles: Vec<String>,
}

/// The parts of `layout.toc` the install-engine needs: the full superbundle
/// name list and the install-chunk table. See `docs/FILE_FORMATS.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layout {
    pub superbundles: Vec<String>,
    pub install_chunks: Vec<InstallChunk>,
}

impl Layout {
    pub fn parse(data: &[u8]) -> Result<Self, DbObjectError> {
        let root = parse(data)?;
        let superbundles = root
            .get("superBundles")
            .and_then(Value::as_list)
            .unwrap_or_default()
            .iter()
            .filter_map(|entry| entry.get("name")?.as_str())
            .map(str::to_string)
            .collect();

        let install_chunks = root
            .get("installManifest")
            .and_then(|m| m.get("installChunks"))
            .and_then(Value::as_list)
            .unwrap_or_default()
            .iter()
            .map(|chunk| InstallChunk {
                name: chunk.get("name").and_then(Value::as_str).unwrap_or_default().to_string(),
                install_bundle: chunk
                    .get("installBundle")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                superbundles: chunk
                    .get("superbundles")
                    .and_then(Value::as_list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect(),
            })
            .collect();

        Ok(Layout { superbundles, install_chunks })
    }

    /// Finds the install-chunk index (position in `install_chunks`, which
    /// doubles as `CasFileIdentifier.install_chunk`) and directory for a
    /// given superbundle name (e.g. `Win32/vehicles1`).
    pub fn install_chunk_for_superbundle(&self, superbundle_name: &str) -> Option<(u32, &InstallChunk)> {
        self.install_chunks
            .iter()
            .enumerate()
            .find(|(_, chunk)| chunk.superbundles.iter().any(|s| s == superbundle_name))
            .map(|(i, chunk)| (i as u32, chunk))
    }
}

/// Convenience: build a `HashMap` view of a dict value's direct children by
/// name. Lossy if the dict repeats a key (last one wins) — fine for the
/// small, known-shape dicts this module reads.
pub fn dict_map(value: &Value) -> Result<HashMap<&str, &Value>, DbObjectError> {
    let entries = value.as_dict().ok_or(DbObjectError::UnexpectedShape("dict"))?;
    Ok(entries.iter().map(|(k, v)| (k.as_str(), v)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Vec<u8> {
        let mut h = vec![0u8; TOC_HEADER_SIZE];
        h[0..4].copy_from_slice(&TOC_MAGIC);
        h
    }

    fn write_var7bit(out: &mut Vec<u8>, mut v: u64) {
        loop {
            let mut b = (v & 0x7F) as u8;
            v >>= 7;
            if v != 0 {
                b |= 0x80;
            }
            out.push(b);
            if v == 0 {
                break;
            }
        }
    }

    fn write_named_string(out: &mut Vec<u8>, name: &str, value: &str) {
        out.push(0x07); // String, not anonymous
        out.extend_from_slice(name.as_bytes());
        out.push(0);
        let mut with_nul = value.as_bytes().to_vec();
        with_nul.push(0);
        write_var7bit(out, with_nul.len() as u64);
        out.extend_from_slice(&with_nul);
    }

    fn wrap_dict(name: Option<&str>, mut body: Vec<u8>) -> Vec<u8> {
        body.push(0x00); // terminator
        let mut out = Vec::new();
        if let Some(n) = name {
            out.push(0x02);
            out.extend_from_slice(n.as_bytes());
            out.push(0);
        } else {
            out.push(0x82);
        }
        write_var7bit(&mut out, body.len() as u64);
        out.extend_from_slice(&body);
        out
    }

    fn wrap_list(name: Option<&str>, items: &[Vec<u8>]) -> Vec<u8> {
        let mut body: Vec<u8> = items.concat();
        body.push(0x00);
        let mut out = Vec::new();
        if let Some(n) = name {
            out.push(0x01);
            out.extend_from_slice(n.as_bytes());
            out.push(0);
        } else {
            out.push(0x81);
        }
        write_var7bit(&mut out, body.len() as u64);
        out.extend_from_slice(&body);
        out
    }

    #[test]
    fn rejects_bad_magic() {
        let err = parse(b"not a toc").unwrap_err();
        assert!(matches!(err, DbObjectError::InvalidMagic));
    }

    #[test]
    fn parses_nested_dict_and_list_matching_real_layout_shape() {
        // Mirrors the real layout.toc shape: a dict entry "name", inside a
        // list "superBundles", inside the anonymous root dict.
        let mut name_entry = Vec::new();
        write_named_string(&mut name_entry, "name", "Win32/vehicles1");
        let entry = wrap_dict(None, name_entry);

        let super_bundles = wrap_list(Some("superBundles"), &[entry]);
        let root = wrap_dict(None, super_bundles);

        let mut data = header();
        data.extend_from_slice(&root);

        let value = parse(&data).unwrap();
        let names: Vec<&str> = value
            .get("superBundles")
            .unwrap()
            .as_list()
            .unwrap()
            .iter()
            .filter_map(|e| e.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(names, vec!["Win32/vehicles1"]);
    }

    #[test]
    fn layout_resolves_install_chunk_for_superbundle() {
        let mut name_field = Vec::new();
        write_named_string(&mut name_field, "name", "configurations/superbundleinstallpackage");
        let mut install_bundle_field = Vec::new();
        write_named_string(
            &mut install_bundle_field,
            "installBundle",
            "Win32/configurations/superbundleinstallpackage",
        );
        let sb_list = wrap_list(Some("superbundles"), &[{
            let mut s = Vec::new();
            s.push(0x87); // anonymous String
            let mut with_nul = b"Win32/vehicles1".to_vec();
            with_nul.push(0);
            write_var7bit(&mut s, with_nul.len() as u64);
            s.extend_from_slice(&with_nul);
            s
        }]);
        let chunk_body: Vec<u8> = [name_field, install_bundle_field, sb_list].concat();
        let chunk = wrap_dict(None, chunk_body);
        let install_chunks = wrap_list(Some("installChunks"), &[chunk]);
        let install_manifest = wrap_dict(Some("installManifest"), install_chunks);
        let root = wrap_dict(None, install_manifest);

        let mut data = header();
        data.extend_from_slice(&root);

        let layout = Layout::parse(&data).unwrap();
        assert_eq!(layout.install_chunks.len(), 1);
        let (index, chunk) = layout.install_chunk_for_superbundle("Win32/vehicles1").unwrap();
        assert_eq!(index, 0);
        assert_eq!(chunk.install_bundle, "Win32/configurations/superbundleinstallpackage");
        assert!(layout.install_chunk_for_superbundle("Win32/nope").is_none());
    }

    /// Validates the parser against the real, installed NFS Heat copy on
    /// this machine (not available in CI / other checkouts — hence
    /// `#[ignore]`). Cross-checks the exact facts confirmed by the
    /// throwaway Python research script during this session: 34
    /// superbundle names, 2 install chunks, chunk 0's name/installBundle
    /// and that it lists `Win32/vehicles1`.
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn real_nfs_heat_layout_toc_matches_documented_findings() {
        let game = std::env::var("NFS_HEAT_PATH")
            .unwrap_or_else(|_| "/home/daelon4ik/steam_game/steamapps/common/Need for Speed Heat".to_string());
        let data = std::fs::read(format!("{game}/Patch/layout.toc")).expect("read Patch/layout.toc");
        let layout = Layout::parse(&data).unwrap();

        assert_eq!(layout.superbundles.len(), 34);
        assert_eq!(layout.install_chunks.len(), 2);
        assert_eq!(layout.install_chunks[0].name, "configurations/superbundleinstallpackage");
        assert_eq!(
            layout.install_chunks[0].install_bundle,
            "Win32/configurations/superbundleinstallpackage"
        );
        assert!(layout.install_chunks[0]
            .superbundles
            .iter()
            .any(|s| s == "Win32/vehicles1"));

        let (index, chunk) = layout.install_chunk_for_superbundle("Win32/vehicles1").unwrap();
        assert_eq!(index, 0);
        assert_eq!(chunk.name, "configurations/superbundleinstallpackage");
    }
}
