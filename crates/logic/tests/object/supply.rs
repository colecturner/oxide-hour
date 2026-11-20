//! Supply gathering and money: trucks, Chinooks and workers emptying
//! warehouses, derrick deposits, carriers replacing lost jets and airfields
//! filling their empty spaces.

use super::*;

#[test]
fn a_carrier_pays_for_and_builds_a_replacement_for_a_lost_jet() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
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
    let mine = players.players[1].default_team;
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
    let set_position = iron_dunes_logic::object::set_position;
    let carrier = data.things.find_index(b"ReplacingCarrier").unwrap();
    let carrier = new_object(&mut list, &mut ctx, carrier, mine, 0).unwrap();
    set_position(&mut list, &ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    ctx.players.players[1].money = 1000;
    ctx.players.players[1].can_build_units = true;
    ctx.minefield.min_low_energy_production_speed = 1.0;
    ctx.minefield.max_low_energy_production_speed = 1.0;
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let carrier_id = list.objects[carrier].id;
    let jets = |list: &ObjectList| -> Vec<usize> {
        (0..list.objects.len())
            .filter(|&o| {
                list.objects[o].producer == carrier_id && !list.objects[o].effectively_dead
            })
            .collect()
    };
    for _ in 0..3 {
        step(&mut list, &mut ctx);
    }
    let first = jets(&list);
    assert_eq!(first.len(), 1);
    // Nothing is queued with the deck full, and no money goes.
    assert_eq!(ctx.players.players[1].money, 1000);

    iron_dunes_logic::body::attempt_damage(
        &mut list,
        &mut ctx,
        first[0],
        &iron_dunes_logic::body::DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 1000.0,
            kill: true,
            status_type: 0,
        },
    )
    .unwrap();
    step(&mut list, &mut ctx);
    step(&mut list, &mut ctx);
    assert_eq!(ctx.players.players[1].money, 900, "the player pays");
    assert!(jets(&list).is_empty());
    let mut built = None;
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        built = jets(&list).first().copied();
        if built.is_some() {
            break;
        }
    }
    let jet = built.expect("a replacement");
    assert_ne!(jet, first[0]);
    assert_eq!(ctx.players.players[1].money, 900, "only one is paid for");
    // It stands at the deck's height, with the space, and comes up from the
    // hangar's first creation point (these have no art, so the carrier's).
    let status = list.objects[jet].status;
    assert_ne!(status & (1 << 29), 0);
    let pos = list.objects[jet].position;
    assert_eq!((pos[0], pos[1]), (100.0, 100.0));
    for _ in 0..20 {
        step(&mut list, &mut ctx);
    }
    assert_eq!(jets(&list), [jet]);
    assert_eq!(ctx.players.players[1].money, 900);
}

/// A gatherer forced to want supplies runs back and forth from a warehouse
/// to a center until the warehouse is empty, and then has nothing to do.
fn gather_a_warehouse_dry(template: &[u8]) -> (u32, AiState) {
    gather_a_warehouse_dry_as(template, iron_dunes_logic::player::PlayerType::Computer)
}

