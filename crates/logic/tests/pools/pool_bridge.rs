// `BridgeBehavior::onDie`'s `handleObjectsOnBridgeOnDie`: a bridge that goes
// down moves what stood on its deck to the ground layer and lets it fall. The
// "above terrain" test is `Object::isAboveTerrain`, measured against the
// object's own layer (the deck), not the ground below the bridge; a ground
// measurement would skip everything standing on the bridge.
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo, BODY_RUBBLE};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_layer, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::physics::{self, Physics};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
Object Deck
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = BridgeBehavior ModuleTag_Bridge
  End
  Geometry = BOX
  GeometryMajorRadius = 100.0
  GeometryMinorRadius = 20.0
End
Object Stand
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5.0
  GeometryMinorRadius = 5.0
  GeometryHeight = 5.0
End
Bridge Deck
End
";

fn physics_state(list: &ObjectList, object: usize) -> &Physics {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a PhysicsBehavior");
    let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
        unreachable!("a PhysicsBehavior");
    };
    p
}

fn with_game<F>(bridge_template: &[u8], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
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
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    // `onBodyDamageStateChange` resolves its effects through the bridge
    // template; the deck killed below has one.
    terrain.roads = Some(&data.roads);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    // A level deck at z = 1, blocking the ground under it.
    list.bridges.push(Bridge::new(
        bridge_template.to_vec(),
        BridgeInfo {
            from: [200.0, 205.0, 1.0],
            to: [400.0, 205.0, 1.0],
            bridge_width: 40.0,
            from_left: [200.0, 225.0, 1.0],
            from_right: [200.0, 185.0, 1.0],
            to_left: [400.0, 225.0, 1.0],
            to_right: [400.0, 185.0, 1.0],
        },
    ));
    let deck = list.pathfinder.add_bridge(0);
    list.bridges[0].layer = deck;
    assert_ne!(deck, LAYER_GROUND);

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
    f(&mut list, &mut ctx);
}

#[test]
fn a_bridge_going_down_puts_what_stood_on_it_on_the_ground_to_fall() {
    with_game(b"Deck", |list, ctx| {
        let deck = list.bridges[0].layer;
        let deck_template = ctx.things.find_index(b"Deck").expect("the deck template");
        let stand_template = ctx.things.find_index(b"Stand").expect("the stand template");

        let bridge = new_object(list, ctx, deck_template, None, 0).unwrap();
        set_position(list, ctx, bridge, [300.0, 205.0, 1.0]).unwrap();
        list.bridges[0].object = Some(list.objects[bridge].id);

        // Standing on the deck, under it, beside it, and well above it (a
        // hovering unit whose layer is still the deck's).
        let on_deck = new_object(list, ctx, stand_template, None, 0).unwrap();
        set_position(list, ctx, on_deck, [300.0, 205.0, 1.0]).unwrap();
        set_layer(list, ctx, on_deck, deck).unwrap();
        let under_deck = new_object(list, ctx, stand_template, None, 0).unwrap();
        set_position(list, ctx, under_deck, [300.0, 205.0, 0.0]).unwrap();
        let beside_deck = new_object(list, ctx, stand_template, None, 0).unwrap();
        set_position(list, ctx, beside_deck, [310.0, 160.0, 1.0]).unwrap();
        set_layer(list, ctx, beside_deck, deck).unwrap();
        let above_deck = new_object(list, ctx, stand_template, None, 0).unwrap();
        set_position(list, ctx, above_deck, [300.0, 205.0, 50.0]).unwrap();
        set_layer(list, ctx, above_deck, deck).unwrap();
        for other in [under_deck, beside_deck, above_deck] {
            assert_eq!(physics_state(list, other).flags & physics::ALLOW_TO_FALL, 0);
        }
        // The partition cells the previous frame left, so the room scan sees
        // the objects where they are before this frame damages the deck.
        partition::update(list, ctx).unwrap();

        attempt_damage(
            list,
            ctx,
            bridge,
            &DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 1000.0,
                kill: true,
                status_type: 0,
            },
        )
        .unwrap();

        // The deck's damage state killed the unit standing on it; the dying
        // bridge then moved it to the ground layer and let it fall. A plain
        // ground check for "above terrain" would have skipped it, leaving it
        // on the destroyed deck.
        assert_eq!(list.bridges[0].cur_damage_state, BODY_RUBBLE);
        assert!(list.objects[on_deck].effectively_dead);
        assert_eq!(list.objects[on_deck].layer, LAYER_GROUND);
        assert_ne!(
            physics_state(list, on_deck).flags & physics::ALLOW_TO_FALL,
            0
        );
        // Nothing on the ground under the deck, beside the deck, or above
        // it is on the bridge and none of them moves.
        assert!(!list.objects[under_deck].effectively_dead);
        assert_eq!(list.objects[under_deck].layer, LAYER_GROUND);
        assert_eq!(
            physics_state(list, under_deck).flags & physics::ALLOW_TO_FALL,
            0
        );
        assert!(!list.objects[beside_deck].effectively_dead);
        assert_eq!(list.objects[beside_deck].layer, deck);
        assert_eq!(
            physics_state(list, beside_deck).flags & physics::ALLOW_TO_FALL,
            0
        );
        assert!(!list.objects[above_deck].effectively_dead);
        assert_eq!(list.objects[above_deck].layer, deck);
        assert_eq!(
            physics_state(list, above_deck).flags & physics::ALLOW_TO_FALL,
            0
        );
    });
}

#[test]
fn a_bridge_with_no_road_template_still_drops_what_stood_on_it() {
    // `resolveFX` leaves `m_fxResolved` false when the bridge names no road
    // template, so `onBodyDamageStateChange` does not run the damage-state
    // pass and does not kill what stands on the deck. The unit is still alive
    // when `onDie` runs, and `handleObjectsOnBridgeOnDie` alone moves it.
    with_game(b"PlainDeck", |list, ctx| {
        let deck = list.bridges[0].layer;
        let deck_template = ctx.things.find_index(b"Deck").expect("the deck template");
        let stand_template = ctx.things.find_index(b"Stand").expect("the stand template");

        let bridge = new_object(list, ctx, deck_template, None, 0).unwrap();
        set_position(list, ctx, bridge, [300.0, 205.0, 1.0]).unwrap();
        list.bridges[0].object = Some(list.objects[bridge].id);
        let on_deck = new_object(list, ctx, stand_template, None, 0).unwrap();
        set_position(list, ctx, on_deck, [300.0, 205.0, 1.0]).unwrap();
        set_layer(list, ctx, on_deck, deck).unwrap();
        partition::update(list, ctx).unwrap();

        attempt_damage(
            list,
            ctx,
            bridge,
            &DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 1000.0,
                kill: true,
                status_type: 0,
            },
        )
        .unwrap();

        assert!(!list.objects[on_deck].effectively_dead);
        assert_eq!(list.objects[on_deck].layer, LAYER_GROUND);
        assert_ne!(
            physics_state(list, on_deck).flags & physics::ALLOW_TO_FALL,
            0
        );
    });
}
