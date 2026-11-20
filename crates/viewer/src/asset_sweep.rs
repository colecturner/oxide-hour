//! The asset sweep: for every object template, every model condition and
//! transition state of its draw modules, what the drawing names but the
//! game's files do not have, and every particle system and FX list an INI
//! file names that no INI file defines. It extends [`crate::model_sweep`]
//! (models, HLod sub-objects, material passes and textures) with:
//! - `anim`: a state's `Animation`/`IdleAnimation` that
//!   `W3DAssetManager::Get_HAnim` finds in no file;
//! - `bone`: a public bone (the weapon bones, `TurretBone`s and
//!   `ExtraPublicBone`s, as `addPublicBone` lists them) that
//!   `doSingleBoneName` finds neither as a bone (plain or numbered from
//!   `01`) nor as a sub-object;
//! - `psys-bone`: a `ParticleSysBone` bone with no `Get_Bone_Index`
//!   (the system starts at the drawable's origin);
//! - `hide`: a `HideSubObject`/`ShowSubObject` name that
//!   `Get_Sub_Object_By_Name` finds in no level of detail, and `hide-lod`
//!   one it finds only in a level of detail below the top one, which the
//!   port's drawing does not search;
//! - `psys` and `fxlist`: a name an INI key resolves as a particle system
//!   (`ParticleSystemManager::findTemplate`) or an FX list
//!   (`FXListStore::findFXList`) that no `ParticleSystem` or `FXList`
//!   block defines.
//!
//! Every finding carries a class:
//! - `retail`: retail fails the same way. Its release build skips these
//!   silently: the `*** ASSET ERROR` asserts are debug only, a missing
//!   animation or template leaves a null handle, and a missing hide or bone
//!   is ignored. These are data errors, not port bugs.
//! - `case`: the name differs from a definition only in case. Retail's
//!   particle and FX list lookups compare case-sensitively (`AsciiString`
//!   `==`, `NAMEKEY`'s `strcmp`), so retail resolves nothing; the port's
//!   particle lookup ignores case and would draw it.
//! - `port`: retail resolves it and the port does not (a `hide-lod`, or an
//!   animation whose file is present).
//!
//! Lines are tab separated: kind, class, where (the first template by name
//! whose drawing shows the model, or the INI file), model (or the INI
//! key), name. A model's finding is listed once, however many templates
//! share the model.

mod media;
mod w3d_chunks;

use crate::models::{ModelLibrary, Shown, StateRef};
use oxide_hour_data::thing::ThingFactory;
use oxide_hour_formats::vfs::FileSystem;
use std::collections::{BTreeMap, BTreeSet};

/// One finding.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub kind: &'static str,
    pub class: &'static str,
    pub place: String,
    pub owner: String,
    pub name: String,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}\t{}\t{}\t{}\t{}",
            self.kind, self.class, self.place, self.owner, self.name
        )
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// `doSingleBoneName`: a bone (not the root) named `name` or `name01`, or
/// else a sub-object named `name` or `name01` in any level of detail
/// (`findSingleSubObj` takes it whatever bone it hangs on).
fn public_bone_found(library: &ModelLibrary, model: u32, all: &[Vec<u8>], name: &[u8]) -> bool {
    let skeleton = library.skeleton(model);
    let mut numbered = name.to_vec();
    numbered.extend_from_slice(b"01");
    skeleton.bone(name).is_some_and(|b| b != 0)
        || skeleton.bone(&numbered).is_some_and(|b| b != 0)
        || sub_object_named(all, name)
        || sub_object_named(all, &numbered)
}

/// `Get_Sub_Object_By_Name` over `names` (full names): the full name, or
/// the part after the period, in any case.
fn sub_object_named(names: &[Vec<u8>], name: &[u8]) -> bool {
    names.iter().any(|full| {
        full.eq_ignore_ascii_case(name) || {
            let own = full
                .iter()
                .position(|&b| b == b'.')
                .map_or(full.as_slice(), |dot| &full[dot + 1..]);
            own.eq_ignore_ascii_case(name)
        }
    })
}

