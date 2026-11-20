// `GenerateMinefieldBehavior::update`'s EMP replacement: a generated,
// upgradable field that sees `Upgrade_ChinaEMPMines` completed destroys its
// tracked mines, clears the list, marks itself ungenerated and places the
// upgraded mines, then sleeps forever on its next update. Without the
// upgrade, or before the field was generated, nothing is replaced.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::{GenerateMinefield, MinefieldGlobals};
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::update_obj_values_from_map_properties;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Upgrade Upgrade_ChinaMines
  Type = OBJECT
End
Upgrade Upgrade_ChinaEMPMines
  Type = OBJECT
End
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  ClipSize = 0
End
Object StandardMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    NumVirtualMines = 8
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 1.0
End
Object EMPMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    NumVirtualMines = 8
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 1.0
End
Object ChinaBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    UpgradedTriggeredBy = Upgrade_ChinaEMPMines
    MineName = StandardMine
    UpgradedMineName = EMPMine
    Upgradable = Yes
    DistanceAroundObject = 30
    SmartBorder = Yes
    SmartBorderSkipInterior = No
    AlwaysCircular = Yes
    RandomJitter = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object NonUpgradableBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    TriggeredBy = Upgrade_ChinaMines
    UpgradedTriggeredBy = Upgrade_ChinaEMPMines
    MineName = StandardMine
    UpgradedMineName = EMPMine
    Upgradable = No
    DistanceAroundObject = 30
    SmartBorder = Yes
    SmartBorderSkipInterior = No
    AlwaysCircular = Yes
    RandomJitter = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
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
            DictValue::AsciiString("FactionChina".into()),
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
    let team = players.players[1].default_team.expect("a team");
    let mut list = ObjectList::default();
    // A partition with no cell contents yet: the building's own structure
    // does not block the interior or first ring of its field.
    list.partition.init(&data.global_data, None);
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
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
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
) -> usize {
    let building = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, building, [100.0, 100.0, 0.0]).unwrap();
    building
}

/// The real map-property grant of an upgrade, which runs the minefield's
/// upgrade implementation and/or records the completed upgrade mask.
fn grant(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    upgrade: &[u8],
) -> std::io::Result<()> {
    let mut properties = Dict::default();
    let key = ctx.name_keys.name_to_key(b"objectGrantUpgrade0");
    properties.set(key, DictValue::AsciiString(upgrade.to_vec()));
    update_obj_values_from_map_properties(list, building, &properties, ctx)
}

fn generate(list: &ObjectList, building: usize) -> &GenerateMinefield {
    list.objects[building]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(state) => Some(&**state),
            _ => None,
        })
        .expect("a GenerateMinefieldBehavior")
}

fn module(list: &ObjectList, building: usize) -> usize {
    list.objects[building]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::GenerateMinefield(_)))
        .expect("a GenerateMinefieldBehavior")
}

fn next_frame(list: &ObjectList, building: usize) -> u32 {
    list.objects[building].modules[module(list, building)]
        .update
        .expect("the field's update schedule")
        .next_call_frame()
}

fn live_count(list: &ObjectList) -> usize {
    list.objects.iter().filter(|o| o.id != INVALID_ID).count()
}

#[test]
fn emp_upgrade_replaces_the_generated_mines() {
    with_game(|list, ctx, team| {
        let building = spawn_building(list, ctx, b"ChinaBuilding", team);
        grant(list, ctx, building, b"Upgrade_ChinaMines").unwrap();

        let state = generate(list, building);
        // 1 centre + ceil(2 pi 10 / 10) = 7 at radius 10 +
        // ceil(2 pi 20 / 10) = 13 at radius 20.
        assert_eq!(state.mine_list.len(), 21);
        assert!(state.generated);
        assert!(!state.upgraded);
        let old_ids = state.mine_list.clone();
        let old_positions: Vec<[f32; 3]> = old_ids
            .iter()
            .map(|&id| list.objects[list.find(id).expect("a generated mine")].position)
            .collect();
        assert_eq!(old_positions[0], [100.0, 100.0, 0.0]);
        assert_eq!(old_positions[1], [110.0, 100.0, 0.0]);
        assert_eq!(old_positions.len(), 21);
        assert_eq!(live_count(list), 22, "the building and its 21 mines");

        grant(list, ctx, building, b"Upgrade_ChinaEMPMines").unwrap();
        update_objects(list, ctx).unwrap();

        for &id in &old_ids {
            assert!(list.find(id).is_none(), "the old mine id is no longer live");
        }
        let state = generate(list, building);
        assert!(state.upgraded);
        assert!(state.generated);
        assert_eq!(state.mine_list.len(), 21);
        assert_eq!(live_count(list), 22, "21 new mines and the building");
        let new_positions: Vec<[f32; 3]> = state
            .mine_list
            .iter()
            .map(|&id| {
                let index = list.find(id).expect("a replacement mine");
                assert_eq!(
                    ctx.things.templates[list.objects[index].template]
                        .name
                        .as_slice(),
                    b"EMPMine"
                );
                list.objects[index].position
            })
            .collect();
        assert_eq!(new_positions, old_positions, "jitter 0 keeps the places");
        assert_eq!(new_positions[1], [110.0, 100.0, 0.0]);

        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(
            live_count(list),
            22,
            "the upgraded field places nothing more"
        );
        assert_eq!(generate(list, building).mine_list.len(), 21);
        assert_eq!(next_frame(list, building), UPDATE_SLEEP_FOREVER);
    });
}

#[test]
fn non_upgradable_field_ignores_the_upgrade() {
    with_game(|list, ctx, team| {
        let building = spawn_building(list, ctx, b"NonUpgradableBuilding", team);
        grant(list, ctx, building, b"Upgrade_ChinaMines").unwrap();
        assert!(generate(list, building).generated);
        assert!(generate(list, building).mine_list.is_empty());
        let live_before = live_count(list);
        assert_eq!(live_before, 22, "the non-upgradable field still generates");

        grant(list, ctx, building, b"Upgrade_ChinaEMPMines").unwrap();
        update_objects(list, ctx).unwrap();

        let state = generate(list, building);
        assert!(state.generated, "the generated flag is unchanged");
        assert!(!state.upgraded, "the field never upgrades");
        assert!(state.mine_list.is_empty());
        assert_eq!(live_count(list), live_before, "no mine is replaced");
        let emp = template(ctx, b"EMPMine");
        assert!(
            list.objects
                .iter()
                .all(|o| o.id == INVALID_ID || o.template != emp),
            "the old StandardMines are still there"
        );
        assert_eq!(next_frame(list, building), UPDATE_SLEEP_FOREVER);
    });
}

#[test]
fn never_generated_field_does_nothing() {
    with_game(|list, ctx, team| {
        let building = spawn_building(list, ctx, b"ChinaBuilding", team);
        grant(list, ctx, building, b"Upgrade_ChinaEMPMines").unwrap();
        let live_before = live_count(list);
        assert_eq!(live_before, 1, "only the building");

        update_objects(list, ctx).unwrap();

        let state = generate(list, building);
        assert!(!state.generated);
        assert!(!state.upgraded);
        assert!(state.mine_list.is_empty());
        assert_eq!(
            live_count(list),
            live_before,
            "the EMP upgrade places nothing"
        );
        assert_eq!(next_frame(list, building), 3, "it keeps watching");
    });
}
