//! Reader for Frostbite's per-superbundle `.toc`/`.sb` format
//! (`Manifest2019AssetLoader`/`BinaryBundle`), as reverse-engineered and
//! validated against the real NFS Heat install — see
//! `docs/FILE_FORMATS.md` ("Директория бандла..." and the 2026-09-10
//! update) for the byte-layout writeup and validation methodology this
//! module implements. All multi-byte fields in the `.toc` header and
//! bundle table, and inside `BinaryBundle`, are big-endian; string tables
//! are little-endian-agnostic NUL-terminated ASCII.

use std::fmt;

/// Size of the common `toc`-file header (magic + a fixed-size block that,
/// for Frostbite versions newer than 2014.4.11 like NFS Heat, is a
/// passthrough — never XOR-deobfuscated) that precedes the real body of
/// both `layout.toc` and per-superbundle `.toc` files.
const TOC_HEADER_SIZE: usize = 0x22C;
const TOC_MAGIC: [u8; 4] = [0x00, 0xD1, 0xCE, 0x01];

#[derive(Debug, thiserror::Error)]
pub enum SuperbundleError {
    #[error("not a .toc file (missing 00 D1 CE 01 magic)")]
    InvalidMagic,
    #[error("file too short: expected at least {expected} bytes, got {actual}")]
    TooShort { expected: usize, actual: usize },
    #[error("HasCompressedNames (huffman bundle names) is not supported by this reader")]
    CompressedNamesUnsupported,
    #[error("unknown file identifier flag {0:#x} at asset index {1}")]
    UnknownFileIdentifierFlag(u8, usize),
    #[error("malformed string table: no NUL terminator at offset {0}")]
    UnterminatedString(usize),
    #[error("asset name '{0}' not found in bundle")]
    AssetNotFound(String),
    #[error("asset '{0}' shares its CasFileIdentifier with a preceding asset (file identifier flag 0) - can't redirect it alone without resizing the bundle")]
    SharedCasIdentifier(String),
}

fn read_cstr(data: &[u8], offset: usize) -> Result<(&str, usize), SuperbundleError> {
    let end = data[offset..]
        .iter()
        .position(|&b| b == 0)
        .ok_or(SuperbundleError::UnterminatedString(offset))?
        + offset;
    let s = std::str::from_utf8(&data[offset..end]).unwrap_or_default();
    Ok((s, end + 1))
}

fn u32be(data: &[u8], off: usize) -> u32 {
    u32::from_be_bytes(data[off..off + 4].try_into().unwrap())
}
fn i32be(data: &[u8], off: usize) -> i32 {
    i32::from_be_bytes(data[off..off + 4].try_into().unwrap())
}
fn u64be(data: &[u8], off: usize) -> u64 {
    u64::from_be_bytes(data[off..off + 8].try_into().unwrap())
}

/// Whether a bundle's data lives inside the `.sb` file or inline in the
/// `.toc` itself, per the top 2 bits of the bundle table's `bundleSizeRaw`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleLoadFlag {
    InSuperbundle,
    InlineInToc,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleEntry {
    pub name: String,
    pub load_flag: BundleLoadFlag,
    pub size: u32,
    /// Absolute byte offset of this bundle's `BinaryBundle` within the file
    /// selected by `load_flag` (the `.sb`, normally).
    pub offset: u64,
}

