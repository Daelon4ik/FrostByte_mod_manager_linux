//! Reader for Frosty's `.fbmod` mod format.
//!
//! The exact binary layout is not fully reverse-engineered yet (see
//! `docs/FILE_FORMATS.md` in the repo root for the raw findings from
//! hexdumping real mod files). What's confirmed on real `NitroPower_*.fbmod`
//! samples:
//! - files start with the magic string `FROSTY`;
//! - the game/tool "profile" name (e.g. `NeedForSpeedHeat`) is stored
//!   length-prefixed rather than NUL-terminated, right after a small
//!   numeric header — we don't parse it yet (see `profile` field below);
//! - immediately after that, five NUL-terminated printable-ASCII strings
//!   follow in a fixed order: mod name, an unidentified short tag (e.g.
//!   `"hex"`), category, mod version, description;
//! - after that come zero or more named embedded-image slot labels
//!   (`"Icon"`, and/or `"Screenshot0"`..`"Screenshot3"` if the mod ships
//!   screenshots) followed by binary image payloads, then the list of
//!   asset paths this mod patches (e.g.
//!   `vehicles/tuning/performanceupgrades/nos/nos_6_power_config`).
//!
//! Rather than guess the exact byte offsets/lengths of the numeric header
//! and the image slot labels (which vary depending on whether screenshots
//! are present), this parser takes the five metadata fields by fixed
//! position and recovers asset paths by content (any NUL-terminated
//! printable string containing `/`), skipping past that variable-length
//! middle section entirely. This degrades gracefully on files that don't
//! match the expected shape, rather than silently producing wrong offsets.

use crate::superbundle::{CompressionType, OodleBlockHeader};
use serde::Serialize;
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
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
    /// Asset paths this mod touches, e.g.
    /// `vehicles/tuning/performanceupgrades/nos/nos_6_power_config`.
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

/// One asset this mod replaces the content of. See [`parse_patch_payload`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PatchedAsset {
    pub path: String,
    /// SHA1 of `block` (the whole on-disk bytes: 8-byte Oodle header +
    /// compressed payload) - **not** of the decompressed content. Confirmed
    /// by hashing both and comparing against this field on real samples
    /// (see the 2026-09 dated update in `docs/FILE_FORMATS.md`). Used to
    /// pair each directory entry with its true record - see `block`'s docs.
    pub sha1: [u8; 20],
    /// Size of the new content once decompressed - matches `originalSize`
    /// in `BinaryBundle` metadata and `OodleBlockHeader::decompressed_size`
    /// of `block`.
    pub decompressed_size: u32,
    /// Raw on-disk bytes for this asset's replacement content: the same
    /// 8-byte big-endian Oodle block header format used inside `.cas` files
    /// (see [`crate::superbundle::OodleBlockHeader`]), followed by the
    /// compressed payload. Ready to be written as-is into a freshly created
    /// `.cas` file - no re-compression needed (see [`crate::install`]).
    ///
    /// `None` when no content block in the file hashes (via `sha1`, see
    /// above) to this record's declared `sha1` - directory-entry order does
    /// **not** match record-table order on larger, mixed-asset-type mods
    /// (confirmed on `UNITE Heat 3.5.fbmod`: a constant +344 offset for
    /// 8279 of 8623 records, with the remaining 344 directory entries
    /// being much larger multi-page blobs - very likely Chunk-type asset
    /// data - that don't hash-match any record at all). Positional zipping
    /// was tried first and silently produced wrong bytes for ~98% of a
    /// large mixed pack; matching by `sha1` instead is order-independent
    /// and both self-validating (a hash either matches or it doesn't) and
    /// honest about what it couldn't resolve. See `docs/FILE_FORMATS.md`.
    pub block: Option<Vec<u8>>,
}

