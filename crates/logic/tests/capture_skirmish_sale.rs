// `Object::onCapture`'s retail tail: when a skirmish AI player captures a
// faction structure it hands it to `BuildAssistant::sellObject`. The sale is
// asynchronous, keeps the structure until the countdown finishes, and leaves a
// human capture, a non-faction structure or a non-structure alone. See
// reference/ea-Object.cpp:4561-4566, reference/ea-BuildAssistant.cpp:176-291
// and :1499-1603, and reference/ea-Player.cpp:1188.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::capture::set_team;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{AiKind, NewGameContext, PlayerList};
use iron_dunes_logic::properties::OBJECT_STATUS_SCRIPT_UNSELLABLE;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object FactionStructure
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  BuildCost = 1000
  RefundValue = 250
  VisionRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 10
End
Object PowerPlant
  KindOf = STRUCTURE IMMOBILE FS_POWER
  BuildCost = 800
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 10
End
Object PowerFactory
  KindOf = STRUCTURE IMMOBILE FS_POWER FS_FACTORY
  BuildCost = 1000
  RefundValue = 250
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 10
End
Object PlainStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 1000
  VisionRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 10
End
Object Vehicle
  KindOf = VEHICLE
  BuildCost = 300
  VisionRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
";

const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// A game with the neutral player, a human, and a skirmish computer. The
/// sides are named so the players can be found after `new_game`.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, [usize; 2]),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Skirmish", false)] {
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
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let human = players
        .players
        .iter()
        .position(|p| p.name == b"Human")
        .expect("the human player");
    let skirmish = players
        .players
        .iter()
        .position(|p| p.name == b"Skirmish")
        .expect("the skirmish player");
    assert_eq!(players.players[human].ai, None);
    assert_eq!(
        players.players[skirmish].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Skirmish)
    );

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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, [human, skirmish]);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

#[test]
fn a_skirmish_capture_of_a_faction_structure_starts_an_asynchronous_sale() {
    with_game(|list, ctx, [human, skirmish]| {
        let human_team = team(ctx, human);
        let skirmish_team = team(ctx, skirmish);
        let structure = spawn(
            list,
            ctx,
            b"FactionStructure",
            human_team,
            [300.0, 300.0, 0.0],
        );
        let id = list.objects[structure].id;

        // Let the partition record the old owner's look and value, so the
        // capture's `handlePartitionCellMaintenance` has something to undo
        // and redo for the new owner.
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[structure].sightings.value.for_whom, 1 << human);
        assert_eq!(
            list.objects[structure].construction_percent,
            CONSTRUCTION_COMPLETE
        );

        list.objects[structure].script_status |= OBJECT_STATUS_SCRIPT_UNSELLABLE;
        ctx.players.players[skirmish].money = 5_000;

        set_team(list, ctx, structure, skirmish_team).unwrap();

        // `Object::onCapture` clears the script's unsellable bit and redoes
        // the partition records for the new owner before it sells.
        assert_eq!(
            list.objects[structure].script_status & OBJECT_STATUS_SCRIPT_UNSELLABLE,
            0
        );
        assert_eq!(
            list.objects[structure].sightings.value.for_whom,
            1 << skirmish
        );

        // `BuildAssistant::sellObject` starts the sale but does not finish it
        // on the capture frame.
        assert_eq!(list.sell_list.len(), 1);
        assert_eq!(list.sell_list[0].id, id);
        assert_eq!(list.sell_list[0].sell_frame, 0);
        assert_eq!(list.objects[structure].construction_percent, 99.9);
        assert_eq!(
            list.objects[structure].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
            OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE
        );
        assert_eq!(list.find(id), Some(structure));
        assert_eq!(ctx.players.players[skirmish].money, 5_000);

        // 45 frames of scaffold first, so the first decrement is the 46th
        // sale update; the structure is still present throughout.
        for _ in 0..45 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(list.objects[structure].construction_percent, 99.9);
        assert_eq!(list.find(id), Some(structure));
        assert_eq!(list.sell_list.len(), 1);

        update_objects(list, ctx).unwrap();
        assert_eq!(
            list.objects[structure].construction_percent,
            99.9 - 100.0 / 90.0
        );
        assert_eq!(list.find(id), Some(structure));
        assert_eq!(list.sell_list.len(), 1);

        // 133 more decrements leave it just above -50 and still alive.
        for _ in 0..133 {
            update_objects(list, ctx).unwrap();
        }
        assert!(list.objects[structure].construction_percent > -50.0);
        assert_eq!(list.find(id), Some(structure));
        assert_eq!(list.sell_list.len(), 1);
        assert_eq!(ctx.players.players[skirmish].money, 5_000);

        // The 135th decrement crosses -50: the refund is paid and the
        // structure is destroyed. `RefundValue = 250`, and sale money is not
        // scored.
        update_objects(list, ctx).unwrap();
        assert_eq!(list.find(id), None);
        assert!(list.sell_list.is_empty());
        assert_eq!(ctx.players.players[skirmish].money, 5_250);
        assert_eq!(ctx.players.players[skirmish].money_earned, 0);
    });
}

