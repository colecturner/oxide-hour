// An ObjectRepulsorHelper: a damaged object that can be repulsed repulses
// others for two seconds.
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{self, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::SidesList;

/// `OBJECT_STATUS_REPULSOR`.
const REPULSOR: u128 = 1 << 9;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object Civilian
  VisionRange = 0
  KindOf = CAN_BE_REPULSED
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
";

fn hurt() -> DamageInfo {
    DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|name| *name == "UNRESISTABLE")
            .unwrap(),
        death_type: DEATH_NAMES
            .iter()
            .position(|name| *name == "NORMAL")
            .unwrap(),
        source: None,
        amount: 1.0,
        kill: false,
        status_type: 0,
    }
}

/// `Object::setStatus` wakes the repulsor helper two seconds after the
/// status is set, and `ObjectRepulsorHelper::update` clears it
/// (reference/ea-Object.cpp:978-994). A damaged ShockWave
/// ViralGasCloudSlave (CAN_BE_REPULSED) ran this update in oracle replay
/// s4-superweapon-vs-toxin, which moved the update heap's order.
#[test]
fn a_damaged_repulsable_object_stops_repulsing_two_seconds_later() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: true,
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let civilian = data.things.find_index(b"Civilian").unwrap();
    let civilian = new_object(&mut list, &mut ctx, civilian, None, 0).unwrap();
    list.objects[civilian].position = [100.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();
    for _ in 0..10 {
        frame::update_objects(&mut list, &mut ctx).unwrap();
    }
    let hurt_at = ctx.frame;
    body::attempt_damage(&mut list, &mut ctx, civilian, &hurt()).unwrap();
    assert_ne!(list.objects[civilian].status & REPULSOR, 0);
    // A second hit while it repulses does not push the end back.
    frame::update_objects(&mut list, &mut ctx).unwrap();
    body::attempt_damage(&mut list, &mut ctx, civilian, &hurt()).unwrap();
    while ctx.frame < hurt_at + 60 {
        assert_ne!(
            list.objects[civilian].status & REPULSOR,
            0,
            "frame {}",
            ctx.frame
        );
        frame::update_objects(&mut list, &mut ctx).unwrap();
    }
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[civilian].status & REPULSOR, 0);
}
