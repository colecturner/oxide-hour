// `GameLogic::friend_awakenUpdateModule` returns at once when the module is
// `m_curUpdateModule`, the one whose update the sleepy loop is running
// (`reference/ea-GameLogic.cpp:2989-2993`; retail 0x4ba3ba-0x4ba3c5 in the
// rng build). Its update's return value alone decides its sleep. Applying the
// wake would move it down from the front of the heap, where the loop then
// writes its new frame without rebalancing it, so other modules with the same
// frame come out in another order (12-11-35: an AutoHealBehavior healing a
// mine that then damages itself, from frame 27256).
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::NewGameContext;
use iron_dunes_logic::player::PlayerList;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::Phase;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object Keeper
  Behavior = FloatUpdate ModuleTag_01
  End
End
";

#[test]
fn a_module_cannot_set_its_own_wake_frame_during_its_update() {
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
    let keeper = data.things.find_index(b"Keeper").unwrap();
    for _ in 0..6 {
        new_object(&mut list, &mut ctx, keeper, None, 0).unwrap();
    }
    let now = 1;
    let heap_before = list.sleepy_updates.heap.clone();
    let at = heap_before[0];
    let schedule = |list: &ObjectList| list.objects[at.object].modules[at.module].update.unwrap();
    let before = schedule(&list);
    assert_eq!((before.next_call_frame(), before.index_in_logic), (now, 0));

    // During its own update the wake is ignored: same frame, same place.
    list.sleepy_updates.current = Some(at);
    list.sleepy_updates
        .set_wake_frame(&mut list.objects, at, now, 100, Phase::Normal);
    assert_eq!(schedule(&list), before);
    assert_eq!(list.sleepy_updates.heap, heap_before);

    // Another module's wake still applies, as does this one's once its
    // update is over.
    let other = heap_before[1];
    list.sleepy_updates
        .set_wake_frame(&mut list.objects, other, now, 100, Phase::Normal);
    let other_update = list.objects[other.object].modules[other.module]
        .update
        .unwrap();
    assert_eq!(other_update.next_call_frame(), now + 100);
    list.sleepy_updates.current = None;
    list.sleepy_updates
        .set_wake_frame(&mut list.objects, at, now, 100, Phase::Normal);
    assert_eq!(schedule(&list).next_call_frame(), now + 100);
    assert_ne!(schedule(&list).index_in_logic, 0);
}
