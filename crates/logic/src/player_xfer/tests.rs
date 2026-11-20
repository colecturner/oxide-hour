//! A player full of non-default state saved, loaded into a player that has
//! only what a new game leaves and what retail's layout does not carry,
//! and compared: a field the load forgets keeps its default and differs.
use super::*;
use crate::ai_player::AiPlayer;
use crate::body::BodyGlobals;
use crate::minefield::MinefieldGlobals;
use crate::player::{PlayerList, Relationship, TunnelTracker};
use oxide_hour_core::random::Random;
use oxide_hour_core::xfer::{XferLoad, XferSave};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use std::io::Cursor;

const INI: &str = "\
Science SCIENCE_Test
End
Science SCIENCE_Other
End
Upgrade Upgrade_Test
End
Upgrade Upgrade_Other
End
SpecialPower PowerTest
  Enum = SPECIAL_DAISY_CUTTER
  ReloadTime = 1000
End
Object TestTank
  KindOf = VEHICLE
End
Object TestBuilding
  KindOf = STRUCTURE
End
";

fn ctx<'a>(
    data: &'a GameData,
    players: &'a mut PlayerList,
    teams: &'a mut TeamFactory,
    name_keys: &'a mut NameKeyGenerator,
    random: &'a mut Random,
) -> NewObjectContext<'a> {
    NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players,
        teams,
        name_keys,
        random,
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
        terrain: None,
        art: None,
    }
}

