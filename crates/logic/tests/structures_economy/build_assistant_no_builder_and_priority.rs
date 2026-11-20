// `BuildAssistant::isLocationClearOfObjects`/`isLocationLegalToBuild` with
// a null builder (`reference/ea-BuildAssistant.cpp:666-768, 908-1068`),
// `AIPlayer::calcClosestConstructionZoneLocation`
// (`reference/ea-AIPlayer.cpp:1990-2070`),
// `Player::addToPriorityBuildList` (`reference/ea-Player.cpp:698-708`) and
// `AISkirmishPlayer`'s adoption of `AutomaticallyBuild`
// (`reference/ea-SidesList.cpp:964-987`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::build_assistant::{
    adopt_skirmish_build_list, calc_closest_construction_zone_location, is_location_legal_to_build,
    CLEAR_PATH, NO_ENEMY_OBJECT_OVERLAP, NO_OBJECT_OVERLAP,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind::{self, CellType};
use iron_dunes_logic::player::{
    add_to_priority_build_list, NewGameContext, PlayerList, Relationship,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SkirmishBuildList America
    Structure Site
      Location = X:210 Y:220
      Rebuilds = 1
      AutomaticallyBuild = No
    End
    Structure Other
      Location = X:240 Y:220
      Rebuilds = 1
    End
  End
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
End
Object Site
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyUnit
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Dozer
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    BoredTime = 100000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// A 61x61 flat map with two players of the same faction; the first
/// non-neutral player is the builder and the second is its enemy.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("Builder", true), ("Enemy", false)] {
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
    let builder = 1;
    let enemy = 2;
    assert_eq!(players.players[builder].side, b"America");
    assert_eq!(players.players[enemy].side, b"America");
    players.players[builder].set_player_relationship(enemy, Relationship::Enemies);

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
    f(&mut list, &mut ctx, builder, enemy);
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

fn legal(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    plan: usize,
    options: u32,
    builder: impl Into<Option<usize>>,
    player: usize,
) -> bool {
    is_location_legal_to_build(list, ctx, pos, plan, 0.0, options, builder, player).unwrap()
}

/// `reference/ea-BuildAssistant.cpp:741-757`: an immobile object is not
/// skipped when the builder is null, so it blocks the site; with a builder
/// of the other player it blocks as an enemy as well.
#[test]
fn an_immobile_enemy_blocks_without_or_with_a_builder() {
    with_game(|list, ctx, player, enemy| {
        let builder = spawn(list, ctx, b"Dozer", player, [50.0, 200.0, 0.0]);
        spawn(list, ctx, b"EnemyStructure", enemy, [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let plan = ctx.things.find_index(b"Site").unwrap();
        let pos = [200.0, 200.0, 0.0];
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_OBJECT_OVERLAP,
            None,
            player
        ));
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_OBJECT_OVERLAP,
            Some(builder),
            player
        ));
    });
}

/// `reference/ea-BuildAssistant.cpp:708,756-765`: with a null builder the
/// relationship is neutral, so a mobile enemy does not block and the
/// `builderObject && rel == ENEMIES` rejection does not run; with a builder
/// that is its enemy, it blocks.
#[test]
fn a_mobile_enemy_blocks_only_its_enemy_builder() {
    with_game(|list, ctx, player, enemy| {
        let builder = spawn(list, ctx, b"Dozer", player, [50.0, 200.0, 0.0]);
        spawn(list, ctx, b"EnemyUnit", enemy, [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let plan = ctx.things.find_index(b"Site").unwrap();
        let pos = [200.0, 200.0, 0.0];
        assert!(legal(list, ctx, pos, plan, NO_OBJECT_OVERLAP, None, player));
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_OBJECT_OVERLAP,
            Some(builder),
            player
        ));
    });
}