fn gather_a_warehouse_dry_as(
    template: &[u8],
    player_type: iron_dunes_logic::player::PlayerType,
) -> (u32, AiState) {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::SupplyTruckState;
    use iron_dunes_logic::object::{set_position, INVALID_ID};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::upgrade::on_build_complete;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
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
    players.players[1].player_type = player_type;
    let start_money = players.players[1].money;
    let team = players.players[1].default_team;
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
    let mut make = |list: &mut ObjectList, name: &[u8], at: [f32; 3]| {
        let thing = data.things.find_index(name).unwrap();
        let made = new_object(list, &mut ctx, thing, team, 0).unwrap();
        set_position(list, &ctx, made, at).unwrap();
        made
    };
    let stash = make(&mut list, b"Stash", [150.0, 200.0, 0.0]);
    let depot = make(&mut list, b"Depot", [300.0, 200.0, 0.0]);
    let gatherer = make(&mut list, template, [220.0, 150.0, 0.0]);
    on_build_complete(&mut list, depot, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, gatherer).unwrap();
    let ModuleState::Ai(ai) = &mut list.objects[gatherer].modules[module].state else {
        unreachable!();
    };
    ai.force_wanting = true;
    let state = |list: &ObjectList| -> AiState {
        match &list.objects[gatherer].modules[module].state {
            ModuleState::Ai(ai) => ai.as_ref().clone(),
            _ => unreachable!(),
        }
    };
    let mut most_boxes = 0;
    let mut paid = false;
    for _ in 0..3000 {
        let result = update_objects(&mut list, &mut ctx);
        assert!(result.is_ok(), "{result:?}");
        most_boxes = most_boxes.max(state(&list).number_boxes);
        let money = ctx.players.players[1].money;
        // Paid for two boxes on the way, before the last box is fetched.
        paid = paid || money == start_money + 200;
        let now = state(&list);
        if money == start_money + 300
            && now.is_idle()
            && now.supply_truck == Some(SupplyTruckState::Idle)
        {
            break;
        }
    }
    if player_type == iron_dunes_logic::player::PlayerType::Human {
        assert_eq!(most_boxes, 0);
        return (ctx.players.players[1].money - start_money, state(&list));
    }
    assert_eq!(most_boxes, 2);
    assert!(paid);
    for at in [stash, depot] {
        let module = (0..list.objects[at].modules.len())
            .find(|&m| matches!(list.objects[at].modules[m].state, ModuleState::Dock(_)))
            .unwrap();
        let ModuleState::Dock(dock) = &list.objects[at].modules[module].state else {
            unreachable!();
        };
        assert_eq!(dock.active_docker, INVALID_ID);
        assert!(dock
            .approach_position_owners
            .iter()
            .all(|&o| o == INVALID_ID));
        if dock.is_warehouse {
            assert_eq!(dock.boxes_stored, 0);
        }
    }
    (ctx.players.players[1].money - start_money, state(&list))
}

#[test]
fn a_supply_truck_gathers_a_warehouse_dry_and_goes_idle() {
    use iron_dunes_logic::module::SupplyTruckState;
    let (paid, state) = gather_a_warehouse_dry(b"Hauler");
    assert_eq!(paid, 300);
    assert_eq!(state.number_boxes, 0);
    assert!(!state.force_wanting);
    assert_eq!(state.supply_truck, Some(SupplyTruckState::Idle));
}

#[test]
fn an_empty_chinook_gathers_a_warehouse_dry() {
    let (paid, state) = gather_a_warehouse_dry(b"Ferry");
    assert_eq!(paid, 300);
    assert_eq!(state.number_boxes, 0);
}

#[test]
fn a_human_players_truck_does_not_seek_a_shrouded_warehouse() {
    // Nothing here looks, so all of it is shrouded for the player.
    let (paid, state) =
        gather_a_warehouse_dry_as(b"Hauler", iron_dunes_logic::player::PlayerType::Human);
    assert_eq!(paid, 0);
    assert_eq!(state.number_boxes, 0);
}

#[test]
fn a_worker_gathers_a_warehouse_dry_and_acts_as_a_dozer_again() {
    let (paid, state) = gather_a_warehouse_dry(b"Laborer");
    assert_eq!(paid, 300);
    assert_eq!(state.number_boxes, 0);
    assert!(!state.worker_as_supply_truck);
}