/// Parses a per-superbundle `.toc` file's `Manifest2019` bundle table.
pub fn parse_toc(data: &[u8]) -> Result<Vec<BundleEntry>, SuperbundleError> {
    if data.len() < 4 || data[0..4] != TOC_MAGIC {
        return Err(SuperbundleError::InvalidMagic);
    }
    if data.len() < TOC_HEADER_SIZE + 0x30 {
        return Err(SuperbundleError::TooShort {
            expected: TOC_HEADER_SIZE + 0x30,
            actual: data.len(),
        });
    }
    let body = &data[TOC_HEADER_SIZE..];

    let bundle_data_offset = u32be(body, 0x04) as usize;
    let bundles_count = i32be(body, 0x08).max(0) as usize;
    let names_offset = u32be(body, 0x20) as usize;
    let flags = i32be(body, 0x2C);
    if flags & 0b100 != 0 {
        return Err(SuperbundleError::CompressedNamesUnsupported);
    }

    let mut bundles = Vec::with_capacity(bundles_count);
    for i in 0..bundles_count {
        let entry_off = bundle_data_offset + i * 16;
        let name_offset = i32be(body, entry_off) as usize;
        let bundle_size_raw = u32be(body, entry_off + 4);
        let bundle_offset = u64be(body, entry_off + 8);
        let load_flag = if (bundle_size_raw >> 30) & 0b11 == 0 {
            BundleLoadFlag::InSuperbundle
        } else {
            BundleLoadFlag::InlineInToc
        };
        let size = bundle_size_raw & 0x3FFF_FFFF;
        let (name, _) = read_cstr(body, names_offset + name_offset)?;
        bundles.push(BundleEntry {
            name: name.to_string(),
            load_flag,
            size,
            offset: bundle_offset,
        });
    }
    Ok(bundles)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetMeta {
    pub name: String,
    pub original_size: u32,
}

/// The parsed `BinaryBundle` (list of ebx/res/chunk assets) at a given
/// bundle offset within an `.sb` file. `.sb` files are read raw (no
/// `TOC_HEADER_SIZE` skip, no deobfuscation) — `bundle_offset` is absolute
/// from the start of the file, taken from `BundleEntry::offset`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinaryBundle {
    pub ebx: Vec<AssetMeta>,
    pub res: Vec<AssetMeta>,
    pub total_count: usize,
    location_offset: u64,
    data_offset: u64,
    bundle_offset: u64,
    /// Absolute byte offset of the `{nameOffset, originalSize}` table for
    /// ebx (then res, immediately after) - `ebx_table_offset + i*8 + 4` is
    /// where asset `i`'s `originalSize` field lives, needed by
    /// `plan_patch` to edit it in place.
    ebx_table_offset: usize,
    res_table_offset: usize,
}

const STANDARD_MAGIC: u32 = 0xED1C_EDB8;
const SALT: u32 = 0x7065_636E; // "pecn"

impl BinaryBundle {
    pub fn parse(sb: &[u8], bundle_offset: u64) -> Result<Self, SuperbundleError> {
        let off = bundle_offset as usize;
        let bundle_meta_offset = i32be(sb, off) as i64;
        let location_offset = u32be(sb, off + 0x08) as u64;
        let total_count = i32be(sb, off + 0x0C).max(0) as usize;
        let data_offset = u32be(sb, off + 0x10) as u64;

        let base = (bundle_offset as i64 + bundle_meta_offset) as usize;
        let magic = u32be(sb, base + 0x04) ^ SALT;
        let total = u32be(sb, base + 0x08) as usize;
        let ebx_count = i32be(sb, base + 0x0C).max(0) as usize;
        let res_count = i32be(sb, base + 0x10).max(0) as usize;
        let strings_offset = u32be(sb, base + 0x18) as usize;

        let contains_sha1 = magic == STANDARD_MAGIC;
        let mut pos = base + 0x24;
        if contains_sha1 {
            pos += total * 20;
        }
        let strings_base = base + 4 + strings_offset;

        let read_assets = |count: usize, pos: &mut usize| -> Result<Vec<AssetMeta>, SuperbundleError> {
            let mut out = Vec::with_capacity(count);
            for _ in 0..count {
                let name_offset = u32be(sb, *pos) as usize;
                let original_size = u32be(sb, *pos + 4);
                *pos += 8;
                let (name, _) = read_cstr(sb, strings_base + name_offset)?;
                out.push(AssetMeta {
                    name: name.to_string(),
                    original_size,
                });
            }
            Ok(out)
        };
        let ebx_table_offset = pos;
        let ebx = read_assets(ebx_count, &mut pos)?;
        let res_table_offset = pos;
        let res = read_assets(res_count, &mut pos)?;

        Ok(BinaryBundle {
            ebx,
            res,
            total_count,
            location_offset,
            data_offset,
            bundle_offset,
            ebx_table_offset,
            res_table_offset,
        })
    }

    /// All asset names in the fixed ebx-then-res-then-chunk order used by
    /// `asset_locations` (chunks aren't decoded into `AssetMeta` yet, only
    /// counted towards `total_count`, so this only covers ebx+res).
    pub fn ebx_and_res_names(&self) -> impl Iterator<Item = &str> {
        self.ebx.iter().chain(self.res.iter()).map(|a| a.name.as_str())
    }

