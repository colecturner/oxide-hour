// `Object::defect`'s `isKickOutOnCapture` path for a `HealContain`: the
// base `OpenContain` answer is true, so a defecting heal pad puts its riders
// back in the world at its position and layer. A plain `Object::setTeam`
// does not, and a tunnel or cave still answers false.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::capture::{defect_with_detection, set_team};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::CommandSource;
use iron_dunes_logic::object::{new_object, set_layer, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind::{self, ai_module};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::upgrade::on_build_complete;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 100000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object HurtInfantry
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Tunnel
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 100000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Grotto
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = CaveContain ModuleTag_Contain
    CaveIndex = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
";

fn side(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    human: bool,
) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(human));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn team(keys: &mut iron_dunes_core::name_key::NameKeyGenerator, name: &str, owner: &str) -> Dict {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString(name.into()));
    set(b"teamOwner", DictValue::AsciiString(owner.into()));
    set(b"teamIsSingleton", DictValue::Bool(true));
    dict
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    // Player 0 stays the unnamed neutral player; `NeutralTeam` belongs to it.
    sides.sides.push(side(&mut keys, "", false));
    sides.sides.push(side(&mut keys, "Player_1", true));
    sides.sides.push(side(&mut keys, "Player_2", false));
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_1", "Player_1"));
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_2", "Player_2"));
    sides.teams.push(team(&mut keys, "NeutralTeam", ""));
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

    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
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

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// Walk a unit into a container through the real AI enter state and the
/// object's update. Returns the frame it arrived, which is the frame stored
/// in `contained_by_frame`.
fn enter_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    unit: usize,
    container: usize,
) -> u32 {
    let module = ai_module(list, unit).expect("an AI module");
    ai_enter(list, ctx, unit, module, container, CommandSource::Script).unwrap();
    for _ in 0..900 {
        let frame = ctx.frame;
        step(list, ctx);
        if list.objects[unit].contained_by == Some(container) {
            return frame;
        }
    }
    panic!("the unit never entered the container");
}

