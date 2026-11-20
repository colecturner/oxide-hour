//! The model sweep: every model a template's draw modules name (the
//! `W3DDependencyModelDraw` and `W3DScienceModelDraw` ones included), in each
//! of their condition and transition states, built as the drawing builds
//! it, listing what does not resolve: models with no prototype in any
//! file (`W3DAssetManager::Create_Render_Obj` gives none, so nothing is
//! drawn), HLod sub-objects with no mesh, material passes drawn without
//! what they name, and textures no file has. Textures are only looked
//! for, not decoded.
//!
//! The tests sweep stock Zero Hour (`OXIDE_HOUR_INSTALL`) and, when
//! `OXIDE_HOUR_SHOCKWAVE` names its directory, ShockWave 1.2 laid over it
//! as its launcher does (the archives `Shockwave_Lnchr.dat` renames to
//! `.big`, ahead of the stock ones). Each list must match its file in
//! `model_sweep/`; `OXIDE_HOUR_SWEEP_BLESS=1` rewrites them.

use crate::models::{ModelLibrary, Shown, StateRef};
use oxide_hour_data::thing::ThingFactory;
use oxide_hour_formats::vfs::FileSystem;
use std::fmt::Write;

/// What a sweep found.
#[derive(Debug, Default)]
pub struct Sweep {
    pub states: usize,
    pub models: usize,
    pub emitters: usize,
    pub report: String,
}

/// Every template's draw module states through a fresh library.
pub fn sweep(fs: &mut FileSystem, things: &ThingFactory) -> Sweep {
    let mut library = ModelLibrary::new();
    library.check_only = true;
    let mut out = Sweep::default();
    for template in 0..things.templates.len() {
        for module in 0..library.module_count(things, template) {
            let states: Vec<StateRef> = match library.module_data(template, module) {
                Some(d) => (0..d.condition_states.len())
                    .map(StateRef::State)
                    .chain(d.transition_map.keys().map(|&k| StateRef::Transition(k)))
                    .collect(),
                None => vec![StateRef::Fixed],
            };
            for state in states {
                out.states += 1;
                match library.state_model(fs, things, template, module, state) {
                    Shown::Model(_) => out.models += 1,
                    Shown::Emitter(_) => out.emitters += 1,
                    Shown::Nothing | Shown::Failed => {}
                }
            }
        }
        library.new_models.clear();
        library.new_textures.clear();
    }
    let u = &library.unresolved;
    let name = |n: &[u8]| String::from_utf8_lossy(n).into_owned();
    for m in &u.models {
        let _ = writeln!(out.report, "model {}", name(m));
    }
    for (m, sub) in &u.sub_objects {
        let _ = writeln!(out.report, "sub-object {} {}", name(m), name(sub));
    }
    for (mesh, what) in &u.materials {
        let _ = writeln!(out.report, "material {} {what}", name(mesh));
    }
    for t in library.missing_textures() {
        let _ = writeln!(out.report, "texture {}", name(&t));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_tools::headless::{load_game_data, InstallPaths};
    use std::path::Path;

    /// ShockWave's launch renames to `.big`, in `_stricmp` order.
    fn shockwave_archives(root: &Path) -> Vec<std::path::PathBuf> {
        let map = std::fs::read(root.join("Shockwave_Lnchr.dat")).unwrap_or_default();
        let mut out = Vec::new();
        for line in map.split(|&b| b == b'\n') {
            let Some(at) = line.iter().position(|&b| b == b'>') else {
                continue;
            };
            let source = String::from_utf8_lossy(line[..at].trim_ascii()).into_owned();
            let target = String::from_utf8_lossy(line[at + 1..].trim_ascii()).into_owned();
            if target.to_ascii_lowercase().ends_with(".big") && root.join(&source).is_file() {
                out.push((target.to_ascii_lowercase(), root.join(source)));
            }
        }
        out.sort();
        out.into_iter().map(|(_, p)| p).collect()
    }

    fn check(name: &str, fs: &mut FileSystem) {
        let data = load_game_data(fs).expect("the game data");
        let found = sweep(fs, &data.things);
        println!(
            "{name}: {} states, {} with a model, {} with an emitter",
            found.states, found.models, found.emitters
        );
        assert!(found.models > 1000, "{name}: hardly any models resolved");
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/model_sweep")
            .join(format!("{name}.txt"));
        if oxide_hour_core::env::var_os("OXIDE_HOUR_SWEEP_BLESS").is_some() {
            std::fs::write(&path, &found.report).expect("the expected list");
            return;
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_default();
        let lines = |s: &str| {
            s.lines()
                .map(str::to_owned)
                .collect::<std::collections::BTreeSet<_>>()
        };
        let (want, got) = (lines(&expected), lines(&found.report));
        let new: Vec<_> = got.difference(&want).collect();
        let fixed: Vec<_> = want.difference(&got).collect();
        assert!(
            new.is_empty() && fixed.is_empty(),
            "{name}: newly unresolved {new:#?}; now resolved {fixed:#?} \
             (OXIDE_HOUR_SWEEP_BLESS=1 rewrites {})",
            path.display()
        );
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "the release suite sweeps the models")]
    fn every_stock_model_resolves_but_the_known_missing() {
        let Ok(paths) = InstallPaths::from_env() else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
            return;
        };
        let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
        check("stock", &mut fs);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "the release suite sweeps the models")]
    fn every_shockwave_model_resolves_but_the_known_missing() {
        let (Ok(paths), Some(root)) = (
            InstallPaths::from_env(),
            oxide_hour_core::env::var_os("OXIDE_HOUR_SHOCKWAVE").filter(|v| !v.is_empty()),
        ) else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL and OXIDE_HOUR_SHOCKWAVE");
            return;
        };
        let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
        // Mounted last with overwrite, the earliest name last, so that the
        // mod's archives come before the stock ones and the first keeps a
        // name, as one `*.big` search would.
        for archive in shockwave_archives(Path::new(&root)).iter().rev() {
            fs.load_mod_archive(archive).expect("a ShockWave archive");
        }
        check("shockwave", &mut fs);
    }
}
