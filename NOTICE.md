# Attribution and license

This is a modified, unofficial project, not the original Electronic Arts game.
EA has not endorsed and does not support this project.

Copyright 2025 Electronic Arts Inc.
Original source also bears copyright (c) 2001-2003 Electronic Arts Inc.
RandomValue.cpp identifies Michael S. Booth as its original author, January 1998.
The community snapshot includes modifications by TheSuperHackers contributors;
see the pinned upstream repository history for contributor attribution.

`reference/ea-RandomValue.cpp` and `reference/community-RandomValue.cpp` are
verbatim source snapshots, as are `reference/ea-BIGFileSystem.cpp`,
`reference/community-BIGFileSystem.cpp`, and the `ea-` and `community-`
`ArchiveFileSystem.cpp` and `ArchiveFile.cpp` files and the `refdecode.cpp`
and `refencode.cpp` files, and the `INI.cpp`, `XferCRC.cpp`,
`GameEngine.cpp` and `NameKeyGenerator.cpp` files, and the block parser
sources listed in `reference/game_data.json`, `reference/chunk.json`,
`reference/map.json` and `reference/logic.json`, all in `reference/`. RefPack code is also
(c) Electronic Arts Canada Inc. 1995-2002. `crates/engine-core/src/random.rs` is
a modified Rust translation of the original generator and integer mapping, and
`crates/formats/src/big.rs` is a modified Rust implementation of the BIG
archive index reader. `crates/formats/src/vfs.rs` is a modified Rust
implementation of the original archive and loose-file resolution, and
`crates/formats/src/compression.rs` is a modified Rust implementation of the
compressed-file wrapper and RefPack decoder, and `crates/formats/src/ini.rs`
is a modified Rust implementation of the INI line reader, INI CRC and INI
parser core. `crates/engine-core/src/name_key.rs` is a modified Rust
implementation of the name key generator, and `crates/game-data/src/` holds
modified Rust implementations of the original block parsers.
`crates/formats/src/chunk.rs` is a modified Rust implementation of the chunk
file reader, `crates/engine-core/src/dict.rs` of the original `Dict`,
`crates/engine-core/src/fast_math.rs` of the original float helpers, and
`crates/map/src/` holds modified Rust implementations of the original map
chunk parsers, and `crates/map/src/script_templates.rs` is generated from the
original script templates by `tools/generate_script_templates.py`.
`crates/logic/src/` holds modified Rust implementations of the original
players, player list and teams. The Python oracle harnesses
extract original functions for development-time tests.
The project preserves upstream's GPL version 3 or later notices and the
additional terms in [LICENSE.md](LICENSE.md). Cargo uses `license-file` to
retain those additional terms rather than representing the license as bare GPL.

The license includes restrictions concerning trademarks and identification of
modified versions. No trademark rights or affiliation are claimed. Do not use
EA trademarks as the distribution's product name. No game art, audio, videos,
maps, or other installation assets are supplied by this project.

Upstreams:

- https://github.com/electronicarts/CnC_Generals_Zero_Hour
- https://github.com/TheSuperHackers/GeneralsGameCode

Exact commits and snapshot hashes are recorded in `reference/sources.json`,
`reference/archives.json`, `reference/compression.json`,
`reference/ini.json`, `reference/name_key.json`,
`reference/game_data.json`, `reference/chunk.json`, `reference/map.json`
and `reference/logic.json`.
