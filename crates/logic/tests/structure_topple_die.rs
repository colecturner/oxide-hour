// `StructureToppleUpdate`'s die side: the die mux, the topple frame and
// burst delay draws, the direction away from the attacker with its random
// angle, the script engine's direction override, the delay-burst point at
// 90 percent of the average radius, the INITIAL OCL, and the `UpgradeDie`
// dispatch added alongside it.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DEATH_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine::ScriptEngine;
use iron_dunes_logic::structure_topple::{StructureTopple, StructureToppleState};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::upgrade::on_build_complete;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Armor
  Type = OBJECT
End
ObjectCreationList OCL_Initial
  CreateObject
    ObjectNames = SpawnInitial
  End
End
FXList FX_Start
End
FXList FX_Angle
End
Object SpawnInitial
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
    StructuralIntegrity = 0.75
    StructuralDecay = 1.0
    OCL = INITIAL OCL_Initial
    ToppleStartFX = FX_Start
    AngleFX = 20 FX_Angle
    CrushingWeaponName = ToppleCrush
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ToppleMuxBuilding
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StructureToppleUpdate ModuleTag_Topple
    DeathTypes = NONE +BURNED
    MinToppleDelay = 1000
    MaxToppleDelay = 1000
    MinToppleBurstDelay = 1500
    MaxToppleBurstDelay = 1500
    StructuralIntegrity = 0.75
    StructuralDecay = 1.0
    OCL = INITIAL OCL_Initial
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object UpgradeProducer
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Armor
  End
  Behavior = MaxHealthUpgrade ModuleTag_Health
    TriggeredBy = Upgrade_Armor
    AddMaxHealth = 50
    ChangeType = ADD_CURRENT_HEALTH_TOO
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object UpgradeDieUnit
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = UpgradeDie ModuleTag_UpgradeDie
    UpgradeToRemove = Upgrade_Armor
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

fn new_game() -> Game {
    let mut data = GameData::default();
    data.global_data.gravity = -1.0;
    data.init_upgrade_center();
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
        minefield: iron_dunes_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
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

fn spawned_at(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Vec<[f32; 3]> {
    let template = template(ctx, name);
    list.objects
        .iter()
        .filter(|o| o.id != iron_dunes_logic::object::INVALID_ID && o.template == template)
        .map(|o| o.position)
        .collect()
}

/// The die side: a NORMAL death with an attacker draws the topple frame and
/// burst interval, aims away from the attacker with the random spread,
/// puts the delay-burst point at 90 percent of the average radius, leaves
/// the integrity at its constructed zero, and runs INITIAL once.
#[test]
fn structure_topple_die_aims_and_runs_the_initial_phase() {
    with_game(|list, ctx, team| {
        let building = spawn(list, ctx, b"ToppleBuilding", team, [100.0, 0.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", team, [0.0, 0.0, 0.0]);
        assert_eq!(topple(list, building).building_height, 10.0);
        assert_eq!(topple(list, building).state, StructureToppleState::Standing);
        assert_eq!(
            list.objects[building]
                .modules
                .iter()
                .find(|m| matches!(m.state, ModuleState::StructureTopple(_)))
                .and_then(|m| m.update)
                .expect("the topple's update schedule")
                .next_call_frame(),
            iron_dunes_logic::update::UPDATE_SLEEP_FOREVER
        );

        let result = attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker)));
        assert!(
            !matches!(&result, Err(error) if error.kind() == std::io::ErrorKind::Unsupported),
            "StructureToppleUpdate::onDie must be ported, got {result:?}"
        );
        result.unwrap();

        let state = topple(list, building);
        assert_eq!(state.state, StructureToppleState::WaitingForToppleStart);
        assert_eq!(state.topple_frame, 30);
        assert_eq!(state.next_burst_frame, 45);
        assert_eq!(state.structural_integrity, 0.0);
        let [x, y] = state.topple_direction;
        assert!((x * x + y * y - 1.0).abs() < 1e-5, "unit direction");
        assert!(x > 0.0, "away from the attacker on the +x side");
        assert!(
            y.abs() <= (std::f32::consts::PI / 8.0).tan() * x + 1e-5,
            "within the +/- PI/8 random spread"
        );
        let angle = y.atan2(x);
        let expected = [100.0 + 13.5 * angle.cos(), 13.5 * angle.sin(), 0.0];
        for (actual, expected) in state.delay_burst_location.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1e-4,
                "delay burst at {expected}, got {actual}"
            );
        }
        assert_eq!(
            spawned_at(list, ctx, b"SpawnInitial"),
            vec![[100.0, 0.0, 0.0]]
        );
        assert_eq!(
            list.objects[building]
                .modules
                .iter()
                .find(|m| matches!(m.state, ModuleState::StructureTopple(_)))
                .and_then(|m| m.update)
                .expect("the topple's update schedule")
                .next_call_frame(),
            iron_dunes_logic::update::UPDATE_SLEEP_NONE
        );
    });
}

