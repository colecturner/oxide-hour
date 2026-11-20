// `StructureToppleUpdate`'s falling update: the pause before the fall and
// its delay bursts, the acceleration and structural-integrity decay, the
// accumulated angle and its X/Y rotations, the crushing weapon's 25-unit
// damage lines below PI/6, the FINAL phase, the BoneFX stop, the flat Z
// orientation and sleeping forever.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::art::Matrix3D;
use oxide_hour_logic::body::{self, attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::bonefx::BoneFx;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine::ScriptEngine;
use oxide_hour_logic::structure_topple::{StructureTopple, StructureToppleState};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
ObjectCreationList OCL_Initial
  CreateObject
    ObjectNames = SpawnInitial
  End
End
ObjectCreationList OCL_Delay
  CreateObject
    ObjectNames = SpawnDelay
  End
End
ObjectCreationList OCL_Final
  CreateObject
    ObjectNames = SpawnFinal
  End
End
ObjectCreationList OCL_Bone
  CreateObject
    ObjectNames = SpawnBone
  End
End
FXList FX_BonePuff
End
Weapon ToppleCrush
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 2.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  AttackRange = 1000.0
  WeaponSpeed = 99999.0
  ClipSize = 1
  RadiusDamageAffects = ALLIES ENEMIES NEUTRALS
End
Object SpawnInitial
  KindOf = INERT
End
Object SpawnDelay
  KindOf = INERT
End
Object SpawnFinal
  KindOf = INERT
End
Object SpawnBone
  KindOf = INERT
End
Object Attacker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object ToppleVictim
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
; 50 by 50: with an upright building and a topple direction on +x,
; facingWidth is 25, so a damage line has shots at i = -25 and i = 0 and an
; edge shot at +25. The victim below sits on that edge.
Object ToppleBuilding
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureToppleUpdate ModuleTag_Topple
    MinToppleDelay = 1000
    MaxToppleDelay = 1000
    MinToppleBurstDelay = 1500
    MaxToppleBurstDelay = 1500
    StructuralIntegrity = 0.5
    StructuralDecay = 0.5
    CrushingWeaponName = ToppleCrush
    OCL = INITIAL OCL_Initial
    OCL = DELAY OCL_Delay
    OCL = FINAL OCL_Final
  End
  Geometry = BOX
  GeometryMajorRadius = 50
  GeometryMinorRadius = 50
  GeometryHeight = 10
End
; No crushing weapon, so only the FINAL phase at PI/2 runs; its BoneFX
; timer is far enough away never to fire before the stop.
Object FinalToppleBuilding
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureToppleUpdate ModuleTag_Topple
    MinToppleDelay = 1000
    MaxToppleDelay = 1000
    MinToppleBurstDelay = 1500
    MaxToppleBurstDelay = 1500
    StructuralIntegrity = 0.0
    StructuralDecay = 1.0
    OCL = INITIAL OCL_Initial
    OCL = FINAL OCL_Final
  End
  Behavior = BoneFXUpdate ModuleTag_BoneFX
    PristineFXList1 = Bone:Root OnlyOnce:No 100000 100000 FXList:FX_BonePuff
    PristineOCL1 = Bone:Root OnlyOnce:No 100000 100000 OCL:OCL_Bone
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let team = players.players[1].default_team.expect("a team");
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    f(&mut list, &mut ctx, team);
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

fn lethal(death: &str, source: Option<usize>) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == death)
            .expect("a death type"),
        source,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

fn topple_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::StructureTopple(_)))
        .expect("a StructureToppleUpdate")
}

fn topple(list: &ObjectList, object: usize) -> &StructureTopple {
    match &list.objects[object].modules[topple_module(list, object)].state {
        ModuleState::StructureTopple(state) => state,
        _ => unreachable!(),
    }
}

fn topple_next_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object].modules[topple_module(list, object)]
        .update
        .expect("the topple's update schedule")
        .next_call_frame()
}

fn bone_fx(list: &ObjectList, object: usize) -> &BoneFx {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::BoneFx(state) => Some(state),
            _ => None,
        })
        .expect("a BoneFXUpdate")
}

fn spawned(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = template(ctx, name);
    list.objects
        .iter()
        .filter(|o| o.id != oxide_hour_logic::object::INVALID_ID && o.template == template)
        .count()
}

