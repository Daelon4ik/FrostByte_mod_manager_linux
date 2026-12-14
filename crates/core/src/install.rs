//! The install-engine: turns a set of `.fbmod` mods into a working
//! `ModData/Default/patch/` mod layer that NFS Heat loads when launched
//! with `-dataPath ModData/Default` (no DLL injection — see
//! `docs/ARCHITECTURE.md` §3 and `docs/FILE_FORMATS.md`). The game does
//! *not* pick the layer up on its own; see step 12 and the note below.
//!
//! Pipeline, per mod-apply:
//! 1. Parse every mod's patch payload ([`crate::fbmod::parse_patch_payload`])
//!    and merge into one `asset path -> replacement` map, later mods in the
//!    list winning ties (matches [`crate::profile::Profile`]'s load order).
//! 2. Parse the game's own `layout.toc` ([`crate::dbobject`]) for the
//!    superbundle list and the install-chunk → directory table.
//! 3. Locate which bundle (and which superbundle) currently holds each
//!    targeted asset, by scanning `Patch/Win32/*.toc`/`.sb` (falling back to
//!    `Data/Win32` for superbundles Patch doesn't override).
//! 4. For each install chunk touched, concatenate the replacement assets'
//!    already-Oodle-compressed blocks (straight from the `.fbmod` — no
//!    recompression needed, see `docs/FILE_FORMATS.md` section 6) into one
//!    freshly numbered `cas_NN.cas`.
//! 5. For each touched superbundle, rebuild every touched bundle with
//!    [`crate::superbundle::BinaryBundle::rebuild_patched`] (giving each
//!    targeted asset its own fresh identifier, even if it originally
//!    shared one with thousands of other, untouched assets — see that
//!    method's doc comment), append the rebuilt bytes to the end of the
//!    `.sb` file, and repoint that bundle's `.toc` table entry via
//!    [`crate::superbundle::patch_bundle_table_entry`]. A bundle that
//!    exists only in the *other* base has no entry to repoint, so it's
//!    added to the table instead and the `.toc` rebuilt around it with
//!    [`crate::superbundle::rebuild_toc`]. Both get written into
//!    `ModData/Default/patch/win32/`. Every other superbundle gets a
//!    0-byte `<name>?` placeholder, matching Frosty's own convention.
//! 6. Write `mods.json`, a copy of `layout.toc` with its checksum-ish
//!    header block zeroed (confirmed byte-for-byte identical to Frosty's
//!    own output otherwise), and a verbatim copy of `initfs_Win32`.
//! 7. Symlink every file of the game's own patch layer that steps 1-6
//!    didn't write, and link the game's `Data` source in alongside, so the
//!    pack is a complete stand-in for the game's data root — which is what
//!    `-dataPath` makes it. Both are mandatory, not optimizations; see
//!    those steps' own comments for what happens without them.
//!
//! The game has to be launched with `-dataPath <pack>` (or `GAME_DATA_DIR`)
//! for any of this to be read at all — it does *not* pick `ModData` up on
//! its own. See `docs/ARCHITECTURE.md` §3.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::dbobject::{DbObjectError, InstallChunk, Layout};
use crate::fbmod::{self, AssetKind, FbModError, PatchedAsset};
use crate::superbundle::{
    self, AssetKey, BinaryBundle, BundleLoadFlag, ChunkGuid, PatchTarget, SuperbundleError, TargetExtra, TocChunk,
};

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("I/O error at {path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("failed to parse {path}: {source}")]
    FbMod { path: PathBuf, source: FbModError },
    #[error("failed to parse layout.toc: {0}")]
    Layout(#[from] DbObjectError),
    #[error("failed to parse superbundle data in '{superbundle}': {source}")]
    Superbundle {
        superbundle: String,
        source: SuperbundleError,
    },
    #[error("layout.toc lists no install chunk covering superbundle '{0}'")]
    NoInstallChunkForSuperbundle(String),
    #[error("install chunk index {0} (from a CasFileIdentifier) is out of range for layout.toc's installChunks table")]
    InstallChunkIndexOutOfRange(u32),
}

fn io(path: &Path, source: std::io::Error) -> InstallError {
    InstallError::Io { path: path.to_path_buf(), source }
}

fn read_file(path: &Path) -> Result<Vec<u8>, InstallError> {
    fs::read(path).map_err(|e| io(path, e))
}

/// Blanks the high-entropy block every `toc`-format file carries between
/// its magic and its body (`0x08..0x22C`) — apparently a signature over
/// the file, since leaving the original in place on a `.toc` we edited
/// makes the game shut itself down ~25s into startup. Frosty zeroes it
/// too, in both `layout.toc` and the per-superbundle `.toc`s (byte-level
/// comparison in `docs/FILE_FORMATS.md`); this engine used to do it only
/// for `layout.toc`, which is why every superbundle it patched carried a
/// stale one.
///
/// Blank doesn't verify either: the game quits ~9s into startup on a
/// zeroed block too, unless a `CryptBase.dll` bypass is loaded — ours or
/// Frosty's; [`crate::proton`] installs ours and the DLL override Proton
/// needs to load it.
fn zero_toc_signature_block(toc: &mut [u8]) {
    for b in &mut toc[8..superbundle::TOC_HEADER_SIZE] {
        *b = 0;
    }
}

fn write_file(path: &Path, data: &[u8]) -> Result<(), InstallError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
    }
    fs::write(path, data).map_err(|e| io(path, e))
}

/// One mod to install, in load order (later entries win asset conflicts —
/// see [`crate::profile::Profile::active_mods_in_order`]).
#[derive(Debug, Clone)]
pub struct ModSource {
    pub fbmod_path: PathBuf,
    pub name: String,
    pub version: String,
    pub category: String,
    pub link: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Base {
    Data,
    Patch,
}

impl Base {
    fn dir_name(self) -> &'static str {
        match self {
            Base::Data => "Data",
            Base::Patch => "Patch",
        }
    }
}

/// `layout.toc` superbundle/install-chunk names look like `Win32/vehicles1`
/// on disk under `Data/`/`Patch/`, but the real, observed `ModData` layer
/// lowercases that leading segment (`ModData/Default/patch/win32/...`) -
/// confirmed on this machine's live Frosty output. Applies to any
/// game-relative path derived from `layout.toc` when writing into ModData.
fn moddata_relative(win32_relative_path: &str) -> String {
    win32_relative_path.replacen("Win32/", "win32/", 1)
}

fn superbundle_toc_path(game_root: &Path, base: Base, name: &str) -> PathBuf {
    game_root.join(base.dir_name()).join(format!("{name}.toc"))
}

fn superbundle_sb_path(game_root: &Path, base: Base, name: &str) -> PathBuf {
    game_root.join(base.dir_name()).join(format!("{name}.sb"))
}

/// Which base a superbundle's `.toc`/`.sb` is actually written to on
/// install: `Patch` when the game has one for this superbundle (matching
/// the real, observed `ModData` convention - see the install-engine's
/// module docs), else `Data`. Used to decide whether a located asset's
/// bundle can actually be patched - see [`locate_assets`]'s doc comment.
fn write_base_for(game_root: &Path, superbundle_name: &str) -> Base {
    if superbundle_toc_path(game_root, Base::Patch, superbundle_name).exists() {
        Base::Patch
    } else {
        Base::Data
    }
}

fn load_layout(game_root: &Path) -> Result<(Layout, Vec<u8>, Base), InstallError> {
    let base = if game_root.join("Patch/layout.toc").exists() {
        Base::Patch
    } else {
        Base::Data
    };
    let path = game_root.join(base.dir_name()).join("layout.toc");
    let data = read_file(&path)?;
    let layout = Layout::parse(&data)?;
    Ok((layout, data, base))
}