    /// Resolves every ebx/res/chunk asset in this bundle to a
    /// `CasFileIdentifier` + absolute offset/size within that `.cas`, by
    /// walking the file-identifier-flags array and the offset/size data
    /// array in lockstep (see FILE_FORMATS.md for why these are two
    /// separate cursors advancing together, not one).
    pub fn asset_locations(&self, sb: &[u8]) -> Result<Vec<AssetLocation>, SuperbundleError> {
        let flags_start = (self.bundle_offset + self.location_offset) as usize;
        let mut data_cursor = (self.bundle_offset + self.data_offset) as usize;
        let mut results = Vec::with_capacity(self.total_count);
        let mut prev_ident = CasFileIdentifier::default();
        for i in 0..self.total_count {
            let flag = sb[flags_start + i];
            let ident = match flag {
                0 => prev_ident,
                1 => {
                    let v = u32be(sb, data_cursor);
                    data_cursor += 4;
                    CasFileIdentifier::from_single(v)
                }
                0x80 => {
                    let v1 = u32be(sb, data_cursor);
                    data_cursor += 4;
                    let v2 = u32be(sb, data_cursor);
                    data_cursor += 4;
                    CasFileIdentifier::from_pair(v1, v2)
                }
                other => return Err(SuperbundleError::UnknownFileIdentifierFlag(other, i)),
            };
            let offset = u32be(sb, data_cursor);
            data_cursor += 4;
            let size = u32be(sb, data_cursor);
            data_cursor += 4;
            prev_ident = ident;
            results.push(AssetLocation { ident, offset, size });
        }
        Ok(results)
    }

    /// Convenience: find an ebx or res asset by exact name and resolve its
    /// `.cas` location in one call.
    pub fn find_asset_location(
        &self,
        sb: &[u8],
        asset_name: &str,
    ) -> Result<AssetLocation, SuperbundleError> {
        let idx = self
            .ebx_and_res_names()
            .position(|n| n == asset_name)
            .ok_or_else(|| SuperbundleError::AssetNotFound(asset_name.to_string()))?;
        let locations = self.asset_locations(sb)?;
        Ok(locations[idx])
    }

    /// Computes the in-place byte edits needed to redirect the named
    /// assets to `cas_index` in a freshly written `.cas` file, without
    /// resizing `.sb` at all — see [`SbEdit`] and `docs/FILE_FORMATS.md`
    /// "ModData: как реально патчится игра". Since patched assets live in
    /// a separate `.cas` (not inline in `.sb`), only a handful of
    /// fixed-width fields per asset ever need to change: the
    /// `CasFileIdentifier`, the offset/size pointing into that `.cas`, and
    /// the `originalSize` in this bundle's own metadata table. The
    /// containing `.toc`'s bundle table doesn't need any edits either,
    /// since the bundle's byte range within `.sb` doesn't move or resize.
    ///
    /// Returns an error if a targeted asset uses file-identifier flag `0`
    /// ("reuse the previous asset's identifier") — un-sharing that would
    /// require resizing the data array, which this surgical approach
    /// doesn't support (a real blocker only for assets that happen to sit
    /// in the middle of a run sharing one CAS file; picking a different,
    /// non-shared touched asset, or extending this to also redirect the
    /// sharing group, are both viable follow-ups).
    pub fn plan_patch(
        &self,
        sb: &[u8],
        cas_index: u32,
        targets: &std::collections::HashMap<&str, PatchTarget>,
    ) -> Result<Vec<SbEdit>, SuperbundleError> {
        let mut edits = Vec::new();
        let flags_start = (self.bundle_offset + self.location_offset) as usize;
        let mut data_cursor = (self.bundle_offset + self.data_offset) as usize;

        for (i, name) in self.ebx_and_res_names().enumerate() {
            let flag = sb[flags_start + i];
            let ident_offset = data_cursor;
            let ident_len = match flag {
                0 => 0,
                1 => 4,
                0x80 => 8,
                other => return Err(SuperbundleError::UnknownFileIdentifierFlag(other, i)),
            };
            data_cursor += ident_len;
            let offset_field_offset = data_cursor;
            data_cursor += 4;
            let size_field_offset = data_cursor;
            data_cursor += 4;

            let Some(target) = targets.get(name) else {
                continue;
            };
            if ident_len == 0 {
                return Err(SuperbundleError::SharedCasIdentifier(name.to_string()));
            }

            let new_ident = CasFileIdentifier {
                is_patch: true,
                install_chunk: 0,
                cas: cas_index,
            };
            if ident_len == 4 {
                edits.push(SbEdit {
                    offset: ident_offset,
                    bytes: new_ident.to_single().to_be_bytes().to_vec(),
                });
            } else {
                let (v1, v2) = new_ident.to_pair();
                edits.push(SbEdit {
                    offset: ident_offset,
                    bytes: v1.to_be_bytes().to_vec(),
                });
                edits.push(SbEdit {
                    offset: ident_offset + 4,
                    bytes: v2.to_be_bytes().to_vec(),
                });
            }
            edits.push(SbEdit {
                offset: offset_field_offset,
                bytes: target.cas_offset.to_be_bytes().to_vec(),
            });
            edits.push(SbEdit {
                offset: size_field_offset,
                bytes: target.cas_size.to_be_bytes().to_vec(),
            });

            let is_ebx = i < self.ebx.len();
            let (table_offset, local_index) = if is_ebx {
                (self.ebx_table_offset, i)
            } else {
                (self.res_table_offset, i - self.ebx.len())
            };
            edits.push(SbEdit {
                offset: table_offset + local_index * 8 + 4,
                bytes: target.new_original_size.to_be_bytes().to_vec(),
            });
        }
        Ok(edits)
    }
}

