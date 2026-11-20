//! The build sweep: what each playable faction can build, as its control
//! bar would show it. From the faction's starting buildings and units, its
//! purchase and shortcut command sets, every command set those reach
//! (a template's `CommandSet`, its `CommandSetUpgrade` sets and its build
//! variations) and every object and upgrade their buttons build. For each,
//! it lists what does not resolve:
//! - a template's `DisplayName`, an upgrade's `DisplayName` or a button's
//!   `TextLabel` and `DescriptLabel` with no string (`GameText::fetch`
//!   shows "MISSING: ..." for those), and a build or upgrade button
//!   with no description;
//! - a template's `ButtonImage` (cameo) and `SelectPortrait`, an
//!   upgrade's `ButtonImage` and a button's `ButtonImage` with no mapped
//!   image or texture;
//! - the models, sub-objects, material passes and textures of the
//!   template's draw modules (as [`crate::model_sweep`] finds them, each
//!   noted against the first template that names it).
//!
//! It stands in for a player opening every build menu. The misses are a
//! findings list: retail data has some of its own (an unused label, a
//! debris model no file has), so the sweep never fails.

use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::models::{ModelLibrary, StateRef};
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::GameData;
use oxide_hour_formats::vfs::FileSystem;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write;

/// `GUI_COMMAND_NAMES` that build something.
const BUILDS: [&str; 4] = [
    "DOZER_CONSTRUCT",
    "UNIT_BUILD",
    "PLAYER_UPGRADE",
    "OBJECT_UPGRADE",
];

/// What one faction reaches.
#[derive(Default)]
struct Reach {
    templates: BTreeSet<usize>,
    buttons: BTreeSet<usize>,
    upgrades: BTreeSet<Vec<u8>>,
}

/// The faction's reachable templates, buttons and upgrades.
fn reach(data: &GameData, faction: usize) -> Reach {
    let p = &data.player_templates.templates[faction];
    let things = &data.things;
    let commands = &data.commands;
    let mut out = Reach::default();
    let mut sets: VecDeque<usize> = VecDeque::new();
    let mut templates: VecDeque<usize> = VecDeque::new();
    for name in [
        &p.purchase_science_command_set_rank1,
        &p.purchase_science_command_set_rank3,
        &p.purchase_science_command_set_rank8,
        &p.special_power_shortcut_command_set,
    ] {
        sets.extend(commands.find_set(name));
    }
    templates.extend(things.find_index(&p.starting_building));
    for unit in &p.starting_units {
        templates.extend(things.find_index(unit));
    }
    let mut seen_sets = BTreeSet::new();
    loop {
        if let Some(t) = templates.pop_front() {
            if !out.templates.insert(t) {
                continue;
            }
            let thing = &things.templates[t];
            sets.extend(commands.find_set(&thing.command_set));
            for nugget in &thing.behavior_modules {
                if let ModuleData::CommandSetUpgrade(d) = &things.module_data[nugget.data].data {
                    sets.extend(commands.find_set(&d.new_command_set));
                    sets.extend(commands.find_set(&d.new_command_set_alt));
                }
            }
            for variation in &thing.build_variations {
                templates.extend(things.find_index(variation));
            }
        } else if let Some(s) = sets.pop_front() {
            if !seen_sets.insert(s) {
                continue;
            }
            for &b in commands.sets[s].buttons.iter().flatten() {
                out.buttons.insert(b);
                let button = &commands.buttons[b];
                templates.extend(button.thing_template);
                if let Some(key) = button.upgrade_template {
                    if let Some(u) = data.upgrades.find_by_key(key) {
                        out.upgrades.insert(u.name.clone());
                    }
                }
            }
        } else {
            break;
        }
    }
    out
}

/// The misses, by kind, then subject, with the factions that reach them.
type Misses = BTreeMap<&'static str, BTreeMap<String, BTreeSet<String>>>;