/// An update through the real object lifecycle; a missing dispatch or an
/// unported sub-case is an error, not silently skipped.
fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let result = update_objects(list, ctx);
    if let Err(error) = &result {
        assert_ne!(
            error.kind(),
            std::io::ErrorKind::Unsupported,
            "StructureToppleUpdate::update must be ported, got {error}"
        );
    }
    result.unwrap();
}

fn run_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        step(list, ctx);
    }
}

/// A named building's script direction overrides the random one after it
/// is drawn, giving the tests exact directions.
fn script_direction(list: &mut ObjectList, building: usize, direction: [f32; 3]) {
    list.objects[building].name = b"ScriptedTopple".to_vec();
    let mut engine = ScriptEngine::default();
    engine
        .topple_directions
        .insert(b"ScriptedTopple".to_vec(), direction);
    list.scripts = Some(Box::new(engine));
}

fn assert_matrix_close(actual: &[[f32; 3]; 3], expected: &Matrix3D) {
    for (i, row) in actual.iter().enumerate() {
        for (j, value) in row.iter().enumerate() {
            assert!(
                (value - expected.0[i][j]).abs() < 1e-5,
                "rotation[{i}][{j}] = {value}, expected {}",
                expected.0[i][j]
            );
        }
    }
}

/// The fall waits in `WaitingForToppleStart` through the drawn topple
/// frame, then accelerates and pre-rotates about X and Y by the velocity
/// times the direction. The delay burst runs on its interval.
#[test]
fn a_structure_waits_for_its_topple_frame_then_rotates_as_it_falls() {
    with_game(|list, ctx, team| {
        let building = spawn(list, ctx, b"ToppleBuilding", team, [100.0, 0.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", team, [0.0, 0.0, 0.0]);
        script_direction(list, building, [1.0, 0.0, 0.0]);
        attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker))).unwrap();

        let state = topple(list, building);
        assert_eq!(state.state, StructureToppleState::WaitingForToppleStart);
        assert_eq!(state.topple_frame, 30);
        assert_eq!(state.next_burst_frame, 45);
        assert_eq!(state.structural_integrity, 0.0, "the constructor's value");
        assert_eq!(state.accumulated_angle, 0.001);

        run_to(list, ctx, 30);
        assert_eq!(ctx.frame, 30);
        assert_eq!(
            topple(list, building).state,
            StructureToppleState::WaitingForToppleStart,
            "still waiting on the frame before the drawn one"
        );
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);
        assert_eq!(spawned(list, ctx, b"SpawnDelay"), 0);

        let acceleration = 0.02 * (0.001f32.sin() * (1.0 - 0.5));
        let velocity = acceleration;
        let angle = 0.001 + velocity;
        step(list, ctx);
        assert_eq!(ctx.frame, 31);
        let state = topple(list, building);
        assert_eq!(state.state, StructureToppleState::Toppling);
        assert!(
            (state.topple_velocity - velocity).abs() < 1e-7,
            "first velocity {}, expected {velocity}",
            state.topple_velocity
        );
        assert!(
            (state.accumulated_angle - angle).abs() < 1e-7,
            "first angle {}, expected {angle}",
            state.accumulated_angle
        );
        assert!(
            (state.structural_integrity - 0.25).abs() < 1e-7,
            "the integrity decays by 0.5 on the first falling frame, got {}",
            state.structural_integrity
        );
        let mut expected = Matrix3D::IDENTITY;
        expected.pre_rotate_x(-velocity * 0.0);
        expected.pre_rotate_y(velocity * 1.0);
        let rotation = list.objects[building]
            .rotation
            .expect("the toppling transform");
        assert_matrix_close(&rotation, &expected);

        let before = state.accumulated_angle;
        step(list, ctx);
        assert!(
            topple(list, building).accumulated_angle > before,
            "the fall accumulates angle every frame"
        );

        run_to(list, ctx, 45);
        assert_eq!(ctx.frame, 45);
        assert_eq!(
            spawned(list, ctx, b"SpawnDelay"),
            0,
            "the delay burst is not due before frame 45"
        );
        step(list, ctx);
        assert_eq!(
            spawned(list, ctx, b"SpawnDelay"),
            1,
            "the delay burst is due on frame 45"
        );
        assert_eq!(
            topple(list, building).next_burst_frame,
            90,
            "the next burst is one MinToppleBurstDelay later"
        );
    });
}

