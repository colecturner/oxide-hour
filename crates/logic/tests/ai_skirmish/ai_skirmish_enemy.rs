// `AISkirmishPlayer::acquireEnemy`/`getAiEnemy` and the skirmish branch of
// `AIPlayer::findSupplyCenter`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::is_supply_source_safe;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Object Raider
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Stash
  KindOf = STRUCTURE SUPPLY_SOURCE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 20
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A game whose named sides are all skirmish computers (player 0 is the
/// neutral player), on a map large enough for the far enemy center.
fn with_game<F>(names: &[&str], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.ai_data.supply_center_safe_radius = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in names {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(
            b"playerName",
            DictValue::AsciiString(name.as_bytes().into()),
        );
        set(b"playerIsHuman", DictValue::Bool(false));
        set(b"multiplayerIsLocal", DictValue::Bool(*name == names[0]));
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
    for from in 1..players.player_count {
        for to in 1..players.player_count {
            if from != to {
                players.players[from].set_player_relationship(to, Relationship::Enemies);
            }
        }
    }
    let height_map = WorldHeightMap {
        width: 111,
        height: 111,
        data: vec![0; 111 * 111],
        boundaries: vec![(110, 110)],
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
    f(&mut list, &mut ctx);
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

/// A healthy enemy player: a command center and a unit at the same spot, so
/// neither `hasAnyUnits` nor `hasAnyBuildFacility` lowers its priority and
/// the structure bounds' center is exactly `position`.
fn spawn_enemy(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    position: [f32; 3],
) -> usize {
    let base = spawn(list, ctx, b"EnemyBase", player, position);
    spawn(list, ctx, b"Raider", player, position);
    base
}

/// Stop the named players' own five-second rechecks, so a test's chosen
/// `current_enemy` is what another AI's inner loop sees.
fn hold_enemy_rechecks(ctx: &mut NewObjectContext<'_>, players: &[usize]) {
    for &player in players {
        ctx.players.players[player]
            .ai
            .as_mut()
            .unwrap()
            .frame_to_check_enemy = 1_000_000;
    }
}

#[test]
fn a_skirmish_player_rechecks_its_enemy_every_five_seconds() {
    with_game(&["Self", "First", "Second"], |list, ctx| {
        let (player, first, second) = (1, 2, 3);
        let first_base = spawn(list, ctx, b"EnemyBase", first, [100.0, 100.0, 0.0]);
        let first_raider = spawn(list, ctx, b"Raider", first, [100.0, 100.0, 0.0]);
        spawn_enemy(list, ctx, second, [400.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // The first query acquires the nearer enemy player.
        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(first));

        // Move the first enemy's structure far away and kill its only unit,
        // so it is in bad shape and the five-second recheck may replace it.
        set_position(list, ctx, first_base, [1000.0, 1000.0, 0.0]).unwrap();
        destroy_object(list, ctx, first_raider).unwrap();
        ctx.frame = 149;
        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(first));

        // The next query is one frame after the five-second recheck.
        ctx.frame = 150;
        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(second));
    });
}

#[test]
fn a_healthy_current_enemy_is_kept_even_when_another_is_closer() {
    with_game(&["Self", "First", "Second"], |list, ctx| {
        let (player, first, second) = (1, 2, 3);
        let first_base = spawn_enemy(list, ctx, first, [100.0, 0.0, 0.0]);
        spawn_enemy(list, ctx, second, [300.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(first));

        // The current enemy stays healthy, but its only structure moves far
        // enough that the second enemy is much closer. `acquireEnemy`'s
        // healthy-current-enemy shortcut keeps the first; without it the
        // recheck would take the second.
        set_position(list, ctx, first_base, [1000.0, 1000.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        ctx.frame = 150;
        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(first));
    });
}

#[test]
fn another_ai_targeting_an_enemy_penalises_it_by_500_squared() {
    // The original's case: another skirmish AI already targets A, so A's
    // 10,000 becomes 260,000 and B at 90,000 is chosen.
    with_game(&["Self", "Other", "A", "B"], |list, ctx| {
        let (player, other, a, b) = (1, 2, 3, 4);
        spawn_enemy(list, ctx, a, [100.0, 0.0, 0.0]);
        spawn_enemy(list, ctx, b, [300.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other, a, b]);
        ctx.players.players[other].current_enemy = Some(a);
        ctx.players.players[a].current_enemy = Some(other);
        ctx.players.players[b].current_enemy = Some(other);

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(b));
    });

    // B is just below 10,000 + 500*500, so a smaller penalty would make A
    // win: the lower bound is 249,999.96875.
    with_game(&["Self", "Other", "A", "B"], |list, ctx| {
        let (player, other, a, b) = (1, 2, 3, 4);
        spawn_enemy(list, ctx, a, [100.0, 0.0, 0.0]);
        // The square is exactly 259,999.96875 in f32.
        spawn_enemy(list, ctx, b, [f32::from_bits(0x43fe_f372), 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other, a, b]);
        ctx.players.players[other].current_enemy = Some(a);
        ctx.players.players[a].current_enemy = Some(other);
        ctx.players.players[b].current_enemy = Some(other);

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(b));
    });

    // B is just above 10,000 + 500*500, so a larger penalty would make B win:
    // the upper bound is 250,000.03125.
    with_game(&["Self", "Other", "A", "B"], |list, ctx| {
        let (player, other, a, b) = (1, 2, 3, 4);
        spawn_enemy(list, ctx, a, [100.0, 0.0, 0.0]);
        spawn_enemy(list, ctx, b, [f32::from_bits(0x43fe_f374), 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other, a, b]);
        ctx.players.players[other].current_enemy = Some(a);
        ctx.players.players[a].current_enemy = Some(other);
        ctx.players.players[b].current_enemy = Some(other);

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(a));
    });
}

#[test]
fn a_skirmish_ai_targeting_us_rewards_its_enemy_candidate_by_25_squared() {
    // The original's arrangement: another skirmish AI targets us, A is at
    // 10,000 and B at 90,000, so A wins. Both candidates get the 625 bonus,
    // so this case alone cannot see the term.
    with_game(&["Self", "Other", "A", "B"], |list, ctx| {
        let (player, other, a, b) = (1, 2, 3, 4);
        spawn_enemy(list, ctx, a, [100.0, 0.0, 0.0]);
        spawn_enemy(list, ctx, b, [300.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other, a, b]);
        ctx.players.players[other].current_enemy = Some(player);
        ctx.players.players[a].current_enemy = Some(other);
        ctx.players.players[b].current_enemy = Some(other);

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(a));
    });

    // The inner loop skips the candidate itself, so A targeting us gives B
    // (and not A) the 625 bonus. A is at 10,000; B is at 10,624. B's
    // 10,624 - 625 = 9,999 beats A, while without the bonus A wins. This
    // bounds the term above 624.
    with_game(&["Self", "Other", "A", "B"], |list, ctx| {
        let (player, other, a, b) = (1, 2, 3, 4);
        spawn_enemy(list, ctx, a, [100.0, 0.0, 0.0]);
        spawn_enemy(list, ctx, b, [f32::from_bits(0x42ce_2545), 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other, a, b]);
        ctx.players.players[a].current_enemy = Some(player);
        ctx.players.players[b].current_enemy = None;
        ctx.players.players[other].current_enemy = None;

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(b));
    });

    // B is at 10,625.0009765625; the bonus leaves 10,000.0009765625, so A
    // keeps the tie-break and wins. A term of 626 or more would give B the
    // win, bounding it below 626.
    with_game(&["Self", "Other", "A", "B"], |list, ctx| {
        let (player, other, a, b) = (1, 2, 3, 4);
        spawn_enemy(list, ctx, a, [100.0, 0.0, 0.0]);
        spawn_enemy(list, ctx, b, [f32::from_bits(0x42ce_27c1), 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other, a, b]);
        ctx.players.players[a].current_enemy = Some(player);
        ctx.players.players[b].current_enemy = None;
        ctx.players.players[other].current_enemy = None;

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(a));
    });
}

