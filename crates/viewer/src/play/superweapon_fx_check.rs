//! The superweapons' own client calls, as a live game's client plays them:
//! a script-fired particle uplink cannon's ground hits, scorch marks and
//! launch flares, and a script-fired neutron missile's launch, ignition,
//! exhaust and ground blast with its scorch; and, through a game script's
//! world steps, an airborne helicopter's and jet's crash lists.

use super::draw_checks::loaders;
use super::{owner, snapshot};
use crate::fog::kind_bit;

use oxide_hour_data::module::ModuleData;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, OBJECT_STATUS_DESTROYED,
};
use oxide_hour_logic::special_power::do_special_power_at_location;
/// `NameKey`.
type NameKey = u32;
use oxide_hour_tools::headless::{
    run_skirmish, InstallPaths, ScenarioOptions, Seat, SkirmishOptions,
};

/// The frame the superweapons are placed, and the frame they fire.
const PLACE: u32 = 30;
const FIRE: u32 = 60;
/// The run stops here whatever happened.
const LAST_FRAME: u32 = 2_400;

/// The first behavior module data of the named template that `pick` takes.
fn module<'a, T>(
    ctx: &NewObjectContext<'a>,
    name: &[u8],
    pick: impl Fn(&'a ModuleData) -> Option<T>,
) -> T {
    let template = ctx.things.find_index(name).expect("the template");
    ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find_map(|n| pick(&ctx.things.module_data[n.data].data))
        .expect("the module")
}

