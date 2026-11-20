// GameLogic::destroyObject and processDestroyList.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::NewGameContext;
use iron_dunes_logic::player::PlayerList;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object Crate
  Behavior = HeightDieUpdate ModuleTag_01
    TargetHeight = 1
  End
  Behavior = FloatUpdate ModuleTag_02
  End
End
Object Keeper
  Behavior = FloatUpdate ModuleTag_01
  End
End
";

#[test]
fn a_destroyed_object_stays_until_the_end_of_the_frame() {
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
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let crate_template = data.things.find_index(b"Crate").unwrap();
    let keeper_template = data.things.find_index(b"Keeper").unwrap();
    let doomed = new_object(&mut list, &mut ctx, crate_template, None, 0).unwrap();
    let kept = new_object(&mut list, &mut ctx, keeper_template, None, 0).unwrap();
    let team = list.objects[doomed].team;
    let (doomed_id, kept_id) = (list.objects[doomed].id, list.objects[kept].id);
    let in_heap = |list: &ObjectList, object| {
        let heap = &list.sleepy_updates.heap;
        heap.iter().filter(|at| at.object == object).count()
    };
    let doomed_updates = in_heap(&list, doomed);
    let kept_updates = in_heap(&list, kept);
    assert!(doomed_updates > 0 && kept_updates > 0);
    assert_eq!(list.registered.len(), 2);

    // Flagged, it is still found and still updates, and once only joins
    // the list.
    destroy_object(&mut list, &mut ctx, doomed).unwrap();
    destroy_object(&mut list, &mut ctx, doomed).unwrap();
    assert_ne!(list.objects[doomed].status & OBJECT_STATUS_DESTROYED, 0);
    assert_eq!(list.objects_to_destroy, [doomed]);
    assert_eq!(list.find(doomed_id), Some(doomed));
    assert_eq!(in_heap(&list, doomed), doomed_updates);

    // At the end of the frame it is gone from everything, the others keeping
    // their places.
    process_destroy_list(&mut list, &mut ctx).unwrap();
    assert!(list.objects_to_destroy.is_empty());
    assert_eq!(list.find(doomed_id), None);
    assert!(!list.is_live(doomed));
    assert_eq!(list.find(kept_id), Some(kept));
    assert!(list.is_live(kept));
    assert_eq!(list.registered, [kept]);
    assert_eq!(list.iter_list().count(), 1);
    assert_eq!(ctx.teams.teams[team].members, [kept]);
    assert_eq!(list.sleepy_updates.heap.len(), kept_updates);
    assert_eq!(in_heap(&list, kept), kept_updates);
    // The modules kept know where they are in the heap.
    for (i, at) in list.sleepy_updates.heap.iter().enumerate() {
        let update = list.objects[at.object].modules[at.module].update;
        assert_eq!(update.expect("an update").index_in_logic, i as i32);
    }
}
