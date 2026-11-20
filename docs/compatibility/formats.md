# Files, archives and the random generator

How the port reads the game's files (BIG archives, INI text, compressed and
chunk files, map terrain) and how the logic random generator works. These are
the foundations every other topic relies on.

Part of the [compatibility notes](../COMPATIBILITY.md). Notes keep their
numbers; cite them as "note NNN".

## Findings from both RandomValue.cpp implementations

1. The generator uses six 32-bit words and wrapping addition. Its `ADC` macro
   reuses `ax` for both input and output. In later additions, the carry test reads
   the already assigned `ax`; replacing it with an ideal mathematical
   add-with-carry changes behavior. The Rust port preserves macro semantics.
2. Original integer calls with equal bounds consume randomness. Community
   `GetGameLogicRandomValue` preserves this under `RETAIL_COMPATIBLE_CRC`, while
   its non-retail path and client/audio methods skip consumption. This port uses
   original mapping for all streams.
3. A wrapped integer range width of zero returns the upper bound without
   advancing state. This includes the full signed 32-bit range. The Rust code
   makes wrapping explicit. The host C++ harness uses `-fwrapv` for the original
   signed arithmetic; that is an intentional model of Win32 behavior.
4. Logic, client, and audio must use independent states. Never borrow simulation
   randomness for visual effects or sound variation.
5. Float mapping is ported provisionally. `GetGameLogicRandomValueReal`
   returns `hi` without consuming state when `hi - lo <= 0` (a NaN width
   consumes and gives NaN); otherwise `(raw * theMultFactor) * delta + lo`.
   `theMultFactor` is `1 / (2^32 - 1)` in EA's tree and `1 / (float)UINT_MAX`
   in the community's; both round to exactly 2^-32 as floats. The game
   calls `setFPMode` (`GameLogic.cpp`, from the INI loader and the load
   screens) to run the x87 FPU at 24-bit precision, round to nearest. In
   that mode every multiply and add rounds its exact result once to 24
   bits, as IEEE single precision does, so the port uses plain `f32`
   arithmetic. The fixture generator compiles both trees' functions with
   SSE and with x87 code under that control word, and all four agree on
   2,080 transitions; under x87's default 64-bit precision 395 of them
   differ, so the mode matters. Still unconfirmed: the retail compiler's
   instruction selection, the FPU mode at every call site in a real game,
   and widths small enough for subnormal results, where x87's wider
   exponent range could differ. Test raw float bit patterns against the
   target executable before promising replay determinism.
6. `Random::seed_crc` (`GetGameLogicRandomSeedCRC`) hashes the six current
   generator state words as 24 little-endian bytes with the byte-wise
   `CRC::computeCRC` loop, starting from zero and returning the unswapped
   value. It only reads the state, so it consumes no randomness; it is not
   the `XferCrc` digest.

## Findings from both ArchiveFileSystem.cpp implementations

Sources: `ArchiveFileSystem.cpp`, `ArchiveFile.cpp` and `Win32BIGFileSystem.cpp`
from both pinned trees (see `reference/archives.json`), plus EA's
`Win32LocalFileSystem.cpp` and `FileSystem.cpp`. The Rust port follows EA.

1. Read order: a loose file relative to the game directory always wins; the
   archive tree is consulted only when no loose file opens.
2. Archives load from the Zero Hour directory, then from the base Generals
   `InstallPath`. Each pass collects `*.big` recursively, entering only
   subdirectories with no '.' (Windows `*.` search), into one set ordered by
   `_stricmp` of the full name. `_stricmp` lowercases, so `_` sorts before
   letters. The first archive to provide a name keeps it; `-mod`/`-modDir`
   archives load afterward with overwrite.
3. Inside one archive, a later directory record replaces an earlier one with
   the same lowercased name. Names ending in a separator have an empty
   filename that never matches the `*` listing and so never becomes reachable.
4. Path walk ("dot rule"): a token is a directory while it contains no '.' or
   while a '.' remains later in the path. So `Data\v1.0\readme` is recorded in
   the merged tree as file `v1.0` of `data`, which its archive then cannot open,
   and names with no '.' at all are unreachable. Tokenizer details matter: an
   exhausted path leaves the previous token in place.
5. The community tree replaced the dot rule with "the last token is the
   filename" and keeps every shadowed archive instance. Both change which names
   resolve; neither is adopted.