#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted run")]
fn script_fired_superweapons_play_their_ground_and_launch_effects() {
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let mut loaders = loaders(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            seed: 11,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionAmerica".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionChina".into(),
            difficulty: Some(0),
        },
    };
    // What the run expects, from the data: the cannon's lists and scorch
    // radius, the missile's lists and its blast's scorch size.
    let mut expected: Option<(Vec<NameKey>, f32, f32)> = None;
    let mut placed = None;
    let mut missile_seen = false;
    let mut done = false;
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        snapshot(frame, &mut fs, &mut loaders, None, None, false);
        if now == PLACE {
            let ctx = &*frame.ctx;
            let uplink = module(ctx, b"AmericaParticleCannonUplink", |d| match d {
                ModuleData::ParticleUplinkCannonUpdate(d) => Some(d),
                _ => None,
            });
            let beam = ctx
                .things
                .find_index(&uplink.particle_beam_laser_name)
                .and_then(|t| crate::effects::laser_data(ctx, t))
                .expect("the orbital beam's laser")
                .1;
            let launch = module(ctx, b"NeutronMissile", |d| match d {
                ModuleData::NeutronMissileUpdate(d) => Some(d),
                _ => None,
            });
            let blast = module(ctx, b"NeutronMissile", |d| match d {
                ModuleData::NeutronMissileSlowDeath(d) => Some(d),
                _ => None,
            });
            let lists = [
                uplink.ground_hit_fx,
                uplink.beam_launch_fx,
                launch.launch_fx,
                launch.ignition_fx,
                blast.fx_list,
            ];
            assert!(
                lists.iter().all(Option::is_some),
                "the lists resolve: {lists:?}"
            );
            expected = Some((
                lists.into_iter().flatten().collect(),
                beam.outer_beam_width * 0.5 * uplink.scorch_mark_scalar,
                blast.scorch_size,
            ));
            // Beside the human's command center, aimed at the computer's.
            let (list, ctx) = (&*frame.list, &*frame.ctx);
            let centre = |player| {
                list.registered
                    .iter()
                    .map(|&i| &list.objects[i])
                    .find(|o| {
                        owner(ctx, o) == player
                            && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER")
                                != 0
                    })
                    .expect("a command center")
                    .position
            };
            let (ours, theirs) = (centre(frame.human), centre(frame.computer));
            let team = frame.ctx.players.players[frame.human].default_team;
            let mut spawn = |name: &[u8], dx: f32| {
                let template = frame.ctx.things.find_index(name).expect("the structure");
                let at = new_object(frame.list, frame.ctx, template, team, 0).expect("made");
                let pos = [ours[0] + dx, ours[1] + 150.0, ours[2]];
                set_position(frame.list, frame.ctx, at, pos).expect("placed");
                at
            };
            // Power for both, so neither is disabled as underpowered.
            for n in 0..4 {
                spawn(b"AmericaPowerPlant", -300.0 + 200.0 * n as f32);
            }
            let cannon = spawn(b"AmericaParticleCannonUplink", -150.0);
            let silo = spawn(b"ChinaNuclearMissileLauncher", 150.0);
            placed = Some((cannon, silo, theirs));
        }
        if now == FIRE {
            let (cannon, silo, target) = placed.expect("placed");
            for (at, power) in [
                (cannon, &b"SuperweaponParticleUplinkCannon"[..]),
                (silo, b"SuperweaponNeutronMissile"),
            ] {
                do_special_power_at_location(frame.list, frame.ctx, at, power, target)
                    .expect("fired");
            }
        }
        missile_seen |= frame.list.registered.iter().any(|&i| {
            let o = &frame.list.objects[i];
            o.status & OBJECT_STATUS_DESTROYED == 0
                && frame.ctx.things.templates[o.template].name == b"NeutronMissile"
        });
        if let Some((lists, uplink_radius, blast_radius)) = &expected {
            let effects = loaders.scene.effects();
            let scorched = |r: f32| {
                effects
                    .scorches
                    .marks
                    .iter()
                    .any(|m| (m.radius - r).abs() < 1e-3)
            };
            done = lists.iter().all(|k| effects.fx_log.contains(k))
                && scorched(*uplink_radius)
                && scorched(*blast_radius);
        }
        Ok(!done && now < LAST_FRAME)
    })
    .expect("the skirmish");
    assert!(missile_seen, "the silo launched its missile");
    let (lists, uplink_radius, blast_radius) = expected.expect("placed");
    let effects = loaders.scene.effects();
    let missing: Vec<&NameKey> = lists
        .iter()
        .filter(|k| !effects.fx_log.contains(k))
        .collect();
    let radii: Vec<f32> = effects.scorches.marks.iter().map(|m| m.radius).collect();
    assert!(
        done,
        "by frame {LAST_FRAME}: lists not played {missing:?}; scorch radii {radii:?} \
         (the cannon's {uplink_radius}, the blast's {blast_radius})"
    );
}