/// One place in the game's tables an asset is listed: a bundle entry (ebx,
/// res or chunk table), or an entry of a superbundle `.toc`'s own chunk
/// table. An asset is usually listed in one place, but chunks often sit in
/// a `.toc` *and* several bundles, and every one of them has to point at
/// the new content - the game reads whichever it loads first, and a
/// texture header pointing at new pixels while another bundle still points
/// at old ones is the kind of mismatch that ends a startup early.
#[derive(Debug, Clone)]
enum AssetLocation {
    Bundle(BundleLocation),
    TocChunk(TocChunkLocation),
}

impl AssetLocation {
    fn superbundle(&self) -> &str {
        match self {
            AssetLocation::Bundle(b) => &b.superbundle,
            AssetLocation::TocChunk(t) => &t.superbundle,
        }
    }

    /// The install chunk (catalog) whose cas this occurrence's new content
    /// goes into: the superbundle's, for a bundle entry; the entry's own
    /// catalog for a `.toc` chunk - `chunksN` superbundles belong to no
    /// install chunk in `layout.toc`, their entries name one each.
    fn install_chunk<'l>(&self, layout: &'l Layout) -> Result<(u32, &'l InstallChunk), InstallError> {
        match self {
            AssetLocation::Bundle(b) => layout
                .install_chunk_for_superbundle(&b.superbundle)
                .ok_or_else(|| InstallError::NoInstallChunkForSuperbundle(b.superbundle.clone())),
            AssetLocation::TocChunk(t) => {
                let index = t.entry.catalog as u32;
                layout
                    .install_chunks
                    .get(index as usize)
                    .map(|chunk| (index, chunk))
                    .ok_or(InstallError::InstallChunkIndexOutOfRange(index))
            }
        }
    }
}

/// Where a bundle entry was found. `bundle_index` is the bundle's position
/// in `superbundle::parse_toc`'s result for `base` (needed to repoint its
/// `.toc` table entry after `rebuild_patched` relocates it - see
/// [`superbundle::patch_bundle_table_entry`]). `asset_index` is the
/// entry's position in [`BinaryBundle::keys`] order - confirmed against
/// Frosty's real output that this (not alphabetical-by-path, which is what
/// a first attempt used) is the order it writes patched assets into a
/// fresh `cas_NN.cas`.
#[derive(Debug, Clone)]
struct BundleLocation {
    superbundle: String,
    base: Base,
    /// Needed when `base` isn't the superbundle's write base: the bundle
    /// then has to be *introduced* into the written `.toc`'s table, which
    /// means writing its name (see [`superbundle::rebuild_toc`]).
    bundle_name: String,
    bundle_index: usize,
    bundle_offset: u64,
    asset_index: usize,
}

/// Where a `.toc` chunk-table entry was found: `data_index` is its
/// position in [`superbundle::parse_toc_chunks`]'s result for `base`.
#[derive(Debug, Clone)]
struct TocChunkLocation {
    superbundle: String,
    base: Base,
    data_index: usize,
    entry: TocChunk,
}

/// Finds every place each of `wanted` is listed (see [`AssetLocation`]).
/// Assets never found anywhere (e.g. a mod adding wholly new content this
/// game install doesn't have, rather than replacing something existing)
/// are simply absent from the returned map instead of failing the whole
/// call - see [`install_mods`], which reports them back via
/// [`InstallReport::content_unresolved`] and still installs everything
/// else.
///
/// For each superbundle, `Patch/{name}.toc`'s bundle table is merged with
/// `Data/{name}.toc`'s (Patch entries winning on name collision) exactly
/// when Patch's header declares `HasBaseBundles` - meaning that table is a
/// genuine incremental overlay, not a self-contained replacement (see
/// [`superbundle::has_base_bundles`]'s docs and `docs/FILE_FORMATS.md`'s
/// 2026-09-13 update). Without this, a bundle present only in `Data`
/// (never copied into the smaller Patch overlay - confirmed on this real
/// game install for `Win32/levels/mainlevel`'s baked-lighting/garage
/// bundles) was wrongly reported as not existing in the game at all. The
/// `.toc` chunk tables merge the same way under `HasBaseChunks` (Patch
/// `chunksN.toc` overlay Data's), keyed by chunk id.
///
/// A bundle or chunk found only in `Data` while the superbundle writes
/// through `Patch` (see [`write_base_for`]) has no entry in the `.toc` that
/// gets written, so [`install_mods`] adds one (see
/// [`superbundle::rebuild_toc`], [`superbundle::rebuild_toc_chunks`]).
///
/// Each list comes out in a fixed order (write-base bundles first, then
/// by bundle index, then the `.toc` chunk table), which is what keeps
/// repeated installs of the same mod set byte-identical.
fn locate_assets(
    game_root: &Path,
    layout: &Layout,
    wanted: &HashSet<AssetKey>,
) -> Result<HashMap<AssetKey, Vec<AssetLocation>>, InstallError> {
    let mut located: HashMap<AssetKey, Vec<AssetLocation>> = HashMap::new();
    let wanted_chunks: HashSet<ChunkGuid> = wanted
        .iter()
        .filter_map(|k| match k {
            AssetKey::Chunk(g) => Some(*g),
            _ => None,
        })
        .collect();

    for superbundle_name in &layout.superbundles {
        let data_toc_path = superbundle_toc_path(game_root, Base::Data, superbundle_name);
        let patch_toc_path = superbundle_toc_path(game_root, Base::Patch, superbundle_name);
        let data_toc = if data_toc_path.exists() { Some(read_file(&data_toc_path)?) } else { None };
        let patch_toc = if patch_toc_path.exists() { Some(read_file(&patch_toc_path)?) } else { None };
        if data_toc.is_none() && patch_toc.is_none() {
            continue;
        }
        let write_base = write_base_for(game_root, superbundle_name);

        // --- bundles ---
        let data_bundles = data_toc.as_ref().and_then(|d| superbundle::parse_toc(d).ok());
        let patch_bundles = patch_toc.as_ref().and_then(|d| superbundle::parse_toc(d).ok());
        let merge_bundles = data_bundles.is_some()
            && patch_toc.as_ref().is_some_and(|d| superbundle::has_base_bundles(d).unwrap_or(false));

        // Which (base, index-within-that-base's-own-toc-table) wins per
        // bundle name - `bundle_index` must stay relative to a single
        // base's own `parse_toc` result, since that's what
        // `patch_bundle_table_entry` (called later, per base) indexes into.
        let mut effective: HashMap<&str, (Base, usize)> = HashMap::new();
        if patch_bundles.is_none() || merge_bundles {
            if let Some(bundles) = &data_bundles {
                for (i, e) in bundles.iter().enumerate() {
                    effective.insert(e.name.as_str(), (Base::Data, i));
                }
            }
        }
        if let Some(bundles) = &patch_bundles {
            for (i, e) in bundles.iter().enumerate() {
                effective.insert(e.name.as_str(), (Base::Patch, i));
            }
        }
        let mut scan_order: Vec<(Base, usize)> = effective.values().copied().collect();
        scan_order.sort_by_key(|(base, bundle_index)| (*base != write_base, *bundle_index));

        let mut sb_cache: HashMap<Base, Vec<u8>> = HashMap::new();
        for (base, bundle_index) in scan_order {
            let bundle = match base {
                Base::Data => &data_bundles.as_ref().expect("base=Data implies data_bundles is Some")[bundle_index],
                Base::Patch => {
                    &patch_bundles.as_ref().expect("base=Patch implies patch_bundles is Some")[bundle_index]
                }
            };
            if bundle.load_flag != BundleLoadFlag::InSuperbundle {
                continue;
            }
            if !sb_cache.contains_key(&base) {
                let sb_data = read_file(&superbundle_sb_path(game_root, base, superbundle_name))?;
                sb_cache.insert(base, sb_data);
            }
            let Ok(bb) = BinaryBundle::parse(&sb_cache[&base], bundle.offset) else {
                continue;
            };
            for (asset_index, key) in bb.keys().enumerate() {
                if !wanted.contains(&key) {
                    continue;
                }
                located.entry(key).or_default().push(AssetLocation::Bundle(BundleLocation {
                    superbundle: superbundle_name.clone(),
                    base,
                    bundle_name: bundle.name.clone(),
                    bundle_index,
                    bundle_offset: bundle.offset,
                    asset_index,
                }));
            }
        }

        // --- the .toc's own chunk table ---
        if wanted_chunks.is_empty() {
            continue;
        }
        let data_chunks = data_toc.as_ref().and_then(|d| superbundle::parse_toc_chunks(d).ok());
        let patch_chunks = patch_toc.as_ref().and_then(|d| superbundle::parse_toc_chunks(d).ok());
        let merge_chunks = data_chunks.is_some()
            && patch_toc.as_ref().is_some_and(|d| superbundle::has_base_chunks(d).unwrap_or(false));
        let mut seen: HashSet<ChunkGuid> = HashSet::new();
        let mut tables: Vec<(Base, &Vec<TocChunk>)> = Vec::new();
        if let Some(c) = &patch_chunks {
            tables.push((Base::Patch, c));
        }
        if patch_chunks.is_none() || merge_chunks {
            if let Some(c) = &data_chunks {
                tables.push((Base::Data, c));
            }
        }
        for (base, chunks) in tables {
            for (data_index, entry) in chunks.iter().enumerate() {
                if !wanted_chunks.contains(&entry.guid) || !seen.insert(entry.guid) {
                    continue;
                }
                located.entry(AssetKey::Chunk(entry.guid)).or_default().push(AssetLocation::TocChunk(
                    TocChunkLocation { superbundle: superbundle_name.clone(), base, data_index, entry: *entry },
                ));
            }
        }
    }

    Ok(located)
}