/// Scans for NUL-terminated, printable, asset-path-shaped strings (the same
/// shape `FbModManifest::asset_paths` looks for) but keeps their byte
/// offset, since [`parse_patch_payload`] needs to read the fixed-layout
/// record surrounding each occurrence, not just the string.
fn scan_path_occurrences(data: &[u8]) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut i = MAGIC.len();
    while i < data.len() {
        if data[i] == 0 {
            i += 1;
            continue;
        }
        let Some(rel_end) = data[i..].iter().position(|&b| b == 0) else {
            break;
        };
        let end = i + rel_end;
        let run = &data[i..end];
        if run.len() > 3 && run.iter().all(|&b| (0x20..=0x7e).contains(&b)) {
            if let Ok(s) = std::str::from_utf8(run) {
                if is_asset_pathish(s) {
                    out.push((i, s));
                }
            }
        }
        i = end + 1;
    }
    out
}

/// Parses the affected-asset patch payload out of a `.fbmod` file: for each
/// asset the mod touches, the SHA1/size of its replacement content and the
/// raw compressed block holding that content.
///
/// This is a different (later, more complete) pass than
/// [`FbModManifest::asset_paths`], which only recovers the path strings.
/// The full layout, reverse-engineered and confirmed byte-for-byte against
/// both a live installed mod and, in this session, two structurally
/// different real mods (`NitroPower_*.fbmod`, patching `vehicles/tuning/...`
/// EBX configs, and `Nos_Cheats.fbmod`, patching a mix of `items/...` and
/// `vehicles/tuning/...` paths) — see `docs/FILE_FORMATS.md` section 6:
///
/// - a table of records, one per touched asset, anchored on each asset
///   path's byte offset (`flag: u8`, `index: u32 LE` *before* the
///   NUL-terminated path; `sha1: [u8; 20]`, `size: u32 LE` *after* it).
///   Simple EBX-config mods pad each record to a fixed 38-byte tail (14
///   zero bytes after `sha1`/`size`), but larger packs that also touch
///   Chunk-type assets (textures, meshes - identified internally by GUID)
///   carry extra, variable-length per-record metadata there instead - see
///   the 2026-09 dated update in `docs/FILE_FORMATS.md` for a real example
///   (a 45KB tail on the last record of a 9MB+ asset table). This parser
///   doesn't attempt to decode that extra metadata; see below for how it
///   locates the directory without needing to;
/// - immediately after the last record, a directory: 8 zero bytes + an
///   `icon_len: u64 LE` (duplicating a length recorded earlier in the
///   file, near the "Icon" label) + one `(cumulativeOffset: u64 LE,
///   blockTotalSize: u64 LE)` pair per record;
/// - a content area starting right after the directory: the mod's PNG icon
///   (`icon_len` bytes), then each record's Oodle block, read at
///   `content_start + cumulativeOffset`. On simple EBX-only mods
///   `cumulativeOffset[0] == icon_len` (the first block starts right after
///   the icon) and blocks are packed back-to-back with no gaps; larger
///   mods that also touch Chunk-type assets can widen the gap between the
///   icon and the first block (extra data sits there that isn't
///   reverse-engineered yet). The one invariant that held on every real
///   sample seen so far: the entries' `cumulativeOffset`s are
///   non-decreasing in table order, and the last one ends exactly at EOF.
///   [`parse_patch_payload_bytes`] uses that to locate the true end of the
///   (variable-length) last record: it searches forward for the offset
///   where reading the directory that way lands the final block exactly
///   on the last byte of the file.
///
/// Directory-entry order matches record-table order on small EBX-only mods
/// (confirmed on `NitroPower_*.fbmod`/`Nos_Cheats.fbmod`), but **not** on
/// larger, mixed-asset-type ones: on `UNITE Heat 3.5.fbmod` (8623 records)
/// entries are offset by a constant +344 for 8279 records, and the
/// remaining 344 entries are much larger multi-page blobs (very likely
/// Chunk-type asset data) that don't belong to any of the 8623 records at
/// all by that scheme. So entries are paired to records by content instead
/// of position: each entry's raw bytes are SHA1-hashed and looked up
/// against the sha1 every record already declares (confirmed this is what
/// that field actually is - see [`PatchedAsset::sha1`]'s docs, and the
/// 2026-09 dated update in `docs/FILE_FORMATS.md`). A record whose sha1
/// isn't found among any entry gets `block: None` rather than a guess.
pub fn parse_patch_payload(path: impl AsRef<Path>) -> Result<Vec<PatchedAsset>, FbModError> {
    let data = fs::read(path)?;
    parse_patch_payload_bytes(&data)
}

