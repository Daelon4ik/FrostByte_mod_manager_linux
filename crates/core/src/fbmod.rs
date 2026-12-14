//! Reader for Frosty's `.fbmod` mod format.
//!
//! The layout is the one `FrostyModWriter`/`FrostyModReader` define in the
//! open FrostyToolsuite source (`FrostyPlugin/IO/FrostyModReader.cs`,
//! `FrostyPlugin/Mod/*Resource.cs`), confirmed on every real mod on the
//! dev machine (format versions 4 and 5) — see `docs/FILE_FORMATS.md`,
//! 2026-12-12 update:
//!
//! ```text
//! "FROSTY\0\x01" | u32 version | i64 dataOffset | i32 dataCount
//! | u8-length profile name | i32 gameVersion
//! | NUL strings: title, author, category, version, description[, link (v5+)]
//! | i32 resourceCount | resources…            (ends exactly at dataOffset)
//! | dataCount × (i64 offset, i64 size)       (at dataOffset)
//! | data                                     (offsets relative to here)
//! ```
//!
//! Each resource starts with a type byte (0 embedded, 1 ebx, 2 res,
//! 3 chunk, 4 bundle) and a common part (`BaseModResource.Read`); res and
//! chunk resources carry extra fields. A modified asset's data is the raw
//! on-disk block chain, ready to be written into a `.cas` file as is.
//!
//! [`parse_bytes`] still falls back to a content-based scan for the
//! manifest (title, asset names) when a file doesn't fit this layout, so
//! the GUI can show *something* for an odd file; installing needs the real
//! layout ([`parse_patch_payload_bytes`]).

use crate::superbundle::ChunkGuid;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

const MAGIC: &[u8] = b"FROSTY";
/// Number of metadata strings expected right after the magic/header,
/// before the variable-length image-slot-label section: mod name, an
/// unidentified short tag, category, version, description.
const METADATA_FIELD_COUNT: usize = 5;

