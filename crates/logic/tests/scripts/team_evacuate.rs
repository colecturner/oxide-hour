//! `TEAM_KILL` and `TEAM_DELETE`: `Team::killTeam` and `Team::deleteTeam`'s
//! default-team evacuation empty occupied containers before the members are
//! killed or destroyed, collecting all containers first so a removal that
//! changes a member's team cannot shift the walk.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Transport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object CargoPlane
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY PARACHUTABLE
    OrientLikeContainerOnExit = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Chute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ParachuteContain ModuleTag_Contain
    AllowInsideKindOf = INFANTRY
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Portable
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Overlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
";

struct Game {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
}

impl Game {
    fn new() -> Self {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human) in [("", false), ("Player_1", true)] {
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
        let mut team_dict = Dict::default();
        team_dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(b"TeamA".to_vec()),
        );
        team_dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(b"Player_1".to_vec()),
        );
        sides.teams.push(team_dict);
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
        Self {
            data,
            keys,
            players,
            teams,
            random: Random::new(1),
        }
    }

    fn run<F>(&mut self, f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    {
        let mut list = ObjectList::default();
        let mut ctx = NewObjectContext {
            things: &self.data.things,
            locomotors: &self.data.locomotors,
            players: &mut self.players,
            teams: &mut self.teams,
            name_keys: &mut self.keys,
            random: &mut self.random,
            enable_repulsors: false,
            frame: 2,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &self.data.upgrades,
            commands: &self.data.commands,
            ai_data: &self.data.ai_data,
            weapons: &self.data.weapons,
            ocls: &self.data.ocls,
            fx_lists: &self.data.fx_lists,
            crates: &self.data.crates,
            ranks: &self.data.ranks,
            special_powers: &self.data.special_powers,
            sciences: &self.data.sciences,
            armors: &self.data.armor,
            player_templates: &self.data.player_templates,
            body: BodyGlobals::new(&self.data.global_data),
            minefield: MinefieldGlobals::new(&self.data.global_data),
            terrain: None,
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        f(&mut list, &mut ctx);
    }
}

fn make(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn containment_module(list: &ObjectList, object: usize, transport: bool) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                (&m.state, transport),
                (ModuleState::Transport(_), true) | (ModuleState::Garrison(_), false)
            )
        })
        .expect("a contain module")
}

fn put_in_transport(list: &mut ObjectList, transport: usize, rider: usize) {
    let module = containment_module(list, transport, true);
    let ModuleState::Transport(contain) = &mut list.objects[transport].modules[module].state else {
        unreachable!("a transport");
    };
    contain.contained.push(rider);
    list.set_contained_by(rider, Some(transport));
    list.objects[rider].contained_by_frame = 0;
}

fn put_in_garrison(list: &mut ObjectList, bunker: usize, rider: usize) {
    let module = containment_module(list, bunker, false);
    let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state else {
        unreachable!("a garrison");
    };
    state.contain.contained.push(rider);
    list.set_contained_by(rider, Some(bunker));
    list.objects[rider].contained_by_frame = 0;
}

/// A heal pad keeps no list of its own: its riders are those naming it.
fn put_in_heal(list: &mut ObjectList, pad: usize, rider: usize) {
    list.set_contained_by(rider, Some(pad));
    list.objects[rider].contained_by_frame = 0;
}

fn put_in_redirected_overlord(
    list: &mut ObjectList,
    overlord: usize,
    portable: usize,
    passenger: usize,
) {
    let module = list.objects[overlord]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Overlord(_)))
        .expect("an overlord module");
    let ModuleState::Overlord(contain) = &mut list.objects[overlord].modules[module].state else {
        unreachable!("an overlord");
    };
    contain.contained.push(portable);
    contain.redirection_activated = true;
    list.set_contained_by(portable, Some(overlord));
    put_in_transport(list, portable, passenger);
}

fn set_original_team(list: &mut ObjectList, bunker: usize, team: usize) {
    let module = containment_module(list, bunker, false);
    let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state else {
        unreachable!("a garrison");
    };
    state.original_team = Some(team);
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int: 0,
        real: 0.0,
        string: name.to_vec(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn install_team_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    action_type: i32,
    team: &[u8],
) {
    let scripts = ScriptList {
        scripts: vec![Script {
            name: b"Evacuate".to_vec(),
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
            actions: vec![ScriptAction {
                action_type,
                parameters: vec![name_parameter(parameter::TEAM, team)],
            }],
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    };
    list.scripts = Some(script_engine::new_map(
        ctx.teams,
        ctx.name_keys,
        ctx.random,
        &[None, Some(&scripts)],
    ));
}

fn destroyed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & OBJECT_STATUS_DESTROYED != 0
}

#[test]
fn team_kill_empties_a_transport_before_killing_the_team() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let transport = make(list, ctx, b"Transport", team_a);
        let extra = make(list, ctx, b"Rifleman", team_a);
        let rider1 = make(list, ctx, b"Rifleman", neutral);
        let rider2 = make(list, ctx, b"Rifleman", neutral);
        put_in_transport(list, transport, rider1);
        put_in_transport(list, transport, rider2);
        install_team_action(list, ctx, action::TEAM_KILL, b"TeamA");
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rider1].contained_by, None);
        assert_eq!(list.objects[rider2].contained_by, None);
        assert!(destroyed(list, transport));
        assert!(destroyed(list, extra));
    });
}

