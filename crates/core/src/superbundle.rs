//! Reader for Frostbite's per-superbundle `.toc`/`.sb` format
//! (`Manifest2019AssetLoader`/`BinaryBundle`), as reverse-engineered and
//! validated against the real NFS Heat install — see
//! `docs/FILE_FORMATS.md` ("Директория бандла..." and the 2026-09-10
//! update) for the byte-layout writeup and validation methodology this
//! module implements. All multi-byte fields in the `.toc` header and
//! bundle table, and inside `BinaryBundle`, are big-endian; string tables
//! are little-endian-agnostic NUL-terminated ASCII.

use std::collections::HashMap;
use std::fmt;

/// Size of the common `toc`-file header (magic + a fixed-size block that,
/// for Frostbite versions newer than 2014.4.11 like NFS Heat, is a
/// passthrough — never XOR-deobfuscated) that precedes the real body of
/// both `layout.toc` and per-superbundle `.toc` files.
/// Size of the common `toc`-file header, shared by both this module's
/// per-superbundle `.toc` reader and [`crate::dbobject`]'s `layout.toc`
/// reader (see its module docs — same header convention, different body
/// format).
pub const TOC_HEADER_SIZE: usize = 0x22C;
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
    #[error("patched bundle size {0} doesn't fit in the .toc table's 30-bit size field")]
    BundleTooLarge(u32),
    #[error("rebuilding a .toc whose table contains an InlineInToc bundle is not supported")]
    InlineBundleUnsupported,
    #[error("this .toc's sections aren't laid out in the expected order (bundle table, chunk tables, names) - refusing to rebuild it")]
    UnexpectedTocLayout,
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