pub fn parse_patch_payload_bytes(data: &[u8]) -> Result<Vec<PatchedAsset>, FbModError> {
    if !data.starts_with(MAGIC) {
        return Err(FbModError::InvalidMagic);
    }

    struct Record {
        path: String,
        sha1: [u8; 20],
        size: u32,
        nul_end: usize,
    }

    let occurrences = scan_path_occurrences(data);
    if occurrences.is_empty() {
        return Err(FbModError::NoPatchPayload);
    }

    // Real asset records sit back-to-back with only a handful of header
    // bytes between them (every real sample seen so far stays well under
    // this). Large mods carry megabytes of Oodle-compressed block content
    // and the mod's PNG icon later in the file, which - purely by chance -
    // can contain byte runs that look like NUL-terminated path strings to
    // `scan_path_occurrences`. A large jump between consecutive occurrences
    // means we've walked off the end of the real table into that unrelated
    // binary content, so stop there rather than treating the false
    // positives as records.
    const MAX_INTER_RECORD_GAP: usize = 4096;
    let mut trimmed = Vec::with_capacity(occurrences.len());
    trimmed.push(occurrences[0]);
    for pair in occurrences.windows(2) {
        let (prev_offset, _) = pair[0];
        let (offset, _) = pair[1];
        if offset - prev_offset > MAX_INTER_RECORD_GAP {
            break;
        }
        trimmed.push(pair[1]);
    }

    let mut records = Vec::with_capacity(trimmed.len());
    for (offset, path) in trimmed {
        let nul_end = offset + path.len() + 1;
        if offset < 5 || nul_end + 24 > data.len() {
            return Err(FbModError::MalformedPayload(format!(
                "asset record for '{path}' runs past the start/end of the file"
            )));
        }
        let sha1: [u8; 20] = data[nul_end..nul_end + 20].try_into().unwrap();
        let size = u32::from_le_bytes(data[nul_end + 20..nul_end + 24].try_into().unwrap());
        records.push(Record {
            path: path.to_string(),
            sha1,
            size,
            nul_end,
        });
    }

    let n = records.len();
    let dir_size = 16 + n * 16;

    // The last record's trailing metadata isn't a fixed size (see the
    // module docs above), so search forward from the smallest possible
    // suffix (just sha1+size, no padding) for the offset where the
    // directory's `n` entries are all in-bounds, non-decreasing in
    // `cumulativeOffset` (they're written in table order), and the last
    // one ends exactly at EOF - real mods carrying only EBX-config assets
    // pack the content area tightly against EOF with no gap, and larger
    // mods that also touch Chunk-type assets (textures/meshes) can widen
    // the gap between the icon and the first Oodle block (extra
    // unidentified metadata sits there - not yet reverse-engineered, see
    // docs/FILE_FORMATS.md), so an exact end-of-file match is the only
    // invariant reliable enough to anchor on here.
    const MAX_SUFFIX_SEARCH: usize = 1 << 20;
    let last_nul_end = records[n - 1].nul_end;
    let mut located = None;
    for suffix in 24..=MAX_SUFFIX_SEARCH {
        let table_end = last_nul_end + suffix;
        if table_end + dir_size > data.len() {
            break;
        }
        let content_start = table_end + 16 + n * 16;
        let mut pos = table_end + 16;
        let mut entries = Vec::with_capacity(n);
        let mut prev_cumulative_offset = 0usize;
        let mut max_end = 0usize;
        let mut valid = true;
        for i in 0..n {
            let cumulative_offset = u64::from_le_bytes(data[pos..pos + 8].try_into().unwrap()) as usize;
            let block_total_size =
                u64::from_le_bytes(data[pos + 8..pos + 16].try_into().unwrap()) as usize;
            if i > 0 && cumulative_offset < prev_cumulative_offset {
                valid = false;
                break;
            }
            prev_cumulative_offset = cumulative_offset;
            let Some(block_end) = content_start
                .checked_add(cumulative_offset)
                .and_then(|v| v.checked_add(block_total_size))
            else {
                valid = false;
                break;
            };
            if block_end > data.len() {
                valid = false;
                break;
            }
            max_end = max_end.max(block_end);
            entries.push((cumulative_offset, block_total_size));
            pos += 16;
        }
        if valid && max_end == data.len() {
            located = Some((content_start, entries));
            break;
        }
    }
    let (content_start, entries) = located.ok_or_else(|| {
        FbModError::MalformedPayload(
            "couldn't locate the block directory - unrecognized record layout".to_string(),
        )
    })?;

    // Directory-entry order does not reliably match record-table order (see
    // `PatchedAsset::block`'s docs) - so pair each entry with its owning
    // record by content hash instead of position: hash every entry's raw
    // bytes and look it up against the sha1 each record already declares.
    let mut by_sha1: HashMap<[u8; 20], Vec<u8>> = HashMap::with_capacity(entries.len());
    for (cumulative_offset, block_total_size) in entries {
        let block_start = content_start + cumulative_offset;
        let block_end = block_start + block_total_size;
        if block_end > data.len() {
            return Err(FbModError::MalformedPayload(
                "a block directory entry runs past end of file".to_string(),
            ));
        }
        let block = data[block_start..block_end].to_vec();
        let mut hasher = Sha1::new();
        hasher.update(&block);
        let digest: [u8; 20] = hasher.finalize().into();
        by_sha1.insert(digest, block);
    }

    // On larger, mixed-asset-type mods, some records' blocks aren't
    // reachable through the directory at all: they sit in a second,
    // un-indexed run of back-to-back Oodle blocks (no `(cumulativeOffset,
    // size)` entries of their own) ahead of `content_start` - see
    // `recover_orphan_blocks`'s docs and `docs/FILE_FORMATS.md`'s later
    // 2026-09-13 update for how this was found (on `UNITE Heat
    // 3.5.fbmod`, all 344 of its previously-unresolved records this way).
    let still_wanted: HashSet<[u8; 20]> = records
        .iter()
        .map(|r| r.sha1)
        .filter(|sha1| !by_sha1.contains_key(sha1))
        .collect();
    if !still_wanted.is_empty() {
        by_sha1.extend(recover_orphan_blocks(data, content_start, &still_wanted));
    }

    let assets = records
        .into_iter()
        .map(|record| PatchedAsset {
            block: by_sha1.get(&record.sha1).cloned(),
            path: record.path,
            sha1: record.sha1,
            decompressed_size: record.size,
        })
        .collect();
    Ok(assets)
}

