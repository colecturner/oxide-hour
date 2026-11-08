// `StructureCollapseUpdate`'s die and update lifecycle: the die mux, the
// INITIAL phase on death, the collapse-frame draw, the pause, the
// BURST/DELAY phases on the burst interval, the height integrated with
// gravity and CollapseDamping, the FINAL phase at the ground, the BoneFX
// stop and the final sleep. It also covers `InternetHackContain`, which has
// no `onDie` override and inherits `TransportContain`/`OpenContain`'s.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DEATH_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::bonefx::BoneFx;
use iron_dunes_logic::death::{StructureCollapse, StructureCollapseState};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::UPDATE_SLEEP_FOREVER;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
ObjectCreationList OCL_Burst
  CreateObject
    ObjectNames = SpawnBurst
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
Object SpawnInitial
  KindOf = INERT
End
Object SpawnBurst
  KindOf = INERT
End
Object SpawnFinal
  KindOf = INERT
End
Object SpawnBone
  KindOf = INERT
End
; 130 high: with the game's default gravity of -1 the fall takes 16
; updates, so it lasts past the 15-frame burst interval at frame 55 and
; reaches the ground on frame 56. Its 100 health is what the damage below
; removes.
Object CollapseTower
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureCollapseUpdate ModuleTag_Collapse
    MinCollapseDelay = 1000
    MaxCollapseDelay = 1000
    MinBurstDelay = 500
    MaxBurstDelay = 500
    BigBurstFrequency = 1
    CollapseDamping = 0.0
    OCL = INITIAL OCL_Initial
    OCL = BURST OCL_Burst
    OCL = FINAL OCL_Final
  End
  Behavior = BoneFXUpdate ModuleTag_BoneFX
    PristineFXList1 = Bone:Root OnlyOnce:No 100 100 FXList:FX_BonePuff
    PristineOCL1 = Bone:Root OnlyOnce:No 100 100 OCL:OCL_Bone
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 130
End
Object ShortCollapseTower
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureCollapseUpdate ModuleTag_Collapse
    MinCollapseDelay = 1000
    MaxCollapseDelay = 1000
    MinBurstDelay = 500
    MaxBurstDelay = 500
    BigBurstFrequency = 1
    CollapseDamping = 0.0
    OCL = INITIAL OCL_Initial
    OCL = BURST OCL_Burst
    OCL = FINAL OCL_Final
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 10
End
Object CollapseMuxTower
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureCollapseUpdate ModuleTag_Collapse
    DeathTypes = NONE
    MinCollapseDelay = 1000
    MaxCollapseDelay = 1000
    MinBurstDelay = 500
    MaxBurstDelay = 500
    BigBurstFrequency = 1
    CollapseDamping = 0.0
    OCL = INITIAL OCL_Initial
    OCL = BURST OCL_Burst
    OCL = FINAL OCL_Final
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 10
End
Object HackVan
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = InternetHackContain ModuleTag_Contain
    Slots = 1
  End
  Behavior = DestroyDie ModuleTag_Destroy
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Hacker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game for the objects above, with the game's gravity as given.
fn new_game(gravity: f32) -> Game {
    let mut data = GameData::default();
    data.global_data.gravity = gravity;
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

fn with_game<F>(gravity: f32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(gravity);
    let team = players.players[1].default_team.expect("a team");
    let mut list = ObjectList::default();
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
        terrain: None,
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

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

fn collapse_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::StructureCollapse(_)))
        .expect("a StructureCollapseUpdate")
}

fn collapse(list: &ObjectList, object: usize) -> &StructureCollapse {
    match &list.objects[object].modules[collapse_module(list, object)].state {
        ModuleState::StructureCollapse(state) => state,
        _ => unreachable!(),
    }
}

fn collapse_next_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::StructureCollapse(_)))
        .and_then(|m| m.update)
        .expect("the collapse's update schedule")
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

/// The number of live objects the named OCL made.
fn spawned(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = template(ctx, name);
    list.objects
        .iter()
        .filter(|o| o.id != iron_dunes_logic::object::INVALID_ID && o.template == template)
        .count()
}

fn run_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
}

