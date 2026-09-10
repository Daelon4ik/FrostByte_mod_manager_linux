//! Safe wrapper around the vendored `linoodle` (see
//! `third_party/linoodle/VENDORED.md`), which calls a Frostbite game's own
//! `oo2core_*_win64.dll` (Oodle Data Compression) directly from Linux via a
//! minimal PE loader — no Wine involved. Confirmed working against the
//! real, installed NFS Heat on 2026-09-10 (see `docs/FILE_FORMATS.md`):
//! `OodleLZ_Decompress` round-trips real compressed blocks byte-exact, and
//! `OodleLZ_Compress` with `Compressor::Kraken` round-trips through our own
//! `decompress` correctly.
//!
//! Not thread-safe: [`Oodle::init`] replaces a single global DLL binding on
//! the C++ side (see the vendoring notes for why), so only one game's DLL
//! can be loaded at a time. Fine for this project's single-game-at-a-time
//! install-engine; do not call concurrently from multiple threads.

use std::ffi::CString;
use std::os::raw::{c_char, c_void};
use std::path::Path;

#[derive(Debug, thiserror::Error)]
pub enum OodleError {
    #[error("failed to load Oodle DLL at {0} (missing file, wrong architecture, or unsupported PE features)")]
    InitFailed(String),
    #[error("OodleLZ_Decompress returned {actual} bytes, expected {expected}")]
    DecompressSizeMismatch { expected: usize, actual: usize },
    #[error("OodleLZ_Compress failed (returned 0)")]
    CompressFailed,
}

/// Oodle's own `OodleLZ_Compressor` codec IDs (distinct from Frostbite's own
/// on-disk `CompressionType` byte, e.g. `0x11` for Kraken - see
/// `docs/FILE_FORMATS.md`). Confirmed by round-tripping compress+decompress
/// through the real DLL; `Kraken` additionally confirmed to match
/// Frostbite's `CompressionType::OodleKraken` semantically via the NFS Heat
/// profile (`EbxCompression: 17` = `0x11` = Kraken).
#[repr(i64)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compressor {
    Kraken = 8,
    Mermaid = 9,
    Selkie = 11,
    Leviathan = 13,
}

unsafe extern "C" {
    fn LinoodleInit(dll_path: *const c_char) -> i32;
    fn OodleLZ_Decompress(
        src_buf: *const u8,
        src_len: usize,
        dst_buf: *mut u8,
        dst_len: usize,
        fuzz: i64,
        crc: i64,
        verbose: i64,
        dst_base: *mut u8,
        e: usize,
        cb: *const c_void,
        cb_ctx: *const c_void,
        scratch: *mut c_void,
        scratch_size: usize,
        thread_phase: i64,
    ) -> usize;
    fn OodleLZ_Compress(
        codec: i64,
        src_buf: *const u8,
        src_len: usize,
        dst_buf: *mut u8,
        level: i64,
        opts: *const c_void,
        offs: usize,
        unused: usize,
        scratch: *mut c_void,
        scratch_size: usize,
    ) -> usize;
}

/// A loaded Oodle DLL binding. See module docs for the single-instance
/// caveat.
#[derive(Debug)]
pub struct Oodle {
    _private: (),
}

impl Oodle {
    /// Loads `dll_path` (a game's own `oo2core_*_win64.dll`) via the
    /// vendored PE loader. Replaces any previously loaded DLL.
    pub fn init(dll_path: impl AsRef<Path>) -> Result<Self, OodleError> {
        let path_str = dll_path.as_ref().to_string_lossy().into_owned();
        let c_path = CString::new(path_str.clone()).map_err(|_| OodleError::InitFailed(path_str.clone()))?;
        let ok = unsafe { LinoodleInit(c_path.as_ptr()) };
        if ok == 0 {
            return Err(OodleError::InitFailed(path_str));
        }
        Ok(Oodle { _private: () })
    }

