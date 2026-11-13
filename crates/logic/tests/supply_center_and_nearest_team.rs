//! `AIPlayer::buildBySupplies` and
//! `AIPlayer::buildSpecificBuildingNearestTeam`: warehouse offsets, the
//! square wiggle search, the remembered warehouse, and the retail quirk
//! that an initially legal team position adds no entry.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::supply_placement::{
    build_by_supplies, build_specific_building_nearest_team,
};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind::{self, CellType};
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::script_engine::ScriptEngine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 3
  End
End
Object Warehouse
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 5
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object CashGenerator
  KindOf = STRUCTURE FS_POWER CASH_GENERATOR
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  PlacementViewAngle = 30
End
Object Defense
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 5
  PlacementViewAngle = 10
End
Object EnemyBase
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Blocker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 8
  GeometryHeight = 10
End
Object Scout
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
";

fn set_ai_base(ctx: &mut NewObjectContext<'_>, player: usize, center: [f32; 2]) {
    let ai = ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a computer player");
    ai.base_center = center;
    ai.base_center_set = true;
    ai.base_radius = 50.0;
    // Keep `getAiEnemy` from re-acquiring over the test's chosen enemy.
    ai.frame_to_check_enemy = u32::MAX;
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(name)
        .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
    let team = ctx.players.players[player].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// A three-player game (neutral, self, enemy) on flat ground, with one
/// enemy command center at (400, 200) so the structure-bounds centre is
/// exact. Player 1 is the AI under test, player 2 its enemy; the flag
/// chooses the skirmish AI (with its extra bib width) or the generic
/// `AIPlayer` for exact placement arithmetic.
fn with_game<F>(force_skirmish_ai: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, local) in [("", false), ("Self", true), ("Enemy", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(
            b"playerName",
            DictValue::AsciiString(name.as_bytes().into()),
        );
        set(b"playerIsHuman", DictValue::Bool(false));
        set(b"multiplayerIsLocal", DictValue::Bool(local));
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
        force_skirmish_ai,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let self_key = keys.name_to_key(b"Self");
    let enemy_key = keys.name_to_key(b"Enemy");
    let self_player = players
        .find_player_with_name_key(self_key)
        .expect("the self player");
    let enemy_player = players
        .find_player_with_name_key(enemy_key)
        .expect("the enemy player");
    players.players[self_player].current_enemy = Some(enemy_player);
    players.players[self_player].set_player_relationship(enemy_player, Relationship::Enemies);
    players.players[enemy_player].set_player_relationship(self_player, Relationship::Enemies);

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    // The non-cash branch asks the script engine for its current player's
    // enemy; the script that owns this AI's build action is normally the
    // current player. A test can replace it to tell the two sources apart.
    list.scripts = Some(Box::new(ScriptEngine::default()));
    list.scripts
        .as_mut()
        .expect("the script engine")
        .current_player = Some(self_player);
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
    set_ai_base(&mut ctx, self_player, [100.0, 100.0]);
    spawn(
        &mut list,
        &mut ctx,
        b"EnemyBase",
        enemy_player,
        [400.0, 200.0, 0.0],
    );
    partition::update(&mut list, &mut ctx).unwrap();
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, self_player, enemy_player);
}

fn template_angle(ctx: &NewObjectContext<'_>, name: &[u8]) -> f32 {
    let template = ctx.things.find_index(name).expect("a template");
    ctx.things.templates[template].placement_view_angle
}

#[test]
fn a_cash_generator_goes_by_the_warehouse_towards_the_base() {
    // The generic AIPlayer has no skirmish extra bib width, so the original
    // offset itself is legal and no wiggle is needed.
    with_game(false, |list, ctx, player, _enemy| {
        let warehouse = spawn(list, ctx, b"Warehouse", player, [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        build_by_supplies(list, ctx, player, 300, b"CashGenerator").unwrap();

        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        let entry = &build_list[0];
        assert_eq!(entry.template_name, b"CashGenerator");
        // base (100,100), warehouse (200,100): offset (1,0), radius 30.
        assert_eq!(entry.location, [170.0, 100.0, 0.0]);
        assert_eq!(entry.angle, template_angle(ctx, b"CashGenerator"));
        assert!(entry.priority_build);
        assert_eq!(entry.num_rebuilds, 1);
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            list.objects[warehouse].id
        );
    });
}

#[test]
fn a_skirmish_cash_generator_wiggles_clear_of_the_extra_bib_width() {
    // The skirmish AI adds three pathfind cells of bib width around a site
    // (reference/ea-BuildAssistant.cpp:787-794), so the original 30-unit
    // offset from the warehouse is not legal and the first wiggle probe is
    // used instead.
    with_game(true, |list, ctx, player, _enemy| {
        let warehouse = spawn(list, ctx, b"Warehouse", player, [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        build_by_supplies(list, ctx, player, 300, b"CashGenerator").unwrap();

        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        let entry = &build_list[0];
        assert_eq!(entry.location, [160.0, 90.0, 0.0]);
        assert!(entry.priority_build);
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            list.objects[warehouse].id
        );
    });
}

#[test]
fn a_missing_warehouse_or_unknown_template_adds_nothing() {
    with_game(false, |list, ctx, player, _enemy| {
        spawn(list, ctx, b"Warehouse", player, [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        build_by_supplies(list, ctx, player, 300, b"NotAnObject").unwrap();
        assert!(ctx.players.players[player].build_list.is_empty());
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            INVALID_ID
        );
    });

    with_game(false, |list, ctx, player, _enemy| {
        // The enemy command center is not a supply source.
        build_by_supplies(list, ctx, player, 300, b"CashGenerator").unwrap();
        assert!(ctx.players.players[player].build_list.is_empty());
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            INVALID_ID
        );
    });
}

#[test]
fn a_campaign_ai_ignores_its_enemy_when_choosing_a_supply_warehouse() {
    with_game(false, |list, ctx, player, _enemy| {
        // The nearer warehouse is closer to the enemy than 60/40, so a
        // skirmish AI would reject it; the base `AIPlayer::getAiEnemy` is
        // null, so a campaign AI keeps it.
        let near = spawn(list, ctx, b"Warehouse", player, [300.0, 100.0, 0.0]);
        spawn(list, ctx, b"Warehouse", player, [100.0, 400.0, 0.0]);
        partition::update(list, ctx).unwrap();

        build_by_supplies(list, ctx, player, 300, b"CashGenerator").unwrap();

        // Base (100,100), near warehouse (300,100): offset (1,0), radius 30.
        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        assert_eq!(build_list[0].location, [270.0, 100.0, 0.0]);
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            list.objects[near].id
        );
    });
}

#[test]
fn a_skirmish_ai_rejects_a_warehouse_closer_to_its_enemy_than_to_us() {
    with_game(true, |list, ctx, player, _enemy| {
        // 40,000 * 0.4 > 20,000 * 0.6: the near warehouse is too close to
        // the enemy at (400,200), so the far one is chosen instead.
        spawn(list, ctx, b"Warehouse", player, [300.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"Warehouse", player, [100.0, 400.0, 0.0]);
        partition::update(list, ctx).unwrap();

        build_by_supplies(list, ctx, player, 300, b"CashGenerator").unwrap();

        // Base (100,100), far warehouse (100,400): offset (0,1), radius 30.
        // The 30-unit offset is inside the skirmish bib, so the wiggle moves
        // out to (70,340).
        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        assert_eq!(build_list[0].location, [70.0, 340.0, 0.0]);
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            list.objects[far].id
        );
    });
}

#[test]
fn a_non_cash_generator_uses_the_script_current_players_enemy() {
    with_game(false, |list, ctx, player, enemy| {
        // The decoy is nearer the base, so findSupplyCenter would choose it;
        // the remembered warehouse must replace it for a non-cash generator.
        spawn(list, ctx, b"Warehouse", player, [130.0, 110.0, 0.0]);
        let current = spawn(list, ctx, b"Warehouse", player, [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        ctx.players.players[player]
            .ai
            .as_mut()
            .expect("a computer player")
            .cur_warehouse_id = list.objects[current].id;
        // The script's current player is the neutral player, whose enemy is
        // the real target. The AI's own enemy is deliberately different: the
        // neutral player has no structures, so using `getAiEnemy` would
        // offset from the origin instead.
        // `Player::getCurrentEnemy` is `m_ai->getAiEnemy()`, which only a
        // skirmish AI answers, so the script's current player is made one,
        // holding its enemy until its next five-second look.
        list.scripts
            .as_mut()
            .expect("the script engine")
            .current_player = Some(0);
        ctx.players.players[0].set_player_type(PlayerType::Computer, true, false);
        ctx.players.players[0]
            .ai
            .as_mut()
            .expect("a skirmish computer player")
            .frame_to_check_enemy = ctx.frame + 5 * 30;
        ctx.players.players[0].current_enemy = Some(enemy);
        ctx.players.players[player].current_enemy = Some(0);

        let radius = (10.0f32 * 10.0 + 10.0 * 10.0).sqrt();

        build_by_supplies(list, ctx, player, 300, b"Defense").unwrap();

        // Script enemy structure centre (400,200), warehouse (200,200):
        // offset (-1,0), radius sqrt(10^2+10^2) for the BOX warehouse.
        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        let entry = &build_list[0];
        assert_eq!(entry.template_name, b"Defense");
        assert_eq!(entry.location, [200.0 + radius, 200.0, 0.0]);
        assert_eq!(entry.angle, template_angle(ctx, b"Defense"));
        assert!(entry.priority_build);
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            list.objects[current].id
        );
    });
}

#[test]
fn a_non_cash_generator_falls_back_to_the_script_players_first_human() {
    with_game(false, |list, ctx, player, enemy| {
        spawn(list, ctx, b"Warehouse", player, [130.0, 110.0, 0.0]);
        let current = spawn(list, ctx, b"Warehouse", player, [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        ctx.players.players[player]
            .ai
            .as_mut()
            .expect("a computer player")
            .cur_warehouse_id = list.objects[current].id;
        // The script current player has no enemy, so the reference falls back
        // to the first human. The AI's own enemy is the neutral player, whose
        // lack of structures would give the origin instead.
        list.scripts
            .as_mut()
            .expect("the script engine")
            .current_player = Some(0);
        ctx.players.players[0].current_enemy = None;
        ctx.players.players[enemy].set_player_type(PlayerType::Human, false, false);
        ctx.players.players[player].current_enemy = Some(0);

        let radius = (10.0f32 * 10.0 + 10.0 * 10.0).sqrt();

        build_by_supplies(list, ctx, player, 300, b"Defense").unwrap();

        // The first human is the enemy at (400,200), so the placement is the
        // same as the current-enemy case.
        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        let entry = &build_list[0];
        assert_eq!(entry.location, [200.0 + radius, 200.0, 0.0]);
        assert_eq!(
            ctx.players.players[player]
                .ai
                .as_ref()
                .expect("a computer player")
                .cur_warehouse_id,
            list.objects[current].id
        );
    });
}

#[test]
fn a_failed_wiggle_still_adds_the_original_supply_location() {
    with_game(false, |list, ctx, player, enemy| {
        spawn(list, ctx, b"Warehouse", player, [200.0, 100.0, 0.0]);
        // An immobile structure over the offset point makes the initial
        // NO_OBJECT_OVERLAP check fail, and impassable pathfinder cells
        // reject every wiggle probe's TERRAIN_RESTRICTIONS check.
        spawn(list, ctx, b"Blocker", enemy, [170.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for cell in &mut list.pathfinder.cells {
            cell.kind = CellType::Impassable;
        }

        build_by_supplies(list, ctx, player, 300, b"CashGenerator").unwrap();

        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        assert_eq!(build_list[0].location, [170.0, 100.0, 0.0]);
        assert!(build_list[0].priority_build);
    });
}

#[test]
fn an_initially_legal_team_position_adds_nothing() {
    with_game(true, |list, ctx, player, _enemy| {
        let team = ctx.players.players[player]
            .default_team
            .expect("a default team");
        spawn(list, ctx, b"Scout", player, [300.0, 300.0, 0.0]);
        let first = spawn(list, ctx, b"Scout", player, [150.0, 150.0, 0.0]);
        partition::update(list, ctx).unwrap();
        // Team members are newest first, as the original prepends them, so
        // the second spawned scout is the team's estimate position.
        assert_eq!(ctx.teams.teams[team].members[0], first);

        build_specific_building_nearest_team(list, ctx, player, b"Defense", team).unwrap();

        assert!(
            ctx.players.players[player].build_list.is_empty(),
            "an initially legal team position leaves the original's valid flag false"
        );
    });
}

#[test]
fn a_blocked_team_position_wiggles_to_a_legal_spot() {
    with_game(true, |list, ctx, player, enemy| {
        let team = ctx.players.players[player]
            .default_team
            .expect("a default team");
        spawn(list, ctx, b"Scout", player, [150.0, 150.0, 0.0]);
        spawn(list, ctx, b"Blocker", enemy, [150.0, 150.0, 0.0]);
        partition::update(list, ctx).unwrap();
        pathfind::new_map(list, ctx);

        build_specific_building_nearest_team(list, ctx, player, b"Defense", team).unwrap();

        let build_list = &ctx.players.players[player].build_list;
        assert_eq!(build_list.len(), 1);
        let entry = &build_list[0];
        // With a blocker half-extent 8 and a target radius 3, the first
        // legal probe is the square at (150,150) +/- 20, checked at
        // (130,130) before the vertical edge.
        assert_eq!(entry.location, [130.0, 130.0, 0.0]);
        assert_eq!(entry.angle, template_angle(ctx, b"Defense"));
        assert!(entry.priority_build);
        assert_eq!(entry.num_rebuilds, 1);
    });
}

#[test]
fn a_missing_team_template_or_member_adds_nothing() {
    with_game(true, |list, ctx, player, _enemy| {
        let team = ctx.players.players[player]
            .default_team
            .expect("a default team");
        // Empty team.
        build_specific_building_nearest_team(list, ctx, player, b"Defense", team).unwrap();
        assert!(ctx.players.players[player].build_list.is_empty());
        // Missing template with a real team.
        spawn(list, ctx, b"Scout", player, [150.0, 150.0, 0.0]);
        partition::update(list, ctx).unwrap();
        build_specific_building_nearest_team(list, ctx, player, b"NotAnObject", team).unwrap();
        assert!(ctx.players.players[player].build_list.is_empty());
        // Missing team with a real template.
        let missing_team = ctx.teams.teams.len() + 10;
        build_specific_building_nearest_team(list, ctx, player, b"Defense", missing_team).unwrap();
        assert!(ctx.players.players[player].build_list.is_empty());
    });
}
