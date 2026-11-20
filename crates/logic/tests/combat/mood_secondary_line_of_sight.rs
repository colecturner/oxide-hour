//! `PartitionFilterLineOfSight` in `AIUpdateInterface::getNextMoodTarget`'s
//! search: after the eye-to-eye terrain check, `isViewBlockedByObstacle`
//! goes on to `isAttackViewBlockedByObstacle`, which for a mobile attacker
//! checks the terrain from the top of the attacker to the victim's center
//! with `attacker->getCurrentWeapon()` (ea-AIPathfind.cpp:9384-9420). The
//! current weapon is whatever slot is current: a unit whose only weapon is
//! its SECONDARY, locked current by `LockWeaponCreate` like ShockWave's
//! Infantry general Tiger Shark, takes the check too, and passes over an
//! enemy it can see but not shoot.
//!
//! ShockWave crafted x1-twilight-ffa8, frame 4918: the Tiger Shark 1140's
//! approach looked for a target of opportunity; the original found the
//! Stinger site 629 (`getNextMoodTarget() - 1140 is attacking 629`), not
//! the Humvee 812 below the ridge in front of it, which the port's turret
//! took and fired at on 4925 (first divergence 4926).

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  AttackUsesLineOfSight = Yes
End
Weapon Cannon
  AttackRange = 200.0
  PrimaryDamage = 10.0
End
Locomotor Treads
  Surfaces = GROUND
  Appearance = TREADS
End
Object SecondaryTank
  KindOf = VEHICLE ATTACK_NEEDS_LINE_OF_SIGHT
  VisionRange = 300.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Conditions = None
    Weapon = SECONDARY Cannon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
  End
  Behavior = LockWeaponCreate ModuleTag_Lock
    SlotToLock = SECONDARY
  End
  Locomotor = SET_NORMAL Treads
  Geometry = BOX
  GeometryMajorRadius = 4.0
  GeometryMinorRadius = 4.0
  GeometryHeight = 8.0
End
Object PrimaryTank
  KindOf = VEHICLE ATTACK_NEEDS_LINE_OF_SIGHT
  VisionRange = 300.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Cannon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
  End
  Locomotor = SET_NORMAL Treads
  Geometry = BOX
  GeometryMajorRadius = 4.0
  GeometryMinorRadius = 4.0
  GeometryHeight = 8.0
End
Object Target
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4.0
  GeometryMinorRadius = 4.0
  GeometryHeight = 8.0
End
";

/// The ridge's height-map value: 7.5 high, under the eye-to-eye line at 8
/// (with the half-unit fudge) but over the line from the shooter's top to
/// the near target's center, which falls from 8 to 4.
const RIDGE: u8 = 12;

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A neutral player, a human and a computer, all America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    assert!(data.ai_data.attack_uses_line_of_sight);
    // The mood search reaches the unit's vision range.
    data.ai_data.guard_outer_modifier_ai = 1.0;
    data.ai_data.guard_outer_modifier_human = 1.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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

/// A 41x41 map, flat but for a ridge across columns 13..=15 of rows
/// 15..=25 when asked, which stands between (100, 200) and (180, 200) but
/// not between (100, 200) and (100, 300).
fn with_game<F>(ridge: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Computer)
        .expect("a computer player");
    let mut heights = vec![0; 41 * 41];
    if ridge {
        for y in 15..=25 {
            for x in 13..=15 {
                heights[y * 41 + x] = RIDGE;
            }
        }
    }
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: heights,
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
    f(&mut list, &mut ctx, human, computer);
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

fn ai_mut(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn attack_goal(list: &ObjectList, object: usize) -> Option<ObjectId> {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    match &state.machine.as_ref()?.state {
        AiStateId::Attack(attack) => Some(attack.goal),
        _ => None,
    }
}

/// The idle computer `shooter` at (100, 200) looks for a target once, with
/// a near target at (180, 200) and a far one at (100, 300). Returns which
/// it attacks: (near, far, goal).
fn acquire(shooter: &[u8], ridge: bool) -> (Option<ObjectId>, ObjectId, ObjectId) {
    let mut result = None;
    with_game(ridge, |list, ctx, human, computer| {
        for (a, b) in [(human, computer), (computer, human)] {
            ctx.players.players[a]
                .relations
                .insert(b, Relationship::Enemies);
        }
        let unit = spawn(list, ctx, shooter, team(ctx, computer), [100.0, 200.0, 0.0]);
        // As if built: the Tiger Shark's `LockWeaponCreate` makes the
        // SECONDARY slot current for good.
        oxide_hour_logic::upgrade::on_build_complete(list, unit, ctx).unwrap();
        let slot = usize::from(shooter == b"SecondaryTank");
        assert_eq!(list.objects[unit].weapon_set.current, slot);
        let near = spawn(list, ctx, b"Target", team(ctx, human), [180.0, 200.0, 0.0]);
        let far = spawn(list, ctx, b"Target", team(ctx, human), [100.0, 300.0, 0.0]);
        for object in [unit, near, far] {
            assert_eq!(list.objects[object].position[2], 0.0, "on flat ground");
        }
        ctx.frame = 1;
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        let state = ai_mut(list, unit);
        state.next_mood_check_time = 0;
        state.randomly_offset_mood_check = false;

        update_objects(list, ctx).unwrap();

        result = Some((
            attack_goal(list, unit),
            list.objects[near].id,
            list.objects[far].id,
        ));
    });
    result.expect("the game ran")
}

#[test]
fn the_ridge_clears_the_eyes_but_not_the_firing_line() {
    let ridge = f32::from(RIDGE) * MAP_HEIGHT_SCALE;
    assert!(
        ridge <= 8.0 + 0.5,
        "under the eye-to-eye line, with the fudge"
    );
    assert!(
        ridge > 6.0,
        "over the firing line where it leaves the ridge"
    );
}

#[test]
fn with_no_ridge_both_take_the_nearer_target() {
    for shooter in [&b"SecondaryTank"[..], b"PrimaryTank"] {
        let (goal, near, _) = acquire(shooter, false);
        assert_eq!(goal, Some(near), "{}", String::from_utf8_lossy(shooter));
    }
}

#[test]
fn a_primary_weapon_passes_over_a_target_it_cannot_shoot_over_a_ridge() {
    let (goal, _, far) = acquire(b"PrimaryTank", true);
    assert_eq!(goal, Some(far));
}

#[test]
fn a_secondary_only_weapon_also_checks_its_firing_line() {
    // `getCurrentWeapon()` is the SECONDARY slot's cannon: the near target
    // in sight over the ridge is still out of the line of fire.
    let (goal, _, far) = acquire(b"SecondaryTank", true);
    assert_eq!(goal, Some(far));
}
