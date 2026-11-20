// `SpawnBehavior::reclaimOrphanSpawn` and `createSpawn`: retail's orphan
// search never runs (`prevName` starts empty and is only assigned after a
// search, so every non-empty template name is skipped), so a spawner with
// `CanReclaimOrphans` still makes a new object. The distances below are the
// source's: ten units to the near orphan and two hundred to the far one;
// the objects go through the real INI and object lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::spawn::Spawn;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object ReclaimSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = OrphanDrone
    CanReclaimOrphans = Yes
    SpawnedRequireSpawner = Yes
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object NoReclaimSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = OrphanDrone
    CanReclaimOrphans = No
    SpawnedRequireSpawner = Yes
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object OneShotSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = OrphanDrone
    CanReclaimOrphans = Yes
    OneShot = Yes
    SpawnedRequireSpawner = Yes
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DuplicateReclaimSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnReplaceDelay = 30000
    SpawnTemplateName = OrphanDrone
    SpawnTemplateName = OrphanDrone
    CanReclaimOrphans = Yes
    SpawnedRequireSpawner = Yes
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object OrphanDrone
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  BuildVariations = OrphanDroneVariant
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object OrphanDroneVariant
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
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
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let mut list = ObjectList::default();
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
    f(&mut list, &mut ctx, human);
}

fn place(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn spawn_of(list: &ObjectList, object: usize) -> &Spawn {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

/// The slave's `SlavedUpdate` slaver and guard point.
fn slaved(list: &ObjectList, object: usize) -> (ObjectId, [f32; 3]) {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Slaved {
                slaver,
                guard_point_offset,
                ..
            } => Some((slaver, guard_point_offset)),
            _ => None,
        })
        .expect("a SlavedUpdate")
}

/// A site and two orphans of the same template: ten units east and two
/// hundred units east, in the source's order (the site, then the orphans).
fn site_and_orphans(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    site_name: &[u8],
) -> (usize, usize, usize, usize) {
    let team = ctx.players.players[player]
        .default_team
        .expect("a default team");
    let site = place(list, ctx, site_name, team, [100.0, 100.0, 0.0]);
    let near = place(list, ctx, b"OrphanDrone", team, [110.0, 100.0, 0.0]);
    let far = place(list, ctx, b"OrphanDrone", team, [300.0, 100.0, 0.0]);
    (site, near, far, team)
}

#[test]
fn a_can_reclaim_spawner_still_makes_a_new_spawn_in_retail() {
    with_game(|list, ctx, human| {
        let (site, near, far, _) = site_and_orphans(list, ctx, human, b"ReclaimSite");
        let site_id = list.objects[site].id;
        let count = list.objects.len();

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        // The original's search never visits the player's objects, so both
        // orphans stay orphans and a new object is made instead.
        assert_eq!(list.objects.len(), count + 1);
        assert_eq!(list.objects[near].producer, INVALID_ID);
        assert_eq!(list.objects[far].producer, INVALID_ID);
        assert_eq!(slaved(list, near).0, INVALID_ID);
        assert_eq!(slaved(list, far).0, INVALID_ID);
        let spawn = spawn_of(list, site);
        assert_eq!(spawn.spawn_ids.len(), 1);
        let made = list.find(spawn.spawn_ids[0]).expect("a new spawn");
        assert_ne!(made, near);
        assert_ne!(made, far);
        assert_eq!(list.objects[made].producer, site_id);
        assert_eq!(slaved(list, made).0, site_id);
        let variant = ctx.things.find_index(b"OrphanDroneVariant").unwrap();
        assert_eq!(list.objects[made].template, variant);
        assert_eq!(spawn_of(list, site).template_index, 0);
    });
}

#[test]
fn a_spawner_that_cannot_reclaim_makes_a_new_spawn() {
    with_game(|list, ctx, human| {
        let (site, near, far, _) = site_and_orphans(list, ctx, human, b"NoReclaimSite");
        let site_id = list.objects[site].id;
        let count = list.objects.len();

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects.len(), count + 1);
        assert_eq!(list.objects[near].producer, INVALID_ID);
        assert_eq!(list.objects[far].producer, INVALID_ID);
        assert_eq!(slaved(list, near).0, INVALID_ID);
        assert_eq!(slaved(list, far).0, INVALID_ID);
        let spawn = spawn_of(list, site);
        assert_eq!(spawn.spawn_ids.len(), 1);
        let made = list.find(spawn.spawn_ids[0]).expect("a new spawn");
        assert_ne!(made, near);
        assert_ne!(made, far);
        assert_eq!(list.objects[made].producer, site_id);
        let variant = ctx.things.find_index(b"OrphanDroneVariant").unwrap();
        assert_eq!(list.objects[made].template, variant);
    });
}

#[test]
fn a_one_shot_spawner_does_not_reclaim_orphans() {
    with_game(|list, ctx, human| {
        let (site, near, far, _) = site_and_orphans(list, ctx, human, b"OneShotSite");
        let site_id = list.objects[site].id;
        let count = list.objects.len();

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects.len(), count + 1);
        assert_eq!(list.objects[near].producer, INVALID_ID);
        assert_eq!(list.objects[far].producer, INVALID_ID);
        assert_eq!(slaved(list, near).0, INVALID_ID);
        assert_eq!(slaved(list, far).0, INVALID_ID);
        let spawn = spawn_of(list, site);
        assert_eq!(spawn.spawn_ids.len(), 1);
        let made = list.find(spawn.spawn_ids[0]).expect("a new spawn");
        assert_eq!(list.objects[made].producer, site_id);
        assert_eq!(spawn.one_shot_countdown, 0);
        assert!(!spawn.active);
    });
}

#[test]
fn a_duplicate_spawn_template_name_still_makes_a_new_spawn_and_advances() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let site = place(
            list,
            ctx,
            b"DuplicateReclaimSite",
            team,
            [100.0, 100.0, 0.0],
        );
        let site_id = list.objects[site].id;
        let near = place(list, ctx, b"OrphanDrone", team, [110.0, 100.0, 0.0]);
        let count = list.objects.len();

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        assert_eq!(list.objects.len(), count + 1);
        assert_eq!(list.objects[near].producer, INVALID_ID);
        let spawn = spawn_of(list, site);
        assert_eq!(spawn.spawn_ids.len(), 1);
        let made = list.find(spawn.spawn_ids[0]).expect("a new spawn");
        assert_ne!(made, near);
        assert_eq!(list.objects[made].producer, site_id);
        // A new object moves the iterator from the first duplicate to the
        // second; an adopted orphan would have left it at the first.
        assert_eq!(spawn_of(list, site).template_index, 1);
    });
}
