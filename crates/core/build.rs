//! Builds `cryptbase/cryptbase.c` into the `CryptBase.dll` that
//! `src/proton.rs` embeds and installs into the game folder. Needs the
//! mingw-w64 cross compiler at build time only (Arch: `mingw-w64-gcc`,
//! Debian/Ubuntu: `gcc-mingw-w64-x86-64`); override it with `MODMGR_MINGW_CC`.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let src = PathBuf::from("cryptbase/cryptbase.c");
    let def = PathBuf::from("cryptbase/cryptbase.def");
    println!("cargo:rerun-if-changed={}", src.display());
    println!("cargo:rerun-if-changed={}", def.display());
    println!("cargo:rerun-if-env-changed=MODMGR_MINGW_CC");

    let cc = env::var("MODMGR_MINGW_CC").unwrap_or_else(|_| "x86_64-w64-mingw32-gcc".into());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap()).join("CryptBase.dll");
    let status = Command::new(&cc)
        .args(["-shared", "-O2", "-s", "-nostdlib", "-Wall", "-Wextra", "-Werror"])
        .arg("-o")
        .arg(&out)
        .arg(&src)
        .arg(&def)
        .args(["-lkernel32", "-Wl,--entry,DllMain", "-Wl,--enable-stdcall-fixup"])
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => panic!("{cc} failed to build CryptBase.dll ({s})"),
        Err(e) => panic!(
            "can't run {cc} ({e}): building modmgr-core needs the mingw-w64 cross compiler \
             (Arch: mingw-w64-gcc, Debian/Ubuntu: gcc-mingw-w64-x86-64), or set MODMGR_MINGW_CC"
        ),
    }
}
