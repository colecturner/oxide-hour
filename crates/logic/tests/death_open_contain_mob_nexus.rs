// `OpenContain::onDie`, a plain `OpenContain` and the inheriting
// `MobNexusContain` (whose only override is `onRemoving`), and the
// `CreateCrateDie` ownership rule (`reference/ea-OpenContain.cpp:857-874`,
// `reference/ea-MobNexusContain.cpp:230-315`,
// `reference/ea-CreateCrateDie.cpp:70-126`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DEATH_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::properties::{set_disabled, DISABLED_HELD};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
CrateData Crate_Owned
  CreationChance = 1.0
  OwnedByMaker = Yes
  CrateObject = Goods 1.0
End
CrateData Crate_Plain
  CreationChance = 1.0
  CrateObject = Goods 1.0
End
Object Goods
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 3
End
Object TestOpenContain
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OpenContain ModuleTag_Contain
    ContainMax = 5
    DamagePercentToUnits = 50%
    BurnedDeathToUnits = No
  End
  Behavior = DestroyDie ModuleTag_Destroy
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 10
End
Object TestOpenContainMux
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OpenContain ModuleTag_Contain
    ContainMax = 5
    DamagePercentToUnits = 50%
    DeathTypes = NONE +BURNED
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 10
End
Object TestMobNexus
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 5
    ScatterNearbyOnExit = No
    OrientLikeContainerOnExit = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 10
End
Object TestMobNexusScatter
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 5
    DamagePercentToUnits = 50%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 10
End
Object TestRider
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object TestCrateMakerPlain
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = CreateCrateDie ModuleTag_Death
    CrateData = Crate_Plain
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object TestCrateMakerOwned
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = CreateCrateDie ModuleTag_Death
    CrateData = Crate_Owned
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let (neutral, team) = (
        players.players[0].default_team.expect("the neutral team"),
        players.players[1].default_team.expect("a player team"),
    );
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
    f(&mut list, &mut ctx, neutral, team);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

/// `OpenContain::onDie` of a plain container: the configured share of each
/// rider's greatest health, then `removeAllContained` at the container's
/// position and layer.
#[test]
fn a_plain_open_contain_hurts_and_puts_out_its_riders_on_death() {
    with_game(|list, ctx, _, team| {
        let container = spawn(list, ctx, b"TestOpenContain", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"TestRider", team, [130.0, 130.0, 0.0]);
        list.objects[rider].contained_by = Some(container);
        list.objects[rider].contained_by_frame = 7;
        list.objects[rider].status |= status_bit("MASKED") | status_bit("UNSELECTABLE");

        attempt_damage(list, ctx, container, &lethal("NORMAL")).unwrap();

        assert_eq!(health(&list.objects[rider]), 50.0);
        assert!(!list.objects[rider].effectively_dead);
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[rider].contained_by_frame, 0);
        assert_eq!(
            list.objects[rider].position,
            list.objects[container].position
        );
        assert_eq!(list.objects[rider].layer, list.objects[container].layer);
        assert_eq!(
            list.objects[rider].status & (status_bit("MASKED") | status_bit("UNSELECTABLE")),
            0
        );

        update_objects(list, ctx).unwrap();
        assert!(!list.is_live(container));
        assert!(list.is_live(rider));
    });
}

/// The die mux is checked first: a `NORMAL` death of the mux container
/// leaves its rider untouched and still contained.
#[test]
fn a_non_applicable_die_mux_leaves_the_open_contain_riders_alone() {
    with_game(|list, ctx, _, team| {
        let container = spawn(list, ctx, b"TestOpenContainMux", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"TestRider", team, [130.0, 130.0, 0.0]);
        list.objects[rider].contained_by = Some(container);
        list.objects[rider].contained_by_frame = 7;

        attempt_damage(list, ctx, container, &lethal("NORMAL")).unwrap();

        assert_eq!(health(&list.objects[rider]), 100.0);
        assert_eq!(list.objects[rider].contained_by, Some(container));
        assert_eq!(list.objects[rider].position, [130.0, 130.0, 0.0]);
    });
}