/// The crushing weapon fires only once the building is within PI/6 of the
/// ground, and its damage line reaches a victim on the ground at the edge
/// of the building. Before that no damage is dealt.
#[test]
fn crushing_damage_starts_at_the_theta_ceiling_and_hits_the_damage_line() {
    with_game(|list, ctx, team| {
        let building = spawn(list, ctx, b"ToppleBuilding", team, [100.0, 50.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", team, [0.0, 50.0, 0.0]);
        // With the topple on +x, a j = 0 line's shots are at
        // (100 + facingWidth * sin 0, 50 + facingWidth * cos 0) for
        // i = -25, 0 and the edge +25: (100, 25), (100, 50) and (100, 75).
        let victim = spawn(list, ctx, b"ToppleVictim", team, [100.0, 75.0, 0.0]);
        let other = spawn(list, ctx, b"ToppleVictim", team, [100.0, 25.0, 0.0]);
        script_direction(list, building, [1.0, 0.0, 0.0]);
        attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker))).unwrap();
        assert_eq!(body::health(&list.objects[victim]), 100.0);
        assert_eq!(body::health(&list.objects[other]), 100.0);

        let mut crossed = false;
        for _ in 0..800 {
            let was_toppling = topple(list, building).state == StructureToppleState::Toppling;
            let before_angle = topple(list, building).accumulated_angle;
            let before_health = body::health(&list.objects[victim]);
            step(list, ctx);
            let state = topple(list, building);
            if !was_toppling {
                assert_eq!(
                    body::health(&list.objects[victim]),
                    100.0,
                    "no crushing damage while waiting"
                );
                assert_eq!(body::health(&list.objects[other]), 100.0);
                continue;
            }
            if before_angle < std::f32::consts::PI / 3.0
                && state.accumulated_angle >= std::f32::consts::PI / 3.0
            {
                assert_eq!(
                    before_health, 100.0,
                    "the frame before the ceiling is crossed deals no damage"
                );
                assert_eq!(
                    body::health(&list.objects[victim]),
                    90.0,
                    "the first damage line below PI/6 deals the weapon's 10 at +25"
                );
                assert_eq!(
                    body::health(&list.objects[other]),
                    90.0,
                    "the same line deals its 10 at the -25 shot 25 units away"
                );
                // The original's doDamageLine also runs the FINAL OCLs for
                // each line's flying debris: one j = 0 line and the always
                // fired last line at maxDistance.
                assert_eq!(
                    spawned(list, ctx, b"SpawnFinal"),
                    2,
                    "FINAL debris OCLs run once per damage line"
                );
                crossed = true;
            } else if state.accumulated_angle < std::f32::consts::PI / 3.0 {
                assert_eq!(
                    body::health(&list.objects[victim]),
                    100.0,
                    "theta is still above PI/6, so no damage, frame {}",
                    ctx.frame
                );
                assert_eq!(body::health(&list.objects[other]), 100.0);
            }
            if crossed {
                break;
            }
        }
        assert!(crossed, "the fall crosses the PI/6 ceiling");
        assert!(
            (topple(list, building).accumulated_angle - std::f32::consts::PI / 3.0).abs() < 0.05,
            "the crossing is near the ceiling"
        );

        let mut done = false;
        for _ in 0..800 {
            step(list, ctx);
            if topple(list, building).state == StructureToppleState::Done {
                done = true;
                break;
            }
            assert_eq!(
                body::health(&list.objects[victim]),
                90.0,
                "only the first damage line reaches this victim"
            );
            assert_eq!(body::health(&list.objects[other]), 90.0);
        }
        assert!(done, "the fall finishes");
        assert_eq!(body::health(&list.objects[victim]), 90.0);
        assert_eq!(body::health(&list.objects[other]), 90.0);
        assert!(
            spawned(list, ctx, b"SpawnFinal") >= 3,
            "the crushing lines' debris OCLs ran, then the FINAL one at PI/2"
        );
        assert_eq!(
            topple_next_frame(list, building),
            UPDATE_SLEEP_FOREVER,
            "a done topple sleeps forever"
        );
    });
}