/// One fixed-width in-place overwrite to apply to a `.sb` file's bytes —
/// never changes the file's length. See [`BinaryBundle::plan_patch`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SbEdit {
    pub offset: usize,
    pub bytes: Vec<u8>,
}

impl SbEdit {
    pub fn apply_all(edits: &[SbEdit], sb: &mut [u8]) {
        for edit in edits {
            sb[edit.offset..edit.offset + edit.bytes.len()].copy_from_slice(&edit.bytes);
        }
    }
}

/// Where a patched asset's new content will live once written: its length
/// (for the `BinaryBundle` metadata's `originalSize`) and its Oodle
/// block's position/size in a freshly written `.cas` file (`cas_size` is
/// the whole on-disk block including the 8-byte header, matching how the
/// original data is laid out - see `docs/FILE_FORMATS.md`).
#[derive(Debug, Clone, Copy)]
pub struct PatchTarget {
    pub new_original_size: u32,
    pub cas_offset: u32,
    pub cas_size: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CasFileIdentifier {
    pub is_patch: bool,
    pub install_chunk: u32,
    pub cas: u32,
}

impl CasFileIdentifier {
    fn from_single(v: u32) -> Self {
        Self {
            is_patch: (v >> 16) & 0xFF != 0,
            install_chunk: (v >> 8) & 0xFF,
            cas: v & 0xFF,
        }
    }
    fn from_pair(v1: u32, v2: u32) -> Self {
        Self {
            is_patch: (v1 >> 16) & 0xFF != 0,
            install_chunk: ((v1 << 16) & 0xFFFF_0000) | ((v2 >> 16) & 0xFFFF),
            cas: v2 & 0xFFFF,
        }
    }

    /// Inverse of `from_single` - only valid when `install_chunk`/`cas` fit
    /// in the single-`u32` encoding's narrower fields (8/8 bits).
    fn to_single(self) -> u32 {
        ((self.is_patch as u32) << 16) | ((self.install_chunk & 0xFF) << 8) | (self.cas & 0xFF)
    }