/// `MobNexusContain` inherits `OpenContain::onDie`, but its `onRemoving`
/// clears `DISABLED_HELD`, takes the container's orientation and puts the
/// rider at the container when `ScatterNearbyOnExit = No`.
#[test]
fn a_dead_mob_nexus_releases_its_rider_with_its_own_on_removing() {
    with_game(|list, ctx, _, team| {
        let nexus = spawn(list, ctx, b"TestMobNexus", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"TestRider", team, [130.0, 130.0, 0.0]);
        set_orientation(list, ctx, nexus, 1.25).unwrap();
        set_orientation(list, ctx, rider, -0.5).unwrap();
        list.objects[rider].contained_by = Some(nexus);
        list.objects[rider].contained_by_frame = 7;
        set_disabled(list, rider, DISABLED_HELD, ctx);
        assert_ne!(list.objects[rider].disabled_mask & (1 << DISABLED_HELD), 0);

        attempt_damage(list, ctx, nexus, &lethal("NORMAL")).unwrap();

        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[rider].disabled_mask & (1 << DISABLED_HELD), 0);
        assert_eq!(list.objects[rider].position, list.objects[nexus].position);
        assert_eq!(list.objects[rider].orientation, 1.25);
        assert_eq!(health(&list.objects[rider]), 100.0);
        assert!(list.is_live(rider));
    });
}

/// The nexus's default `ScatterNearbyOnExit` moves a rider without an AI to
/// a random angle at 1 to 1.5 times the container's bounding radius, after
/// its share of damage.
#[test]
fn a_dead_mob_nexus_scatters_its_rider_nearby() {
    with_game(|list, ctx, _, team| {
        let nexus = spawn(list, ctx, b"TestMobNexusScatter", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"TestRider", team, [130.0, 130.0, 0.0]);
        list.objects[rider].contained_by = Some(nexus);
        list.objects[rider].contained_by_frame = 7;

        attempt_damage(list, ctx, nexus, &lethal("NORMAL")).unwrap();

        assert_eq!(health(&list.objects[rider]), 50.0);
        assert_eq!(list.objects[rider].contained_by, None);
        let [x, y, z] = list.objects[rider].position;
        let distance = ((x - 100.0).powi(2) + (y - 100.0).powi(2)).sqrt();
        assert!((10.0..=15.0).contains(&distance), "{distance}");
        assert_eq!(z, 0.0);
    });
}

/// `CreateCrateDie::onDie`'s `OwnedByMaker` gives the crate the dying
/// object's controlling player's default team; a plain crate keeps the
/// neutral team it was made with.
#[test]
fn an_owned_crate_joins_its_makers_default_team() {
    with_game(|list, ctx, neutral, team| {
        assert_ne!(neutral, team);
        let plain = spawn(list, ctx, b"TestCrateMakerPlain", team, [100.0, 100.0, 0.0]);
        attempt_damage(list, ctx, plain, &lethal("NORMAL")).unwrap();
        let goods = template(ctx, b"Goods");
        let plain_crate = list
            .objects
            .iter()
            .position(|o| o.template == goods && o.id != iron_dunes_logic::object::INVALID_ID)
            .expect("the plain crate");
        assert_eq!(list.objects[plain_crate].team, neutral);

        let owned = spawn(list, ctx, b"TestCrateMakerOwned", team, [200.0, 200.0, 0.0]);
        attempt_damage(list, ctx, owned, &lethal("NORMAL")).unwrap();
        let owned_crate = list
            .objects
            .iter()
            .position(|o| {
                o.template == goods
                    && o.id != iron_dunes_logic::object::INVALID_ID
                    && o.team == team
            })
            .expect("the owned crate");
        assert_ne!(owned_crate, plain_crate);
        assert_eq!(list.objects[owned_crate].team, team);
        assert_eq!(list.objects[owned_crate].position, [200.0, 200.0, 0.0]);
    });
}
