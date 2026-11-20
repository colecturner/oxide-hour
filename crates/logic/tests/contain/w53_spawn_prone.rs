// `ProneUpdate`'s damage hook through `SpawnBehavior::onDamage`:
// `SlavedUpdate` and `MobMemberSlavedUpdate` tell a damaged slaver's
// slaves, and the slave's AI turns the slaver's damage into prone frames
// (reference/ea-ProneUpdate.cpp, reference/ea-SpawnBehavior.cpp:800-820,
// reference/ea-SlavedUpdate.cpp:105-111). The update's countdown and the
// effect clearing run through the real frame loop; the objects and their
// modules come from the real INI and object lifecycle.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::module::MODEL_CONDITION_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object CoweringSlaver
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 5000
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = CoweringSlave
    InitialBurst = 1
    ExitByBudding = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object PlainSlaver
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 5000
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = PlainSlave
    InitialBurst = 1
    ExitByBudding = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object StillSlaver
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 5000
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = StillSlave
    InitialBurst = 1
    ExitByBudding = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object CoweringSlave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
    ;nothing
  End
  Behavior = ProneUpdate ModuleTag_Prone
    DamageToFramesRatio = 2.5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
Object PlainSlave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
    ;nothing
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
Object StillSlave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
    ;nothing
  End
  Behavior = ProneUpdate ModuleTag_Prone
    DamageToFramesRatio = 2.5
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

/// The one slave a slaver's initial burst makes.
fn only_slave(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, slaver: usize) -> usize {
    run(list, ctx, 17);
    let spawn = list.objects[slaver]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
        .expect("a SpawnBehavior");
    let ids = spawn.spawn_ids.clone();
    assert_eq!(ids.len(), 1);
    list.find(ids[0]).expect("a living slave")
}

fn prone_frames(list: &ObjectList, object: usize) -> Option<i32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Prone { frames } => Some(frames),
            _ => None,
        })
}

fn condition(name: &str) -> u128 {
    1 << MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition") as u32
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn death_type(name: &str) -> usize {
    DEATH_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a death type")
}

/// `ActiveBody::attemptDamage`: the slaver's own damage callback, which
/// tells its slaves (`SpawnBehavior::onDamage`).
fn damage(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, amount: f32) {
    let info = DamageInfo {
        damage_type: damage_type("SMALL_ARMS"),
        death_type: death_type("NORMAL"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

/// `goProne` truncates the actual damage to an `Int` before the ratio:
/// 3.9 damage at 2.5 frames per point is the original's `Int(3.9) * 2.5`
/// = 7.5, truncated to 7 frames. Both effects start on the transition.
#[test]
fn slaver_damage_starts_the_slaves_prone_frames() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let slaver = spawn(list, ctx, b"CoweringSlaver", team);
        let slave = only_slave(list, ctx, slaver);
        damage(list, ctx, slaver, 3.9);

        assert_eq!(prone_frames(list, slave), Some(7));
        assert_ne!(
            list.objects[slave].module_conditions & condition("PRONE"),
            0
        );
        assert_ne!(
            list.objects[slave].status & status_bit("NO_ATTACK"),
            0,
            "going prone sets NO_ATTACK"
        );
    });
}

/// A slave already prone only extends its countdown; the effects stay on
/// until the frame loop reaches zero, which clears both of them.
#[test]
fn more_slaver_damage_extends_the_prone_and_the_update_clears_it() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let slaver = spawn(list, ctx, b"CoweringSlaver", team);
        let slave = only_slave(list, ctx, slaver);
        damage(list, ctx, slaver, 3.9);
        assert_eq!(prone_frames(list, slave), Some(7));
        damage(list, ctx, slaver, 2.0);
        assert_eq!(prone_frames(list, slave), Some(12));

        // One frame less than the countdown leaves it prone and its
        // effects on; the next frame reaches zero and clears them.
        run(list, ctx, 11);
        assert_eq!(prone_frames(list, slave), Some(1));
        assert_ne!(
            list.objects[slave].module_conditions & condition("PRONE"),
            0
        );
        run(list, ctx, 1);
        assert_eq!(prone_frames(list, slave), Some(0));
        assert_eq!(
            list.objects[slave].module_conditions & condition("PRONE"),
            0
        );
        assert_eq!(list.objects[slave].status & status_bit("NO_ATTACK"), 0);
    });
}

/// `aiGoProne` sends `AICMD_GO_PRONE` through `aiDoCommand`, whose
/// `isAllowedToRespondToAiCommands` rejects an effectively-dead object
/// (reference/ea-AIUpdate.cpp:2596-2602, :3944-3951), so a dead slave
/// does not go prone.
#[test]
fn a_dead_slave_does_not_go_prone() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let slaver = spawn(list, ctx, b"CoweringSlaver", team);
        let slave = only_slave(list, ctx, slaver);
        list.objects[slave].effectively_dead = true;

        damage(list, ctx, slaver, 3.9);

        assert_eq!(prone_frames(list, slave), Some(0));
        assert_eq!(
            list.objects[slave].module_conditions & condition("PRONE"),
            0
        );
        assert_eq!(list.objects[slave].status & status_bit("NO_ATTACK"), 0);
    });
}

/// `aiGoProne` needs the slave's AI: without one, the damage is not
/// turned into prone frames. `SpawnBehavior::onDamage` does not treat
/// that as an error.
#[test]
fn a_slave_without_ai_does_not_go_prone() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let slaver = spawn(list, ctx, b"StillSlaver", team);
        let slave = only_slave(list, ctx, slaver);
        damage(list, ctx, slaver, 3.9);

        assert_eq!(prone_frames(list, slave), Some(0));
        assert_eq!(
            list.objects[slave].module_conditions & condition("PRONE"),
            0
        );
        assert_eq!(list.objects[slave].status & status_bit("NO_ATTACK"), 0);
    });
}

/// A slave with AI but no `ProneUpdate` takes nothing.
#[test]
fn a_slave_without_prone_update_takes_nothing() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let slaver = spawn(list, ctx, b"PlainSlaver", team);
        let slave = only_slave(list, ctx, slaver);
        damage(list, ctx, slaver, 3.9);

        assert_eq!(prone_frames(list, slave), None);
        assert_eq!(
            list.objects[slave].module_conditions & condition("PRONE"),
            0
        );
    });
}