#[derive(Debug, thiserror::Error)]
pub enum FbModError {
    #[error("failed to read file: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a .fbmod file (missing FROSTY magic)")]
    InvalidMagic,
    #[error("no asset path occurrences found - can't locate the patch payload table")]
    NoPatchPayload,
    #[error("malformed patch payload: {0}")]
    MalformedPayload(String),
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct FbModManifest {
    /// Target game/tool profile (e.g. `NeedForSpeedHeat`). Read from the
    /// structured header (see [`parse_header`]); `None` when only the
    /// content-based fallback could parse the file.
    pub profile: Option<String>,
    pub name: Option<String>,
    pub category: Option<String>,
    pub mod_version: Option<String>,
    pub description: Option<String>,
    /// The field between the mod name and category (e.g. `"hex"`,
    /// `"AntiLoser"`) — the mod's author, per `FrostyModWriter`'s field
    /// order (see [`parse_header`]). Name kept for compatibility.
    pub unknown_tag: Option<String>,
    /// Assets this mod modifies: ebx/res names (e.g.
    /// `vehicles/tuning/performanceupgrades/nos/nos_6_power_config`) and
    /// chunk ids, each once, in file order.
    pub asset_paths: Vec<String>,
}

pub fn parse(path: impl AsRef<Path>) -> Result<FbModManifest, FbModError> {
    let data = fs::read(path)?;
    parse_bytes(&data)
}

pub fn parse_bytes(data: &[u8]) -> Result<FbModManifest, FbModError> {
    if !data.starts_with(MAGIC) {
        return Err(FbModError::InvalidMagic);
    }

    if let Some(header) = parse_header(data) {
        let mut manifest = header.manifest;
        if let Ok(file) = parse_file_bytes(data) {
            let mut seen = HashSet::new();
            manifest.asset_paths = file
                .assets
                .into_iter()
                .map(|a| a.path)
                .filter(|p| seen.insert(p.clone()))
                .collect();
            return Ok(manifest);
        }
        manifest.asset_paths = extract_nul_terminated_strings(&data[header.end..])
            .into_iter()
            .filter(|s| is_asset_pathish(s))
            .collect();
        return Ok(manifest);
    }

    let strings = extract_nul_terminated_strings(&data[MAGIC.len()..]);
    let mut manifest = FbModManifest::default();

    if strings.len() >= METADATA_FIELD_COUNT {
        manifest.name = Some(strings[0].clone());
        manifest.unknown_tag = Some(strings[1].clone());
        manifest.category = Some(strings[2].clone());
        manifest.mod_version = Some(strings[3].clone());
        manifest.description = Some(strings[4].clone());
    }

    // Asset paths are recovered by content rather than position: between
    // the metadata and the path list sits a variable number of image-slot
    // labels ("Icon", "Screenshot0".."Screenshot3") plus binary image
    // payloads, and its length depends on which images the mod ships.
    manifest.asset_paths = strings
        .iter()
        .skip(METADATA_FIELD_COUNT)
        .filter(|s| is_asset_pathish(s))
        .cloned()
        .collect();

    Ok(manifest)
}

/// The structured header every real `.fbmod` sample has (all 15 on the dev
/// machine, format versions 4 and 5; matches `FrostyModWriter` in the open
/// FrostyToolsuite source), parsed by position:
///
/// ```text
/// "FROSTY" 00 01 | u32 version | u64 dataOffset | u32 dataCount
/// | 7-bit-varint-length profile ("NeedForSpeedHeat") | u32 gameVersion
/// | NUL-terminated: title, author, category, version, description
/// ```
///
/// Positional parsing matters here: the content-based fallback below takes
/// "the first five printable strings", which breaks whenever `dataOffset`'s
/// bytes happen to be printable (`SpeedLimitRemover.fbmod`: `71 43` →
/// name `"qC"`) or the description is empty (every field shifts by one).
/// `None` if the bytes don't fit this shape — the caller then falls back.
struct Header {
    manifest: FbModManifest,
    /// Offset just past the description's NUL.
    end: usize,
}

fn parse_header(data: &[u8]) -> Option<Header> {
    let mut pos = MAGIC.len();
    if data.get(pos..pos + 2)? != [0, 1] {
        return None;
    }
    pos += 2;
    let version = u32::from_le_bytes(data.get(pos..pos + 4)?.try_into().ok()?);
    if !(1..=16).contains(&version) {
        return None;
    }
    pos += 4 + 8 + 4; // version, dataOffset, dataCount

    // .NET BinaryWriter string: 7-bit varint length, then the bytes.
    let mut len = 0usize;
    for shift in (0..35).step_by(7) {
        let b = *data.get(pos)?;
        pos += 1;
        len |= ((b & 0x7f) as usize) << shift;
        if b & 0x80 == 0 {
            break;
        }
    }
    let profile = data.get(pos..pos + len)?;
    if len == 0 || len > 256 || !profile.iter().all(|b| (0x20..=0x7e).contains(b)) {
        return None;
    }
    let profile = String::from_utf8_lossy(profile).into_owned();
    pos += len + 4; // profile, gameVersion

    let mut fields = Vec::with_capacity(METADATA_FIELD_COUNT);
    for _ in 0..METADATA_FIELD_COUNT {
        let rest = data.get(pos..)?;
        let nul = rest.iter().position(|&b| b == 0)?;
        fields.push(String::from_utf8_lossy(&rest[..nul]).trim().to_string());
        pos += nul + 1;
    }
    let non_empty = |s: &String| (!s.is_empty()).then(|| s.clone());
    Some(Header {
        manifest: FbModManifest {
            profile: Some(profile),
            name: non_empty(&fields[0]),
            unknown_tag: non_empty(&fields[1]),
            category: non_empty(&fields[2]),
            mod_version: non_empty(&fields[3]),
            description: non_empty(&fields[4]),
            asset_paths: Vec::new(),
        },
        end: pos,
    })
}

fn extract_nul_terminated_strings(data: &[u8]) -> Vec<String> {
    data.split(|&b| b == 0)
        .filter_map(|run| {
            if run.len() < 2 {
                return None;
            }
            if run.iter().all(|&b| (0x20..=0x7e).contains(&b)) {
                Some(String::from_utf8_lossy(run).into_owned())
            } else {
                None
            }
        })
        .collect()
}

fn is_asset_pathish(s: &str) -> bool {
    s.len() > 3
        && s.contains('/')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
}
/// Which kind of game asset a mod resource replaces, with the fields the
/// install-engine has to write back into the game's tables for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssetKind {
    Ebx,
    /// `res_meta` is the bundle's per-res 16-byte meta block (texture
    /// headers keep size info there, so it has to follow the content).
    Res { res_type: u32, res_rid: u64, res_meta: Vec<u8> },
    /// A chunk, named by its id. `logical_offset`/`logical_size` go into a
    /// bundle's chunk table; `toc_chunk` is Frosty's `IsTocChunk` flag
    /// (also listed in a superbundle `.toc`'s own chunk table) — kept for
    /// reference only, because this game also keeps such chunks in bundles
    /// (the install-engine looks in both places either way).
    Chunk {
        guid: ChunkGuid,
        range_start: u32,
        range_end: u32,
        logical_offset: u32,
        logical_size: u32,
        h32: i32,
        first_mip: i32,
        toc_chunk: bool,
    },
}