fn cas_index_from_filename(name: &str) -> Option<u32> {
    name.strip_prefix("cas_")?
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// Next free `cas_NN` index under `install_bundle` (e.g.
/// `Win32/configurations/superbundleinstallpackage`) *within the mod
/// layer*, which is the only place the number has to be free: a patched
/// asset's `CasFileIdentifier` carries `isPatch=true`, and for a bundle
/// loaded out of the mod layer that resolves against the mod layer itself
/// (see `docs/FILE_FORMATS.md`). The layer is populated from `base`, so
/// that's the directory to number against.
///
/// Counting `Data/`'s files too - which this used to do - overshoots and
/// leaves a hole in the layer's sequence: `Patch/` ends at `cas_18` and
/// `Data/` has a `cas_19`, so the fresh file came out as `cas_20` with no
/// `cas_19` beside it, and the game then never reached the patched
/// content (it shuts down ~25s into startup). Real Frosty writes `cas_19`
/// here, i.e. numbers against the patch layer alone.
fn next_free_cas_index(game_root: &Path, base: Base, install_bundle: &str) -> u32 {
    let mut max_index: Option<u32> = None;
    let dir = game_root.join(base.dir_name()).join(install_bundle);
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            if let Some(idx) = entry
                .file_name()
                .to_str()
                .and_then(cas_index_from_filename)
            {
                max_index = Some(max_index.map_or(idx, |m| m.max(idx)));
            }
        }
    }
    max_index.map_or(0, |m| m + 1)
}

/// The key an asset is installed under: ebx, res and chunks are separate
/// namespaces (see [`AssetKey`]).
fn asset_key(asset: &PatchedAsset) -> AssetKey {
    match &asset.kind {
        AssetKind::Ebx => AssetKey::Ebx(asset.path.clone()),
        AssetKind::Res { .. } => AssetKey::Res(asset.path.clone()),
        AssetKind::Chunk { guid, .. } => AssetKey::Chunk(*guid),
    }
}

#[derive(Debug, Default)]
pub struct InstallReport {
    pub superbundles_patched: Vec<String>,
    pub assets_patched: usize,
    pub cas_files_written: Vec<PathBuf>,
    /// Paths this mod set touches but left untouched (still vanilla)
    /// rather than risk writing wrong bytes or blocking the rest of an
    /// otherwise-installable mod set over a few assets it can't handle.
    /// Two reasons land here: the replacement content couldn't be matched
    /// to a record in its `.fbmod` (see `fbmod::PatchedAsset::block`'s
    /// docs), or the asset doesn't exist anywhere in this game install, in
    /// which case there's no bundle to put it in - the mod adds wholly new
    /// content, and *creating* a bundle is a different capability from
    /// adding an existing one to the patch layer (which
    /// [`superbundle::rebuild_toc`] does handle). Not distinguished from
    /// each other in this list - see `docs/FILE_FORMATS.md` if that
    /// matters.
    pub content_unresolved: Vec<String>,
}

