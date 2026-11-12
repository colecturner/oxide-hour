// The direct-order actions that work on named objects: `NAMED_ATTACK_TEAM`,
// `EXIT_SPECIFIC_BUILDING` and `UNIT_DESTROY_ALL_CONTAINED`. They dispatch
// through the real script engine, with objects made by the object factory and
// containers filled by the ordinary AI enter order.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::{ai_attack_object, ai_attack_object_with_max_shots};
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::process_destroy_list;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `NO_MAX_SHOTS_LIMIT` from `ScriptActions.cpp`.
const NO_MAX_SHOTS_LIMIT: i32 = 0x7fff_ffff;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Weapon CrusaderGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100
End
Weapon BattleMasterGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100
End
Locomotor TankTracks
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  TurnRate = 180
  Acceleration = 100
  Braking = 100
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object AmericaTankCrusader
  KindOf = VEHICLE
  TransportSlotCount = 3
  WeaponSet
    Conditions = None
    Weapon = PRIMARY CrusaderGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 1
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL TankTracks
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ChinaTankBattleMaster
  KindOf = VEHICLE
  TransportSlotCount = 3
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BattleMasterGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 1
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL TankTracks
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Armor ImperviousArmor
  Armor = DEFAULT 0%
End
Object ImperviousTank
  KindOf = VEHICLE
  ArmorSet
    Conditions = None
    Armor = ImperviousArmor
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object AmericaRanger
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object AmericaCommandCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    ExitDelay = 30
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object AmericaBarracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object TransportTruck
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL TankTracks
  Geometry = BOX
  GeometryMajorRadius = 12
  GeometryMinorRadius = 8
  GeometryHeight = 8
End
Object AmericaTunnel
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object AmericaTunnelAI
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object AmericaHealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 2
    TimeForFullHeal = 5000
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object ChinaPortable
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL TankTracks
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object ChinaOverlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 12
  GeometryMinorRadius = 8
  GeometryHeight = 8
End
";

fn parameter(parameter_type: i32) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter_type)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script(name: &[u8], actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: true,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions,
        false_actions: Vec::new(),
    }
}

fn side(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    human: bool,
    faction: &str,
) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(human));
    set(b"playerFaction", DictValue::AsciiString(faction.into()));
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn team(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    owner: &str,
    singleton: bool,
) -> Dict {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString(name.into()));
    set(b"teamOwner", DictValue::AsciiString(owner.into()));
    set(b"teamIsSingleton", DictValue::Bool(singleton));
    dict
}

/// A three-player map: the neutral player, player 1 and player 2, with the
/// default team of each and the player-2 team `VictimTeam`.
fn with_game<F>(scripts: ScriptList, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, &ScriptList),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides
        .sides
        .push(side(&mut keys, "", false, "FactionAmerica"));
    sides
        .sides
        .push(side(&mut keys, "Player_1", true, "FactionAmerica"));
    sides
        .sides
        .push(side(&mut keys, "Player_2", true, "FactionChina"));
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_1", "Player_1", true));
    sides
        .teams
        .push(team(&mut keys, "teamPlayer_2", "Player_2", true));
    sides
        .teams
        .push(team(&mut keys, "VictimTeam", "Player_2", false));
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
    assert!(players.players[1].default_team.is_some());
    assert!(players.players[2].default_team.is_some());

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, &scripts);
}

fn spawn(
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

fn name_object(list: &mut ObjectList, object: usize, name: &[u8]) {
    list.objects[object].name = name.to_vec();
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
    list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|module| match &module.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module")
}

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai(list, object)
        .machine
        .as_ref()
        .expect("a state machine")
        .state
}

fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            ModuleState::Overlord(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// Put the riders in the container through the ordinary AI enter order.
fn fill_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    riders: &[usize],
) {
    iron_dunes_logic::partition::update(list, ctx).unwrap();
    for &rider in riders {
        let module = ai_module(list, rider);
        ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    }
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if riders
            .iter()
            .all(|&rider| list.objects[rider].contained_by == Some(building))
        {
            return;
        }
    }
    panic!("the riders did not enter the container");
}

