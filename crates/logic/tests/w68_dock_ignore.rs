// Golden frame 1191: a boneless SupplyDock's approach point lets an
// airborne Chinook approach over the dock (`reference/ea-DockUpdate.cpp:446-484`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_follow_path;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::build_assistant::find_position_around_ignoring_object;
use iron_dunes_logic::dock::boneless_dock_working_position;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiStateId, CommandSource, DockStage, DockState, ModuleState, MoveToState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SkirmishBuildList America
    Structure Site
      Location = X:210 Y:220
      Rebuilds = 1
      AutomaticallyBuild = No
    End
    Structure Other
      Location = X:240 Y:220
      Rebuilds = 1
    End
  End
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
End
Object Site
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyUnit
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Dozer
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    BoredTime = 100000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object DockSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 50
  GeometryMinorRadius = 50
  GeometryHeight = 10
End
";

/// A 61x61 flat map with two players of the same faction; the first
/// non-neutral player is the builder and the second is its enemy.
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
    for (name, human) in [("Builder", true), ("Enemy", false)] {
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
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let builder = 1;
    let enemy = 2;
    assert_eq!(players.players[builder].side, b"America");
    assert_eq!(players.players[enemy].side, b"America");
    players.players[builder].set_player_relationship(enemy, Relationship::Enemies);

    let height_map = WorldHeightMap {
        width: 201,
        height: 201,
        data: vec![0; 201 * 201],
        boundaries: vec![(200, 200)],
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
    f(&mut list, &mut ctx, builder, enemy);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(name)
        .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
    let team = ctx.players.players[player].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

#[test]
fn the_golden_dock_approach_point_ignores_the_dock_for_a_flyer() {
    with_game(|list, ctx, player, _enemy| {
        let dock_pos = [170.0, 1700.0, 3.75];
        let docker_pos = [
            f32::from_bits(0x4389_6093),
            f32::from_bits(0x44C9_38DD),
            f32::from_bits(0x425B_B180),
        ];
        let dock = spawn(list, ctx, b"DockSite", player, dock_pos);
        partition::update(list, ctx).unwrap();

        let working = boneless_dock_working_position(dock_pos, docker_pos, 50.0);
        assert!((working[0] - 187.76474).abs() < 1e-3);
        assert!((working[1] - 1684.6996).abs() < 1e-3);
        assert!((working[2] - 12.428205).abs() < 1e-3);

        let center = [working[0], working[1], 0.0];
        let with_ignore =
            find_position_around_ignoring_object(list, ctx, center, 100.0, 1e10, None, Some(dock))
                .unwrap()
                .expect("a spot over the ignored dock");
        assert!((with_ignore[0] - working[0]).abs() < 1e-3);
        assert!((with_ignore[1] - working[1]).abs() < 1e-3);

        let without =
            find_position_around_ignoring_object(list, ctx, center, 100.0, 1e10, None, None)
                .unwrap();
        assert!(without.is_none_or(|p| {
            (p[0] - working[0]) * (p[0] - working[0]) + (p[1] - working[1]) * (p[1] - working[1])
                > 1.0
        }));
    });
}

/// `StateMachine::clear` calls `AIDockState::onExit` only
/// (`reference/ea-AIStates.cpp:6133-6152`): it cancels the dock and clears
/// the pathing flags, but does not enter the idle state, whose `onEnter`
/// draws an idle sleep offset (`reference/ea-AIStates.cpp:1331-1332`).
/// `privateFollowPath` clears a non-idle machine before setting
/// `AI_FOLLOW_PATH`, so that draw must not happen there.
#[test]
fn clearing_a_dock_state_does_not_draw_an_idle_offset() {
    with_game(|list, ctx, player, _enemy| {
        let dozer = spawn(list, ctx, b"Dozer", player, [100.0, 100.0, 0.0]);
        let module = list.objects[dozer]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        {
            let ModuleState::Ai(state) = &mut list.objects[dozer].modules[module].state else {
                unreachable!("an AI module")
            };
            state.can_path_through_units = true;
            state.machine.as_mut().expect("a machine").state =
                AiStateId::Dock(Box::new(DockState {
                    stage: DockStage::Approach,
                    goal: INVALID_ID,
                    approach_position: 0,
                    move_to: MoveToState {
                        goal_position: [0.0; 3],
                        path_goal_position: [0.0; 3],
                        blocked_repath_timestamp: 0,
                        adjusts_destination: false,
                        waiting_for_path: false,
                        try_one_more_repath: false,
                        path_timestamp: 0,
                    },
                    enter_frame: 0,
                    next_dock_action_frame: 0,
                    drone: INVALID_ID,
                }));
        }
        let before = ctx.random.clone();
        ai_follow_path(
            list,
            ctx,
            dozer,
            module,
            vec![[200.0, 200.0, 0.0], [200.0, 200.0, 0.0]],
            INVALID_ID,
            CommandSource::Ai,
            false,
        )
        .unwrap();
        assert_eq!(
            *ctx.random, before,
            "clearing a dock state must not draw the idle offset"
        );
        let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
            unreachable!("an AI module")
        };
        assert!(!state.can_path_through_units);
        assert!(matches!(
            state.machine.as_ref().expect("a machine").state,
            AiStateId::FollowPath(_)
        ));
    });
}