/// Whether this `.toc`'s `flags` header has bit 0 (`HasBaseBundles`) set —
/// meaning its bundle table is an incremental overlay on top of the
/// same-named superbundle's `Data/` bundle table (bundles absent from this
/// table still exist, unmodified, in `Data/`), not a self-contained full
/// list. Confirmed on `Patch/Win32/vehicles1.toc` (`flags == 1`) — see
/// "Формат per-superbundle `.toc`" in `docs/FILE_FORMATS.md`. Reads only
/// the header, so it's cheap to call before deciding whether
/// [`parse_toc`]'s result needs merging with a Data-base parse.
pub fn has_base_bundles(data: &[u8]) -> Result<bool, SuperbundleError> {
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
    Ok(i32be(body, 0x2C) & 0b1 != 0)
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
    /// `rebuild_patched` to edit it in place.
    ebx_table_offset: usize,
    res_table_offset: usize,
    /// Absolute offset of the bundle meta's `totalCount × 20` SHA-1 table,
    /// when this bundle has one (`magic == Standard`). Each entry is the
    /// hash of that asset's whole on-disk `cas` block — the 8-byte Oodle
    /// header plus compressed payload, *not* the decompressed content —
    /// verified against 24 real assets across 6 bundles of this game.
    /// [`BinaryBundle::rebuild_patched`] has to rewrite it for every asset
    /// it repoints, or the bundle still claims the hash of the content it
    /// no longer points at.
    sha1_table_offset: Option<usize>,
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
        let sha1_table_offset = contains_sha1.then_some(pos);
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
            sha1_table_offset,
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

    /// The raw per-asset file-identifier flags array (`0` = reuse the
    /// previous asset's `CasFileIdentifier`, `1`/`0x80` = a new one
    /// follows) in the same order as [`Self::ebx_and_res_names`]. Exposed
    /// for inspection/tests; [`Self::rebuild_patched`] walks it directly.
    pub fn identifier_flags<'a>(&self, sb: &'a [u8]) -> &'a [u8] {
        let start = (self.bundle_offset + self.location_offset) as usize;
        &sb[start..start + self.total_count]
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

    /// Rebuilds this bundle's entire byte range (`bundle_offset` through
    /// the end of its identifier-flags array), giving **every** asset in
    /// the bundle (ebx/res/chunk alike, not just the targeted ones) its
    /// own explicit, individually-addressable `CasFileIdentifier` — the
    /// targeted ones pointing at `cas_index`/`install_chunk`, every other
    /// one keeping its original, fully-resolved value (verbatim in
    /// content, just written out explicitly instead of inherited via a
    /// file-identifier flag `0` chain).
    ///
    /// **Why the whole bundle, not just the targeted assets:** confirmed
    /// against Frosty's own real output (`docs/FILE_FORMATS.md`,
    /// 2026-09-13 update) — a shared identifier (flag `0`) means "reuse
    /// whatever identifier the *previous* asset in iteration order
    /// resolved to", a genuine running chain, not a fixed lookup back to
    /// one fixed "leader". Giving only the targeted assets their own
    /// identifier and leaving flag `0` on the untouched assets around them
    /// would make some of *those* silently inherit the mod's new
    /// identifier too (whichever ones happen to sit between one targeted
    /// asset and the next flag-nonzero entry) — real bundles can have
    /// thousands of such assets sharing one identifier (a real
    /// "globalvehiclesharedbundle" had ~9900 assets in one chain, only 31
    /// of which a mod touched). Frosty's actual fix is simpler than a
    /// partial "unshare": flatten every entry in the bundle to its own
    /// explicit identifier, confirmed byte-for-byte against its real
    /// output for indices before, between, and at the touched assets.
    ///
    /// The returned bytes are generally a **different length** than the
    /// original bundle (each flag-`0` entry grows by 4 bytes once made
    /// explicit), so — unlike a fixed-width overwrite — this can't be
    /// applied in place at the bundle's old position. The caller must
    /// place these bytes somewhere valid (this crate appends them to the
    /// end of the `.sb` file, which needs no cascading offset updates for
    /// other bundles — see `crate::install`) and update this bundle's own
    /// `.toc` table entry to match via [`patch_bundle_table_entry`].
    pub fn rebuild_patched(
        &self,
        sb: &[u8],
        install_chunk: u32,
        cas_index: u32,
        targets: &std::collections::HashMap<&str, PatchTarget>,
    ) -> Result<Vec<u8>, SuperbundleError> {
        let bundle_start = self.bundle_offset as usize;
        let data_start = (self.bundle_offset + self.data_offset) as usize;
        let flags_start = (self.bundle_offset + self.location_offset) as usize;

        // Header + meta (asset name/originalSize table, sha1s if present),
        // copied verbatim except for the originalSize fields of targeted
        // assets and the location_offset header field (patched below once
        // the new data array's length is known).
        let mut out = sb[bundle_start..data_start].to_vec();
        for (i, name) in self.ebx_and_res_names().enumerate() {
            let Some(target) = targets.get(name) else { continue };
            let (table_offset, local_index) = if i < self.ebx.len() {
                (self.ebx_table_offset, i)
            } else {
                (self.res_table_offset, i - self.ebx.len())
            };
            let rel = table_offset + local_index * 8 + 4 - bundle_start;
            out[rel..rel + 4].copy_from_slice(&target.new_original_size.to_be_bytes());

            // The asset's hash has to follow its content. Leaving the
            // original here makes the bundle claim a hash that no longer
            // describes what it points at, and the game rejects that: with
            // a stale hash it shuts itself down ~25s into startup (no crash
            // dump, just a controlled exit), while the very same layer with
            // this table corrected runs. See [`sha1_table_offset`].
            if let Some(sha1_table) = self.sha1_table_offset {
                let rel = sha1_table + i * 20 - bundle_start;
                out[rel..rel + 20].copy_from_slice(&target.sha1);
            }
        }

        let mut data = Vec::new();
        let mut flags = Vec::with_capacity(self.total_count);
        let mut cursor = data_start;
        let mut prev_ident = CasFileIdentifier::default();
        // The last identifier actually written out - what a flag=0 entry
        // refers back to.
        let mut written_ident: Option<CasFileIdentifier> = None;
        for i in 0..self.total_count {
            let orig_flag = sb[flags_start + i];
            let resolved_ident = match orig_flag {
                0 => prev_ident,
                1 => {
                    let v = u32be(sb, cursor);
                    cursor += 4;
                    CasFileIdentifier::from_single(v)
                }
                0x80 => {
                    let v1 = u32be(sb, cursor);
                    let v2 = u32be(sb, cursor + 4);
                    cursor += 8;
                    CasFileIdentifier::from_pair(v1, v2)
                }
                other => return Err(SuperbundleError::UnknownFileIdentifierFlag(other, i)),
            };
            prev_ident = resolved_ident;
            let orig_offset = u32be(sb, cursor);
            cursor += 4;
            let orig_size = u32be(sb, cursor);
            cursor += 4;

            let name = if i < self.ebx.len() {
                Some(self.ebx[i].name.as_str())
            } else if i < self.ebx.len() + self.res.len() {
                Some(self.res[i - self.ebx.len()].name.as_str())
            } else {
                None // chunk entry - never a patch target today
            };

            let (ident, out_offset, out_size) = match name.and_then(|n| targets.get(n)) {
                Some(target) => (
                    CasFileIdentifier { is_patch: true, install_chunk, cas: cas_index },
                    target.cas_offset,
                    target.cas_size,
                ),
                None => (resolved_ident, orig_offset, orig_size),
            };

            // Re-derive the run-length encoding from the *resolved*
            // identifiers rather than reusing the original flags: an asset
            // whose identifier now equals its predecessor's is written as
            // flag=0 ("same as previous") again, so the output keeps the
            // shape the game's own files have. Emitting an explicit
            // identifier for every asset instead is semantically equivalent
            // as far as Frosty's reader is concerned - and our own - but the
            // game rejects such a bundle and shuts down ~25s into startup.
            // Resolving first is still what keeps a patched asset from
            // breaking the chain for everything that followed it (the bug
            // this method was written for); only the encoding is restored.
            if i != 0 && written_ident == Some(ident) {
                flags.push(0u8);
            } else if ident.install_chunk <= 0xFF && ident.cas <= 0xFF {
                data.extend_from_slice(&ident.to_single().to_be_bytes());
                flags.push(1u8);
                written_ident = Some(ident);
            } else {
                let (v1, v2) = ident.to_pair();
                data.extend_from_slice(&v1.to_be_bytes());
                data.extend_from_slice(&v2.to_be_bytes());
                flags.push(0x80u8);
                written_ident = Some(ident);
            }
            data.extend_from_slice(&out_offset.to_be_bytes());
            data.extend_from_slice(&out_size.to_be_bytes());
        }
        debug_assert_eq!(cursor, flags_start, "must consume exactly the original data array's span");

        // location_offset (flags-array start, bundle-relative) shifts by
        // however much the data array grew; data_offset never moves.
        let new_location_offset = (out.len() + data.len()) as u32;
        out[0x08..0x0C].copy_from_slice(&new_location_offset.to_be_bytes());

        out.extend_from_slice(&data);
        out.extend_from_slice(&flags);
        Ok(out)
    }
}

