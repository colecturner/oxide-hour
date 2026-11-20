// `StealthUpdate` changes the stealth bits through `Object::setStatus` and
// `clearStatus` (`reference/ea-StealthUpdate.cpp:222-230, 685-686, 759-807`),
// and `setStatus` redoes the partition looks of an object with a
// `ShroudRevealToAllRange` whenever `STEALTHED`, `DETECTED` or `DISGUISED`
// change (`reference/ea-Object.cpp:996-1004`). The old look's undo waits in
// the unlook persistence queue, so the cell is counted twice until then
// (a stealthed Scud Storm in replay 15-07-24, frame 15777).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::stealth::receive_grant;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object StealthSilo
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 100
  ShroudClearingRange = 100
  ShroudRevealToAllRange = 60
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object PlainSilo
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 100
  ShroudClearingRange = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.global_data.partition_cell_size = 40.0;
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
    f(&mut list, &mut ctx, human);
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

fn stealth_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
        .expect("a stealth module")
}

fn stealthed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & iron_dunes_logic::death::status_bit("STEALTHED") != 0
}

/// The silo's cell and the first player its own look is for, after the
/// first partition update has made it look where it stands.
fn looked(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, silo: usize) -> (usize, usize) {
    partition::update(list, ctx).unwrap();
    let (x, y) = list.partition.world_to_cell(100.0, 100.0);
    let cell = list.partition.cell_at(x, y).expect("the silo's cell");
    let mask = list.objects[silo].sightings.look.for_whom;
    let player = (0..16)
        .find(|&p| mask & (1 << p) != 0)
        .expect("the silo looks for someone");
    assert_eq!(list.partition.cells[cell].shroud[player].current, -1);
    (cell, player)
}

#[test]
fn stealthing_a_reveal_to_all_object_relooks() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let silo = spawn(list, ctx, b"StealthSilo", team, [100.0, 100.0, 0.0]);
        let (cell, player) = looked(list, ctx, silo);
        let queued = list.partition.pending_undo_shroud_reveals.len();

        // The stealth update sets `STEALTHED`: the silo looks again and its
        // old look (and its reveal to all) wait for the persistence.
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert!(stealthed(list, silo));
        assert_eq!(list.partition.cells[cell].shroud[player].current, -2);
        assert_eq!(list.partition.pending_undo_shroud_reveals.len(), queued + 2);

        // A grant turned off clears it again: one more look.
        let module = stealth_module(list, silo);
        receive_grant(list, ctx, silo, module, false, 0).unwrap();
        assert!(!stealthed(list, silo));
        assert_eq!(list.partition.cells[cell].shroud[player].current, -3);

        // The queued undos are taken back once the persistence runs out.
        ctx.frame += list.partition.unlook_persist_duration + 1;
        partition::update(list, ctx).unwrap();
        assert_eq!(list.partition.pending_undo_shroud_reveals.len(), queued);
        assert_eq!(list.partition.cells[cell].shroud[player].current, -1);
    });
}

#[test]
fn stealthing_without_a_reveal_to_all_range_keeps_the_look() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let silo = spawn(list, ctx, b"PlainSilo", team, [100.0, 100.0, 0.0]);
        let (cell, player) = looked(list, ctx, silo);
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert!(stealthed(list, silo));
        assert_eq!(list.partition.cells[cell].shroud[player].current, -1);
    });
}
