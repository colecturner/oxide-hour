// `RepairDockUpdate` and the dock machine a ground vehicle runs at it: a
// player's `MSG_GET_REPAIRED` reaches any unit's `aiDoCommand`, not only a
// Chinook's, and `privateGetRepaired` docks it at the repair pad
// (ea-AIUpdate.cpp:2744-2745,3751-3760). Docked, the pad heals the missing
// health over its full-heal time and releases the unit at full health
// (reference/ea-RepairDockUpdate.cpp:90-158).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chinook::ai_get_repaired;
use iron_dunes_logic::body::{attempt_damage, health, max_health, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, DockStage, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object Truck
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Pad
  KindOf = STRUCTURE IMMOBILE REPAIR_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = RepairDockUpdate ModuleTag_Dock
    NumberApproachPositions = 1
    TimeForFullHeal = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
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
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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
        force_idle_frames: 0,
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
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    let team = ctx.players.players[1].default_team.unwrap();
    f(&mut list, &mut ctx, team);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_of(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn state_of(list: &ObjectList, object: usize) -> &AiStateId {
    &ai_of(list, object).machine.as_ref().unwrap().state
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// The order through `AIUpdateInterface::aiGetRepaired`, as a player gives
/// it.
fn order_repair(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, unit: usize, depot: usize) {
    ai_get_repaired(
        list,
        ctx,
        unit,
        ai_module(list, unit),
        list.objects[depot].id,
        CommandSource::Player,
    )
    .unwrap();
}

fn hurt(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, amount: f32) {
    attempt_damage(
        list,
        ctx,
        object,
        &DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount,
            kill: false,
            status_type: 0,
        },
    )
    .unwrap();
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frames: usize,
    mut done: impl FnMut(&ObjectList) -> bool,
) {
    for _ in 0..frames {
        if done(list) {
            return;
        }
        frame(list, ctx);
    }
    assert!(done(list), "{frames} frames were not enough");
}

/// The dock sub-state the unit is in, if it is docking.
fn dock_stage(list: &ObjectList, object: usize) -> Option<DockStage> {
    match state_of(list, object) {
        AiStateId::Dock(state) => Some(state.stage),
        _ => None,
    }
}

#[test]
fn a_hurt_vehicle_docks_at_a_repair_pad_and_heals_over_its_full_heal_time() {
    with_game(|list, ctx, team| {
        let pad = spawn(list, ctx, b"Pad", team, [300.0, 300.0, 0.0]);
        let truck = spawn(list, ctx, b"Truck", team, [150.0, 150.0, 0.0]);
        hurt(list, ctx, truck, 40.0);
        assert_eq!(health(&list.objects[truck]), 60.0);

        order_repair(list, ctx, truck, pad);
        assert_eq!(dock_stage(list, truck), Some(DockStage::Approach));

        run_until(list, ctx, 1200, |list| {
            dock_stage(list, truck) == Some(DockStage::ProcessDock)
        });
        assert_eq!(health(&list.objects[truck]), 60.0);
        // The first action fixes the rate, the 40 missing over 1000 ms (30
        // frames), and heals by it.
        frame(list, ctx);
        let rate = (100.0f32 - 60.0) / 30.0;
        assert_eq!(health(&list.objects[truck]), 60.0 + rate);

        run_until(list, ctx, 60, |list| dock_stage(list, truck).is_none());
        assert_eq!(
            health(&list.objects[truck]),
            max_health(&list.objects[truck])
        );
    });
}