/// Rewrites one bundle's `.toc` table entry (the size portion of
/// `bundleSizeRaw`, and `bundleOffset`) in place — for use after
/// [`BinaryBundle::rebuild_patched`] relocated it, since that method's
/// result is generally a different length than the original bundle and so
/// can't stay at its old `.toc`-recorded position. Preserves the original
/// `bundleSizeRaw`'s top-2-bit load-flag encoding and the `nameOffset`
/// field untouched. `bundle_index` is the entry's position in
/// [`parse_toc`]'s returned `Vec` (same order as the on-disk table).
pub fn patch_bundle_table_entry(
    toc: &mut [u8],
    bundle_index: usize,
    new_offset: u64,
    new_size: u32,
) -> Result<(), SuperbundleError> {
    if new_size >= (1 << 30) {
        return Err(SuperbundleError::BundleTooLarge(new_size));
    }
    let bundle_data_offset = u32be(&toc[TOC_HEADER_SIZE..], 0x04) as usize;
    let entry_off = TOC_HEADER_SIZE + bundle_data_offset + bundle_index * 16;
    let load_flag_bits = u32be(toc, entry_off + 4) & 0xC000_0000;
    toc[entry_off + 4..entry_off + 8].copy_from_slice(&(load_flag_bits | new_size).to_be_bytes());
    toc[entry_off + 8..entry_off + 16].copy_from_slice(&new_offset.to_be_bytes());
    Ok(())
}

/// The `.toc` bundle table's companion hash map: `int32[bundlesCount]`
/// sitting between the header and the table, which is how the game finds
/// a bundle by name without scanning. See [`build_bundle_hash_map`] for
/// the construction side and `docs/FILE_FORMATS.md`'s 2026-09-19 update
/// for how this was confirmed.
///
/// Lookup: `hash_map[index_for(name, count, INITIAL)]` — a negative value
/// `v` is the answer directly (`-v - 1`), a non-negative one is a seed to
/// re-hash with. Verified against this game's every real `.toc`: all
/// 28107 bundle names resolve to their own table index.
const HASH_PRIME: u32 = 0x0100_0193;
const HASH_INITIAL: u32 = 0x811C_9DC5;

/// The `.toc` bundle hash map's string hash — an FNV-1a variant that
/// multiplies *before* xor-ing in the (sign-extended) byte and folds the
/// result back below the prime.
fn hash_name(name_lowercase: &[u8], initial: u32) -> u32 {
    let mut hash = initial;
    for &b in name_lowercase {
        hash = hash.wrapping_mul(HASH_PRIME) ^ (b as i8 as i32 as u32);
    }
    hash % HASH_PRIME
}

/// Bucket a bundle name hashes to, for a table of `count` bundles.
/// `name` is lowercased internally — the on-disk map is built over
/// lowercased names even though the table stores them cased.
fn hash_bucket(name: &str, count: usize, initial: u32) -> usize {
    debug_assert!(count > 0, "callers must handle the empty-table case");
    (hash_name(name.to_ascii_lowercase().as_bytes(), initial) % count as u32) as usize
}

/// Resolves `name` to its index in a bundle table of `count` entries using
/// that table's `hash_map`, exactly as the game does. Returns an index in
/// `0..count` for *any* input (the map has no "absent" encoding — a name
/// that isn't in the table lands on some other name's slot), so callers
/// must still verify the entry they get back actually has this name.
pub fn lookup_bundle_index(hash_map: &[i32], name: &str) -> Option<usize> {
    let count = hash_map.len();
    if count == 0 {
        return None;
    }
    let v = hash_map[hash_bucket(name, count, HASH_INITIAL)];
    Some(if v < 0 {
        (-v - 1) as usize
    } else {
        hash_bucket(name, count, v as u32)
    })
}

/// Reads a `.toc`'s existing bundle hash map (`int32[bundlesCount]`).
pub fn parse_bundle_hash_map(toc: &[u8]) -> Result<Vec<i32>, SuperbundleError> {
    if toc.len() < 4 || toc[0..4] != TOC_MAGIC {
        return Err(SuperbundleError::InvalidMagic);
    }
    if toc.len() < TOC_HEADER_SIZE + 0x30 {
        return Err(SuperbundleError::TooShort {
            expected: TOC_HEADER_SIZE + 0x30,
            actual: toc.len(),
        });
    }
    let body = &toc[TOC_HEADER_SIZE..];
    let offset = u32be(body, 0x00) as usize;
    let count = i32be(body, 0x08).max(0) as usize;
    if body.len() < offset + count * 4 {
        return Err(SuperbundleError::TooShort {
            expected: TOC_HEADER_SIZE + offset + count * 4,
            actual: toc.len(),
        });
    }
    Ok((0..count).map(|i| i32be(body, offset + i * 4)).collect())
}