/// Put a rider on a tunnel system's shared list, as `TunnelContain`'s
/// `addToContain` does: it names the tunnel it entered and joins the list
/// `getContainedItemsList` returns.
fn contain_in_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    tunnel: usize,
    rider: usize,
) {
    list.objects[rider].contained_by = Some(tunnel);
    ctx.players.players[player]
        .tunnel_system
        .as_mut()
        .expect("a tunnel system")
        .contained
        .push(rider);
}

/// Put a rider in a `HealContain`, whose list is the objects naming it.
fn contain_in_heal(list: &mut ObjectList, pad: usize, rider: usize, frame: u32) {
    list.objects[rider].contained_by = Some(pad);
    list.objects[rider].contained_by_frame = frame;
}

/// Put a rider directly on a transport's own list, for a container that is
/// itself carried and so cannot be walked into.
fn contain_in_transport(list: &mut ObjectList, container: usize, rider: usize, frame: u32) {
    list.objects[rider].contained_by = Some(container);
    list.objects[rider].contained_by_frame = frame;
    list.objects[container]
        .modules
        .iter_mut()
        .find_map(|module| match &mut module.state {
            ModuleState::Transport(contain) => Some(contain),
            _ => None,
        })
        .expect("a transport contain")
        .contained
        .push(rider);
}

/// Run the script list once for player 1, as the first frame of a game does.
fn run_scripts(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    scripts: &ScriptList,
) -> std::io::Result<()> {
    let mut sides = vec![None; ctx.players.players.len()];
    sides[1] = Some(scripts);
    list.scripts = Some(script_engine::new_map(
        ctx.teams,
        ctx.name_keys,
        ctx.random,
        &sides,
    ));
    script_engine::update(list, ctx)
}

#[test]
fn named_attack_team_hunts_the_team_with_no_shot_limit() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"AttackTeam",
            vec![then(
                action::NAMED_ATTACK_TEAM,
                vec![
                    name_parameter(parameter::UNIT, b"Crusader"),
                    name_parameter(parameter::TEAM, b"VictimTeam"),
                ],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let victims = ctx.teams.find_team(b"VictimTeam", ctx.name_keys).unwrap();
        let crusader = spawn(list, ctx, b"AmericaTankCrusader", own, [100.0, 100.0, 0.0]);
        name_object(list, crusader, b"Crusader");
        let farther = spawn(
            list,
            ctx,
            b"ChinaTankBattleMaster",
            victims,
            [170.0, 100.0, 0.0],
        );
        name_object(list, farther, b"Farther");
        let nearer = spawn(
            list,
            ctx,
            b"ChinaTankBattleMaster",
            victims,
            [140.0, 100.0, 0.0],
        );
        name_object(list, nearer, b"Nearer");
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        // A freshly loaded weapon already has `NO_MAX_SHOTS_LIMIT`, so prove
        // the attack order replaced a real limit rather than leaving the
        // constructor's value alone. This also makes the weapon set, which
        // the team order then leaves in place.
        ai_attack_object_with_max_shots(
            list,
            ctx,
            crusader,
            ai_module(list, crusader),
            farther,
            1,
            CommandSource::Ai,
        )
        .unwrap();
        let current = list.objects[crusader].weapon_set.current;
        assert_eq!(
            list.objects[crusader].weapon_set.weapons[current]
                .as_ref()
                .expect("a current weapon")
                .max_shot_count,
            1
        );

        run_scripts(list, ctx, scripts).unwrap();

        let hunt = match state(list, crusader) {
            AiStateId::Hunt(hunt) => hunt,
            other => panic!("the crusader is not hunting: {other:?}"),
        };
        let squad = hunt.squad.as_ref().expect("a squad");
        let expected: Vec<_> = ctx.teams.teams[victims]
            .members
            .iter()
            .map(|&member| list.objects[member].id)
            .collect();
        assert_eq!(squad.len(), 2);
        for id in &expected {
            assert!(squad.contains(id), "the squad misses {id:?}");
        }
        assert_eq!(hunt.goal, list.objects[nearer].id);
        assert_eq!(
            ai(list, crusader).last_command_source,
            CommandSource::Script
        );
        let weapon = list.objects[crusader].weapon_set.weapons
            [list.objects[crusader].weapon_set.current]
            .as_ref()
            .expect("a current weapon");
        assert_eq!(weapon.max_shot_count, NO_MAX_SHOTS_LIMIT);
    });
}