#[test]
fn team_delete_empties_a_default_teams_garrison() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let default = ctx.players.players[1].default_team.unwrap();
        let bunker = make(list, ctx, b"Bunker", default);
        let rider1 = make(list, ctx, b"Rifleman", neutral);
        let rider2 = make(list, ctx, b"Rifleman", neutral);
        put_in_garrison(list, bunker, rider1);
        put_in_garrison(list, bunker, rider2);
        let name = ctx.teams.prototypes[ctx.teams.teams[default].prototype]
            .name
            .clone();
        install_team_action(list, ctx, action::TEAM_DELETE, &name);
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rider1].contained_by, None);
        assert_eq!(list.objects[rider2].contained_by, None);
        assert!(destroyed(list, bunker));
    });
}

#[test]
fn a_team_with_no_riders_still_deletes_its_members() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let extra = make(list, ctx, b"Rifleman", team_a);
        install_team_action(list, ctx, action::TEAM_DELETE, b"TeamA");
        update_objects(list, ctx).unwrap();
        assert!(destroyed(list, extra));
    });
}

#[test]
fn a_destroyed_container_is_skipped() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let transport = make(list, ctx, b"Transport", team_a);
        let rider = make(list, ctx, b"Rifleman", neutral);
        put_in_transport(list, transport, rider);
        list.objects[transport].status |= OBJECT_STATUS_DESTROYED;
        install_team_action(list, ctx, action::TEAM_KILL, b"TeamA");
        update_objects(list, ctx).unwrap();
        // `Team::evacuateTeam` skips what is already destroyed; the
        // rider is left where it was.
        assert_eq!(list.objects[rider].contained_by, Some(transport));
    });
}

#[test]
fn team_kill_empties_a_heal_pads_contained_by_riders() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let pad = make(list, ctx, b"HealPad", team_a);
        let rider1 = make(list, ctx, b"Rifleman", neutral);
        let rider2 = make(list, ctx, b"Rifleman", neutral);
        put_in_heal(list, pad, rider1);
        put_in_heal(list, pad, rider2);
        install_team_action(list, ctx, action::TEAM_KILL, b"TeamA");
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rider1].contained_by, None);
        assert_eq!(list.objects[rider2].contained_by, None);
        assert!(destroyed(list, pad));
    });
}

#[test]
fn team_kill_empties_a_redirected_overlords_riders() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let extra = make(list, ctx, b"Rifleman", team_a);
        let portable = make(list, ctx, b"Portable", team_a);
        // Newest first in the team, so the overlord is beyond its
        // portable structure in the evacuation walk.
        let overlord = make(list, ctx, b"Overlord", team_a);
        let passenger = make(list, ctx, b"Rifleman", neutral);
        put_in_redirected_overlord(list, overlord, portable, passenger);
        install_team_action(list, ctx, action::TEAM_KILL, b"TeamA");
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[passenger].contained_by, None);
        assert!(destroyed(list, overlord));
        assert!(destroyed(list, portable));
        assert!(destroyed(list, extra));
    });
}

#[test]
fn every_container_is_collected_before_any_is_emptied() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        // Created last, so the bunker is first in `members`; emptying it
        // moves it back to the neutral team and removes it from the list
        // a live walk would follow.
        let transport = make(list, ctx, b"Transport", team_a);
        let bunker = make(list, ctx, b"Bunker", team_a);
        let garrison_rider = make(list, ctx, b"Rifleman", neutral);
        let transport_rider = make(list, ctx, b"Rifleman", neutral);
        put_in_garrison(list, bunker, garrison_rider);
        put_in_transport(list, transport, transport_rider);
        set_original_team(list, bunker, neutral);
        install_team_action(list, ctx, action::TEAM_KILL, b"TeamA");
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[garrison_rider].contained_by, None);
        assert_eq!(list.objects[transport_rider].contained_by, None);
    });
}

/// A chute counts its rider as `OpenContain::getContainCount` does, so
/// `evacuateTeam` empties it too. The chute, made after the plane, comes
/// first in `members`: its rider leaves while the chute still faces as it
/// did inside the plane, before the plane's `OrientLikeContainerOnExit`
/// turns the chute (MD_USA04's paradrop rangers at 1040).
#[test]
fn a_chute_in_a_plane_drops_its_rider_before_the_plane_drops_the_chute() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team_a = ctx.teams.create_team(b"TeamA", ctx.name_keys).unwrap();
        let plane = make(list, ctx, b"CargoPlane", team_a);
        let chute = make(list, ctx, b"Chute", team_a);
        let rider = make(list, ctx, b"Rifleman", team_a);
        iron_dunes_logic::object::set_orientation(list, ctx, plane, 1.0).unwrap();
        put_in_transport(list, plane, chute);
        let module = list.objects[chute]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
            .expect("a parachute module");
        let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state
        else {
            unreachable!("a parachute");
        };
        p.rider = Some(rider);
        list.set_contained_by(rider, Some(chute));
        install_team_action(list, ctx, action::TEAM_KILL, b"TeamA");
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[chute].contained_by, None);
        assert_eq!(list.objects[chute].orientation, 1.0);
        assert_eq!(list.objects[rider].orientation, 0.0);
    });
}