    /// Inverse of `from_pair`.
    fn to_pair(self) -> (u32, u32) {
        let v1 = ((self.is_patch as u32) << 16) | (self.install_chunk >> 16);
        let v2 = ((self.install_chunk & 0xFFFF) << 16) | (self.cas & 0xFFFF);
        (v1, v2)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssetLocation {
    pub ident: CasFileIdentifier,
    /// Absolute byte offset of the 8-byte Oodle block header within the
    /// resolved `.cas` file.
    pub offset: u32,
    /// Total on-disk size of this asset's data in the `.cas`, i.e.
    /// `8 + bufferSize` of the Oodle block at `offset` (see
    /// `OodleBlockHeader`).
    pub size: u32,
}

/// Known Frostbite block compression types (`FrostySdk/IO/Compression/
/// CompressionType.cs`); see FILE_FORMATS.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompressionType {
    None,
    ZLib,
    Lz4,
    ZStd,
    OodleKraken,
    OodleSelkie,
    OodleLeviathan,
    Other(u8),
}

impl From<u8> for CompressionType {
    fn from(v: u8) -> Self {
        match v & 0x7F {
            0x00 => CompressionType::None,
            0x02 => CompressionType::ZLib,
            0x09 => CompressionType::Lz4,
            0x0F => CompressionType::ZStd,
            0x11 => CompressionType::OodleKraken,
            0x15 => CompressionType::OodleSelkie,
            0x19 => CompressionType::OodleLeviathan,
            other => CompressionType::Other(other),
        }
    }
}

impl CompressionType {
    fn to_byte(self) -> u8 {
        match self {
            CompressionType::None => 0x00,
            CompressionType::ZLib => 0x02,
            CompressionType::Lz4 => 0x09,
            CompressionType::ZStd => 0x0F,
            CompressionType::OodleKraken => 0x11,
            CompressionType::OodleSelkie => 0x15,
            CompressionType::OodleLeviathan => 0x19,
            CompressionType::Other(v) => v,
        }
    }
}

/// The 8-byte big-endian "packed block header" prefixing every compressed
/// data block in a `.cas` file (and elsewhere in Frostbite). See
/// FILE_FORMATS.md "формат блока и алгоритм сжатия".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OodleBlockHeader {
    pub flags: u8,
    pub decompressed_size: u32,
    pub compression_type: CompressionType,
    /// Should be `0x7` for genuine cas blocks (`Cas.cs` asserts this).
    pub check4bit: u8,
    /// Compressed size on disk, immediately following this 8-byte header
    /// (irrelevant when `compression_type == None`, see `Cas.cs`).
    pub buffer_size: u32,
}

impl OodleBlockHeader {
    pub fn parse(bytes: &[u8; 8]) -> Self {
        let packed = u64::from_be_bytes(*bytes);
        OodleBlockHeader {
            flags: ((packed >> 56) & 0xFF) as u8,
            decompressed_size: ((packed >> 32) & 0x00FF_FFFF) as u32,
            compression_type: (((packed >> 24) & 0xFF) as u8).into(),
            check4bit: ((packed >> 20) & 0xF) as u8,
            buffer_size: (packed & 0x000F_FFFF) as u32,
        }
    }

    /// Inverse of `parse` - builds a fresh block header for newly
    /// compressed data. `decompressed_size` must fit 24 bits and
    /// `buffer_size` must fit 20 bits (true for any single Frostbite
    /// block: `MaxBufferSize` profiles cap at 65536 - see
    /// `docs/FILE_FORMATS.md`).
    pub fn to_bytes(&self) -> [u8; 8] {
        let packed = ((self.flags as u64) << 56)
            | (((self.decompressed_size as u64) & 0x00FF_FFFF) << 32)
            | ((self.compression_type.to_byte() as u64) << 24)
            | (((self.check4bit as u64) & 0xF) << 20)
            | ((self.buffer_size as u64) & 0x000F_FFFF);
        packed.to_be_bytes()
    }
}

impl fmt::Display for CompressionType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_toc(bundle_name: &str, bundle_offset: u64) -> Vec<u8> {
        let mut data = vec![0u8; TOC_HEADER_SIZE];
        data[0..4].copy_from_slice(&TOC_MAGIC);

        let mut body = vec![0u8; 0x30];
        // bundleDataOffset = 0x30 (right after this fixed header region)
        body[0x04..0x08].copy_from_slice(&(0x30u32).to_be_bytes());
        body[0x08..0x0C].copy_from_slice(&(1i32).to_be_bytes()); // bundlesCount
        // namesOffset = 0x30 + 16 (one 16-byte bundle table entry)
        let names_offset = 0x30 + 16;
        body[0x20..0x24].copy_from_slice(&(names_offset as u32).to_be_bytes());
        body[0x2C..0x30].copy_from_slice(&(1i32).to_be_bytes()); // flags = HasBaseBundles

