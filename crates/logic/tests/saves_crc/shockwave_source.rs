// A projectile-delivered weapon's shockwave pushes from the impact point,
// not the launcher: `WeaponTemplate::dealDamageInternal` takes its
// `damageDirection` before it replaces the projectile source with its
// launcher (reference/ea-Weapon.cpp:1413-1414,1452,1488). The direction is
// also taken before the damage is dealt, so a victim its own death moves is
// still pushed from where it stood.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Weapon ShockGun
  AttackRange = 300.0
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 30.0
  SecondaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 60.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = ShockShell
  RadiusDamageAffects = ENEMIES
  ShockWaveAmount = 100.0
  ShockWaveRadius = 50.0
  ShockWaveTaperOff = 0.0
End
Object ShockShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    FirstHeight = 20.0
    SecondHeight = 20.0
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Attacker
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY ShockGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object FlungTarget
  KindOf = VEHICLE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = SlowDeathBehavior ModuleTag_Death
    DestructionDelay = 3000
    FlingForce = 0.001
    FlingPitch = 45
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Hive
  KindOf = STRUCTURE IMMOBILE
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:0 Y:0 Z:0
    NaturalRallyPoint = X:10 Y:0 Z:0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 100000
    InitialBurst = 1
    SpawnTemplateName = HiveSlave
  End
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
    PropagateDamageTypesToSlavesWhenExisting = NONE +EXPLOSION
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
Object HiveSlave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 5.0
End
Object Target
  KindOf = VEHICLE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI")
}

fn health(list: &ObjectList, object: usize) -> f32 {
    body::health(&list.objects[object])
}

#[test]
fn a_projectile_detonation_pushes_upward_from_the_impact_point() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        // The target is the shell's destination; it is `IMMOBILE` so the
        // projectile-victim contact does not add a collision force to the
        // physics acceleration the test reads.
        let target = spawn(list, ctx, b"Target", theirs, [300.0, 100.0, 0.0]);
        // The launcher is well outside the shockwave radius: a direction
        // taken from it would taper the push away entirely.
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            attacker,
            ai_module(list, attacker),
            target,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let shell_template = template(ctx, b"ShockShell");
        let mut placed = false;
        let mut detonated = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if !placed {
                let shell = list.objects.iter().position(|o| {
                    o.id != iron_dunes_logic::object::INVALID_ID && o.template == shell_template
                });
                let last = shell.and_then(|shell| {
                    list.objects[shell]
                        .modules
                        .iter()
                        .find_map(|m| match &m.state {
                            ModuleState::DumbProjectile(d) => d.flight_path.last().copied(),
                            _ => None,
                        })
                });
                // Put the target exactly on the shell's last flight point:
                // the Bezier endpoint it detonates at is a few f32 rounding
                // steps off the requested position, and the original's zero
                // direction only becomes (0, 0, 1) when they coincide.
                if let Some(last) = last {
                    set_position(list, ctx, target, last).unwrap();
                    placed = true;
                }
            }
            if health(list, target) < 1000.0 {
                detonated = true;
                break;
            }
        }
        assert!(placed, "the shell was launched");
        assert!(detonated, "the shell detonated on its target");

        let module = physics_module(list, target);
        let ModuleState::Physics(physics) = &list.objects[target].modules[module].state else {
            unreachable!("a physics module")
        };
        // `Object::attemptDamage`: the zero vector becomes (0, 0, 1), the
        // distance inside the radius is 1/50, and the taper is that times
        // (1 - taperOff) = 0.02, so the force is 100 * 0.98 straight up over
        // the mass of 1 and a zero shock resistance.
        assert_eq!(physics.accel[0], 0.0, "no push away from the firer");
        assert_eq!(physics.accel[1], 0.0, "no push away from the firer");
        assert!(
            (physics.accel[2] - 98.0).abs() < 1e-3,
            "the full upward push from the impact point, got {}",
            physics.accel[2]
        );
        // It flails (`ea-Object.cpp:1858`), which a contain's
        // `monitorConditionChanges` sees.
        let flailing = iron_dunes_logic::art::condition_bit("STUNNED_FLAILING");
        assert_ne!(list.objects[target].module_conditions & flailing, 0);

        // Only the shockwave direction comes from the projectile: the
        // damage still belongs to the launcher for the AI's benefit.
        let last_source = list.objects[target]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ActiveBody(body) => Some(body.last_damage_source),
                _ => None,
            });
        assert_eq!(
            last_source,
            Some(list.objects[attacker].id),
            "the launcher remains the damage's source"
        );
    });
}

/// `Object::attemptDamage`'s shock wave from a vector, as retail computes
/// it: `Coord3D::normalize`, then `scale`, then the upward force.
fn shock_force(vector: [f32; 3], amount: f32, radius: f32, taper_off: f32) -> [f32; 3] {
    let len = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    let distance = (len / radius).min(1.0);
    let magnitude = amount * (1.0 - distance * (1.0 - taper_off));
    let direction = vector.map(|v| v / len);
    let force = direction.map(|d| d * magnitude);
    let up = ((force[2] * force[2] + force[1] * force[1]) + force[0] * force[0]).sqrt();
    [force[0], force[1], up]
}