/// The animations a W3D file's top-level chunks hold, as
/// `HAnimClass::Get_Name` names them (`HIERARCHY.ANIMATION`), each with its
/// chunk kind: `raw` (0x200), `compressed` (0x280) or `morph` (0x2C0).
/// Each header is the chunk's first sub-chunk: a version, then the
/// animation's and the hierarchy's 16-byte names.
fn animation_chunks(file: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let name16 = |b: &[u8]| {
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        b[..end].to_vec()
    };
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(head) = file.get(pos..pos + 8) {
        let id = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
        let len = (u32::from_le_bytes([head[4], head[5], head[6], head[7]]) & 0x7fff_ffff) as usize;
        let kind = match id {
            0x200 => Some("raw"),
            0x280 => Some("compressed"),
            0x2c0 => Some("morph"),
            _ => None,
        };
        if let (Some(kind), Some(h)) = (kind, file.get(pos + 16..pos + 16 + 36)) {
            let mut key = name16(&h[20..36]);
            key.push(b'.');
            key.extend(name16(&h[4..20]));
            out.push((kind, key));
        }
        pos += 8 + len;
    }
    out
}

/// The class of an animation the port did not find: `port` (and the chunk
/// kind) when `Art\W3D\<ANIMATION>.w3d`, the file `Get_HAnim` loads for
/// `HIERARCHY.ANIMATION`, holds it; else `retail`.
fn missing_animation_class(fs: &mut FileSystem, name: &[u8]) -> (&'static str, &'static str) {
    let stem = name
        .iter()
        .position(|&b| b == b'.')
        .map_or(name, |dot| &name[dot + 1..]);
    let mut path = b"Art\\W3D\\".to_vec();
    path.extend_from_slice(stem);
    path.extend_from_slice(b".w3d");
    let mut data = Vec::new();
    if !matches!(fs.copy(&path, &mut data), Ok(Some(_))) {
        return ("retail", "no file");
    }
    animation_chunks(&data)
        .into_iter()
        .find(|(_, key)| key.eq_ignore_ascii_case(name))
        .map_or(("retail", "not in its file"), |(kind, _)| ("port", kind))
}

/// The model checks over every template's draw module states.
pub fn sweep_models(fs: &mut FileSystem, things: &ThingFactory) -> BTreeSet<Finding> {
    let mut library = ModelLibrary::new();
    library.check_only = true;
    // Per model finding, the first template (by name) that shows it.
    let mut out: BTreeMap<(&'static str, &'static str, String, String), String> = BTreeMap::new();
    for template in 0..things.templates.len() {
        let place_name = text(&things.templates[template].name);
        for module in 0..library.module_count(things, template) {
            let Some(d) = library.module_data(template, module) else {
                continue;
            };
            let extra = d.extra_public_bones.clone();
            let states: Vec<StateRef> = (0..d.condition_states.len())
                .map(StateRef::State)
                .chain(d.transition_map.keys().map(|&k| StateRef::Transition(k)))
                .collect();
            for state in states {
                let Shown::Model(model) = library.state_model(fs, things, template, module, state)
                else {
                    continue;
                };
                let Some(info) = library.state_info(template, module, state).cloned() else {
                    continue;
                };
                let owner = text(&info.model_name.to_ascii_uppercase());
                let mut add = |kind, class, name: &[u8]| {
                    let place = out
                        .entry((kind, class, owner.clone(), text(name)))
                        .or_insert_with(|| place_name.clone());
                    if *place > place_name {
                        *place = place_name.clone();
                    }
                };
                for anim in &info.animations {
                    if library.animation(fs, &anim.name).is_none() {
                        let (class, kind) = missing_animation_class(fs, &anim.name);
                        let mut name = anim.name.clone();
                        if !kind.is_empty() {
                            name.extend_from_slice(format!(" ({kind})").as_bytes());
                        }
                        add("anim", class, &name);
                    }
                }
                let all = library.hlod_sub_object_names(&info.model_name);
                for bone in info.public_bones.iter().chain(extra.iter()) {
                    if bone.is_empty() || bone.eq_ignore_ascii_case(b"none") {
                        continue;
                    }
                    let lower = bone.to_ascii_lowercase();
                    if !public_bone_found(&library, model, &all, &lower) {
                        add("bone", "retail", bone);
                    } else if library.weapon_bone(model, &lower, 1).is_none() {
                        // Found only as a sub-object on the root bone:
                        // `findPristineBone` hands back bone index 0, which
                        // `validateWeaponBarrelInfo` takes for no bone.
                        let mut name = bone.clone();
                        name.extend_from_slice(b" (sub-object on the root bone)");
                        add("bone", "retail", &name);
                    }
                }
                for p in &info.particle_sys_bones {
                    // `ParticleSysBone = None X` starts X at the origin.
                    if !p.bone.is_empty()
                        && !p.bone.eq_ignore_ascii_case(b"none")
                        && !library
                            .skeleton(model)
                            .bone(&p.bone)
                            .is_some_and(|b| b != 0)
                    {
                        add("psys-bone", "retail", &p.bone);
                    }
                }
                for h in &info.hide_show {
                    if library.sub_object_bone(model, &h.name).is_some() {
                        continue;
                    }
                    if sub_object_named(&all, &h.name) {
                        add("hide-lod", "port", &h.name);
                    } else {
                        add("hide", "retail", &h.name);
                    }
                }
            }
        }
        library.new_models.clear();
        library.new_textures.clear();
    }
    out.into_iter()
        .map(|((kind, class, owner, name), place)| Finding {
            kind,
            class,
            place,
            owner,
            name,
        })
        .collect()
}