6. Deliberate differences: lowercasing is ASCII-only (the original passes
   high bytes to `tolower`); a BIG name without separators is taken whole
   (the original reads one byte before its buffer); names longer than
   `_MAX_PATH` are bounded by the reader instead of overflowing a stack
   buffer; loose lookups refuse absolute paths, drive letters and `..`.
   Off Windows, loose names matching only by case pick an exact match, then
   the bytewise-smallest name. Windows 8.3 short-name matching of `*.big` is
   not modelled. The registry is not read; callers pass both directories.
7. Before mounting archives, `GameEngine::init` deletes `Data\INI\INIZH.big`
   from the Zero Hour directory: English, Chinese and Korean SKUs shipped a
   stale duplicate there, and patch 1.01 removes it at startup. The port skips
   that one path instead of deleting it, as the community tree now does for
   installs where the folder is read-only.
8. Data mods for 1.04 (ShockWave 1.2, for one) do not use `-mod`: their
   launcher copies or renames archives into the Zero Hour directory under
   names that sort first (`!` is 0x21), so finding 2's single sorted pass
   lets them keep their files over the stock archives. ShockWave ships its
   archives as `.gib` and its launcher's file map (`Shockwave_Lnchr.dat`,
   lines `source > target`) renames eleven of them to `.big` and the stock
   `Data\Scripts\*.scb` and `Scripts.ini` loose files to `.bcs`, which
   unhides the mod's own scripts; Classic Cameos adds two more archives
   from `Shw_ClassicCameos.dat`. The port reads the mod in place instead:
   `FileSystem::open_with_mods` merges each mod directory's archives (under
   their renamed names) into the game directory's sorted list, an
   identical name keeping the mod's file as an overwriting install would;
   mod loose files shadow the game directory's, and renamed-away loose
   files are hidden. Nothing is renamed or written. `GameProfile`
   (`stock`, `mod`, `shockwave`, `shockwave+classic`) chooses the set;
   `OXIDE_HOUR_PROFILE` and `OXIDE_HOUR_MOD_DIR` select it for the tools
   and the viewer (`--profile`, `--mod-dir`). With no mod the archive order
   is exactly finding 2's.

## Findings on the INI reader and INI CRC

Sources: `INI.cpp`, `XferCRC.cpp` and `GameEngine.cpp` from both pinned trees;
see `reference/ini.json`.

1. `INI::readLine` ends a line at '\n', at end of file, or after 1,028 bytes
   (the rest continues as the next line). Bytes 1-31, including '\r' and tab,
   become spaces; ';' and NUL end the C string, so comments vanish. With a
   signed `char`, bytes 0x80-0xFF are kept.
2. Every line read is added to `XferCRC` while a CRC-tracked file loads,
   whichever parser reads it, and empty lines add nothing. `addCRC` doubles
   the value and adds the old high bit. Whole words add big-endian; 1-3
   trailing bytes add little-endian (swapped twice). `getCRC` byte-swaps.
   `XferCrc` exposes the C++ snapshot primitives as one transfer each:
   `Byte`/`Bool` one byte, `UnsignedShort` two,
   `Int`/`UnsignedInt`/`Real` four, and `Int64` eight.
   `xfer_ascii_string` is the base `Xfer::xferAsciiString`: the string
   bytes alone, with no length header, because only `XferDeepCRC` writes
   an `UnsignedShort` length.