/// The die side: INITIAL at death, the drawn collapse frame, then BURST on
/// the collapse frame and again on each burst interval, FINAL when the
/// height reaches the ground, the BoneFX stop and sleeping forever.
#[test]
fn structure_collapse_runs_initial_burst_and_final_phases() {
    with_game(-1.0, |list, ctx, team| {
        let tower = spawn(list, ctx, b"CollapseTower", team, [100.0, 100.0, 0.0]);
        run_to(list, ctx, 10);
        assert_eq!(ctx.frame, 10);
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 0);

        let result = attempt_damage(list, ctx, tower, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == std::io::ErrorKind::Unsupported),
            "StructureCollapseUpdate::onDie must be ported, got {result:?}"
        );
        result.unwrap();
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);
        assert_eq!(
            collapse(list, tower).state,
            StructureCollapseState::WaitingForCollapseStart
        );
        assert_eq!(collapse(list, tower).collapse_frame, 40);
        assert!(
            list.is_live(tower),
            "the collapse does not destroy the object"
        );
        assert_eq!(
            list.objects[tower].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
            0
        );

        let mut final_frame = None;
        let mut previous_height_above_ground = None;
        while ctx.frame < 200 {
            let frame = ctx.frame;
            update_objects(list, ctx).unwrap();
            if frame < 40 {
                continue;
            }
            if frame == 40 {
                assert_eq!(
                    spawned(list, ctx, b"SpawnBurst"),
                    1,
                    "the first BURST runs on the collapse frame"
                );
            }
            if frame == 55 {
                assert_eq!(
                    spawned(list, ctx, b"SpawnBurst"),
                    2,
                    "BigBurstFrequency 1 selects BURST again at frame 55"
                );
            }
            let state = collapse(list, tower);
            // The original reads the template's geometry (`getTemplateGeometryInfo`),
            // not the object's: death has already made the object's geometry rubble.
            let max_height = iron_dunes_logic::collide::max_height_above_position(
                &ctx.things.templates[list.objects[tower].template].geometry,
            );
            match state.state {
                StructureCollapseState::Collapsing => {
                    assert!(
                        state.current_height + max_height > 0.0,
                        "FINAL only after current height plus max height is at or below zero, frame {frame}"
                    );
                    previous_height_above_ground = Some(state.current_height + max_height);
                }
                StructureCollapseState::Done => {
                    assert_eq!(spawned(list, ctx, b"SpawnFinal"), 1, "FINAL runs once");
                    assert!(
                        state.current_height + max_height <= 0.0,
                        "FINAL on the frame the height reaches the ground"
                    );
                    assert!(
                        previous_height_above_ground.is_some_and(|height| height > 0.0),
                        "the previous frame was still above the ground"
                    );
                    final_frame = Some(frame);
                    break;
                }
                other => panic!("unexpected collapse state {other:?} at frame {frame}"),
            }
        }
        let final_frame = final_frame.expect("the collapse finishes");
        // The first falling update has a zero velocity, so the height after
        // n updates is -(n - 1) n / 2 under gravity -1.
        let (mut height, mut velocity, mut updates) = (0.0f32, 0.0f32, 0u32);
        let template_max_height = iron_dunes_logic::collide::max_height_above_position(
            &ctx.things.templates[list.objects[tower].template].geometry,
        );
        loop {
            height -= velocity;
            velocity -= ctx.minefield.gravity * (1.0 - 0.0);
            updates += 1;
            if height + template_max_height <= 0.0 {
                break;
            }
        }
        assert_eq!(final_frame, 40 + updates - 1);
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1, "INITIAL runs once");
        assert_eq!(spawned(list, ctx, b"SpawnFinal"), 1, "FINAL runs once");
        assert_eq!(collapse_next_frame(list, tower), UPDATE_SLEEP_FOREVER);
        let bone_fx = bone_fx(list, tower);
        assert_eq!(
            bone_fx.next_fx_frame,
            [-1; iron_dunes_data::module::BONE_FX_MAX_BONES]
        );
        assert_eq!(
            bone_fx.next_ocl_frame,
            [-1; iron_dunes_data::module::BONE_FX_MAX_BONES]
        );
        assert!(
            list.is_live(tower),
            "the collapse does not destroy the object"
        );
    });
}

