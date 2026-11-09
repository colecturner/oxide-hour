// Retail Zero Hour 1.04 does not let a dozer repair a bridge or bridge
// tower: `ActionManager::canRepairObject` rejects both kinds outright
// ("repairing bridges cut 12/12/02"), before the structure, health,
// shroud and containment checks. `DozerAIUpdate::privateRepair` reaches
// that gate through `newTask`, and `AIPlayer::updateBridgeRepair`'s
// `aiRepair` order therefore has no effect. These tests pin the gate on
// the direct `privateRepair` entry point and keep the ordinary structure
// repair path intact.
//
// The templates below mirror the stock bridge kinds (`GenericBridge` is
// `STRUCTURE IMMOBILE BRIDGE`, `GenericBridgeTower` is
// `UNATTACKABLE STRUCTURE IMMOBILE BRIDGE_TOWER`) with an `ActiveBody`
// so a test bridge can be damaged; the stock bodies are `ImmortalBody`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::dozer::private_repair;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    DozerAction, DozerIdle, DozerPrimary, ModuleState, IDLE_COUNTDOWN_DELAY,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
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
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object TestBridge
  KindOf = STRUCTURE IMMOBILE BRIDGE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestBridgeTower
  KindOf = UNATTACKABLE STRUCTURE IMMOBILE BRIDGE_TOWER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 30
End
Object Damaged
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 0
    BoredRange = 1000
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
";

/// A three-player game whose computer player owns whatever the test
/// spawns, on level ground so the partition has cells to search.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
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
    // The direct repair order uses the dozer's stored order frame; a task
    // ordered at frame 0 is never the most recent command.
    ctx.frame = 2;
    f(&mut list, &mut ctx, computer_team);
}

fn dozer_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn dozer_state(list: &ObjectList, object: usize) -> &DozerIdle {
    let module = dozer_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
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
    update_objects(list, ctx).expect("a frame");
}

#[test]
fn private_repair_rejects_a_damaged_bridge() {
    with_game(|list, ctx, team| {
        let bridge = spawn(list, ctx, b"TestBridge", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert_eq!(health(&list.objects[bridge]), 40.0);
        assert!(!list.objects[bridge].effectively_dead);
        let builder = list.objects[bridge].builder;
        let percent = list.objects[bridge].construction_percent;

        private_repair(list, ctx, dozer, bridge).unwrap();

        let d = dozer_state(list, dozer);
        assert_eq!(d.repair_task, None, "retail rejects BRIDGE targets");
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_eq!(d.goal, INVALID_ID);
        assert_eq!(health(&list.objects[bridge]), 40.0);
        assert_eq!(list.objects[bridge].builder, builder);
        assert_eq!(list.objects[bridge].construction_percent, percent);
        assert_eq!(
            list.objects[bridge].construction_percent, CONSTRUCTION_COMPLETE,
            "a repair target is not a building under construction"
        );
        assert_eq!(
            list.objects[bridge].sole_healing_benefactor, INVALID_ID,
            "the rejected repair never starts healing"
        );
    });
}

#[test]
fn private_repair_rejects_a_destroyed_bridge() {
    with_game(|list, ctx, team| {
        let bridge = spawn(list, ctx, b"TestBridge", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let hit = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: Some(dozer),
            amount: 1000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, bridge, &hit).unwrap();
        assert_eq!(health(&list.objects[bridge]), 0.0);
        assert!(list.objects[bridge].effectively_dead);
        let builder = list.objects[bridge].builder;

        private_repair(list, ctx, dozer, bridge).unwrap();

        let d = dozer_state(list, dozer);
        assert_eq!(d.repair_task, None, "a destroyed bridge is not repairable");
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_eq!(d.goal, INVALID_ID);
        assert_eq!(health(&list.objects[bridge]), 0.0);
        assert_eq!(list.objects[bridge].builder, builder);
        assert_eq!(
            list.objects[bridge].sole_healing_benefactor, INVALID_ID,
            "the bridge never comes back to life"
        );
    });
}

#[test]
fn private_repair_rejects_a_bridge_tower() {
    with_game(|list, ctx, team| {
        let tower = spawn(list, ctx, b"TestBridgeTower", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert_eq!(health(&list.objects[tower]), 40.0);
        assert!(!list.objects[tower].effectively_dead);

        private_repair(list, ctx, dozer, tower).unwrap();

        let d = dozer_state(list, dozer);
        assert_eq!(d.repair_task, None, "retail rejects BRIDGE_TOWER targets");
        assert_eq!(d.primary, DozerPrimary::Idle);
        assert_eq!(d.goal, INVALID_ID);
        assert_eq!(health(&list.objects[tower]), 40.0);
        assert_eq!(
            list.objects[tower].sole_healing_benefactor, INVALID_ID,
            "the rejected repair never starts healing"
        );
    });
}

#[test]
fn private_repair_enters_idle_before_finding_the_position() {
    with_game(|list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert!(!dozer_state(list, dozer).repair_task.is_some());

        // `DozerAIUpdate::aiDoCommand` enters idle before `privateRepair`;
        // the idle `onEnter` draws its sleep offset, then `newTask` draws
        // the random start angle of the repair position search.
        let mut expected = Random::from_state(ctx.random.state());
        let offset = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
        expected.real_f32(0.0, std::f32::consts::TAU);

        private_repair(list, ctx, dozer, damaged).unwrap();

        let module = dozer_module(list, dozer);
        let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(
            machine.idle_initial_sleep_offset, offset as u16,
            "the idle onEnter draw comes before the repair position draw"
        );
        assert_eq!(
            ctx.random.state(),
            expected.state(),
            "privateRepair consumes the idle and position draws in that order"
        );
        assert_eq!(
            dozer_state(list, dozer)
                .repair_task
                .as_ref()
                .map(|task| task.target),
            Some(list.objects[damaged].id)
        );
    });
}

#[test]
fn private_repair_still_repairs_a_non_bridge_structure() {
    with_game(|list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let damaged_id = list.objects[damaged].id;
        let dozer_id = list.objects[dozer].id;

        private_repair(list, ctx, dozer, damaged).unwrap();

        let task = dozer_state(list, dozer)
            .repair_task
            .clone()
            .expect("a non-bridge structure keeps the repair task");
        assert_eq!(task.target, damaged_id);
        assert_eq!(
            dozer_state(list, dozer).primary,
            DozerPrimary::Repair(DozerAction::PickActionPos)
        );
        assert_eq!(list.objects[damaged].builder, INVALID_ID);
        assert_eq!(
            list.objects[damaged].construction_percent,
            CONSTRUCTION_COMPLETE
        );

        let mut before = health(&list.objects[damaged]);
        let mut healed_frames = 0;
        for _ in 0..300 {
            step(list, ctx);
            let now = health(&list.objects[damaged]);
            if now != before {
                assert_eq!(
                    dozer_state(list, dozer).primary,
                    DozerPrimary::Repair(DozerAction::RepairAtDock)
                );
                assert_eq!(list.objects[damaged].sole_healing_benefactor, dozer_id);
                assert!((now - before - 1.0).abs() < 0.0001, "{now} - {before}");
                healed_frames += 1;
                before = now;
            }
            if now == 100.0 {
                break;
            }
        }
        assert_eq!(health(&list.objects[damaged]), 100.0);
        assert_eq!(healed_frames, 60);
        for _ in 0..3 {
            step(list, ctx);
        }
        let d = dozer_state(list, dozer);
        assert_eq!(d.repair_task, None);
        assert_eq!(d.primary, DozerPrimary::Idle);
    });
}