/// `WeaponTemplate::dealDamageInternal` fills `m_shockWaveVector` before it
/// calls `attemptDamage` (`reference/ea-Weapon.cpp:1410-1453`), and
/// `Object::attemptDamage` applies the shock wave after the body has taken
/// the damage (`reference/ea-Object.cpp:1819-1860`). A victim the damage
/// kills has by then been lifted by its slow death's fling
/// (`MIN_ALTITUDE`), but it is pushed along the vector from where it stood.
/// Retail 00-41-30 frame 16930: two Mini-Gunners killed by a fuel air bomb
/// were pushed as from a height of 8.75, not the 9.75 their deaths left
/// them at.
#[test]
fn the_push_is_measured_before_the_damage_moves_the_victim() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let target = spawn(list, ctx, b"FlungTarget", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            attacker,
            ai_module(list, attacker),
            target,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let shell_template = template(ctx, b"ShockShell");
        let mut impact = None;
        let mut detonated = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if impact.is_none() {
                let shell = list.objects.iter().position(|o| {
                    o.id != iron_dunes_logic::object::INVALID_ID && o.template == shell_template
                });
                impact = shell.and_then(|shell| {
                    list.objects[shell]
                        .modules
                        .iter()
                        .find_map(|m| match &m.state {
                            ModuleState::DumbProjectile(d) => d.flight_path.last().copied(),
                            _ => None,
                        })
                });
                // Ten to the side of where the shell will burst, on the
                // ground, inside the damage radius.
                if let Some(at) = impact {
                    set_position(list, ctx, target, [at[0], at[1] + 10.0, 0.0]).unwrap();
                }
            }
            if health(list, target) < 1.0 {
                detonated = true;
                break;
            }
        }
        let impact = impact.expect("the shell was launched");
        assert!(detonated, "the shell killed its target");
        assert_eq!(
            list.objects[target].position[2], 1.0,
            "the fling lifted the body"
        );

        let module = physics_module(list, target);
        let ModuleState::Physics(physics) = &list.objects[target].modules[module].state else {
            unreachable!("a physics module")
        };
        let before = shock_force([0.0, 10.0, 0.0 - impact[2]], 100.0, 50.0, 0.0);
        let after = shock_force([0.0, 10.0, 1.0 - impact[2]], 100.0, 50.0, 0.0);
        assert!(
            (before[1] - after[1]).abs() > 0.1,
            "the two orders differ: {before:?} {after:?}"
        );
        // The fling itself adds a thousandth at most.
        assert!(
            (physics.accel[1] - before[1]).abs() < 0.01,
            "pushed from where it stood: {:?}, expected {before:?} (after the lift {after:?})",
            physics.accel
        );
    });
}

/// `HiveStructureBody::attemptDamage` hands a propagated hit to its slave
/// through `slave->attemptDamage(damageInfo)`, which is
/// `Object::attemptDamage`: the slave's body takes the damage and then the
/// damage info's shock wave, the one measured to the hive, pushes the
/// slave (`HiveStructureBody.cpp` attemptDamage, `Object.cpp:1911-1951`).
/// ShockWave crafted a4: a nuke's shock wave on a Stinger site woke its
/// nearest Stinger soldier's physics at 20924.
#[test]
fn a_hive_slave_given_the_damage_takes_the_hive_shock_wave() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let hive = spawn(list, ctx, b"Hive", theirs, [300.0, 100.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let slave_template = template(ctx, b"HiveSlave");
        let slave = list
            .objects
            .iter()
            .position(|o| {
                o.id != iron_dunes_logic::object::INVALID_ID && o.template == slave_template
            })
            .expect("the hive made its slave");
        // Outside the weapon's damage radius: only the hive's hit reaches it.
        set_position(list, ctx, slave, [300.0, 200.0, 0.0]).unwrap();
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            attacker,
            ai_module(list, attacker),
            hive,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let shell_template = template(ctx, b"ShockShell");
        let mut placed = false;
        let mut hit = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if !placed {
                let shell = list.objects.iter().position(|o| {
                    o.id != iron_dunes_logic::object::INVALID_ID && o.template == shell_template
                });
                let last = shell.and_then(|shell| {
                    list.objects[shell]
                        .modules
                        .iter()
                        .find_map(|m| match &m.state {
                            ModuleState::DumbProjectile(d) => d.flight_path.last().copied(),
                            _ => None,
                        })
                });
                // The hive on the shell's path.
                if let Some(last) = last {
                    set_position(list, ctx, hive, last).unwrap();
                    placed = true;
                }
            }
            if health(list, slave) < 1000.0 {
                hit = true;
                break;
            }
        }
        assert!(placed, "the shell was launched");
        assert!(hit, "the hive passed the hit to its slave");
        assert_eq!(health(list, hive), 1000.0, "the hive took none of it");

        let accel = |object: usize| {
            let module = physics_module(list, object);
            let ModuleState::Physics(physics) = &list.objects[object].modules[module].state else {
                unreachable!("a physics module")
            };
            physics.accel
        };
        // Pushed along the hive's vector, as the hive itself is (both have a
        // mass of 1), not along one from the burst to the slave 100 away,
        // which the radius would taper to nothing.
        let pushed = accel(slave);
        assert!(pushed[2] > 1.0, "the slave was pushed: {pushed:?}");
        assert_eq!(pushed, accel(hive), "the hive's push");
        let flailing = iron_dunes_logic::art::condition_bit("STUNNED_FLAILING");
        assert_ne!(list.objects[slave].module_conditions & flailing, 0);
    });
}