/// Recovers content blocks for records whose declared `sha1` isn't among
/// the main directory's entries, by scanning the rest of the file for
/// Oodle block headers directly and hashing each candidate the same way
/// `parse_patch_payload_bytes` hashes directory entries. Confirmed on
/// `UNITE Heat 3.5.fbmod` (8623 records): the main, `(cumulativeOffset,
/// size)`-directoried content region only covers 8279 of them - the
/// other 344 sit in a second, un-indexed run of back-to-back Oodle
/// blocks (same 8-byte header format, no directory of their own)
/// immediately *before* that region, ending exactly where it begins.
/// Scanning by content instead of assuming that exact layout is more
/// robust to mods shaped slightly differently and matches this format's
/// established "pair by hash, not position" approach (see
/// `PatchedAsset::block`'s docs).
///
/// `search_from` should be `content_start` (right after the main record
/// table and directory) so record-table bytes can't be
/// misinterpreted as block data. Only real Oodle-Kraken headers
/// (`compression_type == OodleKraken`, `check4bit == 0x7`, matching every
/// genuine block seen in this format so far) are treated as candidates,
/// which keeps the false-positive rate low enough (~1 in 4096 random
/// byte positions) that a linear byte-by-byte scan stays cheap even
/// across a multi-megabyte range - only real header-shaped candidates
/// get hashed.
fn recover_orphan_blocks(
    data: &[u8],
    search_from: usize,
    wanted: &HashSet<[u8; 20]>,
) -> HashMap<[u8; 20], Vec<u8>> {
    let mut found = HashMap::new();
    let mut remaining = wanted.clone();
    if remaining.is_empty() || data.len() < 8 {
        return found;
    }
    let last_start = data.len() - 8;
    for p in search_from..=last_start {
        if remaining.is_empty() {
            break;
        }
        let header_bytes: [u8; 8] = data[p..p + 8].try_into().unwrap();
        let header = OodleBlockHeader::parse(&header_bytes);
        if header.compression_type != CompressionType::OodleKraken || header.check4bit != 0x7 {
            continue;
        }
        let buffer_size = header.buffer_size as usize;
        if buffer_size == 0 {
            continue;
        }
        let Some(block_end) = p.checked_add(8).and_then(|v| v.checked_add(buffer_size)) else {
            continue;
        };
        if block_end > data.len() {
            continue;
        }
        let block = &data[p..block_end];
        let mut hasher = Sha1::new();
        hasher.update(block);
        let digest: [u8; 20] = hasher.finalize().into();
        if remaining.remove(&digest) {
            found.insert(digest, block.to_vec());
        }
    }
    found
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

    /// Builds a synthetic `.fbmod` matching the fully reverse-engineered
    /// patch-payload layout: magic + minimal metadata + a fixed-layout
    /// asset-record table + block directory + (icon, then N Oodle blocks)
    /// content area. Each "asset" gets a trivial single-Oodle-block payload
    /// via `crate::superbundle::OodleBlockHeader`, matching the real format
    /// used both in `.cas` files and inside `.fbmod` (see module docs).
    fn synthetic_fbmod_with_payload(assets: &[(&str, u32, &[u8])], icon: &[u8]) -> Vec<u8> {
        use crate::superbundle::{CompressionType, OodleBlockHeader};

        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        for s in ["Some Mod", "hex", "Gameplay", "1.0.0", "a test mod"] {
            data.extend_from_slice(s.as_bytes());
            data.push(0);
        }

        // Build each asset's on-disk Oodle block up front: the directory's
        // cumulative offsets need them, and so does the record table below -
        // a record's `sha1` field is the sha1 of this whole block (header +
        // compressed payload), not of the decompressed content (see
        // `PatchedAsset::sha1`'s docs).
        let blocks: Vec<Vec<u8>> = assets
            .iter()
            .map(|(_, size, compressed)| {
                let header = OodleBlockHeader {
                    flags: 0,
                    decompressed_size: *size,
                    compression_type: CompressionType::OodleKraken,
                    check4bit: 0x7,
                    buffer_size: compressed.len() as u32,
                };
                let mut block = header.to_bytes().to_vec();
                block.extend_from_slice(compressed);
                block
            })
            .collect();

        // Asset-record table.
        for (i, ((path, size, _), block)) in assets.iter().zip(&blocks).enumerate() {
            data.push(0x01); // flag
            data.extend_from_slice(&((i + 1) as u32).to_le_bytes()); // index
            data.extend_from_slice(path.as_bytes());
            data.push(0);
            let mut hasher = Sha1::new();
            hasher.update(block);
            let sha1: [u8; 20] = hasher.finalize().into();
            data.extend_from_slice(&sha1);
            data.extend_from_slice(&size.to_le_bytes());
            data.extend(std::iter::repeat_n(0u8, 14));
        }

        // Directory: 8 zero bytes + icon_len + N * (cumulativeOffset, blockTotalSize).
        data.extend(std::iter::repeat_n(0u8, 8));
        data.extend_from_slice(&(icon.len() as u64).to_le_bytes());
        let mut cumulative = icon.len() as u64;
        for block in &blocks {
            data.extend_from_slice(&cumulative.to_le_bytes());
            data.extend_from_slice(&(block.len() as u64).to_le_bytes());
            cumulative += block.len() as u64;
        }

        // Content area: icon, then blocks back-to-back.
        data.extend_from_slice(icon);
        for block in &blocks {
            data.extend_from_slice(block);
        }

        data
    }

    #[test]
    fn parses_patch_payload_with_multiple_assets() {
        let icon = [0x89u8, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0xAB, 0xCD];
        let assets = [
            ("vehicles/tuning/nos_a_config", 1568u32, &[1u8, 2, 3, 4, 5][..]),
            ("vehicles/tuning/nos_b_config", 1568u32, &[6u8, 7, 8][..]),
        ];
        let data = synthetic_fbmod_with_payload(&assets, &icon);

        let patched = parse_patch_payload_bytes(&data).unwrap();
        assert_eq!(patched.len(), 2);
        assert_eq!(patched[0].path, "vehicles/tuning/nos_a_config");
        assert_eq!(patched[0].decompressed_size, 1568);
        assert_eq!(patched[1].path, "vehicles/tuning/nos_b_config");

        // Each recovered block must itself parse as a valid Oodle block
        // header matching the declared decompressed size.
        for (asset, (_, size, compressed)) in patched.iter().zip(assets.iter()) {
            let block = asset.block.as_ref().expect("block resolved by sha1");
            let header_bytes: [u8; 8] = block[0..8].try_into().unwrap();
            let header = crate::superbundle::OodleBlockHeader::parse(&header_bytes);
            assert_eq!(header.decompressed_size, *size);
            assert_eq!(header.check4bit, 0x7);
            assert_eq!(&block[8..], *compressed);
        }
    }

    /// Regression test for a real 96MB community pack
    /// (`UNITE Heat 3.5.fbmod`) that broke the original fixed-38-byte-tail
    /// assumption: most of its 8623 touched assets are plain EBX configs,
    /// but it also patches Chunk-type assets (textures/meshes, identified
    /// by GUID) whose records carry extra, variable-length metadata -
    /// including one record with a ~45KB tail right before the block
    /// directory. See the module docs above and the 2026-09 dated update in
    /// `docs/FILE_FORMATS.md` for how the parser locates the directory
    /// without needing to decode that extra metadata.
    ///
    /// Directory-entry order does not match record-table order here (see
    /// `PatchedAsset::block`'s docs), so blocks are paired to records by
    /// sha1 instead of position. That resolves 8279 of the 8623 records;
    /// the remaining 344 (much larger, multi-page blobs that don't hash to
    /// any of the 8623 declared sha1s - very likely the Chunk-type assets)
    /// stay `block: None` rather than getting a guessed pairing. See
    /// docs/FILE_FORMATS.md for what's still open before those 344 can be
    /// installed too.
    #[test]
    #[ignore = "requires a real .fbmod sample file; run manually with `cargo test -- --ignored`"]
    fn real_large_multi_asset_type_fbmod_locates_directory_without_fixed_suffix_assumption() {
        let path = "/home/daelon4ik/Загрузки/UNITE Heat Online Pack-37-3-5-1755965922/UNITE Heat 3.5 Online Pack/UNITE Heat 3.5.fbmod";
        let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
        let assets = parse_patch_payload_bytes(&data).unwrap_or_else(|e| panic!("parse {path}: {e}"));

        assert_eq!(assets.len(), 8623);
        assert_eq!(
            assets[0].path,
            "gameplay/rewards/scoring_speedtrapactivitiesbaseheat_gold"
        );
        assert_eq!(
            assets[assets.len() - 1].path,
            "vehicles/customization/swatches/_recategorizeddecals/d_logotype_tintable_05/aatomotion_aatomotion_m"
        );

        let resolved = assets.iter().filter(|a| a.block.is_some()).count();
        // Was 8279/344 before `recover_orphan_blocks` (see its docs and
        // `docs/FILE_FORMATS.md`'s later 2026-09-13 update): 343 of the
        // 344 originally-unresolved records turned out to have their
        // block in a second, undirected run of back-to-back Oodle blocks
        // ahead of the main directory's content, not reachable through
        // `(cumulativeOffset, size)` entries at all. The one still
        // unresolved (`localization/textdbs/en_us`) has a non-standard
        // record tail and wasn't found as a Kraken block anywhere in the
        // file by exhaustive search - cause still open.
        assert_eq!(resolved, 8622, "sha1-resolved block count");
        assert_eq!(assets.len() - resolved, 1, "unresolved block count");
        let still_unresolved: Vec<&str> = assets
            .iter()
            .filter(|a| a.block.is_none())
            .map(|a| a.path.as_str())
            .collect();
        assert_eq!(still_unresolved, vec!["localization/textdbs/en_us"]);
    }

    #[test]
    fn rejects_patch_payload_without_any_asset_paths() {
        let mut data = Vec::new();
        data.extend_from_slice(MAGIC);
        data.extend_from_slice(b"nothing pathlike here\0");
        let err = parse_patch_payload_bytes(&data).unwrap_err();
        assert!(matches!(err, FbModError::NoPatchPayload));
    }

    /// Validates the payload parser against real `.fbmod` files on this
    /// machine (not available in CI / other checkouts - hence `#[ignore]`).
    /// Covers two structurally different real mods per the open TODO in
    /// `docs/FILE_FORMATS.md` ("подтвердить гипотезу... на моде другого
    /// типа"): `NitroPower_2x` (31 `vehicles/tuning/...` EBX configs) and
    /// `Nos_Cheats` (8 assets mixing `items/...` and `vehicles/tuning/...`
    /// paths). For both: every recovered block's Oodle header must report
    /// the declared decompressed size, and the last block must end exactly
    /// at EOF (both confirmed by the throwaway research script that
    /// preceded this port).
    #[test]
    #[ignore = "requires real .fbmod sample files; run manually with `cargo test -- --ignored`"]
    fn real_fbmod_files_patch_payload_matches_documented_findings() {
        use crate::superbundle::OodleBlockHeader;

        let cases: [(&str, usize, &str); 2] = [
            (
                "/home/daelon4ik/Загрузки/FrostyModManager (2)/Mods/NeedForSpeedHeat/NitroPower_2x.fbmod",
                31,
                "vehicles/tuning/performanceupgrades/nos/nos_6_power_config",
            ),
            (
                "/home/daelon4ik/Загрузки/NOS Cheats-20-1-2-1742486182/Nos_Cheats.fbmod",
                8,
                "items/performanceitems/nositems/nos_3_oneshot",
            ),
        ];

        for (path, expected_count, first_path) in cases {
            let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {path}: {e}"));
            let assets = parse_patch_payload_bytes(&data).unwrap_or_else(|e| panic!("parse {path}: {e}"));
            assert_eq!(assets.len(), expected_count, "asset count for {path}");
            assert_eq!(assets[0].path, first_path, "first asset path for {path}");

            for asset in &assets {
                let block = asset
                    .block
                    .as_ref()
                    .unwrap_or_else(|| panic!("block unresolved for {} in {path}", asset.path));
                let header_bytes: [u8; 8] = block[0..8].try_into().unwrap();
                let header = OodleBlockHeader::parse(&header_bytes);
                assert_eq!(
                    header.decompressed_size, asset.decompressed_size,
                    "block header decompressed_size mismatch for {} in {path}",
                    asset.path
                );
                assert_eq!(header.check4bit, 0x7, "check4bit for {} in {path}", asset.path);
                assert_eq!(block.len() as u32, 8 + header.buffer_size);
            }
        }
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
