//! `LeafletDropBehavior` from EMPUpdate.cpp through a real INI, the object
//! lifecycle and the damage path. The stock `LeafletContainer` values are a
//! 2500 ms delay (75 frames), a 20000 ms disable (600 frames), a 110 unit
//! `AffectRadius` and the `LeafletParticles1` particle system.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DEATH_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::update::UPDATE_SLEEP_FOREVER;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `DISABLED_EMP`.
const DISABLED_EMP: usize = 2;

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
Object StockLeafletContainer
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = LeafletDropBehavior ModuleTag_Leaflet
    Delay = 2500
    DisabledDuration = 20000
    AffectRadius = 110
    LeafletFXParticleSystem = LeafletParticles1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object QuickLeafletContainer
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = LeafletDropBehavior ModuleTag_Leaflet
    Delay = 1
    DisabledDuration = 20000
    AffectRadius = 110
    LeafletFXParticleSystem = LeafletParticles1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object ZeroRadiusLeafletContainer
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = LeafletDropBehavior ModuleTag_Leaflet
    Delay = 1
    DisabledDuration = 20000
    AffectRadius = 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object TestInfantry
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TestVehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object TestSphereVehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = SPHERE
  GeometryMajorRadius = 10
End
Object TestStructure
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TestProjectile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
";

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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = (0..players.player_count)
        .find(|&p| p != human && p != 0)
        .expect("a computer player");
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
    ctx.players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    ctx.players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    f(&mut list, &mut ctx, human, computer);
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

fn leaflet_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Leaflet { .. }))
        .expect("a LeafletDropBehavior module")
}

fn leaflet_state(list: &ObjectList, object: usize, module: usize) -> (u32, bool) {
    match list.objects[object].modules[module].state {
        ModuleState::Leaflet {
            start_frame,
            fx_fired,
        } => (start_frame, fx_fired),
        _ => panic!("a LeafletDropBehavior module"),
    }
}

fn next_call_frame(list: &ObjectList, object: usize, module: usize) -> u32 {
    list.objects[object].modules[module]
        .update
        .as_ref()
        .expect("an update module")
        .next_call_frame()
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

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

/// The stock container is made at frame N with `m_startFrame = N + 75`, but
/// its first update at N + 1 fires the effect and returns
/// `UPDATE_SLEEP_FOREVER`; the disable attack in `update` is unreachable
/// with stock data.
#[test]
fn the_stock_delay_fires_the_effect_once_then_sleeps_forever() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let container = spawn(
            list,
            ctx,
            b"StockLeafletContainer",
            own_team,
            [100.0, 100.0, 0.0],
        );
        let infantry = spawn(list, ctx, b"TestInfantry", enemy_team, [105.0, 100.0, 0.0]);
        let module = leaflet_module(list, container);
        assert_eq!(leaflet_state(list, container, module), (75, false));
        partition::update(list, ctx).unwrap();

        // Frame 0: the module is due at frame 1, not yet run.
        step(list, ctx);
        assert_eq!(ctx.frame, 1);
        assert_eq!(leaflet_state(list, container, module), (75, false));

        // Frame 1: the effect fires, then it sleeps forever.
        step(list, ctx);
        assert_eq!(ctx.frame, 2);
        assert_eq!(leaflet_state(list, container, module), (75, true));
        assert_eq!(
            next_call_frame(list, container, module),
            UPDATE_SLEEP_FOREVER
        );
        assert_eq!(list.objects[infantry].disabled_till_frame[DISABLED_EMP], 0);

        for _ in 0..100 {
            step(list, ctx);
        }
        assert_eq!(ctx.frame, 102);
        assert_eq!(leaflet_state(list, container, module), (75, true));
        assert_eq!(
            next_call_frame(list, container, module),
            UPDATE_SLEEP_FOREVER
        );
        assert_eq!(list.objects[infantry].disabled_till_frame[DISABLED_EMP], 0);
    });
}

/// A 1 frame delay reaches `m_startFrame` on its first update, so the
/// update path disables on the boundary and keeps refreshing every frame.
#[test]
fn a_one_frame_delay_disables_on_the_boundary_and_refreshes() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let container = spawn(
            list,
            ctx,
            b"QuickLeafletContainer",
            own_team,
            [100.0, 100.0, 0.0],
        );
        let vehicle = spawn(list, ctx, b"TestVehicle", enemy_team, [105.0, 100.0, 0.0]);
        let module = leaflet_module(list, container);
        assert_eq!(leaflet_state(list, container, module), (1, false));
        partition::update(list, ctx).unwrap();

        // The frame 1 update: it fires and disables at once.
        step(list, ctx);
        step(list, ctx);
        assert_eq!(ctx.frame, 2);
        assert_eq!(leaflet_state(list, container, module), (1, true));
        assert_eq!(
            list.objects[vehicle].disabled_till_frame[DISABLED_EMP],
            1 + 600
        );
        assert_ne!(list.objects[vehicle].disabled_mask & (1 << DISABLED_EMP), 0);
        assert_eq!(next_call_frame(list, container, module), 2);

        // Frame 2: another update refreshes the disabled frame.
        step(list, ctx);
        assert_eq!(ctx.frame, 3);
        assert_eq!(
            list.objects[vehicle].disabled_till_frame[DISABLED_EMP],
            2 + 600
        );
        assert_eq!(next_call_frame(list, container, module), 3);
    });
}