3. `GameEngine::init` passes the CRC to GameData, Water, Weather, Science,
   Multiplayer, Terrain, Roads, Rank, PlayerTemplate, FXList, Weapon,
   ObjectCreationList, Locomotor, SpecialPower, DamageFX, Armor, Object
   (`Default\Object.ini`, then the `Object` directory), Upgrade, AIData and
   Crate, `Default\` file first where one exists. The result is
   `GlobalData::m_iniCRC`, which multiplayer compares between players.
4. `INI::loadDirectory` lists `*.ini` from loose files and every archive,
   merged in `_stricmp` order, and loads files directly in the directory
   before those in subdirectories.
5. `s_xfer` is a single static: a nested `INI::load` would stop CRC tracking
   for the rest of the outer file. No CRC-tracked load nests one in stock data.
6. The community tree hard-codes two retail Zero Hour checkpoints:
   `0xA1E7F8E6` after GameData, Water and Weather, and `0x6209AF6E` after the
   Object directory. On a Steam 1.04 installation the port reproduces both
   (78 files; full INI CRC `0xFEAAE3F3`). Mounting the duplicate
   `Data\INI\INIZH.big` changes the second, which is how finding 7 of the
   file system was found.

## Findings on compressed files

Sources: `CompressionManager.cpp`, `refdecode.cpp` and `DataChunk.cpp` from
both pinned trees; see `reference/compression.json`. The two `REF_decode`
bodies differ only in whitespace, and both chunk-file loaders are identical.

1. Only `CachedFileInputStream` (maps and other chunk files) decompresses
   stock data; INI, textures, models and audio are read as stored. Network
   transfer also decompresses `.tga` files.
2. The wrapper is a four-byte tag (`EAR\0` RefPack, `ZL1\0`-`ZL9\0` zlib,
   `NOX\0`, `EAB\0`, `EAH\0`) and a little-endian size. Data under 8 bytes
   is never compressed.
3. The loader keeps decoded data only when the decoder's result equals the
   wrapper size. For RefPack, that result is the size in the RefPack header,
   not the bytes actually written; the original never checks the stream. On
   mismatch it silently keeps the compressed bytes. The port does the same,
   but also treats any truncated, overrunning or short stream as a mismatch,
   where the original would read or write out of bounds.
4. Survey of a Steam 1.04 installation: 166 `.map` entries use RefPack and one
   base-game map (`maps\Woodcrest Circle\Woodcrest Circle.map`) uses `ZL5`;
   all other entries are stored uncompressed. Every RefPack map decodes to its
   declared size with no trailing bytes and begins with `CkMp`.
5. zlib, NoxLZH, BTree and Huffman are not ported. Loading them reports an
   unsupported error rather than returning compressed bytes.

## Findings on chunk files

Sources: `DataChunk.cpp` and `.h` and `Dict.cpp` and `.h` from both trees
(`reference/chunk.json`); the input side has the same logic in both.

1. A chunk file starts with `CkMp`, a count and each label with its id (a
   length byte, the label, a 32-bit id). Without the tag the table stays
   empty and `parse` returns false, as for legacy files. The table counts
   as open only with a positive count and data after it. Later entries win
   lookups, an unknown id has an empty label, and `m_nextID` is one past
   the largest id.
2. A chunk is a 32-bit id, a 16-bit version, a 32-bit size and its data,
   little-endian. Reading a header counts its 10 bytes against the open
   chunks, but a parent with fewer than 4 bytes left (`CHUNK_HEADER_BYTES`)
   holds no more chunks. Header bytes past the end of the file read as
   zero. A chunk whose header ends exactly at the end of the file is opened
   but neither parsed nor closed.
3. `parse` hands each chunk to the most recently registered parser whose
   label and parent label (empty at the top level) match, then closes it,
   skipping any unread data, clamped to the end of the file. Values are
   read from the file whatever chunk they belong to, so a read may run
   past its chunk; only the counts go negative. A read past the end of the
   file copies what is left, leaving the original's value or buffer partly
   uninitialized; that is an error here.
4. Strings are a 16-bit length and the bytes (or UTF-16 units) and end at
   the first NUL, as `AsciiString` and `UnicodeString` measure them. A name
   key is a label id above a type byte, keyed by its label. A `Dict` is a
   16-bit count of such keys, each keyed before its value is read, with a
   byte (any non-zero is true), int, real or string by type; another type
   is an error, as is a count above `Dict::MAX_LEN` (32,767), where the
   original throws allocating. Pairs are kept sorted by key, and a key set
   again takes the new value and type.
5. Survey of a Steam 1.04 installation: all 170 `.map` entries but the one
   zlib map have a table of contents and top-level chunks ending exactly at
   the end of the file: `HeightMapData` v4, `BlendTileData` v6 to v8,
   `WorldInfo` v1, `SidesList` v3, `ObjectsList` v3, `PolygonTriggers` v3
   or v4, `GlobalLighting` v3 and `WaypointsList` v1. The installation test
   checks this.

## Findings on map terrain

Sources: `WorldHeightMap.cpp` and `.h`, `MapReaderWriterInfo.h` and
`TileData.h` from both trees (`reference/map.json`).

1. The original reads a map twice: the logic pass reads `HeightMapData`
   for its size, `WorldInfo`, `ObjectsList`, `PolygonTriggers` and
   `SidesList`; the client pass (`WorldHeightMap::load` here) reads
   `HeightMapData`, `BlendTileData` and `GlobalLighting`, then replaces
   blend and cliff indexes outside the counts read with 0. Heights without
   blend tiles crash the original there and are an error here.
2. `HeightMapData`: width, height, a border size from version 3,
   boundaries from version 4 (otherwise one, the size less the borders),
   then the heights, which must number width times height. Version 1
   heights are resampled in place; the logic pass then halves the size,
   but the client pass keeps it. The community tree also bounds the map
   size and checks the heights fit the chunk; EA's checks are followed.
3. `BlendTileData`: tile, blend, extra blend (version 6) and cliff info
   (version 5) indexes, then cliff flags: version 7 saved rows of
   `(width + 1) / 8` bytes into rows of `(width + 7) / 8`, version 8 the
   full rows, and earlier versions compute them, marking a cell whose
   corners span more than 9.8 world units (16 height units are 10). Index
   arrays the version lacks are left uninitialized by the original and
   zeroed here. Texture classes keep their terrain names; their tiles,
   loaded from terrain textures in the original, are not. Each blend tile
   ends with `0x7ADA0000`. Counts past the original's fixed arrays (256
   texture classes, 16,192 blend tiles, 32,384 cliff infos) are errors
   here. With `Use3WayTerrainBlends` 0 the extra layer and the forced
   flip bit are cleared as read; the default is 1.
4. `GlobalLighting`: a time of day, then for each of the four times the
   first terrain and object light, the two extra object lights from
   version 2 and the two extra terrain lights from version 3; every light
   is first reset to black pointing down. Data left after them is the
   shadow color.
5. `WorldInfo` is a `Dict`; its `weather` int, when present, sets the
   weather. Looking it up keys `weather` if nothing has yet.
6. All 170 stock maps that decode load: 149 with weather 0 and 21 with
   weather 1, in 91 sizes. The installation test checks this.
7. Objects: `ObjectsList` registers the `Object` handler within itself.
   Each object is a position, angle, flags, name and, from version 2, a
   `Dict`; up to version 2 its height is discarded. An object below -1000
   or above 1593.75 is dropped once read. The angle is normalized to
   (-PI, PI] by single-precision steps of 2 PI (NaN is 0); an infinite or
   huge angle, which the original never finishes, is an error here. Each
   kept object tests `waypointID` (an int), `lightHeightAboveTerrain` (a
   real) and `scorchType` (an int) to mark waypoints, lights and scorch
   marks; these static keys are keyed on first use, so the first kept
   object keys them after its dictionary. The thing template lookup is
   left to the caller. `CHI08` has an empty object list.
8. Polygon triggers: name, layer (version 4), id, water flag (version 2),
   river flag and start (version 3), then points. A trigger with fewer
   than two points is read and dropped, but its id still counts towards
   the next id (the largest plus one). Version 1 maps get an unnamed water
   area around the map, sized by `GlobalData`'s water extent (default 0),
   taking the largest id. The community tree keeps short triggers only in
   retail-compatible Generals builds, not Zero Hour.
9. The stock maps hold 301,786 objects (27,273 waypoints) and 2,480
   triggers; the installation test checks this.
10. The logic pass (`LogicalMap::load`) empties only the sides before
    parsing, so the original keeps a previous map's teams when a map has
    no `SidesList`; a fresh `LogicalMap` has none. A parse failure throws.
    `validateSides` runs within `SidesList` and again after the parse, so
    a map without sides gets the neutral player.
11. `SidesList`: sides past 16 end the side loop, leaving their data to be
    read as the teams. Each side is a `Dict` and build list entries
    (height forced to 0; script, health and flags from version 3); teams
    (version 2) are `Dict`s. `PlayerScriptsList` follows; its lists go to
    the sides by index and extras are dropped. A 17th list fails the
    parse, which throws.
12. Scripts: lists hold scripts and groups (the subroutine flag is read
    only by group version 2 exactly), groups hold scripts, and scripts
    hold or-conditions of conditions, actions and false actions. The
    condition and action templates (109 and 344 types; seven have none and
    key the empty name) are generated by
    `tools/generate_script_templates.py` from both trees, which agree.
    `ScriptEngine::init` keys their names after defining them: every
    condition's, then every action's.
13. A condition (from version 4) or action (from version 2) whose name
    does not match its type's template is rematched by name; with no
    match it becomes `CONDITION_FALSE` or `NO_OP`, and the parameter count
    is then checked against the last template searched. An out-of-range
    type uses template 0. A count unlike the template's makes it
    false or a no-op. The original's fix-ups for old files are kept:
    version 1 area conditions gain a surfaces parameter, side parameters
    are put first, and the camera, reveal, speech, attitude and base
    defense actions gain or change parameters. More than 12 parameters
    overrun the original's array, and a version 1 area condition with
    fewer than two leaves a null parameter; both are errors here.
14. Parameters: `Fundamentalist` object types become `GLA`, the three
    capture building upgrades become `Upgrade_InfantryCaptureBuilding`
    and status names become a status bit. Kind-of names become their
    index; `CRUSHER`, `CRUSHABLE` and `OVERLAPPABLE` become 0, and
    `MISSILE` becomes `SMALL_MISSILE` (by way of the original's shared
    loop counter); an unknown name throws, and an empty name takes the
    index's name (an index past the names is an error here). The
    community tree bounds the `Fundamentalist` rename's buffer.
15. All 170 stock maps complete the logic pass: 1,731 sides with 1,356
    build list entries, 7,805 teams, 23,934 scripts (2,296 groups), 33,918
    conditions and 82,614 actions. No condition or action is invalidated;
    the 7 false conditions and 678 no-ops are as written. The
    installation test checks this.
16. `TerrainLogic::loadMap` (`TerrainLogic::load_map`) takes the extent,
    boundaries (the first active) and height range from the logic pass,
    then makes a waypoint of each waypoint object, putting each first in
    the list. Each is snapped to the terrain visual's heights at that
    moment, which are still the previous map's (or none, giving 0) because
    this map's terrain loads afterwards; `newMap` snaps them again. The
    `WaypointsList` pass then links id pairs as it reads them; a pass that
    throws keeps the links made so far, as the original eats the error.
17. Links use the last waypoint in the list with each id, skip
    self-links and existing links, and link back when the first waypoint
    is bidirectional and not already linked back. A waypoint holds at most
    8 links; further ones are dropped. The stock maps' 27,273 waypoints
    get 18,189 links, 4 waypoints reach the limit, and 3 maps have
    `WaveGuide1`, which turns the water grid on. The installation test
    checks this.
18. Ground height (`getHeightMapHeight`) interpolates the triangle under a
    point on the client pass's heights; within a cell of the edge it
    takes the clamped sample instead. It uses the original's
    `fast_float_floor`, which, by rounding as it subtracts just under 1,
    floors negative whole numbers one lower (-2 gives -3), and
    `fast_float2long_round`, an x87 `fistp` giving `i32::MIN` out of
    range. Both trees agree; the community's non-MSVC builds use portable
    versions that agree for whole numbers in range. Roads, which only
    the client draws, are not ported.
19. Bridges (`Terrain::load_bridges`): W3D's `newMap` loads them before
    the terrain logic's (`W3DBridgeBuffer::loadBridges`). Each map
    object with the first bridge point flag and the next, if it has the
    second, are a bridge's ends (a first point that is last ends the
    search; one followed by another object is skipped), each 0.25 above
    the ground there. A bridge is made, up to 200, only if its template
    (the first point's name) and that template's pristine model load:
    the model's sub-objects (each level of detail's, then the
    aggregates', those whose prototypes exist) whose names begin with
    `<model>.BRIDGE_LEFT`, ignoring case, are matched in turn, a match
    becoming the name later ones must begin with, so the last match
    gives the left piece and its bone's base-pose transform (without a
    match, the name as is, untransformed); the left mesh's vertices,
    transformed, give the lowest and highest y. A model without a
    hierarchy, or whose hierarchy is missing, has the default single-root
    identity tree `Animatable3DObjClass` makes; a left piece that is not a
    mesh has no vertices to measure, so the bridge is not made. The
    corners lie off each end along the left normal of the bridge's
    direction, by those times the template's scale; the normal is
    normalized with the retail `WWMath::Inv_Sqrt`, an x87 guess refined by
    three Newton steps, which at the game's 24-bit precision is
    single-precision arithmetic (the community's other builds use `1 / sqrt`).
    The pieces' other meshes only draw the bridge. All 219 pairs of bridge
    points on the stock maps make a bridge.