impl AssetKind {
    pub fn label(&self) -> &'static str {
        match self {
            AssetKind::Ebx => "ebx",
            AssetKind::Res { .. } => "res",
            AssetKind::Chunk { .. } => "chunk",
        }
    }
}

/// Why a resource the mod modifies can't be installed by this engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsupported {
    /// The asset doesn't exist in the game yet (`IsAdded`): it needs a new
    /// table entry in some bundle, not a replacement.
    AddedAsset,
    /// The data is input for a Frosty custom action handler (e.g. a
    /// localization merge), not the asset's final bytes.
    CustomHandler(u32),
}

/// One asset this mod replaces the content of. See [`parse_patch_payload`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchedAsset {
    pub kind: AssetKind,
    /// Asset name for ebx/res; the id's text form for chunks.
    pub path: String,
    /// SHA1 of `block` (the whole on-disk bytes, block headers included) -
    /// what bundles store in their sha1 table.
    pub sha1: [u8; 20],
    /// Size of the content once decompressed (`originalSize` in a bundle's
    /// ebx/res table). Frosty stores 0 for chunks.
    pub decompressed_size: u32,
    /// Raw on-disk bytes of the replacement: a chain of Frostbite blocks
    /// (8-byte header, see [`crate::superbundle::OodleBlockHeader`], plus
    /// payload), written into a fresh `.cas` file as is. `None` when the
    /// engine can't install this resource, see `unsupported`.
    pub block: Option<Vec<u8>>,
    pub unsupported: Option<Unsupported>,
    /// Name hashes of bundles the mod wants this asset *added* to
    /// (`bundlesToAdd`). Not supported yet: the asset is still replaced
    /// where it already exists.
    pub added_bundles: Vec<i32>,
}

/// Everything in a `.fbmod` file, read by its real layout (module docs).
#[derive(Debug, Clone)]
pub struct FbModFile {
    pub version: u32,
    pub profile: String,
    pub game_version: i32,
    /// title, author, category, version, description, link (v5+).
    pub details: Vec<String>,
    pub assets: Vec<PatchedAsset>,
}

const MOD_MAGIC: u64 = 0x0100_5954_534F_5246; // "FROSTY\0\x01"

const FLAG_ADDED: u8 = 0x08;
const FLAG_TOC_CHUNK: u8 = 0x02;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FbModError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.data.len()).ok_or_else(|| {
            FbModError::MalformedPayload(format!("{n} bytes at offset {} run past the end of the file", self.pos))
        })?;
        let s = &self.data[self.pos..end];
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8, FbModError> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32, FbModError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }
    fn i32(&mut self) -> Result<i32, FbModError> {
        Ok(self.u32()? as i32)
    }
    fn u64(&mut self) -> Result<u64, FbModError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().expect("8 bytes")))
    }
    fn i64(&mut self) -> Result<i64, FbModError> {
        Ok(self.u64()? as i64)
    }
    fn cstr(&mut self) -> Result<String, FbModError> {
        let rest = &self.data[self.pos.min(self.data.len())..];
        let nul = rest
            .iter()
            .position(|&b| b == 0)
            .ok_or_else(|| FbModError::MalformedPayload(format!("unterminated string at offset {}", self.pos)))?;
        let s = String::from_utf8_lossy(&rest[..nul]).into_owned();
        self.pos += nul + 1;
        Ok(s)
    }
    fn count(&mut self, what: &str) -> Result<usize, FbModError> {
        let n = self.i32()?;
        // Every counted item takes at least 4 bytes; anything larger than
        // the rest of the file is a misread, not a real count.
        if n < 0 || n as usize > (self.data.len() - self.pos) / 4 + 1 {
            return Err(FbModError::MalformedPayload(format!(
                "implausible {what} count {n} at offset {}",
                self.pos - 4
            )));
        }
        Ok(n as usize)
    }
}