/// `onDie` disables enemy infantry and vehicles only, has no damage-type or
/// die-mux test, and runs at once even before `m_startFrame`.
#[test]
fn on_die_disables_enemy_infantry_and_vehicles_and_filters_the_rest() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let container = spawn(
            list,
            ctx,
            b"StockLeafletContainer",
            own_team,
            [100.0, 100.0, 0.0],
        );
        let infantry = spawn(list, ctx, b"TestInfantry", enemy_team, [105.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"TestSphereVehicle",
            enemy_team,
            [200.0, 100.0, 0.0],
        );
        let friend = spawn(
            list,
            ctx,
            b"TestSphereVehicle",
            own_team,
            [102.0, 100.0, 0.0],
        );
        let structure = spawn(list, ctx, b"TestStructure", enemy_team, [103.0, 100.0, 0.0]);
        let projectile = spawn(
            list,
            ctx,
            b"TestProjectile",
            enemy_team,
            [104.0, 100.0, 0.0],
        );
        let far = spawn(
            list,
            ctx,
            b"TestSphereVehicle",
            enemy_team,
            [300.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        // Kill it before its first update, so `m_fxFired` is still false:
        // onDie must run the attack without depending on that flag.
        let module = leaflet_module(list, container);
        assert_eq!(leaflet_state(list, container, module), (75, false));
        ctx.frame = 42;
        attempt_damage(list, ctx, container, &lethal("NORMAL")).unwrap();
        assert_eq!(leaflet_state(list, container, module), (75, false));

        for victim in [infantry, vehicle] {
            assert_eq!(
                list.objects[victim].disabled_till_frame[DISABLED_EMP],
                42 + 600
            );
            assert_ne!(list.objects[victim].disabled_mask & (1 << DISABLED_EMP), 0);
        }
        for victim in [friend, structure, projectile, far] {
            assert_eq!(
                list.objects[victim].disabled_till_frame[DISABLED_EMP], 0,
                "victim {victim} must not be disabled"
            );
        }
    });
}

/// `AffectRadius` is measured `FROM_BOUNDINGSPHERE_3D`: from the position to
/// the victim's bounding sphere, not center to center.
#[test]
fn the_radius_is_measured_from_the_victims_bounding_sphere() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let container = spawn(
            list,
            ctx,
            b"StockLeafletContainer",
            own_team,
            [100.0, 100.0, 0.0],
        );
        // Sphere radius 10: boundary distances 109 and 111 of the 110 radius.
        let inside = spawn(
            list,
            ctx,
            b"TestSphereVehicle",
            enemy_team,
            [219.0, 100.0, 0.0],
        );
        let outside = spawn(
            list,
            ctx,
            b"TestSphereVehicle",
            enemy_team,
            [221.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        ctx.frame = 10;
        attempt_damage(list, ctx, container, &lethal("NORMAL")).unwrap();

        assert_eq!(
            list.objects[inside].disabled_till_frame[DISABLED_EMP],
            10 + 600
        );
        assert_eq!(list.objects[outside].disabled_till_frame[DISABLED_EMP], 0);
    });
}

/// A non-positive radius does no iteration, so `onDie` disables nobody.
#[test]
fn a_zero_radius_is_a_no_op() {
    with_game(|list, ctx, human, computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let enemy_team = ctx.players.players[computer].default_team.unwrap();
        let container = spawn(
            list,
            ctx,
            b"ZeroRadiusLeafletContainer",
            own_team,
            [100.0, 100.0, 0.0],
        );
        let vehicle = spawn(list, ctx, b"TestVehicle", enemy_team, [101.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        ctx.frame = 10;
        attempt_damage(list, ctx, container, &lethal("NORMAL")).unwrap();

        assert_eq!(list.objects[vehicle].disabled_till_frame[DISABLED_EMP], 0);
        assert_eq!(list.objects[vehicle].disabled_mask & (1 << DISABLED_EMP), 0);
    });
}

/// `m_fxFired` is set even when the data names no particle system, and the
/// update still reaches its normal path.
#[test]
fn an_absent_particle_system_still_sets_the_fired_flag() {
    with_game(|list, ctx, human, _computer| {
        let own_team = ctx.players.players[human].default_team.unwrap();
        let container = spawn(
            list,
            ctx,
            b"ZeroRadiusLeafletContainer",
            own_team,
            [100.0, 100.0, 0.0],
        );
        let module = leaflet_module(list, container);
        assert_eq!(leaflet_state(list, container, module), (1, false));
        partition::update(list, ctx).unwrap();

        // Frame 1: there is no template to create a system from, but the
        // flag is still set and the update returns `UPDATE_SLEEP_NONE`.
        step(list, ctx);
        step(list, ctx);
        assert_eq!(ctx.frame, 2);
        assert_eq!(leaflet_state(list, container, module), (1, true));
        assert_eq!(next_call_frame(list, container, module), 2);
    });
}
