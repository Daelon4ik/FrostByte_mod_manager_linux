Vendored from:
- https://github.com/McSimp/linoodle (MIT, Copyright (c) 2020 Will Donohoe)
- https://github.com/trailofbits/pe-parse (MIT, Copyright (c) 2013 Andrew Ruef),
  as the `pe-parse` git submodule of linoodle — pinned commit
  `76e3d41c4ca8e0490184460eb848db9cde534249`, trimmed to only
  `pe-parser-library/{src,include}` (the parser itself; examples, the
  Python bindings, and the CLI tools aren't needed here).

Both projects are third-party, MIT-licensed C++ — not part of Frosty/
FrostyToolsuite. Per docs/ARCHITECTURE.md's policy of not reusing Frosty's
own code/binaries, this is unrelated: it's a generic Windows-DLL loader
used to call the *game's own* `oo2core_*_win64.dll` (Oodle Data
Compression) directly from Linux via `dlopen`/FFI, without Wine.

Local changes from upstream (see `crates/oodle/build.rs` for how these are
compiled — no CMake at build time):
- `linoodle.cpp`: upstream auto-loads a hardcoded `oo2core_8_win64.dll` via
  a global C++ static constructor at process-startup. Since this is
  statically linked into our own binary (not `dlopen`'d as a standalone
  `.so`), that constructor runs before Rust's own `main` even starts,
  which makes the DLL path effectively fixed for the process's whole
  lifetime — a problem, since different Frostbite games ship different
  Oodle DLL versions (NFS Heat ships `oo2core_6_win64.dll`, not `_8_`).
  Replaced the global static with an explicit `LinoodleInit(const char*
  dllPath)` export that the Rust side calls once before using
  `OodleLZ_Decompress`/`OodleLZ_Compress`, so the DLL to load is a runtime
  choice. Not thread-safe against concurrent `LinoodleInit` calls — fine
  for this project's single-game-at-a-time usage, see `crates/oodle`.
- `windows_library.cpp`: added a missing `#include <utility>` for
  `std::exchange` (needed on newer GCC's stricter header transitivity).