#[test]
fn the_retaliation_bonus_is_clamped_at_zero() {
    // Two skirmish AIs target us, so every candidate gets two 625 bonuses.
    // A is at 500 and B at 300: raw scores are -750 and -950. Clamped to
    // zero both tie, and A is seen first; without the clamp the nearer B's
    // -950 wins. A is also within 625 of our base.
    with_game(&["Self", "Other1", "Other2", "A", "B"], |list, ctx| {
        let (player, other1, other2, a, b) = (1, 2, 3, 4, 5);
        spawn_enemy(list, ctx, a, [f32::from_bits(0x41b2_e2ac), 0.0, 0.0]);
        spawn_enemy(list, ctx, b, [f32::from_bits(0x418a_9067), 0.0, 0.0]);
        partition::update(list, ctx).unwrap();
        hold_enemy_rechecks(ctx, &[other1, other2, a, b]);
        ctx.players.players[other1].current_enemy = Some(player);
        ctx.players.players[other2].current_enemy = Some(player);
        ctx.players.players[a].current_enemy = None;
        ctx.players.players[b].current_enemy = None;

        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(a));
    });
}

#[test]
fn a_warehouse_closer_to_the_enemy_than_us_is_rejected() {
    with_game(&["Self", "Enemy"], |list, ctx| {
        let (player, enemy) = (1, 2);
        // The enemy's structure center is [400, 0]; its raider is near the
        // second warehouse position so the accepted warehouse is unsafe.
        spawn_enemy(list, ctx, enemy, [400.0, 0.0, 0.0]);
        spawn(list, ctx, b"Raider", enemy, [120.0, 0.0, 0.0]);
        let warehouse = spawn(list, ctx, b"Stash", player, [300.0, 0.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // 90,000 * 0.4 = 36,000 > 10,000 * 0.6 = 6,000: no candidate.
        assert!(is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
        assert_eq!(ctx.players.players[player].current_enemy, Some(enemy));

        // 10,000 * 0.4 = 4,000 < 90,000 * 0.6 = 54,000: accepted, but the
        // enemy raider beside it makes the source unsafe.
        set_position(list, ctx, warehouse, [100.0, 0.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        assert!(!is_supply_source_safe(list, &mut *ctx, player, 200).unwrap());
    });
}