        // bundle table entry at 0x30: nameOffset=0, bundleSizeRaw (loadFlag=0, size=123), bundleOffset
        body.extend_from_slice(&(0i32).to_be_bytes());
        body.extend_from_slice(&(123u32).to_be_bytes());
        body.extend_from_slice(&bundle_offset.to_be_bytes());

        // names table
        body.extend_from_slice(bundle_name.as_bytes());
        body.push(0);

        data.extend_from_slice(&body);
        data
    }

    #[test]
    fn rejects_bad_magic() {
        let err = parse_toc(b"not a toc").unwrap_err();
        assert!(matches!(err, SuperbundleError::InvalidMagic));
    }

    #[test]
    fn parses_single_bundle_toc() {
        let data = synthetic_toc("Win32/vehicles/test_bundle", 999);
        let bundles = parse_toc(&data).unwrap();
        assert_eq!(bundles.len(), 1);
        assert_eq!(bundles[0].name, "Win32/vehicles/test_bundle");
        assert_eq!(bundles[0].load_flag, BundleLoadFlag::InSuperbundle);
        assert_eq!(bundles[0].size, 123);
        assert_eq!(bundles[0].offset, 999);
    }

    /// Builds a synthetic `.sb` bundle matching the real observed layout:
    /// header (0x20 bytes) + BinaryBundle meta (magic/counts/strings) +
    /// file-identifier-flags array + offset/size data array.
    fn synthetic_sb_bundle(ebx: &[(&str, u32)], res: &[(&str, u32)]) -> Vec<u8> {
        let bundle_meta_offset: i32 = 0x20;
        let total_count = ebx.len() + res.len();

        // Build strings table and per-asset (nameOffset, originalSize) entries.
        let mut strings = Vec::new();
        let mut name_offsets = Vec::new();
        for (name, _) in ebx.iter().chain(res.iter()) {
            name_offsets.push(strings.len() as u32);
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }

        let mut meta = Vec::new();
        // size placeholder (patched at the end), magic^salt, totalCount, ebxCount, resCount, chunkCount
        meta.extend_from_slice(&0u32.to_be_bytes()); // size (unused by parser)
        meta.extend_from_slice(&(STANDARD_MAGIC ^ SALT).to_be_bytes());
        meta.extend_from_slice(&(total_count as u32).to_be_bytes());
        meta.extend_from_slice(&(ebx.len() as i32).to_be_bytes());
        meta.extend_from_slice(&(res.len() as i32).to_be_bytes());
        meta.extend_from_slice(&(0i32).to_be_bytes()); // chunkCount
        // stringsOffset: relative to (base + 4); asset tables sit right after this 0x24-byte
        // fixed header portion (0x00..0x24) plus sha1s (containsSha1 = magic==Standard here,
        // so total_count * 20 bytes) plus the asset-entry arrays themselves.
        let asset_table_bytes = (ebx.len() + res.len()) * 8;
        let strings_offset = 0x24 - 4 + (total_count * 20) + asset_table_bytes;
        meta.extend_from_slice(&(strings_offset as u32).to_be_bytes());
        meta.extend_from_slice(&0u32.to_be_bytes()); // metaOffset
        meta.extend_from_slice(&0u32.to_be_bytes()); // metaSize
        assert_eq!(meta.len(), 0x24);

        // sha1 placeholders (containsSha1 = true since magic == Standard)
        meta.extend(std::iter::repeat_n(0u8, total_count * 20));

        // ebx then res asset entries: (nameOffset, originalSize)
        for (i, (_, size)) in ebx.iter().chain(res.iter()).enumerate() {
            meta.extend_from_slice(&name_offsets[i].to_be_bytes());
            meta.extend_from_slice(&size.to_be_bytes());
        }
        meta.extend_from_slice(&strings);

        let bundle_meta_size = meta.len() as u32;

        // Real bundles lay out: header (0x20) -> meta -> data array -> flags
        // array (confirmed on the real vehicles1.sb first bundle: dataOffset
        // lands exactly at bundleMetaOffset+bundleMetaSize, and
        // locationOffset lands exactly after the data array).
        let header_size = 0x20u32;
        let data_offset = bundle_meta_offset as u32 + bundle_meta_size;
        let data_array_len = total_count as u32 * 12; // ident(4)+offset(4)+size(4) per asset, all flag=1
        let location_offset = data_offset + data_array_len;

        let mut sb = vec![0u8; header_size as usize];
        sb[0x00..0x04].copy_from_slice(&bundle_meta_offset.to_be_bytes());
        sb[0x04..0x08].copy_from_slice(&(bundle_meta_size as i32).to_be_bytes());
        sb[0x08..0x0C].copy_from_slice(&location_offset.to_be_bytes());
        sb[0x0C..0x10].copy_from_slice(&(total_count as i32).to_be_bytes());
        sb[0x10..0x14].copy_from_slice(&data_offset.to_be_bytes());

        sb.extend_from_slice(&meta);

        // data array: one CasFileIdentifier(u32) + offset(u32) + size(u32) per asset
        // (isPatch=false, installChunk=0, cas=i)
        for i in 0..total_count {
            let ident = i as u32;
            sb.extend_from_slice(&ident.to_be_bytes());
            sb.extend_from_slice(&(1000u32 + i as u32).to_be_bytes()); // offset
            sb.extend_from_slice(&(50u32 + i as u32).to_be_bytes()); // size
        }
        // flags array: flag=1 (new identifier) for every asset, for simplicity
        sb.extend(std::iter::repeat_n(1u8, total_count));
        sb
    }