/// Keys whose value names FX lists (`INI::parseFXList` and the
/// veterancy and damage-level FX list parsers), any case.
const FX_KEYS: &[&str] = &[
    "BeamLaunchFX",
    "BounceFX",
    "CrashThroughBunkerFX",
    "CrushingFX",
    "DeathFX",
    "DetonationFX",
    "DisguiseFX",
    "DisguiseRevealFX",
    "DoorClosedFX",
    "DoorClosingFX",
    "DoorOpenFX",
    "DoorOpeningFX",
    "DoorWaitingToCloseFX",
    "ExecuteFX",
    "FXBlade",
    "FXFinal",
    "FXFinalBlowUp",
    "FXHitGround",
    "FXInitialDeath",
    "FXListUpgrade",
    "FXOnGroundDeath",
    "FXSecondary",
    "FXStartUndeath",
    "GarrisonHitKillFX",
    "GenerationFX",
    "GeometryBasedDamageFX",
    "GroundHitFX",
    "IgnitionFX",
    "LaunchFX",
    "PulseFX",
    "StrafeWeaponFX",
    "ToppleDelayFX",
    "ToppleDoneFX",
    "ToppleFX",
    "ToppleStartFX",
    "TopplingFX",
    "UpgradedPulseFX",
    "FireFX",
    "ProjectileDetonationFX",
    "VeterancyFireFX",
    "VeterancyProjectileDetonationFX",
    "MinorFX",
    "MajorFX",
    "VeterancyMinorFX",
    "VeterancyMajorFX",
    "FX",
    "FXList",
];

/// Keys whose value names particle systems: `INI::parseParticleSystemTemplate`,
/// the weapon exhaust parsers and the string fields resolved later with
/// `findTemplate`, any case.
const PSYS_KEYS: &[&str] = &[
    "AttachParticle",
    "BridgeParticle",
    "DisableFXParticleSystem",
    "GattlingStrafeFXParticleSystem",
    "IRBeaconParticleSysName",
    "IRBrightParticleSysName",
    "IRGridParticleSysName",
    "IRParticleSysName",
    "LeafletFXParticleSystem",
    "ParticleSystem1",
    "ParticleSystem2",
    "ParticleSystem3",
    "ParticleSystem4",
    "ParticleSystem5",
    "ParticleSystem6",
    "ParticleSystem7",
    "ParticleSystem8",
    "ParticleSystem9",
    "ParticleSystem10",
    "ParticleSystem11",
    "ParticleSystem12",
    "ParticleSystem13",
    "ParticleSystem14",
    "ParticleSystem15",
    "ParticleSystem16",
    "RadiusParticleSystemName",
    "Runway1CatapultSystem",
    "Runway2CatapultSystem",
    "UnitHealPulseParticleSystemName",
    "AutoAflameParticleSystem",
    "AutoFireParticleSmallSystem",
    "AutoFireParticleMediumSystem",
    "AutoFireParticleLargeSystem",
    "AutoSmokeParticleSmallSystem",
    "AutoSmokeParticleMediumSystem",
    "AutoSmokeParticleLargeSystem",
    "ConnectorIntenseFlare",
    "ConnectorMediumFlare",
    "LaserBaseLightFlareParticleSystemName",
    "LaserBaseMediumFlareParticleSystemName",
    "LaserBaseIntenseFlareParticleSystemName",
    "MuzzleParticleSystem",
    "OuterNodesLightFlareParticleSystem",
    "OuterNodesMediumFlareParticleSystem",
    "OuterNodesIntenseFlareParticleSystem",
    "ParticleSystem",
    "PerParticleAttachedSystem",
    "RotorWashParticleSystem",
    "TargetParticleSystem",
    "SlaveSystem",
    "ProjectileExhaust",
    "VeterancyProjectileExhaust",
];