/// Parses a whole `.fbmod` by its real layout (see module docs).
pub fn parse_file_bytes(data: &[u8]) -> Result<FbModFile, FbModError> {
    if !data.starts_with(MAGIC) {
        return Err(FbModError::InvalidMagic);
    }
    let mut r = Reader { data, pos: 0 };
    if r.u64()? != MOD_MAGIC {
        return Err(FbModError::MalformedPayload("unexpected bytes after the FROSTY magic".into()));
    }
    let version = r.u32()?;
    if !(1..=5).contains(&version) {
        return Err(FbModError::MalformedPayload(format!("unsupported .fbmod format version {version}")));
    }
    let data_offset = r.i64()?;
    let data_count = r.i32()?;
    let profile_len = r.u8()? as usize;
    let profile = String::from_utf8_lossy(r.take(profile_len)?).into_owned();
    let game_version = r.i32()?;
    let detail_count = if version >= 5 { 6 } else { 5 };
    let details = (0..detail_count).map(|_| r.cstr()).collect::<Result<Vec<_>, _>>()?;

    if data_offset < 0 || data_offset as usize > data.len() || data_count < 0 {
        return Err(FbModError::MalformedPayload(format!(
            "data table at {data_offset} with {data_count} entries doesn't fit the file"
        )));
    }
    let data_offset = data_offset as usize;
    let data_count = data_count as usize;
    let table_end = data_offset
        .checked_add(data_count * 16)
        .filter(|&e| e <= data.len())
        .ok_or_else(|| FbModError::MalformedPayload("data table runs past the end of the file".into()))?;
    let resource_data = |index: i32| -> Result<&[u8], FbModError> {
        let index = usize::try_from(index)
            .ok()
            .filter(|&i| i < data_count)
            .ok_or_else(|| FbModError::MalformedPayload(format!("resource index {index} out of range")))?;
        let entry = &data[data_offset + index * 16..data_offset + index * 16 + 16];
        let offset = u64::from_le_bytes(entry[0..8].try_into().expect("8 bytes")) as usize;
        let size = u64::from_le_bytes(entry[8..16].try_into().expect("8 bytes")) as usize;
        let start = table_end.checked_add(offset).filter(|&s| s <= data.len());
        let end = start.and_then(|s| s.checked_add(size)).filter(|&e| e <= data.len());
        match (start, end) {
            (Some(s), Some(e)) => Ok(&data[s..e]),
            _ => Err(FbModError::MalformedPayload(format!("resource {index}'s data runs past the end of the file"))),
        }
    };

    let resource_count = r.count("resource")?;
    let mut assets = Vec::new();
    for _ in 0..resource_count {
        let kind_byte = r.u8()?;
        if kind_byte > 4 {
            return Err(FbModError::MalformedPayload(format!(
                "unknown resource type {kind_byte} at offset {}",
                r.pos - 1
            )));
        }

        // BaseModResource.Read
        let index = r.i32()?;
        let name = if version > 3 || index != -1 { r.cstr()? } else { String::new() };
        let mut sha1 = [0u8; 20];
        let mut size = 0i64;
        let mut flags = 0u8;
        let mut handler = 0i32;
        if index != -1 {
            sha1.copy_from_slice(r.take(20)?);
            size = r.i64()?;
            flags = r.u8()?;
            handler = r.i32()?;
            if version >= 3 {
                r.cstr()?; // userData
            }
        }
        let mut added_bundles = Vec::new();
        if version <= 3 && index != -1 {
            // Pre-v4 mods also listed the bundles the asset already sat in.
            let existing = r.count("bundle")?;
            r.take(existing * 4)?;
            let n = r.count("bundle")?;
            for _ in 0..n {
                added_bundles.push(r.i32()?);
            }
        } else if version > 3 {
            let n = r.count("bundle")?;
            for _ in 0..n {
                added_bundles.push(r.i32()?);
            }
        }

        let kind = match kind_byte {
            1 => Some(AssetKind::Ebx),
            2 => {
                let res_type = r.u32()?;
                let res_rid = r.u64()?;
                let meta_len = r.i32()?;
                let meta_len = usize::try_from(meta_len)
                    .map_err(|_| FbModError::MalformedPayload(format!("negative res meta length {meta_len}")))?;
                let res_meta = r.take(meta_len)?.to_vec();
                Some(AssetKind::Res { res_type, res_rid, res_meta })
            }
            3 => {
                let range_start = r.u32()?;
                let range_end = r.u32()?;
                let logical_offset = r.u32()?;
                let logical_size = r.u32()?;
                let h32 = r.i32()?;
                let first_mip = r.i32()?;
                let guid = ChunkGuid::parse_str(&name)
                    .ok_or_else(|| FbModError::MalformedPayload(format!("chunk resource with a non-GUID name '{name}'")))?;
                Some(AssetKind::Chunk {
                    guid,
                    range_start,
                    range_end,
                    logical_offset,
                    logical_size,
                    h32,
                    first_mip,
                    toc_chunk: flags & FLAG_TOC_CHUNK != 0,
                })
            }
            4 => {
                r.cstr()?; // bundle name
                r.i32()?; // superbundle hash
                None
            }
            _ => None, // embedded (icon, screenshots)
        };

        // `index == -1`: listed but not modified (e.g. only added to bundles).
        let Some(kind) = kind.filter(|_| index != -1) else { continue };
        let unsupported = if flags & FLAG_ADDED != 0 {
            Some(Unsupported::AddedAsset)
        } else if handler != 0 {
            Some(Unsupported::CustomHandler(handler as u32))
        } else {
            None
        };
        let block = match unsupported {
            None => Some(resource_data(index)?.to_vec()),
            Some(_) => None,
        };
        assets.push(PatchedAsset {
            kind,
            path: name,
            sha1,
            decompressed_size: size.clamp(0, u32::MAX as i64) as u32,
            block,
            unsupported,
            added_bundles,
        });
    }

    if r.pos != data_offset {
        return Err(FbModError::MalformedPayload(format!(
            "resource list ends at {} but the data table starts at {data_offset}",
            r.pos
        )));
    }

    Ok(FbModFile { version, profile, game_version, details, assets })
}