#[test]
fn a_defecting_heal_pad_ejects_its_riders_at_its_position_and_layer() {
    with_game(|list, ctx| {
        let computer_team = ctx.players.players[2].default_team.unwrap();
        let neutral_team = ctx
            .teams
            .find_team(b"NeutralTeam", ctx.name_keys)
            .expect("the neutral team");
        let pad = spawn(list, ctx, b"HealPad", computer_team, [100.0, 100.0, 0.0]);
        // The second object on the list enters first, so removal cannot use
        // object-list order.
        let later = spawn(
            list,
            ctx,
            b"HurtInfantry",
            computer_team,
            [100.0, 120.0, 0.0],
        );
        let earlier = spawn(
            list,
            ctx,
            b"HurtInfantry",
            computer_team,
            [100.0, 80.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        let earlier_frame = enter_unit(list, ctx, earlier, pad);
        let later_frame = enter_unit(list, ctx, later, pad);
        assert!(earlier_frame < later_frame);
        assert_eq!(list.objects[earlier].contained_by, Some(pad));
        assert_eq!(list.objects[later].contained_by, Some(pad));
        assert_eq!(list.objects[earlier].contained_by_frame, earlier_frame);
        assert_eq!(list.objects[later].contained_by_frame, later_frame);

        // Move and raise the pad after the riders went in: the exit places
        // them at its current position and layer, not where they entered.
        set_position(list, ctx, pad, [150.0, 150.0, 0.0]).unwrap();
        set_layer(list, ctx, pad, 3).unwrap();
        let pad_position = list.objects[pad].position;
        let pad_layer = list.objects[pad].layer;

        defect_with_detection(list, ctx, pad, neutral_team, 1).unwrap();

        assert_eq!(list.objects[pad].team, neutral_team);
        // `removeAllContained` goes straight through `removeFromContain`,
        // not the heal pad's door exit.
        assert_eq!(list.objects[pad].module_conditions, 0);
        for rider in [earlier, later] {
            assert_eq!(list.objects[rider].contained_by, None);
            assert_eq!(list.objects[rider].contained_by_frame, 0);
            assert_eq!(list.objects[rider].position, pad_position);
            assert_eq!(list.objects[rider].layer, pad_layer);
        }
    });
}

#[test]
fn a_plain_team_change_leaves_a_heal_pad_rider_inside() {
    with_game(|list, ctx| {
        let computer_team = ctx.players.players[2].default_team.unwrap();
        let neutral_team = ctx
            .teams
            .find_team(b"NeutralTeam", ctx.name_keys)
            .expect("the neutral team");
        let pad = spawn(list, ctx, b"HealPad", computer_team, [100.0, 100.0, 0.0]);
        let rider = spawn(
            list,
            ctx,
            b"HurtInfantry",
            computer_team,
            [100.0, 120.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        let entered = enter_unit(list, ctx, rider, pad);
        assert_eq!(list.objects[rider].contained_by, Some(pad));
        assert_eq!(list.objects[rider].contained_by_frame, entered);

        // Moving the pad redeploys its rider: `Object::reactToTransformChange`
        // calls `containReactToTransformChange` (reference/ea-Object.cpp:
        // 1778-1786), which HealContain inherits from OpenContain as
        // `redeployOccupants` (reference/ea-OpenContain.cpp:192-196); with no
        // fire points the rider goes to the pad's new position.
        set_position(list, ctx, pad, [150.0, 150.0, 0.0]).unwrap();
        let moved_position = list.objects[pad].position;
        assert_eq!(list.objects[rider].position, moved_position);
        set_team(list, ctx, pad, neutral_team).unwrap();

        // `isKickOutOnCapture` belongs to `Object::defect`, not setTeam, and
        // the team change moves nobody.
        assert_eq!(list.objects[pad].team, neutral_team);
        assert_eq!(list.objects[rider].contained_by, Some(pad));
        assert_eq!(list.objects[rider].contained_by_frame, entered);
        assert_eq!(list.objects[rider].position, moved_position);
    });
}

#[test]
fn defecting_a_tunnel_keeps_its_rider() {
    with_game(|list, ctx| {
        let computer_team = ctx.players.players[2].default_team.unwrap();
        let neutral_team = ctx
            .teams
            .find_team(b"NeutralTeam", ctx.name_keys)
            .expect("the neutral team");
        let first = spawn(list, ctx, b"Tunnel", computer_team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Tunnel", computer_team, [400.0, 100.0, 0.0]);
        let rider = spawn(
            list,
            ctx,
            b"HurtInfantry",
            computer_team,
            [100.0, 120.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        enter_unit(list, ctx, rider, first);
        assert_eq!(list.objects[rider].contained_by, Some(first));

        defect_with_detection(list, ctx, first, neutral_team, 1).unwrap();

        assert_eq!(list.objects[first].team, neutral_team);
        assert_eq!(list.objects[second].team, computer_team);
        // The rider is still held; the old tunnel's capture retargeted it to
        // the first tunnel left in the system instead of kicking it out.
        assert_eq!(list.objects[rider].contained_by, Some(second));
        assert_ne!(list.objects[rider].contained_by_frame, 0);
    });
}

#[test]
fn defecting_a_cave_keeps_its_rider() {
    with_game(|list, ctx| {
        let computer_team = ctx.players.players[2].default_team.unwrap();
        let neutral_team = ctx
            .teams
            .find_team(b"NeutralTeam", ctx.name_keys)
            .expect("the neutral team");
        let near = spawn(list, ctx, b"Grotto", computer_team, [100.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"Grotto", computer_team, [400.0, 100.0, 0.0]);
        on_build_complete(list, near, ctx).unwrap();
        on_build_complete(list, far, ctx).unwrap();
        let rider = spawn(
            list,
            ctx,
            b"HurtInfantry",
            computer_team,
            [100.0, 120.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        let entered = enter_unit(list, ctx, rider, near);
        assert_eq!(list.objects[rider].contained_by, Some(near));

        defect_with_detection(list, ctx, near, neutral_team, 1).unwrap();

        assert_eq!(list.objects[near].team, neutral_team);
        assert_eq!(list.objects[rider].contained_by, Some(near));
        assert_eq!(list.objects[rider].contained_by_frame, entered);
        assert!(list.cave_trackers[2]
            .as_ref()
            .unwrap()
            .contained
            .contains(&rider));
    });
}