/// Coarse progress of [`install_mods_with_progress`], reported at the start
/// of each stage. Mod parsing and asset location dominate the run time on
/// large packs (tens of seconds), so those are the stages worth showing.
#[derive(Debug, Clone, Copy)]
pub enum InstallProgress<'a> {
    /// Parsing mod `index` (0-based) of `total`.
    ParsingMod { index: usize, total: usize, name: &'a str },
    /// Scanning the game's superbundles for the `assets` targeted assets.
    LocatingAssets { assets: usize },
    /// Rebuilding patched superbundle `index` (0-based) of `total`.
    WritingSuperbundle { index: usize, total: usize, name: &'a str },
    /// Writing placeholders, cas files, `mods.json`, `layout.toc`, `initfs`.
    WritingLayer,
    /// Symlinking the game's untouched files into the layer.
    LinkingGameFiles,
}

/// Installs `mods` (in load order) into `game_root`'s `ModData/Default/
/// patch/` layer, replacing whatever mod layer (ours or Frosty's) was there
/// before. Passing an empty `mods` slice regenerates an all-placeholder
/// layer with no active mods - a clean uninstall.
pub fn install_mods(game_root: &Path, mods: &[ModSource]) -> Result<InstallReport, InstallError> {
    install_mods_with_progress(game_root, mods, |_| {})
}

/// [`install_mods`], calling `progress` as each stage starts.
pub fn install_mods_with_progress(
    game_root: &Path,
    mods: &[ModSource],
    mut progress: impl FnMut(InstallProgress<'_>),
) -> Result<InstallReport, InstallError> {
    // 1. Parse every mod's payload, merging by asset (later mod wins).
    // Ebx, res and chunks are separate namespaces (see `AssetKey`).
    // Resources this engine can't install (new assets, custom-handler
    // merges - see `fbmod::Unsupported`) are reported back, not guessed at.
    let mut merged: HashMap<AssetKey, PatchedAsset> = HashMap::new();
    let mut content_unresolved: Vec<String> = Vec::new();
    for (index, m) in mods.iter().enumerate() {
        progress(InstallProgress::ParsingMod {
            index,
            total: mods.len(),
            name: &m.name,
        });
        let assets = fbmod::parse_patch_payload(&m.fbmod_path).map_err(|source| InstallError::FbMod {
            path: m.fbmod_path.clone(),
            source,
        })?;
        for asset in assets {
            merged.insert(asset_key(&asset), asset);
        }
    }
    merged.retain(|_, asset| {
        let installable = asset.block.is_some()
            && match &asset.kind {
                AssetKind::Res { res_meta, .. } => res_meta.len() == 16,
                _ => true,
            };
        if !installable {
            content_unresolved.push(asset.path.clone());
        }
        installable
    });

    let (layout, layout_data, layout_base) = load_layout(game_root)?;

    // 2. Find every place each targeted asset is listed.
    let wanted: HashSet<AssetKey> = merged.keys().cloned().collect();
    progress(InstallProgress::LocatingAssets { assets: wanted.len() });
    let located = locate_assets(game_root, &layout, &wanted)?;

    // Assets the mod targets that don't exist in this game install at all
    // (the mod adds wholly new content, e.g. a new vehicle or brand,
    // rather than replacing something existing - that needs a bundle to
    // be *created*, not just added to the patch layer's table) are left
    // untouched rather than blocking the whole install: a pack can
    // legitimately mix thousands of patchable assets with a few new ones.
    for (key, asset) in &merged {
        if !located.contains_key(key) {
            content_unresolved.push(asset.path.clone());
        }
    }
    merged.retain(|key, _| located.contains_key(key));
    content_unresolved.sort();
    content_unresolved.dedup();

    // Which base each touched superbundle is written from, resolved once:
    // it decides both the cas-file write order below and, per bundle or
    // chunk, whether the written `.toc` already lists it (repoint in
    // place) or has to have it added (see `locate_assets`).
    let mut write_bases: HashMap<&str, Base> = HashMap::new();
    for locations in located.values() {
        for location in locations {
            write_bases
                .entry(location.superbundle())
                .or_insert_with(|| write_base_for(game_root, location.superbundle()));
        }
    }

    // 3. Group targeted assets by install chunk, assign each a fresh cas
    // file + offset, and build that chunk's new cas file bytes. An asset
    // listed in several superbundles of the same install chunk is written
    // once and shared.
    struct ChunkBuild {
        install_bundle: String,
        cas_index: u32,
        bytes: Vec<u8>,
    }
    let mut chunks: HashMap<u32, ChunkBuild> = HashMap::new();
    let mut placed: HashMap<(AssetKey, u32), PatchTarget> = HashMap::new();

    // Deterministic order so repeated installs of the same mod set produce
    // byte-identical cas files - by position (superbundle, bundle_index,
    // asset_index), matching Frosty's own real output (confirmed
    // byte-for-byte; alphabetical-by-path does not match). Bundles being
    // added from the other base sort after the write base's own, and
    // `.toc` chunk-table entries after all bundles of their superbundle,
    // so a mod set that touches neither keeps the exact ordering that was
    // verified against Frosty.
    let mut occurrences: Vec<(&AssetKey, &AssetLocation)> =
        located.iter().flat_map(|(key, locations)| locations.iter().map(move |l| (key, l))).collect();
    occurrences.sort_by(|(ka, a), (kb, b)| {
        let order = |l: &AssetLocation| match l {
            AssetLocation::Bundle(b) => {
                let from_other_base = b.base != write_bases[b.superbundle.as_str()];
                (b.superbundle.clone(), from_other_base as u8, b.bundle_index, b.asset_index)
            }
            AssetLocation::TocChunk(t) => (t.superbundle.clone(), 2, t.base as usize, t.data_index),
        };
        order(a).cmp(&order(b)).then_with(|| ka.cmp(kb))
    });

    for (key, location) in &occurrences {
        let (chunk_index, chunk) = location.install_chunk(&layout)?;
        if placed.contains_key(&((*key).clone(), chunk_index)) {
            continue;
        }
        let build = chunks.entry(chunk_index).or_insert_with(|| ChunkBuild {
            install_bundle: chunk.install_bundle.clone(),
            cas_index: next_free_cas_index(game_root, layout_base, &chunk.install_bundle),
            bytes: Vec::new(),
        });
        let asset = &merged[*key];
        let block = asset.block.as_ref().expect("only installable assets are merged");
        let cas_offset = build.bytes.len() as u32;
        build.bytes.extend_from_slice(block);
        let extra = match &asset.kind {
            AssetKind::Ebx => TargetExtra::None,
            AssetKind::Res { res_type, res_rid, res_meta } => TargetExtra::Res {
                res_type: *res_type,
                res_rid: *res_rid,
                res_meta: res_meta.as_slice().try_into().expect("checked to be 16 bytes above"),
            },
            AssetKind::Chunk { logical_offset, logical_size, .. } => {
                TargetExtra::Chunk { logical_offset: *logical_offset, logical_size: *logical_size }
            }
        };
        placed.insert(
            ((*key).clone(), chunk_index),
            PatchTarget {
                new_original_size: asset.decompressed_size,
                cas_offset,
                cas_size: block.len() as u32,
                sha1: asset.sha1,
                extra,
            },
        );
    }

    // 4. Reset the ModData patch layer's win32 directory, then rebuild it.
    let patch_dir = game_root.join("ModData/Default/patch");
    let win32_dir = patch_dir.join("win32");
    if win32_dir.exists() {
        fs::remove_dir_all(&win32_dir).map_err(|e| io(&win32_dir, e))?;
    }
    fs::create_dir_all(&win32_dir).map_err(|e| io(&win32_dir, e))?;

    // 5. Write each touched superbundle's patched .sb + .toc.
    let mut patched_superbundles: HashSet<&str> = HashSet::new();
    for (_, location) in &occurrences {
        patched_superbundles.insert(location.superbundle());
    }
    let mut superbundles_patched: Vec<String> = patched_superbundles.iter().map(|s| s.to_string()).collect();
    superbundles_patched.sort();

    for (sb_index, superbundle_name) in superbundles_patched.iter().enumerate() {
        progress(InstallProgress::WritingSuperbundle {
            index: sb_index,
            total: superbundles_patched.len(),
            name: superbundle_name,
        });
        let sb_err = |source: SuperbundleError| InstallError::Superbundle {
            superbundle: superbundle_name.clone(),
            source,
        };
        let base = write_bases[superbundle_name.as_str()];
        let other_base = match base {
            Base::Patch => Base::Data,
            Base::Data => Base::Patch,
        };

        let target_of = |key: &AssetKey, location: &AssetLocation| -> Result<(u32, u32, PatchTarget), InstallError> {
            let (chunk_index, _) = location.install_chunk(&layout)?;
            Ok((chunk_index, chunks[&chunk_index].cas_index, placed[&(key.clone(), chunk_index)]))
        };

        let mut toc_data = read_file(&superbundle_toc_path(game_root, base, superbundle_name))?;
        let sb_path = superbundle_sb_path(game_root, base, superbundle_name);
        let mut sb_data = if sb_path.exists() { Some(read_file(&sb_path)?) } else { None };

        // Group targeted bundle entries by the bundle holding them. Keyed
        // by (base, bundle_index) because a superbundle's bundles can come
        // from either base and `bundle_index` is only meaningful within
        // one base's own table.
        type BundleTargets<'a> = (u64, &'a str, HashMap<AssetKey, PatchTarget>);
        let mut targets_by_bundle: HashMap<(Base, usize), BundleTargets> = HashMap::new();
        let mut toc_chunk_edits: Vec<(&TocChunkLocation, (u32, u32, PatchTarget))> = Vec::new();
        // Every bundle entry of one superbundle shares its install chunk.
        let mut bundle_cas: Option<(u32, u32)> = None;
        for (key, location) in &occurrences {
            match location {
                AssetLocation::Bundle(b) if &b.superbundle == superbundle_name => {
                    let (chunk_index, cas_index, target) = target_of(key, location)?;
                    bundle_cas = Some((chunk_index, cas_index));
                    targets_by_bundle
                        .entry((b.base, b.bundle_index))
                        .or_insert_with(|| (b.bundle_offset, b.bundle_name.as_str(), HashMap::new()))
                        .2
                        .insert((*key).clone(), target);
                }
                AssetLocation::TocChunk(t) if &t.superbundle == superbundle_name => {
                    toc_chunk_edits.push((t, target_of(key, location)?));
                }
                _ => {}
            }
        }

        // The other base's `.sb`, read only if some targeted bundle
        // actually lives there.
        let mut other_sb_data: Option<Vec<u8>> = None;
        // Bundles that exist only in the other base and so have no entry
        // in the table we're writing: their rebuilt bytes still go into
        // our `.sb`, but the `.toc` needs a brand new table entry, which
        // means rebuilding it (see `superbundle::rebuild_toc`).
        let mut bundles_to_add: Vec<superbundle::BundleEntry> = Vec::new();

        // Sorted so the appended-bundle order in the `.sb` (and the added
        // entries' order) doesn't depend on HashMap iteration.
        let mut bundle_keys: Vec<&(Base, usize)> = targets_by_bundle.keys().collect();
        bundle_keys.sort_by_key(|(b, i)| (*b != base, *i));

        for key in bundle_keys {
            let (bundle_offset, bundle_name, targets) = &targets_by_bundle[key];
            let from_write_base = key.0 == base;
            let sb_out = sb_data.as_mut().ok_or_else(|| {
                sb_err(SuperbundleError::TooShort { expected: 1, actual: 0 }) // a bundle hit implies an .sb
            })?;
            let source_sb: &[u8] = if from_write_base {
                sb_out
            } else {
                if other_sb_data.is_none() {
                    other_sb_data = Some(read_file(&superbundle_sb_path(game_root, other_base, superbundle_name))?);
                }
                other_sb_data.as_ref().expect("just filled in")
            };

            let (chunk_index, cas_index) = bundle_cas.expect("set for every superbundle with a bundle target");
            let bb = BinaryBundle::parse(source_sb, *bundle_offset).map_err(sb_err)?;
            let rebuilt = bb.rebuild_patched(source_sb, chunk_index, cas_index, targets).map_err(sb_err)?;

            // Appended, not overwritten in place: rebuild_patched's output
            // is generally a different length than the original bundle
            // (every asset newly unshared out of a flag=0 run grows by 4
            // bytes), so it can't stay at its old offset. Appending avoids
            // needing to shift every other bundle's .toc-recorded offset.
            // A bundle taken from the other base is appended the same way -
            // it just has no old offset to begin with.
            let sb_out = sb_data.as_mut().expect("checked above");
            let new_offset = sb_out.len() as u64;
            let new_size = rebuilt.len() as u32;
            sb_out.extend_from_slice(&rebuilt);

            if from_write_base {
                superbundle::patch_bundle_table_entry(&mut toc_data, key.1, new_offset, new_size).map_err(sb_err)?;
            } else {
                bundles_to_add.push(superbundle::BundleEntry {
                    name: bundle_name.to_string(),
                    load_flag: BundleLoadFlag::InSuperbundle,
                    size: new_size,
                    offset: new_offset,
                });
            }
        }

        if !bundles_to_add.is_empty() {
            // Only rebuild the `.toc` when there's something to add: the
            // in-place path above is the one verified byte-for-byte
            // against real Frosty output, so mod sets that don't need a
            // new table entry keep taking it unchanged.
            let mut bundles = superbundle::parse_toc(&toc_data).map_err(sb_err)?;
            bundles.append(&mut bundles_to_add);
            toc_data = superbundle::rebuild_toc(&toc_data, &bundles).map_err(sb_err)?;
        }

        // The `.toc`'s own chunk table: entries the written `.toc` already
        // has are repointed in place; ones only the other base lists are
        // added, which rebuilds the table (its hash map depends on the
        // count). Done after the bundle-table rebuild above, which copies
        // the chunk sections verbatim and so keeps `data_index` valid.
        let mut chunks_to_add: Vec<TocChunk> = Vec::new();
        for (location, (chunk_index, cas_index, target)) in &toc_chunk_edits {
            let narrow = |v: u32| u8::try_from(v).map_err(|_| sb_err(SuperbundleError::UnexpectedTocLayout));
            let entry = TocChunk {
                is_patch: true,
                catalog: narrow(*chunk_index)?,
                cas: narrow(*cas_index)?,
                offset: target.cas_offset,
                size: target.cas_size,
                ..location.entry
            };
            if location.base == base {
                superbundle::patch_toc_chunk(&mut toc_data, location.data_index, &entry).map_err(sb_err)?;
            } else {
                chunks_to_add.push(entry);
            }
        }
        if !chunks_to_add.is_empty() {
            let mut all = superbundle::parse_toc_chunks(&toc_data).map_err(sb_err)?;
            all.append(&mut chunks_to_add);
            toc_data = superbundle::rebuild_toc_chunks(&toc_data, &all).map_err(sb_err)?;
        }

        if let Some(sb_data) = &sb_data {
            let rel = moddata_relative(&format!("{superbundle_name}.sb"));
            write_file(&patch_dir.join(&rel), sb_data)?;
        }
        zero_toc_signature_block(&mut toc_data);
        let rel = moddata_relative(&format!("{superbundle_name}.toc"));
        write_file(&patch_dir.join(&rel), &toc_data)?;
    }

    // 6. 0-byte placeholders for every untouched superbundle.
    progress(InstallProgress::WritingLayer);
    for superbundle_name in &layout.superbundles {
        if patched_superbundles.contains(superbundle_name.as_str()) {
            continue;
        }
        for ext in ["sb", "toc"] {
            let rel = moddata_relative(&format!("{superbundle_name}.{ext}?"));
            write_file(&patch_dir.join(&rel), &[])?;
        }
    }

    // 7. Write each touched install chunk's new cas file.
    let mut cas_files_written = Vec::new();
    for build in chunks.values() {
        let rel_dir = moddata_relative(&build.install_bundle);
        let rel = format!("{rel_dir}/cas_{:02}.cas", build.cas_index);
        let path = patch_dir.join(&rel);
        write_file(&path, &build.bytes)?;
        cas_files_written.push(path);
    }

    // 8. mods.json.
    #[derive(serde::Serialize)]
    struct ModsJsonEntry<'a> {
        name: &'a str,
        version: &'a str,
        category: &'a str,
        link: &'a str,
        file_name: String,
    }
    let mods_json: Vec<ModsJsonEntry> = mods
        .iter()
        .map(|m| ModsJsonEntry {
            name: &m.name,
            version: &m.version,
            category: &m.category,
            link: &m.link,
            file_name: m
                .fbmod_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        })
        .collect();
    let mods_json_text = serde_json::to_string_pretty(&mods_json).expect("serializing a plain struct can't fail");
    write_file(&patch_dir.join("mods.json"), mods_json_text.as_bytes())?;

    // 9. layout.toc: verbatim copy, signature block blanked like every
    // other `.toc` we write (see [`zero_toc_signature_block`]) - confirmed
    // byte-identical to Frosty's own ModData output otherwise.
    let mut moddata_layout = layout_data.clone();
    zero_toc_signature_block(&mut moddata_layout);
    write_file(&patch_dir.join("layout.toc"), &moddata_layout)?;

    // 10. initfs: verbatim copy, case-adjusted (`initfs_Win32` -> `initfs_win32`).
    let initfs_src = game_root.join(layout_base.dir_name()).join("initfs_Win32");
    let initfs_data = read_file(&initfs_src)?;
    write_file(&patch_dir.join("initfs_win32"), &initfs_data)?;

    // 11. Symlink everything the game's own patch layer has that we didn't
    // write ourselves.
    //
    // This is not an optimization - the layer is unusable without it.
    // Launched with `-dataPath`, the mod layer *replaces* the patch layer
    // rather than overlaying it, and a `CasFileIdentifier` with
    // `isPatch=true` resolves relative to whatever that path is (see
    // `docs/FILE_FORMATS.md`). The bundles we rebuild keep their untouched
    // assets' original identifiers, so a single patched superbundle still
    // points tens of thousands of assets at `cas_01..cas_07` - files that
    // live in the game's real `Patch/` and would simply be missing here.
    // Observed directly: the game exits ~14s into startup without a crash
    // dump when they aren't reachable. Matches what Frosty's own
    // `FrostyModExecutor` does ("create symbolic links for everything that
    // is in gamePatchPath but not in modDataPath").
    //
    // Symlinks, not copies: `Patch/` is ~8GB on this game.
    //
    // Destination paths are lowercased whole, because every real file we
    // write above already is (`win32/...` via [`moddata_relative`],
    // `initfs_win32`) and a case-differing duplicate would be a *second*
    // directory on a case-sensitive filesystem - which the case-insensitive
    // lookup the game does through Wine could then resolve to instead of
    // ours, silently shadowing the patched files.
    progress(InstallProgress::LinkingGameFiles);
    let base_dir = game_root.join(layout_base.dir_name());
    let mut dirs = vec![base_dir.clone()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(&dir).map_err(|e| io(&dir, e))?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let Ok(relative) = path.strip_prefix(&base_dir) else { continue };
            let destination = patch_dir.join(relative.to_string_lossy().to_lowercase());
            if destination.exists() {
                continue;
            }
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent).map_err(|e| io(parent, e))?;
            }
            std::os::unix::fs::symlink(&path, &destination).map_err(|e| io(&destination, e))?;
        }
    }

    // 12. Link the *other* source into the pack.
    //
    // `-dataPath` replaces the game's whole data root, not just its patch
    // layer: the game resolves both `data/` and `patch/` underneath it. A
    // pack with only `patch/` therefore hides the ~30GB base game, and the
    // game dies ~8s into startup - measured, and identical whether the
    // patch layer holds our mods or nothing but symlinks to vanilla files,
    // which is what proved the cause is the missing source rather than
    // anything we generate. With this link the same layer ran for 533s
    // (ended by quitting, not crashing).
    if let Some(other) = [Base::Data, Base::Patch].into_iter().find(|b| *b != layout_base) {
        let source = game_root.join(other.dir_name());
        if source.is_dir() {
            let link = patch_dir
                .parent()
                .expect("patch_dir is always <pack>/patch")
                .join(other.dir_name().to_lowercase());
            // Re-applying must not fail on the link left by a previous run
            // (and `remove_file` is the right call even though it points at
            // a directory - it's a symlink).
            if link.symlink_metadata().is_ok() {
                fs::remove_file(&link).map_err(|e| io(&link, e))?;
            }
            std::os::unix::fs::symlink(&source, &link).map_err(|e| io(&link, e))?;
        }
    }

    let assets_patched = merged.len();
    Ok(InstallReport {
        superbundles_patched,
        assets_patched,
        cas_files_written,
        content_unresolved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nfs_heat_path() -> PathBuf {
        PathBuf::from(
            std::env::var("NFS_HEAT_PATH")
                .unwrap_or_else(|_| "/home/daelon4ik/steam_game/steamapps/common/Need for Speed Heat".to_string()),
        )
    }

    /// Runs `body` with the machine's real `ModData` moved aside, then puts
    /// it back — for the tests that have to install for real. Every such
    /// test shares one lock: `cargo test` runs tests on several threads,
    /// and two of them moving the same directory at once means one finds it
    /// already gone (which is exactly what happened the first time a second
    /// installing test was added). Poisoning is ignored on purpose: a panic
    /// inside `body` is caught and the directory restored before it
    /// propagates, so the next test still finds a consistent machine.
    fn with_real_mod_data_restored(body: impl FnOnce() + std::panic::UnwindSafe) {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());

        let game = nfs_heat_path();
        let mod_data = game.join("ModData");
        let backup = mod_data.with_extension("modmgr_test_backup");
        if backup.exists() {
            fs::remove_dir_all(&backup).unwrap();
        }
        fs::rename(&mod_data, &backup).expect("back up real ModData before overwriting it");

        let result = std::panic::catch_unwind(body);

        fs::remove_dir_all(&mod_data).ok();
        fs::rename(&backup, &mod_data).expect("restore real ModData after the test");
        result.unwrap();
    }

    /// Regression test for the `AssetsNotFound` false negative found while
    /// investigating a real `UNITE Heat 3.5.fbmod` install attempt on this
    /// machine (see `docs/FILE_FORMATS.md`'s 2026-09-13 "реальная причина
    /// AssetsNotFound" update). `levels/mainlevel/bakinglights_citytunnel`
    /// physically exists in `Data/Win32/levels/mainlevel/mainlevel.sb` but
    /// not in the smaller `Patch/Win32/levels/mainlevel/mainlevel.sb`
    /// overlay (confirmed via `grep` on this real install) — before the
    /// `HasBaseBundles` merge in `locate_assets`, this asset was wrongly
    /// reported as not existing in the game at all. Read-only (no
    /// `ModData` backup/restore needed, unlike the install test below).
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn real_locate_assets_finds_bundle_that_only_exists_in_data_not_in_patchs_overlay() {
        let game = nfs_heat_path();
        let (layout, _, _) = load_layout(&game).expect("load_layout");
        let name = "levels/mainlevel/bakinglights_citytunnel";
        let wanted: HashSet<AssetKey> = [AssetKey::Ebx(name.into()), AssetKey::Res(name.into())].into_iter().collect();
        let located = locate_assets(&game, &layout, &wanted).expect("locate_assets should find this asset in Data");
        let locations: Vec<&AssetLocation> = located.values().flatten().collect();
        assert!(!locations.is_empty(), "not found at all");
        for location in locations {
            let AssetLocation::Bundle(b) = location else { panic!("expected a bundle location") };
            assert_eq!(b.base, Base::Data, "this bundle only exists in Data, not in the Patch overlay for this superbundle");
        }
    }

    /// `ui/map/logic/cantriggermaptransition` lives in *three* bundles of
    /// `Win32/levels/mainlevel/mainlevel`: `Win32/levels/gamelogic/map`
    /// (in both `Data` and `Patch`, Patch winning) and
    /// `Win32/levels/gamelogic/teleportation` (`Data` only). Every bundle
    /// the game would load it from has to be patched - the effective `map`
    /// (Patch) and `teleportation` (Data, added to the written `.toc`) -
    /// in the same order on every call: the order decides the cas layout,
    /// and an old version of this lookup varied with `HashMap` iteration
    /// (`docs/ROADMAP.md`, 2026-09-19).
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn real_locate_assets_lists_every_effective_bundle_in_a_stable_order() {
        let game = nfs_heat_path();
        let (layout, _, _) = load_layout(&game).expect("load_layout");
        let key = AssetKey::Ebx("ui/map/logic/cantriggermaptransition".into());
        let wanted: HashSet<AssetKey> = [key.clone()].into_iter().collect();
        let describe = |located: &HashMap<AssetKey, Vec<AssetLocation>>| -> Vec<(Base, String)> {
            located[&key]
                .iter()
                .map(|l| match l {
                    AssetLocation::Bundle(b) => (b.base, b.bundle_name.clone()),
                    AssetLocation::TocChunk(_) => panic!("an ebx can't be a toc chunk"),
                })
                .collect()
        };
        let first = describe(&locate_assets(&game, &layout, &wanted).expect("locate_assets"));
        assert_eq!(
            first,
            [
                (Base::Patch, "Win32/levels/gamelogic/map".to_string()),
                (Base::Data, "Win32/levels/gamelogic/teleportation".to_string()),
            ]
        );
        for _ in 0..4 {
            assert_eq!(describe(&locate_assets(&game, &layout, &wanted).expect("locate_assets")), first);
        }
    }

    /// End-to-end check of the `write_base` capability - patching an asset
    /// whose bundle exists only in `Data`, which needs that bundle
    /// *introduced* into the patch layer's `.toc` table (see
    /// [`superbundle::rebuild_toc`]). Uses the user's real 3-mod UNITE
    /// profile, which targets 15 such assets across two superbundles; all
    /// of them used to land in [`InstallReport::content_unresolved`].
    ///
    /// There is no Frosty output to diff against here - real Frosty leaves
    /// these assets vanilla (documented in `docs/ROADMAP.md`'s 2026-09-13
    /// update), so this is a capability it doesn't have. What's asserted
    /// instead is that the layer we produce is internally coherent the way
    /// the game reads it: every rebuilt `.toc` resolves all of its bundle
    /// names through its own hash map, each added bundle is reachable by
    /// name and parses out of the written `.sb`, and inside it *only* the
    /// assets the mod targets moved - every untouched neighbour still
    /// resolves exactly as it does in the vanilla `Data` file.
    ///
    /// Backs up and restores `ModData` around the run.
    #[test]
    #[ignore = "requires a real NFS Heat install and the user's UNITE mod files; run manually with `cargo test -- --ignored`. Overwrites and restores this machine's real ModData directory."]
    fn real_install_adds_data_only_bundles_into_the_patch_layers_toc() {
        const MOD_DIR: &str =
            "/home/daelon4ik/Загрузки/UNITE Heat 3.5 Online Pack";
        // (superbundle, Data-only bundle, one asset the mod patches in it).
        const ADDED: &[(&str, &str, &str)] = &[
            (
                "Win32/levels/mainlevel/mainlevel",
                "Win32/levels/mainlevel/playergarage_lms",
                "levels/mainlevel/playergarage_lms",
            ),
            (
                // The asset's name and its bundle's name differ here - the
                // case a previous session's "look for it among bundle
                // names" check got wrong.
                "Win32/levels/mainlevel/mainlevel",
                "Win32/levels/mainlevel/bakinglights_palmerabeach",
                "levels/mainlevel/bakinglights_citytunnel",
            ),
            (
                // 845 assets, so a real test that rebuilding doesn't
                // disturb the neighbours.
                "Win32/vehicles1",
                "Win32/vehicles/player/car_lamborghini_aventadorlp7404s_2018/car_lamborghini_aventadorlp7404sv_2018_bundle",
                "vehicles/player/car_lamborghini_aventadorlp7404s_2018/car_lamborghini_aventadorlp7404sv_2018",
            ),
        ];

        let game = nfs_heat_path();
        with_real_mod_data_restored(|| {
            let mods: Vec<ModSource> = [
                "UNITE Heat 3.5.fbmod",
                "UNITE Basic Stance.fbmod",
                "UNITE Online Compatibility.fbmod",
            ]
            .iter()
            .map(|file| ModSource {
                fbmod_path: PathBuf::from(MOD_DIR).join(file),
                name: (*file).to_string(),
                version: String::new(),
                category: String::new(),
                link: String::new(),
            })
            .collect();

            let report = install_mods(&game, &mods).expect("install_mods");
            let mut unresolved = report.content_unresolved.clone();
            unresolved.sort();
            assert_eq!(
                unresolved,
                vec![
                    // Its content block can't be matched inside the .fbmod
                    // at all - a format question, not an install one.
                    "localization/textdbs/en_us".to_string(),
                    // Genuinely absent from the game: no bundle anywhere
                    // holds it, so there's nothing to add it to.
                    "ui/textures/brands/vehicle_brand_bmwnew".to_string(),
                ],
                "only these two should be left unresolved once Data-only bundles can be added"
            );

            let patch_dir = game.join("ModData/Default/patch");
            let read_written = |superbundle: &str, ext: &str| -> Vec<u8> {
                fs::read(patch_dir.join(moddata_relative(&format!("{superbundle}.{ext}")))).unwrap()
            };

            // Every rebuilt .toc must still be navigable the way the game
            // navigates it.
            for superbundle in &report.superbundles_patched {
                let toc = read_written(superbundle, "toc");
                let bundles = superbundle::parse_toc(&toc).expect("parse written toc");
                let hash_map = superbundle::parse_bundle_hash_map(&toc).expect("parse written hash map");
                for (i, entry) in bundles.iter().enumerate() {
                    assert_eq!(
                        superbundle::lookup_bundle_index(&hash_map, &entry.name),
                        Some(i),
                        "{superbundle}: written hash map must resolve '{}'",
                        entry.name
                    );
                }
            }

            // Chunks (2026-12-12): every written .toc's chunk table still
            // resolves by id, and the mod's chunks - in `chunksN.toc`
            // tables, including ones only Data listed, and in bundles -
            // point at our cas.
            let targeted: HashSet<AssetKey> = mods
                .iter()
                .flat_map(|m| fbmod::parse_patch_payload(&m.fbmod_path).unwrap())
                .map(|a| asset_key(&a))
                .collect();
            let mod_chunks: HashSet<ChunkGuid> = mods
                .iter()
                .flat_map(|m| fbmod::parse_patch_payload(&m.fbmod_path).unwrap())
                .filter_map(|a| match a.kind {
                    AssetKind::Chunk { guid, .. } => Some(guid),
                    _ => None,
                })
                .collect();
            let mut toc_chunks_repointed = 0;
            for superbundle in &report.superbundles_patched {
                let toc = read_written(superbundle, "toc");
                let chunks = superbundle::parse_toc_chunks(&toc).expect("parse written chunk table");
                let (hash_map, ids) = superbundle::parse_toc_chunk_index(&toc).unwrap();
                for c in &chunks {
                    assert_eq!(ids[superbundle::lookup_chunk_slot(&hash_map, c.guid).unwrap()], c.guid, "{superbundle}");
                    if mod_chunks.contains(&c.guid) {
                        assert!(c.is_patch, "{superbundle}: mod chunk {} must point at the layer", c.guid);
                        toc_chunks_repointed += 1;
                    }
                }
            }
            assert!(toc_chunks_repointed >= 349, "only {toc_chunks_repointed} toc chunk entries repointed");
            let logo = ChunkGuid::parse_str("4cf81925-2943-072a-eb81-087e340239f5").unwrap();
            let toc = read_written("Win32/globals", "toc");
            let sb = read_written("Win32/globals", "sb");
            let entry = superbundle::parse_toc(&toc)
                .unwrap()
                .into_iter()
                .find(|b| b.name == "Win32/configurations/gameconfigurations/gameconfiguration")
                .unwrap();
            let bundle = BinaryBundle::parse(&sb, entry.offset).unwrap();
            let k = bundle.chunks.iter().position(|c| c.guid == logo).expect("save icon chunk in gameconfiguration");
            let locations = bundle.asset_locations(&sb).unwrap();
            assert!(locations[bundle.ebx.len() + bundle.res.len() + k].ident.is_patch);
            // ...while the same-named texture ebx keeps its vanilla location.
            let ebx = bundle.ebx.iter().position(|e| e.name == "ui/textures/common/nfs_save_icon_logo").unwrap();
            let vanilla_toc = read_file(&superbundle_toc_path(&game, Base::Patch, "Win32/globals")).unwrap();
            let vanilla_sb = read_file(&superbundle_sb_path(&game, Base::Patch, "Win32/globals")).unwrap();
            let vanilla_entry = superbundle::parse_toc(&vanilla_toc)
                .unwrap()
                .into_iter()
                .find(|b| b.name == entry.name)
                .unwrap();
            let vanilla = BinaryBundle::parse(&vanilla_sb, vanilla_entry.offset).unwrap();
            assert_eq!(locations[ebx], vanilla.asset_locations(&vanilla_sb).unwrap()[ebx], "ebx must not be repointed");

            for (superbundle_name, bundle_name, asset) in ADDED {
                let toc = read_written(superbundle_name, "toc");
                let sb = read_written(superbundle_name, "sb");
                let bundles = superbundle::parse_toc(&toc).unwrap();
                let (index, entry) = bundles
                    .iter()
                    .enumerate()
                    .find(|(_, b)| &b.name == bundle_name)
                    .unwrap_or_else(|| panic!("'{bundle_name}' should have been added to {superbundle_name}'s table"));
                let hash_map = superbundle::parse_bundle_hash_map(&toc).unwrap();
                assert_eq!(
                    superbundle::lookup_bundle_index(&hash_map, bundle_name),
                    Some(index),
                    "an added bundle the game can't find by name is useless"
                );

                let ours = BinaryBundle::parse(&sb, entry.offset).expect("added bundle should parse at its written offset");
                let our_names: Vec<&str> = ours.ebx_and_res_names().collect();
                let our_locations = ours.asset_locations(&sb).unwrap();

                let vanilla_toc = read_file(&superbundle_toc_path(&game, Base::Data, superbundle_name)).unwrap();
                let vanilla_sb = read_file(&superbundle_sb_path(&game, Base::Data, superbundle_name)).unwrap();
                let vanilla_entry = superbundle::parse_toc(&vanilla_toc)
                    .unwrap()
                    .into_iter()
                    .find(|b| &b.name == bundle_name)
                    .expect("the bundle this case is about only exists in Data");
                let vanilla = BinaryBundle::parse(&vanilla_sb, vanilla_entry.offset).unwrap();
                let vanilla_names: Vec<&str> = vanilla.ebx_and_res_names().collect();
                let vanilla_locations = vanilla.asset_locations(&vanilla_sb).unwrap();

                assert_eq!(our_names, vanilla_names, "{bundle_name}: adding a bundle must not change what's in it");
                let asset_index = our_names.iter().position(|n| n == asset).unwrap();
                assert_ne!(
                    our_locations[asset_index], vanilla_locations[asset_index],
                    "{bundle_name}: '{asset}' should now point at the mod's content"
                );
                assert!(
                    our_locations[asset_index].ident.is_patch,
                    "a patched asset resolves against the ModData layer, so its identifier must say isPatch"
                );
                for (i, key) in ours.keys().enumerate() {
                    if our_locations[i] == vanilla_locations[i] {
                        continue;
                    }
                    assert!(targeted.contains(&key), "{bundle_name}: {key} moved but isn't an asset any mod targets");
                }
            }
        });
    }


    /// SHA-1 of the `cas` file our install engine produces for
    /// `NitroPower_2x.fbmod` against this machine's NFS Heat - see
    /// [`real_install_reproduces_frostys_own_nitro_power_2x_cas_byte_for_byte`]
    /// for why this constant exists rather than a live comparison.
    const NITRO_POWER_2X_CAS_SHA1: &str = "1763dfb966675d4049d533a3783fe271fe8b76d2";
    const NITRO_POWER_2X_CAS_LEN: usize = 28510;

    /// End-to-end validation against the real, installed NFS Heat on this
    /// machine (not available in CI / other checkouts — hence `#[ignore]`).
    ///
    /// Originally this diffed our engine's output byte-for-byte against a
    /// real, currently-active *Frosty* install of the same mod that lived
    /// in this machine's `ModData/Default/patch/win32/configurations/
    /// superbundleinstallpackage/cas_19.cas` (28510 bytes) - much stronger
    /// than re-deriving expectations from the docs, since it proved our
    /// engine reproduces exactly what the actually-running game loads.
    /// **That reference no longer exists**: on 2026-09-19 the user applied
    /// their own profile through our GUI, which (by design) replaces the
    /// whole `ModData` layer, overwriting Frosty's output. It cannot be
    /// regenerated without re-running the real Frosty Mod Manager.
    ///
    /// What is preserved instead is the *result* of that comparison:
    /// [`NITRO_POWER_2X_CAS_SHA1`] is the digest of our own output, and it
    /// was checked in the same session that discovered the loss to be
    /// byte-identical to the output of the engine as it stood when the
    /// Frosty diff last passed (verified across several runs, before and
    /// after that session's `locate_assets` scan-order fix). So this test
    /// still catches any engine change that alters the produced bytes - it
    /// just no longer re-proves the Frosty equivalence from scratch. If a
    /// real Frosty install of `NitroPower_2x` is ever put back on this
    /// machine, restore the direct byte-for-byte comparison: it is the
    /// stronger check.
    ///
    /// Backs up and restores `ModData` around the test so it doesn't
    /// clobber the machine's real, active mod install.
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`. Overwrites and restores this machine's real ModData directory."]
    fn real_install_reproduces_frostys_own_nitro_power_2x_cas_byte_for_byte() {
        let game = nfs_heat_path();
        with_real_mod_data_restored(|| {
            let mods = [ModSource {
                fbmod_path: PathBuf::from(
                    "/home/daelon4ik/Загрузки/NitroPowerMultipliers 728 1 2026-07-06T07-56Z psXnKKdNU/mods/NitroPower_2x.fbmod",
                ),
                name: "Nitro Power 2x".to_string(),
                version: "1.0.0".to_string(),
                category: "Gameplay".to_string(),
                link: String::new(),
            }];
            let report = install_mods(&game, &mods).expect("install_mods");
            assert_eq!(report.assets_patched, 31);
            assert_eq!(report.superbundles_patched, vec!["Win32/vehicles1".to_string()]);
            assert_eq!(report.cas_files_written.len(), 1);

            let our_cas = fs::read(&report.cas_files_written[0]).unwrap();
            assert_eq!(
                our_cas.len(),
                NITRO_POWER_2X_CAS_LEN,
                "our freshly built cas file should be exactly as large as Frosty's real one was"
            );
            use sha1::{Digest, Sha1};
            let mut hasher = Sha1::new();
            hasher.update(&our_cas);
            let digest = hasher.finalize();
            assert_eq!(
                format!("{digest:x}"),
                NITRO_POWER_2X_CAS_SHA1,
                "our cas file's bytes changed from the ones verified byte-identical to Frosty's real output"
            );

            // The cas file matching only proves the 31 patched assets'
            // *content* is right. Separately verify the rebuilt .sb
            // doesn't corrupt any *untouched* neighbor sharing the same
            // identifier chain (globalvehiclesharedbundle has ~9900
            // assets in one flag=0 chain, only these 31 touched) - the
            // exact real bug rebuild_patched's "flatten the whole chain"
            // approach exists to prevent (see its doc comment). Compares
            // against the vanilla file our own engine read from, so this
            // is unaffected by ModData/Patch version drift.
            let our_sb = fs::read(game.join("ModData/Default/patch/win32/vehicles1.sb")).unwrap();
            let our_toc = fs::read(game.join("ModData/Default/patch/win32/vehicles1.toc")).unwrap();
            let vanilla_sb = fs::read(game.join("Patch/Win32/vehicles1.sb")).unwrap();
            let vanilla_toc = fs::read(game.join("Patch/Win32/vehicles1.toc")).unwrap();

            let find_shared_bundle = |toc: &[u8], sb: &[u8]| -> BinaryBundle {
                let bundles = superbundle::parse_toc(toc).unwrap();
                let entry = bundles
                    .iter()
                    .find(|b| b.name == "Win32/vehicles/globalvehiclesharedbundle")
                    .unwrap();
                BinaryBundle::parse(sb, entry.offset).unwrap()
            };
            let our_bundle = find_shared_bundle(&our_toc, &our_sb);
            let vanilla_bundle = find_shared_bundle(&vanilla_toc, &vanilla_sb);

            let our_names: Vec<&str> = our_bundle.ebx_and_res_names().collect();
            let vanilla_names: Vec<&str> = vanilla_bundle.ebx_and_res_names().collect();
            assert_eq!(our_names, vanilla_names, "patching must not add/remove/reorder any asset");

            let our_locs = our_bundle.asset_locations(&our_sb).unwrap();
            let vanilla_locs = vanilla_bundle.asset_locations(&vanilla_sb).unwrap();
            // Indices between/around the touched ones (0 is the chain's
            // original identifier-establishing asset; 32/108 are touched).
            for i in [1usize, 31, 33, 50, 100, 107, 109] {
                assert_eq!(
                    our_locs[i], vanilla_locs[i],
                    "untouched asset '{}' (idx {i}) must resolve identically to the vanilla file",
                    our_names[i]
                );
            }
        });
    }
}