/// `privateAttackObject` lifts the shot limit of whatever weapon is current
/// once `AI_ATTACK_OBJECT` is set, even when `AIAttackState::onEnter` failed
/// because no weapon can hurt the victim (`ea-AIUpdate.cpp:3438-3441`): the
/// failed choice leaves the primary current and its limit goes all the same.
/// Retail 18-13-02 frame 15046: Jarmen Kell's rifle, its limit spent, is
/// lifted by a mood attack on a Crusader his sniper rounds cannot hurt.
#[test]
fn attack_order_lifts_the_shot_limit_when_no_weapon_can_hurt_the_victim() {
    let scripts = ScriptList {
        scripts: Vec::new(),
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, _| {
        let own = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[2].default_team.unwrap();
        let crusader = spawn(list, ctx, b"AmericaTankCrusader", own, [100.0, 100.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"ChinaTankBattleMaster",
            enemy,
            [140.0, 100.0, 0.0],
        );
        let impervious = spawn(list, ctx, b"ImperviousTank", enemy, [160.0, 100.0, 0.0]);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let module = ai_module(list, crusader);
        ai_attack_object_with_max_shots(list, ctx, crusader, module, target, 1, CommandSource::Ai)
            .unwrap();
        let limit = |list: &ObjectList| {
            list.objects[crusader].weapon_set.weapons[0]
                .as_ref()
                .expect("a primary weapon")
                .max_shot_count
        };
        assert_eq!(limit(list), 1);

        ai_attack_object(list, ctx, crusader, module, impervious).unwrap();

        assert!(
            matches!(state(list, crusader), AiStateId::Idle),
            "the attack fails as it enters: {:?}",
            state(list, crusader)
        );
        assert_eq!(list.objects[crusader].weapon_set.current, 0);
        assert_eq!(limit(list), NO_MAX_SHOTS_LIMIT);
    });
}

/// `AIUpdateInterface::isAllowedToRespondToAiCommands`: "the dead don't
/// listen very well" (`reference/ea-AIUpdate.cpp:2596-2629`). An
/// effectively dead object drops the whole attack command, so
/// `privateAttackObject` never sets the order's shot limit on its weapon.
/// Retail 00-03-45 frame 13462: a dying angry-mob member's nexus still had
/// a victim, and the member's rock weapon kept its unlimited shots where
/// the 999-shot order would have gone.
#[test]
fn a_dead_units_attack_order_sets_no_shot_limit() {
    let scripts = ScriptList {
        scripts: Vec::new(),
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, _| {
        let own = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[2].default_team.unwrap();
        let crusader = spawn(list, ctx, b"AmericaTankCrusader", own, [100.0, 100.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"ChinaTankBattleMaster",
            enemy,
            [140.0, 100.0, 0.0],
        );
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let module = ai_module(list, crusader);
        let limit = |list: &ObjectList| {
            list.objects[crusader].weapon_set.weapons[0]
                .as_ref()
                .expect("a primary weapon")
                .max_shot_count
        };
        assert_eq!(limit(list), NO_MAX_SHOTS_LIMIT);
        list.objects[crusader].effectively_dead = true;

        ai_attack_object_with_max_shots(
            list,
            ctx,
            crusader,
            module,
            target,
            999,
            CommandSource::Ai,
        )
        .unwrap();

        assert_eq!(limit(list), NO_MAX_SHOTS_LIMIT);
        assert!(
            !matches!(state(list, crusader), AiStateId::Attack(_)),
            "a dead unit starts no attack: {:?}",
            state(list, crusader)
        );
    });
}

#[test]
fn named_attack_team_with_a_missing_unit_or_team_does_nothing() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"AttackMissing",
            vec![
                then(
                    action::NAMED_ATTACK_TEAM,
                    vec![
                        name_parameter(parameter::UNIT, b"Missing"),
                        name_parameter(parameter::TEAM, b"VictimTeam"),
                    ],
                ),
                then(
                    action::NAMED_ATTACK_TEAM,
                    vec![
                        name_parameter(parameter::UNIT, b"Crusader"),
                        name_parameter(parameter::TEAM, b"MissingTeam"),
                    ],
                ),
            ],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let crusader = spawn(list, ctx, b"AmericaTankCrusader", own, [100.0, 100.0, 0.0]);
        name_object(list, crusader, b"Crusader");
        iron_dunes_logic::partition::update(list, ctx).unwrap();

        run_scripts(list, ctx, scripts).unwrap();

        assert!(matches!(state(list, crusader), AiStateId::Idle));
        assert_ne!(
            ai(list, crusader).last_command_source,
            CommandSource::Script
        );
    });
}