/// Every asset this mod modifies, in file order. See [`PatchedAsset`].
pub fn parse_patch_payload(path: impl AsRef<Path>) -> Result<Vec<PatchedAsset>, FbModError> {
    let data = fs::read(path)?;
    parse_patch_payload_bytes(&data)
}

pub fn parse_patch_payload_bytes(data: &[u8]) -> Result<Vec<PatchedAsset>, FbModError> {
    Ok(parse_file_bytes(data)?.assets)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a synthetic file matching the layout observed on real
    /// `NitroPower_*.fbmod` samples (profile omitted — it's not
    /// NUL-terminated in real files, see module docs).
    fn synthetic_fbmod(name: &str, image_slots: &[&str], paths: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(&[0x00, 0x01, 0x05, 0x00, 0x00, 0x00]); // unknown header bytes
        for s in [name, "hex", "Gameplay", "1.0.0", "a test mod"] {
            data.extend_from_slice(s.as_bytes());
            data.push(0);
        }
        for slot in image_slots {
            data.extend_from_slice(slot.as_bytes());
            data.push(0);
            data.extend_from_slice(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a]); // fake binary blob
            data.push(0);
        }
        for p in paths {
            data.extend_from_slice(p.as_bytes());
            data.push(0);
        }
        data
    }

    #[test]
    fn rejects_files_without_magic() {
        let err = parse_bytes(b"not a mod").unwrap_err();
        assert!(matches!(err, FbModError::InvalidMagic));
    }

    #[test]
    fn parses_synthetic_mod_with_screenshots_matching_observed_layout() {
        let paths = [
            "vehicles/tuning/performanceupgrades/nos/nos_6_power_config",
            "vehicles/tuning/performanceupgrades/nos/nos_5_power_config",
        ];
        let data = synthetic_fbmod(
            "Nitro Power 2x",
            &[
                "Icon",
                "Screenshot0",
                "Screenshot1",
                "Screenshot2",
                "Screenshot3",
            ],
            &paths,
        );
        let manifest = parse_bytes(&data).unwrap();

        assert_eq!(manifest.profile, None); // not recoverable, see module docs
        assert_eq!(manifest.name.as_deref(), Some("Nitro Power 2x"));
        assert_eq!(manifest.category.as_deref(), Some("Gameplay"));
        assert_eq!(manifest.mod_version.as_deref(), Some("1.0.0"));
        assert_eq!(manifest.description.as_deref(), Some("a test mod"));
        assert_eq!(manifest.asset_paths, paths);
    }

    #[test]
    fn parses_synthetic_mod_with_icon_only_no_screenshots() {
        // Matches the real NitroPower_2x.fbmod sample: only an "Icon"
        // slot, no Screenshot0..3 markers at all.
        let paths = ["vehicles/tuning/performanceupgrades/nos/nos_6_power_config"];
        let data = synthetic_fbmod("Nitro Power 2x", &["Icon"], &paths);
        let manifest = parse_bytes(&data).unwrap();
        assert_eq!(manifest.name.as_deref(), Some("Nitro Power 2x"));
        assert_eq!(manifest.asset_paths, paths);
    }

    /// One resource for [`synthetic_structured_fbmod`].
    struct TestResource<'a> {
        kind: u8,
        name: &'a str,
        flags: u8,
        handler: i32,
        size: i64,
        data: Option<&'a [u8]>,
        extra: Vec<u8>,
    }

    /// Builds a `.fbmod` in Frosty's real layout (module docs).
    fn synthetic_structured_fbmod(version: u32, resources: &[TestResource]) -> Vec<u8> {
        use sha1::{Digest, Sha1};
        let mut body = Vec::new();
        body.push(16);
        body.extend_from_slice(b"NeedForSpeedHeat");
        body.extend_from_slice(&1698353i32.to_le_bytes());
        let details = if version >= 5 { 6 } else { 5 };
        for s in ["Title", "Author", "Category", "1.0", "Description", "https://example"].iter().take(details) {
            body.extend_from_slice(s.as_bytes());
            body.push(0);
        }
        body.extend_from_slice(&(resources.len() as i32).to_le_bytes());
        let mut blobs: Vec<&[u8]> = Vec::new();
        for res in resources {
            body.push(res.kind);
            let index = match res.data {
                Some(d) => {
                    blobs.push(d);
                    blobs.len() as i32 - 1
                }
                None => -1,
            };
            body.extend_from_slice(&index.to_le_bytes());
            body.extend_from_slice(res.name.as_bytes());
            body.push(0);
            if let Some(d) = res.data {
                let sha1: [u8; 20] = Sha1::digest(d).into();
                body.extend_from_slice(&sha1);
                body.extend_from_slice(&res.size.to_le_bytes());
                body.push(res.flags);
                body.extend_from_slice(&res.handler.to_le_bytes());
                body.extend_from_slice(b"\0"); // userData
            }
            body.extend_from_slice(&0i32.to_le_bytes()); // bundlesToAdd
            body.extend_from_slice(&res.extra);
        }
        let header_len = 8 + 4 + 8 + 4;
        let data_offset = header_len + body.len();
        let mut out = Vec::new();
        out.extend_from_slice(b"FROSTY\0\x01");
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&(data_offset as i64).to_le_bytes());
        out.extend_from_slice(&(blobs.len() as i32).to_le_bytes());
        out.extend_from_slice(&body);
        let mut offset = 0u64;
        for b in &blobs {
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&(b.len() as u64).to_le_bytes());
            offset += b.len() as u64;
        }
        for b in &blobs {
            out.extend_from_slice(b);
        }
        out
    }

    fn res_extra(res_type: u32, rid: u64, meta: &[u8]) -> Vec<u8> {
        let mut v = res_type.to_le_bytes().to_vec();
        v.extend_from_slice(&rid.to_le_bytes());
        v.extend_from_slice(&(meta.len() as i32).to_le_bytes());
        v.extend_from_slice(meta);
        v
    }

    fn chunk_extra(fields: [u32; 4], h32: i32, first_mip: i32) -> Vec<u8> {
        let mut v: Vec<u8> = fields.iter().flat_map(|f| f.to_le_bytes()).collect();
        v.extend_from_slice(&h32.to_le_bytes());
        v.extend_from_slice(&first_mip.to_le_bytes());
        v
    }

    fn sample_resources() -> Vec<TestResource<'static>> {
        vec![
            TestResource { kind: 0, name: "Icon", flags: 0, handler: 0, size: 3, data: Some(b"png"), extra: vec![] },
            TestResource { kind: 1, name: "ui/a", flags: 0, handler: 0, size: 100, data: Some(b"ebx-block"), extra: vec![] },
            TestResource {
                kind: 2,
                name: "ui/a",
                flags: 0,
                handler: 0,
                size: 132,
                data: Some(b"res-block"),
                extra: res_extra(0x6bde20ba, 0x55dc, &[0x0c, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
            },
            TestResource {
                kind: 3,
                name: "4cf81925-2943-072a-eb81-087e340239f5",
                flags: FLAG_TOC_CHUNK,
                handler: 0,
                size: 0,
                data: Some(b"chunk-block"),
                extra: chunk_extra([0, 476, 0, 4096], 7, 0),
            },
            TestResource { kind: 1, name: "ui/new", flags: FLAG_ADDED, handler: 0, size: 5, data: Some(b"x"), extra: vec![] },
            TestResource {
                kind: 1,
                name: "localization/textdbs/en_us",
                flags: 0,
                handler: 0xdecff314u32 as i32,
                size: 2088,
                data: Some(b"merge-input"),
                extra: vec![],
            },
            TestResource { kind: 1, name: "ui/listed_only", flags: 0, handler: 0, size: 0, data: None, extra: vec![] },
            TestResource {
                kind: 4,
                name: "",
                flags: 0,
                handler: 0,
                size: 0,
                data: None,
                extra: b"win32/some_bundle\0\x01\x02\x03\x04".to_vec(),
            },
        ]
    }

    #[test]
    fn parses_every_resource_kind_by_the_real_layout() {
        for version in [4, 5] {
            let data = synthetic_structured_fbmod(version, &sample_resources());
            let file = parse_file_bytes(&data).unwrap_or_else(|e| panic!("v{version}: {e}"));
            assert_eq!(file.profile, "NeedForSpeedHeat");
            assert_eq!(file.details.len(), if version >= 5 { 6 } else { 5 });
            let a = &file.assets;
            assert_eq!(a.len(), 5, "icon, bundle and unmodified resources aren't assets");

            assert_eq!((a[0].kind.clone(), a[0].path.as_str()), (AssetKind::Ebx, "ui/a"));
            assert_eq!(a[0].block.as_deref(), Some(&b"ebx-block"[..]));
            assert_eq!(a[0].decompressed_size, 100);
            let sha: [u8; 20] = {
                use sha1::{Digest, Sha1};
                Sha1::digest(b"ebx-block").into()
            };
            assert_eq!(a[0].sha1, sha);

            match &a[1].kind {
                AssetKind::Res { res_type, res_rid, res_meta } => {
                    assert_eq!((*res_type, *res_rid, res_meta.len()), (0x6bde20ba, 0x55dc, 16));
                    assert_eq!(res_meta[4], 1);
                }
                other => panic!("expected res, got {other:?}"),
            }
            assert_eq!(a[1].block.as_deref(), Some(&b"res-block"[..]));

            match &a[2].kind {
                AssetKind::Chunk { guid, range_end, logical_size, h32, toc_chunk, .. } => {
                    assert_eq!(guid.to_string(), "4cf81925-2943-072a-eb81-087e340239f5");
                    assert_eq!((*range_end, *logical_size, *h32, *toc_chunk), (476, 4096, 7, true));
                }
                other => panic!("expected chunk, got {other:?}"),
            }

            assert_eq!(a[3].unsupported, Some(Unsupported::AddedAsset));
            assert_eq!(a[3].block, None);
            assert_eq!(a[4].unsupported, Some(Unsupported::CustomHandler(0xdecff314)));
            assert_eq!(a[4].block, None);
        }
    }

    #[test]
    fn manifest_lists_each_modified_asset_once() {
        let data = synthetic_structured_fbmod(5, &sample_resources());
        let m = parse_bytes(&data).unwrap();
        assert_eq!(m.name.as_deref(), Some("Title"));
        assert_eq!(
            m.asset_paths,
            ["ui/a", "4cf81925-2943-072a-eb81-087e340239f5", "ui/new", "localization/textdbs/en_us"]
        );
    }

    #[test]
    fn rejects_a_resource_list_that_does_not_end_at_the_data_table() {
        let mut data = synthetic_structured_fbmod(5, &sample_resources());
        // Shift dataOffset by one: the resource list now "ends" early.
        let off = i64::from_le_bytes(data[12..20].try_into().unwrap()) + 1;
        data[12..20].copy_from_slice(&off.to_le_bytes());
        assert!(matches!(parse_file_bytes(&data), Err(FbModError::MalformedPayload(_))));
    }

    /// Every real mod on the dev machine parses by the real layout, with
    /// the resource list ending exactly at the data table.
    #[test]
    #[ignore = "requires the real .fbmod files on the dev machine"]
    fn real_fbmod_files_parse_by_the_real_layout() {
        let dirs = [
            "/home/daelon4ik/Загрузки/NeedForSpeedHeat",
            "/home/daelon4ik/Загрузки/UNITE Heat 3.5 Online Pack",
            "/home/daelon4ik/Загрузки/NitroPowerMultipliers 728 1 2026-07-06T07-56Z psXnKKdNU/mods",
            "/home/daelon4ik/Загрузки/NOS Cheats-20-1-2-1742486182",
        ];
        let mut parsed = 0;
        for dir in dirs {
            for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{dir}: {e}")) {
                let path = entry.unwrap().path();
                if path.extension().is_none_or(|e| e != "fbmod") {
                    continue;
                }
                let data = std::fs::read(&path).unwrap();
                let file = parse_file_bytes(&data).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                assert!(!file.assets.is_empty(), "{}", path.display());
                for a in &file.assets {
                    if let Some(block) = &a.block {
                        use sha1::{Digest, Sha1};
                        let sha: [u8; 20] = Sha1::digest(block).into();
                        assert_eq!(sha, a.sha1, "{} in {}", a.path, path.display());
                    }
                }
                parsed += 1;
            }
        }
        assert!(parsed >= 20, "only {parsed} files found");
    }

    /// The counts behind the 2026-12-12 black-screen investigation.
    #[test]
    #[ignore = "requires the real UNITE Heat 3.5.fbmod"]
    fn real_unite_heat_resource_counts() {
        let path = "/home/daelon4ik/Загрузки/UNITE Heat 3.5 Online Pack/UNITE Heat 3.5.fbmod";
        let assets = parse_patch_payload(path).unwrap();
        let count = |label: &str| assets.iter().filter(|a| a.kind.label() == label).count();
        assert_eq!((count("ebx"), count("res"), count("chunk")), (8338, 285, 381));
        let unsupported: Vec<_> = assets.iter().filter(|a| a.unsupported.is_some()).map(|a| a.path.as_str()).collect();
        assert_eq!(unsupported, ["localization/textdbs/en_us", "ui/textures/brands/vehicle_brand_bmwnew"]);
        let logo: Vec<_> = assets.iter().filter(|a| a.path == "ui/textures/common/nfs_save_icon_logo").collect();
        assert_eq!(logo.len(), 1);
        assert!(matches!(logo[0].kind, AssetKind::Res { .. }));
    }

    #[test]
    fn structured_header_survives_printable_offset_bytes_and_empty_description() {
        // Shape of the real SpeedLimitRemover.fbmod: dataOffset 0x4371
        // ("qC" in ASCII) and an empty description.
        let mut data = Vec::new();
        data.extend_from_slice(b"FROSTY\x00\x01");
        data.extend_from_slice(&4u32.to_le_bytes());
        data.extend_from_slice(&0x4371u64.to_le_bytes());
        data.extend_from_slice(&0x82u32.to_le_bytes());
        data.push(16);
        data.extend_from_slice(b"NeedForSpeedHeat");
        data.extend_from_slice(&0x0019ea31u32.to_le_bytes());
        data.extend_from_slice(b"Speed Limit Removal\0AntiLoser\0Gameplay\x001.0\0\0");
        data.extend_from_slice(b"Icon\0\x01\x02\0vehicles/tuning/speed_config\0");
        let m = parse_bytes(&data).unwrap();
        assert_eq!(m.profile.as_deref(), Some("NeedForSpeedHeat"));
        assert_eq!(m.name.as_deref(), Some("Speed Limit Removal"));
        assert_eq!(m.unknown_tag.as_deref(), Some("AntiLoser"));
        assert_eq!(m.category.as_deref(), Some("Gameplay"));
        assert_eq!(m.mod_version.as_deref(), Some("1.0"));
        assert_eq!(m.description, None);
        assert_eq!(m.asset_paths, ["vehicles/tuning/speed_config"]);
    }

    #[test]
    fn falls_back_to_asset_paths_only_when_too_short_for_metadata() {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(b"junk\0");
        data.extend_from_slice(b"vehicles/tuning/nos_config\0");
        let manifest = parse_bytes(&data).unwrap();
        assert_eq!(manifest.profile, None);
        assert_eq!(manifest.name, None);
        assert_eq!(manifest.asset_paths, Vec::<String>::new());
    }
}