    /// Decompresses `compressed` (the bytes following an 8-byte Frostbite
    /// block header, see `docs/FILE_FORMATS.md`) into exactly
    /// `decompressed_size` bytes.
    pub fn decompress(&self, compressed: &[u8], decompressed_size: usize) -> Result<Vec<u8>, OodleError> {
        let mut dst = vec![0u8; decompressed_size];
        let result = unsafe {
            OodleLZ_Decompress(
                compressed.as_ptr(),
                compressed.len(),
                dst.as_mut_ptr(),
                dst.len(),
                0,
                0,
                0,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
                0,
            )
        };
        if result != decompressed_size {
            return Err(OodleError::DecompressSizeMismatch {
                expected: decompressed_size,
                actual: result,
            });
        }
        Ok(dst)
    }

    /// Compresses `data` with the given compressor/level. `level` is an
    /// encoder-only speed/ratio tradeoff — any valid level decodes
    /// correctly via [`Oodle::decompress`], so callers don't need to match
    /// whatever level the original tool (e.g. Frosty) used.
    pub fn compress(&self, compressor: Compressor, data: &[u8], level: i64) -> Result<Vec<u8>, OodleError> {
        // Generous margins, not Oodle's exact worst-case-growth formula:
        // these buffers are scratch/output space, not on-disk format, so
        // oversizing them is harmless.
        let dst_cap = data.len() + 65536;
        let mut dst = vec![0u8; dst_cap];
        let scratch_size = data.len() * 8 + 65536;
        let mut scratch = vec![0u8; scratch_size];
        let result = unsafe {
            OodleLZ_Compress(
                compressor as i64,
                data.as_ptr(),
                data.len(),
                dst.as_mut_ptr(),
                level,
                std::ptr::null(),
                0,
                0,
                scratch.as_mut_ptr() as *mut c_void,
                scratch.len(),
            )
        };
        if result == 0 || result > dst_cap {
            return Err(OodleError::CompressFailed);
        }
        dst.truncate(result);
        Ok(dst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nfs_heat_dll_path() -> Option<String> {
        let path = std::env::var("NFS_HEAT_PATH")
            .unwrap_or_else(|_| "/home/daelon4ik/steam_game/steamapps/common/Need for Speed Heat".to_string());
        let dll = format!("{path}/oo2core_6_win64.dll");
        std::path::Path::new(&dll).exists().then_some(dll)
    }

    /// Requires the real NFS Heat install (not available in CI / other
    /// checkouts) - run manually with `cargo test -- --ignored`. Confirms
    /// round-trip compress->decompress produces the original bytes, using
    /// `Compressor::Kraken` against the game's own real DLL.
    #[test]
    #[ignore = "requires a real NFS Heat install; run manually with `cargo test -- --ignored`"]
    fn kraken_round_trips_through_real_oodle_dll() {
        let Some(dll) = nfs_heat_dll_path() else {
            panic!("NFS Heat oo2core_6_win64.dll not found - set NFS_HEAT_PATH");
        };
        let oodle = Oodle::init(&dll).expect("load real oo2core DLL");

        // Long + repetitive enough that Kraken's per-block overhead can't
        // dominate, so a real compression win is a meaningful signal (not
        // just a round-trip check).
        let original: Vec<u8> = "the quick brown fox jumps over the lazy dog. "
            .repeat(200)
            .into_bytes();
        let compressed = oodle
            .compress(Compressor::Kraken, &original, 4)
            .expect("compress");
        assert!(!compressed.is_empty());
        assert!(compressed.len() < original.len(), "should actually compress repetitive input");

        let decompressed = oodle
            .decompress(&compressed, original.len())
            .expect("decompress");
        assert_eq!(decompressed, original);
    }

    #[test]
    fn init_fails_gracefully_on_missing_dll() {
        let err = Oodle::init("/nonexistent/oo2core_6_win64.dll").unwrap_err();
        assert!(matches!(err, OodleError::InitFailed(_)));
    }
}
