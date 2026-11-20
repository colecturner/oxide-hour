# Releasing

A release is a pair of single-file programs, one for Linux and one for
Windows, built by `tools/package.sh` from one commit.

## Cutting a release

1. Start from a clean checkout of the commit you mean to release, with the
   local gate passed on it (`tools/gates.sh TAG`, see AGENTS.md). Commit any
   change first: a build from a tree with uncommitted changes gets a
   `.dirty` version.
2. If the release changes the version number, edit `version` under
   `[workspace.package]` in `Cargo.toml` and commit.
3. Build the asset-free programs, the only ones that may be given to others:

   ```sh
   tools/package.sh --no-pack
   ```

   This writes `target/dist/iron-dunes-<version>-linux-nopack`,
   `target/dist/iron-dunes-<version>-windows-nopack.exe` and
   `target/dist/SHA256SUMS`. The version is the workspace version and the
   commit (`1.0.0+3ac07271`), or `OXIDE_HOUR_VERSION` when set; each program
   prints it for `--version`. These programs hold none of the game's files.
   They find an owned Zero Hour 1.04 installation through
   `OXIDE_HOUR_INSTALL`, else the Steam libraries (`libraryfolders.vdf`),
   on Windows the retail installer's registry key, and the retail
   installer's default folder (`EA Games` under Program Files, on Linux in
   `WINEPREFIX`, `~/.wine` and Lutris's `~/Games` prefixes). With none
   found, the window says where they looked.
4. For your own machines, `tools/package.sh` (no flag, with
   `OXIDE_HOUR_INSTALL` set) also packs the installation plus
   `assets/shockwave` into each program (`iron-dunes-<version>-linux` and
   `-windows.exe`), so they run with no installation present. **Those hold
   the game's proprietary assets: never publish or share them.**
5. Check the programs: `--version`, `context-test` on Linux, and the Windows
   program under Wine (`tools/windows/wine_env.sh`), with a headless
   screenshot run and one corpus replay whose CRCs match the Linux build's.
   `OXIDE_HOUR_TEST_CRASH=1` must write a crash report (`crashes/` in the
   configuration directory: `~/.config/iron-dunes`, or `%APPDATA%\iron-dunes`
   on Windows) and print its path.
6. Record the version and the `SHA256SUMS` lines in the release notes
   ([docs/RELEASE_NOTES.md](docs/RELEASE_NOTES.md)).
7. Give playtesters [docs/TESTING.md](docs/TESTING.md): installing, what to
   try, what to report and where the logs and crash reports are.

## Soak checks

Before a build goes to playtesters, the client is run for long games
headlessly (`tools/headless_display.sh`, nothing on the desktop):
`play --replay <long replay> --replay-observer --speed 8` on a 120,000-frame
(66-minute) 8-player observer replay from `craft-replay --faction observer`,
stock and ShockWave, sampling the process's RSS and the GPU memory in
`/proc/<pid>/fdinfo`; and a `--shell-script`/`--game-script` chain of
skirmishes on different maps, each saved, loaded, quit to its score screen
and left for the next from the main menu. A run passes with no panic, memory
that levels off, and every game reaching its end.

## Reproducibility

Two builds of one commit give the same bytes. `tools/package.sh` remaps the
checkout, target directory, cargo and rustup paths
(`--remap-path-prefix`), and links the Windows program without the PE
link time (`--no-insert-timestamp`). The content pack is written in a fixed
order with no timestamps. To check a release, build it again from the same
commit with the same toolchain and compare with `sha256sum -c SHA256SUMS`.
A different Rust toolchain or dependency set (`Cargo.lock`) gives
different bytes.

The supervisor agent tags a release once its gate has passed and its programs
are built and checked: an annotated tag `vX.Y.Z` on the released commit
(`git tag -a v1.0.0 -m "Iron Dunes 1.0.0" <commit>`), pushed with
`git push origin v1.0.0`. GitHub releases are made by hand by the maintainer,
and the scripts never tag.