#[test]
fn a_human_capture_of_a_faction_structure_does_not_start_a_sale() {
    with_game(|list, ctx, [human, skirmish]| {
        let structure = spawn(
            list,
            ctx,
            b"FactionStructure",
            team(ctx, skirmish),
            [300.0, 300.0, 0.0],
        );
        let id = list.objects[structure].id;

        // A human has no AI at all, `Player::isSkirmishAIPlayer`'s `<none>`
        // case.
        set_team(list, ctx, structure, team(ctx, human)).unwrap();

        assert!(list.sell_list.is_empty());
        assert_eq!(
            list.objects[structure].construction_percent,
            CONSTRUCTION_COMPLETE
        );
        assert_eq!(
            list.objects[structure].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
            0
        );

        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert!(list.sell_list.is_empty());
        assert_eq!(list.find(id), Some(structure));
        assert_eq!(
            list.objects[structure].construction_percent,
            CONSTRUCTION_COMPLETE
        );
    });
}

#[test]
fn a_skirmish_capture_of_a_non_faction_structure_does_not_start_a_sale() {
    with_game(|list, ctx, [human, skirmish]| {
        let structure = spawn(
            list,
            ctx,
            b"PlainStructure",
            team(ctx, human),
            [300.0, 300.0, 0.0],
        );
        let id = list.objects[structure].id;

        set_team(list, ctx, structure, team(ctx, skirmish)).unwrap();

        assert!(list.sell_list.is_empty());
        assert_eq!(
            list.objects[structure].construction_percent,
            CONSTRUCTION_COMPLETE
        );
        assert_eq!(
            list.objects[structure].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
            0
        );
        assert_eq!(list.find(id), Some(structure));
    });
}

#[test]
fn a_skirmish_capture_of_an_fs_power_structure_does_not_start_a_sale() {
    with_game(|list, ctx, [human, skirmish]| {
        let structure = spawn(
            list,
            ctx,
            b"PowerPlant",
            team(ctx, human),
            [300.0, 300.0, 0.0],
        );
        let id = list.objects[structure].id;

        set_team(list, ctx, structure, team(ctx, skirmish)).unwrap();

        // `KINDOFMASK_FS` omits `FS_POWER`, so retail does not sell it on
        // capture even though it is an `FS_` kind.
        assert!(list.sell_list.is_empty());
        assert_eq!(
            list.objects[structure].construction_percent,
            CONSTRUCTION_COMPLETE
        );
        assert_eq!(
            list.objects[structure].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
            0
        );

        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert!(list.sell_list.is_empty());
        assert_eq!(list.find(id), Some(structure));
        assert_eq!(
            list.objects[structure].construction_percent,
            CONSTRUCTION_COMPLETE
        );
    });
}

#[test]
fn a_power_structure_with_another_faction_kind_still_starts_a_sale() {
    with_game(|list, ctx, [human, skirmish]| {
        let structure = spawn(
            list,
            ctx,
            b"PowerFactory",
            team(ctx, human),
            [300.0, 300.0, 0.0],
        );
        let id = list.objects[structure].id;

        set_team(list, ctx, structure, team(ctx, skirmish)).unwrap();

        // `FS_POWER` is excluded, but `FS_FACTORY` puts the object in
        // `KINDOFMASK_FS`; a blanket power exclusion would be wrong.
        assert_eq!(list.sell_list.len(), 1);
        assert_eq!(list.sell_list[0].id, id);
        assert_eq!(list.objects[structure].construction_percent, 99.9);
        assert_eq!(
            list.objects[structure].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
            OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE
        );
    });
}

#[test]
fn a_skirmish_capture_of_a_non_structure_does_not_start_a_sale() {
    with_game(|list, ctx, [human, skirmish]| {
        let vehicle = spawn(list, ctx, b"Vehicle", team(ctx, human), [300.0, 300.0, 0.0]);
        let id = list.objects[vehicle].id;

        set_team(list, ctx, vehicle, team(ctx, skirmish)).unwrap();

        assert!(list.sell_list.is_empty());
        assert_eq!(
            list.objects[vehicle].construction_percent,
            CONSTRUCTION_COMPLETE
        );
        assert_eq!(
            list.objects[vehicle].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
            0
        );
        assert_eq!(list.find(id), Some(vehicle));
    });
}

/// `Object::setTeam` gives an object joining a dead player's team to the
/// neutral player instead (`Object.cpp:830-839`): scripts recruiting the
/// sinking wrecks of a defeated computer into a new team leave them neutral.
#[test]
fn joining_a_dead_players_team_makes_the_object_neutral() {
    with_game(|list, ctx, [human, skirmish]| {
        let vehicle = spawn(list, ctx, b"Vehicle", team(ctx, human), [300.0, 300.0, 0.0]);
        ctx.players.players[skirmish].is_player_dead = true;

        set_team(list, ctx, vehicle, team(ctx, skirmish)).unwrap();

        let neutral = ctx.players.players[0].default_team.unwrap();
        assert_eq!(list.objects[vehicle].team, neutral);
        assert!(ctx.teams.teams[neutral].members.contains(&vehicle));
        assert!(!ctx.teams.teams[team(ctx, skirmish)]
            .members
            .contains(&vehicle));
    });
}
