//! Disguised, stealthed targets in the AI's mood scan: a bomb truck is
//! attackable only while its disguise's controlling player is the
//! attacker's enemy, and an invalid disguise player index leaves it
//! attackable as the original's null `getNthPlayer` did.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::stealth;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DeathType = NORMAL
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
End
Object Hunter
  KindOf = INFANTRY
  VisionRange = 200.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 666
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
End
Object BombTruck
  KindOf = VEHICLE DISGUISER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    DisguisesAsTeam = Yes
    DisguiseTransitionTime = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
Object LookModel
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    // A mood's range is vision times this modifier; the game data's is 0.
    data.ai_data.guard_outer_modifier_ai = 2.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Computer", false),
        ("Human", true),
        ("Ally", false),
    ] {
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
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let player1 = players
        .players
        .iter()
        .position(|p| p.name == b"Computer")
        .expect("player 1");
    let player2 = players
        .players
        .iter()
        .position(|p| p.name == b"Human")
        .expect("player 2");
    let player3 = players
        .players
        .iter()
        .position(|p| p.name == b"Ally")
        .expect("player 3");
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
    f(&mut list, &mut ctx, player1, player2, player3);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

fn set_allies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Allies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Allies);
}

fn attack_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => match &state.machine.as_ref()?.state {
            iron_dunes_logic::module::AiStateId::Attack(attack) => Some(attack.goal),
            _ => None,
        },
        _ => unreachable!("an AI module"),
    }
}

/// Disguise the truck as `model`'s controlling player through the real
/// `StealthUpdate::disguiseAsObject` entry point, then step until the
/// transition has made it disguised and stealthed.
fn disguise_as(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, truck: usize, model: usize) {
    stealth::disguise_as_object(list, ctx, truck, Some(model)).unwrap();
    for _ in 0..4 {
        update_objects(list, ctx).unwrap();
    }
    let status = &list.objects[truck].status;
    assert_ne!(
        status & iron_dunes_logic::death::status_bit("DISGUISED"),
        0,
        "the truck takes the look"
    );
    assert_ne!(
        status & iron_dunes_logic::death::status_bit("STEALTHED"),
        0,
        "the disguised truck is stealthed"
    );
}

/// Let the newly made hunter take its first idle mood scan over the
/// updated partition.
fn scan(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    partition::update(list, ctx).unwrap();
    // A module wakes on the frame after creation, so the first update
    // registers the hunter's AI and the second runs its idle mood scan.
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

#[test]
fn a_truck_disguised_as_an_enemy_is_acquired() {
    with_game(|list, ctx, player1, player2, _player3| {
        set_enemies(ctx, player1, player2);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player2),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), Some(list.objects[truck].id));
    });
}

#[test]
fn a_truck_disguised_as_an_ally_is_not_acquired_and_the_scan_is_ok() {
    with_game(|list, ctx, player1, player2, player3| {
        set_enemies(ctx, player1, player2);
        set_allies(ctx, player1, player3);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player3),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), None);
    });
}

#[test]
fn an_invalid_disguise_player_index_is_treated_as_allowed() {
    with_game(|list, ctx, player1, player2, _player3| {
        set_enemies(ctx, player1, player2);
        let truck = spawn(
            list,
            ctx,
            b"BombTruck",
            team(ctx, player2),
            [110.0, 100.0, 0.0],
        );
        let model = spawn(
            list,
            ctx,
            b"LookModel",
            team(ctx, player2),
            [1000.0, 1000.0, 0.0],
        );
        disguise_as(list, ctx, truck, model);
        // The original keeps a stale `m_disguised` with a null player
        // index, and `getNthPlayer(-1)` answers null, so the target is
        // still allowed.
        let truck_module = list.objects[truck]
            .modules
            .iter()
            .position(|m| {
                matches!(
                    m.state,
                    ModuleState::Stealth {
                        disguised: true,
                        ..
                    }
                )
            })
            .expect("a disguised stealth module");
        match &mut list.objects[truck].modules[truck_module].state {
            ModuleState::Stealth {
                disguise_as_player_index,
                ..
            } => *disguise_as_player_index = -1,
            _ => unreachable!("a stealth module"),
        }
        let hunter = spawn(
            list,
            ctx,
            b"Hunter",
            team(ctx, player1),
            [100.0, 100.0, 0.0],
        );
        scan(list, ctx);

        assert_eq!(attack_goal(list, hunter), Some(list.objects[truck].id));
    });
}