/// Builds a bundle hash map for `names`, returning it together with the
/// order the bundle table must be written in (`permutation[new_position]`
/// is the index into `names` that belongs there). Both outputs are needed:
/// the map resolves a name to a *table position*, and the construction
/// picks those positions itself, so the table has to be reordered to match.
///
/// This is a port of Frosty's `HashMap.CreateHashMap` (the only place the
/// construction side is written down — the game only ever reads these).
/// Names colliding on the primary hash are re-hashed with a seed chosen by
/// trial until they're all distinct and unclaimed, and that seed is stored
/// in the colliding bucket; every name that hashes uniquely gets the next
/// free slot, stored as `-slot - 1`.
///
/// The result is *a* valid map, not necessarily the byte-identical one the
/// game shipped: which of two equally-sized collision groups is processed
/// first is arbitrary (Frosty leaves it to an unstable sort), and that
/// shifts which free slot later names get. Correctness is therefore
/// defined by the lookup property — every name resolves to its own
/// position — which is exactly what the tests assert.
pub fn build_bundle_hash_map(names: &[String]) -> (Vec<i32>, Vec<usize>) {
    let count = names.len();
    if count == 0 {
        return (Vec::new(), Vec::new());
    }

    let mut hash_map = vec![-1i32; count];
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (i, name) in names.iter().enumerate() {
        buckets[hash_bucket(name, count, HASH_INITIAL)].push(i);
    }
    // Most-collided buckets first: they're the hardest to place, and every
    // slot a uniquely-hashing name takes later would only constrain them
    // further.
    buckets.sort_by(|a, b| b.len().cmp(&a.len()));

    let mut used = vec![false; count];
    let mut permutation = vec![usize::MAX; count];

    let mut bucket_index = 0;
    while bucket_index < count && buckets[bucket_index].len() > 1 {
        let group = &buckets[bucket_index];
        let mut seed = 1u32;
        let mut slots: Vec<usize> = Vec::with_capacity(group.len());
        loop {
            slots.clear();
            let mut all_free = true;
            for &name_index in group {
                let slot = hash_bucket(&names[name_index], count, seed);
                if used[slot] || slots.contains(&slot) {
                    all_free = false;
                    break;
                }
                slots.push(slot);
            }
            if all_free {
                break;
            }
            seed += 1;
        }
        hash_map[hash_bucket(&names[group[0]], count, HASH_INITIAL)] = seed as i32;
        for (&name_index, &slot) in group.iter().zip(&slots) {
            permutation[slot] = name_index;
            used[slot] = true;
        }
        bucket_index += 1;
    }

    let mut next_free = 0usize;
    while bucket_index < count && !buckets[bucket_index].is_empty() {
        let name_index = buckets[bucket_index][0];
        while used[next_free] {
            next_free = (next_free + 1) % count;
        }
        hash_map[hash_bucket(&names[name_index], count, HASH_INITIAL)] = -(next_free as i32) - 1;
        permutation[next_free] = name_index;
        used[next_free] = true;
        next_free = (next_free + 1) % count;
        bucket_index += 1;
    }

    (hash_map, permutation)
}

