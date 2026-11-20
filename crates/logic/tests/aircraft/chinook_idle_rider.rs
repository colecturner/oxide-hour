// `ChinookAIUpdate::privateIdle` idles its contain's `friend_getRider` (an
// Overlord-style container's first rider) before extending the base
// `privateIdle`, whose contain loop idles that rider again
// (`ChinookAIUpdate.cpp:1403-1421`). Each idle enters `AIIdleState` and draws
// its sleep offset, so a Chinook-AI carrier with a rider takes three draws
// where any other carrier takes two. ShockWave's Comanche (ChinookAIUpdate
// with an OverlordContain pilot) idled by a team's sequential script showed
// the extra draw in sw13craft y2-sw-ffa3 at 20430.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::group::group_idle;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Object PilotDummy
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 3.0
  GeometryHeight = 4.0
End
Object PilotedGunship
  KindOf = VEHICLE AIRCRAFT
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
    PayloadTemplateName = PilotDummy
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object PilotedTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = INFANTRY
    PayloadTemplateName = PilotDummy
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Overlord(_)))
        .expect("an Overlord contain module");
    match &list.objects[object].modules[module].state {
        ModuleState::Overlord(contain) => contain.contained.clone(),
        _ => unreachable!("an Overlord contain module"),
    }
}

/// A few frames make the containers' payload riders.
fn make_payload(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    for _ in 0..3 {
        update_objects(list, ctx).unwrap();
    }
}

/// The idle draws `group_idle` takes for `carrier` alone: the generator is
/// stepped from its old state until it reaches the new one.
fn idle_draws(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, carrier: usize) -> usize {
    let mut before = ctx.random.clone();
    group_idle(list, ctx, &[carrier], CommandSource::Script).unwrap();
    for draws in 0..16 {
        if before == *ctx.random {
            return draws;
        }
        before.inclusive_i32(0, 0);
    }
    panic!("more than 16 draws");
}

#[test]
fn a_chinook_ai_carrier_idles_its_rider_before_itself() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let gunship = spawn(list, ctx, b"PilotedGunship", mine, [100.0, 200.0, 0.0]);
        let tank = spawn(list, ctx, b"PilotedTank", mine, [300.0, 200.0, 0.0]);
        make_payload(list, ctx);
        assert_eq!(contained(list, gunship).len(), 1);
        assert_eq!(contained(list, tank).len(), 1);

        // The rider, the gunship, then the rider again from the contain loop.
        assert_eq!(idle_draws(list, ctx, gunship), 3);
        // An ordinary AI's `privateIdle`: itself, then its rider.
        assert_eq!(idle_draws(list, ctx, tank), 2);
    });
}