    #[test]
    fn parses_binary_bundle_ebx_and_res() {
        let ebx = [("vehicles/foo_ebx", 111u32), ("vehicles/bar_ebx", 222u32)];
        let res = [("vehicles/foo_res", 333u32)];
        let sb = synthetic_sb_bundle(&ebx, &res);

        let bundle = BinaryBundle::parse(&sb, 0).unwrap();
        assert_eq!(bundle.ebx.len(), 2);
        assert_eq!(bundle.res.len(), 1);
        assert_eq!(bundle.ebx[0].name, "vehicles/foo_ebx");
        assert_eq!(bundle.ebx[0].original_size, 111);
        assert_eq!(bundle.ebx[1].name, "vehicles/bar_ebx");
        assert_eq!(bundle.res[0].name, "vehicles/foo_res");
        assert_eq!(bundle.total_count, 3);
    }

    #[test]
    fn resolves_asset_locations() {
        let ebx = [("vehicles/foo_ebx", 111u32)];
        let res = [("vehicles/foo_res", 222u32)];
        let sb = synthetic_sb_bundle(&ebx, &res);
        let bundle = BinaryBundle::parse(&sb, 0).unwrap();

        let locs = bundle.asset_locations(&sb).unwrap();
        assert_eq!(locs.len(), 2);
        assert_eq!(locs[0].ident, CasFileIdentifier { is_patch: false, install_chunk: 0, cas: 0 });
        assert_eq!(locs[0].offset, 1000);
        assert_eq!(locs[0].size, 50);
        assert_eq!(locs[1].ident.cas, 1);

        let found = bundle.find_asset_location(&sb, "vehicles/foo_res").unwrap();
        assert_eq!(found, locs[1]);

        let missing = bundle.find_asset_location(&sb, "does/not/exist");
        assert!(matches!(missing, Err(SuperbundleError::AssetNotFound(_))));
    }