/// Rewrites `toc` with `bundles` as its bundle table — the one operation
/// [`patch_bundle_table_entry`] can't do, since adding an entry changes
/// `bundlesCount`, which is the modulus of the bundle hash map and so
/// invalidates every one of its buckets at once. Used when a mod targets
/// an asset whose bundle exists only in the `Data` base and has to be
/// *introduced* into the patch layer's table (see `install`'s
/// `bundles_to_add`).
///
/// Entries already in `toc` keep their `nameOffset` into the existing
/// string table, which is copied verbatim; names not found there are
/// appended to it. Everything from the chunk hash map through the string
/// table is one contiguous region in this format, so it's copied as a
/// single blob and the header offsets pointing into it are shifted — no
/// chunk data is re-serialized.
///
/// Rejects tables containing an `InlineInToc` bundle: their `bundleOffset`
/// points inside the `.toc` itself, so moving the table would invalidate
/// it. No bundle in this game's 28107 has that flag, so this is a guard
/// against a format variant we've never seen, not a real limitation.
pub fn rebuild_toc(toc: &[u8], bundles: &[BundleEntry]) -> Result<Vec<u8>, SuperbundleError> {
    if toc.len() < 4 || toc[0..4] != TOC_MAGIC {
        return Err(SuperbundleError::InvalidMagic);
    }
    if toc.len() < TOC_HEADER_SIZE + 0x30 {
        return Err(SuperbundleError::TooShort {
            expected: TOC_HEADER_SIZE + 0x30,
            actual: toc.len(),
        });
    }
    if bundles.iter().any(|b| b.load_flag != BundleLoadFlag::InSuperbundle) {
        return Err(SuperbundleError::InlineBundleUnsupported);
    }
    let body = &toc[TOC_HEADER_SIZE..];
    let flags = i32be(body, 0x2C);
    if flags & 0b100 != 0 {
        return Err(SuperbundleError::CompressedNamesUnsupported);
    }
    let old_chunk_hash_map_offset = u32be(body, 0x0C) as usize;
    let old_names_offset = u32be(body, 0x20) as usize;
    // The region we copy verbatim has to start after the bundle table and
    // end inside the file - otherwise this isn't the layout we think it
    // is, and copying "chunk hash map .. names" would splice in bytes that
    // belong to something else.
    let old_table_end = u32be(body, 0x04) as usize + i32be(body, 0x08).max(0) as usize * 16;
    if old_chunk_hash_map_offset < old_table_end
        || old_names_offset < old_chunk_hash_map_offset
        || body.len() < old_names_offset
    {
        return Err(SuperbundleError::UnexpectedTocLayout);
    }

    // Name offsets: reuse the existing string table for every name already
    // in it (so untouched entries keep byte-identical offsets), append the
    // rest.
    let names_blob_start = old_names_offset;
    let mut names_blob = body[names_blob_start..].to_vec();
    let existing = parse_toc(toc)?;
    let mut name_offsets: HashMap<&str, u32> = HashMap::new();
    {
        let old_body = body;
        for (i, e) in existing.iter().enumerate() {
            let off = i32be(old_body, u32be(old_body, 0x04) as usize + i * 16) as u32;
            name_offsets.entry(e.name.as_str()).or_insert(off);
        }
    }
    let mut appended: Vec<(String, u32)> = Vec::new();
    for b in bundles {
        if name_offsets.contains_key(b.name.as_str()) || appended.iter().any(|(n, _)| n == &b.name) {
            continue;
        }
        let off = names_blob.len() as u32;
        names_blob.extend_from_slice(b.name.as_bytes());
        names_blob.push(0);
        appended.push((b.name.clone(), off));
    }
    let name_offset_of = |name: &str| -> u32 {
        name_offsets
            .get(name)
            .copied()
            .or_else(|| appended.iter().find(|(n, _)| n == name).map(|(_, o)| *o))
            .expect("every bundle name was either found or appended above")
    };

    let names: Vec<String> = bundles.iter().map(|b| b.name.clone()).collect();
    let (hash_map, permutation) = build_bundle_hash_map(&names);
    let count = bundles.len();

    let mut out = Vec::with_capacity(toc.len() + names_blob.len() - (body.len() - names_blob_start) + 64);
    out.extend_from_slice(&toc[..TOC_HEADER_SIZE]);
    let body_start = out.len();
    out.resize(body_start + 0x30, 0);

    for v in &hash_map {
        out.extend_from_slice(&v.to_be_bytes());
    }
    while (out.len() - body_start) % 8 != 0 {
        out.push(0);
    }
    let bundle_data_offset = out.len() - body_start;
    for &name_index in &permutation {
        let b = &bundles[name_index];
        if b.size >= (1 << 30) {
            return Err(SuperbundleError::BundleTooLarge(b.size));
        }
        out.extend_from_slice(&name_offset_of(&b.name).to_be_bytes());
        out.extend_from_slice(&b.size.to_be_bytes());
        out.extend_from_slice(&b.offset.to_be_bytes());
    }
    while (out.len() - body_start) % 8 != 0 {
        out.push(0);
    }

    // One contiguous copy: chunk hash map + chunk guid table + chunk data
    // + the string table (with any appended names already on the end).
    let chunk_blob_offset = out.len() - body_start;
    out.extend_from_slice(&body[old_chunk_hash_map_offset..names_blob_start]);
    out.extend_from_slice(&names_blob);
    let shift = chunk_blob_offset as i64 - old_chunk_hash_map_offset as i64;
    let shifted = |old: u32| -> u32 { (old as i64 + shift) as u32 };

    let hdr = &mut out[body_start..body_start + 0x30];
    hdr[0x00..0x04].copy_from_slice(&0x30u32.to_be_bytes());
    hdr[0x04..0x08].copy_from_slice(&(bundle_data_offset as u32).to_be_bytes());
    hdr[0x08..0x0C].copy_from_slice(&(count as i32).to_be_bytes());
    for (field, old) in [(0x0C, 0x0C), (0x10, 0x10), (0x18, 0x18), (0x1C, 0x1C), (0x20, 0x20), (0x24, 0x24)] {
        let v = shifted(u32be(body, old));
        hdr[field..field + 4].copy_from_slice(&v.to_be_bytes());
    }
    hdr[0x14..0x18].copy_from_slice(&u32be(body, 0x14).to_be_bytes());
    hdr[0x28..0x2C].copy_from_slice(&u32be(body, 0x28).to_be_bytes());
    hdr[0x2C..0x30].copy_from_slice(&flags.to_be_bytes());

    Ok(out)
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
    /// SHA-1 of the replacement's whole on-disk block (Oodle header +
    /// compressed payload), which is exactly what a `.fbmod` record's own
    /// `sha1` field holds — see `fbmod::PatchedAsset::sha1`. Written into
    /// the bundle meta's hash table by [`BinaryBundle::rebuild_patched`].
    pub sha1: [u8; 20],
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

    /// Inverse of `from_pair` - used by [`BinaryBundle::rebuild_patched`]
    /// for any asset whose resolved `install_chunk`/`cas` don't fit the
    /// single form's narrower 8-bit fields, so flattening a shared-identifier
    /// chain never silently truncates an untouched asset's real identifier.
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

    /// Like `synthetic_sb_bundle`, but lets the test control each asset's
    /// file-identifier flag directly (`0` = share the previous asset's
    /// identifier, `1` = a fresh 4-byte one) instead of always using `1` -
    /// needed to exercise `rebuild_patched`'s identifier-sharing
    /// ("unsharing") path.
    fn synthetic_sb_bundle_with_flags(assets: &[(&str, u32)], flags: &[u8]) -> Vec<u8> {
        let bundle_meta_offset: i32 = 0x20;
        let total_count = assets.len();
        assert_eq!(flags.len(), total_count);

        let mut strings = Vec::new();
        let mut name_offsets = Vec::new();
        for (name, _) in assets {
            name_offsets.push(strings.len() as u32);
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }

        let mut meta = Vec::new();
        meta.extend_from_slice(&0u32.to_be_bytes());
        meta.extend_from_slice(&(STANDARD_MAGIC ^ SALT).to_be_bytes());
        meta.extend_from_slice(&(total_count as u32).to_be_bytes());
        meta.extend_from_slice(&(assets.len() as i32).to_be_bytes()); // ebxCount = all assets
        meta.extend_from_slice(&(0i32).to_be_bytes()); // resCount
        meta.extend_from_slice(&(0i32).to_be_bytes()); // chunkCount
        let asset_table_bytes = assets.len() * 8;
        let strings_offset = 0x24 - 4 + (total_count * 20) + asset_table_bytes;
        meta.extend_from_slice(&(strings_offset as u32).to_be_bytes());
        meta.extend_from_slice(&0u32.to_be_bytes());
        meta.extend_from_slice(&0u32.to_be_bytes());
        assert_eq!(meta.len(), 0x24);
        meta.extend(std::iter::repeat_n(0u8, total_count * 20));
        for (i, (_, size)) in assets.iter().enumerate() {
            meta.extend_from_slice(&name_offsets[i].to_be_bytes());
            meta.extend_from_slice(&size.to_be_bytes());
        }
        meta.extend_from_slice(&strings);

        let bundle_meta_size = meta.len() as u32;
        let header_size = 0x20u32;
        let data_offset = bundle_meta_offset as u32 + bundle_meta_size;
        let ident_bytes_total: u32 = flags.iter().map(|&f| if f == 0 { 0 } else { 4 }).sum();
        let data_array_len = ident_bytes_total + total_count as u32 * 8; // + offset(4)+size(4) per asset
        let location_offset = data_offset + data_array_len;

        let mut sb = vec![0u8; header_size as usize];
        sb[0x00..0x04].copy_from_slice(&bundle_meta_offset.to_be_bytes());
        sb[0x04..0x08].copy_from_slice(&(bundle_meta_size as i32).to_be_bytes());
        sb[0x08..0x0C].copy_from_slice(&location_offset.to_be_bytes());
        sb[0x0C..0x10].copy_from_slice(&(total_count as i32).to_be_bytes());
        sb[0x10..0x14].copy_from_slice(&data_offset.to_be_bytes());
        sb.extend_from_slice(&meta);

        for (i, &flag) in flags.iter().enumerate() {
            if flag != 0 {
                sb.extend_from_slice(&(i as u32).to_be_bytes()); // ident = i
            }
            sb.extend_from_slice(&(1000u32 + i as u32).to_be_bytes()); // offset
            sb.extend_from_slice(&(50u32 + i as u32).to_be_bytes()); // size
        }
        sb.extend_from_slice(flags);
        sb
    }

    #[test]
    fn rebuild_patched_reencodes_the_shared_identifier_chain_around_a_target() {
        // Four assets all structurally sharing asset 0's identifier
        // (flag=0 for assets 1..4, chained: each resolves to "whatever the
        // previous asset resolved to") - mirrors the real
        // "globalvehiclesharedbundle" case where thousands of *other*
        // untouched assets shared the one identifier a mod's target also
        // (structurally) used. Only "b_target" is a mod target. Giving it
        // an explicit identifier while leaving flag=0 on "c_sharer" would
        // make the rest of the chain inherit b_target's *new* identifier
        // instead of the original one (a real, confirmed bug - see
        // rebuild_patched's doc comment), so the chain must be resolved
        // first. But it then has to be *re-encoded*, not left flat: only
        // the assets whose identifier actually differs from the one before
        // them get written out, which is how the game's own files look and
        // what it accepts. So here b_target takes its new identifier and
        // c_sharer re-states the original one; d_sharer matches c_sharer
        // and stays flag=0.
        let assets = [("a_leader", 10u32), ("b_target", 20u32), ("c_sharer", 30u32), ("d_sharer", 40u32)];
        let flags = [1u8, 0, 0, 0];
        let sb = synthetic_sb_bundle_with_flags(&assets, &flags);
        let bundle = BinaryBundle::parse(&sb, 0).unwrap();
        assert_eq!(bundle.identifier_flags(&sb), &flags);
        let original_locs = bundle.asset_locations(&sb).unwrap();

        let mut targets = std::collections::HashMap::new();
        targets.insert("b_target", PatchTarget { new_original_size: 999, cas_offset: 64, cas_size: 128, sha1: [0xAB; 20] });

        let rebuilt = bundle.rebuild_patched(&sb, 2, 9, &targets).unwrap();
        assert_eq!(
            rebuilt.len(),
            sb.len() + 4 * 2,
            "only b_target (its new identifier) and c_sharer (restating the original) need writing out"
        );

        let patched_bundle = BinaryBundle::parse(&rebuilt, 0).unwrap();
        assert_eq!(
            patched_bundle.identifier_flags(&rebuilt),
            &[1u8, 1, 1, 0],
            "the run-length encoding is rebuilt from the resolved identifiers, not flattened away"
        );
        let locs = patched_bundle.asset_locations(&rebuilt).unwrap();

        assert_eq!(locs[1].ident, CasFileIdentifier { is_patch: true, install_chunk: 2, cas: 9 });
        assert_eq!(locs[1].offset, 64);
        assert_eq!(locs[1].size, 128);
        assert_eq!(patched_bundle.ebx[1].original_size, 999);

        // The untouched sharers keep resolving to exactly the same
        // identifier/offset/size/originalSize as before the patch, whether
        // they got an explicit identifier or kept inheriting one.
        assert_eq!(locs[0], original_locs[0]);
        assert_eq!(locs[2], original_locs[2]);
        assert_eq!(locs[3], original_locs[3]);
        assert_eq!(patched_bundle.ebx[0].original_size, 10);
        assert_eq!(patched_bundle.ebx[2].original_size, 30);
        assert_eq!(patched_bundle.ebx[3].original_size, 40);
    }

    #[test]
    fn patch_bundle_table_entry_updates_offset_and_size_preserving_load_flag_bits() {
        let toc = synthetic_toc("Win32/vehicles/test_bundle", 999);
        let mut patched = toc.clone();
        patch_bundle_table_entry(&mut patched, 0, 123_456, 555).unwrap();

        let bundles = parse_toc(&patched).unwrap();
        assert_eq!(bundles[0].name, "Win32/vehicles/test_bundle");
        assert_eq!(bundles[0].offset, 123_456);
        assert_eq!(bundles[0].size, 555);
        assert_eq!(bundles[0].load_flag, BundleLoadFlag::InSuperbundle, "load-flag bits must survive untouched");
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
    fn rebuild_patched_keeps_same_length_when_target_already_has_its_own_identifier() {
        let ebx = [("vehicles/foo_ebx", 111u32), ("vehicles/bar_ebx", 222u32)];
        let res = [("vehicles/foo_res", 333u32)];
        let sb = synthetic_sb_bundle(&ebx, &res); // every asset already flag=1 - nothing to unshare
        let original_len = sb.len();
        let bundle = BinaryBundle::parse(&sb, 0).unwrap();

        let mut targets = std::collections::HashMap::new();
        targets.insert(
            "vehicles/bar_ebx",
            PatchTarget {
                new_original_size: 999,
                cas_offset: 4096,
                cas_size: 512,
                sha1: [0xCD; 20],
            },
        );
        let rebuilt = bundle.rebuild_patched(&sb, 0, 7, &targets).unwrap();
        assert_eq!(rebuilt.len(), original_len, "no flag=0 asset was involved, so nothing needed to grow");

        // Re-parsing the rebuilt bytes should show bar_ebx redirected...
        let patched_bundle = BinaryBundle::parse(&rebuilt, 0).unwrap();
        assert_eq!(patched_bundle.ebx[1].original_size, 999);
        let locs = patched_bundle.asset_locations(&rebuilt).unwrap();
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

    #[test]
    fn built_hash_map_resolves_every_name_to_its_own_index() {
        // Enough names to force plenty of primary-hash collisions (that's
        // the branch that has to search for a seed), plus a couple of
        // near-identical ones and a casing difference, since the map is
        // built over lowercased names while the table stores them cased.
        let mut names: Vec<String> = (0..1500)
            .map(|i| format!("Win32/vehicles/player/car_{i:04}/customisation/car_{i:04}_bundle"))
            .collect();
        names.push("Win32/Levels/MainLevel/MixedCase_Bundle".to_string());
        names.push("Win32/levels/mainlevel/a".to_string());
        names.push("Win32/levels/mainlevel/b".to_string());

        let (hash_map, permutation) = build_bundle_hash_map(&names);
        assert_eq!(hash_map.len(), names.len());
        assert_eq!(permutation.len(), names.len());

        let mut seen = vec![false; names.len()];
        for &name_index in &permutation {
            assert!(!seen[name_index], "permutation must be a bijection");
            seen[name_index] = true;
        }

        // The property the format actually needs: looking a name up the
        // way the game does lands on the table position it was written to.
        for (position, &name_index) in permutation.iter().enumerate() {
            assert_eq!(
                lookup_bundle_index(&hash_map, &names[name_index]),
                Some(position),
                "'{}' must resolve to its own table position",
                names[name_index]
            );
        }
    }

    #[test]
    fn build_hash_map_handles_degenerate_sizes() {
        assert_eq!(build_bundle_hash_map(&[]), (Vec::new(), Vec::new()));
        let one = vec!["Win32/only".to_string()];
        let (hash_map, permutation) = build_bundle_hash_map(&one);
        assert_eq!(permutation, vec![0]);
        assert_eq!(lookup_bundle_index(&hash_map, "Win32/only"), Some(0));
    }

    /// The evidence that [`build_bundle_hash_map`]'s algorithm is the one
    /// the game actually uses, rather than merely self-consistent: every
    /// bundle hash map this game *shipped* is decoded with it, and every
    /// name in every table must resolve to the index it really sits at.
    /// 28107 names across 34 `.toc` files at the time this was written -
    /// see `docs/FILE_FORMATS.md`'s 2026-09-19 update.
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn real_shipped_hash_maps_all_decode_with_our_algorithm() {
        let (game, superbundles) = real_game_superbundles();
        let mut checked = 0usize;
        for (label, toc_data) in read_real_tocs(&game, &superbundles) {
            let bundles = parse_toc(&toc_data).expect("parse real toc");
            let hash_map = parse_bundle_hash_map(&toc_data).expect("parse real hash map");
            assert_eq!(hash_map.len(), bundles.len(), "{label}");
            for (i, entry) in bundles.iter().enumerate() {
                assert_eq!(
                    lookup_bundle_index(&hash_map, &entry.name),
                    Some(i),
                    "{label}: shipped hash map should resolve '{}' to {i}",
                    entry.name
                );
                checked += 1;
            }
        }
        assert!(checked > 28_000, "expected the whole game's bundle tables, got {checked}");
    }

    /// [`rebuild_toc`] against every real `.toc` in the game, both as a
    /// pure round-trip and with an extra bundle appended (the case the
    /// install engine needs). Byte-identity with the shipped file isn't
    /// asserted and isn't expected - see [`build_bundle_hash_map`]'s docs -
    /// so this checks the properties that matter instead: same bundle set,
    /// a hash map that resolves all of them, and chunk data carried
    /// through untouched.
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn real_rebuild_toc_round_trips_every_shipped_superbundle() {
        let (game, superbundles) = real_game_superbundles();
        let mut checked = 0usize;
        for (label, toc_data) in read_real_tocs(&game, &superbundles) {
            let original = parse_toc(&toc_data).expect("parse real toc");
            if original.is_empty() {
                continue;
            }
            let chunk_region = |toc: &[u8]| -> Vec<u8> {
                let body = &toc[TOC_HEADER_SIZE..];
                body[u32be(body, 0x0C) as usize..u32be(body, 0x20) as usize].to_vec()
            };

            for added in [0usize, 1] {
                let mut bundles = original.clone();
                if added == 1 {
                    bundles.push(BundleEntry {
                        name: "Win32/modmgr/added_bundle_probe".to_string(),
                        load_flag: BundleLoadFlag::InSuperbundle,
                        size: 1234,
                        offset: 999_999_999,
                    });
                }
                let rebuilt = rebuild_toc(&toc_data, &bundles).expect("rebuild_toc");
                let reparsed = parse_toc(&rebuilt).expect("reparse rebuilt toc");

                let mut want: Vec<_> = bundles.iter().map(|b| (&b.name, b.size, b.offset)).collect();
                let mut got: Vec<_> = reparsed.iter().map(|b| (&b.name, b.size, b.offset)).collect();
                want.sort();
                got.sort();
                assert_eq!(got, want, "{label} (+{added}): bundle set must survive a rebuild");

                let hash_map = parse_bundle_hash_map(&rebuilt).unwrap();
                for (i, entry) in reparsed.iter().enumerate() {
                    assert_eq!(
                        lookup_bundle_index(&hash_map, &entry.name),
                        Some(i),
                        "{label} (+{added}): rebuilt hash map must resolve '{}'",
                        entry.name
                    );
                }
                assert_eq!(
                    chunk_region(&rebuilt),
                    chunk_region(&toc_data),
                    "{label} (+{added}): chunk tables must be copied verbatim"
                );
                checked += 1;
            }
        }
        assert!(checked >= 60, "expected both variants of every superbundle, got {checked}");
    }

    fn real_game_superbundles() -> (std::path::PathBuf, Vec<String>) {
        let game = std::path::PathBuf::from(
            std::env::var("NFS_HEAT_PATH")
                .unwrap_or_else(|_| "/home/daelon4ik/steam_game/steamapps/common/Need for Speed Heat".to_string()),
        );
        let base = if game.join("Patch/layout.toc").exists() { "Patch" } else { "Data" };
        let layout = crate::dbobject::Layout::parse(&std::fs::read(game.join(base).join("layout.toc")).unwrap())
            .expect("parse layout.toc");
        (game, layout.superbundles)
    }

    fn read_real_tocs(game: &std::path::Path, superbundles: &[String]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for name in superbundles {
            for base in ["Data", "Patch"] {
                let path = game.join(base).join(format!("{name}.toc"));
                if let Ok(data) = std::fs::read(&path) {
                    if parse_toc(&data).map(|b| !b.is_empty()).unwrap_or(false) {
                        out.push((format!("{base}/{name}"), data));
                    }
                }
            }
        }
        assert!(!out.is_empty(), "no real .toc files found - is NFS_HEAT_PATH right?");
        out
    }
}