/// A die mux that excludes NORMAL leaves the module standing and makes no
/// INITIAL OCL; with no attacker the random direction is still a unit
/// vector and INITIAL still runs once.
#[test]
fn a_non_applicable_die_mux_does_nothing_and_a_missing_attacker_still_topples() {
    with_game(|list, ctx, team| {
        let mux_building = spawn(list, ctx, b"ToppleMuxBuilding", team, [60.0, 0.0, 0.0]);
        attempt_damage(list, ctx, mux_building, &lethal("NORMAL", None)).unwrap();
        assert_eq!(
            topple(list, mux_building).state,
            StructureToppleState::Standing
        );
        assert!(spawned_at(list, ctx, b"SpawnInitial").is_empty());

        let building = spawn(list, ctx, b"ToppleBuilding", team, [100.0, 0.0, 0.0]);
        attempt_damage(list, ctx, building, &lethal("NORMAL", None)).unwrap();
        let state = topple(list, building);
        assert_eq!(state.state, StructureToppleState::WaitingForToppleStart);
        let [x, y] = state.topple_direction;
        assert!(
            (x * x + y * y - 1.0).abs() < 1e-5,
            "the random direction is a unit vector, got ({x}, {y})"
        );
        assert_eq!(
            spawned_at(list, ctx, b"SpawnInitial"),
            vec![[100.0, 0.0, 0.0]]
        );
    });
}

/// A named building's script direction overrides the random angle after it
/// is drawn.
#[test]
fn a_script_topple_direction_replaces_the_random_one() {
    with_game(|list, ctx, team| {
        let building = spawn(list, ctx, b"ToppleBuilding", team, [100.0, 0.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", team, [0.0, 0.0, 0.0]);
        list.objects[building].name = b"ScriptedTower".to_vec();
        let mut engine = ScriptEngine::default();
        engine
            .topple_directions
            .insert(b"ScriptedTower".to_vec(), [0.0, 1.0, 0.0]);
        list.scripts = Some(Box::new(engine));

        attempt_damage(list, ctx, building, &lethal("NORMAL", Some(attacker))).unwrap();
        let [x, y] = topple(list, building).topple_direction;
        assert!(x.abs() < 1e-6, "the script direction has no x, got {x}");
        assert!(
            (y - 1.0).abs() < 1e-6,
            "the script direction has y 1, got {y}"
        );
    });
}

/// `Object::onDie` dispatches `UpgradeDie`: the producer that granted the
/// object upgrade loses it and its `MaxHealthUpgrade` may run again.
#[test]
fn death_dispatch_removes_the_producers_granted_upgrade() {
    with_game(|list, ctx, team| {
        let producer = spawn(list, ctx, b"UpgradeProducer", team, [100.0, 0.0, 0.0]);
        let unit = spawn(list, ctx, b"UpgradeDieUnit", team, [150.0, 0.0, 0.0]);
        list.objects[unit].producer = list.objects[producer].id;
        on_build_complete(list, producer, ctx).unwrap();

        let armor = ctx
            .upgrades
            .find(b"Upgrade_Armor", ctx.name_keys)
            .expect("Upgrade_Armor");
        let mask = iron_dunes_logic::upgrade::template_mask(armor);
        assert_ne!(list.objects[producer].upgrades_completed & mask, 0);
        assert!(list.objects[producer]
            .modules
            .iter()
            .filter_map(|m| m.upgrade.as_ref())
            .any(|u| u.executed));

        attempt_damage(list, ctx, unit, &lethal("NORMAL", None)).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, 0);
        assert!(list.objects[producer]
            .modules
            .iter()
            .filter_map(|m| m.upgrade.as_ref())
            .all(|u| !u.executed));
    });
}