#[test]
fn an_empty_garrison_and_dock_wait_while_a_derrick_deposits_money() {
    use iron_dunes_logic::deposit::AutoDeposit;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let money = players.players[1].money;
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
        base_regen_health_percent_per_second: 0.02,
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
    let derrick = data.things.find_index(b"Derrick").unwrap();
    let made = new_object(&mut list, &mut ctx, derrick, player, 0).unwrap();
    let deposit = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::AutoDeposit(d) => Some(d.clone()),
                _ => None,
            })
            .unwrap()
    };
    // 100 ms is 3 frames.
    assert_eq!(
        deposit(&list),
        AutoDeposit {
            deposit_on_frame: 3,
            award_initial_capture_bonus: false,
            initialized: false,
        }
    );
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(ctx.players.players[1].money, money);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.players.players[1].money, money + 10);
    assert_eq!(ctx.players.players[1].money_earned, 10);
    assert_eq!(
        deposit(&list),
        AutoDeposit {
            deposit_on_frame: 6,
            award_initial_capture_bonus: true,
            initialized: true,
        }
    );
    // The boost, once the player has its upgrade; the score counts only
    // the amount.
    let boost = ctx.upgrades.find(b"Upgrade_Boost", ctx.name_keys).unwrap();
    ctx.players.players[1].upgrades_completed |= iron_dunes_logic::upgrade::template_mask(boost);
    for _ in 0..3 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(ctx.players.players[1].money, money + 25);
    assert_eq!(ctx.players.players[1].money_earned, 20);
    // The dock and the garrison update every frame; the regeneration,
    // at full health, slept forever after its first update.
    let next = |tag: &[u8]| {
        let template = &data.things.templates[derrick];
        let i = template
            .behavior_modules
            .iter()
            .position(|m| m.tag == tag)
            .unwrap();
        list.objects[made]
            .modules
            .iter()
            .find(|m| m.kind == ModuleKind::Behavior(i))
            .unwrap()
            .update
            .unwrap()
            .next_call_frame()
    };
    assert_eq!(next(b"ModuleTag_Dock"), 7);
    assert_eq!(next(b"ModuleTag_Garrison"), 7);
    assert_eq!(next(b"ModuleTag_Regen"), UPDATE_SLEEP_FOREVER);
}

#[test]
fn a_worker_acts_as_a_dozer_and_gets_bored() {
    use iron_dunes_logic::module::DozerIdle;
    run_frames(b"Worker", 9, |list, made, frame| {
        let o = &list.objects[made];
        // Its dozer machine's idle state wants mines cleared from the
        // constructor on.
        assert_eq!(o.weapon_set_flags, 1 << 8);
        // Bored once idle more than 6 frames (200 ms), on frame 7.
        assert_eq!(
            last_ai(o).dozer.clone().unwrap(),
            DozerIdle {
                idle_too_long_timestamp: if frame > 7 { 7 } else { 0 },
                is_marked_as_idle: frame > 1,
                idle_player_number: if frame > 1 { 1 } else { 0 },
                build_task: None,
                repair_task: None,
                primary: iron_dunes_logic::module::DozerPrimary::Idle,
                goal: 0,
                goal_position: [0.0; 3],
            }
        );
    })
    .unwrap();
}

#[test]
fn supply_trucks_and_chinooks_turn_idle_from_busy() {
    use iron_dunes_logic::module::{ChinookFlightStatus, SupplyTruckState};
    for (name, chinook) in [
        (&b"Truck"[..], None),
        (b"Chinook", Some(ChinookFlightStatus::Flying)),
    ] {
        run_frames(name, 20, |list, made, frame| {
            let state = last_ai(&list.objects[made]);
            // Busy as made, with no AI for its transitions; idle from its
            // first update, on frame 1, with the AI.
            let expected = if frame > 1 {
                SupplyTruckState::Idle
            } else {
                SupplyTruckState::Busy
            };
            assert_eq!(state.supply_truck, Some(expected));
            assert_eq!(state.chinook, chinook);
            let module = list.objects[made]
                .modules
                .iter()
                .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
                .unwrap();
            let next = schedule(&list.objects[made], module).unwrap().0;
            assert_eq!(next, frame.max(1));
        })
        .unwrap();
    }
    // A worker's supply truck machine stays busy while it acts as a dozer.
    run_frames(b"Worker", 3, |list, made, _| {
        let state = last_ai(&list.objects[made]);
        assert_eq!(state.supply_truck, Some(SupplyTruckState::Busy));
    })
    .unwrap();
}

#[test]
fn an_airfield_builds_its_empty_spaces_on_its_first_update() {
    run_frames(b"Airfield", 4, |list, made, frame| {
        let o = &list.objects[made];
        let state = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ParkingPlace(state) => Some(state),
                _ => None,
            })
            .unwrap();
        let built = frame > 1;
        assert_eq!(state.got_info, built, "frame {frame}");
        assert_eq!(state.spaces.len(), if built { 6 } else { 0 });
        assert_eq!(state.runways.len(), if built { 3 } else { 0 });
    })
    .unwrap();
}
