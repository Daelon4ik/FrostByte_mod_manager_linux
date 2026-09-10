//! Compiles the vendored `linoodle` + `pe-parse` sources (see
//! `third_party/linoodle/VENDORED.md`) directly via the `cc` crate, rather
//! than shelling out to CMake — keeps the whole workspace buildable with
//! just `cargo build`.

use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let vendor = manifest_dir.join("../../third_party/linoodle");
    let pe_parse_include = vendor.join("pe-parse/pe-parser-library/include");
    let pe_parse_src = vendor.join("pe-parse/pe-parser-library/src");

    // pe-parse picks one of unicode_codecvt.cpp (POSIX) / unicode_winapi.cpp
    // (needs <Windows.h>) per host platform; this project is Linux-only
    // (see docs/ROADMAP.md "явно за скоупом"), so only the former applies.
    let sources = [
        vendor.join("linoodle.cpp"),
        vendor.join("windows_api.cpp"),
        vendor.join("windows_library.cpp"),
        pe_parse_src.join("buffer.cpp"),
        pe_parse_src.join("parse.cpp"),
        pe_parse_src.join("unicode_codecvt.cpp"),
    ];

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++17")
        .include(&vendor)
        .include(&pe_parse_include)
        .warnings(false); // third-party code, not ours to keep clean

    for src in &sources {
        build.file(src);
        println!("cargo:rerun-if-changed={}", src.display());
    }
    for header_dir in [&vendor, &pe_parse_include] {
        println!("cargo:rerun-if-changed={}", header_dir.display());
    }

    build.compile("linoodle");

    println!("cargo:rustc-link-lib=pthread");
}