/// Retail's block, then the port's.
fn save(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> (Vec<u8>, Vec<u8>) {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    let pending = xfer_players(&mut xfer, list, ctx).unwrap();
    assert!(pending.tunnels.is_empty());
    let retail = xfer.into_inner().into_inner();
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    xfer_player_extras(&mut xfer, ctx).unwrap();
    (retail, xfer.into_inner().into_inner())
}

fn load(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, bytes: &(Vec<u8>, Vec<u8>)) {
    let mut xfer = XferLoad::new(Cursor::new(&bytes.0[..]));
    let pending = xfer_players(&mut xfer, list, ctx).unwrap();
    players_load_post_process(pending, list, ctx).unwrap();
    let mut xfer = XferLoad::new(Cursor::new(&bytes.1[..]));
    xfer_player_extras(&mut xfer, ctx).unwrap();
}

/// What a new game gives the player and retail's layout does not carry.
fn bare(fresh: &Player, from: &Player) -> Player {
    let mut p = fresh.clone();
    p.index = from.index;
    p.template = from.template;
    p.side = from.side.clone();
    p.base_side = from.base_side.clone();
    p.production_cost_changes = from.production_cost_changes.clone();
    p.production_time_changes = from.production_time_changes.clone();
    p.production_veterancy_levels = from.production_veterancy_levels.clone();
    p.color = from.color;
    p.night_color = from.night_color;
    p.display_name = from.display_name.clone();
    p.name = from.name.clone();
    p.name_key = from.name_key;
    p.player_type = from.player_type;
    p.mp_start_index = from.mp_start_index;
    p.ai = from.ai.as_ref().map(|ai| AiPlayer::new(ai.kind));
    p.tunnel_system = from
        .tunnel_system
        .as_ref()
        .map(|_| TunnelTracker::default());
    p
}

#[test]
fn a_player_round_trips_into_a_bare_player() {
    let mut data = GameData::default();
    data.load_ini(INI.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.init_upgrade_center();
    let mut keys = std::mem::take(&mut data.name_keys);
    let science = keys.name_to_key(b"SCIENCE_Test");
    let other = keys.name_to_key(b"SCIENCE_Other");
    let tank = data.things.find_index(b"TestTank").unwrap();
    let building = data.things.find_index(b"TestBuilding").unwrap();
    let upgrade = data
        .upgrades
        .templates
        .iter()
        .position(|t| t.name == b"Upgrade_Test")
        .unwrap();
    let upgrade_mask = crate::upgrade::template_mask(&data.upgrades.templates[upgrade]);

    let mut players = PlayerList::new(&mut keys);
    let fresh = players.players.clone();
    players.player_count = 2;
    let mut teams = TeamFactory::default();
    let proto = teams.add_prototype(
        b"teamPlayer1".to_vec(),
        1,
        true,
        Default::default(),
        &mut keys,
    );
    let team = teams
        .create_inactive_team(b"teamPlayer1", &mut keys)
        .unwrap();
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.selections.current_mut(1).unwrap().add_object_id(41);
    list.selections.hotkey_mut(1, 3).unwrap().add_object_id(42);
    list.selections.hotkey_mut(1, 3).unwrap().add_object_id(43);

    players.single_alliance_remaining = true;
    players.end_frame = 77;
    players.is_defeated[1] = true;
    players.local_player_defeated = true;
    // The neutral player has no resource gathering manager in retail.
    players.players[0].supply_warehouses = vec![50, 51];
    players.players[0].supply_centers = vec![52];
    let p = &mut players.players[1];
    p.money = 1234;
    p.upgrades = vec![PlayerUpgrade {
        template: upgrade,
        status: UpgradeStatus::InProduction,
    }];
    p.upgrades_in_progress = upgrade_mask;
    p.upgrades_completed = upgrade_mask << 1;
    p.is_preorder = true;
    p.sciences_disabled = vec![other];
    p.sciences_hidden = vec![science, other];
    p.sciences = vec![other, science];
    p.radar_count = 2;
    p.is_player_dead = true;
    p.disable_proof_radar_count = 1;
    p.radar_disabled = true;
    p.power_sabotaged_till_frame = 900;
    p.team_prototypes = vec![proto];
    p.build_list = vec![BuildListInfo {
        building_name: b"Bldg".to_vec(),
        template_name: b"TestBuilding".to_vec(),
        location: [1.0, 2.0, 3.0],
        angle: 0.5,
        is_initially_built: true,
        num_rebuilds: -1,
        script: b"s".to_vec(),
        health: 50,
        whiner: false,
        unsellable: true,
        repairable: false,
        automatically_build: false,
        object_id: 9,
        object_timestamp: 10,
        is_supply_building: true,
        desired_gatherers: 3,
        current_gatherers: 2,
        under_construction: true,
        priority_build: true,
    }];
    let mut ai = AiPlayer::new(AiKind::Skirmish);
    ai.difficulty = 2;
    ai.build_delay = 5;
    ai.team_delay = 6;
    ai.team_seconds = Some(33);
    ai.team_timer = 7;
    ai.structure_timer = 8;
    ai.ready_to_build_team = true;
    ai.ready_to_build_structure = true;
    ai.base_center = [10.0, 20.0];
    ai.base_radius = 30.0;
    ai.base_center_set = true;
    ai.team_build_queue = vec![TeamInQueue {
        work_orders: vec![WorkOrder {
            thing: tank,
            factory: 12,
            num_required: 3,
            num_completed: 1,
            required: true,
            is_resource_gatherer: true,
        }],
        priority_build: true,
        frame_started: 99,
        team,
        reinforcement: true,
        reinforcement_id: 13,
    }];
    ai.team_ready_queue = vec![TeamInQueue {
        team,
        frame_started: 4,
        ..TeamInQueue::default()
    }];
    ai.skillset_selector = Some(1);
    ai.frame_to_check_enemy = 444;
    ai.cur_flank_base_defense = 1;
    ai.cur_front_base_defense = 2;
    ai.cur_front_left_defense_angle = 0.1;
    ai.cur_front_right_defense_angle = 0.2;
    ai.cur_left_flank_left_defense_angle = 0.3;
    ai.cur_left_flank_right_defense_angle = 0.4;
    ai.cur_right_flank_left_defense_angle = 0.5;
    ai.cur_right_flank_right_defense_angle = 0.6;
    ai.cur_warehouse_id = 14;
    ai.structures_to_repair = vec![15];
    ai.repair_dozer = 16;
    ai.repair_dozer_origin = [1.0, 2.0, 3.0];
    ai.dozer_queued_for_repair = true;
    ai.dozer_is_repairing = true;
    ai.bridge_timer = 17;
    p.ai = Some(ai);
    p.supply_warehouses = vec![18, 19];
    p.supply_centers = vec![20];
    p.tunnel_system = Some(TunnelTracker {
        tunnel_ids: vec![21, 22],
        contained: Vec::new(),
        cur_nemesis: 23,
        nemesis_timestamp: 24,
    });
    p.default_team = Some(team);
    p.rank_level = 3;
    p.skill_points = 400;
    p.science_purchase_points = 2;
    p.level_up = 800;
    p.level_down = 200;
    p.relations.insert(0, Relationship::Enemies);
    p.relations.insert(1, Relationship::Allies);
    p.team_relations.insert(team, Relationship::Neutral);
    p.can_build_units = false;
    p.can_build_base = false;
    p.observer = true;
    p.skill_points_modifier = 1.5;
    p.list_in_score_screen = false;
    p.attacked_by.insert(0);
    p.attacked_by.insert(5);
    p.cash_bounty_percent = 0.25;
    p.money_earned = 555;
    p.score_keeper.total_money_spent = 1;
    p.score_keeper.total_units_destroyed[3] = 2;
    p.score_keeper.total_units_built = 3;
    p.score_keeper.total_units_lost = 4;
    p.score_keeper.total_buildings_destroyed[0] = 5;
    p.score_keeper.total_buildings_built = 6;
    p.score_keeper.total_buildings_lost = 7;
    p.score_keeper.total_tech_buildings_captured = 8;
    p.score_keeper.total_faction_buildings_captured = 9;
    p.score_keeper.my_player_index = 1;
    p.score_keeper.objects_built.insert(tank, 2);
    p.score_keeper.objects_destroyed[2].insert(building, 3);
    p.score_keeper.objects_lost.insert(tank, 4);
    p.score_keeper.objects_captured.insert(building, 5);
    p.add_kind_of_production_cost_change(1 << 3, -0.25);
    p.add_kind_of_production_cost_change(1 << 3, -0.25);
    p.special_power_ready_timers = vec![(b"PowerTest".to_vec(), 3000)];
    p.battle_plan_bonuses = Some(BattlePlanBonuses {
        armor_scalar: 0.9,
        sight_range_scalar: 1.2,
        bombardment: 1,
        hold_the_line: 0,
        search_and_destroy: 1,
        valid_kind_of: 1 << 5,
        invalid_kind_of: 1 << 7,
    });
    p.bombard_battle_plans = 1;
    p.hold_the_line_battle_plans = 2;
    p.search_and_destroy_battle_plans = 3;
    p.units_should_hunt = true;
    p.attacked_frame = 31;
    p.current_enemy = Some(0);
    p.retaliation_mode_enabled = true;
    p.supply_source_attack_check_frame = 32;
    p.attacked_supply_center = 33;
    p.energy_production = 34;
    p.energy_consumption = 35;
    p.handicap = [[0.5, 0.6], [0.7, 0.8]];
    // Retail does not save the academy stats; a load resets them.
    p.academy.special_powers_used = 4;
    p.academy.last_unit_built_frame = 2969;

    let mut saved_players = players.clone();
    let saved_list_selections = list.selections.clone();
    let bytes = {
        let mut ctx = ctx(&data, &mut players, &mut teams, &mut keys, &mut random);
        save(&mut list, &mut ctx)
    };

    // A bare game: each player has only what a new game gives it.
    let mut loaded = players.clone();
    for (into, (fresh, saved)) in loaded
        .players
        .iter_mut()
        .zip(fresh.iter().zip(&players.players))
        .take(2)
    {
        *into = bare(fresh, saved);
    }
    loaded.single_alliance_remaining = false;
    loaded.end_frame = 0;
    loaded.is_defeated = [false; MAX_PLAYER_COUNT];
    loaded.local_player_defeated = false;
    let mut list = ObjectList::default();
    let again = {
        let mut ctx = ctx(&data, &mut loaded, &mut teams, &mut keys, &mut random);
        load(&mut list, &mut ctx, &bytes);
        save(&mut list, &mut ctx)
    };
    for p in saved_players.players.iter_mut().take(2) {
        p.academy = crate::academy::AcademyStats::new(&p.base_side);
    }
    assert_eq!(loaded, saved_players);
    assert_eq!(list.selections, saved_list_selections);
    assert_eq!(again, bytes, "the loaded players save the same");

    // A team seconds value no script set comes back unset.
    loaded.players[1].ai.as_mut().unwrap().team_seconds = None;
    let unset = loaded.clone();
    let bytes = {
        let mut ctx = ctx(&data, &mut loaded, &mut teams, &mut keys, &mut random);
        save(&mut list, &mut ctx)
    };
    loaded.players[1].ai.as_mut().unwrap().team_seconds = Some(1);
    {
        let mut ctx = ctx(&data, &mut loaded, &mut teams, &mut keys, &mut random);
        load(&mut list, &mut ctx, &bytes);
    }
    assert_eq!(loaded, unset);
}

#[test]
fn a_campaign_ai_has_no_skirmish_fields() {
    let mut data = GameData::default();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut players = PlayerList::new(&mut keys);
    players.player_count = 2;
    players.players[1].ai = Some(AiPlayer::new(AiKind::Campaign));
    let mut teams = TeamFactory::default();
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    let skirmish_len = {
        let mut ctx = ctx(&data, &mut players, &mut teams, &mut keys, &mut random);
        let campaign = save(&mut list, &mut ctx).0.len();
        ctx.players.players[1].ai = Some(AiPlayer::new(AiKind::Skirmish));
        save(&mut list, &mut ctx).0.len() - campaign
    };
    // The skirmish version, two Ints and six Reals.
    assert_eq!(skirmish_len, 1 + 2 * 4 + 6 * 4);
}

#[test]
fn a_load_needs_the_game_s_player_count() {
    let mut data = GameData::default();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    let mut ctx = ctx(&data, &mut players, &mut teams, &mut keys, &mut random);
    let bytes = save(&mut list, &mut ctx);
    ctx.players.player_count = 2;
    let mut xfer = XferLoad::new(Cursor::new(&bytes.0[..]));
    assert!(xfer_players(&mut xfer, &mut list, &mut ctx).is_err());
}