    #[test]
    fn plan_patch_redirects_only_targeted_assets_without_resizing() {
        let ebx = [("vehicles/foo_ebx", 111u32), ("vehicles/bar_ebx", 222u32)];
        let res = [("vehicles/foo_res", 333u32)];
        let sb = synthetic_sb_bundle(&ebx, &res);
        let original_len = sb.len();
        let bundle = BinaryBundle::parse(&sb, 0).unwrap();

        let mut targets = std::collections::HashMap::new();
        targets.insert(
            "vehicles/bar_ebx",
            PatchTarget {
                new_original_size: 999,
                cas_offset: 4096,
                cas_size: 512,
            },
        );
        let edits = bundle.plan_patch(&sb, 7, &targets).unwrap();
        let mut patched = sb.clone();
        SbEdit::apply_all(&edits, &mut patched);

        assert_eq!(patched.len(), original_len, "surgical patch must not resize the .sb");

        // Re-parsing the patched bytes should show bar_ebx redirected...
        let patched_bundle = BinaryBundle::parse(&patched, 0).unwrap();
        assert_eq!(patched_bundle.ebx[1].original_size, 999);
        let locs = patched_bundle.asset_locations(&patched).unwrap();
        assert_eq!(locs[1].ident, CasFileIdentifier { is_patch: true, install_chunk: 0, cas: 7 });
        assert_eq!(locs[1].offset, 4096);
        assert_eq!(locs[1].size, 512);

        // ...while every other asset is untouched.
        assert_eq!(patched_bundle.ebx[0].original_size, 111);
        assert_eq!(locs[0], AssetLocation {
            ident: CasFileIdentifier { is_patch: false, install_chunk: 0, cas: 0 },
            offset: 1000,
            size: 50,
        });
        assert_eq!(patched_bundle.res[0].original_size, 333);
        assert_eq!(locs[2].ident.cas, 2);
    }

    #[test]
    fn oodle_block_header_matches_documented_formula() {
        // packed = flags(8) | decompressedSize(24) | compressionType(8) | check4bit(4) | bufferSize(20)
        let flags: u64 = 0x00;
        let decompressed_size: u64 = 2992;
        let compression_type: u64 = 0x11; // OodleKraken
        let check4bit: u64 = 0x7;
        let buffer_size: u64 = 1423;
        let packed = (flags << 56)
            | (decompressed_size << 32)
            | (compression_type << 24)
            | (check4bit << 20)
            | buffer_size;
        let bytes = packed.to_be_bytes();

        let header = OodleBlockHeader::parse(&bytes);
        assert_eq!(header.decompressed_size, 2992);
        assert_eq!(header.buffer_size, 1423);
        assert_eq!(header.check4bit, 0x7);
        assert_eq!(header.compression_type, CompressionType::OodleKraken);
    }

    /// Validates the reader against the real, installed NFS Heat copy on
    /// this machine (not available in CI / other checkouts - hence
    /// `#[ignore]`). Cross-checks every fact independently documented in
    /// FILE_FORMATS.md for `Patch/Win32/vehicles1.toc`: bundle count,
    /// first bundle's name/asset list/sizes, and its CasFileIdentifier +
    /// offset chain into `cas_03.cas`.
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn real_nfs_heat_vehicles1_toc_matches_documented_findings() {
        let game = std::env::var("NFS_HEAT_PATH")
            .unwrap_or_else(|_| "/home/daelon4ik/steam_game/steamapps/common/Need for Speed Heat".to_string());
        let toc_path = format!("{game}/Patch/Win32/vehicles1.toc");
        let sb_path = format!("{game}/Patch/Win32/vehicles1.sb");

        let toc_data = std::fs::read(&toc_path).expect("read vehicles1.toc");
        let bundles = parse_toc(&toc_data).unwrap();
        assert_eq!(bundles.len(), 5577);

        let first = &bundles[0];
        assert_eq!(
            first.name,
            "Win32/vehicles/player/car_nissan_350z_2006/customisation/car_nissan_350z_2006_bumperf_seta_alta_bundle"
        );
        assert_eq!(first.load_flag, BundleLoadFlag::InSuperbundle);

        let sb_data = std::fs::read(&sb_path).expect("read vehicles1.sb");
        let bundle = BinaryBundle::parse(&sb_data, first.offset).unwrap();
        assert_eq!(bundle.ebx.len(), 4);
        assert_eq!(bundle.res.len(), 1);
        assert_eq!(bundle.total_count, 7); // 4 ebx + 1 res + 2 chunk
        let sizes: Vec<u32> = bundle.ebx.iter().map(|e| e.original_size).collect();
        assert_eq!(sizes, vec![2992, 480, 6240, 7824]);

        let locs = bundle.asset_locations(&sb_data).unwrap();
        assert_eq!(locs[0].ident, CasFileIdentifier { is_patch: true, install_chunk: 0, cas: 3 });
        assert_eq!(locs[0].offset, 172_526_349);
        for i in 0..3 {
            assert_eq!(
                locs[i].offset + locs[i].size,
                locs[i + 1].offset,
                "cas blocks should be contiguous"
            );
        }
    }
}