/// `reference/ea-BuildAssistant.cpp:741-757,770-773`: without a builder an
/// immobile ally still blocks an enemy-only check, because the skip needs a
/// builder; with one, the ally is not an enemy and is skipped.
#[test]
fn enemy_only_checks_still_block_on_an_immobile_ally_without_a_builder() {
    with_game(|list, ctx, player, _| {
        let builder = spawn(list, ctx, b"Dozer", player, [50.0, 200.0, 0.0]);
        spawn(list, ctx, b"EnemyStructure", player, [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let plan = ctx.things.find_index(b"Site").unwrap();
        let pos = [200.0, 200.0, 0.0];
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_ENEMY_OBJECT_OVERLAP,
            None,
            player
        ));
        assert!(legal(
            list,
            ctx,
            pos,
            plan,
            NO_ENEMY_OBJECT_OVERLAP,
            Some(builder),
            player
        ));
    });
}

/// `reference/ea-BuildAssistant.cpp:756-765`: a disabled object has no
/// builder condition and blocks with a null builder too, even when the
/// object is mobile and the check is enemy-only.
#[test]
fn enemy_only_checks_still_block_on_a_disabled_object_without_a_builder() {
    with_game(|list, ctx, player, _| {
        let builder = spawn(list, ctx, b"Dozer", player, [50.0, 200.0, 0.0]);
        let unit = spawn(list, ctx, b"EnemyUnit", player, [200.0, 200.0, 0.0]);
        list.objects[unit].disabled_mask = 1;
        partition::update(list, ctx).unwrap();
        let plan = ctx.things.find_index(b"Site").unwrap();
        let pos = [200.0, 200.0, 0.0];
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_ENEMY_OBJECT_OVERLAP,
            None,
            player
        ));
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_ENEMY_OBJECT_OVERLAP,
            Some(builder),
            player
        ));
    });
}

/// `reference/ea-BuildAssistant.cpp:704-711` (Patch 1.01): an ally on the
/// site blocks it while its AI is in the busy state, not only while it has
/// `IS_USING_ABILITY`. Crafted h5-gla-6ffa: a Toxin rebel packing after its
/// capture (busy, its ability status already cleared by `endPreparation`)
/// kept its AI's demo trap off the site until 4591.
#[test]
fn a_busy_ally_on_the_site_blocks_an_enemy_only_check() {
    with_game(|list, ctx, player, _| {
        let builder = spawn(list, ctx, b"Dozer", player, [50.0, 200.0, 0.0]);
        let ally = spawn(list, ctx, b"Dozer", player, [200.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let plan = ctx.things.find_index(b"Site").unwrap();
        let pos = [200.0, 200.0, 0.0];
        assert!(legal(
            list,
            ctx,
            pos,
            plan,
            NO_ENEMY_OBJECT_OVERLAP,
            Some(builder),
            player
        ));
        let module = pathfind::ai_module(list, ally).expect("an AI module");
        let ModuleState::Ai(ai) = &mut list.objects[ally].modules[module].state else {
            unreachable!("an AI module");
        };
        ai.machine.as_mut().expect("a machine").state = AiStateId::Busy;
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            NO_ENEMY_OBJECT_OVERLAP,
            Some(builder),
            player
        ));
    });
}

/// `reference/ea-AIPlayer.cpp:1990-2070`: `valid` starts false and is never
/// set by the initial check, so an already legal site is still reported as
/// failed and zeroed.
#[test]
fn construction_zone_reports_an_initially_legal_site_as_failed() {
    with_game(|list, ctx, player, _| {
        let plan = ctx.things.find_index(b"Site").unwrap();
        let mut location = [200.0, 200.0, 5.0];
        assert!(
            !calc_closest_construction_zone_location(list, ctx, player, plan, &mut location)
                .unwrap()
        );
        assert_eq!(location, [0.0; 3]);
    });
}