/// `update`: each falling frame first subtracts the velocity from the
/// height, then adds gravity times one less the damping to the velocity.
/// The final frame is the first with height plus the template's max height
/// above position at or below zero, computed here rather than guessed.
#[test]
fn structure_collapse_height_follows_gravity_to_the_first_final_frame() {
    let gravity = -9.8f32;
    let damping = 0.0f32;
    let max_height = 10.0f32;
    with_game(gravity, |list, ctx, team| {
        let tower = spawn(list, ctx, b"ShortCollapseTower", team, [100.0, 100.0, 0.0]);
        run_to(list, ctx, 10);
        attempt_damage(list, ctx, tower, &lethal("NORMAL")).unwrap();
        assert_eq!(collapse(list, tower).collapse_frame, 40);

        let mut expected = Vec::new();
        let (mut height, mut velocity) = (0.0f32, 0.0f32);
        loop {
            height -= velocity;
            velocity -= gravity * (1.0 - damping);
            expected.push(height);
            if height + max_height <= 0.0 {
                break;
            }
        }
        assert!(
            expected
                .iter()
                .rev()
                .skip(1)
                .all(|&height| height + max_height > 0.0),
            "only the last expected height reaches the ground"
        );

        let mut actual = Vec::new();
        let mut final_frame = None;
        while ctx.frame < 200 {
            let frame = ctx.frame;
            update_objects(list, ctx).unwrap();
            if frame < 40 {
                continue;
            }
            let state = collapse(list, tower);
            match state.state {
                StructureCollapseState::Collapsing | StructureCollapseState::Done => {
                    actual.push(state.current_height);
                }
                other => panic!("unexpected collapse state {other:?} at frame {frame}"),
            }
            if state.state == StructureCollapseState::Done {
                final_frame = Some(frame);
                break;
            }
        }
        assert_eq!(actual, expected);
        let final_frame = final_frame.expect("the collapse finishes");
        assert_eq!(final_frame, 40 + expected.len() as u32 - 1);
        assert_eq!(spawned(list, ctx, b"SpawnFinal"), 1);
        assert_eq!(collapse_next_frame(list, tower), UPDATE_SLEEP_FOREVER);
    });
}

/// `InternetHackContain` has no `onDie` override in the original: it
/// inherits `TransportContain`'s (and `OpenContain`'s), so a dead container
/// kills or removes its rider and then `DestroyDie` destroys it.
#[test]
fn an_internet_hack_contain_dies_as_a_transport_contain() {
    with_game(-1.0, |list, ctx, team| {
        let van = spawn(list, ctx, b"HackVan", team, [100.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"Hacker", team, [120.0, 100.0, 0.0]);
        let contain = list.objects[van]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("an InternetHackContain");
        if let ModuleState::Transport(state) = &mut list.objects[van].modules[contain].state {
            state.contained.push(hacker);
        }
        list.objects[hacker].contained_by = Some(van);

        let result = attempt_damage(list, ctx, van, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == std::io::ErrorKind::Unsupported),
            "InternetHackContain inherits the transport onDie, got {result:?}"
        );
        result.unwrap();
        assert!(
            list.objects[hacker].effectively_dead,
            "the rider is killed or removed"
        );
        let contained = list.objects[van]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(state) => Some(state.contained.clone()),
                _ => None,
            })
            .expect("the container state");
        assert!(
            contained.is_empty(),
            "OpenContain::removeAllContained took the rider out"
        );

        update_objects(list, ctx).unwrap();
        assert!(
            !list.is_live(van),
            "the destroyed container leaves the list"
        );
    });
}

/// A non-applicable die mux does nothing, and a second death after the
/// collapse started is a no-op.
#[test]
fn a_non_applicable_die_mux_and_a_second_die_do_nothing() {
    with_game(-1.0, |list, ctx, team| {
        let mux_tower = spawn(list, ctx, b"CollapseMuxTower", team, [60.0, 100.0, 0.0]);
        attempt_damage(list, ctx, mux_tower, &lethal("NORMAL")).unwrap();
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 0);
        assert_eq!(
            collapse(list, mux_tower).state,
            StructureCollapseState::Standing
        );
        assert_eq!(collapse_next_frame(list, mux_tower), UPDATE_SLEEP_FOREVER);

        let tower = spawn(list, ctx, b"CollapseTower", team, [100.0, 100.0, 0.0]);
        run_to(list, ctx, 10);
        attempt_damage(list, ctx, tower, &lethal("NORMAL")).unwrap();
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);
        let collapse_frame = collapse(list, tower).collapse_frame;
        assert_eq!(collapse_frame, 40);

        attempt_damage(list, ctx, tower, &lethal("NORMAL")).unwrap();
        assert_eq!(spawned(list, ctx, b"SpawnInitial"), 1);
        assert_eq!(collapse(list, tower).collapse_frame, collapse_frame);
        assert_eq!(
            collapse(list, tower).state,
            StructureCollapseState::WaitingForCollapseStart
        );
        assert_eq!(collapse_next_frame(list, tower), 11);
    });
}