#[test]
fn exit_specific_building_orders_ai_riders_out_from_a_script() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"ExitBuilding",
            vec![then(
                action::EXIT_SPECIFIC_BUILDING,
                vec![name_parameter(parameter::UNIT, b"CommandCenter")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let building = spawn(list, ctx, b"AmericaCommandCenter", own, [150.0, 100.0, 0.0]);
        name_object(list, building, b"CommandCenter");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("Rider{i}").as_bytes());
                rider
            })
            .collect();
        fill_container(list, ctx, building, &riders);
        assert!(contained(list, building).len() == 2);

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert_eq!(list.objects[rider].contained_by, Some(building));
            assert_eq!(ai(list, rider).last_command_source, CommandSource::Script);
            match state(list, rider) {
                AiStateId::Exit { goal } => assert_eq!(*goal, list.objects[building].id),
                other => panic!("the rider is not exiting: {other:?}"),
            }
        }
    });
}

#[test]
fn exit_specific_building_empties_a_container_without_ai() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"ExitBarracks",
            vec![then(
                action::EXIT_SPECIFIC_BUILDING,
                vec![name_parameter(parameter::UNIT, b"Barracks")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let building = spawn(list, ctx, b"AmericaBarracks", own, [150.0, 100.0, 0.0]);
        name_object(list, building, b"Barracks");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("Rider{i}").as_bytes());
                rider
            })
            .collect();
        fill_container(list, ctx, building, &riders);

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert_eq!(list.objects[rider].contained_by, None);
        }
        assert!(contained(list, building).is_empty());
    });
}

#[test]
fn exit_specific_building_ignores_a_non_structure() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"ExitTruck",
            vec![then(
                action::EXIT_SPECIFIC_BUILDING,
                vec![name_parameter(parameter::UNIT, b"Truck")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let truck = spawn(list, ctx, b"TransportTruck", own, [150.0, 100.0, 0.0]);
        name_object(list, truck, b"Truck");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("Rider{i}").as_bytes());
                rider
            })
            .collect();
        fill_container(list, ctx, truck, &riders);
        assert_eq!(contained(list, truck).len(), 2);

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert_eq!(list.objects[rider].contained_by, Some(truck));
        }
        assert_eq!(contained(list, truck).len(), 2);
    });
}

#[test]
fn unit_destroy_all_contained_kills_the_riders_and_spares_the_container() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"DestroyRiders",
            vec![then(
                action::UNIT_DESTROY_ALL_CONTAINED,
                vec![name_parameter(parameter::UNIT, b"Barracks")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let building = spawn(list, ctx, b"AmericaBarracks", own, [150.0, 100.0, 0.0]);
        name_object(list, building, b"Barracks");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("Rider{i}").as_bytes());
                rider
            })
            .collect();
        fill_container(list, ctx, building, &riders);

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert!(list.objects[rider].effectively_dead);
        }
        assert!(!list.objects[building].effectively_dead);
        assert_eq!(list.objects[building].contained_by, None);
        process_destroy_list(list, ctx).unwrap();
        assert!(contained(list, building).is_empty());
        assert!(!list.objects[building].effectively_dead);
    });
}

#[test]
fn unit_destroy_all_contained_ignores_missing_and_empty_containers() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"DestroyMissing",
            vec![
                then(
                    action::UNIT_DESTROY_ALL_CONTAINED,
                    vec![name_parameter(parameter::UNIT, b"Missing")],
                ),
                then(
                    action::UNIT_DESTROY_ALL_CONTAINED,
                    vec![name_parameter(parameter::UNIT, b"Barracks")],
                ),
            ],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let building = spawn(list, ctx, b"AmericaBarracks", own, [150.0, 100.0, 0.0]);
        name_object(list, building, b"Barracks");

        run_scripts(list, ctx, scripts).unwrap();

        assert!(!list.objects[building].effectively_dead);
        assert!(contained(list, building).is_empty());
    });
}

