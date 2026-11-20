// The damage modules' callbacks: every behavior module with
// `DamageModuleInterface` hears of damage, healing and a damage state
// change, as `ActiveBody::attemptDamage`/`attemptHealing` walk them
// (reference/ea-ActiveBody.cpp:612-630 and :849-867). Most stock callbacks
// are empty; `GarrisonContain`'s damage one
// (reference/ea-GarrisonContain.cpp:1100), `OverchargeBehavior`'s
// (reference/ea-OverchargeBehavior.cpp:158) and `OpenContain`'s and its
// other subclasses' (reference/ea-OpenContain.h:125-127) do nothing.
// A Helix's portable structure can be carried now, but body.rs does not
// consult `m_portableStructureID` for its state callback yet, so the
// callback still has nothing to act on.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{
    attempt_damage, attempt_healing, health, DamageInfo, BODY_DAMAGED, BODY_REALLYDAMAGED,
    BODY_RUBBLE,
};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
GameData
  UnitDamagedThreshold = 0.5
  UnitReallyDamagedThreshold = 0.2
End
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
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object OverchargedPlant
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OverchargeBehavior ModuleTag_Overcharge
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OpenContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object Flamer
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FlammableUpdate ModuleTag_Fire
    BurnedDelay = 100
    AflameDuration = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object Helix
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY VEHICLE PORTABLE_STRUCTURE
    PassengersAllowedToFire = No
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
  GeometryHeight = 6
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = iron_dunes_logic::terrain::Terrain::new(&height_map, &[], false);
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
        body: iron_dunes_logic::body::BodyGlobals::new(&data.global_data),
        minefield: iron_dunes_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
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

fn body_state(list: &ObjectList, object: usize) -> u8 {
    let module = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body.damage_state,
        _ => panic!("an active body"),
    }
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

fn normal_info(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: damage_type("SMALL_ARMS"),
        death_type: death_type("NORMAL"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn garrison_and_overcharge_damage_callbacks_are_empty_but_reached() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();

        let bunker = spawn(list, ctx, b"Bunker", team, [100.0, 100.0, 0.0]);
        attempt_damage(list, ctx, bunker, &normal_info(60.0)).unwrap();
        assert_eq!(health(&list.objects[bunker]), 40.0);
        assert_eq!(body_state(list, bunker), BODY_DAMAGED);
        // The really damaged edge runs GarrisonContain's state callback too;
        // with no riders it has nothing to order out.
        attempt_damage(list, ctx, bunker, &normal_info(30.0)).unwrap();
        assert_eq!(health(&list.objects[bunker]), 10.0);
        assert_eq!(body_state(list, bunker), BODY_REALLYDAMAGED);

        let plant = spawn(list, ctx, b"OverchargedPlant", team, [150.0, 100.0, 0.0]);
        attempt_damage(list, ctx, plant, &normal_info(60.0)).unwrap();
        assert_eq!(health(&list.objects[plant]), 40.0);
        assert_eq!(body_state(list, plant), BODY_DAMAGED);
    });
}

#[test]
fn an_open_container_hears_of_damage_and_healing_without_effect() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let barracks = spawn(list, ctx, b"Barracks", team, [100.0, 100.0, 0.0]);

        attempt_damage(list, ctx, barracks, &normal_info(60.0)).unwrap();
        assert_eq!(health(&list.objects[barracks]), 40.0);
        assert_eq!(body_state(list, barracks), BODY_DAMAGED);

        attempt_healing(list, ctx, barracks, 10.0, None).unwrap();
        assert_eq!(health(&list.objects[barracks]), 50.0);
        assert_eq!(body_state(list, barracks), BODY_DAMAGED);

        // FlammableUpdate's damage-state callback is empty too.
        let flamer = spawn(list, ctx, b"Flamer", team, [150.0, 100.0, 0.0]);
        attempt_damage(list, ctx, flamer, &normal_info(90.0)).unwrap();
        assert_eq!(health(&list.objects[flamer]), 10.0);
        assert_eq!(body_state(list, flamer), BODY_REALLYDAMAGED);
    });
}

#[test]
fn a_helix_without_a_portable_structure_has_nothing_to_tell() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let helix = spawn(list, ctx, b"Helix", team, [100.0, 100.0, 0.0]);

        // This Helix carries no portable structure, and `body.rs` does not
        // consult `m_portableStructureID` yet, so these are ordinary state
        // changes with nothing for its `onBodyDamageStateChange` to pass on.
        attempt_damage(list, ctx, helix, &normal_info(60.0)).unwrap();
        assert_eq!(health(&list.objects[helix]), 40.0);
        assert_eq!(body_state(list, helix), BODY_DAMAGED);
        attempt_damage(list, ctx, helix, &normal_info(30.0)).unwrap();
        assert_eq!(health(&list.objects[helix]), 10.0);
        assert_eq!(body_state(list, helix), BODY_REALLYDAMAGED);
        attempt_damage(list, ctx, helix, &normal_info(10.0)).unwrap();
        assert_eq!(body_state(list, helix), BODY_RUBBLE);
    });
}