/// `reference/ea-AIPlayer.cpp:2050-2070`: when the wiggle finds no legal
/// site, the location is zeroed on all three axes.
#[test]
fn construction_zone_zeroes_a_site_it_cannot_adjust() {
    with_game(|list, ctx, player, _| {
        let plan = ctx.things.find_index(b"Site").unwrap();
        // Every sample of the wiggle stays off the map.
        let mut location = [-1000.0, -1000.0, 12.0];
        assert!(
            !calc_closest_construction_zone_location(list, ctx, player, plan, &mut location)
                .unwrap()
        );
        assert_eq!(location, [0.0; 3]);
    });
}

/// `reference/ea-BuildAssistant.cpp:1005-1030`: `CLEAR_PATH` is gated on a
/// non-null builder, so a null check skips the path test; a dozer that
/// cannot reach the site fails it.
#[test]
fn clear_path_is_skipped_without_a_builder() {
    with_game(|list, ctx, player, _| {
        let builder = spawn(list, ctx, b"Dozer", player, [50.0, 200.0, 0.0]);
        // A full-height wall of impassable ground at x = 120, between the
        // dozer and the site.
        let [_, hy] = list.pathfinder.extent_hi;
        for y in 0..=hy {
            let at = (12 * (hy + 1) + y) as usize;
            list.pathfinder.cells[at].kind = CellType::Impassable;
        }
        list.pathfinder.zones.mark_zones_dirty(0);
        pathfind::process_pathfind_queue(list, ctx, 2).unwrap();
        let plan = ctx.things.find_index(b"Site").unwrap();
        let pos = [200.0, 200.0, 0.0];
        assert!(legal(list, ctx, pos, plan, CLEAR_PATH, None, player));
        assert!(!legal(
            list,
            ctx,
            pos,
            plan,
            CLEAR_PATH,
            Some(builder),
            player
        ));
    });
}

/// `reference/ea-Player.cpp:698-708`: the entry goes to the head with one
/// rebuild, its exact position and angle, the priority flag and the map
/// default automatic flag; the AI's build delay is untouched.
#[test]
fn add_to_priority_build_list_prepends_a_one_time_entry() {
    with_game(|_, ctx, _, player| {
        ctx.players.players[player].ai.as_mut().unwrap().build_delay = 7;
        let existing = BuildListInfo {
            template_name: b"Existing".to_vec(),
            location: [1.0, 2.0, 3.0],
            ..BuildListInfo::default()
        };
        ctx.players.players[player].build_list = vec![existing.clone()];

        add_to_priority_build_list(ctx, player, b"Site", [123.25, 456.5, 7.75], 1.25);

        let list = &ctx.players.players[player].build_list;
        assert_eq!(list.len(), 2);
        let entry = &list[0];
        assert_eq!(entry.template_name, b"Site");
        assert_eq!(entry.location, [123.25, 456.5, 7.75]);
        assert_eq!(entry.angle, 1.25);
        assert_eq!(entry.num_rebuilds, 1);
        assert!(entry.priority_build);
        assert!(entry.automatically_build);
        assert_eq!(list[1], existing);
        assert_eq!(
            ctx.players.players[player].ai.as_ref().unwrap().build_delay,
            7
        );
    });
}

/// `reference/ea-SidesList.cpp:964-987`: the map chunk never reads
/// `AutomaticallyBuild`, but the AIData `SkirmishBuildList` does, and the
/// adopted entry keeps it. A missing `AutomaticallyBuild` defaults to true.
#[test]
fn adopted_entries_keep_the_automatically_build_flag() {
    with_game(|list, ctx, player, _| {
        assert!(adopt_skirmish_build_list(list, ctx, player).unwrap());
        let entries = &ctx.players.players[player].build_list;
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].template_name, b"Site");
        assert_eq!(entries[0].location, [210.0, 220.0, 0.0]);
        assert_eq!(entries[0].num_rebuilds, 1);
        assert!(!entries[0].automatically_build);
        assert!(!entries[0].priority_build);
        assert_eq!(entries[1].template_name, b"Other");
        assert!(entries[1].automatically_build);
        assert!(!entries[1].priority_build);
    });
}