#[test]
fn exit_specific_building_empties_a_tunnel_without_ai() {
    // `TunnelContain::removeAllContained(FALSE)`, whose list is the shared
    // tunnel system's rather than a transport's own.
    let scripts = ScriptList {
        scripts: vec![script(
            b"ExitTunnel",
            vec![then(
                action::EXIT_SPECIFIC_BUILDING,
                vec![name_parameter(parameter::UNIT, b"Tunnel")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"AmericaTunnel", own, [150.0, 100.0, 0.0]);
        name_object(list, tunnel, b"Tunnel");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("TunnelRider{i}").as_bytes());
                contain_in_tunnel(list, ctx, 1, tunnel, rider);
                rider
            })
            .collect();
        assert_eq!(
            ctx.players.players[1]
                .tunnel_system
                .as_ref()
                .unwrap()
                .contained
                .len(),
            2
        );

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert_eq!(list.objects[rider].contained_by, None);
            assert!(!list.objects[rider].effectively_dead);
        }
        assert!(ctx.players.players[1]
            .tunnel_system
            .as_ref()
            .unwrap()
            .contained
            .is_empty());
    });
}

#[test]
fn exit_specific_building_orders_heal_riders_out_from_a_script() {
    // `HealContain` keeps no open-contain list of its own, so the AI
    // evacuation has to find the objects naming it.
    let scripts = ScriptList {
        scripts: vec![script(
            b"ExitHealPad",
            vec![then(
                action::EXIT_SPECIFIC_BUILDING,
                vec![name_parameter(parameter::UNIT, b"HealPad")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let pad = spawn(list, ctx, b"AmericaHealPad", own, [150.0, 100.0, 0.0]);
        name_object(list, pad, b"HealPad");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("HealRider{i}").as_bytes());
                contain_in_heal(list, pad, rider, i as u32);
                rider
            })
            .collect();

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert_eq!(ai(list, rider).last_command_source, CommandSource::Script);
            match state(list, rider) {
                AiStateId::Exit { goal } => assert_eq!(*goal, list.objects[pad].id),
                other => panic!("the heal rider is not exiting: {other:?}"),
            }
        }
    });
}

#[test]
fn exit_specific_building_retargets_shared_tunnel_riders_to_the_named_tunnel() {
    // `orderAllPassengersToExit` passes the named tunnel as the exit goal.
    // A rider in the same system may have entered by another tunnel, whose
    // id `aiExit` would otherwise use.
    let scripts = ScriptList {
        scripts: vec![script(
            b"ExitSecondTunnel",
            vec![then(
                action::EXIT_SPECIFIC_BUILDING,
                vec![name_parameter(parameter::UNIT, b"TunnelB")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let first = spawn(list, ctx, b"AmericaTunnelAI", own, [100.0, 100.0, 0.0]);
        name_object(list, first, b"TunnelA");
        let second = spawn(list, ctx, b"AmericaTunnelAI", own, [200.0, 100.0, 0.0]);
        name_object(list, second, b"TunnelB");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [100.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("SharedTunnelRider{i}").as_bytes());
                contain_in_tunnel(list, ctx, 1, first, rider);
                rider
            })
            .collect();

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert_eq!(
                list.objects[rider].contained_by,
                Some(first),
                "the rider stays in the tunnel it entered"
            );
            assert_eq!(ai(list, rider).last_command_source, CommandSource::Script);
            match state(list, rider) {
                AiStateId::Exit { goal } => assert_eq!(*goal, list.objects[second].id),
                other => panic!("the shared tunnel rider is not exiting: {other:?}"),
            }
        }
    });
}

#[test]
fn unit_destroy_all_contained_kills_tunnel_riders() {
    // `TunnelContain::iterateContained` walks the shared system list.
    let scripts = ScriptList {
        scripts: vec![script(
            b"DestroyTunnelRiders",
            vec![then(
                action::UNIT_DESTROY_ALL_CONTAINED,
                vec![name_parameter(parameter::UNIT, b"Tunnel")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"AmericaTunnel", own, [150.0, 100.0, 0.0]);
        name_object(list, tunnel, b"Tunnel");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("TunnelVictim{i}").as_bytes());
                contain_in_tunnel(list, ctx, 1, tunnel, rider);
                rider
            })
            .collect();

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert!(list.objects[rider].effectively_dead);
        }
        assert!(!list.objects[tunnel].effectively_dead);
        process_destroy_list(list, ctx).unwrap();
        assert!(ctx.players.players[1]
            .tunnel_system
            .as_ref()
            .unwrap()
            .contained
            .is_empty());
        assert!(!list.objects[tunnel].effectively_dead);
    });
}