const LEVELS: &[&str] = &["REGULAR", "VETERAN", "ELITE", "HEROIC"];

/// What one INI file names and defines.
#[derive(Debug, Default)]
pub struct IniRefs {
    /// Defined particle systems and FX lists, as written.
    pub systems: BTreeSet<Vec<u8>>,
    pub fx_lists: BTreeSet<Vec<u8>>,
    /// References: (kind, key, name), each with the files naming it.
    pub refs: BTreeMap<(&'static str, String, Vec<u8>), BTreeSet<String>>,
}

impl IniRefs {
    /// Read one INI file's text.
    pub fn scan(&mut self, file: &str, data: &[u8]) {
        // An `FXList` block and its current nugget.
        let mut in_fx_list = false;
        let mut nugget: Option<Vec<u8>> = None;
        for raw in data.split(|&b| b == b'\n') {
            let line = strip_comment(raw);
            let (key, value) = match line.iter().position(|&b| b == b'=') {
                Some(eq) => (&line[..eq], Some(&line[eq + 1..])),
                None => (line, None),
            };
            let mut key_tokens = tokens(key);
            let Some(first) = key_tokens.next() else {
                continue;
            };
            if value.is_none() {
                if first.eq_ignore_ascii_case(b"End") {
                    if nugget.take().is_none() {
                        in_fx_list = false;
                    }
                    continue;
                }
                if in_fx_list {
                    nugget = Some(first.to_ascii_lowercase());
                    continue;
                }
                let name = key_tokens.next();
                if first.eq_ignore_ascii_case(b"FXList") {
                    if let Some(name) = name {
                        self.fx_lists.insert(name.to_vec());
                    }
                    in_fx_list = true;
                } else if first.eq_ignore_ascii_case(b"ParticleSystem") {
                    if let Some(name) = name {
                        self.systems.insert(name.to_vec());
                    }
                }
                continue;
            }
            let value = value.unwrap_or_default();
            let key_name = text(first);
            let mut add = |kind: &'static str, name: &[u8]| {
                if !name.is_empty() && !name.eq_ignore_ascii_case(b"None") {
                    self.refs
                        .entry((kind, key_name.clone(), name.to_vec()))
                        .or_default()
                        .insert(file.to_owned());
                }
            };
            // Prefixed tokens (BoneFXUpdate, TransitionDamageFX).
            for t in tokens(value) {
                if let Some(n) = strip_prefix_nocase(t, b"PSys:") {
                    add("psys", n);
                } else if let Some(n) = strip_prefix_nocase(t, b"FXList:") {
                    add("fxlist", n);
                }
            }
            if in_fx_list {
                match nugget.as_deref() {
                    Some(b"particlesystem") if first.eq_ignore_ascii_case(b"Name") => {
                        if let Some(n) = tokens(value).next() {
                            add("psys", n);
                        }
                    }
                    Some(b"fxlistatbonepos") if first.eq_ignore_ascii_case(b"FX") => {
                        if let Some(n) = tokens(value).next() {
                            add("fxlist", n);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            let is = |keys: &[&str]| {
                keys.iter()
                    .any(|k| k.as_bytes().eq_ignore_ascii_case(first))
            };
            if first.eq_ignore_ascii_case(b"ParticleSysBone") {
                if let Some(n) = tokens(value).nth(1) {
                    add("psys", n);
                }
            } else if is(PSYS_KEYS) || is(FX_KEYS) {
                let kind = if is(PSYS_KEYS) { "psys" } else { "fxlist" };
                // The name is the last word: before it come a veterancy
                // level (`VeterancyFireFX = ELITE X`), a damage type
                // (`MinorFX = SMALL_ARMS X`) or a death phase
                // (`FX = INITIAL X`).
                if let Some(t) = tokens(value).filter(|t| !t.contains(&b':')).last() {
                    let level = LEVELS.iter().any(|l| l.as_bytes().eq_ignore_ascii_case(t));
                    let number = t.first().is_some_and(|b| b.is_ascii_digit() || *b == b'-');
                    if !level && !number {
                        add(kind, t);
                    }
                }
            }
        }
    }

    /// The references that resolve to no definition.
    pub fn findings(&self) -> BTreeSet<Finding> {
        let mut out = BTreeSet::new();
        for ((kind, key, name), files) in &self.refs {
            let defined = if *kind == "psys" {
                &self.systems
            } else {
                &self.fx_lists
            };
            if defined.contains(name) {
                continue;
            }
            let class = if defined.iter().any(|d| d.eq_ignore_ascii_case(name)) {
                // The port's particle lookup ignores case; its FX list
                // lookup, like retail's, does not.
                if *kind == "psys" {
                    "case"
                } else {
                    "retail"
                }
            } else {
                "retail"
            };
            for file in files {
                out.insert(Finding {
                    kind,
                    class,
                    place: file.clone(),
                    owner: key.clone(),
                    name: text(name),
                });
            }
        }
        out
    }
}

fn strip_comment(line: &[u8]) -> &[u8] {
    let mut end = line.len();
    for (i, &b) in line.iter().enumerate() {
        if b == b';' || (b == b'/' && line.get(i + 1) == Some(&b'/')) {
            end = i;
            break;
        }
    }
    &line[..end]
}

fn tokens(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    s.split(|b| b.is_ascii_whitespace() || *b == b',')
        .filter(|t| !t.is_empty())
}

fn strip_prefix_nocase<'a>(t: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    (t.len() >= prefix.len() && t[..prefix.len()].eq_ignore_ascii_case(prefix))
        .then(|| &t[prefix.len()..])
}

/// Every INI file under `Data\INI\`, scanned.
pub fn sweep_ini(fs: &mut FileSystem) -> std::io::Result<IniRefs> {
    let mut refs = IniRefs::default();
    for name in fs.list_files(b"Data\\INI\\", b"*.ini")? {
        let mut data = Vec::new();
        if fs.copy(&name, &mut data)?.is_some() {
            refs.scan(&text(&name), &data);
        }
    }
    Ok(refs)
}

/// Everything, as tab-separated lines (the model sweep's lines first, as
/// `kind<TAB>retail<TAB>-<TAB>-<TAB>name`), and a summary of the counts
/// by kind and class.
pub fn report(
    fs: &mut FileSystem,
    data: &mut oxide_hour_data::GameData,
) -> std::io::Result<(String, String)> {
    let things = &data.things;
    let mut lines = Vec::new();
    let models = crate::model_sweep::sweep(fs, things);
    let header = format!(
        "{} draw states, {} with a model, {} with an emitter\n",
        models.states, models.models, models.emitters
    );
    for line in models.report.lines() {
        let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
        lines.push(format!("{kind}\tretail\t-\t-\t{rest}"));
    }
    let mut findings = sweep_models(fs, things);
    findings.extend(sweep_ini(fs)?.findings());
    findings.extend(media::sweep(fs, data)?);
    findings.extend(w3d_chunks::sweep(fs)?);
    lines.extend(findings.iter().map(ToString::to_string));
    let mut counts: BTreeMap<(String, String), usize> = BTreeMap::new();
    for line in &lines {
        let mut f = line.split('\t');
        let kind = f.next().unwrap_or_default().to_owned();
        let class = f.next().unwrap_or_default().to_owned();
        *counts.entry((kind, class)).or_default() += 1;
    }
    let summary = counts
        .iter()
        .map(|((k, c), n)| format!("{k} {c}: {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    Ok((lines.join("\n") + "\n", header + &summary + "\n"))
}

/// `oxide-hour-viewer asset-sweep [OUT]`: the report to `OUT` (or
/// standard output), the summary to standard error.
pub fn run(out: Option<&std::path::Path>) -> std::io::Result<()> {
    let paths = oxide_hour_tools::headless::InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    let mut data = oxide_hour_tools::headless::load_game_data(&mut fs)?;
    let (lines, summary) = report(&mut fs, &mut data)?;
    match out {
        Some(path) => std::fs::write(path, lines)?,
        None => print!("{lines}"),
    }
    eprint!("{summary}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(text: &str) -> IniRefs {
        let mut r = IniRefs::default();
        r.scan("Data\\INI\\Test.ini", text.as_bytes());
        r
    }

    #[test]
    fn ini_references_resolve_against_definitions_case_sensitively() {
        let r = scan(
            "ParticleSystem SmokeSmall\n  SlaveSystem = None\nEnd\n\
             FXList FX_Boom\n  ParticleSystem\n    Name = SmokeSmall\n  End\n\
               FXListAtBonePos\n    FX = FX_Missing ; a comment\n  End\nEnd\n\
             Object Tank\n  Draw = W3DModelDraw ModuleTag_01\n\
                 ParticleSysBone = Exhaust01 smokesmall\n  End\n\
               Behavior = BoneFXUpdate ModuleTag_02\n\
                 PristineParticleSystem1 = Bone:Smoke01 OnlyOnce:No 0 0 PSys:NoSuchSmoke\n\
                 DamagedFXList1 = Bone:Fire01 OnlyOnce:No 0 0 FXList:FX_Boom\n  End\n\
               DeathFX = FX_Boom\n  FireFX = VETERAN FX_Gone\nEnd\n",
        );
        assert!(r.systems.contains(b"SmokeSmall".as_slice()));
        assert!(r.fx_lists.contains(b"FX_Boom".as_slice()));
        let found: Vec<_> = r
            .findings()
            .into_iter()
            .map(|f| format!("{} {} {} {}", f.kind, f.class, f.owner, f.name))
            .collect();
        assert_eq!(
            found,
            [
                "fxlist retail FX FX_Missing",
                "fxlist retail FireFX FX_Gone",
                "psys case ParticleSysBone smokesmall",
                "psys retail PristineParticleSystem1 NoSuchSmoke",
            ]
        );
    }

    #[test]
    fn a_sub_object_matches_by_full_name_or_after_the_period() {
        let names = vec![b"tank.turret".to_vec(), b"tank.barrel01".to_vec()];
        assert!(sub_object_named(&names, b"TURRET"));
        assert!(sub_object_named(&names, b"Tank.Barrel01"));
        assert!(!sub_object_named(&names, b"barrel"));
    }

    fn check(name: &str, fs: &mut FileSystem) {
        let mut data = oxide_hour_tools::headless::load_game_data(fs).expect("the game data");
        let (lines, summary) = report(fs, &mut data).expect("the sweep");
        println!("{name}:\n{summary}");
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/asset_sweep")
            .join(format!("{name}.txt"));
        if oxide_hour_core::env::var_os("OXIDE_HOUR_SWEEP_BLESS").is_some() {
            std::fs::write(&path, &lines).expect("the expected list");
            return;
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_default();
        let set = |s: &str| s.lines().map(str::to_owned).collect::<BTreeSet<_>>();
        let (want, got) = (set(&expected), set(&lines));
        let new: Vec<_> = got.difference(&want).collect();
        let fixed: Vec<_> = want.difference(&got).collect();
        assert!(
            new.is_empty() && fixed.is_empty(),
            "{name}: new findings {new:#?}; gone {fixed:#?} \
             (OXIDE_HOUR_SWEEP_BLESS=1 rewrites {})",
            path.display()
        );
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "the release suite sweeps the assets")]
    fn the_stock_asset_findings_are_the_known_ones() {
        let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
            return;
        };
        let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
        check("stock", &mut fs);
    }

    #[test]
    #[cfg_attr(debug_assertions, ignore = "the release suite sweeps the assets")]
    fn the_shockwave_asset_findings_are_the_known_ones() {
        let (Ok(paths), Some(root)) = (
            oxide_hour_tools::headless::InstallPaths::from_env(),
            oxide_hour_core::env::var_os("OXIDE_HOUR_SHOCKWAVE").filter(|v| !v.is_empty()),
        ) else {
            eprintln!("skipped: set OXIDE_HOUR_INSTALL and OXIDE_HOUR_SHOCKWAVE");
            return;
        };
        let profile = oxide_hour_formats::vfs::GameProfile::detect(root.into());
        let mut fs = paths
            .with_profile(profile)
            .open_file_system()
            .expect("ShockWave");
        check("shockwave", &mut fs);
    }
}
