# Compatibility contract

## Baseline

Target stock Zero Hour 1.04 first, using EA's `GeneralsMD` tree as the source
reference. The published source also contains later integration work, so it
cannot alone certify retail equivalence. Establish a local retail executable,
asset hashes, patch version, language, maps, and replay corpus as the eventual
behavioral reference. Do not treat unpinned community main as the specification.
See `reference/sources.json` for the two exact revisions inspected.

Original gameplay quirks remain unless an explicit compatibility decision says
otherwise. Memory safety and input bounds checks may differ for malformed input;
record such differences. Balance changes and gameplay fixes belong in a future,
separately versioned ruleset. There is no community gameplay mode implemented yet.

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
   `IRON_DUNES_PROFILE` and `IRON_DUNES_MOD_DIR` select it for the tools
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

## Findings on INI block parsing

Sources: `INI.cpp` (`theTypeTable`, `initFromINI`, field parsers),
`NameKeyGenerator.cpp`, the block parsers named below and the files they
use, from both pinned trees; see `reference/game_data.json` and
`reference/name_key.json`. Ported so far: every CRC-tracked file from the
first retail checkpoint through `Armor` (`Science`, `Multiplayer` with
`OnlineChatColors`, `Terrain`, `Roads`, `Rank`, `PlayerTemplate`,
`FXList`, `Weapon`, `ObjectCreationList`, `Locomotor`, `SpecialPower`,
`DamageFX` and `Armor`): every block type before the Object directory.
`Object` and `ObjectReskin` are ported with the data of the module types
`Default\Object.ini` uses, every body, every die module, every W3D
draw module, every AI update, `PhysicsBehavior`, every upgrade and every
container.

1. Tokens come from `strtok` on the current line, so the separator ending a
   token is consumed and each call may use different separators (default
   `" \n\r\t="`, plus '%', ':' or a quote-oriented set). Block type and
   field names match case-sensitively; `End` matches in any case and the
   rest of its line is ignored. Blank lines are skipped. An unknown block or
   field is `INI_UNKNOWN_TOKEN`, a missing or unscannable value
   `INI_INVALID_DATA`, and end of file inside a block `INI_MISSING_END_TOKEN`.
   Block types the original knows but the port lacks are reported as not
   ported, never skipped.
2. Numbers use `sscanf`: `%d` and `%u` take a sign and wrap, trailing text
   is ignored, and `%f` takes the longest valid prefix. `scanPercentToReal`
   divides by 100 in single precision (`setFPMode` sets the x87 unit to
   24-bit precision). MSVC's `%f` converts through an 80-bit intermediate
   while Rust rounds correctly, so a value within about 2^-40 of an `f32`
   rounding boundary could differ; no stock value is known to. The
   community tree parses with `std::from_chars` when built as C++17; the
   oracle builds its `sscanf` path, which is the retail one.
   An exponent marker without digits (`2e`) is read as `2` by the port;
   glibc's `sscanf` rejects it, as the C standard requires, and MSVC's
   behavior is unverified. Neither appears in stock data.
   `getNextAsciiString` takes one token, or for a token starting with '"'
   the text up to the next '"', joining the two halves with a space only
   when the second is longer than one character (`"a b"` gives `ab`).
3. `NameKeyGenerator` hands out keys 1, 2, 3, ... in order of first use, so
   key values depend on load order. `nameToLowercaseKey` hashes the
   lowercased name but stores and matches differently from `nameToKey`;
   mixing them is reproduced exactly. The community tree asserts retail
   values of `m_nextID`: 1 before Science loads and 2,265 after the Object
   directory. The port matches the first; the second needs every block in
   between.
4. `Science`: the name is keyed first; a second definition of a name is
   `INI_INVALID_DATA`. The original adds the entry before reading fields
   with an invalid id, so a science cannot list itself as a prerequisite.
   Prerequisite names are keyed (allocating a key) before the existence
   check. `None` in a science list clears it and stops. Root sciences are
   computed after parsing.
5. `Rank`: ranks must be defined in order starting at 1.
   `SciencePurchasePointsGranted` is read with `%u` into a signed field.
6. `Armor`: coefficients are percentages; `Default` sets all 38 damage
   types; redefining an armor starts from 100% for every type. EA's field
   table lacks its terminator and an unknown damage type writes before the
   array (both undefined behavior); the community tree fixes both, and the
   port treats them as errors as the community tree does.
7. `Multiplayer.ini`: `MultiplayerColor` looks for an existing color whose
   tooltip (not block name) equals the block name, so stock blocks always
   add colors; the packed color is `getAsInt` of the parsed components,
   exact for every 0-255 value. Only the last `Default` starting money
   choice counts (more asserts in debug builds). None of these blocks reads
   the load type. `OnlineChatColors` uses Zero Hour's defaults.
8. `Terrain`: a redefinition continues from the existing type (stock
   Terrain.ini redefines some names); a new type copies `DefaultTerrain`.
9. `Road` and `Bridge`: defining the same road, or the same bridge, twice is
   `INI_INVALID_DATA`; a road and a bridge may share a name. Roads and
   bridges share one id counter starting at 1. New roads copy texture and
   widths from `DefaultRoad`; new bridges copy texture, scale, models,
   damage textures, effect height and effect count from `DefaultBridge`.
   The original's loop meant to copy sounds and effects copies the new
   bridge's own empty values, so those are never inherited. `DamagedToSound`
   and `RepairedToSound` both store the `DAMAGED` state only.
10. `PlayerTemplate`: the name is keyed, then looked up with
    `findPlayerTemplate`, whose first call keys 15 names in function-local
    statics (`FactionAmerica`, four American general aliases, then the same
    for China and GLA). On stock data that call is during the first block,
    so those keys follow `FactionCivilian`'s. The lookup resolves a
    general's alias to its faction: such a block continues the faction's
    template and then gives it the alias's key, after which the faction's
    own name no longer finds it. Stock data uses no alias names.
    Production cost, time and veterancy entries key the unit name before
    reading the value. `StartMoney` is an `Int` stored unsigned; EA's
    `deposit` also queues the deposit sound during loading, which the
    community tree does not.
11. `FXList`: the name is keyed and the list created and cleared before its
    effects are read, so a redefinition starts over (stock FXList.ini
    defines two names twice), a list can refer to itself, and a failed
    parse leaves the effects read so far. Each effect is added only after
    its own `End`. `FXListAtBonePos`'s `FX` looks the list up at once:
    `None` (any case) keys nothing; any other name is keyed, and a list not
    yet defined is stored as null even if defined later. Both trees parse
    identically. `ParticleSystem`'s `Ricochet` has no constructor default;
    pool blocks are zeroed, so it starts false.
12. `Weapon`: the name is keyed and a new weapon added before its fields are
    read, so it can name itself as `HistoricBonusWeapon` and a failed parse
    leaves it partly read. Defining a weapon again outside a map override
    returns at once in retail builds, so the second block's lines are read
    as block types (and fail as unknown). `HistoricBonusWeapon`, `FireFX`
    and the other FX fields look up at once like `FXListAtBonePos`;
    object, OCL and particle system names are kept as written (the
    original looks particle systems up at once, in `ParticleSystem.ini`,
    which loads earlier outside the CRC and keys nothing).
    `ProjectileObject = None` (any case) is cleared after the block.
    `FireSound = NoSound` leaves any earlier sound in place.
    `DelayBetweenShots` is `<msec>` or `Min:<msec> Max:<msec>`, any token
    but `Max` after the minimum repeating it; both are rounded up to frames
    and stored as `Int`. EA reads a missing token there as a null pointer
    and crashes; the community tree and the port report invalid data.
    `WeaponBonus` creates the bonus set (all 100%) before reading its line,
    whose percent is split at the default separators. Both trees parse
    identically otherwise.
13. `ObjectCreationList`: keyed, created and cleared before reading like
    `FXList` (stock data defines one name twice). Each nugget is added after
    its own `End`. `CreateObject` and `CreateDebris` share a common field
    table, searched before their own (`initFromINIMulti`: the first table
    with the field wins); `DeliverPayload` searches its own table, then
    `DeliverPayloadData`'s. `DeliveryDecal` reads a nested radius decal
    block with its own `End`. `ObjectNames` and `ModelNames` read a second
    token inside the loop as well as in its step, so retail keeps only every
    other name: 74 stock ten-model lists keep five each. The community tree
    keeps this under `RETAIL_COMPATIBLE_CRC`. `Payload = <name> [count]`
    counts 1 without a count. `Mass` must be above zero. EA's debris
    disposition names lack their terminator (an unknown name reads past
    them); the port reports invalid data as the community tree does.
    `MinLODRequired` takes EA's `Low`, `Medium`, `High` or `Custom`; the
    community tree adds `VeryHigh` before `Custom`. Weapon and FX lookups key
    names as before; object, model and particle system names are kept.
14. `Locomotor`: the name is keyed, and a new template is stored only when
    its block and `validate` both succeed. Defining a name again reads the
    new block over the stored template in place, so fields read before an
    error stay changed and damaged values that `validate` already filled
    in keep their first values. `validate` copies any damaged speed, turn
    rate, acceleration or lift left out of the block from its undamaged
    value. It raises `WINGS` minimum speeds and `THRUST` speeds that are
    zero or less to 0.01. A `THRUST` locomotor with a `ZAxisBehavior` or
    lift is `INI_INVALID_DATA`. Accelerations are per second squared times
    `(1 / 30) * (1 / 30)`, the factor squared first; `Extra2DFriction` is
    per second times `1 / 30`. The community tree adds a speed scale
    derived after loading (not read from INI), and Generals-only code; it
    parses Zero Hour identically.
15. `SpecialPower`: names are not keyed; templates are found by exact,
    case-sensitive name in definition order. Defining a name again is
    `INI_INVALID_DATA` before its block is read. A new template copies
    `DefaultSpecialPower` (from `Default\SpecialPower.ini`) when that
    exists, then takes its own name and the next ID, counting from 1, and
    is stored before its block is read, so a failed block keeps it with the
    fields read so far. `RequiredScience` keys its name before checking it
    exists, as `PlayerTemplate` sciences do. `DetectionTime` defaults to
    300 frames, and `AcademyClassify` to `ACT_NONE` because memory pools
    hand out zeroed blocks. `ALLOW_DEMORALIZE` is not defined, so `Enum`
    accepts `SPECIAL_DEMORALIZE_OBSOLETE`. Both trees parse identically.
16. `DamageFX`: the name is keyed and its entry created or cleared before
    the block is read, so a failed block keeps the lines read so far, and
    map overrides take the same path. Each field names a damage type, or
    `Default` (any case) for all of them; the `Veterancy` fields name a
    level first, and the others set all four levels. The targets are read
    before the value, and nothing is set if any token fails. EA reads an
    unknown damage type as -1 and writes before the table; the community
    tree reports invalid data, and so does the port. FX lists are looked
    up (and keyed) like `FXListAtBonePos`. Both trees parse identically
    otherwise.
17. Shared field parsers: angles are degrees times `PI / 180` (`PI` is
    `3.14159265359f`); durations are milliseconds times `30 / 1000`, rounded
    up for whole frames; velocities are per second times `1 / 30`, all in
    `float`. A random variable is `<low> <high> [distribution]`, `UNIFORM`
    when the name is missing. EA's distribution name table lacks its
    terminator, so an unknown name reads past it; the port reports it as
    invalid data, as the community tree does. Lookup lists (shake and
    scorch types) match in any case. Bit lists take plain names (replacing
    the bits) or `+`/`-` names (changing them), not both; `NONE` clears
    them. Angular velocities are degrees per second times
    `(1 / 30) * (PI / 180)`, the factors multiplied first. Every INI error code the original throws is the same value,
    `ERROR_BAD_INI`; the port's error kinds only add detail.
18. `parseAndTranslateLabel` looks labels up in the string table at once. The
    string table is not ported, so the port keeps the label key.
19. Map overrides (`INI_LOAD_CREATE_OVERRIDES`) of `Science` and `Rank` are
    not ported and are reported as such.
20. `Object` and `ObjectReskin`: template names are not keyed and match
    case-sensitively; IDs count from 1. A new template copies
    `DefaultThingTemplate` when that exists, marking its armor sets,
    weapon sets and modules as copied, and is stored before its block is
    read, so a failed block keeps it as read so far. Defining a name again
    reads over the stored template (only a debug assertion objects). A
    reskin is created before its source is checked, then copies the source
    except name and ID and reads only `Draw`, the geometry fields, the
    fence fields and the two `MaxSimultaneous` fields. After a successful
    block a template with no shadow texture gets `shadow` (sphere,
    cylinder) or `shadows` (box); a copy keeps the default's, which is
    already filled in. The first armor or weapon set a copy reads drops the
    copied ones. Each module line drops the copied modules sharing one of
    its interfaces, except inheritable ones (the default auto-heal survives
    only on trainable templates) and those overrideable by like kind
    (dropped for a module of the same name, for the 16 kinds immune to the
    GPS scrambler, and for templates of none of its four candidate kinds).
    `Body` takes only body modules and the other fields none; an unknown
    module dereferences null data in the original and is invalid data in
    the port. The tag is keyed after the module's data block; duplicate
    tags are checked only by debug builds. `AddModule`, `RemoveModule`,
    `ReplaceModule`, `InheritableModule` and `OverrideableByLikeKind`
    cannot nest, and their mode lives on the template, so a block that
    fails inside one leaves it set. `ReplaceModule` must use the same
    module under a new tag. `Locomotor` needs an AI module, none of which
    is ported. `UnitSpecificSounds` and `UnitSpecificFX` keep the first
    entry per name. `MaxSimultaneousLinkKey`, armor, damage FX, weapon
    and science names are keyed as read. The 218 module registrations
    (199 game, 19 W3D) and their interface masks are generated from both
    trees, which agree; all 202 module types the stock files use are among
    them. `ModuleData` itself reads no fields (any field dereferences a
    null table in the original). The two trees differ only in Generals-only
    branches and code after loading.
21. Module data: a class reads its base classes' tables first, and the
    first table naming a field wins. Bodies (`ActiveBody`, `HighlanderBody`,
    `ImmortalBody`, `StructureBody`, `HiveStructureBody`, `UndeadBody`) and
    die modules (`DestroyDie`, `KeepObjectDie`, `DamDie`, `FXListDie`,
    `CrushDie`, `CreateCrateDie`, `CreateObjectDie`, `EjectPilotDie`,
    `SpecialPowerCompletionDie`, `RebuildHoleExposeDie`, `UpgradeDie`,
    `InstantDeathBehavior` and the five `SlowDeathBehavior` variants) are
    ported. The `FX`, `OCL` and `Weapon` lists of instant and slow deaths
    take one or more names, each looked up (and keyed unless `None`) and
    kept even when not found; a slow death names a phase first, and marks
    an effect kind as loaded only when a name in it is found. Damage type
    flags start with every type set, take `ALL`, `NONE` and `+`/`-` names
    only, and an unknown name makes the original's bit set throw. Audio
    events keep their previous name for `NoSound`; special powers match by
    exact name and keep nothing when not found; particle system names are
    kept as written. `FXListDie` starts active, as the original's comment
    explains. The community tree adds `TransferSelection` to
    `CreateObjectDie`, which retail data does not use; the port follows
    EA's table.
22. Draw modules: `W3DModelDraw` and the twelve other draw data classes
    (tank, truck, tank-truck, the three Overlord draws, police car,
    dependency, science, supply, prop, laser, projectile stream and tree)
    are ported. `DefaultConditionState` must come first, at most once and
    with nothing after it; every later `ConditionState` and
    `TransitionState` starts as a copy of it, with its animations marked
    as copied so that the first `Animation` or `IdleAnimation` replaces
    them, and show/hide entries updated by name in any case. Without a
    default the first state must be `NONE`; with one, no state may be
    `NONE`. Conditions may not repeat any state's (aliases included) or
    use `IgnoreConditionStates` bits. `AliasConditionState` adds
    conditions to the previous state and reads no block. Every state
    needs a `Model` (`None` is no model); idle and normal animations do
    not mix, and idle animations and transitions must play `ONCE` or
    `ONCE_BACKWARDS`. A transition's two names are lowercased and keyed,
    source first, and it may not set `TransitionKey` or
    `WaitForStateToFinishIfPossible`, which elsewhere are keyed even when
    `None`. Turret bones are lowercased and keyed unless `None`; bones
    become public bones once each. Both trees parse these classes alike.
23. AI and physics: `AIUpdateModuleData` (read by `AIUpdateInterface`,
    `TransportAIUpdate` and `WanderAIUpdate`) and its eleven subclasses,
    `TurretAIData` and `PhysicsBehavior` are ported. A `Turret` or
    `AltTurret` is a sub-block up to `End`, at most once each per module;
    `ControlledWeaponSlots` adds to the slots already set. A module with AI
    data drops any earlier one, and the object's `Locomotor` field goes to
    the first behavior module with AI data (invalid without one, and not a
    reskin field): a set name, then locomotor names that must exist, each
    keyed, `None` skipped. Naming a set twice is invalid except when
    creating overrides. Copied templates share module data, as the
    original's pointers do. `PhysicsBehavior`'s constructor looks up the two
    vehicle crash weapons by name, and its frictions per second become per
    frame while the defaults are per frame already. Two values depend on
    `GameData.ini`'s gravity, which modules do not read yet: the minimum falling
    speed for damage (kept as the height read, 40 by default, with the
    original's `heightToSpeed` as a method) and the Chinook's default
    rappel speed (kept as `None` unless read, with the default as a
    method). Jet aircraft keep the constructor's lock-on spin of 720 as
    written, unconverted. Both trees have the same tables and constructor
    values.
24. Upgrades and containers: `UpgradeModuleData` (read by seven upgrade
    modules) and its thirteen subclasses read the upgrade conditions
    (`TriggeredBy`, `ConflictsWith`, ...) before their own fields;
    `OpenContainModuleData` and its eleven subclasses read their own fields,
    then the die conditions, then the subclass's. Garrisons, transports
    (and their helix, Internet hack, rider and Overlord subclasses), mob
    nexuses and tunnels start allowing only infantry inside; open, heal,
    parachute and cave containers allow everything. Naming kinds replaces
    the allowed set. `InitialRoster` and `InitialPayload` take a template
    name and an optional count, 1 by default; `ShowSubObjects`,
    `HideSubObjects` and `PayloadTemplateName` add to their lists. A rider
    names a model condition, weapon set flag, object status, command set
    and locomotor set. EA's list of maximum health change types lacks its
    terminating null, so an unknown name reads past it; the community tree
    adds one, and the port reports invalid data. `UpdateModuleData`,
    `CollideModuleData` and `DamageModuleData` read nothing, but unlike
    `ModuleData` itself report an unknown field as one. Both trees have the
    same tables and constructor values.
25. Updates and damage effects: `FlammableUpdate`, `LifetimeUpdate`,
    `ProductionUpdate` and `TransitionDamageFX` are ported. Production
    starts with nine queue entries and processes only while held;
    `QuantityModifier` adds a template name and an optional count, 1 by
    default, and naming disabled types replaces the default. Durations
    accept what `sscanf`'s `%u` does, so a negative one wraps.
    `TransitionDamageFX` has twelve numbered FX list, OCL and particle
    system slots for each of the damaged, really damaged and rubble
    states, named only as its table spells them (`DamagedFXList1` to
    `RubbleParticleSystem12`). Each places its effect at `Bone:<name>
    RandomBone:<bool>` or `Loc: X: Y: Z:`, then names it after `FXList:`,
    `OCL:` or `PSys:`; labels match in any case. The original's comments
    call the bone flag `BoneRandom`, which its code rejects, as the port
    does. A location replaces a bone but keeps the bone's name. The OCL
    and particle system slots pass the slot itself as the store, which
    lands on its effect pointer, so they read as the FX lists do. All
    three damage type masks start full. Both trees have the same tables
    and constructor values; the community tree's changes to these classes
    are at run time.
26. Detection, hunting, toppling and creation: `StealthDetectorUpdate`,
    `CommandButtonHuntUpdate`, `ToppleUpdate` and the three create modules
    with data (`VeterancyGainCreate`, `GrantUpgradeCreate`,
    `LockWeaponCreate`) are ported. `CommandButtonHuntUpdateModuleData`
    extends `ModuleData` directly, not `UpdateModuleData`; both tables
    are empty, so it reads alike. Stealth detectors check every frame by
    default; hunting scans once a second out to 9999; toppling kills when
    finished by default. `ToppleUpdate`'s field for that is
    `KillWhenFinishedToppling`, and its percentages stop at '%'.
    `ScienceRequired` keys the name, then requires the science to exist.
    `SlotToLock` reads the weapon slot lookup list, which matches names in
    any case as an index list does. Both trees have the same tables and
    constructor values.
27. Weapons, poison, exits and healing: `PoisonedBehavior`,
    `FireWeaponWhenDeadBehavior`, `DefaultProductionExitUpdate`,
    `FireWeaponUpdate`, `AutoFindHealingUpdate` and `BaseRegenerateUpdate`
    are ported. Firing on death reads its own fields, then the upgrade
    conditions, then the die conditions. `AutoFindHealingUpdateModuleData`
    extends `ModuleData` directly and heals below 25% health, never above
    95%. `BaseRegenerateUpdateModuleData` (defined in the misspelled
    `BaseRenerateUpdate.cpp`) adds an empty table, so it reads as
    `UpdateModuleData` does. The community tree changes only who gets the
    credit for poison kills, at run time; both trees have the same tables
    and constructor values.
28. Special powers: `SpecialPowerModuleData` and its eight subclasses with
    data are ported; `SpecialAbilityModuleData` declares no table, so
    `SpecialAbility` reads the base's. The special power is found by exact
    name and is nothing when missing. `UpgradeOCL` and
    `UpgradeMoneyAmount` take a science (keyed, then required to exist)
    and an object creation list or amount, each line adding one.
    `CashBountyPower`'s `UpgradeBounty` is compiled out (`NOT_IN_USE`), so
    it is an unknown field. OCL powers create at the map edge near the
    source by default; fire weapon powers fire one shot. The community
    tree adds `StartsReady` to the base table, which retail data does not
    use; the port follows EA's table.
29. Abilities, countermeasures, trains and slaves: `SpecialAbilityUpdate`,
    `CountermeasuresBehavior`, `HeightDieUpdate`, `RailroadBehavior`,
    `LaserUpdate` and `SlavedUpdate` are ported. Ability ranges start at
    10,000,000; its table names `ApproachRequiresLOS` twice, the first
    winning. Countermeasures read the upgrade conditions after their own
    fields; their volley arc is in degrees, stored in radians.
    `RailroadBehaviorModuleData` extends `PhysicsBehaviorModuleData`: the
    physics constructor (with its weapon lookups) and table come first,
    and `CarriageTemplateName` adds to its list. `LaserUpdate` is a
    client update. Fields the constructors leave unset (countermeasures'
    `ReactionLaunchLatency`, slaves' `RepairRange`) start at zero; slaves
    read their repair times as unsigned durations into `Int` fields.
    Both trees have the same tables and constructor values.
30. Docks, exits, projectiles, minefields and mobs: `DockUpdateModuleData`
    and its repair, railed transport, supply center and supply warehouse
    subclasses; the queue, supply center and spawn point production
    exits; `PointDefenseLaserUpdate` (which extends `ModuleData`
    directly); `DumbProjectileBehavior`; `GenerateMinefieldBehavior`; and
    `MobMemberSlavedUpdate` are ported. Docks allow passing through by
    default; repair docks heal in one frame unless told otherwise.
    Unguided projectiles live 300 frames by default. The minefield's
    default distance and density come from `GameData.ini`
    (`StandardMinefieldDistance`, 40, and `StandardMinefieldDensity`,
    0.01), which modules do not read yet: they are kept as `None` unless read,
    with the defaults as methods. The minefield reads the upgrade
    conditions after its own fields. A mob member's crisis bail time is a
    plain frame count, not a duration. The supply center exit's stealth
    time, which its constructor leaves unset, starts at zero. Both trees
    have the same tables and constructor values.
31. Spawners, hordes, collapses and bone effects: `SpawnBehavior`,
    `PropagandaTowerBehavior`, `DeletionUpdate`, `HordeUpdate`,
    `AnimationSteeringUpdate`, `AutoDepositUpdate`,
    `StructureCollapseUpdate`, `ParkingPlaceBehavior`, `RadarUpdate` and
    `BoneFXUpdate` are ported. Values their constructors leave unset
    (the spawner's damage types to pass on, the collapse's
    `MaxBurstDelay`) start empty or at zero. `SpawnTemplateName` adds
    names on each line, while `HordeUpdate`'s `FlagSubObjectNames`
    replaces them. A collapse's `OCL` and `FXList` lines name a phase,
    then one or more lists, each kept even when not found; its per-phase
    counts are always one. `UpgradedBoost` reads
    `UpgradeType:<name> Boost:<amount>`, the labels in any case; EA
    crashes when the `Boost` label is missing, which is invalid data here
    as in the community tree. Bone effects (`<state><kind><1 to 8>`,
    the states including `Pristine`) read `Bone:<name> OnlyOnce:<bool>
    <min> <max>`, the two delays durations set as a uniform range, then
    a label and the effect; only bones are accepted. Every slot plays
    once by default, and all three damage type masks start full. Both
    trees otherwise have the same tables and constructor values.
32. Crates, bridges, superweapons and traps: `CrateCollideModuleData`
    (which `HealCrateCollide` and `ShroudCrateCollide` use as is) and
    `ConvertToCarBombCrateCollide`, `ParticleUplinkCannonUpdate`,
    `BridgeBehavior`, `MissileLauncherBuildingUpdate`,
    `RadiusDecalUpdate` (no fields), `SpectreGunshipUpdate`,
    `CleanupHazardUpdate`, `DemoTrapUpdate` and
    `DynamicShroudClearingRangeUpdate` are ported. The community tree's
    `AllowMultiPickup` crate field is not read. The car bomb crate's
    range of effect has no field. The uplink cannon reads its damage
    type as a single name (`LASER` by default) and its death type
    (`LASERED`). Bridge effects read `FX:<list>` or `OCL:<list>`, then
    `Delay:<ms>` and an optional `Bone:<name>`, the labels in any case;
    a list not found is kept. Weapon slots are `PRIMARY`, `SECONDARY`
    or `TERTIARY` in any case. Both trees otherwise have the same
    tables and constructor values.
33. Topples, EMPs, periodic lists and deployments:
    `FireOCLAfterWeaponCooldownUpdate` (upgrade conditions after its own
    fields), `HijackerUpdate`, `StructureToppleUpdate`,
    `TechBuildingBehavior`, `AssistedTargetingUpdate`, `EMPUpdate`,
    `FloatUpdate`, `OCLUpdate`, `PowerPlantUpdate`,
    `SpectreGunshipDeploymentUpdate` and `VeterancyCrateCollide` are
    ported. The cooldown update's `OCLLifetimePerSecond` is a plain
    count. A toppling structure's `OCL` lines name a phase (`INITIAL`,
    `DELAY` or `FINAL`) and then lists, as collapses do; `AngleFX`
    reads degrees and a list, converted as `angle * PI / 180`; its bone
    effects have no field. `FactionOCL` reads `Faction:<side>
    OCL:<list>` as `UpgradedBoost` reads its pair, a missing `OCL`
    label being invalid data rather than EA's crash. The gunship
    deployment reads only five fields; the radii, orbit time and
    templates it never sets start at zero or empty, and it creates the
    gunship at the edge farthest from the target by default. Both
    trees otherwise have the same tables and constructor values.
34. The remaining crates and damage reactions: the money, sabotage,
    salvage, unit and hijacked vehicle crates, `FireWeaponCollide`,
    `FireWeaponWhenDamagedBehavior` and `SpyVisionUpdate` (both reading
    the upgrade conditions after their own fields), `OverchargeBehavior`,
    `RebuildHoleBehavior` and `PilotFindVehicleUpdate` are ported. The
    hijacked vehicle crate and the command center, fake building and
    superweapon sabotage crates add no fields, so they read the plain
    crate's table and are kept as plain crate data. The money crate's
    `UpgradedBoost` is `AutoDepositUpdate`'s. Spy vision watches every
    kind of object by default. The pilot's `MinHealth` is a plain real,
    not a percentage. Both trees have the same tables and constructor
    values.
35. Battle plans, mines, missiles and geometry: `BattlePlanUpdate`,
    `FireSpreadUpdate`, `StickyBombUpdate`, `MinefieldBehavior`,
    `NeutronMissileUpdate`, `WeaponBonusUpdate`,
    `DynamicGeometryInfoUpdate` and its firestorm subclass,
    `NeutronBlastBehavior`, `TensileFormationUpdate` and
    `WaveGuideUpdate` are ported. Mines are set off by enemies and
    neutrals by default (`DetonatedBy` names `ENEMIES`, `NEUTRAL` or
    `ALLIES`) and check for their creator's death once a second. A
    weapon bonus update gives no condition (-1) until one is named. The
    firestorm reads `ParticleSystem1` to `ParticleSystem16`, numbered
    without leading zeros. Both update through the frame loop: after the
    starting delay (at least a frame) each frame interpolates the height
    and radii by `m_timeActive / TransitionTime` and calls
    `setGeometryInfo` (`GeometryInfo::set` normalizes a sphere's and a
    cylinder's radii, and the partition re-registers the object); past the
    transition it reverses once if asked, else finishes. The firestorm then
    deals `DamageAmount` `FLAME`/`BURNED` damage every
    `DelayBetweenDamageFrames` (from frame 0) to every object in its
    bounding circle (`FROM_BOUNDINGSPHERE_2D`, itself included) not more
    than `MaxHeightForDamage` above it; its particle systems, FX list,
    scorch mark and academy statistic are client or advice records. Both trees have the same tables and
    constructor values.
36. The last modules: `BeaconClientUpdate` (a client update),
    `BunkerBusterBehavior`, `CheckpointUpdate`, `EnemyNearUpdate`,
    `FlightDeckBehavior`, `GrantStealthBehavior`, `LeafletDropBehavior`,
    `SmartBombTargetHomingUpdate`, `SupplyWarehouseCripplingBehavior` and
    `ProneUpdate` are ported, so every registered module type reads its
    data. A flight deck's data is AI update data, read after the AI
    update table, and counts as AI module data. Its runway `Spaces`,
    `Taxi` and `Creation` lines replace the bone names, while `Takeoff`
    and `Landing` set the start and end bones given, keeping a bone left
    out. Granted stealth affects every kind of object by default; its
    active, burst and healing values have no field and start at zero. A
    bunker buster's `CrashThroughBunkerFXFrequency` is a duration, though
    its default of 4 is a frame count. Both trees have the same tables
    and constructor values.

The `object-coverage` diagnostic reads each of the 2,103 stock `Object` and
`ObjectReskin` blocks on its own after the files before them: all 2,103
parse completely. The installation test checks this.

37. Upgrades: `Upgrade` blocks are ported with `UpgradeCenter::init`, which
    the engine runs just before the upgrade files load
    (`GameData::init_upgrade_center` here). It makes the object upgrades
    `Upgrade_Veterancy_VETERAN`, `_ELITE` and `_HEROIC` through
    `newUpgrade("")`, so it keys `DefaultUpgrade`, the empty name and the
    three veterancy names, and they take mask bits 0 to 2. A block keys its
    name first; a name already defined is read again into the same template
    and keeps its bit (`SupW_Upgrade_AmericaPointDefenseDrone` is defined
    twice in the stock file, leaving 85 upgrades). Otherwise the new
    upgrade copies `DefaultUpgrade` when that exists, which keys
    `DefaultUpgrade` again, and takes the next mask bit. EA's mask has 128
    bits and `std::bitset::set` throws past them; that is an
    `InvalidData` error here. The community tree raises the limit to 512.
    The original keeps its list newest first; the store keeps creation
    order, and lookups take the newest match. Display names, sounds and
    button images are kept as written.
38. AI data: the `AIData` block has no name and reads into the one
    `TAiData`, with the original constructor values (an idle wait of one
    frame, guard scans every 15 and 30 frames, line-of-sight attacks, and
    so on). `SideInfo <side>` reads again into a side already listed
    (matched with case) and otherwise adds one before its block is read,
    so a failed block keeps it. Its memory pool zeroes a new side, so its
    five skill sets start empty; naming a skill set empties it first. A
    skill set holds `MAX_AI_UPGRADES` (20) sciences: a further `Science`
    line is ignored unread. Each science is keyed and must exist; one that
    cannot be purchased is not kept (the original crashes there in debug
    builds only). `SkirmishBuildList <side>` is stored only once its block
    is read, replacing a list already given for that side in its place.
    Each `Structure <template>` joins its list once read. `Location` sets
    only `X` and `Y`; `Rebuilds` is read as a signed int into an unsigned
    field, so -1 is unlimited; `Angle` is degrees stored as radians;
    `RallyPointOffset` is read into a field the original never applies, and
    `AutomaticallyBuild` defaults true. The original links side infos and
    build lists newest first; the store keeps creation order. Both trees
    have the same tables and constructor values.
39. Crates: `CrateData <name>` copies `DefaultCrate` when that exists (names
    match with case and are not keyed) and is stored before its block is
    read. A name already defined is read again into the same template,
    adding to its crate objects (the original crashes there in debug
    builds only). The veterancy level starts at `LEVEL_INVALID` and the
    killer science at `SCIENCE_INVALID`. `CrateObject = <crate> <chance>`
    reads the chance with `sscanf("%f")`, so a trailing `%` is ignored and
    not a percentage. `Crate.ini` also defines the 11 crate objects, read
    as ordinary `Object` blocks. Both trees have the same tables and
    constructor values.
40. Game data: every `GameData` block reads into the one `GlobalData`
    through the retail field table (336 fields). Fields only debug and
    internal builds read, and the surrender fields (`ALLOW_SURRENDER` is
    never defined), are unknown fields as in retail. Defaults are the
    constructor's: terrain LOD `AUTOMATIC`, afternoon,
    no starting cash (`DefaultStartingCash` then sets the money a player
    without one gets), every health and weapon bonus 1, and terrain lights
    pointing down. Unsigned bytes outside 0 to 255 are invalid data.
    `WeaponBonus = <condition> <field> <percent>` sets one multiplier, and
    each `StandardPublicBone` appends. A later block only changes what it
    names. The original then applies the user's `Options.ini` preferences
    (mouse, scrolling, network, gamma and resolution) after each block;
    that is not ported, nor are override loads. Default `GameData.ini` and
    `GameData.ini` load first in engine order, before `Science.ini`, and
    key no names.
41. Water and weather: `WaterSet <time of day>` matches the time of day
    names without case, `NONE` included (an unknown name is invalid
    data), and reads into that setting, which starts all zero, whatever
    the load type. Its colors are `RGBAColorInt`s, read as
    `parseColorInt` reads (alpha 255 if absent) but kept unpacked.
    `WaterTransparency` and `Weather` create their setting on the first
    block; a second is invalid data unless it creates overrides, which
    are not ported. EA's transparency constructor sets the radar color to
    140, 140 and 255 unscaled in a 0 to 1 color, so an unread radar color
    is far out of range; the community tree sets 0.55, 0.55 and 1, and its
    `SnowManager::reset` also deletes the weather setting so the next
    `Weather` block is a first one again. The EA values are kept here.
42. Game LOD (`GameLOD.ini` and `GameLODPresets.ini`, which
    `GameLODManager::init` loads): `StaticGameLOD` and `DynamicGameLOD`
    name a level without case (`Low`, `Medium`, `High` and `Custom`, or
    `VeryHigh` for dynamic ones); an unknown level reads nothing, leaving
    the block's lines to be read as blocks. Neither field table has an end
    marker, so an unknown field reads past it in the original; here it is
    an unknown field. `LODPreset <level> <cpu> <mhz> <video> <memory>` and
    `BenchProfile <cpu> <mhz> <int> <float> <memory>` sit on one line; a
    level keeps at most 32 presets and the manager 16 profiles, further
    ones being ignored. A `Custom` preset indexes past the original's
    arrays and is invalid data here. `ReallyLowMHz` defaults to 400. The
    community tree ends both tables and adds a static `VeryHigh` level;
    neither is adopted. Choosing a level from the user's options or a
    benchmark is not ported. The stock files give 6, 17 and 11 presets for
    low, medium and high, 4 bench profiles and 600 MHz.

43. Command buttons and sets (`CommandButton.ini` and `CommandSet.ini`,
    after the default `CommandButton.ini`): `Command` and the `Options`
    flags match their names without case; `RadiusCursorType` and
    `ButtonBorderType` too. `Object` names a template, `None` or an
    unknown name giving none; `Upgrade`, `Science` and `SpecialPower`
    look theirs up by name, and the upgrade lookup keys the name. A button
    defined twice is read again into the same button, which only debug
    builds of the original stop on. A set defined twice is invalid data,
    as is a button a set names that does not exist; a set's positions run
    from 1 to 18, so 19 is an unknown field. Linking each special power
    button to its science (`postProcessCommands`) and the button images
    are not ported. The community tree checks that special power buttons
    name a special power, in debug builds only, and keeps a legacy command
    name for Generals; neither applies. The stock files give 820 buttons
    and 472 sets.

44. Campaigns (`Campaign.ini`, which `CampaignManager::init` loads by
    itself): campaign and mission names are lowercased, and one defined
    again (without case) replaces the earlier one, the new one going last.
    A campaign's `FirstMission` and a mission's `NextMission` keep their
    case and are lowercased when `getNextMission` looks them up, while
    `getMission` compares the name as given. `BriefingVoice = NoSound`
    leaves the voice as it was. The stock file gives 17 campaigns (9 of
    them challenges) whose missions each chain from the first. Runtime
    selection is kept: `set_campaign` matches without case and starts at
    the first mission; an unknown campaign clears the campaign, mission
    and rank points and resets the difficulty, leaving victory alone.
    `set_campaign_and_mission` with an empty mission goes through
    `set_campaign`; otherwise the mission is compared as given and an
    unknown campaign leaves the selection alone. Selection is by list
    index, so it is only meaningful after the INI load; a replacement
    moves the entry. `goto_next_mission` does nothing without both a
    campaign and a mission.
    `current_mission_number` is 0-based from -1, walking to the last index
    when a campaign has no current mission, and `rank_points` always
    returns 0.

45. Challenge generals (`ChallengeMode.ini`, which
    `ChallengeGenerals::init` loads by itself): the `ChallengeGenerals`
    block takes no name, and `GeneralPersona0` to `GeneralPersona11` each
    open a block of fields over that position, so a later block adds to
    what it had. The original leaves `StartsEnabled` uninitialized; it is
    false here, and the stock file sets it for every position. The
    lookups by campaign, bio name and player template ignore case, and
    an empty name finds the first position left empty. The images keep
    their names, mapped images not being ported. The community tree loads
    a `ChallengeMode` directory instead of the one file; that is not
    adopted. In the stock file the first nine generals start enabled and
    name the challenge campaigns, and the last three are placeholders
    (`unimplemented`).

46. Map cache (`Maps\MapCache.ini`, which `MapCache::loadStandardMaps`
    loads): `MapCache <name>` decodes the name as quoted printable (`_`
    and up to two hex digits, any other character counting as 0; a lone
    `_` at the end or a decoded zero byte ends it) and keeps the map under
    it lowercased, replacing one of that name. The fields are read into a
    reader the original leaves uninitialized on the stack, so one a block
    leaves out is whatever was there; it is zero here. `displayName` is
    read and not used. The display name is the game text of the decoded
    `nameLookupTag` or, without one, the name after its last `\`, with
    ` (<players>)` added for two players or more; game text is not ported,
    so the port keeps which of the two it is. A map whose display name is
    empty is left out, which here only a tagless name ending in `\` with
    fewer than two players can give. A name without `\` makes the
    original read from address 1, and more than 8 players reads past its
    start positions; both are invalid data here. Only the players' start
    positions (`Player_<n>_Start` for n up to `numPlayers`) and
    `InitialCameraPosition` are kept as waypoints, and supply and tech
    positions keep their order. The community tree also marks each map as
    existing; that is not adopted. The stock file gives 150 maps, all
    official, 64 of them multiplayer and 68 with a lookup tag, with 333
    start positions, 1,610 supply positions and 867 tech positions.

47. Game text (`GameText.cpp`, not an INI file): a retail build tries
    `data\Generals.str` first and then `data\<language>\Generals.csf`;
    the Steam install has no `.str` file, and only the compiled file is
    ported. Its header must begin `CSF `; its label count sizes the table,
    and entries never read stay in it with an empty label, so an empty
    label finds empty text. A record that is not a label or string drops
    all the text, after which every fetch returns the original's
    `***FATAL*** String Manager failed to initilaize properly`; here so
    do records cut short, labels or strings longer than the original's
    buffers, and more labels than counted, which overrun the original's
    arrays. Only a label's first string is used: its characters are
    stored inverted, a stored zero (or a stored 0xFFFF) ends it, and
    `stripSpaces` drops leading, repeated and trailing spaces and those
    beside a newline or tab. A label is fetched without case, else the
    text is `MISSING: '<label>'`; of labels that differ only in case the
    original finds whichever its sort and binary search land on, the
    first here (the stock file has none). The community tree adds
    formatting and substitution fetches, not adopted. The English file
    gives 6,422 strings, 2 with speech; with it, 3 of the stock maps'
    lookup tags have no text.

48. Audio events (`Music.ini`, `SoundEffects.ini`, `Speech.ini` and
    `Voice.ini`, each after its `Default` file, as `AudioManager::init`
    loads them): `MusicTrack`, `AudioEvent` and `DialogEvent` name an
    event matched exactly. Defining one gives the event already of that
    name, if any, and then copies `DefaultMusicTrack`,
    `DefaultSoundEffect` or `DefaultDialog` over it when that exists: a
    default copies itself, and an event defined again starts over from
    the default rather than adding to what it had. With a default, a
    music track's name is added to the track list each time it is
    defined, the default's own included. The event info has no
    constructor, so one read without a default starts from whatever its
    memory held; zero here. `PitchShift <min> <max>` keeps
    `1 + percent / 100`; `Delay <min> <max>` is not checked outside debug
    builds. A sounds list splits the rest of the line on spaces, tabs,
    commas and `=`, replacing the list. The field table has no end marker,
    so an unknown field reads past it in the original; it is an unknown
    field here. The community tree ends the table; not adopted. The stock
    files give 4,048 events: 69 music tracks (all listed, the default
    first), 1,410 sound effects and 2,569 dialog events.

49. Audio settings and miscellaneous sounds (`AudioSettings.ini`
    before the event files, `MiscAudio.ini` after them): both blocks take
    no name and read into the one structure. The settings are allocated
    without a constructor, so fields the file leaves out are whatever the
    memory held; zero here. A speaker type is read as an ASCII string, so
    unquoted it is one token, and matched exactly against the six speaker
    types, anything else giving 0 (`2 Speakers`). `MiscAudio`'s 36 fields
    each name an event, `NoSound` leaving it as it was. The community
    tree adds three settings (`Use3DSoundRangeVolumeFade`,
    `3DSoundRangeVolumeFadeExponent`, `DefaultMoneyTransactionVolume`);
    they are unknown fields here. The stock settings choose `5.1 Surround`
    for 3D sound, a 4 MB audio footprint and a 60 frame fade, and two of
    the miscellaneous sounds are left unset.

50. EVA events (`Eva.ini`, which `Eva::init` loads by itself):
    `EvaEvent <message>` matches the 53 message names without case, an
    unknown name being the message `EVA_Invalid`; the names array's
    trailing `EVA_INVALID` is never matched. A message already defined
    (any second unknown name included) reads nothing, leaving the block's
    lines to be read as blocks. A new event starts at priority 1, 900
    frames between checks and 150 to expire, and each `SideSounds` block
    is added to its list. The community tree loads an `Eva` directory
    instead of the one file; not adopted. The stock file defines 49
    events with 559 side sound lists; the own and allied GPS scrambler
    and sneak attack launches have none.

51. Language and videos (`Data\<language>\Language.ini`, which
    `GlobalLanguage::init` loads, `Language9x.ini` only on Windows 9x; and
    the default and main `Video.ini`): `Language` takes no name. A font
    is `getNextQuotedAsciiString`, a size and a bold flag: a quoted name
    ending in its own token loses its quotes; otherwise the next token up
    to a quote follows after a space, unless it is a single character or
    has a tab second, when it is dropped. A lone quote leaves the
    original's buffer uninitialized and is invalid data here (the
    community tree clears it). Fonts not read are 12 point Arial Unicode
    MS, not bold; each `LocalFontFile` goes first in its list; the font
    size adjustment scales by the horizontal resolution over 800, damped
    by `ResolutionFontAdjustment` (0.7), clamped to 1 to 2 and floored.
    `Video <name>` reads a new video and replaces the one with the same
    name (exactly), whole, else goes last; an unquoted `Comment` keeps its
    first word. The community tree adds `ResolutionFontSizeMethod`, an
    unknown field here. The stock English file uses Arial Unicode MS with
    no local fonts and 14 point Times New Roman windows; there are 41
    videos.

52. Draw group numbers (`DrawGroupInfo.ini`, which `GameClient::init`
    loads): the block takes no name. Each draw position is a union of a
    pixel and a percent offset with a flag saying which to read: the
    `Pixel` field sets the integer and the flag, the `Percent` field the
    real and clears it; the port keeps which was set last. The defaults
    are 10 point Arial, the player's color with a white text color and an
    opaque black shadow offset by -1, -5% across and -10 pixels up. The
    font name is a quoted ASCII string. The community tree matches. The
    stock file turns off the player's color, offsets the shadow by 1 and
    places the number at -20%.

53. Header templates (`Data\<language>\HeaderTemplate.ini`, which
    `HeaderTemplateManager::init` loads, the `9x` file only on Windows
    9x): `HeaderTemplate <name>` matches the name exactly; one defined
    again is read again into the same template, which only debug builds
    stop on, and a new one goes first in the list, so lookups find the
    latest. The font is a quoted ASCII string, then `Point` and `Bold`;
    making the game fonts is not ported. The stock English file defines
    15 templates.

54. Mouse (`Mouse.ini`, which `Mouse::parseIni` loads): `Mouse` takes no
    name; its redraw mode starts as Windows cursors when `GlobalData`'s
    `m_winCursors` is on (the default) and W3D ones otherwise.
    `MouseCursor <name>` matches the 40 retail cursor names without case
    (the demoralize and surrender cursors are compiled out) and keeps the
    name as written; an unknown name reads nothing, leaving the block's
    lines to be read as blocks. A cursor starts with a 16, 16 hot spot,
    one frame at 20 frames a second, one direction, a scale of 1 and
    looping; its text colors' alpha is left uninitialized, zero here.
    Neither field table has an end marker, so an unknown field reads past
    it in the original; it is an unknown field here, as in the community
    tree, which ends both tables. The stock file names 37 cursors (not
    `None`, `Build` or `InvalidBuild`), keeps Windows cursors and uses 8
    point Arial tooltips.

55. Mapped images (`ImageCollection::load`: any `MappedImages` files in
    the user data directory, then `Data\INI\MappedImages\TextureSize_<n>`
    and `HandCreated`, each directory's own files before those below it):
    images are kept by the lowercased name's name key, which finding and
    adding each make, so a name defined again in any case is read again
    into the image, keeping its first spelling. `Coords` in texels is
    divided by the texture size read so far, where that is not zero, and
    sets the image size to right - left by bottom - top; a `Status` with
    `ROTATED_90_CLOCKWISE` swaps the size read so far, and the swap stays
    when the status is later cleared. A new image's coordinates run from
    0 to 1. The community tree matches. The stock 512 texel directory and
    the hand-made images give 18 files and 1,324 images, 5 of them
    rotated.

56. Credits (`Credits.ini`, which `CreditsManager::load` loads): the
    block takes no name. `Style` names a style without case; `Blank` adds
    a blank line and `Text` a quoted string in the current style. In the
    column style a text fills the second column of the last line when that
    is a column line still open, else starts one; a column with no line
    before it reads the original's empty list, invalid data here. Shown
    text is empty for `<BLANK>`, the game text for anything with a `:`,
    else the text widened. After loading, scroll rates below 1 become 1;
    the font height measured then is not ported. The community tree loads
    a `Credits` directory instead; not adopted. The stock file gives 515
    lines (3 titles, 83 minor titles, 259 normal, 170 blank), all of whose
    labels have English text, scrolling up 2 pixels a frame.

57. 2D animations (`Animation2D.ini`, which `Anim2DCollection::init`
    loads after the mapped images): `Animation <name>` matches exactly; a
    name already defined reads nothing, leaving the block's lines to be
    read as blocks, and a new template goes first in the list before its
    fields are read, so one that fails to parse stays listed.
    `NumberImages` must be at least 1 and allocates the frames anew,
    empty. `Image` fills the first empty frame with a mapped image found
    by name (keying it), skipping a name not found; a frame beyond the
    count, including any before `NumberImages`, is invalid data.
    `ImageSequence <base>` needs the count first and finds `<base>000`
    onwards, each of which must exist. `AnimationDelay` is milliseconds
    rounded up to frames and cut to 16 bits; the mode defaults to `LOOP`.
    The community tree matches. The stock file gives 14 animations with
    170 frames, every one found.

58. `ControlBarResizer`: the original's handler has its whole body
    commented out, and the resizer's `init`, which would load
    `ControlBarResizer.ini`, is commented out too. The block reads nothing,
    not even its name, so any lines after it are read as blocks.

59. Shell menu schemes (the default and main `ShellMenuScheme.ini`): the
    name is lowercased, and a scheme of that name is removed and the new
    one goes last. Each `ImagePart` and `LinePart` block adds an image or
    a line. An image's constructor sets the size's x twice and leaves y
    uninitialized (the community tree too); zero here. Its `ImageName`
    looks the mapped image up, keying the name, and keeps none when not
    found. A line starts 1 wide in `GAME_COLOR_UNDEFINED` (white with zero
    alpha). The stock files define one empty scheme, `mainmenu`.
60. Window transitions (`WindowTransitions.ini`): a group keeps its name as
    written. `getNewGroup` returns no group for a name already used in any
    case, and the original then parses into that null group and crashes
    (the community tree too); `INI_INVALID_DATA` here. Each `Window` block
    adds a window, with no style (`FLASH`) and no frame delay by default;
    `Style` looks up `TransitionStyleNames` in any case. The stock file
    defines 56 groups with 381 windows.

A token fixture runs `getNextToken`, `getNextSubToken`,
`getNextAsciiString` and the scan functions extracted from both trees over 40
lines, and the port reproduces it. On a Steam 1.04 installation all the
ported files parse without error in engine order: `GameData` (10,000
starting cash, a 310 maximum camera height, 30 standard public bones),
water (the afternoon water repeats 32 times) and weather,
96 sciences, 8 player
colors, 4 starting money choices, 248 terrain types, 63 roads, 27 bridges, 5
ranks, 15 player templates, 429 FX lists, 363 weapons, 294 object creation
lists, 182 locomotors, 80 special powers, 11 damage FX, 53 armors and
`DefaultThingTemplate` with its five modules, with spot-checked values (for example `HumanArmor`
takes 200% from `CRUSH`, and `GattlingTankGun` fires every 12 frames).
Loading them in engine order leaves the next name key at 1,461: 177 before
`FXList`, then one per FX list, weapon, object creation list, locomotor
and damage FX (special powers key nothing), and the five default module
tags.

## Findings on starting a new game

`PlayerList::newGame`, `Player::init` and `initFromDict`,
`Handicap::readFromDict` and `TeamFactory::initFromSides` with
`TeamTemplateInfo` and `TeamPrototype` are ported from both trees
(`reference/logic.json`); the parts a new game sets are kept, with each
player's rank and sciences, and objects, energy, AI, scores and the user
interface are not.

1. Order: `GameLogic::startNewGame` loads the terrain logic (waypoints
   snapped to the previous terrain), validates the sides, resets the team
   factory (ids from 1 again) and then runs `newGame`, before the terrain
   logic's `newMap`. Teams' homes therefore take waypoint heights from
   before `newMap`.
2. The player list: 16 players, each reset as neutral (white, named "",
   allied with itself, other relationships kept), one in use. A named
   side takes the next player; the neutral side is skipped. A player
   whose faction is unknown stays neutral-like apart from its name.
   Template money of 0 becomes the game info's starting cash, or
   `GameData`'s `DefaultStartingCash` without a game info (a campaign);
   `playerStartMoney` is then deposited as unsigned. Colors are or-ed with
   `0xff000000`; a night color defaults to the day color. A template's
   handicap is never parsed, so it starts at 1, then `HANDICAP_<type>_<thing>`
   reals override it. `initFromDict` clears the relationships. `init`
   first resets the per-game state: `skillPointsModifier` to 1.0 and
   `attackedFrame` to 0, `radarDisabled` false with the radar counts
   zeroed, `cashBountyPercent` to 0.0 and `unitsShouldHunt` to false. It
   ends with `resetRank`: rank 1, purchase points from the template's
   `IntrinsicSciencePurchasePoints` and rank 1, and `resetSciences`,
   which copies the template's `IntrinsicSciences` as listed (duplicates
   kept) and then adds each science rank 1 grants that is not yet known.
   It then clears `sciencesDisabled`, `sciencesHidden` and the
   special-power ready timers. Sciences added through `add_science` are
   noted for `PLAYER_ACQUIRED_SCIENCE` once scripts run; those a player
   starts with are not. `Player::init` also zeroes the battle-plan counters
   and `m_logicalRetaliationModeEnabled` (`reference/ea-Player.cpp:322-327,533`);
   both are modelled.
2a. The light CRC's player part (`crates/logic/src/team/player_crc.rs`)
   adds the player count as an `Int`, then each player below the count in
   order, including the neutral player 0. Each player adds a one-byte
   `Bool` for `m_battlePlanBonuses != NULL`, then `m_skillPoints` and
   `m_sciencePurchasePoints` as `Int`s. When `m_battlePlanBonuses` is
   allocated, its fields follow the presence byte in `Player::crc`'s order
   (`reference/ea-Player.cpp:3971-3992`), not struct order: armor and sight
   `Real`s, the bombardment, hold-the-line and search-and-destroy `Int`s,
   then the valid and invalid `KindOfMaskType`s. In CRC mode each mask is
   a one-byte `xferVersion` of 1, then `xferUser(this, sizeof(this))`: the
   size of the pointer, so the 32-bit retail build hashes only the low 32
   mask bits. Retail allocates the bonuses on the first plan and never
   frees them, so after the last plan packs the presence byte stays 1 with
   neutral fields. Plan changes, new objects, new projectiles and team changes
   apply or remove the bonuses on objects (body damage scalar, sight and
   shroud range, `WEAPONBONUSCONDITION_BATTLEPLAN_*`), and a plan change
   paralyzes the valid members. An active bombardment center idles and
   recenters its turret before packing and stays active until the turret is
   in its natural position; a center without an AI never packs, as in
   `reference/ea-BattlePlanUpdate.cpp:364-392`.
   `Object::setWeaponBonusCondition`/`clearWeaponBonusCondition` change a
   bonus bit and, when it actually changed, run
   `WeaponSet::weaponSetOnWeaponBonusChange`
   (`reference/ea-Object.cpp:4674-4697`): each occupied slot's
   `Weapon::onWeaponBonusChange` recomputes its bonus and restarts a
   reloading clip's or between-shots weapon's delay
   (`reference/ea-Weapon.cpp:1959-1998`,
   `reference/ea-WeaponSet.cpp:417-427`). Money,
   upgrades, sciences, `m_skillPointsModifier` and the other `Player::xfer`
   fields are deliberately not included, as in retail 1.04. The frame hook
   invokes the whole light CRC at the recorded interval (replay finding 12).
2b. Campaign start (`game_logic::start_campaign_game`): adds the replay
   observer side and its team, validates the sides, resets the team
   factory and runs `PlayerList::new_game`, then creates the script engine
   with `script_engine::new_map_for_players` and sets
   `VICTORY_NOBUILDINGS`. It deliberately does not run skirmish side
   preparation, inject slot sides, load terrain, run `PlayerList::new_map`
   or add challenge relationships; the caller does those around it. The
   campaign branch is a helper only: production `startNewGame` does not
   call it yet.
2c. Game mode and victory tracking: `PlayerList` carries retail's
   `GameMode`, whether `TheNetwork` and `TheSkirmishGameInfo` exist, and
   the local slot number. `start_campaign_game` and `start_challenge_game`
   run the single-player branch and set `GAME_SINGLE_PLAYER`; staged
   skirmish sides set `GAME_SKIRMISH` in `new_game` unless the caller
   chose LAN or Internet. `PlayerList::victory_is_tracked` mirrors
   `RecorderClass::isMultiplayer` (false for `GAME_SINGLE_PLAYER` and
   `GAME_SHELL`; otherwise a network or skirmish game info is required)
   and requires a local slot or an observer, and `update_victory` returns
   at once when it is false. Recorder replay slot data is modelled by
   `start_replay_game` (replay finding 13).
3. Player type: `Player::initFromDict` uses the saved skirmish sides
   staged by `game_logic::prepare_skirmish_game_sides`. An occupied slot's
   side with `playerIsSkirmish` true becomes a skirmish computer only when
   one of those saved sides has its player template; with none it is
   forced human, as on a direct `PlayerList::new_game` without skirmish
   preparation. A side without the mark is human when `playerIsHuman` is
   true, else a campaign computer. `prepare_skirmish_game_sides` saves the
   sides, teams and slot dictionaries, and `PlayerList::new_game` runs the
   branch after the caller's `SidesList::validate_sides`; the full
   `startNewGame` is still not integrated, and `start_campaign_game` and
   `start_challenge_game` cover only their single-player branches. Human
   players are preorder when
   `playerIsPreorder` is true. `NewGameContext::force_skirmish_ai` still
   gives every computer a skirmish AI (`AIData`'s `ForceSkirmishAI` is not
   read here); the skirmish helper does not set it.
4. The local player: the last side with `multiplayerIsLocal` true, else,
   without a network, the first human. Failing both, the player at index
   1 is made human and local when there are two sides or more: the list
   is indexed by side count, so that can be a player not in use. In
   practice the observer (below) is human, so a map without a human side
   gives control to the observer: 88 stock maps do.
5. Teams: each team's owner is found by name among the players in use
   (the neutral player otherwise). Names are keyed in the original's order:
   owner, the template's keys, then the team name. A prototype with a name
   already entered is kept in its owner's list but not entered in the
   factory, so lookups find the first. A unit slot counts when its
   maximum is above 0 and its type exists. The home is the last waypoint
   with the name. Missing `teamIsAIRecruitable` is false, and missing
   `teamAggressiveness` is `AI_NORMAL`. Each singleton gets an inactive
   team as its prototype is made (retail activates it; a map-load
   singleton stays inactive here). A team created with
   `teamExecutesActionsOnCreate` records its production condition;
   `create_team` activates the team, and `ai_team::create_inactive_team`
   runs the matching script when the object list has a script engine,
   while map-load creation only records it. A team that is
   not a singleton gets a team when `findTeam` first asks for it.
6. Relationships and default teams, by side: each listed enemy and ally
   found by name (tokens split on spaces, tabs and line breaks), then
   allied with itself and, except for the neutral player, neutral to the
   neutral player. Each player's default team is `team<name>`, activated.
7. The observer: `startNewGame` adds a human `ReplayObserver` side to
   every game (the condition limiting it to replays is commented out),
   after any multiplayer sides and before `validateSides`: the
   `FactionObserver` template (the faction is left out if there is
   none), the first multiplayer color by day and night, start index 0,
   not multiplayer-local, with no allies or enemies, and its singleton
   team `teamReplayObserver`. A full sides list drops the side but keeps
   the team. The original crashes without a multiplayer color. The
   observer template makes the player an observer and dead.
7a. Skirmish sides: `SidesList::prepare_for_mp_or_skirmish` saves every
   side and team, clears the live teams, and removes non-`FactionCivilian`
   sides while more than one remains, keeping the last. It reports whether
   no saved non-civilian side has a script or group.
   `game_logic::prepare_skirmish_game_sides` then, when scripts are needed,
   clears the saved teams and parses and merges the bytes of
   `Data\Scripts\SkirmishScripts.scb` (a missing or malformed file leaves
   them cleared), adds each slot's side and singleton `team<slot>`, and
   stages the saved sides, teams and slot dictionaries. `PlayerList::new_game`
   runs `Player::initFromDict`'s skirmish branch through
   `add_skirmish_player_side` after the caller's `validate_sides`. A
   computer slot takes its skirmish side's scripts, drops the teams it
   owned, copies the skirmish teams with qualified names and script hooks
   and the slot's unqualified owner, adds a qualified default team when
   absent, keeps `playerIsSkirmish`, sets `playerIsHuman` false and its
   start index, and changes only its display name to the qualified name;
   its `m_playerNameKey` stays the slot's unqualified `playerName`. It does
   not set `ForceSkirmishAI`. A human slot, or a skirmish-marked slot with
   no matching skirmish side, is made human and, when a Civilian side
   exists, takes its scripts, which are consumed. `ScriptList::duplicate_and_qualify`
   deep copies and appends the qualifier to script and group names and to
   `SCRIPT`, `TEAM` (except `<This Team>`), `COUNTER`, `FLAG` and
   `SCRIPT_SUBROUTINE` parameters; `SIDE` changes only when its qualified
   spelling equals the template player's qualified name, and then to the
   slot's unqualified `playerName`. The standard file's
   `PlayerScriptsList` lists are matched to the saved sides by `playerName`
   (unknown names dropped), `ScriptsPlayers` version 2 and later reads
   `readDicts`, a name count and the names, each followed by a discarded
   dictionary when `readDicts` is nonzero, and `ScriptTeams` keeps only
   teams owned by a saved side; the merge replaces the saved teams with
   those and gives each list to the first matching side.
   `startNewGame` does not call these helpers yet; `PlayerList::new_game`
   does apply the staged branch, so a skirmish-marked occupied slot whose
   saved side matched becomes the skirmish AI and teams owned by its
   unqualified name resolve to that player, not neutral. A marked side
   with no match is made human. The slot's unqualified `team<slot>` default
   team is removed and not re-added; the qualified default team is added
   when absent. `Player::initFromDict` reads the slot's
   `skirmishDifficulty` into the skirmish AI's difficulty
   (`reference/ea-Player.cpp:908-917,1551-1558`), and
   `Player::getPlayerDifficulty` returns it, or normal where retail reads
   the script engine's global difficulty.
7b. Challenge campaign relationships: `PlayerList::apply_challenge_relationships`
   runs `startNewGame`'s challenge block after `newMap`. With a `ThePlayer`
   player in use, each other player's default team is tested through
   `Player::getRelationship` (a team override first, then the controlling
   player's override, else neutral); every enemy found becomes a mutual enemy
   of the local player in player order, while allies and neutrals are left
   alone and the source player is skipped. Without one, the local player is
   allied with itself and mutual enemies with every player in use except the
   neutral player and the player named `PlyrCivilian`, which are neutral; both
   directions are written in player order. A local player not in use is a
   no-op, where retail asserts and would crash. `GameLogic::startNewGame` is
   not integrated yet.
7c. Challenge start (`game_logic::start_challenge_game`): a challenge's
   only occupied slot is the local human general, so retail does not run
   `prepareForMP_or_Skirmish`. The helper adds the slot's side and
   singleton `team<playerName>` after the map's sides, then the replay
   observer, validation, team reset and `PlayerList::new_game`, and
   creates the script engine with `VICTORY_NOBUILDINGS`; the caller places
   objects and applies the challenge relationships. The map's authored
   sides and unqualified teams therefore stay as loaded, so an opponent's
   `originalOwner` team resolves to that opponent rather than the neutral
   player. It is not wired into production `startNewGame`.
8. Placing map objects (a new game, not a saved one), after the terrain
   logic's `newMap`: objects with a road or bridge point flag, or without
   a template, are skipped. A first pass makes the bridges and the pieces
   to walk on top of walls, on the neutral player's default team. The
   second pass renames `AmericaTankLeopard` and `AmericaVehicleHumVee`
   (`handleNameChange`) and looks their templates up again, then skips
   bridge-like objects, and shrubbery without `UseTrees`. Optimized trees
   become client drawables only; props, and fluff (cleared by building,
   with no fence width) when it is forced to props, go to the terrain
   visual. Everything else is a logic object on the team its
   `originalOwner` names (`validateTeam`: `findTeam`, which creates the
   first team of a prototype that is not a singleton, else the neutral
   default team), which is activated. Each lands at its height plus the
   ground's, its angle normalized again. Fluff is forced to props unless
   the static LOD is high (or custom with volumetric shadows), and always
   in multiplayer recordings, as are trees; these are options here.
   Bridges and logic objects are made as each is reached (so their name
   keys interleave with `validateTeam`'s), take the angle and then the
   position, and the team asked for is activated after its object is
   made. Before the first pass, the terrain logic's `newMap` adds the
   terrain's bridges (`addBridgeToLogic`): each `Bridge` takes its
   corners' bounds and makes a `GenericBridge` object (with no team, so
   the neutral player's default), put at the middle of its first left
   and last right corners, given the first point's map properties, and
   turned toward the to side (its left edge's `Coord2D::toAngle`, an
   arc cosine); its towers are not made. The pathfinder gives each the
   first unused layer above the ground (`addBridge`; the ground once 14
   are taken). The bridges then take their objects' damage states
   (`updateBridgeDamageStates`); one made rubble is an error. The
   pathfinding layer of objects (all stay on the ground, including any
   on a bridge), and registering landmark bridges and wall pieces with
   the terrain and the pathfinder are not ported yet.
8a. Initial network buildings and units (a new game, not a saved one):
   after map-object placement and before the initial partition update and
   `PlayerList::newMap`, each supplied occupied slot resolves
   `Player_<startPos+1>_Start` and `Player_<startPos+1>_Rally` by exact
   name. `placeObjectAtPosition` makes the template on the player's default
   team at the start waypoint's ground height, facing its template's
   `PlacementViewAngle`; its create modules run `onBuildComplete`, its team
   is activated, and its footprint enters the pathfinder. A non-immobile
   object with an AI also takes an adjusted destination, and the caller's
   position moves with it. `onStructureConstructionComplete` remakes the
   footprint, counts the building's power for its controlling player and
   tells the AI (scores, EVA and UI are not logic). A missing start
   waypoint, an empty `StartingBuilding`, or a missing starting-building
   template places nothing; the last is a deliberate port no-op where the
   original asserts and throws. A missing rally waypoint uses the command
   center's position less half its bounding-sphere radius on Y. Up to
   `MAX_MP_STARTING_UNITS` nonempty `StartingUnitN` names are placed there
   with `PartitionManager::findPositionAround` between 0.7 and 1.3
   bounding-sphere radii, one logic random start angle, and a partition
   update before each search; a missing unit template places nothing for
   that unit (also a port no-op where the original asserts and throws).
   An off-map ring candidate is rejected as in `tryPosition`;
   only an off-map search center is returned unchanged. `NetworkStartSlot`
   and `place_network_buildings` expose the ordered loop over occupied
   slots; the caller supplies placeable, non-observer slots.
   `place_challenge_network_buildings` additionally skips a slot whose
   player template names a challenge general whose `StartsEnabled` is
   false, matching the case-insensitive lookup; a template no persona
   names is placeable, and an out-of-range template index is `InvalidData`
   instead of the original's null dereference. Old factions remain the
   caller's filter. The general `GameLogic::startNewGame` call site is not
   wired yet; the headless gate and scenario core call the per-player
   helper, and production does not call the challenge helper.
8b. Script sides and players: `ScriptEngine::new_map_for_players` resolves
   each side's `playerName` through `PlayerList::find_player_with_name_key`.
   This is a deliberate compatibility deviation from retail, which sets
   `m_currentPlayer = ThePlayerList->getNthPlayer(i)` by side index
   (`reference/ea-ScriptEngine.cpp:5577-5580`). Retail puts the neutral
   player at index 0 and skips the neutral side, but a skirmish start leaves
   the live sides as civilian, slot sides, observer and neutral, so side
   and player indexes diverge. The name lookup keeps `<This Player>` and
   player-parameter actions on the side's named player; a side with no
   matching player runs with no current player. Side order, script, action,
   condition and random-draw order are unchanged. `script_engine::new_map`
   keeps retail's side-index mapping for callers whose sides are built in
   player order. The headless gate and scenario core use
   `new_map_for_players`; `game_logic::start_campaign_game` creates the
   campaign branch's engine with it, but production
   `GameLogic::startNewGame` does not call that helper yet, so production
   does not use the side-to-player mapping.
8c. Challenge script names (`ThePlayer`, `teamThePlayer`): when the
   current campaign is a challenge, `ThePlayer` resolves to the local
   player and `teamThePlayer` to that player's default team; the enemy
   fallback skips a human whose player name key is `ThePlayer`. Without
   the flag both stay ordinary names. The fallback keeps the original
   loop's quirk: a skipped `ThePlayer` that is the last player is still
   returned. `new_map_for_campaign` carries the caller's
   `Campaign::is_challenge_campaign`; production does not call it yet.
9. The community tree matches these, except that `createInactiveTeam`
   returns null where EA's throws, and its `newGame` also assigns slot
   indices from the game info.

On a Steam 1.04 installation, a campaign-style new game on every stock map
(after `GameData.ini`, `Science.ini`, `Multiplayer.ini` and
`PlayerTemplate.ini`, with the observer added) makes 1,901 players (365
human) and 7,975 team prototypes, as many as the maps have sides and teams
plus the observer's, with 2,586 teams; every player in use has a default
team. With every startup INI file loaded and fluff left as objects, placement makes 229 bridges,
92,594 trees, 73 props and 91,351 logic objects, every one with a team:
9,323 of them on the neutral player's default team. 139 of the 91,580
objects made are a build variation of the template the map names.
Before them the terrain's 219 bridges each make a `GenericBridge`.

## Findings on making objects

Sources: `ThingFactory::newObject`, the `Object` constructor,
`Object::initObject`, `onVeterancyLevelChanged` and `setTeam`
(`Object.cpp`), `ExperienceTracker`, the create modules,
`Player::becomingTeamMember` and `getProductionVeterancyLevel`, and
`GameLogic`'s object IDs and list, in both pinned trees (see
`reference/logic.json` and `reference/game_data.json`).

1. A template with build variations is replaced by one picked with
   `GameLogicRandomValue(0, count - 1)`; a pick naming no template keeps
   the template asked for.
2. IDs start at 1 (`GameLogic::reset`) and are allocated before the
   modules; the counter wraps as an unsigned int. `registerObject`
   prepends each object to the object list, so the original walks its
   objects newest first.
3. `setTeam`: no team means the neutral player's default team, and so
   does the team of an inactive (observer or dead) player. The object is
   prepended to the team's members, and its original team name is the
   team prototype's name. Joining a team of any player but the neutral
   one looks for an `AutoDepositUpdate` (allocating that name key) in the
   module array, which is allocated but not yet filled: the original
   reads whatever the allocator left there. The port finds no module.
4. Helper modules come before the template's behavior modules, in this
   order: the special model condition helper on every object; the status
   damage and subdual damage helpers unless a module is named
   `InactiveBody` (case-sensitive); the repulsor helper when `AIData`
   enables repulsors and the template is `CAN_BE_REPULSED`; the defection
   helper unless it is `SHRUBBERY`; and the weapon status, firing tracker
   and temporary weapon bonus helpers when any weapon set slot names a
   weapon (`Weapon = PRIMARY None` names none). Each helper's tag is a
   static name key made on first use, as is `PhysicsBehavior` after the
   first behavior module.
5. Vision range and shroud clearing range come from the template, a
   shroud clearing range of -1 (the default) taking the vision range.
   Construction is complete (-1), the layer is the ground, and the
   occlusion delay counts from the current frame.
6. The experience tracker starts at the level the controlling player
   produces the template at (looked up by its name key, which allocates
   it), with that level's required experience; regular otherwise.
   `initObject` turns on difficulty bonuses, which only change single
   player objects.
7. Update scheduling. An update module's priority is its next call frame
   shifted up two bits with its phase below (initial, physics, normal,
   final); the frame is capped at `UPDATE_SLEEP_FOREVER` (0x3fffffff).
   `setWakeFrame(delay)` asks for frame `now + delay`. While the object
   is being made (not yet in the object list) it only stores the frame,
   and does nothing when the frame is unchanged, or when a module awake
   this frame (after frame 0) asks for the next one. The phase stored is
   that of the class whose code is running: C++ dispatches virtual calls
   in a constructor to the class being constructed, so a base class
   constructor stores its own phase. AI modules (`AIUpdateInterface` and
   the 14 registered modules derived from it, including
   `FlightDeckBehavior`) update in the initial phase, `PhysicsBehavior`
   and `RailroadBehavior` in the physics phase, the firing tracker and
   weapon status helper in the final phase, and the rest in the normal
   phase.
8. The helpers: those derived from `ObjectHelper` sleep forever from its
   constructor, in its normal phase; the status damage, subdual damage
   and temporary weapon bonus helpers repeat that, which changes nothing.
   The weapon status helper then wakes next frame in its own final phase.
   The firing tracker, an `UpdateModule` itself, sleeps forever in its
   final phase.
9. Ported behavior constructors, in module order, after the helpers:
   - `AutoHealBehavior`: an initially active one gives itself its upgrade
     (`giveSelfUpgrade`: upgrade FX, removals, then waking next frame) and
     then sleeps `GameLogicRandomValue(1, HealingDelay)` frames; an
     inactive one sleeps forever.
   - `HordeUpdate`: sleeps `GameLogicRandomValue(1, UpdateRate)` frames,
     remembering the current frame as its last refresh.
   - `StealthDetectorUpdate`: enabled unless `InitiallyDisabled`; an
     enabled one sleeps `GameLogicRandomValue(1, DetectionRate)` frames,
     a disabled one forever.
   - `EnemyNearUpdate` and `CheckpointUpdate`: a scan delay of
     `GameLogicRandomValue(0, ScanDelayTime)` and no wake frame; the
     checkpoint also keeps the object's geometry minor radius.
   - `AIUpdateInterface`, the base of every AI module (the derived
     constructors are not ported): first each turret, main then
     alternate. A turret controlling no weapon slot is invalid data. Its
     angle and pitch start natural, and its state machine enters the
     idle state, which schedules the next idle scan
     `GameLogicRandomValue(MinIdleScanInterval, MaxIdleScanInterval)`
     frames on (both default to 9,999,999, an equal range that still
     draws). The object's AI module is not set yet, so the mood check is
     not reset and the state does not sleep. Then `chooseLocomotorSet`
     makes the normal set's locomotors, in order, each drawing
     `GameLogicRandomValueReal(-PI/6, PI/6)` for its wander angle,
     `(PI/40) * (GameLogicRandomValueReal(0.8, 1.2) / WanderLengthFactor)`
     for its increment and `GameLogicRandomValue(0, 1)` for its direction
     (`PI` is `3.14159265359f`; `PI/6` and `PI/40` are the same floats
     whether folded in single or double precision). Limits start at
     `BIGNUM` (99,999), the braking factor at 1, and the donut timer
     75 frames on. The set gathers its locomotors' surfaces and whether
     any is downhill only. The set is chosen when the template's AI data
     has a normal set at all: the parser's emptiness check uses the
     map's `operator[]`, which makes an entry, so a set of only `None` is
     chosen though empty, while no set leaves the set invalid. Last, the
     module wakes next frame in the initial phase (`SLEEPY_AI`).
     Choosing the current locomotor asks the pathfinder about the cell
     at the origin, where the object still is, and is not ported.
   - `MobMemberSlavedUpdate`: waits `GameLogicRandomValue(0, 20)` frames,
     then draws a personal color, red, green and blue each
     `GameLogicRandomValueReal(0.2, 0.4)` (the drawable no longer uses
     it).
   - `ParachuteContain`: pitch and roll rates of
     `GameLogicRandomValueReal(-max, max)` for `PitchRateMax` and
     `RollRateMax`, and the object becomes `PARACHUTING`. Its
     container part is ported: it holds a rider, releases it with
     `ALLOW_TO_FALL` and a zero-force wake, and on death drops it with
     `IS_IN_FREEFALL`. On release, a skirmish AI's rider hunts; another
     player's rider leaves through the exit of the building that
     produced its transport when that exit uses the spawn rally point,
     and otherwise idles, before the water and impassable deaths.
   - `EMPUpdate`: its die and fade frames are the current frame plus
     `Lifetime` and `StartFadeTime`, converted through a float
     (`REAL_TO_UNSIGNEDINT`: truncated, then rounded), so sums beyond
     2^24 lose precision; then a target scale of
     `GameLogicRandomValueReal(TargetScaleMin, TargetScaleMax)`, and the
     object's orientation becomes `GameLogicRandomValueReal(-PI, PI)`,
     normalized. Its update logic (`properties::update_emp`) runs the
     disable attack at `tint_env_play_frame` and kills the pulse at
     `die_frame`, and the frame loop dispatches it. `OpenContain` and
     `MobNexusContain` still stop by name; their update state is not
     modelled. `ProneUpdate` is dispatched (below). The attack treats only
     the fourteen `KINDOFMASK_FS` kinds as faction structures, so
     `FS_POWER` is spared;
     airborne non-`EMP_HARDENED` aircraft are killed. A
     `DisableFXParticleSystem` block consumes the original's logic-random
     footprint, height and initial-delay draws even though the client
     particles are not created. The drawable's scale, tint and color
     flash are client effects.
   - `LifetimeUpdate` and `DeletionUpdate` draw indirectly, through
     `calcSleepDelay`: a delay of `GameLogicRandomValue(MinLifetime,
     MaxLifetime)`, at least 1, which is both the wake delay and the die
     frame. A hulk's lifetime override applies only once a script sets
     it.
   - `StealthUpdate`: never wakes if `GrantedBySpecialPower`, otherwise
     next frame; innate stealth makes the object `CAN_STEALTH`. Its pulse
     phase is a client random value, not drawn from the logic stream.
   - `FireWeaponWhenDamagedBehavior`: an initially active one gives itself
     its upgrade (next frame), then wakes next frame if it has a
     continuous weapon and otherwise never. Its weapons are not modelled.
   - `BaseRegenerateUpdate`: never wakes when `GameData`'s
     `BaseRegenHealthPercentPerSecond` is 0, otherwise next frame.
   - `MinefieldBehavior` wakes next frame and makes the object
     `NO_ATTACK_FROM_AI`; its state (the regeneration and virtual mines
     from its data, and its scoot state and immunity list) is ported, and
     `GenerateMinefieldBehavior`'s (no target, nothing generated), which
     sets no wake frame.
   - Constructors that set only a wake frame. Next frame:
     `BunkerBusterBehavior`, `CountermeasuresBehavior`,
     `ParkingPlaceBehavior`, `PilotFindVehicleUpdate`,
     `PointDefenseLaserUpdate`, `PropagandaTowerBehavior`,
     `SmartBombTargetHomingUpdate`, `TechBuildingBehavior` and
     `WeaponBonusUpdate`. Never: `CommandButtonHuntUpdate`, the default,
     spawn point and supply center production exits, `FireSpreadUpdate`,
     `FlammableUpdate`, `NeutronBlastBehavior`, `PoisonedBehavior`,
     `PowerPlantUpdate`, `RadiusDecalUpdate`, `SpecialAbilityUpdate`,
     `SpyVisionUpdate`, `StickyBombUpdate`, `StructureCollapseUpdate`,
     `SupplyWarehouseCripplingBehavior`,
     `ToppleUpdate` (upright), and `SlowDeathBehavior` with the four
     derived from it (each rejecting a `ProbabilityModifier` below 1).
     Their own state is not modelled, except `SpyVisionUpdate`'s (below).
   - `GrantStealthBehavior` keeps its scan radius, starting at
     `StartRadius`, and wakes next frame; `OverchargeBehavior` starts
     inactive and asleep; `ProneUpdate` starts at zero prone frames and
     updates every frame; `SpyVisionUpdate` starts inactive and asleep,
     keeping its deactivation and disable frames; a
     `TempWeaponBonusHelper` starts with no condition and asleep. Their
     state is in `ModuleState` and is not serialized.
   - Those five modules update through the frame loop: GrantStealth grows
     its radius by `RadiusGrowRate` to `FinalRadius`, grants permanent
     stealth to living allies of its KindOf on the same map status, and
     destroys itself on the final scan; `WeaponBonusUpdate` every
     `BonusDelay` gives matching living allies in range and their contained
     objects its condition for `BonusDuration`, which the helper then
     clears; `OverchargeBehavior` drains its health per frame while active
     and turns off below its threshold, though nothing activates it yet;
     and `ProneUpdate` counts
     down and clears `PRONE` and `NO_ATTACK` at zero, while `goProne`
     sets the countdown to `Int(frames + actual damage dealt *
     DamageToFramesRatio)` and starts the effects on the transition;
     `SpyVisionUpdate` turns its marks off at the deactivation frame, or
     runs the self-powered duration and interval cycle, and wakes again
     from a disable.
    - `StructureToppleUpdate`: sleeps forever while standing; it keeps its
      standing topple state and the building height taken from the
      constructor's geometry until its death starts the fall, after which
      its falling update runs every frame until it sleeps forever.
   - `PhysicsBehavior` wakes next frame in the physics phase
     (`SLEEPY_PHYSICS` is defined).

   A delay below the lower bound makes an empty integer range, which
   returns the upper bound without drawing.
10. `onObjectCreated`, for each module in order once all are made and
    the experience tracker is set, still in the constructor. An AI module
    makes its state machine (each derived machine keeps the base's
    first state, `AI_IDLE`, as its default) and enters the idle state,
    which draws `GameLogicRandomValue(0, IDLE_COUNTDOWN_DELAY)` (60) as
    its sleep offset and resets the mood check of the object's AI module,
    the last one made, to now plus `ForceIdleMSEC`. A `JetAIUpdate` then
    chooses its `SET_TAXIING` locomotors, if named, which clears the set
    and draws for each locomotor again. On the stock maps every AI
    module enters the idle state and no jet has a taxiing set.
11. `registerObject`, at the end of the constructor, before `onCreate`:
    the object joins the front of the object list and the lookup table,
    and each update module, helpers first, is pushed onto the sleepy
    update heap. A module still at frame 0 (it set no wake frame) wakes
    on the current frame, or frame 1 on frame 0, in the phase of the
    module it is. `pushSleepyUpdate` appends and swaps up while the
    parent's priority is greater (strictly), so equal priorities keep
    the order they arrive in, as the original's heap does.
12. After the constructor, `newObject` runs each create module's
    `onCreate`, then `initObject`, which runs the upgrade modules
    (`updateUpgradeModules`): unless under construction or destroyed,
    each upgrade module not yet executed tries the controlling player's
    completed upgrades with the object's. `wouldUpgrade` needs
    activation conditions (`TriggeredBy`) and a non-empty key, all of
    them met with `RequiresAllTriggers` and any otherwise, and no
    `ConflictsWith`; so with no upgrades complete, nothing upgrades.
    Each module computes its masks the first time it is asked, which is
    here for every upgrade module: a name that is no upgrade throws
    (`None` or an empty name dereferences null). Upgrading
    (`giveSelfUpgrade`) plays the upgrade FX (a client effect), removes
    `RemovesUpgrades` from the object (resetting the modules they
    trigger, effects kept), runs `upgradeImplementation`, then marks the
    module executed. Ported implementations: `AutoHealBehavior`,
    `CountermeasuresBehavior` and `FireWeaponWhenDamagedBehavior` wake
    next frame (a listed module's new priority rebalances the heap up,
    then down, the first child winning ties); `CostModifierUpgrade` adds
    a kind-of cost change to the player (an equal one is counted again);
    `RadarUpgrade` adds a radar to the player (its "radar online" sound
    needs a frame after the first) and extends the object's first
    `RadarUpdate`, done at now plus `RadarExtendTime`, a float sum
    truncated; `CommandSetUpgrade` sets the command set override, the
    alternate when `TriggerAlt` is complete for the player or the
    object; `WeaponSetUpgrade` sets the `PLAYER_UPGRADE` weapon set flag
    (the weapon set still loads lazily, where retail's `setWeaponSetFlag`
    updates it at once); `WeaponBonusUpgrade` sets the
    `PLAYER_UPGRADE` weapon bonus condition (bit 5) through the shared
    condition setter, so an actual change rescans the weapon set's reload
    timing;
    `ObjectCreationUpgrade` runs its `UpgradeObject` list through
    `ObjectCreationList::create` with the upgraded object as the primary
    and no secondary, so the list starts from that object's transform on
    its controlling player's default team, and a missing list does
    nothing;
    `LocomotorSetUpgrade` upgrades the locomotors of the object's AI
    module (the last), which, in its normal set, chooses it again: the
    upgraded normal set, if the template names one, drawing for each
    locomotor. `MaxHealthUpgrade` adds its `AddMaxHealth` to the body's
    maximum and initial health, with `SAME_CURRENTHEALTH`,
    `PRESERVE_RATIO` or `ADD_CURRENT_HEALTH_TOO` (the enum's
    `FULLY_HEAL` is handled too, though INI's three-name table does not
    name it). `GrantScienceUpgrade` resolves its `GrantScience` name (an
    empty name is `SCIENCE_INVALID`) and grants it to the controlling
    player only when the science exists and is `IsGrantable`, through
    `Player::addScience`'s duplicate check, script notice and
    special-power wake; an unknown or non-grantable name does nothing.
    `StatusBitsUpgrade` applies `StatusToSet` and then clears
    `StatusToClear` through `Object::setStatus`'s side effects: a change
    touching `STEALTHED`, `DETECTED` or `DISGUISED` on an object with
    positive `ShroudRevealToAllRange` maintains its partition cell, and a
    change of `UNDER_CONSTRUCTION` kills enemy mines and destroys other
    mines where the object stands before marking its partition data
    dirty. The repulsor helper's sleep is not modelled.
    `ActiveShroudUpgrade` sets `NewShroudRange` and immediately maintains
    the object's partition cell, so it shrouds where it stands.
13. `GrantUpgradeCreate`: `onCreate` grants only if `ExemptStatus` has
    `UNDER_CONSTRUCTION` and the object is not under construction;
    `onBuildComplete`, once, grants regardless. A player upgrade joins
    the front of the player's list and, complete, runs the upgrade
    modules of every object on every team of the player's prototypes
    (`onUpgradeCompleted`); an object upgrade is given to the object
    (`giveUpgrade`), which runs its upgrade modules. The second pass of
    map objects runs every create module's `onBuildComplete` after
    positioning the object and applying its map properties (its layer
    is not ported), as if built; bridges do not.
14. Veterancy (`ExperienceTracker`, `VeterancyGainCreate`): the
    constructor sets the level the player produces the template at
    (`setVeterancyLevel`, before `onObjectCreated`), and
    `VeterancyGainCreate::onCreate` raises it (`setMinVeterancyLevel`,
    never lowering) when the controlling player has `ScienceRequired`
    (or none is named) and the object is trainable. A new level brings
    its minimum experience and runs `onVeterancyLevelChanged`: the
    upgrade modules run, the level's `Upgrade_Veterancy_` upgrade is
    given to the object (earlier levels' upgrades are kept), and the
    level's weapon set flag is set with an immediate `updateWeaponSet`, then
    the level's weapon bonus conditions are set or cleared in level order,
    each actual change rescanning the weapon set's reload timing. The body
    responds (below); the promotion animation and
    sound are client effects (the sound is not logical).
15. Bodies: the object's body is the last body module made. An
    `ActiveBody` (and `StructureBody`, `HighlanderBody`,
    `HiveStructureBody` and `UndeadBody`, which differ only in taking
    damage) starts at the data's initial health of its maximum, in the
    damage state of their ratio: above `UnitDamagedThreshold` pristine,
    above `UnitReallyDamagedThreshold` damaged, above 0 really damaged,
    otherwise rubble (as is 0 of 0). A structure turned to rubble, even
    in its constructor, drops its geometry to its rubble height (the
    default when not positive: a sphere's radius, otherwise its height)
    and stops colliding. Changing the health caps it to the maximum and
    0 (an `ImmortalBody` keeps 1), sets the damage state again and marks
    the object effectively dead at 0. `setMaxHealth` sets the initial
    health too; the health is changed as asked (a veterancy change keeps
    its ratio) and clipped. A veterancy change scales the maximum by the
    ratio of the levels' `HealthBonus` values and replaces the level's
    armor set flag. An `InactiveBody` has no health, ignores these, and
    marks the object effectively dead in its constructor. It passes
    `DAMAGE_HEALING` received through `attemptDamage` to `attemptHealing`,
    which has no health to raise: there is no health change, no damage or
    healing module callback, and no damage FX; `DAMAGE_UNRESISTABLE` still
    runs its die modules exactly once.
16. Map properties (`updateObjValuesFromMapProperties`), after
    positioning bridges and objects: the script name; `objectMaxHPs`
    (unless negative) as the body's maximum, keeping the current health;
    `objectInitialHealth` as a percentage of the initial health; a
    trainable object's `objectVeterancy`; the AI module's attitude (which
    the object's constructor first takes from its team's
    `teamAggressiveness`; the team's attack priority, a script engine
    list, is not ported) and recruitability; selectability, set if it differs from what
    `isSelectable` says; the script status bits, where disabling or
    unpowering the object disables it (until `FOREVER`) and clearing the
    bit clears that disabledness, as scripts do;
    indestructibility (a bridge's towers are not made yet); the vision
    and shroud clearing ranges, negative ones made 0; then the upgrades
    named by `objectGrantUpgrade0`, `1` and on (each key allocated as it
    is asked for), given to the object until a key is missing or names
    nothing, unknown names skipped. The first disabledness runs
    `onDisabledEdge`, where an upgraded `RadarUpgrade` takes its radar
    from the player (and a producer's power and a dozer's task would
    change; not ported). `setDisabledUntil(type, frame)` records any frame:
    the mask bit is set only while that frame is in the future, a newly set
    type other than held pauses every special-power countdown only on that
    type's disabled edge, and the same frame is passed to the container's
    `friend_getRider` (an Overlord's or rider-change bike's first rider, a
    Helix's portable structure) and, after an `aiIdle`, to a
    `SPAWNS_ARE_THE_WEAPONS` object's live slaves; clearing it unpauses,
    clears the first rider when the old frame was `FOREVER`, and clears
    the slaves. The first disabledness runs `onDisabledEdge`, even when
    the frame has already passed. A stopping distance
    needs the current locomotor, which the pathfinder chooses, and is
    not ported; the stock maps give only 0, which is ignored as below
    0.5. Time of day, weather and ambient sound are drawable effects.
17. The community tree matches these, except that it announces the new
    object (making its drawable) at the end of the constructor rather
    than in `initObject`, and no longer makes `AutoHealBehavior`'s radius
    particle system in its constructor (a client effect either way). Its
    veterancy changes skip dead objects (every `InactiveBody`) only
    outside retail CRC builds, as does adjusting power while under
    construction; its tracker keeps the template's trainable flag, set
    as it is made; and keeping the health ratio divides safely (0 for a
    maximum of 0). Containers also count their heroes, refuse riders
    once destroyed, and outside retail CRC builds place riders after
    `onContaining` rather than before.
18. Initial payloads (`OverlordContain::onObjectCreated`): in its turn
    among the modules' `onObjectCreated`, the overlord makes each payload
    template that exists, in order, on its own team, as a whole new
    object: its ID, constructor (with its draws), registration, `onCreate`
    and upgrades all come before the rest of the container's
    `onObjectCreated` and its registration, so the payload joins the
    object list and the update heap first. The container takes a payload
    (`TransportContain::isValidContainerFor`, its capacity checked) of an
    allowed and not forbidden kind, of a relationship it lets in (the
    rider's player's view of the container's: none is neutral), of the
    same controlling player, transportable, and fitting its free slots;
    one it cannot take stays where it was made. Taking it (`addToContain`,
    with the load sounds off): the rider joins the list, the entering
    player's bit is kept, an enclosed rider (all a transport's, all but
    an overlord's first) leaves the world (`addOrRemoveObjFromWorld`:
    the partition, where only a structure would keep a ghost, and the
    pathfinder's position and goal cells; the container walks its list
    and recursively removes only what it does not enclose, so a
    parachute's rider or an overlord's first rider leaves the world too,
    while an enclosed rider is already out), the riders are redeployed
    (below), the rider is disabled as held (its first disabledness, so
    `onDisabledEdge` runs) and takes its extra slots; with
    `ArmedRidersUpgradeMyWeaponSet` the container takes the
    `PLAYER_UPGRADE` weapon set while an infantry rider has a weapon in
    its set that reaches past contact (its range less a quarter cell at
    least a cell) and does damage (`isDamageWeapon`); a portable
    structure turns on an overlord's redirection to its own container
    and, with `ExperienceSinkForRider`, gives the container its
    experience; then the rider is unselectable, masked if enclosed, and
    contained since this frame, and its look, shroud, value and threat
    are made again (a contained rider does not look). The drawable is
    `LOADED` while it holds riders. Redeploying (`redeployOccupants`, also whenever the
    container moves or turns more than a hundredth, so as a map object is
    placed) looks up the art's fire points again (`FIREPOINT01` onward,
    at most 32, through the container's transform) and puts each rider,
    the last in first, at the next in turn: an enclosed rider at its
    position, an overlord's first rider at its whole transform (whose
    orientation is its z rotation); without fire points, at the
    container's position. With `PassengersInTurret`, each rider instead
    goes to `FIREPOINT01`, `FIREPOINT02`, ... on `TURRET_MAIN`: the bone's
    pristine position is turned about the turret's pristine position by
    the turret's logic angle and put through the container's transform,
    and the rider takes the whole transform (an enclosed rider takes only
    the position); with no fire point, art, AI or bone it goes to the
    container's position. Not ported:
    stealth granted by a stealthed container (none is yet). A combat bike
    and the hero salvager it carries exchange their secondary weapon's
    next-shot stats as the rider enters and leaves
    (`Weapon::transferNextShotStatsFrom`).
    A `TransportContain` makes its payload at its first update (below).
    A `HelixContain` counts its payload as made once created (so
    `TransportContain`'s initial payload never is); at its first update
    it makes each `PayloadTemplateName` on its own team with load sounds
    off and adds it when `isValidContainerFor` (capacity counted) accepts
    it, though no stock Helix names one.
    A `GarrisonContain` makes its `InitialRoster` during
    `onObjectCreated`: the template is resolved once, and each rider is
    made as a whole new object on the controlling player's default team,
    with its constructor and registration before the rest of the
    container's `onObjectCreated`, then put inside when the garrison's
    `isValidContainerFor` accepts it (its capacity checked); a rider it
    refuses stays where it was made, as the original only crashes. A
    count of zero makes none; a non-empty roster naming no template is an
    error, as `ThingFactory::newObject` throws on a null template; no
    default team makes none. A `MobNexusContain` payload is not ported;
    no stock map has one. Once an overlord's first rider is a portable
    structure with its own contain (the Battle Bunker and its general
    variants), `OverlordContain::getRedirectedContain` sends entering,
    capacity, adding, counting, removal, the contained list and its
    iteration, kick-out on capture and deletion to the rider's contain
    (`reference/ea-OverlordContain.cpp:181-199`, `:232-248`,
    `:293-362`, `:436-491`), so infantry ordered onto the overlord ride
    in the bunker and are counted, ordered and evacuated there. Only when
    the bunker itself is destroyed while riding does the port detach it
    from the overlord directly; retail's forwarded `removeFromContain`
    finds nothing to remove there. An `InternetHackContain` that takes a
    rider through an object creation list or a special power runs its
    `onContaining` auto-hack, and the hack order clears a rider's AI
    even when it has no `HackInternetAIUpdate`, as `privateHackInternet`
    does before its lookup fails.
19. Minefields (`GenerateMinefieldBehavior::placeMines`, its upgrade
    implementation): once, with the mine template (the upgraded one once
    upgraded; a missing one places none), around the target (the
    object's position unless given; an object upgraded inside
    `newObject`, before the map pass places it, rings the origin, as on
    one test map). A smart border starts from the object's footprint, or
    a mine's with one mine at the centre when the interior is not
    skipped; always circular makes it a cylinder of its bounding circle.
    A box smart border (unless always circular) is laid along its four
    edges, whose corners come from the object's transform matrix
    including its translation (the original's `pos` argument is unused):
    each edge (`placeMinesAlongLine`) places
    `REAL_TO_INT_CEIL(len / mine diameter)` mines, at least one, from one
    step in through the far end, at ground height and moved by two jitter
    draws. The retail fast ceiling adds one to an exact multiple, so an
    expanded 55 by 25 footprint's 110- and 50-unit edges get 12 and 6
    mines, and each corner is the end of one edge. Every other ring is a
    circle (`placeMinesAroundCircle`: `ceil(2 pi r / mine diameter)` mines,
    at least one, from angle 0 while below `2 pi` less half a step, each
    moved by two jitter draws). The footprint grows by a mine's radius,
    then each ring is followed by growing a mine's diameter, until the
    bounding circle reaches the distance around the object
    (`StandardMinefieldDistance` by default). Each mine
    (`placeMineAt`): the point's highest layer
    (`getHighestLayerForDestination` with its z raised to 99999) gates
    only the underwater and cliff skips: none underwater (the highest
    water area holding the point rounded to whole units, from 0 up,
    above the ground) or on a cliff cell (the cell holding the point,
    clamped) when that layer is the ground, so a bridge or wall at the
    point does not by itself skip the mine; the orientation draw; then
    the structure check, which asks the partition manager for a 3D
    bounding-sphere search 10% past the mine's footprint, shrunk by
    `SkipIfThisMuchUnderStructure` (the central part of its radius), and
    skips the mine if a `KINDOF_STRUCTURE` there would collide with it.
    The partition puts objects in its cells only when it updates, and a
    new game first updates it after all the map objects, so during the
    map pass the search finds nothing and no mine is skipped. The mine is
    made on the default team of the object's controlling player (its
    constructors draw), placed on the ground (it sticks to the slope; the
    tilt is not modelled; its layer is never changed, as the original
    never calls `setLayer`), oriented, given its producer, and scooted
    (`setScootParms`: a mine below its start falls for at least
    `ceil(sqrt(2 dz / |gravity|))` frames; with no time or nowhere to go
    it is put at its end on the ground, otherwise it starts at its
    producer with a speed and deceleration, and wakes every frame), and
    an upgradable field keeps its ID. `MinefieldBehavior`'s constructor
    state is ported, with no detonators at first. Its `onCollide` ignores
    the dead, an exhausted field, immune objects (noting their collide
    time), workers unless they detonate it, relationships it is not set
    off by, and anything while it scoots. An attacking unit clearing
    mines (its current weapon has `WEAPON_ANTI_MINE`) with a goal object
    does not set it off, even against another mine: one not yet immune
    takes a free slot of the three the module keeps and wakes the mine,
    while with all three taken by others nothing is stored and the mine is
    not woken. An attacking unit without both conditions carries on to the
    ordinary rules. A repeat detonator must have moved more than the
    threshold (in 3D) since; a new one is noted, and the mine then fires
    its detonation weapon at the nearest point of its footprint, uses a
    virtual mine, destroys itself when none are left and it does not
    regenerate, otherwise lowers its health to the share left (at least
    `MIN_HEALTH`), masks itself with none left, and runs its creation
    list. A non-smart border-only field lays one ring at the object's
    footprint expanded by `DistanceAroundObject`: along the four edges of a
    box unless `AlwaysCircular`, otherwise a circle of its major radius,
    without first adding a mine's radius. Any other non-smart field expands
    the footprint the same way, turns it into a cylinder of its bounding
    circle when `AlwaysCircular`, and fills it with
    `ceil(MinesPerSquareFoot * area)` points (at least one; a box's area is
    `4 major minor`, otherwise `pi r^2`), each drawn at random within the
    expanded footprint (a circle rejects until inside its radius), skipping
    points inside the object's original footprint and retrying up to 100
    times to keep two mine bounding radii from the mines already made (the
    retail assert then places anyway). The water grid's height is read
    through the terrain; the generation FX remains a client effect. The
    upgrade to the EMP mines is ported (round 028, below). Cos and Sin are
    `cosf` and `sinf` here, as everywhere so far, so the mines' positions
    are provisional.
    The community tree divides the circumference safely (one mine for a
    zero diameter, as the retail arithmetic also gives) and otherwise
    matches.

Every behavior constructor that sets a wake frame is now ported, so the
others leave theirs to registration as the original does. Not ported
yet: the state of the constructors above that set only a wake frame,
and of those that set none (and the particle system, upgrade FX and
removals of a self upgrade in a constructor); the derived AI
constructors other than the dozer's (whose primary machine enters its
idle state, setting the mine clearing weapon set flag), the worker's
(the same primary machine; its worker machine acts as a dozer and its
supply truck machine stays busy, their transitions finding no AI on
the object yet), the supply truck's and the Chinook's (its supply truck
machine busy the same way; a Chinook flying, even on the ground) and
the jet's, including the supply truck's states beyond busy and idle;
the other modules' `onObjectCreated`, `onCreate` and `onBuildComplete`;
and the remaining upgrade implementations (`ReplaceObjectUpgrade`,
`ModelConditionUpgrade`, `SubObjectsUpgrade` and
`PassengersFireUpgrade`), which count as executed without their effects.
On the stock maps those are the drawable's `SubObjectsUpgrade`s.

The logic random draws were audited by following, from every
constructor, `onCreate` and `onObjectCreated` under `GameLogic` and
`Common`, the calls to functions of the same name four levels deep. That
found the lifetime draws above, and the initial rosters and payloads of
`GarrisonContain`, `HelixContain`, `OverlordContain` and
`MobNexusContain`, each a new object with its own draws; on the stock
maps those are the laser turrets of 42 Avenger tanks (`OverlordContain`)
on campaign and test maps, ported above.
Audio events draw from the logic stream only when logical, which only
script actions make them, so the sounds of veterancy changes and sticky
bombs do not. With the minefields' mines, every logic draw a new game
makes as its map objects are made is ported, though the trigonometry
and the float mapping are provisional. Template overrides, power, the partition manager, the pathfinder, the
drawable, battle plans and the single player difficulty bonuses are not
ported either.

On the stock maps, 91,668 objects are made (42 of them payloads, each
contained, and 46 mines of five minefields, on a test map and a
campaign intro, none skipped for water or cliffs) and schedule 636,589
update modules. 178,867 behavior modules are made by ported
constructors (the bodies, and 11,762 AI modules, with 11,420 locomotors
and 3,810 turrets), 171,904 by constructors whose wake frame is ported
but not their state, and 205,013 by constructors not ported yet, which
set no wake frame. 564 upgrade modules have executed once the objects
are built: 248 self upgrades in constructors (auto heals, including the
mines', and fire weapon when damaged), 88 auto heals of elite and
heroic units, 65
`CostModifierUpgrade`s of tech oil refineries, 129 `RadarUpgrade`s of
command centers and radar vans, five each of `GenerateMinefieldBehavior`
and `CommandSetUpgrade`, ten `WeaponSetUpgrade`s, three heroic units'
`LocomotorSetUpgrade`s, and the bomb trucks' seven fire weapon when
dead and four `SubObjectsUpgrade`s. 154 objects start above regular
(66 veterans, 36 elite, 52 heroic), mostly by their map properties;
6,173 have a script name, 197 are disabled by their properties and the
42 payloads as held, and
20,601 are effectively dead (inactive bodies, and those made with no
health).

## Findings on the frame loop

`GameLogic::update` runs, in order: the script engine, the terrain
logic, the CRC on its interval, statistics, the recorder, the command
list, the sleepy update modules, the AI, the build assistant, the
partition manager, the destroy list, the weapon and locomotor stores,
the victory conditions, each disabled object's `checkDisabledStatus`,
and then the next frame. A new game starts inside the first call, on
frame 0, so that frame runs the rest of it; the community tree has the
same order.

`ScriptEngine::update` decrements countdown timers before evaluating
scripts, then runs each side's top-level scripts and active
non-subroutine groups in file order, with each group's scripts in file
order (`reference/ea-ScriptEngine.cpp:5569-5595`, `:7677-7688`). On the
stock skirmish maps this puts `USA Attack Waves1` before `USA Generic
Attack1`: a wave execute script sets `_LAUNCH_ATTACK1` and starts its
one-frame `_TIMER_AWFLAG_TURNOFF` timer, `Reset Attack Flag1` requires
both the set flag and the expired timer
(`reference/ea-ScriptEngine.cpp:6718-6733`), and the generic group
observes the flag later in the same update. The opt-in
`crates/logic/tests/skirmish_attack_wave_launch.rs` runs Winding River
and the stock `Data\Scripts\SkirmishScripts.scb` for 60,000 frames and
asserts wave 4, a `_LAUNCH_ATTACK1` frame with a `USA Attack Enemy Base`
sequence queued, and an AI team in an attack state; a run reports the
first launch at frame 5457, the wave-4 launch at frame 30612 and the
first AI attack state at frame 30618. These are deterministic headless
port observations, not a retail trace.

1. The sleepy update loop (`crates/logic/src/frame.rs`) is ported:
   while the soonest module in the heap is due (its frame not after
   now), it updates unless its object is disabled in a way the module
   does not process (`getDisabledTypesToProcess`: none by default; held
   for the AI modules, countermeasures, auto heal, stealth and stealth
   detection; underpowered for base regeneration; every type for
   physics (and railroads), slow deaths, `OCLUpdate`, poison, propaganda
   towers and the firing tracker, defection, subdual, status damage and
   temporary weapon bonus helpers; subdued, underpowered, EMP and hacked
   for the particle cannon and the spectre gunship's two modules; and a
   production update's own `DisabledTypesToProcess`), in which case it
   waits a frame. Its new frame is now plus the sleep (at least one
   frame), with the module's own phase, and the heap rebalances from
   the top. Registration wakes every module that set no frame on frame 1,
   so frame 0 updates nothing.
2. Module updates ported so far: `TechBuildingBehavior` (the captured
   model condition is a drawable state; it pulses its FX, a client
   effect, while a playable side controls it, and otherwise sleeps
   forever) and `GenerateMinefieldBehavior` (an upgradable field, once
   generated, watches every frame for the object's
   `Upgrade_ChinaEMPMines`, whose lookup makes its name key; replacing
   the mines is an error), and the base `AIUpdateInterface` of an idle
   unit (`crates/logic/src/ai.rs`; the derived AI modules are still
   errors). Its state machine sleeps until `m_sleepTill`; awake, the idle
   state runs. Its first update, for a unit moving on the ground and not
   at the origin, claims the goal cells around the unit
   (`updateGoal`: `getRadiusAndCenter` from the bounding circle, up to
   two cells around, on a cell's middle for an odd count across and its
   corner otherwise, each claimed cell taking a cell info) and, unless
   the locomotor is ultra-accurate, moves the unit onto the goal on
   frames 0 and 1 (the goal's corner is at 0.05 of a cell, a double
   constant rounded to single precision), claiming again from there; an
   object that sticks to the slope stays on the ground, and moving more
   than a hundredth dirties its partition cells. Then a unit that can be
   repulsed looks for a repulsor within its vision range when
   `EnableRepulsors` is on (the partition's closest object query, item
   7; finding one, which moves the unit away, is an error); the crate check never finds one, as the
   original clears the crate's ID before looking it up; and unless
   asleep (a computer player's unit with attitude `AI_SLEEP`, never a
   mob member) or disabled by hacking, EMP, paralysis, being unmanned or
   subdued, the mood target is looked for: none for the dead, a unit
   using an ability or one not acquiring enemies while idle (no team
   has a common target as a game starts), none before the next mood
   check, and at it the search, with its random offset for the next (see below).
   The state sleeps `IDLE_COUNTDOWN_DELAY` (60 frames) plus its random
   offset, or until the next mood check if sooner, keeping the offset.
   Then each turret (main, then alternate) unless the unit is dead or
   disabled as above: one asleep until a later frame waits; a disabled
      turret sleeps forever; otherwise (or recentering) its state machine,
   unless asleep, updates the state, and on its success or failure
   enters the next in the same frame, a sleeping result sleeping the
   machine and the turret, any other running it next frame. Idle, it
   looks for the mood target as the unit does and sleeps until the
   sooner of the next mood check and the idle scan; at the scan it
   fails to the scan state, which draws a float angle between the scan
   angles and a coin flip for its side (with no scan angles it is done
   at once); scanning, and recentering, the turret turns at half its
   rate (snapping within a turn) toward the angle from its natural one,
   and the natural pitch if it pitches, not while under construction,
   until exactly there; it holds for its recenter time, looking for the
   mood target, recenters, and enters idle again, resetting the AI's
   mood check and drawing its next scan. A turret that turns makes its
   object's container redeploy its occupants; its
   rotating condition and sounds are the client's. The
   locomotor (an immobile object sleeps forever) is chosen again for the
   cell under the unit, keeping the current one when none fits, and a
   newly chosen one loses its precise height, no-slowdown and
   ultra-accurate flags; it sets physics' extra friction (plus 0.5 if
   ultra-accurate), airborne friction and sticking to the ground, then
   holds the position: legs, climbers, wheels, motorcycles and treads
   need no further calls; every other appearance needs calling every
   frame, a motive one outside thrust, hover and wings having its
   velocity scrubbed, thrust moving toward the held point at its least
   speed, hover braking a motive object moving across the ground, and
   wings circling a motive object above the terrain.
   A surface-relative or absolute height behavior then lifts the unit
   toward its preferred height (over the water or ground, or over 0;
   the held height if precise), damped: the lift (`calcLiftToUseAtPt`,
   the damaged lift from the movement penalty damage state, capped by
   the locomotor's) brakes with gravity going up and the net lift going
   down, keeps to the vertical speed limit, or aims to arrive in a
   frame, clamped to the gross lift (or, ultra-accurate, between its
   negative and three times it); a nonzero lift times the mass is a
   motive force, taken as an acceleration over the mass, waking physics
   and leaving the object motive for 10 frames. The AI updates before
   physics, so physics takes it the same frame. A sea-level behavior
   places the unit at the water's height where the point is underwater,
   else at its layer's clipped height (the ground off a wall or bridge of
   its layer), unless it is held. Fixed surface-relative and fixed
   absolute behaviors place it at the preferred height over the water or
   ground, or at the preferred height. A relative-to-ground-and-buildings
   behavior places it at the preferred height over the ground plus the
   tallest `STRUCTURE` within one unit, measured from bounding spheres in
   the 2D. A highest-layer behavior lifts it over its highest layer at the
   position when on the ground (its own layer otherwise), as the
   surface-relative one does. The sea-level, fixed and highest-layer
   behaviors need calling every frame (the no-motive-force one does not),
   as does any behavior outside the named ones, which only needs calling;
   the sea-level and fixed ones place the position directly, never with a
   motive force. The
   unit is an airborne target above its locomotor's targeting height.
   The module sleeps the least of its parts: forever once the locomotor
   needs nothing. `PhysicsBehavior` updates an object at rest or falling:
   gravity, friction, integrating velocity (a
   magnitude below 0.001 is zero) and position, then the ground: below
   it, the object is put on it and its fall speed taken back, never
   upward. A jet on a carrier's deck (with its deck height status)
   stands on the deck: its ground is the producer's landing deck height
   offset higher (`getCarrierDeckHeight`, from its first parking place
   behavior), and taxiing there it has friction as on the ground. The
   locomotor takes the same offset off its height above the surface.
   Landing from the air, an object tilted to the terrain's slope when it
   was placed or turned (physics moves its already aligned transform and
   writes it back with its tilt kept, never aligning it again under the
   new position), stun relief and a bounce's stunned destruction, and a
   weapon shock wave's tapered force, random spin and stun are ported.
   The spin moves each rate by its shock maximum times a whole -1, 0 or
   1 drawn from `GameLogicRandomValue(-1.0f, 1.0f)`, whose float
   arguments truncate to that integer entry. It sleeps forever with no velocity,
   motive force, rotation or overlap on the ground. The transform is
   set again from the rotation (its angle the double precision `atan2`
   of the matrix, rounded to single), and moving or turning more than a
   hundredth dirties the partition cells (a container with occupants is
   an error). `GarrisonContain` and `HealContain` update every frame;
   their `OpenContain` part counts down its door (when it runs out the
   drawable's `DOOR_1_OPENING` becomes `DOOR_1_CLOSING`), has no one
   waiting to enter or exit, and a model condition change redeploys only occupants
   (the station points they would take come from the art's bones). A
   garrison with `HealObjects` heals each rider by
   `maxHealth / TimeForFullHeal` a frame from no source, or by its maximum
   once `frame - containedByFrame >= TimeForFullHeal`; a `MobileGarrison`
   whose object is mobile (`!IMMOBILE` and not disabled) moves each rider
   to its position. The
   supply docks (`SupplyWarehouseDockUpdate` and
   `SupplyCenterDockUpdate`) update every frame, letting in the first
   docker to reach an approach position unless crippled; docking is
   ported, and a flyer without an entry bone recenters on the dock for
   its move in. Docking enters through the base
   `AIUpdateInterface::privateDock` for every mobile unit, jets included:
   `JetAIUpdate::aiDoCommand` has no dock case, so a parked jet may take
   off first and then docks through `AI_DOCK`. `AIDockState::onEnter`
   ignores the dock as an obstacle, and the approach clears that once it
   reserves a place. A supply truck's or worker's player dock is remembered
   even when the object is immobile or disabled, because their
   `privateDock` sets it after the base class returns. A
   `RailedTransportDockUpdate` updates as a no-op every frame: nothing
   docks at it yet. A `RepairDockUpdate` is a dock that units reach
   through `aiGetRepaired` (note 167). A Chinook's repair airfield instead
   uses `aiGetRepaired` and a parking place (below). `AICMD_DOCK` has no
   command dispatch in the port yet. Only a really damaged `SupplyWarehouseCripplingBehavior`
   cripples its
   warehouse's dock; the flag clears when the body leaves
   `BODY_REALLYDAMAGED`. `AutoDepositUpdate` updates every
   frame: from its deposit frame (made at construction from
   `DepositTiming`) it sets the next and, the first time, allows the
   capture bonus; a complete object of a player other than the neutral
   one then deposits its amount plus the boost, and the score keeper
   counts the amount alone. The boost's upgrade is a function `static`
   in the original: the first pair ever reached is looked up once, and
   every pair of every module then compares that upgrade, giving its own
   boost (the port keeps it for the object list, the original for the
   process). The deposit sound, the academy's income record (user
   interface advice) and the floating text are not modelled.
   `BaseRegenerateUpdate` waits out construction and sleeps forever once
   sold or at full health; a damaged structure heals three frames' share
   of `GameData`'s regeneration percent of its maximum health every three
   frames. A hit that lowers its health while
   `BaseRegenHealthPercentPerSecond` is positive wakes it after
   `BaseRegenDelay`; a `DAMAGE_HEALING` damage callback sleeps it forever
   (the body's healing path normally calls `onHealing`, so only a module's
   own defensive case reaches `onDamage` with that type).
   `SupplyWarehouseCripplingBehavior` sleeps `SelfHealSupression` after a
   hit that lowers health, then heals `SelfHealAmount` every
   `SelfHealDelay`, and sleeps forever once health reaches the maximum.
   `PropagandaTowerBehavior` waits out construction, sleeps
   forever sold (removing its influence) or effectively dead, and
   removes its influence while disabled other than held or riding in
   something that rides in something. Once its delay has passed since
   its last scan (from frame 0, so not as a game starts), a tower that
   rides in nothing, or rides on an Overlord, scans its allies in range
   (alive, on or off the map as it is, not structures, itself only if it
   affects itself), and those it no longer finds lose their enthusiastic
   and subliminal bonuses. Every frame each object it found that counts
   for the score is made enthusiastic (subliminal too with the tower's
   player's upgrade) if it has a damage weapon, and healed its share of
   the heal percent from the tower as its sole benefactor for the scan
   delay. Its pulse effects are the client's; its influence ends on
   death, capture or deletion. The
   weapon status helper sets the drawable's firing conditions every
   frame (client state); reading a weapon's clip for the drawable also
   refreshes its status, left for the weapons' port. `OCLUpdate`
   updates every frame: a disabled object puts its next creation back a
   frame (the community's fix for a subdued building under construction
   is not retail compatible and not followed); a faction triggered one
   waits while no playable side controls it and starts its timer again
   on capture or when the controlling player's color changes. Built,
   when the creation frame comes, the first time only starts the timer
   (a logic random delay between its least and most); later the timer
   starts again and the list runs (an error). `ProductionUpdate` changes
   its doors and construction complete state only as it produces;
   nothing queues production yet, so it does nothing, every frame.
   `TransportAIUpdate` is the AI update (it adds only passengers'
   orders). `DozerAIUpdate` runs the AI update (its sleep ignored), then
   for a living dozer with no task sets the mine clearing weapon set flag
   and runs its primary machine's idle state:
   it is listed as an idle worker (setting the flag again; the list is
   the user interface's), and idle longer than its `BoredTime` it starts
   a repair of a damaged structure it can repair, or attacks a mine with a
   single shot. With the AI
   busy, it is taken off the idle list and its idle time starts again.
   A repair goes to the same dock points as a build and heals
   `maxHealth * repairHealthPercentPerSecond / 30` each frame through the
   target's sole healing benefactor, finishing at full health or when the
   healing is refused. Setting the
   flag picks a new weapon set; the weapons are not modelled. Every
   frame. `WorkerAIUpdate` is the same without setting the flag first:
   its worker machine stays acting as a dozer (not docking; forced to
   supply, it would act as a supply truck, which is an error), with the
   same build and repair tasks at the worker's rate, and a worker given a
   dozing order forgets its preferred supply dock. A move or path command to a worker clears its
   `ACTIVELY_CONSTRUCTING` condition; one not from a player leaves its
   task, while a player's cancels the build or repair task it is running
   before the base command and then resets its primary machine (a worker
   stops by moving to its own position; a dozer idles). Repair and
   resume-construction commands take their own arms. A mine-clearing
   worker carrying boxes drops them after a path command; its position
   moves, idle and attack commands still do not drop them. `SupplyTruckAIUpdate`
   runs its supply truck machine, then the AI update, every frame (nothing
   forces it busy). Its commands
   are the base AI's. `ChinookAIUpdate` follows a pending command, lands for
   objects waiting to enter or exit its container or takes off when none do,
   runs its flight state, and, when registered with a repair airfield, lands
   there and heals until full health before taking off again; it then is the
   supply truck update. Every tenth frame it gives its current victim to
   each rider whose AI has none, when the container lets passengers fire. Its
   rotor wash is the client's (drawn only near the ground). `StealthUpdate`
   sleeps forever while disabled and otherwise runs every frame: with
   its own rules (with `UseRiderStealth`, `calcStealthOwner` makes the
   first rider in the container's `getContainedItemsList` the owner: a
   transport's or garrison's own list, an activated overlord's redirected
   rider's contain (or its own list when that rider has none), a tunnel's
   or cave's shared tracker, or another open container's objects in
   containment order (`contained_by_frame`, then object index); its stealth
   level, delay and `CAN_STEALTH` status decide;
   a rider without stealth, whose delay the original leaves unset, takes
   the object's own delay here), no victim to be revealed
   near and no granted frames, an object allowed to stealth does so
   once its allowed frame comes, and one not allowed waits its delay
   from now and unstealths. It is not allowed while firing if it may
   not stealth attacking, while using an ability if it may not then,
   without `CAN_STEALTH`, its required status or with a forbidden one,
   recently damaged by non-healing damage a frame old or newer (the
   `0xffff_ffff` sentinel excepted), inside
   a container that is not a garrison, moving faster than its
   threshold (the physics' cached speed), or unstealthed by a script;
   a black market rule, when its check is due (from frame 1, then
   every `BlackMarketCheckDelay` plus a logic random 0 to 10 frames),
   needs a living, finished, unsold black market of the controlling
   player, and between checks does not apply, as in the original.
   A spawner whose slaves are the weapons stealths only if each living
   slave in turn has a stealth module that allows it (the first that
   does not ends the check); otherwise every slave with stealth is
   marked detected by `markAsDetected` for its stealth owner's delay
   (with `UseRiderStealth`, its first rider's, or the object's own delay
   and reveal order when that rider has no `StealthUpdate`), its disguise
   coming off permanently, and one that orders idle
   enemies to attack it wakes each AI of an enemy player within that
   object's vision range (every AI is idle yet, so each checks its mood
   now, randomly offset). The riders-attacking rule applies only to a
   container that lets passengers fire and walks that same rider list, so a
   rider with `OBJECT_STATUS_IS_ATTACKING` keeps the container visible. A
   bike's `RiderChangeContain` forwards a grant to
   its first rider's `StealthUpdate` after applying it to the bike.
   Detection, unless marked so, has expired, clearing
   `DETECTED`. The drawable's opacity, pulse and look,
   and the sounds, are the client's. `AutoFindHealingUpdate`, every
   frame, does nothing for a human player's unit; otherwise it scans on
   its first update and then after each `ScanRate` of frames: with an
   AI, a body at most `NeverHeal` of its maximum health (an inactive
   body has none) and the AI idle, it looks for the closest heal pad in
   its `ScanRange` and enters one it can get healed at (a jet, or a
   moving AI module the enter path does not cover, is an error). `BoneFXUpdate`, every frame, starts
   on its first update the timers of its pristine slots that name a
   bone, drawing the FX list's then the OCL's delay in each slot from
   the logic random stream (a uniform draw even when the bounds are
   equal). Only damage changes its body state, and a health set from
   the map does not tell the damage modules, as in the original. A due
   FX list is the client's, and its timer restarts unless it plays
   once; a due OCL at a bone (the model's position) is an error. The
   particle systems' timers draw from the client stream and are not
   kept. `AssaultTransportAIUpdate`, dead, sleeps forever; otherwise its
   passengers become members, up to ten, from any container's list (a
   transport's own, a garrison's, an activated overlord's redirected
   contain, a tunnel's or cave's shared tracker, or an open container's
   entry order), allowed to chase, wounded ones to be healed, and later
   occupants are new members from its first update on; a frame-0
   registration clamps the transport and its AI to frame 1, and the AI's
   initial-phase update runs before the contain's normal-phase update, so
   the initial payload is made afterwards and joins as a new member on the
   next frame, while a transport registered after frame 0 wakes its
   contain first and its initial payload joins as an ordinary member
   (`reference/ea-UpdateModule.h:85-93,190-211`,
   `reference/ea-GameLogic.cpp:2785-2793,3896-3927`,
   `reference/ea-TransportContain.cpp:140-145,478-483`); attacking with
   only new members, or none, idles it and its contained riders from the
   AI and returns before the base update. A deploying shot
   (`beginAssault`) names the designated target: while it lives, healthy
   contained members that are not new get `aiExit`, wounded outside ones
   `aiEnter` unless already entering, and idle outside ones not already
   after it `aiAttackObject` from the AI. Without one, an attack move
   reissues itself unless the transport is in `AI_ATTACK_MOVE_TO`, and an
   attack-object order calls its outside members back; then it is the AI
   update, every frame. A command from outside the AI resets the state
   (members, target and orders), recording an attack move's goal or an
   attack-object order, and an idle order first calls the members back.
   Dead, it hands the members its attack-object order (target alive) or
   attack move from the player and stops them chasing.
   `CountermeasuresBehavior` keeps its loaded volleys (their number
   times their size) and wakes next frame; dead or without its upgrade
   it sleeps forever, and otherwise, with no flares out, shot to react
   to or volley due, waits every frame (reloading an empty one, whose
   reload frame the constructor never sets, is an error).
   `AutoHealBehavior`, stopped, without its upgrade or dead, sleeps
   forever; healing the whole player it looks for the controlling
   player's living, hurt objects of its kinds (but itself if it skips
   itself) and sleeps its delay; with no radius, at full health it
   sleeps forever; with a radius it looks for such allies within it
   across the ground, sleeping its delay, or forever after a single
   burst; either way only objects on the map exactly when it is. Healing
   is not ported, so any object to heal is an error.
   `HordeUpdate` (whose constructor's wake is its first random draw up
   to the update rate) counts its horde every update for infantry, and
   otherwise once the update rate has passed since it last did, waking
   every frame (for the terrain decal, which is the client's) and
   infantry sleeping the update rate. The partition finds the other
   units within `Radius` between bounding spheres in 3D that have a
   horde module (`getHUI`, the first), the exact template if it must
   match, all its `KindOf`, are allies if it must have them, and are on
   the map exactly when it is (the `PartitionFilterHordeMember` of
   retail, which does not skip dead units). With at least `Count` - 1
   the unit is a true horde member; otherwise it is in the horde only
   with a true member (by its first module) within the rub-off radius,
   center to center across the ground. A unit with an AI then evaluates
   its morale (`evaluateMoraleBonus`, without `ALLOW_DEMORALIZE`): the
   horde weapon bonus while any horde module has it in a horde, and
   nationalism, with fanaticism, while its controlling player has
   `Upgrade_Nationalism` (and `Upgrade_Fanaticism`), unless a horde
   module it is in disallows nationalism. The upgrades are looked up
   once, as the original's function statics are. A changed bonus restarts
   a reloading or between-shots weapon's delay through the weapon-set
   rescan.
   `TransportContain` (and `OverlordContain`, whose payload is already
   made) makes its initial payload on its first update
   (`createPayload`): the template, that many times, on the controlling
   player's default team, each taken in as an overlord's is (above) if
   it fits. With `HealthRegen%PerSec` it heals each rider in
   `getContainedItemsList` below its maximum by
   `maxHealth * healthRegen / 100 * SECONDS_PER_LOGICFRAME_REAL` a frame
   with the container as source, skipping full-health riders; an
   activated overlord's list is its first rider's contain when that has
   one, else its own. Then it forgets who entered and, when the
   drawable's condition (as the logic keeps it) differs from the last
   check, redeploys its riders; no door closes and no one waits to enter
   or exit. Every frame. `RiderChangeContain` (a combat bike)
   would kill a bike being scuttled once its time passes, which only a
   rider leaving starts, then updates as a transport. Its
   initial riders get on whatever its slots (`isValidContainerFor`
   ignores its capacity), if they are like one of its rider entries
   (`isEquivalentTo`: the same template, reskinned from one another or
   the same one, or a build variation); before the transport's
   `onContaining`, the entry gives the bike its weapon set flag, status
   and locomotor set (the current locomotor chosen where it stands) and
   the rider's veterancy level, the rider's experience then 0. The
   entry's model condition must be its weapon set's (as stock ones are);
   its command set is the control bar's. A rider getting on after the
   payload is made replaces the one there: with `m_containing` set, the
   bike's `aiEvacuateInstantly(TRUE, CMD_FROM_AI)` (skipped when the bike
   may not respond to commands or is subdued) marks stealth-garrison
   riders detected and orders every rider out at once, without
   scuttling; the new rider, listed but not yet contained, stays. A
   stealthed bike is marked detected, and the rider's veterancy level
   passes to the bike, the rider's (when trainable) going to 0. `InternetHackContain`
   updates as a transport, and its riders leave through its door and are
   removed with it through the transport's paths. A rider entering is set
   hacking through `AIUpdateInterface::privateHackInternet` and
   `HackInternetAIUpdate::hackInternet` with `CMD_FROM_AI`
   (`reference/ea-InternetHackContain.cpp:85-91`,
   `reference/ea-AIUpdate.cpp:4144-4166`); an initial payload's riders
   follow the same path.
   `HelixContain` first moves the portable structure it carries to its
   position and orientation, then updates as a transport; it redeploys
   its riders, first in first, 8 above its position.
   `AnimationSteeringUpdate`, once its transition
   frame has come, follows physics' turning: going straight, a turn
   sets `CENTER_TO_RIGHT` (negative) or `CENTER_TO_LEFT` (positive)
   for `MinTransitionTime`; a turn that stops or reverses swaps it for
   `RIGHT_TO_CENTER` or `LEFT_TO_CENTER` for as long; back at center
   with no turn, both clear, ready to turn again at once. The
   conditions are kept with the drawable's (an object without physics
   does nothing). Every frame. `BattlePlanUpdate`'s `onObjectCreated`
   marks its settings invalid without a special power template;
   otherwise it sets the veteran weapon set flag, and with an AI (the
   primary weapon locked until empty, as the unmodelled weapons would
   be) turns off the current weapon's turret, the first turret whose
   slots include that weapon (the primary weapon at creation). Its
   update, with valid settings and ready, idle with no plan picked
   (only the special power's command picks one), waits; unpacking
   follows the plan's unpack animation, then activates it (enabling and
   waking a Bombardment turret); a different desired plan packs with
   that plan's animation and then goes idle for `TransitionIdleTime`.
   Every frame. `DeployStyleAIUpdate`, idle, has no
   path, attack or guard to deploy or pack for, so it stays ready to
   move; then the AI update, every frame. `HackInternetAIUpdate` runs
   every frame and never sleeps: an idle hacker with a pending command
   reconstitutes and dispatches it, then the base AI updates. Its
   `UNPACKING`, `HACK_INTERNET` and `PACKING` states port the original:
   the unpack and pack times varied by
   `GameLogicRandomValueReal(1 - f, 1 + f)` and truncated, the pack
   variation drawn even when a contained hacker's pack time is zero, the
   fast cash delay inside a container, the `DISABLED_HACKED` freeze before
   the timer decrements, and the veterancy cash table whose zero entries
   fall through to a one-dollar default
   (`reference/ea-HackInternetAIUpdate.cpp:73-81,106-126,129-154,158-196,242-250,285-338,374-420,450-605`).
   A command that arrives while hacking or packing replaces the pending
   one; while hacking it also clears the machine, records the AI command
   source and starts the pack, and the pending command replays through
   the AI once the pack is done. `isIdle` is false while a command waits.
   Commands with no `AiCommand` variant (rappel, combat-drop, get-healed or
   get-repaired, evacuate, docking) are not intercepted while hacking or
   packing; none is reachable from a stock hacker's command set. The cash
   audio, animation duration, floating text and control-bar restriction,
   and save/load, are not modelled. `DeliverPayloadAIUpdate`,
   with no delivery started, has no delivery state machine but keeps its
   dive state, pre-dive as constructed, with its target and dive-start
   distance both 0 until a delivery sets them: within the start distance
   it enters the dive on that update, setting the locomotor's
   precise-height flag, and ends it on a later update within the 3D end
   distance, clearing it; outside the start distance it stays pre-dive;
   then the AI update, every frame. `deliverPayload` resets the state to
   post-dive when `DiveStartDistance` is not positive, otherwise to
   pre-dive. `SpawnBehavior`, every
   frame: its first update sets each slave's replacement time (with an
   initial burst, whether it was produced, which a map object was not,
   as the original pushes that rather than the birth frame it
   computes; otherwise the slave's index), then every half second,
   unless it is off, under construction, sold or neutral (a one-shot
   spawner being reconstructed turns off), it makes each slave whose
   time has passed, dropping its time if it was made. A slave is made
   only through the first exit among the behaviors: a supply center's
   (`SupplyCenterProductionExitUpdate`, its one door always free), or a
   spawn-point exit (`SpawnPointProductionExitUpdate`) with a point
   free, or a queue exit (`QueueProductionExitUpdate`) while it bursts
   or once its delay is over, a default exit
   (`DefaultProductionExitUpdate`), a flight deck's (`FlightDeckBehavior`)
   or a parking place's (`ParkingPlaceBehavior`), whose
   `reserveDoorForExit` holds the first empty, unreserved space's door,
   answers `DOOR_NONE_NEEDED` without reserving anything for a
   `PRODUCED_AT_HELIPAD` slave, and answers `DOOR_NONE_AVAILABLE` when
   no space is free, refusing the spawn; with none, through the object's
   first contain (`Object::getObjectExitInterface`): its door is free for a
   spawner, and a fresh spawn is not actually contained, so retail's guarded
   `removeFromContain` runs no rider-exit side effects. A spawner with
   neither an update exit nor a contain makes nothing that update, as the
   original debug-asserts and returns `FALSE`, keeping its replacement
   time. A spawner with no `SpawnTemplateName`, or one naming no template,
   is invalid data, where the original dereferences the empty list and
   `ThingFactory::newObject` throws on the null template. A tunnel's or
   cave's exit, a garrison's centre scatter, or a spawner's open-contain
   exit's `ExitStart`/`ExitEnd` path (the numbered `ExitStart01`/`ExitEnd01`
   onward when the art has several, cycled from one) twice (ignoring the
   container and collisions for a second) puts the slave out; a spawner's
   contain door with nonzero
   `DoorOpenTime` is an explicit error because the unported module state has
   nowhere to keep the close countdown. A slave with a `ProneUpdate` goes
   prone when its slaver takes damage: `SpawnBehavior::onDamage` walks the
   living spawn ids, takes each slave's first `SlavedUpdate`, and its
   `onSlaverDamage` runs `aiGoProne` through the AI command gate (dead and
   sleeping units ignored) before the slave's first `ProneUpdate`
   (`reference/ea-SpawnBehavior.cpp:800-821`,
   `reference/ea-SlavedUpdate.cpp:105-111`,
   `reference/ea-AIUpdate.cpp:2596-2602,3944-3951`). The original's
   `reclaimOrphanSpawn` never
   searches: `prevName` starts empty and is assigned only after a search,
   so every non-empty template name differs from it and a spawner with
   `CanReclaimOrphans` still makes a new object. The
   exit finds its points once, the art's `<SpawnPointBone>01` onward
   (at most ten) through the object's transform, and frees those whose
   occupier is gone. The next template in the list is made on the
   spawner's team, its producer the spawner. Out of a parking place, the
   space reserved for the door takes the slave; it stands on the hangar's
   internal bone, or on `HeliPark01` for a `PRODUCED_AT_HELIPAD` unit (the
   airfield's transform without the bone), joins the pathfinder's map and
   follows the exit production path to its parking space (a helipad unit
   moves there). The spawn template answers the helipad question where
   retail passes a null unit type that a parking place dereferences.
   For an AI player
   (`AIPlayer::onUnitProduced`), no work order names the spawner, so none
   is found and the team delay restarts; a dozer keeps the retail build's
   uninitialized `supplyTruck` as true when no order is found, so it
   neither restarts its building timers nor takes a queued bridge repair
   (to be measured against retail). The score is not kept. Its first
   slaved update is enslaved:
   `SlavedUpdate` takes the slaver, a guard point offset by its guard
   range in a logic random whole number of radians 0 to 6, and makes it
   unselectable; a stealthed slaver then grants the slave's own
   `StealthUpdate` stealth (active, with no granted frames; a slave
   without one takes nothing). `MobMemberSlavedUpdate` takes the slaver.
   Leaving by budding (a mob's), while the initial burst lasts a spawner a structure produced
   leaves through that structure's exit (a parking place's included; a
   map object has no producer, and a structure without an exit buds),
   and the spawner's own reserved parking space stays held; otherwise the
   slave buds from
   the other slave
   closest to the spawner (their centers across the ground, closer than
   999,999.9), or none: only the queue exit does anything, putting it
   at the host's position, orientation and layer, or at its own
   position and orientation, its AI moving to where it stands
   (`aiMoveToPosition`), and starting its exit delay, one fewer left to
   burst. Through a door, a slave out of a spawn-point exit takes the first free point, on the ground
   there, facing the bone's way on the spawner's layer (a bridge is an
   error), joins the pathfinder's map and is held. Out of a supply
   center it stands at the create point through the spawner's transform
   (`Transform_Vector`), on the ground, facing the spawner's way, and
   joins the pathfinder's map; its AI follows the exit production path
   to the natural rally point through the transform
   (`aiFollowExitProductionPath`, ignoring the spawner; no rally point
   is set as a game starts), and a supply truck, Chinook or worker is
   forced to want supplies (`setForceWantingState`). Out of a tunnel
   (`OpenContain::exitObjectViaDoor`), `TunnelContain::removeFromContain`
   tells both of the removal although the tunnel system never held it:
   `onRemoving` registers it with the partition if it is not (being
   held, which it is not, would be let go), puts it at the tunnel's
   position and sets its safe occlusion frame, and `onRemovedFrom`
   clears its masked and unselectable status (so the slave is
   selectable again) and its container and redoes its looks; a player
   without a tunnel system, on which the original would crash, is an
   error. The door then opens for the door open time (by default a
   frame), the drawable going from `DOOR_1_CLOSING` to
   `DOOR_1_OPENING`; with exit paths (by default one; several are an
   explicit stop) the slave goes to the art's `ExitStart` bone
   through the tunnel's transform (`getSingleLogicalBonePosition`, the
   tunnel's position without the bone), facing the tunnel's way on its
   layer, and joins the pathfinder's map. Its AI then ignores no
   obstacle, ignores collisions for a second, and follows the path
   (`aiFollowPath`, ignoring the tunnel) to the art's `ExitEnd` twice
   over, moved to the nearest place it can stand
   (`adjustToPossibleDestination`; no rally point is set as a game
   starts), claiming its end; a vehicle tunnel whose AI is idle, which
   would leave the pathfinder's map, is an error. Without exit paths it
   only joins the map; a queue exit's door is an error. A mob first
   takes its slaves' aggregate states (`computeAggregateStates`): of
   the slaves still there, it counts the self-tasking mob members;
   whichever of a slave and the spawner has the lower veterancy level
   (the spawner's as the update starts) takes the other's; its health
   becomes the slaves' share of what as many as it spawns would have at
   their average maximum health (`setInitialHealth`'s whole percent),
   none without slaves (as on its first update, before it makes them;
   a stock mob's immortal body keeps a hit point), and it is masked. The
   selection the mob shares and its health box offset are the
   client's. `QueueProductionExitUpdate`, every frame: free to exit,
   its delay is over; otherwise it counts down. `FlightDeckBehavior`,
   an aircraft carrier's AI (the base AI update never runs), every
   frame: once built and not sold, its spaces are made, by row then
   runway, at each runway's space bones with their angles, and in each
   a jet of its payload template (if found) joins the controlling
   player's default team, produced by the carrier, with the deck height
   status, placed and turned to its space (`buildInfo`). A runway whose
   `Spaces` list is shorter than `NumSpacesPerRunway` still gets a space
   (and a payload jet when its template exists) for every row: the original
   steps its bone iterator `row` times whatever the list holds, so a missing
   row reads past it, and the failed bone lookup leaves the carrier's own
   position and transform, which the port uses. A jet may reserve
   a space before the deck's first update: `reserveSpace` builds this info
   on demand (`buildInfo` before `purgeDead`), so the spaces, runways and
   payload jets exist for the taxi and landing paths. Its dead jets
   leave their spaces (`purgeDead`). Each cleanup period, a space whose
   jet can give it up (gone or airborne, or busy and not taxiing to
   parking, with no pending entry, no takeoff reservation and a deck not
   designated idle) takes the first idle or reloading jet behind it on
   its runway, swaps their space IDs, marks the promoted jet
   `REASSIGN_PARKING` and moves it along the exit path to the front prep,
   one promotion per runway per pass and deferring the next cleanup by
   `HumanFollowPeriod`; a jet that cannot give its space up blocks the
   row. A carrier
   with an empty space and a production queue queues a replacement; with
   no jets it may not attack. No order has designated
   a launch, so no ramp is raised; the catapult's steam is a particle
   effect. The runways, their takeoff and landing reservations and the
   healing of docked jets are kept; no launch order is. `RailroadBehavior`
   (`RailroadGuideAIUpdate.cpp`), every frame, replaces its
   `PhysicsBehavior` part's update (a railroad is not the object's
   physics, which only a module named `PhysicsBehavior` is). A
   locomotive first, once, loads its track: from the waypoint nearest it
   (the first of equals, within 99,999.9), each waypoint's first link
   in turn, measured as it goes, to a waypoint without links or back to
   the anchor (a looping track; a cycle away from it, on which the
   original never stops, is an error), names ending in `Tunnel`,
   `Station`, `Disembark` and `PingPong` marking the points. With a
   track it makes its carriages: if its first `CarriageTemplateName`
   exists, the first is the closest unhitched allied railroad within
   twice its major radius of its back (`FROM_CENTER_2D` from that
   point), which hitches the next the same way, or else that template
   made on its team, which makes the next template's, each produced by
   the locomotive. A locomotive accelerates (0.02 times its direction,
   then times `Acceleration`, within `SpeedMax`) or brakes for a
   station (stopping, a wall on the pathfinder, waiting and leaving
   are errors). A car unpulled for more than 2 frames leads; the lead
   coasts by `Friction` unless the locomotive, advances, wrapping a
   looping track, finds its hitch and is pulled to it, then pulls its
   trailer, each car taking its puller's speed two major radii behind:
   `FindPosByPathDistance` clamps a line's distance (waiting in the
   wings before it; at or past its end it sets the end-of-line flag and
   stops at the last point before the end, since the track's last point
   sits at its length and the original reads one point past the list) and
   takes the point that far along the segment the distance falls strictly
   within (else the last point strictly before it, or the origin), and
   crossing onto a new segment's
   station, disembark or ping-pong point (that last turning it back)
   makes the locomotive brake; the car turns about its back toward the
   puller's hitch (`In_Place_Pre_Rotate_Z` of the relative angle,
   between translations to the track, before its transform), takes the
   ground's height out of a tunnel (a car that sticks to the terrain is
   aligned on it like any other) and keeps its partition cells up.
   With no trailer it is the caboose (destroying one at the end of its
   line is an error). Its drawable is `OVER_WATER` more than 3 below
   the ground. Its `onCollide` replaces physics' too: in the wings
   (every car at the first partition update) or past the end of its
   line it minds nothing. Against another train's end (`isRailroad`: on
   its track, leading or the caboose) a locomotive or lead car would
   kill (an error) and other cars let it be; a faction or rebuild-hole
   structure or a demo trap would be killed (an error); other
   structures, objects without physics and its own riders are let be
   (boarding at a station is an error). Anything else but infantry is
   shoved out by a quarter of the overlap of their major radii plus 1,
   along the line between their positions; a carriage, or a locomotive
   waiting or coasting below `RunningGarrisonSpeedMax`, then lets it be.
   A running locomotive instead hits with the shove already applied: over
   `KillSpeedMin` it kills, lifts and flings the victim with pitch and
   roll, and below it deals `CRUSH` damage of speed times 10; the heft,
   velocity, allow-fall/bounce/airborne-friction flags and yaw follow
   only after the velocity is added. The whistle and impacts are sounds. `SlavedUpdate`, every frame, acts every seventh
   while not repairing: an enslaved slave with a current locomotor
   whose master is gone, dead or `DISABLED_UNMANNED` stops its slaved
   effects (forgetting the master and guard point and becoming
   selectable and unheld), is disabled as unmanned and idles. A cell that
   leaves the current locomotor unknown waits, as a null `getCurLocomotor`
   does. A master
   no longer allied defects it to the master's team when
   `Object::defect` allows (its contained, under-construction, sold and
   same-default-team guards still apply). It follows the master's layer
   when the module asks and clears the master's `DRONE_SPOTTING` bonus,
   then, when it has a repair rate and the master a body, repairs a
   master at or below `RepairWhenBelowHealth%`; with a nonzero
   `AttackRange` it attacks the master's current victim (moving to it or
   `AttackRange` short of it); with a nonzero `ScoutRange` it scouts the
   master's path destination when that is more than half `GuardMaxRange`
   from the master (moving to it or `ScoutRange` short); and otherwise
   it repairs a master below full health, or, with a nonzero
   `GuardMaxRange`, guards a pinned point at the master's position plus
   the guard offset when idle and farther than `CLOSE_ENOUGH` from it or
   more than twice `GuardMaxRange` from the master. Attack and scout
   positions wander by `AttackWanderRange` and `ScoutWanderRange`, and
   an attack within `DistToTargetToGrantRangeBonus` grants the master
   `DRONE_SPOTTING`. Repairing heals `RepairRatePerSecond / 30` a frame
   while within 12 of the master with the repair flag set (from welding
   until the repair ends), moving to a new
   `RepairRange` spot after a weld when that range is nonzero; farther
   away it moves to the master plus a random
   `RepairMinAltitude`..`RepairMaxAltitude`. The arm runs `UNPACKING`,
   `READY`, `EXTENDING`, `WELDING` and `RETRACTING` with their random
   waits; ending a repair sets the `PACKING` model condition without a
   packing state. The pinned point keeps the master's z, only the
   stored guard offset's z is the ground height, and guard wandering
   (when `GuardWanderRange` is nonzero) uses `GuardMaxRange` for its
   distance. The repair arm's sparks, particles and sounds and its
   facing, and the `onObjectCreated` initial `PACKING` condition, are
   not ported. `EnemyNearUpdate`, every frame, counts down its
   scan delay and at 0 looks for the closest enemy it can see within
   its vision range (`AI::findClosestEnemy`), its result setting the
   drawable's condition. That search is the port's `findClosestEnemy`:
   the partition's closest living enemy within the range (bounding
   spheres across the ground) on the map exactly when the unit is and
   not `UNATTACKABLE`; it keeps a non-structure, and otherwise an enemy
   structure — a computer player takes any, anyone else only an
   `FS_BASE_DEFENSE` or a container whose `Object::isAbleToAttack` is
   true — reading a garrison's apparent controller as its original team
   while all riders are `STEALTH_GARRISON` units, the first is
   undetected, and its current controller is not allied with the
   observer's player; and it rejects a stealthed, undetected
   non-`DISGUISER`, a `DISGUISER` unless its look is the observer's
   enemy (`Player::getRelationship`, including scripted player-to-team
   overrides; no stealth module or an unset disguise is not rejected),
   and a garrison when all its riders are `STEALTH_GARRISON` units, the
   first is undetected, and the observer's team treats its apparent
   controller as an enemy (a non-garrison container's apparent
   controller is NULL, so it cannot hide this way; retail's read past
   an empty list is taken as no rider). `EnemyNearUpdate` asks for
   line of sight and `CheckpointUpdate` does not, but the
   `CAN_SEE` line-of-sight filter is not ported. `Object::isAbleToAttack`
   also disables a `PORTABLE_STRUCTURE` or `SPAWNS_ARE_THE_WEAPONS`
   `INFANTRY` when its first slaved update (`SlavedUpdate` or
   `MobMemberSlavedUpdate`) names a live slaver whose `DISABLED_SUBDUED`
   bit is set; an invalid or missing slaver falls through. A contained
   rider's detection change recalculates its container when it is
   garrisonable: the garrison remembers its team the first time, joins the
   first rider's controlling player's default team while anyone is inside,
   and returns to the remembered team when the last rider leaves. The
   hide-garrisoned-state flag, model condition and UI colour are not
   modelled; the apparent controller is read live from the riders' stealth
   state. `BridgeBehavior` waits every frame while living; a dead
   bridge's `onDie` sets its death frame and moves or kills the units on
   its deck, and its timed effects launch after the delay. `StealthDetectorUpdate`: dead or sold it sleeps
   forever, being built it waits a frame, and contained where it may
   not detect it sleeps its rate; otherwise it looks within its
   detection range (its vision range without one), center to center
   across the ground, for stealthed objects or garrisons holding
   stealthy units, enemy or neutral, of its extra kinds and on the map
   exactly when it is; marking one
   detected is not ported, so finding a living one is an error. Its
   pings and particle effects are the client's; it sleeps its rate.
   `SpectreGunshipDeploymentUpdate`, sold, being
   built or dead, sleeps forever, and otherwise does nothing in its own
   update every frame; its power's intent walk (below) makes and starts
   the gunship. `FireWeaponWhenDamagedBehavior`, without its
   upgrade, sleeps forever; otherwise the continuous weapon for the
   body's damage state (an inactive body is pristine) would fire when
   ready, an error, and it runs every frame. `FloatUpdate`, enabled, snaps
   the object to the water height at its point every frame, whatever
   `isUnderwater` answers; with no water handle the original leaves the
   height unset and the port deterministically uses zero
   (`reference/ea-FloatUpdate.cpp:98-115`,
   `reference/ea-TerrainLogic.cpp:2143-2183`). Its bobbing is the
   drawable's. `RadarUpdate`, every frame: an extension (begun by
   a radar upgrade) completes once its done frame has passed; its
   conditions are the drawable's. `DynamicShroudClearingRangeUpdate`,
   every frame: from its object's native range as it is made, a count
   down of the shrink delay plus time steps it through growing (from
   nothing, the native range over the grow time), holding, shrinking to
   its final vision over the shrink time, and done (or done once its
   failsafe frame passes); every change interval (the grow interval
   while growing), starting on its first update, the range is set on the
   object, which relooks and remaps its value and threat unless it is at
   the origin; after the final setting it sleeps while still updating.
   Its grid decals are the client's. `AssistedTargetingUpdate` looks up
   its laser templates and sleeps forever. `ParkingPlaceBehavior`
   wakes next frame and updates every frame: once built and not sold
   it makes its empty spaces (rows by columns, a door each) and runways
   (one a column, if it has them); their places are the art's bones,
   which the parking, landing and takeoff states read. Its spaces and
   runways are reserved and released by the jet and parking states below,
   and docked jets are healed. `PointDefenseLaserUpdate`, every frame until dead: while its
   scan count runs down it would fire at its tracked target (it tracks
   none, so only its shot timer runs down), then it scans again for the
   closest enemy of its primary, else secondary, target kinds in its
   scan range. The scan's later filters and the firing are not ported:
   an enemy of those kinds whose centre is about in range is an error.
   `CleanupHazardUpdate`'s `onObjectCreated` sets the veteran weapon
   set flag (its weapon template, which the object's weapons would
   hold, is not modelled); its update, every frame with no area to
   clean (only a command gives one), counts its scans down the same
   way, and a hazard whose centre is about in its scan range is an
   error, since its map status filter and the attack are not ported.
   `FireOCLAfterWeaponCooldownUpdate`, every frame: the current weapon
   must exist and belong to the module's slot, and the object's and
   controlling player's completed upgrades must meet the upgrade
   conditions (no activation requirement always passes). A shot whose
   `lastFireFrame` is the frame just gone counts, the first recording
   the firing clock; with no such shot and `now` past the weapon's
   possible next shot frame, enough consecutive shots create the OCL.
   Switching to another slot or losing the current weapon creates it
   when the module's slot still holds a weapon and enough shots were
   counted; failing the upgrade conditions does not. A change of
   validity resets the count. The created objects live for
   `(now - startFrame) / 30 * OCLLifetimePerSecond / 1000 * 30` frames,
   capped by `OCLLifetimeMaxCap`; `OCLLifetimePerSecond` is a plain
   count.
   `DemoTrapUpdate`'s `onObjectCreated` sets the
   veteran weapon set flag, which picks the template's weapon set by
   the sparse match finder's rule (the most of the flags' bits, then the
   fewest others, the first of equals), builds the object's live weapon
   set and resets its current weapon to primary, then locks its default
   mode's slot as current if that set has a weapon there. Its update,
   every frame, reads the current weapon slot of the live set the flags
   now select; a changed set releases its lock and starts at primary
   unless it shares weapon locks across sets, which keeps the lock and
   current weapon. Being built or sold it waits;
   dead, or in its detonation slot, it detonates; in manual mode it
   counts down its scans; in proximity mode it scans every scan rate
   everything within its range across the ground, itself included, but
   the ignored kinds and the dead: a non-enemy ends the scan unless it
   detonates with friends near, and an enemy on the ground detonates it.
   Detonating fires the detonation weapon at the trap itself when it has
   one, kills it, and sets its `detonated` flag. A selected weapon set
   with no weapon in its current slot, which the original dereferences,
   is an error; a template with no weapon set at all keeps slot 0 (a
   non-retail fallback, as stock traps all have a set).
   `TunnelContain`'s `onObjectCreated` adds the
   tunnel to its controlling player's tunnel system, which only players
   made from the map's sides have (not the neutral player or the
   observer); its update, an empty `OpenContain`'s (its door counting
   down), heals no one in the system and has no attacker to remember,
   every frame. `JetAIUpdate`,
   every frame: the first time it keeps its
   producer's location (its own without one) and may fly, choosing
   its normal locomotors for the cell it stands on; idle and allowed to
   fly, it starts the return to base timer of its `ReturnToBaseIdleTime`
   and when it is up returns to land. Its weapons start with
   full clips, so none is out of the ammo it returns to reload. The AI
   update runs last, its sleep ignored; the engines' sound, the minimum
   height drawn and the exhaust and lockon drawables are client effects.
   `HeightDieUpdate` is dispatched through `ModuleState::HeightDie`: after
   `InitialDelay` (started by its first update), outside a container, it
   kills once below the ground (or, when `TargetHeightIncludesStructures` is
   set, the clipped highest layer) plus `TargetHeight`, or below the tallest
   structure within its bounding sphere when that is taller than
   `TargetHeight` and structures count. It honours `OnlyWhenMovingDown`
   against the previous frame and snaps to ground when `SnapToGroundOnDeath`
   or already underground; `DestroyAttachedParticlesAtHeight` is a client
   effect and is not modelled.
   `NeutronMissileUpdate` is dispatched through `ModuleState::NeutronMissile`
   and launched by weapons naming it: the launch offset is resolved at the
   first update with `TURRET_INVALID`, using the launcher's current
   transform, and the rest of the flight follows the retail
   launch/no-turn/turning/special-speed/straight-down and collision
   ordering, including two logic-random jitter draws per special-speed
   frame. Its terrain check measures against the clipped height of the
   missile's own layer; the ground-collision handoff runs only when a
   `PhysicsBehavior` hands collisions to the projectile, as in the
   original's collide dispatch. The flight state is created with the
   module and is an invariant thereafter: a `NeutronMissileUpdate` module
   without it is an internal error, not a missing-state fallback. A
   projectile's `SpecialPowerCompletionDie`
   receives the firing object as its creator; the firing object's own
   completion notification still stops with an explicit unsupported error.
   The delivery decal, launch and ignition FX, exhaust particles and
   drawable hiding are client effects. `EMPUpdate` is dispatched through
   the frame loop, as above.
   `NeutronMissileSlowDeathBehavior` is dispatched through its slow-death
   update arm and its die module. `LeafletDropBehavior`, every frame: its
   first update sets its fired flag (the original also attaches the
   client's particle system when the data names one), then, until its
   `Delay` has passed, it
   sleeps forever without disabling; after that it disables enemy infantry
   and vehicles within `AffectRadius` (`FROM_BOUNDINGSPHERE_3D`) through
   `DISABLED_EMP` until `now + DisabledDuration`, and wakes every frame.
   Its `onDie` runs the same attack unconditionally, without a die-mux,
   damage-type or `m_fxFired` test
   (`reference/ea-EMPUpdate.cpp:418-438,449-477,481-487,491-531`). With
   stock `Delay = 2500` the first update sleeps forever, so the real
   disable comes from `onDie` when `HeightDieUpdate` kills the container;
   the port does not wake it early. A non-positive radius disables nobody,
   matching the community fix for the original's unset iterator
   (`reference/community-EMPUpdate.cpp:506-507`). `TensileFormationUpdate`,
   every frame once enabled: its constructor takes `Enabled`, sets no wake
   frame and walls its footprint at the origin; a disabled member sleeps 30
   frames until its body is damaged, then enables and removes the wall at
   its current position. It links up to four members within 1000 by
   `FROM_BOUNDINGSPHERE_3D` distance in the partition's `ITER_FASTEST`
   order, keeping record lows with a strict comparison so equal distances
   keep the first, and draws one logic-random orientation
   (`reference/ea-TensileFormationUpdate.cpp:122-158,169-214`). Each update
   adds the ground slope to its inertia, applies 0.95 friction, topples the
   nearest shrubbery with the inertia as its speed and no bounce, blends
   toward each link's offset at 0.93/0.07 under the lowest slide elevation,
   and sets `POST_COLLAPSE`/`MOVING`/`FREEFALL`; every 30th life it
   damages each member within 100 and each link, and past life 300 it
   clears those conditions, becomes rubble, marks its footprint as rubble
   and sleeps forever
   (`reference/ea-TensileFormationUpdate.cpp:223-383,392-435`). Stock
   `AvalancheChunk`/`AvalancheLeadChunk` objects are not placed by stock
   maps, so the behaviour is effectively test-only content. The drawable
   gate, crack sound and model conditions are the client's, and links,
   inertia and life are not serialized.
   Any other due
   update is an error naming the module, so
   a frame either matches as far as it goes or stops.
3. `checkDisabledStatus` clears each disabled object's disabledness whose
   frame has come, in object-list order, through `clear_disabled`: special
   powers unpause, a forever disabledness clears from the first rider, a
   weapons spawner's slaves clear, and the no-disabledness edge runs.
   Nothing else a new game disables ends (all until `FOREVER`).
4. The partition manager (`crates/logic/src/partition.rs`) is ported
   as far as its cells: `init` makes cells of `PartitionCellSize` over
   the map's first boundary, counted with the original's ceiling, which
   adds a cell when the map divides evenly (200 units at 40 is 6 cells),
   each caching its ground range. `newObject` registers each object
   after its create modules, allotting it the square of the cells across
   its diagonal (every shape falls through to the box's count, at least
   4) and putting it at the front of the dirty list. An update takes
   each dirty object from the front, fills its cells (half-cell steps
   over a box, a Bresenham circle for spheres and cylinders, the square
   under a small object) and, when the cell holding its position
   changes, runs `onPartitionCellChange`: its last look lingers in the
   undo queue for `UnlookPersistDuration`, then it shrouds for non-allies
   and looks for allies (everyone if `REVEAL_TO_ALL`, and enemies and
   neutrals over `ShroudRevealToAllRange` unless built or hidden),
   unless dead or inside a container that is not a garrison; then its
   build cost and threat are spread over its vision range for its
   player, falling off linearly, each taken back before it is added
   again. An object with no vision range adds its value at a radius of
   one cell but its record is invalid, so it is never taken back, as in
   the original. Objects off the grid start with no cell and never look.
   A new game reveals the whole map to the replay observer before any
   object is made. Possible collisions, each pair once, are found for
   every object that is not immobile. Range searches find objects as the
   `FASTER_GCO` `getClosestObjects` does (ascending cell radius, the
   `m_radiusVec` offsets, each cell's newest object first, one visit per
   object) and return them in `ITER_FASTEST` order, the reverse of that
   discovery, because `SimpleObjectIterator::insert` prepends; the sorted
   modes sort that list with the original's stable merge sort, so equal
   distances keep the reversed order, and the script's nearest-building
   garrison searches sort near to far from the unit's 3D center
   (`ScriptActions.cpp:3418,3552`). The closest-object queries keep their
   separate record-low path. The objects' cached shroudedness
   and the display's shroud are not kept. `PartitionCell::crc` adds each
   cell's 16 shroud levels (current then active, each a `Short`) as one
   64-byte block, then its x and y as separate two-byte transfers;
   `PartitionManager::crc` derives those coordinates from its
   `y * cellCountX + x` array order. Threat, cash, object intersections,
   cached ground heights, the dirty lists and object partition data are
   not serialized. `crates/logic/src/logic_crc.rs` ports
   `GameLogic::getCRC`'s light CRC (`reference/ea-GameLogic.cpp:4054-4121`):
   `MARKER:Objects` and the newest-first object CRCs, the game-logic seed
   CRC as an `UnsignedInt`, `MARKER:ThePartitionManager`,
   `MARKER:ThePlayerList` and `MARKER:TheAI`. The AI part is the pathfinder,
   then one `MARKER:TAiData` link per `TAiData` in the chain (map.ini
   overrides first, then the loaded `AIData.ini` values; 24 fields per
   `reference/ea-AI.cpp:953-981`), then each live `AIGroup`. Markers carry no
   length, and the result is `htonl`. The frame interval, cached values and
   replay comparison are ported through `frame::update_frame` and
   `dispatch::misc` (replay findings 11-12); the save-game path does not
   call this.

   `crates/logic/src/art/object_crc.rs` ports the object part of the light
   logic CRC. `Object::crc` adds the private-status byte (effectively dead,
   undetected defector, captured, off map), the 48-byte transform, the id,
   the low 64 bits of the completed-upgrade mask, the experience and
   four-byte veterancy level, the body health, the weapon-bonus condition,
   a constant 1.0 damage scalar, and each present weapon: the raw
   template-name bytes, slot, ammo in clip, the four firing timers,
   projectile stream, `INVALID_ID` laser, max shot count, current barrel,
   shots for the current barrel, a `u16` scatter count and each index as an
   `Int`, the template-derived pitch-limited byte and the live
   `m_leechWeaponRangeActive` byte.
   Status, name, team, geometry, producer, builder and save-only fields are
   not serialized. `GameLogic::getCRC`'s object prefix adds `MARKER:Objects`
   as raw bytes and then each live object newest first; the light
   `XferCRC`'s ASCII transfer has no length header. The damage scalar
   remains 1.0 because that field is not modelled, and the low-64-bit
   upgrade read is not proven against a retail trace.
5. Collisions (`crates/logic/src/collide.rs`) are processed newest pair
   first. The heights must overlap (a sphere reaching its radius below
   its position, other shapes none), then the original's shape tests
   decide: a sphere against another shape is tested from the sphere,
   by the slice at the other's top or bottom when its center is outside
   it; boxes by whether a corner of one lies inside the other, a circle
   against a box as a square, and two non-spheres closer than their
   smallest radius collide outright. Neither may have `NO_COLLISIONS`;
   each then collides with the other (the second only if neither is
   destroyed, the normal flipped), each collide module in turn while
   the object still collides, and each that is not immobile is dirtied
   for another collision check next update. Ported responses:
   - `PhysicsBehavior` (its constructor's state is ported): none
     between a container and what it holds, two parachuting objects,
     or objects either ignores; none with an object without physics
     unless it is immobile; crushing needs motion, and a moving crusher's
     first overlap gives the crushee a zero-amount `DAMAGE_CRUSH` from the
     crusher. An AI object leaves
     the collision to its AI unless dead or parachuting into something
     immobile, and the AI ignores it unless both objects move on the
     ground (item 6 picks the current locomotor; where the cells are
     unknown, the answer is given only where it cannot depend on the cell:
     no locomotors and all-air sets answer no; an all-non-air set with a
     ground locomotor answers yes unless held or falling (the ground
     fallback always gives it a current locomotor); an all-non-air set
     without one answers no, since a cell it does not match leaves no
     current locomotor; and a set mixing air and non-air locomotor surfaces
     remains an explicit unsupported stop because the pathfinder's cell
     decides).
     Two units at rest half a pathfinding
     cell or more apart ignore each other; nearer, unless the first is
     using an ability, each that is idle looks for the nearest place it
     can stand (`adjustToPossibleDestination`, item 6) and moves there
     (item 7). A unit counts as moving when its locomotor goal type is
     not `NONE`, as `blockedBy` reads it. A moving unit is blocked
     (`blockedBy`) unless near the machine's goal (within a cell, with a
     goal cell), able to crush
     the other, facing the other's way while both are infantry
     (crossing infantry pass), backing up, or off the collision's angle
     (behind it, or beyond 45 degrees, 33.75 against one standing
     still, unless both close in, when path priority decides); two on
     one spot leave it to path priority (dozers, then vehicles over
     infantry, then the one ahead, then the lower ID). A blocked unit
     marks it; unless its fellow moves and waits for a path, it caps its
     speed (`calculateMaxBlockedSpeed`) and counts at least one blocked
     frame. One that needs to turn (`needToRotate`: waiting for its own
     path, or, not wandering, more than six degrees off the point on its
     path it heads for) counts just one; one facing the right way is
     stuck against a fellow at rest, and waits on a moving one it does
     not block. A vehicle telling infantry out of its way, and a
     deadlocked unit without path priority moving out of the other's
     way, are errors. Projectiles handle their own collisions through their
     `ProjectileUpdateInterface`, so the collision force is not applied
     to them. Otherwise the collision applies a force: between the
     geometries' centers (half the height up, but a sphere's), with
     bounding spheres in 3D for an object above the terrain or bounding
     circles in 2D, overlapping objects push each other apart by the
     overlap (at most 5) over the distance (at least 1), recording the
     other as the last collidee; against something immobile the object
     instead bounces as off the ground, by its speed (at least a 150th),
     mass and the clamped structure stiffness, and stops (a parachute
     jammed out of it, and falling onto a structure or as a vehicle,
     are errors). The force is an acceleration over the mass, waking
     physics.
   - Containers (`OpenContain`, and the garrisons, transports and others
     derived from it) take in only an AI object trying to enter, which
     none is as a game starts; a parachute minds only the ground.
   - `SquishCollide`: a crusher with physics that does not take the
     object as an ally squishes it only when touching its center and
     moving toward it, dealing `HUGE_DAMAGE_AMOUNT` `DAMAGE_CRUSH` and
     giving an undetected defector away. An object whose AI targets the
     crusher is spared while it has a `HijackerUpdate`, or while its
     first `SpecialAbilityUpdate` resolving to
     `SPECIAL_TANKHUNTER_TNT_ATTACK` is active.
   - `ToppleUpdate`: a crusher above level 1 topples it
     (`Object::topple`), away from the crusher across the ground at the
     crusher's speed (none without physics). Upright and alive, it wakes
     every frame (killed as it starts when `KillWhenStartToppling`,
     upright and without a fall). The direction is
     normalized (a named object's, which a script may set, is an error);
     the fall's speed and acceleration are the initial percentages of
     the speed. A fence (left or right only) falls the side nearer the
     direction and leaves the pathfinder's map then: a fence's line
     gives its cells up (`removeObstacle`: clear again, zones to fill),
     another object leaves as a unit (a structure's footprint is an
     error). It turns about z, over as many frames as
     `ANGULAR_LIMIT` (a 64th short of a right angle) over twice its speed
     (at least one; with no speed, one), to lie across the direction,
     takes `TOPPLED`, and a tree leaves its stump, neutral, where it
     stood (burned if it was). `ToppleUpdate::update`, falling, turns
     (`In_Place_Pre_Rotate_Z`) for its frames left, then falls about x
     and y by its speed up to the limit; at the limit it bounces back by
     its bounce percentage, or stops if too slow or told not to bounce
     (dying by toppling then is an error); short of it, it speeds up.
     Every frame; upright or down, it sleeps forever. Sway, FX and
     shadows are the client's.
   - `FireWeaponCollide`: it fires only with all its required statuses
     and none of its forbidden ones (`m_everFired` is never set, so
     `FireOnce` never stops it), then fires its `CollideWeapon` at what
     touched it, loaded for the shot. A weapon with `RequestAssistRange`
     asks kindred members of its player to assist before the shot. A
     one-round self-reloading weapon without a shared reload time keeps its
     weapon, barrel rotation and reload delay between collisions, so it fires
     only when ready; a shared reload time still fires on every collision.
     A module without a `CollideWeapon` fires nothing (the original crashes in
     `Weapon::Weapon` while the module is constructed); the weapon cases
     the firing path does not port are errors.
      - The crates: `CrateCollide::isValidToExecute`, then each crate
     module's own checks in module order, a module that rejects the target
     being skipped; the car bomb, hijacked vehicle, veterancy, money,
     salvage, unit, command center, superweapon, supply center, power
     plant, internet center, military factory and supply dropzone sabotage
     crates' checks are applied and their effects ported. Fake-building
     sabotage (a saboteur with an AI acts only on its goal object) deals the
     target its own maximum health in unresistable, detonated damage from the
     saboteur. A car bomb refuses aircraft,
     boats, an existing car bomb and a target
     with no free car-bomb weapon set; a hijack refuses aircraft, boats,
     drones, immune-to-capture objects, already-hijacked vehicles,
     occupied transports and non-enemies. A terrorist's car bomb and a
     hijacker convert the AI's goal object when it has an AI, and any
     valid target when it has none. The car bomb detonates a booby trap
     first (cancelling if either then dies), sets `WEAPONSET_CARBOMB`,
     defects the target to the terrorist's default team with no
     detection time when that player has one (a missing default team uses
     the neutral player's default team, as `Object`'s null creation team
     does), transfers the script name, copies vision and the
     shroud clearing range (relooking when it changes), takes the
     `IS_CARBOMB` status bit and copies veterancy. A hijack changes the
     target to the hijacker's default team when that player has one (a
     missing default team likewise uses the neutral player's default
     team), takes the `HIJACKED` status bit, moves it to its own position
     and idles it when it has an AI, cancels its modelled dozer build and
     repair tasks, transfers the script name and gives both the greater
     veterancy; a target without an AI, which only a building pickup
     admits, still takes the team, status, name and veterancy but no AI
     orders. A target with `EjectPilotDie` carries the hijacker along:
     its `HijackerUpdate` (when it has one) gets the target, rides and
     updates, and the hijacker becomes `NO_COLLISIONS`, `MASKED` and
     `UNSELECTABLE`; the hijacker is idled, gives the vehicle its vision
     and shroud ranges and leaves the partition manager, and is not
     destroyed. `HijackerUpdate` keeps it at the vehicle's position (its
     `KINDOF_AIRCRAFT` or airborne state remembered) and, when the vehicle
     dies or is gone, ejects it: back in the partition, the three statuses
     cleared, idled, and when the target was airborne put in a new
     `ParachuteName` chute (a chute other than a `ParachuteContain` is an
     error). A salvage crate takes the first eligible armor
     upgrade with no chance draw, else a weapon upgrade that passes
     `WeaponChance`, else a level that passes `LevelChance`, else money in
     `MinMoney..MaxMoney` (a 100% chance and a constant money range draw
     no random number). A unit crate makes `UnitCount` `UnitName` objects
     on the picker's player's default team, or on the neutral player's
     default team when it has none, each within 20 of it and at its
     orientation; a missing template leaves the crate. Command-center and
     superweapon sabotage recharge
     every special power of the target (a local power's available frame is
     now plus its reload time; a shared power's player ready frame is reset
     or started now), and supply-center sabotage moves
     `min(StealCashAmount, the target player's money)` to the saboteur's
     player and counts it earned. Power-plant sabotage sets the target
     player's `power_sabotaged_till_frame` to now plus
     `PowerSabotageDuration` and immediately runs the brownout callback,
     taking the radar and putting every `POWERED` object into
     `DISABLED_UNDERPOWERED`; internet-center sabotage sets
     `DISABLED_HACKED` until now plus `SabotageDuration` on the center and
     every direct contained rider, and disables every `SpyVisionUpdate` of
     every internet center the target's player owns before disabling the
     target; the target's own disabled edge then sets that update's
     disable to `UINT_MAX` until the object is re-enabled, and a wake from
     it restarts the self-powered interval
     (`reference/ea-SabotageInternetCenterCrateCollide.cpp:125-190`,
     `reference/ea-SpyVisionUpdate.cpp:84-112,128-134`).
     Military-factory sabotage sets the
     same disabledness on the factory. Supply-dropzone sabotage restarts
     the target's first `OCLUpdate` timer with one logic random delay in
     `MinDelay..=MaxDelay` and moves `min(StealCashAmount, the target
     player's money)` to the saboteur's player and counts it earned. All
     seven require the saboteur's AI goal to be the target when it has an
     AI. Their FX, radar, EVA, audio, floating text and academy records are
     the client's or the score's. An owner without a default team is an
     error.
6. The pathfinder's ground cells (`crates/logic/src/pathfind.rs`):
   `startNewGame` runs `newMap` after the bridge pass, over the cells
   the largest boundary covers (`getMaximumPathfindExtent`, cells of 10
   units). Each cell is a cliff where its top left corner is a cliff
   cell and water where any corner is under water; then every clear cell
   beside a type with the cliff bit (`& CELL_CLIFF`, as the original
   tests it, a bit rubble and impassable share) becomes a cliff, and
   the clear cells around those are pinched. The objects already made
   then mark their footprints, newest first, and each object of the
   second pass marks its own once built (`addObjectToPathfindMap`).
   Mines, projectiles and bridge towers mark nothing (a terrain
   bridge's `GenericBridge`, a small box at its middle, marks like any
   structure where the middle is near the ground); a fence that is
   not a defensive wall marks a line a tenth of a cell wide; otherwise
   only an immobile (or disabled), not small structure at most a cell
   above the ground, or a blast crater, marks cells: a box in half-cell
   steps (counted with the ceiling that adds a step to whole numbers),
   a sphere or cylinder as a circle grown by 0.4 cells. A script that
   spawns a `KINDOF_BLAST_CRATER` first digs the terrain under it
   (`createCraterInTerrain`: a small or non-positive radius does nothing,
   rows run from 0, the displacement truncates, and the ground only
   lowers), then marks its footprint. Neither reaches
   the last row or column of cells. Only a clear or impassable cell
   takes the obstacle, which makes it rubble if the body is rubble.
   Then, within two cells of what it marked, a clear cell with fewer
   than two clear orthogonal neighbors or four in all becomes
   impassable, and a clear cell beside an obstacle (not only
   diagonally) is pinched. An obstacle cell holds one of the pool's
   30,000 cell infos; with none left it is an obstacle without its
   record. The AI's current locomotor is picked when its set is chosen,
   from the cell under the object: at the origin while it is made (and
   for a jet's taxiing set), at its place for a locomotor upgrade on
   being built. It is the first locomotor for the cell's surfaces
   (clear: ground or air; water, rubble and cliff: those or air; the
   rest: air; off the map counts as clear), else the first for the
   ground. On maps with `WaveGuide1`, whose water grid height comes from
   the client's mesh, the cells are unknown, and so are the locomotors
   they pick, as they are before `newMap`, where the original has no
   cells to read. `AIUpdateInterface::isDoingGroundMovement` with an
   unknown current answers false for an empty or all-air set and for an
   all-non-air set without a ground locomotor (a water-only
   `BasicBoatLocomotor` set can be left with `m_curLocomotor == NULL` on a
   cell it does not match, as EA's ground fallback finds nothing); it
   answers true for an all-non-air set with a ground locomotor unless held
   or falling; and it remains an explicit unsupported stop only for a set
   mixing air and non-air locomotors. A water locomotor that the cells did
   pick is ground movement. `Pathfinder::updateAircraftGoal` first removes
   the old goal; with no current locomotor, `isAircraftThatAdjustsDestination`
   is false, so an aircraft claims no goal cells rather than stopping. A
   known hover or wings locomotor claims its goal's cells, and ground units
   keep the ground path. Units' goals (item 2) share the cells' infos with
   obstacles: a cell gives its info back once it holds no obstacle,
   unit or aircraft goal. The cells' zones (`calculateZones`) are found
   as the map is classified, before any footprint: in blocks of ten by
   ten cells, each cell joins its left and upper neighbors of its type
   (a cell's zone kept in 14 bits), the zones are renumbered, each of
   the 16 layers takes one more, each block keeps its own tables of
   zones joined across water (any type with the water bit, so rubble
   too), rubble, cliffs and fences, and the map's tables join zones
   across blocks (hierarchically, for the same type), as terrain (an
   obstacle counting as clear), for crushers (a fence's cell beside a
   clear one), and then over water, rubble or cliffs, which a cell's
   left neighbor skips once it joined as terrain or for crushers, but
   its upper neighbor does not. Each footprint's changed cells lose
   their zones and take one back from a neighbor of their type
   (`updateZonesForModify`), and the zones are due again at frame 2
   (later, within 300 frames), when the pathfinder's update calculates
   them instead of finding paths. A fence's bounds have no high corner
   set; it is taken to lie past the map, the stack's value the
   community's retail-compatible build finds off the destroy list. The
   terrain's bridges each have a layer of their own cells
   (`PathfindLayer`), allocated as the map's are over the bridge's
   bounds in whole cells (the original's margin, `PATHFIND_CELL_SIZE/100`,
   is 0 in integers), a cell more each way, within the map and short of
   its high edge (where `REAL_TO_INT_CEIL` adds one more to a whole
   number). After the ground's cliffs are pinched, each layer cell is
   classified (`classifyLayerMapCell`), first releasing any old cell info
   unconditionally as `PathfindCell::reset` does, unlike `releaseInfo`'s
   guarded release, so reclassification returns it to the pool: clear
   with all four corners on
   the bridge (within its bounds and either triangle of its corners,
   `Point_In_Triangle_2D`); otherwise impassable, or blocking the bridge
   if some corner is on it; a cell a side crosses (`LineInRegion`, each
   side pushed out by 0.51 of a cell, then by twice that) blocks it;
   else a cell an end crosses (pulled in by a cell) is clear, and one an
   entry line crosses (pushed half a cell off the end) is clear and
   connects to the ground cell, which connects back. Where a
   non-impassable layer cell that is not an entry has the bridge's
   plane (`PlaneClass`, normalized with `Inv_Sqrt`) less than 10 above
   the ground at its middle, the ground cell blocks the bridge (unless
   an obstacle). The ground
   cells just off the ends (0.7 of a cell along the bridge) are its
   start and end. Each layer takes the next zone after the ground's
   (unused ones too), which its cells take; the blocks of a used layer's
   start and end cells (by truncating division, so -1 is the first), and
   of every ground cell leading onto a layer, interact with bridges, and
   a clear ground cell leading onto a layer joins its zone
   hierarchically. A footprint's `updateZonesForModify` clears the flag
   of the blocks it touches. A search reaching a cell that leads onto a
   layer (`checkChangeLayers`) opens the cell at its place on the other
   at the same cost, and a hierarchical search through a block that
   interacts with bridges expands the layer through its ends. Landmark
   bridges' and walls' layers are ported, so every stock map's zones are
   known; more zones than the original's 24,000 are still an error. Units' positions share the infos too
   (`updatePos`): whenever an object with an AI moves to a new integer
   position (`REAL_TO_INT`, truncating, of x and y, which
   `setTriggerAreaFlagsForChangeInPosition` keeps for every object but
   projectiles and inert ones, from placement on), a mobile unit moving
   on the ground stands on the cells its goal would claim around the
   cell under it (or the nearest corner), leaving the ones it stood on;
   a unit not moving on the ground leaves them, and so does a rider
   leaving the world. A cell whose goal unit stands on it is fixed
   (`UNIT_PRESENT_FIXED`); a unit cannot stand on a cell another fixed
   there, and a cell keeps its info while anyone stands on it. Before
   the map is ready nothing is marked, though the integer position is
   kept. The trigger areas entered and exited are not kept. A move
   (placement included) sets the `OFF_MAP` status unless the object is
   strictly inside the map's extent (the first boundary); on the stock
   maps 7,510 objects are off the map after frame 1.
   Where a unit may end a move (`checkDestination`): an aircraft that
   adjusts its destination (its current locomotor hovers or has wings,
   even on the ground) minds only other aircraft's goals; other units
   need the cells around the destination's cell on the map, not
   obstacles (but those of the obstacle the unit's AI ignores) or
   impassable, and not an ally's goal, nor the goal of an
   enemy standing on it (the ignored obstacle's goal does not count), unless it could crush the enemy (an unmanned
   or non-crusher cannot; whether a crusher can is an error). The
   nearest such place (`adjustToPossibleDestination`): a destination off
   the map fails; one the unit can claim in its zone stands; otherwise
   the cells around it are tried in a square spiral (one right, one
   down, two left, two up, three right, and so on), until 400 have been
   tried, for a passable cell in the unit's zone (zones for its
   locomotors' surfaces, as a crusher if it is one, and as terrain from
   an obstacle). Each such cell becomes the destination even when the
   unit cannot claim it, and the first it can claim ends the search.
   The search is an error where the zones or cells are unknown. Paths
   are found as moves ask for them (item 7). Not ported: removing
   footprints.
7. Moves (`crates/logic/src/ai/moving.rs`): `aiMoveToPosition` from
   the AI or a player, through `aiDoCommand` (the dead, a computer
   player's sleeping units, and a player's command to a module whose
   `ForbidPlayerCommands` is set ignore it) and `privateMoveToPosition`
   (an immobile or disabled object stays), clears an idle unit's
   machine (its goal position zeroed), sets the goal through
   `setGoalPositionClipped` (a player's position is kept half a
   partition cell inside the map's extent; an aircraft significantly
   above the terrain keeps at least its current locomotor's preferred
   height from the edge instead), clears its blocked state, keeps the
   command's source and enters `AI_MOVE_TO`; each change of state wakes
   the AI module next frame if it sleeps longer. A dozer's or worker's
   move or path command clears `ACTIVELY_CONSTRUCTING`, and a player's
   also cancels the build or repair task it is running before the base
   command and resets its primary machine to idle (a dozer idles; a
   worker moves to its own position). The forbidden-command gate applies
   to position moves and entering, not yet to the other moving commands.
   Entering
   (`AIMoveToState`, `AIInternalMoveToState::onEnter`): the current
   locomotor restarts its donut timer (an ultra-accurate one keeps the
   destination as given), the AI starts moving, the destination moves
   to the nearest cell the unit can claim and reach
   (`adjustDestination`: the destination's cell, then the square
   spiral of up to 400 cells; not cliffs, nor, for a human player's
   unit, outside the logical extent; reachable through the zones,
   `clientSafeQuickDoesPathExist`, from the unit or else from the
   destination) or, failing that, snaps to the nearest goal
   (`snapClosestGoalPosition`), and is claimed; then the path is
   requested and queued (`queueForPath`, once per object, 511 at
   most), the extra distance is 0 and the speed as fast as possible.
   The logical extent is set (the terrain's first boundary in whole
   cells, less one) only when the pathfinder's update finds paths, so
   before the first, a human player's unit can end a move only in the
   first cell, which the spiral reaches from destinations near the
   corner. The state's update notes the frame while it waits.
   The pathfinder's update serves the queue from its head
   (`processPathfindQueue`) until its searches have given back 5,000
   cells. A unit still waiting computes its path (`doPathfind`,
   `computePath`): the old path goes and, to a destination its surfaces
   can stand on (`validMovementPosition`, truncating), `findPath` checks
   that the zones join the ends, marks the zone blocks a hierarchical
   path crosses passable, then searches the cells. The hierarchical
   search (`internal_findHierarchicalPath`) is an A* over the blocks'
   edges, outward from each edge's middle, stepping only through an
   edge cell that already holds an info, as retail Zero Hour does; it
   reaches the goal's block in the goal's zone, and marks passable the
   blocks of its cells and those within a block's width of its start
   (with no such path, every block is). The cell search
   (`internalFindPath`) needs a goal the unit can claim in its zone (as
   terrain from inside an obstacle) and keeps the original's open list,
   sorted by total cost with a new cell after those costing the same.
   Each cell expanded first opens the cells on Bresenham's line to the
   goal, at half a step each from the one before, while the way is clear
   (no pinch, cliff, unpassable block, ally fixed there or enemy it
   cannot crush); then the eight neighbors, a diagonal only beside an
   open orthogonal one. A step costs 10, or 14 diagonally, plus 4, 8 or
   16 for a turn of 45, 90 or 135 degrees, 24 into a pinch, 98 onto an
   unpinched cliff less than a cell higher or lower, 42 near
   allies moving within ten cells of the start or for allies fixed there
   (which mark the path as blocked by allies), 1,000 for a block not
   marked passable or an obstacle; the remaining cost is ten a cell
   along the longer axis and five along the shorter. A human player's
   unit stays within the logical extent, a dozer may cross its own
   side's structures, and a unit starting where it cannot stand tunnels
   out. The path is built back from the goal (a pinched goal reached
   from an unpinched cell gives way to that cell) through the middle or
   corner of each cell, with the unit's own position first, and is
   optimized: each anchor links to the farthest node it reaches in a
   passable line (`isLinePassable`), onto an unpinched cliff, one
   diagonal step away, or along a straight run of steps on an axis or
   diagonal, the run checks carrying their last differences into those
   after them as the original's do. The ground path's width check
   (`isGroundPathPassable`) looks each cell up on its own layer and lets a
   narrow cell past only when it is a non-ground cell following another
   cell of the same bridge layer; a step from the ground onto a
   deck must be as wide as the path on both, so a group path keeps its
   entry node. The searches take their cells'
   infos from the pool and give back those of the cells on their lists.
   An ultra-accurate locomotor ends the path exactly at the destination;
   the locomotor's goal becomes the path, the unit claims the path's end
   and stops waiting, and its state's update takes the path, keeping the
   goal it is for and giving up its one more repath. With no path found
   and none kept, the unit takes the closest path (`findClosestPath`,
   with no cost factor) and tries again later (`m_retryPath`): from
   where it can stand and move (no enemy it cannot crush fixed around
   it, allies moving counting when it is blocked and stuck), a
   hierarchical search that settles for the block cell nearest the goal
   marks the blocks passable (every block without one, or when the unit
   starts where it cannot move, which tunnels out); the cell search then
   keeps, among the cells it closes that the unit could claim (from a
   stuck start, only those it can stand on), the nearest the goal by
   squared cell distance (plus its cost so far, squared over a hundred,
   times the factor), skips a cell over twice as far as the nearest
   unless a hierarchical path was found, fewer than 2,001 cells were
   opened and the nearest is at least 1,000 squared cells away (ten by
   ten by the cell size, as the original mixes units), and, on
   reaching a goal it cannot claim (unless the goal is the ignored
   obstacle's, airfields' cells taking over the ignored obstacle), goes
   on for a closer cell without opening more. The goal's path, or the
   nearest cell's (whose middle becomes the requested destination), is
   built and optimized as above, around moving units when it is blocked.
   Following it, the
   state measures the distance left (`getLocomotorDistanceToGoal`: on
   the ground, along the path past its closest point, or straight to
   its end when that is longer or the path's distance is under a cell)
   and the locomotor heads for the point `computePointOnPath` gives: the
   closest point on the optimized path, segment by segment, then the
   end of its segment if in a passable line (or the next segment's
   middle, past half way or within a unit of the end, if passable too
   and the end can be optimized past), else half way along what is left
   if far off the path and passable, else farther along the segment the
   closer the unit is to it. The point is cached and comes back up to 20
   times while the unit stays within a tenth on each axis. The speed is
   the desired one within the locomotor's top speed for the body's
   damage, a blocked unit slowing to its blocked speed and then by 5% a
   frame (one no longer blocked picking up by 5% a frame, from at least
   a fifth of that speed). The locomotor's move toward the point
   (`locoUpdate_moveTowardsPosition`) stops holding the position, stops
   braking far enough out to stop from top speed, pushes a ground unit
   standing on terrain it cannot cross on its current layer back toward
   valid cells (`fixInvalidPosition`, not a dozer, not one already
   leaving; the unit's movement checks read the object's layer, while a
   garrison exit uses the ground layer and a transport's rider check the
   container's layer), counts
   from the straight distance when that is longer (braking past twice
   the path's), and marks the unit as driven with a null motive force.
   A unit still blocked slows to its speed and only turns toward the
   point; otherwise legs turn toward it (wandering from side to side if
   they wander) at the turn rate, twice as fast ultra-accurate, and
   push along the new facing toward a speed that drops the more they
   turn, none past 45 degrees, down to the least speed within braking
   distance (`calcSlowDownDist`'s 5% fudge), with no more force than
   needed; a unit that was braking slides straight at its forward speed
   (`getForwardSpeed2D`, with its axis-by-axis quirk), at least a third
   of a cell a second, not past the point. Climbers
   (`moveTowardsPositionClimb`) set `CLIMBING` once the goal is more than
   a cell above or below, back toward a drop with the desired angle and
   speed delta inverted, divide the desired speed by
   `4 * max(|ground - z|, 1)` on a slope, clear `CLIMBING` once level,
   and otherwise brake and push as legs do. Treads turn toward the point
   too (the angle they had to turn slowing them likewise, or to 60% of
   their speed within two cells while still turning), brake once closer
   than they would coast to a stop (two thirds of their speed over the
   time braking takes), harder the closer, up to five times, stop
   braking past twice that distance and a cell, and while braking slow
   by their braking past the stopping distance, by half of it past
   three quarters of it, else keep their speed. Then the height behavior
   runs, and the unit is an airborne target above the locomotor's
   targeting height. A behavior that overrides `aiDoCommand` handles its
   own commands before the base: a flight deck records or resets its
   designated order and never moves, so a stock airfield ordered to move
   is a no-op rather than a stop. An AI module whose move has no such
   override and is not one of the ported base modules still stops by name,
   and `locoUpdate_moveTowardsPosition` handles `LOCO_OTHER` and any
   unknown appearance with the upstream default
   (`moveTowardsPositionOther`).
   A move-to, attack-move-to, enter, follow-path or follow-waypoint-path
   on an `OBJECT_STATUS_IMMOBILE` object, and an empty follow path, fail to
   `AI_IDLE`; an enter failure also runs `AIEnterState::onExit`, clearing
   the ignored goal and invalid-position allowance, and a move out of the
   way fails its temporary state, destroying the path and clearing the
   moved-out-of-way flags. The remaining states built on the internal move
   (a jet's landing, a combat drop, docking or evacuation legs, a guard
   return, a wander, and a chase's direct internal entry) still stop by
   name until their callers select the failure state.
   `AI_DEAD`'s exit only clears the drawable's dying condition, so it
   is a no-op. A stuck unit's path is patched (`patchPath`): its old path is
   scanned backwards from the end
   while its cells can be passed, with the two-cell window for transient
   units; an A* search to any old-path cell past the first it cannot pass
   prepends the old tail and optimizes the result. A unit with no old
   path takes `findClosestPath`. A failed patch gives up the old path,
   waits one second (30 frames), snaps the final position (no move state
   stores it yet), clears the locomotor goal and the blocked and stuck
   flags. A move state's own
   repath requests the path and then starts the move, clearing the stale
   blocked flags.
   Following a path (`aiFollowPath` and `aiFollowExitProductionPath`,
   through `aiDoCommand` as above, then `privateFollowPath`): an
   immobile or disabled object stays; an idle unit's machine is cleared
   (with its goal path), its goal set to the path's last point, the path
   kept as its goal path, the command's source kept, and the object to
   ignore as an obstacle taken (`ignoreObstacle`); it enters
   `AI_FOLLOW_PATH` (or `AI_FOLLOW_EXITPRODUCTION_PATH`, which also lets
   it path through units, no longer blocked and stuck, and keeps its
   destination as given). The state (`AIFollowPathState::onEnter`) heads
   for the first point through `AIInternalMoveToState::onEnter`,
   adjusting the destination as the state was made to; then, with a
   next point, the unit is to go past this one by the distance to it
   (four cells more if another follows) and adjusts no more, and at the
   last it adjusts as the path's end may be, a projectile's current
   locomotor becoming precise in height. Its update sets the machine's
   goal to the point and runs the internal move; a move that ends goes
   on to the next point (a failed one retries up to its count),
   skipping points within a cell, and a projectile's locomotor becomes
   precise on the last segment. `AIFollowPathState::onExit` ends the
   move, stops pathing through units and clears precise height. Not
   ported: following by other AI modules (a worker's and a supply
   truck's are). While `computePath` searches, the
   pathfinder ignores the unit's ignored obstacle
   (`setIgnoreObstacleID`): `validMovementPosition` passes its cells,
   and `internalFindPath` compares terrain zones when the goal is on it;
   `checkForMovement` passes cells the obstacle stands on. A unit leaving
   its factory through units takes a quick path
   (`computeQuickPath`: straight from where it stands, at the
   destination's height, to the destination on the ground; an
   aircraft's is an error), and paths through units no more, its goal
   the destination; idle allies standing on the cells along the line
   (`moveAlliesAwayFromDestination`) would move away from it, an error,
   as is a line off the ground layer. Physics' `onCollide` ignores the obstacle either object's AI
   ignores. Before that return, an infantry that ignores a
   `DISABLED_UNMANNED` vehicle takes it over: the disable is cleared,
   the vehicle is marked captured, defects to the infantry's team with
   detection time 0 (its contained, under-construction, sold and
   same-default-team early returns still leave the other effects),
   takes the infantry's script name, and the infantry is destroyed.
   Non-infantry and reciprocal-ignore collisions still return without a
   push. `processCollision` leaves alone a unit ignoring
   collisions for a while (`setIgnoreCollisionTime`) or pathing through
   units. Healing searches and
   `wakeUpAndAttemptToTarget` skip units that are not idle. The moving
   model condition is the drawable's and is not kept.
   Following a waypoint path (`aiFollowWaypointPath`, then
   `privateFollowWaypointPath`, as above) enters
   `AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`: its update sets the
   machine's goal to the waypoint and runs the internal move. On
   entering (`AIFollowWaypointPathState::onEnter` and `computeGoal`),
   the goal is the waypoint on the ground (on a wall, at the wall's
   height and layer), the path extra distance a tenth of a cell and the
   ground lengths of up to five first links ahead
   (`calcExtraPathDistance`), and the destination adjusted (by a unit
   moving on the ground) only at the path's last waypoint (no link that
   does not lead back, `hasNextWaypoint`), a projectile's current
   locomotor becoming precise in height. An offset goal off the map is
   pulled back on; a waypoint itself off it does not adjust and is
   appended to the path, and a last waypoint the unit cannot reach ends
   the state. A move that ends goes on to a random linked waypoint, not
   the one it came by, and the unit idles at the end.
   `AIFollowWaypointPathState::onExit` clears precise height and
   ultra-accuracy. Not ported: other AI modules' following.
   `RailedTransportAIUpdate`, every frame, finds its paths first
   (`loadWaypointData`: in each of 32 slots, the first waypoints named
   its prefix with `Start` and `End` and the slot's two-digit number),
   runs the AI update and makes its current locomotor ultra accurate.
   With no path yet it follows the one whose end is closest to it
   (`pickAndMoveToInitialLocation`, over as many first slots as paths
   were found) and is in transit; within 5 of that end, or idle, it no
   longer is. With no path end found (the original only asserts), it
   follows no waypoint: a mobile object's machine is cleared into idle
   without idling its riders, an immobile or disabled one stays as it
   was, its current path stays invalid and transit ends.
   `RailedTransportAIUpdate::aiDoCommand` ignores a player's
   move, move to an object, attack move, enter, follow path, waypoint path
   and get-healed command before the base AI dispatch, leaving the machine,
   its goal and its last command source unchanged; the two commands it lets
   through, execute-railed-transport and evacuate, are not modelled. AI and
   script commands take the base path. A player's `STOP` still clears its
   machine, and the player attack, guard and dock paths outside `moving` do
   not consult the filter. The dock it opens as it arrives is not kept:
   only docking reads it, and a `RailedTransportDockUpdate` with no one docking or
   unloading does nothing.
   `Pathfinder::crc` adds the extent (low `(0, 0)`, then high x and y),
   `m_isMapReady` and `m_isTunneling` one byte each, a zero obsolete
   `Int`, `m_ignoreObstacleID`, the 512-entry request array, its head
   and tail, the wall count, the 128-iteration wall loop,
   `m_wallHeight` and `m_cumulativeCellsAllocated`. Retail 1.04's wall
   loop adds `m_numWallPieces` 128 times, not the wall array, because
   `&m_wallPieces[MAX_WALL_PIECES]` aliases the adjacent count; the
   community tree preserves this under `RETAIL_COMPATIBLE_CRC`, and the
   port hashes the same bytes, so wall pieces affect the digest only
   through their count. The port keeps retail's 512-slot ring shape:
   `queue_head` is hashed, live requests occupy `queue_head`,
   `queue_head + 1`, ... modulo 512, taken slots are `INVALID_ID`, and the
   tail follows from head and length, so the digest matches after
   dequeues (`reference/ea-AIPathfind.cpp:5664-5685,5928-5942`). The cells,
   zones, layers, logical extent, open and closed lists,
   `m_moveAlliesDepth`, and the Rust-only `unknown`, `infos_in_use` and
   `start_alias` are not serialized. Nothing calls it yet: no frame-level
   CRC dispatcher is ported.
8. The partition's closest object query (`getClosestObjects`, with
   `FASTER_GCO` defined) is ported for distances between bounding
   circles across the ground (`FROM_BOUNDINGSPHERE_2D`) and between
   bounding spheres (`FROM_BOUNDINGSPHERE_3D`, each centered its
   `getZDeltaToCenterPosition` above its position), and with it
   `iterateObjectsInRange` from an object, which takes every object
   within range the filters allow (its callers so far do not depend
   on the iterator's sort). `init` files
   every cell offset across the grid, row by row, under the least
   distance in whole cells between points of the two cells (from their
   corners, in double precision through a single precision square root,
   with the ceiling's quirk). The search goes out ring by ring from the
   object's cell to the range in cells (`worldToCellDist`, again with
   the quirk), each cell's objects front first and each object once: an
   object nearer than the best so far (at first the range, compared
   strictly) that the filters allow becomes the best, and the first one
   found ends the search with its ring. As in the original, an object
   whose circle is within range but whose cells lie beyond the searched
   rings is not found. The repulsor filter allows an object with the
   repulsor status, or a living enemy that is a structure or not inert
   and is able to attack (an error: weapons are not modelled); stealthed
   objects are rejected unless detected or disguised.
9. The art's pristine bones (`crates/logic/src/art.rs`, with the W3D
   reader in `crates/formats/src/w3d.rs`), which logic reads for spawn
   points, exits, fire points and parking places, are ported:
   `validateCachedBones` makes the state's model (the
   asset manager loads `Art\W3D\<name>.w3d` on demand, the first
   prototype of a name winning, and its HLod's hierarchy tree likewise;
   a scaled copy only beyond its 0.01 epsilon, which scales the tree's
   translations) and poses it with `HTreeClass::Base_Update` under a
   root transform scaled by the drawable's scale, or, if the state has
   an animation, with its first one (`Get_HAnim` of `hierarchy.anim`,
   loading `Art\W3D\<anim>.w3d` on demand; a missing one leaves the base
   pose) at its first frame, or its last with
   `PRISTINE_BONE_POS_IN_FINAL_FRAME` (`HTreeClass::Anim_Update`: each
   pivot the animation covers, below its hierarchy's pivot count, then
   translated by its x, y and z channels' values times the copy's scale
   and turned by its quaternion channel's, each the identity outside its
   frames; a whole frame blends nothing). Each pivot's base is
   its translation then its quaternion's rotation, chained on its
   parent with `Matrix3D::Multiply`'s x87 order of operations, which at
   the logic's 24-bit precision is single-precision arithmetic. Each
   public bone name (`GlobalData`'s standard ones, then the state's),
   lowered, is found as a pivot other than the root (the first of the
   name), then `name01` onward until one is missing. Each model draw
   module gives the bones of the state `findBestInfo` picks for the
   drawable's condition (without its ignored conditions, the state with
   the most of its bits, then the fewest others, the first of equals).
   The condition kept is the drawable's `NIGHT` and `SNOW` (the map's
   time of day and weather, when models follow them, then the map
   object's `objectTime` and `objectWeather`, looked up after its
   upgrades), its weapon set's conditions, its body's damage, a
   transport's `LOADED` and an open container's door; an
   object under construction or sold is an error, and the other
   conditions modules set are not kept. A raw animation
   (`HRawAnimClass::Load_W3D`) is registered by its hierarchy's and its
   own names, the first of a name winning, with its hierarchy (loaded
   on demand) for its pivot count; channels for pivots past it are
   dropped, a pre-3.0 one's pivots shift by one, and the last channel
   of a type for a pivot wins. Its chunks are read as `ChunkLoadClass`
   reads them from the file: a sub-chunk is not bounded by its parent,
   so five stock saboteur animations, whose first channel is followed
   by four stray bytes, read a junk header whose size seeks past the
   file's end, and load with the channels before it; a raw animation that
   fails to load is an error. Compressed animations
   (`HCompressedAnimClass`) decode time-coded and adaptive-delta channels
   against their hierarchy's pivot count, dropping channels past it and
   keeping the last of a type; morph animations (`HMorphAnimClass`) load
   their pose animations on demand and sample the two pose frames around
   each whole morph frame, lerping translations and slerping orientations
   through the file's pivot-channel map. `Fast_Slerp` uses the retail
   `WWMath` tables (`Fast_Acos`/`Fast_Sin`, `Float_To_Int_Floor`), whose
   entries come from the platform's double `acos`/`sin`. Short quaternion
   channels read the four values `Get_Vector_As_Quat` reads, with zeros
   past the channel data. All 9,000 stock W3D files
   read (one stock animation's last chunk runs past its end, where the
   asset manager stops), with 4,117 raw and 21 other animations, and
   every HLod's tree is among them. Meshes keep their names
   (`Container.Mesh`, or the mesh's own) and vertices
   (`MeshGeometryClass::read_vertices`); a mesh without its header, or
   whose vertices are short, does not load: all 71,487 stock meshes do,
   with 3,653,899 vertices. Not ported yet: a name found only
   as a sub-object (whose transform
   depends on whether the hierarchy was evaluated before), and the
   name keys each cached bone allocates.
10. `PlayerList::newMap`, which ends `startNewGame` after its partition
    update, and `PlayerList::update`, from `AI::update` after the
    pathfinding queue (`crates/logic/src/ai_player.rs`). A computer player's
    `AIPlayer` starts its team and structure timers at 2 and, for a campaign
    AI, turns off unit building; an `AISkirmishPlayer` also starts the
    front/flank base-defense counters and angles at zero and
    `cur_warehouse_id` at `INVALID_ID`, and dispatches `processBaseBuilding`
    to `ai::skirmish_build::process_skirmish_base_building` after
    `doBaseBuilding`'s can-build-base and timer gates. `new_map_for` sends a
    skirmish player through `build_assistant::adopt_skirmish_build_list`: its
    side's `SkirmishBuildList` is copied with `Location` Z cleared, `Rebuilds`
    as a signed value, the building name, template, initial flag and
    `AutomaticallyBuild` kept, and script, health and priority defaulted; the
    newest live command center controlling the player gives the start,
    leaves the pathfinder and is destroyed; every command-center entry is marked initially built and the
    last one's position is the base position; the start's 3x3 cell of the
    maximum pathfind extent chooses a rotation when `RotateSkirmishBases` is
    set (zero otherwise), 3*PI/4 is added, and each entry's offset from the
    base position is turned with `newX = x*cos - y*sin` and
    `newY = y*cos + x*sin`. The original's second loop looks up the head
    entry's template, so a list whose head is not a command center does not
    move. A missing side list adopts nothing, skips the factory scan and
    base-center measurement, and still builds or adds a rebuild to the
    existing list; a list with no command-center object is installed
    unadjusted and its center is measured. The map's `BuildListInfo` carries
    `automatically_build` and `priority_build` as runtime AI state, defaulting
    to true and false like the constructor; the map chunk has no bits for
    either, so a parsed entry keeps those defaults. Adoption copies the
    side's `AutomaticallyBuild`, the priority helper marks script-requested
    entries, and the rally offset is not carried. The legality queries
    accept a null builder: relationship neutral, no enemy or clear-path
    rejection, while immobile and disabled objects still block;
    `calcClosestConstructionZoneLocation` uses that for its wiggle and
    keeps the original `valid`-starts-false quirk, zeroing an initially
    legal site. `onStructureUndone`'s score-keeper call is not ported. A
    campaign `newMap` puts each factory it finds at the head of the build
    list with no rebuilds (its loop over the entries then starts from the
    list's old head, so these are skipped), takes the base's center and
    radius, gives each entry that is not initially built one more rebuild,
    and builds the initially built ones now: `buildObjectNow`, with
    what would be cleared from the site (`iteratePotentialCollisions`) and a
    neutral or allied unit that would be moved each an error; a structure's
    pathfinder footprint is added, removed (now ported, clearing impassable
    cells within two cells) and added again, while a unit is registered at
    its own position. Then the entry's name, health and unsellable flag are
    set as map properties, the status cleared, the upgrades updated, the
    entry's script run as the made object, and `checkForSupplyCenter` run,
    whose desired gatherers come from `AIData` at
    the global difficulty (normal; choosing another is not ported). Its
    rally point stays: the original's `gotOffset;` never takes effect.
    `update` runs `doBaseBuilding`: the timer falls to ready on frame 1, when
    `processBaseBuilding` walks the list. `findDozer` finds the closest
    idle dozer, skipping one with a build task, and falls back to one with
    a repair task; none means `queueDozer`, whose factory search
    (`findFactory`, `isPossibleToMakeUnit`, `Player::canBuild` with
    prerequisites and `canBuildMoreOfType`) and queueing are ported. A
    dozer places and builds its structure. No work order is kept. The entry's
    script runs as the built object; unit building follows the player's
    switch, off for a campaign AI and on for a skirmish one, and scripts can
    turn it on or off. A skirmish player's `processBaseBuilding` is
    `ai::skirmish_build::process_skirmish_base_building`: it keeps the map
    entries in order. A lost or captured object clears its ID and waits
    `RebuildDelayTimeSeconds * 30`, except that a lost building adopting its
    GLA rebuild hole keeps the hole's ID; an unfinished structure owned by
    the player whose builder is missing, captured or unmanned clears the
    builder, queues a dozer and resumes construction. Selection is
    `ai::dozer::choose_skirmish_build_entry`: the first safe priority entry
    wins regardless of `AutomaticallyBuild` or rebuilds; otherwise an
    automatic entry needs a dozer that can make it and a positive or
    unlimited rebuild count. The first non-cash `FS_POWER` entry is forced
    while the player is under-powered or the entry is automatic, unless it
    is equivalent to the chosen plan or a power plant is already under
    construction. It is remembered before the ordinary rebuild and dozer
    gates, so one with no rebuilds left can still be forced. An automatic
    entry with no dozer queues one while the player is under-powered. One
    building starts per pass; success decrements a positive rebuild count,
    clears ready-to-build and restarts the structure timer from
    `StructureSeconds * 30` with the poor or wealthy rate. `buildSpecificAIBuilding` marks the first matching,
    unbuilt, non-priority entry as a priority build and clears the build
    delay; a campaign AI does nothing. Debug messages and
    `m_frameLastBuildingBuilt` (read only by the unbuilt
    instant-construction branch) are not modelled.

    Skirmish base defenses are ported. `SKIRMISH_BUILD_BASE_DEFENSE_FRONT`
    and `_FLANK` resolve the player side's `BaseDefenseStructure1` from
    `AIData` `SideInfo`; the explicit structure actions use their named
    template. A campaign AI, a missing side or defense template, or an
    unknown template does nothing. A legal site adds one priority build
    entry on the circle of `baseRadius +
    SkirmishBaseDefenseExtraDistance`: fronts start at the first-nearest
    `Center<mpStartIndex+1>` waypoint and alternate the two front angles;
    flanks alternate `Backdoor<n>`/`Flank<n>` and return when the path is
    absent. A missing front path falls back to the enemy
    structure-bounds center (`currentEnemy`, else the first human; none
    gives zero bounds). Entries use the template's bounding-circle radius
    and `PlacementViewAngle`; the angle loop stops once the angle exceeds
    60 degrees, and the counter advances even when the site is blocked.
    The client's bib feedback is not modelled.

    `AI_PLAYER_BUILD_SUPPLY_CENTER` and `AI_PLAYER_BUILD_TYPE_NEAREST_TEAM`
    run `AIPlayer::buildBySupplies` and `buildSpecificBuildingNearestTeam`.
    `buildBySupplies` finds a friendly supply warehouse with enough boxes
    and no supply center near it, applying the 60/40 enemy-distance test
    only for a skirmish computer, and halves the requested cash down to
    100. A non-cash generator replaces the warehouse with the remembered
    `cur_warehouse_id`, offsets from it toward the script current player's
    enemy (its current enemy, else the first human) using the warehouse's
    bounding-circle radius; a cash generator offsets toward the base by
    three pathfind cells. When the initial `NO_OBJECT_OVERLAP` check fails,
    both actions run the square wiggle out to `2 * SUPPLY_CENTER_CLOSE_DIST`
    in two-pathfind-cell steps with `CLEAR_PATH | TERRAIN_RESTRICTIONS |
    NO_OBJECT_OVERLAP` and a null builder, then add a priority entry with one
    rebuild at zero Z. `buildBySupplies` adds its offset position even when
    no wiggle probe is legal; `buildSpecificBuildingNearestTeam` adds only a
    wiggle result, so an initially legal team position adds nothing, and its
    inner loops do not stop on their second probe as `buildBySupplies` does.
    The team position is its first (newest) member. A missing template,
    warehouse or team is a no-op. Client bib removal and debug logging are
    not modelled;
    a non-cash generator with no script current player or enemy keeps the
    centre at the origin instead of dereferencing null.
    Not ported: the partition's other queries, the single player rank
    points at the end of `startNewGame`, and every other part of the frame
    above.

The opt-in `crates/logic/tests/skirmish_headless_gate.rs` gate loads a real
stock skirmish map (default `Tournament Desert`; `IRON_DUNES_MAP`), runs the
skirmish start order with the supplied human and AI factions (default
`FactionAmerica`; `IRON_DUNES_HUMAN_FACTION`, `IRON_DUNES_AI_FACTION` and
`IRON_DUNES_AI_FACTIONS`, a comma list of up to seven factions giving one
mutually hostile computer slot per entry after the human slot), and advances
`IRON_DUNES_FRAMES` frames (default 900) without an unsupported stop. These
are headless port observations, not a retail trace comparison. At 12,000 frames the default America run reports `_LAUNCH_ATTACK1` at 5457, first AI attack at 9165, the human command center destroyed at 9651 and end frame 9650; Golden Oasis at 36,000 frames ends at 8052. The gate asserts no stop, frame
progress, starting buildings and dozer, build-list growth, an
`AISkirmishPlayer` for every occupied computer slot and the per-map civilian
types; from 30,000 frames it also asserts the AI's attack, the human command center's destruction and victory. The full gate refuses a map or slot that places no
starting building. `crates/logic/tests/skirmish_gate_maps.rs` runs the
setup-only path for `Tournament Desert`, `Eastern Everglades`, `Mountain Guns`,
`Rocky Rampage` and `Hovercraft`. `reference/` has no `VictoryConditions.cpp`,
so the exact `UPDATE` body is not line-verified.

`Thing::setPosition` and `setOrientation` align an object that sticks to the terrain's slope (`alignOnTerrain`, `makeAlignToNormalMatrix`): the normal is `getHeightMapHeight`'s, smoothed across the cell, or a bridge's plane on a bridge layer under the point, which also raises it a little. `setOrientation` keeps the cached position even where the alignment moved the transform's height. A Chinook's exit path passes through `ChinookAIUpdate::aiDoCommand` to the supply truck's.

Flying units' quick paths are ported with the jogs around tall buildings (`getAircraftPath`), the flight distance and hover movement; a winged aircraft's destination moves off the tall buildings its circling would clip (`circleClipsTallBuilding`), which does not read the ignored building. A Chinook in `MOVE_TO_COMBAT_DROP` or `DO_COMBAT_DROP` tells the path not to path around its goal object (`getBuildingToNotPathAround`), and `segmentIntersectsTallBuilding` skips that building's cells, but the combat-drop command requests its first path before entering `ChinookMoveToBuilding`, so that path still jogs.

Computer players short of a dozer queue one in a factory on their build list (`queueDozer`, `startTraining`, `ProductionUpdate::queueCreateUnit`), paying for it, and the factory counts its frames. A build or dozer-construct button queueing a unit follows the same `queueCreateUnit`: `requestUniqueUnitID` is taken before `queueCreateUnit`'s checks, so a refused press still consumes a production id. The queue, multiple-factory timing and parking gate are ported: a parking place reserves a space for a unit that uses one, a flight deck its one door, and each refuses a queue for such a unit while it has no free space or before its info is built. At the head of the queue, a unit the player is no longer allowed to build (`Player::allowedToBuild`: `can_build_base` for a structure, `can_build_units` for anything else) is cancelled and refunded unless it is a dozer; `cancelUnitCreate` refunds one template's current cost for the whole entry, releases a parking place's reserved space (a flight deck's unreserve is a no-op), removes the entry and lets no later entry advance that frame. That check is not `Player::canBuild`, so buildable overrides and status, prerequisites and limits stay at queue time; upgrade entries hold `PRODUCTIONID_INVALID` and are never matched. The factory exits are ported, including a parking place's: a queued unit reserves a parking space's door (a helipad unit is left `DOOR_NONE_AVAILABLE` at queue time and becomes `DOOR_NONE_NEEDED` at completion), and at completion the unit leaves by its reserved space or, with none free, waits and retries. Door animation waits for the door to be waiting open before the unit appears, while `DOOR_NONE_NEEDED` bypasses it; a jet appears on its hangar's internal bone and follows the exit production path to its parking space, and a helipad unit appears on `HeliPark01` (or the airfield's transform without it) and moves to its parking space. The generic `behavior_exit` query also answers a parking place, so a spawner or another non-production exit reserves and uses its space. A factory's current energy supply scales its build time each frame, as `calcTimeToBuild` does, so a brownout delays completion.

`GameLogic::destroyObject` and `processDestroyList` are ported: a removed object's slot stays behind without an ID or modules, as other objects hold indices. Destroying an object runs its ported `onDelete` work — an AI stops with its path gone, a container destroys its riders, an executed `CostModifierUpgrade` gives its `(EffectKindOf, Percentage)` production-cost change back to its controlling player and clears `executed`, a dozer or worker cancels its queued task, and a jet gives up its airfield's or flight deck's place and any runway it held — while an upgraded `PowerPlantUpgrade`, `PropagandaCenterBehavior`, `PrisonBehavior`, `NeutronMissileUpdate` and `POWTruckAIUpdate` still stop by name; an unupgraded `PowerPlantUpgrade` and `BattlePlanUpdate` have nothing to take back. Money crates pay and vanish, computer players clear their sites of trees and the like, and the original's function `static` in `getUpgradedSupplyBoost` is kept: the first upgrade looked up is used for every later one.

`moveObjectsForConstruction` sends allied and neutral units to a random place around a computer player's site with `aiMoveToPositionEvenIfSleeping`.

Wheeled movement and turning around a locomotor's pivot are ported. Treads read an uninitialized relative angle when the goal is within a tenth of the pivot; no angle is taken there.

The water grid is the client's mesh, which `TerrainLogic` asks for heights. It rests flat at its settings' height; `enableWaterGrid` finds those by the map's name, and a map no group names has no grid. `WaterRenderObjClass::update` is called once per client frame (`reference/ea-W3DTerrainVisual.cpp:355-366`), but its vertex animation runs only when the logic frame has changed (`reference/ea-W3DWater.cpp:1215-1221,1239-1245`), so the port simulates the same vertex heights in the logic once per `update_objects`. `WaveGuideUpdate` is ported: a wave guide disables itself on its first update, then, once a script re-enables it after `WaveDelay`, follows the `WaveGuide1` waypoint path from its first node (refusing a node with more than one link, or a path with no next node), computes up to 64 front points from `YSize`, `LinearWaveSpacing` and `WaveBendMagnitude` (the `Int` y step truncating as the original does), and each frame transforms them to the ground and applies the retail absolute-point dot product to set `WET`, topple and `WATER`/`FLOODED`-damage each object once, replacing a struck `KINDOF_BRIDGE` object with `WaterWaveBridge` and deleting the terrain bridge (`reference/ea-WaveGuideUpdate.cpp:117-143,156-243,248-309,313-347,353-370,550-755,758-869`). It destroys itself within 100 of the path's end. A struck bridge whose map has no `WaterWaveBridge` template stops by name; stock always defines it. Its front points also `addVelocity` to the grid: the logic-side grid keeps each vertex's height, velocity, preferred height and `IN_MOTION` bit, damping velocity by `0.93`, pushing it toward the preferred height by `3*Gravity`, and resting it when both are within one (`reference/ea-W3DWater.cpp:1217-1318,2476-2543`), so `isUnderwater` and `getWaterGridHeight` see the raised mesh water (`reference/ea-TerrainLogic.cpp:2143-2183,2222`). The mesh rendering, spray, shore, hit and bridge particles, looping and splash sounds, the drawable's `FLOODED` condition and shadow change, `m_disableRiver` and the radar refresh are the client's.

Landmark bridges now make their four towers and take a pathfinding layer, wall pieces fill the walls' layer, and objects placed on the map take the layer nearest their height; every stock map's zones are now known. Removing a wall piece clears its cells and drops whoever stood on it with falling damage.

Gates narrow only with a drawable, which the stock ones have; a pilot entering a vehicle is not ported. An empty container's stealth check reads past its list in the original, taken as nothing.

Weapons fired without a target deal their radius damage at once, through the bodies' damage; a module's weapon that names a projectile launches it through the same `fireWeaponTemplate` path, from the module weapon's barrel and keeping that weapon's projectile stream, and a projectile without a `ProjectileUpdateInterface` is put at its destination. A weapon with `RadiusDamageAngle` below PI damages only victims within that angle of its source transform's X axis, the primary victim included; the primary victim still bypasses the affects mask, and a directional weapon with no live source damages no one. The direction vectors are normalized with the retail `WWMath::Inv_Sqrt`, leaving a zero vector zero, and a coincident victim has dot product zero, so only a cone at least a quarter turn wide admits it. The no-radius `WEAPON_KILLS_SELF` early path is unchanged. A weapon with a `ScatterTarget` table fires each shot at a random unused entry scaled by `ScatterTargetScalar`, with the point's z on the ground and no victim object; the entry is consumed by replacing it with the last and popping, and the whole table is rebuilt when the clip reloads or auto-reloads. `load_ammo_now` leaves a full clip's reload delay and pattern alone unless the source shares its reload time.

A computer player's dozer places its structure where the build list says or wiggled out from there, paying for it and flattening the ground; an ordinary structure is then taken by the dozer to the dock and built. A line-build structure (`KINDOF_LINEBUILD`) takes `BuildAssistant::buildObjectNow`'s instant branch instead: one object at the entry's point, the dozer its producer, placed on the ground and on the pathfinder map, its create modules' `onBuildComplete` and partition-cell maintenance run, and the entry's object id and timestamp stored and marked under construction as `buildStructureWithDozer` does. The separate multi-object `buildObjectLineNow` is not used from the AI build path. A build-list entry whose template is a unit takes the same no-constructor instant branch: it is made on the player's default team with no under-construction status, its producer is the constructor when one is given, it is placed on the ground and oriented, its position is registered on the pathfinder map, its create modules' `onBuildComplete` and partition-cell maintenance run, and `buildStructureNow` stores its object ID and timestamp, clears any construction status, updates its upgrades, runs the entry's attached script as that object, and calls `checkForSupplyCenter` (a no-op for a unit). `onUnitCreated`'s score and creation notification, and the created voice, remain unported.

`BuildAssistant`'s sell list is ported on the object list. `sellObject`
ignores non-structures and duplicate IDs, sets construction to 99.9%,
marks `SOLD | UNSELECTABLE`, cancels and refunds production, runs the
contain module's `onSelling` (a garrison empties at once; a tunnel ejects
only when it is the last and then unregisters; other containers order
passengers out), idles the AI, kills the first parking interface's parked
units including a flight deck's grounded jets, and destroys the
structure's mines. After 45 frames construction falls by 100/90 per frame;
at -50 the owner receives `RefundValue` or `calcCostToBuild *
SellPercentage` through the original truncating `REAL_TO_UNSIGNEDINT`
without adding to `money_earned`, production is cancelled again and the
object destroyed. An object destroyed during the sale leaves the list
without a refund. When a capture changes ownership to a skirmish AI player
and the captured object is a faction structure, `Object::onCapture` calls
the same `sellObject`; `KINDOFMASK_FS` has the fourteen faction kinds and
excludes `FS_POWER`, so a pure captured power plant does not sell (one also
carrying another faction kind does), while human captures, skirmish captures
of non-faction or non-structure objects start no sale. `addObjectCaptured`
score accounting is not modelled. `Player::sellEverythingUnderTheSun` walks
the player's team prototypes, instances and members in `iterateObjects`
order, selling every faction structure, command center and `FS_POWER`
structure; the
`PLAYER_SELL_EVERYTHING` script action calls it, and a `SELL` command
button calls the same `sellObject`, so a structure starts selling and a
non-structure is left alone. A host must copy `GlobalData::SellPercentage`
into `ObjectList::sell_percentage`, which defaults to 1.0.

Dozers and workers obey moves from the AI; a move part of the way along a clear line takes a quick path.

An object's death runs its die modules. `DamDie` clears `DISABLED_DEFAULT` on every `KINDOF_WAVEGUIDE` object and leaves its other disabled types, and `TechBuildingBehavior` clears the captured model condition and puts the dead building on the neutral player's default team without a die-mux check. `DestroyDie` was the first ported; objects killed by weapons, by resting on the ground or by losing their mob die now reach the ported die modules. A neutron blast (`NeutronBlastBehavior::onDie`) takes the live objects of its map status within `BlastRadius` (center to center in 2D), except itself, aircraft and airborne targets when `AffectAirborne=No` and allies when `AffectAllies=No`: infantry die; every rider of every container is killed through `killAllContained` (an Overlord only through the contain on its first rider, and none when it is not redirecting; a transport's, heal pad's or `InternetHackContain`'s riders are erased and killed in place, without the exit path's re-registration or positioning, while a garrison's and tunnel's riders take those containers' own removal path and a cave's riders stay, because `CaveContain` keeps them on the cave tracker rather than the base list `killAllContained` walks); and each non-drone vehicle is left `DISABLED_UNMANNED`, idle and on the neutral player's default team, while a `CLIFF_JUMPER` bike is killed whole. `FlightDeckBehavior::onDie` kills each live jet in one of its spaces unless it is above the terrain and not taking off or landing. `HijackerUpdate` and `EMPUpdate` never implemented `DieModuleInterface`, and `NeutronMissileUpdate::onDie` clears only a client decal, so their deaths run their other die modules. After the die modules, the spawner notification and partition maintenance, a member's death runs its team prototype's `teamOnUnitDestroyedScript` as that team, with the prototype's controlling player current (`Team::notifyTeamOfObjectDeath` → `ScriptEngine::runScript`), before the rebuild-hole restart. An empty or `<none>` name, a missing or non-subroutine script, or no loaded script engine is a no-op. A plain `OpenContain` and a `MobNexusContain` run `OpenContain::onDie` when their die mux applies: `DamagePercentToUnits` deals each rider `maxHealth * percent` as unresistable damage with the `BurnedDeathToUnits` death type (a full share also kills a rider it leaves alive), the base `killRidersWhoAreNotFreeToExit` is empty, and `removeAllContained` puts each surviving rider back in the world at the container's position and layer with `Object::onRemovedFrom`; a nexus's `onRemoving` also clears `DISABLED_HELD`, applies its `ExitBone`, orientation and container-velocity options, scatters nearby as configured and lets a rider above the terrain fall. Their contain list, slot accounting and `LOADED` condition are not modelled, so riders are read from `contained_by` in entry-frame order; destroying or deleting such a container with riders still inside when the die mux does not apply stops by name until `contain::remove_from_contain` can remove them.

`BunkerBusterBehavior::onDie` checks its `UpgradeRequired` against the buster's controlling player's completed upgrades and busts the AI's current victim (the original records `m_victimID` in `update`; the port reads the AI's current victim at death): a `GarrisonContain` or `TunnelContain` removes each rider and gives it `OccupantDamageWeaponTemplate`'s damage and death types at 100, or runs `killAllContained` when no occupant weapon is named; a cave's riders stay, because `CaveContain` keeps them on the cave tracker, not the base list those methods walk. `ShockwaveWeaponTemplate` fires at the victim's position, or the buster's with no victim, even when the victim has no bustable contain. `DetonationFX`, `CrashThroughBunkerFX` at its frequency and the seismic simulation are the client's; the update arm keeps the module awake every frame.

`StructureToppleUpdate`'s die side checks its die mux, marks an existing AI dead, draws the topple delay from the logic stream, aims away from the attacker with a random `-PI/8` to `PI/8` spread (or a full random angle with no attacker), applies a scripted named-object topple direction when the engine has one, puts the delay-burst point at 90 percent of the average major and minor radius on the ground and runs the INITIAL phase's OCLs, then enters `WaitingForToppleStart`; the burst point uses the pre-script angle, a second death after the module has started is a no-op, and an OCL count above a nonempty phase's list is rejected as invalid data rather than reproducing the original's endless loop. Its falling update waits for the drawn topple frame, runs the DELAY phase's OCLs on each burst interval (the interval uses `MinToppleBurstDelay` as the deterministic stand-in for the client random stream), then accelerates by `0.02 * sin(angle) * (1 - structural integrity)` while multiplying the integrity by `StructuralDecay` and clamping it at zero. Once `PI/2 - accumulatedAngle` is at most `PI/6` it fires `CrushingWeaponName` without a target at 25-unit spacing across each damage line and runs that line's FINAL phase OCLs, then clamps the accumulated angle to `PI/2`, applies a final crushing pass and the FINAL phase once more, stops the BoneFX timers, stands the rubble upright at its current z rotation and turns it about z to the topple direction, and sleeps forever on that same update. The model conditions, body particle systems, FX lists, particle systems, deselection and client random stream are not modelled. `UpgradeDie` removes its producer's named object upgrade when its die mux applies: it looks up the producer and the `UpgradeToRemove` name, and a missing producer, unknown name or producer without the upgrade is a no-op. Removing the upgrade clears the producer's completed bit and resets each triggered upgrade module's mux without undoing the upgrade's effects.

Point defense lasers fire at their targets with the temporary weapon's range checks, and their lasers' damage lands at once; self-healers wake when hurt; PoisonedBehavior takes its dose again until the poison runs out or healing cures it.

A unit off the map going off it takes a straight path, as it cannot search.

SlowDeathBehavior picks among its applicable deaths by overkill, sinks or flings the object, runs a random one of each phase's OCLs and weapons and destroys it; the level of detail's slow death scale is taken as 1, and the FX lists are the client's. The helicopter's, battle bus's, jet's and neutron missile's variants are ported. `PercentDamageToPassengers` reaches every ported container's list: a transport's, Internet Center's, bike's, helix's or overlord's own (an activated overlord's first rider's list instead when that rider has a contain), a garrison's, a plain `OpenContain`'s or `MobNexusContain`'s `contained_by` riders in entry order, a heal pad's, a parachute's rider, or a tunnel's or cave's shared tracker. The neutron missile's is the base one, then counts from its first update frame: each enabled blast ring topples objects in its outer radius away from the missile and deals its maximum damage inside the inner radius or a linear falloff clamped to its minimum (the original's push force is commented out), and marks objects in the radius burned at its scorch delay; disabled rings are skipped. The ground FX, scorch mark, tree-shadow change and other client effects are omitted.

Mines follow their health with detonations, drain once their creator dies, expire immunities and run their detonation creation lists; missile launchers open and close their doors by their power's timer, waiting `DoorWaitOpenTime` after a matching power before closing over `DoorCloseTime` or half the time to the next ready frame, whichever is sooner; FireWeaponWhenDeadBehavior fires its weapon. Units clearing mines do not set them off: they take or refresh immunity and, with a free slot, wake the mine.

FireWeaponWhenDamagedBehavior's reaction and continuous weapons fire by the body's damage state; a hijacker converts the object its AI is entering or attacking, or any valid target when it has no AI.

FlammableUpdate lights, hurts and burns its object, and starts its fire spreading; `FireSpreadUpdate` then creates its embers, picks the closest object by center within `SpreadTryRange` whose first `FlammableUpdate` would ignite, tries to ignite it, and sleeps a random `MinSpreadDelay`-to-`MaxSpreadDelay` (at least one frame). Client embers and persistence are not modelled.

Every behavior module carrying `DamageModuleInterface` walks the body's `onDamage`, `onHealing` and `onBodyDamageStateChange` in module order. The stock callbacks that do nothing are skipped, among them `OpenContain`'s and its subclasses' damage and healing callbacks (and the state callback wherever the subclass does not override it), `GarrisonContain`'s and `OverchargeBehavior`'s damage and healing callbacks, `BoneFXDamage`'s and `TransitionDamageFX`'s damage and healing callbacks, `FlammableUpdate`'s, `SpawnBehavior`'s and `OverchargeBehavior`'s state callback, and `BridgeTowerBehavior`'s state callback. All 26 stock modules registered with `DamageModuleInterface` are classified for `onDamage`, `onHealing` and `onBodyDamageStateChange`: seven have non-empty state callbacks (`BoneFXDamage`, `TransitionDamageFX`, `BridgeBehavior`, `SupplyWarehouseCripplingBehavior`, `GarrisonContain`, `OverlordContain` and `HelixContain`) and four have non-empty healing callbacks (`BridgeBehavior`, `BridgeTowerBehavior`, `MinefieldBehavior` and `PoisonedBehavior`); the rest are empty, and a module outside the stock registry still stops by name. `HelixContain`'s state callback passes any new state short of rubble to the portable structure it carries (`setDamageState`); an empty Helix has nothing to pass on. `TransitionDamageFX`'s OCL slots are aimed at the source of the state-changing `DamageInfo`, as the original does, even when the body's retained last-damage info keeps an earlier source because a later hit came from something other than a vehicle, infantry or faction structure; a source that no longer exists skips the OCL, where the original would dereference it (`reference/ea-TransitionDamageFX.cpp:310-426`). Slow-death rolling considers the five registered slow-death classes, so its `beginSlowDeath` guard is unreachable from stock data (`reference/ea-SlowDeathBehavior.cpp:480-526`).

Physics applies friction, bounces with a bounce force using `getMass()` —
the object's own physics mass plus every contained item with physics,
recursively, for every contain kind — and deals falling damage on a steep
landing; a parachute that lands releases its rider (above), one jammed
against something immobile is moved a tenth of its bounding radius out of
it with its 2D velocity scrubbed, and a vehicle falling onto a structure
fires its crash weapon and is destroyed. `IS_IN_FREEFALL` disables the
object with `DISABLED_FREEFALL` while it is above the ground, and the
update clears it on landing
(`reference/ea-PhysicsUpdate.cpp:1097-1104,1340-1398`).

The spectre gunship's two modules are ported. A command center's `SpectreGunshipDeploymentUpdate` offers the power's intent to its deployment modules in INI order, gated by each module's `RequiredScience` (the Air Force tree lists the level 3, 2 and 1 modules, and the first passing science wins), makes the gunship template at the `CreateLocation` edge pushed out by the gunship orbit radius (retail never parses it, so the port uses zero), sets its producer, preferred-height position and `atan2` orientation, fires the gunship's own copy of the power, and marks both timers triggered; an old gunship is disowned, not destroyed (`reference/ea-SpectreGunshipDeploymentUpdate.cpp:130-142,145-259,267-284`, `reference/ea-SpecialPowerModule.cpp:430-451`). A gunship's `SpectreGunshipUpdate` inserts along the perigee/apogee declination arc at `OrbitInsertionSlope` (clamped 0.5–0.8) and sets the AI's satellite goal every frame; it clamps the overridable destination to `AttackAreaRadius - TargetingReticleRadius`; at `GunshipOrbitRadius` it releases its gattling, chooses the normal locomotor and sets the orbiting status with escape frame `now + OrbitTime`. While orbiting it scans every `HowitzerFiringRate` frames from the override within `TargetingReticleRadius` (and, for a non-human player, from the initial target within `AttackAreaRadius`) for the first live, unfogged, non-stealthed enemy it may attack that is more than three quarters of the orbit radius from the ship, giving the gattling `aiAttackObject` or `aiAttackPosition` with 9999 shots; once the gattling's strafe has counted past `HowitzerFollowLag` it fires the howitzer at the gattling target with two `GameLogicRandomValue(-RandomOffsetForHowitzer, RandomOffsetForHowitzer)` draws in x then y order. The gattling target advances by `StrafingIncrement` every frame it is firing (the aim point stays zero until the first modulo frame, as retail leaves it), and at the escape frame the ship heads `unitDirection3D * 99999` off the map, holds the gattling and cleans up when it leaves the bordered extent (`reference/ea-SpectreGunshipUpdate.cpp:135-156,173-186,189-283,286-318,323-350,360-709,713-733,737-757,766-832`). The decals, sounds, selection, door and afterburner drawables and smoke are the client's. Remaining differences: the strafe particle-system test treats a non-empty name as resolved because the logic crate has no particle-system store; `GunshipOrbitRadius` is retail-uninitialized and taken as zero; a locationless or waypoint use is an explicit stop naming the null `targetPos` the original dereferences; a module with no `SpecialPowerTemplate` (invalid data) returns false; a zero `HowitzerFiringRate` is an explicit stop where the original divides by zero; and neither module has save/CRC/xfer state.

A computer player's alert or aggressive unit (not a mob member) turns a move into an attack move (`AIAttackMoveToState`), whether that move is the current state or the 20-second temporary `AI_MOVE_TO` a busy unit follows: it looks for a mood target every frame, retries a move ending more than eight cells short after three seconds' sleep, and goes idle within eight cells of its path's goal, and after the sleep finds a new path. A temporary move gives way to the attack move with its adjusted goal; the temporary is cleared without ending the attack state's new move, so that move keeps its path, and the attack state updates the next frame while the old temporary's move would have continued (this frame once it has ended). This follows the community tree's `AIStateMachine::clear` rather than retail's retaining and re-issuing the temporary. An attack move the unit ignores (dead, asleep, intercepted or not mobile) leaves the temporary move in place, and a move out of the way is never converted. A jet's attack move is not ported. An assault transport's attack move runs the base `AIAttackMoveToState`, resetting its own state for a command from outside the AI; an attack-object order records its target, and a deploying shot uses the designated-target assault state above.

A slave spawned on a bridge leaves onto the spawner's layer, at that layer's height.

Allies move out of a unit's way (`moveAllies`, `moveAlliesAwayFromDestination`, and a vehicle's or deadlocked unit's collision): `getMoveAwayFromPath` searches for the nearest cell clear of the paths, from the start's quirked indexes for a unit between cells, and the unit follows it in the machine's temporary `AI_MOVE_OUT_OF_THE_WAY` state for at most ten seconds, whose `onExit` also loses a path just found when it replaces a temporary state already there. As in retail, clearing the machine leaves the temporary state alone. An assault transport takes the base move-away path. Not ported: a jet's rules, the other AI modules moving away, and moving away on a bridge's layer.

A computer player's hurt, idle infantry enters the closest heal pad it may (`canGetHealedAt`, `canEnterObject` on a `HealContain`, `AIEnterState`), which the search ignores as an obstacle. A pad that stops taking it sends it idle. Inside, `addToContain` puts it out of the world and `HealContain::update` gives it `maxHealth / framesForFullHeal` each frame; when its stay reaches `framesForFullHeal`, it is set to max health and sent out through `exitObjectViaDoor`, and `getContainCount` counts it. A pad with one exit path is supported; several exit paths are not ported. Defection ejects a pad's riders through `isKickOutOnCapture` (the base `OpenContain` answer), back in the world at the pad's position and layer; a plain `setTeam` capture leaves them inside. Not ported: a mob nexus's or parachute's ejection, and a unit with a crate's collide module.

The pathfinder's searches now cross bridge and wall layers: a search steps between a layer and the ground at the cells that connect them, the hierarchical search links a bridge's two ends and treats a goal on a bridge as reached in the bridge's zone, a path's nodes carry their layers (a step between layers marks the node above the ground, and optimizing keeps to three steps past a change of layer), following a path moves the unit onto the layer it heads for when it touches that bridge, and destinations are adjusted on the layer at the destination. `crates/logic/tests/bridge_layer_entry.rs` covers Winding River's four bridges both ways and from both starts, and releases and restores layer cell infos across destroy and repair.

`Pathfinder::find_broken_bridge_for_repair` resolves both ends' layers and clipped cells, compares their effective zones as terrain and again through the locomotor set, and returns none when they match. It then walks the layers from the ground up; a destroyed layer whose ground-connected entry cells reach both zones returns that bridge's object, or `INVALID_ID` when the layer has no bridge object, as retail returns true with an invalid id. `find_broken_bridge` delegates to it and keeps its object-only result, so a connecting destroyed layer with no bridge object reads as none there. `AISkirmishPlayer::check_bridges` is now called by `SKIRMISH_FOLLOW_APPROACH_PATH` with the team's first member and every waypoint from the chosen waypoint to the end of the terrain waypoint list, matching `Waypoint::getNext` (`reference/ea-ScriptActions.cpp:1728`, `reference/ea-TerrainLogic.h:106`); it walks those indexes, uses the unit's locomotor surfaces for the quick path check, and returns true when a broken bridge joins the points, as retail does, for a skirmish AI player. Before returning, a broken bridge's id goes to `AIPlayer::repairStructure`, whose queue (up to two, ignoring missing, pristine and duplicate ids) `updateBridgeRepair` drains once a second: it drops missing entries, takes the closest dozer or queues one when none is free, records the dozer's origin, retries `aiRepair` until the head is pristine and the dozer has no task, then shifts the queue and, when none is left, sends the dozer home to the base center or its origin. A dozer busy building causes a replacement to be queued, and the reserved repair dozer is excluded from `find_dozer`. `can_repair_object` still refuses `KINDOF_BRIDGE`/`BRIDGE_TOWER` (repair cut 12/12/02), so a stock bridge is queued and retried without a repair task; an invalid bridge id queues nothing and returns true.

Computer players buy the sciences of a skill set from frame 2 on (`doUpgradesAndSkills`): a skirmish player picks one of its side's sets at random, and others take the first. A science wakes the special powers of the player's objects that need it, ready at once (`Player::addScience`, `onSpecialPowerCreation`), and powers sharing a timer use the player's (`getOrStartSpecialPowerReadyFrame`). The module constructor has the new object's controlling player, so a shared power that starts paused calls `pauseCountdown(TRUE)`, whose `getPercentReady`/`isReady` starts the player's ready frame at the construction frame; its paused percent is 1.0 as in the original. A query with no controlling player at hand falls back to the module's own `paused_count`, `available_on_frame` and `paused_on_frame`. The player's science addition is noted for `PLAYER_ACQUIRED_SCIENCE` once scripts run.

A winged unit above the terrain with no goal circles the position it holds (`maintainCurrentPositionWings`), aiming across its circling radius at its least speed; `moveTowardsPositionWings` is `moveTowardsPositionOther`, since `CIRCLE_FOR_LANDING` is off.

Supply trucks and workers forced to want supplies gather and deliver: `SupplyTruckStateMachine` and `WorkerStateMachine`, the players' `ResourceGatheringManager` lists (filled by `SupplyWarehouseCreate` and `SupplyCenterCreate`), `DockUpdate`'s approach queue and bones, the whole `AIDockMachine`, and the warehouse's and center's actions (boxes, the worker shoes boost, money). A unit asking for a path within three frames of its last waits a second (`setQueueForPathTime`), a moving unit finds a new path when blocked or its goal moves (`computePath`), and a stopping unit on legs, wheels or treads has its velocity scrubbed. Not ported: a Chinook's dock, a human player's supply search through the shroud, and a dying or commanded unit leaving its dock.

An assault transport's passengers become its members, from any container's list, allowed to chase (wounded ones to be healed, later ones new); an attack with only new members, or none, idles it and its riders. `LifetimeUpdate` kills its object when its time is up. A stealthy container stays hidden while no rider attacks.

The mood target search (`getNextMoodTarget`) sets the next mood check at the unit's check rate, drawing the random offset on the first check after a reset, takes the mood's range, and looks for the closest enemy with `findClosestEnemy`: nothing if `Object::isAbleToAttack` says no, then the filters for live enemies on the same side of the map's edge and for the buildings a unit does not acquire. An enemy past those needs the attack filters (weapon ranges, line of sight, fog), which `findClosestEnemy` applies. A passive computer unit whose last damage was not healing returns that source directly (none if it is gone), with no range, fog or relationship filter. An acquire mask with `AAS_Idle_Not_While_Attacking` returns nothing while the AI's machine is in an attack state, nested ones included, before the stealth, timer and passive branches.

`findClosestEnemy` now has its filters: weapon range (a human's units), line of sight (`isClearLineOfSightTerrain` and `isViewBlockedByObstacle`, by Bresenham over the height map and the pathfinder's cells; the line runs on the victim's layer, a non-ground attacker sees past its first three cells, and a ground victim borrows the attacker's layer), `getAbleToAttackSpecificObject` with `getAbleToUseWeaponAgainstTarget` (the anti masks, the current weapon's range, the damage estimate through the armor), fog (a human's units), insignificant buildings and stealth. Finding a target no longer stops the map: the AI's idle enters attack and a turret aims. Attacking a `BRIDGE` object itself is still not ported.

`Object::isAbleToAttack` and `WeaponSet::getAbleToUseWeaponAgainstTarget` handle spawners: `canAnySlavesAttack` makes a spawner able to attack when any slave the spawner still lists is itself able to attack, while the weapon query asks each live slave's own `getAbleToUseWeaponAgainstTarget` without an `isAbleToAttack` gate and accepts only `ATTACKRESULT_POSSIBLE` from the first slave that reports possible or possible-after-moving. A stealthed, undetected `DISGUISER` is attackable only when its disguise player's default team is the attacker's enemy; a missing `StealthUpdate`, an undisguised state or an invalid player index leaves it attackable. `estimateWeaponTemplateDamage` values an occupied, garrisonable container at 1.0 for a `SURRENDER` or `AllowAttackGarrisonedBldgs` weapon unless `isImmuneToClearBuildingAttacks` is true (the `GarrisonContain` INI flag, default false; every other contain is immune), and otherwise falls through to the armor estimate. `Weapon::estimateWeaponDamage` rejects a live weapon-set slot whose effective `getStatus` is `OUT_OF_AMMO` when its `AutoReloadsClip` is not `YES`; the status is derived from the slot's pre-attack, reload and clip fields without changing its cached status. Each weapon-set slot is estimated from its own live weapon, so a duplicate template in another slot does not stand in for it. A module weapon with no matching weapon-set slot has no live weapon to check and keeps the template estimate. The mood target search's own building and stealth filters still use the plain controller and `Player::relations`: they do not read a garrison's apparent controller, omit scripted player-to-team overrides, and treat a transport's stealthed riders as hiding it.

A dozer's task machine now builds and repairs. `DozerActionPickActionPosState` to `DozerActionDoActionState` take it to its dock on the site; every frame a build adds percent and health, and finishing it clears its status, remakes its footprint, counts its power, tells the AI (`onStructureProduced`) and runs the create and upgrade modules. A repair heals `maxHealth * repairHealthPercentPerSecond / 30` a frame through the target's sole healing benefactor, finishing at full health or when the heal is refused; a worker uses the same machine at its own rate. The AI player resumes unfinished structures, rebuilds lost ones after their delay, and adopts a lost building's hole by matching the lost spawner ID, scanning newest-first and keeping the last match; a captured building skips hole matching, and no matching hole keeps the rebuild delay. If a finished structure is not a direct build-list match, `onStructureProduced` instead finds the first entry of an equivalent template whose live rebuild hole's reconstructed building ID matches, and replaces that entry's object ID; this fallback does not run the direct match's property, status or upgrade work. A rebuild hole now spawns its worker when its delay runs out: `WorkerObjectName` is resolved once, the worker is made on the hole's team at the hole's position, and the worker either starts a free reconstruction (`DozerAIUpdate::construct`/`WorkerAIUpdate::construct` with `isRebuild`, so it carries `UNDER_CONSTRUCTION | RECONSTRUCTING` and skips `Money::withdraw`) or resumes the existing one (`aiResumeConstruction`). Attackers transfer to the reconstruction before the hole is masked, the reconstruction's producer is the hole, the worker becomes `UNSELECTABLE`, masking only sets `MASKED` and deselects (it does not unregister the partition), and mines' sticky bombs retarget from the hole to the reconstruction. A lost worker waits again and resumes the same reconstruction; a lost reconstruction kills its worker, restarts the wait and builds a new one. Completion transfers the hole's name and destroys the hole and worker. When a `RECONSTRUCTING` building dies, `Object::onDie` now finds its producer hole, calls `startRebuildProcess` again (restarting the wait, clearing any tracked worker and unmasking the hole) and transfers attackers back to the hole; a producer missing from the list does nothing, and a producer without `RebuildHoleBehavior` still receives the attackers. Deleting a hole without a death destroys the worker it tracks when the hole leaves the list at the end of the frame (`RebuildHoleBehavior::~RebuildHoleBehavior`), after which the worker is processed in the same destroy-list pass. `Energy` keeps each player's production and consumption, browning out powered objects and the radar, and its shortage slows production, as in `calcTimeToBuild`. A power-plant sabotage stores its end frame: `hasSufficientPower` is false and the energy supply ratio is zero before that frame, while each adjustment and the expiry in `Player::update` run `onPowerBrownOutChange` before the powered-object pass: a brownout calls `disableRadar` and sufficient power calls `enableRadar`, which only set or clear `radarDisabled`. `PlayerList::update` runs that expiry for every player each frame. `hasRadar` requires `radarCount > 0` and is false under a brownout unless `disableProofRadarCount > 0`; a disable-proof radar is also in the normal count. Radar edge sounds and the client's radar state are not logical.

A jet with a space reserved on its carrier taxis, healing while idle there at the deck's rate (`getProducerLocation`, `setHealee`, the deck's heal frames). A jet whose airfield is gone searches for the closest allied built airfield or flight deck with a space (`findSuitableAirfield`), reserving a space at each candidate it allows as it goes, so one further off may keep a space it never uses; with none it goes back to where it first stood once its idle time is up (`JetOrHeliReturningToDeadAirfieldState`). A fixed-wing jet landing on a flight deck reserves its landing strip and follows the carrier's separate landing bones when `DECK_HEIGHT_OFFSET` is set; taking off it reserves its runway from the front row. A carrier's `transferRunwayReservationToNextInLineForTakeoff` is a no-op.

A mob member catches up with its nexus, on its panic or wander locomotors, or dies after its crisis time, wanders with it, and stops with it (`MobMemberSlavedUpdate::update`). Standing, when the nexus's last command came from the AI, it has spawned members and fewer than its `Squirrelliness` share (clamped to `[0, 1]`) of them self task, a member last ordered by anything but the AI takes its next mood target; one different from its victim starts a 999-shot AI attack and marks it self tasking, and the mark clears only when the member has no victim. The original's remembered master victim (`m_primaryVictim`) is not kept, so the member does not re-attack it when it has none. `AutoHealBehavior` now heals, itself, its player's objects or its allies in range, and `AIFollowPathState` goes on from each point of its path to the next.

A train brakes to a stop at a station, a wall on the pathfinder while it waits, tells every car's riders to leave through their AI (not instantly) down the trailer chain (`disembark`, `CMD_FROM_AI`), and leaves again; it clears its own `disembark` flag only after the whole chain has been ordered, and a riderless train does nothing (`makeAWallOutOfThisTrain`). Every car with a contain asks its riders with an AI to leave, whatever the container kind; a contain whose rider accessor is not written leaves its occupants in place rather than stopping the frame. A winged aircraft's destination moves off the tall buildings its circling would clip (`circleClipsTallBuilding`). These two are checked by running the stock maps; the train's disembark and end of line also have `crates/logic/tests/train_disembark.rs` and `crates/logic/tests/railroad_end_and_disembark.rs`.

A unit idling acts on the mood target it finds: `AIAttackState` keeps `WeaponSet`'s best weapon each frame, and `AttackStateMachine` aims and fires it (`AIAttackAimAtTargetState`, `AIAttackFireWeaponState`, `privateFireWeapon` with the clip's delay and reload, a pre-attack delay). `addTargeter` (a jet's attackers missing after it has attacked) is not kept. The object's `FiringTracker` helper is ported (`crates/logic/src/firing_tracker.rs`; `reference/ea-FiringTracker.cpp:52-348`): `shotFired` counts consecutive shots at one victim, a target switch inside the coast continuing the count; raises `CONTINUOUS_FIRE_MEAN` past `ContinuousFireOne` and `CONTINUOUS_FIRE_FAST` past `ContinuousFireTwo` as exclusive conditions; clears both after `ContinuousFireCoast` plus one final second; marks a `FAERIE_FIRE` victim with `TARGET_FAERIE_FIRE`; and reloads all ammo after `AutoReloadWhenIdle`. It lives on `WeaponSet`, sleeps through `calcTimeToSleep` and wakes its helper module, and a temporary collision weapon set copies it back after the swap. Its save/load transfer is not modelled; retail hashes that module state only in save/load, while the logic CRC hashes the resulting weapon-bonus bits.

A weapon-bonus condition change (`Object::setWeaponBonusCondition`/`clearWeaponBonusCondition`, `reference/ea-Object.cpp:4674-4697`) rescans the weapon set only when the bit actually changed. Each occupied slot's `Weapon::onWeaponBonusChange` (`reference/ea-Weapon.cpp:1959-1998`) recomputes that weapon's own bonus, gives a reloading clip `floor(clipReloadTime / RATE_OF_FIRE)`, gives a between-shots weapon `floor(GameLogicRandomValue(minDelay, maxDelay) / RATE_OF_FIRE)` (no draw when the two are equal), restarts both clocks at the current frame, and with `ShareWeaponReloadTime` copies that slot's frame and `RELOADING_CLIP` status to every slot in slot order, so the last updated slot's frame wins (`reference/ea-WeaponSet.cpp:417-427`). Battle plans, veterancy, horde/nationalism/fanaticism, propaganda enthusiasm/subliminal, garrisoned/Helix riders, drone spotting, temporary weapon bonuses and `WeaponBonusUpgrade` route through this. `WeaponSet::releaseWeaponLock` (`reference/ea-WeaponSet.cpp:1090-1117`) clears a temporary lock only for a temporary release, any lock for a permanent one, and does nothing for `NotLocked`.

A weapon with a positive `ContinueAttackRange` whose shot destroyed or effectively killed its victim, or masked a mine, retargets: `getClosestObject` from the attack state's original victim position, not the current victim's, within that range and `FROM_CENTER_2D`, keeping what `getAbleToAttackSpecificObject(ATTACK_NEW_TARGET, …, getLastCommandSource())` allows, the cleared victim's controlling player and the firing object's off-map status. A hit becomes both machine goals and, on the next `AIAttackState::update`, the AI's current victim, while `m_originalVictimPos` stays put; no hit finishes the shot normally. A turret's fire state has no original-victim position (`TurretAI::getOriginalVictimPos` returns `NULL`), so it never retargets.

A weapon on a turret is the turret's to aim, as `TurretAI`'s aim and fire states: it turns and pitches to its victim, sweeping once it has fired, and fires when lined up and in range. An idle turret's mood target is its own attack of opportunity, which ends after one shot as the original's goal gives way to the AI's current victim. A computer's crusher with a turret chases what it can squish, which is not ported any further than chasing is. An unlinked turret whose current weapon is on it takes the attack machine's goal position through `setTurretTargetPosition`; linked turrets all take it. Its own aim turns, sweeps and pitches with the same arithmetic as at a victim, and its fire state shoots there: linked turrets fire every weapon slot through `Weapon::fireWeapon` without giving an undetected defector away, while an unlinked turret fires only its current weapon through `Object::fireCurrentWeapon`.

A unit out of range goes after its victim, as `AIAttackPursueTargetState` and `AIAttackApproachTargetState`: it pursues with a weapon on a turret a victim moving away, and otherwise takes `Pathfinder::findAttackPath`'s path to a place it can shoot from (a vehicle stopping short of what blocks the last cells). A player's unit stays put for what it picked out itself; a computer's leaves airborne aircraft alone unless it is in `AI_HUNT` (`AI_ATTACK_AREA` and `AI_ATTACK_SQUAD` are not hunts). Attacking a fixed position sets up the attack state's goal position and, for a contact weapon, paths to it (moving to a nearby pathable point within 100 if the point cannot be pathed); a player's point is clipped half a partition cell inside the map (an aircraft significantly above the terrain at least its current locomotor's preferred height), a continue-range weapon first tries a nearby object (below). A projectile's approach sets its current locomotor's precise height on entry and clears it on exit, in both the object and fixed-position forms. A turreted unit's current-weapon turret takes the position as the approach starts, as EA calls `setTurretTargetPosition` there. `find_attack_path_to_position` ports the victimless `Pathfinder::findAttackPath`: the position stands in for the victim in the goal, range and view checks, `getAttackDistance` adds neither bounding radius and the view is always checked. `compute_attack_path` now uses that search for a non-contact weapon with no victim: it range-checks the returned goal with the position form of `isGoalPosWithinAttackRange`, and a goal less than three pathfinding cells from the unit and out of range unstacks through `adjustDestination` and `findClosestPath`, then sets the goal layer, updates the goal and moves blocking allies. An airborne attacker not bound to the ground builds the position form of `Weapon::computeApproachTarget`: the straight two-node path runs nine tenths of the weapon's range from the position toward the attacker, backs off halfway between the ranges plus its bounding circle when inside `getMinimumAttackRange` (only above one pathfind cell), goes the way it is facing rather than turning back aloft, clips to the terrain extent, and unstacks an aircraft's destination through `adjustTargetDestination` against the unadjusted approach point; a straight path already ending within 0.25 of it is kept. Both approach forms use the rationalized minimum range, a quarter of a pathfind cell inside `MinimumAttackRange`, as `isTooClose` does, and `getAbleToAttackSpecificObject`'s player-source rule accepts only an enemy, a non-allied mine or a non-allied script-targetable object. The approach's and `compute_attack_path`'s position view check now ports the victimless `Pathfinder::isAttackViewBlockedByObstacle`: the same `AttackUsesLineOfSight` and `KINDOF_ATTACK_NEEDS_LINE_OF_SIGHT` gates, mobile eye-height terrain line (immobile attackers skip it) and obstacle walk as the victim form, from the unit's position to the machine's goal position, and only while `isDoingGroundMovement`; an in-range position whose view is blocked is not accepted as a firing position and the unit paths toward it rather than stopping the frame. The update dispatch drives the position aim and fire states: a mobile unit already in range that needs no line of sight aims and fires at the position with no victim; an approach success and a shot return to the position aim, and an in-range approach failure is recovered into that aim. In an enclosing garrison the position aim first takes the free fire point nearest the goal position when one is free, checks the weapon's range from there (a point below the minimum range releases the rider the same way) and keeps the rider there only when in range; a non-enclosing garrison and other containers use the weapon's own range. `chase::ai_attack_position` still starts a mobile position attack in the approach. When an approach failure leaves the goal position in range and in view, it enters the position aim and follows the sub-machine's transitions, so an in-range immobile position attack aims and fires instead of ending idle. An out-of-range or view-blocked one still ends idle. A mobile one can reach the aim, and the `FIRE_WEAPON` position button now installs such an attack. A victim lost after its attack path is queued no longer stops the frame: the pathfinder drops the attack path for an ordinary one, and the attack ends idle once the destroyed victim leaves the list. `compute_attack_path` with no victim object checks the view of the position it was asked to attack, as `AIUpdateInterface::computeAttackPath` calls `isAttackViewBlockedByObstacle(source, *source->getPosition(), NULL, *victimPos)` (`reference/community-AIUpdate.cpp:1851-1858`), not the machine's goal position: only the approach state's own check looks at `m_goalPosition` (`reference/community-AIStates.cpp:2751`). `doPathfind` takes the position form when the requested victim has died, and a hunting unit's machine may have a new goal by then (MD_ShellMap, a ranger's path to a combat bike queued at 25428 and run at 25488: the bike was in range and in view, so retail destroyed the path without stamping `m_pathTimestamp`, its move failed and the approach asked for a path at once).

An out-of-range mobile portable structure that can attack does not pursue or stop: `CHASE_TARGET` is a `ContinueState` that waits, returning to `AIM_AT_TARGET` only when the weapon is back in range, and a victim that leaves while `FIRE_WEAPON` is preparing cancels the pre-attack delay without a shot. A Helix's own portable structure is not an enclosing container, so its aim uses the weapon's normal range rather than a container fire point.

A unit whose weapon is not on a turret turns to its victim before firing: in place, as `setLocomotorGoalOrientation`, or heading for it if its locomotor has a least speed, as `setLocomotorGoalPositionExplicit`.

A stealth detector now marks stealthed units in its range, and those in a garrison, as detected for as long as its scan lasts, so they can be targeted again. A weapon with a limited target pitch now tests the victim's whole height against its pitch range, and a path that starts off the map is clipped to its edge.

Weapons now launch dumb projectiles from the bone of the barrel in use, following their Bezier path, with the launcher credited for the damage they deal on detonation. Slow shots deal their damage when they arrive, and scatter and infantry inaccuracy draw their random points. A projectile collision asks its detonation weapon's `shouldProjectileCollideWith`: its intended victim always collides, its launcher and the launcher's container never do, burned targets are skipped by flame and particle-beam weapons, a collision with an `FS_AIRFIELD` is waived when its intended victim holds a space there through a `ParkingPlaceBehavior` or `FlightDeckBehavior` (`hasReservedSpace`: false before the spaces are built and for `INVALID_ID`, and independent of `reservedForExit`), and otherwise the relationship, `STRUCTURE`, `SHRUBBERY`, `PROJECTILE`, wall and missile collide-mask bits decide; a position shot has no intended victim, so the waiver never applies. A projectile answers `projectileGetLauncherID` with the launcher it was fired by, `INVALID_ID` before it has one; the weapon code treats an id no longer in the list as no source, so a lost launcher leaves the damage without a source. A named `ProjectileObject` that the thing factory cannot resolve is treated as no projectile: the original only debug-asserts the lookup, so the shot takes the same immediate damage or laser path as an unset one. A projectile with no detonation weapon (a visible payload fired through the fire-only entry point) stops by name on an object collision; the original dereferences the null weapon template there. A `LeechRangeWeapon` template skips `fireWeaponTemplate`'s maximum-range check, and `privateFireWeapon` records `m_leechWeaponRangeActive` on the firing weapon; `preFireWeapon` records it when a pre-attack delay starts. A newly constructed or copied `Weapon` starts false. The AI attack state honours the flag: `outOfWeaponRangeObject` skips both its blocked-view and range checks while it is set, and `AIAttackState::onExit` clears it on every weapon slot through `Object::clearLeechRangeModeForAllWeapons` (`reference/ea-AIStates.cpp:1140-1150`, `:5714`). Battle-plan weapon bonuses applied to a newly created projectile are still not ported.

Hovering objects now brake to a stop as they hold position, and a crusher moving into an object not its ally kills it.

Missiles now launch, ignite, fly on thrust locomotors to their victims or places and lock on to them, detonating on what they hit, on bridges or when out of fuel. A unit can move to an object, the AI's moves on a busy unit last as a temporary state, dying leaves any state that can be cleared and a destroyed AI stops without exiting its state. Jamming is not ported; countermeasures launch flares and divert missiles, the newest flare first as retail's iterator does, and only a community bugfix would choose the nearest.

Weapons with a projectile stream now make the stream object and keep it told of their projectiles, breaking its line at a change of target; it goes when its owner and projectiles are gone.

Damage modules now hear of a new damage state: bone effects restart their timers for it, transition effects draw what they draw from the logic stream for their places, and an Overlord's rider takes on its state. A `GarrisonContain` that is not `KINDOF_GARRISONABLE_UNTIL_DESTROYED` orders its riders out through their AI without damaging them when really damaged (their later `GarrisonContain::exitObjectViaDoor` removes each rider through the garrison's own path, with no exit bones, door countdown, exit-path cycling or RNG draws on the default `EVAC_BURST_FROM_CENTER` path; an enclosing rider starts at the building's center on the ground). The transition effects' OCLs run as above; those of bridges and warehouses are not ported.

Object creation lists make their objects as retail does (their dispositions, forces, spin, health, veterancy and invulnerability, in the logic stream's order), from instant and slow deaths, weapons, mines, bones, damage transitions and OCL updates; physics now spins objects and rights them after a bounce. A `CreateObject` nugget's `InvulnerableTime` (milliseconds, parsed to frames) gives the made object the private `UNDETECTED_DEFECTOR` status and starts its `ObjectDefectionHelper` timer, without changing its team: its own relationship is neutral and everyone else's is allied until the absolute end frame, or until it fires or is effectively dead. A zero or absent time leaves no status or timer. The stock pilot-ejection lists use 2000 ms, 60 frames. A `PutInContainer` container is made before its payloads; a parachute takes the ones `isValidContainerFor` accepts through its own path, and any other contain module asks the shared `isValidContainerFor`/`addToContain` dispatch, leaving a full or invalid container empty in the world and its payload uncontained. A `SpreadFormation` asks `PartitionManager::findPositionAround` with `FPF_USE_HIGHEST_LAYER` from a drawn `MinDistanceAFormation`–`MinDistanceBFormation` out to `MaxDistanceFormation` and places each made object on the first clear spot it finds; the port keeps the creation point if the search finds no spot, where the original reads an uninitialized result. Payload deliveries and the map-edge creation are ported. A delivery's non-parachute put-in container is filled before the transport takes it, so a transport that would enclose a filled container now takes it, walking the container's list as `addOrRemoveObjFromWorld` does: enclosed riders are already out of the world, while non-enclosed ones leave it too (`reference/ea-OpenContain.cpp:223-281`). An `Attack` nugget with a secondary position temporarily locks the primary object's `WeaponSlot` (`PRIMARY` and one shot unless the block says otherwise) and has its AI attack that position with `NumberOfShots` shots from the AI command source; the stock GLA Scud Storm's list locks `PRIMARY` for nine shots, and its `DeliveryDecal`/`DeliveryDecalRadius` are the client's. With no secondary position or no AI module it does nothing. A continue-range weapon's position attack searches from the point with `IGNORING_STEALTH` set for the closest object `getAbleToAttackSpecificObject(ATTACK_NEW_TARGET, …, cmdSource)` allows on the same map status; a found object becomes an object attack with the order's shot limit, while no object falls through to the position attack with one shot. The stock Scud Storm is `IMMOBILE`; when its position is in range and in view, `ai_attack_position` enters the position aim after the failed approach, so it aims and fires the stock nine-shot clip through the pre-attack and clip-reload delays and releases the temporary lock. Out-of-range or view-blocked immobile positions still end idle; a continue-range position attack with no nearby target runs as the one-shot position attack above. A delivery's delayed start is `setDisabledUntil(DISABLED_DEFAULT, frame + GameLogicRandomValue(0, DelayDeliveryMax))`: the transport's disabled bit counts only while the drawn frame is ahead, and `checkDisabledStatus` clears it at that frame. A transport's `SpecialPowerCompletionDie` is ported: the first formation member records the primary as creator and later members record `INVALID_ID`, so only the first notes the completed power on death. A projectile's source notification is ported too: a firing object's die notes the completed power at once and any projectile die then records `INVALID_ID`, while without a source die the projectile's own die records the firing object as creator. On the ordinary OCL delivery path only the first payload of each payload entry and its put-in container record the primary as die creator, and only for the first formation member; every later payload or container records `INVALID_ID`, so only those first ones note the completed power on death. The no-target power's owner-delivery path gives the owner's and the first payload's and container's die the source as creator. A `CreateObject` nugget's `ContainInsideSourceObject` asks the source's contain dispatch and destroys an object it cannot contain, the source's hidden drawable hiding it being the client's. `DiesOnBadLand` checks the cell of the object's own layer, falling back to the ground where that layer has no cell, so a bridge materialization uses the bridge's cells; its water flooding stays ground-only. The `Floating` disposition finds the made object's `FloatUpdate` and leaves an already-enabled one as it is; enabling a data-disabled one still stops by name because the runtime flag has no module state, and no stock list reaches that case: every stock `Floating` nugget creates `GenericDebris`, which has no `FloatUpdate` (`reference/ea-ObjectCreationList.cpp:1236-1243,1317`).

A `LIKE_EXISTING` structure is placed with its source transform and then, as `doStuffToObj` does, has the terrain under its made footprint flattened, stands at the creation point's ground height, and is added to the pathfinder map after that flattening, before `ON_GROUND_ALIGNED` and `SEND_IT_OUT`. The stock GLA sneak attack tunnel-start list uses this branch.

A human player's truck now shuns what is shrouded, worked out from the cells each object covers. A fogged enemy building stays fogged once the player has seen it (`m_everSeenByPlayer`, forced off when every cell is shrouded or it is off the map), a neutral immobile object in fog stays fogged, an enemy mine in fog is shrouded even once seen, and an `ALWAYS_VISIBLE` object is clear; the path no longer stops with an unsupported error. A `MAP_SWITCH_BORDER` reset keeps each object's seen flags, though the port has no ghost/snapshot state, so retail's restore of a previous status (which marks a never-seen fogged ghost seen) is not reproduced.

A Chinook gathers supplies as a truck does when `ChinookAIUpdate::isAvailableForSupplying` allows it: its container exists, holds nobody, has nobody wanting to enter or leave it (the snapshot kept by its last update), and is not an Overlord- or Helix-style container; its Upgrade_AmericaSupplyLines boost applies. Its landing, evacuation and combat-drop states are described below.

A kill now brings skill points (with ranks, their purchase points and sciences), any bounty and experience as retail reckons them. A `GarrisonHitKillCount` projectile, dumb or missile, that hits an occupied, non-immune `GarrisonContain` kills its eligible riders in contained order, first to last and no more than the count, crediting the launcher for each, then leaves without detonating; an immune one detonates as usual. `DumbProjectileBehavior` and `MissileAIUpdate` share the same clearance helper, so their ordering and arithmetic stay identical; an overlord's redirected container is not handled. Damage of type `KILL_GARRISONED` kills `floor(amount)` living riders of an occupied, garrisonable, non-immune container in contained order, crediting the source, and the building itself takes no health damage (even when empty or immune). The clearance FX and the academy's cleared-building record are not modelled. Damage of type `KILL_PILOT` takes no health. A moving `RiderChangeContain` bike is destroyed with its rider; a stationary one exposes its stealth riders and is evacuated instantly (unless it is subdued), and its rider is then killed, scuttling it. Any other non-drone vehicle becomes `DISABLED_UNMANNED`, idle, on the neutral player's default team, with a trainable one's experience and level cleared and its first `AutoHealBehavior` undone; a carbomb weapon set self-destructs instead. `StatusDamageHelper` and `Object::setStatus`/`clearStatus`'s status-bit side effects (stealth partition maintenance and under-construction mine clearing) are ported: a hit would clear any different status, set its own and wake at `now + REAL_TO_INT_FLOOR(ConvertDurationFromMsecsToFrames(amount))`, with `REAL_TO_INT_CEIL` making an exact 200 ms hit last 7 frames, and only the helper's recorded status is cleared. `ActiveBody::attemptDamage` has no `STATUS` arm yet, so such a hit still stops by name, as do the client's deselection, sounds and academy record.

A move that finds no path now ends as retail's state machines end it. A unit reaching a waypoint goes on to a random next one, then idles at the end of the path; the waypoint noted for the scripts is not kept.

A crushed vehicle's ends now crush as retail's do, to death; CreateObjectDie runs its list and may hand its damage and attackers on; a dying factory refunds its queue; a unit that may not stealth while firing its weapons stays seen.

An object's `CreateCrateDie` leaves the crates it qualifies for near where it died; one with `OwnedByMaker = Yes` joins the dying object's controlling player's default team when it has one, and the killer's computer AI is not told of it because the port keeps no crate ID. A dead `TransportContain` hurts its riders, kills those who could not leave, and lets the rest scatter. Destroying a rider tells its container, and destroying a container destroys its riders.

A weapon with a `RequestAssistRange` asks the shooter's kind nearby for help: `AssistedTargetingUpdate` locks the helper's weapon temporarily and limits its attack to its assisting clip, with its feedback lasers. A temporary weapon lock holds the weapon choice until the clip reloads, and an attack ends once its shot limit is spent.

A train's caboose at the end of a line that does not loop is destroyed.

A bored dozer looks for a damaged structure of its player's within its bored range and starts a repair task, then for a mine to attack with a single shot (`CMD_FROM_DOZER`). The repair heals `maxHealth * repairHealthPercentPerSecond / 30` a frame through the target's sole healing benefactor and stops at full health or when the heal is refused. Retail 1.04's `ActionManager::canRepairObject` rejects `KINDOF_BRIDGE` and `KINDOF_BRIDGE_TOWER` outright (bridge repair was cut on 12/12/02), so a dozer given either is a no-op and `AIPlayer::updateBridgeRepair`'s repair order cannot revive a destroyed bridge, though the queue and retry pass are ported; a player's `AICMD_REPAIR` is not ported.

A factory finishing a unit reserves a door and opens it, makes the unit on its player's default team, and puts it out by a default, queue or supply center exit along the exit production path, with the construction complete condition for its time. A computer player's `onUnitProduced` restarts its base building for a produced dozer with a supply-truck AI that got a non-gatherer order (a GLA Worker, for example), or reserves that dozer for a queued bridge repair when one is waiting; any other dozer keeps the retail build's uninitialized `supplyTruck` as true, so neither happens.

A dying object's `EjectPilotDie` runs its air or ground list. A toppled object or its stump dies with `DEATH_TOPPLED`. A vehicle falling onto something immobile crashes, and whatever falls onto a building is destroyed. A stealthed supply center grants its dockers temporary stealth, and a combat bike forwards that grant to its first rider's stealth.

An airfield now keeps real parking places: its spaces and runways come from the art's bones, jets reserve them, the dead are purged, it heals those parked, and it kills those on the ground as it dies. A jet (`JetAIUpdate`) runs its whole machine: returning for landing, awaiting a runway, landing down the runway, taxiing to its space, turning to it, reloading, and, when told to do anything parked, taking off first with the command kept for after. Helicopters land straight down and take off once healed. Jets out of ammo return to reload, circle a dead airfield taking damage, and attack on their attack locomotors. A flight deck's space reservations, cleanup promotion, reassign-parking taxi path and parking give-up rule (`isAbleToGiveUpParkingSpace`) are ported: a missing or airborne jet gives its space up; an idle jet or one taxiing to parking keeps it; a busy jet whose pending command is to enter, or on a deck designated idle, has that pending command purged and keeps it; one reserved for takeoff on any runway keeps it; any other busy jet gives it up. Its runways also reserve takeoff and landing clearances: takeoff looks only at the front row of spaces, landing at every space, a carrier's transfer is a no-op, and a jet releases its runway when it leaves the takeoff or landing state or is deleted. Its parking place also exposes the production exit's door and position half: `reserveDoorForExit` builds its info, purges the dead, returns `DOOR_NONE_NEEDED` for a `PRODUCED_AT_HELIPAD` unit, and otherwise reserves the first empty, unreserved space and returns its door (or `DOOR_NONE_AVAILABLE`); `unreserveDoorForExit` frees the space with that door. `getExitPosition` and `getNaturalRallyPoint` return the `HeliPark01` bone in the world, or no point when the art lacks it, and ignore the rally offset. The production queue and a spawner's exit use these parking-place accessors: the queue reserves a space's door when a non-helipad unit is queued and again at completion if needed (`DOOR_NONE_NEEDED` for a helipad unit), and releases a held space on cancellation or removal. A jet leaving by its parking place appears on the hangar's internal bone (a helipad unit on `HeliPark01`, or the airfield's transform without it), is added to the pathfinder, and then follows the exit production path to its parking space (a helipad unit moves there). `JetAIUpdate::privateEnter`/`doLandingCommand` is ported: an airborne jet told to enter a live allied airfield reserves a parking place, releases an older one, makes the airfield its producer and enters `RETURNING_FOR_LANDING`; a helipad unit chooses a landing point around the airfield instead. A target with no parking place, such as a heal pad, leaves the jet where it is.

A unit moving to attack (`AIAttackMoveToState`) stops for what its mood finds, in its own attack machine, then finds its path anew and goes on, and one short of its goal sleeps and paths again.

An object whose deletion update's time is up is destroyed, not killed.

A train kills, hurts, lifts and flings what it runs over and kills faction buildings and demo traps in its way. A disarming shot destroys a mine or leaves a regenerating one empty and masked: the weapon set and a behavior module's weapon spend a round without firing, while a temporary weapon only disarms. Any other source's deploying shot fires normally; an assault transport's first calls `beginAssault` with its victim, which becomes the designated target, and then fires normally too. A slave's death queues its replacement, and a spawner's death frees its slaves and kills those that need it. A minefield laid on death is placed. An object closed to the AI's attacks is open to other commands.

An OCLUpdate may create at the map's nearest edge point. A module's weapon emptying its clip reloads, or runs out. A unit may stop following waypoints, entering or docking.

An object creation list's `DeliverPayload` makes its aircraft, with its payload in parachutes or not, on the retail formula: each flies its approach, opens and drops per the delay, makes its allowed new approaches and leaves the map, while a chute falls, opens, flies down to its override or a clear place, lets its rider go on landing, and kills what lands somewhere it cannot stand. A visible payload creates its numbered copies (`VisibleItemsDroppedPerInterval` each interval, up to `VisibleNumBones`) at the numbered drop bone or the owner's position, makes the owner their producer, gives them the controlling player's default team and the owner's orientation, optionally inherits the owner's velocity, and either fires `VisiblePayloadWeaponTemplate` through their projectile interface or takes `ExitPitchRate` and the move order; visible sub-objects and the strafe effect are the client's. A delivery in its dive below 5.0 vertical speed computes the retail strafe point, temporarily locks `StrafingWeaponSlot` and fires it there when that slot is set. A visible dumb projectile keeps the constructor's null detonation weapon, so it does no weapon damage on arrival; its collision with an object stops by name because there is no detonation weapon to ask for a collide mask. A visible neutron missile instead fires in place: `NeutronMissileUpdate::projectileFireAtObjectOrPosition` takes no launcher, so it keeps the constructor's `INVALID_ID` launcher and zero velocity, sets its target to the delivery target and its intermediate point `TargetFromDirectlyAbove` above it, and its first update destroys it for the missing launcher; the weapon template only chooses its exhaust, which is the client's. A payload's or put-in container's special power tracking is ported: only the first payload of each payload entry and its container, in the first formation member, get the primary as creator, and only they note the completed power. A delivered payload's first `SmartBombTargetHomingUpdate` stores the delivery order's move-to position as its target when it is dropped (`SetTargetPosition(*ai->getMoveToPos())`), refusing a zero target as the original does. Its frame update needs no AI: while the bomb is significantly above the terrain it moves its horizontal position a `1 - CourseCorrectionScalar` fraction (scalar clamped to 0..1) of the way to that target, keeping its height. A transport's `SpecialPowerCompletionDie` notes its power on death, from the primary object for the first formation member and from `INVALID_ID` (nothing) for the others. A delivered payload's first `GenerateMinefieldBehavior` takes the delivery order's move-to position as its target (`setMinefieldTarget(ai->getMoveToPos())`), so the stock ClusterMinesBomb lays its mines around the order's destination when it dies; a non-smart-border field now lays its border or footprint as above. A `FireWeapon` delivery fires the transport's current weapon at `target + DropOffset` and destroys the payload without ejecting it. A released rider of a skirmish AI hunts; another player's rider exits through its transport producer's spawn-rally door when it has one, and otherwise goes idle.

An aircraft's `CountermeasuresBehavior` launches its flares on the retail schedule, and a small missile marked to divert (decided on launch, on the module's evasion rate) goes for the newest flare; it reloads by its time, or as a jet taxis to its parking place. A propaganda tower's influence ends as it dies, a dozer or worker cancels its queued tasks as it goes, and a radar upgrade gives its radar back as it is destroyed. A parachute that strikes something immobile is jammed clear of it.

An object aligned on the terrain's slope gives its stored transform to whatever asks. A heal pad's death applies its die mux and its `DamagePercentageToUnits`/`IsBurnedDeathToUnits` share to its riders, then puts each one back in the world at the pad instead of destroying it with the building. Capturing a heal pad with `setTeam` leaves its riders inside; defecting it ejects them through `OpenContain`'s default `isKickOutOnCapture`, at the pad's position and layer, while a tunnel or cave keeps its riders.

The script engine's core runs when a game asks for it: each side's scripts and groups in order, their counters, timers, flags, enabling and calling, and the client's actions as nothing. Most conditions and actions are not ported, so the stock maps do not yet run with it.

`Player::update`'s team generic-script pass runs from `ai_team::do_team_building`, so only computer players run it for now; human and neutral teams' hooks wait for the frame/player owner, and the pass runs at the end of team building before `do_upgrades_and_skills`, not after the whole AI update as retail. For each of the player's prototypes in list order, each instance newest first, and hook slots 0 to 15, it resolves all 16 hook names together on the prototype's first attempt and keeps them, so an empty or missing name permanently disables that slot for every instance and later script-list changes have no effect. It evaluates each hook's OR-of-ANDs conditions with the team and its controlling player latched (empty AND terms skipped, an empty script false), runs the actions with the same latch, and retires a one-shot slot on success; a successful repeating hook runs again each frame. No loaded script engine makes the pass a no-op. The attempt flags (by team) and resolved hooks (by prototype) are per-`ObjectList` game state; a host reusing one list across `new_game` must clear them (current callers make a fresh list). The original's missing-script debug crash is not reproduced.

`NAMED_HAS_FREE_CONTAINER_SLOTS` reads the named unit's contain with the original's `UnsignedInt` comparison of `getContainCount()` against `getContainMax()`; an activated `OverlordContain` forwards both accessors to the contain on its first rider. A missing unit, a unit without a contain, and a container kind whose accessors are not yet written (MobNexus among them) answer false rather than stopping.

Scripts ask about named objects, teams, players, polygon trigger areas and sightings. Objects now note the areas they enter and leave; a built object's script runs.

Scripts move objects between teams (`Object::setTeam` with `onCapture`), which pays a supply center's capture bonus once and carries power, radars and cost changes to the new player; a captured transport orders its riders out through their AI (or ejects them at once when sniped), a captured tunnel moves between tracker registrations, and an Overlord takes its first rider along. An overcharge module is still always in the inactive state its constructor leaves (nothing turns it on yet): `OverchargeBehavior`'s active drain is dispatched but unreachable, and its `onCapture` returns before moving any power bonus. `SpyVisionUpdate` is ported: a `SpyVisionSpecialPower` with no target activates it for `BaseDuration` plus `BonusDurationPerCaptured` per contained unit, capped at `MaxDuration` only while the source has a container; its marks are the targets' own `vision_spied_by`/`vision_spied_mask` state, so a moving target carries the reveal; capture clears the old owner's marks and applies the new owner's over the same timer (`reference/ea-SpyVisionUpdate.cpp:66-124`, `reference/ea-SpyVisionSpecialPower.cpp:99-130`, `reference/ea-Object.cpp:4968-4990,5246-5274`). A `NeedsUpgrade` module activates for `SelfPoweredDuration`, and deletion, capture, a disabled edge and frame dispatch are wired (`reference/ea-SpyVisionUpdate.cpp:128-134,213-230`). Scripts also make sciences unavailable, change a command set's buttons for the AI's checks, pause and move special power timers, set attitudes and repulsors, stop and disband teams, and send units along waypoint paths (a team's formation is not ported). A unit or team told to move towards the nearest object type (`UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE`, `TEAM_MOVE_TOWARDS_NEAREST_OBJECT_TYPE`) goes to the closest object of the named template or `ObjectTypes` list inside the named polygon trigger and on the same map status, with the normal locomotor set; a team measures from its first member's position and orders every member that has an AI.

`TEAM_INCREASE_PRIORITY` and `TEAM_DECREASE_PRIORITY` add the team
template's `productionPrioritySuccessIncrease` to or subtract its
`productionPriorityFailureDecrease` from `productionPriority`; a missing
team is a no-op and the original's debug text is the client's.
`TEAM_CAPTURE_NEAREST_UNOWNED_FACTION_UNIT` searches from the team group's
`getCenter` for the closest object within `REALLY_FAR` that is
`DISABLED_UNMANNED`, on the map, and an enemy or neutral to the team's
controlling player (an ally is accepted only when that player controls
it), then orders every group member with an AI to enter it with
`CMD_FROM_SCRIPT`; a missing team or no such object is a no-op.

`TEAM_KILL` (and `PLAYER_KILL` before its teams die) empties each team member's occupied container first (`Team::evacuateTeam`): every live, non-destroyed member with riders is collected, then each container empties through its own removal path without exposing stealth riders. `TEAM_DELETE`/`TEAM_DELETE_LIVING` empty the player's default team through the same live, non-destroyed filter; unlike `Team::deleteTeam`, a destroyed container keeps its riders. `TEAM_DELETE` destroys an effectively dead container's riders with it, while `TEAM_DELETE_LIVING` skips such a member and leaves them attached. The script action `PLAYER_KILL` still uses its older local path: it does not withdraw the player's money and it revives a computer player's dead flag after killing its teams; `Player::kill_player` is used by the frame's victory pass only.

`Player::hasAnyBuildings`, `hasAnyBuildings(kindOf)`, `hasAnyUnits`, `hasAnyObjects` and `hasAnyBuildFacility` walk the player's team prototypes in list order, each prototype's instances newest first, then each team's members newest first. The building, unit and object queries skip effectively dead and destroyed members; the `kindOf` form ORs in `KIND_OF_STRUCTURE` and requires every bit. Units exclude `STRUCTURE`, `PROJECTILE` and `MINE`; objects exclude `PROJECTILE`, `INERT` and `MINE`, so an inert object is not an object but still counts as a unit. The build-facility query does not skip dead or destroyed members and covers command centers and templates named by `Object` prerequisites. `PlayerList::victory_conditions` defaults to 0, with `VICTORY_NOBUILDINGS` (1) and `VICTORY_NOUNITS` (2); `start_campaign_game` and `start_challenge_game` set `VICTORY_NOBUILDINGS`, while a skirmish caller still sets its own. `Player::kill_player` empties each of the player's teams' containers, marks the player dead, kills each surviving team member (a tech building joins the neutral player's default team when it has one; an effectively dead beacon is still processed when its template matches), and zeroes the player's money; the local-player/client branches and single-player computer-stays-alive exception are not modelled. The frame's victory pass, after the delayed damage, first returns unless `victory_is_tracked` (2c), then runs when `VICTORY_NOUNITS`, `VICTORY_NOBUILDINGS` or both are set. In player index order it considers each player that is not player 0, an observer, already dead, template-less or the civilian faction; each such player not already defeated by this pass is defeated once when its condition holds, and defeat calls `Player::kill_player`. With both conditions a player is defeated when `has_any_objects` is false, with `VICTORY_NOUNITS` alone when `has_any_units` is false, and with `VICTORY_NOBUILDINGS` alone when it has no living, undestroyed member with both `STRUCTURE` and `MP_COUNT_FOR_VICTORY`. Before eliminations, while `single_alliance_remaining` is false, it scans those eligible players not defeated by the current condition; when fewer than two survive or all surviving ones are allied with the first through both players' default-team relationships (`areAllies`), it sets `single_alliance_remaining` and `end_frame` to the current frame and does not rescan. `PlayerList::init` resets the alliance, end-frame and defeated state, and `Player::initFromDict` clears both player and team relationship overrides. The recorder's replay slot data, cached player pointer list and its per-slot defeated flags (the port keeps a per-player-index guard), the client messages and sounds, and the later `hasAchievedVictory`/`hasBeenDefeated` queries remain unported.

`NAMED_EXIT_ALL`, `TEAM_EXIT_ALL`, `TEAM_EXIT_ALL_BUILDINGS`, `NAMED_EXIT_BUILDING`, `PLAYER_EXIT_ALL_BUILDINGS` and `EXIT_SPECIFIC_BUILDING` order exits through the AI instead of emptying containers at once. `NAMED_EXIT_ALL` selects the normal locomotor set and evacuates the named transport's riders. A team evacuation sends ground units' riders out now, and an airborne aircraft to the highest layer's landing point to empty on arrival (`TEAM_EXIT_ALL`'s Chinook move-and-evacuate now runs in its own states, deferring an order given during a flight or combat drop). The building actions put each named or team member with an AI into its `AIExitState` from whatever contains it; `EXIT_SPECIFIC_BUILDING` accepts only a structure and, without an AI, empties its contain at once through that contain's own removal path, tunnels and heal pads included. `PLAYER_EXIT_ALL_BUILDINGS` follows `Player::ungarrisonAllUnits` and visits only `KINDOF_STRUCTURE` members, so transports stay loaded. Every order keeps `CMD_FROM_SCRIPT`. Issuing the order itself no longer stops the map; a rider leaving a garrison now leaves through `GarrisonContain::exitObjectViaDoor`. A rider leaving a combat-dropping Chinook is allowed out when it `CAN_RAPPEL`; other airborne Chinook riders wait, and a delivery craft that is not yet free returns to idle, as `getAiFreeToExit` does (`reference/ea-AIStates.cpp:6449-6488`, `reference/ea-ChinookAIUpdate.cpp:1046-1053`).

`EXIT_SPECIFIC_BUILDING`'s AI path names the structure as each rider's exit goal, even when a shared tunnel system holds riders that entered by another tunnel. `UNIT_DESTROY_ALL_CONTAINED` kills every rider `iterateContained` reaches in a nonempty named container, following an activated Overlord's redirection and a tunnel's or cave's shared list, and leaves the container in place. `NAMED_ATTACK_TEAM` has the named unit leave its group (the port keeps none), choose the normal locomotor set and hunt the named team with `NO_MAX_SHOTS_LIMIT` under `CMD_FROM_SCRIPT`; a missing unit or team, or a unit with no AI, does nothing.

Attack priority sets are made and applied by scripts and teach a unit's mood search to weigh its targets. With no camera, video or audio yet, `CAMERA_MOVEMENT_FINISHED`, `HAS_FINISHED_VIDEO`, `HAS_FINISHED_SPEECH` and `HAS_FINISHED_AUDIO` answer true at once, where retail waits for the camera, the video or the sound's length, so those scripts run early: a known difference until the client exists. `HAS_FINISHED_VIDEO` is deliberately true headless, as logic never plays the video; retail instead consults `ScriptEngine::isVideoComplete`'s completed-video list. `MISSION_ATTEMPTS` answers false, as Zero Hour's `evaluateMissionAttempts` is a hardcoded false stub, and the retired `DEFUNCT_PLAYER_SELECTED_GENERAL` conditions answer false as their retail switch does. A special power that triggers is noted as such, which the triggered-special-power conditions consume.

Sequential scripts run a team's or an object's script an action at a time, waiting while it is busy, for a frame count, until no member is contained, or, for `SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL`/`_PARTIAL`, until the named team's command button is ready for every eligible member or at least one. These two waits use the same member eligibility and `CommandButton::isReady` rules as the `SKIRMISH_COMMAND_BUTTON_READY_*` conditions (the action's player parameter is ignored), are re-tested every frame while the instruction stays current, and never reach `executeActions`. A team's group holds members as `AIGroup::add` does.

Scripts can hold a team's sequential timer for a frame count (`TEAM_SPIN_FOR_FRAMECOUNT`, the first sequential script of that team), set the scripted unstealthed status on every team member (`TEAM_SET_STEALTH_ENABLED`, with a false parameter setting `OBJECT_STATUS_SCRIPT_UNSTEALTHED` and true clearing it), and raise or lower a team prototype's production priority by its success increase or failure decrease (`TEAM_INCREASE_PRIORITY`, `TEAM_DECREASE_PRIORITY`); the priority change is prototype-wide and so reaches every instance. `PLAYER_ADD_SKILLPOINTS` runs `Player::addSkillPoints`, applying the player's skill-point modifier with `ceil`, the rank-level point cap and any rank-ups. `RESUME_SUPPLY_TRUCKING` visits every human player's non-structure team members and, for each idle AI with a supply-truck interface, sets its force-wanting state, as `Player::setUnitsShouldIdleOrResume(false)` does for the action's empty player name. `TEAM_COLLECT_NEARBY_FOR_TEAM` and `PLAYER_CREATE_TEAM_FROM_CAPTURED_UNITS` are release no-ops: the original bodies are a `DEBUG_CRASH` and empty respectively, and their lookups are skipped. A missing named team or player makes these actions do nothing.

A script's group move sends each member to its own offset from the destination, the nearest first (`adjustDestination` with the group's destination, with `tightenPath` and `checkPathCost`). A large or spread out group marches in columns along a shared ground path instead.

`SKIRMISH_FOLLOW_APPROACH_PATH` and `SKIRMISH_MOVE_TO_APPROACH_PATH` resolve the named team, average every member's position for its center, and find the waypoint on the path named `waypointPathLabel + (enemyPlayer.mp_start_index + 1)` by `getClosestWaypointOnPath`; a missing or empty team, a missing enemy, or no such waypoint is a no-op. Following orders each member that has an AI along it with `CMD_FROM_SCRIPT`, as individuals or as a team per the flag; moving orders the team group to the waypoint's own location (`groupMoveToPosition`). Following first runs `AISkirmishPlayer::check_bridges`, when the script's `<This Player>` resolves, with the team's first member and every terrain waypoint from the chosen one to the end; moving does not check bridges.

`NAMED_FIRE_SPECIAL_POWER_AT_NAMED`, `TEAM_GUARD_SUPPLY_CENTER` and `NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH` now dispatch through the real script engine. `TEAM_GUARD_SUPPLY_CENTER` resets the supply-source attack scan, prefers the source the player was attacked at, otherwise finds the AI's supply center for the requested value, offsets the guard point 0.8 of the warehouse geometry radius away from the enemy structure center, and orders the team to guard it. `NAMED_USE_COMMANDBUTTON_ABILITY_USING_WAYPOINT_PATH` only uses buttons carrying `CAN_USE_WAYPOINTS`; a button without it does nothing, as retail's DEBUG_CRASH does. `NAMED_FIRE_SPECIAL_POWER_AT_NAMED` requires the named caster, target and power template before firing at the target. `WATER_CHANGE_HEIGHT` sets a named water area's polygon height (truncated to whole units, as the trigger's integer points hold it) or the grid's transform, reclassifies the pathfinder map in place (`forceMapRecalculation` is `classifyMap`, keeping obstacles) and, when the water rises, deals 999999.9 `WATER` damage to every object the new height leaves underwater in the table's bounding circle. `WATER_CHANGE_HEIGHT_OVER_TIME` queues up to 64 changing tables, one entry per table, starting from `getWaterHeight` (0.0 for the grid handle, as retail's crash path answers); `TerrainLogic::update` steps them after the script engine and before the object updates, damages only on frames divisible by 30 and always on the final step, which forces the pathfinder update. `LOCALDEFEAT` records the defeat result without the end-game timer, so the game keeps running. `PLAYER_REPAIR_NAMED_STRUCTURE` queues the structure on the player's AI repair list. `CAMERA_MOTION_BLUR_END_FOLLOW` is a view-only no-op, but `CAMERA_MOD_FREEZE_TIME` still stops by name with the missing camera-path timing: it latches the view's camera freeze, and `GameLogic::update` skips the rest of the logic frame only while that view is frozen and its camera movement is unfinished (`reference/ea-ScriptActions.cpp:6530-6532`, `reference/ea-GameLogic.cpp:3627-3636`). `TEAM_WAIT_FOR_NOT_CONTAINED_ALL` and `_PARTIAL` join the sequential-only waits; reaching `executeAction` is a release no-op, as the original only debug-crashes there (`reference/ea-ScriptActions.cpp:7358-7366`, `reference/ea-ScriptEngine.cpp:7988-7995`). `NAMED_SET_EVAC_LEFT_OR_RIGHT` stores the value in a garrison's `m_evacDisposition` (other contains ignore it). `GarrisonContain::exitObjectViaDoor` then sends a rider to the left (1) or right (2): it draws a door point in the building's local frame (x in ±major/4, y in minor/2 to 2·minor on that side) and a walk-to point (x in ±major, y ten half-widths out), in that order from the logic stream, transforms both by the building's matrix, and follows the adjusted path; any other value bursts from the center as before.

`ScriptActions::executeAction` dispatches the remaining stock skirmish actions. `SKIRMISH_BUILD_BUILDING` uses the current player and parameter 0. `AI_PLAYER_BUILD_SUPPLY_CENTER` resolves parameter 0, then passes building parameter 1 and cash parameter 2 to `buildBySupplies`. `AI_PLAYER_BUILD_TYPE_NEAREST_TEAM` resolves player 0 and team 2 before placing building 1. `SKIRMISH_BUILD_BASE_DEFENSE_FRONT`/`_FLANK` use the current player and the action type's flank flag; `SKIRMISH_BUILD_STRUCTURE_FRONT`/`_FLANK` use the current player, building parameter 0 and the action type's flank flag. `SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST` resolves player 0 and power 1; `PLAYER_SELL_EVERYTHING` resolves player 0. Missing names and short parameter lists are no-ops. `SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL`/`_PARTIAL` are sequential-script waits; reaching `executeAction` is a release no-op, as the original only debug-crashes there. `PLAYER_DISABLE_FACTORIES` remains unported.

`SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST` resolves its enemy through `ScriptEngine::getSkirmishEnemyPlayer`: the script current player's current enemy, with a skirmish AI first running `AISkirmishPlayer::getAiEnemy` (reacquiring every 5 seconds), a campaign AI or player without AI having none, and otherwise the first human; without a script engine the action player stands in for the current one. It walks the named action player's team prototypes, instances and members in retail order and, for each team, fires the first ready module of the named power through `doSpecialPowerAtLocation`. The target comes from `AIPlayer::computeSuperweaponTarget`/`getPlayerSuperweaponValue`: the 10x10 coarse grid over the enemy structure bounds (or map extent), the 1..4 direction draw, the 11x11 fine grid preserving the original `(x-5)` for both coordinates, the 40-unit minimum value radius, sneak-attack negative defenses and units, command-center/superweapon scaling, and `cash > -1` success. Skirmish cluster mines use `AISkirmishPlayer::computeSuperweaponTarget`'s 0..2 Center/Flank/Backdoor draw and start-index-suffixed waypoint, then the base-edge point toward the waypoint (or enemy structure center) with terrain Z. Sneak attack then calls `calcClosestConstructionZoneLocation` with the module's reference template when it has one. A missing player, enemy, power or ready module is a no-op; unported location-effect subclasses stop by name. The original's uninitialized best-position state is deterministically zeroed here.

Hunting (`TEAM_HUNT`, `NAMED_HUNT`, `PLAYER_HUNT`) and attacking an area
(`TEAM_ATTACK_AREA`, `NAMED_ATTACK_AREA`) are `AIHuntState` and
`AIAttackAreaState`: each second the closest attackable enemy anywhere (in the
trigger area) becomes the goal of a nested attack machine, teams with
`teamAttackCommonTarget` share a target, and the state ends when nothing is
left, except for a player told to hunt. The easy difficulty's exception to
common targets cannot arise while the game's difficulty is not ported.

Units enter transports, garrisons and hackers' centers (`NAMED_ENTER_NAMED`,
`TEAM_ENTER_NAMED`, `*_GARRISON_SPECIFIC_BUILDING`,
`*_GARRISON_NEAREST_BUILDING`) through `ActionManager::canEnterObject`,
`AIEnterState` and `OpenContain::onCollide`. Before the capacity check, a
collision puts out every rider whose controlling player differs from the
entering object's: a `STEALTH_GARRISON` rider is marked detected first, a
rider with an AI enters `AIExitState`, and one without an AI is removed at
once; same-player riders and the entering object itself stay. The rule
reads the collided module's own list — a transport's or overlord's contained
list, a garrison's, or a heal pad's riders in entry order; tunnel and cave
riders stay on the shared tracker and are not seen. A heal pad's rider
leaves by the base `exitObjectViaDoor`. A contained stealth rider whose AI
exit waits reaches `StealthUpdate`'s
`recalcApparentControllingPlayer`, which applies the garrison team
recalculation above without stopping the map. Inside a `GarrisonContain` a unit is
held at the center with its garrisoned weapon bonus, and the building joins the
rider's player until the last rider leaves. A garrison that dies follows
`OpenContain::onDie`: its `DamagePercentToUnits` share is dealt to each rider,
`killRidersWhoAreNotFreeToExit` is the base's empty one, and
`GarrisonContain::removeAllContained` then empties it without exposing stealth
riders (its rally-point validation is not modelled). Entering an Overlord that
redirects to its rider still stops the map by name.

`TEAM_GARRISON_NEAREST_BUILDING` follows
`ScriptActions::doTeamGarrisonNearestBuilding`: a `MONEY_HACKER` leader
searches the nearest `FS_INTERNET_CENTER`, while any other leader keeps
`canPlayerGarrison`, which accepts only a structure with a
`GarrisonContain`. For each building the action reads `getContainMax`
and `getContainCount`, orders eligible `INFANTRY` members with an AI and
without `NO_GARRISON` through `aiEnter` with `CMD_FROM_SCRIPT`, and
fills each building's open slots in turn until no eligible member is
left. An `InternetHackContain` is a
`TransportContain`, so its slot capacity is its max; a contain kind
whose max is not ported is skipped rather than stopping the script
engine.

Scripted units wander along a path or panic along it (`TEAM_WANDER`,
`TEAM_PANIC`), mill around where they stand (`TEAM_WANDER_IN_PLACE`), and follow
a path's points without a search and through other units, off the map if it
goes there (`*_FOLLOW_WAYPOINTS_EXACT`). A team following a path as a team
(`TEAM_FOLLOW_WAYPOINTS` with its flag) keeps each member's offset from its
center at the slowest member's speed, and the first to arrive moves the whole
team to the next waypoint; a skirmish AI's team may arrive early by
`SkirmishGroupFudgeDistance` for each member. A repulsor met while wandering
stops the map by name, as `AI_MOVE_AWAY_FROM_REPULSORS` is not ported.

`CREATE_REINFORCEMENT_TEAM` makes a team in rows at its origin waypoint. On foot
it is active at once and moves as a group. With a transport, the members board,
another transport being made at the destination when one is full, each in a
parachute if the transport delivers from the air, or in another container named
by the transport's `DeliverPayload` `PutInContainer`. A container is made and
checked with `isValidContainerFor`; a full or invalid one is left empty in the
world and the member boards the transport itself. Otherwise the port boards
the empty container into the transport, puts it back at its made position to
fill it there through the shared contain dispatch, then moves it to the
transport. Enclosing removal now walks the container's list and takes the
riders it does not enclose out of the world with it, so a container the
constructor already filled (an overlord payload) boards the transport first;
the transport's `onContaining` still runs before the container's, but the
final containment and the rider's deployment position are the original's.
An airborne delivery goes by
`deliverPayloadViaModuleData`; a ground transport moves in `AI_MOVE_AND_EVACUATE`,
lets its riders out through its door and exit paths on arrival, activates the
team, and with `teamTransportsExit` returns in `AI_MOVE_AND_DELETE` to vanish. A
non-Chinook transport's `AIMoveAndEvacuateState` and `AIMoveAndDeleteState`
lock its machine: a base order is ignored, though a move-to still clears its
blocked flags, the command source is kept where the original sets it, and a
follow path still records its goal path because `setGoalPath` does not check
the lock; a Chinook's own evacuation and head-off legs stay unlocked. Paths that clear
the machine outside the base dispatch (an AI player's idle, joining a team
and the attack entry points) still do not check the lock. A team that
starts full with transports of its own loads into them through the partition
solver.

A computer player allowed to build units now builds teams (`AIPlayer`'s
`selectTeamToBuild`, `selectTeamToReinforce`, `queueUnits`, `checkQueuedTeams`
and `checkReadyTeams`, and `BUILD_TEAM` and `RECRUIT_TEAM`): it picks at random
among the highest priority teams whose production condition holds, recruits what
it can from teams below it, queues the rest at factories, and activates the team
when it is built and idle, or disbands it when time runs out. Supply trucks are
queued for its supply centers and sent to them; a center with enough gatherers
is recounted through `queueSupplyTruck`'s full-center branch: a rebuild hole is
skipped, a non-owned `SUPPLY_SOURCE` within `SUPPLY_CENTER_CLOSE_DIST` (20
pathfind cells of 10 units) plus the center's bounding circle is used when it
has no warehouse module or a `SupplyWarehouseDockUpdate` holding
`boxes * baseValuePerSupplyBox > 0` and whose owner is not an enemy, then the
harvesters whose preferred dock is the center are counted, the idle ones sent
back with `CMD_FROM_PLAYER`, and the count stored. `queueSupplyTruck` walks
templates in `ThingFactory::firstTemplate` order, newest-loaded first
(`ThingFactory::addTemplate` links each new template at the head; the port's
definition-order vector is walked from the back), and queues the first
`HARVESTER` for which `findFactory` finds a finished, unsold factory whose
command set builds it. A reinforcement joins its
team by `AIUpdateInterface::joinTeam`: after choosing the normal locomotor set
it clears its machine and takes the first other team member with an AI that is
not held; an idle one sends it to that member's position, while a busy one
copies the member's goal object (taking that object's position too) or, when it
has none, its goal position, keeps `CMD_FROM_AI`, and enters the machine's
default `AI_IDLE` state (the current state read after the clear is invalid).

Factories research upgrades (`ProductionUpdate::queueUpgrade` with its refusals,
the upgrade's price and time, refunds on cancelling) for script command buttons on
a named unit or a team and for `AI_PLAYER_BUILD_UPGRADE`; `PLAYER_BUILT_UPGRADE`
and its named form hear of them. `STOP`, `SWITCH_WEAPON` (the permanent weapon
lock), firing at an object and the hijack, carbomb and sabotage buttons work.
A `FIRE_WEAPON` button with `NEED_TARGET_POS` on a unit with an AI takes a
temporary lock on the button's weapon slot and attacks the position with the
button's `MaxShotsToFire`; at a position, a unit without an AI, or a
button without `NEED_TARGET_POS`, does nothing. With an object target and
`ATTACK_OBJECTS_POSITION`, a script- or AI-sourced button takes the same
temporary lock but orders `aiAttackPosition` at the target object's position
with the button's `MaxShotsToFire`, keeping no victim; without the option it
orders `aiAttackObject`. An object that fails the button's enemy, neutral or
ally relationship check is ignored before the lock or either order. A `SELL`
button starts `BuildAssistant::sellObject` (a non-structure is left alone).
On a unit with
an AI, a `FIRE_WEAPON` button with no object or position requirement takes a
temporary lock on the button's weapon slot and attacks the object's own
position (the community 09/08/2025 null-pointer fix), while a `FIRE_WEAPON`
button that requires a target and has none does nothing; without an AI the
no-target button does nothing. On a unit with an AI, a hack button first passes
`isAllowedToRespondToAiCommands` (dead, sleeping and
`ForbidPlayerCommands` units ignore it); a unit with a
`HackInternetAIUpdate` clears its machine, records the source and enters
`UNPACKING` through `AIUpdateInterface::privateHackInternet`
(`reference/ea-AIUpdate.cpp:4144-4166`), while one without the module
clears the machine, keeps the command source and wakes without entering
`AI_IDLE` or drawing its random sleep offset, as `privateHackInternet`
does around its failed module lookup (`reference/ea-AIUpdate.cpp:2626-2629`).
Without an AI the button falls through and does nothing, and the
at-position and at-object forms remain no-ops. `InternetHackContain` gives
its riders the automatic `aiHackInternet` order
(`reference/ea-InternetHackContain.cpp:85-91`). A special power
button runs its power's module (a non-script one only after
`SpecialPowerStore::canUseSpecialPower`), and an effect that is not ported
stops by name. A combat drop at an object works; a missing `RopeName`
template no longer stops it, the rope drawable being the client's, and with
no ropes or no art the drop ends at once; one at a position or with no
target is ignored. Unit-build and
dozer-construct buttons on a factory queue the unit through `ProductionUpdate`,
taking its production id before the queue's checks, and a computer player binds
a work order to the factory only when the queue accepts it.

`DOZER_CONSTRUCT` at a position runs `BuildAssistant::buildObjectNow` with
the source object as constructor. A dozer constructing anything but a
`KINDOF_LINEBUILD` stops and takes its construct task, paying for and
starting the structure under construction; every other constructor
instantiates the button's thing at once on the controlling player's
default team with the source as producer. The instant branch leaves a
structure's `UNDER_CONSTRUCTION` status set, as retail does: only the
dozer finishing it or a matching AI build-list entry clears it, and the
cost is not withdrawn. A null `Object=` does nothing; a source whose
command set does not offer an equivalent buildable thing is refused.

`TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE` takes the team's button
source object as `AIGroup::getSpecialPowerSourceObject`/`getCommandButtonSourceObject`
does (with no such member it does nothing) and searches from the group's
`getCenter` (the AI members' centroid, or every non-held member's centroid when
none has an AI) for the closest object of
the named template within `REALLY_FAR` that is on the source's map status and
is an enemy or neutral to the team's player (or a team that player owns, but
not another player's ally); a name that is not a template is looked up as an
`ObjectTypes` list instead, taking the nearest object of each type in list
order and keeping the strictly closer one. A template with no match returns
before issuing the button; a missing list, or no match in it, still issues the
button with a null target, so `STOP` idles each member and the other
object-target buttons do nothing. `PartitionFilterValidCommandButtonTarget` is
not reproduced because it needs the unported
`ActionManager::canDoSpecialPowerAtObject`; a special-power button can pick a
target it would reject, and a special power with a null target is not run.

Scripts set units guarding where they stand, a position, an object or a trigger area
(`AIGuardState` and its machine). A guard returns, waits, attacks what comes within
its inner range, chases within its outer range until `GuardChaseUnitsDuration` runs
out and answers whatever hits it, only noticing a hit when it wakes from its scan
sleep as the game does. An area's radius keeps the original's error of taking half
the sum of its low and high `y` as its half height, and an area guard's attack is
measured from the origin in its inner state, as in the original. Picking up a crate
is not reached, since nothing tells a unit of one. A template with
`EnterGuard` searches for the closest object `canEnterObject` accepts
without a capacity check and, when it also has `HijackGuard`, for the
closest live enemy vehicle that is neither aircraft nor drone and that
`canHijackVehicle` (its `ConvertToHijackedVehicleCrateCollide`) accepts;
otherwise only a neutral enterable object qualifies. The guard's
`canEnterObject` now applies the aircraft/airfield case: an aircraft with
`DECK_HEIGHT_OFFSET` is refused when its z is at or below its carrier's deck
height, and any aircraft is refused when it is not above its own layer;
otherwise an `FS_AIRFIELD` must belong to the same
controlling player and already hold its id or be able to reserve a space for
its template through a `ParkingPlaceBehavior` or `FlightDeckBehavior`; a
helipad unit needs that reservation rather than merely an empty space, and
an airfield whose parking info is not built has none. The `moving` enter
check now uses the same aircraft/airfield gate, so a guarded aircraft can
move to a selected airfield. Its inner state runs
an `AIEnterState` for that nemesis, checking capacity, until it enters or
fails, or an enemy takes the goal and the guard attacks it; leaving
clears the ignored obstacle, the move and the goal, and drops the team
target.

Retaliation is ported through `ActiveBody::attemptDamage`'s tail and
`AIGuardRetaliate` (`reference/ea-ActiveBody.cpp:688-791`,
`reference/checkouts/.../GameLogic/AI/AIGuardRetaliate.cpp:118-797`): after a damage attempt that is
not healing and is not refused as indestructible, effectively dead or
unsubduable subdual, an object whose controlling player is human and has
`m_logicalRetaliationModeEnabled` on (1097) checks the damager through
`shouldRetaliateAgainstAggressor`: not airborne, an enemy, within
`MaxRetaliateDistance` between bounding circles, and the hit object not a
drone. It then offers `aiGuardRetaliate` at its own position with
`NO_MAX_SHOTS_LIMIT` to every object of that player or its allies within
`RetaliationFriendsRadius` plus the victim's bounding circle, in
`ITER_FASTEST` order, that is mobile, not a drone, has an idle AI, is not
stealth-undetected and is not using an ability, and that can attack the
damager. The retaliate machine starts at
`AI_GUARD_RETALIATE_ATTACK_AGGRESSOR`, notices new aggressors only from
Return and Idle, exits when Idle fails, uses 1.5× the standard guard range
inside and 0.67× (vision + standard) outside, gives up when its own attack
leaves the standard guard range, draws
`GameLogicRandomValue(0, GuardEnemyReturnScanRate)` on Return entry and
`GameLogicRandomValue(0, GuardEnemyScanRate)` on Idle entry. The
crate-pickup simplification and the disguise path of
`PartitionFilterRejectBuildings` remain as for the plain guard.

A team attacks another team member by member (`AIAttackSquadState`), at the normal
difficulty's choice of the closest, a computer player's asleep or passive units
excepted. Buttons on a team at a named unit or a waypoint and `TEAM_PARTIAL_USE_COMMANDBUTTON`
for upgrades work. For a no-target special power, `TEAM_PARTIAL_USE_COMMANDBUTTON`
applies `CommandButton::isValidToUseOn`: the object must have the power's module
and the power must be one of the six kinds `ActionManager::canDoSpecialPower`
accepts without a target (Remote Charges, CIA Intelligence, Communications
Download, Detonate Dirty Nuke, Change Battle Plans and Launch Baikonur Rocket);
readiness and required science are not part of that test. A scripted use then
forces the power, while a non-script use still passes
`SpecialPowerStore::canUseSpecialPower`'s module and science checks.
`PLAYER_ACQUIRED_SCIENCE` hears of sciences added once scripts run, not of those a
player starts with, whose order against the script engine's start is unverified.
`SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE` keeps its first answer. The three
multiplayer victory conditions still answer false: the port does not yet
expose `VictoryConditions`' tracked victory and defeat state to scripts.

`PLAYER_HAS_SCIENCEPURCHASEPOINTS` answers true when the named player exists and
their current science purchase points are at least the integer parameter.
`PLAYER_CAN_PURCHASE_SCIENCE` resolves the science by name and follows
`Player::isCapableOfPurchasingScience`: it must exist, not already be owned,
disabled or hidden, have all its prerequisites, and cost a nonzero number of
points the player has; a missing player or science answers false.
`SKIRMISH_NAMED_AREA_EXIST` uses the same qualified trigger-area lookup as the
other area conditions and ignores its player parameter.
`SKIRMISH_COMMAND_BUTTON_READY_ALL` and `_PARTIAL` resolve the named team and
command button, answering false if either is missing, then walk the team's
members: a special-power button skips a member without that power type, a button
with neither a special power nor an upgrade skips every member, and each
remaining member is ready when the module for the button's exact power template
has `getPercentReady() == 1.0` (a power paused at exactly 1.0 is not
ready, and a shared timer asks the controlling player's ready frame) or when
its upgrade would apply but is not already owned. The power's required science is not
consulted, matching `CommandButton::isReady`; an empty eligible set is true for
ALL and false for PARTIAL. These conditions do not cache their answers.

`SKIRMISH_SUPPLIES_VALUE_WITHIN_DISTANCE` scans `FROM_CENTER_2D` around the qualified trigger's center out to `trigger.radius() + the distance parameter`, for on-map `STRUCTURE`s controlled by the player or neutral to it. The greatest `Player::getSupplyBoxValue() * SupplyWarehouseDockUpdate::getBoxesStored()`, unsigned before it becomes `Real`, must be strictly above the value parameter. `SKIRMISH_PLAYER_HAS_COMPARISON_CAPTURED_UNITS` counts the player's objects whose private `CAPTURED` status is set and applies the parameter's comparison. Both evaluate afresh each frame; a missing player or trigger answers false.

A computer's alert unit on a waypoint path turns to attacking along it
(`AIAttackFollowWaypointPathState`). The old state's update goes on after that in the
original; here only its move's update runs, not the rest, which works on the state
just left and whose result is ignored.

A team's units are shared among its transports (`PartitionSolver`, which only ever
solves the fast way), walking in for `TEAM_LOAD_TRANSPORTS` and put straight in for a
reinforcement team that starts full. The original's `std::sort` keeps equal sizes in
order up to 16 items; this sort always does, so a larger team with equal sizes could
differ. An Overlord that redirects to its rider still stops by name here.

`SUPPLY_SOURCE_SAFE` looks for the warehouse a computer would use
(`findSupplyCenter`) and for enemies near it. Only a skirmish computer's
`getAiEnemy` acquires an enemy; the base `AIPlayer::getAiEnemy` is null, so a
campaign computer's `findSupplyCenter` applies no 60/40 enemy-distance test.
A skirmish computer acquires its
enemy through `AISkirmishPlayer::acquireEnemy`/`getAiEnemy`: it keeps a current
enemy that still has any units and any build facility, and otherwise takes the
closest enemy player by its structure bounds' centre, skipping one with no
objects, replacing its distance with half of `HUGE_DIST` squared when it has no
units or no build facility, adding 500×500 for every skirmish AI already
targeting it (the acquiring player's own current enemy counts) and subtracting
25×25 (clamped at zero) for every skirmish AI other than the candidate whose
current enemy we are, and rechecking every 5 seconds (150 frames).
`findSupplyCenter` then rejects a warehouse when
`distToUsSqr * 0.4 > distToEnemyCenterSqr * 0.6f`. A skirmish query through an
immutable context still stops by name because acquiring the enemy needs
mutation. `BRIDGE_BROKEN` and `BRIDGE_REPAIRED` answer from `BridgeBehavior`'s
damage-state change (below).

`SUPPLY_SOURCE_ATTACKED` asks `Player::isSupplySourceAttacked`: a missing
player or a player without an AI answers false. Frame 0 only schedules the
first scan at frame 10. Before the next scan, or when the player's last attack
frame is more than ten frames old, it answers false without moving the check.
Otherwise it records the first `CASH_GENERATOR`, `DOZER` or `HARVESTER` on the
player's teams whose active body's last damage is newer than ten frames, and
answers true. `m_lastDamageCleared` is not consulted; retail checks
`m_noEffect`, and an active body only records damage that took effect. The
pinned `SCAN_RATE` is frames despite the source comment calling it seconds.

`PLAYER_HAS_POWER` and `PLAYER_HAS_NO_POWER` use `Energy::hasSufficientPower`,
so an active power sabotage makes a player unpowered.
`PLAYER_POWER_COMPARE_PERCENT` uses `getEnergySupplyRatio`, which is zero while
sabotaged. `PLAYER_EXCESS_POWER_COMPARE_VALUE` uses `getProduction() -
getConsumption()`: sabotage zeroes production but not consumption, so the
excess can be negative.

A unit that can be repulsed runs from what it sees (`AIMoveAwayFromRepulsorsState`,
`findSafePath`), then wanders in place until the next threat. A waypoint on a wall gives
a goal on the wall. The repulsor flight has a test; the wall goal does not, and
`waypoint_goal_layer` now follows the original's `m_goalLayer` for a follow path's goal,
where the port had taken the destination's layer.

`TEAM_HUNT_WITH_COMMAND_BUTTON` sets `CommandButtonHuntUpdate`: a weapon button hunts
with its weapon locked until someone other than the AI gives an order. A special power
with a `SpecialAbilityUpdate` scans every `ScanRate` while idle and its ability
inactive, and otherwise waits `ScanRate`; a hijack, carbomb or sabotage button
scans for the nearest object its predicate accepts (`CONVERT_TO_CARBOMB` allows
neutrals). Both apply the partition's
alive, same-map and undetected-stealth filters, then the button's relationship
(neutrals only for carbomb; a capture power skips the caster's and allied buildings
instead), order the victim through `doCommandButtonAtObject` from the AI, and sleep
rather than stop when nothing is found. A special power with no ability update (an
`OCLSpecialPower`, for one) sleeps forever, as `findSpecialAbilityUpdate` returning
null does. The special-power scan uses the attack-priority ordering and the
capture/Black-Lotus exceptions but still omits
`ActionManager::canDoSpecialPowerAtObject`'s readiness, shroud and per-power target
checks. A container's hidden riders hide it only through
`GarrisonContain::getApparentControllingPlayer`; an overlord, transport, cave or
parachute full of undetected stealth riders stays visible.

A player's tunnels share a `TunnelTracker`: units enter and leave any of them, heal
inside, and die in the cave-in when the last one goes. A tunnel remembers an enemy that
hits it as the nemesis, which nothing yet asks about. Capturing a tunnel follows
`TunnelContain::onCapture`: it leaves the old owner's tracker (`onTunnelDestroyed`),
caving in that system's riders if it was the last tunnel, otherwise retargeting those
who entered by it to the first one left, then registers with the new owner's tracker
(`onTunnelCreated`) even when it was the old owner's last. Selling a tunnel follows
`TunnelContain::onSelling`: only the last tunnel ejects its riders before
unregistering, so selling the last two at once cannot cave them in; any other
unregisters and leaves its riders in the shared tracker. A stealth check on an
enemy tunnel's occupants does not yet see those inside.

Caves of one index share a tracker the same way (`CaveContain`, `CaveSystem`). The
first one in takes all of them for its player and they go back when the last one
leaves. `SET_CAVE_INDEX` moves an empty cave to another set. A cave defects with
`Object::defect`: the object refuses while contained, under construction or
sold, or when the new team is its own; otherwise it cancels and refunds all
production, sets the private `UNDETECTED_DEFECTOR` status for the requested
time, changes team, idles its AI, ejects `isKickOutOnCapture` riders (caves and
tunnels keep theirs), defects its parked units and moves the mines it owns.
`Object::getRelationship` makes an undetected defector neutral to itself and an
ally to everyone else; the object's `ObjectDefectionHelper` clears the status at
its absolute end frame.

A group on the ground moves in columns: `friend_computeGroundPath`, `Pathfinder::findGroundPath` (a search for a path six cells wide, narrower only at a cost) and `Path::optimizeGroundPath`, then `friend_moveInfantryToPos` and `friend_moveVehicleToPos`, with their column evening, their priorities on foot and their places at the goal. The original leaves the cost of a step onto the goal cell unset, which takes the cost last worked out; the port keeps that. Formations, which belong to a human player's orders, are still not ported.

Units enter a Helix (`HelixContain`, on `TransportContain`): riders are held
and take the garrisoned bonus, and lose both on leaving; when it dies they
come out, and capturing it leaves them inside. A portable structure is valid
while the Helix carries none; it becomes the Helix's designated portable
structure, is not added to the contained list or counted by
`getContainCount`, is marked contained by the Helix (unselectable, not
masked), takes the held flag, the garrisoned bonus and its transport slots
less one, and on every update follows the Helix's position and orientation.
A second portable structure falls back to the transport's list. On death the
carried structure is killed before the transport's death handling, and its
removal clears the designation. A Helix's own portable structure may fire
although it is not infantry, while nested containment still denies it. An
initial Helix payload is made from its `PayloadTemplateName`s at its first
update (no stock Helix names one), and `onBodyDamageStateChange` passes a
state short of rubble to the carried structure.

A deploy-style unit (`DeployStyleAIUpdate`) moves as any other while it stays ready to move. Deploying for an attack, an attack-follow, a position attack or a guard, with its busy state and turrets, is ported.

A Chinook lands for those wanting to enter or leave (`ChinookTakeoffOrLandingState`, `adjustToLandingDestination`), takes off when none do unless a repair airfield is healing it, and keeps an order given on the ground or in between for after (`ChinookAIUpdate::aiDoCommand`). A reinforcement evacuation runs in its own states (`MOVE_TO_AND_EVAC`, `LAND_AND_EVAC`, `EVAC_AND_TAKEOFF`, and with `TransportsExit` `TAKEOFF_AND_EXIT` then `HEAD_OFF_MAP`), emptying its container with `removeAllContained(FALSE)` and activating its team, and returning to the position recorded when the order began before leaving the map; unlike the other transports' locked `AIMoveAndEvacuate`/`AIMoveAndDelete` states, its legs are ordinary states that a command ends. An evacuation order given while it is already taking off, landing or combat dropping is kept pending in the machine's `goal_path` (its goal object and position stay with the live drop or run) and is re-run through `ChinookAIUpdate::aiDoCommand` when the flight reaches `AI_IDLE`. An order given during an evacuation landing therefore waits through `EVAC_AND_TAKEOFF`/`EVAC_AND_EXIT` and the take-off that follows; after `TAKEOFF_AND_EXIT` it is dropped as the Chinook enters `HEAD_OFF_MAP`. A script face order on a flying Chinook clears its evacuation or head-off-map leg first and then faces; the other paths that clear the machine without `ChinookAIUpdate::aiDoCommand` (`aiBusy`, docking, joining a team) still stop by name. A Chinook given a repair order through `aiGetRepaired` runs `ActionManager::canGetRepairedAt`, records the airfield for healing, and flies to a clear position around it to land (`MOVE_TO_AND_LAND`). Its parking place lists it as a healee while it is landed and heals it; at full health, with no pending command, it de-registers and takes off. An ordinary Chinook command resets the registration first, as `ChinookAIUpdate::aiDoCommand` does; a script face order does too, before it takes or replaces the command. A dead, missing or non-airfield depot clears the registration while a landing move already begun still finishes. An evacuation or head-off order replaces a pending repair, and its state clears a registration and stale landing marker on the next update. A repair order given while landed, taking off, landing or combat dropping waits in the pending command slot and runs when the Chinook is idle; a landed Chinook takes off first. The `AICMD_GET_REPAIRED` command-button/UI dispatch is not yet wired, and client healing effects are not modelled. On every tenth frame a Chinook with a current victim gives it to each rider whose AI has none (`aiAttackObject(victim, 999, CMD_FROM_AI)`), when the container lets passengers fire; a rider already attacking keeps its own victim.

Deleting or killing an Overlord follows `OverlordContain::onDelete` and `onDie`: a rider with no contain goes as a transport's riders do, and one with a contain is handled apart, in the order the original sets. A jet gives up its airfield's or flight deck's place when deleted (`JetAIUpdate::onDelete`).

Sticky bombs are ported as `StickyBombUpdate`: a charge rides on what it was put
on, or stays on the ground by what cannot move, and goes with a dead target.
`NAMED_SET_BOOBYTRAPPED` and `TEAM_SET_BOOBYTRAPPED` put a booby trap at a random
place on a victim's perimeter. It goes off as an enemy enters a transport,
garrison or tunnel, or as its victim dies, hurting those near by the size of what
it was on. Its pings and FX are the client's. A shooter placing one does so
through its special ability; the TNT, timed-charge, booby-trap and
remote-charge powers are ported. Capturing an Overlord takes its
first rider along.

`TEAM_GUARD_IN_TUNNEL_NETWORK` is ported with `AITNGuardMachine`: members go into
the nearest of their player's tunnels and wait, come out by the tunnel nearest what
attacks the network, chase it until the guard's chase time ends, then go back in.
`m_scanForEnemy`, read only in the original's inner state, is uninitialized there
and never set; the port takes it as false, so `TunnelNetworkScan` does not run. A
tunnel taken by an enemy while a unit walks to it ends the walk.

`DeployStyleAIUpdate` is ported in full: it deploys with a victim in range, with a
position attack's goal in range, or while idly guarding, packs to move, reverses
either part way, centers its turrets first when it must, and holds its other
states busy while it does. An attack with an invalid victim id measures the
current weapon's range to the machine's goal position, as
`AIUpdateInterface::getCurrentVictimPos` does; an id whose object has left the
lookup is not a position attack. A `FIRE_WEAPON` position button can now install
such an attack, so a deploy-style unit has a goal position to measure.

`canEnterObject` now asks a unit's crate modules whether they would like to collide
with the goal, by each one's `isValidToExecute`, so hijackers, terrorists, saboteurs,
salvagers and pilots may head for what they could act on. The car bomb,
hijacked-vehicle, veterancy, money, salvage, unit, sabotage command center,
sabotage superweapon, sabotage supply center, sabotage power plant, sabotage
internet center, sabotage military factory and sabotage supply dropzone crates
are ported, and fake-building sabotage deals its target maximum health as
unresistable, detonated damage. A jet destroyed on a flight deck gives up
its space. `NAMED_SET_UNMANNED_STATUS` disables a unit and gives it to the
neutral team. A power plant without its upgrade has nothing to clean up as
it is destroyed.

Pilots are ported as `VeterancyCrateCollide`, with `PilotFindVehicleUpdate`: a computer
player's pilot heads for its nearest healthy vehicle, promotes it on touching it, and
its script name goes with it. Veterancy crates that promote all near follow the same
path. Destroying a battle plan building before it has picked a plan needs nothing.

A garrison that does not enclose its riders is ported: they stay in sight and held at
its `STATION` bones as it updates, and come down to the ground as they leave. A spy
vision building now activates through its special power or `NeedsUpgrade`, and clears
its marks on deletion or applies the new owner's on capture (above).

A bridge's height is the plane through its from-left, from-right and to-left corners
(`getBridgeHeight`); a vertical bridge, whose plane the vertical query line never meets,
leaves the original's intersection fraction uninitialized and remains an explicit stop
rather than an invented height. Stock bridge corners offset each end along the horizontal
left normal, so no stock bridge is vertical
(`reference/ea-TerrainLogic.cpp:941-958`, `reference/ea-W3DBridgeBuffer.cpp:363-397`).

A bridge and its towers share damage and healing by the same fraction of their own health, and
die together. A bridge's damage state change sets off its template's transition effects, in the
logic's random order, and reaches the terrain logic: made rubble, its pathfinding layer is
destroyed and everything standing on it dies of the fall; healed, the layer returns. Its timed
death effects and creation lists run from its death frame. `BRIDGE_BROKEN` and `BRIDGE_REPAIRED`
answer from this. The scaffolding a dozer's repair would raise is not modelled; retail 1.04's
`ActionManager::canRepairObject` rejects bridges and bridge towers, so a dozer never raises it.

A carrier with an empty space queues a replacement jet, which its player pays for at the full
cost when `BuildAssistant::canMakeUnit` allows it. The jet appears at its runway's first creation
point and taxis from the hangar to its space. A flight deck reads its runways' bones and reserves
spaces (building that info on demand for a reservation before its first update), and its parking give-up rule is ported (above). A command from outside the AI records one of idle, attack-move, attack-object or guard-position as the deck's designated command and any other clears it; the deck never runs its base AI, and propagating a changed deck order to its planes at once is not ported. `findSuitableAirfield` now accepts an allied built flight deck, reserving a space at each candidate it allows as it searches, and a helipad craft landing on one uses its `ApproachHeight` and `LandingDeckHeightOffset`. A deck-height jet's taxi state is ported: to parking on a deck it appends its runway's taxi bones then its best parking assignment; leaving parking it appends the runway start unless that is its prep point (a takeoff reservation makes `calcPPInfo` use the prep point); from the hangar it follows its runway's creation points; and a taxi update appends a forward space as it opens. `calcBestParkingAssignment`'s promotion, blocking and space-swap rules are ported. A fixed-wing deck takeoff or landing now reserves its carrier's runway: takeoff only from the front row, landing from any space. Awaiting a runway reserves the space first; a takeoff that cannot get the runway moves forward only when the carrier actually promotes it. The takeoff pause asks for the transfer (a carrier's is a no-op), and takeoff/landing exit and deletion release the runway. A deletion releases it at once rather than at the next dead purge, a land airfield with `LandingDeckHeightOffset` still uses its normal reverse runway path, and a deck-height jet whose producer is a land airfield fails its `FROM_HANGAR` taxi to `AI_IDLE` because `getCreationLocations` is NULL, while `TO_PARKING` stays an explicit stop because EA appends an uninitialised `calcBestParkingAssignment` point (`reference/ea-JetAIUpdate.cpp:543-609`).

`CleanupHazardUpdate` is whole: a unit near a hazard attacks it, and a `CleanupAreaPower` at a
location (`NAMED_FIRE_SPECIAL_POWER_AT_WAYPOINT`) walks it there to clean the area, busy while it
waits, and gives up for anyone else's order. `AI_BUSY` is now a state. An `OCLSpecialPower` works at a location and at an object: it takes the first `UpgradeOCL`
whose science the controlling player has, otherwise `OCL`; a disabled object returns before
anything; a paused power skips intent, trigger and recharge but still creates its list; the target
moves to the first clear ring position only when `OCLAdjustPositionToPassable` asks; and the list
is created at the module's `CreateLocation` (nearest source or target edge, farthest extent corner
plus 300 Z, the target, 300 above the target, or the target for `USE_OWNER_OBJECT`, which still
creates a delivery's transport). A triggered power whose template has both `ViewObjectRange` and
`ViewObjectDuration` nonzero makes `SpecialPowerViewObject` at the trigger location, on the
controlling player's default team, with the power's range as its shroud clearing range and a
`DeletionUpdate` lifetime of the parsed duration (at least one frame); an empty global name or a
missing template makes nothing, and an `OCLSpecialPower` with no target creates its list and any
view object at the source position. That form's delivery reuses the owner as its transport: it
makes the payloads and put-in containers, lets the owner's `DeliverPayloadAIUpdate` drop them, and
gives the owner's and the first payload's and container's `SpecialPowerCompletionDie` the source
as creator; a list mixing that delivery with another nugget still stops by name. Loading the game data
publishes the parsed global name through `set_special_power_view_object_name`, so a replay or
scenario makes the view object (note 216). A trigger with no location at all that would make one still stops by name. Object-target
buttons reach this, as does a script's fire-at-waypoint; a player's or AI's location button also
reaches it after `SpecialPowerStore::canUseSpecialPower`. A `CashHackSpecialPower` at an object
first runs the base `SpecialPowerModule` action (a paused power skips intent, trigger and
recharge), then steals `min(selected amount, the target's controlling player's money)` from that
player into the source's and adds it to the source player's money earned; the selected amount is
the first `UpgradeMoneyAmount` whose science the source player has, otherwise `MoneyAmount`. A
disabled power does nothing, a forced use without a target never steals, and the location form
does nothing; the client's floating text and money sounds are not ported.
A `DefectorSpecialPower` at an object likewise first runs the base `SpecialPowerModule` action,
then defects the target to the source player's default team for the power template's
`DetectionTime` (300 frames by default); a paused power still defects, as the original continues
after the base call, but its intent, trigger and recharge are skipped. A contained,
under-construction or sold target refuses to defect, as does one already on that default team.
The location form does nothing; its laser and sounds are the client's and are not ported.
`doSpecialPowerAtLocation`, its at-object form and its locationless form
dispatch `ParticleUplinkCannonUpdate` through its charge and firing
lifecycle. `ReadyDelayTime`, `RaiseAntennaTime` and `BeginChargeTime` drive
`CHARGING`, `PREPARING`, `ALMOST_READY` and `READY_TO_FIRE`; script-fired
location and object commands start the automatic S-curve, and the waypoint
form follows the `GameLogicRandomValue(0, linkCount-1)` link. Re-targeting a
firing cannon sets the manual destination, with double-click fast driving
from the original click frames. The beam is born after `BeamTravelTime`,
widens over `WidthGrowTime`, decays after `TotalFiringTime`, and packs up;
scorch marks and damage pulses use the original interpolation,
`DamagePerSecond`, `TotalDamagePulses`, `DamageRadiusScalar`, reveal range
and remnant objects. Underpowered, EMP, subdued or hacked cannons end
firing early, and a sold cannon returns to idle. Because the beam is a
client drawable, the logic records whether `ParticleBeamLaserName` names a
resolvable template: without one the original enters `LASERSTATUS_BORN`,
never transitions or damages, and stays packed after firing, which is
reproduced. Client effects (drawables, particles, sounds, bones, scorch
visuals, FX lists and shroud status) are not ported. Only the particle
cannon's waypoint form is ported; other modules' waypoint forms stop by
name. Its module-level waypoint entry, the manual
`set_overridable_destination` helper and `retarget_manual_destination` (which
finds the uplink module whose `SpecialPowerTemplate` names the power and,
unless the object is disabled, calls the setter with the current click frame)
have no production caller yet, and the command-button and script waypoint
routes are not wired. Any other unported location module still stops by name.

A unit told to do a special ability at an object now does what
`SpecialAbilityUpdate` asks: it walks into range and sight, unpacks, prepares,
triggers, packs and finishes, and gives up when told anything else. A bomb
truck's disguise, Black Lotus's `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` capture
and `SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK` vehicle disable, the hacker's
`SPECIAL_HACKER_DISABLE_BUILDING`, and the infantry's
`SPECIAL_INFANTRY_CAPTURE_BUILDING` capture are ported.
Disguise, over its transition, takes on the look of its target, or whatever its
target is disguised as, and being detected takes the look off for good, as does
coming within its reveal distance of what it attacks. Black Lotus's capture
starts preparation, clears `UNPACKING` and sets `FIRING_A`; the infantry capture
instead clears `UNPACKING` and sets `RAISING_FLAG` after a mined target's booby
trap has gone off. Both captures set `USING_ABILITY` and abort on a dead target
or one gone during preparation, an allied target, a hidden target before
preparation completes, or movement during the ability. An infantry capture
restarts the power's recharge on every preparation frame; Black Lotus restarts
it when preparation starts and again at the trigger. At the trigger both
detonate a target's booby trap first, empty a garrisonable building instead of
changing its team, and otherwise defect the target to the controller's default
team with one frame of `UNDETECTED_DEFECTOR`; only Black Lotus restarts the
recharge at that point. Black Lotus's capture still sets `FIRING_A` without
making its stock `SpecialObject`, a pre-existing difference. The defected
building and its parked units carry the
private `UNDETECTED_DEFECTOR` status for one frame: its own relationship is
neutral and everyone else's is allied, and the status clears on the next frame
through the object's `ObjectDefectionHelper` timer (or at once if it fires),
not through the ability.
`SPECIAL_HACKER_DISABLE_BUILDING` and
`SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK` start preparation by making their
`SpecialObject` (the stock `BinaryDataStream`) at the user's position and
orientation, on its team, and clear `UNPACKING` and set `FIRING_A` only when
it was made; an allied target returns before either. Both abort on a dead
target, and the hacker aborts on a same-team target and on an undetected
stealthed target before preparation completes; the vehicle disable aborts on
a hidden target at any time and on a gone or allied target through
`continuePreparation`. At the trigger, after the same ally and existence
checks, `Object::setDisabledUntil(DISABLED_HACKED, frame + EffectDuration)`
sets the target's finite frame; the pause count, the container's
`friend_getRider` and a `SPAWNS_ARE_THE_WEAPONS` spawner's live slaves take
the same frame, and a second trigger replaces the frame rather than stacking
a duration. A zero `EffectDuration` stores the current frame but leaves the
mask bit clear, as the original does. `endPreparation` kills the data stream.
The particle systems are the client's; a structure whose footprint area is
below 300 toggles the particle flag, and the footprint offset still comes
from the logic random stream. `checkDisabledStatus` clears a finite hack's
`DISABLED_HACKED` frame when it comes. Every `SpecialPowerType` the
original's `SpecialAbilityUpdate` switches name is ported, including the
charge powers; only an enum value those switches never name still stops by
name. The booby trap, timed-charge and remote-charge abilities also abort
during preparation when their target is stealthed and undetected, the timed
and remote forms once they have nothing left to unpack. `SpecialAbilityUpdate`'s
owner-death cleanup is ported: the destructor form of `onExit(TRUE)` runs on the
effectively-dead update and from the destroy pass, removing special objects that
are non-persistent or whose `SpecialObjectsPersistWhenOwnerDies` is false, so
Colonel Burton's remote C4 disappears with him while timed C4, TNT and booby
traps remain; tracked ids are validated on every update, including an inactive
`AlwaysValidateSpecialObjects` ability
(`reference/ea-SpecialAbilityUpdate.cpp:100-105,206-220,603-624`).
`UniqueSpecialObjectTargets` and the sibling remote/timed cross-charge
restriction remain unenforced until `ActionManager::canDoSpecialPowerAtObject`
is ported, so a unit can stack charges on one target up to
`MaxSpecialObjects`.
The client's laser, capture flashing, EVA and audio
are not ported. A ported ability turns to face its target first when its data
asks, by the AI's facing state. A finishing ability flees as its
`FleeRangeAfterCompletion` says, or goes idle. `SPECIAL_HELIX_NAPALM_BOMB` is ported: its trigger makes its `SpecialObject` at the ability owner's position and orientation, on its team, and `endPreparation` leaves it in the world; with `MaxSpecialObjects = 1` and `SpecialObjectsPersistent = Yes`, later triggers make no second bomb. `SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES` is ported: `startPreparation` makes its `SpecialObject` when the target exists; `continuePreparation` aborts if the target is gone or allied; `update` aborts on a `KINDOF_STRUCTURE` target or an undetected stealthed target before the trigger, regardless of preparation; the trigger, when the secondary slot holds a weapon, locks `SECONDARY` temporarily and calls `aiAttackObject` with `NO_MAX_SHOTS_LIMIT`; and `endPreparation` removes the laser and then applies the original's cleanup lock on `PRIMARY`, when the primary slot holds a weapon. `initLaser` and the laser drawables are the client's. A persistent ability repeats its trigger after `PersistentPrepTime`; when `PersistenceRequiresRecharge` is set, its preparation countdown freezes until the power is ready and strictly past its ready frame, then restarts its recharge after each trigger. With `PreparationTime = 0`, it repeats only when `PersistenceRequiresRecharge` is set; otherwise the first trigger ends it, as the original's skip-preparation branch does. A location order for a plain `SpecialAbility` now runs the base action, so the stock Helix's player button reaches the ability; `OCLSpecialPower` location orders are unaffected. The stock `StartsPaused` relies on an `UnpauseSpecialPowerUpgrade`, which is ported: granting its upgrade unpauses every special-power module of the named template in module order, and only the last unpause shifts each module's ready frame by the frames it spent paused. An unknown or omitted `SpecialPowerTemplate` matches nothing; the community tree's `StartsReady` extension is not in retail 1.04 and is not ported.

A Chinook told to combat drop into a building flies over it, high enough
above its roof, and hovers there held while each rope (a pair of `RopeStart`
and `RopeEnd` bones on its model) lowers, in turn, the next rider that can
rappel. The aircraft path ignores the target building while the machine is
in `ChinookMoveToBuilding` or `ChinookCombatDrop` (`getBuildingToNotPathAround`),
and `segmentIntersectsTallBuilding` skips its cells; the command's first
path is still requested before `ChinookMoveToBuilding` is assigned, so that
path jogs around it. `circleClipsTallBuilding` takes the ignored id but
does not read it. A rappeller slides down at its rope's pace onto the roof,
the ground or a healthy bridge deck; a bridge whose damage state is rubble
is skipped when resolving the rope's and the rappeller's layer, so the drop
falls to the ground or the next healthy bridge below. On a roof it kills up
to two enemies inside, dying if it kills two, and goes in. If the building
will not take it, it is set down on the ground beside the building and, when
a place is found, follows the nearest clear path from there. A player's drop
into a building is gated by
`ActionManager::canEnterObject(..., COMBATDROP_INTO)` and is silently ignored
when that gate fails: the target must not be the Chinook itself, the source
must not be under construction, the target must be alive and not under
construction or being sold, neither the source nor the target may be ignored in
the GUI, the source must not be a mob nexus and the target must not be subdued,
and the source must not be a structure or immobile; then a target the source
would like to collide with is accepted, and otherwise the target needs a
contain module (a heal pad refuses a source at full health) and must not be a
faction structure. A target fogged or worse for a human player is refused too.
As in the original, the container's own acceptance and capacity are not
checked. AI and script drops skip this player-only gate. A player's drop into
an `FS_AIRFIELD` uses the same aircraft/airfield entry case as an ordinary
enter: a `DECK_HEIGHT_OFFSET` Chinook at or below its carrier's deck, or one
not above its terrain, is refused; the airfield must belong to the same
controlling player and already reserve the Chinook's id or be able to reserve
an available space for it through a `ParkingPlaceBehavior` or
`FlightDeckBehavior` (a helipad unit needs the reservation, and unbuilt
parking info has no available space). A drop by any other unit without Chinook state runs
`AIUpdateInterface::privateCombatDrop`'s default: it calls its own container's
removal (`removeAllContained(FALSE)`) through the transport, garrison,
redirected Overlord, tunnel, cave or heal path, empties it, and leaves its AI
state alone; the default does not inspect the target. Dead objects, a
computer player's sleeping units and a player's command to a module that
forbids player commands are ignored before dispatch, and
`RailedTransportAIUpdate` ignores a player's combat drop. The shared removal
skips an object marked destroyed even if it is not yet effectively dead, as
the team evacuation does. Units can now turn to face
an object or a place.

A passenger allowed to fire from a transport, overlord or other container now
aims and shoots from inside it: only an enclosing garrison has fire points,
used for both an object victim and a fixed position (the free point nearest
the target, released again if the weapon cannot reach it from there), so
elsewhere a contact weapon is never in range from inside. Every kind of container now answers whether its passengers
may fire, by `OpenContain`'s flag unless it has its own rule (a garrison
says true unless it is `DISABLED_SUBDUED`); the
`PassengersFireUpgrade` that sets the flag is not ported. A Helix's own
portable structure may fire although it is not infantry, while nested
containment still denies it. The designated portable structure is also the
Helix's `friend_getRider`, so a Helix's disabledness reaches it.

A script can have a player buy a science, as the player could: with the
points, the rank and the prerequisites it needs.

A garrisoned rider now fires from the building's `FIREPOINT` bones (those of
its current damage): for an object victim it takes the free point nearest the
victim as it aims, keeps it only while in range and attacking, and moves to a
nearer one as one frees up; for a fixed position the enter aim takes the free
point nearest the goal when one is free and keeps it only when the weapon
reaches that position from there. It leaves its point when it leaves the building. A rider its
container encloses launches its projectiles from where it stands. Redeploying
riders as the building's model changes and the gun barrels shown at the points
(client side) are not ported.

Scripts can turn a named unit or a team to face a named unit or a waypoint.
A jet first finds its producer location, so one placed by a script with no
reserved parking space may fly, and stores the order in
`m_mostRecentCommand` through `JetAIUpdate::aiDoCommand`: taking off or
landing keeps it as the pending command, and a parked jet that may not fly
keeps it and starts its take-off first
(`reference/ea-JetAIUpdate.cpp:2402-2486`). Taxiing is not a gate; the
original tests only `TAKEOFF_IN_PROGRESS` and `LANDING_IN_PROGRESS`
(`reference/ea-JetAIUpdate.cpp:2415-2420`). A Chinook first forgets its
airfield for healing, then takes the order when flying, replacing any
pending command, repair order or landing marker, after clearing an
evacuation or head-off-map leg; taking off, landing or combat dropping
keeps it pending, and on the ground it keeps it and takes off
(`reference/ea-ChinookAIUpdate.cpp:1257-1352`). Each update reconstitutes
the pending order through the derived `aiDoCommand` when the craft is idle
(`reference/ea-JetAIUpdate.cpp:1889-1904`,
`reference/ea-ChinookAIUpdate.cpp:1096-1103`), so a still-grounded craft
pends again before facing. A computer player's sleeping jet or Chinook
ignores the order before its pending command or machine changes, though
the jet has still found its producer location and the Chinook has still
forgotten its airfield. A jet without a current locomotor still faces,
unable to turn in place; a pending face target that has gone faces nothing,
fails `AIFaceState::onEnter` and idles
(`reference/ea-AIStates.cpp:7422-7439`, `reference/ea-StateMachine.cpp:625-660`).
Clipping a player-sourced face position to the map's edge remains unported;
script face positions are unaffected.

A special power button that needs no target forces
`Object::doSpecialPower` when a script pushes it; any other source first
passes `SpecialPowerStore::canUseSpecialPower` (the object has a module for
the power and its controlling player has the power's required science), does
nothing if that fails and otherwise runs the same module action. A plain
`SpecialPower`/`SpecialAbility` module, unless paused or disabled, tells its
ability and, unless the ability starts the attack, triggers the power; its
location, object and waypoint forms all run this base action (the waypoint
form has no location). `CashBountyPower`, `SpyVisionSpecialPower` and
`CleanupAreaPower` inherit the base object and no-target forms;
`SpyVisionSpecialPower`'s no-target form then activates its object's first
`SpyVisionUpdate` for `BaseDuration` plus `BonusDurationPerCaptured` per
contained unit, capped at `MaxDuration` only while the source has a
container (`reference/ea-SpyVisionSpecialPower.cpp:99-130`), while its
object and location forms do not activate it; `CleanupAreaPower` keeps
its location override. `FireWeaponPower` adds `reloadAllAmmo(TRUE)` and an AI
attack with `MaxShotsToFire` at the location or object, object-form turrets
following the target and position-form turrets taking the position, and
attacks its own position for the no-target form (the community tree's
null-position fix). A `BaikonurLaunchPower` calls the
base action; at a location it then makes its `DetonationObject` at the
target on the source object's team, even when the base declined while
paused; its at-object form runs the base action at the object's position
without a detonation, and its locationless form still sets
`DOOR_1_OPENING` even while paused: the rocket lifts off. A missing
detonation template or source team skips only the detonation. A power
fired at an object or with no target, and an `OCLSpecialPower` or
`BaikonurLaunchPower` fired at a location, first tells a matching
`MissileLauncherBuildingUpdate` to wait `DoorWaitOpenTime` before closing
over `DoorCloseTime` or half the time to the next ready frame, whichever
is sooner; a paused timer tells no update module and does not trigger the
power. Door model conditions, FX and sounds remain the client's. An
`OCLSpecialPower` creates its list at its `CreateLocation` (the source for
the no-target form) and its view object at that position when it would make
one; the no-target form's delivery reuses the owner as its transport, and a
list mixing it with another nugget stops by name. A trigger with no location
at all that would make a view object still stops by name. A disabled object
does nothing. Other power modules stop by name.

A unit given new orders while it moves out of someone's way keeps that
move, as in retail. It updates in place of the new state until it ends,
and its own move data stays apart from the new state's. When it ends it
takes the unit's path with it, so a new move that has no path and is no
longer waiting for one fails, as the original's does.

A script can tell a team to attack a named unit (TEAM_ATTACK_NAMED,
`AIGroup::groupAttackObject`). Members that are not held attack, nearest
the victim first. Riders of an overlord, transport, garrison, tunnel,
cave or other open container that lets them fire attack too, if they
could, in the container's rider order; a tunnel's or cave's riders are
its shared tunnel-system list. A spawner's slaves without free will are
told to attack.

A weapon that kills its firer (`SUICIDE`) does so. With a damage radius,
the firer is given a huge amount of the weapon's damage when it comes up
among those in range, whatever the other masks say. Without a radius, the
firer gets that damage, from itself, in place of the victim's.

A bike (`RiderChangeContain`) that dies does what a transport does when it
dies, except that each rider coming off is destroyed with the dead bike.
A rider leaving a living bike follows `RiderChangeContain::onRemoving`: the bike
clears the entry's weapon-set flag and object status, gives the rider its
veterancy level and returns to zero, then becomes unselectable and, if it was
not moving, immobile; with no replacement rider it is killed with
`DEATH_TOPPLED` after `ScuttleDelay`. A rider leaving while another
replaces it (`m_containing`) neither starts the scuttle nor is removed by
`removeFromContainViaIterator`.

`DAMAGE_STATUS` damage takes no health: its amount is a duration in
milliseconds, converted to frames and rounded up, for the weapon's
`DamageStatusType`. Every object's `StatusDamageHelper` clears any
different status it set, sets the new one and wakes that many frames later
(the floor of the duration) to clear it; the same status again only
restarts the timer.

Subdual damage works on a body with a `SubdualDamageCap`. It adds to the
body's subdual damage, up to the cap, instead of taking health; the rest
of the damage still runs as usual. Once that reaches the body's greatest
health, the object is disabled as `SUBDUED` until it drops back below.
The `SubdualDamageHelper` wakes on each gain. Every heal rate, it takes
back the heal amount as unresistable subdual damage, and it sleeps once
none is left. The disabledness pauses every special-power countdown and
is passed to the container's `friend_getRider` (an Overlord's or
rider-change bike's first rider, a Helix's portable structure) and, after
an `aiIdle`, to a `SPAWNS_ARE_THE_WEAPONS` object's live slaves. Clearing
it unpauses, clears the first rider when the old frame was `FOREVER`, and
clears the slaves. A subdued container's passengers are ordered to idle;
an internet center's `MONEY_HACKER` riders are told to hack again when its
subdual clears (`reference/ea-ActiveBody.cpp:1280-1300`,
`reference/ea-OpenContain.cpp:1405-1436`).

An aircraft in the air that approaches its victim to attack it heads
straight there on a path of two nodes (`computeAttackPath`). The target is
`Weapon::computeApproachTarget`: along the line from the victim to the
aircraft, measured between their bounding circles, at nine tenths of the
weapon's range from the victim. An aircraft that hovers or has wings then
takes the first cell it could claim within range, spiralling out from
that place (`adjustTargetDestination`). A straight path already ending
there stays.

An aircraft inside its weapon's minimum range of its victim backs off:
- It heads out from the victim, halfway between the weapon's ranges plus
  both bounding circles.
- In the air, it goes the way it is facing rather than turning back.
- The place is kept on the map, a cell inside its edges.

A missile subdued by subdual damage is jammed (`projectileNowJammed`). It
shows `JAMMED`, loses its victim, and heads instead for a place scattered
from the victim it tracked, or from its goal position. The scatter is a
whole random number up to `DistanceScatterWhenJammed` on each axis, since
the original passes reals where it takes integers. Other projectiles
ignore being subdued.

A weapon's historic bonus works. Each weapon template keeps its blows,
oldest first. Blows older than the global `HistoricDamageLimit` drop off.
The frames are unsigned, as in the original, so before that many frames
have passed every blow drops off at once. A weapon whose bonus weapon is
not itself counts its blows within the bonus time, and within the bonus
radius (in two dimensions) of this one. With enough, counting this one,
the bonus weapon fires at the place from the source and the list empties.
Otherwise this blow is added to the list. A bonus with no live source
cannot fire: `dealDamageInternal` requires a source and
`createAndFireTempWeapon` loads the temporary weapon from it, so the bonus
fires nothing and the list still clears while the triggering blow's own
damage lands.

A WanderAIUpdate works. Each frame, a wanderer standing still sets off
to a place a whole random 5 to 50 off on each axis, then updates as a
plain AI; it never sleeps. Its machine is the plain AIStateMachine, so
it moves as any unit does. Reaching a waypoint, it chooses uniformly
among all the waypoint's links, including the one just used
(`ALLOW_BACKTRACK`), and leaves the machine's goal at the waypoint
reached.

A held slave flung by its slow death (a Stinger soldier, say) is set
free first, as its SlavedUpdate hears of its slaver's death: it forgets
the slaver and guard point, becomes selectable and is no longer held,
so it flies with its own physics.

A HelicopterSlowDeathBehavior works. It begins as a slow death does,
then picks a frame for its blade to fly off, spirals to the left from
where it faces at its forward speed, spins about itself at its least
spin, and its locomotor lifts gravity less its fall fraction and brakes
no more than allowed. Once its update wakes, until it lands it spins
(the spin ping-ponging between least and most), is pushed along the
spiral (whose speed damps), and on the blade's frame runs the blade's
creation list at the blade bone and a veteran's pilot ejection. It
lands on its highest layer's ground (or in a tree), is held and marked
SPECIAL_DAMAGED, and after its delay runs its blow-up list, leaves its
rubble with its transform and is destroyed. The sound and smoke are the
client's.

A JetSlowDeathBehavior works. A jet not significantly above the terrain,
or held at deck height, runs only its ground-death creation list and is
destroyed; the deck-height status is cleared either way. Airborne, it
begins as a slow death does, records the death frame for its secondary
list, runs its initial list, starts its roll rate and its locomotor's
lift at less than gravity with no turn. Its update rolls (multiplying
the rate), resolves its layer and height with slop for bridges, detects
a tree or the ground and runs its hit-ground list once and starts its
pitch, runs its secondary list once after its delay, then its final
blow-up list and destroys it after the final delay. Its effects and
audio are the client's.

An assault transport follows waypoint and ordinary paths, takes moves
to a position or object, and runs the base `AIAttackMoveToState` for an
attack move. Its machine is the plain `AIStateMachine`; as
its `aiDoCommand` does, any such order from outside the AI first resets
it, forgetting its members (who keep their leave to chase) until its
next update takes its riders on again. It also enters or gets healed
through the base enter path and moves out of allies' way on the base
path. Attacking an object and idling still take the generic base paths
without the transport's reset or `retrieveMembers`, and the transport's
attack-object and designated-target assault state remain unported.

A HiveStructureBody passes damage of its propagated types, from a shooter
still alive, to the slave of its spawner, or else to the rider of its
container nearest the shooter in two dimensions, the first of equals. A
transport, overlord or garrison uses its contained list; a heal, parachute
or other open container uses the objects naming it as their container, in
entry order; a tunnel's or cave's own list is empty. With none to pass it
to, damage of its swallowed types does nothing; otherwise, and with no
shooter, it takes the damage as a structure. A moving crusher's first
overlap gives it a zero-amount `DAMAGE_CRUSH` from the crusher, which it
passes (or swallows) the same way; zero damage changes no health and is
not recorded as the last damage source, but a repulsable crushee still
becomes a repulsor when repulsors are on.

A RebuildHoleExposeDie leaves a hole. A building of an active player
other than the neutral one, not under construction, leaves its hole on
its team, where it stood and facing as it faced, re-registered as big as
the building was, with its name, on the pathfinding map, and with the
data's greatest health (its health kept, then clipped). The hole starts
waiting for a worker, and those attacking the building attack the hole
if the data says so. A RebuildHoleBehavior restarts the wait when its
worker or reconstruction is gone, unmasking itself, and a hurt hole
heals a fraction of its greatest health each frame. When it dies, its
worker and it are destroyed. An AI player adopts a hole left by its lost
building by matching the lost spawner ID, scanning newest-first and
keeping the last match; a captured building skips hole matching, and no
matching hole keeps the rebuild delay. A finished replacement reattaches
to its build-list entry by equivalent template and the hole's reconstructed
building ID. The worker is made when the wait runs out, as above.

An UndeadBody gets a second life. On its first life, health-damaging
damage (healing counts, as retail's check lets it) other than
unresistable that would kill it leaves it a hit point; once taken, it is
fully healed to its second life's greatest health, wears its SECOND_LIFE
armor, and begins one of its applicable slow deaths, rolled by their
probabilities as on a death. A BattleBusSlowDeathBehavior so begun (not
a real death) starts its first death: its start list runs, it idles,
stops, is thrown up (less its shock resistance) and spun on each of its
yaw, pitch and roll axes by a whole random step of -1, 0 or 1 times the
physics data's shock maxima, and its riders take their share of damage.
Past its ground check and on the ground it lands: its landing list runs, it is marked
SECOND_LIFE, idles, stops and is held. Thereafter, left empty, it is
killed (PENALTY, EXTRA_4) once its delay passes without riders, checked
every half second. A real death marks itself so and is the base's.

An opt-in stock-map gate, `crates/logic/tests/skirmish_headless_gate.rs`
(`IRON_DUNES_INSTALL`; optional `IRON_DUNES_HUMAN_FACTION` and
`IRON_DUNES_AI_FACTION`, both default `FactionAmerica`;
`IRON_DUNES_AI_FACTIONS`, a comma list of up to seven factions giving one
computer slot per entry after the human slot; optional `IRON_DUNES_MAP` and
`IRON_DUNES_FRAMES`, default `Tournament Desert` and 900), assembles a
skirmish through `prepare_skirmish_game_sides`, adds the replay observer,
sets
`VICTORY_NOBUILDINGS` at `startNewGame`'s point, places the map objects, runs
the initial partition update and `PlayerList::newMap`, then calls
`frame::update_objects` until the first error, reporting that error and frame
without hard-coding them. Every occupied slot is skirmish-marked
(`reference/ea-GameLogic.cpp:1425-1427`); every occupied computer slot gets an
`AISkirmishPlayer`, while the human gets none; `ForceSkirmishAI` stays false
(`reference/ea-AI.cpp:927`), so the map's civilians keep their own types
(`reference/ea-Player.cpp:768-787`). `IRON_DUNES_AI_FACTIONS` makes the slots
mutual enemies in their own free-for-all teams
(`reference/ea-GameLogic.cpp:1356-1392`); the first two slots keep fixed start
positions 0 and 1, and each later slot takes the free map-cache start spot
farthest from every taken spot, as `populateRandomStartPosition`'s
unplaced-team branch does (`reference/ea-GameLogic.cpp:944-1039`), with too
few start positions an error rather than a panic. The full gate requires every
occupied slot to place a starting building and fails rather than passing
without advancing frames. `crates/logic/tests/skirmish_gate_maps.rs` runs the setup-only path for
`Tournament Desert`, `Eastern Everglades`, `Mountain Guns`, `Rocky Rampage` and
`Hovercraft`, checks those per-map player types plus `Tournament Desert`'s one
campaign civilian, and reports `Hovercraft`'s missing `Player_1_Start` as a
skip. A four-player free-for-all with US, China and GLA AIs runs 20,000 frames
with no stop on Golden Oasis, Fallen Empire and Homeland Alliance.

An opt-in stock campaign gate, `crates/logic/tests/campaign_headless_gate.rs`
(`IRON_DUNES_INSTALL`; optional `IRON_DUNES_CAMPAIGN_MAP` default `MD_USA01`,
`IRON_DUNES_FRAMES` default 900, `IRON_DUNES_DIFFICULTY` `easy`, `normal` or
`hard` (or 0, 1 and 2) default `normal`, and `IRON_DUNES_CHALLENGE_GENERAL`
for a `GC_` map), loads a campaign or General's Challenge `.map` from the
archives and runs `game_logic::start_campaign_game`, or
`start_challenge_game` for a `GC_` map: the observer side and
team, `validate_sides`,
`TeamFactory::reset`, `PlayerList::new_game`, the script engine and
`VICTORY_NOBUILDINGS`. It then performs the terrain and art setup, places the
map objects, runs the initial partition update and `PlayerList::newMap`, and
advances `frame::update_objects` with no player input until the first stop. A
`GC_` map or a mission of a challenge campaign uses retail's challenge path:
the challenge game info has only slot 0 occupied, by the local human general
(`ChallengeMenu.cpp:186-196`), so `isSkirmishOrSkirmishReplay` stays false
and `prepare_for_mp_or_skirmish` is not called
(`reference/ea-GameLogic.cpp:1228-1242,1313-1316`); the map's authored
opponent general sides, teams and scripts stay as loaded. The gate draws the
slot's color from `MultiplayerSettings` and its start position from the map
cache as `populateRandomSideAndColor` and `populateRandomStartPosition` do,
builds the `player0` dictionary without a `playerIsSkirmish` mark, calls
`start_challenge_game`, places initial network buildings only for that
occupied slot, and after `newMap` applies `apply_challenge_relationships`. It prints one
`campaign outcome` line with the map, first stop and frame, frames run,
local-player defeat, single-alliance victory, script `VICTORY`/`DEFEAT` state
and the loaded script/action/condition inventory, plus local-defeat and
script-`DEFEAT` diagnostics, then fails on that stop rather than accepting it.
All 15 `MD_` campaign maps and all 9 `GC_` maps run 9,000 frames at normal
difficulty with no stop. `MD_CHI04`'s idle defeat and `MD_GLA04`'s idle
victory are authored map-script outcomes, not port gaps.
The difficulty
is recorded in `CampaignManager::current_difficulty` and printed because the
ported logic does not consume it yet; script execution counters are not
exposed.

A reusable headless scenario core, `crates/port-tools/src/headless.rs`,
performs the same two-slot America skirmish assembly: the startup INI CRC
files (with the upgrade center initialized before `Default\Upgrade.ini`),
the command-button/set overrides and `Data\Scripts\SkirmishScripts.scb`, a
stock map selected from the archives, `LogicalMap`/`TerrainLogic`/
`WorldHeightMap`, `prepare_skirmish_game_sides`, the replay observer,
`VICTORY_NOBUILDINGS`, terrain and art, `script_engine::new_map_for_players`
for the staged sides, map and starting-network object placement, the initial
partition update and `PlayerList::newMap`. `ScenarioOptions` names the map,
seed, warm-up frames simulated without the callback, and callback frames;
`run_scenario` calls the callback with the live object list and context
immediately before each `frame::update_objects`, returns a callback error
unchanged, and records the first partition, `ai_player::new_map` or
object-update error in `ScenarioSummary.stop`. `stock_maps` lists sorted
unique `.map` archive names and `find_stock_map` selects the first
case-insensitive substring match, defaulting to `IRON_DUNES_MAP` and then
`Tournament Desert` when no map is named. Both search the Zero Hour
directory's archives in `_stricmp` order before the base game's, with the
first archive winning, matching the engine's mount order; the tool never
writes into an installation. A missing starting waypoint leaves that slot
without a starting building instead of reproducing the gate's assertion. The
crate declares `ai_crc` and `crc_report` companion modules whose files are
absent from this tree, so `iron-dunes-tools` does not build until they land.

On the stock maps, 170 run the first three frames of their objects' and players'
updates, including `startNewGame`'s last partition update and `newMap`. The
none stop any more. Collisions shove, topple, fire a collide weapon whose
object meets its statuses, or note what they touch; on these frames no weapon
collide meets its statuses and no mine is set off. Tunnel defenders, starting on frame
1 in their tunnels' footprints, whose cells have no zone until the
zones are calculated again on frame 2, find no path and take the
closest one out. On the way, hovering and flying units
lift toward their preferred heights, workers idle as dozers, supply
trucks and Chinooks turn idle, stealthy units stealth, hurt computer
units look for heal pads, bone effects start their timers, objects
without AI that overlap are pushed apart, idle deploying units stay
packed, delivery aircraft wait, healers with no one to heal sleep, demo
traps scan, radars extend, floating objects ride the water, damaged
objects' continuous weapons and Spectre deployments wait, lookouts find
no enemy near, stealth detectors find no one, bridges stand, spawners
set their slaves' times, angry mobs bud their first members (who move
off where they stand), Stinger sites put their soldiers on their spawn
points, tunnel networks put their first defender out at their exits to
follow the path away, trains find their tracks and hitch their
carriages and start off, railed transports head for their paths' closest ends, carriers park their jets on their decks, troop crawlers and listening outposts take in their riders,
empty tunnels, transports, Helixes, assault transports and countermeasures wait,
animation-steered units take their turns' conditions, strategy centers
wait with no battle plan,
and hordes gather (3 units are in one by frame 1, most horde modules
first counting later in the first second).
No repulsor is in range of any unit as the maps start. The pathfinder
classifies the cells of 167 maps (11,859,132 clear, 3,409,041 cliff,
2,027,262 water, 709,495 obstacle, 31,494 blocked by a bridge, 18,360
impassable and 1,877 rubble), and the 219 bridges' layers (80,798 clear,
30,947 blocking the bridge, 107,534 off it), with 6,045 ground cells
leading onto them; it zones 151 maps;
the busiest uses 29,515 of the 30,000 cell infos. Of the 11,762 AI
modules, 10,302 start with a current locomotor and 966 with none; the
494 on the three water grid maps are unknown. 71 module types are due on
frame 1 across the maps, most often physics (11,177), the AI (10,886),
the weapon status helper (10,673) and garrisons (8,994).

Round 028. Units attack a bridge through its two attack points, inset half
the bridge's width from its ends: range checks, goal positions and attack
paths use the nearer point in 2D, turrets aim at the nearer point in 3D, a
contact weapon needs a collision, and a shot at a bridge uses the undersized
minimum range while damaging the bridge itself. `StructureCollapseUpdate`
runs its initial, burst and final phases with the height following gravity;
an `InternetHackContain` dies as a transport contain does. An upgradable
`GenerateMinefieldBehavior` field replaces its mines with the EMP mines on
`Upgrade_ChinaEMPMines`; other fields ignore it. A garrison rider leaving an
enclosing garrison exits at the container, one leaving a non-enclosing
garrison keeps its station's x and y and drops to the ground, and a
transport rider on a bridge exits on the container's layer. Deleting a
structure runs its on-delete cleanup: an executed `PowerPlantUpgrade`
removes its power bonus, neutron missiles delete with an empty callback.
Black Lotus steals the hard-coded 1,000 (not the effect value), never more
than the target player has, after the stock preparation; a target gone or
stealthed and undetected before the trigger gives nothing. Construction adds
the scaffold condition and suppresses damage conditions, awaiting
construction at zero; sold objects keep theirs. `StructureToppleUpdate`'s
falling update is ported; the other unported special-ability kinds still
stop by name.

Round 030 ports more of the AI, death, production and scripting without
claiming a new milestone: team generic hooks (computer players only), a
`VICTORY_NOBUILDINGS` elimination pass with the player presence queries and
`Player::killPlayer`, queue-head cancellation of a disallowed unit,
`compute_attack_path`'s victimless fixed-position search, `StructureToppleUpdate`'s
die side and `UpgradeDie`, parking-place exit accessors, the team status,
skill-point and supply-truck script actions, the science and command-button
script conditions, a deploy-style position attack's range, a garrisoned
rider's position fire point, directional radius damage, and the Helix napalm
bomb with persistent preparation. The remaining limitations are the ones
listed in `COMPATIBILITY.md`.

Round 031 ports more of the skirmish setup, AI, aircraft, containers and
minefields without claiming a new milestone: the skirmish side preparation
and standard scripts (staged, not called by `startNewGame`), skirmish
build-list adoption through `newMap`, the uncalled skirmish power-plant
choice, temporary attack moves, missile garrison clearance, the four
locomotor height behaviors, aircraft paths that ignore a combat drop's
target (the drop's first path still jogs), Chinook passenger attacks,
rappel layers over rubble bridges, heal-pad ejection on defection,
rectangular box minefields, and stealth over open-container riders. The
remaining limitations are the ones listed above.

## Findings on save-game files

Sources: `Xfer.h`, `Xfer.cpp`, `XferSave.cpp` and `XferLoad.cpp`;
`GameState.cpp`, `GameStateMap.cpp`, `GameInfo.cpp` and `Money.cpp`;
`GameState.h`, `GameLogic.h` and `NetworkDefs.h`; `Team.cpp`,
`PartitionManager.cpp` and `TunnelTracker.cpp` from both pinned trees. The
port reads and writes the Xfer primitives and the save container, and
serializes `GameState`, `GameStateMap`, `SkirmishGameInfo`, `Money`, the
team factory, the partition and a tunnel tracker; the live game-state
layer, the remaining object, player-list and campaign blocks and the
loading side effects are not ported.

1. `XferSave`/`XferLoad` use the retail Win32 widths: `Real`,
   `Int`, `UnsignedInt`, `ObjectID` and `DrawableID` four bytes,
   `Short`/`UnsignedShort` two, `Byte`/`UnsignedByte`/`Bool` one and
   `Int64` eight, all little-endian and field by field, so Rust struct
   padding never reaches the file. A block is a four-byte size
   backpatched when it ends; the size excludes its own four bytes.
   `skip` moves the cursor; a negative size is rejected rather than
   seeking backwards. ASCII and Unicode strings carry one length byte;
   loading stops at a stored NUL, and a save-side string above 255 units
   is rejected before the length byte, matching retail's check. A loaded
   `Bool` is true for any nonzero byte. `xferSnapshot` asks the snapshot
   to transfer its fields but does not queue `loadPostProcess`; that
   registry belongs to the caller.
2. A save file is a sequence of blocks followed by `SG_EOF`. Each block is
   an ASCII name, a four-byte little-endian payload size that excludes the
   size field itself, and the payload. Loading stops at `SG_EOF` and skips
   an unknown block by its size; a known block name must match exactly. A
   mission save keeps only `CHUNK_GameState` and `CHUNK_Campaign`.
3. `GameState::xfer` version 2 writes the four-byte save-file type, the
   mission map name, eight `UnsignedShort` `SYSTEMTIME` words, the Unicode
   description, the ASCII map label and campaign side, and the mission
   number. Retail fills the date and campaign/label fields from the host
   clock and live globals; the port takes those values from the caller.
4. Portable map names use Windows backslashes and are lowercased in full,
   including the `Save\`, `Maps\` and `UserData\Maps\` prefixes. The save
   directory carries its trailing backslash; the map directories do not.
   An empty directory disables that mapping and leaves the input lowercased
   unchanged.
5. `GameStateMap::xfer` version 2 stores the portable save and pristine
   names, the game mode, a nested block with the raw `.map` bytes, the
   object and drawable ID counters, and `SkirmishGameInfo` only in
   `GAME_SKIRMISH`. Extraction, ID-counter restoration, map-name
   rewriting, `startNewGame` and the loading flag are not ported.
6. `SkirmishGameInfo::xfer` version 4 stores eight fixed slots and always
   reads eight even if the serialized count differs. Version 3 consumes
   an obsolete bool after `superweaponRestriction`; versions below 3
   default the restriction to zero and the starting cash to the supplied
   default. `Money` is version 1 followed by an `UnsignedInt`. Slot
   application remains unported.
7. `TeamFactory::xfer` version 1 writes the unique team ID, then the
   prototypes in the `m_prototypes` name-key map's order rather than
   `TeamFactory::prototypes` creation order; a duplicate team name is not
   entered in that map and is not written. Each prototype (version 2)
   writes its owner's player index, its attack-priority name, the
   production-condition flag, the template's production priority and its
   teams newest first. Each team (version 1) writes its ID, member object
   IDs newest first, then its state and flags, common-attack-target and
   waypoint IDs, the 16 generic-script attempt flags and the team/player
   relation overrides. Member IDs become object indexes in
   `Team::load_post_process`, after all objects load, and set the member
   list directly; a missing ID is an error. Waypoint 0 is none only when
   the terrain has no waypoint 0;
   other IDs map through the terrain's waypoints. `m_enteredOrExited` and
   the generic-script flags live on `ObjectList`, not `Team`, and are
   transferred through it. Relation maps are written in ascending key
   order even though retail's `std::hash_map` order is unspecified; load
   accepts any order, so byte-identical relation-map output is not
   guaranteed. The production-condition script is not saved and is looked
   up again lazily. The unique team and prototype ID counters are
   restored past the highest loaded IDs, but prototype IDs themselves are
   never renumbered: the sides must be reloaded with the factory reset
   before the block is read. Missing instance teams are created on load
   and the prototype's instance list is replaced with the file's
   newest-first order.
8. `PartitionCell::xfer` and `PartitionManager::xfer` write the retail
   version-1 cell and version-2 manager blocks. The manager writes its
   cell size, which must match exactly on load, its total cell count,
   which must equal the cell array's length, every cell's 16
   `ShroudLevel`s as one contiguous 64-byte block in x-major allocation
   order, and, from version 2, the pending undo-shroud queue in
   front-to-back order. Each queued `SightingInfo` is its version-1
   record: location, how far, a two-byte `PlayerMaskType` and its data.
   Saving does not rotate the queue; loading clears and repopulates it,
   then marks the shroud stale for the client to refresh. Threats, cash,
   object intersections, cached ground heights, dirty lists and object
   partition data are not in the snapshot.
9. A tunnel tracker saves in retail 1.04's version 1
   `RETAIL_COMPATIBLE_XFER_SAVE` layout: the outer version byte,
   `xferSTLObjectIDList` (its own version and `UnsignedShort` count) over
   `tunnel_ids`, an `Int` contain count, that many contain object IDs,
   and a trailing `UnsignedInt` tunnel count. Saving writes
   `tunnel_ids.len()` as the count and translates the port's `contained`
   object indexes to their IDs; `cur_nemesis` and `nemesis_timestamp` are
   not serialized, so loading leaves the destination's values untouched.
   Loading keeps the contain IDs in `TunnelTrackerPending` because
   `CHUNK_Players` precedes `CHUNK_GameLogic`;
   `tunnel_tracker_load_post_process` then resolves them through
   `ObjectList` in file order and reports `InvalidData` for a missing
   object without partially rebuilding `contained`. The community
   version 2 layout, which drops the trailing tunnel count and adds
   `needsFullHealTimeUpdate`, is not written or accepted.
10. Not ported: `GameStateMap`'s map extraction and game restart side
    effects, skirmish slot application, mission-load `InitRandom(0)` and
    new-game message, the remaining save blocks (`CampaignManager`,
    `PlayerList`, etc.), the community path-containment guard, and the
    science, kind-of, upgrade-mask and map-name helper transfers. The
    tests are synthetic; no real `.sav` corpus is present, so whole-save
    compatibility is not proven.

## Findings on replay files

Sources: `Recorder.cpp`, `Recorder.h`, `MessageStream.h`,
`GameNetwork/NetworkDefs.h`, `GameLogicDispatch.cpp`, `GameLogic.cpp`,
`Player.cpp`, `Squad.cpp`, `AIGroup.cpp`, the production exits,
`FiringTracker.cpp`, `Weapon.cpp`, `WeaponSet.cpp` and `ActiveBody.cpp` from
both pinned trees. The port reads replay headers and command streams, starts
the recorded game from its slots, schedules and dispatches its commands, and
compares the recorded logic CRCs; replay recording and header version/CRC
validation are not ported.

1. The file is the Win32 serialization, not a host-native one: little-endian,
   `time_t` 4 bytes, C++ `Bool` 1 byte, `wchar_t` 2 bytes,
   `Int`/`Real`/`UnsignedInt`/`ObjectID`/`DrawableID` 4 bytes,
   `SYSTEMTIME` 16 bytes, `Coord3D` 12, `ICoord2D` 8 and `IRegion2D` 16.
   The community tree makes the 4-byte time explicit (`replay_time_t`)
   because newer compilers use a 64-bit `time_t`; the port uses `i32`.
2. `MAX_SLOTS` is eight, not nine: `NetworkDefs.h` has `MAX_PLAYER = 7` and
   `MAX_SLOTS = MAX_PLAYER + 1`. A header therefore stores eight one-byte
   `playerDiscons` flags. The comment "1-8 are for players, 9 is a broadcast
   con" describes connection numbers, not slot-array entries. The local player
   index is accepted from -1 through 7; `atoi` parsing means trailing
   non-digits are ignored and an empty string becomes 0.
3. Header fields in order: `GENREP`, start and end `time_t`, frame duration
   `UnsignedInt`, desync and quit-early `Bool`, eight disconnect `Bool`s,
   NUL-terminated UTF-16LE replay name, 16-byte `SYSTEMTIME`, UTF-16LE
   version string, UTF-16LE build-time string, version number, EXE CRC, INI
   CRC, NUL-terminated ASCII game-options string, NUL-terminated ASCII local
   player index, then four `Int`s: difficulty, original game mode, rank
   points and maximum FPS.
4. Commands follow as frame (`UnsignedInt`), type (`GameMessage::Type`,
   32-bit), player index (`Int`), `UnsignedByte` descriptor count, each
   descriptor `(UnsignedByte argument data type, UnsignedByte count)`, then
   the values in descriptor order. The port keeps every command, so marker
   message types 1000 (`MSG_BEGIN_NETWORK_MESSAGES`) and 27
   (`MSG_CLEAR_GAME_DATA`) are present too; `append_frame_commands` keeps
   both out of playback (finding 7).
5. The original `readUnicodeString`/`readAsciiString` can write past their
   1,024-element buffers on an unterminated string, and truncated reads can
   leave partial values. This port stops at 1,023 units/bytes before the NUL
   and returns `InvalidData`, and returns `UnexpectedEof` for a truncated
   header or argument. Unknown argument data types that would consume a value
   also return `InvalidData`. Valid retail files are unaffected.
6. `crates/formats/src/game_info.rs` ports `ParseAsciiStringToGameInfo`
   (`GameNetwork/GameInfo.cpp:1006-1490`): the eight `GameSlot`s with
   retail defaults, human, AI, open and closed states, and the `US`, `M`
   (two-hex content mask and portable map path), `MC`, `MS`, `SD`, `C`, `SR`,
   `SC` and `O` keys. The AI duplicate-start-position check keeps retail's
   bug of comparing the new slot with itself, so duplicates are accepted.
   `ReplayHeader::game_info` carries the result (`None` where retail would
   reject it), and `parse_replay_strict` rejects as retail does.
   `crates/logic/src/replay_slots.rs` ports `checkForDuplicateColors`,
   `populateRandomSideAndColor` (including the `seed % 7` wasted draws and
   `random(0, 1000) % count`) and `populateRandomStartPosition` (including
   the observer slot's inverted free-spot test) from
   `reference/ea-GameLogic.cpp:682-1082`. `start_replay_game` (finding 13)
   uses both. Header version, EXE CRC and INI CRC matching against the
   installation, and replay recording, remain unported. The tests use
   the git-ignored 1.04 corpus under `reference/checkouts/GeneralsReplays-src`
   when it is present.
6a. Replay maps resolve through `portableMapPathToRealMapPath`
   (`SaveGame/GameState.cpp:867-930`): `Maps\` stays under the game's maps,
   and `UserData\Maps\` maps to an opt-in, read-only user-data root in
   `crates/formats/src/vfs.rs`. `crates/game-data/src/map_cache.rs` scans
   loose user maps as `MapCache::loadUserMaps` does
   (`reference/ea-MapUtil.cpp:532-742`), keyed by the lowercased full path,
   with the player count taken from contiguous `Player_<n>_Start`
   waypoints. `crates/logic/src/map_ini.rs` ports `GameLogic::loadMapINI`
   (`reference/ea-GameLogic.cpp:2420-2448`): `map.ini`, then `solo.ini`,
   with `INI_LOAD_CREATE_OVERRIDES`. Override kinds the game-data loaders
   cannot create still stop with an explicit unsupported error. A `map.str`
   beside the map is parsed like `GameTextManager::initMapStringFile`
   (`reference/ea-GameText.cpp:821-859`, `:1161-1260`): labels, quoted and
   multiline strings, escapes, `END`, the wave token and retail's ignored
   parse failure. `LoadedMapIni.map_strings` carries the table;
   `GameText::set_map_strings` installs it, and `GameText::fetch` then
   consults it after the CSF table (`:1285-1290`); the corpus
   map `[RANK] Arctic Arena ZH v1` loads its `Object` overrides and map.str.
6b. `crates/logic/src/ai/group.rs` keeps `TheAI`'s group list on
   `ObjectList`: ids come from `++m_nextGroupID` starting at 1 and are never
   reused, `AIGroup::add` moves an object out of its previous group (an
   emptied group is destroyed), and `m_memberListSize` is kept separately
   from the member list, as `AIGroup.cpp:170-231` does. Script team actions,
   sequential scripts, reinforcements and the skirmish AI's per-update
   move-as-group group are created through it at retail's points and, like
   retail, never destroyed; a destroyed object leaves its group
   (`reference/ea-Object.cpp:650-651`). `crates/logic/src/ai_crc.rs` writes
   the `MARKER:AIGroup` blocks. The dispatcher's per-message transient
   groups and the per-player selection are now ported (finding 8), removing
   the dispatcher's group-id difference from retail.
7. `crates/logic/src/command_list.rs` ports `GameMessageList::appendMessage`
   (tail append), `CommandList::reset`, `containsMessageOfType`,
   `RecorderClass::cullBadCommands` and `updatePlayback`'s per-frame advance.
   The pinned `MessageStream.h` numbers are `MSG_BEGIN_NETWORK_MESSAGES` 1000,
   `MSG_DO_MOVETO` 1068, `MSG_DO_STOP` 1074, `MSG_SET_REPLAY_CAMERA` 1092,
   `MSG_LOGIC_CRC` 1095 and `MSG_END_NETWORK_MESSAGES` 1999.
   `cull_bad_commands` removes kinds strictly inside `(1000, 1999)` except
   `MSG_LOGIC_CRC`, so 1092, 1093 and 1094 are culled while 1000, 1095,
   1999, 27 and 28 survive. `append_frame_commands` appends only records
   whose frame equals the current frame, skips 1000 and 27, leaves later
   records queued, and does not replay records for frames already passed.
   `CommandList::signature` is a Rust-only deterministic `XferCrc` digest,
   with a one-byte Boolean. `dispatch::process_command_list` walks the list
   FIFO through the per-message dispatcher (finding 8);
   `frame::update_frame` appends the current frame's records at
   `TheRecorder->UPDATE()`'s point, dispatches, then resets, and a computed
   `MSG_LOGIC_CRC` is appended for the next frame, matching
   `MessageStream::propagateMessages`'s one-frame delay.
   `crates/port-tools/src/replay.rs` adapts `formats::replay::ReplayCommand`
   to `GameMessage` and schedules each by its recorded frame.
8. `crates/logic/src/dispatch/selection.rs` ports
   `GameLogic::logicMessageDispatcher`'s prologue and epilogue
   (`GameLogicDispatch.cpp:362-402,2008-2014`): for an in-game network
   message (1000-1999) other than `MSG_LOGIC_CRC` 1095 and
   `MSG_SET_REPLAY_CAMERA` 1092, one transient `AIGroup` is created from the
   issuing player's current selection (`Squad::getLiveObjects` prunes dead
   IDs and filters `Object::isSelectable`, then `AIGroup::add`'s
   AI/structure/always-selectable test), destroyed when empty or when
   `AIGroup::removeAnyObjectsNotOwnedByPlayer` empties it, and destroyed
   after the switch, so every such message consumes a group id.
   `ObjectList::selections` holds each of 16 players' current selection and
   ten hotkey squads; a fresh `ObjectList` starts empty and
   `reset_selections` exists for a reused list. `Squad` keeps ordered IDs
   without de-duplication, removes the first occurrence, and prunes dead
   IDs. 1001/1002, 1003, 1004 and 1006-1035 port
   `selectObject`/`deselectObject` and
   `Player::processCreateTeamGameMessage`/`processSelectTeamGameMessage`/
   `processAddTeamGameMessage`; arguments are read as the original's raw
   union, so a `Boolean(false)` in an `ObjectID` position reads as
   `INVALID_ID` and is skipped. 1058 (`MSG_AREA_SELECTION`) has no switch
   case and 1005 (`MSG_SELECTED_GROUP_COMMAND`) is an empty case, so both
   only run the prologue and epilogue. Selection and deselection sounds,
   drawables and the stats collector stay client-only
   (`GameLogicDispatch.cpp:1533-1603,1854-1926`;
   `reference/ea-GameLogic.cpp:2619-2710`;
   `reference/ea-Player.cpp:407-418,3661-3823`; `Squad.cpp:58-123,168-195`;
   `AIGroup.cpp:170-234,259-286`).
9. `crates/logic/src/dispatch/orders.rs` ports the unit-order cases of
   `GameLogicDispatch.cpp:500-1300`: weapon fire 1037-1039, special powers
   1040-1042 (1041's angle reaches `OCLSpecialPower`), exit 1053, evacuate
   1054 with its command source, combat drops 1056-1057, attack object
   1059, force attack object 1060 through the forced attack state, force
   attack ground 1061, get repaired 1062, repair 1064, resume construction
   1065, enter 1066, dock 1067, move 1068 and salvage 1087, attack-move
   1069, add waypoint 1071 through `AIUpdateInterface::aiFollowPathAppend`'s
   append/convert/dedupe, guard position 1072, stop 1074 with its
   combat-stealth mood delay, scatter 1075's moving center and far-to-near
   order, internet hack 1076, switch weapons 1079, override destination
   1086 (which falls through into 1059 by re-reading argument 0 as an
   `ObjectID`), and mine-clearing 1096. Temporary weapon locks are released
   where retail does, and group orders walk the prologue's transient group
   through the `AIGroup::group*` wrappers in `crates/logic/src/ai/group.rs`.
   `MSG_CREATE_FORMATION` 1094 remains an explicit `Unsupported` because
   `AI::getNextFormationID` and per-object formation id/offset state are not
   ported; `groupMoveToPosition`'s tighten branch (no `GlobalData`
   exposure) and formation branch (no formation state) are unported, 1057
   with a missing target stops rather than reproducing retail's NULL
   dereference, 1041's `objectInWay` is unread, and
   `ActionManager::canDoSpecialPower*` readiness and shroud gates remain
   unported. The forced-attack mark is carried in the attack
   state's `victim_team` high bit rather than a separate field, so
   turret-target validation and pending `AiCommand::AttackObject` replay do
   not retain it, and a forced same-owner stealthed or forced disguised
   target still takes the normal stealth filter.
   `order_all_passengers_to_exit` now carries the command source from
   `groupEvacuate` and `privateEvacuate`; the other retail callers keep
   `CMD_FROM_AI` (`reference/ea-AIUpdate.cpp:2691-2692,3351-3380,3445-3460,3894-3930`;
   `reference/ea-AIStates.cpp:286-305,980-991`; `AIGroup.cpp:1552-1755,2124-2201,2432-2468`;
   `reference/ea-OCLSpecialPower.cpp:153-216`).
10. `crates/logic/src/dispatch/economy.rs` ports the build, economy and
    beacon cases (`GameLogicDispatch.cpp:137-211,504-516,1288-1498,1606-1824,1977-1998`):
    queue unit 1047 and cancel unit 1048 (a first selected object with no
    production module clears only the dispatcher handle, leaking the
    transient group as retail's early return does), dozer construct 1049
    through the template-based `BuildAssistant::buildObjectNow`, queue
    upgrade 1045 and cancel upgrade 1046 with refund and `removeUpgrade` for
    player upgrades only, cancel construct 1051 with its refund unless
    `RECONSTRUCTING` then kill, sell 1052 in member order, overcharge
    toggle 1078, purchase science 1044, set rally point 1043, place beacon
    1089 and remove beacon 1090 (which builds its own selection group,
    destroys the player's matching beacons and leaks a non-empty group as
    retail does), and self-destruct 1093 with mutual-ally asset transfer.
    `MSG_SET_RALLY_POINT` performs the `BasicHumanLocomotor` quick-path
    rejection before storing the point on the first exit interface in
    behavior order: `DefaultProductionExitUpdate`,
    `QueueProductionExitUpdate`, `SupplyCenterProductionExitUpdate` and
    `ParkingPlaceBehavior` keep it; flight-deck and spawn-point exits ignore
    it. Default exits follow the natural point and, when one is set, the
    locomotor-adjusted rally point; queue exits start from the snapped
    natural point and, with a rally point, use the adjusted rally point in
    place of the doubling; supply exits follow the transformed natural point
    and then the rally point when one is set; produced-at-helipad units move
    directly to the rally point with the parking space as fallback; all use
    `CMD_FROM_AI` and a single `FollowPath` entry. `MSG_PLACE_BEACON` clamps to the active extent,
    applies the defeat gate and `ObjectList::max_beacons_per_player` (set
    from `MultiplayerSettings`, default 3). `MSG_DOZER_CONSTRUCT_LINE` 1050
    builds a line of structures through `buildObjectLineNow` (see note 291)
    (`reference/ea-DefaultProductionExitUpdate.cpp:65-178`;
    `reference/ea-QueueProductionExitUpdate.cpp:71-167`;
    `reference/ea-SupplyCenterProductionExitUpdate.cpp:65-154`;
    `reference/ea-ParkingPlaceBehavior.cpp:743-878`;
    `AIGroup.cpp:2791-2843,3068-3102`;
    `reference/ea-ProductionUpdate.cpp:332-381`).
11. `crates/logic/src/dispatch/misc.rs` ports `MSG_LOGIC_CRC` 1095 through
    `CRCInfo`'s FIFO (`Recorder.cpp:927-1016`): a computed message
    (`fromPlayback = true`) is queued, a recorded one pops the oldest value
    and compares it only when it is the replay's local slot (matched by the
    `player<n>` name, or with no local slot), and a mismatch is recorded for
    the driver while the game keeps running as retail does. The computed
    value is posted after dispatch for the next frame, matching
    `MessageStream::propagateMessages`'s one-frame delay. 1097 sets
    `Player::retaliation_mode_enabled` from argument 0's player and argument
    1's Boolean (`GameLogicDispatch.cpp:627-641`); 1091 (`MSG_MESSAGE`) is a
    logic no-op because only the client draws its caption (`:1755-1785`);
    `MSG_CLEAR_GAME_DATA` 27 is skipped by playback
    (`Recorder.cpp:1245-1254`) and remains an explicit `Unsupported` naming
    the unported `GameLogic::clearGameData` if it is dispatched anyway
    (`GameLogicDispatch.cpp:452-467`).
12. `crates/logic/src/frame.rs` ports the replay hook around one
    `GameLogic::update` (`reference/ea-GameLogic.cpp:3624-3693,3795`):
    `FrameHooks` carries the command list, the playback schedule, the CRC
    interval (`LogicCrc`) and the map.ini `AIData` override links.
    `update_frame` runs the script engine, the freeze check and terrain
    water, computes the light CRC at `m_frame % CRCInterval == 0` after
    `TerrainLogic::UPDATE` and before the sleepy modules, records it in
    `dispatch::misc`, then appends the current frame's recorded commands,
    dispatches them FIFO and resets the list; the computed
    `MSG_LOGIC_CRC(Integer, Boolean(true))` is appended after the reset for
    the next frame, matching retail's `propagateMessages` delay. After the
    dispatch the frame continues through the existing sleepy-module,
    pathfinder, AI-player, sell, partition, destroy, delayed-damage,
    victory, disabledness and frame-advance steps. The driver
    computes frame 0's CRC too but discards it: retail's `startNewGame` runs
    inside frame 0 after that frame's CRC point, and the first recorded
    interval is the one computed on the first interval frame (100 for these
    replays).
13. `crates/logic/src/replay_start.rs` ports
    `RecorderClass::playbackFile`/`GameLogic::startNewGame`'s recorder path:
    `InitRandom(SD)` first (`Recorder.cpp:1156`), duplicate-color cleanup,
    `seed % 7` and `random(0, 1000) % count` random side/color draws, random
    start positions including the observer slot's inverted free-spot test
    (`reference/ea-GameLogic.cpp:1214-1253`), then one dictionary per
    occupied slot (at most eight) with `playerName`, `playerIsHuman`,
    display name, faction (a negative template becomes `FactionObserver`),
    allies/enemies by team, day/night color, `multiplayerStartIndex`,
    `multiplayerIsLocal`, and `playerIsSkirmish` on every slot and
    `skirmishDifficulty` on AI slots when any slot is AI
    (`:1325-1455`; `GameInfo.cpp:1355-1364`). Skirmish side preparation
    runs, the replay observer is added, sides validate, the team factory
    resets and `PlayerList::new_game` runs (`:1460-1510`), the mode becomes
    `GAME_REPLAY` (`:1200-1206`), the script engine is created and given the
    header difficulty, `MultiplayerScripts.scb`'s scripts (26 in the stock
    file) are inserted at side 0's head when more than one team is present
    (no delay re-roll; `:1503-1560`), `VICTORY_NOBUILDINGS` is set
    (`:1629-1630`), and the helper switches the local player to
    `ReplayObserver` (`:2247-2254`). The driver then restores the recorded
    local slot for the map, network-start, partition and
    `PlayerList::newMap` steps and switches back to the observer before the
    frame loop.
    `Player::initFromDict` consumes `skirmishDifficulty` for the AI
    (`reference/ea-Player.cpp:908-917,1551-1558`). The driver supplies
    `superweapon_restriction` and `max_beacons_per_player` from the game info
    and `MultiplayerSettings`, map.ini `AIData` override links are retained
    by `GameData` and passed to the CRC (`reference/ea-AI.cpp:383-410,1001-1027`),
    and recorder multiplayer forces trees and fluff-to-prop
    (`reference/ea-GameLogic.cpp:1770-1778`). Stops: header version/EXE/INI
    CRC matching remain unported, and `GameSlot` carries no preorder flag, so
    the replay dictionaries never set `playerIsPreorder`.
14. `crates/port-tools/src/replay.rs` and `main.rs` implement
    `iron-dunes-tools replay <file.rep>`: it reads `IRON_DUNES_INSTALL`, an
    optional `IRON_DUNES_REPLAY_CORPUS` user-map root and
    `IRON_DUNES_REPLAY_FRAMES`, loads `Maps\MapCache.ini` and loose user
    maps, `map.ini`, the REFPACK map, the logical map, terrain and height
    map, starts the game with `start_replay_game`, places map objects and
    network starts, runs the initial partition update and
    `PlayerList::newMap`, then advances `frame::update_frame`.
    `formats::replay::ReplayCommand`s become `GameMessage`s scheduled by
    their recorded frame. The strict milestone comparison takes the k-th
    distinct recorded `MSG_LOGIC_CRC` group and compares it with the CRC
    computed on frame `100*k`, never the record's delivery frame; a mismatch
    prints the per-section digests and stops. The current Kana 2v2 result
    (`11-25-57_2v2_Kana_HardAI_Erbolat_Hulk.rep`, 1,125 commands) is 101
    frames (0 through 100) with no stop and a first CRC mismatch; the last
    measured run gives computed frame 100 `715BE48C` against the recorded
    delivery frame 111 player 4 `52616B65`. Diagnostic frame 0 is
    `B421E3DF`; the frame-100 sections are Objects `D1EAA360`,
    GameLogicRandomSeed `7761892E`, PartitionManager `8EC5739F`, PlayerList
    `B0CA6C18` and AI `8FE28841`. The divergence is
    expected in the object, seed, partition or post-start simulation state
    rather than the audited start path; a reference trace that localises the
    first differing section is still needed. Replay recording and header
    version/CRC validation remain unported.
15. Retail reference traces: `tools/retail_crc_trace.sh` replays a `.rep`
    with the community `vc6-releaselog` build linked against the static VC6
    runtime (Wine's `msvcrt.dll` changes floating-point results, so the DLL
    build mismatches retail) and writes `-SaveDebugCRCPerFrame` frames;
    `replay --crc-dump <dir>` writes the port's frames in the same format and
    `tools/crc_trace_diff.py` compares them. All 10 corpus traces reproduce
    their recorded CRCs. Start-of-game parity fixes from these traces:
    `Data\INI\ChallengeMode.ini` is loaded at startup
    (`ChallengeGenerals::init`, `reference/ea-ChallengeGenerals.cpp:60-65`),
    so locked generals (the boss general) leave the random-faction pool and
    `populateRandomSideAndColor` draws the retail templates and colors;
    `GameSlot::setState` keeps the stock GUI labels (`Open`, `Easy Army`,
    `Medium Army`, `Hard Army`, `Closed`) as the slot name, which feeds
    `playerDisplayName`; recorder-multiplayer `startNewGame` selects each
    active player's first `KINDOF_COMMANDCENTER` through `selectObject`,
    consuming one temporary `AIGroup` id per player
    (`reference/ea-GameLogic.cpp:2289-2305,2373-2381,2619-2666`); and
    `Object` construction ends with `updateWeaponSet`, so units carry their
    weapons at the first CRC. With these, the Kana frame-100 object list
    (327 objects, templates, owners and weapons) matches retail; the
    remaining differences are `getTransformMatrix()` bits on 195 objects
    (static map objects included), one construction health, the random
    seed, and the partition, player-list and AI sections downstream of them.
16. Per-draw RNG parity: the oracle built with `DEBUG_RANDOM_LOGIC` logs
    every logic draw with its caller, `replay --rng-log` writes the port's
    draws in the same format and `tools/rng_trace_diff.py` aligns them.
    Fixes from it: `AIStateMachine`'s constructor makes three
    `AIAttackMoveStateMachine` sub-machines (`AI_ATTACK_MOVE_TO` and both
    `AI_ATTACKFOLLOW_WAYPOINT_PATH_*`), each entering `AI_IDLE` and drawing
    its own idle offset before the main machine's
    (`reference/ea-AIStates.cpp:690-696,1328,3518-3519,4373-4374`);
    `MSG_SET_RALLY_POINT` builds a temporary `LocomotorSet` with a
    `BasicHumanLocomotor` (three constructor draws) before its path check;
    and `Object::setWeaponSetFlag`/`clearWeaponSetFlag` reload the weapon
    set immediately, so a dozer building or repairing frees its
    mine-clearing weapon (`reference/ea-Object.cpp:3054-3073`,
    `reference/ea-DozerAIUpdate.cpp:779,786`). All 10 corpus replays now
    match retail draw for draw and in `RandomSeed` through frame 100;
    `!Golden Replay #1` matches every object field there, leaving the
    partition (shroud) section, and the other replays also differ in
    moving-unit transforms.
17. Replay start applies `startNewGame`'s initial shroud: a permanent
    reveal for `ReplayObserver` (`reference/ea-GameLogic.cpp:1727-1728`),
    then for each occupied slot a permanent reveal for observer templates
    or, with `MultiplayerSettings` `UseShroud = No`, `revealMapForPlayer`
    (`:1731-1756`). `--crc-dump` writes retail-oracle per-row partition
    digests (`PartitionManager cells <first>-<last>: %8.8X`). With this,
    `!Golden Replay #1` reproduces its recorded frame-100 CRC `D95AD196`,
    the first corpus `MSG_LOGIC_CRC` matched.
18. `PhysicsBehavior` (and `RailroadBehavior`) constructors call
    `setWakeFrame(UPDATE_SLEEP_NONE)` (`reference/ea-PhysicsUpdate.cpp:72,234-236`),
    so a new object's physics first runs on the next frame rather than at
    its creation frame's priority, which otherwise reorders the sleepy
    update heap under a factory's production update. Movement uses the
    x87 `Sin`/`Cos` (double precision rounded once to `Real`) in
    `Thing::getUnitDirectionVector2D`, the physics rotations and
    `Locomotor::locoUpdate_moveTowardsAngle`, whose
    `desiredPos += Cos(goalAngle) * 1000.0f` is one extended-precision
    multiply-add rounded once (`reference/ea-Locomotor.cpp:871-921`).
    `!Golden Replay #1` then matches its recorded CRCs at frames 100 to 400;
    frame 500 differs in the transforms of wheeled dozers. These trig
    helpers use the platform `f64` sine and cosine; a platform-independent
    implementation is still needed for cross-platform determinism.
19. `HeightMap` triangle interpolation is evaluated as the compiled
    retail build does, `(correctionA + correctionB) + base`
    (`reference/ea-BaseHeightMap.cpp:935,941`), and map objects at angle
    `-0.0` keep `setOrientation`'s `+0.0` off-diagonal terms. These fix the
    remaining one-ULP static map-object transforms on the corpus except the
    terrain-slope-aligned `GLATrap`s and one bridge. `replay` with
    `IRON_DUNES_REPLAY_CRC_EVERY_FRAME=1` computes the logic CRC on every
    frame; patching a replay copy's `C=` interval to 1 makes the oracle build
    log per-frame object CRCs to compare against it.
20. `Locomotor::rotateObjAroundLocoPivot`'s pivot branch computes
    `stdAngleDiff(atan2(dy, dx), angle)` inline under the game's 24-bit x87
    precision control (`reference/ea-GameLogic.cpp:203-218`), so the
    unrounded `atan2` result is subtracted and rounded once
    (`reference/ea-Locomotor.cpp:2137-2223`, `reference/ea-GameCommon.h:489-493`).
    With it the wheeled dozers' pivot turns match the oracle's raw-bit log;
    Kana matches its recorded CRCs at frames 100 and 200, and
    `!Golden Replay #1` from 100 to 600.
21. The non-pivot turn uses the same once-rounded `atan2` difference, and
    `locoUpdate_moveTowardsAngle`'s synthetic point takes the extended
    `Cos`/`Sin` results with two `Real` roundings (multiply, then add),
    matching the oracle's raw-bit `towardsAngle` and `rotate` lines
    (`reference/ea-Trig.cpp:1640-1656`). `!Golden Replay #1` matches its
    recorded CRCs from frame 100 through 1100; frame 1200 differs where a
    `SupW_AmericaVehicleChinook` heads for a different path point. One
    oracle `amount` at an exact `f32` midpoint (Golden frame 480) differs in
    its last bit because x87 `fpatan`'s extended residual is not reproduced;
    it does not reach any CRC.
22. `DockUpdate::computeApproachPosition` passes the dock as
    `FindPositionOptions::ignoreObject` when the docker uses an airborne
    locomotor (`reference/ea-DockUpdate.cpp:476-478`), so a flyer's clean
    spot may lie over the dock itself. With it the Golden Chinook's approach
    to its boneless supply dock matches, and `!Golden Replay #1` matches its
    recorded CRCs through frame 1300; frame 1400 differs because the port's
    upgrade name keys start at 1756 while retail asserts 2265
    (`verifyNameKeyID(2265)` before `TheUpgradeCenter`).
23. Terrain-slope-aligned map objects (`STICK_TO_TERRAIN_SLOPE`, such as
    `GLATrap`) take `setOrientation` and then `setPosition`, as
    `startNewGame` does (`reference/ea-GameLogic.cpp:1860-1870`); the ground
    normal is the smoothed cross product folded to
    `(-run*dx, -run*dy, run*run)` and scaled by `WWMath::Inv_Sqrt`
    (`reference/ea-BaseHeightMap.cpp:996-1002`, `reference/ea-wwmath.h:605-650`),
    which keeps the oracle's flat normal `(-0.0, -0.0, 0x3F7FFFFF)`. The
    CRT single-precision `acosf` behind a bridge's `toAngle` is
    `atan2(sqrt((1 + c) * (1 - c)), c)`, from the oracle binary's x87
    sequence. All three bridges in the corpus and the `366648` traps match
    the oracle's raw transform bits; `00-31-22` matches its recorded CRCs
    through frame 700 and `366648` through 900.
24. Name keys are allocated in first-use order
    (`reference/ea-NameKeyGenerator.cpp:126-146`), so the engine's code
    registrations before the INI stores shift every later id: the
    file-existence cache names, `TheFunctionLexicon`'s window, input,
    init, update, shutdown and draw handlers, and the decorated module
    factory names, created before `TheRankInfoStore`
    (`reference/ea-GameEngine.cpp:446-448`); then the stock mapped images,
    which `TheGameClient` loads after `TheUpgradeCenter`
    (`reference/ea-Image.cpp:231-259`). The port's key ids now match the
    oracle's `createNameKey` log through 3674, including retail's asserted
    `DefaultUpgrade` 2265, so recorded `MSG_QUEUE_UPGRADE` keys resolve.
    The oracle's lowercase lookup stores lowercased names where retail
    1.04 stores them as written; only the ids reach the game. From 3675 the
    order still differs: window-layout control names and the script
    condition and action names come earlier in retail.
    `!Golden Replay #1` matches its recorded CRCs through frame 1500.
25. `AIAttackMoveToState` and the attack-follow states reset their
    attack sub-machine on entry and exit, and each reset enters that
    sub-machine's `AIIdleState`, which resets the mood check and draws its
    sleep offset (`reference/ea-AIStates.cpp:1314-1336`, `:3575-3594`,
    `:4421-4432`, `:4499-4503`). Where retail's sub-machine exit runs before
    a main-machine idle entry the port has already drawn, the port exchanges
    the two stored offsets: both draw `GameLogicRandomValue(0,
    IDLE_COUNTDOWN_DELAY)`, so the values and the stream match retail, but
    the order of the two draws in a random-number log differs. Kana's
    random draws now match retail through frame 451 (from 347). Clearing an
    attack-follow move still enters the main idle state where retail's
    `StateMachine::clear` does not, and the attack-move command button path
    does not yet make the sub-machine draw.
26. Script conditions count objects through
    `Player::countObjectsByThingTemplate`, whose `ignoreUnderConstruction`
    defaults to `TRUE` (`Player.h:473`, `Team.cpp:1617-1641`), so
    `PLAYER_HAS_OBJECT_COMPARISON` and `BUILT_BY_PLAYER` never count an
    unfinished structure, and `PLAYER_LOST_OBJECT_TYPE` also passes
    `ignoreDead` (`ScriptConditions.cpp:904-928`, `:1778-1852`, `:2710`).
    Counting a structure the skirmish AI had only just placed fired its
    follow-up scripts early. With it Kana matches its recorded CRCs through
    frame 400, `00-03-45` and `18-13-02` through 300, `05-01-50`,
    `12-11-35` and `15-07-24` through 400, and `00-41-30` through 500.
27. `TeamPrototype::evaluateProductionCondition` accepts the script only
    for the controlling player's difficulty (`reference/ea-Team.cpp:1128-1178`).
    `SKIRMISH_TECH_BUILDING_WITHIN_DISTANCE` filters with
    `PartitionFilterPlayerAffiliation(player, ALLOW_ALLIES, false)`, which
    rejects allied and own objects and accepts neutral and enemy ones
    (`ScriptConditions.cpp:2257-2290`, `PartitionManager.cpp:5090-5119`); the
    port required an allied tech building. With both, the skirmish AI's
    team choices match the oracle's `isAGoodIdeaToBuildTeam` log through
    frame 1100 of `00-31-22`, which matches its recorded CRCs through 1000.
28. Retail's `AIStateMachine::clear` keeps the temporary state
    (`reference/ea-AIStates.cpp:1025-1035`; the community tree drops it only
    without `RETAIL_COMPATIBLE_CRC`), so a temporary `AI_MOVE_TO` whose own
    update continues converts to `AI_ATTACK_MOVE_TO` again every frame.
    `privateAttackMoveToPosition` clears the machine first
    (`reference/ea-AIUpdate.cpp:3582-3600`), so each conversion runs the
    attack sub-machine idle `onEnter` on exit and again on entry: retail's
    two `AIIdleState::onEnter` draws per frame. With it Kana, `00-03-45` and
    `18-13-02` match their recorded CRCs through frame 500 and `15-07-24`
    through 600.
29. `INI::scanPercentToReal` is written `value / 100.0f`, but the retail
    binary multiplies by the `Real` constant `0.01f`: the oracle logs
    `HealthBonus_Veteran = 120%` as `0x3F999999` (`120 * 0.01f`), where a true
    division gives `0x3F99999A`. The port's scanner multiplies, and the INI
    fixture generator compiles that one expression as the multiply.
30. `BuildAssistant::sellObject` deselects the sold object for every player
    (`reference/ea-BuildAssistant.cpp:1548-1550`). `deselectObject` with
    `PLAYERMASK_ALL` builds a temporary selection group for each player slot
    (`reference/ea-GameLogic.cpp:2670-2726`), and `AIGroup::add` calls
    `Object::enterGroup`, which leaves the previous group, so the player's
    selected objects end up in no group once the temporary group is
    destroyed (`reference/ea-AIGroup.cpp:91-115,170-231`,
    `reference/ea-Object.cpp:6306-6335`). The oracle's group log confirms the
    sequence.
31. `Pathfinder::getMoveAwayFromPath` allocates the start cell's info with
    the half-cell-shifted start index, but `PathfindCell::allocateInfo` keeps
    an existing info and its coordinates (`reference/ea-AIPathfind.cpp:1283-1290`,
    `:10215-10256`), so the shifted index applies only to a newly allocated
    info. With both, the corpus replays match their recorded CRCs through:
    Kana 1000, `00-03-45` and `05-01-50` 900, `00-31-22` 1100, `00-41-30`,
    `15-07-24` and `18-13-02` 800, `12-11-35` 700, `366648` 1300 and
    `!Golden Replay #1` 1500.
32. Retail's state machine keeps one instance of each state in its state
    map, so `setTemporaryState(AI_MOVE_TO)` and a later normal move share the
    same `AIMoveToState`, and re-entering `AI_ATTACK_MOVE_TO` keeps its
    `m_pathGoalPosition`, `m_blockedRepathTimestamp` and `m_pathTimestamp`
    (`AIAttackMoveToState::onEnter` and `AIMoveToState::onEnter` do not reset
    them; `reference/ea-AIStates.cpp:927-965,2023-2045,3575-3587`). The port
    stores states by value and carries those fields across the re-entry.
    Kana now matches its recorded CRCs through frame 1500 and `12-11-35`
    through 900.
33. `Player::onStructureConstructionComplete` first calls
    `ScriptEngine::notifyOfObjectCreationOrDestruction`
    (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/RTS/Player.cpp:1668-1672`),
    so object-count conditions cached while the structure was under
    construction are evaluated again once it completes. With it the GLA
    tech-building scripts fire on time and `00-41-30` matches its recorded
    CRCs through frame 1000.
34. Retail's VC6 build computes trig with the x87 `FPATAN`, `FSIN`,
    `FCOS` and `FSQRT` instructions, and the 24-bit precision control
    rounds only `FADD`, `FSUB`, `FMUL`, `FDIV` and `FSQRT`; the
    transcendental instructions keep their 64-bit significand until the
    result is stored as a float. The port's logic no longer calls the host
    libm: `engine-core` `fast_math` provides deterministic `x87_atan2`,
    `x87_sin`, `x87_cos`, `x87_sin_cos`, `x87_acos` and `x87_hypot`, evaluated
    in double-double arithmetic and rounded to the x87 64-bit significand,
    so the results no
    longer depend on the host (a bridge angle in `w61_transform_crc` used
    to differ by one ULP on Linux CI). `00-31-22` now matches its recorded
    CRCs through frame 1300.
35. `AISkirmishPlayer::buildAIBaseDefenseStructure` places a defense with
    `buildPos.x += offset.x*c - offset.y*s` (and the same for y,
    `reference/ea-AISkirmishPlayer.cpp:690-692`): the rotated offset is
    rounded before it is added to the base center. The port now keeps that
    grouping; `15-07-24` matches its recorded CRCs through frame 1200 and
    `00-03-45` through 1100. `Path::computePointOnPath` also keeps its
    `maxPathErrorInv`, look-ahead, midpoint and distance intermediates in
    single precision as the retail `Real` locals do.
36. `BunkerBusterBehavior::update` stores the AI's current victim in
    `m_victimID` and `onDie` uses that stored id
    (`reference/ea-BunkerBusterBehavior.cpp:135-148,198`), because
    `AIIdleState::doInitIdleState` clears the current victim
    unconditionally on an idle object's first idle update
    (`reference/ea-AIStates.cpp:1335-1342,1386`). The port now clears it
    there too. A victim set on an idle object before that first update is
    therefore cleared, so the bunker buster and Chinook tests set theirs
    after it.
37. `StateMachine::clear` calls the current state's `onExit` and leaves the
    machine without a state; it does not enter the idle state
    (`reference/community-StateMachine.cpp:344-363`). `AIDockState::onExit`
    only cancels the dock and clears the pathing flags
    (`reference/ea-AIStates.cpp:6133-6152`), so clearing a docking unit for
    a new command draws no idle sleep offset. With it `00-03-45` matches its
    recorded CRCs through frame 1700 and `00-41-30` through 1400.
38. The retail build defines `INFANTRY_MOVES_THROUGH_INFANTRY`
    (`reference/ea-AIPathfind.h:51`), so `AIUpdateInterface::blockedBy`
    never reports one infantry unit as blocked by another
    (`reference/ea-AIUpdate.cpp:1332-1340`); the crossing dot test in the
    `#else` branch is not compiled. `blockedBy` also returns false when the
    other unit's AI is in its dead state. A collision-state oracle shows
    retail returning unblocked for every logged infantry pair. With this,
    `05-01-50` matches its recorded CRCs through frame 3100, `18-13-02`
    through 2500, `12-11-35` through 2300, `00-03-45` through 2000,
    `00-31-22` through 1900 and `15-07-24` through 1700.
39. `Locomotor::moveTowardsPositionLegs` computes
    `fabs(relAngle) / QUARTERPI`; the retail binary evaluates this
    constant divide as a multiply by its reciprocal (`00-31-22` object
    889, frame 1301: `rel` `BEFF6C7A` gives `coeff` `3F229B98`, where a
    divide gives `3F229B99`).
40. `ProductionPrerequisite::isSatisfied` counts its prerequisite objects
    with `Player::countObjectsByThingTemplate`, whose
    `ignoreUnderConstruction` argument defaults to true
    (`reference/community-ProductionPrerequisite.cpp:103-113,150-187`,
    `reference/community-Player.h:477`), so a structure still under
    construction does not satisfy a prerequisite. `canBuildMoreOfType`
    still counts scaffolds.
41. `TerrainLogic::flattenTerrain` writes the lowered heights into the
    height map with `setRawMapHeight`
    (`reference/ea-TerrainLogic.cpp:2644,2737`), so a structure's
    ground normal, read from the same map, sees the flattened site. The
    port applied the flattening only to height queries; a bunker placed on
    a slope kept the unflattened normal. `00-41-30` now matches its
    recorded CRCs through frame 1800.
42. `AIUpdateInterface::privateIdle` clears the machine and sets `AI_IDLE`
    even when the unit is already idle
    (`reference/ea-AIUpdate.cpp:3091-3116`). The state change from none to
    idle makes `AIStateMachine::setState` call
    `friend_notifyStateMachineChanged`, which wakes the sleeping AI update
    (`reference/ea-AIStates.cpp:1050-1060`,
    `reference/ea-AIUpdate.cpp:999-1002`), so an idle command on an idle
    unit draws its idle offset, resets its mood check and lets it update on
    the next frame. Kana now matches its recorded CRCs through frame 2000.
43. The VC6 build inlines `Matrix3D` rotations, and where it keeps the
    `FSIN`/`FCOS` results depends on the call site. In
    `ToppleUpdate::update` the disassembly of the oracle build shows the
    `fcos` result stored to a 32-bit float while the `fsin` result stays on
    the x87 stack for the products; in `PhysicsBehavior::update`'s
    `Rotate_X/Y/Z` both stay extended, and every product and sum is
    rounded to `Real` by the 24-bit precision control. The port evaluates
    each site that way (oracle matrices for a toppling tree in `00-31-22`
    and debris in Golden match bit for bit). Golden now matches its
    recorded CRCs through frame 1600.
44. `Object` death, slow death, structure topple, rebuild holes, script
    removals and selection messages call
    `TheGameLogic->deselectObject(obj, PLAYERMASK_ALL, ...)`, which builds a
    temporary AI group per player from that player's current selection
    before removing the object. The groups consume group IDs, so the port
    makes the same calls at the same sites; Kana's recorded group IDs match
    through frame 2400 and `00-31-22`'s at frame 2000.
45. A hunt command button that fires a special power checks the power's
    `getPercentReady` and rejects the command while it is below 1.0, before
    any state change. Kana matches its recorded CRCs through frame 2600.
46. `GenerateMinefieldBehavior::placeMineAt` calls `mine->setPosition` and
    then `mine->setOrientation`, and both go through `Thing`'s setters, which
    align a `STICK_TO_TERRAIN_SLOPE` object with
    `TerrainLogic::alignOnTerrain` (`ea-GenerateMinefieldBehavior.cpp`
    195-225, `ea-Thing.cpp` 169 and 198). Mines on sloped ground are
    therefore tilted. The oracle build's transforms for the mines in
    `00-41-30` (objects 470-474, frame 1843) match the port bit for bit.
47. `AIUpdateInterface::computeAttackPath` returns TRUE only when it
    produced a path; otherwise `doPathfind` falls back to `computePath` for
    the victim's adjusted position (`ea-AIUpdate.cpp` 446-455 and
    2010-2020). Units whose attack-path search fails therefore still move,
    which keeps their physics awake and the sleepy-update heap in retail's
    order (tunnel defenders in `00-03-45`, frame 2057; 366648 now matches
    through frame 2000).
48. The ground normal's vertical interpolation is evaluated in `Real` as
    `left * (1 - fy) + fy * right`, left to right; a mixed double form
    differs in the last bit for some samples, which tilted the mines in
    entry 46. `00-41-30` matches its recorded CRCs through frame 2200.
49. `PhysicsBehavior::handleBounce` reads the object's stored transform,
    which is still the previous frame's while the update spins its local
    matrix, and rights it with `setAngles(yaw, 0, roll)`, built as
    `In_Place_Pre_Rotate_X(-roll)`, `_Y(0)`, `_Z(yaw)`
    (`community-PhysicsUpdate.cpp` 500-550, `ea-PhysicsUpdate.cpp`
    1082-1093). The update writes its local matrix back unless the bounce
    produced a force, so the righting is discarded on zero-force bounces.
    `m_originalAllowBounce` is never assigned and the pool zeroes it, so the
    first zero-force ground contact clears `ALLOW_BOUNCE`. Golden's debris
    matches the oracle bit for bit from frame 1594 to 1686, and Golden
    matches its recorded CRCs through frame 1900.
50. `SlowDeathBehavior::getProbabilityModifier` divides the overkill damage
    by the maximum health. The EA source divides plainly
    (`ea-SlowDeathBehavior.cpp` 186), which gives NaN for a zero-health
    object such as debris, and the conversion to `Int` would then pull the
    modifier down to 1. The community source uses `WWMath::Div_Safe`
    (`community-SlowDeathBehavior.cpp` 176-186, `community-wwmath.h`
    1059-1066), which floors the divisor at `WWMATH_EPSILON`, so the overkill
    is zero and the module keeps its default `ProbabilityModifier` of 10.
    The recorded games follow the safe division: Golden's frame-1624 death
    roll and Kana's at frame 2685 are `1..10`.
51. `AIUpdateInterface::privateIdle` clears the machine and then sets
    `AI_IDLE` (`ea-AIUpdate.cpp` 3091-3098), so an idle command also ends
    `AI_BUSY`. A unit left busy woke every frame and changed the order of
    equal-priority entries in the sleepy-update heap. With the fix the
    port's heap matches the oracle's entry for entry at frames 3165 and 3166
    of `05-01-50`.
52. `TeamFactory::createInactiveTeam` runs a team's production action
    before the team is active and with no calling team
    (`ea-Team.cpp` 335-365, `ea-ScriptEngine.cpp` 7075-7087). A singleton
    that is still inactive cannot be found by name then
    (`ScriptEngine::getTeamNamed`, 5975-5982), so that first run creates no
    `AIGroup`; `AIPlayer::buildSpecificAITeam` runs the action again with
    the team (`ea-AIPlayer.cpp` 2513-2525). `12-11-35` matches its recorded
    CRCs through frame 2700.
53. `REAL_TO_INT_CEIL(x)` is `fast_float2long_round(fast_float_ceil(x))`,
    and `fast_float_ceil` adds the largest float below one (`0x3F7FFFFF`) to
    a non-negative value and truncates (`ea-BaseType.h` 222-243). An exact
    whole value above about eight therefore rounds up to the next integer:
    a 20-point kill with modifier 1.0 awards 21 skill points, as the oracle
    build's `addSkillPoints` log shows in `05-01-50` at frame 3185. The port
    uses one shared helper wherever retail uses the macro (skill points,
    script timers and counters, delivery re-entry, delayed weapon damage,
    bounties, minefields); sites where retail calls `ceilf` or `ceil` keep
    the standard ceiling. `05-01-50` matches its recorded CRCs through
    frame 3200.
54. `PowerPlantUpgrade::upgradeImplementation` calls `extendRods(TRUE)` on
    each `PowerPlantUpdate`, which wakes the update after `RodsExtendTime`;
    the update then marks the rods extended and sleeps forever
    (`ea-PowerPlantUpdate.cpp` 80-123). Without the wake the plant's update
    sat in the sleepy heap at "forever" and changed the order of
    equal-priority entries; the port's heap now matches the oracle's at
    every dumped frame of `18-13-02` through 2534.
55. `SupplyWarehouseDockUpdate::action` twitches a docker that is too far
    away by `GameLogicRandomValue(-range, range)` on each axis, where
    `range` is the `Real` `0.4 * PATHFIND_CELL_SIZE_F`. That is the integer
    overload, so each offset is a whole number in `-4..=4`, not a real draw
    (`ea-SupplyWarehouseDockUpdate.cpp` 107-108; the oracle logs
    `GetGameLogicRandomValue = -2 (-4 - 4)` at Golden frame 2620). Golden
    matches its recorded CRCs through frame 3700.
56. `StealthUpgrade::upgradeImplementation` sets `OBJECT_STATUS_CAN_STEALTH`
    on the object and, for a `SPAWNS_ARE_THE_WEAPONS` spawner, on its
    slaves. `SupplyCenterProductionExitUpdate::exitObjectViaDoor` gives a
    new object the building's `GrantTemporaryStealth` frames when the
    building is stealthed (`ea-SupplyCenterProductionExitUpdate.cpp`
    138-150), and `StealthUpdate::update` returns `calcSleepTime()`, so a
    grant cancelled during the update leaves the module asleep forever
    (`ea-StealthUpdate.cpp` 584-587, 731-737). In `15-07-24` a camouflaged
    supply stash's new worker wakes at frame 1487 as in retail, and the
    sleepy-update heap matches the oracle's at frames 1480-1490.
57. A retail state machine builds each state object once, so a state's
    members persist between entries. `AIFollowPathState` keeps
    `AIInternalMoveToState::m_adjustDestinations`, and entering a follow
    path does not reset it: a follow path entered after a multi-point one
    inherits the `false` that the earlier one left and does not snap its
    first waypoint to a cell (`ea-AIStates.cpp` 3253-3311 and 3332-3400).
    The oracle's `computePointOnPath` for the tunnel defenders in
    `00-03-45` matches the port at frames 1999-2002.
58. `AIUpdateInterface::privateBusy` changes state through
    `setState(AI_BUSY)` (`ea-AIUpdate.cpp` 4026-4031). `internalSetState`
    clears the machine's `m_sleepTill` (`ea-StateMachine.cpp` 568), and
    `AIStateMachine::setState` wakes the AI update (`ea-AIStates.cpp`
    1050-1059, `ea-AIUpdate.cpp` 980-1002). A unit that is ordered busy
    while idling therefore runs on the next frame instead of sleeping to its
    mood check; in Golden this keeps object 311's update in the heap
    position the oracle shows at frame 3672.
59. `DozerAIUpdate::aiDoCommand`'s `AICMD_REPAIR` calls
    `aiIdle(CMD_FROM_AI)` when the dozer has no current task, and only then
    `privateRepair` (`ea-DozerAIUpdate.cpp` 2378-2387). The idle state's
    `onEnter` draws its 0-60 sleep offset (`ea-AIStates.cpp` 1328-1335)
    before `newTask` draws the start angle of `findPositionAround`
    (`ea-DozerAIUpdate.cpp` 1990-1999). Units without a dozer AI skip the
    idle, as the generic `privateRepair` is empty. `05-01-50` matches its
    recorded CRCs through frame 3300.
60. `AIAttackState::onEnter` first asks its attack parameters' `shouldExit`
    and succeeds at once when the conditions already hold
    (`ea-AIStates.cpp` 5494-5508). A guard stage passes its exit conditions
    (no unit, expired duration, outside the radius, and for retaliation the
    standard guard range; the tunnel network guard tests only the expiry),
    so an inner guard attack whose target already lies outside the inner
    radius goes straight on to the outer stage without asking for a path.
    The pursue and approach states are `AIInternalMoveToState`s whose
    constructor does not set `m_waitingForPath` (`ea-AIStateMachine.h`
    250-259); only the base `onEnter` copies `ai->isWaitingForPath()`, after
    the attack's own `computePath`. The flag starts clear for every attack
    (note 171), which reproduces `12-11-35`'s frame-3042 guard attack.
61. `Pathfinder::adjustCoordToCell` takes the cell's height from
    `TerrainLogic::getLayerHeight` with its default `clip = true`
    (`ea-AIPathfind.cpp` 8960-8969), which only uses a bridge whose
    `isPointOnBridge` contains the point (`ea-W3DTerrainLogic.cpp` 321-349,
    `ea-TerrainLogic.cpp` 1671-1684). A path cell on a bridge layer but
    outside the bridge's footprint therefore has the ground height. Kana's
    frames 491 and 2445 then match the oracle's path point for object 332.
62. `Weapon::calcProjectileLaunchPosition` uses the launcher's own transform
    when the launcher is an enclosed rider, and otherwise the condition
    state's `WeaponLaunchBone` (`ea-Weapon.cpp` 2945-3016). A THRUST missile
    gets its `InitialVelocity` as a motive force and then
    `thrustDir * maxAccel - velocity * maxAccel / maxSpeed` each frame
    (`ea-Locomotor.cpp` 1915-2030, `ea-PhysicsUpdate.cpp` 419-424); the
    TunnelDefenderMissiles of `05-01-50` (launched from a tunnel) fly at
    5.75 units on their first frame in the port as in this formula. They
    detonate by collision two frames before the oracle's (frame 3281
    against 3283, inferred from object 57's `BaseRegenerateUpdate` wake);
    the oracle trace has no per-frame missile positions, so the cause is
    still open.
63. `DozerAIUpdate::aiDoCommand` ignores `AICMD_MOVE_AWAY_FROM_UNIT` when
    the dozer has a current task and the unit asking is not a dozer
    (`ea-DozerAIUpdate.cpp` 2360-2375); `WorkerAIUpdate` has no such case.
    In `00-31-22` dozer 874 is building at frame 2597 when a unit's path
    asks it to move aside; it stays put, and the replay then matches its
    recorded CRCs through the end of the oracle trace at frame 3369.
64. `ReplaceObjectUpgrade::upgradeImplementation` removes the object from
    the pathfinder and destroys it, makes the `ReplaceObject` template on the
    same team at the same transform, adds its footprint, runs its create
    modules' `onBuildComplete` and calls
    `onStructureConstructionComplete(me, replacement, FALSE)`
    (`ea-ReplaceObjectUpgrade.cpp` 70-108, `ea-Player.cpp` 1668-1689). The
    replacement's power therefore counts twice, once on joining its team and
    again on completion, as in retail. In `366648` the GLA fake arms dealer
    (object 234) becomes a real one (object 256) at frame 2060.
65. `GameLogic::registerObject` puts each object at the front of `m_objList`
    (`ea-GameLogic.cpp` 3887-3892) and `GameLogic::getCRC` walks that list
    (4054-4059). A payload made by its container's `onObjectCreated`
    registers before the container, so it comes after it in the list
    although its ID is higher: `OverlordContain::createPayload` makes the
    `AmericaTankAvengerLaserTurret` while the Avenger is being constructed
    (`ea-OverlordContain.cpp` 112-146). The port walks its registration
    order in reverse rather than the object vector. In `00-41-30` the
    oracle lists object 504 (the tank) before 505 (its turret) at frame
    2600, and the replay matches its recorded CRCs through frame 2700.
66. `AIAttackApproachTargetState::onEnter` and
    `AIAttackPursueTargetState::onEnter` skip their chase bail-outs (a human
    player's unit on an AI-sourced order, a computer player's unit after an
    airborne aircraft) while the AI's current state is `AI_GUARD_RETALIATE`
    (`ea-AIStates.cpp` 2607-2629 and 2969-2982). In `366648` human-owned
    object 249 retaliates at frame 2902 and approaches its attacker, and the
    replay matches its recorded CRCs through frame 3100.
67. The locomotor measures a unit's height above the surface with
    `getLayerHeight(x, y, obj->getLayer())` (`ea-Locomotor.cpp` 1022-1029),
    and `Object::isAboveTerrain` goes through `calculateHeightAboveTerrain`,
    which resolves the object's layer too (`ea-Object.cpp` 2775-2782). On a
    bridge this is the clipped bridge height, not the ground beneath. The
    port uses it for the locomotor height, the physics airborne checks, the
    airborne-target height, the `WINGS` maintain-position check and the
    enter state's above-terrain checks. Kana's bulldozer 332 otherwise looks
    airborne on a bridge at frame 2808 and skips its final small rotation.
68. `Bridge::getBridgeHeight` builds a `PlaneClass` from three corners and
    intersects it (`ea-TerrainLogic.cpp` 941-957). `Vector3::Dot_Product`
    is written `a.X*b.X + a.Y*b.Y + a.Z*b.Z` (`ea-vector3.h` 293-298), but
    only adding `Y*b.Y + Z*b.Z` before `X*b.X` reproduces the oracle: the
    written order puts Kana's object 332 two ulps high at frame 2900
    (`416A8D6F` against `416A8D6D`). The retail build computes
    `(N.Y*P1.Y + N.Z*P1.Z) + N.X*P1.X` on the x87 stack with no stores
    (`0x4e9850`-`0x4e986a`), so the port adds in that order. Kana then
    matches every recorded CRC of its oracle trace, through frame 3000.
69. A dozer finishing a structure clears `OBJECT_STATUS_UNDER_CONSTRUCTION`
    and then `OBJECT_STATUS_RECONSTRUCTING` through `Object::clearStatus`
    (`ea-DozerAIUpdate.cpp` 564-565). Leaving the under-construction status
    goes through `Object::setStatus`, which detonates enemy mines and
    deletes friendly ones under the new footprint (`ea-Object.cpp`
    1012-1030). In `00-41-30` the Gattling cannon 454 completes at frame
    2736 over the bunker's mine 471, which retail removes in that frame; the
    replay then matches its recorded CRCs through frame 3400. The oracle
    evidence came from the or16 build with per-frame object CRCs
    (`-SaveDebugCRCPerFrame` with `-LogObjectCRCs`) and the mismatch pause
    skipped.
70. `OpenContain::addToContain` takes a rider out of the world and calls
    `onContaining` before `rider->onContainedBy` (`ea-OpenContain.cpp`
    340-365). `TunnelContain::onContaining` disables the rider as held and
    calls its `handlePartitionCellMaintenance` while the rider still counts
    as outdoors (`ea-TunnelContain.cpp` 195-213), so a fresh look is made;
    `onContainedBy` then queues that look's undo along with the old one. In
    `18-13-02` tunnel defender 351 enters tunnel 300 at frame 2501, and the
    partition then matches the oracle's 88 row checksums on every frame; the
    replay matches its recorded CRCs through frame 2900.
71. `Object::calculateHeightAboveTerrain` overrides `Thing`'s with the
    object's layer height (`ea-Object.cpp` 2775-2782), and
    `isAboveTerrain` and `isSignificantlyAboveTerrain` reach it
    (`ea-Thing.cpp` 287-337). The port uses the clipped layer height for
    those checks in physics collisions, the attack approach, crate pickup,
    demo traps, slow death and parked aircraft as well as in the places of
    finding 67; the call sites that retail writes with `getGroundHeight`
    keep the ground.
72. `PhysicsBehavior::update` does not integrate a braking projectile's
    velocity at all; only a braking non-projectile still moves in z
    (`ea-PhysicsUpdate.cpp` 673-687), as the locomotor's braking cheat moves
    a projectile straight to its goal. In `05-01-50` the TunnelDefender
    missiles 504 and 505 otherwise sink by their z velocity from frames 3279
    and 3280 and detonate at 3281 instead of the oracle's 3283.
    `tools/retail_per_frame_crc.sh` produces the oracle's per-frame object
    CRCs that showed it.
73. `WeaponSetUpgrade::upgradeImplementation` calls
    `Object::setWeaponSetFlag(WEAPONSET_PLAYER_UPGRADE)`
    (`ea-WeaponSetUpgrade.cpp` 51-57), which sets the flag and rebuilds the
    weapon set at once through `WeaponSet::updateWeaponSet`
    (`ea-Object.cpp` 3054-3063). In `18-13-02` the upgraded Rangers then
    carry their advanced rifle and flash-bang set from frame 2904, and the
    replay matches its recorded CRCs through frame 4400.
74. `Vector3::Normalize` scales by `WWMath::Inv_Sqrt(len2)`
    (`ea-vector3.h` 417-428), the fast inverse square root of `wwmath.h`,
    not `1 / sqrt`. The port's projectile normalisation uses the same
    approximation; in `05-01-50` it makes missiles 517 and 518's transforms
    match the oracle's per-frame CRCs at frames 3396-3398.
75. `TurretAI` keeps its target as `TARGET_OBJECT`, `TARGET_POSITION` or
    `TARGET_NONE` (`ea-TurretAI.cpp` 571-635). After a shot,
    `AIAttackFireWeaponState::update` sets the turret machine's goal object
    to the AI's current victim without changing that kind (5245-5260), and
    an object attack whose goal object is gone fails and re-aims
    (5202-5207) rather than firing at the machine's goal position. The port
    keeps the position kind separately from an empty object target; in
    `366648` technical 266 no longer fires at its move goal at frames 3175,
    3181 and 3187, and its next shot is the oracle's 3191.
76. `tryToRotateVector3D` builds its rotation from the x87 `FSIN`/`FCOS`
    results still on the stack (`ea-Locomotor.cpp` 115-173; oracle build
    `0x607eb9`-`0x607f96`): under the 24-bit precision control each
    product and sum rounds to `Real`, but the 64-bit trigonometric values
    enter the first multiplies unrounded (`x*x + (1-x*x)*cos`,
    `(1-cos)*y*x`, `z*sin`). Its dot product adds the z and y products
    before x, and `Matrix3D::Rotate_Vector` adds the z and x products before
    y (`0x607d2a`-`0x607d3e`, `0x8b7150`). The port follows that sequence;
    in `05-01-50` missiles 517 and 518 match the oracle's frame-3399 and
    frame-3400 transform bits, and the replay matches its recorded CRCs
    through frame 5100.
77. `AIFollowWaypointPathState::update` issues
    `aiAttackFollowWaypointPathAsTeam` for an attack-move follower and does
    not return; it falls through to the skirmish group check
    (`ea-AIStates.cpp` 4120-4135, 4166-4186), which can create a temporary
    AIGroup. The port runs that check in the attack-move branch too; in
    `00-41-30` this creates team 14's AIGroup 4879 at frame 3480.
78. `PhysicsBehavior::onCollide` computes the 3-D distance squared as
    `sqr(delta.z) + sqr(delta.y) + sqr(delta.x)`, although the source writes
    the x term first (`ea-PhysicsUpdate.cpp` 1308). The oracle build loads
    and squares z and y, adds them, then adds the square of x
    (`0x5a6e62`-`0x5a6e8c`), and the final grouping decides the low bit. In
    `12-11-35`, debris 237 against 234 at frame 3186 gets the retail
    distance `3F9B18A4`, and the replay matches its recorded CRCs through
    frame 4000.
79. `DozerActionPickActionPosState::update` cancels a task whose goal object
    is gone through `dozerAI->cancelTask(m_task)` (`ea-DozerAIUpdate.cpp`
    170-185), not by clearing the task and idling. For a `WorkerAIUpdate`
    worker, `cancelTask` reaches `internalCancelTask`
    (`ea-WorkerAIUpdate.cpp` 697-706, 774-801), which issues
    `aiMoveToPosition` to the worker's own position; because the worker is
    not idle, `privateMoveToPosition` installs the temporary 20-second
    `AI_MOVE_TO` (`ea-AIUpdate.cpp` 2896-2910). In `05-01-50` worker 426's
    build target 578 disappears at frame 5129, and the replay matches its
    recorded CRCs through frame 5200.
80. `StateMachine::clear` calls the current state's `onExit(EXIT_RESET)` and
    leaves no current state (`ea-StateMachine.cpp` 351-370); it does not
    enter the main `AI_IDLE`. `AIFollowWaypointPathState::onExit` and the
    wander state's exit only end the move (`ea-AIStates.cpp` 4100-4110), so
    clearing them draws no idle offset; that draw belongs to a real
    transition to `AI_IDLE`. In `05-01-50` the extra draw for object 495 at
    frame 5229 changed object 511's wander goal at 5237; without it the
    random stream matches the oracle through frame 5250.
81. `AIUpdateInterface::computePath` and `computeQuickPath` begin with
    `destroyPath` (`ea-AIUpdate.cpp` 1645, 1675-1680), which clears the
    path, `m_waitingForPath` and the locomotor goal (`:2025-2036`); the move
    state sets a new goal only once it stops waiting (`ea-AIStates.cpp`
    1876-1877). In `15-07-24`, object 234's queued request builds a quick
    path while its Enter state still waits, so retail leaves it without a
    locomotor goal from frame 1742 to 1787. The port cleared only the path
    and kept moving on the old goal; with `destroy_path` the replay matches
    its recorded CRCs through frame 2200.
82. `WeaponSet::getAbleToUseWeaponAgainstTarget` tests a rider of an
    enclosing garrison from the free fire point closest to the victim
    (`calcBestGarrisonPosition`, `community-WeaponSet.cpp` 703-714), with
    the victim's bounding-circle distance as if the rider stood there
    (`isSourceObjectWithGoalPositionWithinAttackRange`,
    `community-Weapon.cpp` 2226; `getGoalDistanceSquared`). The rider's own
    point is occupied, so it is never the one tested. Unloaded points are
    all at the origin, as the constructor zeroes them. A contained rider out
    of range there gets `ATTACKRESULT_INVALID_SHOT`. In Kana, tank hunter
    383 at point 29 fails `cannotPossiblyAttackObject` at frame 3469
    (from point 2 the victim is 231.3 away, range 230.25) and idles,
    drawing its idle offset as retail does; the replay matches its recorded
    CRCs through frame 3500. `outOfWeaponRangeObject` also logs to
    `CRCDEBUG_LOG` before its victim and weapon checks, and the garrison's
    `removeInvalidObjectsFromGarrisonPoints` reads the attack's victim as
    `getGoalObject`.
83. `Matrix3D::Rotate_Vector` (0x8b7150) does not associate its rows alike:
    rows 1 and 2 are `(R·2·vz + R·0·vx) + R·1·vy`, row 0 is
    `(R02·vz + R01·vy) + R00·vx`. `tryToRotateVector3D` uses it for a
    thrust locomotor's turn. With row 0 associated as the others, Kana's
    missile 413 has its x axis one ulp low at frame 3517.
    `NeutronMissileUpdate::doAttack` calls the same function. The
    out-of-line `Vector3::Normalize` (0x42eaa0) adds (x² + y²) + z², while
    copies inlined into `tryToRotateVector3D` add z² + y² before x²;
    `moveTowardsPositionThrust` normalizes its thrust direction with the
    out-of-line one (`call 0x42eaa0` at 0x6078d6).
84. `Thing::Thing` makes the transform the identity (`ea-Thing.cpp` 74).
    An object nothing orients keeps +0 at m01, where `setOrientation(0)`
    builds -0: Kana's flamethrower stream 422, which `Weapon::newProjectileFired`
    creates and `ProjectileStreamUpdate` only moves, has the identity's
    transform CRC at frame 3538.
85. `makeAlignToNormalMatrix` (0x4ea430) normalizes the x axis with the
    slope term it has just computed squared first, (z² + y²) + x²
    (0x4ea499-0x4ea4b1), and the y axis x first. `MinefieldBehavior::setScootParms`
    puts a scooting mine at its start, and on the ground at its end, with
    `Thing::setPosition`, which aligns a STICK_TO_TERRAIN_SLOPE object on the
    slope there; the port moved the mine without re-aligning it, keeping the
    slope of the point it was made at. With both, 00-41-30's China mines
    match retail on every frame from 3700 to 3800 and the replay matches its
    recorded CRCs through frame 4100.
86. `Matrix3D::mul` (0x443070) and the product inlined into
    `Thing::convertBonePosToWorldPos` (0x55cdc0) add row 0's first and third
    products before the second and rows 1 and 2's second and third before
    the first; `Matrix3D::postMul` (0x5e8df0) adds row 0 column 0 in order,
    row 0 columns 1 and 2 and rows 1 and 2 second and third first, and row 0
    column 3 first and third first. `Weapon::calcProjectileLaunchPosition`
    uses all three. `MissileAIUpdate::projectileFireAtObjectOrPosition`'s
    second inlined `Normalize`, after raising z, adds z² last.
87. `BuildAssistant::update` refunds a sold structure with no `RefundValue`
    at `calcCostToBuild × GlobalData::m_sellPercentage`, and retail's
    GameData.ini sets `SellPercentage = 50%`. Money is not in the logic CRC,
    so a full refund went unnoticed until it paid for production retail
    refused: in 12-11-35, player 3 sells its 2000-cost command center at
    frame 668, and with 1000 rather than 2000 back it cannot afford the
    second Gattling queued at 3245.
88. `DumbProjectileBehavior`'s constructor sets no wake frame, so
    `registerObject` lists it for the current frame and a shell fired from
    an earlier module's update takes its first flight step in the frame it
    is made (12-11-35 shell 285, frame 4101).
89. D3DX chooses `D3DXVec4Transform` by processor; on any SSE machine it is
    `sse_D3DXVec4Transform` (0x8de730), which sums
    `(x·row0 + y·row1) + (z·row2 + w·row3)` in single precision.
    `BezFwdIterator::start` (0x7ca930) then sets
    `dq = (c·d + b·d²) + a·d³`, `ddq = 2·(b·d²) + (a·d³)·6` and
    `dddq = (a·d³)·6`. A dumb projectile's victim-following path shift uses
    `Coord3D::normalize` (divide by the square root).
90. `AIPlayer::checkQueuedTeams` and `checkReadyTeams` restart their
    `DLINK_ITERATOR` after moving or removing a team
    (`iter = iterate_TeamBuildQueue()`), and the `for` loop's `advance()`
    then skips the new head, which waits a frame. In 15-07-24, frame 2234,
    a team finishing moves to the ready queue and the garrison team behind
    it skips its production action, so its infantry's path requests start
    a frame later. The full per-frame logic CRCs in the oracle's debug log
    ("Appended Playback CRC") hash the pathfinder queue, which showed it.
91. `Object::setWeaponSetFlag` and `clearWeaponSetFlag` call
    `WeaponSet::updateWeaponSet` at once. That covers rider changes
    (`RiderChangeContain`), the transport's `PLAYER_UPGRADE` set and the car
    bomb crate, so a combat bike built with its terrorist rider carries the
    rider's weapon (loaded on its creation frame) from that frame on
    (15-07-24 bike 292, frame 3059).
92. The locomotors' motive forces (`accelForce = mass·acceleration`, the
    clamp `mass·speedDelta`, the Z behaviour and the stuck correction), the
    missile launch and payload delivery forces, and `applyMotiveForce`'s
    division all take `PhysicsBehavior::getMass`, which adds the contained
    items' mass. A combat bike carries its rider's mass, so its first motive
    acceleration rounds differently; the oracle's pivot amounts showed the
    turn rate scaled by a forward speed a few ULP slower (15-07-24 bike 292,
    frames 3193-3197).
93. `AIUpdateInterface::processCollision`, for two units at rest less than
    half a pathfinding cell apart, returns first if the colliding unit's
    state is `AI_BUSY` (then if it is using an ability), before either idle
    unit is moved aside. In 15-07-24 a busy rebel (222) touching one that
    had just been idled by its ability's preparation (210, frame 3645)
    left it in place.
94. `InstantDeathBehavior::onDie` ends with `TheGameLogic->destroyObject`
    once its die mux applies and the AI was not already dead, so the object
    leaves the list at the end of that frame. A Patriot EMP missile
    (`MissileCallsOnDie`) dies on detonating and is gone the same frame
    rather than after `KillSelfDelay` (15-07-24 missile 325, frame 3778).
95. Contained mass also counts for a rider keeping its container's
    velocity on exit (`TransportContain`) and an OCL transport's starting
    force; `processCollision` does not tell busy infantry
    (`AIUpdateInterface::isBusy`) to move out of a vehicle's way
    (`reference/ea-AIUpdate.cpp:1486`, patch 1.01).
96. A braking projectile's 3-D distance is summed as `(dz² + dx²) + dy²`
    (`0x60590b-0x60591d`). `dz` comes from the position before the move
    (`reference/ea-Locomotor.cpp:1004-1006`).
    `getVelocityMagnitude` sums `(z² + y²) + x²`, both out of line
    (`0x5a66c0`) and inlined in `onCollide`. `getAerodynamicFriction` adds
    the extra friction and clamps it to [0, 0.99]. This adds 0.5
    (ultra-accurate) to the air friction of a flyer without
    `Apply2DFrictionWhenAirborne`. The test Chinooks' `Rotor` now sets that
    flag, as the retail `ChinookLocomotor` does. A copy of the oracle
    logging physics velocity in place of the transform showed that the
    missile velocities matched, so the fault lay in the distance. With
    these changes 15-07-24's full logic CRC matches every frame through
    5000, and its first recorded mismatch moves from 4000 to 5100.
97. More three-term sums follow the compiled order:
    - `getForwardSpeed3D` sums z, y, then x, for both the speed and the
      dot (0x5a6792-0x5a67b8).
    - The thrust braking target check sums `z² + y² + x²` (0x6079a6).
    - The missile's no-turn distance sums `(z² + y²) + x²` (0x6a51ed).
      So does the neutron missile's (0x6a6981).
    - `projectileHandleCollision`'s height check sums `(y² + z²) + x²`
      (0x6a48e8).
    - The neutron missile's straight-down speed sums `(z² + x²) + y²`
      (0x6a68c8).

    A Haiku sweep found these candidates, and each was checked against
    the disassembly. No corpus first-mismatch moves.
98. `OpenContain::addOrRemoveObjFromWorld` makes an entering rider leave
    its AI group (`OpenContain.cpp:253-254`). A group left empty is
    destroyed, which removes it from `TheAI`'s CRC. A Hard AI team's rebel
    stayed in its one-member group 2698 after entering a container at
    15-07-24 frame 5083. Its first recorded mismatch moves from 5100 to
    5300, and the full CRC matches every frame through 5120.
99. Script orders to a named unit leave its AI group before its
    locomotor set is chosen, as retail's `leaveGroup` calls do:
    - move to a waypoint, attack a unit, attack an area or a team;
    - enter, exit all, guard;
    - follow waypoints, plain or exact;
    - the four face actions.

    `Player::setUnitsShouldHunt` makes each unit leave its group before
    the AI is looked up, and a hijacker leaves its group on entering the
    vehicle. No corpus first mismatch moves. `doNamedFireWeaponFollowingWaypointPath`
    is still not ported.
100. The machine's one `AIAttackMoveToState` object keeps
     `m_pathGoalPosition`, `m_blockedRepathTimestamp` and `m_pathTimestamp`
     from its last use, whatever states ran since. Before, the port
     carried them only from an attack move straight into another.

     At 15-07-24 frame 4641, a Hard AI dozer's move to its build dock
     became an attack move after a plain move. The attack move then waited
     600 frames behind a temporary move out of the way, and its path came
     back empty at 5243. Retail kept the path goal of the dozer's previous
     attack move, a cell from the dock. The dozer was close enough, so the
     move failed instead of retrying, the dozer went idle, and it started
     building. The full logic CRC now matches every frame through 5300,
     and the first recorded mismatch moves from 5300 to 5500.
101. `AI_FOLLOW_PATH` and `AI_FOLLOW_EXITPRODUCTION_PATH` are two
     `AIFollowPathState` objects. Each keeps its own `m_adjustDestinations`
     and `m_retryCount`: the constructor sets 10 retries and `onEnter`
     never resets them, so a machine gets ten failed points in all, not ten
     per path (`reference/ea-AIStateMachine.h:814-819`,
     `reference/ea-AIStates.cpp:3342-3344`). The port's one shared adjust
     flag became one per state object. `!Golden Replay #1`'s first recorded
     mismatch moves from 4400 to 7900. A jet's wrapped follow path is still
     made fresh.
102. Precision control rounds the x87 arithmetic to `Real` but not `FSIN`
     and `FCOS`. `AISkirmishPlayer::buildAIBaseDefenseStructure` keeps both
     on the stack and multiplies the offset by them there
     (`0x76f042`, `0x76f07f`-`0x76f0a7`), so each product takes the extended
     sine and cosine; `adjustBuildList` stores them to `Real` first
     (`0x76fdde`, `0x76fde4`) and keeps the rounded values. A script-built
     ChinaPowerPlant in `00-03-45` was one ULP off in Y; the replay's
     first recorded mismatch moves from 2100 to 2500. The retail `Sin` and
     `Cos` (`0x8cc040`, `0x8cc050`) are `flds; fsin; ret`, so every caller
     that multiplies the returned value before storing it does the same.
     `fast_math::x87_sin_cos_ext` and `x87_mul_ext` model those callers, each
     checked in the disassembly: `PartitionManager::tryPosition` (and its
     network-start and build-assistant copies), `DeliverPayloadNugget::create`
     (which also folds `dx*c + dy*-s + dx` into `dx*(c + 1) - s*dy`), the
     weapon scatter, `maintainCurrentPositionWings`, the rappel start,
     parking places and flight decks, minefield rings, container scatter,
     `GarrisonContain::exitObjectViaDoor`, the `SlavedUpdate` wander and
     guard points, `getHelicopterOffset`, `Matrix3D::Rotate_X` (`0x8b77e0`),
     the cosine in `moveObjectsForConstruction` and
     `isLocationClearOfObjects`, and the sine in `flattenTerrain`, which also
     sums two box corners in its own order. Callers that store the value
     first (topple direction, countermeasure volleys, `doRectFill`,
     `iterateFootprint`, helicopter slow death) keep the rounded sine and
     cosine. Still to do from the same audit: the structure-topple crush and
     damage lines, `classifyFence` steps, `get2DBounds`, `isPointOnWall`, the
     rectangle-collision helpers, the particle uplink swath and slow-death
     rotations.
103. Pristine bones follow the compiled `HTreeClass` updates.
     `Matrix3D::Multiply` (`0x8b7b40`) groups each row's sums as
     `Matrix3D::mul` does, `Anim_Update` (`0x842680`) inlines the motion's
     translate with the z and y products added before the x one
     (`0x84277a`-`0x8427e3`), and turns the pivot with the out-of-line
     `postMul` (`0x5e8df0`). `AdaptiveDeltaMotionChannelClass::Get_QuatVector`
     always slerps towards the next frame, even with a ratio of 0
     (`motchan.cpp:1245-1272`); raw channels at a whole frame return the
     stored quaternion (`HRawAnimClass::Get_Orientation`, `0x8948d0`).
104. A unit's weapon fire conditions are kept (`Object.cpp:125-148`,
     `1288-1296`, `4707-4787`). `AIAttackState::chooseWeapon` calls
     `adjustModelConditionForWeaponStatus` after choosing, found or not;
     `AIAttackFireWeaponState::update` sets the current slot's `FIRING` and
     `USING_WEAPON` conditions before it fires; the attack state sets
     `ATTACKING` on entry and clears it on exit; and `AIDeadState::onEnter`
     clears the fire conditions and `MOVING` (`DYING` is still not kept).
     The drawable's state, and so the launch bone `getProjectileLaunchOffset`
     reads, then matches retail's. A tunnel defender's missile in
     `00-03-45` launched from its idle pose's bone, a few ULP from the
     firing pose's; the replay's first recorded mismatch moves from 2500
     to 3600. The mob-member, slaved, hack-internet and garrison-effect
     uses of these conditions are not ported yet.
105. A temporary `AI_MOVE_TO` heads for the machine's goal object.
     `privateMoveToPosition` from the AI on a busy unit only sets the goal
     position and starts the temporary state
     (`reference/community-AIUpdate.cpp:2904-2913`), and `privateDock` set
     the goal object with `setGoalObject` (`3805-3814`). `AIMoveToState`'s
     `onEnter` and `update` take `getMachineGoalObject` before the goal
     position, so a supply truck docked at a warehouse and moved for a
     construction drives to the dock. The port keeps the goal object in
     the attack, exit, enter and dock states, so the move reads it through
     `machine_goal_object`. In `00-03-45` frame 3563, supply truck 390 had
     driven to the construction point instead of on its supply run.
106. `classifyFence` and `internal_classifyObjectFootprint` store the
     cosine as a `Real` but multiply the half-cell step by the extended
     sine (`0x4fa296`-`0x4fa2bd`, `0x4fa9fa`-`0x4faa26`), and compute every
     cell index as `(x + 0.5f) * 0.1f`, the compiler's reciprocal of the
     divide by `PATHFIND_CELL_SIZE_F` (`0x948c0c`). Every other pathfinder
     divide by the cell size compiles the same way: `worldToCell`
     (`0x4fe3dd`), `allocateCells`, `classifyCells`, `isPointOnWall`,
     `newMap`, `processPathfindQueue`, `clip`, `updateGoal`, the circle
     footprint, the inlined `getRadiusAndCenter` (`0x507305`) and
     `validMovementPosition`. Divides by the cell size outside the
     pathfinder keep the divide until their compiled code is checked.
107. `ActiveBody::setCorrectDamageState` runs on every health change. A
     structure that is then rubble is removed from the pathfind map and
     added again (`reference/community-ActiveBody.cpp:205-231`), so its
     footprint becomes rubble cells at once, not when it is destroyed.
     `internal_change_health` returns that rubble flag, and each caller
     reclassifies the structure through `reclassify_rubble`. Callers that
     only raise health to a positive value discard the flag. In `00-03-45`
     frame 4168 a scaffold airfield killed by tunnel defenders still
     blocked their guard point, and their goal cells moved.
108. `TurretAIAimTurretState::update` divides the pitch's `v.z` by a
     `v.length()` that adds y² and z² before x² (`0x77ff7a`-`0x77ff91`);
     the length tested against zero and the ground pitch's length add x²
     and y² first. Kana's first Dragon tank flame projectile, 421, otherwise
     leaves one ulp off at frame 3538, and Kana matches its recorded CRCs
     through frame 4800.
109. `GarrisonContain`, `HelixContain` and `SlavedUpdate` change the
     GARRISONED and DRONE_SPOTTING bits through
     `Object::setWeaponBonusCondition` and `clearWeaponBonusCondition`, so a
     changed bit restarts a reloading or between-shots weapon's delay at
     once (`Weapon::onWeaponBonusChange`). In `366648` a Redguard leaving a
     garrison at frame 3884 restarts its machine gun's delay there. The CRC
     dump's `%g` rounds an exact tie away from zero, as the retail CRT does
     (`1945.625` prints `1945.63`).
110. `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand` cancel
     the task a dozer or worker is doing when any command other than
     repair or resume construction comes from a player, and reset the
     dozer machine, whose idle state turns mine clearing back on. The port
     did this only for moves and paths; it is now in the shared command
     hook. In `366648` a worker repairing a building is told to enter a
     tunnel at frame 3890; it stops repairing and gets its mine-disarming
     weapon at once.
111. `HelixContain::addToContain` takes the first portable structure itself
     (`ea-HelixContain.cpp` 268-283): it records the structure and makes the
     Helix its container, and nothing else, so `OpenContain::addToContain`
     and `onContaining` never run for it. The gattling cannon is not held,
     takes no slots and has no GARRISONED weapon bonus. In `366648` the
     port gave Helix 330's cannon the bonus at frame 3904.
112. `WorkerAIUpdate::newTask` ends by switching a worker that acts as a
     supply truck back to a dozer: `aiIdle(CMD_FROM_AI)`, then
     `setState(AS_DOZER)`, whose exit from `ActAsSupplyTruckState` resets
     the truck machine to `ST_BUSY`. In `366648` a docking worker told to
     build at frame 4003 otherwise kept docking. With this the port matches
     the community oracle on every frame from 3790 to 4003, but the oracle's
     own CRC at frame 4000 (`0x5EFD3840`) differs from the one all three
     players recorded (`0x527B134F`): the community build itself leaves
     1.04 somewhere in frames 3901-4000, and the port follows it there.
113. `ToppleUpdate::onCollide` topples at the crusher's `vel.length()`,
     inlined as (y² + z²) + x² (`0x6bf0e0`-`0x6bf0fc`). With x² first,
     00-41-30's TreePalm03 394 started two ulps slow, which showed after its
     bounce at frame 4197; the replay now matches its recorded CRCs through
     frame 4400.
114. `ScriptEngine::setTimer` and `adjustTimer` turn seconds into frames
     as (seconds × `LOGICFRAMES_PER_MSEC_REAL`) × 1000, each product a
     float (`0x57c990`, `0x57cb70`), before the almost-one ceiling. A
     97-second timer is then 2910 frames rather than the 2911 of
     97000 × 0.03. 00-03-45's "GLA Random Initial Expansion4" expired a
     frame late, which moved the GLA AI's expansion checks one frame and
     shifted a supply stash's random approach angle at frame 4170; the
     replay now matches its recorded CRCs through frame 4300.
115. A bored dozer's search for something to repair or a mine to clear
     reaches `getBoredRange()`. `DozerAIUpdate`'s doubles the range for a
     computer player (`AIDozerBoredRadiusModifier`), but
     `WorkerAIUpdate::getBoredRange` is the module's `BoredRange` alone.
     12-11-35's AI GLA worker 122 repaired a barracks outside its own range
     at frame 4385; the replay now matches its recorded CRCs through frame
     4600.
116. When a skirmish AI's mood turns a team's waypoint walk into an
     attack-follow (`aiAttackFollowWaypointPathAsTeam` inside
     `AIFollowWaypointPathState::update`), the new state's `onEnter`
     enters its sub-machine's idle (resetting the mood check and drawing
     its sleep offset) at once. The old state's update then runs to its
     end: a move it finds over, or a team centre close enough, still
     draws its next waypoint, moves the team's current waypoint on and
     asks for that path, though the machine ignores what it returns. The
     group's "close enough" test measures from `m_goalPosition` after a
     member following its team on has recomputed it. 00-31-22's GLA team
     15 reached waypoint 33 a frame late; the replay now matches its
     recorded CRCs through frame 5400.
117. Every `aiIdle` that reaches `AIUpdateInterface::privateIdle` also
     tells each contained object with an AI to `aiIdle` from the same
     source, so a script stopping a team idles a combat bike's rider too
     and draws its idle sleep offset after the bike's. A projectile's
     `privateIdle` does nothing. 15-07-24's GLA bike 450 drew one offset
     per team order instead of two; the replay now matches its recorded
     CRCs through frame 5800.
118. `AIUpdateInterface::transferAttack` moves the AI machine's goal object
     from the destroyed victim to its replacement, and an `AIAttackState`
     in that machine attacks that goal, so attackers of a GLA building go on
     firing at its rebuild hole instead of going idle. 12-11-35's China
     tank hunters in a bunker kept shooting barracks 110's hole; the replay
     now matches its recorded CRCs through frame 4700.
119. A human player's retaliation order (`aiGuardRetaliate` from
     `ActiveBody::attemptDamage`) goes through `aiDoCommand` like any other
     command, so `JetAIUpdate::aiDoCommand` keeps it for a parked jet that
     may not fly yet and sends the jet to wait for takeoff clearance
     instead of turning it on its pad to fight. 00-41-30's parked Raptor
     566 turned at frame 4472; the replay now matches its recorded CRCs
     through frame 4500.
120. `OpenContain::orderAllPassengersToExit` tells each rider to
     `aiExit` the container being emptied, so evacuating one tunnel of a
     network brings everyone in the network out of that tunnel, not out
     of the tunnel each rider went in by. 05-01-50's tunnel defender 558
     came out of the wrong tunnel at frame 5238; the replay now matches
     its recorded CRCs through frame 5800.
121. Zero Hour's `Pathfinder::moveAllies` leaves alone an ally that is
     attacking (its machine `isInAttackState`) or busy, as well as one
     moving or using an ability, so another unit's path does not push an
     attacking tunnel defender out of its way. 00-03-45's defender 464
     stepped aside mid-fire at frame 4373; the replay now matches its
     recorded CRCs through frame 4400.
122. `JetAIUpdate::getTreatAsAircraftForLocoDistToGoal` never treats a
     taxiing jet as an aircraft, so a jet taxiing to its runway measures
     its distance to the goal along its ground path. 00-41-30's Raptor 566
     stopped short of the runway start; it now taxis as retail does.
123. `setLocomotorGoalNone` is virtual, and `JetAIUpdate`'s override aims a
     jet that is taking off or landing on its air locomotors, and may not
     circle, 1000 units ahead instead. Every place that drops the goal goes
     through it: `destroyPath`, a completed move, the idle and dead
     states. Entering its takeoff path destroys the old one, so the jet
     rolls on the frame its pause ends. 00-41-30's Raptor 566 left a frame
     late at 4570; the replay now matches its recorded CRCs through frame
     4600.
124. `AIStates.cpp` is compiled with `ALLOW_BACKTRACK`, for
     `AIFollowWaypointPathState` as well as for wandering:
     `hasNextWaypoint` is any link at all, and `getNextWaypoint` always
     draws one uniformly from all its links (a single link draws 0 to 0),
     even the one straight back to the prior waypoint, and leaves the
     machine's goal at the waypoint reached. A team at the end of a
     two-way path turns back instead of stopping. In 05-01-50, quad cannon
     548 reached the end of its path at frame 5825 without the draw; the
     replay now matches its recorded CRCs through frame 5900.
125. `AIUpdateInterface::processCollision` has two branches the port
     lacked. Panicking infantry (`AI_PANIC`) blocked by another unit bounce
     off it. A unit at rest whose AI is dead, if it is infantry the other
     unit can squish (`TEST_SQUISH_ONLY`: a crusher that is neither ally
     nor unmanned, against a `SquishCollide`), lets physics push it, so
     crushers shove corpses aside. In 00-03-45, quad cannon 524 drove into
     dead tunnel defender 399 at frame 4414 and slid it west.
126. `SalvageCrateCollide::doWeaponSet` sets and clears weapon-set flags
     through `Object::setWeaponSetFlag` and `clearWeaponSetFlag`, which
     reload the weapon set at once, so a salvager carries its upgraded
     weapons into the next frame's CRC. Quad cannon 627 picked up crate
     809 at 4438. With both fixes, 00-03-45 matches its recorded CRCs
     through frame 4600.
127. `aiTightenToPosition` enters its own `AI_MOVE_AND_TIGHTEN` state.
     Its `onEnter` gives up the old goal and asks for an approach path
     (`requestApproachPath`), the destination unadjusted. `doPathfind`
     answers it with `findClosestPath`, its cost counted at 0.2, updating
     the goal and requested destination but not waking the AI. Once the
     path is in, the state adjusts its destination; its `computePath` keeps
     the path, repaths once when blocked and stuck, then fails. Like any
     `setState`, entering it ends the machine's sleep. `StateMachine::clear`
     runs only its `onExit`, entering no idle state and drawing no idle
     offset. Golden Replay's tighten order at 7838 now matches retail's
     paths, and the replay matches its recorded CRCs through frame 8200.
128. `PowerPlantUpgrade::upgradeImplementation` adds the template's
     `EnergyBonus` to the controlling player's production
     (`Player::addPowerBonus`) before extending the rods; `onDelete` and a
     disabled edge already took it away. Without it an American skirmish
     AI with Advanced Control Rods counted itself underpowered and forced
     a power plant: in 00-03-45, player 9 built one at frame 4621 instead
     of retail's War Factory. 00-03-45 now matches through frame 4700 and
     15-07-24 through 6000.
129. `AIAttackMoveToState` enters through `AIMoveToState::onEnter`, so a
     formation member told to attack-move by its group also takes the
     group's slowest speed. In Golden Replay, the two terrorists of an
     attack-moving formation at frame 8242 ran ahead of their rebels; the
     replay now matches through frame 8300.
130. `AIGroup::groupMoveToPosition`, like `groupIdle`, puts off a combat
     stealth unit's next mood check when a player orders it: one neither
     stealthed nor detected, that does not auto-acquire while stealthed,
     waits out its stealth delay plus `GameLogicRandomValue(0, 30)`, drawn
     before its move. In 00-03-45 a player's group move at frame 4786
     drew four such values; the replay now matches through frame 4800.
131. `CommandButtonHuntUpdate::scanClosestTarget` passes each candidate
     through `ActionManager::canDoSpecialPowerAtObject` before weighing it.
     A capture hunt skips garrisoned buildings, ones under construction or
     sold, hidden ones, those immune to capture and anything not a
     structure. Every other power has its own case in that switch, and kinds
     the switch does not list are never chosen. In 15-07-24 a minigunner
     hunting captures at frame 6039 rejected a GLA palace, which retail
     never considers, and went for the arms dealer instead (both scored 19,
     but the palace won on priority). The replay now matches through frame
     6600.
132. `AIUpdateInterface::privateAttackMoveToPosition` gives the command's
     shot limit to the weapon that is current once the state is entered.
     Every caller passes no limit except `Object::doCommandButtonAtPosition`,
     which passes its button's `MaxShotsToFire`.
133. `getNextMoodTarget` adds `AI::WITHIN_ATTACK_RANGE` and `AI::UNFOGGED`
     for a human's unit only when `calledByAI` is set. An attack-move whose
     victim has just died retargets with `calledByAI` false, so it searches
     its whole mood range. In Golden at frame 8312, six of a human player's
     attack-moving GLA infantry lost their ranger target. In retail they
     picked new victims outside weapon range, and `AIAttackState::onEnter`
     reset their shot limits. The replay now matches through frame 9500.
134. `WeaponSet::chooseBestWeaponForTarget` tests a slot's command-source
     mask with `okSrcs & CMD_DEFAULT_SWITCH_WEAPON`. That is the enum value
     4, not the bit `1 << 4`, so it really tests `FROM_AI`. A slot the AI
     may choose is therefore open to every command source, a player's
     included.
135. `PartitionFilterFreeOfFog` passes only `OBJECTSHROUD_CLEAR`: every
     cell the object covers must be clear for the searcher's player. An
     object only partly out of the fog is `OBJECTSHROUD_PARTIAL_CLEAR` and
     is rejected, so a human's idle unit skips an enemy at the fog's edge
     for one wholly in sight.
136. `State::friend_checkForTransitions` keeps one static nesting counter
     and fails once it reaches 20. Within one attack machine the first
     check is at depth 1, so only 19 nested checks run. A unit that cycles
     aim, pursue and approach in a single frame fails out before its
     seventh range test, not after it (replay 366648, frame 3947).
137. `Pathfinder::internalFindPath`'s wall-layer exits (`LAYER_WALL` with
     zone 0 at the start or the goal) return without releasing the goal
     and start cells' infos. Those infos stay out of the 30000-info pool,
     as in retail; the community's fixed pathfinding releases them.
138. `PathfindCellInfo::m_costSoFar` and `m_totalCost` are `UnsignedShort`.
     A search adds its costs in `UnsignedInt` but stores them wrapped to 16
     bits, so a search whose costs pass 65535 wraps them and the cell
     sorts to the open list's head. Replay 12-11-35 frame 4665 (a 12658-cell
     search, against 14659 unwrapped) depends on it.
139. `LockWeaponCreate::onBuildComplete` locks its `SlotToLock`
     permanently, so a built ranger never runs `chooseBestWeaponForTarget`'s
     choice until a switch-weapons command changes the slot. Without it, the
     port's AirF ranger 321 in replay 18-13-02 chose its flashbang over its
     rifle at frame 4858. Golden also passed its frame-9565 divergence.
140. `GarrisonContain::redeployOccupants` runs as a rider enters
     (`OpenContain::addToContain`) and whenever `monitorConditionChanges`
     sees a new model condition. It marks the station points unloaded, so
     they reload from the current art. A firebase first loads its stations
     while it is awaiting construction, from a model with no `STATION`
     bones; only the redeploy at completion gives it stations. In replay
     18-13-02, missile defender 453 enters firebase 333 at frame 4914 and
     moves to a station at 4915.
141. `AIMoveToState::update` leads a missile's moving target by
     `(0.5*delta.length()) * goalSpeed / mySpeed`, double arithmetic in
     the source. The game runs the x87 at 24-bit precision, so every step
     rounds to `Real`. Replay 12-11-35's missile 602 leads 41B303A9 at
     frame 5730, not the double result's 41B303AA.
142. `OpenContain::putObjAtNextFirePoint` gives a rider the fire point's
     whole transform only when its container does not enclose it: an
     overlord's first rider or a helix's portable structure. Every other
     container (`TransportContain` included) inherits
     `OpenContain::isEnclosingContainerFor`, always true, and moves its
     riders to the point's position. A Listening Outpost's first payload
     rider keeps its own orientation (replay 12-11-35, frame 5794).
143. `Locomotor::maintainCurrentPosition` circles a hovering aircraft by
     `angleTowardMaintainPos = atan2(dy, dx)` then `+= aimDir`. The sum
     adds to the `FPATAN` result still in an x87 register, so it rounds
     to `Real` once rather than after each step. Replay 15-07-24's raptor
     547 aims at 409FCD47 at frame 6725, not 409FCD46.
144. `DumbProjectileBehavior::projectileFireAtObjectOrPosition` scales a
     `ScaleWeaponSpeed` shell's speed between `getMinimumAttackRange` and
     `getUnmodifiedAttackRange`. Under `RATIONALIZE_ATTACK_RANGE` the first
     is undersized by a quarter pathfind cell, as everywhere else. Replay
     15-07-24's firebase howitzer shell 587 (frame 6786) flies 33 segments
     at speed 5.0556, not 34 at 5.0006.
145. `calcRandomForce` (`ObjectCreationList.cpp` and
     `SlowDeathBehavior.cpp`) builds its force with the out-of-line
     `Matrix3D::Rotate_Z` and `Rotate_Y`, which multiply by the unrounded
     `FSIN`/`FCOS` results like the physics rotations. Debris 576 in
     replay 15-07-24 takes force z 4157DA98, not 4157DA99. The or16
     oracle (DLL runtime) rounds the sine and agrees with the old port.
     This was the "or16 artifact" in 00-31-22, Kana, 18-13-02 and 366648.
146. `JetTakeoffOrLandingState::update` ramps a jet's lift with the
     distance to the runway's end, an inlined `Coord3D::length` whose
     compiled sum adds z² + y² before x². Replay 00-31-22's MIG 1000
     takes max lift 3DD958DA at frame 6873, not 3DD958D8.
147. `JetAIUpdate::aiDoCommand` sets
     `ALLOW_INTERRUPT_AND_RESUME_OF_CUR_STATE_FOR_RELOAD` for guard
     (position, object, area, retaliate) and hunt commands and clears it
     for any other; returning to an airfield clears it too. A busy jet
     with the flag that runs out of special-reload ammo goes straight to
     `RETURNING_FOR_LANDING` with its command pending, never through the
     guard's failure into idle (whose countdown draws a random number).
     Replay 00-41-30's Raptor 566 at frame 4731.
148. `GarrisonContain::removeAllContained` first validates its rally
     point when it holds anyone: a valid point must still be free where
     it is, else one is sought between the bounding circle and 1.8 times
     it (`FPF_IGNORE_ALLY_OR_NEUTRAL_UNITS`, ignoring the garrison). Each
     `findPositionAround` draws a random start angle; nothing walks to the
     point. In replay Kana a skirmish AI sells the garrisoned bunker it
     receives at frame 5930 and draws that angle.
149. `VictoryConditions::cachePlayerPtrs` fixes the players it checks at
     the start, so a player who self-destructs is still found defeated
     later. A defeat after frame 1 reveals the whole map to that player
     for good (`revealMapForPlayerPermanently`), which the partition CRC
     sees (Kana, frame 5931).
150. A position attack's `AttackStateMachine` starts in `AIM_AT_TARGET`;
     only `outOfWeaponRangePosition` moves it to the approach. A unit
     ordered to fire at a position already in range aims without
     destroying its path or queueing an attack path, which would
     otherwise shift the pathfinder queue (Kana, frame 5949).
151. `groundCellsCallback` measures each line cell's width on that cell's
     own layer. A group's ground-path line walked from a bridge deck
     reads the ground beyond the deck's end, so a narrow bank cell stops
     the line and the search takes its own diagonal. That moves the path's
     nodes and every marcher's formation waypoint (Kana, frame 6877).
152. `Locomotor::fixInvalidPosition` normalizes its correction by
     multiplying by the length's reciprocal, not by dividing. The
     velocity oracle (`generalszh-or16-vel.exe`) shows a fire wall
     segment's push to the last bit only that way. With this change the
     Kana replay matches all 78 CRC checks to its end at frame 8028.
153. `WorkerAIUpdate::construct` calls `exitingSupplyTruckState` right
     after making the structure, before `newTask`. A worker acting as a
     supply truck that an AI tells to build idles there, so its idle
     sleep-offset draw comes before the build-position search's draws,
     not after them (366648, frame 4200).
154. `Pathfinder::adjustDestination` with a group destination that
     finds no cell close enough by path cost adjusts again as for a lone
     unit. Without that fallback a group member kept its raw destination,
     whose goal cells overlapped an ally's. The ally then failed
     `checkDestination` and searched for its closest path instead
     (00-03-45, frame 5697). `tightenPathCallback` also seeds each
     `checkForAdjust` with the last destination it found.
155. `State::friend_checkForTransitions` counts its nesting in one
     function-static counter shared by every state machine, and a check
     entered at 20 fails. An attack machine set inside a guard machine's
     transition starts one level deeper, so it gets 18 checks, not 19.
     The port keeps this depth on the object list; the guard,
     tunnel-guard and attack machines read and extend it (18-13-02,
     frame 5705).
156. `Weapon::privateFireWeapon` reloads an emptied clip through
     `reloadAmmo`, which computes its own bonus after the shot. A kill
     that promotes the shooter shortens the reload it starts, while the
     delay between shots keeps the pre-shot bonus (18-13-02, frame 5749).
157. `GarrisonContain::addValidObjectsToGarrisonPoints` and `trackTargets`
     fall back to `getCurrentVictimPos` when a rider has no current victim.
     That is the AI machine's goal position while the rider is attacking
     with no victim recorded. An object attack started from idle records
     its victim only in its first `AIAttackState::update`, so until then
     the garrison places the rider at the point nearest the position that
     `setGoalObject` took, with no target ID (12-11-35, frame 5805, seen
     with a garrison-point log hooked into the or16 oracle). Position
     attacks take this path too. `calcDistSqr` sums the z and y squares
     first and the x square last, in every compiled copy.
158. `AIGuardRetaliateIdleState::update` returns failure as soon as a scan
     finds no inner target. It does not sleep until the next scan, and it
     never checks whether a guarded object moved. The idle state's failure
     is `EXIT_MACHINE_WITH_SUCCESS`, so `AIGuardRetaliateState` ends and
     the main machine enters `AI_IDLE`, drawing its idle-entry random value
     that frame. This was seen in 12-11-35 at frame 5972, where object 599
     enters idle through `friend_checkForTransitions`. The evidence is an
     idle-entry log in the or16 oracle that records the machine vtable and
     the return addresses.
159. A turret's `TURRETAI_FIRE` state is an `AIAttackFireWeaponState`. Its
     `onEnter` makes the same mood check and, for a team that attacks in
     common and has no target yet, sets the turret machine's goal object
     as the team's target. A turreted unit's main attack never leaves its
     aim state, so its turret is what sets that target. In 00-03-45 a
     Gattling tank's turret set team 54's target before the tank died
     (frame 5599). A teammate built at frame 5869 then returned that
     target from `getNextMoodTarget` without reaching the mood timer.
     The evidence is an or16 oracle log hooked into `getNextMoodTarget`'s
     entry, timer and team-victim return.
160. An AI-sourced `privateMoveToPosition` for a unit that is not idle
     only calls `setTemporaryState(AI_MOVE_TO)`. That neither clears the
     machine nor sets its state, so nothing calls
     `friend_notifyStateMachineChanged` and the sleeping AI module is not
     woken. It wakes when its path arrives (`setPath`'s `wakeUpNow`). In
     00-03-45 at frame 7404, guards recruited by `AIPlayer::queueUnits`
     first updated at 7406, not 7405. That moved them in the sleepy-update
     heap, and the different update order showed up in the random draws
     at frame 7408. The evidence is a hook in the rng build's sleepy loop
     (0x4ba7eb) that logs each module it updates.
161. The move states keep `MODELCONDITION_MOVING`, `CLIMBING` and
     `RAPPELLING` up to date, and some logic reads them: a weapon's launch
     bone comes from the condition state that is current. In
     `AIInternalMoveToState::onEnter` a unit whose physics is still motive
     takes MOVING, or CLIMBING on a cliff cell. A dozer that is also a
     harvester takes MOVING. Each `update`, an unpinched cliff cell gives
     CLIMBING, or RAPPELLING if the locomotor moves backwards; more than
     7 blocked frames clears MOVING; otherwise MOVING is set, and when not
     on a cliff CLIMBING and RAPPELLING are cleared
     (`ea-AIStates.cpp:1638-1658,1830-1866`). Movement completion clears
     MOVING (`ea-AIUpdate.cpp:1050`), as do the attack-move and
     attack-follow states while their attack runs (`ea-AIStates.cpp:3615,
     4446`). In 12-11-35 at frame 6611, infantry tank hunter 631 fired
     missile 741 while moving. Retail launched it from the
     `ATTACKING|FIRING_A|MOVING` state's bone; the port used the
     FIRING_A state's bone, and the missile's transform differed at 6612.
162. `Object::onDisabledEdge` runs the behavior modules' own edges first.
     Then a dozer or worker (`getDozerAIInterface`) that becomes disabled
     cancels its current task (`ea-Object.cpp:3814-3826`), and only then
     come the radar and power adjustments. The cancel resets the primary
     machine to idle, and idle's `onEnter` sets
     `WEAPONSET_MINE_CLEARING_DETAIL`. A worker killed while repairing
     reaches this when `SlowDeathBehavior` starts sinking it under
     `DISABLED_HELD`. In 05-01-50, Demo worker 430 died at 6424 while
     repairing a tunnel network. At 6513, when it began to sink, retail
     gave it `WorkerMineDisarmingWeapon`; the port kept the empty weapon
     set. The replay's first recorded mismatch moves from 6600 to 7900.
     The community `WorkerAIUpdate::onDisabledEdge` override is not in
     the EA source, and the port follows the EA source. Separately, the
     or16 oracle's `ScorpionTankShell` Bezier points drift by an ulp
     from the port's from the eighth step on, while the recorded CRCs
     agree with the port. No change to the port's `calcFlightPath`
     arithmetic (checked against `0x65b030`) or to `BezFwdIterator`
     (`0x7ca930`, SSE `D3DXVec4Transform`) reproduces the oracle, so
     treat that drift as an oracle artefact.
163. `OpenContain::removeFromContain` returns at once when the rider is
     not contained by this container (`ea-OpenContain.cpp:393-411`).
     `GarrisonContain::exitObjectViaDoor` calls it first
     (`ea-GarrisonContain.cpp:1503`), so a stale exit order for a rider
     that is already outside skips `onRemoving`. The rider is not put back
     on the building, is not registered or looked from there again, and
     keeps its hold, weapon bonus and the building's team. The rest of the
     exit still runs. `MSG_EXIT` reaches `aiExit` even for a rider that is
     no longer inside (`ea-GameLogicDispatch.cpp:1002-1028`). In 18-13-02,
     player 3 ordered rebel 408 out of CivilianBunker01 243 at frame 6612
     and again at 6623, after it had left. The port ran the removal again
     and looked from the bunker, adding one looker for players 2-4 on a
     disc of radius 8 cells around cell (46,51). Retail's partition shroud
     rows 43-59 at frame 6624 match the port with that disc taken away.
     The replay's first recorded mismatch moves from 6700 to 7300.
164. `WeaponSet::getAbleToUseWeaponAgainstTarget` tests only the current
     weapon, `m_weapons[m_curWeapon]`, for range; an immobile shooter, a
     weapon spawner or a contained one whose current weapon is out of
     range cannot attack (`ea-WeaponSet.cpp:645-683`). The port always
     tested the primary. `AssistedTargetingUpdate::assistAttack` locks
     the assist weapon (slot 1) before its `aiAttackObject`, so an
     assisting Patriot's attack checks the assist weapon's range. In
     15-07-24, EMP Patriot 442 was asked at frame 6853 to assist on a
     rebel 346 away. The assist weapon's 450 reaches it and the primary's
     range does not. The port's attack therefore failed in
     `cannotPossiblyAttackObject` and 442 stayed idle. Retail fired assist
     missile 598 at 6854, so 442 was no longer free to assist the next
     request, and the next request's objects took different IDs. The
     replay's first recorded mismatch moves from 6900 to 8200.
     Separately, falling `GenericDebris` z drifts by an ulp in the or16
     oracle (576 from 6740, then 584 and 586) while the recorded CRC at
     6800 agrees with the port, so treat that drift as an oracle artefact,
     like the shell drift in note 162.
165. `PhysicsBehavior::onCollide` with the ground (`other == NULL`) passes
     the collision to a contained object's container
     (`ea-PhysicsUpdate.cpp:1179-1187`). A parachute's rider hangs below
     the chute, so its physics lands first: when `WAS_AIRBORNE_LAST_FRAME`
     is set and it is no longer above the terrain
     (`ea-PhysicsUpdate.cpp:846-855`), the rider's `Object::onCollide`
     reaches the chute's. `ParachuteContain::onCollide` then removes the
     rider and kills the chute (`ea-ParachuteContain.cpp:682-696`). Each
     `Object::onCollide` stops when its object has
     `OBJECT_STATUS_NO_COLLISIONS`, and an opened chute with a rider
     clears that flag on both. The port acted only when the chute itself
     landed. In 05-01-50, retail killed LargeParachute 975 at frame 7893
     while the chute was still about 14.8 high; the port kept it falling.
     The replay's first recorded mismatch moves from 7900 to 8100.
166. `AIGroup::queueUpgrade` revalidates each selected member and skips
     one without a production update ("producer must have a production
     update", `ea-AIGroup.cpp`), as well as one that cannot afford, use or
     produce the upgrade, or whose queue is full. The port's
     `MSG_QUEUE_UPGRADE` dispatch handed every member to `queue_upgrade`,
     which then panicked on a member with no production module. 00-31-22
     and the Golden replay reached that after their first recorded
     mismatch.
167. `MSG_GET_REPAIRED` reaches every unit's `aiDoCommand`, not only a
     Chinook's. The subclass runs first (a dozer's player command cancels
     its task), then the base `privateGetRepaired` docks the unit at the
     depot if `canGetRepairedAt` allows it (`ea-AIUpdate.cpp:2744-2745,
     3751-3760`); a jet lands there instead (`JetAIUpdate.cpp:2368-2380`).
     A `RepairDockUpdate` is a dock. It has the `DockUpdate` base update,
     a supply truck's action delay is zero there, and it is neither a
     warehouse nor a center for `canTransferSuppliesAt`
     (`ActionManager.cpp:241-258`). Its first action fixes
     `m_healthToAddPerFrame` as the missing health over
     `TimeForFullHeal`. Each action then heals by that amount, with the
     dock as source, and heals the docker's drone (`findMyDrone`, the
     first of the player's drones it produced) by the drone's maximum.
     The unit is released at full health
     (`ea-RepairDockUpdate.cpp:90-158`). After the exit, the dock machine
     moves the unit to the depot's rally point, if it has one
     (`AIDock.cpp:773-809`). In 12-11-35 at 7656, player 3 sent dozer 120
     (225 HP) to War Factory 150 for repair. Retail docked it and asked
     for a path, and the dozer kept driving its old path while the
     request waited; the port ignored the order, so the dozer's position
     diverged from 7658. The replay's first recorded mismatch moves from
     7700 to 9300. `JetAIUpdate::aiDoCommand`'s check that ignores an
     enter or get-repaired order for the airfield a jet is parked at is
     not ported yet.
168. `OpenContain::onCollide` contains a colliding object only when its
     `getEnterTarget` is this container. `AIUpdateInterface::getEnterTarget`
     (`ea-AIUpdate.cpp:4292-4302`) returns the state machine's goal object
     in `AI_ENTER`, in `AI_GUARD_TUNNEL_NETWORK` and in `AI_GET_REPAIRED`,
     not only in `AI_ENTER`. A tunnel-network guard's return stage is an
     `AIEnterState` that sets the outer machine's goal to the tunnel, so a
     returning guard goes in as soon as it touches the tunnel. It does not
     wait for the enter state to reach the door. The port accepted only
     the enter state. In 00-03-45, Scorpion 1183 was returning to
     GLATunnelNetwork 466. Retail contained it on collision at the end of
     frame 9220. At 9221 its return succeeded, and the idle stage's
     `onEnter` drew its scan delay (`AITNGuard.cpp:676-685`). The port was
     still driving to the door, so it made no draw, and every later draw
     shifted by one. The port has no `AI_GET_REPAIRED` state. The
     replay's first recorded mismatch moves from 9300 to 9400.
169. `Object::getObjectExitInterface` falls back to the contain module
     when no behavior has an update exit interface, and `OpenContain` is
     its own `getContainExitInterface` (`ea-Object.cpp:2559-2582`,
     `OpenContain.h:200`). `MSG_SET_RALLY_POINT` on a tunnel, bunker or
     other container without a production exit therefore stores
     `OpenContain::m_rallyPoint` (`ea-OpenContain.cpp:1509-1513`), and
     `exitObjectViaDoor` appends it after the exit end point that it
     already gives twice (`ea-OpenContain.cpp:1024-1029`). The port's
     rally point lookup knew only the production and parking exits, so it
     dropped such a point, and contained units and spawns leaving by an
     exit path stopped at the end bone. In 05-01-50, player 3 set Tunnel
     Network 547's rally point at frame 7929 and then ordered quad cannons
     552, 574 and 602 out (7958-7997). In retail each one reached the exit
     end and moved on to the rally point, so at 8000 it was waiting for a
     new path and its old one carried it forward with a pivot turn. The
     port braked at the end, and 552 diverged from 8002. The replay's
     first recorded mismatch moves from 8100 to 8200.
170. `AIUpdateInterface::getGoalObject` is the AI state machine's own goal
     (`AIUpdate.h:655`). An attack move's attack keeps its victim on the
     attack move's sub-machine (`m_attackMoveMachine->setGoalObject`,
     `ea-AIStates.cpp:3641-3646`), and `privateAttackMoveToPosition`
     clears the outer machine first (`ea-AIUpdate.cpp:3593`), so the
     outer goal names no victim. `TurretAIAimTurretState::update`'s
     `isPrimaryEnemy` is therefore false. The turret aim fails while no
     controlled weapon is in range (`ea-TurretAI.cpp:997-1020`). The
     pursue state hands the turret its victim on entry, but the turret
     stays still until the victim comes into range. The port took the
     attack move's victim as the goal object. In 18-13-02, Scorpion 633
     went after 350 at frame 7180, and the port's turret began turning
     at once. Retail's turret stayed at 0 until 7214 and then turned one
     step (-0.058178, 100 degrees a second). The Scorpion fired at 7215,
     so missile 752's launch yaw differed by 0.002 radians from 7216
     (the turret angle is not in the object CRC). The replay's first
     recorded mismatch moves from 7300 to 9000, and 12-11-35's from 9300
     to 9700. The same goal feeds the hijacker/collide, crate, minefield
     and rider-validity checks, which now also see no goal during an
     attack move, as retail does.
171. Every `AIAttackState::onEnter` builds a new `AttackStateMachine`
     (`ea-AIStates.cpp:5523`), and its `AIAttackPursueTargetState` and
     `AIAttackApproachTargetState` come from `newInstance`, which takes a
     zeroed pool block (`GameMemory.h:619`, `ea-GameMemory.cpp:1700-1704`).
     Their `AIInternalMoveToState` constructor leaves `m_waitingForPath`
     unset (`ea-AIStateMachine.h:257-265`), so it starts false, also for an
     attack inside a hunt, attack-move or follow path. The approach's first
     `computePath()` (`ea-AIStates.cpp`, `AIAttackApproachTargetState`) then
     asks `requestAttackPath` even while the AI waits for an earlier move's
     path. The port had kept the AI's pending wait for those embedded attacks,
     so in `15-07-24` the hunting tunnel defender 317 skipped its frame-8135
     request, asked at frame 8137 within three frames of its last path, waited
     two seconds with no locomotor goal and stood still while retail kept
     moving. The replay now matches through frame 8500 (first mismatch
     8600, was 8200); the other replays are unchanged.
172. `ChinookAIUpdate::privateAttackObject` and `privateForceAttackObject`
     override the base attack (`ea-ChinookAIUpdate.cpp:1429-1590`). A
     Chinook or Helix without `KINDOF_CAN_ATTACK` ignores the order. For
     an order from a player or a script, it first passes the victim, the
     shot limit and the force to each infantry passenger allowed to fire,
     skipping a disabled portable structure. It then passes them to its rider
     (`private___TellPortableStructureToAttackWithMe`): a Helix's portable
     structure, unless that is hacked, EMPed, subdued or paralysed. It
     does this even when `PassengersAllowedToFire` is off. The base attack
     follows. The port went straight to the base attack. In 366648 at
     4246, player 3 ordered Helix 280 to attack Technical 297. Retail
     passed the order to Gattling Cannon 330, and the new attack state's
     `onEnter` reset the cannon's `m_maxShotCount` from 2147483630 (17
     shots spent) to `NO_MAX_SHOTS_LIMIT` (`ea-AIStates.cpp:5556`). The
     port left it at 2147483630. The replay's first recorded mismatch
     moves from 4300 to 6000. `privateAttackPosition`'s matching
     forwarding is not ported yet.
173. A flung slow death turns the body with
     `physics->setAngles(orientation, 0, 0)` (`ea-SlowDeathBehavior.cpp`
     308-309), not `setOrientation`. `setAngles` sets a whole new transform:
     an identity at the object's position, then `In_Place_Pre_Rotate_X(-0)`,
     `_Y(0)` and `_Z(yaw)` (`ea-PhysicsUpdate.cpp:1082-1093`). Those
     pre-rotations leave a negative zero in the z column when the yaw faces
     backwards (row 0 when its sine is positive, row 1 when negative), and
     the transform CRC sees the sign. The port used `setOrientation`, whose
     cross products keep both zeros positive. In `05-01-50` a tunnel
     defender, 1060, was flung at frame 8199 with a yaw of about -1.85, and
     its row 1, column 2 was `-0` in retail and `+0` in the port. The
     replay's first recorded mismatch moves from 8200 to 8700.
174. `AIUpdateInterface::isAttacking` is the state machine's
     `isInAttackState` (`ea-AIUpdate.cpp:3130-3133`). `AIGuardRetaliateState`
     and `AITunnelNetworkGuardState` ask their own machines
     (`ea-AIStates.cpp:6830-6836, 6967-6973`), but no state of an
     `AIGuardRetaliateMachine` or `AITNGuardMachine` overrides
     `State::isAttack` (`AIGuardRetaliate.h`, `AITNGuard.h`,
     `StateMachine.h:157`). So a retaliating or tunnel guard is never
     attacking, even while its attack aggressor state fires. Only a plain
     `AIGuardMachine`'s inner, outer and attack aggressor states pass on
     their attack's answer (`AIGuard.h:148, 199, 261`). The port counted
     any guard with an attack. `Pathfinder::moveAllies` skips allies that
     are attacking (`ea-AIPathfind.cpp:10171-10181`, the same in the
     community build's disassembly at 0x508786). In 00-03-45 at frame
     9363, quad cannon 1711's path was blocked by its ally, quad cannon
     1990, which was retaliating against Crusader 970. Retail moved 1990
     out of the way, a 28-cell search, and the port left it firing. The
     same answer gates `AAS_IDLE_NOT_WHILE_ATTACKING` in
     `getNextMoodTarget` and a deploy-style unit's `isTryingToAttack`.
     The replay's first recorded mismatch moves from 9400 to 9500;
     the other replays are unchanged.
175. `WeaponSet::chooseBestWeaponForTarget` counts a weapon as not ready
     when the turret carrying its slot is already aiming at the victim
     (`ea-WeaponSet.cpp:872-874`). That is
     `AIUpdateInterface::isWeaponSlotOnTurretAndAimingAtTarget`: the first
     turret with the slot answers `TurretAI::isTryingToAimAtTarget`, in
     its aim state with this victim as its object target
     (`ea-AIUpdate.cpp:735-745`, `ea-TurretAI.cpp:498-505`). Asking
     through `friend_getTurretTarget` while aiming forgets a dead target.
     With every slot on that turret unready, the most damaging one wins
     as the backup, even while it reloads; once the turret fires it is
     not aiming, and a ready weapon wins again. The port skipped the
     turret test. In 00-03-45 at frame 9428 Humvee 1237's idle-mood
     check turned its turret on Quad Cannon 1711. Retail chose the
     reloading missile and held fire; the port chose the gun and fired at
     9430. The replay's first recorded mismatch moves from 9500 to 9900,
     and 05-01-50's from 8700 to 8900.
176. `WeaponSet::chooseBestWeaponForTarget` treats a slot as preferred when
     `victim->isKindOfMulti(preferredAgainst, KINDOFMASK_NONE)`
     (`ea-WeaponSet.cpp:893-904`). That is `BitFlags::testSetAndClear`,
     which needs every bit of the mask (`ea-BitFlags.h:247-261`), so the
     Comanche's `PreferredAgainst = SECONDARY VEHICLE STRUCTURE` missile is
     preferred against nothing. The port took any bit. While the missile
     reloaded, it kept that "preferred" missile instead of the ready cannon.
     In `15-07-24` Comanche 522 fired its missile at combat bike 678 at
     frame 8529, and at 8531 retail fired the 20mm cannon, which the port
     did not. Next, `AIBusyState::update` always returns `STATE_CONTINUE`
     (`ea-AIStateMachine.h:350`), and `AIUpdateInterface::update` moves a
     dead unit into `AI_DEAD` only after the machine has updated
     (`ea-AIUpdate.cpp:1108-1117`). A deploy-style unit killed earlier in
     the frame while it packs, unpacks or aligns its turrets therefore
     stays busy that frame. The port ended the busy state for an
     effectively dead owner and ran its main state. In the same replay
     sentry drone 446 died at frame 8584 while unpacking, and its guard's
     approach asked for an attack path that retail never queued, moving
     the pathfinder queue one slot ahead. The replay's first recorded
     mismatch moves from 8600 to 8800; the other replays are unchanged.
     The next divergence is Patriot missile 1031's transform at frame
     8751, with identical random draws; the or16 oracle has drifted from
     this recording by then, so its transforms are unavailable.
177. A crusher's first touch of a crushee gives it a `DAMAGE_CRUSH` of
     amount 0 "to trigger the minor DamageFX"
     (`ea-PhysicsUpdate.cpp:1490-1499`), through the whole
     `attemptDamage`. Armor leaves it nothing and no health changes, but
     the tail after the `amount > 0` block still runs
     (`ea-ActiveBody.cpp:680-726`): a repulsable object becomes a
     repulsor, and a human player with retaliation mode on sends the idle
     units near the crushee after the crusher with `aiGuardRetaliate`.
     The port only set the repulsor bit, except for a hive structure, so
     nobody retaliated until the crush itself. In `366648` Technical 297
     touched Red Guard 248 at frame 5977 and crushed it at 5979. In retail
     its neighbour, Red Guard 361, retaliated at the touch and turned
     towards the Technical two frames before the port's. The replay's
     first recorded mismatch moves from 6000 to 7100.
178. `ArmorUpgrade::upgradeImplementation` sets `ARMORSET_PLAYER_UPGRADE`
     on the object's body (`ArmorUpgrade.cpp:87-105`,
     `ea-ActiveBody.h:100`), and the next damage takes its armor from the
     set those flags pick (`ea-ActiveBody.cpp:269`). The port parsed the
     module but its upgrade did nothing, so an upgraded unit kept its
     plain armor. In `18-13-02` Raptor 634 had the Countermeasures
     upgrade (`CountermeasuresAirplaneArmor`); at frame 8974 a tunnel
     defender's 50-point `INFANTRY_MISSILE` rocket took 50 health in
     retail and 60 in the port, through `AirplaneArmor`'s 120%. The
     chemical-suit terrain decal the module also sets is drawing only.
     The replay's first recorded mismatch moves from 9000 to 9100; the
     other replays are unchanged. Past that, `AIMoveToState::update`'s
     missile lead takes `delta.length()` inlined
     (`0x5ce91d`-`0x5ce940`), which adds y² and z² before x²; the port
     summed x² first, so at frame 9053 missile 1426's goal was one ulp
     off in x and its heading drifted from frame 9055. With retail's
     order the objects match through frame 9073; missile 1437, diverted
     to countermeasure flare 1441 at frame 9073, still differs from 9074.
179. `AIUpdateInterface::privateAttackFollowWaypointPath` ends by putting
     the command's shot limit on the current weapon, after entering the
     state (`ea-AIUpdate.cpp:3608-3628`), as the other attack commands do.
     A locked machine refuses the clear and the state but still sets the
     limit. `AIFollowWaypointPathState::update` turns a computer's
     waypoint path into an attack-follow one with
     `NO_MAX_SHOTS_LIMIT` when its mood matrix asks for an attack move
     (`ea-AIStates.cpp:4126-4131`), so a limit left by an earlier attack
     is lifted. The port's attack-follow command took no shot limit and
     left the weapon's as it was. In `00-41-30` a script sent rebel 1288
     along a waypoint path at frame 6516, and at 6517 its mood turned
     that into an attack-follow path. In retail, its gun's
     `m_maxShotCount` went from 2147483608 back to 2147483647; the port
     kept 2147483608. The replay's first recorded mismatch moves from
     6600 to 8800.
180. `Pathfinder::moveAllies` reads the cells around each path node on that
     node's own layer (`getCell(node->getLayer(), i, j)`,
     `ea-AIPathfind.cpp:10143`). A unit standing on a bridge deck is
     marked on the bridge layer's cells, so an ally whose path crosses the
     deck tells it to move out of the way there as on the ground. The port
     read only the ground layer's cells, found nobody on a bridge and moved
     no one. In `00-31-22` at frame 7312 Battlemaster 976's attack path ran
     along a bridge past the idle Battlemaster 999. Retail moved 999 aside,
     a 17-cell move-away search, so it started moving at frame 7314; the
     port left it standing. The replay's first recorded mismatch moves from
     7400 to 8000.
181. `xy_collideTest_Rect_Rect` tests each box's corners against the
     other box. Retail's `rectToFourPoints` (`0x51a520`) and
     `testRotatedPointsAgainstRect` (`0x51a460`) store `Cos` as a
     `Real` but multiply `Sin` straight off the x87 stack: `Sin` and
     `Cos` are bare `FSIN` and `FCOS` (`0x8cc040`, `0x8cc050`), whose
     results precision control does not round. So `exs`, `eys` and both
     products with the inverse sine take the unrounded sine. The compiled
     corners also add `exs + eyc + y` and `eys + x + exc` in that order.
     The port rounded the sine first. In `12-11-35` at frame 9627
     Technical 584 trailed Scorpion 683 with one corner 9.4e-5, about one
     ulp, inside the Scorpion's box in the port and just outside in
     retail. The port reported a collision, so 584's `processCollision`
     asked `needToRotate`, a `computePointOnPath` that retail never
     made, and the two units' blocked state drifted from there. The port
     now also logs `needToRotate`'s CRC debug line as retail does. The
     replay's first recorded mismatch moves from 9700 to 11400; the
     other replays are unchanged.
182. `AIGuardAttackAggressorState::onEnter` and
     `AITNGuardAttackAggressorState::onEnter` build their `AIAttackState`
     with `follow` true (`AIGuard.cpp:840`, `AITNGuard.cpp:813`); every
     other attack state, a retaliating guard's included
     (`AIGuardRetaliate.cpp:802`), passes false. With `m_follow` and an
     object victim, `AIAttackApproachTargetState::update` turns any ending
     of the approach into `STATE_CONTINUE` while the attacker can move and
     the victim is not `KINDOF_IMMOBILE`; the ending only clears
     `m_isInitialApproach` (`ea-AIStates.cpp:2759-2774`). So a guard
     answering an aggressor keeps following it, in range or not, and does
     not drop into the aim state from the approach. The port had no
     `m_follow` and let the approach succeed. In `366648` at frame 7074
     Dragon Tank 420, guarding, reached flame range of the attacking quad
     cannon 377; the port's attack entered its aim state, and from frame
     7077 its flame projectiles differ, while retail went on approaching. The replay's first recorded mismatch moves from 7100
     to 8200.
183. Note 102's placement in `AISkirmishPlayer::buildAIBaseDefenseStructure`
     followed the community-built or8 executable, which keeps both `FSIN`
     and `FCOS` on the x87 stack (`0x76f042`, `0x76f07f`-`0x76f0a7`). The
     rng build, whose CRCs track the recordings longest, compiles it
     differently (`0x76c8db`-`0x76c946`): `FSIN`'s result is stored to the
     `Real` `s` (`fstp [esp+0x2c]`) before `FCOS` runs, and only the cosine
     stays extended. So `offset.x*c` and `offset.y*c` take the extended
     cosine, while `offset.y*s` and `offset.x*s` take the rounded sine. In
     `05-01-50` at frame 8706 a script had player 5 place a power plant on
     its right flank. With both values extended the site's y was
     `0x4469D268`; retail's was `0x4469D269`, which only the rounded sine
     gives. The plant appeared at frame 8860 one ulp apart in y. The
     or16 oracle, also community-built, reproduces the port's value, so it
     agrees with the port through frame 8930 while the recording does not.
     Every other base-defense site in that replay keeps its bits, and
     00-03-45, whose site note 102 fixed, still matches past it.
     `05-01-50`'s first recorded mismatch moves from 8900 to 9700, and
     00-31-22's from 8000 to 8500; the other replays are unchanged.
184. The `privateGuard*` handlers return at `!getObject()->isMobile()`
     (`ea-AIUpdate.cpp:4040-4044, 4074-4078, 4094-4098, 4120-4124`), and
     `Object::isMobile` is false for an `IMMOBILE` object and for one
     disabled in any way (`ea-Object.cpp:2902-2911`). The port refused
     only an `IMMOBILE` unit. In `18-13-02` at frame 9059 a generic script
     started team 47's sequential attack script, which group-idles the
     team; its four Crusaders were `DISABLED_UNDERPOWERED`, so the moves
     did nothing, `checkReadyTeams` found the team idle and activated it,
     and at frame 9061 its OnCreate script ordered a guard of the outer
     perimeter. Retail ignored the order; the port started four guards
     and drew eight more random values. Separately, a missile diverted to
     countermeasures sets `m_noDamage` (`ea-MissileAIUpdate.cpp:668`) and
     its `detonate` passes `!m_noDamage` as `inflictDamage`
     (`ea-MissileAIUpdate.cpp:395`), which skips `dealDamageInternal` and
     the delayed damage (`ea-Weapon.cpp:1052-1087`). The port dropped the
     flag, so at frame 9097 three tunnel-defender missiles that hit the
     same flare splashed each other down to 75 health where retail left
     them at 100. The replay's first recorded mismatch moves from 9100 to
     10100.
185. `CountermeasuresBehavior::launchVolley` aims each flare along the
     aircraft's facing in the plane, `Vector2::Normalize`d and then
     `Rotate`d by the flare's angle in the volley's arc. `Normalize`
     multiplies by `WWMath::Inv_Sqrt`, which the community-built executable
     inlines as the fast bit-guess and three Newton steps (`0x65a89e`-
     `0x65a926`, the port's `fast_math::inv_sqrt`), and `Rotate` takes the
     rounded `FCOS` and `FSIN` (`0x65a92d`-`0x65a966`). `vel.scale` also
     multiplies the zero z, so a slow aircraft's negative factor makes it
     -0. The port divided by the length, which for a facing a hair under
     unit length kept it, while `Inv_Sqrt` gives 0x3F7FFFFF and a vector
     one ulp shorter. In `00-41-30` a Raptor launched a three-flare volley
     at frame 8749; the middle flare, 2206, flies straight back, and its
     x position was one ulp lower than retail's from frame 8752. The
     replay's first recorded mismatch moves from 8800 to 10200; the other
     replays are unchanged.
186. The rng build inlines `calcRandomForce` and both of its rotations
     into `ApplyRandomForceNugget::create` (`0x609a38`-`0x609ac5`).
     `Rotate_Z` keeps `FSIN` and `FCOS` on the x87 stack, as the
     out-of-line `Matrix3D` rotations do, but the inlined `Rotate_Y`
     stores its `FSIN` result to the `Real` `s` (`fstp [esp+0x64]`) before
     `FCOS` runs. Its sine products therefore take the rounded sine, and
     only the cosine products stay extended, as in note 183. The
     out-of-line callers keep both values extended: the generic
     `CreateObject` force and `SlowDeathBehavior`'s fling (`0x65afc7`,
     which calls `0x510b30`/`0x60b710`). In `15-07-24` at frame 8813 an
     `ApplyRandomForce` flung Technical chassis wreck 480 with angle
     `0x40998D93`, pitch `0x3FBE3326` and magnitude `0x42C6B54E`. With the
     sine extended, the force's z was `0x42C5FE41`; retail's was
     `0x42C5FE40`, which only the rounded sine gives. From frame 8828 the
     wreck's transform z was one ulp apart. The debris it spawned at 8839
     inherited the offset, and the recorded CRC at 8900 disagreed. The
     same site's force at frame 6731 also changes by an ulp in z; the
     other random forces in the replay keep their bits. `15-07-24`'s first
     recorded mismatch moves from 8900 to 10400; the other replays are
     unchanged.
187. Radius damage skips a victim whose weapon has `NOT_AIRBORNE` in
     `RadiusDamageAffects` when `isSignificantlyAboveTerrain` holds
     (`reference/ea-Weapon.cpp:1375`). That height comes from
     `Object::calculateHeightAboveTerrain`, which measures from the
     object's own layer through `TheTerrainLogic->getLayerHeight`
     (`reference/ea-Object.cpp:2775-2781`). The port measured from the
     ground height map instead, so a unit on a bridge deck high over water
     counted as airborne. In 00-31-22 at frame 8446 RadiationFieldSmall
     1508, left by NapalmMissile 1482, fired its SmallRadiationFieldWeapon
     (5 RADIATION, radius 15, `ALLIES ENEMIES NEUTRALS NOT_AIRBORNE`) at
     Battlemaster 1002. The tank stood on bridge layer 4 at z 46.57 over
     ground height 0. Retail dealt it 2.5, half the damage through
     TankArmor, while the port skipped it. The test now uses the layer
     height, the same one the chase code already used. 00-31-22's first
     recorded mismatch moves from 8500 to 9600; the other replays are
     unchanged.

188. `ActiveBody::attemptDamage` reads its members again after the damage
     modules run: `m_curDamageState` for `onBodyDamageStateChange`, then
     `m_prevHealth` and `m_currentHealth` for the fear-sound draw and the
     death check (`ea-ActiveBody.cpp:610-673`). A regenerating mine hit
     for more than its health loses every virtual mine, and its
     `MinefieldBehavior::onDamage` raises it back to `MIN_HEALTH` through
     `internalChangeHealth` (`ea-MinefieldBehavior.cpp:496-503`), which
     also sets `m_prevHealth` to the zero it had. So the death check sees
     0.1 after 0 and the mine lives on, masked. The port kept the values
     from before the damage modules, so it killed the mine. In `366648` at
     frame 8117 China mines 336 and 337, at 7 and 21.5 health, were hit
     past zero; retail kept both at 0.1 and the port destroyed them. The
     replay's first recorded mismatch moves from 8200 to 9900, and
     12-11-35's from 11400 to 13200; the other replays are unchanged.
189. `Locomotor::moveTowardsPositionTreads` sets `m_brakingFactor =
     slowDownDist/onPathDistToGoal` while braking
     (`ea-Locomotor.cpp:1231-1235`). When a tank stops exactly on its goal,
     both are zero, so the factor becomes NaN and stays NaN on the
     locomotor. The next time the tank brakes outside that branch,
     `-m_brakingFactor*getBraking()` is a NaN acceleration force. Every
     locomotor then clamps it with `if (fabs(accelForce) >
     fabs(maxForceNeeded)) accelForce = maxForceNeeded;`
     (`ea-Locomotor.cpp:1266, 1505, 1696, 1829, 2416, 2577`). That
     compiles to `fcompp` of |maxForceNeeded| against |accelForce| and
     `test ah,0x1`, which also takes the branch when the compare is
     unordered (0x605e23 and, for `moveTowardsPositionOther`, 0x608f26 in
     the community build; the same in the build that tracks the
     recordings). So a NaN force becomes the finite `maxForceNeeded`. The
     port's `>` was false for NaN and kept it, and
     `PhysicsBehavior::applyMotiveForce` added it. Retail's `applyForce`
     would drop a NaN force anyway (`ea-PhysicsUpdate.cpp:324-327`); the
     port now does that too, while still marking the object motive. In
     00-03-45 Scorpion 942, which had stopped on its goal at frame 4334,
     braked at frame 9905. The port moved it to a NaN position, so it
     went off the map and froze. Retail slowed it down. The replay's
     first recorded mismatch moves from 10000 to 11100.
190. `AIUpdateInterface::joinTeam` clears the state machine and only sets
     a state again when the team has another member with an AI
     (`reference/ea-AIUpdate.cpp:2550-2591`). With no such member,
     `StateMachine::clear` leaves `m_currentState` NULL
     (`reference/ea-StateMachine.cpp:351-370`). `updateStateMachine` then
     fails on every call, whether it is sleeping or not
     (`reference/ea-StateMachine.cpp:422-474`). `AIUpdateInterface::update`
     takes any result that is not a sleep as `UPDATE_SLEEP_NONE`
     (`reference/ea-AIUpdate.cpp:1022-1035`), so the AI updates every
     frame until a command sets a state. `isInIdleState` still counts the
     stateless machine as idle (`reference/ea-StateMachine.h:267`), while
     `getCurrentStateID()` is `INVALID_STATE_ID`. The port kept the idle
     state instead. Its `AIIdleState` and turret sleeps backed the AI off
     to 1, 2, 4 and then 8 frames. In 05-01-50 the AI player's
     reinforcement Quad Cannon 1395 joins its team alone at frame 9540.
     Hooks in the rng build show its machine cleared there with no
     `internalSetState` after it, and its AIUpdate returning 1 on every
     frame from 9540 on. Missing one heap entry reordered the sleepy
     updates, and at 9601 dock 179's approach queue advanced three
     dockers instead of two. That added a third `findPositionAround`
     draw, which moved Chinook 503 from 9604 and broke the recorded CRC
     at 9700. The port now has an `AiStateId::Stateless` machine that
     fails before any state update and is idle for `isIdle`. Its first
     recorded mismatch moves from 9700 to 9900; the other replays are
     unchanged.

191. A temporary `AI_MOVE_TO` runs on after its owner dies. Only
     `AIMoveOutOfTheWayState::update` returns `STATE_SUCCESS` for an
     effectively dead owner; `AIMoveToState::update` has no such check
     (`reference/ea-AIStates.cpp:2076-2155, 2177-2182`). The AI's death
     check calls `AIStateMachine::clear` and enters `AI_DEAD`, but `clear`
     leaves the temporary state (`reference/ea-AIUpdate.cpp:1109-1117`,
     `reference/ea-AIStates.cpp:1025-1035`). While that state returns
     `STATE_CONTINUE`, `updateStateMachine` returns before
     `AIDeadState::update` and its `setLocomotorGoalNone` can run
     (`reference/ea-AIStates.cpp:868-881, 1515-1520`). The port ended
     either kind of temporary state for a dead owner. In 18-13-02,
     AmericaJetCargoPlane 1556 was shot down at frame 10012 during a
     temporary move. Its B52Locomotor works when dead, and its
     `JetSlowDeathBehavior` set its turn rate to zero. Retail kept it on
     its path at its damaged speed of 75. The port gave it no goal, so it
     circled toward its maintain position at its least speed of 60. Both
     brake at the same rate from 109, so their positions agreed until the
     plane reached 75 at frame 10064. There retail stopped braking and the
     port braked on, and the transforms differed from frame 10065 until
     the plane was destroyed at 10072. Only the move out of the way now
     ends for the dead. A Chinook killed while it heads off the map
     likewise keeps its temporary move, and keeps `OBJECT_STATUS_RIDER8`:
     `ChinookHeadOffMapState::onExit()` takes no `StateExitType`, so it
     does not override `State::onExit` and never runs
     (`reference/ea-ChinookAIUpdate.cpp:185-189`,
     `reference/ea-StateMachine.h:153`). The Chinook test that expected
     the status to clear now expects it kept. 18-13-02's first recorded mismatch
     moves from 10100 to 12200; the other replays are unchanged.

     The same rule holds for a command that clears the leg: it leaves the
     status set and the locomotor's allow-invalid-position flag on, so
     `AIInternalMoveToState::onEnter` skips `adjustDestination`
     (`reference/community-AIStates.cpp:1667`). In MD_USA02 the
     `IDLE_ALL_UNITS` of the `Lose_END_Start_` script sent four Chinooks parked
     off the map to an adjusted on-map point in the port; retail stops them
     where they are. Stock MD_USA02 (was 15595) and ShockWave MD_USA02 (was
     15568) now match to retail's end. Separately, `AIWanderState::update`
     moves on through `AIInternalMoveToState::computePath`, which calls
     `friend_startingMove` after `requestPath`
     (`reference/community-AIStates.cpp:1606-1615`). The port's wander and
     panic leg only requested the path, so after a temporary `AI_MOVE_TO` the
     old path was destroyed that frame (`reference/ea-AIUpdate.cpp:1042-1066`)
     and the unit stood still. MD_USA04's panicking terrorist 3503 diverged at
     20213; it now matches to 30002.

192. `Object` overrides `Thing::calculateHeightAboveTerrain` and measures
     from its own layer: `pos->z - TheTerrainLogic->getLayerHeight(x, y,
     m_layer)` (`community-Object.cpp:2860-2866`). So
     `isSignificantlyAboveTerrain` (`community-Thing.cpp:338-343`) is false
     for a unit driving on a bridge deck, however high the deck is above
     the ground. `outOfWeaponRangeObject` checks the attack view only for
     a victim that is not significantly above the terrain
     (`community-AIStates.cpp:1140-1143`). It applies the same test in
     `Pathfinder::isViewBlockedByObstacle` (`community-AIPathfind.cpp:5626`),
     and in an object-creation nugget's `SkipIfSignificantlyAirborne`
     (`community-ObjectCreationList.cpp:785`). The port's helper already
     resolved the layer, but those three sites measured from the ground
     height, so a bridge victim counted as airborne and never had its view
     checked. They now use the helper. In 00-31-22, Gattling Cannon 1035
     was firing at Gattling Tank 1571 while the tank drove down a bridge
     toward the bank. At frame 9524 the tank, on its deck, was behind an
     obstacle. Retail's range condition failed, the immobile cannon's
     attack ended, and it went idle (the RNG log shows its `AIIdleState`
     draw where the port drew the shot's damage). The port kept shooting
     until the deck was within 0.64 of the ground, three frames later.
     00-31-22's first recorded mismatch moves from 9600 to 9800; the
     other replays are unchanged.

193. `AIUpdateInterface::destroyPath` clears `m_isAttackPath` along with
     the path (`reference/ea-AIUpdate.cpp:2025-2036`), and the movement
     completed branch of `update` destroys the path the same way
     (`reference/ea-AIUpdate.cpp:1040-1048`). `doPathfind` sets the flag
     again after a successful `computeAttackPath`, which destroys the old
     path first (`reference/ea-AIUpdate.cpp:441-453`). The port's
     `destroy_path` and movement completion kept the flag.
     `AIAttackApproachTargetState::updateInternal` reads it on every update
     to choose whether to stop as soon as the weapon is in range and in
     view (`reference/ea-AIStates.cpp:2673-2701`).
     `privateMoveAwayFromUnit` destroys the unit's path before taking the
     move-away path (`reference/ea-AIUpdate.cpp:3251-3256`). In 366648,
     tunnel defender 2558 was approaching Dragon tank 1235 on an attack
     path. At frame 9895 it was asked to move out of the way while already
     moving away, and the temporary state's exit lost the new path. At
     9896 retail aimed at once, since it was in range and in view, and
     logged its `outOfWeaponRangeObject` check. The port still read an
     attack path, asked for another one and walked on, so the pathfinder
     queue differed from 9897. Both `destroy_path` and movement
     completion now clear the flag, and `doPathfind` sets it again after
     a successful attack path. The first recorded mismatch in 366648
     moves from 9900 to 10000; the other replays are unchanged.

194. `SpecialPowerCreate::onBuildComplete` calls `onSpecialPowerCreation`
     on each of its object's special-power modules, once
     (`GeneralsMD/.../Object/Create/SpecialPowerCreate.cpp:58-73` in the
     community checkout). The `SpecialPowerModule` constructor starts no
     countdown for an object under construction, so with
     `RETAIL_COMPATIBLE_CRC` its `m_availableOnFrame` stays 0
     (`community-SpecialPowerModule.cpp:97-124`). Only
     `onSpecialPowerCreation`'s `startPowerRecharge` makes a built
     superweapon wait its reload time
     (`community-SpecialPowerModule.cpp:209-225, 406-441`). The port's
     `on_build_complete` had this branch, but the module was never given
     the create state that marks `m_needToRunOnBuildComplete`, so the
     branch never ran. Every structure built with a superweapon was ready
     at once, unless a pause had held it back. In 05-01-50 the AI player's
     Particle Cannon Uplink 861 finishes building at frame 9899. At 9900
     the port's `SKIRMISH_SPECIAL_POWER_READY` found it ready
     (`community-ScriptConditions.cpp:1906-1951`), and
     `doSkirmishFireSpecialPowerAtMostCost` drew
     `computeSuperweaponTarget`'s grid direction
     (`community-ScriptActions.cpp:4225-4295`,
     `community-AIPlayer.cpp:1174-1240`). Retail's RNG log has no such
     draw, so every later draw moved by one. `SpecialPowerCreate` now
     takes the create state. The placement census counts its 52 modules
     as ported, not unported. The first recorded mismatch moves from 9900
     to 10900 in 05-01-50, from 11100 to 11700 in 00-03-45, and from
     10200 to 12500 in 00-41-30. The other replays are unchanged.

195. `Pathfinder::findGroundPath` measures each neighbour's width on the
     neighbour's own layer: `clearCellForDiameter(crusher, x, y,
     newCell->getLayer(), pathDiameter)`
     (`reference/community-AIPathfind.cpp:3496`,
     `reference/ea-AIPathfind.cpp:7232`). The port passed the parent
     cell's layer. That made no difference on one layer, but a step from a
     bridge's layer to a ground cell outside the deck's footprint was
     measured on the deck's cells, where retail reads the ground's,
     including the bridge-impassable ground under the deck. In 00-31-22,
     frame 9009's group ground path (`AIGroup::friend_moveVehicleToPos`)
     left the layer-4 bridge at (1550.5, 1250.5) in retail and at
     (1550.5, 1270.5) in the port. `friend_moveVehicleToPos` offsets each
     column goal by 10 along the corner normal of the neighbouring nodes,
     so Gattling Tank 1345's goal turned by about 0.0006 rad, and the quick
     path it took there at update 9739 gave it a different transform from
     CRC frame 9740. 00-31-22's first recorded mismatch moves from 9800 to
     9900; the other replays are unchanged.

196. A docking unit that is deleted gives up its dock. `~AIUpdateInterface`
     halts the AI machine before deleting it, so the current state's
     `onExit` does not run (`reference/ea-AIUpdate.cpp:640-661`,
     `StateMachine::halt` in `Common/StateMachine.cpp:755-765` of the EA
     checkout). Deleting the states runs `~AIDockState`, which halts a
     live dock machine, and `AIDockMachine::halt` calls `cancelDock` on
     its dock (`GameLogic/AI/AIStates.cpp:6030-6036` and
     `GameLogic/AI/AIDock.cpp:70-86`). `cancelDock` frees the unit's
     approach place and, if it was the active docker, the dock
     (`reference/ea-DockUpdate.cpp:380-408`). The port released the dock
     only when the AI's death check or another command exited the dock
     state. In 366648, GLA worker 388 was waiting at supply dock 214's
     first approach place when it was killed, and its slow death removed
     it at frame 9477 before its AI ran again. `DockUpdate::update` then
     made the deleted worker the dock's active docker, so worker 4127,
     which reached the second place at frame 9997, never got clearance
     (`reference/ea-DockUpdate.cpp:415-428`). In retail it was let in and
     asked for its path at frame 9998, the extra pathfind request that
     moved the queue head from frame 9999. `process_destroy_list` now
     cancels the dock of an object deleted in its dock state. The first
     recorded mismatch in 366648 moves from 10000 to 10100; the other
     replays are unchanged.

197. `AIAttackState::update` tells an object attack from a position
     attack by `m_isAttackingObject`, not by its goal. An object attack
     whose machine goal is null finds no victim, calls
     `notifyVictimIsDead` and succeeds
     (`reference/ea-AIStates.cpp:5594-5602`). `AIHuntState::update` hands
     its `AIAttackThenIdleStateMachine` the scan's victim, null when the
     scan finds no one (`reference/ea-AIStates.cpp:7154-7232`), so the
     hunt's attack ends on that update. The sub-machine goes to its idle
     state, and `AIIdleState::onEnter` draws its sleep offset
     (`reference/ea-AIStates.cpp:1328`). The port took an attack with no
     goal for a position attack, so the hunt's attack went on aiming at no
     one, without the draw. Only an object attack records its victim's
     team on entering (`reference/ea-AIStates.cpp:5529-5539`), and one
     entered without a live victim fails at once, so the port now uses
     that team to mark an object attack. In 15-07-24, Tank Hunter 765 was
     hunting Tunnel Network 218 and died at frame 10364. At 10365 its scan
     found no one, since a dead unit cannot attack. Retail's update-order
     and idle-entry log shows the hunt machine's idle draw for 765 before
     its AI's death check, and the port's RNG was one draw short from
     there on. The first recorded mismatch in 15-07-24 moves from 10400 to
     12200; the other replays are unchanged.

198. `CommandButtonHuntUpdate`'s weapon, special-power and enter hunts
     ask `AIUpdateInterface::isIdle` before they act
     (`reference/community-CommandButtonHuntUpdate.cpp:183, 200, 229`).
     That is true when the machine's current state is `AI_IDLE`
     (`reference/community-AIUpdate.cpp:3124-3132`). `getCurrentStateID`
     and `isInIdleState` read `m_currentState` only
     (`reference/community-StateMachine.h:255-256`); a temporary state is
     held apart in `m_temporaryState` (`AIStateMachine.h:161, 182` in the
     community checkout). So a unit whose move out of the way still runs
     over its idle state counts as idle. The port's hunts used a helper
     that also required no temporary state. In 00-31-22 at frame 9883 a
     script told team 48 to hunt with its capture button. Red Guard 1003
     was moving out of the way, a temporary state due to end at frame
     10182. `setCommandButton`'s `aiIdle` leaves a temporary state in place
     (`reference/community-CommandButtonHuntUpdate.cpp:135`). Retail then
     found the unit idle, scanned, and started its ability on a target,
     whose `aiIdle` drew a second `AIIdleState::onEnter` offset
     (`AIStates.cpp:1333`). The port skipped the scan, so every later draw
     moved by one. An `AIIdleState::onEnter` hook in the rng oracle logged
     both of 1003's entries in that frame, each through
     `AIUpdateInterface::privateIdle`. The hunts now use the AI's
     `isIdle`. 00-31-22's first recorded mismatch moves from 9900 to
     11300; the other replays are unchanged.

199. Note 152 followed the or16 velocity oracle and normalized
     `Locomotor::fixInvalidPosition`'s correction by multiplying by the
     length's reciprocal. The rng build, whose CRCs track the recordings
     longest, compiles the function differently (`0x6051de`-`0x6052f7`).
     The correction is `getMass() * dx` times `0.2`, the folded `/ 5`.
     The inlined `Coord3D::normalize` divides each component by the
     length (`fdiv st,st(1)`, `0x605251`-`0x605265`), the dot adds the y
     product first, and each push component is `getMass() * normalized *
     root`, where the port took `normalized * (root * mass)`. Both the
     division and that product order change the last bit. Note 152's Kana
     push at frame 7161, `41FEA41E`, comes from the division only with
     retail's product order. The port's old division used the other order
     and gave `41FEA41D`, so the reciprocal looked right. In 366648 at
     frame 10074, fire wall segment 4657 stood one cell into invalid
     ground in x and three in y while drifting in at velocity
     (`BF4FFC28`, `3E8CE28C`). Retail's push was (`BF820B52`,
     `C04310FC`); the reciprocal gave (`BF820B72`, `C043112B`). Positions
     agreed until the hidden velocity difference rounded x one ulp lower
     at frame 10086, as the rng oracle's per-frame object CRC shows. An
     unordered dot now also takes the push, as the compiled `test ah,0x1`
     does. 366648's first recorded mismatch moves from 10100 to 11600,
     and Kana still matches to its end; the other replays are unchanged.

200. `StateMachine::isInAttackState` is `m_currentState ?
     m_currentState->isAttack() : true` (`reference/ea-StateMachine.h:268`):
     a machine with no current state counts as attacking, just as
     `isInIdleState` counts it idle. `AIUpdateInterface::isAttacking` asks
     it (`reference/ea-AIUpdate.cpp:3130-3133`), and `Pathfinder::moveAllies`
     leaves an attacking ally where it is
     (`reference/ea-AIPathfind.cpp:10112-10180`). The port's
     `is_in_attack_state` was false for a stateless machine. In 05-01-50,
     quad cannon 1395 joined its team alone and was left without a state
     (note 190). At frame 10804, ally 1486's new path was blocked by an
     ally and ran through 1395's cell, and the port told 1395 to move out
     of the way. Retail left it where it was: its transform stayed the
     same while the port's quad cannon drove off. 1395's moving goal then
     changed the later searches of that frame, so the frame's pathfinder
     cell count was 1915 in the port against retail's 1892 (rng oracle,
     every frame). A stateless machine (or one not made yet) now counts as
     attacking, which also applies to `getNextMoodTarget`'s
     `AAS_Idle_Not_While_Attacking` check and `DeployStyleAIUpdate`'s
     `isInAttackState`. 05-01-50's first recorded mismatch moves from
     10900 to 11400; the other replays are unchanged.

201. `Team::updateState` sets a new team's destroyed threshold as
     `m_destroyThreshold = m_curUnits - (m_curUnits *
     pInfo->m_destroyedThreshold)` (`reference/ea-Team.cpp:1830`,
     `reference/community-Team.cpp:1828`). The `Int` minus the `Real`
     product is a `Real`, truncated only as it is stored in the `Int`. The
     port truncated the product first and subtracted it from the count, so
     a fractional product raised the threshold by one: for two units at
     0.75, retail's `(Int)0.5` is 0 and the port's `2 - (Int)1.5` was 1, so
     `teamOnDestroyedScript` ran when the first of the two died, not the
     last. In 00-31-22, China's "3RD Wave Tanks F" team (two units,
     threshold 0.75) lost a tank at frame 11213. Its destroyed script,
     the subroutine `China CT - Buildable3`, cleared `_CT1_EXISTS3`, and at
     11234 the AI player found `China CT - Air 1` a good idea and drew
     `selectTeamToBuild`'s choice (`AIPlayer.cpp:1736`). Retail's RNG log
     has that draw at 11294 instead, and its object CRCs matched the
     port's on every frame from 11200 to 11305 (rng oracle), so only the
     script's timing differed. The threshold is now the truncated
     difference. 00-31-22's first recorded mismatch moves from 11300 to
     14500; the other replays are unchanged.

202. `HelicopterSlowDeathBehavior::update` pushes a falling helicopter
     along its spiral with `Cos(m_forwardAngle) * m_forwardSpeed` and
     `Sin(m_forwardAngle) * m_forwardSpeed`
     (`reference/community-HelicopterSlowDeathUpdate.cpp:357-361`). In the
     rng build `Cos` and `Sin` are `fld; fcos; ret` and `fld; fsin; ret`
     (`0x8c89d0`, `0x8c89c0`), and the caller multiplies each result by
     `m_forwardSpeed` on the stack before it stores the force
     (`0x65bef7`-`0x65bf21`). The product therefore takes the unrounded
     extended cosine and sine. The port rounded both to `Real` first, so
     the push differed by an ulp on many frames. In 05-01-50, Comanche 1291
     was shot down at frame 11233; its x push at 11234 was `C0E6954F` in
     the port against `C0E6954E`. The hidden velocity difference moved its
     x one ulp off retail's at frame 11380, which the rng oracle's
     per-frame object CRC shows (a brute force of the transform hash
     gives retail's x as `44E22DA5`). The RNG logs matched through 11405.
     05-01-50's first recorded mismatch moves from 11400 to 12600; the
     other replays are unchanged.

203. `ActionManager::canEnterObject` asks `isObjectShroudedForAction`
     right after its dead-goal check: a human player's unit, asked by
     anything but a script, cannot enter a goal that is fogged or worse for
     its player (`Common/RTS/ActionManager.cpp:100-125, 544` in the EA
     checkout). An object on no partition cell, such as one off the map,
     is shrouded (`PartitionManager.cpp:1621-1623` in the community
     checkout). `AIEnterState::onEnter` and `update` ask it with the unit's
     last command source (`reference/ea-AIStates.cpp:6229, 6312`),
     `privateEnter` with the command's, and the guard's enter search with
     `CMD_FROM_AI`. `canHijackVehicle`, `canConvertObjectToCarBomb` and
     `canSabotageBuilding` ask it too (`ActionManager.cpp:833, 868, 930`),
     which `CommandButtonHuntUpdate`'s scan calls with `CMD_FROM_AI`, so a
     human's hunt passes over a fogged target to one it can see. The port
     left the check out of every enter and of those three. In 366648,
     tunnel defender 9029 of the human player Prodigy was walking into
     Battle Bus 6168 while the bus sat in a tunnel network. At frame 11599
     the bus came out of a far tunnel at (1117, 74), in Prodigy's fog.
     Retail's enter failed there and the defender went idle, drawing
     `AIIdleState::onEnter`'s sleep offset; the port kept walking, one draw
     short. Tests whose objects clear no shroud, or stand off the map, now
     reveal the map for the human or widen it. 366648 now matches to its
     end, 134 checks, where its first recorded mismatch was 11600, and
     Golden's moves from 14200 to 14800; the other replays are unchanged.

204. `AIUpdateInterface::doPathfind` looks up its requested victim and
     calls `computeAttackPath(pathfinder, victim, &m_requestedDestination)`
     (`reference/ea-AIUpdate.cpp:441-446`). When the victim has gone the
     pointer is null, but the position is not, so `computeAttackPath`
     returns false only when both are missing (`:1815-1819`). Otherwise it
     checks the position's range and view, then searches for a place in
     range of it, at the ground layer's height (`:1853-1866, 1924-1927`).
     The port gave up on any attack path whose requested victim no longer
     resolved, so `doPathfind` fell back to an ordinary path onto the
     position. In 00-03-45 at frame 11673, Scorpions 507, 715 and 964 had
     attack paths queued for GLA arms dealer 299, which had become rebuild
     hole 3110. Retail's three position attack searches took 1028 cells,
     where the port's ordinary paths took 2425 (the decoded
     `m_cumulativeCellsAllocated` of the rng oracle, every frame). The
     queue head and tail agreed, and the Scorpions' transforms differed
     from frame 11675. A gone victim now takes the position's attack
     search. 00-03-45's first recorded mismatch moves from 11700 to 12300;
     the other replays are unchanged.

205. A temporary `AI_MOVE_TO` that the mood matrix has turned into an
     attack move also runs on after its owner dies. `AIMoveToState::update`
     calls `aiAttackMoveToPosition` and then `AIInternalMoveToState::update`,
     and neither checks for a dead owner (`reference/ea-AIStates.cpp:
     2076-2139, 1767-1803`). Note 191 removed the port's dead check from the
     plain temporary move, but the branch for a move that has become an
     attack move still ended it. In 15-07-24, aggressive Tank Hunter 709
     was on such a move, with `AI_ATTACK_MOVE_TO` its current state, when
     delayed damage killed it at frame 12134. At 12135 its AI ran the
     temporary move before the death check entered `AI_DEAD`. Retail kept
     the temporary state, which returns `STATE_CONTINUE`, so
     `AIDeadState::update` and its infantry slowdown (`scrubVelocity2D` to
     0.8 of its speed, `reference/ea-AIStates.cpp:1515-1540`) never ran.
     The port ended the move, and its dead state slowed the body from
     12136. A search of the transform hash matched retail's frame 12137
     only with the undamped velocity: x `4480A15D`, y `4522B493` and the
     ground height `428177D3`. The first object difference was 709's
     transform at 12137 (rng oracle, every frame), and the port matches
     through 12205 with the fix. 15-07-24's first recorded mismatch moves
     from 12200 to 13800; the other replays are unchanged.

206. `WeaponSet::getAbleToUseWeaponAgainstTarget` skips a hero's
     `DAMAGE_KILLPILOT` weapon only while `m_curWeapon` is the primary
     and no slot was named: "Surgical fix so Jarmen Kell doesn't get a
     targeting cursor on enemy vehicles unless he is in snipe mode"
     (`reference/ea-WeaponSet.cpp:729-733`). In snipe mode the kill-pilot
     weapon is current and counts. The port skipped it for any hero,
     whatever weapon was current. The same loop checks only the current
     weapon when the set is locked (`isCurWeaponLocked`,
     `reference/ea-WeaponSet.cpp:706-720`); the port always checked every
     slot. In 18-13-02, Jarmen Kell 2270 was sniping Scorpion 1839 on a
     player's order, with his kill-pilot weapon locked as current. At
     frame 12197 he asked for a new attack path, which came back empty. At
     12198 his approach ended with success and his aim state's
     `cannotPossiblyAttackObject` asked `getAbleToAttackSpecificObject`.
     Retail found the attack possible and kept him attacking. The port
     found no weapon, ended the attack and entered idle, drawing an extra
     `AIIdleState::onEnter` offset: an `AIIdleState::onEnter` hook in the
     rng oracle logged idle entries at 12198 for missile 2428 and for 290,
     but none for 2270. Both checks now follow retail. The first recorded
     mismatch moves from 12200 to 13200 in 18-13-02, from 12600 to 13200
     in 05-01-50 and from 13200 to 16700 in 12-11-35; the other replays
     are unchanged.

207. `DumbProjectileBehavior::calcFlightPath` measures the shot with an
     inlined `targetVector.Length()`. The rng build sums it as
     (y² + z²) + x² (`0x659281`-`0x6592b4`), where the port took
     `Coord3D::length`'s x² + y² + z². The normalize that follows already
     sums z² + y² + x², and only its x and y are used. The distance scales
     both inner control points, so a one-ulp difference moves the curve.
     In 00-41-30, Scorpion 2803 fired `ScorpionTankShell` 2886 at frame
     12408. Retail's distance was `431E874F`, and the port's was
     `431E8750`. A cave in the rng build logged the shell's matrix at its
     per-frame object CRC (hook `0x52b29d`). Its first flight path point
     had y `4487F22A` in retail and `4487F229` in the port, and later
     points stayed one or two ulps apart in y. The direction to that point
     sets the shell's orientation, so its matrix differed from its first
     update at 12409. The poison field it left at 12419 then stood
     elsewhere. With retail's order, the port's matrices match the logged
     ones from 12409 through 12418. 00-41-30's first recorded mismatch
     moves from 12500 to 12900; the other replays are unchanged.
     `BezierSegment::getApproximateLength` (`0x7b2660`) also sums its
     lengths z² + y² + x². It only sets the number of segments through
     `ceil`, and it is not changed here.

208. A unit guarding a tunnel network comes out for what its tunnel's own
     weapon attacks, and it leaves in a hurry. `AITNGuardMachine::
     lookForInnerTarget` takes `currentTunnel->getAI()->getGoalObject()`.
     For an armed tunnel attacking, that is its victim, which the port
     keeps in its attack state, not in the machine's goal, so the port
     read it as `machine_goal_object`. `AITNGuardIdleState::update` then
     calls `exitObjectInAHurry`, not `exitObjectViaDoor`
     (OpenContain.cpp:1060-1136). It does the same start: remove, door
     countdown, start bone, orientation, layer, pathfind map, the idle
     vehicle container, `ignoreObstacle(NULL)`, a second of ignored
     collisions and `adjustToPossibleDestination`. But it has no physics
     allowToFall toggle. Its path is [end bone, adjusted end] plus the
     rally point, not [end, end]. And it gives the path to `doQuickExit`
     (AIUpdate.cpp:3875-3888). That sets the goal path and the temporary
     state `AI_FOLLOW_EXITPRODUCTION_PATH` for 10 seconds, and the
     guard state stays current. `AIStateMachine::updateStateMachine` runs
     the temporary state first and returns while it continues, so the
     guard does not update until the path is done or the time runs out.
     The port now keeps that `AIFollowPathState` in `TemporaryState::
     follow`. In 00-03-45, Scorpions sat in tunnel 378 while it shot at
     1236. Retail logged a `requestPath` for 1290 at frame 12241, and the
     units came out one by one from that frame. The port first differed
     at 12242, in 1290's transform. With the goal read, it came out, but
     with the door's [end, end] path. Retail searched 2770 cells at 12242
     and the port 2731, and a brute force of 1290's transform CRC at
     12243 gave retail's yaw as -2.4609, turning the other way. Retail's
     first path point was (4055, 1305), the end bone, and the port's was
     (4055, 1295). With the hurried exit, the port's per-frame CRCs match
     retail's from 12200 through 12306, and each frame's RNG draw count
     matches. 00-03-45's first recorded mismatch moves from 12300 to
     12500; the other replays are unchanged.

209. `Locomotor::locoUpdate_moveTowardsPosition` sets `IS_BRAKING` when
     the straight distance to the goal is more than twice the on-path
     distance, and only then takes its blocked branch, whose
     `rotateObjAroundLocoPivot` reads the flag: a braking locomotor turns
     in place, not around its pivot
     (`reference/ea-Locomotor.cpp:1004-1059, 2145`). The port's blocked
     branch passed a copy of the locomotor taken before the distance
     check, so a blocked unit that had just started braking still swung
     around its pivot and moved. In 00-41-30, Listening Outpost 2869 was
     blocked 15.7 from its goal with 0.49 left on its path at frame
     12847. Retail turned it where it stood; the port pivoted it, and its
     transform (with those of the three Tank Hunters inside) differed in
     the rng oracle's per-frame object CRCs from frame 12848, the RNG
     logs and debug lines still matching. Forcing an in-place turn there
     gave retail's transform CRC, and with the fix the port matches the
     oracle on every frame from 12800 to 12905. The blocked branch now
     reads the locomotor after the check. 00-41-30's first recorded
     mismatch moves from 12900 to 14500; the other replays are unchanged.

210. `AIAttackFireWeaponState::onExit` cancels a pre-attack only while
     the current weapon's `getStatus()` is still `PRE_ATTACK`
     (`reference/ea-AIStates.cpp:5320-5336`), the bayonet case of a target
     that leaves range before the shot. `getStatus` is `PRE_ATTACK` while
     the frame is before `m_whenPreAttackFinished`, or while the stored
     status still is; a shot sets it to between shots or reloading
     (`reference/ea-Weapon.cpp:2700-2776`). The port zeroed any nonzero
     `pre_attack_finished_frame` on the exit, so a weapon that had just
     fired lost the frame its pre-attack finished, which the object CRC's
     weapon line carries. In 05-01-50 a SCUD launcher's
     `DEMO_SCUDLauncherGunExplosivePlusOne` fired at frame 13123 as its
     pre-attack finished; retail's weapon line at 13124 keeps
     `m_whenPreAttackFinished 13123` where the port's had 0 (rng oracle,
     every frame from 13100). The exit, and a turret's fire-state exit,
     now ask the weapon's status at the current frame. The first recorded
     mismatch moves from 13200 to 14500 in 05-01-50, from 14500 to 15100
     in 00-41-30 and from 16700 to 17000 in 12-11-35; the other replays
     are unchanged.

211. `cancelTask` asks nothing of the task it cancels. Both
     `WorkerAIUpdate::cancelTask` and `DozerAIUpdate::cancelTask` call
     `internalCancelTask`, which clears the task and stops the unit (a
     worker moves to its own position, a dozer idles), then reset the
     dozer machine (`reference/ea-WorkerAIUpdate.cpp:697-706, 774-801`,
     `reference/ea-DozerAIUpdate.cpp:2040-2049, 2117-2141`). When another
     dozer becomes a repair target's sole healer,
     `DozerActionMoveToActionPosState::update` completes the task with
     `internalTaskComplete` and returns to picking
     (`reference/ea-DozerAIUpdate.cpp:296-317`). On the next update the
     current task's target is gone: `WorkerAIUpdate::update` and
     `DozerAIUpdate::update` find that `canRepairObject` refuses a null
     target and cancel the task, and `DozerActionPickActionPosState::update`
     would cancel it too (`reference/ea-WorkerAIUpdate.cpp:284-299`,
     `reference/ea-DozerAIUpdate.cpp:154-187, 1600-1617`). The port's
     cancel did nothing once the task's data was cleared, so the unit
     stayed picking a task it no longer had, with no stop order. In
     18-13-02, GLA worker 426 was moving to repair structure 244 when
     another repairer took it at frame 13180. At 13181 retail's worker
     cancelled the task and asked for a path to its own position. The
     retail log shows the `requestPath` after its locomotor update, and the
     pathfinder queue had one request more than the port's at 13182 (rng
     oracle, every frame). The repair check, the pick state and a player's
     command now cancel the current task in full. 18-13-02's first
     recorded mismatch moves from 13200 to 15100; the other replays are
     unchanged.

212. `JetAIUpdate::update` sets `m_attackersMissExpireFrame` to
     `AttackersMissPersistTime` past every frame the jet has
     `OBJECT_STATUS_IS_ATTACKING`, and clears it once that has passed
     (`reference/ea-JetAIUpdate.cpp:1974-1988`). Until then
     `getSneakyTargetingOffset` gives `SneakyOffsetWhenAttacking` along
     the jet's facing in the plane (`reference/ea-JetAIUpdate.cpp:2081-2100`).
     `WeaponTemplate::fireWeaponTemplate` shoots such a victim as a
     position, its own plus the offset, with no victim object
     (`reference/ea-Weapon.cpp:826-840`), and
     `shouldProjectileCollideWith` never lets a projectile hit it
     (`reference/ea-Weapon.cpp:726-732`). The port had neither the frame
     nor the offset. In 15-07-24 at frame 13745 a Patriot battery fired
     PatriotMissileEMP 2477 at AmericaJetAurora 2351 while the Aurora was
     attacking. Retail's shot had no victim, so `fireWeaponTemplate`
     never reported the missile to the Aurora's countermeasures. The port
     did, and `reportMissileForCountermeasures` drew its evasion roll
     (`reference/ea-CountermeasuresBehavior.cpp:126`), one draw retail's
     RNG log does not have. The port's missile also flew at the Aurora
     rather than at the offset point, so its transform differed from
     13746 and every later draw moved by one. The jet now keeps the frame and the data's
     offset, `fire_template` shoots its offset position with no victim,
     and the collide check passes over it. 15-07-24's first recorded
     mismatch moves from 13800 to 14900; the other replays are unchanged.

213. `OpenContain::update` forgets who entered, then compares the
     drawable's model condition with the one it last saw
     (`monitorConditionChanges`) and only then counts its door down
     (`reference/ea-OpenContain.cpp:200-218`). `exitObjectViaDoor` sets
     `DOOR_1_OPENING` and the countdown to `DoorOpenTime`
     (`reference/ea-OpenContain.cpp:939-955`). With a one-frame door, the
     next update sees `DOOR_1_OPENING`, redeploys the riders still inside
     to the fire points again (`redeployOccupants`, last in first), and
     closes the door; the update after sees `DOOR_1_CLOSING` and redeploys
     once more. The port's `TransportContain::update` counted the door down
     before the comparison, so it saw `DOOR_1_CLOSING` before and after a
     second exit and never redeployed. In 00-31-22 a Troop Crawler let a
     second Mini-Gunner, 3777, out at frame 14421. Retail moved each of the
     six still inside to the next fire point: from the CRC frame 14422
     transform hashes, 3775 took 3777's old position and 3770-3774 each
     took the next rider's. The port left them in place. The comparison
     now comes before the door. 00-31-22's first recorded mismatch moves
     from 14500 to 15500 and 00-03-45's from 12500 to 13100; the other
     replays are unchanged.

214. `doTeamStop`, `doTeamStartSequentialScript` and
     `doTeamIdleForFramecount` build a group from the team and idle it
     with `AIGroup::groupIdle(CMD_FROM_SCRIPT)` (`ScriptActions.cpp:4568-4576`,
     `:4783-4790` and `:4888-4897` in the EA checkout). Besides `aiIdle` on
     each member, `groupIdle` stops the riders of a member with no AI and
     always tells a spawner's slaves to go idle (`orderSlavesToGoIdle`,
     `AIGroup.cpp:2051-2106`, `SpawnBehavior.cpp:362-376`). Each idle enters
     `AIIdleState`, which draws its countdown offset
     (`AIStates.cpp:1335`). The port idled only the team's members. In
     05-01-50 a script stopped the angry mob nexus 2252's team and then
     started its sequential script at frame 14403. Retail idled the ten
     members, 2253-2262, four times each: the idle-hook oracle logs 40
     idles, and the rng oracle shows 61 draws in that frame. The port idled
     them twice each and drew 41, so the seed diverged from frame 14404
     even though every object still matched. The three actions now go
     through `group_idle`. 05-01-50's first recorded mismatch moves from
     14500 to 14600; the other replays are unchanged.

215. `MobMemberSlavedUpdate::update`'s catch-up branch compares the
     member's goal with its moving nexus's through
     `AIUpdateInterface::getGoalPosition`, which is the state machine's
     goal position (`reference/ea-MobMemberSlavedUpdate.cpp:227-241`,
     `reference/ea-AIUpdate.h:656`). Only a member whose goal is more than
     five cells from the nexus's is sent to the nexus's goal. The port
     read `Pathfinder::goalPosition`, the middle of the pathfinder's goal
     cell, for both. In 00-03-45 at frame 13053, rock-throwing mob member
     3429 lagged behind its moving nexus while it moved out of the way
     toward (2195, 985), 10 from the nexus's goal (2195, 995). Retail left
     it to its move. The port found no goal cell for the member, measured
     from the origin, and sent it to the nexus's goal, which queued a path
     retail never asked for: the pathfinder queue's head and tail were
     one ahead at the frame 13054 CRC while the objects and RNG still
     matched (rng oracle, every frame). Both goals are now the machine's.
     00-03-45's first recorded mismatch moves from 13100 to 13300.

216. `SpecialPowerModule::triggerSpecialPower` calls `createViewObject`
     before `startPowerRecharge` (`reference/ea-SpecialPowerModule.cpp:
     474-520`). That makes `TheGlobalData->m_specialPowerViewObjectName`
     (GameData.ini's `SpecialPowerViewObject`, `SuperweaponPing`) on the
     player's default team. It then sets its `DeletionUpdate` lifetime with
     `setLifetimeRange(duration, duration)`, which makes the second of two
     draws. `OCLSpecialPower::doSpecialPowerAtLocation` triggers through the
     base before it creates its list (`reference/ea-OCLSpecialPower.cpp:
     153-247`). The port parsed the name, but only tests published it to
     the logic crate, so no replay ever made the ping. In 15-07-24 at frame
     14877, an AI's `doSkirmishFireSpecialPowerAtMostCost` fired an A-10
     strike. Retail first made `SuperweaponPing` 3066 and drew its two
     lifetime values (300, then 900). The port went straight to the jets,
     so every later id and the seed were off by one object and two draws.
     `load_game_data` now publishes the parsed name, as the engine's global
     data does for any host, so replays and scenarios make the view object
     whenever a power's `ViewObjectRange` and `ViewObjectDuration` are both
     nonzero. The ping's id, transform and draws match the rng oracle, and
     the summary lines and seed match from 14801 to 14904. 15-07-24's first
     recorded mismatch moves from 14900 to 15400, and 12-11-35's from 17000
     to 19800. The other replays are unchanged.

217. `MobMemberSlavedUpdate::update` remembers its nexus's current
     victim as `m_primaryVictimID` and forgets it only when the nexus
     idles; a member that is not self-tasking and has no victim of its own
     attacks that remembered victim with `aiAttackObject(primaryVictim,
     999, CMD_FROM_AI)` (`reference/ea-MobMemberSlavedUpdate.cpp:198-207,
     312-317, 334-345`). The port kept no primary victim, so the member
     stayed idle and its weapon kept its old maximum shots. In 00-03-45 the
     rock-throwing mob around nexus 3427 lost its own targets while the
     nexus still had one; at frame 13278 retail's members' weapon CRC lines
     carried the 999-shot attack (rng oracle, every frame) and the port's
     did not. The member module now keeps the victim. Then
     `SpawnBehavior::computeAggregateStates` set the nexus to its members'
     average health through `ActiveBody::setInitialHealth`, whose
     `initialPercent/100.0f` (`reference/ea-ActiveBody.cpp:879-891`)
     retail computes as a multiply by the rounded reciprocal `0.01f`: at
     frame 13297 the 99999-health nexus at 98% was 0x47BF6782 in retail and
     0x47BF6783 with the port's quotient. The factor is now `percent *
     0.01`. Every object and weapon CRC line then matches the oracle
     through frame 13304, its last. 00-03-45's first recorded mismatch
     moves from 13300 to 13500; 00-31-22 and 00-41-30 are unchanged, and
     the other seven replays were not yet compared.

218. `AIUpdateInterface::privateAttackObject` sets the command's shot
     limit on the current weapon once `AI_ATTACK_OBJECT` is set
     (`ea-AIUpdate.cpp:3438-3441`), whether or not `AIAttackState::onEnter`
     got that far. When `chooseBestWeaponForTarget` finds no weapon that
     can hurt the victim, `onEnter` returns `STATE_FAILURE` before its own
     reset (`ea-AIStates.cpp:5549-5556`), and the primary stays current.
     Its limit is still lifted to `NO_MAX_SHOTS_LIMIT`. The port set the
     limit only for orders with an explicit one, so a plain
     `aiAttackObject` whose attack failed on entry left the old limit in
     place. In 18-13-02 at frame 15045, Jarmen Kell 2270's mood picked
     Crusader 3371. His `SNIPER` rifle does no damage to it, and his
     pilot-killing slot does not accept the AI source. Retail logs the
     attack and lifts the rifle's `m_maxShotCount` from 2147483646 to
     2147483647; the port kept 2147483646 from frame 15046. The objects
     now match through frame 15085. There, the port's `SlavedUpdate`
     drone respawn draws differently: retail draws `SlavedUpdate.cpp:384`
     where the port draws `ocl.rs:829`. The port then makes three more
     objects, so its Hellfire drone ids are 3 higher.

219. Retail has almost no run-time divide by a constant. A scan of every
     `fdiv` with a read-only operand in the 1.04 executable finds only the
     static initializers of `1.0f/30` and two script audio timers
     (`ScriptEngine::isSpeechComplete`, `isAudioComplete`); everywhere else
     the compiler turned `x / C` into a multiply by the rounded `float`
     reciprocal, often after folding or reordering neighbouring constants.
     Notes 138 and 217 found single cases. The port still divided in these
     places, each now written as retail computes it:
     - `BaseRegenerateUpdate::update`: `(max * percent) * 0.1f`, the heal
       rate 3 and the 30 folded into one constant (0x67d0e3).
     - `RebuildHoleBehavior::update`: `(percent * (1.0f/30)) * max`
       (0x677620).
     - `PropagandaTowerBehavior::effectLogic`: `(max * percent) *
       (1.0f/30)` (0x66c73a).
     - `MinefieldBehavior::update` and `OverchargeBehavior::update`:
       `max * percent * (1.0f/30)` (0x678663, 0x66295a).
     - `TransportContain::update`: `max * regen * SECONDS_PER_LOGICFRAME_REAL
       * 0.01f`, the frame time before the percent (0x66673e).
     - `ParkingPlaceBehavior::update` and `FlightDeckBehavior::update`:
       `(SECONDS_PER_LOGICFRAME_REAL * healAmount) * 6.0f` (0x67124f,
       0x6745fd).
     - `DozerActionDoActionState::update`: `max * repairRate * (1.0f/30)`
       (0x6894d5); `SlavedUpdate::doRepairLogic`: `rate * (1.0f/30)`
       (0x6afeef).
     - `HelicopterSlowDeathBehavior::update`'s self spin and
       `ParticleUplinkCannonUpdate::update`'s manual drive speed:
       `* (1.0f/30)` (0x65dd6f, 0x69e069).
     - `PartitionManager::tryPosition`, `Pathfinder::validMovementTerrain`,
       the object creation list's cell lookups, `TerrainLogic::
       flattenTerrain`, `createCraterInTerrain`, `isClearLineOfSight` and
       `isCliffCell`: `* 0.1f` for the cell size and `MAP_XY_FACTOR`
       (0x51f0fa, 0x4fbae2, 0x4ec51c, 0x4ed6a2, 0x41b417, 0x41b8f6);
       `flattenTerrain` multiplies by `1.6f` for `/ MAP_HEIGHT_SCALE`
       (0x4ecd13).
     - `AISkirmishPlayer::adjustBuildList`: `bounds * (1.0f/3)` and
       `bounds * (2.0f/3)` (0x76fcf6); `AIPlayer::
       getPlayerSuperweaponValue` and `computeSuperweaponTarget`: `* 0.1f`
       (0x773791, 0x7734f9); `canPursue`: `ourMaxSpeed * 0.1f` (0x5cf125);
       `RailroadBehavior::onCollide`: `speed * 0.1f` (0x6ad006).
     - `ScriptActions::doTeamPartialUseCommandButton`: `(size *
       percentage) * 0.01f` (0x625d23); `evaluatePlayerHasComparison
       PercentPower`: `percent * 0.01f` (0x619b5a).
     - `AdaptiveDeltaMotionChannelClass`'s filter table: `i * (1.0f/240)`,
       then one multiply by the double `PI/180` (0x8aa950).

     The same scan over double operands finds the source's double
     literals that retail keeps unrounded: `Pathfinder::
     segmentIntersectsTallBuilding` multiplies the radius by `0.98` and
     compares the length with `0.1` (0x506774, 0x506790),
     `Locomotor::moveTowardsPositionClimb` subtracts `0.1` (0x6070ef) and
     `StructureToppleUpdate::beginStructureTopple` multiplies by `0.9`
     (0x6bc7d5). The port now computes those in double before rounding.
     Each difference is one unit in the last place and only for some
     operands: a 100-health structure regenerating at 5% heals 0x3EFFFFFF
     in retail where three times the product over 30 gives 0x3EFFFFFE.
     No replay's first recorded mismatch moves; the sites are latent.

220. `AIGroup::queueUpgrade`, which `MSG_QUEUE_UPGRADE` runs on the
     selection, asks `UpgradeCenter::canAffordUpgrade` for each member in
     turn and skips one whose player cannot pay
     (`GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:
     3068-3107`, `reference/ea-Upgrade.cpp:433-456`). `ProductionUpdate::
     queueUpgrade` asks only for a player upgrade (`reference/
     ea-ProductionUpdate.cpp:273-306`); for an object upgrade it withdraws
     whatever is left. The port called it for every member without the
     group's check. In 18-13-02 at frame 14936 a player with 2,370 credits
     ordered the 500-credit Hellfire drone on seven selected Humvees.
     Retail queued four; the port queued seven, the fifth for the last 370
     credits and two for nothing. Money and production queues are not in
     the CRC, so nothing showed until the upgrades finished at frame 15085:
     retail made drones 3931 to 3934, the port three more, and every later
     id was off by three. The dispatcher now makes the group's check.
     18-13-02's first recorded mismatch moves from 15100 to 15900.

221. `TransportAIUpdate::privateAttackObject`, `privateForceAttackObject`
     and `privateAttackPosition` give a player's or a script's order to
     every passenger of a container that lets passengers fire, before the
     transport's own attack (`reference/ea-TransportAIUpdate.cpp:67-196`).
     They skip only a portable structure that is hacked, EMPed, subdued or
     paralysed, and do not ask whether the passenger can attack the target.
     The port had this for the Chinook's own override (note 172) but not
     for `TransportAIUpdate`, so a rider heard of an order only through
     `AIGroup::groupAttackObjectPrivate`'s loop, which skips a contained
     rider with no weapon in range (`reference/ea-WeaponSet.cpp:641-682`).
     In 00-41-30 at frame 15080 a player ordered Troop Crawler 2236 onto
     Tomahawk 2504, about 220 away. Retail logged `outOfWeaponRangeObject()`
     nine times, for the crawler and its eight riders, and each rider's
     attack ended as it entered and drew an idle delay
     (`AIStates.cpp:1333`); the port logged it once and drew eight fewer.
     With the override the draws match. 00-41-30's first recorded
     mismatch moves from 15100 to 16200, and 12-11-35's from 19800 to
     22900.

222. `AIUpdateInterface::aiDoCommand` drops every command for an
     effectively dead object (`isAllowedToRespondToAiCommands`,
     `reference/ea-AIUpdate.cpp:2596-2629`), so `privateAttackObject` and
     its closing `setMaxShotCount` never run. The port's attack entry
     returned early for a dead object but reported the attack as started,
     and its callers then set the order's shot limit. In 00-03-45 at frame
     13462 `MobMemberSlavedUpdate` ordered the dying mob member 3432 onto
     its nexus's remembered victim with 999 shots (note 217). Retail's rock
     weapon kept `m_maxShotCount` 2147483647; the port's took 999. The
     entry now reports that no attack started. 00-03-45's first recorded
     mismatch moves from 13500 to 14900.

223. Two more of note 219's divides, which that note's search missed
     because their divisor has a fractional part.
     `Locomotor::moveTowardsPositionWheels` and `moveTowardsPositionTreads`
     compute the braking distance from `actualSpeed/1.5f`; retail
     multiplies by the rounded reciprocal `2.0f/3` (0x60621c, 0x605c23).
     The wheels' look-ahead turn `PROJECT_FRAMES * turnFactor * turnRate /
     4` is `turnFactor * turnRate * 3.75f` in retail (0x6062a2). The
     distance only feeds comparisons, but those choose how hard the unit
     brakes. In the Golden replay at frame 14766 sentry drone 1765, on a new
     path, took a braking acceleration of (3E5FDC64, BD0A3E85) in retail
     and (3E5FDC5E, BD0A3E82) in the port; two frames later its x was
     43F04936 against 43F04935 (retail values from the rng build with a
     transform and physics logging patch, as its CRC lines carry only a
     hash). With the reciprocal the Golden replay's first recorded
     mismatch moves from 14800 to 16600.

224. `OpenContain::containReactToTransformChange` is
     `redeployOccupants`, and `GarrisonContain` overrides that: it forgets
     its station points (`m_stationGarrisonPointsInitialized = FALSE`) and
     matches every rider again, so the stations are dealt out afresh in
     the contain list's order (`reference/ea-GarrisonContain.cpp:785-827,
     1007-1068`). `Object::reactToTransformChange` calls it when the
     object moves or turns more than a hundredth, and
     `Object::reactToTurretChange` when a turret's angle changes
     (`reference/ea-Object.cpp:1742-1786`). The port only redeployed a
     garrison as a rider entered and as its model condition changed, on
     the reasoning that the stations reload unchanged and each rider takes
     back its own. That fails once a rider has left: its station stays
     vacant until the next redeploy, which moves every later rider up. In
     00-41-30 the first of three Pathfinders left Fire Base 2971 at frame
     16098; when the base's turret next turned, at 16103, retail moved
     Pathfinder 2969 from the second station to the first and 3030 from
     the third to the second (transforms from the rng build's logging
     patch). A garrison's redeploy now runs on both calls. 00-41-30's
     first recorded mismatch moves from 16200 to 17000.

225. `PartitionFilterStealthedAndUndetected` hides a container whose
     occupants are all `STEALTH_GARRISON` (the first undetected) only
     when `getApparentControllingPlayer` names an enemy
     (`reference/ea-PartitionManager.cpp:5542-5567`). `OpenContain`'s is
     NULL (`reference/ea-OpenContain.h:143`); only `GarrisonContain`
     answers. The mood and hunt scans' copy of the filter applied the
     test to transports and overlords with the container's real owner,
     and not to garrisons at all; the copies used by the guard scan and
     by command buttons were already right. In 00-03-45 at frame 14880
     Crusader 4508's hunt scan took Combat Bike 2587 in retail: priority
     30 from its rider less 28 for distance, level with mob nexus 3344's
     28 less 26, and the higher priority wins the tie (logged from a
     patch of `AI::findClosestEnemy`'s loop). The port rejected the bike
     because its one rider, 2429, counts as a stealthed occupant, and
     kept the nexus. The scans now share the one filter. 00-03-45's
     first recorded mismatch moves from 14900 to 17200.

226. `StealthUpdate::isDisguised` is `m_disguiseAsTemplate != NULL`
     (`reference/ea-StealthUpdate.h:130`; retail tests the pointer at
     +0x3c of the module, 0x7119bb), not `m_disguised`.
     `disguiseAsObject(NULL)` clears the template and sets the player
     index to 0 at once, while `m_disguised` and the `DISGUISED` status
     last until the reveal's half point; a new disguise sets the template
     at once and `m_disguised` at the half point. The port's
     `getAbleToAttackSpecificObject` and mood filter asked the `m_disguised`
     flag (and the status), so through the first half of a reveal they
     asked what player 0 is to the attacker and found it no enemy.
     `markAsDetected` likewise asks `isDisguised` before dropping the
     disguise. In the Golden replay at frame 16520 Bomb Truck 2193 began
     dropping its disguise two frames after Rebels 368, 363 and 299 had
     acquired it; retail's kept aiming, the port's attacks failed
     `cannotPossiblyAttackObject` and each drew an idle delay. All three
     sites now ask for the template. The replay's first recorded mismatch
     stays at 16600 until note 229.

227. `StealthUpdate::changeVisualDisguise` destroys the object's
     drawable and binds a new one made from the template it is disguised
     as, giving it the old one's model condition flags, and binds one of
     its own template again when the look comes off
     (`reference/ea-StealthUpdate.cpp:984-1112`). Everything logic asks
     of the drawable is therefore the disguise's art while the look is on:
     `getPristineBonePositions`, `getBarrelCount`,
     `getProjectileLaunchOffset` and the turret bone lookup. The port
     always used the object's own template. In the Golden replay at frame
     16049 disguised Bomb Truck 2192 became damaged and
     `TransitionDamageFX` picked one of the `Smoke` bones: retail drew
     `GameLogicRandomValue(0, 4)`, the port `(0, 5)` (the truck's own
     model has six). The value was the same and only an effect's place
     depends on it, but a look with no such bone would not draw at all.
     The stealth module now remembers the drawable's template from the
     half point of a disguise to the half point of its reveal, and the
     four lookups use it.

228. `ParticleUplinkCannonUpdate::update`'s automatic swath keeps more
     on the x87 stack than the source shows (0x69dda3-0x69e196). The
     swath's sine is multiplied by `SwathOfDeathAmplitude` before anything
     rounds it to `Real`. The distance to the initial target sums
     `(dz² + dy²) + dx²`. Both `Vector2::Normalize` calls are the inlined
     fast inverse root (`WWMath::Inv_Sqrt`), not a divide by the length.
     The angle the CRT's `acos` returns is never stored: it stays in a
     register at `FPATAN`'s 64-bit significand through both negations and
     into the inlined `Rotate_Z`, whose cosine is stored as a `Real` and
     whose sine is multiplied by the distance while still on the stack.
     (The CRT routine at 0x8eb23d keeps the caller's precision control,
     so `(1 + x) * (1 - x)` and its root do round to `Real`.) The port
     rounded the angle and both results to `Real` first, divided by the
     lengths and summed the squares in source order. In 05-01-50 the
     trail remnant left under the beam at frame 17184 (object 3302) stood
     at x 451FD98E in retail and 451FD98D in the port (found by matching
     the transform hash). 05-01-50's first recorded mismatch moves from
     17200 to 17300.

229. `changeVisualDisguise` calls `PhysicsBehavior::resetDynamicPhysics`
     when the disguise comes off as well as when it goes on
     (`reference/ea-StealthUpdate.cpp:1009,1064`). The reveal branch does
     not keep the drawable `newDrawable` returns and tests the pointer to
     the one it has just destroyed, which is not NULL, so its body runs.
     The port only stopped the physics for a new disguise. In the Golden
     replay Bomb Truck 2193, driving, reached the half point of its reveal
     at frame 16535 and lost its velocity in retail. With this and note
     226 the replay's first recorded mismatch moves from 16600 to 17800.

230. The same update's next scorch and damage pulse frames are
     `orbitalBirthFrame + nextFactor * (orbitalDeathFrame -
     orbitalBirthFrame)` assigned to an unsigned: retail multiplies, adds
     the birth frame to the product on the x87 stack (`fmul`, `fiadd`,
     0x69e5db) and only then truncates, so the sum is rounded to `Real`
     first. The port truncated the product and added the frame as an
     integer. In 05-01-50 the cannon firing from frame 17175 to 17535 had
     made 13 of its 40 pulses: 13/40 of 360 frames is 116.99999, which
     the 17175 in front rounds up to 17292, where retail made the next
     pulse and its trail remnant; the port made them at 17291. 05-01-50's
     first recorded mismatch moves from 17300 to 18800.

231. Two faults kept the GPS Scrambler from working. First,
     `GrantStealthBehavior::grantStealthToObject` takes an object that
     is any of the module's `KindOf` (`isAnyKindOf`,
     `reference/ea-GrantStealthBehavior.cpp:191`); the port asked for all
     of them, and nothing is both `INFANTRY` and `VEHICLE` as the stock
     scrambler lists, so no unit was ever granted stealth. Second,
     `AIUpdateInterface::canAutoAcquireWhileStealthed` is true for a unit
     whose `StealthUpdate` is `GrantedBySpecialPower`, whatever its
     `AutoAcquireEnemiesWhenIdle` says (`reference/ea-AIUpdate.cpp:
     4483-4488`); the port only read the `Stealthed` flag and vetoed the
     idle scan of every scrambled unit. In 12-11-35 a scrambler cast at
     frame 22812 reached Scorpions 6529, 6403 and 5613 within three
     frames. Retail then ran their `StealthUpdate` every frame (seen in a
     log of every module the sleepy update loop runs, which otherwise
     matched the port module for module), and at 22817 Scorpion 6403,
     stealthed and idle, drew its mood check's offset (a log of that
     draw's callers). 12-11-35's first recorded mismatch moves from 22900
     to 23300.

232. A turret remembers whether its target came from a forced attack:
     the attack states call `setTurretTargetObject(tur, victim,
     m_isForceAttacking)`, `transferAttack` passes TRUE and everything
     else FALSE, and `TurretAIAimTurretState::update` then checks the
     target with `ATTACK_CONTINUED_TARGET_FORCED` or
     `ATTACK_CONTINUED_TARGET` accordingly
     (`reference/ea-TurretAI.cpp:571-590,1004-1008`). The port's turret
     had no such flag and always made the unforced check, which rejects a
     player's attack on a unit that is not an enemy. In the Golden replay
     at frame 17791 a player force-attacked his own Quad Cannon 2747 with
     a selection; retail's Quad Cannon 2800 fired at 17793, while the
     port's turret failed its aim every frame and the body waited on it.
     The replay's first recorded mismatch moves from 17800 to 21200.

233. A weapon's shock wave is measured before its damage and applied
     after it. `WeaponTemplate::dealDamageInternal` fills
     `m_shockWaveVector` from the source's and the victim's positions and
     then calls `attemptDamage` (`reference/ea-Weapon.cpp:1410-1453`);
     `Object::attemptDamage` has the body take the damage first and only
     then pushes the object along that vector
     (`reference/ea-Object.cpp:1819-1860`). The port took the positions
     after the damage, by which time a victim it killed may have moved: a
     slow death's fling lifts the body one unit off the ground. Retail's
     arithmetic for the push (0x5282e9-0x52837b) is also
     `Coord3D::normalize` then `scale`, each component divided by the
     length and the quotient multiplied by the magnitude, with the upward
     force summed `(z² + y²) + x²`; the port multiplied by
     `magnitude / length` and summed in source order. In 00-41-30 at
     frame 16930 an Aurora's fuel air bomb killed Mini-Gunners 527 and
     515 where they stood at height 8.75: retail pushed them along the
     vector from there, the port from the 9.75 their deaths had lifted
     them to, and a piece of debris hit by the same blast was one unit in
     the last place off in z (retail positions and accelerations from the
     transform logging patch). 00-41-30's first recorded mismatch moves
     from 17000 to 21700, and 05-01-50's from 18800 to 19300.

234. `PhysicsBehavior::update`'s pitch damping for a `CenterOfMassOffset`
     keeps `atan2`'s result on the x87 stack in retail (0x5a5149-0x5a51af
     in the rng build): pi/2 less the angle (or the angle less pi/2) is
     the first value rounded to `Real`, and the sine of that multiplies
     the pitch rate before the product is rounded. The port rounded the
     angle and the sine to `Real` first. In 12-11-35 at frame 23266 a
     falling Anthrax Bomb (object 6688, `CenterOfMassOffset` 2) turned to
     a rotation with BEDBFAC3 and BEF291B0 in two elements where the port
     had BEDBFAC2 and BEF291B1 (retail values from the transform logging
     patch); the bomb burst before the next recorded check, so no
     frontier moved.

235. `FireWeaponUpdate::isOkayToFire` holds a module with an
     `ExclusiveWeaponDelay` until that long after
     `Object::getLastShotFiredFrame`, the latest shot of any weapon in the
     object's own set (`reference/ea-FireWeaponUpdate.cpp:114-134`,
     `reference/ea-Object.cpp:1545-1559`). The port still compared against
     a last shot at frame 0, from before weapon sets fired. The stock ECM
     Tank pulses its missile jammer this way (`ExclusiveWeaponDelay`
     1000), so the pulses' phase depends on when its disabler last fired.
     In 12-11-35 ECM Tank 2726's disabler last fired at frame 21805;
     retail's pulses then came every 20 frames from 21835 and the one at
     23275 jammed Scorpion missile 6891, while the port's, on their
     original phase, jammed it at 23273. 12-11-35's first recorded
     mismatch moves from 23300 to 28900.

236. `AssaultTransportAIUpdate::aiDoCommand` resets the transport's orders
     for every command from outside the AI except attack move, attack
     object and idle, which record or recall their own
     (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate/AssaultTransportAIUpdate.cpp:88-124`).
     The port reset it only in the move, path, enter and attack entries,
     so a guard, hunt, attack-area, face, wander or force-fire left an
     earlier attack move recorded, and the transport's next update ordered
     itself back onto it. The reset now sits in the shared command
     interceptor and in `aiAttackPosition`, which bypasses it. In the
     Golden replay at frame 21193 a player's guard order reached Troop
     Crawler 2848 while it attack-moved; the port re-entered the attack
     move and drew one more idle offset than retail. Golden's first
     recorded mismatch moves from 21200 to 21900.

237. `SpectreGunshipDeploymentUpdate` ends by selecting the new gunship
     for the command centre's controller
     (`SpectreGunshipDeploymentUpdate.cpp:245`). The port treated this as
     client work, but `GameLogic::selectObject` creates and destroys a
     temporary `AIGroup`, which advances `m_nextGroupID`, and replaces the
     player's logic selection (`GameLogic.cpp:2619-2666`). In 00-41-30 at
     frame 21610 an AI player's gunship arrived; from then on retail's AI
     group ids, which the logic CRC includes, ran one ahead of the port's.
     00-41-30's first recorded mismatch moves from 21700 to 22000, and
     05-01-50's from 19300 to 19600.

238. `UndeadBody` and `HiveStructureBody` derive from `ActiveBody` and
     parse its fields, the subdual damage cap, heal rate and heal amount
     among them. The port read those three only from an `ActiveBody`'s
     data, so subdual damage against either body estimated 0, was never
     added, and never healed (`ActiveBody::estimateDamage`,
     `reference/ea-ActiveBody.cpp:288-317`). The Battle Bus has an
     `UndeadBody` with a subdual cap. In the Golden replay at frame 21888
     guarding ECM Tank 3872 scanned for a target; retail's found Battle
     Bus 4060 for its vehicle disabler (`SUBDUAL_VEHICLE`), while the
     port's rejected every candidate and went on returning to its post.
     Golden's first recorded mismatch moves from 21900 beyond 21905.

239. `AIGroup::groupAttackPosition` orders each rider of a container whose
     passengers may fire to attack the position when the position form of
     `WeaponSet::getAbleToUseWeaponAgainstTarget` allows it
     (`AIGroup.cpp:2223-2282`, `reference/ea-WeaponSet.cpp:574-760`). That
     form treats the target as ground (`WEAPON_ANTI_GROUND`), tests only the
     current weapon's range (a rider of an enclosing garrison from the
     free fire point closest to the position), rejects an immobile or
     contained source out of range, and with a damage weapon that can hit
     the ground allows the attack with no damage estimate. The port stopped
     the replay there instead. Golden reached it at frame 22907; its first
     recorded mismatch is now 24800.

240. `Thing::getUnitDirectionVector3D` normalizes the transform's x axis
     with `Vector3::Normalize`, which the retail build inlines with
     `Length2` as z² + y² before x² and the fast `WWMath::Inv_Sqrt`
     (`0x55c2c0` in the community build). The port divided by the exact
     length. For an axis whose squared length rounds to 0x3F800001 the
     fast inverse is 0x3F7FFFFD and the direction shrinks by up to three
     ulps. In 00-41-30 at frame 21982 a jet's four-flare volley started
     from the axis (0xBF7A8162, 0xBE5304B4, 0); `launchVolley` normalizes
     the shrunken direction again and rotates it, and flare 5679's force
     came out three ulps short in x. Its x position was one ulp off from
     frame 21990. The Spectre gunship's exit point and the payload
     deliverer's facing use the same direction. 00-41-30's first recorded
     mismatch moves from 22000 to 22900, and 15-07-24's (its Patriot
     missile one ulp off at frame 15349) from 15400 to 15500.

241. A rider that chases in place (`PORTABLE_STRUCTURE` and `CAN_ATTACK`)
     has a `ContinueState` for `CHASE_TARGET` whose one condition is
     `inWeaponRangeObject`, the negation of `outOfWeaponRangeObject`,
     which tests only a goal object
     (`reference/ea-AIStates.cpp:1103-1162`, 340-350). Attacking a
     position, the condition therefore holds: a rider out of range goes
     from aim to the chase and straight back until
     `friend_checkForTransitions` reaches its depth limit of 20 and the
     attack fails, the same frame. The port left the rider waiting in
     aim. In 05-01-50 at frame 19539 a Spectre gunship found no target
     and told its gattling to strafe a position beyond its range; retail
     logged nine `outOfWeaponRangeObject` checks and the gattling went
     idle at once, drawing its idle delay that frame. 05-01-50's first
     recorded mismatch moves from 19600 to 19700.

242. `AIUpdateInterface::isMovingAwayFrom` and `privateMoveAwayFromUnit`'s
     early return count the two units being made way for only while the
     temporary state is `AI_MOVE_OUT_OF_THE_WAY`
     (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate.cpp:3180-3188`).
     The port accepted any temporary state, so a unit on a temporary
     move, busy, or leaving a tunnel by its exit path ignored another
     request from a unit it had last made way for. No corpus replay
     changes.
243. `AIUpdateInterface::setCanPathThroughUnits(true)` also clears
     `m_isBlockedAndStuck` (`AIUpdate.h:574`), and apart from the
     constructor every write of `m_canPathThroughUnits` goes through it. The
     port set the flag alone, so a unit made stuck while moving out of the
     way (`AIMoveOutOfTheWayState::computePath` allows pathing through units
     when stuck) stayed stuck. In 00-03-45, Quad Cannon 6179 became stuck at
     16930. When its temporary state ended at 17145, its guard went
     Return, Inner and then Outer, whose attack's `AIAttackPursueTargetState::computePath`
     returned false for the stuck unit. Each nested check then bounced it
     between aim, pursue and approach until the transition depth limit
     failed the attack, and Return was entered again with an extra draw.
     Retail's transition log (a `friend_checkForTransitions` hook) shows the
     pursuit continuing at the third nested check. 00-03-45's first
     recorded mismatch moves from 17200 to 18600.
244. `SpecialAbilityUpdate::startPreparation` handles
     `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` in the same case as
     `SPECIAL_HACKER_DISABLE_BUILDING` and the two other Black Lotus hacks:
     unless the target is allied it calls `createSpecialObject` (the
     `BinaryDataStream`), and only once an object is made does it swap
     UNPACKING for FIRING_A. The port gave the capture its own case, which
     set FIRING_A and made no object. In Golden, Black Lotus 5255 finishes
     unpacking at 24705, where retail allocates BinaryDataStream 6785, so
     every later object id shifted. Golden's first recorded mismatch moves
     from 24800 to 27700.
245. A nested `AIAttackState` (an attack move's, hunt's or guard's) reads
     its victim from the sub-machine that runs it, whose goal object
     `AIUpdateInterface::transferAttack` does not change: it moves only
     `m_currentVictimID`, the AI machine's own goal and the turrets
     (`reference/community-AIUpdate.cpp:4200-4220`). The fire state's
     patch 1.01 retarget then points the attack machine at the current
     victim (`reference/community-AIStates.cpp:5289-5299`). So when a shot
     kills a GLA building, the attack machine aims at the rebuild hole, but
     the owner's goal is still the building. The next
     `AIAttackState::update` finds that goal gone, calls
     `notifyVictimIsDead` and succeeds
     (`reference/community-AIStates.cpp:5643-5648`). The attack move's
     sub-machine goes idle, drawing its idle offset, and a new attack's
     `onEnter` resets `m_maxShotCount` to `NO_MAX_SHOTS_LIMIT`. The port
     kept a single goal for both machines and went on firing at the hole.
     `AttackState::owner_goal` now holds the owner's goal while the two
     differ. In 15-07-24 at frame 15427, Colonel Burton 2263, attack-moving,
     killed a Stinger site (its hole is 3556); retail drew an `AIIdleState`
     offset between two dock approach searches, and Burton's sniper rifle
     showed `m_maxShotCount` 2147483647 against the port's 2147483594.
     15-07-24's first recorded mismatch moves from 15500 to 15800. The
     other replays are unchanged.
246. `Object::onContainedBy` masks a rider only when its container
     `isEnclosingContainerFor` it, and clears `OBJECT_STATUS_MASKED`
     otherwise; `GarrisonContain` answers with its module's
     `IsEnclosingContainer` (`GarrisonContain.h:120`). The port's
     `add_to_garrison` always masked the rider, so an `AmericaFireBase`
     (`IsEnclosingContainer = No`) hid its Pathfinder from
     `findClosestEnemy`. In 00-41-30 at frame 22847, hunting Tunnel Defender
     5795 scored Patriot 3837 (priority 29, distance modifier 4) and
     Pathfinder 4388 in FireBase 2971 (30, modifier 5) equal, and the tie
     went to the higher priority, 4388; the port chose 3837 and its attack
     path searched toward the wrong goal cell. 00-41-30's first recorded
     mismatch moves from 22900 to 26200.
247. `W3DModelDraw.h` defines `CACHE_ATTACH_BONE` ("helps solve a
     projectile-launch-offset problem for double-upgraded technicals"), so
     `W3DModelDraw::getProjectileLaunchOffset` does not move the launch
     transform to the bone its module is attached to
     (`AttachToBoneInAnotherModule`). Instead the cached
     `getAttachToDrawableBoneOffset` (that bone's pristine translation,
     unturned, or zero when the drawable lacks it) is added to the turret's
     turn and pitch positions
     (`reference/ea-W3DModelDraw.cpp`, `getProjectileLaunchOffset` and
     `W3DModelDrawModuleData::getAttachToDrawableBoneOffset`). The port had
     the `#else` branch: it added the bone's translation, turned by the
     drawable's orientation, to the launch transform, and turned the turret
     about its unmoved bone. In 18-13-02 at frame 15838, crate-upgraded
     Technical 625 (gun module attached to the truck's `Dum_Turret`) fired
     TechnicalCannonWeapon from Muzzle02. Retail's GenericTankShell 4323
     starts at the chassis plus Muzzle02 turned by the 180-degree art angle;
     the port's started 8.6 units further forward and 2.9 higher, so the
     shell's path and later draws diverged. The cache is per module data
     and set on first use; the port reads the bone each time, which differs
     only if the attach module's state changes the bone. 18-13-02's first
     recorded mismatch moves from 15900 to 19200. Not ported:
     `Object::getSingleLogicalBonePositionOnTurret` would get the same
     offset in its turret position from `getProjectileLaunchOffset`.
248. `W3DTerrainLogic::getLayerHeight` clips by default (`clip = true` in
     `TerrainLogic.h`): a bridge raises a layer's height only where
     `findBridgeLayerAt` finds the point on it (`isPointOnBridge`).
     Elsewhere the result is the ground's height. The only caller that
     passes `clip = false` is `Locomotor::handleBehaviorZ`'s
     `Z_SMOOTH_RELATIVE_TO_HIGHEST_LAYER` ("return the height, even if off
     the edge of the bridge proper"). The port's `ai::layer_height` took
     any bridge of the layer wherever the point was. It now clips, and
     `unclipped_layer_height` serves that one locomotor case. In 00-31-22
     at frame 15433, Tank Hunter 989 fired at 3752, which was on a bridge
     layer. The scatter moved the landing point (1547.6, 1291.6) off the
     deck: retail aimed at the ground there (z 44.866, plus the missile's
     10-unit approach height), and the port aimed at the deck's plane
     (z 46.061). TankHunterMissile 5227 thrusts toward its goal once it
     may turn, so at 15439 its acceleration differed. 00-31-22's first
     recorded mismatch moves from 15500 to 16600.
249. The `MULTIPLAYER_ALLIED_VICTORY`, `MULTIPLAYER_ALLIED_DEFEAT` and
     `MULTIPLAYER_PLAYER_DEFEAT` script conditions ask `TheVictoryConditions`
     (EA `VictoryConditions.cpp`): `isLocalAlliedVictory`,
     `isLocalAlliedDefeat` (`hasBeenDefeated` of the local slot's player, or
     `m_singleAllianceRemaining` for an observer), and `isLocalDefeat &&
     !isLocalAlliedDefeat`. `m_localPlayerDefeated` is set by the local
     elimination check at the end of `VictoryConditions::update`; a local
     slot that is not a victory player makes the machine an observer. The
     port had stubbed all three to false. In 05-01-50 retail's multiplayer
     scripts run VICTORY/DEFEAT at frame 19669, starting the 120-frame end
     game timer, after which `ScriptEngine::update` returns before scripts
     and team states; the port kept running them, and at 19684 team 107's
     on-create guard made an extra draw. 05-01-50 now matches all 23161
     frames and 197 CRC checks.
250. `StateMachine::isInGuardIdleState` asks the current state's
     `isGuardIdle`, which only `AIGuardState` overrides (`AIGuard.h`), so a
     retaliating guard (`AIGuardRetaliateState`) and the tunnel network's
     guard are never guard-idle. The port counted a retaliating guard in its
     idle stage, so `DeployStyleAIUpdate` unpacked the unit, and the deploy's
     busy state kept the guard from scanning. In 00-31-22, Nuke Launcher
     5325 reached its retaliate guard's idle at 16551; retail scanned at
     16563 and attacked 5949, which failed at 16578 into Outer, GetCrate and
     Return with a draw. 00-31-22's first recorded mismatch moves from 16600
     to 18700.
251. `ParachuteContain::update` starts with `OpenContain::update`, whose
     `monitorConditionChanges` redeploys the rider when the chute's model
     condition changes, and the retail-compatible `OpenContain::addToContain`
     redeploys once before `onContaining`. With no `FIREPOINT` bones that
     puts the rider at the chute's position, and `positionRider` then
     computes its attach offset from there, so the float32 differences
     round differently (an offset z of 11.9999924, not 12). The port did
     neither; `ParachuteContain::isEnclosingContainerFor` is also false. In
     18-13-02, crate 5782 (rider of chute 5783) ended frame 19199 one ulp
     low in z. 18-13-02's first recorded mismatch moves from 19200 to 19900.
252. `WeaponSet::getAbleToAttackSpecificObject` does not let stealth
     prevent a forced attack (`ATTACK_NEW_TARGET_FORCED`,
     `ATTACK_CONTINUED_TARGET_FORCED`) on an object the source's own
     controlling player controls (`sameOwnerForceAttack`), nor a forced
     attack on a disguised `DISGUISER`. The port's check had no attack type,
     so a stealthed, undetected victim always failed it.
     `is_able_to_attack_specific_object_forced` now takes whether the attack
     is forced; `cannotPossiblyAttackObject` (the attack machine's
     condition), a turret's continued-target check and `groupAttackObject`'s
     forced rider check pass it. In Golden at frame 27603, player 2 ordered
     Comanches 7362, 7029 and 5034 to force-attack their own stealthed
     Stealth Fighter 7468 (taxiing). In range, 7362 and 7029 failed the check
     on entering aim and went idle, drawing two idle offsets retail never
     drew. Golden's first recorded mismatch moves from 27700 to 28000.
253. `Object::setStatus` and `clearStatus` of `STEALTHED`, `DETECTED` or
     `DISGUISED` redo the partition looks (`handlePartitionCellMaintenance`)
     of an object with a `ShroudRevealToAllRange` whenever the status
     changes (`ea-Object.cpp:996-1004`): the old look waits in the unlook
     queue and a new look is added. The port's `StealthUpdate` wrote the
     bits directly. In 15-07-24 a stealthed Scud Storm (2078) changed its
     stealth status at 15777, and only the partition CRC differed at the
     next check. 15-07-24's first recorded mismatch moves from 15800 to
     17800.
254. Every check of a move's adjust-destination flag goes through
     `AIInternalMoveToState::getAdjustsDestination`, which says no for a
     parachuting object or one whose AI is not allowed to adjust
     (`ChinookAIUpdate::isAllowedToAdjustDestination`: landed, or a
     locomotor allowing invalid positions). The port tested parachuting only
     on entering the move. In 00-03-45, AmericaParachute 7491 claimed
     aircraft-goal cells when its path arrived at 18394 and its move ended at
     18403, which retail never does (hooks on updateGoal and
     updateAircraftGoal); a cell info it kept left the pool 8 short from
     18500. 00-03-45's first recorded mismatch moves from 18600 to 19800.
255. `PartitionFilterLineOfSight` tests terrain from eye to eye and then
     `Pathfinder::isViewBlockedByObstacle`, whose `isAttackViewBlockedByObstacle`
     blocks nothing unless `AttackUsesLineOfSight` is set and the looker is
     `ATTACK_NEEDS_LINE_OF_SIGHT` (`ea-AIPathfind.cpp:9393-9404`); its
     weapon-terrain test and obstacle walk come after that gate. The port's
     `has_line_of_sight` ran them for any unit, which only the special
     ability's `isWithinStartAbilityRange` (`ApproachRequiresLOS`) exposed.
     In 00-31-22, Black Lotus 5919 reached its target airfield's start range
     at 18616 and, in retail, faced it and began unpacking; the port's Lotus
     had a building in the way and kept attack-moving. 00-31-22's first
     recorded mismatch moves from 18700 to 20400.
256. `ObjectWeaponStatusHelper` runs every frame in the final phase and calls
     `adjustModelConditionForWeaponStatus`, which sets each weapon slot's
     FIRING, BETWEEN_FIRING_SHOTS, RELOADING, PREATTACK and USING_WEAPON
     conditions (`ea-Object.cpp:4707-4787`). These are logic-visible:
     `OpenContain::monitorConditionChanges` redeploys a container's riders
     when its model condition changes. The port's helper did nothing. In
     18-13-02, Avenger 5246 fires every other frame, so retail's art
     alternates and redeploys rider 5247 at 19871 and 19872. 18-13-02's
     first recorded mismatch moves from 19900 to 26900.
257. `OpenContain::removeFromContainViaIterator` erases the rider from the
     contain list before `ParachuteContain::onRemoving`, so its
     `positionRider` finds the chute empty, skips `updateOffsetsFromBones`
     and places the released rider with the offset of the chute's last
     update. The port recomputed it from the rider's current transform. In
     15-07-24, SupplyDropZoneCrate 5269 landed 1 ulp off in x at 17714.
     15-07-24's first recorded mismatch moves from 17800 to 17900.
258. Two Scud Storm differences. (a) `AttackNugget::create` ends by finding
     the primary's `RadiusDecalUpdate` and calling
     `createRadiusDecal(m_deliveryDecalTemplate, radius, *secondary)` then
     `killWhenNoLongerAttacking(true)` (`ObjectCreationList.cpp:213-218`).
     `RadiusDecalTemplate::createRadiusDecal` counts the decal as made when
     the texture name is non-empty and the radius is positive, whatever the
     client draws. A made decal wakes the module next frame, otherwise it
     sleeps forever. `RadiusDecalUpdate::update` then runs every frame until
     the object is no longer `IS_ATTACKING`, and after that sleeps forever.
     The port slept that module forever. In 00-41-30 the extra sleepy entry
     on Chem_GLAScudStorm 5831 (retail vtable 00966018, which hooks at
     0x4ba84b show updating every frame) changed the heap's tie order: at
     36074 Patriot 2231's AI drew its mood offset before Dozer 438's two
     attack-idle offsets, while retail drew them the other way round.
     (b) `Weapon::getPreAttackDelay` skips the delay for `PREFIRE_PER_CLIP`
     once the clip is not full (clip size > 0). For `PREFIRE_PER_ATTACK` it
     skips it once the firing tracker counts consecutive shots at the
     victim, which a position attack or a missing victim never has. The
     port applied every pre-attack delay per shot. Chem_ScudStormWeapon is
     PER_CLIP with 3000 ms, so after its first missile at 36137 the port
     re-armed 90 frames at 36148 (m_whenPreAttackFinished 36238 against
     36137) and fired no second missile at 36149. 00-41-30's first recorded
     mismatch moves from 36200 to 36400, and its rng window
     b0041-rng36100 now matches every draw and per-frame CRC through 36206.
259. `AIGroup::groupDoSpecialPower`, which runs `MSG_DO_SPECIAL_POWER`,
     calls a member's `doSpecialPower` only if
     `ActionManager::canDoSpecialPower(obj, template, CMD_FROM_PLAYER,
     options)` allows it (`AIGroup.cpp:2660`). That call uses the default
     `checkSourceRequirements = true`, so the object needs a module of the
     power's type (`hasSpecialPower`, its construction-time
     `m_specialPowerBits`) and the power's module must be fully charged
     (`getPercentReady() >= 1`). Only the no-target kinds pass: remote
     charges, CIA intelligence, communications download, dirty-nuke
     detonation, battle plans and the Baikonur launch. A member that uses
     its power then calls `friend_setUndetectedDefector(FALSE)`. The port
     checked only the required science, so every click fired. In
     `!Golden Replay #1`, player 2 clicked its strategy center's (377) CIA
     intelligence at 27989 and again at 27994. Retail ignored the second
     click because the power was recharging. The port ran
     `activateSpyVision` again, and its `setVisionSpied` refreshes gave
     player 2's bit to the looks of 1654 cells' worth of enemy objects.
     27995 is the first differing frame: all objects and rng draws matched,
     but the partition CRC did not (retail 916C32E2, port 798EDAAC). The
     `generalszh-part.exe` row digests for 27995 show the same rows. The
     at-location and at-object forms (`canDoSpecialPowerAtLocation` and
     `canDoSpecialPowerAtObject`) still check only the science. Golden's
     first recorded mismatch moves from 28000 (recorded 28027) to 28800
     (recorded 28834).
260. `MissileLauncherBuildingUpdate::switchToState` ends with
     `getObject()->clearAndSetModelConditionFlags(clr, set)`: each door
     state clears the other `DOOR_1_OPENING` / `DOOR_1_WAITING_OPEN` /
     `DOOR_1_WAITING_TO_CLOSE` / `DOOR_1_CLOSING` conditions and sets its
     own (`DOOR_CLOSED` sets none). The port treated them as client state,
     but `NeutronMissileUpdate::doLaunch` resolves the missile's launch
     transform with `getProjectileLaunchOffset(PRIMARY, 0,
     TURRET_INVALID)` against the launcher's current condition state. The
     silo has fired, so it is in `DOOR_1_WAITING_TO_CLOSE`, whose model
     (`NBNMissle_A3`) carries `WeaponLaunchBone = PRIMARY RockPos`.
     Without the condition the port picked the `NONE` state, found no
     launch bone and launched from the silo's own transform (identity
     offset). That left the missile about 21 units off and lying on its
     side, rather than standing upright at RockPos01. `switch_door` now
     applies the conditions to the object's `module_conditions`, both from
     the update and from `initiateIntentToDoSpecialPower`. The missile's
     first transform now matches the oracle's bit for bit (or16 rng XF
     log, frame 20312, object 8785). 00-31-22's first recorded mismatch
     moves from 20400 to 22300.
261. `AIHuntState` and `AIAttackAreaState` run an `AIAttackThenIdleStateMachine`
     whose idle state (`DO_NOT_LOOK_FOR_TARGETS`) is entered when an attack
     ends. Its first update calls `doInitIdleState`, which, the outer machine
     not being idle, skips the ground fix-up but still ends with
     `setLocomotorGoalNone` and `setCurrentVictim(nullptr)`
     (`AIStates.cpp:1340-1389`, `:1395-1398`); the hunt calls the sub-machine
     every frame (`:7301`). The port's hunt idle did nothing, so the
     locomotor goal of the ended attack stayed. In 15-07-24, the attacks of
     MiG 5052 and two other hunters on Stinger Site 251 ended at 17870; at
     17871 retail's MiG lost its goal and turned at its full rate to circle,
     while the port's kept flying at the victim's old position, and its
     transform differed from 17872. 15-07-24's first recorded mismatch moves
     from 17900 to 21500.
262. `Thing::setOrientation`'s folded cross products compute `x.y` as
     `+0 - y.x` for every object, not only map objects: a zero sine of
     either sign leaves m10 `+0` (`reference/ea-Thing.cpp:222-235`). The
     port built `Sin(angle)` there, so `setOrientation(-0.0)` kept `-0`. In
     `18-13-02` player 2's dozer builds war factory 14530 at frame 26802
     from a `MSG_DOZER_CONSTRUCT` whose angle is `-0.0`
     (`DozerAIUpdate::construct` calls `obj->setOrientation(angle)`); its
     transform CRC at frame 26803 was `98B9F246` against retail's
     `9879F246`, and only clearing m10's sign bit gives retail's value.
     `map_object_rotation` now is `orientation_rotation`. The replay's first
     recorded mismatch moves from 26900 to 28800.
263. `AIGroup::groupToggleOvercharge` calls `OverchargeBehavior::toggle`,
     which is `enable(!m_overchargeActive)`. Turning an overcharge on
     extends every `PowerPlantUpdate`'s rods, gives the controlling player
     the template's `EnergyBonus` (`Player::addPowerBonus`) and wakes the
     module every frame (`setWakeFrame(UPDATE_SLEEP_NONE)`); turning it off
     retracts the rods, takes the bonus back and sleeps the module forever.
     `update` turns it off the same way once health falls below
     `NotAllowedWhenHealthBelowPercent`, but its own `UPDATE_SLEEP_NONE`
     return overrides that sleep. `onDelete` takes an active overcharge's
     bonus back, and `onCapture` moves it from the old owner to the new
     one unless the object is disabled (`OverchargeBehavior.cpp`). The
     port's `MSG_TOGGLE_OVERCHARGE` only flipped `m_overchargeActive`, so
     the module, asleep since construction, never drained health and the
     player got no bonus. In `!Golden Replay #1`, player 6 overcharged
     Tank_ChinaPowerPlant 491 and from 28774 retail drained
     `1500 * 3% / 30` = 1.5 health a frame from it. Golden's first recorded
     mismatch moves from 28800 (recorded 28834) to 40800 (recorded 40831),
     and its rng window bgold-rng28700 now matches every draw and
     per-frame CRC through 28804.
264. `ConvertToHijackedVehicleCrateCollide::executeCrateBehavior` stops a
     hijacked dozer's tasks with `for (task = DOZER_TASK_FIRST; task <
     DOZER_NUM_TASKS; ++task) dozerAI->cancelTask(task)`, asking nothing of
     the tasks (`ConvertToHijackedVehicleCrateCollide.cpp:179-185`).
     `cancelTask` runs `internalCancelTask`, whose
     `internalTaskCompleteOrCancelled` clears `ACTIVELY_CONSTRUCTING` for a
     build or a repair and which ends with `aiIdle(CMD_FROM_AI)` whether or
     not the task was pending, and then resets the primary machine
     (`DozerAIUpdate.cpp:2040-2049, 2117-2141`). A hijacked dozer therefore
     idles three times there, each drawing `AIIdleState`'s sleep offset,
     besides the capture's own idle and the hijack's `aiIdle`. The port
     cancelled only a pending build task and a pending repair task. In
     15-07-24, a Hijacker took Dozer 2023 at 21462 and retail drew five idle
     offsets for it where the port drew three. 15-07-24's first recorded
     mismatch moves from 21500 to 23700, and its rng window b1507-rng21400
     matches every draw and per-frame CRC through 21505.
265. `GameLogic::friend_awakenUpdateModule` returns before anything else
     when the module is `m_curUpdateModule`, the module whose `update()`
     the sleepy loop is running (`reference/ea-GameLogic.cpp:2989-2993`;
     in the retail rng build `cmp esi,[edi+0x90]; je` at 0x4ba3c3, with
     the loop storing the module at `[edi+0x90]` around the call at
     0x4ba818/0x4ba82e). The port had no such guard: a self-wake changed
     the module's priority and rebalanced it away from the front of the
     heap, the loop then wrote the returned sleep at the module's new
     index without rebalancing it there, and modules of equal priority
     later came out in a different order. `SleepyUpdates::current` now
     holds `m_curUpdateModule` while the loop calls an update, and
     `set_wake_frame` ignores that module. In 12-11-35, ChinaStandardMines
     1087 and 1624 heal with `AutoHealBehavior`; at 27256 the heal reaches
     `MinefieldBehavior`, which detonates and damages the mine, and
     `AutoHealBehavior::onDamage` calls `setWakeFrame` on the module that
     is updating. The port's two AutoHeal modules swapped places in the
     heap (the oracle heap dump at 28672 differs only there), which by
     28814 put a Scorpion's idle draw before a Tank Hunter missile's
     creation draws. 12-11-35's first recorded mismatch moves from 28900
     to 38900.
266. `Locomotor::moveTowardsPositionClimb` turns the way the legs locomotor
     does in retail. The `FPATAN` result is stored to `Real` for the desired
     angle (`fsts` at 0x607171), but the orientation is subtracted from the
     unrounded value, so the angle left to turn is rounded once. Also,
     `fabs(relAngle) / QUARTERPI` multiplies by the rounded reciprocal
     1.2732395 (`fmuls` at 0x6071d1). The port subtracted from the stored
     angle and divided. In 00-03-45, Colonel Burton 6758 (a cliff climber)
     turned BF20DCFC instead of BF20DCFB on frame 18713. Its motive force went
     one ulp off retail's BD094027 BDB6E3C5 (shown by a PhysicsBehavior
     logger hook in the oracle, filtered to that object). The velocity stayed
     one ulp off from then on, and on frame 19795 a tied `pos += vel` rounded
     its x the other way. 00-03-45's first recorded mismatch moves from 19800
     to 20400.
267. `PhysicsBehavior::update` applies the pitch, roll and yaw rates with
     `Rotate_X`, `Rotate_Y` and `Rotate_Z` inlined (rng build
     `0x5a51b3`-`0x5a5335`): each product and sum stays in an x87 register,
     which the precision control rounds to a 24-bit significand but which
     keeps the extended exponent; only the `FSTP` to the matrix rounds to a
     `Real`. `applyYPRDamping`'s `*=` likewise rounds the register's 24-bit
     product and then stores it. The port rounded every product straight to
     `f32`, which differs only once a value falls below `f32::MIN_POSITIVE`
     (a second rounding into a subnormal). In 00-31-22, Gattling tank
     9230's rates had decayed to about 1e-37: at 22228 `sin(pitch)·m[0][0]`
     underflowed and the port's m[0][2] was 01DAF2A6 for retail's
     01DAF2A7; at 22237 its subnormal roll rate damped by 0.85 was 00720BFD
     for retail's 00720BFC. The b0031-rng22200 window now matches every
     draw and per-frame CRC through 22304. 00-31-22's first recorded
     mismatch moves from 22300 to 24100.
268. `ProductionUpdate::addToProductionQueue` sets `ACTIVELY_CONSTRUCTING`
     through `m_setFlags` unless the drawable already shows it, and
     `removeFromProductionQueue` clears it through `m_clearFlags` once the
     queue is empty; `update` applies both at its next run
     (`ProductionUpdate.cpp:992-1095`, `:646-658`). Every queue and removal
     goes through those two. The port kept no such condition, and it is
     logic-visible: `OpenContain::monitorConditionChanges` redeploys a
     container's riders when its art changes. In 18-13-02, player 2's
     `MSG_QUEUE_UPGRADE` at 28716 queued an upgrade on Humvee 12944, which
     carries five riders. Retail's humvee art gained `ACTIVELY_CONSTRUCTING`
     at 28717 (hooked at 0x65e916, `monitorConditionChanges`' redeploy:
     word 1 bit 24, condition 56), and its redeploy put rider 13460 back on
     its fire point. That rider had kept walking after entering at 26229,
     so its transform differed from 28718. 18-13-02's first recorded
     mismatch moves from 28800 to 33300.
269. A position attack's `APPROACH_TARGET` exits the attack sub-machine with
     failure (`EXIT_MACHINE_WITH_FAILURE`, `ea-AIStates.cpp:367-373`), in
     range or not: `AIAttackApproachTargetState::updateInternal` returns
     the internal move's result for a position, and
     `AIInternalMoveToState::update` fails a move that was waiting for a
     path when none came. The port kept a workaround from when its
     position orders entered the approach directly: a failed approach at a
     position in range went to aim instead. Both attack constructors now
     start in aim, as `initDefaultState` does, so the workaround only hid
     the failure. In `!Golden Replay #1`, Aurora 9338's attack path to
     (3907.7, 1390.7) came back empty at 40705; at 40706 retail's
     approach failed, the attack failed and the jet entered idle
     (`AIIdleState::onEnter` drew its sleep offset), while the port aimed
     and fired again. Its transform differed from 40708. Golden's first
     recorded mismatch moves from 40800 (recorded 40831) to 43800
     (recorded 43831).
270. `AIDeadState::onEnter` ends with
     `TheScriptEngine->notifyOfObjectCreationOrDestruction()`
     (`ea-AIStates.cpp:1508`), so the frame a unit's AI goes dead moves
     `m_frameObjectCountChanged` and every cached unit-count condition
     (`evaluatePlayerHasUnitTypeInArea` and the like) counts again. The
     port's dead-state entry did not, so such a condition kept its cached
     answer until the object was destroyed a frame later. In 00-31-22,
     player 3's last Artillery in `CombatZone` (10309) went dead at 24073;
     retail's China "Guard Base After Artillery" generic script for team
     291 counted none there at once and ran `TEAM_GUARD_AREA` that frame,
     drawing Gattling tank 10872's two guard scan offsets at 24073, while
     the port's reused its cached false until 24074. 00-31-22's first
     recorded mismatch moves from 24100 to 36400, and its rng window
     b0031-rng24000 matches every draw and per-frame CRC through 24104.
271. `Object::fireCurrentWeapon` releases a temporary weapon lock when
     `Weapon::fireWeapon` returns `reloaded`, which is true only when that
     shot emptied the clip and it auto-reloaded (`ea-Object.cpp:1484-1491`,
     `ea-Weapon.cpp:2650-2696`). Between the two, `m_firingTracker->shotFired`
     can change a weapon bonus condition. A shot at a victim that is not
     burning clears `TARGET_FAERIE_FIRE`, and `Weapon::onWeaponBonusChange`
     then marks every slot of a shared-reload set `RELOADING_CLIP`
     (`ea-Weapon.cpp:1959-1998`). The port's attack fire state decided from
     the weapon's status after the tracker had run, so it released the lock
     after such a shot. `fire_weapon_at_object` now returns retail's
     `reloaded`, and the position fire state no longer checks the status a
     second time (`fire_current_weapon_at_position` already releases the lock
     itself, from its own `reloaded`). In 15-07-24, SupW Patriot Battery 253
     was assisting with its secondary, locked temporarily by
     `AssistedTargetingUpdate::assistAttack` with four rounds in the clip. Its
     first shot at Quad Cannon 8793, at 23685, cleared the faerie-fire bonus
     from its previous burning target. The port released the lock. At 23686
     `chooseWeapon` picked the primary, the attack failed its locked-weapon
     check and the battery went idle, which drew one idle sleep offset that
     retail did not. 15-07-24's first recorded mismatch moves from 23700 to
     25700.
272. `AIUpdateInterface::aiAttackPosition` issues its order through
     `aiDoCommand`, so a jet's `JetAIUpdate::aiDoCommand` sees it first
     (`reference/ea-JetAIUpdate.cpp:2401-2482`): it stores the order, keeps
     it pending while taking off or landing, and otherwise sets
     `ALLOW_INTERRUPT_AND_RESUME_OF_CUR_STATE_FOR_RELOAD` only for a guard,
     a hunt or a guard-retaliate, clearing it for anything else. The port's
     `ai_attack_position` skipped that gate (it ran only the hack
     intercept and the assault transport's reset), so a guard's interrupt
     flag outlived an attack-position order. It now goes through
     `jet::intercept_command` like the other orders, which also covers the
     dozer, deliver, hack and assault transport front ends. In
     `!Golden Replay #1`, Auroras 9229 and 9130 had guarded and were then
     ordered to attack a position (the attack replaced their guard as the
     machine's state at 43752, before their AI update). Each fired its
     last bomb at 43753. At 43754 retail's jets, no longer interruptible,
     ended the attack and entered idle (`AIIdleState::onEnter` drew their
     sleep offsets). The port's still-flagged jets left for the dead
     airfield at once without idling, and the player's next attack-position
     order at 43755 drew all six of their idle offsets in one frame. Their
     transforms differed from 43755. With the fix, the rng window
     bgold-rng43700 matches every draw and per-frame CRC through 43804.
     Golden's first recorded mismatch moves from 43800 (recorded 43831) to
     44800 (recorded 44837).
273. `SpectreGunshipUpdate::update` scans for its orbit target through
     `PartitionFilterFreeOfFog`, which allows only `getShroudedStatus ==
     OBJECTSHROUD_CLEAR` (`PartitionManager.cpp:4981-4984`). That status
     is clear only when every cell the object is on is clear; with some
     cells fogged it is `OBJECTSHROUD_PARTIAL_CLEAR`
     (`PartitionData::getShroudedStatus`, `PartitionManager.cpp:1614-1720`).
     The port's gunship filter asked `is_fogged_for` (fogged or worse, the
     `isObjectShroudedForAction` test), so it took an enemy that was only
     partly clear. It now uses `is_clear_for`, as the AI's own
     `PartitionFilterFreeOfFog` does. In 15-07-24, player 7's Spectre
     gunship 13338 rescanned at 25614: its reticle held Airfield 517, a
     large structure partly in the fog. Retail passed it by, found
     FireBase 433 in the wide attack area and fired the gattling (13340) at
     it at 25621; the port ordered the gattling onto the airfield, which it
     was still aiming at, so its weapon state differed from 25622. The rng
     window b1507-rng25600 now matches every draw and per-frame CRC through
     25704. 15-07-24's first recorded mismatch moves from 25700 to 27800.
274. `ModelConditionUpgrade::upgradeImplementation` sets its `ConditionFlag`
     with `setModelConditionState` (`ModelConditionUpgrade.cpp:71-79`).
     The port parsed the module but did nothing, taking its condition for
     drawing only. It is logic-visible through the bones a model state
     carries. Chem_GLAPalace's `Upgrade_GLAFortifiedStructure` sets
     `USER_1`, and its `USER_1 GARRISONED` model `UBPalaceEGX` has
     `FIREPOINT01`, `FIREPOINT02`, `FIREPOINT05` and on but no
     `FIREPOINT03`: `getPristineBonePositions` stops at the first missing
     bone, so `GarrisonContain::loadGarrisonPoints` caches two fire points
     and leaves the other eighteen at the building's center (in the
     pristine, damaged and really damaged models alike). Without `USER_1`
     the port read `UBPalace_G`'s twenty. In 00-41-30, Tunnel Defender 534
     in fortified Palace 2196 entered its aim state against Spectre
     gunship 12125 at 36347. Retail's `attemptBestFirePointPosition` chose
     a center point (the closest free one to the target), so the rider
     stayed at the Palace's position and only turned (retail transform
     log); the port moved it to a fire point 43 units away at height
     18.8. Its transform differed from 36348, and the draws from 36370.
     00-41-30's first recorded mismatch moves from 36400 (recorded 36411)
     to none: the replay matches all 370 recorded CRCs to its end.
     12-11-35's first recorded mismatch moves from 38900 to 79800.
275. `ParachuteContain` sets its rider's and its own `FREEFALL` and
     `PARACHUTING` model conditions (`ea-ParachuteContain.cpp:318-322, 355,
     464, 491`): `onContaining` calls the rider's
     `clearAndSetModelConditionState(PARACHUTING, FREEFALL)` before
     `positionRider`, `update` keeps an unopened chute's rider in `FREEFALL`
     and on opening moves the chute and the rider to `PARACHUTING`, and
     `onRemoving` clears both from the rider after placing him. These are
     logic-visible: `updateBonePositions` reads the rider's `PARA_MAN` bone
     from the pristine bones of his current condition state, and
     `positionRider` places him at the chute plus the attach offset those
     bones give. The port treated the conditions as the client's, so it
     took the bone from the rider's normal art. In `!Golden Replay #1`, a
     paradrop at 44778 creates AmericaParachutes 12190-12196 at x 0, off the
     map, each with an AmericaInfantryRanger (12189-12195). Retail's
     freefall bone kept each Ranger off the map (`m_privateStatus` 8); the
     port's normal-art bone put him at x 1.37, inside the map, and his
     transform CRC differed (9ACD74C4 against 414A78D4). With the fix the
     rng window bgold-rng44700 matches every draw and per-frame CRC through
     44804. Golden's first recorded mismatch moves from 44800 (recorded
     44837) to 49300 (recorded 49328).
276. A contact weapon's collision is looked up in 3D from the bare position.
     `Weapon::isWithinAttackRange` against a structure with a contact weapon
     (attack range under a pathfind cell plus a quarter) adds a collision
     check: it walks
     `PartitionManager::iteratePotentialCollisions(source->getPosition(),
     source->getGeometryInfo(), 0.0f)` and accepts only the target. The call
     omits `use2D`, whose default is `false`. So `getClosestObjects`
     searches with `FROM_BOUNDINGSPHERE_3D` from the source's bare position,
     with no object, out to 1.1 times the source's bounding-sphere radius.
     That distance runs to the target's bounding-sphere centre (its position
     plus `getZDeltaToCenterPosition`) less only the target's sphere radius.
     Only objects inside that sphere reach `PartitionFilterWouldCollide`
     (the z overlap, then the 2D shape test). The port tested the two
     geometries directly. That accepted a target whose footprint overlaps
     the source's but which stands higher. In 15-07-24, terrorist 14133
     attack-moved up a slope to Patriot battery 11296. At 27741 its
     10-radius cylinder overlapped the Patriot's 12-radius one in 2D (21.77
     < 22). But the Patriot's centre was 12.6 above the terrorist's feet:
     sqrt(21.77² + 12.64²) − 12 = 13.2, beyond 10 × 1.1. Retail kept
     approaching. Its approach succeeded at 27744 and it detonated at 27746.
     The port fired at 27742. The port now asks `potential_collisions` (the
     existing port of `iteratePotentialCollisions`) with `use_2d = false`,
     as `Weapon` does. Tests that call the range check must have the objects
     in the partition. 15-07-24's first recorded mismatch moves from 27800
     (recorded 27811) to 32500 (recorded 32511, 325 CRC checks).
277. Blocked speed within a formation.
     `AIUpdateInterface::calculateMaxBlockedSpeed`
     (reference/ea-AIUpdate.cpp:1286-1291) scales the speed a blocked unit
     may keep by 0.55 when the blocker shares its non-zero formation ID
     ("don't let formations crowd each other"), and only then applies the
     current cap. The port omitted the factor ("no unit is in a formation
     yet"), although group moves now assign formation IDs. Evidence (Golden,
     window bgold-rng49200, rng xf hook): radar van 9212 is blocked at 49264
     with `m_curMaxBlockedSpeed` 0.05787. The port scrubbed its velocity to
     the bumped limit 0.05498 (0.05787 × 0.95), but retail scrubbed it to
     0.0302 (0.05787 × 0.55 × 0.95). Retail PH at 49265 shows vel y
     BCF7438F. The y position split at 49265 (retail 44F32C45, port
     44F32B7A). Change: `physics::calculate_max_blocked_speed` applies the
     formation factor in a new helper, `max_blocked_speed`, using the
     source's comparison (`maxSpeed > cap` returns the cap). Regression
     test:
     `physics::tests::a_unit_blocked_by_its_own_formation_keeps_to_55_percent`.
     First mismatch: Golden 49300 (recorded 49328) → 53200 (recorded 53235).
     366648 (13501 frames) and 00-03-45 (20866) still complete.
278. A bored dozer clears the closest mine, not the first one found.
     `DozerAIUpdate`'s `findMine` (`reference/ea-DozerAIUpdate.cpp:932-953`)
     picks its mine with `PartitionManager::getClosestObject(...,
     FROM_CENTER_2D, ...)`. Without an iterator, `getClosestObjects` keeps
     scanning the rest of the first find's radius, and every nearer object
     that passes the filters replaces the best
     (`reference/ea-PartitionManager.cpp:3330-3346`). So the object it
     returns is the *last* one taken. The port's
     `partition::closest_object_by_center` returned the *first* one taken.
     Every other `getClosestObject` wrapper already returned the last. The
     same wrapper also serves `AIHuntState`'s closest-enemy search and the
     script engine's team `see_enemy` check; the second only tests whether
     any enemy exists. In 00-31-22, two China dozers go bored on frame
     36358: 10036 attacks ChinaClusterMine 15267 at (1979.7, 1371.0). In the
     port, 881 at (1999.1, 1294.4) found mine 15272 first, at about 94.6
     units, and attacked it. Retail attacks 15267, which is about 79 units
     away and is found next in the same radius. Retail hooks on
     `removeFromOpenList` (0x70a2a0, logging the return address and each
     cell's position and costs) confirm this. Retail's 881 search goes
     toward 10036's goal cell (198,137). `internalFindPath` gives up early
     there, because 10036 already claims that cell. The search then runs on
     through `findClosestPath`/the hierarchical searches and allocates 24
     cells, where the port allocated 20. That is the first logic CRC
     difference, the pathfinder's `m_cumulativeCellsAllocated` at 36359, and
     881's transforms drift from 36360. Test:
     `crates/logic/tests/dozer_closest_mine.rs` puts a far mine and then a
     near mine in the bored dozer's partition cell. The far one is found
     first. The test fails without the fix. Old first mismatch: `CRC
     MISMATCH computed frame 36400 recorded frame 36411 player 2 expected
     BCF28C6D actual 91EEC042` (crc checks 364). New first mismatch: `CRC
     MISMATCH computed frame 42600 recorded frame 42611 player 2 expected
     4FE99BFA actual A0C10BB9` (crc checks 426).
279. A neutron missile normalizes its heading z first.
     `NeutronMissileUpdate::doAttack` normalizes the missile's forward
     vector, `trueDir.Normalize()`
     (`reference/ea-NeutronMissileUpdate.cpp:365-366`), before it builds
     `m_accel = speed * trueDir - damping * m_vel`. Retail inlines that
     `Normalize` at VA 0x6a424d, and the inlined copy sums the squares as
     `z*z + y*y + x*x`. That is the reverse of `Length2`'s source order and
     of the out-of-line `Vector3::Normalize` at 0x42ea50, which
     `calcTransform` calls and which sums `x*x + y*y + z*z`. Each partial
     sum rounds to 24 bits, so the two orders can give lengths an ulp apart.
     The inverse square root is the same fast `0xbe6eb508` routine with
     three Newton steps that the port's `inv_sqrt` already follows. The port
     now uses a z-first `normalize_vector_inlined` for `trueDir` only.
     `calcTransform`'s two normalizations keep the x-first order. In
     00-31-22, NeutronMissile 18303 (player 2, launched at frame 42485)
     matched retail's transform bit for bit through 42597. At 42597 the
     x-first sum gave `trueDir` (3F792450, BE6B2133, 3C3FA0A1), while
     retail's z-first sum gives (3F79244F, BE6B2132, 3C3FA0A0). The
     velocity's y then came out C0928C40 instead of C0928C3F, so at 42598
     the transform's y translation was 44266E3A where retail has 44266E3B.
     That was the first logic CRC difference. The rotation and the x and z
     translations still matched. Retail transforms are from the `mkxf.sh` XF
     logger (frames 42590-42598); the rng draws match through the window.
     Test:
     `ai::missile::tests::the_neutron_missile_normalizes_its_heading_z_first`
     (in `crates/logic/src/ai/missile.rs`) pins both orders' bits for that
     vector. Old first mismatch: `CRC MISMATCH computed frame 42600 recorded
     frame 42611 player 2 expected 4FE99BFA actual A0C10BB9` (crc checks
     426). New: no mismatch; the replay runs to the end with `crc checks
     554`.
280. **A unit that leaves the partition manager during the contact list
     drops its other contacts** (`PartitionData::detachFromObject` →
     `PartitionContactList::removeSpecificPartitionData`,
     PartitionManager.cpp:2320-2330, 2501-2511). While
     `PartitionManager::update` processes the contact list, an object whose
     data is detached (a unit entering a tunnel or other container in an
     earlier, newer contact) has every remaining contact naming it nulled,
     so those pairs neither collide nor re-dirty the other object. The port
     kept processing them: in 18-13-02 at 33281 quad cannon 19467 entered
     tunnel 1114, and its later contact with 22121 still collided and
     re-dirtied 22121 before 15848. From 33282 the dirty list's order was
     flipped against retail's (oracle hook at 0x51d62f logging every popped
     PartitionData), so at 33288 15848 was re-celled before 22121 looked for
     collisions and the stale coi in their shared cell no longer gave
     retail's 15848↔22121 contact, so 15848 was not blocked.
     `PartitionManager` now records objects unregistered while the contact
     list is processed (`contact_list_removed`) and skips their pairs. Test:
     crates/logic/tests/partition_contact_removed.rs (fails without the
     fix). 18-13-02: first mismatch 33300 → none (all 360 CRC checks match,
     41032 frames).
281. **Neutron missile blast distance sums y², z², x².**
     `NeutronMissileSlowDeathBehavior::doBlast` (1.04 at 0x65e6a9) inlines
     `forceVector.length()` as `sqrt(y*y + z*z + x*x)`, not in x, y, z
     order. The falloff damage `maxDamage * (1 - (dist - inner) / (outer -
     inner + 0.01f))` therefore takes a distance that can differ by one f32
     ulp. In 12-11-35 a neutron missile's sixth ring dealt 2138.0388
     (retail) instead of 2138.0391 to GLAArmsDealer 159 at frame 79757,
     which left its health 8 ulps off (0x43C63C48 against 0x43C63C40). The
     port now sums in retail's order. Regression test:
     `neutron_missile_slow_death.rs`
     `the_blast_distance_sums_y_then_z_then_x_squared`, which fails with the
     old order. 12-11-35: first mismatch was 79800 (recorded 79811); the
     replay now matches to its end (991 CRC checks).
282. **`WWMath::Float_To_Int_Floor` wraps its integer mask as the x86 build
     does** (wwmath.h:1038-1052). It is the bit-twiddling floor, not an x87
     `fistp`: `imask = (1<<(31-exponent))-1`. On x86 `shl` takes the count
     modulo 32, and for |f| in [1, 2) (exponent 0, count 31) `1<<31` is
     INT_MIN, so the subtraction wraps to INT_MAX; for |f| in [2^-32, 2^-31)
     the count 63 likewise becomes 31. The port already shifted with
     `wrapping_shl` but subtracted with `-`, which panics in debug builds
     (port-tools `retail_kana_replay_crcs_match`, art.rs:708) and wraps only
     in release. It now uses `wrapping_sub`, so both builds give retail's
     value; results are unchanged in release. Test:
     `art::tests::float_to_int_floor_wraps_its_mask_for_magnitudes_from_one_to_two`
     (1.0, ±1.5, -1.0, -2.0, 0.5, ±2^-32; panics without the fix in debug).
283. Patched path start cell. `Pathfinder::patchPath`
     (reference/ea-AIPathfind.cpp:10394-10414) shifts the start cell of a
     unit between cells a cell east (it adds the half cell to x twice, never
     to y) and passes it to `allocateInfo` for the cell the unit stands on.
     `allocateInfo` only gives a *new* info those coordinates; a cell that
     already has an info keeps its own. A ground unit's own position is
     marked on the cell it stands on, so in practice the search starts from
     that cell. The port always searched from the shifted cell. The
     move-away search already had this rule (c1fa280); `patch_path` now has
     it too. Evidence (Golden, window bgold-rng53100): tunnel defender 12997
     is blocked and stuck at 53122 and patches its path. Retail's patched
     path steps from the unit straight to the old path's diagonal cell
     (3290.5, 2840.5) (the `computePointOnPath` dump has 5 segments). The
     port's went around through (3300.5, 2860.5) and (3290.5, 2850.5) (7
     segments), so the unit turned the other way and its transform split at
     53126. Change: `pathfind::search::patch_path` sets the start alias only
     when the parent cell had no info. Regression test:
     `crates/logic/tests/patch_path_start_cell.rs` (fails without the fix
     with the same one-cell detour). First mismatch: Golden 53200 (recorded
     53235) → 55200 (recorded 55234). 366648 (13501 frames) and 00-03-45
     (20866) still complete.
284. Height above the terrain is cached until the object moves.
     `Thing::getHeightAboveTerrain` computes
     `Object::calculateHeightAboveTerrain` (the position's z less
     `getLayerHeight` on the object's layer) once and keeps it in
     `m_cachedAltitudeAboveTerrain` while `VALID_ALTITUDE_TERRAIN` is set.
     `isAboveTerrain` and `isSignificantlyAboveTerrain` read it.
     `setPosition` and `setTransformMatrix` clear the flag. `setOrientation`
     keeps it, and `setPositionZ` adjusts it by the change in z. Nothing
     clears it when the terrain under the object changes, for example when
     `flattenTerrain` lowers the ground for a new structure, or when the
     object's layer changes. The port measured the height afresh at each
     check. In 15-07-24, missile defender 25192 stood still on the ground,
     and at 36418 the terrain under it dropped by 1.25. Retail's physics
     update still saw the cached height of 0: the unit was not significantly
     above the terrain, so it took lateral friction. Then the ground slam
     put it back on the lowered ground with a z velocity of −0.0711. The
     port saw 1.25 > 0.64, treated the unit as airborne, skipped the legs'
     motive force and friction, and ended the frame at a different x and y.
     Its transform CRC differed at 36419. The port now keeps
     `Object::altitude_cache`, which `set_position`, `set_transform_matrix`
     and `set_transform` clear, and `ai::height_above_terrain` fills it. The
     physics update's `airborneAtStart` and `airborneAtEnd` (end: after the
     new transform, which recaches), `isSignificantlyAboveTerrain`, and the
     `isAboveTerrain` sites read it: bridge damage, demo trap, flight deck,
     parking place, capture, slow death, crate collide, and jet guard/combat
     drop. Locomotion's `heightAboveSurface` calls `getLayerHeight`
     directly, so it stays uncached. 15-07-24's first recorded mismatch
     moves from 36500 (recorded 36511) to none: it replays to the end (85582
     frames, 855 CRC checks, no mismatch).
285. Stealth mood delay and special-power stealth.
     `AIGroup::groupMoveToPosition` and `groupIdle` (AIGroup.cpp:1759-1779,
     2105-2125) put off a combat stealth unit's next mood check, with a
     `GameLogicRandomValue(0, LOGICFRAMES_PER_SECOND)` draw, only when
     `AIUpdateInterface::canAutoAcquireWhileStealthed` is false. That
     function (AIUpdate.cpp:4483-4488) is true when the object's stealth is
     `GrantedBySpecialPower`, before it looks at the AI's `Stealthed` flag.
     Every unit that is a GPS Scrambler candidate inherits
     `DefaultThingTemplate`'s `ModuleTag_DefaultStealthUpdate`
     (`GrantedBySpecialPower = Yes`), so a unit the scrambler has given
     `CAN_STEALTH` never takes the delay. The port read only the data flag
     ("a special-power grant is not modelled"). Evidence (Golden, window
     bgold-rng55100): at 55196 a player moves inferno cannons 17970 and
     17686, which hold `CAN_STEALTH` from the scrambler. The port drew twice
     from `group.rs` (the stealth delay); retail drew nothing there, and the
     random stream split. Change: `ai::group::delay_stealth_mood_check`
     answers `canAutoAcquireWhileStealthed` from the stealth module's
     `granted_by_special_power` first, as `ai::mood` already does.
     Regression test:
     `w58_dispatch_orders::a_special_power_stealth_grant_does_not_delay_the_mood_check`
     (fails without the fix). First mismatch: Golden 55200 (recorded 55234)
     → 56600 (recorded 56631). 366648 (13501 frames) and 00-03-45 (20866)
     still complete.
286. **`MSG_DO_FORCEMOVETO` (1070) is a group move.**
     `GameLogicDispatch.cpp:788-800` has its own case with the body of
     `MSG_DO_MOVETO` (`:804-817`): release temporary weapon locks, then
     `groupMoveToPosition(&dest, false, CMD_FROM_PLAYER)`. The community
     source (`onDoForcemoveto`) is the same. There is no locomotor or
     ignore-obstacle flag on the logic side. The "force" exists only in the
     client, which drops the picked object so the click is evaluated as a
     position (`CommandXlat.cpp:1453-1459`, `:886-889`). The port adds 1070
     to the move arm. Test: the same order sent as 1070 and as 1068 leaves
     identical machines and, 60 frames on, identical positions.
287. **`MSG_DO_GUARD_OBJECT` (1073) guards the object through the existing
     guard machine.** `GameLogicDispatch.cpp:847-860`: an id that finds no
     object ends the case; otherwise `groupGuardObject(obj, mode,
     CMD_FROM_PLAYER)` (`AIGroup.cpp:2522-2537`) calls `aiGuardObject` on
     every member with an AI, in list order. `privateGuardObject`
     (`AIUpdate.cpp:4092-4111`) ignores an immobile or disabled unit and a
     projectile, then clears the machine and enters `AI_GUARD`. The guard
     machine's object variant was already ported for scripts
     (`GuardTarget::Object` in `ai/guard.rs`); nothing in it changed. New
     `ai_guard_object` applies `isAllowedToRespondToAiCommands` and the
     railed transport's player filter before `ai_guard`. Tests: both members
     guard the object with the message's mode; a unit with
     `ForbidPlayerCommands` keeps its state; an unknown id is consumed and
     changes nothing; after 90 frames a guard has closed on the guarded
     object and is still guarding.
288. **`MSG_GET_HEALED` (1063) enters an allied heal pad.**
     `GameLogicDispatch.cpp:1122-1136`: an id that finds no object ends the
     case; otherwise `groupGetHealed` (`AIGroup.cpp:2352-2363`) calls
     `aiGetHealed` on every member with an AI. `privateGetHealed`
     (`AIUpdate.cpp:3735-3745`) returns unless
     `ActionManager::canGetHealedAt` allows, then issues `aiEnter(healDepot,
     cmdSource)`, a command of its own. `can_get_healed_at` follows
     `ActionManager.cpp:331-379` in order: ally, pad alive, neither under
     construction, pad not sold, INFANTRY, HEAL_PAD, not fogged for a
     human's unit unless a script asks, and health below maximum. New
     `AiCommand::GetHealed`, so a jet, Chinook or hacker that keeps a
     command for later replays it through `private_get_healed`. The idle
     heal search (`AutoFindHealingUpdate`) keeps its existing
     `ai_get_healed` entry untouched. Tests: of a hurt rifleman, a whole
     one, a hurt vehicle and a hurt unit that forbids player commands, only
     the first enters, walks in and gains health. A non-heal-pad contain, an
     enemy's pad, a sold pad and a dead pad are refused, as is an unknown id
     or an empty selection. A fogged pad is refused for the player and
     accepted for a script.
289. **MSG_DO_GUARD_POSITION: units that take no player commands ignore
     it.** `ai_guard` now refuses player-sourced commands as upstream does:
     a dead object does nothing; an object whose AIUpdate has
     `ForbidPlayerCommands` ignores a guard command from the player
     (`AIUpdate.cpp:2610-2615`, `isAllowedToRespondToAiCommands`); a
     RailedTransportAIUpdate object ignores every player command except
     EXECUTE_RAILED_TRANSPORT and EVACUATE
     (`RailedTransportAIUpdate.cpp:263-267`). Script, AI and internal
     sources are unaffected. Test:
     `guard_position_is_refused_by_units_that_take_no_player_commands`.
290. Inlined length and normalize summation order. Retail inlines
     `Coord3D::length`, `Coord3D::normalize` and `Vector3::Normalize` at
     most logic call sites, and the compiler picks the order of the squared
     terms per site. Only the out-of-line `Vector3::Normalize` keeps source
     order (x, y, z). At PC24 each partial sum rounds to 24 bits, so a site
     matches only if the term added last is the same. The audit is in
     `target/tmp/forkAP3-audit.md`. It scanned the rng build's disassembly,
     so or16 itself was not re-checked. These sites now follow retail: **x
     added last** (`(z*z + y*y) + x*x`): spectre gunship deployment,
     override and strafe distances, plus its normalize; railroad distances;
     tensile formation `initLinks` length and the per-link tensor normalize;
     parking place and flight deck runway takeoff distance; stealth vision
     distance; both `SlavedUpdate` normalizes and `MobMemberSlavedUpdate`'s
     `nuPos.length()`; the pathfind layer's bridge direction normalize; dumb
     projectile flight-path adjust, which retail also re-takes the sqrt for.
     **y added last** (`(x*x + z*z) + y*y`): `computeAttackPath`'s
     goal-offset length and `MobMemberSlavedUpdate`'s `goalDelta.length()`.
     **Radius damage:** the damage vector is normalized z-first and the dot
     product sums z, y, then x. Fork AG separately fixed
     `NeutronMissileSlowDeath::doBlast`, which sums y², z², then x². Three
     retail sites are still unmapped (0x658a88, 0x6899ab, 0x6c0429), and
     squared-distance compares were not audited.
291. MSG_DOZER_CONSTRUCT_LINE builds a line of structures.
     `GameLogic::logicMessageDispatcher` shares the MSG_DOZER_CONSTRUCT case
     with MSG_DOZER_CONSTRUCT_LINE (GameLogicDispatch.cpp:1388-1421): the
     constructor is the selection's single object, argument 0 the template,
     1 the start, 2 the angle, and for the line argument 3 the end, which
     goes to `BuildAssistant::buildObjectLineNow(constructor, place, &loc,
     &locEnd, angle, constructor->getControllingPlayer())`; the
     PlaceBuilding sound is the client's. `buildObjectLineNow`
     (reference/ea-BuildAssistant.cpp:454-478) asks `buildTiledLocations`
     (:1114-1218) for places `2 * MajorRadius` apart, `REAL_TO_INT(length /
     size) + 1` of them capped at `TheGlobalData->m_maxLineBuildObjects`
     (stock 50), with the 2D vector's `Coord3D::length` and `normalize`. The
     start is used as given; each later place is `v * (size * i) + start` on
     the ground and must pass `isLocationLegalToBuild(USE_QUICK_PATHFIND |
     TERRAIN_RESTRICTIONS | CLEAR_PATH | NO_OBJECT_OVERLAP |
     SHROUD_REVEALED, builder, NULL player)`, the first failure ending the
     line. All places are computed before any is built; each is then built
     by `buildObjectNow` with the same constructor.
     `isLocationLegalToBuild`'s SHROUD_REVEALED test (:924-939) runs right
     after the map-extent test: the cell must be CELLSHROUD_CLEAR for the
     builder's controlling player (index -1, so shrouded, without a
     builder). A NULL player skips the skirmish AI's extra room in
     `isLocationClearOfObjects`. Before: the dispatcher stopped with
     "MSG_DOZER_CONSTRUCT_LINE (1050): BuildAssistant::buildObjectLineNow is
     not ported"; `is_location_legal_to_build` had no SHROUD_REVEALED option
     and needed a player; the instant branch of `buildObjectNow` assumed an
     AI player (`expect("a computer player")`), where retail asks `if (m_ai)
     m_ai->onStructureProduced(...)`. Now:
     crates/logic/src/dispatch/economy.rs handles 1050;
     `ai_player::build_object_line_now` and
     `build_assistant::build_tiled_locations` port the two functions;
     `MinefieldGlobals::max_line_build_objects` carries the global;
     `is_location_legal_to_build` takes an optional player and has
     `SHROUD_REVEALED` (0x10) and `USE_QUICK_PATHFIND` (0x08, no effect, as
     in retail, whose CLEAR_PATH always asks `isQuickPathAvailable`).
     Reachability: no stock CommandSet holds a LINEBUILD button
     (Command_ConstructAmericaWall, Command_ConstructChinaConcreteWall and
     Command_ConstructGLABurningBarricade exist only in CommandButton.ini),
     so with stock data `isPossibleToMakeUnit` refuses every place and the
     message has no logic effect; a modded command set or the port's own
     client gets walls. The length and division are plain f32; their x87
     evaluation was not audited against the binary. Tests:
     crates/logic/tests/dozer_construct_line.rs (tiling to the end, the cap,
     an immobile block ending the line, shroud leaving only the start, a
     dozer without the button building nothing).
292. A human's buildObjectNow builds nothing over an unmovable object.
     `BuildAssistant::moveObjectsForConstruction`
     (reference/ea-BuildAssistant.cpp: 1416-1497) returns FALSE when any
     object on the site (not a mine, inert, always selectable or removable)
     is an enemy of the builder's player or has no AI, still moving every
     movable one; `buildObjectNow` (:359-365) then returns NULL for a
     `PLAYER_HUMAN` owner ("ai gets to cheat"), before the dozer's construct
     task or the instant object. The port ignored the result, so a human's
     dozer (MSG_DOZER_CONSTRUCT) took a construct task over, for example, an
     enemy infantryman or a neutral object without AI. Now the move answers
     whether all could move, and a human's build makes nothing when not;
     `AIPlayer::buildStructureNow` skips its follow-up for a NULL object as
     retail's `if (bldg)` does. Test: dozer_construct_line.rs
     `a_human_s_place_with_something_unmovable_on_it_is_not_built`. Still
     not kept in the instant branch (unchanged, pre-existing):
     `onStructureConstructionComplete`'s
     `friend_adjustPowerForPlayer(TRUE)`, score and script notification, and
     `onStructureProduced`'s build-list match.
293. A player's located or targeted special power waits for its recharge.
     `AIGroup::groupDoSpecialPowerAtLocation` and `...AtObject`
     (reference/checkouts/ea/GeneralsMD/.../AI/AIGroup.cpp:2676-2756) fire a
     member's module only when it has one for the power and
     `ActionManager::canDoSpecialPowerAtLocation` / `...AtObject` with
     `CMD_FROM_PLAYER` and `checkSourceRequirements` pass
     (Common/RTS/ActionManager.cpp:1460-1660): `hasSpecialPower` of the
     type, `getPercentReady() >= 1` (which starts a shared power's player
     frame), then the kind rules (location: no drop into water, damaging
     kinds not into the shroud, spy satellite / radar scan / spy drone /
     helix napalm only `isPointOnMap`, Baikonur always, object-target kinds
     never; object: live target first, then the charge, then
     `isObjectShroudedForAction` and the per-kind target rules), and the
     member then clears its undetected defector flag. The port's
     MSG_DO_SPECIAL_POWER_AT_LOCATION / _AT_OBJECT handlers went straight to
     the module, so a command center's spy satellite scan clicked again 90
     frames after the first made a second SpySatellitePing (c1 and c4, frame
     181). The client-side checks in client_action.rs now share their kind
     rules with the logic gates, and `isPointOnMap` is now
     `Region3D::isInRegionNoZ` of `getExtent` (strict, from the origin)
     instead of "inside a partition cell". Kept: the at-object form still
     adds COMMAND_FIRED_BY_SCRIPT to the options (retail passes the
     message's options to `mod->doSpecialPowerAtObject`); unchanged, not
     measured. Tests: special_power_dispatch_readiness.rs
     `a_location_power_waits_for_its_recharge_before_a_click_uses_it`,
     `a_spy_satellite_off_the_map_is_not_used`.
294. A human's dozer or worker construct checks the player and the site.
     `DozerAIUpdate::construct` / `WorkerAIUpdate::construct`
     (Object/Update/AIUpdate/DozerAIUpdate.cpp:1656-1686,
     WorkerAIUpdate.cpp:357-392), unless rebuilding: a `PLAYER_COMPUTER`
     dozer builds unchecked, a computer's worker needs
     `isLocationLegalToBuild(CLEAR_PATH | NO_OBJECT_OVERLAP)`, and a human's
     builder needs `BuildAssistant::canMakeUnit == CANMAKE_OK`
     (BuildAssistant.cpp:1303-1349: not script-disabled/unpowered,
     `isPossibleToMakeUnit` (which includes `canBuildMoreOfType`), the
     money) and `isLocationLegalToBuild(TERRAIN_RESTRICTIONS | CLEAR_PATH |
     NO_OBJECT_OVERLAP | SHROUD_REVEALED)` for the builder with a null
     player. A refusal returns NULL after `buildObjectNow`'s `aiIdle`, with
     nothing made or paid. The port's `construct` skipped all of it, so a
     human's structure was placed on a fogged site (c1/c4 supply centers at
     1035/1125, SHROUD_REVEALED: the cell was fogged, current shroud 0) and
     in c3 (1245), c5 (4275), c6 (frame 30) where retail refused.
     `canMakeUnit`'s ProductionUpdate gates (special-power construction
     button, `canQueueCreateUnit`) are not ported: no constructor has a
     ProductionUpdate. Tests: dozer_construct_line.rs
     `a_human_s_dozer_constructs_on_a_revealed_site_it_can_pay_for`,
     `..._does_not_construct_where_it_has_not_revealed`,
     `..._does_not_construct_what_the_player_cannot_pay_for`.
295. A worker still forced into wanting supplies stays a supply truck
     through a construct. `WorkerAIUpdate::exitingSupplyTruckState` (called
     by `construct`, WorkerAIUpdate.cpp:405-407,464-480) and the end of
     `newTask` (:675-688) each `aiIdle` a worker whose worker machine is
     `AS_SUPPLY_TRUCK` and `setState(AS_DOZER)`. `internalSetState` checks
     the new state's transitions at once (StateMachine.cpp:563-652), and
     `ActAsDozerState`'s `supplyTruckSubMachineWantsToEnter`
     (`isForcedIntoWantingState() || AI_DOCK`) sends a worker that is still
     forced (a new one, `setForceWantingState` on leaving its factory)
     straight back to `AS_SUPPLY_TRUCK`, so `newTask` idles it a second time
     (one more `AIIdleState::onEnter` sleep-offset draw).
     `ActAsSupplyTruckState::onExit()` and `ActAsDozerState::onExit()` do
     not override `State::onExit(StateExitType)`, so the machine never calls
     them and the supply-truck machine keeps its state. The port set the
     worker to a dozer and the truck machine to ST_BUSY, so c2's worker,
     told to build an arms dealer at frame 990 right after leaving its
     command center, drew one idle offset fewer (RandomSeed and the
     PlayerList CRC differed at 991, objects equal). Test:
     worker_player_path.rs
     `a_forced_worker_told_to_construct_stays_a_supply_truck_and_idles_twice`.
296. **`aiEvacuate` goes through `aiDoCommand`** (`AIGroup.cpp:2475-2508`,
     `ea-AIUpdate.cpp:2759`). New `AiCommand::Evacuate`.
     `ai::evacuate::ai_evacuate` and `evacuate_command_passes` first ask
     `isAllowedToRespondToAiCommands`, then pass the command to the
     overrides (`jet::intercept_command`). An assault transport's default
     arm resets the transport for a non-AI source
     (`AssaultTransportAIUpdate.cpp:83-115`). So a Listening Outpost told to
     attack-move and then evacuate no longer resumes the attack move. This
     was the extra idle draw at d3 frame 3995. The script team-evacuate uses
     the same gate. Test:
     `assault_transport_follow_path::a_player_evacuate_forgets_an_attack_move`.
297. **Chinook `AICMD_EVACUATE`** (`ChinookAIUpdate.cpp:1313-1325`). Not
     landed: it lands first and keeps the command. Landed: the command
     passes through and only the pending command is cleared. Test:
     `chinook_evacuate::a_chinook_not_landed_lands_before_it_evacuates`.
     Effect: d1's first divergence moved from 5409 to 5494.
298. **`aiDock` goes through `aiDoCommand` too.** New `AiCommand::Dock`,
     re-dispatched by `jet::do_command`. A landed Chinook takes off before
     it docks (default arm, `ChinookAIUpdate.cpp:1328-1340`). A parked jet
     keeps the dock for after its take-off. A player's dock cancels a
     worker's task. A dock from outside the AI resets an assault transport.
     The gate now also refuses a player's command to a ForbidPlayerCommands
     module. Test:
     `chinook_evacuate::a_landed_chinook_takes_off_before_it_docks`.
     Fixture change: `jet_docking::an_immobile_jet_does_not_dock` and
     `a_disabled_jet_does_not_dock` asserted that the jet's AI state stayed
     unchanged. Retail `JetAIUpdate::aiDoCommand` stores every command
     (`m_mostRecentCommand.store`, `JetAIUpdate.cpp:2412-2413`) before the
     base `privateDock` refuses. Both tests now assert that the jet is still
     idle and keeps the dock as its most recent command.
299. ChinookAIUpdate::isIdle / isAvailableForSupplying check the live
     `OpenContain::hasObjectsWantingToEnterOrExit` while landed. The port
     used a flag cached at the Chinook's own update. New `ai::is_idle_now`;
     every `ai(..).is_idle()` caller uses it (21 sites, plus contain/spawn
     exit, team idle, supply transitions). d1: the rider now exits at its
     own cell, 0 pathfinder cells as in retail. First divergence 5494 ->
     5545 -> 5813. Test: tests/chinook_exit_wanting.rs.
300. SpecialAbilityUpdate::isWithinStartAbilityRange with
     ApproachRequiresLOS uses iterateObjectsInRange
     (SpecialAbilityUpdate.cpp:877-890). The partition cell search sees only
     cells within worldToCellDist(range), so a large target whose cell lies
     beyond that is not in range yet. d1: 5813 -> 8134. Test:
     lotus_capture_line_of_sight
     `a_target_beyond_the_searched_cells_is_not_yet_in_range`.
301. TeamInQueue::~TeamInQueue activates its team (AIPlayer.cpp:3533-3534).
     Ported for the reinforcement entry that checkReadyTeams deletes, and
     for checkQueuedTeams' disband when the team is the player's default
     team. d5: an unbuilt reinforcement entry for "GLA Behavior: Guard
     Tunnel2" started that team at 9057 (OnCreate at 9058 ->
     TEAM_GUARD_IN_TUNNEL_NETWORK). The port waited for the 60 s timeout
     (9146). First divergence 9058 -> 10620. Test: reinforcement_join_team
     `a_reinforcement_entry_activates_its_team_when_deleted`.
302. forkAS5: PartitionFilterRejectBuildings sees a garrison's apparent
     controller in mood and guard scans.
     `PartitionFilterRejectBuildings::allow` takes the structure's player
     from `contain->getApparentControllingPlayer(myPlayer)` before falling
     back to `getControllingPlayer()`
     (`reference/community-PartitionManager.cpp:5017-5027`). A neutral
     building held only by undetected `STEALTH_GARRISON` riders appears to
     non-allies as its original (civilian) team, so it is not an enemy's
     building and is rejected. The port had three copies of this filter.
     `ai::rejects_building` (used by `EnemyNearUpdate` and hunt) already
     used the apparent controller. The mood scan's `allow_building`
     (`ai/mood.rs`) and the retaliating guard's `retaliate_allow_building`
     (`ai/guard.rs`) used the building's current controller, with a stale
     comment that no garrison is occupied. Both now call
     `ai::rejects_building`. That function is the faithful one: it also
     checks the team-relation override in `Player::getRelationship`.
     Evidence, Golden frame 56545: Tank hunter 17952 (player 6, human) went
     idle at 56542 and ran its idle mood scan at 56545 (qualifiers 0x37). In
     the port the scan acquired TallTower02 (68). The tower was civilian
     until Pathfinder 19217 (player 2, STEALTH_GARRISON, undetected) entered
     it at 56457. The acquire reset the launcher's `m_maxShotCount` to
     NO_MAX_SHOTS_LIMIT: 2147483647 in the port against retail's 2147483646.
     Two rng-build oracle hooks (`scratchpad/AS/mkmoodres.sh`, `mkfilt.sh`):
     Retail's `findClosestEnemy` returned null for 17952 at 56545. For
     object 68, the partition filter loop passed LiveMapEnemies (vtable
     0x951978) and then stopped at vtable 0x951B44. That vtable is the
     RejectBuildings filter (it is set by the constructor 0x521c30 that
     findClosestEnemy calls). Test:
     `crates/logic/tests/disguised_targets.rs`
     `a_neutral_building_hiding_a_stealth_garrison_is_not_acquired`. Setup:
     a computer hunter's idle scan; a neutral bunker that its human enemy's
     rider entered through `AIEnterState`. With a STEALTH_GARRISON rider,
     the bunker is not acquired. Without the fix the scan acquires it. With
     an ordinary rider, the bunker is acquired. Mismatches: Golden: old
     56600 (recorded 56631), new **57500** (recorded 57534). 366648 and
     00-03-45 still complete (13501 and 20866 frames). Not changed: The
     port's `apparent_controlling_player` evaluates the hide condition live.
     Retail latches it in `m_hideGarrisonedStateFromNonallies` whenever it
     recalculates. A recalculation happens: when a rider is contained or
     removed; when `StealthUpdate` sees the first rider's detection change.
     The two only differ if DETECTED changes without that update (for
     example the `m_stealthAllowedFrame` early return). That case was not
     needed here and has no test, so I left it out.
303. Skirmish AI's enemy (d1 8134 +4 cells): `Player::getCurrentEnemy` is
     `AISkirmishPlayer::getAiEnemy`, which recalculates every 5 s; a
     campaign AI's is null (Player.cpp:1173-1176). New
     `ai_player::current_enemy`. It is used by the script engine's skirmish
     enemy, the ENEMY_INNER/OUTER perimeter trigger conditions and the
     skirmish approach path. As a result, `trigger_named`,
     `skirmish_enemy_player` and `skirmish_approach_waypoint` now take `&mut
     ctx`. Test: `the_approach_path_looks_for_the_enemy_again_when_due`.
     Fixture changes (assertions unchanged):
     tests/skirmish_approach_path_actions.rs: the fixture players are now
     skirmish AIs (`set_player_type(Computer, true, false)`), and
     `set_enemy` sets `frame_to_check_enemy = frame + 150`. Retail gives a
     campaign AI no current enemy, so the old fixture relied on the port's
     previous wrong fallback. The expected paths are unchanged.
     tests/supply_center_and_nearest_team.rs
     `a_non_cash_generator_uses_the_script_current_players_enemy`: the
     script's current player (the neutral player) is now made a skirmish AI,
     holding `current_enemy` with `frame_to_check_enemy = frame + 150`. In
     retail a player with no `m_ai` has no current enemy
     (Player.cpp:1210-1213), so the old setup was unreachable. The
     assertions are unchanged.
304. Locomotor choice on bridges: `chooseBestLocomotorForPosition` reads
     `getCell(layer,x,y)` (AIPathfind.cpp:1038-1048). `valid_surfaces_at`
     now takes the layer, and the callers pass the object's layer (ground
     for object creation). Test: `pathfind::search`
     `the_locomotor_surfaces_on_a_bridge_are_the_decks`.
305. Tunnel guards (d5 10620; 5 return draws, AITNGuard.cpp:578):
     lookForInnerTarget asks as ATTACK_TUNNEL_NETWORK_GUARD. That type skips
     the range rejection WeaponSet.cpp:736-740 applies to contained,
     immobile and spawn-weapon sources. New
     `is_able_to_attack_specific_object_as_tunnel_guard`. Test: new
     tests/tunnel_guard_attack_range.rs.
306. Parachute container entry: ContainModule arms for ParachuteContain
     (`is_valid_for_entering`, `contain_max`, `add_entering`). These route
     to the existing `parachute::is_valid_container_for` and
     `add_to_contain`. Test: `parachute.rs`
     `an_empty_chute_can_be_entered_and_an_occupied_one_cannot`.
     MobNexusContain is not ported. No retail INI object uses it
     (AngryMobNexus spawns through SpawnBehavior), so players cannot reach
     it.
307. p1 13801 (Missile Defenders): an or16 hook on setWeaponLock and
     killSpecialObjects showed that retail re-locks PRIMARY whenever the
     laser is removed. That includes `createSpecialObject` killing the old
     laser as the next preparation starts, not only `endPreparation`
     (ea-SpecialAbilityUpdate.cpp:1685-1720). The lock now lives in
     `kill_special_objects` (MISSILE_DEFENDER only), so it runs at all 5
     call sites. Test: special_ability_missile_defender.rs
     `replacing_the_laser_for_a_new_preparation_locks_the_primary`.
308. d3 24450 (hunt): `AIHuntState::update`'s scan does
     `m_huntMachine->setGoalObject(victim)`. That is the owning machine's
     goal, which AIAttackState::update passes on to its attack
     (ea-AIStates.cpp:5596-5656). The port now sets `owner_goal`; before, it
     overwrote the attack's own goal. That left a hunter attacking a dead
     structure's rebuild hole. Test: attack_move_transferred_victim.rs
     `a_hunt_that_scans_after_the_kill_attacks_the_hole` (fails without the
     fix).
309. d5 12122 (tunnel guard 751): ported `m_crateCreated`. CreateCrateDie
     tells a killer whose controlling player is a computer of the crate it
     made (CreateCrateDie.cpp:110-121). `checkForCrateToPickup` clears it
     before looking the crate up (AIUpdate.cpp:900-918). It is called where
     retail calls it: the idle, attack-move, attack-follow, hunt and
     attack-squad updates, and the guard/TN-guard crate states. The guard
     and TN-guard idle scans enter their GET_CRATE state when told of a
     crate (AIGuard.cpp:730-734, AITNGuard.cpp:700-704). That state goes
     straight back to returning, so idle is re-entered and its scan time is
     drawn again (the extra draw at 12122). Tests:
     tunnel_guard_attack_range.rs
     `a_kill_tells_a_computer_killer_of_its_crate`
     `a_tunnel_guard_told_of_a_crate_goes_through_its_crate_state` (fails
     without the fix)
310. Clear the goal object and position when an AI idles. d5 18051 (mob
     member 3361). Cause: `privateIdle` calls `StateMachine::clear()`, whose
     `internalClear` forgets the goal object and zeroes the goal position
     (ea-StateMachine.cpp:326-331). `ai_idle_from` kept both. What diverged:
     a mob member idled by its idle nexus kept the position of the aircraft
     it had tried to attack. `MobMemberSlavedUpdate`'s catch-up check
     (`goalDelta.length() > 5 cells`) therefore saw it as already headed
     near the nexus's goal, and it asked for no path. Retail's zeroed goal
     made it move. Evidence: or16 hooks on the catch-up (0x6ae9e2) and on
     `AIStateMachine::clear` (0x5cbe00) showed retail's goal at 0 after each
     `aiIdle`. Test: team_stop_idles_slaves.rs
     `idling_a_slave_clears_its_goal`. Result: d5 now diverges first at
     22747.
311. A thrown away weapon fired from a shared-reload source sets that
     source's weapons. `WeaponStore::createAndFireTempWeapon` and
     `handleProjectileDetonation` allocate a weapon, call
     `loadAmmoNow(source)` and fire it from `source`
     (`reference/community-Weapon.cpp:1609-1638`). Neither call knows the
     weapon is not in the source's weapon set: `reloadWithBonus` and
     `privateFireWeapon` test `sourceObj->isReloadTimeShared()` and, when it
     is set, give every weapon in the source's slots the firing weapon's
     next shot frame and `RELOADING_CLIP` (`community-Weapon.cpp:1993-2027`
     for the reload, `2743-2786` for the shot's delay or auto-reload,
     `2625-2669` for a disarming shot's reload). So a new weapon's instant
     load makes the source's whole set ready at once, and the shot then sets
     it to `now + DelayBetweenShots` (or a clip reload for a clip of one
     that reloads). `BunkerBusterBehavior::bustTheBunker` fires its
     shockwave weapon from the victim, not the missile
     (`community-BunkerBusterBehavior.cpp:186-248`). In crafted e2-air-2v2 a
     stealth fighter's bunker buster struck Lazr patriot battery 493
     (`ShareWeaponReloadTime = Yes`) at frame 13073, during its 2 s clip
     reload: retail's three weapons all went from 13114 to 13073 and the
     battery fired at 13074. An oracle hook on `reloadWithBonus` (rng build
     0x5e52f0, called from `createAndFireTempWeapon` 0x5e3e50 by
     `bustTheBunker` 0x66b110) confirmed the call with source 493, a new
     weapon (ammo 0) and `loadInstantly`. The port's thrown away weapons
     (`fire_temp_weapon_at_object`, `_at_position`, `_at_self`,
     `handle_projectile_detonation`) now do the same: `load_temp_weapon`
     before the damage-type switch, `after_temp_shot` for the delay or
     reload, and `temp_disarm` for a disarming shot. Test:
     `bunker_buster_die.rs`
     `a_shockwave_from_a_shared_reload_victim_resets_its_weapons_to_the_shot_delay`.
312. Locomotor pivot turns keep denormal products in x87 registers.
     `Locomotor::rotateTowardsPosition` with a turn pivot offset turns the
     object by `mtx.mul(tmp, *obj->getTransformMatrix())`
     (`community-Locomotor.cpp:2279-2285`; `Matrix3D::mul`, rng build
     0x443070). The vc6 build sums each element on the x87 stack: precision
     control rounds every product and sum to a 24-bit significand but keeps
     the extended exponent, and only the `FSTP` rounds to `Real`. A ground
     vehicle's Z axis drifts by denormal steps (the physics pitch and roll
     rates are themselves denormal), and there `f32` arithmetic rounds each
     product to a denormal before summing. Crafted e2's Humvee 4314 at frame
     19777: `f32` gives 0x8E6 for the Y row's Z, the x87 0x8E5, which the
     frame's `Rotate_X/Y/Z` carry to the oracle's 0x8EC (the port had 0x8ED;
     oracle transform log, `mkxf.sh`). `Matrix3D::multiply_retail_x87` keeps
     `multiply_retail`'s summation order with that rounding (identical to
     `f32` whenever no intermediate is below `f32::MIN_POSITIVE`); the pivot
     turn uses it. The same drift explained crafted e5's dozer 237 at 15329.
     Tests:
     `art::tests::x87_multiply_keeps_denormal_products_until_the_store`,
     `x87_multiply_turns_a_denormal_z_axis_as_retail`.
313. Double-double x87 arithmetic keeps IEEE zero signs. `X87Dd::mul` and
     `add` (`crates/engine-core/src/fast_math.rs`) lost a negative zero: the
     error terms (`two_prod`'s, `two_sum`'s) are `+0` and `-0 + +0 = +0`.
     The x87 follows IEEE: a zero factor gives the product's signed zero,
     and an exact zero sum is `-0` only for `-0 + -0`. Crafted e5's quad
     cannon 644 (no terrain slope) at frame 16913: `setOrientation` gives a
     Z column of `(+0, +0, 1)`, physics `Rotate_X` of a denormal roll makes
     row 0's Z `-0`, and `Rotate_Y(+0)`
     (`reference/community-matrix3d.h:834-850`, `Row[0][2] = s*tmp1 + c*tmp2
     = -0 + -0`) keeps it `-0` in retail (oracle transform 80000000 at
     16914); the port's `x87_rotate_element` made it `+0`. `mul` with a zero
     factor now returns the IEEE product and `add` an exact zero with IEEE's
     sign; nonzero results are unchanged. Test:
     `fast_math::tests::double_double_arithmetic_keeps_zero_signs`.
314. **e4 11355: `Path::updateLastNode` takes the new point's layer.**
     ea-AIPathfind.cpp:452-458: the last node gets the layer from
     `getLayerForDestination`. The port kept the old layer, so the chase
     path's end on bridge layer 4 was read as ground (findAttackPath cell
     compare). The fix is in path.rs `update_last_node(pos, layer)`, with
     callers in chase.rs (contact weapon) and moving.rs (ultra accurate).
     Test: path.rs `the_last_node_takes_the_layer_of_its_new_point`. e4 now
     diverges at 15425 (was 11355).
315. **Skirmish build selection asks `canMakeUnit(dozer, bldgPlan)`.**
     ea-AISkirmishPlayer.cpp:224-237. Retail calls this at 0x76ba2d with the
     plan chosen so far, not the entry's own plan. A null plan gives
     CANMAKE_NO_PREREQ. Code: dozer.rs `choose_skirmish_build_entry` closure
     gets `(index, chosen)`. skirmish_build.rs uses `can_make_unit`. Test:
     skirmish_power_plant_priority.rs
     `the_dozer_is_asked_about_the_plan_chosen_so_far`. The other closures
     there were adapted to the new signature; their expectations are
     unchanged. This did not move e3 and regressed nothing.
     The two skirmish_build_process.rs tests that built an ordinary entry
     alone (`one_frame_builds_at_most_one_entry_and_updates_the_structure_timer`
     and `a_destroyed_entry_waits_out_the_rebuild_delay`) now make that
     entry a priority build, since retail takes an ordinary entry only after
     one (ea-BuildAssistant.cpp:1307-1308 returns CANMAKE_NO_PREREQ for a
     NULL template, ea-AISkirmishPlayer.cpp:224); their assertions are
     unchanged.
316. **e6 21761: `PowerPlantUpgrade::onCapture` moves the power bonus.**
     reference/checkouts/ea/GeneralsMD/.../Upgrade/PowerPlantUpgrade.cpp:78-106.
     An executed upgrade on a plant that is not disabled does
     `removePowerBonus` on the old owner and `addPowerBonus` on the new one.
     Retail evidence: Energy hooks at 0x5bc560/0x5bc6b0/0x5bc770 show p4
     capturing upgraded Lazr_AmericaPowerPlant 117 at 21759. p3 dropped
     32→16 and p4 gained 16. The port moved only the base 8, so p3's fire
     base build rate differed. Code: capture.rs `on_capture` arm. I removed
     the stale comment "A power plant's upgrade gives no bonus yet". Tests:
     structure_on_delete.rs
     `capturing_an_upgraded_power_plant_moves_its_bonus_too` and
     `capturing_a_disabled_upgraded_power_plant_moves_no_power`. **e6 now
     matches the whole replay (25366 frames).**
317. **d5 22747: Highlander and Undead bodies bind a shared DamageInfo.**
     `HighlanderBody::attemptDamage` (retail 0x6ce5f0) writes `min(amount,
     health-1)` into the caller's `damageInfo->in.m_amount` (`[edi+0x24]`)
     before `ActiveBody::attemptDamage`. UndeadBody.cpp:78-91 does the same.
     ParticleUplinkCannonUpdate's pulse loop
     (ea-ParticleUplinkCannonUpdate.cpp:663-671) reuses one damage info for
     every victim. At 22746, palm tree 254 (HighlanderBody) at 1 hp zeroed
     the pulse for the remnants after it. Retail evidence: an attemptDamage
     hook at 0x6cc5b0 shows in.m_amount going 100 → 49 (tree at 50 hp, frame
     22737) and 100 → 0 (tree at 1 hp, frame 22746) after victim 254. Code:
     new body.rs `attempt_damage_shared` (with `bound_damage_amount`), used
     by the uplink pulse. Test: structure_on_delete.rs
     `a_highlander_body_binds_a_shared_damage_info_for_later_victims`. **d5
     now matches the whole replay.** Not done: other loops that reuse one
     DamageInfo may need the same helper. In the original, these are
     StickyBombUpdate:265, FirestormDynamicGeometryInfoUpdate:257,
     OpenContain:1451, NeutronMissileSlowDeathUpdate:366 and
     TerrainLogic:2389. Weapon.cpp resets the amount for each victim, so it
     is fine. A hive's slaves are not followed by the helper either.
318. e5 21717: fire points use Matrix3D::mul's summation order. **Lead:**
     e5 (toxin FFA4) first diverged at 21717. Avenger 5320 carries an
     AmericaTankAvengerLaserTurret (5321), and the turret's transform was
     one bit off. In the XF hook, the rotation and x/y match; z is 42DB84A7
     in retail and ...A8 in the port. **Cause:**
     `OpenContain::containReactToTransformChange` calls
     `getMultiLogicalBonePosition(..., TRUE)`, which goes through
     `Thing::convertBonePosToWorldPos` (0x55cdc0). That function inlines
     `Matrix3D::mul`'s order: row 0 is (k0+k2)+k1 and rows 1–2 are
     (k1+k2)+k0. The port summed left to right. **Fix:**
     `put_at_fire_points` now uses `Matrix3D::multiply_retail`. So do the
     other pristine-bone → world sites, which are the same retail call:
     parking_place `bone_position_and_angle` spawn-point bones combat-drop
     rope ends **Test:**
     `overlord_turret_riders::a_fire_point_on_a_tilted_container_sums_as_retail`
     uses that frame's Avenger rotation and a bone where the two orders
     differ. It fails on the old code. **Result:** e5 now matches through
     40000.
319. f2 11675: a demo trap finds objects through the partition's cells.
     **Lead:** f2 (Seaside Mutiny) diverged at 11675. GLADemoTrap 485 died
     one frame early, on ChinaClusterMines made that frame. **Cause:**
     `DemoTrapUpdate::update` uses `iterateObjectsInRange(pos, range,
     FROM_CENTER_2D)`, which reads the cell lists. A just-made object is not
     in those lists until `PartitionManager::update`. The port scanned every
     registered object. **Fix:** the scan now goes through
     `partition::objects_in_range_of_position` (ITER_FASTEST order), with
     retail's loop order. That order matters for the friendly-detonation
     early return and break. **Test:**
     `demo_trap_detonation::an_enemy_in_range_...` now has a flat-map
     partition. It checks no detonation before `partition::update` and
     detonation after it. **Result:** f2 now matches all 29417 frames.
320. f5 456: scripted (logical) sounds draw from the logic random stream.
     **Lead:** f5 (Eastern Everglades) diverged at 456 on RandomSeed alone.
     Retail logged an extra `GameLogicRandomValue` at
     `AudioEventRTS.cpp:343`, from the map's `PLAY_SOUND_EFFECT
     ThunderStrikesStereo`. **Cause:** `doPlaySoundEffect`,
     `doPlaySoundEffectAt`, `doSoundPlayFromNamed` and `doSpeechPlay` mark
     their event logical. `AudioManager::addAudioEvent` then draws from the
     logic stream: `generateFilename` draws an index for an AC_RANDOM sound
     effect with sounds, and `generatePlayInfo` draws an attack and a decay
     where the event has them. EA's 1.04 `addAudioEvent` has the same
     early-outs. The port treated these actions as client-only. **Fix:**
     `script_engine::logical_audio_draws` builds a per-event list of draw
     bounds from the AudioEvent infos. `set_logical_audio` stores it on the
     engine. The replay tool and the headless starts call it.
     `load_game_data` reads AudioManager::init's ten INIs into a separate
     store, so the logic's stores and name keys are unchanged. The four
     actions draw. PLAY_SOUND_EFFECT_AT needs a known waypoint and
     SOUND_PLAY_NAMED a known unit. Empty, NoSound and unknown events draw
     nothing. **Assumption, recorded:** every audio type is on, and no
     uninterruptible speech is playing (`getDisallowSpeech`). That matches
     the oracle. **Test:**
     `script_actions_water_defeat_repair::a_scripted_sound_draws_its_logical_random_values`.
     **Result:** f5's first divergence moved from 456 to 36487.
321. e4 15425: signed zeros in the inlined Rotate_X/Y/Z (physics.rs).
     Scorpion 3095 at frame 15424 runs `Rotate_Y(+0)` on a y row of
     (BF7F1C83, 3DAA7E68, -0). Its element is `+0*t1 + 1*(-0)`, which is -0
     + -0 = -0 on the x87. Retail's XF at 15425 has m[1][2] = 80000000. The
     port gave +0 twice over: The double-double product's error term made
     the -0 product +0. `X87Dd::add` (quick_two_sum) turned -0 + -0 into +0.
     Fix: New `x87_rotate_product`: a zero factor gives the plain product,
     which carries FMUL's sign. `x87_rotate_element`: with a zero term, the
     sum is the exact `first + second`. Test: physics.rs
     `a_rotation_by_zero_keeps_a_negative_zero`. Result: e4 now diverges at
     22081 (was 15425).
322. **`AIPlayer::findFactory` clears an entry whose building another player
     controls** (ea-AIPlayer.cpp:1419-1423, `info->setObjectID(INVALID_ID)`,
     with the timestamp untouched). This was documented as "not ported". The
     port now does it in order. The walk stops at the first idle factory, so
     later entries are not visited. `find_factory` now takes `&mut
     NewObjectContext`. `select_team_to_reinforce` walks copies of the
     prototype lists. Test: ai_player.rs
     `finding_a_factory_clears_an_entry_another_player_controls`. **e3 now
     diverges at 34173 (was 11815).** Combined hook evidence: retail p4 ran
     processBaseBuilding at 11814 and built the Arms Dealer 1565; its entry
     was already id 0 at 11634 with its build timestamp 1113 unchanged, so
     the rebuild delay had long expired, where the port's entry still held
     the captured building until 11634 and waited to 12535.
323. **`AISkirmishPlayer::doBaseBuilding` caps the running structure timer
     at 90 frames** (ea-AISkirmishPlayer.cpp:881-883; retail 0x76d170, with
     the cap at 0x76d19f-0x76d1a4). The port used AIPlayer's version for
     skirmish AIs. Test: skirmish_build_process.rs
     `a_skirmish_ai_caps_its_structure_timer_at_three_seconds`, covering
     both the skirmish (90) and campaign (149) cases. On its own this did
     not move e3, and nothing regressed.
324. **`FirestormDynamicGeometryInfoUpdate::doDamageScan` hands one
     DamageInfo to every victim** (retail 0x68bbb9-0x68bc55: one info set
     before the scan), so a Highlander or Undead body's bound carries to the
     victims after it. The scan now uses `attempt_damage_shared`
     (frame_updates.rs). Test: dynamic_geometry_firestorm.rs
     `a_highlander_in_a_firestorm_binds_the_damage_for_later_victims`. Audit
     of the other shared-DamageInfo loops: StickyBombUpdate,
     NeutronMissileSlowDeathUpdate, TerrainLogic,
     OpenContain::processDamageToContained, WaveGuide, Railroad, MissileAI,
     Physics fall, GameLogicDispatch and Weapon.cpp set the amount for each
     victim or use a new info, so they need no change.
325. **`OpenContain`/`TunnelContain::harmAndForceExitAllContained` (a bunker
     buster) hands one DamageInfo to every rider** (retail 0x65d7f3 /
     0x6666e2), so a Highlander rider's bound carries to the riders after
     it. The harm now goes through the shared info (death.rs). Test:
     bunker_buster_die.rs
     `a_highlander_rider_binds_the_busters_damage_for_the_riders_after_it`.
326. f6 33119 (mood wake): matches all 40000 frames. Retail's awaken hook
     (friend_awakenUpdateModule) caught the AI's wake at 33115. The wake
     moves to 33116 and comes from `AIUpdateInterface::joinTeam` (call
     0x5ab680, from AIPlayer's reinforcement path at 0x774356). The cause is
     `AIStateMachine::clear`. It ends with
     `friend_notifyStateMachineChanged`, whose `wakeUpNow` (0x5a8e90) wakes
     an AI that was asleep past the next frame. `ai_team.rs` `join_team` now
     calls `ai::moving::wake_up_now` after the clear. Test:
     `reinforcement_join_team::joining_a_team_wakes_a_sleeping_reinforcement`.
     It fails without the fix (left 14, right 1).
327. f5 36487: matches all 37386 frames. A NeutronBlast unmanned the GLA
     Scorpion 16690. Retail then zeroed its experience (45 to 0) and dropped
     its veterancy, so its health went from 2.49997 to 2.08331. In retail
     this happens in `Object::setDisabledUntil(DISABLED_UNMANNED)`, for any
     non-drone. A carbomb scores the kill for its last damager and dies.
     Otherwise the object gets `setExperienceAndLevel(0)` and AutoHeal
     `undoUpgrade`. The port did this only in `body.rs` `kill_pilot`. The
     block is now moved to `properties.rs` `unmanned_losses`, which
     `set_disabled_until` calls. The `kill_pilot` copy is removed. Test:
     `die_dispatch::a_neutron_blast_takes_an_unmanned_vehicles_veterancy`.
     It fails without the fix.
328. f4 20991 (MissileDefenderMissile speed): matches all frames. The
     missile's goal differed because the scatter random draws ran in a
     different order. That came from a difference in update-heap order first
     seen at frame 20883. At 20883, parachute rider Ranger 3732 lands while
     still HELD. Its physics `onCollide` with the ground tells the chute,
     and `ParachuteContain::onCollide` releases the rider. `onRemoving` then
     has `positionRider` lift him 0.55 off the ground. Retail asks
     `calcSleepTime` last, after all of that. It sees him above the terrain
     and keeps the physics awake (wake 20884). The port computed `asleep`
     before the landing collision and slept forever. `physics.rs` `update`
     now evaluates `calcSleepTime` at the end, with retail's full condition:
     vel and accel zero, no pitch/roll/yaw, not motive, on the ground layer,
     not above terrain (cached height), both overlaps invalid, and
     UPDATE_EVER_RUN set. Test:
     `parachute_landing::a_rider_lifted_off_the_ground_on_landing_stays_awake`.
     It fails without the fix (it gets 1073741823).
329. forkAS6: the toppled-rubble turn in
     StructureToppleUpdate::doToppleDoneStuff keeps the acos and sine
     extended. `StructureToppleUpdate::doToppleDoneStuff` stands the
     building upright at its orientation, then calls
     `In_Place_Pre_Rotate_Z(toppleAngle - origAngle)`
     (`reference/community-StructureToppleUpdate.cpp:307-327`). In the
     retail rng build the function is at `0x6baa70`, with `Coord3D::toAngle`
     and the rotation both inlined: **The angle.** The length and `x / len`
     are rounded to `Real` (the precision control is single). The CRT `acos`
     (`0x8c89e0`, then `0x8e7bd0`) returns its `FPATAN` result on the stack
     and it is not stored. `fchs` and `fsub origAngle` then round the exact
     difference once (`0x6bab71`). The port rounded `toAngle()` to `Real`
     before subtracting. **The rotation.** `fcos` is stored as `Real`, while
     the `fsin` result stays on the stack. Per column, `row0 = c*a - b*s`
     and `row1 = b*c + a*s`, so each sine product is rounded from the
     extended sine (`0x6babda`-`0x6bac54`). The port's generic
     `pre_rotate_z` stores both trig results. The fix adds
     `topple_angle_minus` (built on `x87_acos_ext`) and
     `Matrix3D::pre_rotate_z_x87_sin`. They are used only at this call site.
     Evidence, Golden frame 57422: TallTower02 (68) finished toppling at
     orientation `0x40097703`, toward `(0xBF5848FB, 0xBF08F491)`. The port
     turned it by `0xC097332A`, giving a rubble transform with CRC
     `AB63432B`. Retail's CRC was `A96343AB`. The turn `0xC0973329` (the
     difference rounded once) gives `[BF5848F9 3F08F495; BF08F495
     BF5848F9]`, whose CRC is exactly `A96343AB`. Test:
     `structure_topple::tests::the_rubble_turns_by_the_unrounded_topple_angle`
     pins the turn and the four rotation words. Mismatches: Golden: old
     57500 (recorded 57534), new **59000** (recorded 59034). 366648 and
     00-03-45 still complete (13501 and 20866 frames). Window bgold-rng57400
     now matches through 57504.
330. A PassengersFireUpgrade lets a container's passengers fire.
     `PassengersFireUpgrade::upgradeImplementation` calls the contain's
     `setPassengerAllowedToFire(TRUE)`
     (`reference/community-OpenContain.h:163`). That overrides
     `m_passengerAllowedToFire`, which `OpenContain`'s constructor copies
     from `PassengersAllowedToFire` (`community-OpenContain.cpp:145`). The
     port never ported this upgrade, so `is_passenger_allowed_to_fire` only
     read the template flag. In Golden, the Infantry General's Helix
     (`Infa_ChinaVehicleHelix`, set to `PassengersAllowedToFire = No`) has
     `Upgrade_Infa_ChinaHelixBattleBunker`. At 94273 player 7's
     MSG_DO_ATTACK_OBJECT sends Helix 39787 against FakeGLABarracks 31203.
     In retail, the Chinook passenger loop orders its 8 infantry to attack.
     Their attacks enter idle, which costs 8 AIStates.cpp:1333 draws
     (another 8 come at 94276). In the port, the riders stayed quiet.
     Change `TransportContain` gets a new runtime flag,
     `passengers_allowed_to_fire_set`. `TransportContain` is the state for
     transport, overlord and Helix containers, and for a garrison's
     `OpenContain` part. `upgrade_implementation` handles
     `PassengersFireUpgrade` by setting the flag
     (`contain::set_passenger_allowed_to_fire`).
     `is_passenger_allowed_to_fire` accepts the template flag or the runtime
     flag. Test: `chinook_passenger_attack.rs` has two new tests on a
     `PassengersAllowedToFire = No` transport with a
     `PassengersFireUpgrade`:
     **`a_passengers_fire_upgrade_lets_the_riders_join_the_attack`:** fails
     without the fix.
     **`without_its_upgrade_the_bunker_transport_keeps_its_riders_quiet`:**
     the control case. `object.rs` has two struct literals that now name the
     new field. Results: **Golden:** first mismatch moves from 94300
     (recorded 94326) to 96700 (recorded 96732). The 94200-94304 window
     matches retail in both draws and transforms. **Other replays:** 366648
     matches through all 134 CRC checks and 00-03-45 through all 208.
     **Checks:** fmt, workspace Clippy (`-D warnings`) and the release logic
     suite pass. The patch (`git diff HEAD~1 HEAD`) touches only contain.rs,
     upgrade.rs and the two test files. It does not depend on AS6 and
     applies cleanly to origin/main b87ce59. The Golden numbers above were
     measured with AS6 included.
331. A turretless position shot sets the firing condition before it fires.
     `AIAttackFireWeaponState::update` calls
     `setFiringConditionForCurrentWeapon` before it fires
     (`reference/community-AIStates.cpp:5276-5277`). It does this whether
     the shot is at an object or at a position, "for FX to work correctly".
     The condition matters to the logic as well.
     `W3DModelDraw::getProjectileLaunchOffset` picks its state from the
     drawable's current condition (`findBestInfo(condition)`,
     `community-W3DModelDraw.cpp:3264`). From that state it takes the
     pristine bones of the state's first animation (`:648-665`), so the
     condition decides the launch transform. The port's
     `fire_position_weapon`, the turretless position shot, left this call
     out. The turret path and the victim path already make it. In: Golden
     Toxin tunnel defender 32161 (`Chem_GLAInfantryTunnelDefender`) attacks
     a position (goal 0). At 96607 the port fired its rocket while in
     `ATTACKING | BETWEEN_FIRING_SHOTS_A | USING_WEAPON_A`. That state's
     first animation is `UITunF_STA` (384 frames). Retail fired in
     `FIRING_A`, whose first animation is `UITunF_ATA` (51 frames). The two
     muzzle bones differ in the last bits: m[2][0] is 0x3C2A810E in the port
     and 0x3C2A8132 in retail. So `Chem_StingerMissile` 44369 started a few
     ulps off in its orientation. Its transform CRC first differs at 96608.
     A patched oracle logged retail's XF/PH for 96604-96612: same position,
     different rotation words. Change: `fire_position_weapon` calls
     `set_firing_condition_for_current_weapon` before
     `fire_current_weapon_at_position`, as the turret and victim paths
     already do. Test: `crates/logic/tests/position_shot_launch_bone.rs`
     uses a synthetic art library. The default state's model has its muzzle
     at (2, 0, 4); the `FIRING_A` model has it at (9, 0, 12). A turretless
     position attack must launch its rocket from the `FIRING_A` muzzle.
     Without the fix it leaves from (102, 100, 4). An end-of-frame condition
     check would not catch the bug, because
     `adjust_model_condition_for_weapon_status` sets `FIRING_A` later in the
     same frame. Only the launch reads the condition mid-frame. Results:
     **Golden:** first mismatch moves from 96700 (recorded 96732) to 103100
     (recorded 103165), measured on origin/main 7dc114a plus this patch. The
     96600-96704 window matches retail in draws and per-object CRCs. **Other
     replays:** 366648 matches through all 134 CRC checks and 00-03-45
     through all 208. **Checks:** fmt, workspace Clippy (`-D warnings`) and
     the release logic suite pass. The patch is `git diff HEAD~1 HEAD` on
     top of origin/main 7dc114a.
332. `GameLogic::xfer` version 10 is ported as `game_logic_xfer.rs`, for the
     save and load block of the logic. In order it writes the frame, the
     objects through an ObjectsXfer hook (the journal stays the fallback
     until Object::xfer lands), the campaign snapshot, CaveSystem v1,
     scoring (v2), polygon triggers (v3: count check, id, PolygonTrigger
     v1), the rank level limit (v5), the sell list (v6), buildable overrides
     (v7, name-sorted and ended by an empty name), the three client bools,
     the hulk override and control bar overrides (v8, key '0'+slot then the
     set name), rank points (v9) and the superweapon restriction (v10).
     `game_logic_load_post_process` resolves the cave trackers' contained
     IDs. Deviations: the client flags are written as their reset value
     TRUE; the trigger bounds are written computed with needsUpdate false;
     the pathfinder's newMap is not called on load because the port's
     triggers never move; an empty cave slot is saved as an empty tracker
     where retail crashes; a loaded tracker's nemesis resets, as in retail.
     Tests: unit tests on the cave system and the sell list, and
     `crates/port-tools/tests/game_logic_xfer.rs`, which saves the block of
     a bot skirmish at frame 3000 and of the 12-11-35 replay at frame 20000,
     scrambles it, loads it back, checks that a re-save gives the same
     bytes, and runs 3100 more frames with CRCs equal to the untouched run.
333. A transport's exit on a bridge measures its height from the object's
     layer. `TransportContain::onRemoving` and `DelayExitInAir` decide
     whether the transport is in the air with `isAboveTerrain`, which uses
     `Object::calculateHeightAboveTerrain`, measured from the object's layer
     (reference/ea-Object.cpp:2775-2781). The port used the raw height above
     the ground, so Red Guard riders leaving troop crawler 559 on a bridge
     (g6-airforce-6ffa) got ALLOW_TO_FALL where retail's physics flags
     stayed 0x29. `contain.rs` `remove_from_contain_via_iterator` and
     `is_exit_busy` now call `crate::ai::height_above_terrain`. Test:
     garrison_exit.rs `a_transport_on_a_bridge_is_not_in_the_air`. g6's
     first divergence moves from 6211 to 27590 with the next fix.
334. An airborne locomotor target takes its height from the cached
     `getHeightAboveTerrain()` (reference/ea-AIUpdate.cpp:2299-2303).
     `finish_locomotor` (ai/moving.rs) and the goal-None branch of
     `do_locomotor` (ai.rs) now use the cache. `MissileAIUpdate::update`
     calls `setLayer` after it (ea-MissileAIUpdate.cpp:742-746), and
     `setLayer` keeps the cache, so physics on the next frame still measures
     from the old layer. In g6, missile 2643 changed layer at 8500; at 8501
     the port's height of 0.44 above the bridge layer applied 2D friction
     where retail used the cached height and did not, so retail's vel_y at
     8502 was BFC33E80 against the port's BFC33E7F. There is no unit test: a
     synthetic missile flight crossing a deck at the right height was hard
     to build, and the replay is the evidence.
335. The logic's game state saves and loads through
     `iron_dunes_logic::snapshot::{save, save_reporting, load}` over
     `GameState { list, ctx, triggers, waypoints, campaign,
     rank_points_to_add }`, with
     `iron_dunes_tools::logic_snapshot::LogicSnapshot` (`capture`,
     `restore`, `crc`) as the adapter for LAN desync recovery. The blocks
     use retail's layouts where retail has one: TeamFactory, Players (v8),
     GameLogic (v10, with `Object::xfer` v9 and every module class's xfer),
     ScriptEngine (v5), SidesList and the partition manager. State the port
     keeps that retail does not save travels in port-only blocks
     (IronDunesSlab, IronDunesObjects, IronDunesLogic, IronDunesPlayers,
     IronDunesScripts, IronDunesWorld: random state, update schedules, the
     sleepy heap, partition cells, the pathfinder, AI groups, delayed
     damage). A fresh load clears the list as `prepareLogicForObjectLoad`
     does and rebuilds each object at its saved slot, so a game whose
     objects diverged loads too. Fields retail has but the port does not
     model are written as retail's constructor leaves them, and hash-map
     contents are written sorted. Verified by CRC-identical frames for 3000+
     frames after a load in game_logic_xfer.rs (an in-place skirmish, the
     12-11-35 corpus replay at frame 20000, a GLA campaign mission, and a
     load into another game). The placement survey's expected counts moved
     by 3051 from unported to ported: PreorderCreate, SupplyWarehouseCreate
     and VeterancyGainCreate derive from CreateModule with no members of
     their own (`reference/checkouts/ea/GeneralsMD/.../PreorderCreate.h`,
     `SupplyWarehouseCreate.h`, `ea-VeterancyGainCreate.h`), so
     CreateModule's `m_needToRunOnBuildComplete` is their whole state, which
     the port now keeps. The survey's total of 637,964 is unchanged.
336. A dying object keeps DYING and, when flung, EXPLODED_FLAILING and
     EXPLODED_BOUNCING in its model conditions. `AIDeadState::onEnter` sets
     DYING and `onExit` clears it (reference/ea-AIStates.cpp:1507, 1545),
     and `SlowDeathBehavior` sets EXPLODED_FLAILING on the fling, swaps it
     for EXPLODED_BOUNCING on landing, and clears both and sets PARACHUTING
     when snagged in a tree (ea-SlowDeathBehavior.cpp:310, 423-424,
     438-441). The port never kept these, so a ranger killed under his
     parachute (g6-airforce-6ffa, ranger 13842 died at 27587, the chute
     opened at 27590) read his PARA_MAN bone from the wrong state: opening
     re-reads the bone through `getPristineBonePositions`, `findBestInfo`
     takes `DYING EXPLODED_FLAILING` (bone AIRngr_ADTF2 at frame 0, offset
     (-5.107, 1.992, 9.310)) where the port took RUBBLE PARACHUTING
     (AIRngr_PHG's last frame, about 7 units away). `ai.rs` sets DYING,
     `exit_state_to_clear` clears it, and `slow_death.rs` keeps the exploded
     conditions. Test: slow_death_begin.rs. g6's first divergence moves to
     42327.
337. A garrison caches each damage condition's fire points from that
     condition's art. `GarrisonContain::loadGarrisonPoints` caches the
     `FIREPOINT` bones for all three damage conditions at once
     (`reference/community-GarrisonContain.cpp:1307-1400`). It does this
     with three cumulative `clearAndSetModelConditionFlags` calls on the
     drawable, and restores the flags only at the end: **Pristine:** clear
     `REALLY_DAMAGED`, `RUBBLE`, `SPECIAL_DAMAGED` and `DAMAGED`; set
     `GARRISONED`. **Damaged:** clear `REALLY_DAMAGED`, `RUBBLE` and
     `SPECIAL_DAMAGED`; set `DAMAGED`. `GARRISONED` stays set from the
     previous switch. **Really damaged:** clear `RUBBLE`, `SPECIAL_DAMAGED`
     and `DAMAGED`; set `REALLY_DAMAGED`. `loadStationGarrisonPoints`
     (`:1983`) makes the pristine switch alone. The port wrote its switches
     into `module_conditions`. `art::model_condition` then ORs in the body's
     own damage condition, so the switches could never clear it. A building
     whose points loaded while it was damaged got its damaged art's points
     for every condition, pristine included. In Golden: Tunnel defender
     49611 sits in an enclosing garrison, TallTower02 69, and force-attacks
     ground at (3283.76, 2637.37, 40). The tower is being repaired. Its
     health reaches 350.004/500 at 103013, which is above
     `UnitDamagedThreshold` 0.7, so its damage state goes from damaged to
     pristine. **Retail:** a hook on `removeObjectFromGarrisonPoint`
     (0x661970) shows the next aim entry at 103013 releasing point 12 and
     taking pristine point 0. The tower's center is (3180, 2550, 24.375).
     From the center, a hook on `outOfWeaponRangePosition` shows the terrain
     line of sight fails: `isClearGoalFiringLineOfSightTerrain` returns 0
     and the view is blocked. The attack therefore ends and the defender
     goes idle, which is an extra AIStates:1333 draw.
     `removeInvalidObjectsFromGarrisonPoints` then releases point 0.
     **Port:** all three point sets were the damaged art's. The defender
     stayed on point 12, with the view clear, and kept attacking.
     Change: `art::pristine_bone_transforms_for_condition` looks up bones under an
     explicit condition. `pristine_bone_transforms` is now that function
     called with `model_condition`. `load_garrison_points` applies retail's
     three cumulative switches to the drawable's current condition.
     `load_station_garrison_points` applies the pristine switch.
     Test: `crates/logic/tests/garrison_damage_fire_points.rs`: An enclosing
     bunker starts damaged (90/200 health). Its `GARRISONED` and `DAMAGED
     GARRISONED` arts have different fire points, and its ungarrisoned arts
     have others again. After a GI enters, the cached pristine points must
     be the `GARRISONED` art's and the damaged points the `DAMAGED
     GARRISONED` art's. Without the fix, pristine point 0 is (100, 130, 5),
     the damaged art's point, instead of (130, 100, 0).
     Results: **Golden:** first mismatch moves from 103100 (recorded 103165) to
     127800 (recorded 127817). The 103000-103105 window now matches retail
     in draws and per-object CRCs. **Other replays:** 366648 matches through
     all 134 CRC checks and 00-03-45 through all 208. **Checks:** fmt, logic
     Clippy (`-D warnings`) and the release logic suite pass. The patch is
     `git diff HEAD~1 HEAD` on top of 7dc114a + AS8. Measurements were taken
     on that base. It merges cleanly onto origin/main e340906c, where AS8
     landed as 8f95ed11.
338. A dozer that reaches its build site switches the site from
     `AWAITING_CONSTRUCTION` to `PARTIALLY_CONSTRUCTED` and
     `ACTIVELY_BEING_CONSTRUCTED` before it adds any percent
     (ea-DozerAIUpdate.cpp:349-362,
     `DozerActionMoveToActionPosState::update`; the three are cleared at
     completion, :571-572). The port derived the construction conditions
     from the percent alone, so a site whose dozer had arrived but was still
     heading for its dock point stayed `AWAITING_CONSTRUCTION`. That state's
     model is `NONE` on the AirF supply center, so a Chinook that reserved
     an approach position there loaded no `DockWaiting` bones and fell back
     to the boneless bias. Retail loaded the scaffold model's nine bones.
     The dozer's arrival now sets the two conditions in `module_conditions`
     (dozer.rs `move_to_action_position`), `model_condition` adds
     `AWAITING_CONSTRUCTION` at zero percent only when they are absent
     (art.rs), and `finish_structure_construction` clears all three
     (object.rs). A dozer deleted mid-build leaves both conditions in retail
     too (retail leaves a dozer deleted mid-build both conditions set, and
     the port already matched it). Evidence: crafted5 g5
     (g5-infantry-hackers-2v2) first diverged at 15793 on Chinook 6349's
     transform. The retail transform logger (mkxf) showed the Chinook stop
     turning at 15792 toward about (330.6, 1730.6). The port headed for
     (320.5, 1800.5), the boneless approach of supply center 6300 (percent
     0, being built). With the fix, approach bone 0 gives (330.5, 1730.5).
     g5: old first mismatch 15793, new: matches all 24320 frames. Test:
     dozer_construct_at_position.rs
     `a_dozer_at_its_site_shows_the_scaffold_before_any_construction`. It
     fails without the fix. The aircraft path is now also traced (`T frame
     id aircraft path to ... nodes [...]`, moving.rs `compute_quick_path`).
339. New saves are retail's .sav block layout with the logic snapshot's
     blocks as top-level blocks, in this order: GameState, Campaign,
     GameStateMap, IronDunesSlab, TeamFactory, Players, GameLogic,
     ScriptEngine, SidesList, TacticalView (retail v1), Partition,
     IronDunesObjects, IronDunesLogic, IronDunesPlayers, IronDunesScripts,
     IronDunesWorld and IronDunesStart (the serialized game start). A load
     starts the saved game and then loads the blocks through the fresh-load
     path; the camera comes from TacticalView and drawables are rebuilt from
     the loaded objects. Old journal saves (CHUNK_IronDunesJournal) still
     load by replay; new saves carry no journal. Lowered terrain heights,
     script water heights and grid water motion travel in the world block
     (v2), and a debris object's art travels in the object extras (v2);
     without them a load into a game short of the save diverged about 700
     frames later. The port reports how a retail save and a port save load
     in each other, and campaign and skirmish saves give per-frame identical
     CRCs for 3100 frames after a load (save_load.rs).
340. A waypoint attack-follow path that ends in the same update as its
     attack draws idle offsets three times. Object 13435 is a
     Tank_ChinaInfantryTankHunter on an attack-follow waypoint path. At
     frame 31127 its sub-machine attack ended, and the path ended in the
     same update. Retail draws three idle offsets, in this order: (1) The
     attack's end puts `m_attackFollowMachine` into `AI_IDLE`. This is the
     first draw. (2) The main machine goes to `AI_IDLE`, which runs
     `AIAttackFollowWaypointPathState::onExit`. That calls
     `m_attackFollowMachine->setState(AI_IDLE)`
     (`reference/ea-AIStates.cpp:4499-4503`).
     `StateMachine::internalSetState` exits and re-enters the idle state
     even though it is already idle (`reference/ea-StateMachine.cpp:563`),
     so this draws a second time. (3) The main `AIIdleState::onEnter` draws
     the third offset. The port draws the main idle before
     `leave_attack_idle`'s sub-machine draw, and then exchanges the two
     offsets. It skipped that exchange when an attack had been running at
     the start of the update (`follow_attacking`, and
     `attack_move_attacking` / `early_jet_end` for attack-move). The reason
     given was that the attack's end had "already drawn the sub-machine's
     offset first". That ignores the second draw from `onExit`. As a result,
     the main idle took offset 51 where retail's was 12. The unit slept
     until 31214 instead of 31202 (60 + 12 in retail). That changed the
     order of the sleepy updates from 31202 onward. Then at 31229 the turret
     idle-scan draws of 12917 and 3627 swapped places in the random stream,
     and the CRC diverged at 31238 (object 15411's transform).
     `AIAttackMoveToState::onExit` has the same unconditional
     `setState(AI_IDLE)` (`:3589-3593`), so the exception is gone for
     attack-move as well. That includes the jet that runs out of
     special-reload ammunition, whose early exit draws no attack-end offset;
     the swap is right there too. Change: In `crates/logic/src/ai.rs`,
     `leave_attack_idle` now always exchanges the sub-machine and main idle
     offsets when the main idle was entered. The `sub_drew_before_main`
     parameter is gone, along with `follow_attacking`,
     `attack_move_attacking` and `early_jet_end`. The doc comment cites the
     retail source.
341. A shockwaved object keeps STUNNED_FLAILING and STUNNED in its model
     conditions. Retail's `Object::attemptDamage` sets STUNNED_FLAILING on a
     shockwaved object (reference/ea-Object.cpp:1858),
     `PhysicsUpdate::update` clears STUNNED on stun relief
     (ea-PhysicsUpdate.cpp:704-705), and swaps STUNNED_FLAILING for STUNNED
     when a stunned object hits the ground (:789-794). The port never kept
     these. In g6-airforce-6ffa, parachute 19931 carrying ranger 19930 was
     shockwaved at 42326; the changed model condition makes
     `OpenContain::update`'s `monitorConditionChanges` call
     `redeployOccupants`, which first puts the rider at the chute's
     position, so `positionRider` measures its offset from there and the
     rounding of `(theirs - them)` changes: the rider's z was 1 ulp low
     (42DAE18D against retail's 42DAE18E). `apply_shockwave` now sets
     STUNNED_FLAILING and `update` applies the other two (the flags are
     applied after the module borrow ends; retail clears STUNNED before the
     landing check, and the check needs IS_STUNNED, which relief has already
     cleared, so the order is the same). Tests: shockwave_source (the
     shockwaved target flails) and pool_physics (landing turns the flail
     into STUNNED, relief clears it). g6's first divergence moves from 42327
     to a full match.
342. A jet keeps a pending waypoint as the append command.
     `AIUpdateInterface::aiFollowPathAppend` builds an
     `AICMD_FOLLOW_PATH_APPEND` command that holds only the position and
     sends it through `aiDoCommand`, so `JetAIUpdate::aiDoCommand` stores it
     in `m_mostRecentCommand` while the jet may not fly (`!m_allowAirLoco`,
     a takeoff or a landing). When the jet is airborne and idle it
     reconstitutes the command and runs it, and only then does
     `privateFollowPathAppend` decide the path: a moving unit keeps its
     current goal as the first point, an idle unit gets `[pos]` alone. The
     port joined the waypoint to the jet's movement when the order arrived
     and sent the finished `FollowPath` through the jet intercept, so the
     pending command was the taxi goal followed by the waypoint.
     `ai_follow_path_append` now goes through `intercept_command` as the new
     `AiCommand::FollowPathAppend(pos)`, which `jet::do_command` dispatches
     back, and calls `private_follow_path` (the post-intercept body of
     `ai_follow_path`) after it. In Golden, MSG_ADD_WAYPOINT orders to
     stealth fighter 57277 at 127662 and 127675 left retail's pending
     command at `FOLLOW_PATH_APPEND (3376.23,1688.93)`, run at 127776 on an
     idle jet with path `[pos]` (onPathDist 34.4 against slowDownDist 87.96,
     so the jet braked); the port's distance was 287.7 and it accelerated,
     diverging 57277's position and the draw sequence at 127796. Test:
     jet_pending_waypoint.rs (a grounded jet given an append order keeps
     `FollowPathAppend(pos)` pending). Golden's first mismatch moves from
     127800 to 132300.
343. A turning turret sets and clears its object's `TURRET_ROTATE` model
     condition. `TurretAI::friend_turnTowardsAngle` clears it when the
     turret snaps to its angle and sets it while the turret turns
     (reference/ea-TurretAI.cpp:392-417). The port did not keep that
     condition. A container's `OpenContain::update` redeploys its riders
     when its drawable's condition changes (`monitorConditionChanges`).
     That update runs after the container's AI and locomotor, so the riders
     land on the container's transform after it has turned that frame.
     The turret's own `reactToTurretChange` redeploy happens before the
     turn, and a turn under `isAngleDifferent`'s 0.01 does not redeploy.
     Riders seen in ShockWave: the Paladin's separate laser turret object
     in an `OverlordContain` with `PassengersInTurret`. In the ShockWave
     oracle replay s1-homeland-ffa4, at frame 5948 the port placed rider
     971 0.40 degrees off, the turn Paladin 970 made that frame.
     `turn_towards_angle` (ai.rs) now keeps the condition in
     `module_conditions`.
344. `PartitionSolver::solve` orders its lists with the retail build's VC6
     `std::sort` (`_Sort` partitions above `_SORT_MAX` 16 around a
     median of three, then `_Insertion_sort`), which is not stable. It
     reverses a run of more than 16 equal sizes. `doLoadAllTransports`
     for a team of 13 infantry and 5 drones, all one slot, into 13 places
     sends the 5 drones and the last 8 infantry, last first. The port's
     stable sort sent the first 13 infantry. This is from the ShockWave
     oracle replay s3-armor-vs-stealth at frame 11871: the queued path
     requests' CRC equals retail's with the VC6 order.
     `partition_solver.rs` now ports `_Sort`, `_Median`,
     `_Unguarded_partition` and `_Insertion_sort`. Test:
     `more_than_sixteen_equal_sizes_are_reordered_as_retail_does`.
345. The script engine's `Team::isIdle`, the object idle check and
     `AIGroup::isIdle` call the virtual `isIdle` as of the call.
     `ChinookAIUpdate::isIdle` asks its container's
     `hasObjectsWantingToEnterOrExit` then
     (reference/ea-ChinookAIUpdate.cpp:979-996). The port's
     `team_is_idle`, `object_ai_is_idle` (script_engine.rs) and
     `group_is_idle` (ai/group.rs) read the flag cached at the Chinook's
     last update, so riders an AI player idled after that update kept a
     landed transport busy for one more frame. In ShockWave oracle replay
     s1-homeland-ffa4 at 7205, team 33's LittleBird blocked its sequential
     script for a frame, which then ran its next order a frame late. All
     three now use `crate::ai::is_idle_now`.
346. `RiderChangeContain::onRemoving` destroys the rider and returns when
     the bike is effectively dead, before it would extend
     `TransportContain::onRemoving`, and extends it only once the bike's
     payload has been created (reference/ea-RiderChangeContain.cpp:269-283).
     The port ran the transport part first, so a dead bike's rider was
     scattered to a nearby position, drawing random numbers, before it was
     destroyed. In ShockWave oracle replay s2-salvage-vs-special a GLA
     terrorist bike (`RiderChangeContain`) died at 10869 with its
     grenadier rider; the draws put the port off from 10870. The
     transport part of `remove_from_contain_via_iterator` (contain.rs) now
     runs only when retail's would.
347. `PhysicsBehavior::resetDynamicPhysics` ends with
     `setWakeFrame(getObject(), calcSleepTime())` under SLEEPY_PHYSICS
     (reference/community-PhysicsUpdate.cpp:420-436). The port only zeroed
     the motion, so a unit whose physics had gone to sleep at rest on the
     ground stayed asleep after the reset. `AIRappelState::onEnter` resets
     the rappeller's physics. In Golden Replay #1, Ranger 57943 leaves
     Chinook 31978 on its rope at 132267, and retail's gravity moves it from
     132269. The port's Ranger hung at the top of the rope, so the CRC at
     132300 differed. `physics::reset_dynamic_physics` (physics.rs) now
     wakes or sleeps the module from `calc_sleep_time`, which the update's
     tail shares. Every caller gets the wake: rappel, delivery, disguise and
     special-ability facing. Golden's first mismatch moves from computed
     132300 (recorded 132327) to computed 136500 (recorded 136524). Test:
     `a_rappeller_asleep_at_rest_wakes_to_fall` (combat_drop_fallback.rs).
348. A module's weapon fired from a source whose weapon set shares its
     reload time sets the set's weapons. `Weapon::privateFireWeapon` gives
     every weapon in the source's slots the shot's next frame and
     `BETWEEN_FIRING_SHOTS` whenever `sourceObj->isReloadTimeShared()`,
     whatever weapon fired (reference/ea-Weapon.cpp:2680-2690), and its
     `reloadAmmo` -> `reloadWithBonus` shares a reload as `RELOADING_CLIP`
     (ea-Weapon.cpp:1901-1935). A FireWeaponUpdate's,
     FireWeaponWhenDamaged's or other module's weapon is in no slot, but
     `forceFireWeapon` runs the same `privateFireWeapon`. ShockWave's
     SupW_AmericaPatriotBattery pairs `ShareWeaponReloadTime = Yes` with a
     FireWeaponUpdate (SupW_DefenseEmitterWeapon, 750 ms between shots):
     in s4 the battery's three missile weapons went from 884 to 2098 at
     frame 2076 without firing (22 frames, the emitter's delay). The
     port's `force_fire_weapon` and `disarm_module` now share the delay or
     reload with the set (weapon.rs). The thrown away weapons' shared
     delay (note 311's `after_temp_shot`) now sets `BETWEEN_FIRING_SHOTS`,
     as the same retail lines do, not `RELOADING_CLIP`;
     bunker_buster_die's shared-battery assertion is corrected to that
     status (crafted e2-air-2v2 still matches on every frame). Test:
     fire_weapon_update_shared_reload.rs. s4: 2076 -> 15964.
349. `OBJECT_STATUS_REPULSOR` set on an object wakes its
     `ObjectRepulsorHelper` two seconds later, and the helper clears the
     status and sleeps forever. `Object::setStatus` calls
     `m_repulsorHelper->sleepUntil(now + 2*LOGICFRAMES_PER_SECOND)` when
     the status goes on (reference/ea-Object.cpp:978-994;
     `ObjectHelper::sleepUntil` does nothing for a destroyed object), and
     `ObjectRepulsorHelper::update` clears it
     (ObjectRepulsorHelper.cpp:45-52). The port set the status in
     `ActiveBody::attemptDamage` (and the NAMED/TEAM_SET_REPULSOR script
     actions) but never woke the helper, which had no update. A damaged
     repulsable object kept repulsing forever, and the missing helper
     update changed the sleepy heap's shape: in s4 ShockWave's
     ViralGasCloudSlave 27206 (KindOf CAN_BE_REPULSED), damaged at 15870,
     ran the helper at 15930 in retail (found with the update-order hook
     target/tmp/upd/mkupd.sh on the ShockWave tree), which put Patriot
     battery 681's FireWeaponUpdate ahead of a mob member at 15941 and
     moved the RNG draws (first CRC difference 15964).
     `body::set_repulsor_status` now sets or clears the status and wakes
     the helper, and frame.rs runs the helper's update. Test:
     repulsor_helper.rs. s4: 15964 -> matches all 20000 frames.
350. A hunt or attack-area order keeps a transport's reinforcement run.
     `AIMoveAndEvacuateState::onEnter` and `AIMoveAndDeleteState::onEnter`
     lock the AI state machine, and `StateMachine::clear` and `setState`
     refuse while it is locked (reference/ea-StateMachine.cpp:351-361,
     542-552). `privateHunt` and `privateAttackArea` clear the machine,
     set the command source and set `AI_HUNT` or `AI_ATTACK_AREA`
     (reference/ea-AIUpdate.cpp:3635-3677), so a locked unit only takes
     the new command source; `privateAttackArea` also keeps the new
     trigger area. The port's move commands honoured the lock but its hunt
     entry did not. In ShockWave oracle replay sw7craft/s5-air-vs-nuke a
     script team evacuate at 3213 sent airborne Gattling drone 1201 on a
     move-and-evacuate run to the ground below (`AIGroup::groupEvacuate`),
     and the team hunt that followed in the same frame took it out of the
     run in the port. A hooked retail rng build showed `aiHunt` and
     `privateHunt` reaching drone 1201 with its machine locked in
     `AI_MOVE_AND_EVACUATE` (state 25, `m_locked` at machine+0x34) and no
     `AIHuntState::onEnter` for it. `hunt::enter` now returns after
     setting the source while `locked_into_reinforcement_run` holds. Test:
     moving_remaining_stops.rs
     (a_hunt_order_to_a_transport_in_its_reinforcement_run_keeps_the_run).
     First divergence: s5-air-vs-nuke 3213 -> 11561, s6-tank-ffa3 3221 ->
     10253.
351. A firing tracker's coast starts from the next shot as re-timed by the
     faerie-fire bonus. `FiringTracker::shotFired` sets or clears
     TARGET_FAERIE_FIRE before anything else, and
     `Object::setWeaponBonusCondition` re-times the weapon
     (`Weapon::onWeaponBonusChange`, a between-shots weapon's delay is
     redrawn as `REAL_TO_INT_FLOOR(delay / rateOfFire)` from now), so
     `m_frameToStartCooldown = weaponFired->getPossibleNextShotFrame() +
     coast` uses the new next shot (reference/ea-FiringTracker.cpp:89-132,
     ea-Weapon.cpp:1959-1995). The port read the next shot frame into
     `ShotInfo` before `shot_fired` changed the bonus. In s1 the laser
     Paladin 35250 (ShockWave's Lazr_PaladinTankGun: 133 ms between shots,
     a 100 ms coast) fired its first shot at a burning target at 15204:
     retail's cooldown was 15209 (the 4-frame delay halved), the port's
     15211. Its tracker then slept to 15240 at 15210 in retail and ran at
     15211/15212 in the port, which changed the sleepy update heap's tie
     order (found with the update-order hook target/tmp/upd/mkupd.sh on
     the ShockWave tree, sampled every 512 frames and then per frame), and
     at 15225 the Avenger point-defense and speaker tower decals were
     created in the other order (objects 91980 and 91981 swapped).
     `ShotInfo` now names the weapon's slot and `shot_fired` reads its
     `when_we_can_fire_again` after the bonus change (firing_tracker.rs,
     weapon.rs). Test: w58_weapon_bonus_change.rs
     `the_coast_starts_from_the_shot_retimed_by_target_faerie_fire` (fails
     without the fix: 7 against 5). s1: 15225 -> matches all 20000 frames.
352. `BuildAssistant::isRemovableForConstruction` returns FALSE for an
     INERT object before it asks whether the object is effectively dead;
     the `DEBUG_CRASH` ahead of that return is compiled out of the release
     build (reference/ea-BuildAssistant.cpp:1355-1383). The port went
     straight to the dead check, so clearing a construction site
     (`clearRemovableForConstruction`) destroyed dead INERT objects.
     ShockWave's `BunkerBusterExplosionEffectObject` is INERT and stays as
     a dead object after its LifetimeUpdate death (its DestroyDie is for
     EXPLODED only). In sw7craft s6-tank-ffa3 the AI placed a
     Chem_GLAStingerSite over five of them at 10252; retail kept them, the
     port destroyed them. `is_removable_for_construction` (ai_player.rs)
     now returns false for INERT. The other callers already skip INERT
     before asking, so only the site clearing changes. s6-tank-ffa3's
     first divergence moves from 10253 to a full match (20000 frames), and
     s5-air-vs-nuke's from 11561 to 18693. Test:
     `an_inert_object_is_never_removable_for_construction` (ai_player.rs
     unit tests).
353. A `HealContain` redeploys its riders as `OpenContain` does. Its
     update starts with `OpenContain::update`, whose
     `monitorConditionChanges` redeploys the riders when the pad's model
     condition has changed since it last looked
     (reference/ea-OpenContain.cpp:200-218). `addToContain` also redeploys
     them all as one enters. `redeployOccupants` puts each rider, the last
     in first, at the next FIREPOINT bone, or at the pad's position when
     the art has none (`putObjAtNextFirePoint`). The port only put an
     entering rider at the pad's center and never moved a rider again.
     ShockWave's barracks are HealContains: in sw7craft s5-air-vs-nuke
     Ranger 146493 walked on after entering barracks 1162 at 18674, and
     retail put it back at the barracks' position at 18693 when the
     barracks' condition changed (retail transform log, XF hook).
     `update_heal` now checks the condition before the door,
     `redeploy_occupants` handles a HealContain through
     `put_at_fire_points`, and `add_to_heal` redeploys every rider. The
     heal state keeps `m_conditionState`, which its save carries instead
     of the derived condition. s5-air-vs-nuke's first divergence moves
     from 18693 to a full match (20000 frames). Test:
     `a_heal_pads_changed_condition_puts_its_riders_back_at_its_position`
     (heal_contain.rs).
354. Moving a heal container also redeploys its riders:
     `Object::reactToTransformChange` calls
     `containReactToTransformChange` (reference/ea-Object.cpp:1778-1786),
     which HealContain inherits from OpenContain as `redeployOccupants`
     (ea-OpenContain.cpp:192-196). A moved pad's riders go to its new
     position when its art has no fire points; a team change moves nobody
     (heal_pad_capture_ejection.rs).
355. A locked dead machine refuses a jet's return for landing.
     `AIUpdateInterface::update` locks the state machine as it enters
     `AI_DEAD` (ea-AIUpdate.cpp:1109-1114); a locked
     `StateMachine::setState` refuses (ea-StateMachine.cpp:542-552).
     `JetAIUpdate::update`'s out-of-ammo branch still runs on a dead jet
     and sets `USE_SPECIAL_RETURN_LOCO`, `HAS_PENDING_COMMAND` and the
     command source, but the jet stays dead with no path. The port entered
     `RETURNING_FOR_LANDING` and the locomotor (which works when dead)
     followed the new path for a frame. w2-homeland-2v2 (MiG 1676, dead at
     6192): first divergence 6194 -> 8923. Test
     `jet_slow_death::a_dead_jet_out_of_ammo_in_a_guard_stays_dead`.
356. A mood target's firing line is checked with the current weapon.
     `PartitionFilterLineOfSight` calls `isAttackViewBlockedByObstacle`,
     whose terrain check from the attacker's top to the victim's centre
     runs when `attacker->getCurrentWeapon()` is set
     (ea-AIPathfind.cpp:9384). The port tested the PRIMARY slot, so a unit
     armed only in SECONDARY (locked current by `LockWeaponCreate`, e.g.
     the Infantry general's Tiger Shark) skipped it. In x1-twilight-ffa8
     the Tiger Shark 1140 took Humvee 812 below a ridge at 4918 where
     retail logged `getNextMoodTarget() - 1140 is attacking 629`, and
     fired at 4925. x1 4926 -> none; w1 6687 -> 12993; w2 8923 -> 13947.
     Test `mood_secondary_line_of_sight`.
357. A guard order clears a retaliating machine before refusing a held unit.
     `aiDoCommand`'s guard cases (ea-AIUpdate.cpp:2770-2833) call
     `state->clear()` when the current state is `AI_GUARD_RETALIATE`, before
     `privateGuardPosition` ignores a unit that is not `isMobile`
     (:4040-4041). A held unit (BattleBusSlowDeath's second life) is left
     with no current state, which `isInIdleState` counts as idle
     (ea-StateMachine.h:267), so the next damage nearby recruits it to
     retaliate again. The port refused first and kept it in guard. Golden
     Replay #1 (Battle Bus 58667, guard order at 137878): computed 137900
     -> none; all ten 1.04 replays now match to the end. Tests in
     `w58_retaliation`.
358. The Enhanced LAN profile changes timing only, never the command stream.
     Between peers that all advertise it (retail peers keep the retail
     profile unchanged), Enhanced:
     - shows the disconnect screen after 2.5 s instead of 5 s and exchanges
       frame data 3 s into it instead of 15 s;
     - relays a survivor's unconfirmed commands through a rejoined packet
       router (`finish_rejoin`, as `disconnectPlayer` does when the router
       leaves; note 468 has the rejoiner load a snapshot);
     - acks a straight copy to its sender;
     - takes its run-ahead from the third-largest per-second clean round
       trip over 10 s, timed end to end over the relayed path, plus a jitter
       margin capped at 100 ms.
     Stall-spanning round trips, the first 90 frames and outages are left
     out. The router raises the run-ahead at once and lowers it by one frame
     per update. All changes go through synchronised RunAhead/frame data, so
     lockstep order and CRCs are untouched: the 32-row soak matrix (2-8
     peers, lan/vpn/bad links, kills, hiccups, ShockWave) has 0 desyncs.
     Retail (`ConnectionManager::updateRunAhead`) sums the two largest link
     latencies and counts stalls as latency, which drove run-ahead to 64 on
     a one-second hiccup.
359. A FROM_CENTER_3D distance sums its squares z first.
     `distCalcProc_CenterAndCenter_3D` (rng build 0x51ac80, audited: three
     differences stored as floats, then `dz*dz + dy*dy`, then `+ dx*dx`),
     behind every `getDistanceSquared` and range query measuring
     `FROM_CENTER_3D`, adds `(dz² + dy²) + dx²`. The port summed x first in
     the delivery dive, the partition scan, supply docking costs and the
     slaved-spawn helpers. In w1-twilight-ffa7 an A10's dive distance at
     12992 came out one ulp high, which moved its strafe point and turned
     the Vulcan shell at 12993. w1 12993 -> none. Test
     `partition::tests::center_distance_3d_sums_the_squares_z_first`.
360. An enter whose move fails goes idle even with its goal in the air.
     `AIEnterState::update` keeps waiting for a goal above the ground only
     when its move succeeded (`code == STATE_SUCCESS`, ea-AIStates.cpp:6354).
     A move with no path and none coming fails
     (`AIInternalMoveToState::update`, :1787-1803), and the state then fails
     to idle. The port waited on any ended move. In w2-homeland-2v2, a
     script told tunnel defender 79126 to enter Battle Bus 49246 at 13889,
     while it was moving out of the way. The new enter path was taken by
     that temporary state. At 13945 another unit's `moveAllies` made it
     move out of the way again: `setTemporaryState` exits the old state,
     whose `onExit` destroys the path, and the new state fails for want of
     one. Retail's enter then failed at 13946, and `AIIdleState::onEnter`
     drew its offset; this was confirmed with the idle hook on the rng
     build, where 79126 enters idle before the supply truck's
     `findPositionAround`. The port kept entering. w2 13947 -> none. Test
     `ai_module_commands::an_enter_whose_move_fails_goes_idle_with_its_goal_in_the_air`.
361. The Enhanced pacer slows only the peer that is ahead. Retail's
     `timeForNewFrame` runs 10 % slower while the arrival cushion is under
     `NetworkRunAheadSlack` percent of the run-ahead (unchanged for the
     Retail profile). Enhanced slowed smoothly while the cushion was under
     half the run-ahead, which on a link every peer shares slowed all of
     them alike on about a quarter of the frames. It now learns the
     lateness (`run_ahead - 1 - cushion`) the network gives, the 90th
     percentile of the last 900 frames, and slows only by the lateness
     beyond it less a frame (or by the lack of a cushion under 2 frames).
     Local timing only: the soak matrix has 0 desyncs; vpn rows slow on
     0.5-2.6 % of frames instead of 16-28 % and run at 29.4-30 fps
     instead of 28.2-28.9.
362. An Enhanced graceful exit on a CRC frame sends that frame's CRC first.
     `Network::processCommand` starts a local leave at once (`MSG_CLEAR_GAME_DATA`,
     GeneralsMD Network.cpp:544-557). The leaver stays connected to its
     execution frame E, leaves on E + 1, and sends nothing more:
     `GetCommandsFromCommandList` sends only while `INGAME`, :468-486. So the
     CRCs its logic computes on the way never go out. The others send their
     CRC of a frame C on C + 1's update, to execute on
     max(C + 1 + runAhead, m_lastExecutionFrame). An exit on a CRC frame's
     own update (before the logic runs it, as the quit menu's click is) with
     a run-ahead drop of one puts that on E. Every survivor then finds the
     leaver's CRC missing, "Not enough CRCs!" (ea-GameLogic.cpp:2568), and
     reports a CRC mismatch. lan_leave's Retail case failed 2 in 17 runs
     this way (frames 944 and 929, CRC of 900). The Retail profile keeps
     retail's behaviour. Enhanced holds the leave until the update after the
     CRC frame whenever the others' CRC of it could execute by E, sending
     only its CRCs meanwhile: 60/60 runs clean. Tests
     `network::tests::an_enhanced_exit_on_a_crc_frame_sends_that_crc_first`,
     `a_retail_exit_on_a_crc_frame_never_sends_that_crc`.
363. An Enhanced quitter's missing CRC on its last frame is excused.
     `GameLogic::processCommandList` reports fewer CRCs than connected
     players as a mismatch ("Not enough CRCs!", ea-GameLogic.cpp:2568).
     The disconnect screen's Enhanced quit counts through its execution
     frame E, the last it names in its `DisconnectPlayer`, so the survivors
     run its last orders. But it never sends the CRC of a frame its logic
     has not run, and after a run-ahead drop the others' CRC of that frame
     executes on E. For example, held on 900 at run-ahead 44, a drop to 43
     gives `max(901 + 43, 944) = 944`. Unlike the graceful exit
     (note 362), the quit cannot wait for that CRC, because it comes while
     the game waits on the frame. Under Enhanced the network names the
     quitters whose last frame is at or before the frame being checked
     (`Network::crc_excused_slots`). The logic excuses a shortfall only when
     every connected slot without a CRC is one of them. Any other missing
     CRC, and any two different values, are still a mismatch. A killed or
     cut-off peer has no such gap: it counts only on frames whose counts it
     sent, and those hold its CRC. Retail excuses none. Tests
     `dispatch::misc::tests::a_quitters_missing_crc_is_excused`,
     `a_missing_crc_from_a_player_not_leaving_is_a_mismatch`,
     `network::tests::a_quitters_missing_crc_is_excused_from_its_last_frame`.
364. A busy ally blocks a building site.
     `BuildAssistant::isLocationClearOfObjects`
     (ea-BuildAssistant.cpp:704-711) does not try to move an allied unit
     off the footprint when that ally is busy: an ally whose status has
     `OBJECT_STATUS_IS_USING_ABILITY` *or whose AI is in the busy state*
     (packing an ability, a hack in progress) makes the location
     illegal, even for a check that only forbids enemy overlap. The port
     only tested the ability status bit, so a GLA AI placed a structure
     on top of a busy allied worker and the build queues split. The port
     now also asks the ally's AI `is_busy()`
     (`crates/logic/src/build_assistant.rs`). Crafted h5 (gla 6-player
     FFA) diverged at 4532 and now matches to the end. Test:
     `build_assistant_no_builder_and_priority::a_busy_ally_on_the_site_blocks_an_enemy_only_check`.
365. The AI keeps two guard target slots.
     `AIUpdateInterface` keeps `m_guardTargetType[2]` with
     `m_locationToGuard`, `m_objectToGuard` and `m_areaToGuard`
     (AIUpdate.cpp; AIStates.cpp:6789, 6936, 7067). `aiGuard*` writes
     the target into slot 1 when it is empty, else into slot 0, and the
     guard state reads its target from slot 1. Leaving `AIGuardState`,
     `AIGuardRetaliateState` or `AITunnelNetworkGuardState` calls
     `clearGuardTargetType`, which shifts slot 0 into slot 1 and empties
     slot 0. So a guard order given while a unit already guards (or
     after a tunnel guard) can make the new state guard the *previous*
     target, or nothing (slot type NONE → position 0,0,0), instead of
     the ordered one. The port stored only the current target. It now
     keeps the two slots (`GuardTargetType`,
     `AiState::{guard_target_types, location_to_guard,
     object_to_guard}`), xfers them in the retail AIUpdate order and
     registers them in the snapshot extras. Crafted h1 (toxin/scud 3v3)
     moved from 8848 to 9694. Test:
     `tunnel_guard_attack_range::a_guard_order_to_a_tunnel_guard_guards_nothing`.
366. An object without a contain module has no riders, and finding them takes no scan.
     `Object::getContain()` is null without a contain module, so
     `AI::findClosestEnemy`'s priority loop and the other callers skip such
     an object. The port's `rider_list` fell through to a scan of every
     object slot for each member it was asked about. The object list never
     frees a slot, so by frame 20000 of the sw12craft x2 craft (3v3 hard AI,
     Twilight Flame) that scan dominated: 76% of stack samples were in
     hunt::update -> find_closest_enemy -> rider_list, and the sim fell from
     about 16 fps to about 0.7 fps. The supervisor saw this as a hang. There
     is no CRC change: the scan found nothing for these objects. Test
     `command_button_hunt::a_priority_hunt_finds_no_riders_in_an_object_that_cannot_contain`
     links a stray rider to a non-container. The hunt must still pick the
     priority target. (c514d83c)
367. Rider lookups use the rider index, and a snapshot load keeps it in step.
     `destroy_object`'s rider walk (`OpenContain::onDelete`),
     `contained_by_riders` (and through it `rider_list`'s open-contain
     fallback) and the stealth detector's garrison checks scanned every
     slot ever made. They now read `ObjectList::riders_of`. That is the
     existing `RiderIndex`, a superset of each container's riders in
     ascending slot order, so the same riders come back in the same order.
     The Chinook's `hasObjectsWantingToEnterOrExit` walks the registered
     objects, since a deleted slot has no modules. With these, the x2 craft
     reached frame 20000 in about 12 minutes. The old build was on frame
     25000 after more than half an hour, with 14 of 40 samples in the
     destroy scan.
     The index only learned riders through `set_contained_by`, and
     `ObjectsSnapshot::load_post_process` assigned `contained_by` directly.
     After a load into a fresh list, riders were missing from the index,
     which the physics rider walk already relied on. The load now uses
     `set_contained_by`. `game_logic_xfer` clears the index while
     scrambling, and `check_loaded` asserts that every loaded rider is
     listed by its container. Without the fix, the campaign reload fails
     with "object 822 rides slot 733, which does not list it". Logic tests
     that placed riders by hand now use `set_contained_by`. No CRC change
     on sw-all, the 1.04 corpus or stock crafted (see below). (59a136f1)
368. A state change inside an update cancels that update's sleep.
     `StateMachine::updateStateMachine` (`ea-StateMachine.cpp:446-455`)
     compares the current state before and after `update()`. If the
     update called `setState`, it ignores whatever the update returned,
     sleep included, and treats it as `STATE_CONTINUE`, so the new state
     runs on the next frame. The idle states of the guard machines rely
     on this. Told of a crate they made (`AIGuard.cpp:730-734`,
     `AIGuardRetaliate.cpp:683-686`, `AITNGuard.cpp:700-704`), they do
     `setState(..._GET_CRATE)` and then `return
     STATE_SLEEP(m_nextEnemyScanTime - now)`. The crate state finds no
     crate and goes on to the return. That return's move therefore
     starts on the next frame, not one scan period later. The port's
     idle stages returned the sleep whenever the chain left them, so the
     returning unit stood still for up to `GuardEnemyScanRate` frames.
     In crafted h1-toxin-scud-3v3, the Demolition AI's quad cannon 3256
     killed something next to its tunnel at 19550. Retail had it walking
     at 19552; the port slept until 19565. The port now continues when
     the stage changed, in both `guard.rs` and `tunnel_guard.rs` (the
     retaliation guard shares `guard.rs`). If the chain ends back in
     idle, the sleep stands, to the scan time idle drew on its re-entry.
     Regression test:
     `tunnel_guard_attack_range::an_idle_guard_sent_back_by_its_crate_does_not_sleep`.
369. Enhanced run-ahead rounds each second and starts at 8. The router
     decides once a second (retail: every NetworkRunAheadMetricsTime, 5 s)
     and sends RunAhead only when its decision changes. Every peer of an
     Enhanced game starts at a run-ahead of 8 instead of 30, so a LAN game's
     first commands take 300 ms instead of a second; until it has timed a
     frame the router only raises it, from its links' ack round trips since
     the game's first round. A rise of two frames or more goes out at once,
     a one-frame rise or any fall only after three rounds, a frame a round;
     no round runs while the game stands still. The pacer measures the
     frames scheduled before a rise against the old run-ahead. Local timing
     and RunAhead commands only: the soak matrix has 0 desyncs; Retail is
     unchanged.
370. An Overlord's rider is asked about enclosure after it leaves the list.
     `OpenContain::removeFromContainViaIterator` erases the rider from
     `m_containList` first and only then asks `isEnclosingContainerFor`
     (`reference/ea-OpenContain.cpp:643-662`). `OverlordContain`
     encloses every rider but the list's front
     (`reference/ea-OverlordContain.cpp:494-504`), so a rider that has
     just become first is still enclosed and comes back into the
     partition and pathfind map. The port asked before the erase. When a
     dying Overlord with an unenclosed addon first and a second rider
     let them go (`OpenContain::onDie` -> `removeAllContained`), the
     addon left first and the second rider, then at the front, was taken
     for an addon and left out of the partition. In sw12craft
     x5-oasis-2v2 a ShockWave Paladin (134154) carrying a pilot (168431)
     dies in 18891. The pilot burns to death and its slow death makes
     FlamingInfantry 171526 on the same spot. In retail the destroyed
     pilot is still in the partition at the contact pass.
     `processCollision(171526, 168431)` finds both at rest and less than
     half a cell apart, and the idle FlamingInfantry gets
     `aiMoveToPosition(adjustToPossibleDestination(pos), CMD_FROM_AI)`,
     which queues its path in 18891. An oracle `queueForPath` caller
     hook confirmed this: return chain 0x5a9bd4 is processCollision's
     self branch, then 0x54bef0 aiMoveToPosition, then
     AIMoveToState::onEnter, then requestPath. Without the pilot in the
     partition, the port's FlamingInfantry stayed idle, and in 18892
     WanderAIUpdate started it wandering and drew two randoms. The port
     now asks after the erase, in both removal paths (the transport one
     and RiderChangeContain's removeAllContained). Test:
     `w56_overlord_bunker::an_overlords_second_rider_returns_to_the_partition_when_it_dies`.
371. Enhanced survivors resend to a rejoined packet router. When the packet
     router dies and rejoins, retail only resends pending commands on the
     survivor that serves the rejoin, and the rejoined router, resuming at
     that survivor's frame, drops another survivor's resent command for the
     frame it is still on as stale; both wait for the disconnect screen's
     frame exchange (about 5.6 s, sometimes 9 s). Under Enhanced the rejoined
     router sends PacketRouterAck to every peer every 250 ms for 2 s, so each
     survivor runs processPacketRouterAck and resends (the ack no longer turns
     the disconnect screen on while it is off), and a synchronised command
     below the logic frame, still never taken locally, is relayed on to the
     rest of its relay mask. The vpn router-kill sweep (8 seeds, two rounds)
     goes from 4/8 runs with a wait of 5 s or more to 0/8; the soak matrix has
     0 desyncs. Retail is unchanged.
     (Note 468 replaces the rejoiner's replay from frame 0 with a snapshot.)
372. A turret fire point's transform sums as retail's `Matrix3D::mul`.
     `Object::getSingleLogicalBonePositionOnTurret` builds the bone's logic
     transform with `Matrix3D::mul` (`boneLogicTransform.mul(turnAdjustment,
     boneOffset)`) and takes it to world space through
     `convertBonePosToWorldPos`, which inlines the same product. As compiled,
     both sum row 0 as (first + third) + second, and rows 1 and 2 as
     (second + third) + first. The port summed left to right. In
     sw12craft x2-twilight-3v3-long, the Paladin laser turret 38992 (an
     OverlordContain rider with PassengersInTurret) came out one bit off in
     its transform. x2 13134 -> 14833. Test
     `overlord_turret_riders::a_turret_fire_point_on_a_tilted_container_sums_as_retail`.

373. Scorch marks clamp their light as the community build does.
     Client only (replay CRCs are unaffected): EA's
     `BaseHeightMapRenderObjClass::updateScorches`
     (`reference/ea-BaseHeightMap.cpp:1936-1945`) packs ambient plus
     half the diffuse of the first terrain light, times 255, unclamped
     into `B | G << 8 | R << 16`. On a map whose light passes 255, a
     channel carries into its neighbour's bits and the scorch marks turn
     blue (ShockWave's Homeland Alliance packs to `[57, 40, 232]`).
     `decals::scorch_shade` follows the community build instead
     (`W3DScorch::updateScorches`, the screenshot oracle's 0x474ad0): it
     takes `(ambient + diffuse) * 0.5` and clamps each channel to [0, 1]
     before packing. Tracks keep EA's shade (`decals::terrain_shade`).

374. A delivery jet's strafe point divides by its velocity's length.
     `DeliverPayloadAIUpdate::update`'s strafing branch flattens the jet's
     velocity and calls `Coord3D::normalize`, which divides each part by
     `sqrt(x*x + y*y + z*z)` (`reference/ea-BaseType.h:338-348`), before
     scaling it by the dive ratio times 100 and taking
     `target - backwards + velocity` (`reference/ea-DeliverPayloadAIUpdate.cpp:221-236`).
     The port used `Vector3::Normalize`'s `Inv_Sqrt` product, which can
     leave the strafe point an ulp off. In sw12craft x2-twilight-3v3-long,
     A-10 93476's vulcan shell 103213 (a DumbProjectileBehavior with two
     flight path steps) got flight path end x 0x4550F7B5 instead of
     retail's 0x4550F7B6. Its orientation, from the first step's
     direction, differed from 14853. x2 14853 -> 15731 (14833 already
     matched on main a8358875). Test
     `ai::deliver::tests::a_strafe_point_divides_by_the_velocitys_length`.

375. A tunnel guard shooting its aggressor never refreshes the nemesis.
     `AITNGuardAttackAggressorState::update` (`AITNGuard.cpp:840-851`)
     is meant to keep the tunnel system's nemesis fresh while the guard
     fires: it calls `TunnelTracker::updateNemesis` when
     `m_attackState->getMachine()->getCurrentStateID() ==
     AttackStateMachine::FIRE_WEAPON`. `m_attackState` is an
     `AIAttackState` built on the guard's own machine, so `getMachine()`
     is the tunnel-guard machine, whose current state there is
     `AI_TN_GUARD_ATTACK_AGGRESSOR` (5005), never `FIRE_WEAPON` (3). The
     test is always false. Only `onEnter` stamps the nemesis, and
     `getCurNemesis` drops it `4*LOGICFRAMES_PER_SECOND` after that
     stamp, however long the guard keeps shooting. The port checked the
     attack machine's own stage and refreshed the stamp on every fire
     frame. In crafted k3-whiteout-garrison-3v3, the Stealth general's
     tunnel defender 665 gave up its chase at 26008. In the port its
     return to the tunnel then found a nemesis stamped at 26007, failed
     to the inner state and re-attacked (the attack's `onEnter` reset
     `m_maxShotCount`). In retail the nemesis had lapsed, so it walked
     home. First mismatch: before 26010 (object 665), after none (all
     39724 frames match). The port no longer refreshes the nemesis in
     that state. Regression test:
     `tunnel_guard_attack_range::a_tunnel_guard_shooting_its_aggressor_does_not_refresh_the_nemesis`.

376. `PhysicsBehavior::getForwardSpeed2D` and `getForwardSpeed3D` square
     the last velocity component on the x87 stack.
     The compiled body (0x5a5c20 in the rng build; 3D at 0x5a5c70)
     stores each `m_vel * dir` product to `Real`, but squares the last
     one (`vy` in 2D, `vz` in 3D) as the register value times its stored
     copy (`fst [esp]; fmul [esp]`), adds the other stored squares, and
     runs `FSQRT` there. Every caller then stores the result to `Real`.
     Precision control rounds each step to 24 bits, but the extended
     exponent keeps a square below about 1e-38 from underflowing. In
     `f32` a component of a few subnormals squares to 0 and the speed
     reads 0. Retail reads the subnormal speed, and a wheeled
     locomotor's `turnAmount = turnFactor * maxTurnRate` turns the
     vehicle by a subnormal angle. Observed in ShockWave batch 13 y3
     (`y3-urban-inf-2v2`, Tournament Urban, seed 13103) at frame 17558.
     A Stealth quad cannon (`Slth_GLAVehicleQuadCannon`, object 2249)
     stopped on its goal faces 0xA6 (a subnormal angle) with a velocity
     of (0, 0x3CCB132A). Retail's forward speed is 4 subnormals, the
     turn amount 1 subnormal, and its facing goes 0xA6 -> 0xA5 -> 0x11C.
     The port read 0 and kept 0xA6, so the physics spin left the
     transform's [1][0]/[0][1] one unit high (0x11E/-0xA6 against
     0x11D/-0xA5), confirmed with the XF transform logger.
     `x87_forward_speed` (crates/logic/src/ai/ locomotion.rs) does the
     squares, sum and root at 24 bits with an f64 exponent, and stores
     once. In the normal range this equals the f32 arithmetic. The test
     `a_subnormal_forward_speed_survives_the_square` covers it.
     y3-urban-inf-2v2: first mismatch 17559 -> 20508.

377. The Enhanced run-ahead floor is 3 frames, and a short round trip's
     allowance shrinks with it.
     Enhanced covered the measured crossing (half the router's figure:
     the relayed frame-info round trip) plus two 16-ms send intervals
     and two frames, from a floor of 6, so a LAN game ran at 6 frames
     (230 ms per command). The measured round trip already holds both
     ends' send intervals, so the allowance is now the smaller of that
     and three quarters of the crossing again (at least a frame), from a
     floor of 3; from a crossing of about 132 ms nothing changes. Two
     frames left a loopback LAN of two waiting every few seconds. The
     pacer's urgent cushion is at most a third of the run-ahead, so at
     3-5 frames a command one frame early no longer slows the clock.
     Local timing and RunAhead commands only: the soak matrix has 0
     desyncs; LAN commands take 130 ms with two players and 165-220 ms
     with three to eight instead of 230; Retail is unchanged.

378. A scuttled combat bike turns every new rider away.
     `RiderChangeContain::isValidContainerFor`
     (`RiderChangeContain.cpp:161-184`) skips the capacity check, since
     a new rider puts out the old one, but returns FALSE once
     `m_scuttledOnFrame` is set ("Scuttled... too late!").
     `RiderChangeContain::onRemoving` sets that frame when a rider
     leaves without being replaced. The port took any listed rider kind
     regardless, so a unit walking to take over a bike kept walking
     after the bike's rider was evacuated. In crafted batch 8
     m2-long-armored-3v3, worker 620 was heading for combat bike 796
     when the bot evacuated its terrorist at 7200; retail's worker
     failed its enter and went idle at 7201. The port's scuttle frame
     lives in the bike's exit-busy field (`frame_exit_not_busy`), which
     the check now reads. First mismatch: 7202 -> none (all 12843 frames
     match). Test `kill_pilot::a_scuttled_bike_takes_no_new_rider`.

379. A fire point's transform rounds as the x87 does.
     Retail computes `Thing::convertBonePosToWorldPos` (0x55cdc0, with
     `Matrix3D::mul` inlined) and
     `getSingleLogicalBonePositionOnTurret`'s `boneLogicTransform.mul`
     on the x87 at 24-bit precision, so a product or sum below
     `f32::MIN_POSITIVE` keeps its full significand and is rounded only
     when stored. An Overlord's tilt drifts to denormal entries in its Z
     row (the ground-vehicle drift of note 312, which added
     `multiply_retail_x87`), and its turret rider takes the whole fire
     point transform. The port rounded each product to `f32`. In
     sw12craft x2-twilight-3v3-long the propaganda tower 48076 on an
     Overlord came out with Z row 0x004D6B6D 0x8117CF3A against retail's
     0x004D6B6C 0x8117CF3B (oracle transform log, `mkxf.sh`; frames
     15730-15732 now equal in all 12 dwords). Both the turret path and
     the plain fire point path (`put_at_fire_points`) now use
     `multiply_retail_x87`, which equals `multiply_retail` whenever no
     intermediate is below `f32::MIN_POSITIVE`. x2 15731 -> 17407. Test
     `overlord_turret_riders::a_turret_fire_point_on_a_denormal_tilt_rounds_as_the_x87`.

380. A Chinook-AI carrier idles its rider before itself.
     `ChinookAIUpdate::privateIdle` idles its contain's
     `friend_getRider` (an OverlordContain's or RiderChangeContain's
     first rider, a HelixContain's portable structure) before it extends
     `SupplyTruckAIUpdate::privateIdle` and
     `AIUpdateInterface::privateIdle`, whose contain loop then idles
     that rider again (`ChinookAIUpdate.cpp:1403-1421`). Each idle
     enters `AIIdleState` and draws its sleep offset, so idling such a
     carrier draws three times: rider, carrier, rider. The port only had
     the base contain loop. ShockWave's Comanche is a ChinookAIUpdate
     with an OverlordContain pilot
     (`Lazr_AmericaPilotNoCanEnterDummyObject`); in sw13craft y2-sw-ffa3
     a team's `TEAM_EXECUTE_SEQUENTIAL_SCRIPT` group idle reached
     Comanche 305193 at 20430, and retail drew one more idle offset (90
     draws against 89). The retail AIIdleState::onEnter hook logs
     305194, 305193, 305194 with the Comanche's caller frame on all
     three, while an ordinary carrier's rider (311538 in 311537) logs
     once, after its carrier. Stock Helix gunships (ChinookAIUpdate with
     a portable structure) take the same path. Test
     `chinook_idle_rider::a_chinook_ai_carrier_idles_its_rider_before_itself`.

381. A transport rider's position aim asks its container for range.
     `AIAttackAimAtTargetState::onEnter`
     (`reference/community-AIStates.cpp:4953-4987`) asks an enclosing
     container (`isEnclosingContainerFor`) for a contained attacker's
     range through `attemptBestFirePointPosition`, both for an object
     victim and for a position. Only `GarrisonContain` overrides that
     call; the base `OpenContain` answers FALSE, so a contact weapon
     inside a transport, a bike (`RiderChangeContain`) or a tunnel is
     never "in range" there and keeps aiming instead of passing to the
     fire state. The port already did this for an object victim but, for
     a position, asked the weapon's own range for every container other
     than an enclosing garrison. Both aims now share one answer
     (`rider_fire_point`, `crates/logic/src/ai/attack.rs`): an enclosing
     garrison's fire point; the weapon for a non-enclosing garrison, a
     parachute, an overlord's first rider and a helix's portable
     structure; no otherwise.
     ShockWave case: the GLA Toxin terrorist carries a
     `FundamentalistDummy1` whose `OCLUpdate` (`OCL_CreateRealFortress`,
     an `Attack` nugget) attacks its own position with
     `FieldGunDummyDeleteWeapon` (AttackRange 1, PreAttackDelay 5000,
     LeechRangeWeapon). While held in a Technical, the dummy's timer
     counted up as disabled; when the Technical died (frame 9630) it was
     let go and the OCL fired at 9631 (both sides draw OCLUpdate.cpp:253
     there). The oracle kept aiming; the port began the pre-attack and
     the leech range.
     Crafted sw14 z2 (ChinaNuke bot vs GLAToxin, Barren Badlands [SHW],
     seed 14102): first mismatch 9632 -> none (match to its end, 21483
     frames). z3 (AmericaSuperWeapon + ChinaInfantry vs GLAStealth +
     ChinaTank, Golden Oasis): 13901 -> 15582. Test:
     `attack_position.rs`
     `a_transport_riders_contact_attack_on_a_position_keeps_aiming`.

382. A sneak attack start that dies subdued makes a subdued tunnel.
     `CreateObjectDie::onDie` with `TransferPreviousHealth`
     (`CreateObjectDie.cpp:107-133`) first passes the old body's current
     subdual damage to the new body as `DAMAGE_SUBDUAL_UNRESISTABLE`
     from no source, and only then the lost health as
     `DAMAGE_UNRESISTABLE` from the last damage source. The port
     transferred only the health. In crafted batch 8
     m7-long-destruction-ffa8, GLA sneak attack start 65087 died at
     61654 with 1200 subdual damage (its cap, over 1000 health), so
     retail's tunnel 65871 was born `DISABLED_SUBDUED`: its AI's sleepy
     update was skipped and woken each next frame with no work (retail
     UPD hook on vtable 0x955700, no `getNextMoodTarget` call in
     61640-61662). The port's tunnel ran its idle mood scan at 61657,
     acquired object 568 and entered Attack, logging an extra
     `outOfWeaponRangeObject()`. First mismatch: 61658 -> none (all
     68722 frames match). Test
     `create_object_die_transfer::a_subdued_start_makes_a_subdued_tunnel`.

383. Burning sets and clears the AFLAME and SMOLDERING model conditions.
     `FlammableUpdate::tryToIgnite` sets `MODELCONDITION_AFLAME` along
     with `OBJECT_STATUS_AFLAME`, `update` sets
     `MODELCONDITION_SMOLDERING` when the object becomes burned and
     clears `AFLAME` when the fire is out
     (`reference/ea-FlammableUpdate.cpp:146-166, 199-201`). The port set
     only the status bits. The model condition is logic-visible: a
     container's `OpenContain::update` (`monitorConditionChanges`)
     redeploys its riders when its drawable's condition changes. In
     sw12craft x2-twilight-3v3-long, Overlord 33874 caught fire on
     17406; retail logged the condition change (bit 61, AFLAME) and
     redeployed its propaganda tower 48076 (hooked
     `monitorConditionChanges` and `redeployOccupants` in the rng
     build), the port did not. x2 17407 -> 24898. Test
     `firespread::burning_sets_and_clears_the_aflame_and_smoldering_conditions`.

384. Continuous fire sets its model conditions as well as its weapon
     bonus.
     `FiringTracker::speedUp` and `coolDown`
     (`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/FiringTracker.cpp:255-340`)
     change the object's `CONTINUOUS_FIRE_MEAN`/`_FAST` weapon bonus
     and, in the same call, the drawable's
     `MODELCONDITION_CONTINUOUS_FIRE_MEAN`/`_FAST`/`_SLOW`: speeding up
     sets mean (from nothing) or fast (from mean) and clears the other
     two; cooling down from either speed sets slow, and the second
     cooldown (nothing left to clear) clears all three. The port changed
     only the bonus. The model conditions are logic-visible because
     `Weapon::calcProjectileLaunchPosition` takes its launch bone from
     `findBestInfo(m_conditionState)`
     (`community-W3DModelDraw.cpp:3248`). They are now kept in
     `module_conditions` (`crates/logic/src/firing_tracker.rs`).
     ShockWave case: a `Tank_ChinaReaperTank_Real` firing its chain gun
     at full speed (`ContinuousFireTwo` reached, a shot every 2 frames)
     is killed by a `MissileDefenderMissile` collision at the end of
     frame 15580. Its AI still fires once at 15581, before `AIDeadState`
     takes over. Its condition is then `RUBBLE ATTACKING FIRING_A
     USING_WEAPON_A` (plus `CONTINUOUS_FIRE_FAST` in retail). Without
     the fast bit, `RUBBLE` (no weapon bones) ties `ATTACKING` and wins
     as the earlier state, so the shot left from the tank's origin. With
     it, `CONTINUOUS_FIRE_FAST ATTACKING` scores two and the shot leaves
     the `Muzzle01` barrel, as the oracle's transform log shows
     (1984.219, 1131.845, 34.289).
     Crafted sw14 z3 (AmericaSuperWeapon + ChinaInfantry vs GLAStealth +
     ChinaTank, Golden Oasis, seed 14103): 15582 -> none (match to its
     end, 25000 frames); z1, z2 and z5 still match. Test:
     `continuous_fire_model_conditions.rs`
     `continuous_fire_sets_and_clears_its_model_conditions`.

385. Model conditions the port did not keep.
     The port keeps the drawable's module-set model conditions in
     `Object::module_conditions`. They choose the art's ConditionState
     and with it the fire bones, so they are logic state. An audit of
     every set/clear site in GameLogic
     (target/tmp/forkSW24-modelconditions.md, 84 grouped sites: 62
     present, 22 missing) found these missing and now ports them:
     - `EnemyNearUpdate::update` sets `ENEMYNEAR` as an enemy comes near
       and clears it as none is.
     - `Locomotor::moveTowardsPositionHover` keeps the locomotor's
       `OVER_WATER` flag (bit 5) and the condition.
     - `PhysicsUpdate::update` sets `FREEFALL` along with
       `DISABLED_FREEFALL`, and clears it once grounded.
     - `SalvageCrateCollide::doArmorSet` switches
       `ARMORSET_CRATEUPGRADE_ONE`/`_TWO` with the armor set.
     - `JetAIUpdate::update` shows `JETEXHAUST` while the jet moves on
       its air locomotor. `JetPauseBeforeTakeoffState` turns
       `JETAFTERBURNER` on, and `JetTakeoffOrLandingState::onExit` turns
       it off again (the helicopter state does neither). Still missing:
     - `RailedTransportDockUpdate`'s `MOVING`, because the dock update
       itself is unported.
     - `DeliverPayloadAIUpdate`'s `DOOR_1_*`.
     - Art-only conditions on unarmed objects, which cannot reach the
       logic. ShockWave crafted z6-mixed-ffa6 still first differs at
       25509; that is unrelated (see forkSW24-findings.md).

386. A load rebuilds an airfield's parking spaces and runways from the
     bones.
     of a new drawable, not of the airfield's current look.
     `ParkingPlaceBehavior::xfer` calls `buildInfo` before it reads the
     occupants (`reference/ea-ParkingPlaceBehavior.cpp:967`), and
     `buildInfo` asks the drawable for its pristine bones in its current
     condition state. During a load the drawable is the one just made
     with the object. The game client's block, which restores the
     drawable's condition flags, comes after the logic's
     (`GameState.cpp:319` and `:324`). `ActiveBody::xfer` restores
     `m_curDamageState` without telling the drawable
     (`reference/ea-ActiveBody.cpp:1559`). So the bones are those of the
     new drawable's conditions, which are only the forced NIGHT and SNOW
     (`Object::onDrawableBoundToObject`). The port derives the
     drawable's conditions from the object's state
     (`art::model_condition`), so a damaged airfield's load picked the
     damaged model, whose parking bones differ by up to about 22 units
     and swap two spaces. A jet that was taxiing to its space then went
     to the wrong spot (Nic 00-41-30 frame 28047 after a load at 28000;
     Emkill 15-07-24 frame 34660 after a load at 34000). The load now
     builds the spaces with the object's `time_and_weather` conditions
     only (`parking_place::build_info_on_load`). In-game builds still
     use the derived conditions. Test:
     `parking_exit_accessors::a_load_builds_the_spaces_on_a_new_drawables_bones`.
     The flight deck needs no change: the port keeps its saved deck
     positions rather than rebuilding them. They equal what retail
     rebuilds as long as the deck was first built on its pristine model.

387. A save keeps whether `SpyVisionUpdate`'s upgrade has already fired.
     Retail's `SpyVisionUpdate::xfer` writes only the update module and
     its four fields (`SpyVisionUpdate.cpp:248-270`), not its
     `UpgradeMux`, and nothing on a load rebuilds `m_upgradeExecuted`.
     So after a retail load, the next upgrade the player completes fires
     a `NeedsUpgrade` module again (`upgradeImplementation`'s
     `!isAlreadyUpgraded()` is true once more). That second activation
     counts every enemy unit as spied a second time, so each of them
     looks again for the spying player. In Golden, all of player 3's
     enemies re-looked at frame 70715 after any load before it (the
     partition's shroud then differs across the map). The port carries
     the mux in the module's extras, as it already did for `FXListDie`,
     the only other `UpgradeMux` class whose `xfer` leaves it out. A
     load therefore continues as the game it came from, which the LAN
     resync relies on. A save from before this change has an empty
     extras block for the module. The object extras loader now skips any
     empty module extras block on a load, and that module keeps what its
     own load left. Test:
     `w53_spy_vision::a_save_keeps_that_the_upgrade_already_fired`.

388. Nested partition searches share one iteration flag.
     Retail `PartitionManager::getClosestObjects`
     (ea-PartitionManager.cpp:3281-3312, `FASTER_GCO` build) dedupes
     objects across cells with `static Int theIterFlag`, incremented
     once per search, and a per-object `PartitionData::m_doneFlag`
     (reset to 0 when the data is created, :1555). The routine is not
     reentrant: its debug build asserts so, but release does not. A
     search started from inside a filter increments the shared flag, so
     the outer search skips every object the inner search marked and
     meets again the ones it had marked itself.
     `Weapon::isWithinAttackRange` against a structure with a contact
     weapon runs `iteratePotentialCollisions`, which is such a search,
     and `PartitionFilterPossibleToAttack` reaches it during
     `AI::findClosestEnemy`, so a terrorist's hunt scan can miss the
     unit beside it. The port kept a fresh set per search; it now keeps
     the shared counter and one done flag per object index
     (`PartitionManager::gco_flags`), reset by `register_object` and by
     a load. They are scratch state, neither saved nor compared. In
     stock crafted9 n1-burton-heroes-2v2 (rng oracle hooks, frame 11240)
     a weapon-range search marked unit 2769, terrorist 2021's hunt scan
     then skipped it and took supply truck 695, whose failed path made
     the 48-cell pathfinder difference. n1 11241 -> none (all 33667
     frames match). Test
     `partition::tests::a_search_inside_a_filter_hides_what_it_met_from_the_outer_one`.

389. A unit in production makes an upgrade button invalid to use.
     `CommandButton::isValidToUseOn` refuses an object whose
     production queue holds an entry with
     `getProductionUpgrade() != NULL`. `ProductionEntry` keeps
     `m_objectToProduce` and `m_upgradeToResearch` in one union, so
     the test is true for a unit entry too, and retail 1.04 refuses
     any object with anything in its queue (rng build 0x54085b tests
     the shared slot at entry+8). The port tested only upgrade
     entries. In ShockWave sw14craft z6 at frame 25209 a
     `TEAM_PARTIAL_USE_COMMANDBUTTON` at 50% of
     Command_UpgradeEMPMines found 12 valid members in retail (two war
     factories and a barracks were building units) and chose six; the
     port found 15, chose seven, reached the propaganda center and
     placed its EMP mines at 25509. The hooked retail build logged both
     the validity answers and the six doCommandButton calls. z6 (first
     mismatch 25509) and sw12craft x2 (24898) now match retail to the
     end.

390. An Enhanced packet router passes a quit on (port addition, Enhanced
     only).
     Retail's quitting player sends its DisconnectPlayer straight to
     each player, and the router drops it. Under the Enhanced profile a
     player the quitter cannot reach directly would wait on the
     quitter's frames for ever, so the Enhanced router passes the
     quitter's own DisconnectPlayer on to every other live player. A
     second copy changes nothing; commands, CRCs and order are
     unchanged.

391. The Enhanced mesh, opt-in (port addition, Enhanced only, CAP_MESH).
     Not in retail, and off by default. When it is turned on, every
     human advertised CAP_MESH and there are three or four of them, each
     player sends its synchronised commands straight to every other
     player and to the packet router, not through the router alone.
     Frame completion counts each sender's commands against its own
     FrameInfo, and a copy arriving twice is dropped by (player, id), so
     the path never changes the command stream or CRCs. A direct copy
     owed to a player stays queued until an ack naming that player
     arrives, either straight or passed on by the router (the router
     sends the sender an AckStage1 naming the player who acked its
     relayed copy). An overdue copy also goes once through the router to
     the overdue players, again after twice and four times the wait, up
     to a second. A pair with no direct ack for max(500 ms, four hedge
     waits) is routed through the router's own copy, with a direct probe
     each second, until a direct ack returns. The mesh times its
     run-ahead from direct copies that were not resent on their timeout
     or hedged, and adds a frame. That run-ahead covers one hop, so it
     is 6-7 frames shorter than the star's on a lossy link, and the
     link's dropouts then stall it more: on the soak's `bad` link four
     players stalled 4.2 s against 1.2 s in 9000 frames. This is why it
     is off by default. Over a VPN it is better: p95 command latency 400
     to 430 ms against about 530 ms.

392. Mission parity check without replays.
     Retail records no single-player game: `RecorderClass::updateRecord`
     skips `MSG_NEW_GAME` when the mode is `GAME_SINGLE_PLAYER`
     (`reference/ea-Recorder.cpp:487`, "replays have been cut for
     them"). Playback is a multiplayer session whenever a slot is
     occupied (`isMultiplayer`, `:1589-1600`), so `startNewGame` always
     runs `prepareForMP_or_Skirmish`
     (`reference/ea-GameLogic.cpp:1313-1316`) and a mission map becomes
     a skirmish. A challenge also needs a current campaign, which
     playback never has (`ea-ScriptEngine.cpp:5805`,
     `ea-GameLogic.cpp:2097-2144`). So the check starts the map instead,
     as the debug-only `-file` does: `GameEngine::init` appends
     `MSG_NEW_GAME(GAME_SINGLE_PLAYER, DIFFICULTY_NORMAL, 0)` and calls
     `InitRandom(0)`, with no campaign (community
     `GameEngine.cpp:693-714`). `tools/mission_oracle.sh` patches a
     debug oracle build (`tools/mission_oracle/mkmission.py` finds
     `parseReplay`'s hook by its bytes in the rng and or16 builds) so
     `-replay <map>` writes `m_initialFile`. With `-ReplayCRCInterval 1`
     the solo game logs every frame's CRC (community
     `GameLogic.cpp:3762-3789`). Two retail runs agree for 300 frames.
     `iron-dunes-tools mission-crcs <map> <frames> [--high-lod]` is the
     port's side; `IRON_DUNES_MISSION_DUMP=dir:from:until` writes
     `DebugFrame` dumps, and `IRON_DUNES_CRC_TRANSFORMS=vel` logs
     physics velocity as `generalszh-or16-vel.exe` does.

393. Fluff is client-only below a High static LOD.
     Outside a multiplayer session, `startNewGame`'s `forceFluffToProp`
     is the machine's static LOD below High (or Custom without
     volumetric shadows). Removable fluff (lamps, benches, drums, signs)
     then becomes client props, not logic objects
     (`reference/ea-GameLogic.cpp:1764-1778`, `:1862-1871`). The oracle
     runs below High: MD_USA01 has 122 fewer logic objects than a
     High-LOD start. `mission-crcs` defaults to the oracle's LOD, and
     `--high-lod` keeps the fluff. The campaign runner
     (`run_campaign_game`) keeps High as before.

394. A campaign start reveals no player.
     `startNewGame` reveals `ReplayObserver` permanently, then walks the
     game info's slots (`reference/ea-GameLogic.cpp:1727-1756`). A
     campaign game has no game info, so its local player starts
     shrouded. The port's single-player start revealed the local player
     permanently; now it reveals the observer and, for a challenge, the
     game info's slot when multiplayer shroud is off.

395. A border switch re-reveals the observer.
     `doBorderSwitch` undoes `ReplayObserver`'s permanent reveal before
     `setActiveBoundary` and makes it again after
     (`reference/ea-ScriptActions.cpp:4929-4960`). The port only
     switched the boundary, so after MD_USA01's opening switch the
     observer was shrouded wherever the restore stopped. That was every
     partition row's digest at frame 1. Test: `fogged_building.rs`
     `a_map_border_switch_reveals_the_new_map_for_the_observer`. The
     test harness also kept a fresh name-key generator, so no player
     name resolved; it now keeps the generator its players were made
     with.

396. Railroad turn: extended Z rotation and folded identity.
     `updatePositionTrackDistance` takes `stdAngleDiff(desiredAngle,
     Get_Z_Rotation())`. `Get_Z_Rotation` returns its `FPATAN` on the
     x87 stack (`0x8b7140`), so the difference rounds once from the
     extended angle (`0x6ae804`-`0x6ae810`). This was a 1-ulp sine on
     MD_USA01's locomotive at frame 2. The inlined `tmp(1)` translations
     and `In_Place_Pre_Rotate_Z` fold over the identity
     (`0x6ae81e`-`0x6ae93a`): `tmp[0][1] = 0 - sin`, the z column's tops
     are literal `+0`, and the back translation adds the y product
     first. A generic pre-rotation left `-0` there in the second and
     third quadrants, which reached each car's matrix at frame 3. Test:
     `railroad.rs` `the_turn_matrix_keeps_retails_positive_zeros`.

397. Single player difficulty bonuses are applied when an object is
     made.
     `Object::initObject` calls `setReceivingDifficultyBonus(TRUE)` when
     the script engine wants difficulty bonuses
     (`reference/ea-Object.cpp:545-548`). The flag starts FALSE in the
     constructor (`:220`), so the setter always reaches
     `Player::friend_applyDifficultyBonusesForObject`
     (`reference/ea-Player.cpp:3370-3402`). In a single player game that
     scales the max health by
     `<Human|AI>SoloPlayerHealthBonus_<difficulty>`, preserving the
     ratio and skipping a factor of 1. It then sets the controller's
     `SOLO_<HUMAN|AI>_<EASY|NORMAL|HARD>` weapon bonus condition (bits
     16-21). The difficulty is the AI's own, or the script engine's
     global difficulty for a player without an AI. The port used to set
     the flag without applying anything. Every campaign and challenge
     map then diverged at frame 1, because retail's AI objects carry
     `m_weaponBonusCondition 00100000` (SOLO_AI_NORMAL) in the
     per-object CRC. The port now follows retail's order: the flag
     starts false, and the setter runs after the upgrade modules and
     before the battle plan bonuses. The `OBJECT_ALLOW_BONUSES` script
     action (`doEnableOrDisableObjectDifficultyBonuses`,
     `reference/ea-ScriptActions.cpp:6363-6374`) uses the same setter on
     every live object in the original's list order (newest first).
     Multiplayer and skirmish games are unchanged, because the apply
     step needs `GAME_SINGLE_PLAYER`. Test:
     `crates/logic/tests/solo_difficulty_bonus.rs`.

398. A structure built out of thin air counts its energy.
     `BuildAssistant::buildObjectNow` makes a structure under
     construction, so `becomingTeamMember` does not count its energy. It
     then simulates `Player::onStructureConstructionComplete`, which
     calls `structure->friend_adjustPowerForPlayer(TRUE)`
     (`reference/ea-Player.cpp:1685`). `Energy::objectEnteringInfluence`
     does not check construction status, so the energy counts at once,
     even though the solo AI's build list clears the status only
     afterwards. The port simulated the completion's footprint, score
     and AI callback but left out the power. An AI's initially built
     power plants therefore never counted. ShockWave GC_LaserGeneral's
     AI read as unpowered at frame 0, and its "If Power is Low" script
     drew an extra random timer. Test:
     `an_initially_built_power_plant_counts_its_energy` in
     `crates/logic/tests/ai_build_list_unit.rs`.

399. A failed attack-follow path still idles its sub-machine (matches
     the original, AIStates.cpp `AIAttackFollowWaypointPathState`).
     onEnter clears the attack-follow sub-machine and sets it to AI_IDLE
     (one idle sleep draw), then runs the base follow-path onEnter. If
     that fails (the last waypoint fails adjustDestination, or the unit
     is IMMOBILE) the main machine goes to AI_IDLE. onExit runs first
     and sets the sub-machine to AI_IDLE again (a second draw), and then
     the main idle draws a third. The port now enters the sub-machine
     idle in `ai_attack_follow_waypoint_path` itself, not on the first
     follow update. On failure it leaves through `leave_attack_idle`,
     which reproduces the second draw and swaps it with the main offset.
     The follow update no longer draws on its moved-on branch. Measured
     on crafted10 o4-deathvalley-eight-generals-ffa8: rebel 1860's mood
     turns its team path into an attack-follow path at 9042, and retail
     draws 23, 16 and 43 where the port drew once. o4 went from
     diverging at frame 9043 to matching all 74,708 frames. Test:
     deploy_attack_follow::a_failed_attack_follow_enters_its_sub_machine_s_idle_on_entry_and_exit.

400. A container drops a dead wanter in its own update (matches the
     original, OpenContain.cpp `pruneDeadWanters`).
     `OpenContain::update` erases from `m_objectEnterExitInfo` any
     wanter that is gone or effectively dead, though the wanter's
     AIEnterState or AIExitState lasts until its own AI update. The port
     computes `hasObjectsWantingToEnterOrExit` by scanning for enter and
     exit states. It now marks a dead wanter `enter_exit_pruned` in the
     transport update and skips marked wanters. The scan runs only for a
     Chinook, the only AI that asks. Measured on crafted10
     o6-flasheffect-three-way: a SupW Missile Defender walking to board
     landed SupW Chinook 495 was killed at 29968. Retail's Chinook
     stopped waiting and took off that frame, which builds its Locomotor
     and makes three random draws. The port took off at 29969. o6 went
     from diverging at frame 29969 to matching to its end. Retail saves
     `m_objectEnterExitInfo` in `OpenContain::xfer`, so it saves the
     prune too; the port keeps the mark in the object extras (v3) and a
     save made between a wanter's death and its AI update round-trips
     (checked against the retail CRCs at 29960 and 29968). Tests:
     chinook_exit_wanting::a_dead_rider_on_its_way_in_is_pruned_by_the_container_update
     and the save round trip.

401. A map's Locomotor block changes every locomotor of that type.
     `Locomotor::m_template` is a `LocomotorTemplateOverride`, and every
     read goes through `friend_getFinalOverride()`
     (`reference/ea-Locomotor.h:438`). So a `map.ini` override, read
     under `INI_LOAD_CREATE_OVERRIDES` (community `GameLogic.cpp:2496`,
     `:2506`; `ea-Locomotor.cpp:587-638`), reaches locomotors that
     already exist and any made later. In 1.04 the parse is at 0x604ad0,
     and the getter it uses is at 0x526210. The port loads its stores
     afresh for each game, so it reads the override into the stored
     template in place, as it already does for special powers and
     crates. Before this fix the port copied the template under a new
     key and dropped it. As a result MD_USA01's CINE combat bike turned
     1.2 times as far as retail's at its first pivot. MD_USA01 now first
     differs at frame 181, not frame 4. Stock maps with a Locomotor
     override in `map.ini`: GC_ChinaBoss (6), MD_GLA02 (1),
     MD_GLA02_CINE (1), MD_GLA05 (3), MD_USA01 (3), MD_USA01_CINE (2),
     MD_USA02 (1), and the skirmish map Hovercraft (2).

402. A landmark bridge's corners use 1.04's sums, not the source's.
     `Bridge::Bridge(Object*)` (`reference/ea-TerrainLogic.cpp:350-353`)
     writes `pos->y + halfsizeY*c + halfsizeX*s` for `toLeft.y` and
     `pos->x + halfsizeX*c + halfsizeY*s` for `toRight.x`. 1.04 rounds
     each product once and adds the two products before adding the
     position (0x4e7cca-0x4e7d91). The other six sums keep the source's
     order, and `Sin` and `Cos` are bare `fsin` and `fcos` (0x8cc040,
     0x8cc050). The normalized `toLeft - toRight` places every tower, so
     the source's order put MD_GLA01's four bridge towers one ulp off in
     y at frame 1. `landmark_corners` now uses the binary's order, and
     MD_GLA01 matches retail for 300 frames.

403. A map's Science blocks override the stored science.
     `ScienceStore::friend_parseScienceDefinition` under
     `INI_LOAD_CREATE_OVERRIDES` (`reference/ea-Science.cpp:194-217`)
     handles a known science by copying its final override, root
     sciences included. It reads the block into that copy and calls
     `addRootSciences` again, and every lookup reads the copy
     (`getFinalOverride`). An unknown science is added to the store, as
     at startup. The port loads its stores afresh for each game, so it
     updates the stored science in place or appends the new one. A
     second definition at startup is still `INI_INVALID_DATA`.
     MD_USA03_END and MD_USA03_END1 redefine the America sciences in
     `map.ini`. They now load; before, they stopped with "unsupported
     map INI part".

404. UnitPromoted is not requested for a unit promoted as it is made
     (matches the retail audio log).
     OCL `InheritsVeterancy` (EA `setVeterancyLevel(v)`, feedback TRUE)
     and `VeterancyGainCreate`'s `setMinVeterancyLevel` give no
     promotion feedback in the port. The retail oracle never requests
     UnitPromoted for an object promoted as it is made. The 12 extras in
     ShockWave a7 were ejected pilots and new units, for example 2832,
     4202, 3366 and 6014. The community build passes FALSE for the OCL
     too. The constructor's production level still gives feedback, as
     there is no evidence either way. UnitPromoted requests in a7 frames
     3000-14900 went from 48 to 36, as retail has.

405. A script counter or flag past the 255th shares slot 0.
     `ScriptEngine::allocateCounter` and `allocateFlag`
     (`reference/ea-ScriptEngine.cpp`) hand out slots 1 to MAX_COUNTERS-1
     and return slot 0 once those are full. The timer countdown starts at
     slot 1, so slot 0 is never decremented. The port grew its vectors
     without bound; ShockWave defcon FFA6 names 257 counters, so its
     `Catch0` timer expired in the port and fired scripts retail never runs.
     Later names now share `spare_counter` and `spare_flag`, which the
     snapshot saves as slot 0. sw15craft a3-defcon-ffa6 first mismatch 6412
     -> 22341.

406. A dead or unresponsive transport ignores move-and-evacuate.
     `aiMoveToAndEvacuate` (`AIUpdate.cpp:2631`, overridden at
     `ChinookAIUpdate.cpp:1299`) first checks
     `isAllowedToRespondToAiCommands` (dead, sleeping, or player commands
     forbidden). The port skipped the check, so a dead Comanche entered
     MoveAndEvacuate and drew its idle-state random.
     `ai_move_to_and_evacuate` now takes the CommandSource and applies the
     gate. sw15craft a4-irondragon-4v4-long 4521 -> 20939.

407. W3D files load from Data/English/Art/W3D first.
     `GameFileClass::Set_Name` (`W3DFileSystem.cpp:170-188`) tries
     `Data/<language>/Art/W3D/<file>` before `Art/W3D/<file>`. The port
     looked only in Art/W3D, so ShockWave's combat bike rider
     (UITer_Local_A5 from W3DEnglishZH.big) lost its animation and its
     PARA_MAN bone came from the base pose, which misplaced a paradropped
     bike under its chute. The language is fixed to English, like the
     viewer's. sw15craft a6-dogsofwar-2v2 7581 -> 11131.

408. A `-file` mission start dispatches one pre-game retaliation
message.
     `MSG_NEW_GAME` is dispatched by a `GameLogic::update` whose
     `AI::update` still runs `PlayerList::update` on the pre-game list. That
     list's local player 0, on logic frame 0, sees
     `m_clientRetaliationModeEnabled` (TRUE by default,
     `GlobalData.cpp:1084`) differ from its logical mode (FALSE,
     `Player.cpp:533`) and appends `MSG_ENABLE_RETALIATION_MODE(0, TRUE)`
     (`Player.cpp:740-756`). The message reaches the first in-game frame's
     command list as player 0's. Its dispatch prologue creates player 0's
     empty selection group and destroys it at once
     (`GameLogicDispatch.cpp:364-381`), which spends an AIGroup id and turns
     on the new player 0's retaliation. Retail evidence from rng-build
     hooks: the post at 0x548884 logs "RP 0 player 0 local 0" before the
     map's players exist, and createGroup is called from the dispatcher at
     0x649659. The map's local player posts again every 30 frames, but none
     of those reach a solo `-file` game's command list in 62 frames.
     `mission-crcs` now queues that message before frame 0
     (`pre_game_retaliation_message`), for `-file` starts only. A
     shell-started campaign is unverified. Network and replay games already
     carry their recorded 1097 messages. The live client never posts 1097;
     that gap is separate.

409. StateMachine::clear of a wander-in-place, repulsor flight or exact
path runs only onExit.
     The port entered AI_IDLE there and drew an idle sleep offset
     (`ea-StateMachine.cpp:351-370`, `ea-AIStates.cpp:2336-2344, 4334-4345,
     4738-4741`). A panicking civilian killed on GC_DemolitionGeneral frame
     207 drew one. The ChinookFlight branch still enters idle and was not
     checked.

410. A changed current locomotor has its group recompute its speed.
     `chooseGoodLocomotorFromCurrentSet` calls
     `getGroup()->recomputeGroupSpeed()` when the locomotor changes
     (`ea-AIUpdate.cpp:857-891`), and `chooseLocomotorSetExplicit` empties
     `m_curLocomotor`, so a new set always counts as a change. The port
     never marked the group, so GC_DemolitionGeneral's group 1 `m_dirty`
     differed at frame 208. The port compares locomotor indexes, which is
     equivalent within one set. Set changes now report a change through
     `AiState::choose_locomotor_set_noting_change` and the callers mark the
     group (`ObjectList::recompute_group_speed_of`). This touches skirmish
     AI paths (mob members, panic, jets, chinooks, bikes, upgrades).

411. HAS_FINISHED_SPEECH and HAS_FINISHED_AUDIO wait for the event's
length.
     `ScriptEngine::isSpeechComplete` and `isAudioComplete`
     (`ScriptEngine.cpp:7292-7360`) keep each event asked about with the
     frame it ends: this frame plus `REAL_TO_UNSIGNEDINT(getAudioLengthMS /
     MSEC_PER_LOGICFRAME_REAL)`, however long ago the sound began. Asked on
     or after that frame it is complete and forgotten. The lists are saved
     in `ScriptEngine::xfer`. The port answered true at once;
     `HAS_FINISHED_VIDEO` stays true. On GC_Stealth the lose script's
     `HAS_FINISHED_SPEECH Taunts_Stealth095` (141 frames) is first asked on
     frame 92, so retail reaches DEFEAT on 233, where the port defeated on
     92. `getAudioLengthMS` is read by the host
     (`iron_dunes_tools::audio_length`): a WAVE's `data` bytes times 1000
     over its average bytes per second, whole milliseconds (for IMA ADPCM
     the block count, not the `fact` sample count); an MP3's decoded
     samples; the attack, sound and decay files' lengths summed.

     Departure: a non-logical event's random sound, attack or decay index
     comes from the audio random stream, which the logic cannot follow, so
     the port takes the first. With no host (unit tests) every length is 0,
     the old behaviour. GC_Stealth now matches all 354 retail frames;
     GC_DemolitionGeneral and GC_LaserGeneral match through retail's end.

412. audio-render hears from retail's replay start camera by default.
     The retail oracle runs `-headless`, so no view sets the audio listener
     and it stays at the world origin. `audio-render --headless` hears from
     the origin to compare against it. Without the flag, the listener is
     retail's replay start camera (`retail_start_view`, as `watch3d
     --retail-view`), which is what a player watching the replay hears. With
     the origin listener, ShockWave a7 frames 3000-14983 differ from retail
     by 20 requests in total (45632 before).

413. FX-list and disabled sounds are judged after the logic frame.
     Retail judges the shroud for `FXList::doFXPos` (a cell not clear for
     the local player) and `doFXObj` (an object fogged or worse) at the
     moment of the call (`ea-FXList.cpp:806-829`). The port records the
     sound as an `FxEvent` with its `FxGate` and the client judges it after
     the logic frame, with shroud and positions at frame end. The same holds
     for the disabled and enabled sounds of `setDisabledUntil` and
     `clearDisabled`.

414. Tree events start as client-only FxEvents.
     Retail calls `TheTerrainVisual->unitMoved` and
     `removeTreesForConstruction` directly from the logic. The port records
     them as client-only FxEvents (`TerrainObjectMoved`,
     `ClearedForConstruction`) at the same call sites, with no RNG draw and
     no state change, so CRCs are unchanged.

415. The tree buffer steps toppling once per logic frame.
     Retail steps toppling trees at draw time, guarded by
     `m_lastFrameUpdated`. The viewer's tree buffer consumes the events and
     steps once per logic frame; the two match at one draw per frame. Tree
     darkening from the shroud (`m_isDarkened`) is not ported, and
     audio-render does not play the CrushTree and TreeBounce sounds.

416. A bunker buster killing itself plays CrashThroughBunkerFX; rally
markers draw retail's models.
     `BunkerBusterBehavior::update` plays CrashThroughBunkerFX when frame %
     `CrashThroughBunkerFXFrequency` == 1 while MISSILE_KILLING_SELF is set.
     Play mode draws rally line and waypoint nodes with W3DWaypointBuffer's
     SCMNode model and the rally point with the ControlBar's
     RallyPointMarker (SCMRally, looping, DownwindAngle, local player
     colour). The rings and post remain the fallback when the models do not
     load.

417. An attack's exit clears the AI machine's goal object.
     `AIAttackState::onExit` ends with `friend_setGoalObject(NULL)` on the
     AI's own machine, whichever machine the attack ran in
     (`AIStates.cpp:5738-5767`). A tunnel guard's return stage sets its
     tunnel as that goal (`AITNGuard.cpp:593-594`), and `getEnterTarget`
     hands the goal to `OpenContain::onCollide`. When an inner attack is
     given up or gives way to an aggressor, its exit drops the tunnel: the
     guard no longer enters it on touch, and a later temporary move goes to
     its own position. The port's `exit_attack` kept the goal. Found twice:
     crafted ShockWave a6-dogsofwar-2v2 (first mismatch 11131, now a match;
     SW28) and stock p1-fallenempire-hard-ffa4 (a recruited tunnel defender
     moved toward its old tunnel at 8925, first mismatch 8927 → 22283; ST11).
     Tests: `a_tunnel_guard_inner_attack_giving_way_to_an_aggressor_forgets_the_tunnel`
     and `a_tunnel_guards_given_up_attack_forgets_the_tunnel`.

418. Object::setTeam neutralises a team of an inactive player.
     If the team's controlling player is an observer or dead
     (`!isPlayerActive()`), `Object::setTeam` swaps in the neutral player's
     default team (`ea-Object.cpp:830-839`). Script teams recruiting a dead
     player's units thus make them neutral. `capture::set_team` now
     redirects (stock p3-beartown-hard-ffa4, 27013 → match). Test:
     `joining_a_dead_players_team_makes_the_object_neutral`.

419. Tree and crate sounds reach the client; play mode hears trees a frame late.
     The client's tree buffer hands its ToppleFX (CrushTree) and BounceFX
     (TreeBounce) lists to the audio engine behind doFXPos's shroud test;
     this supersedes 415's note that audio-render does not play them. Crate
     pickups record their ExecuteFX, money, salvage and unit sounds,
     sabotage feedback and HijackDriver as client-only FxEvents (no state
     change, no draws). Departure: play mode's audio runs before the scene's
     tree step, so trees sound one logic frame after retail's; watch3d and
     audio-render play them in the frame they happen. Tree darkening is not
     ported (retail's `DarkeningFactor` is zero for every stock and ShockWave
     tree); `flashAsSelected` for sabotage feedback is not drawn.

420. FlightDeckBehavior keeps designated orders and launches waves.
     Ports `aiDoCommand`, `propagateOrdersToPlanes`, `hasTakeoffOrders`,
     `propagateOrderToSpecificPlane` and the launch-wave part of `update()`
     (ramp up, launch after LaunchRampDelay, catapult, ramp down; DOOR_2/3
     states). Orders from outside the AI record the designated command, target
     and position; object attacks reach the jets as
     `aiForceAttackObject(..., CMD_FROM_PLAYER)`, idle as `aiEnter(carrier)`.
     The xfer writes the designated target, position and per-runway frames
     (MD_USA02 402 -> 430). Test: `flight_deck_orders.rs`.

421. A jet in ParkOrient on a deck hovers over `runwayPrep`.
     `JetOrHeliParkOrientState` uses `ppinfo.runwayPrep` when the jet has
     OBJECT_STATUS_DECK_HEIGHT_OFFSET, else the parking space (MD_USA02
     430 -> 627).

422. A jet replays a stored force attack as a force attack.
     `AiCommand::AttackObject` gains `force` (AICMD_FORCE_ATTACK_OBJECT, xfer
     id 12); a jet keeps the force type of its pending command (MD_USA02
     627 -> 1290).

423. MAP_REVEAL_PERMANENTLY_AT_WAYPOINT reads (waypoint, radius, player, name).
     The reveal's name is parameter 3 (`ScriptActions.cpp:6015, 7435`); the
     port took it from parameter 0 (MD_USA02 1290 -> 1652). Test:
     `script_reveal_permanent.rs`.

424. The local player's retaliation post reaches the command list once input is enabled.
     `Player::update` of the local player posts MSG_ENABLE_RETALIATION_MODE on
     frames that are multiples of 30 while the mode is off.
     `CommandTranslator` destroys non-system messages only while input is
     disabled (`CommandXlat.cpp:2345-2350`), so the headless loop follows
     DISABLE_INPUT and ENABLE_INPUT and posts after a played frame. This
     replaces the old claim that these posts never reach a solo command list
     (MD_USA02 1652 -> 3000, MD_GLAMINI 766 -> 3000, Training01 164 -> 300).

425. NAMED_EXIT_ALL goes through aiDoCommand.
     `doNamedExitAll` calls `aiEvacuate`, so a Chinook that has not landed
     lands first and keeps the order (`ChinookAIUpdate.cpp:1313-1325`; MD_USAMINI
     544 -> 3000). Test: `chinook_evacuate.rs`.

426. findSuitableAirfield's map-status filter runs after the parking reservation.
     `PartitionFilterSameMapStatus` follows the reserving
     `PartitionFilterHasParkingPlace`: an off-map jet refuses on-map airfields
     but they keep the space the earlier filter reserved (MD_GLA03 -> 3000).

427. The pathfinder's logical extent is the active boundary's.
     `processPathfindQueue` takes `TheTerrainLogic->getExtent`, which is
     `m_boundaries[m_activeBoundary]`, the one MAP_SWITCH_BORDER selects; the
     port read the first boundary, so `checkForAdjust` snapped MD_USA04's
     intro C130s to another goal (60 -> 300). Test:
     `pathfind_logical_extent.rs`.

428. ThingTemplate::isEquivalentTo accepts a shared final override.
     `ea-ThingTemplate.cpp:1488`. A command button resolved before map.ini
     names the master template while `findTemplate` returns the map's
     override, so `isPossibleToMakeUnit` failed and MD_GLA05's AI never rebuilt
     its Patriots (242 -> 300). Test: `template_override_equivalence.rs`.

429. A squad attack's next victim is a living squad member.
     `PartitionFilterAcceptOnSquad` also refuses effectively dead objects
     (`ea-PartitionManager.cpp:5265-5268`); `choose_victim` skips them
     (MD_CHI02 486 -> 2170).

430. A Chinook counts a rider deleted on its way in until its container updates.
     `~AIUpdateInterface` halts the state machine, so no WANTS_NEITHER is
     sent and the `m_objectEnterExitInfo` entry stays until
     `pruneDeadWanters`. Port-only `Object::stale_wanters` (Chinook
     containers, saved in object extras version 4) models it (MD_CHI05
     634 -> 1235).

431. Client audio and flashes (departures only).
     A sound asked for on an object destroyed later that frame plays at its
     last position; quiet 3D sounds are released (mixer cull) and muted ones
     culled by volume without VolumeShift; `m_captureFlashPhase` is set only
     by the constructor. Logic emits client-only `FxEvent::Flash` (no state
     change, no RNG draw). Departure: play mode starts a flash once per logic
     frame actually run, so skipped catch-up frames start it too. Unresolved:
     ChinookAmbientLoop, retail 30 requests against the port's 6 (a refusal
     band just inside MaxRange 600; canPlayNow's shroud test or Limit 2).

432. A particle system template with no Priority is the lowest priority.
     `ParticleSystemInfo` starts `m_priority` at PARTICLE_PRIORITY_LOWEST
     (`ParticleSys.cpp:730`); the viewer defaulted to NONE, which the minimum
     priority refuses. Six ShockWave templates lack the line (ERA tank-struck
     smoke and sparks among them); no stock template does.

433. A docking supply truck wants again only when it is available for
     supplying.
     `SupplyTruckStateMachine` leaves docking for wanting on
     `ownerAvailableForSupplying` (idle and `isAvailableForSupplying`) and
     for busy on `ownerNotDockingOrIdle` (neither idle nor in AI_DOCK;
     `ea-SupplyTruckAIUpdate.cpp:432`, `795-812`). The port moved on idle
     alone, so a Chinook idle after its dock but still carrying a rider
     wanted, failed and regrouped, drawing a `findPositionAround` angle
     (crafted p1-fallenempire-hard-ffa4 22283 -> match). Test:
     `supply_chinook_containment::an_idle_docking_chinook_with_a_rider_stays_docking`.

434. A player's attack move clips its goal into the map.
     `AIUpdateInterface::privateAttackMoveToPosition` sets its goal through
     `setGoalPositionClipped`, which keeps a player's goal half a partition
     cell inside the map. The port set it unclipped, so an attack move
     ordered off the map edge adjusted the units' goals from the first
     pathfind row (crafted r4-bitterwinter-long-1v1 15151 -> match). Test:
     `player_move_clip::a_player_attack_move_is_clipped_inside_the_map`.

435. The logic reads the newest map.ini AIData override.
     `AI::newOverride` makes each map.ini AIData block a copy of the link
     ahead of it, parsed over, at the head of `m_aiData`, so every
     `TheAI->getAiData()` read after the map loads sees the map's values.
     The port parsed the overrides only for the logic CRC and gave the
     logic the AIData.ini block. MD_CHI02's map.ini gives its GLA side
     gatherers 2/4/6 and skill sets led by SCIENCE_MarauderTank, so the AI
     can build "BG01 Base Defenders 02" (MD_CHI02 2170 -> 3000). The CRC
     still writes the chain newest first, ending with the loaded block,
     which the frame hook, snapshots and section CRCs take as `ai_base`.
     Test: `campaign_game::a_map_ini_ai_data_block_is_the_ai_data_the_logic_reads`.

436. A structure's footprint reads its cached height above its own layer.
     `Pathfinder::classifyObjectFootprint` (`AIPathfind.cpp:526`) skips a
     structure "up in the air" by `getHeightAboveTerrain()`, which is
     `Object::calculateHeightAboveTerrain` (height above `getLayerHeight`
     on the object's own layer), cached in `m_cachedAltitudeAboveTerrain`
     until the object moves (note 284). The port measured z less the
     ground afresh, so the cache was never filled and a structure on a
     wall layer was measured against the ground. Add and remove now read
     `ai::height_above_terrain`. ShockWave crafted a3 (sw15craft): Stinger
     site 522, stamped at 1132, kept height 0 when a neighbour's
     `flattenTerrain` lowered the ground by 3.6 at 2112, so at 22341
     `findAttackPath` (`AIPathfind.cpp:7036`) checked the view (616
     cells) where the port skipped it (a3-defcon-ffa6 22341 -> match).
     Test: `gla_sneak_attack_ocl_structure::a_structure_keeps_the_height_its_footprint_cached_when_the_ground_drops`.

437. Linear offset texture mappers scroll in closed form (departure).
     Retail's `LinearOffsetTextureMapperClass` accumulates the offset per
     draw from `WW3D::Get_Sync_Time()` deltas (33 ms a drawn frame). The
     viewer computes it in f64 from `logic_frame * 33 ms`, so a paused
     game holds the scroll and the phase does not depend on how often a
     mesh was drawn. Treads scroll with movement as note 446 describes.

438. An exact waypoint path's own move goal stays zero.
     `AIFollowWaypointPathExactState::onEnter` gives the waypoint to the
     machine's goal (`getMachine()->setGoalPosition`) but never to its own
     `AIInternalMoveToState::m_goalPosition`, which keeps the constructor's
     zero (`AIStateMachine.h:253`, `AIStates.cpp:4287-4330`). Every repath
     of the state requests that zero (`AIStates.cpp:1607`). A script that
     deletes a follower takes its path away (`GameLogic::destroyObject`
     destroys the path), and its update still runs that frame: retail asks
     for a path to (0, 0, 0), which fails `validMovementPosition` or the
     quick check and ends in `findClosestPath` (hooked: 4835 and 3372
     cells for MD_CHI05's deleted CINE_Invaders01 members 340 and 334 at
     1234), so the pathfinder queue stops after three requests. The port
     seeded the state with the waypoint. MD_CHI05 and MD_CHI05_Intro 1235
     -> 3000, MD_USA01 and MD_USA01_CINE 398 -> 3000. Test:
     `an_exact_path_follower_repaths_to_its_states_zero_goal` (object.rs).

439. A parachute counts its rider, so evacuateTeam empties chutes too.
     `ParachuteContain` is an `OpenContain`: `getContainCount` is its one
     rider and `removeAllContained` releases him through
     `ParachuteContain::onRemoving` (`positionRider`). The port counted no
     riders in a chute, so `Team::evacuateTeam` (PLAYER_KILL) skipped the
     chutes in MD_USA04's cargo plane. Retail empties them first (made
     after the plane, they lead the member list): the rangers land below
     chutes still at the plane's position, unturned, before
     `TransportContain::onRemoving` moves the empty chutes to WeaponA01 and
     the plane's angle (retail hook on onRemoving / Thing::setPosition at
     1040). MD_USA04 1040 -> 3000. Test:
     `team_evacuate::a_chute_in_a_plane_drops_its_rider_before_the_plane_drops_the_chute`.

440. A chute keeps its rider above the rider's own layer.
     `ParachuteContain::positionRider` lifts the rider by
     `getHeightAboveTerrain` (`ParachuteContain.cpp:593`), the height above
     `getLayerHeight` of the rider's layer; the port used the ground's
     height, so MD_USA04_CINE's ranger over a bridge kept sinking (1162 ->
     3000). Test:
     `wall_removal::a_chute_keeps_its_rider_above_the_riders_own_layer`.

441. A map's rank level limit is at least 1.
     `GameLogic::setRankLevelLimit` raises a limit below 1 to 1
     (`GameLogic.h:230`). MD_ShellMap's script sets 0; retail then caps
     skill points at rank 1's 0 (hooked addSkillPoints at 296: value 25,
     level cap 1, point cap 0), where the port left them uncapped (+26).
     MD_ShellMap 297 -> 3000. Test:
     `pool_script_actions::a_rank_level_limit_below_one_is_one`.

442. A dying jet circles while its cached height is above the terrain.
     `Locomotor::maintainCurrentPositionWings` circles a motive object
     only while `obj->isAboveTerrain()`, and `JetSlowDeathBehavior::update`
     takes the height on the ground layer from `getHeightAboveTerrain()`.
     Both read `m_cachedAltitudeAboveTerrain`, which `setLayer` keeps (note
     284). The port measured both afresh. A MiG whose slow death moved it
     onto a bridge's layer is still circling on the next frame in retail,
     so the circling turns it level at its heading before physics rolls it
     once; the port stopped a frame early and rolled it twice (crafted
     r7-mountainfox-hard-ffa4 7438 -> 8131). Test:
     `a_dying_jet_circles_while_its_cached_height_is_above_the_terrain`
     (jet_slow_death.rs).

443. A parachute's low-altitude damping asks the rider's own layer.
     The sway damping applies when `rider->getHeightAboveTerrain()` is at
     most ALTITUDE_DAMP_START (`ParachuteContain.cpp:390`), the rider's
     cached height above his layer; the port used the ground height. With
     note 440 this takes r7 from 8131 to a match. Test:
     parachute_rider_bridge_layer.rs (positionRider on a bridge's layer).

444. A climbing infantryman's probe divides by the root.
     `moveTowardsPositionClimb` reads the ground one unit toward its goal
     along the flat way there normalized by an inlined
     `Coord3D::normalize`: `sqrt(y*y + x*x)`, each part divided by it
     (0x6057f9-0x60584c in the rng build). The port used
     `Vector3::Normalize`'s `Inv_Sqrt` product, an ulp off at times; on a
     cliff that moves the probed ground by thousandths and the climbing
     speed with it (crafted r6-urban-infantry-2v2 26410 -> match). Test:
     `the_climb_probe_divides_by_the_square_root` (locomotion.rs unit
     test).

445. Grid and edge texture mappers run in closed form (departure).
     Retail's mappers live in the shared mesh model's vertex materials and
     advance per draw from `WW3D::Get_Sync_Time()` since the prototype was
     loaded; the port computes them in closed form from `logic_frame * 33
     ms` (as note 437), so the phase is counted from the game's start, not
     the prototype's load. Texture infos: retail's address modes and mip
     switch are state of the shared `TextureClass` read at draw time; the
     port reads them when a model is uploaded, so a texture info loaded
     later does not change models already uploaded (no stock or ShockWave
     texture sets CLAMP_U/V, and NO_LOD only turns mips off, so no game
     data shows a difference). W3DTEXTURE_TYPE_BUMPMAP's bump format is
     not made (only `BumpEnvTextureMapperClass` reads it; BUMPENV is not
     drawn).

446. Tread scrolling runs once per logic frame (departure).
     Tread scrolling runs once per logic frame while the drawable is in
     the view's region, where retail's `doDrawModule` runs once per drawn
     frame (the same at 30 fps, not at other draw rates). In the pivot
     branch retail's middle (unsuffixed TREADS01-04) treads take
     `offset_u` uninitialised or left over from the previous tread in the
     loop; the port leaves them as they were. Retail applies the override
     only on `DX8MeshRendererClass`'s immediate (unsorted) path and clamps
     it when the mapper has ClampFix; the port applies it to every tread
     part and always wraps (no stock tread mapper seen sets ClampFix;
     sorted treads not checked). `isTimeFrozenDebug` is not modelled.

447. A 3D sound's volume follows 1.04's range fade (departure).
     A 3D sound's effective volume, which the playing-list cull compares
     with MinSampleVolume, follows 1.04's `getEffectiveVolume`
     (0x4104b0): with AudioSettings `Use3DSoundRangeVolumeFade` the
     volume past MinRange is scaled by `1 - ((d - min) / (max -
     min))^e`, e = `3DSoundRangeVolumeFadeExponent`, not EA's released
     `min / distance`. The constructor (0x4a389e) sets Yes and 4.0 and
     no shipped INI changes them. The fade is computed in double (CRT
     pow) from single inputs; the audible gain keeps Miles' min/distance
     rolloff. Retail's hooks show ChinookAmbientLoop released by this
     cull (0.125 -> 0.010 over 1926-1936); the port now matches 30/30
     requests where it matched 6. Tests: viewer mixer
     `effective_volume`, game-data audio.

448. A visible payload is fired through any projectile module; braking holds z only for projectiles; a failed enter keeps its goal.
     (1) `DeliverPayloadAIUpdate`'s DeliveringState asks every behavior
     module of a visible payload for `getProjectileUpdateInterface()`
     whatever its KindOf (`ea-DeliverPayloadAIUpdate.cpp:858-872`); the
     port also required KINDOF_PROJECTILE, so ShockWave's V1FlyingBomb
     was dropped as a bomb instead of fired, and `buildTransformMatrix`
     leaves its matrix one ulp short of unit length (z axis 0x3F7FFFFF).
     (2) `PhysicsBehavior::update` holds a braking object's z only if it
     is `isKindOf(KINDOF_PROJECTILE)`, and `m_pui` comes from `getPui`,
     which needs that kind too (`ea-PhysicsUpdate.cpp:673-687`,
     `:240-252`); a dying V1FlyingBomb fell to the ground (25.0) a frame
     earlier than the port's 25.49. (3)
     `AIUpdateInterface::privateEnter` sets the machine's goal object
     before `AI_ENTER` checks the capacity
     (`ea-AIStates.cpp:6221-6230`); a full transport fails only
     `onEnter`, and a temporary `AI_MOVE_TO` kept through `clear()`
     heads for it (`AIMoveToState::update`, `:2091-2096`). The port kept
     the enter goal only in its Enter state, so infantry sent to a full
     Troop Crawler repathed to their old goals. Crafted b1-salvage-bot
     15820 and b4-stealth-bot-urban 10222 -> match. Tests:
     `a_delivered_missile_payload_without_the_projectile_kind_is_fired`,
     `a_braking_missile_without_the_projectile_kind_still_moves_in_z`,
     `an_enter_that_finds_the_transport_full_keeps_it_as_the_goal_object`.

449. A computer player's sleeping unit ignores a hunt, attack-area or attack-team order.
     `AIUpdateInterface::aiDoCommand` (AIUpdate.cpp:2626) first asks
     `isAllowedToRespondToAiCommands` (AIUpdate.cpp:2596): the dead
     refuse, and so does a unit whose mood matrix has MM_Controller_AI
     and MM_Mood_Sleep unless the command is
     AICMD_MOVE_TO_POSITION_EVEN_IF_SLEEPING. `aiHunt`, `aiAttackArea`
     and `aiAttackTeam` go through it, and the port's refused only the
     dead. ShockWave Training01's TEAM_HUNT at 894 on a sleeping patrol
     never starts in retail (a hook on `privateHunt`, 0x5acf10, logs no
     call); the port entered AIHuntState and drew its scan time. The
     overriding modules' work before their own gate stays first (assault
     transport reset, `JetAIUpdate::getProducerLocation`, Chinook
     `setAirfieldForHealing(INVALID_ID)`, the dozer's
     ACTIVELY_CONSTRUCTING bit). Training01 first mismatch 894 -> match.
     Test:
     `command_button_hunt::a_sleeping_computer_unit_ignores_a_hunt`.

450. A hive's slave given the hive's damage takes the hive's shock wave.
     `HiveStructureBody::attemptDamage` hands a propagated hit to the
     slave closest to the shooter with
     `slave->attemptDamage(damageInfo)`, which is
     `Object::attemptDamage` (`Object.cpp:1911-1951`): the slave's body
     takes the damage, then the shock wave pushes the slave with
     `applyShock`, spins it (`applyRandomRotation`, nothing for a
     stick-to-ground body) and stuns it. The vector is the one
     `dealDamageInternal` measured to the hive, and the hive's own
     `attemptDamage` still applies it to the hive afterwards. The port
     gave the slave only the body damage, so its physics was never
     woken. The weapon's damage loop now leaves the shock wave with the
     damage for the first body it reaches (port-only transient
     `ObjectList::pending_shockwave`, never saved), and the hive applies
     it to the slave after the slave's body. ShockWave a4: a nuke's
     shock wave on a Stinger site at 20923 woke its soldier's physics in
     retail. Test:
     `a_hive_slave_given_the_damage_takes_the_hive_shock_wave`
     (shockwave_source.rs).

451. A turret rider's turn adjustment has a folded +0.0 third column.
     `Object::getSingleLogicalBonePositionOnTurret` builds
     `turnAdjustment` from the literal identity, and the inlined
     `In_Place_Pre_Rotate_Z`'s third column (`c*0 - s*0`, `s*0 + c*0`)
     is `+0.0` in retail; the generic sums give `-0.0` in the second row
     when the turret's sine and cosine are both negative. The zero was
     confirmed against retail's transform log (XF logger): a flat
     Overlord's propaganda tower had `-0.0` where the port ended its
     first row in `+0.0`. That the compiler folds the columns to a
     constant is an inference from this result, not read from the
     binary. Only the CRC sees it: a4 differed at 32300, 32305 and 32307
     and matched in between; a4 now matches to the end. Test:
     `a_turret_turned_past_a_quarter_back_keeps_retail_signed_zeros`
     (overlord_turret_riders.rs).

452. A firestorm plays its particle systems, FX list and scorch.
     The port's viewer drew no firestorm.
     `FirestormDynamicGeometryInfoUpdate`
     (ea-FirestormDynamicGeometryInfoUpdate.cpp) is a client-side module
     as well: once the logic's DynamicGeometry has started, the viewer
     creates each named ParticleSystem (up to 16) at the object's x,y on
     the ground plus ParticleOffsetZ and queues the FXList once. Every
     frame each live system's emission volume radius is set to the
     object's geometry major radius (`setVolumeSphereRadius` /
     `setVolumeCylinderRadius`, which act on sphere and cylinder volumes
     only, as retail's do). When `switched_directions` first becomes
     true it adds a scorch of ScorchSize with type 0 (SCORCH_1).
     Port-only `set_emission_volume_radius` in particles.rs is a
     per-system override of the template's radius. Evidence: retail
     screenshot comparison, ShockWave s2 (salvage-vs-special, frame
     15000) mean SSIM 0.921 -> 0.949, with scorch field and fire
     matching the retail crop. Test: a unit test of
     `set_emission_volume_radius` (particles.rs).

453. A brownout an object's own power brings pauses none of its powers.
     `Object::Object` calls `setTeam` (`ea-Object.cpp:321`) before it
     makes any behavior module, and `Player::becomingTeamMember` adjusts
     the player's power then (`friend_adjustPowerForPlayer`, unless the
     object is under construction). When that consumption browns the
     player out, `onPowerBrownOutChange` disables the new object
     (`doPowerDisable`) while `m_behaviors` is still empty:
     `pauseAllSpecialPowers` pauses nothing and no module's
     `onDisabledEdge` runs. The `SpecialPowerModule` constructor then
     starts with `m_pausedCount` 0, so the object is disabled but its
     timer runs, and the power's return (`clearDisabled`,
     `pauseCountdown(FALSE)` on a count of 0) leaves its ready frame
     alone. The port makes its modules before this power change, so the
     brownout paused the new object's own timer and the return added the
     outage. Port-only `ObjectList::modules_unmade` names the object
     during `new_object`'s power change; `pause_all_special_powers` and
     `on_disabled_edge`'s module loop skip it. Evidence: a hook on the
     rng build's `SpecialPowerModule::pauseCountdown` (0x6d1200;
     `target/tmp/np16/mksp.sh`) on MD_CHI05_Intro logs no pause for the
     three US particle cannons and, at 2764, three unpauses with count 0
     (available 2467/6067/7867, paused-on 2317, from `clearDisabled`'s
     call at 0x528d8e). MD_CHI05_Intro: first mismatch 6067 -> matches
     through 10002. Test:
     `special_power::a_brownout_a_new_object_brings_does_not_pause_its_own_powers`.

454. A sleeping computer unit ignores a guard or position attack.
     `aiGuard` and `aiAttackPosition` go through `aiDoCommand`, whose
     `isAllowedToRespondToAiCommands` (`ea-AIUpdate.cpp:2626-2629`)
     refuses the dead, a unit not accepting commands, a player-forbidden
     unit and a computer player's units in the sleep mood. The port's
     `ai_guard` and `ai_attack_position` refused only the dead; they now
     use the hunt's gate (note 449), after the overrides' early work. No
     mission or replay was seen to diverge on this; it completes the
     hunt behind note 449. The other `ai_*` entry points either gate
     already (wander, waypoint paths, move, face, dock, combat drop,
     guard object/retaliate, evacuate) or were not audited (attack
     object, enter/exit, follow path, idle, get healed/repaired, hack,
     rappel, tunnel guard, resume construction). Test:
     `command_button_hunt::a_sleeping_computer_unit_ignores_a_guard_and_a_position_attack`.

455. A China command center shows its radar tower as retail does.
     `RadarUpdate::extendRadar` sets RADAR_EXTENDING, and
     `RadarUpdate::update` clears it and sets RADAR_UPGRADED once the
     extension is complete (ea-RadarUpdate.cpp:74-117). The logic kept
     that state (`ModuleState::Radar`) but the viewer never derived
     either condition from it, so the radar draw module of
     Nuke_ChinaCommandCenter (ModuleTag_02, NBConYard_A2 under
     RADAR_UPGRADED) showed a bare pad. Port-only
     `animate::radar_conditions` derives both in watch3d's
     animate_frame, which play shares. Edge case not modelled: a second
     `extendRadar` after completion (a re-applied upgrade) leaves retail
     with both RADAR_EXTENDING and RADAR_UPGRADED set, while the derived
     state shows only RADAR_UPGRADED. Evidence: 1.04 00-31-22 frame
     12000 mean SSIM 0.947 -> 0.954; the tower draws as in retail. Test:
     `a_radar_extends_after_its_upgrade_then_shows_upgraded`.

456. An object on no partition cell plays no FX.
     FXList::doFXObj returns when getShroudedStatus is above
     PARTIAL_CLEAR (FXList.cpp:820), and an object with no cells of
     interest is SHROUDED for every player (PartitionManager.cpp:1647).
     Its cells come only at the partition's next update. A rocket
     buggy's GLARocketBuggyFullDebris dies the frame it is made, so
     retail never plays its initial FX_RocketBuggyAirDeathGroundPart.
     The port played it: 6 ground smoke particles plus 12
     BuggyNewAirDeathSubExplosionSmoke, 120 extra DEATH_EXPLOSION
     particles. `record_fx_obj` now drops that event
     (`is_off_partition_cells`). Not ported: the query's
     m_everSeenByPlayer side effect for the local player (the logic has
     no local player and the object dies at once). Logic CRCs are
     unaffected, since fx_events are client-only. Evidence: census at s2
     15000, priority 7, retail 154, port 280 before and 154 after.

457. A radar extended again keeps RADAR_EXTENDING.
     RadarUpdate::update returns early once m_extendComplete is set, so
     a second extendRadar sets RADAR_EXTENDING and a done frame that
     nothing clears; retail then has RADAR_EXTENDING and RADAR_UPGRADED
     both set. This closes the edge case left open in note 455:
     `radar_state_conditions` now adds RADAR_EXTENDING when
     extend_done_frame is not 0 and the extension is complete. Test: a
     new radar test for the re-extend.

458. A game's difficulty reaches its computer players.
     `prepareNewGame` hands MSG_NEW_GAME's difficulty to
     setGlobalDifficulty before startNewGame makes the players, so the
     port sets `PlayerList::global_difficulty` from the game (headless
     single player, `replay_start`). The AIPlayer constructor copies it
     (ea-AIPlayer.cpp:104), a skirmish side's skirmishDifficulty
     replaces it (ea-Player.cpp:909), and `get_player_difficulty` falls
     back to the global (ea-Player.cpp:1551-1558). Now
     difficulty-dependent: AIAttackSquadState::chooseVictim
     (ea-AIStates.cpp:5928-6022; the controlling player's difficulty,
     HARD for a CMD_FROM_PLAYER order, NORMAL when
     ChooseVictimAlwaysUsesNormal is set; EASY draws
     GameLogicRandomValue(0, n-1) over the live selectable members,
     NORMAL keeps the closest-on-squad filter, HARD takes the first live
     member); setTeamTargetObject, which returns at once on EASY
     (ea-Team.cpp:1503-1515); checkForSupplyCenter's gatherer count from
     the easy, normal or hard entry (ea-AIPlayer.cpp:195-215); and team
     production conditions, which use the owner's difficulty. Oracle
     tooling: mission_oracle.sh gains IRON_DUNES_MISSION_DIFFICULTY and
     a stock-build-only IRON_DUNES_CHALLENGE_GENERAL cave; its oracle
     runs since 467, and the eight challenge maps match through 3002 in
     that context. The shell
     menu's TheChallengeGenerals difficulty and the client FPS argument
     are not modelled.

459. A sleeping computer unit ignores more AI commands.
     Every aiXxx command passes aiDoCommand's
     isAllowedToRespondToAiCommands (ea-AIUpdate.cpp:2596-2629). Attack
     object (plain, shot-limited and forced, checked before the jet's
     intercept), aiExit/aiExitFrom, aiRappelInto and
     aiGuardTunnelNetwork refused only the dead and now use the full
     gate. Enter, follow path (and waypoint forms), idle, get healed,
     get repaired, hack and resume construction already had it. Not
     ported: the module-specific pre-gate work of the jet, Chinook and
     dozer aiDoCommand overrides (jet getProducerLocation, the Chinook
     airfield reset, dozer ACTIVELY_CONSTRUCTING) for the newly gated
     orders, which `refuses_command` does for hunt, guard and position
     attack. This completes the audit left open in note 454.

460. A path cost out of cell infos leaves its lists.
     `Pathfinder::checkPathCost` (AIPathfind.cpp 8596-8600) returns
     `cellCount` when `allocateInfo` fails with the pool nearly empty,
     without `cleanOpenAndClosedLists()`. The next search starts fresh
     lists and the orphaned cells keep their infos, so a later
     `releaseInfo` refuses them (cells still flagged open or closed).
     The port cleaned the lists there, freed those infos and so ran the
     pool dry later than retail; crafted sw16craft b7-deathvalley-air-4v4
     diverged at 19856 over four goal-cell infos of a GLA Terrorist.
     `check_path_cost` now returns without cleaning. Test:
     `pathfind::search::tests::a_path_cost_out_of_cell_infos_leaves_its_
     lists`. `patch_path`'s own case (a candidate goal whose `allocateInfo`
     fails, where `patchPath` returns NULL with the start cell left on
     the open list) was fixed afterwards in c2db6d53 and follows retail.
     The hierarchical search's
     allocate-failure cleanups have no counterpart in the source
     (7560-7662), which ignores the result.

461. A sphere sliced just past its edge touches a box.
     `z_collideTest_Sphere_Nonsphere` takes the slice of a sphere at a
     box's bottom (case 2a) or top (2b) with radius `sqrtf(r^2 - d^2)`.
     When `az + r` rounds to the bottom, d exceeds r and the radius is
     `fsqrt` of a negative, NaN. Retail compiles
     `testRotatedPointsAgainstRect`'s `ptx_new <= major` and
     `pty_new <= minor` as `fcomp; fnstsw; test ah,0x41; je skip`
     (0x51a52f, 0x51a548): an unordered compare sets C0 and C3, so every
     point counts as inside and the two collide, with a NaN location.
     Case 2a's `az < b_bot` (`test ah,0x1; je`) and case 2b's
     `az - r <= b_top` (`test ah,0x41; je`) pass an unordered compare
     too; the function's other compares fail on one, as Rust's do. The
     port names the two patterns `x87_lt_or_unordered` and
     `x87_le_or_unordered`. Sinking debris 6531 in crafted
     s7-tournamenta-2v2 (z 7.1249995, radius 1) missed box 14 (bottom
     8.125) at 22298, so its physics did not wake at 22299 and the
     sleepy update order differed. Test: `collide::tests::a_sphere_
     sliced_past_its_edge_touches_a_box_as_retail_compares_nan`.

462. A launch offset goes to world space on the x87.
     `Weapon::calcProjectileLaunchPosition` ends in
     `Thing::convertBonePosToWorldPos` (0x55cdc0), whose inlined
     `Matrix3D::mul` keeps each product and sum in a 24-bit x87 register
     with the extended exponent; only the `FSTP` to a `Real` rounds onto
     the `f32` denormal grid. The port multiplied in `f32`, so a ground
     launcher whose Z row has drifted into denormals rounded those
     products early. Crafted13 s8-twilightflame-4v4: Humvee 6648's
     missile 56111 at 59940 took 800022F8 in [2][0] where retail has
     800022F9 (59941 now matches; all of crafted13 matches). The port
     now uses `Matrix3D::multiply_retail_x87` there, as it already did
     for a container's fire points and a turret bone. Test:
     `weapon::normalize_tests::a_launch_offset_through_a_denormal_tilt_
     rounds_at_the_store`. The other callers of the same function's
     `worldTransform->mul` branch (`Thing.cpp:341`) now use it too,
     after checking each retail call site:
     `Object::getSingleLogicalBonePosition` for parking-place runway and
     helipad bones (parking_place.rs), the spawn points of
     `SpawnPointProductionExitUpdate.cpp:163` (spawn.rs) and the
     Chinook's combat-drop rope ends, `ChinookAIUpdate.cpp:523`
     (ai/combat_drop.rs). They differ from `f32` only for an object with
     a denormal tilt. Checks: crafted13 8 of 8 match; crafted5
     g6-airforce-6ffa, g2-usa-air-3v3 and crafted c4-airforce-v-nuke
     match, with 104, 145 and 17 parking-bone conversions. None of the
     three issues a Chinook combat drop and no replay with one was
     found, so the combat-drop site is covered only by unit tests
     (combat_drop_airfield.rs, combat_drop_player_target.rs) and the
     product itself by art.rs's `multiply_retail_x87` tests.

463. A turret rider turns about the last draw module's pivot.
     `Object::getSingleLogicalBonePositionOnTurret` (`Object.cpp:6033`)
     takes the turret position from
     `Drawable::getProjectileLaunchOffset` with no launch transform.
     Every `W3DModelDraw::getProjectileLaunchOffset` then returns false
     (`W3DModelDraw.cpp:3253-3399`), so the drawable asks every draw
     module, and each one with a best state zeroes `turretRotPos` and
     sets it from its own state's turret angle bone plus the attach-bone
     offset. The last module's answer stands; the fire-point bone itself
     is still the first module's that has it
     (`Drawable::getPristineBonePositions`). ShockWave's Emperor
     (`Tank_ChinaTankEmperor`) has a second module,
     `ModuleTag_ArtArmor01`, whose NONE state names no turret bone, so
     its `PassengersInTurret` gattling rider turns about the model's
     origin. The port used the turret bone of the module holding the
     fire point, (-5.85, 0, 8.31), so once the turret turned the rider
     sat about 0.2 off. Checks: sw18craft c4-destruction-quit-3v3 16202
     now matches (c1-c3 and c5-c8 match); sw15craft
     a4-irondragon-4v4-long still matches. Test:
     `overlord_turret_riders::a_last_draw_module_without_a_turret_bone_turns_riders_about_the_origin`.
464. Power plant rods set the drawable's upgrade conditions.
     `PowerPlantUpdate::extendRods` sets `POWER_PLANT_UPGRADING`,
     `update` swaps it for `POWER_PLANT_UPGRADED`, and retracting clears
     both (`PowerPlantUpdate.cpp:80-120`). The port did not keep these
     drawable flags. An upgraded Emperor's `ModuleTag_ArtArmor01`
     therefore fell back to its NONE state, which names no turret bone,
     and turned its riders about the origin; retail's
     `POWER_PLANT_UPGRADED` state uses NVEArmor with `Turret =
     TURRET01`, so the rider turns about that bone. The port now sets
     and clears both flags in `module_conditions` from
     `extend_power_plant_rods` and `update_power_plant` (already saved
     in snapshots). Checked against retail with the transform logger: y1
     frames 23453-23456 (object 669060, gattling rider of the upgraded
     Emperor 641583) match the TURRET01 pivot bit for bit; c4 frames
     16200-16203 (object 74003, rider of the non-upgraded Emperor 34028)
     match the origin pivot. sw13craft y1-flame-4v4 23454 -> match (all
     30000 frames); sw18craft c4-destruction-quit-3v3 16202 -> match
     (all 31013 frames). Test:
     `overlord_turret_riders::an_upgraded_last_draw_module_turns_riders_about_its_own_turret_bone`.
465. The map's scorch objects join the one deduplicated mark list.
     Retail adds a mark for each map object with a scorchType, using its
     objectRadius and type (`W3DTerrainVisual::load`, EA
     `W3DTerrainVisual.cpp:691`); the community build adds them as
     static scorches, which are never evicted. The port follows EA:
     `art::map_scorches` reads the marks, `place_map_objects` hands them
     to the client with the road points, and the effects lay them before
     any scorch the game makes. They go into the one deduplicated list,
     where the oldest can be evicted, rather than into the oracle's
     separate static list. With fewer than 500 marks the drawing is the
     same. Test:
     `a_scorch_object_lays_its_radius_and_type_and_others_none`.

466. Scorch marks draw into the community build's larger buffers.
     EA's `updateScorches` fills a buffer of MAX_SCORCH_VERTEX 8194
     vertices; the community `W3DScorch` (the build the screenshot
     oracle runs) raises it to 32768 vertices and MAX_SCORCH_INDEX to
     65535. Its `writeScorchToBuffer` skips a mark with no vertices and
     stops at the first mark that does not fit whole. At s2 frame 15000
     the 317 marks need 14906 vertices, so the port with EA's cap
     dropped the oldest 193 while `addScorch` still kept them; EA 1.04
     stops drawing a long battle's older marks the same way. The port
     follows the community build (`decals.rs`: the caps and the
     whole-mark fit), like the clamped scorch shade already noted. This
     is client-only: no logic state changes. Blend, texture, UVs, shade
     and geometry were already the same. s2 salvage-vs-special 15000
     scores 0.947 -> 0.952. Test: `three_hundred_marks_all_draw`.
467. A supply center's recount wants the AI's own difficulty's gatherers.
     `queueSupplyTruck` recounts a full center through the same
     `AIPlayer::checkForSupplyCenter` as a new building does
     (`ea-AIPlayer.cpp:195-215, 307`), which reads the AI's
     `m_difficulty`. The port's recount called a second copy that always
     took `ResourceGatherersNormal`, so an easy GLA AI (ZH AIData 2, 4
     and 6) wanted 5 trucks after its first recount instead of 3 and
     queued another worker. MD_CHI02 at easy: GLA Top Left queued at
     2690 and its worker 1117 left the Command Center at 2870, where
     retail made none (2871 -> 3002). A hard AI wanted too few the same
     way. The copy is gone. Test: `ai_supply_recount.rs`
     `recount_wants_the_easy_count_of_an_easy_ai`. The oracle's
     General's Challenge start now runs: `ChallengeLoadScreen::init`
     opened the mission's Bink movie and crashed a `-headless` run before
     frame 1, so `mkmission.py` sends it down its no-video-buffer path
     (`LoadScreen.cpp:956-967`); the movie, portraits and taunt it skips
     are client-only (the taunt picks with CRT `rand()`).
468. A rejoining player loads the survivor's snapshot. Retail has no
     mid-game rejoin: it drops a player whose process died. The port's
     rejoin (Enhanced profile, `CAP_REJOIN`) used to re-simulate every
     frame from 0 from the survivor's command log while every other
     player waited, and that took longer the longer the game ran. Rejoin
     protocol version 2 (`crates/net/src/rejoin.rs`) sends a snapshot
     instead:
     - The survivor that answers the request captures its logic at the
       frozen rejoin frame with the save code (the SAV1/SAV2 xfer that
       `replay --save-at` and `--resume-from` use). It offers the
       snapshot with its length, FNV-1a hash and logic CRC, then sends it
       in 64 KiB chunks on the rejoin TCP connection.
     - The survivor never blocks on the transfer. It queues a few chunks
       ahead of the socket and tops the queue up on each poll, so its
       game loop keeps servicing lockstep and the disconnect screen.
       TCP's window is the flow control and its retransmission the loss
       recovery.
     - The rejoiner checks the length and hash, loads the snapshot, and
       compares its logic CRC with the survivor's before it plays on.
     - The CRCs the dead process had in flight are sent with the
       survivor's values, which a game in sync shares, at the execution
       frames the survivor lists.
     - If a check fails, the rejoiner starts the game again and
       re-simulates from the log, as version 1 did.
     - If the survivor drops mid-transfer (the connection breaks, or no
       byte comes for 20 s), the rejoiner asks the next human.
     - A request of another protocol version gets `Deny(Version)`, written
       in that version's header.
     Lockstep, the command stream and the rejoin point are unchanged; only
     how the rejoiner reaches that frame's state is new. The others now
     wait for the relaunch, the capture (11-15 ms), the transfer and the
     load (20-30 ms each, 4.6-6.9 MB). In the soak, with its 3 s relaunch,
     the longest stall fell:
     - from 8.9 s to 3.0 s for 4 peers at frame 18000;
     - from 46 s (or a watchdog hang) to 2.8 s for ShockWave on the bad
       link;
     - from 27 s to 3.1 s for 8 peers at frame 20000.
     The link simulator impairs only the UDP game traffic, so the soak's
     lossy and VPN rows test the lockstep around the transfer, not the
     transfer itself. Unit tests cover a 24 MB stream to a slow reader
     with no poll blocking, a survivor that drops or stalls
     mid-transfer, broken chunk streams, and the CRC check with its
     fallback. Opt-in test `lan_rejoin` covers the snapshot, replay and
     fallback paths with the real logic.
     See also notes 476, 482 and 483 (rejoin hold, agreed point, compression)
     and note 488 (the choice between snapshot and log).

469. Infantry are lit by the time of day's infantry scale.
     RTS3DScene::updateFixedLightEnvironments lights KINDOF_INFANTRY
     objects with the global lights, each light's diffuse multiplied by
     InfantryLight<Morning..Night>Scale for the map's time of day and
     capped at 1 (Cap_Absolute_To). The global ambient is 0, as
     setTimeOfDay sets it, and the tint is added after the cap. The
     fallback scale is 1.5. The script override
     (SET_INFANTRY_LIGHTING_OVERRIDE) is not ported. Infantry no longer
     draw too dark at night and on snow (k6 0.919 -> 0.928).
470. Weather draws snow and rain in the client.
     The settings come from Weather.ini, then only the Weather blocks of
     the map's map.ini (INI_LOAD_CREATE_OVERRIDES). The flakes follow
     W3DSnowManager::render's grid, ceiling, wrap and sine sway
     (crates/viewer/src/snow.rs); their point-sprite size is
     SnowPointSize times viewport height over distance, clamped to the
     minimum and maximum, with the alpha shader, white. Departures: the
     starting-heights table uses the MSVC rand() from seed 1, drawn for
     the base settings and then the map's, because retail's position in
     the shared rand() sequence is not reproducible; the clock runs at
     33 ms per logic frame instead of WW3D frame time; the flakes are
     camera-facing squares sorted with the translucent particles, where
     retail draws point sprites after doParticles; SHOW_WEATHER (script
     toggle) is not ported. Client only.
471. Shell window transitions follow retail's integer arithmetic.
     WindowTransitions WINFADE (2), WINSCALEUP (3), MAINMENUSCALEUP (4),
     MAINMENUMEDIUMSCALEUP (10) and MAINMENUSMALLSCALEDOWN (11) are
     ported (fade alpha 25*ds; scale-up from the centre with inc =
     size/6; the grow-marker move and grow), with the main-menu hover
     emblems, the campaign click's
     setGroup/remove/winHide/reverse/setGroup order and
     MainMenuDefaultMenuLogoFade after a doPop back to the main menu.
     Departure (a model, not observable): retail's winHide from a
     transition stays on the window; the port re-applies hides every
     frame from the handler, so the lasting styles keep the latest
     stamped hide per window, including direct hide_window calls, and
     reset_windows (MainMenuInit) drops them back to the script's
     hiding. populateMapListbox puts the name of a multi-column list in
     the last column (column 0 is the star).
472. Skirmish.ini stores the skirmish setup beside Options.ini.
     SkirmishPreferences is read when the menu opens (play's non-flag
     path only) and written by Back and Start: UserName, Color,
     PlayerTemplate, Map, StartingCash, SuperweaponRestrict, SlotList
     and FPS, keeping other keys. Departure: Map is written as the
     port's MapCache path rather than retail's absolute lower-case path;
     both read back case-insensitively as a path the cache has. Tests
     never touch the file.
473. Options combo, score screen and load screens follow retail.
     The options detail combo has EA 1.04's four entries (High, Medium,
     Low, Custom); the community-built screenshot oracle's fifth entry,
     Very High with a scroll bar, is not followed. The GameLOD presets
     and advanced options apply and persist to Options.ini as
     OptionsMenu::saveOptions writes them, but the renderer does not yet
     change its draw detail with them, and Custom falls back to the High
     preset for anything not set. The score screen's parent is W3DNoDraw
     and its push buttons use entries 0, 6 and 5; the ScoreScreenShow
     transition group (TEXTONFRAME, SCORESCALEUP, COUNTUP) is not
     ported, so the columns appear settled at once. Load screens follow
     GameLogic::getLoadScreen: skirmish and LAN get
     MultiPlayerLoadScreen, shell replays get ShellGameLoadScreen (title
     and legal text for 3 s on the first load). Departures: no load
     progress is reported, so the bars stay at 0; a random side shows
     the observer, where retail has it resolved before the screen; the
     map preview fills the window instead of keeping the map's aspect.
474. The harness camera stands MaxCameraHeight above the pivot.
     Harness only. `watch3d --retail-view --at X,Y,Z` models the
     screenshot oracle, a GeneralsGameCode build, in which
     getCameraOffsetZ is m_pos.z + MaxCameraHeight and setZoomToDefault
     zooms to getMaxZoom: the eye stands MaxCameraHeight above the
     logged pivot. Retail 1.04 keeps its pivot at the start's ground
     level, at most 120, with the eye at the highest nearby terrain
     sample plus MaxCameraHeight above zero. The two differ only on
     starts above 120 (ShockWave's Urban maps, 156.25): wy3 0.278 ->
     0.953 and wb4 0.260 -> 0.904. Without Z the 1.04 camera is kept. No
     game camera changes.
475. The bare program plays; crashes leave a report.
     Port-only client behaviour. Run with no arguments, the program
     starts the game (it used to print its usage; --help and --version
     still work). Install discovery checks Steam, then the Windows
     registry, then the retail EA Games folders, and on Linux the
     drive_c Program Files folders of WINEPREFIX, ~/.wine and Lutris
     prefixes, and with none found the window lists the places it
     looked. A stock install whose INI CRC checkpoints are not 1.04's
     gets a warning; the check is skipped with a mod. A panic hook
     writes <config dir>/crashes/crash-<secs>-<pid>.txt with the
     version, platform, command line, IRON_DUNES_* settings, location,
     message and backtrace. None of this touches the simulation.
     docs/TESTING.md is the tester checklist.

476. A survivor holds a rejoin until it is stuck on the dead process.
     The survivor that serves a rejoin forgets what the dead process
     sent for its next frame and later, and the new process supplies
     those frames. When that survivor routes the dead process's
     commands, it may be stuck on another player while it already holds,
     and has relayed to the others, the dead process's counts for those
     frames. The others then run them with the dead process's commands
     while the server and the rejoiner run the new process's. That is a
     desync, or a stall that never ends, and on a loaded machine or
     lossy link it is common. The survivor now holds the request
     (`Network::rejoin_pending`) until it holds no count of the dead
     slot for its next frame: usually at once, at most 3 s in the
     harness. It refuses the request after 45 s; the rejoiner waits 60
     s. The snapshot and replay paths both start from that point.
     - A rejoined process sends nothing for frames before its rejoin
       point when a player behind asks (`FrameResendRequest`, or the
       disconnect screen's frame exchange). Before, it sent empty frame
       data the asker would run.
     - The rejoiner gives up a snapshot transfer for the log when the
       measured rate says re-simulating at 500 frames/s would be sooner.
     - After a stalled transfer, the rejoiner goes round the survivors a
       second time.
     Port-only behaviour (retail has no rejoin).
477. Harness: the screenshot comparison renders one frame early.
     Harness only. tools/compare_retail.sh renders the port at the
     retail shot's frame minus SHOT_LAG (default 1), because the
     screenshot oracle copies its back buffer when it logs the frame's
     CRC, before that frame's update runs. The output keeps the name
     port-FRAME.png. The --play path is unchanged. Mean score gain over
     the 32 scenes: +0.004.
478. Load screen progress is reported by stage; it waits for the game.
     GameLogic::startNewGame reports LOAD_PROGRESS stages through
     iron_dunes_tools::load_progress, a thread-local listener only the
     client sets. START..PATHFINDER (0-21), the network-buildings loop
     (81..90) and the client's PRELOAD/CAMERA/CAMERA2/END (91-93, 100)
     are covered. Retail also adds 1 to the object loop for every 500 ms
     of wall time, up to 80; the port does not, so the bar jumps from 21
     to 81. A campaign's SinglePlayerLoadScreen gets no progress, and
     LAN peers' progress is not sent, so their bars stay at 0. Retail
     builds the MultiPlayerLoadScreen after populateRandomSideAndColor
     and populateRandomStartPosition; the port's logic runs on its own
     thread, so the shell stays drawn until the thread reports the
     resolved GameInfo, then builds the screen with the apparent sides
     and colours. Under retail's observer apparent-colour quirk, the
     port shows no colour.
479. The map list: user maps, and preview icons per window.
     The list dedupes on (player count, display name) and the last file
     key wins. User maps are scanned from the .map files; the user
     data's MapCache.ini is not read. KINDOF_TECH_BUILDING and
     KINDOF_SUPPLY_SOURCE_ON_PREVIEW objects come from the loaded
     ThingFactory, as MapFileHandling's getThingTemplate does.
     TheSupplyAndTechImageLocations is one global in retail, filled by
     whichever positionStartSpots ran last; the port gives each preview
     window its own map's positions.
480. Load, score and transition screens in the shell.
     Load screen: retail runs LoadScreen::init, then
     LOAD_PROGRESS_START, then the loads. The port's headless start
     reports PARTICLE and LOAD_MAP before Resolved, so the viewer's
     LoadQueue keeps those events and replays them after Resolved and
     START. In a shell script each pass draws one load update; after a
     click at P the shell shows through P+6, P+7 is black, and the start
     is held until the queue drains. Outside scripts every queued update
     applies on each draw. The port reports fewer updates than retail's
     20.
     Score screen: ScoreScreenShow (WindowTransitions.ini: TEXTONFRAME
     headers, SCORESCALEUP cameos, COUNTUP values) steps once per draw
     in a script and 30 a second otherwise. It also runs on challenge
     and campaign screens; retail's use there is unchecked.
     Transitions: TYPETEXT, SCREENFADE and FULLFADE follow
     GameWindowTransitionsStyles.cpp. drawTypeText is approximated: the
     partial text sits where the whole label would, with no word wrap.
     The first main menu fades in from black; MainMenuFade and
     CONTROLBARARROW are not ported. Difficulty typing runs about 7
     frames ahead of retail.
481. SkirmishStats.ini is written at the options screen.
     SkirmishStats.ini sits beside Options.ini in UserPreferences format
     with SkirmishBattleHonors' keys (Wins, Losses, WinStreak,
     BestWinStreak, Honors bits, `<map>_<2|3|4>` endurance, LastHouse,
     LoyalGames; campaign and challenge keys are read only). Retail
     records in the score screen's populatePlayerInfo; the port records
     when an options-screen skirmish first shows an outcome. Not set:
     the SCUD/PPC/Nuke, Apocalypse, BattleTank and AirWing honors (the
     client has no ScoreKeeper per-template or per-kind counts) and the
     sandbox and still-active-player skip. The map list's endurance
     stars are not drawn: a text list box has no image cells.
482. The survivors agree the rejoin point.
     A dead packet router (or, in the mesh, any dead peer) sent its own
     commands to each survivor directly, so the survivors hold different
     amounts of them, and one may already have run a frame past the
     serving survivor's next frame with them. The point was the server's
     next frame, so the rejoiner ran its own commands for frames the
     others ran with the dead process's: a desync, in 9 of 60 router-
     death rejoins in the fake-clock harness without load and 34 of 60
     with it. The server now agrees the point first (`rejoin_cut`). It
     holds its game at its next frame and probes each other survivor;
     each holds at its own next frame and answers with it. The point is
     the latest frame answered. Some survivor has run every frame before
     it, so the disconnect screen's frame exchange brings those frames
     to the rest, and nobody has run the point itself. The server sends
     the point; each survivor forgets what the dead process sent for it
     and later, plays on, and acks. The server serves the rejoin once it
     reaches the point. The packets are unacknowledged datagrams on the
     game socket, outside retail's command stream (0xFF 'I' 'D' 'C',
     version 1), resent every 200 ms until answered. A request the
     server gives up releases the others; a hold whose point never comes
     lifts after 60 s. Harness: 0 of 60 in every sweep. Port-only
     behaviour.
483. Rejoin snapshots go compressed (protocol v3).
     A 3.5-7 MB snapshot took 30-55 s at 1 Mbit/s and 110-190 s at 256
     kbit/s, with every survivor waiting. The survivor now sends it as a
     zlib stream from the port's own DEFLATE encoder
     (`formats::deflate`; the existing decoder reads it): LZ77 over a 32
     KiB window, dynamic Huffman blocks. A 3.6 MB state sends as 0.17
     MB, about 20 times smaller, packed in under 30 ms. The offer names
     the encoding and the state's length; the hash and the logic CRC are
     checked on the decoded state, so the fallback to re-simulating is
     unchanged. The rejoin protocol is version 3; another version is
     refused as before. Port-only behaviour.

484. Truck powerslide sound is client-side only.
     W3DTruckDraw adds TruckPowerslideSound as m_isPowersliding turns on
     (motive, not above terrain, PowerslideSpray made, turning) and
     removes it as it turns off; a hidden drawable keeps its state. It
     runs in the viewer and `watch3d`, from the drawn state, so
     `audio-render`, which runs no effects or view, never asks for it
     (RocketBuggyPowerslide 28 vs 0 in a windowed ShockWave c6 run). No
     game state is touched.
485. Turret continuous-fire frame is a saved field.
     TurretAI's m_continuousFireExpirationFrame starts at -1, becomes
     now + 3 with each shot, and holds the turning sound. The port read
     m_enableSweepUntil for the hold and wrote a constant 0 in
     TurretAI::xfer. It is now a real field
     (`Turret::continuous_fire_expiration`), written in retail's slot,
     and the port extras carry it. Saves change; CRCs and replay results
     do not. An earlier save of this build no longer loads, as with any
     layout change.
486. Truck landing counts airborne draws only.
     calcPhysicsXformWheels and calcPhysicsXformMotorcycle keep
     m_framesAirborne per drawable. The port keeps only that counter and
     m_framesAirborneCounter, once per draw of a drawable in the view
     and not hidden, for a FOUR_WHEELS or MOTORCYCLE locomotor with a
     suspension; suspension, pitch and roll are not modelled. As
     W3DTruckDraw::doDrawModule does, a landing after more than 3 draws
     triggers the dirt dust (size min(1 + framesAirborne/16, 2) times
     SIZE_CAP) and plays TruckLandingSound once. Draws per logic frame
     follow the port's effects update, so the count may differ from
     retail's. Unchecked against the oracle (`audio-render` runs no
     effects).
487. Scripted shell clicks go down and up four passes apart.
     A `--shell-script` click goes down at its pass and up
     CLICK_UP_PASSES (4) later, as retail's screenshot script sends it,
     and a push button acts on the up. Score-screen and in-game menu
     clicks are unchanged. buttonCredits keeps the main menu up while
     its MainMenuDefaultMenu reverse runs and starts CreditsMenuInit
     when the transitions finish, taking no clicks meanwhile. Retail's
     credits text still runs 4 passes behind, probably from its pass
     counter advancing during the loads; this affects only the shot
     harness. Client only.

488. A rejoiner picks snapshot or log by measured times.
     Port-only (rejoin is not in retail). Rejoin protocol 4: the accept
     carries the survivor's logic time for the frames before the rejoin
     point (`RejoinAccept::logic_ms`, summed around each
     `update_network_frame`; a rejoiner that loads a snapshot takes the
     survivor's value over). The snapshot arrives on a thread while the
     rejoiner loads its map, its progress counted in bytes. Once the map
     is loaded, `choose_rejoin_path` decides every 20 ms: load a snapshot
     that is in; re-simulate from the log when that (the survivor's time
     x 1.25) is under 0.25 s, or sooner than the rest of the transfer at
     its rate since it began, or after 3 s with nothing received;
     otherwise wait. Nothing is re-simulated before the choice. This
     replaces LAN4's single judgment 2 s into the transfer against a fixed
     500 frames/s, which kept early-game rejoins on slow links waiting on
     a snapshot. A survivor that stops sending is still given up for the
     next one. See also note 468.
489. Unbuildable build buttons are hidden by the viewer.
     Retail's getCommandAvailability returns COMMAND_HIDDEN for
     UNIT_BUILD and DOZER_CONSTRUCT when getBuildable is No, or
     Only_By_AI for a non-computer player (ControlBarCommand.cpp:1144,
     1200), so the USA barracks does not show AmericaInfantryBiohazardTech.
     The logic's client_action::command_availability makes this test
     (the template with its script buildable override), so the viewer
     hides the button exactly as retail does. Retail tests it inside its
     switch, after the gates that restrict an object that is disabled,
     moving with MUST_BE_STOPPED, NEED_UPGRADE, NOT_QUEUEABLE or
     single-use; the port tests it first, so the button is hidden in
     those cases too.
490. A command button without a ButtonImage draws only its border.
     Retail keeps the previous enabled image there, which may be a stale
     image from the last context. The port shows no image. Client only.
491. A port host takes a retail joiner.
     A join request without a capability block is a retail peer's: it
     skips the build/content checksum deny (`check_crcs`, which retail
     1.04 ships commented out) and counts as matched for the start
     check, so a port host no longer refuses retail players with
     RET_CRC_MISMATCH. Port joiners are still checked. Verified headless
     against the retail oracle both ways (about 3,100 frames, 31/31 CRC
     frames agreeing on both sides, no desync in retail's recording).

492. A replay push-button tooltip follows a stand-in for markUIDirty.
     Retail's commandButtonTooltip returns early for a push button in a
     replay (isInReplayGame), but ControlBar::update runs
     repopulateBuildTooltipLayout when the UI is dirty, and that ends in
     hide(FALSE) without a replay test, so the popup can still appear.
     The port has no markUIDirty; it repopulates when the selection, the
     rank or purchase points, or the selected bar's buttons, group or
     upgrade cameos change. Retail's other triggers (destroying a local
     special-power object, a beacon, a selected object's rally point or
     promotion, ShowControlBar) are not tracked. Client only.
493. The replay diplomacy shot lacks the Communicator tooltip.
     Retail shows it there, from the repopulate path of note 492; the
     port marks nothing dirty in that window, so it shows no popup. The
     retail trigger is unidentified. Client only.

494. An open list joined to a stale search is walked, not indexed.
     The port places cells on the open list from an index of cost runs,
     not by the retail walk of putOnSortedOpenList
     (AIPathfind.cpp:1511-1559). A search that runs out of cell infos
     leaves its cells linked (note 460), and a later search can remove
     such a cell from the open list, joining its list to the old chain.
     The index then described only the new search's cells, so cells were
     placed where the retail walk never reaches. The port now marks the
     runs stale when a cell leaves the list without having been put on
     it since the last clear, and uses the original walk until the next
     clear. The oracle is the community build. sw16craft b7: first
     mismatch moves from frame 21525 to 21541.

495. Cell infos are a pool; the open list walk is the community build's.
     Retail draws PathfindCellInfos from a fixed pool (s_infoArray,
     s_firstFree; AIPathfind.cpp:1105-1197) and its lists hold pointers
     to infos. The port linked cells by map index, so a stale link to a
     cell whose info had gone panicked in unlink; sw16craft b7 ended
     after frame 23069. The port now models the pool, LIFO free list and
     slot reuse, saved with the snapshot. The oracle is the community
     build, whose forwardInsertionSortRetailCompatible stops after 5000
     cells, clears m_nextOpen when the next info's cell has no info, and
     ends on a null m_cell. Its putOnClosedList skips a closed head with
     no info. The port does all of these. The community crash-fixed
     pathfinder fallback (forceCleanCells, s_useFixedPathfinding) is
     note 496's. The b7 first mismatch stays at frame 21541, but the
     port no longer panics at 23069.

496. The pathfinder takes the community's crash-fixed pathfinding.
     The oracle (the GeneralsGameCode vc6 rng build) is built with
     `RETAIL_COMPATIBLE_PATHFINDING` and `RETAIL_COMPATIBLE_PATHFINDING_ALLOCATION`
     (community `GameDefines.h:138-143`). It runs retail's pathfinding until a
     search reaches a state where retail would dereference a cell without a
     `PathfindCellInfo`. Then it sets `s_useFixedPathfinding` for the rest of the
     map, runs `Pathfinder::forceCleanCells` (community `AIPathfind.cpp:116-145`),
     prints "A pathfinding crash was prevented at frame N, now switching to the
     crash fixed pathfinding.", shows it in game and plays `AllCheerSound`.
     `Pathfinder::reset` clears the flags. Neither flag is saved or CRC'd.

     The detection points:
     - `releaseOpenList`/`releaseClosedList` reach a listed cell without an info.
       They set `s_forceCleanCells` and return, and `cleanOpenAndClosedLists`
       cleans once the list is let go (community `PathfindCell.cpp:686-740`,
       `AIPathfind.cpp:1105-1135`).
     - `checkPathCost` finds an open-list head without an info before an
       insertion (`AIPathfind.cpp:4808-4818`).
     - `prependCells` reaches a start without an info through a dangling parent.
       It ends the path at the cell before (`AIPathfind.cpp:5311-5339`).
     - The hierarchical search runs out of infos for a bridge's end cells
       (`AIPathfind.cpp:3860-4024`).

     The cleanup takes every info but the pool's last off its lists
     (`forceCleanPathFindCellInfos` stops at `CELL_INFOS_TO_ALLOCATE - 1`) and
     empties both lists. Then each ground cell, row by row (y outer), clears an
     obstacle that got no info (`isObstructionInvalid`) and gives back its info
     if it can. The release order sets the free list's order.

     In fixed mode:
     - `startPathfind` leaves the start off the open list, and the search puts
       it there with `putOnSortedOpenList`.
     - The insertion sorts have no 5000-cell cap and cut no links.
       `forwardInsertionSort` and `reverseInsertionSort` place a cell after the
       last that costs no more. The port keeps its cost runs and does not keep
       `m_tail`.
     - `releaseInfo` clears `m_pathParent` first.
     - Every search cleans its lists before giving back the start's and the
       goal's infos.
     - Obstacles and `m_blockedByAlly` are read from the cell itself (community
       `PathfindCell.cpp:100-480, 800-860`), and `setTypeAsObstacle` takes no
       info.

     The cell always keeps its own obstacle, even with the retail pathfinding.
     The port keeps that copy in `PathfindCell::own`, as bytes so the cell stays
     64 bytes (`Movement::ally_fixed_count` is 16 bits for room). Two retail-mode
     details of the community build are also ported:
     - `releaseOpenList` clears only `m_open` and `releaseClosedList` only
       `m_closed`. The port cleared both, so a cell on both lists gave back its
       info early.
     - `costSoFar` counts no turn when the parent's parent has no info
       (`PathfindCell.cpp:913-920`).

     Port-only behaviour. Where both builds would crash, the port does not panic:
     - A search's open-list head without an info switches (or, already switched,
       drops the list) and ends the search.
     - An insertion into a list whose head has no info takes the list as empty.
     - A release walk that is already switched stops at a cell without an info.

     The world chunk is version 3. It adds the two flags and each cell's own
     obstacle and blocked bit, ground cells first, then the layers'. A version 2
     save takes its cells' obstacles from their infos, so an obstacle that got no
     info is lost.

     sw16craft b7-deathvalley-air-4v4 used to diverge at frame 21541. The
     release-flag fix accounts for that; restoring the old clear-both makes
     21541 return. Its next stop was a panic in `put_on_closed_list` at 29974.
     Now b7 switches at frame 29129, the oracle's frame, and matches every frame
     to the end (35000/35000). The game window does not show the message yet:
     the frame's end prints it to stderr and raises the cheer sound
     (`FxEvent::MiscSoundAt`). Note 498 now shows it in game.

497. A stealth detector searches the partition's cells.
     `StealthDetectorUpdate::update` finds stealthed candidates with
     `iterateObjectsInRange(self, range, FROM_CENTER_2D)`
     (`reference/community-StealthDetectorUpdate.cpp:184-206`), which walks the
     partition cells. `PartitionManager::registerObject` only attaches the data and
     marks it dirty (`reference/ea-PartitionManager.cpp:2838-2865, 2236-2269`). The
     object's cells are found in `PartitionManager::update`, which runs after the
     objects update. So an object registered during a frame is invisible to a
     detector due that frame. That covers a new object, or a hijacker that
     `HijackerUpdate` puts back when its vehicle dies (`HijackerUpdate.cpp:110-111`).

     Before this fix the port swept every registered object by slot and measured the
     distance directly. In ShockWave crafted e3 (fortress avalanche, observer, 4v3),
     a GLA Stinger Soldier (a detector in ShockWave) found a `Slth_GLAInfantryHijacker`
     at 25439, in the frame its hijacked vehicle died. The reveal's
     `OrderIdleEnemiesToAttackMeUponReveal` woke the idle Stinger, and its next mood
     check drew an extra random offset (`AIUpdate.cpp:4630`) at 25441.

     Retail hooks (wakeUpAndAttemptToTarget at 0x5adba0, markAsDetected at 0x6b4e80,
     setWakeupIfInRange at 0x6b4de0) confirmed that retail neither detects nor wakes
     there. The detector now uses `partition::objects_in_range` (`Center2d`), which
     also gives retail's `ITER_FASTEST` order. Test:
     `crates/logic/tests/stealth_detector_cells.rs`.

     Effect: e3's first mismatch moved from 25442 to 34743 (of 40471). The other
     seven sw20craft replays still match to their ends.

498. Debris plays FXFinal, minefields and neutron missiles play their FX, and the
     pathfinder failover shows in game.
     Patch 21a623fb on 50bcaf99: every-frame CRCs match on crafted14 t1-t8 and
     sw19craft d1-d8. The logic changes add only FX events, which are not CRC'd.

     - `W3DDebrisDraw::doDrawModule` (EA W3DDebrisDraw.cpp:213-259), in the new
       `crates/viewer/src/debris.rs`. The states are INITIAL (ONCE), FLYING (LOOP)
       and FINAL (ONCE, or MANUAL for `STOP`). A debris moves to FINAL once it is
       not `isAboveTerrain` and `m_frames > 3`. It otherwise steps to the next
       state as `isAnimationComplete` reports: a ONCE animation on its last frame,
       or always for a render object that is not an HLod. Entering FINAL with a
       final animation plays `FXFinal` with `doFXPos` at the drawable; a missing
       final animation plays none. A newly set animation does not advance on the
       draw that sets it. Debris is drawn only in the view region, so
       `audio-render --headless` draws none (retail `-headless` draws nothing).
       Windowed, it draws the retail camera's `getAxisAlignedViewRegion` for
       `tools/retail_screenshots.sh`'s 1024x768 window with the control bar showing.
     - `GenerateMinefieldBehavior::placeMines` ends with
       `FXList::doFXObj(m_genFX, obj)` (GenerateMinefieldBehavior.cpp:455). The port
       did not play it. It is now `FxCause::MinefieldGenerated`.
     - `NeutronMissileSlowDeathBehavior::update` plays
       `doFXPos(m_fxList, ground below missile)` at activation. It is now a logic
       `FxEvent::Fx` (`FxCause::NeutronMissileActivation`), so the audio engine
       hears it. The client's state-driven copy is removed and the scorch stays.
     - Community `Pathfinder::forceCleanCells` shows its `TheInGameUI->message`. A
       new `FxEvent::PathfindingFailover { frame }` becomes a `UiNote` shown with
       `GUI:PathfindingCrashPrevented`; without that label it uses the community
       substitute text, with `%u` set to the frame. This replaces note 496's
       stderr-only print.
     - `Player::onStructureConstructionComplete` marks the control bar dirty for any
       player's structure. The port's tooltip-repopulate stand-in counts those
       completions.

     Audio against the retail AU oracle (port frame = retail + 1; totals exclude
     the Amb_*/MigAmbientLoop listener artifacts): ShockWave c6 12000-14000,
     windowed, TechnicalBodyfall 11/0 to 11/11, all on retail's frame; stock t7
     20000-22000 ExplosionClusterMine 1/0 to 1/1; 1.04 c0031 20000-22000,
     headless, ExplosionNeutron 1/0 to 1/1.

499. Shell text draws bold fonts in the bold face and centres a static text's block.
     - A font with `BOLD: 1` (a WND `FONT` or its header template's `Bold`) is
       drawn in the system's bold Arial face (fontconfig's `Arial:bold`, which is
       Liberation Sans Bold on Linux; `arialbd.ttf` on Windows), as
       `FontCharsClass::Create_GDI_Font` asks GDI for `FW_BOLD`. This applies to WND
       text and the credits. Before, WND text ignored bold and the credits struck
       the regular face twice a pixel apart. The double stroke is kept only where
       no bold face is installed. The superweapon timers still use the double
       stroke, because this lane covered the shell only.
     - `drawStaticTextText`: a centred static text centres its block by the widest
       line (`getSize`), and its lines start at the block's left. Only a window
       with `WRAP_CENTERED` (`setWordWrapCentered`) centres each line. A wrapped
       static text's lines are one font height apart (`Render2DSentence`'s
       `Cursor.Y += char_height`, GDI's `tmHeight`), and the block is centred in
       whole pixels (`size.y / 2 - textHeight / 2`). Before, the port centred
       each line and spaced the lines 10/7 of the capital height apart.
     - Harness: `tools/retail_shell_screenshots.sh` and `tools/compare_shell.sh`
       take `SKIRMISH_INI`, so both runs start from the same skirmish
       preferences. The old 0.758 load-screen score compared a different map and
       a randomly drawn general (retail's profile kept a user map from an
       earlier run, and Random is seeded from the wall clock).
     - Scores (SSIM, same preferences for both builds): skirmish load screen
       0.964 -> 0.994. Credits r120-r240 0.995/0.969/0.957/0.943/0.926/0.900 ->
       0.997/0.974/0.962/0.947/0.928/0.905. Survey A: load 0.984 -> 0.991,
       loadreplay 0.980 -> 0.984, credits 0.936 -> 0.940; the other 12 screens are
       unchanged.

500. A disguised enemy's portrait and tooltip show its disguise, and a garrison's tooltip its apparent controller.
     - `ControlBar::setPortraitByObject`: a selected object whose drawable's
       stealth look is `STEALTHLOOK_DISGUISED_ENEMY` shows its drawable's
       template's `SelectPortrait` and upgrade cameos. A disguised one
       (`isDisguised`) takes its player upgrades from the disguise's player
       (`getNthPlayer(getDisguisedPlayerIndex())`, none for an index of no
       player). A disguise whose template is `SHOW_PORTRAIT_WHEN_CONTROLLED`
       (a bomb truck as a civilian car) shows no portrait. The observer's
       portrait never swaps, because observers are allies of everyone. Before,
       the port always showed the real unit.
     - `InGameUI::createMouseoverHint`: the tooltip's player is a garrison's
       `getApparentControllingPlayer(localPlayer)`, else the controller. A
       disguised `DISGUISER` whose player is not allied with the local player's
       default team, seen by an active local player, is named as its disguise
       (`ThingTemplate:<real name>` stays the fallback label). It shows the
       disguise's player name and colour, and no tooltip when that index has no
       player. A replay's observer is never active, so it sees the truth. The
       colour is otherwise the controller's indicator colour, or a garrison's
       apparent controller's colour. Before, the port named and coloured every
       object by its real template and controller.
     - Stealth looks (`calcStealthedStatusForPlayer`, `Drawable::setStealthLook`)
       read `isDisguised` (`m_disguiseAsTemplate != NULL`), not `m_disguised`.
       These differ during the first half of each transition: the template is
       set when a disguise starts and cleared when a reveal starts, while
       `m_disguised` flips at the halfway points.
     - Not ported: `Object::m_indicatorColor` (a custom indicator colour). The
       port has no such field, so the tooltip always uses the player's colour.
     - Checks: `controlbar::disguise_tests` (enemy, ally, owner, observer),
       viewer release tests 374/374, workspace clippy, fmt, stock
       `context-test` (30 steps passed). There is no retail screenshot comparison,
       because getting a hover tooltip over a disguised truck in the oracle needs
       desktop input.

501. The radar hears each hit as attemptDamage deals it, and audio-render runs the client's draws.
     Patch: forkQB.patch (2 commits on 833db461: 9a84e832, 623269af).

     - RedGuard voice (`RedGuardVoiceBaseAttack`, stock crafted t7, 1/0 -> 1/1).
       It is China's `BaseUnderAttack` EVA line (Eva.ini SideSounds), not a unit
       voice. `Object::attemptDamage` ends with `Radar::tryUnderAttackEvent`
       (ea-Object.cpp:1870-1877). Its test is actual damage that is not
       `DAMAGE_PENALTY` or `DAMAGE_HEALING`, from a source whose player mask is
       not the object's, on the local player's object with radar data.
       `tryEvent`'s precedence-mangled distance makes the 10 s suppression
       map-wide, so the first hit of a frame decides the branch. The port's
       client found hits by diffing health between frames in object-list order.
       At t7 20646 a China dozer came before the hit victory structure, which
       retail dealt first. The logic now pushes `FxEvent::UnderAttack` (object,
       template, team, player, position) in damage order, from
       `attempt_damage_reporting`, so the undead and hive paths are covered. The
       client keeps the local-player and radar tests. FX events are not CRC'd.
       Windowed t7 20000-22000 now has `RadarNotifyStructureUnderAttack` and
       `RedGuardVoiceBaseAttack` on retail's frames (EVA speech keeps its usual
       offset). The unit-lost line moves from 20651 to 20694, against retail's
       20705; the speech length comes from the client random pick of the four
       `iredba*` files. Test:
       `jet_slow_death::damage_dealt_is_noted_for_the_radar_in_the_order_dealt`.
     - TruckLanding (harness, no play change). CL59 ported `TruckLandingSound`
       in the effects code, but `audio-render` ran no client draws, so neither it
       nor the powerslide could be checked. Windowed, `audio-render` now animates
       the drawables and runs `Effects` for the retail camera's region, with the
       local player's shroud. It starts a second before `--from`, as watch3d
       does, and plays the last draw's truck sounds before the frame's own.
       `--headless` is unchanged. ShockWave crafted c6 12000-14000 (player 2):
       `RocketBuggyLand` 4/0 -> 4/4 and `RocketBuggyPowerslide` 28/0 -> 28/28,
       with the same object ids on retail's frames + 1. No other count changed
       (16 starred rows against CL64's 18). c6 audio-render takes 16 s.
     - Starburst (m3 7900): no port bug found. The flashes are
       `FX_DamageTankStruckSmallArms`'s `TankStruckSparks` (`EXSpark02`, 3 per
       burst, a 5-frame life), from `TankDamageFX` on the small-arms hit at 7899.
       Retail's particle dump (`PARTICLES=2 PPOS=6`, target/tmp/qb/m3r/
       particles.txt) shows three sparks at colour 0.6, sizes 8.1/13.0/12.3,
       z 87.0/93.7/97.6. The port's frame (watch3d 7899 = Pos 7900) shows three
       at colour 0.6, sizes 10.3/7.5/10.5, z 86.6/91.2/86.7. Age, count, colour
       and the size and position ranges agree. Only the GameClientRandom draws
       differ: retail's two high sparks clear the turret, and the port's sit
       inside it. That is the same client-random gap CL49 parked.

     Checks: every-frame CRCs match on crafted14 t1-t8 and ShockWave sw17craft c6,
     Golden 1766. Viewer release tests 373+9, logic release tests all pass,
     workspace clippy -D warnings and fmt are clean.
     Rerun: target/tmp/qb/au.sh (audio), shot.sh (compare_retail), rep.sh
     retail runs used a reflink copy of target/zh-shots, since deleted.

502. A stunned object killed by its bounce dies upside down where it was.
     Patch: forkSW43.patch (fc134274).

     - `PhysicsBehavior::handleBounce` rights a falling object with `setAngles(yaw,
       0, roll)`. The roll is 0 when its z axis points up and PI when it does not.
       `setAngles` writes the object's own matrix at the position the object still
       has (`getPosition`), and this happens before `testStunnedUnitForDestruction`
       (`reference/ea-PhysicsUpdate.cpp:528-540`). A stunned object killed by that
       test therefore dies with the rolled matrix, and its die modules read that
       matrix. One example is a `CreateObjectDie` whose creation list uses
       `LIKE_EXISTING`, such as ShockWave's
       `OCL_InfantryEmergingFromTransportInvulnerability` on the Overlord, Technical,
       Battle Bus and Humvee. The port kept the righted matrix in a local, so the
       killed object still had last frame's tilted matrix. The update's final
       `setTransformMatrix` overwrites the matrix either way, so only the die
       modules see the difference.
     - ShockWave batch 20 e3 (fortress [gen], observer 4v3): a ShockWave Overlord
       (889232) was thrown nearly on its end and was still stunned when it hit the
       ground. Its `InfantryEmergingFromTransportInvulnerabilityObject` (913571) now
       copies retail's rolled matrix (the oracle's XF hook logs
       `3F4EFA8A 3F16A6C0 335CF645 ...`). The first mismatch at 34743 is gone: e3
       now matches the oracle to its end, so ShockWave batch 20 is 8/8.
     - Test: `a_stunned_object_killed_by_its_bounce_dies_rolled_upside_down_where_it_was`
       (crates/logic/tests/pool_physics.rs).

503. Slope-sticking objects stand on a wall they are over, and a collision asks a landed Chinook's idleness as of now.
     Patch: forkSW44.patch (2ca5357b).

     - `TerrainLogic::alignOnTerrain` (via `Thing::setPosition`/`setOrientation`
       of a `STICK_TO_TERRAIN_SLOPE` object) on `LAYER_WALL`: a point on a wall
       takes the pathfinder's wall height and keeps the ground's normal, because
       `W3DTerrainLogic::getLayerHeight` fills the normal from the height map and
       then returns `getWallHeight()` for the wall layer; the 2.5 raise for a
       non-ground layer follows. The port only looked for a bridge of that layer
       and kept the ground height. ShockWave's `BunkerBusterExplosionEffectObject`
       (`OCL_BunkerBusterExplosionEffectObject`, `LIKE_EXISTING`), made where a
       stealth jet missile burst above a GLA wall, stood at 22.5 instead of
       retail's 45.5 (wall height 43). Test
       `a_slope_sticking_object_over_a_wall_stands_on_the_wall` (minefield_placement.rs).
     - `AIUpdateInterface::processCollision`, two idle units on top of each other:
       each `isIdle()` is asked at the collision, so `ChinookAIUpdate::isIdle`
       checks its container's wanters live. The port read the idleness cached by
       the Chinook's own update (`chinook_waiting`), so a landed Little Bird whose
       missile defender boarded after the bird's update stayed on its pad; retail
       moved it from `PartitionManager::update`'s collision pass and it took off
       that frame (found with a Locomotor-ctor stack hook in the rng build:
       aiMoveToPosition(CMD_FROM_AI) from processCollision). Test
       `a_landed_chinook_nobody_still_wants_is_idle_when_a_unit_lands_on_it`
       (chinook_collision_idle.rs).

     Batch 21 (target/tmp/sw21craft, ShockWave, 8 replays), first mismatches:
     - f1, f2, f4, f5, f6, f8: match to the end (at the base; not yet rerun with
       this patch — the supervisor's sweep covers it).
     - f3-fallenempiregen-base-2v2: 10578 -> 34028 (of 60000). Random draws agree
       through 34031. The retail per-frame dump keeps only its last 64000 lines, so
       its object section is lost; a transform-logging oracle run is the next step
       (follow-up forkSW44b).
     - f7-mountainfoxgen-ffa4: 4387 -> matches to its end (55000).
     Batch 21: 7/8 (was 6/8).

     Progress-log line: ShockWave batch 21 (8 replays) has 7 matching; f3 moves from
     10578 to 34028 (slope-sticking objects over walls), f7 matches (a landed
     Chinook's idleness in collisions is asked as of now).

504. Port-only secret unit: Tectonyx (a deliberate departure with no retail counterpart).
     Patch: forkKAIJU.patch (e6dbb169).

     - What: a deliberate departure with no retail counterpart. Thirty quick left
       clicks on one spot of bare ground summon Tectonyx, an original kaiju-like
       super-unit (placeholder model: the Overlord's `NVOvrlrd` at `Scale = 2.0`).
       The rule: each click within 12 world units of the run's first and at most
       1.0 s after the previous one. Clicking an object, right-clicking,
       drag-selecting, a control-bar or radar click, or entering a mode resets
       the run (`viewer::input::SummonClicks`).
     - Message: `MSG_IRONDUNES_SUMMON_KAIJU = 1990`, carrying one location. It
       sits inside the network range, so it is transferred, recorded and culled
       from playback input like any order. Upstream uses 1900-1903 for debug
       messages (`MessageStream.h:608-615`), and nothing uses 1990. The logic
       dispatches it before the dispatcher's prologue, so it touches no
       selection group.
     - Who may send it: the client sends it only when
       `iron_dunes_tools::kaiju::kaiju_armed` allows. That is a skirmish, or a
       LAN game whose shared capabilities (the host's `MSG_GAME_START`
       announcement, ANDed with our own) include `CAP_KAIJU` (bit 5, content
       version 2). A retail peer advertises no capabilities, so its presence
       turns the summon off for the whole game. Campaigns, the General's
       Challenge and replays never offer it.
     - What the logic does: it gives each human player one unit per game. The
       unit appears at the nearest free spot (`findPositionAround` from angle 0,
       radius 200, no random draw) to the clicked point, clamped to the map like
       a beacon. It belongs to the sender's default team. The message is
       ignored for an AI, observer, dead or defeated sender, and for a repeat.
       Making the object draws from the logic random stream, as any
       `newObject` does. The arrival effect (`FX_DaisyCutterExplode`) is a
       client FX event and draws nothing.
     - Content: `crates/logic/assets/kaiju/Tectonyx.ini` holds only Object,
       Weapon, Locomotor and Armor blocks (`iron_dunes_data::load_unit_ini`,
       read as startup reads them).
       - Its own: 12000 HP, a slow locomotor (Speed 12), CrusherLevel 3, and an
         armor with these damage percentages: DEFAULT 30%, CRUSH 10%, FLAME 20%,
         RADIATION 10%.
       - Two instant weapons, with no projectile and no laser, so no model bone
         reaches the logic: Stomp (220 CRUSH in a radius of 40, range 40) and
         Breath (350 FLAME in a radius of 25, range 220).
       - Every name it uses is the game's own (FX, the model, voices, images).
         It loads cleanly in stock and in ShockWave.
     - Parity: a game without a summon is unchanged. No template is added, and
       the logic block stays at version 1 byte for byte. The content is loaded
       only when a frame's command list holds a summon, before that frame runs,
       even if the summon is then ignored. Every driver calls
       `iron_dunes_logic::kaiju::before_frame`: the replay driver and its live
       seat, the three headless loops, the skirmish and LAN `start_game`
       closures, and the LAN frame loop.
       - The stores the context borrows (things, weapons, locomotors, armors)
         are cloned with the new definitions appended after every other. The
         context then borrows the clones from that game's `KaijuCell`, which is
         made before the context.
       - The `GameData` the game started from is never changed, so nothing
         carries into the next game. This replaces the advisor's suggestion of
         dropping the context and calling `GameData::load_ini`, which would mean
         restructuring `start_game`'s closure-driven LAN driver.
       - A summon that reaches dispatch before its frame loaded the content is a
         hard error.
       - The flag records that the load was attempted. A content load that
         stops part way keeps the definitions it read, and the summon is then a
         no-op on every peer alike.
     - Snapshots: the port's `CHUNK_IronDunesLogic` goes to version 2 only in a
       game that attempted the load. Version 2 first holds the attempted flag
       and the per-player summoned bits.
       - `snapshot::kaiju_attempted` peeks at that block before a load.
       - `kaiju::ensure_content_for_snapshot` then loads the content with the
         saving game's name key table, taken from the slab (`peek_name_table`).
         So the unit's keys match the state the load restores and the table it
         restores at its end, even when the loading game drew other keys mid
         game, as a rejoiner or a fresh game does.
       - This covers save loads (`save_game::load_logic`), LAN rejoin and desync
         recovery (`LogicSnapshot::restore`, which now carries the game's cell),
         and the replay round-trip diagnostics.
       - Name-key-ordered maps in the sim (`TeamFactory::by_name`, the players'
         `production_*` maps, the armor, locomotor, FX and OCL stores) gain no
         entries from the content that any iteration walks. Neither the logic
         CRC nor xfer writes name key values.
     - Replays: a retail replay never holds 1990 and plays as before. A port
       replay with a summon does not play in retail. `craft-replay --kaiju
       FRAME` crafts one (`bot::summon_kaiju`, 150 units east of the bot's
       command center).
     - Identity: `build.rs` hashes `crates/*/assets/**` into the sim identity,
       with CRLF as LF for .ini files. So two builds with different unit
       content refuse each other in the lobby, besides the capability bit.
     - Not done in this stage:
       - the glb->W3D converter and the original Blender model;
       - the in-memory VFS overlay that serves the model;
       - a headless screenshot of the unit.
       The placeholder uses only retail art, so the overlay has nothing to
       serve yet.
     - Tests:
       - `crates/port-tools/tests/kaiju.rs` checks the gating, one unit per
         sender, and that the content never loads without a summon. It checks
         determinism across two runs, and that the next game in the process
         starts clean.
       - The same file checks a save and a running-game snapshot (the rejoin
         and resync path). Each is taken on the summon's frame before its
         message arrives, and again 200 frames after the summon. Each is loaded
         into a game that never summoned, and the CRCs are identical for every
         frame up to 600 frames on, in stock and in ShockWave.
       - `viewer::input` checks the 30-click rule, with resets on a gap, on
         distance and on an object click.
       - The 1.04 corpus is unchanged, 10/10.

     Stage 2 (forkKAIJU3, daa3815a): Tectonyx's own model, the built-in art overlay
     and the atomic breath. Port-only, with no retail counterpart.
     - Tectonyx art is built in. `iron_dunes_formats::vfs` resolves a fixed list of
       game paths (`Art\W3D\IDTectonyx*.w3d`, `Art\Textures\IDTectonyx_{D,E,DH}.tga`,
       case- and separator-blind) to bytes compiled into the program
       (`vfs/builtin.rs`, `Source::Builtin`) before any loose file or archive. The
       list is registered unconditionally for the logic and the viewer. Every name
       starts `IDTect`, so no retail or mod file can be shadowed, and nothing lists
       the files, so directory walks are unchanged. `build.rs` hashes
       `crates/logic/assets/**` into the sim identity, so all peers have the same
       bytes. The beam's own texture `IDTectBeam.tga` (64x256, a gaussian falloff
       with faint streaks, `tools/kaiju_beam_texture.py`) is built in the same way;
       no retail texture is copied.
     - The 11 files under `crates/logic/assets/kaiju/` (3,081,168 bytes) are
       committed, never converted at build or run time: `IDTectonyx.w3d`, the
       anims `_IDLA`, `_WLKA`, `_ATKA`, `_ATKB`, `_CHGA`, `_DIEA`, the textures
       `_D`, `_E`, `_DH` and `IDTectBeam.tga`. `iron-dunes-tools glb-to-w3d <glb>
       <out> [name=IDTectonyx] [scale=3.3] [max=1024]` writes them from the
       original `assets/kaiju/tectonyx.glb` (an HTree from the armature, an HLod of
       single-bone skin meshes HOUSECOLOR, SKIN and GLOW with the emissive as an
       additive second pass, uncompressed 30 fps anims, 24-bit RLE TGAs).
       Attack_Breath is split at frame 24 into `_CHGA` (the 800 ms wind-up) and
       `_ATKA`.
     - Draw block: idle `_IDLA`; MOVING `_WLKA 56` (distance-covered, so the stride
       follows Speed 12); FIRING_A and BETWEEN_A `_ATKB` (stomp); PREATTACK_B
       `_CHGA`; FIRING_B and BETWEEN_B `_ATKA`; DYING `_DIEA`.
     - Breath (`IronDunes_TectonyxBreath`), changing logic content before release,
       so CAP_KAIJU stays at v1: a laser weapon (`LaserName =
       IronDunes_TectonyxBreathBeam`, `LaserBoneName = MouthFX01`), 600
       PARTICLE_BEAM, radius 10, every 5000 ms, range 220, `PreAttackDelay = 800`
       (24 frames, `PER_SHOT`). It was 350 FLAME, radius 25.
       - `PreferredAgainst = PRIMARY INFANTRY` and `SECONDARY VEHICLE` keep
         `chooseBestWeaponForTarget` from treating the pre-attacking breath as not
         ready and firing the stomp out of range (retail does the same for a
         two-weapon unit with a pre-attack secondary). The port's isKindOfMulti
         needs all bits, so the secondary lists VEHICLE only.
       - Mini-nuke finisher: `HistoricBonusCount = 1`, `HistoricBonusRadius = 1`,
         `HistoricBonusTime = 1000`, `HistoricBonusWeapon = IronDunes_TectonyxNuke`
         (the firestorm mechanism of `processHistoricDamage`). The nuke weapon
         throws `IronDunes_TectonyxNukeShell`, the Nuke Cannon shell with no model
         and a straight DumbProjectile path at WeaponSpeed 220, because FireFX and
         FireOCL play at the firer. It detonates with `WeaponFX_NukeCannon` and
         `OCL_RadiationFieldMedium`: 500 EXPLOSION to radius 50 and 150 to radius
         80, `RadiusDamageAffects = ENEMIES NEUTRALS`.
       - The beam object is made at the firer (`Weapon::createLaser`),
         LifetimeUpdate 800 ms (24 frames), retail modules (DestroyDie,
         W3DLaserDraw, LaserUpdate). Three additive beams 4 to 10 wide, R90 G230
         B255 out to R26 G108 B255, `Tile`, ScrollRate -1, TilingScalar 0.15.
         Two retail FX are dropped (WeaponFX_EMPPulseImpact's lens flares and
         ParticleCannonUplink_HitFlare), which washed the screen white; FireFX is
         `FX_AmericaWarFactoryDeathStart`.
       - Seen, not fixed: a summoned Tectonyx did not auto-acquire an enemy placed
         120-170 away in 370 frames, so the test and the fight order the attack;
         the crystal tips render white (texture-side).
     - Tests: `crates/port-tools/tests/glb_to_w3d.rs` (synthetic skinned glb),
       `crates/formats/tests/vfs_builtin.rs` (the overlay resolves in any case and
       separator, nothing else resolves, nothing lists, the model and the anims
       parse), and `kaiju.rs::the_breath_winds_up_then_beams_for_its_lifetime`
       (every beam lives 24 frames, preceded by 24 PREATTACK_B frames, the shell
       launches on the first beam's frame, a radiation field appears, two runs are
       CRC-identical; the snapshot test also covers mid wind-up and a live beam).
       All 10 1.04 corpus replays are unchanged.
     - Not done: a sustained (multi-pulse) breath, and an emergence animation
       (`IDTectonyx_EMER.w3d`, the inactive mechanism, dirt and rubble FX).

     Stage 3 (forkKAIJU4, a4d2d1fd): sustained breath, emergence, combat fixes. Port-only,
     with no retail counterpart; the corpus is unchanged.
     - Content version 2: the stats changed again (breath, stomp, turn rate, new weapons and
       objects), so `CAP_KAIJU` moved from bit 4 (content version 1, c123) to bit 5. Bit 4
       stays unused, so a build with version 1 content never plays a game with version 2.
     - Combat bug fixed: with Rangers near the tanks, the Tectonyx killed its ordered target,
       then stood idle while the tanks shot it. `chooseBestWeaponForTarget` picked the stomp
       (range 40) for the nearest enemy, a Ranger about 130 away, because the stomp was
       PreferredAgainst INFANTRY and won the primary-slot tie (both weapons come to 300 or
       more on HumanArmor), and an acquired target is not closed on. The breath is now
       PRIMARY and PreferredAgainst VEHICLE; the stomp is SECONDARY, preferred against
       nothing, at 150 CRUSH. Not a bug: a Crusader's shell does 18 (60 ARMOR_PIERCING at
       30% against 12000 HP).
     - Sustained breath (retail mechanisms only): `ClipSize 3`, `DelayBetweenShots 1000`,
       `ClipReloadTime 5700`, `PreAttackDelay 800` `PER_CLIP`, 200 PARTICLE_BEAM per pulse.
       Three stages, each a laser from MouthFX01 with its own beam object and
       LifetimeUpdate 1000 ms: pulse (inner 3, outer 8), surge (1.6x) and finale (2.5x).
       They chain through `WeaponTemplate::processHistoricDamage`: the breath's bonus
       (count 2, 1.5 s, radius 80) fires the surge on pulse 2, the surge's fires a relay
       (no laser, no projectile, WeaponSpeed 170, so its damage arrives through
       `fireWeaponTemplate`'s delayed damage), the relay's fires the finale, and the
       finale's fires the mini nuke. A bonus weapon must be defined before the weapon that
       uses it, as the bonus is looked up by name. The shell now flies at 170 (was 220).
       Relative to the first pulse at frame F: pulses at F, F+30, F+60; surge from F+30;
       finale from F+60; the shell leaves at F+60 and its field appears by F+95. The relay
       and shell take distance/170 each, so the finale and boom shift with range. Cycle
       about 8.5 s; damage 3 x 200 + 50, plus the nuke's 500/150. No PunchThroughScalar.
     - Draw: every ConditionState started as a copy of the default one, including its
       `WaitForStateToFinishIfPossible = TRANS_Breath` (`parseConditionState`), so CHGA
       waited behind ATKA and ATKA restarted on each pulse. Every non-default state now
       waits for `TRANS_None`, a key no state has. A new ATTACKING state (IDLA) stops
       ATTACKING+RELOADING best matching the `MOVING ATTACKING` alias, which played the
       walk on the spot, and more specific aliases were added. TurnRate 40 to 90, since
       retail sets BETWEEN_FIRING_SHOTS while the weapon aims. If the target dies mid-clip,
       the next pulse restarts ATKA, as the retail state logic does. `_CHGA` is 25 frames
       and `_ATKA` 111; `_EMER` is new (91 frames) and added to the built-in VFS.
     - Emergence: on summon the unit gets `DISABLED_HELD` for `kaiju::EMERGE_FRAMES = 91`
       (`setDisabledUntil`, which ends by itself), `OBJECT_STATUS_UNSELECTABLE |
       OBJECT_STATUS_MASKED` (as `Object::onContainedBy` gives an enclosed rider) and
       USER_1, which plays EMER once. `kaiju::update` runs after the command list, only in
       games that asked for the content, reads only saved object state, and clears these
       when the hold ends. Effects are retail's, by name, with no RNG: FX_ArtilleryBarrage
       (dirt, debris, SUBTLE shake), FX_AmericaWarFactoryDeathStart (NORMAL shake),
       FX_DamRubble (sound), and seven more barrage bursts at fixed offsets on rise frames
       8-62. FX_StructureCollapse* and the summon's FX_DaisyCutterExplode are dropped.
     - Tests: `a_tectonyx_keeps_fighting_with_rangers_beside_the_tanks` (at least 9 pulses
       in 30 s, 3 before), `an_idle_tectonyx_acquires_a_crusader_and_takes_its_fire`,
       `a_tectonyx_comes_up_out_of_the_ground_before_it_can_act` (held, masked and USER_1
       for exactly 91 frames, unhurt; a nearby Crusader is hurt only afterwards), and
       snapshot tests at summon+40 and mid-breath. The vfs_builtin split check compares
       within 1e-5. All 10 1.04 corpus replays are unchanged.

505. A parachute puts its bones in the world in `Thing::convertBonePosToWorldPos`'s summation order.
     Patch: forkSW44b.patch (7e6f046a).

     - `Thing::convertBonePosToWorldPos` (rng build 0x55ca20, worldPos branch at
       0x55cb5e) inlines `Transform_Vector` in its own order: row 0 is
       (z*m02 + y*m01) + x*m00 + t, row 1 is (x*m10 + z*m12) + y*m11 + t, row 2 is
       (x*m20 + y*m21) + z*m22 + t, each step rounded to a Real by the x87 under
       24-bit precision control. The port summed left to right.
     - `Matrix3D::bone_pos_to_world_retail` models it, and
       `ParachuteContain::updateOffsetsFromBones` (parachute.rs `position_rider`)
       uses it for both the chute's bone and the rider's bone. The stored
       `m_riderAttachOffset` after frame 34027 was BF477000 BE47C048 in retail and
       BF477000 BE47C04C in the port; ShockParaBomb 429317 (rider of
       ShockBombParachute 429318) then differed in y by one ulp (3F3727EA vs
       3F3727E9). Test `art::tests::bone_pos_to_world_sums_in_convert_bone_pos_order`.
     - Same order as retail, no departure. Other port sites that model
       `convertBonePosToWorldPos(bone, NULL, &worldPos, NULL)` still use
       `transform_vector` and are candidates (no replay has caught one): death.rs
       and contain.rs exit bones, parking_place.rs HeliPark01, contain.rs fire
       points, bonefx.rs, ai/deliver.rs, dock.rs. Check each first: some are
       `Drawable::` or `transformPoint` calls compiled differently.

     Batch 21: f3-fallenempiregen-base-2v2 34028 -> matches to its end (60000),
     so batch 21 is 8/8.

     Progress-log line: ShockWave batch 21 is 8 of 8 (f3: a parachute's bones in
     convertBonePosToWorldPos's summation order).

506. Every `convertBonePosToWorldPos` point site sums in that function's own order.
     Patch: forkSW45.patch.

     - Retail's `Thing::convertBonePosToWorldPos` is one out-of-line function (rng build
       0x55ca20, 29 call sites) and `Drawable` inherits it, so every caller's point goes
       through the order of note 505: row 0 (z*m02 + y*m01) + x*m00 + t, row 1
       (x*m10 + z*m12) + y*m11 + t, row 2 (x*m20 + y*m21) + z*m22 + t.
       `getSingleLogicalBonePosition` takes its position from that point branch on the
       pristine position, not from the product's translation.
     - Changed to `bone_pos_to_world_retail`: OpenContain single and multi logical bones
       (garrison stations and fire points, exit paths, TransportContain and MobNexus exit
       bones), dock approach, enter, dock and exit positions, BoneFX and TransitionDamageFX
       OCL positions, the helicopter slow-death blade, DeliverPayload's visible payload,
       the Chinook rope start, and parking-place, flight-deck and HeliPark01 positions.
       Matrix-only sites (turret fire points, SpawnPoint exits, weapon launch offsets, the
       Chinook drop matrix) are unchanged.
     - Only a tilted transform can differ (an upright one has at most two non-zero products
       per row, which add exactly in any order), which is why no replay caught these.
       Sticky bomb's perimeter offset and the wave guide's `transformPoint` are different
       inlined transforms, not checked in the binary, and remain candidates if a tilted
       case ever diverges.
     - Same order as retail, no departure. Test
       `a_tilted_helipads_bone_reaches_the_world_in_convert_bone_pos_order` (1 ulp in y
       without the fix). No replay moves: the crafted sweep (184) and the 10 corpus
       replays are identical.

507. A disguised object is drawn as its disguise, in the colour an enemy sees.
     Patch: forkCL65.patch (ae879849).

     - `StealthUpdate::changeVisualDisguise` swaps a disguised object's drawable for one
       made of the disguise's template, for every viewer. The port's client ran the draw
       modules of the object's own template, so an enemy's bomb truck disguised as a
       dozer still drew as a bomb truck. The logic already tracked the swap
       (`art::drawable_template`, now `pub`; visibility only). The animator, model draw,
       tread and tire tracks and FX bones follow that template.
     - The new drawable's indicator colour (StealthUpdate.cpp:1015-1031) depends on the
       viewer: an active viewer (`isPlayerActive`) whose default team is not allied with
       the object's controller sees the disguise's player's colour; everyone else,
       observers included, sees the object's own colour (`watch3d::drawn_house_colour`).
       Night indicator colours are not modelled (`night_color == color`).
     - Control bar `markUIDirty` sources (`crate::ui_marks`) now also fire the tooltip
       repopulate on any player's `addScience` (Player.cpp:2576), `Object::onCapture`
       (Object.cpp:4559), the local player's `addUpgrade`/`removeUpgrade`
       (Player.cpp:3075/3141, queued ones too) and `GameLogic::destroyObject` of a local
       special-power object (GameLogic.cpp:4002).
     - Render-vs-logic checks (draw_checks): every drawn object runs its drawable
       template's draw modules; a disguised object is drawn in the house colour its
       tooltip names. Scripted run
       `an_enemys_disguised_bomb_truck_is_drawn_as_its_disguise_in_its_colour` (180
       disguised frames; fails without either fix). Coverage field `disguised_drawn`.
     - Matches retail, no departure. Client only: no replay or CRC moves.
     - Diplo Communicator popup: the port's timeline marks the UI dirty at logic frames
       5971, 6068, 6181 and 6221, and retail's hover began earlier and caught 6068. A
       script click at 6055+2 and shot at 6085+2 shows the popup (diplo SSIM 0.901 to
       0.952). Suggested: move cl64/menu/port.script to those frames.

508. Decided f64 fast paths for angle differences and rotation products.
     Patch: forkPERF12.patch (2b10e87a).

     - `x87_atan2_diff` first evaluates `atan2_approx(y, x) - angle` in f64 and returns
       that f32 when every value within `(|atan| + |diff|) * 2^-36` rounds to the same
       normal f32; otherwise the double-double series runs as before (cancelling cases
       still take it). Rotate_X/Y/Z products and `towards_angle_desired` /
       `circle_over_position` use `decided_mul_sin/cos` and `mul_sin/cos` the same way
       (a decided product of magnitude at least 2*MIN_POSITIVE equals the f32; else the
       series product rounds to reg24 as before). The sum step is unchanged.
     - `update_module` borrows module names (`Cow`) instead of allocating per update.
       `wake_enemies_in_range` looks each player's relationship up once and walks slots
       in place (order-free field stores).
     - Identical results, no departure; no platform libm, no operation-order change in
       any kept value. Every-frame CRC streams of the 10 corpus replays and ShockWave
       sw20craft e1-e8 are md5-identical to c127.
     - Timing (user seconds): 1.04 corpus 560.8 to 518.1 (0.92x; Golden 0.90, babai
       0.91, Emkill 0.91); ShockWave sw20craft about 0.99x (noise).
     - Tests: `decided_arctangent_differences_round_as_the_series_does`,
       `decided_rotation_products_match_the_series`, `helper_names_are_their_debug_names`.

509. Ambient loops waiting out their delay hold no 3D channel; damage FX sounds for a victim destroyed that frame.
     Patch: forkAU5.patch (80ea3248).

     - `MilesAudioManager::startNextLoop` re-requests a loop whose next delay is over a
       logic frame, and the first delay of an `addAudioEvent` waits in `m_audioRequests`
       too. A request holds no sample: `SoundManager::canPlayNow` counts
       `m_numPlaying3DSamples` and `killLowestPrioritySoundImmediately` takes only playing
       sounds. When the delay ends, `processRequestList`'s `checkForSample` asks
       `canPlayNow` again: a free sample, a lower-priority sound to take one from, or the
       request is dropped. The port's mixer counted a waiting voice as a channel and a
       victim, so map ambients with `Delay` filled the 3D cap and every other drawable's
       ambient was refused each frame. A waiting voice now holds no channel, is not
       taken and is not range-culled. The `Limit` re-check at the delay's end is not
       modelled.
     - `ActiveBody::attemptDamage` calls `doDamageFX` after `onDie`, so a victim killed by
       the blow still plays its `DamageFX` list. `FxEvent::DamageFx` now records the
       victim's position and controlling player when the damage is dealt.
     - Known small departure: the shroud test for a structure's damage FX runs at the end
       of the frame in the port and when the damage is dealt in retail, so a structure
       revealed in that frame plays one BuildingDamage early (stock t7 deathvalley:
       134 against 135). The visual DamageFx path in effects.rs has the same
       destroyed-victim gap.
     - Client record only; no CRC, RNG or save change. Audio request differences against
       retail (stock t7 20000-22000 windowed): 357 to 19; ShockWave c6 headless 28 to 15.
     - Tests: `a_delayed_loop_holds_no_channel_while_it_waits`,
       `damage_fx_on_a_victim_destroyed_that_frame_still_sounds`.

510. Propaganda pulse FX each scan; ground-aligned particles at retail size.
     Patch: forkCL66.patch (d9f2e948).

     - `PropagandaTowerBehavior::doScan` plays `PulseFX` on the tower (`UpgradedPulseFX`
       once the player or object has the upgrade) through `FXList::doFXObj`
       (PropagandaTowerBehavior.cpp:395-481), after the contained-in-a-container
       early-outs and before the targets are listed. The port never played it. The logic
       records `FxEvent::Fx` with `FxCause::PropagandaPulse`; the client applies the
       `doFX` stealth rule. No CRC moves (crafted10 oracles still match).
     - A ground-aligned (`IsGroundAligned`) particle quad has its corners at the point
       plus or minus the turned X and Y axes times the size (pointgr.cpp:1205-1235), twice
       a billboard's reach (+-0.5 times the size, pointgr.cpp:1452-1474). The port drew
       them at billboard size. The shader now doubles the reach and mirrors U for them.
       Not modelled: retail's byte-quantised particle angle (sub-degree).
     - Retail screenshot SSIM: o8 11700 0.889 to 0.913, o8 11200 0.904 to 0.899, o3 12300
       0.886 to 0.888. Test: `each_scan_plays_the_pulse_and_the_upgraded_one_after_the_upgrade`.

511. Headlights hidden by day; IR detector ping and beacon particle systems.
     Patch: forkCL67.patch (0f0b310c, 1bad5e4c, 3d99b1f7).

     - `W3DModelDraw::hideAllHeadlights` hides every sub-object whose full name contains
       `HEADLIGHT`; `setModelState` runs it after `doHideShowSubObjs`, and
       `replaceModelConditionState` sets `m_hideHeadlights` unless the condition has
       `NIGHT` (W3DModelDraw.cpp:1724, 2849-2862, 3174, 3186-3192). The port always drew
       the cones, which showed as long pale fans around China supply trucks. Only model
       draws hide them; debris, fixed draws and named models keep theirs, as their render
       objects never get the call. Retail screenshot SSIM o3 12300: 0.888 to 0.907.
     - `StealthDetectorUpdate::update` makes the `IRBrightParticleSysName` or
       `IRParticleSysName` ping, then the `IRBeaconParticleSysName` beacon, attached at
       `IRParticleSysBone` (StealthDetectorUpdate.cpp:356-421), when the detector is not
       shrouded for the local player and, if stealthed, belongs to it. The port played
       only the sound. `FxEvent::DetectorPing` now carries the names and bone; o8 11699
       matches retail's particle dump bit for bit. Not modelled: the per-detected-unit
       `IRGridParticleSysName` (StealthDetectorUpdate.cpp:316-330).
     - Client record only; no CRC, RNG or save change (crafted10 oracles still match).
     - Tests: `headlights_are_named_in_upper_case`,
       `a_supply_trucks_headlights_show_only_at_night`, and a draw-check rule for
       headlights drawn by day.

512. A stealthed firer's sounds are gated as in retail; logic FX and IR pings test last frame's shroud.
     Patch: forkAU6.patch (8c08e17f).

     - `WeaponTemplate::fireWeaponTemplate` skips `handleWeaponFireFX` when the firer is
       not locally controlled, stealthed, undetected, not disguised, not a mine and the
       weapon is not `PlayFXWhenStealthed`. The visual path applied this; the sound path
       did not, so a stealthed King Raptor's point-defense laser was heard by everyone.
       `FxEvent::WeaponFx` records the status and controlling player as the firer fires.
     - `GameLogic::update` runs the partition update after the object updates, so an FX
       list played during them and `StealthDetectorUpdate`'s ping test the shroud as it
       stood after the previous frame. The audio engine keeps the last frame's view and
       gates the logic's lists and pings with it; the tree buffer's lists (client update)
       keep the current view. The ping tests `getShroudedStatus <= PARTIAL_CLEAR` (any
       covered cell clear), not the centre cell.
     - `StickyBombUpdate::update` plays the template's `UnitBombPing` sound each second
       (`BombTickTimed` on TNT and timed charges).
     - Known small departure: a `doFXObj` primary the logic destroyed later in the same
       frame is still heard (the earlier rule). Retail's cached `m_shroudedness` and its
       invalidation are not modelled (c0031 CargoJetFlambe, t7 2/3).
     - Client record only. Audio request differences against retail: stock t7 deathvalley
       windowed 19 to 7; crafted12 r6 u6 real differences 8 to 0.
     - Tests: `a_stealthed_firers_fire_sound_is_only_its_controllers`,
       `a_charge_pings_its_unit_bomb_ping_once_a_second`.

513. Sticky-bomb tilt and the wave guide are unreachable in shipped maps.
     Findings: forkSW47 (no code change).

     - The only tilt-sensitive sticky-bomb site is `set_boobytrapped` (script actions
       NAMED/TEAM_SET_BOOBYTRAPPED), which transforms the perimeter offset by the target's
       orientation. Unit abilities (charges, TNT) use `place_on_target`: target position
       plus OffsetZ, no transform. Decompressing every ZH and ShockWave map shows only
       MD_CHI05, MD_USA04 and ShockWave GC_DemolitionGeneral use the script actions, all
       on frame 0 against upright structures (pure Z rotation), and those missions already
       match retail.
     - No shipped map has a `WaveGuide1` waypoint, so `WaveGuideUpdate` never runs.
     - Both are reachable only on custom maps, so they are closed without oracle checks.

514. Shoreline waves from the map's `.wak` file draw (W3DWaterTracks).
     Patch: forkCL68.patch (6a676f85).

     - The port follows `WaterTracksRenderSystem`. `loadTracks` reads the map's `.wak`
       (last four characters of the map name replaced): records of a start `Vector2`, an
       end `Vector2` and a `waveType`, then an `Int` count. A record matching a bound track
       (`findTrack`) is skipped, still counts, and the next record is read in its place
       (`goto tryagain`). Each primary wave alternates `flipU`; a type with
       `m_secondWaveTimeOffset` gets a second opposite-flip wave. Types outside 0-4 are
       skipped (retail would index past `waveTypeInfo`).
     - `bindTrack` inserts a track before the first of its type (head if none), then every
       bound track restarts at its offset (`SYNC_WAVES`); draw order follows the list.
       `init` travels start to end from `m_waveDistance` back, with truncated
       `m_totalMs` (Ocean 12533 ms, second wave 6267 ms behind).
     - `render` draws one two-sided quad per track at the water height under the tail plus
       1.5 (retail leaves `waterHeight` uninitialised off water; the port keeps the last
       one), white with alpha `REAL_TO_INT(waveAlpha*255)`, alpha shader, `wave256`,
       shroud-modulated, right after the water. `flush` draws nothing when
       `TransparentWaterDepth` is 0.
     - Departure: retail's `update` adds a fixed 33 ms per drawn water frame; the port adds
       33 ms per logic frame in the client step (and per frame of watch3d), with the
       restart (elapsed >= total) there too. Identical at 30 drawn frames a second; at a
       higher display rate retail's waves would speed up and the port's do not.
     - `TerrainLogic::water_height` became `pub`; visibility only, no CRC moves.
     - Retail screenshot SSIM s7 12000 (Tournament A beach): 0.859 to 0.927. Open: the
       waves look fainter than retail's (phase, gamma or the water under them).
     - Tests: `water_tracks::tests` (cycle and second wave, duplicate-record quirk, list
       order and quad heights, `.wak` path, Tournament A install test: 340 Ocean records,
       680 tracks).

515. A unit going busy forgets its state machine's goal (AIStateMachine::clear).
     Patch: forkSW48.patch (f945b445).

     - `AIUpdateInterface::privateBusy` calls `getStateMachine()->clear()` before
       `setState(AI_BUSY)`. `StateMachine::internalClear` sets `m_goalObjectID` to
       INVALID_ID and zeroes `m_goalPosition`, and `AIStateMachine::clear` drops the goal
       path. The port's `ai_busy` kept all three.
     - `SpecialAbilityUpdate::startUnpacking`/`startPacking` call `aiBusy`, so a Saboteur
       that approached a flying Comanche and began unpacking still had it as goal. When a
       construction then moved it aside (a temporary `AI_MOVE_TO`), `AIMoveToState::onEnter`
       preferred the stale goal object and the port searched a 7-cell path to the helicopter
       instead of the construction's spot (retail allocated about 100 more cells).
     - Same as retail now; no departure. ShockWave sw23craft g5: first divergence 18121
       (pathfinder cumulative cells) -> match to its end (21993 frames).
     - Test: `unpacking_forgets_the_machines_goal` (w86_busy_wakes_ai.rs).

516. An object's stealth is its last StealthUpdate module (Object::getStealth).
     Patch: forkNP23.patch (148f487d).

     - The Object constructor assigns `m_stealth` for every behavior module with a stealth
       interface, in module order; only a `DuplicateStealthUpdates!` debug assert objects to
       a second, so in retail the last wins. GC_Slth_GLAInfantryRebel and
       GC_Slth_GLAInfantryStingerSoldier carry two (ModuleTag_07 and ModuleTag_20). No
       ShockWave object has two.
     - Each module sets or clears `DETECTED` from its own detection expiry; the port's
       detector marked the first module and the second cleared it the same frame (retail
       status 0x870000, port 0x850000), so a retaliating Red Guard's return-to-guard scan
       missed the rebel. `stealth::stealth_of` and `stealth::stealth_module` take the last
       module; all `getStealth` stand-ins use them.
     - MD_CHI05_Intro Hard (11103) and Easy (10975) now match. Stock Hard and Easy are 45/45
       and ShockWave Hard and Easy 7/7 to each mission's end or frame 30000 (was 3000).
     - Test: `stealth_last_module_detected.rs`.

517. An incomplete packaged program stops with an explicit message instead of
     falling back to an installation. Port-only behaviour (the packaging is the
     port's own). Patch: forkPKG1.patch (abb42bd4).

     - A user copied the c130 Windows package to a PC on a USB stick and the copy
       was cut short. The program itself ran, but with the pack's tail gone no pack
       was found, install discovery found the installed Zero Hour, and the game
       silently ran the stock profile instead of the pack's ShockWave.
     - `vfs::executable_image_end` finds where a PE or 64-bit ELF program's own
       bytes end; `vfs::find_truncated_pack` reports a program with no valid tail
       whose image is followed (past up to 4 KiB of zero padding) by `IDPK`: where
       the pack starts, the file's length and, when the header survived, the least
       length a whole copy has.
     - With no pack found and no profile, mod directory or `IRON_DUNES_INSTALL`
       named, the viewer prints and shows "THIS PROGRAM'S GAME CONTENT IS
       INCOMPLETE" with the sizes, and does not search for an installation.
       `-nopack` programs are unchanged. docs/TESTING.md says to compare size or
       SHA256SUMS and eject USB sticks.
     - Tests: `a_program_whose_pack_was_cut_short_is_found_with_its_whole_length`,
       `a_cut_short_copy_of_a_packaged_program_is_found`,
       `a_cut_short_program_says_it_is_incomplete_with_its_sizes`.

518. The standing water draws through `m_trapezoidWaterPixelShader`'s sparkle and
     noise pass, in the game and the replay view (client only; no checksum
     moves). Patch: forkCL69.patch (b8d4e33d).

     - Retail's `WaterRenderObjClass::drawTrapezoidWater` uses a ps.1.1 shader:
       water texture times colour, plus `WaterSurfaceBubbles` times `Noise0000`
       (noise on the camera-space position taken back to the world, scaled by
       1/16, moved by `m_riverVOrigin`), times the shroud. Without both textures
       the old path draws.
     - `watch3d` (replay viewer, `tools/compare_retail.sh`) drew a flat grey-blue
       placeholder; it now draws the same water, its ripple set from the logic
       frame. This was CL68's lead 1: Tournament A's open sea is (19,49,66)
       against retail's (19,48,66), was (85,98,109). s7 12000 SSIM 0.927 to 0.949.
     - Test: `the_standing_waters_sparkle_and_noise_textures_load` (install).

519. A full airfield greys its plane build buttons, and low power no longer says
     "insufficient funds" (client only; found in the first real Windows playtest).
     Patch: forkCL70.patch (76d7a824).

     - `ControlBar::getCommandAvailability` greys a `UNIT_BUILD` button for
       `CANMAKE_PARKING_PLACES_FULL`, from `ProductionUpdate::canQueueCreateUnit`.
       The port checked queue, prerequisites and money but not parking, so the
       button looked live and did nothing. `production::parking_places_full` now
       holds that gate, shared by `queue_create_unit` and the availability check.
       Not modelled: `canMakeUnit`'s early OK for a special-power construction
       button.
     - `Eva::message_should_play` applied the low-power test to messages 0 and 1,
       so any low-power player heard "insufficient funds" (it outranks low power).
       Retail's `s_shouldPlayFuncs` (Eva.cpp) and the 1.04 table at 0x54ddb8 have
       `shouldPlayLowPower` at index 0 only. Remaining lead: the port never flags
       INSUFFICIENTFUNDS itself on a refused build.
     - Tests: `a_full_airfield_greys_its_jet_build_button`,
       `low_power_never_says_insufficient_funds`.

520. Riders of a portable-structure container are drawn on the container's attach
     bone with their own turrets (client only; found in the user's playtest; no
     retail screenshot yet). Patch: forkCL71.patch (6269832b).

     - Retail's `OverlordContain::isEnclosingContainerFor` is false for the
       portable structure riding an Overlord, Emperor, Helix or (ShockWave)
       Sentinel: the rider stays in the world and its `W3DDependencyModelDraw`
       draws once the container's `W3DOverlordTankDraw`/`TruckDraw`/
       `AircraftDraw` clears the dependency, at the container's drawn
       `AttachToBoneInContainer` bone (else its transform).
     - The client skipped every contained object, so the Overlord's Gattling
       cannon, propaganda tower and bunker and the Sentinel's upper anti-air
       cannon (`Spec_SentinelUpperCannon`, TURRET02) were never drawn. watch3d now
       draws riders after their containers (fog follows the container); draw-check
       judges them by the container ("rider drawn without its container").
     - Test: `an_overlords_gattling_cannon_is_drawn_on_its_fire_point`.

521. Particle systems whose texture starts with SMUD are heat haze and draw no
     particles, as retail (client only). Patch: forkCL72.patch (f279911d).

     - `W3DParticleSystemManager::doParticles` (W3DParticleSys.cpp:166) compares
       the first four bytes of the particle name with `SMUD`, case-sensitive. Such
       a system is a smudge: its particles go to `W3DSmudgeManager` as heat haze,
       and are not drawn as particles otherwise. The port has no heat haze, so it
       draws none (retail on a card without smudge support). They still simulate.
     - This fixes the Microwave Tank's white squares: `MicrowaveEmitter`
       (`SMUDGE.tga`, in no archive) fell back to a white texture. The Iron Dragon
       black tree-shadow squares are a separate open issue (not reproduced here).
     - Test: `particles::tests::a_smudge_system_draws_nothing_and_loads_no_texture`.

522. The general's promotion buttons and the special-power shortcut buttons show
     a tooltip with name, description and cost, as retail (client only). Patch:
     forkCL74.patch (2551bb6c).

     - `ControlBar::setControlCommand` gives every command button with a
       TextLabel or a science `commandButtonTooltip` `showBuildTooltipLayout`.
       The port gave neither the purchase window's science buttons nor the
       shortcut buttons a tooltip, in stock and ShockWave alike.
     - A science button shows `ScienceStore::getNameAndDescription` (the first
       level the player lacks, else the last) and `TOOLTIP:ScienceCost` when the
       purchase cost is above 0. A shortcut button shows the purchase button's
       ConflictingLabel and DescriptLabel. Each waits for its window's
       TOOLTIPDELAY and is skipped in a replay.
     - Tests: `a_science_tooltip_shows_the_first_level_not_had`,
       `a_shortcut_tooltip_takes_its_purchase_buttons_text`, and the install test
       `each_promotion_button_names_and_describes_its_science`.

523. Renderer bind groups keyed by texture number went stale across games (port
     bug, client only). Patch: forkCL75.patch (97232d02).

     - The window's renderer outlives games, and each game's ModelLibrary numbers
       textures from 0 in first-use order. The sprite and decal bind groups
       (particles, shadow decals, radius cursors, scorches, tracks) were cached
       by number and never dropped, so a second game drew the previous game's
       textures: square tree and infantry shadows, a blob for the Guard cursor,
       white blocky explosions. Retail never reuses its texture pointers.
     - `GameTextures` now holds views and groups together (`set` drops the group
       for a number, `clear` empties both) and `Renderer::forget_game_assets`
       runs from `App::reset_game_state`.
     - Test: `a_second_game_draws_its_own_textures_under_the_first_games_numbers`.
       Retail decals sample only the top mip; the port's sampler is mipmapped
       (open, small).

524. A fire-weapon command button tests NEED_TARGET_POS before its object
     options, as `GUICommandTranslator::doFireWeaponCommand` (client only).
     Patch: forkCL76.patch (d0a0f114).

     - A button without CONTEXTMODE_COMMAND (ShockWave's Sentry Drone scanner:
       FIRE_WEAPON with NEED_TARGET_ENEMY_OBJECT, NEED_TARGET_NEUTRAL_OBJECT and
       NEED_TARGET_POS) is handled there, not in CommandXlat's context path. It
       sends MSG_DO_WEAPON_AT_LOCATION at the terrain point (naming the valid
       object under the cursor, or INVALID_ID); only otherwise
       MSG_DO_WEAPON_AT_OBJECT on a valid object. The port called the context
       path's object-first order, so a ground click did nothing.
     - About 40 ShockWave buttons had this option mix (Tomahawk, SCUD, cannons,
       Scorpion rockets, Rail Gun, airstrikes and others). Stock has none.
       `CONTEXTMODE_COMMAND` buttons keep the object-first order.
     - Tests: `a_position_or_object_fire_button_fires_at_bare_ground` and the
       install test `a_sentry_drones_scanner_fires_at_the_ground_clicked`.

525. The Particle Uplink Cannon's connector bone is searched across all its
     models, with the cannon's position as the fallback, not the origin (client
     only). Patch: forkCL77.patch (2c5815c4).

     - `calculateUpBonePositions` finds `FXConnector` and the fire bones through
       `Drawable::getCurrentClientBonePositions`, which asks each draw module in
       turn. The port stopped at the first module lacking the bone (the cannon's
       first shown model at ALMOST_READY has no FXConnector) and left the
       connector at (0, 0, 0), so the connector beams ran to the map corner.
       Retail starts `m_connectorNodePosition` and `m_laserOriginPosition` at the
       object's position (`onObjectCreated`); an instantly fired cannon reads the
       same before the bones are cached. The outer nodes come from the first
       model that has the first outer bone.
     - Test: `every_uplink_cannons_beams_stay_on_its_dish` (all 8 templates in
       stock and ShockWave, every status, plus an instant fire), and the
       draw-check rule "uplink beam end far from its cannon".

526. The game starts in borderless fullscreen, as retail's fullscreen default;
     `-win` or `--windowed` asks for a window, and Alt+Enter toggles and is
     remembered (port-only display behaviour, client only). Patch:
     forkCL78.patch (27a04e29).

     - Retail runs fullscreen unless started with `-win`, in exclusive mode at the
       Options resolution with no run-time toggle. The port uses winit borderless
       fullscreen on the current monitor, rendering at its size. The choice is
       the first that applies of: `-win`/`--windowed` (exported as
       IRON_DUNES_WINDOWED), IRON_DUNES_WINDOWED, the `Windowed = Yes|No` line of
       the port's `IronDunes.ini`. While fullscreen and focused the mouse is
       confined to the window, as retail clips the cursor.
     - Scripted and fixed-size runs (`--size`, `--shell-script`, `--game-script`,
       autotests) always use a window. No logic change.
     - Tests: 3 in `display_mode.rs` (precedence, flag stripping, ini rewrite).

527. Busy 8-player ShockWave games: a per-search clear-width cache for ground path
     searches, and the LAN loop's frame-rate sample counts client plus logic time.
     Patch: forkPERF13.patch (7dad0010).

     - Skirmish AI `SKIRMISH_MOVE_TO_APPROACH_PATH` (action 249) finds a ground
       path with diameter 6, and `clearCellForDiameter` was recomputed for the same
       cells from every neighbour and in the optimiser (40-85 ms in one action). A
       per-search memo (`ClearMemo` in `MovementMemo`, never saved, compares equal)
       now keeps each cell's answer, plus a direct-index read for ground squares
       inside the map. It is valid because a search changes no cell kind, flag,
       standing unit or object; a debug build asserts every cached answer against
       a fresh walk. Results are identical: every-frame CRC md5s match on all 10
       stock corpus replays and ShockWave sw20craft e1-e8. Frames over 33 ms on
       sw12craft x1-twilight-ffa8 (20000 frames) fell 30 to 15, max 170 to 77 ms,
       and on sw17craft c4-twilight-ffa8 38 to 17.
     - Behaviour fix (LAN only): `run_lan_game_with` fed the client callback's time
       and the logic frame's time into the busy-time average as two samples, so it
       averaged (L+C)/2 and the display fps reported to the run-ahead round was
       about twice what the machine could sustain. A peer slowed by busy frames or
       a slow client never pulled the frame rate down, and the others hit lockstep
       waits and pacing restarts. Each sample is now client plus logic, as one
       retail `GameEngine::update` is. Found from an 8-player playtest slowdown.
       `lan-soak --client-cost P:MS` (new) makes one peer's client spend that long
       per frame. 2 peers, `--display-fps auto`, `--client-cost 1:45`, 2400
       frames: before, the rate stayed at 30, peer 0 had 1755 slowed frames, peer
       1's clock restarted 800 times and commands waited 0.3 s; after, the rate
       adapts to 22-24, 370 and 48 slowed frames, 315 restarts and no waits.
     - New profiling aid `IRON_DUNES_FRAME_PROFILE=MS` (per-phase times of slow
       frames) and `iron-dunes-viewer draw-check` with `IRON_DUNES_CLIENT_PROFILE=1`;
       both only read the clock. No simulation result changes.

528. The skirmish score screen's Tactical Analysis box shows the academy's advice.
     Patch: forkCL73.patch (9906663f).

     - `AcademyStats` (EA AcademyStats.cpp/.h) is ported in
       `crates/logic/src/academy.rs` as `Player::academy`. Its `crc()` is empty and
       `Player::xfer` does not save it, so CRCs and saves are unchanged.
     - Each stat is recorded at the retail call sites, and the original's quirks
       are kept because they decide which tips can come up: the supply centre
       always costs 1000 for tip 2; `update` runs every frame; income is never
       hooked because tip 30 ("NoIncome") is always available through the unsigned
       `m_lastIncomeFrame - now`; tip 31 never comes up (only the neutral player's
       mines are counted); tips 21 and 32 are never ruled out.
     - `calculateAcademyAdvice` gives the local player one tip, from tier 1, then 2,
       then 3, drawing `GameClientRandomValue` from the viewer's own clock-seeded
       generator (retail's client generator is not deterministic either). The tip
       is drawn once, as the score screen comes up, in `ListboxWarschoolAdvice`
       (word-wrapped, white, clipped, `W3DGadgetListBoxDraw`).
     - It shows only in a skirmish (or internet) game with the local player listed,
       as `populatePlayerInfo` does. LAN keeps the list empty and replays and
       campaigns keep it hidden, as retail. User-reported: the box was empty.
     - Tests: `academy::tests` (selection, fall-through to tier 2, record
       arithmetic, unsigned random ranges) and `score::tests`.

529. Cheaper ground path searches (port-only, results identical).
     Patch: forkPERF14.patch (709f09e0).

     - The line walk toward the goal takes a fast step (`line_step_known`) when the
       generation's verdicts may be read: a STOP verdict ends the walk, and a PASS
       cell already on a list at no more than the step's cost only has its
       blocked-by-ally mark cleared, as `examine_cell_on_line` does. The cell-info
       pool's free-list links move to a separate array (`InfoPool::next_free`,
       derived data rebuilt when it does not cover the released infos). The
       neighbour loop reads the zone-block passable flag after the on-list and
       diagonal checks. Debug builds assert each fast verdict and the free list.
     - Snapshot: the free-list cache is cleared on save and load. This also fixes a
       stale cache left by a load into a live pathfinder, where a stale `(slot,
       next)` matching the loaded head could give a wrong successor.
     - Numbers: total time in searches over 3,000 cells on x1-twilight-ffa8 to frame
       6000 fell 2017 ms to 1315 ms (about 0.65), identical CRC md5. Full replays
       (loaded machine): x1 frames over 33 ms 40 to 38, max 84 to 63 ms; c4 724 to
       495, max 130 to 100 ms. Every-frame CRC md5s are identical on the 10 stock
       corpus replays, sw20craft and sw23craft.

530. The secret unit Tectonyx has its own command set, creature body, cameos,
     sounds and actions (port-only content; no retail behaviour departs).
     Patches: forkKAIJU5, forkKAIJU6, forkKAIJU7.

     - Summon: thirty clicks on bare ground, in a skirmish or an all-port LAN game
       only. The LAN capability moves to `CAP_KAIJU = 1 << 6` (content version 3,
       bits 4 and 5 retired); every peer must run this build to summon, and a
       retail peer advertises no capabilities, so it never summons.
     - Commands (`IronDunes_TectonyxCommandSet`): Atomic Breath (targeted, the full
       three-shot chain, 45 s), Tectonic Stomp (15 s, a 220/80 CRUSH quake in radius
       60/130 that spares allies), Roar (25 s, enemy infantry and vehicles frozen,
       allies enthusiastic and healed for 8 s), Burrow (60 s, digs, travels
       underground and comes up at the target), plus the stock Attack Move, Guard
       and Stop. The powers borrow unused Enums so the retail player gates allow
       them.
     - Body: a creature, not a vehicle (KindOf SELECTABLE CAN_ATTACK
       ATTACK_NEEDS_LINE_OF_SIGHT), so hijack, EMP, neutron unmanning, repair and
       the vehicle path-priority yield do not apply. It still crushes (CrusherLevel
       3) and is hit by ground and air weapons.
     - While burrowed it is MASKED and NO_ATTACK but not UNSELECTABLE: it stays in
       the selection (and the control bar keeps its buttons) and is only
       untargetable. UNSELECTABLE made the logic squad drop it at the next death
       anywhere, as retail's `GameLogic::deselectObject` rebuilds selections from
       selectable members only.
     - Art and sound: its own cameos (IDTectCameos.tga, IDTectImages.ini), 12
       generated sounds (`tools/kaiju_sounds.py`, IDTectAudio.ini), and Stomp and
       Roar animations (`tools/kaiju_actions.py`, played through FIRING_C and
       PREATTACK_C from the powers' shared timers). Strings come from a port table
       behind the CSF.
     - Tests: crates/port-tools/tests/kaiju.rs (13), plus the cameo and sound tests
       (need the install). Corpus replays are unchanged.

531. Projected decals, missing textures and the surface alpha mode follow retail
     (forkCL79).

     - Decal shadows (objects and trees) and radius cursors sample only the top
       mip level, clamped. Retail's `W3DProjectedShadowManager` turns mip mapping
       off (`Set_Mip_Mapping(FILTER_TYPE_NONE)`, W3DProjectedShadow.cpp 1508-1511,
       1626-1629, 1771-1774, 1958-1961). The port sampled them with the particle
       sampler, whose coarse levels of `shadow.dds` have grey edges, so a far
       shadow darkened its whole square. `Decal::top_mip` (set by
       `visuals::queue_decal`) selects a sampler clamped to level 0; scorches,
       tracks, roads, shore waves and streaks keep their mips.
     - A texture with no file is retail's `MissingTexture` (`Apply_Missing_Texture`):
       every texel `0x7FFF00FF`, half-transparent magenta (`models::MISSING_TEXEL`,
       a 1x1 texture). Before, such models, particles and decals were drawn white.
       Files that exist but do not decode stay untextured and logged.
     - The window's surface alpha mode is `Opaque` whenever the driver offers it, as
       a D3D8 swap chain presents, instead of whichever mode the driver lists first.
     - Tests: `a_projected_decal_samples_its_textures_top_level_through_its_own_group`,
       `a_texture_no_file_gives_is_retails_missing_texture`,
       `the_window_presents_opaque_whenever_the_driver_offers_it`.

532. The group ground path search checks the line to the goal cell by cell
     (forkPERF15; port-only, results identical).

     - `findGroundPath` walks the line from each popped cell to the goal with
       `iterateCellsAlongLine` and stops at the first cell already listed or too
       narrow, as retail does. The port had collected the whole line into a `Vec`
       first, costing the full line length (hundreds of cells on an 8-player map)
       plus an allocation per pop. `find_ground_path_unmemoized` now steps a
       `LineWalk` and examines each place as reached. Cells, order and results are
       unchanged; every-frame CRC counts and md5s are identical on 28 replays.
     - x1-twilight-ffa8: worst frame 74 ms to 31 ms, frames over 33 ms 12 to 0;
       c4-twilight-ffa8: worst 56 ms to 39 ms, frames over 33 ms 8 to 2.

533. The port's LAN disconnect handling matches retail's `DisconnectManager`
     (forkLAN15; tests added, no behaviour change).

     - The screen comes up after `NetworkDisconnectTime` (5000 ms) stuck on a
       frame. A dead peer is removed `NetworkPlayerTimeoutTime` (60000 ms) after
       the screen is up, because `turnOnScreen` resets the timeouts. After
       `NetworkDisconnectScreenNotifyTime` (15000 ms) peers send each other their
       current frame. A vote removes a player at once when `getNumPlayers() - 1`
       votes are cast on the current frame.
     - Measured with `lan-soak` (4 peers): a 12 s freeze raises the screen on the
       other peers about 5 s in and drops it when the peer resumes; a killed peer
       is removed on all survivors 60 s after the screen, and the game runs on.
       LANSOAK1's remark that a 12 s freeze never raised the screen misread the
       soak report's "disc" column, which is `NetMeasure::wait_disconnect` (time
       held by the disconnect manager), not the screen.
     - Tests in `crates/net/tests/rejoin.rs`:
       `a_dead_peer_times_out_after_the_player_timeout_and_the_game_goes_on` and
       `a_vote_drops_a_dead_peer_before_its_timeout`. `lan-soak` reports
       `disconnect screen: up N time(s), X s` per peer and takes `--map`.

534. No "not ported" stop is reachable in a normal skirmish or LAN game, and a
     stop is now visible (forkAUDIT1; the stop report is port-only, retail would
     crash or misbehave).

     - Audit: all 2,103 stock and 2,858 ShockWave object blocks parse with no
       NotPorted module data; every player-facing template (1,189 stock, 1,277
       ShockWave) placed and fought in a headless skirmish gives 0 stops; every
       special power fired (150 stock, 162 ShockWave templates) gives 0 stops
       except the Spectre Gunship without a target, which retail cannot do either;
       every script action and condition in the 150 stock and 193 ShockWave
       multiplayer maps and the skirmish and multiplayer script files is ported.
       The remaining stop sites are data guards, retail's own null dereferences
       or rare player combinations.
     - A logic error in a game being played now writes
       `crashes/stop-<time>-<pid>.txt` (version, build, platform, command line,
       `IRON_DUNES_*` settings, frame, error and the replay's location) and shows
       a red "THE GAME HAS STOPPED" banner with the reason, the report path and a
       request to send it with the replay. Esc closes the program, since the quit
       menu cannot end a game whose logic is gone. A panic keeps its crash report.
       Before, the picture froze and only the window title (invisible in
       fullscreen) said why.
     - Tests:
       `crash::tests::a_stop_report_names_the_build_the_frame_the_error_and_the_replay`
       and `play::stop_banner_tests::a_stop_message_is_cut_to_the_banner_width`.

## Evidence and limitations

The committed fixtures contain 2,656 complete integer transitions from
extracted C++ functions: six seeded sequences, bounded integers, equal bounds,
full-range and reversed bounds, and manually constructed carry/rollover states;
and 2,080 float transitions over the ranges the object modules use, empty and
reversed widths, and raw values that round up to 2^32. Both upstream
references agree with the community retail flag enabled. Rust tests compare
results and all six state words. Tests also cover initialization and separation
of presentation streams.

These tests do not execute either full C++ engine or the retail binary. They do
not prove whole-game parity, old replay compatibility, multiplayer protocol
compatibility, save compatibility, or identical floating-point behavior. The
BIG reader and file resolution have been run against a local Steam 1.04
installation (Zero Hour folder, base game in its `ZH_Generals` subfolder): all
36 archives opened, and of 40,347 directory records only PatchZH.big's empty
`Data\*` record fails to resolve by its own name, as finding 4 predicts. No
installation data is committed.

Observations from that installation, all following from the rules above:

- The installation still contains the stale `Data\INI\INIZH.big` (99
  entries). Retail deletes it before loading (file-system finding 7); had it
  loaded, it would sort before the root `INIZH.big` and supply the INI files
  they share. The retail INI CRC checkpoints confirm it must not load.
- The first pass recurses into `ZH_Generals` and mounts the base archives
  after the Zero Hour ones; the `InstallPath` pass then mounts them again and
  they supply nothing new. This matches the original whenever `InstallPath`
  points inside the Zero Hour folder.
- Loose files exist under `Data\` (for example cursors) but none shadow an
  archived name.

## Required future parity measurements

- Deterministic command order, object IDs, update scheduling, and RNG call order.
- Original 30 simulation frames per second (`Common/GameCommon.h`); rendering
  cadence must not drive simulation. Avoid accumulating a rounded 33 ms tick.
- Original INI inheritance, duplicates, defaults, case rules, and file priority.
- Name key allocation order: retail `m_nextID` is 2,265 after the Object
  directory.
- Movement/pathfinding tie-breaking, collision, targeting, projectile timing,
  damage, economy, build queues, upgrades, scripts, AI, and victory conditions.
- Snapshot field order, byte order, checksum algorithm, and serialized versions.
- Reference replay command streams and per-frame state comparisons; compare
  original CRCs only after their serialized input and algorithm are matched.
- Visual captures and audio-event traces for the same camera and scenario.

Architecture changes such as unordered hash iteration, parallel object updates,
generic physics, or replacement navigation algorithms must not silently alter
simulation order or outcomes.