/// Sweeps every playable faction of `data` through `fs`'s strings,
/// images and models; the report lists each miss once, with the factions
/// that reach it.
pub fn sweep(fs: &mut FileSystem, data: &mut GameData) -> String {
    let text = Text::load(fs);
    let mut images = ImageLoader::new(fs);
    let mut library = ModelLibrary::new();
    library.check_only = true;
    let mut misses = Misses::new();
    let mut modelled = BTreeSet::new();
    let mut known = BTreeSet::new();
    let name = |n: &[u8]| String::from_utf8_lossy(n).into_owned();
    let mut counts = Vec::new();
    for faction in 0..data.player_templates.templates.len() {
        let p = &data.player_templates.templates[faction];
        if !p.playable_side || p.observer {
            continue;
        }
        let side = name(&p.side);
        let found = reach(data, faction);
        counts.push(format!(
            "{side}: {} objects, {} buttons, {} upgrades",
            found.templates.len(),
            found.buttons.len(),
            found.upgrades.len()
        ));
        let mut miss = |kind: &'static str, subject: String| {
            misses
                .entry(kind)
                .or_default()
                .entry(subject)
                .or_default()
                .insert(side.clone());
        };
        for &t in &found.templates {
            let thing = &data.things.templates[t];
            let tname = name(&thing.name);
            // A template with build variations is never made: building it
            // makes one of its variations (`ThingFactory::newObject`).
            if thing.build_variations.is_empty() && text.fetch(&thing.display_name).is_none() {
                miss(
                    "object name",
                    format!("{tname} ({})", name(&thing.display_name)),
                );
            }
            for (kind, image) in [
                ("object cameo", &thing.button_image),
                ("object portrait", &thing.select_portrait),
            ] {
                if !image.is_empty() && images.find(fs, image).is_none() {
                    miss(kind, format!("{tname} ({})", name(image)));
                }
            }
        }
        for &b in &found.buttons {
            let button = &data.commands.buttons[b];
            let bname = name(&button.name);
            let command = oxide_hour_data::command::GUI_COMMAND_NAMES
                .get(button.command)
                .copied()
                .unwrap_or("");
            let builds = BUILDS.contains(&command);
            for (kind, label) in [
                ("button label", &button.text_label),
                ("button description", &button.description_label),
            ] {
                if !label.is_empty() && text.fetch(label).is_none() {
                    miss(kind, format!("{bname} ({})", name(label)));
                }
            }
            if builds && button.description_label.is_empty() {
                miss("build button without a description", bname.clone());
            }
            if !button.button_image_name.is_empty()
                && images.find(fs, &button.button_image_name).is_none()
            {
                miss(
                    "button image",
                    format!("{bname} ({})", name(&button.button_image_name)),
                );
            }
        }
        for u in &found.upgrades {
            let Some(upgrade) = data.upgrades.find(u, &mut data.name_keys) else {
                continue;
            };
            let uname = name(&upgrade.name);
            if !upgrade.display_name_label.is_empty()
                && text.fetch(&upgrade.display_name_label).is_none()
            {
                miss(
                    "upgrade name",
                    format!("{uname} ({})", name(&upgrade.display_name_label)),
                );
            }
            if !upgrade.button_image_name.is_empty()
                && images.find(fs, &upgrade.button_image_name).is_none()
            {
                miss(
                    "upgrade image",
                    format!("{uname} ({})", name(&upgrade.button_image_name)),
                );
            }
        }
        // The models, each miss noted against the first template naming it.
        let mut flash_misses: Vec<String> = Vec::new();
        for &t in &found.templates {
            if !modelled.insert(t) {
                continue;
            }
            for module in 0..library.module_count(&data.things, t) {
                let states: Vec<StateRef> = match library.module_data(t, module) {
                    Some(d) => (0..d.condition_states.len())
                        .map(StateRef::State)
                        .chain(d.transition_map.keys().map(|&k| StateRef::Transition(k)))
                        .collect(),
                    None => vec![StateRef::Fixed],
                };
                for state in states {
                    let shown = library.state_model(fs, &data.things, t, module, state);
                    // A flash this state names that it cannot show or hide.
                    if let (crate::models::Shown::Model(model), Some(info)) =
                        (shown, library.state_info(t, module, state))
                    {
                        for (slot, flash, why) in
                            crate::visuals::flash_misses(&library, model, info)
                        {
                            flash_misses.push(format!(
                                "{} {} slot {slot}: {why}",
                                name(&info.model_name),
                                name(&flash)
                            ));
                        }
                    }
                }
            }
            library.new_models.clear();
            library.new_textures.clear();
            let tname = name(&data.things.templates[t].name);
            let u = &library.unresolved;
            let mut now: Vec<(&'static str, String)> = Vec::new();
            now.extend(flash_misses.drain(..).map(|m| ("muzzle flash", m)));
            now.extend(u.shared_flashes.iter().map(|(m, f)| {
                (
                    "muzzle flash on a shared bone",
                    format!("{} {}", name(m), name(f)),
                )
            }));
            now.extend(u.models.iter().map(|m| ("model", name(m))));
            now.extend(
                u.sub_objects
                    .iter()
                    .map(|(m, s)| ("model sub-object", format!("{} {}", name(m), name(s)))),
            );
            now.extend(
                u.materials
                    .iter()
                    .map(|(m, w)| ("model material", format!("{} {w}", name(m)))),
            );
            now.extend(
                library
                    .missing_textures()
                    .iter()
                    .map(|x| ("model texture", name(x))),
            );
            for (kind, subject) in now {
                if known.insert((kind, subject.clone())) {
                    miss(kind, format!("{subject} (first in {tname})"));
                }
            }
        }
    }
    let mut out = String::new();
    for line in counts {
        let _ = writeln!(out, "{line}");
    }
    for (kind, subjects) in &misses {
        let _ = writeln!(out, "\n== {kind}: {}", subjects.len());
        for (subject, sides) in subjects {
            let sides: Vec<&str> = sides.iter().map(String::as_str).collect();
            let _ = writeln!(out, "{subject}  [{}]", sides.join(" "));
        }
    }
    out
}

/// `build-sweep`: the sweep of the profile's game data.
pub fn run() -> std::io::Result<String> {
    let paths = oxide_hour_tools::headless::InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    let mut data = oxide_hour_tools::headless::load_game_data(&mut fs)?;
    Ok(sweep(&mut fs, &mut data))
}