/// At PI/2 the FINAL phase runs exactly once (there is no crushing weapon
/// to run the per-line debris OCLs), the fall flattens immediately as in
/// the original's same-update `WaitingForDone` test, the BoneFX timers are
/// stopped, the rubble lies upright at the fall's Z angle, and the module
/// sleeps forever.
#[test]
fn the_final_phase_stops_bone_fx_and_flattens_the_rubble() {
    with_game(|list, ctx, team| {
        let building = spawn(list, ctx, b"FinalToppleBuilding", team, [100.0, 0.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", team, [0.0, 0.0, 0.0]);
        script_direction(list, building, [0.0, 1.0, 0.0]);
        attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker))).unwrap();
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);

        run_to(list, ctx, 2);
        assert!(
            bone_fx(list, building).next_fx_frame[0] > 0,
            "BoneFX initialized its pristine timer"
        );
        assert!(
            bone_fx(list, building).next_ocl_frame[0] > 0,
            "BoneFX initialized its pristine OCL timer"
        );

        let mut done = false;
        for _ in 0..1000 {
            let was_toppling = topple(list, building).state == StructureToppleState::Toppling;
            step(list, ctx);
            let state = topple(list, building);
            if state.state == StructureToppleState::Done {
                assert!(
                    was_toppling,
                    "the original completes on the same update that reaches PI/2"
                );
                assert_eq!(
                    state.accumulated_angle,
                    std::f32::consts::PI / 2.0,
                    "the accumulated angle is clamped"
                );
                done = true;
                break;
            }
            assert_ne!(
                state.state,
                StructureToppleState::WaitingForDone,
                "the original never observes a separate done-delay frame"
            );
        }
        assert!(done, "the fall finishes");
        assert_eq!(spawned(list, ctx, b"SpawnFinal"), 1, "FINAL runs once");
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1, "INITIAL runs once");
        assert_eq!(spawned(list, ctx, b"SpawnDelay"), 0, "no DELAY OCL is due");
        assert_eq!(
            bone_fx(list, building).next_fx_frame,
            [-1; oxide_hour_data::module::BONE_FX_MAX_BONES]
        );
        assert_eq!(
            bone_fx(list, building).next_ocl_frame,
            [-1; oxide_hour_data::module::BONE_FX_MAX_BONES]
        );
        assert_eq!(topple_next_frame(list, building), UPDATE_SLEEP_FOREVER);

        let rotation = list.objects[building]
            .rotation
            .expect("the flattened transform");
        assert!(
            rotation[2][0].abs() < 1e-5
                && rotation[2][1].abs() < 1e-5
                && (rotation[2][2] - 1.0).abs() < 1e-5,
            "the rubble stands upright, got {rotation:?}"
        );
        let z = f64::from(rotation[1][0]).atan2(f64::from(rotation[0][0])) as f32;
        assert!(
            (z - std::f32::consts::PI / 2.0).abs() < 1e-4,
            "the final Z rotation is the fall direction, got {z}"
        );
        assert_eq!(list.objects[building].position, [100.0, 0.0, 0.0]);
    });
}

/// A second death after the module has started is a no-op: it neither
/// restarts the wait nor runs INITIAL again.
#[test]
fn a_second_die_after_the_fall_started_is_a_no_op() {
    with_game(|list, ctx, team| {
        let building = spawn(list, ctx, b"ToppleBuilding", team, [100.0, 0.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", team, [0.0, 0.0, 0.0]);
        script_direction(list, building, [1.0, 0.0, 0.0]);
        attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker))).unwrap();
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);

        run_to(list, ctx, 35);
        assert_eq!(topple(list, building).state, StructureToppleState::Toppling);
        let topple_frame = topple(list, building).topple_frame;
        let next_burst_frame = topple(list, building).next_burst_frame;
        let angle = topple(list, building).accumulated_angle;

        attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker))).unwrap();
        let state = topple(list, building);
        assert_eq!(state.state, StructureToppleState::Toppling);
        assert_eq!(state.topple_frame, topple_frame);
        assert_eq!(state.next_burst_frame, next_burst_frame);
        assert_eq!(state.accumulated_angle, angle);
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);
    });
}