/// The world steps' kills: a Helix and a MiG placed in the air near the
/// human's base and killed there play every list of their slow deaths
/// (`HelicopterSlowDeathBehavior`'s blade, ground and blow-up lists,
/// `JetSlowDeathBehavior`'s initial, secondary, ground and blow-up ones).
#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted run")]
fn world_step_kills_play_the_aircraft_crash_lists() {
    use super::world_steps::{World, WorldStep};
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let mut loaders = loaders(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            seed: 11,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionChina".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionAmerica".into(),
            difficulty: Some(0),
        },
    };
    let mut world = World::default();
    let mut expected: Option<Vec<NameKey>> = None;
    let mut done = false;
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        let mut steps = Vec::new();
        if now == PLACE {
            let ctx = &*frame.ctx;
            let heli = module(ctx, b"ChinaVehicleHelix", |d| match d {
                ModuleData::HelicopterSlowDeath(d) => Some(d),
                _ => None,
            });
            let jet = module(ctx, b"ChinaJetMIG", |d| match d {
                ModuleData::JetSlowDeath(d) => Some(d),
                _ => None,
            });
            let lists = [
                heli.fx_blade,
                heli.fx_hit_ground,
                heli.fx_final_blow_up,
                jet.fx_initial_death,
                jet.fx_secondary,
                jet.fx_hit_ground,
                jet.fx_final_blow_up,
            ];
            assert!(
                lists.iter().all(Option::is_some),
                "the lists resolve: {lists:?}"
            );
            expected = Some(lists.into_iter().flatten().collect());
            let list = &*frame.list;
            let [x, y, _] = list
                .registered
                .iter()
                .map(|&i| &list.objects[i])
                .find(|o| {
                    owner(ctx, o) == frame.human
                        && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER") != 0
                })
                .expect("a command center")
                .position;
            for (label, template, dx) in [
                ("heli", "ChinaVehicleHelix", 150.0),
                ("jet", "ChinaJetMIG", -150.0),
            ] {
                steps.push(WorldStep::Place {
                    label: label.into(),
                    template: template.into(),
                    at: [x + dx, y + 300.0],
                    height: Some(120.0),
                    enemy: false,
                });
            }
        }
        if now == FIRE {
            for label in ["heli", "jet"] {
                steps.push(WorldStep::Kill {
                    label: label.into(),
                });
            }
        }
        for step in &steps {
            world.run(frame, step)?;
        }
        snapshot(frame, &mut fs, &mut loaders, None, None, false);
        if let Some(lists) = &expected {
            let log = &loaders.scene.effects().fx_log;
            done = lists.iter().all(|k| log.contains(k));
        }
        Ok(!done && now < LAST_FRAME)
    })
    .expect("the skirmish");
    let lists = expected.expect("placed");
    let log = &loaders.scene.effects().fx_log;
    let missing: Vec<&NameKey> = lists.iter().filter(|k| !log.contains(k)).collect();
    assert!(
        done,
        "by frame {LAST_FRAME}: crash lists not played {missing:?}"
    );
}

