// The object list frees a chunk of slots once every object in it is gone
// (`object_slots`): a long game deletes hundreds of thousands of objects,
// and a deleted object's slot is never reused. The freed slots read as a
// removed object, the slots still in use keep their objects, and the list
// walks only the slots in use.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::game_logic::{place_map_objects, PlacementOptions};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::map_object::MapObject;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
Object Soldier
  KindOf = INFANTRY
  Geometry = CYLINDER
  GeometryMajorRadius = 3.0
  GeometryHeight = 8.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
";

/// Build a small flat map with the given map objects, through the real INI
/// and map-object placement path, and hand the live list to `f`.
fn with_map<F>(objects: &[(&str, [f32; 3])], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    dict.set(
        keys.name_to_key(b"playerName"),
        DictValue::AsciiString(Vec::new()),
    );
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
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
        width: 20,
        height: 20,
        data: vec![16; 400],
        boundaries: vec![(19, 19)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.roads = Some(&data.roads);
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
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
    let mut map_objects: Vec<MapObject> = objects
        .iter()
        .map(|&(name, location)| MapObject {
            location,
            name: name.into(),
            angle: 0.0,
            flags: 0,
            properties: Dict::default(),
            runtime_flags: 0,
        })
        .collect();
    let options = PlacementOptions {
        use_trees: false,
        force_fluff_to_prop: true,
    };
    place_map_objects(&mut map_objects, &mut list, &mut ctx, options).unwrap();
    f(&mut list, &mut ctx);
}

/// 150 soldiers along the map, in creation order.
fn soldiers() -> Vec<(&'static str, [f32; 3])> {
    (0..150)
        .map(|i| {
            (
                "Soldier",
                [
                    10.0 + (i % 15) as f32 * 10.0,
                    10.0 + (i / 15) as f32 * 10.0,
                    0.0,
                ],
            )
        })
        .collect()
}

fn destroy(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    slots: impl Iterator<Item = usize>,
) {
    for slot in slots {
        destroy_object(list, ctx, slot).unwrap();
    }
    process_destroy_list(list, ctx).unwrap();
}

#[test]
fn a_chunk_whose_objects_are_all_gone_is_freed() {
    with_map(&soldiers(), |list, ctx| {
        assert_eq!(list.objects.len(), 150);
        let survivor = list.objects[64].id;
        // All but one of the first chunk: it stays.
        destroy(list, ctx, 0..63);
        assert!(list.objects.holds(0));
        assert!(!list.is_live(10));
        // The last of it: the chunk goes, and its slots read as removed.
        destroy(list, ctx, 63..64);
        assert!(!list.objects.holds(0));
        for slot in 0..64 {
            let o = &list.objects[slot];
            assert_eq!(o.id, INVALID_ID);
            assert!(o.modules.is_empty() && o.body.is_none() && o.contained_by.is_none());
            assert!(!list.is_live(slot));
        }
        // The next chunk keeps its objects, and they are found by ID.
        assert!(list.objects.holds(64));
        assert_eq!(list.find(survivor), Some(64));
        assert!(list.is_live(64));
        // Walks see only the slots in use, in index order.
        assert_eq!(list.slot_list(), (64..150).collect::<Vec<_>>());
        // The last, partial chunk is never freed while it can still grow.
        destroy(list, ctx, 128..150);
        assert!(list.objects.holds(149));
        assert_eq!(list.objects[149].id, INVALID_ID);
        // A write to a freed slot changes nothing a read sees: retail has
        // no object there to write to.
        let status = list.objects[6].script_status;
        list.objects[5].script_status = status ^ 7;
        assert!(!list.objects.holds(5));
        assert_eq!(list.objects[5].script_status, status);
        assert!(!list.is_live(5));
    });
}

#[test]
fn two_slots_at_once_in_one_chunk_or_two() {
    with_map(&soldiers(), |list, _ctx| {
        let ids = [3, 40, 100].map(|slot| list.objects[slot].id);
        let (a, b) = list.objects.pair_mut(40, 3);
        assert_eq!((a.id, b.id), (ids[1], ids[0]));
        let (a, b) = list.objects.pair_mut(3, 100);
        assert_eq!((a.id, b.id), (ids[0], ids[2]));
        let (a, b) = list.objects.pair_mut(100, 40);
        assert_eq!((a.id, b.id), (ids[2], ids[1]));
    });
}