#[test]
fn unit_destroy_all_contained_kills_heal_riders() {
    // A heal container's list is the objects naming it as their container.
    let scripts = ScriptList {
        scripts: vec![script(
            b"DestroyHealRiders",
            vec![then(
                action::UNIT_DESTROY_ALL_CONTAINED,
                vec![name_parameter(parameter::UNIT, b"HealPad")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let pad = spawn(list, ctx, b"AmericaHealPad", own, [150.0, 100.0, 0.0]);
        name_object(list, pad, b"HealPad");
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("HealVictim{i}").as_bytes());
                contain_in_heal(list, pad, rider, i as u32);
                rider
            })
            .collect();

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert!(list.objects[rider].effectively_dead);
        }
        assert!(!list.objects[pad].effectively_dead);
        process_destroy_list(list, ctx).unwrap();
        for &rider in &riders {
            assert_eq!(list.objects[rider].contained_by, None);
        }
        assert!(!list.objects[pad].effectively_dead);
    });
}

#[test]
fn unit_destroy_all_contained_follows_an_overlords_redirection() {
    // `OverlordContain::iterateContained` asks the portable structure it
    // carries, not its own one-rider list, so this kills the passengers and
    // leaves both containers alive.
    let scripts = ScriptList {
        scripts: vec![script(
            b"DestroyOverlordRiders",
            vec![then(
                action::UNIT_DESTROY_ALL_CONTAINED,
                vec![name_parameter(parameter::UNIT, b"Overlord")],
            )],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let own = ctx.players.players[1].default_team.unwrap();
        let overlord = spawn(list, ctx, b"ChinaOverlord", own, [150.0, 100.0, 0.0]);
        name_object(list, overlord, b"Overlord");
        let portable = spawn(list, ctx, b"ChinaPortable", own, [140.0, 100.0, 0.0]);
        name_object(list, portable, b"Portable");
        fill_container(list, ctx, overlord, &[portable]);
        assert_eq!(list.objects[portable].contained_by, Some(overlord));
        let riders: Vec<_> = (0..2)
            .map(|i| {
                let rider = spawn(
                    list,
                    ctx,
                    b"AmericaRanger",
                    own,
                    [145.0 + i as f32, 95.0, 0.0],
                );
                name_object(list, rider, format!("OverlordRider{i}").as_bytes());
                contain_in_transport(list, portable, rider, i as u32);
                rider
            })
            .collect();

        run_scripts(list, ctx, scripts).unwrap();

        for &rider in &riders {
            assert!(list.objects[rider].effectively_dead);
        }
        assert!(!list.objects[portable].effectively_dead);
        assert!(!list.objects[overlord].effectively_dead);
        process_destroy_list(list, ctx).unwrap();
        assert!(contained(list, portable).is_empty());
        assert_eq!(list.objects[portable].contained_by, Some(overlord));
        assert!(!list.objects[overlord].effectively_dead);
    });
}

#[test]
fn an_unported_action_keeps_the_unsupported_error() {
    let scripts = ScriptList {
        scripts: vec![script(
            b"Unported",
            vec![then(action::PLAYER_DISABLE_FACTORIES, Vec::new())],
        )],
        groups: Vec::new(),
    };
    with_game(scripts, |list, ctx, scripts| {
        let error = run_scripts(list, ctx, scripts).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(
            error.to_string().contains("PLAYER_DISABLE_FACTORIES"),
            "the error names the action: {error}"
        );
    });
}