/// Every particle uplink cannon the game data holds (each general's in
/// ShockWave), placed beside the human's base: each charges up as a
/// player's does (charging, preparing, almost ready, ready) and fires when
/// ready, and one more fires at once by script (straight to firing).
/// Through every status its client beams (the connectors from the outer
/// nodes and the ground-to-orbit beam) stay on the dish. A connector or
/// fire bone the client did not find, or had not yet looked for, once
/// stood at the world origin, and the beams crossed the map to it.
#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the scripted run")]
fn every_uplink_cannons_beams_stay_on_its_dish() {
    use oxide_hour_logic::module::ModuleState;
    use oxide_hour_logic::special_power::UplinkStatus;
    /// Long enough for a fresh cannon's first charge (its power's reload)
    /// and one firing.
    const LAST: u32 = 12_000;
    let Ok(paths) = InstallPaths::from_env() else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = paths.open_file_system().expect("the game");
    let mut loaders = loaders(&mut fs);
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            seed: 11,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: "FactionAmerica".into(),
            difficulty: None,
        },
        computer: Seat {
            faction: "FactionChina".into(),
            difficulty: Some(0),
        },
    };
    // Each cannon: its index, name and power, and whether it has fired.
    let mut cannons: Vec<(usize, String, Vec<u8>, bool)> = Vec::new();
    let mut target = [0.0; 3];
    let mut beams_seen = 0usize;
    let mut statuses = std::collections::BTreeSet::new();
    let mut far: Vec<String> = Vec::new();
    run_skirmish(&paths, &options, |frame| {
        let now = frame.ctx.frame;
        snapshot(frame, &mut fs, &mut loaders, None, None, false);
        if now == PLACE {
            let (list, ctx) = (&*frame.list, &*frame.ctx);
            let centre = |player| {
                list.registered
                    .iter()
                    .map(|&i| &list.objects[i])
                    .find(|o| {
                        owner(ctx, o) == player
                            && ctx.things.templates[o.template].kind_of & kind_bit("COMMANDCENTER")
                                != 0
                    })
                    .expect("a command center")
                    .position
            };
            let ours = centre(frame.human);
            target = centre(frame.computer);
            let mut kinds: Vec<(usize, String, Vec<u8>)> = ctx
                .things
                .templates
                .iter()
                .enumerate()
                .filter_map(|(i, t)| {
                    t.behavior_modules
                        .iter()
                        .find_map(|n| match &ctx.things.module_data[n.data].data {
                            ModuleData::ParticleUplinkCannonUpdate(d) => d.special_power.clone(),
                            _ => None,
                        })
                        .map(|power| (i, String::from_utf8_lossy(&t.name).into_owned(), power))
                })
                .collect();
            assert!(!kinds.is_empty(), "the data has an uplink cannon");
            // One more of the first, fired at once.
            kinds.push(kinds[0].clone());
            let team = frame.ctx.players.players[frame.human].default_team;
            let plant = frame
                .ctx
                .things
                .find_index(b"AmericaPowerPlant")
                .expect("a power plant");
            // Power for every cannon, so none is disabled as underpowered.
            for n in 0..24 {
                let at = new_object(frame.list, frame.ctx, plant, team, 0).expect("made");
                let (row, col) = (n / 8, n % 8);
                let pos = [
                    ours[0] - 400.0 + 110.0 * col as f32,
                    ours[1] - 250.0 - 110.0 * row as f32,
                    ours[2],
                ];
                set_position(frame.list, frame.ctx, at, pos).expect("placed");
            }
            for (k, (template, name, power)) in kinds.into_iter().enumerate() {
                let at = new_object(frame.list, frame.ctx, template, team, 0).expect("made");
                let pos = [ours[0] - 450.0 + 300.0 * k as f32, ours[1] + 250.0, ours[2]];
                set_position(frame.list, frame.ctx, at, pos).expect("placed");
                cannons.push((at, name, power, false));
            }
        }
        // The last fires at once; the others when ready, as a player
        // would.
        let count = cannons.len();
        for (k, (at, _, power, fired)) in cannons.iter_mut().enumerate() {
            let status = frame.list.objects[*at]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    ModuleState::Uplink(u) => Some(u.status),
                    _ => None,
                });
            if let Some(s) = status {
                statuses.insert(format!("{s:?}"));
            }
            let fire = if k + 1 == count {
                now == FIRE
            } else {
                status == Some(UplinkStatus::ReadyToFire)
            };
            if fire && !*fired {
                do_special_power_at_location(frame.list, frame.ctx, *at, power, target)
                    .expect("fired");
                *fired = true;
            }
        }
        for (id, beams) in loaders.scene.effects().uplink_lasers() {
            let Some(index) = frame.list.find(id) else {
                continue;
            };
            let at = frame.list.objects[index].position;
            beams_seen += beams.len();
            for (s, e) in beams {
                for p in [s, e] {
                    if (p[0] - at[0]).hypot(p[1] - at[1]) > 250.0 && far.len() < 8 {
                        let name = String::from_utf8_lossy(
                            &frame.ctx.things.templates[frame.list.objects[index].template].name,
                        )
                        .into_owned();
                        far.push(format!("frame {now} {name}: {p:?} (cannon at {at:?})"));
                    }
                }
            }
        }
        let all_fired = !cannons.is_empty() && cannons.iter().all(|c| c.3);
        let finished = all_fired && statuses.contains("Packing") && now > FIRE + 1_200;
        Ok(now < LAST && !finished)
    })
    .expect("the skirmish");
    let unfired: Vec<&str> = cannons
        .iter()
        .filter(|c| !c.3)
        .map(|c| c.1.as_str())
        .collect();
    assert!(beams_seen > 0, "no uplink beams drawn");
    assert!(
        statuses.contains("AlmostReady") && statuses.contains("Firing"),
        "the cannons charged and fired: {statuses:?}"
    );
    assert!(far.is_empty(), "beam ends off the dish: {far:#?}");
    assert!(
        unfired.is_empty(),
        "never ready by frame {LAST}: {unfired:?}"
    );
}
