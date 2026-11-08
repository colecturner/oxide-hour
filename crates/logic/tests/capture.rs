// `Object::defect` through Black Lotus: production is cancelled and refunded,
// parked units follow the building, and the defection detection time runs.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::capture::{defect_with_detection, is_undetected_defector};
use iron_dunes_logic::command_button::do_command_button;
use iron_dunes_logic::contain::relationship;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::production::production;
use iron_dunes_logic::special_power::do_special_power_at_object;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
SpecialPower CaptureBuilding
  Enum = SPECIAL_BLACKLOTUS_CAPTURE_BUILDING
  ReloadTime = 1000
End
Weapon Rifle
  AttackRange = 500.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 10
End
Upgrade Upgrade_Better
  Type = PLAYER
  BuildTime = 0.1
  BuildCost = 100
End
CommandButton Command_Better
  Command = PLAYER_UPGRADE
  Upgrade = Upgrade_Better
End
CommandSet LabSet
  1 = Command_Better
End
Object Lab
  KindOf = STRUCTURE IMMOBILE
  CommandSet = LabSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object Airfield
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 2
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object ParkedJet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Mine
  KindOf = MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50
    InitialHealth = 50
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 2
End
Object Lookout
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    DamagePercentToUnits = 50
    IsEnclosingContainer = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Shooter
  KindOf = INFANTRY
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Lotus
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = CaptureBuilding
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = CaptureBuilding
    StartAbilityRange = 150
    PreparationTime = 5
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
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

fn capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    lotus: usize,
    target: usize,
    human_team: usize,
) -> u32 {
    do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", target).unwrap();
    for _ in 0..20 {
        update_objects(list, ctx).unwrap();
        if list.objects[target].team == human_team {
            return ctx.frame - 1;
        }
    }
    panic!("the building was captured");
}

#[test]
fn capturing_a_factory_cancels_and_refunds_its_production() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lab = spawn(list, ctx, b"Lab", computer_team, [250.0, 200.0, 0.0]);
        let lab_id = list.objects[lab].id;
        let mine = spawn(list, ctx, b"Mine", computer_team, [240.0, 180.0, 0.0]);
        list.objects[mine].producer = lab_id;
        ctx.players.players[computer].money = 200;
        let button = ctx.commands.find_button(b"Command_Better").unwrap();
        do_command_button(list, ctx, lab, button, CommandSource::Script).unwrap();
        assert_eq!(ctx.players.players[computer].money, 100);
        assert_eq!(production(list, ctx, lab).unwrap().queue.len(), 1);
        assert_ne!(ctx.players.players[computer].upgrades_in_progress, 0);

        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let captured_at = capture(list, ctx, lotus, lab, human_team);
        assert_eq!(list.objects[lab].team, human_team);
        assert!(production(list, ctx, lab).unwrap().queue.is_empty());
        assert_eq!(ctx.players.players[computer].money, 200);
        assert_eq!(ctx.players.players[computer].upgrades_in_progress, 0);
        // A mine this structure produced follows it, without a defection
        // timer of its own.
        assert_eq!(list.objects[mine].team, human_team);
        assert!(!is_undetected_defector(list, mine));
        assert!(is_undetected_defector(list, lab));
        // One frame of defector status, as `defect(..., 1)` asks for.
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, lab));
        assert_eq!(ctx.frame, captured_at + 2);
    });
}

#[test]
fn capturing_an_airfield_defects_parked_units_and_releases_the_airborne_one() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let airfield = spawn(list, ctx, b"Airfield", computer_team, [500.0, 500.0, 0.0]);
        let grounded = spawn(list, ctx, b"ParkedJet", computer_team, [500.0, 500.0, 0.0]);
        let airborne = spawn(list, ctx, b"ParkedJet", computer_team, [500.0, 500.0, 80.0]);
        // The parking place builds its spaces on its second update.
        let module = list.objects[airfield]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
            .unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let airfield_id = list.objects[airfield].id;
        let grounded_id = list.objects[grounded].id;
        let airborne_id = list.objects[airborne].id;
        if let ModuleState::ParkingPlace(state) = &mut list.objects[airfield].modules[module].state
        {
            assert_eq!(state.spaces.len(), 2);
            state.spaces[0].object_in_space = grounded_id;
            state.spaces[1].object_in_space = airborne_id;
        }
        list.objects[grounded].producer = airfield_id;
        list.objects[airborne].producer = airfield_id;

        let lotus = spawn(list, ctx, b"Lotus", human_team, [450.0, 500.0, 0.0]);
        capture(list, ctx, lotus, airfield, human_team);
        assert_eq!(list.objects[airfield].team, human_team);
        // A unit on the ground defects with the building.
        assert_eq!(list.objects[grounded].team, human_team);
        assert!(is_undetected_defector(list, grounded));
        assert_eq!(list.objects[grounded].producer, airfield_id);
        // A unit above the terrain and not landing loses its space and its
        // producer instead, and stays with its old team.
        assert_eq!(list.objects[airborne].team, computer_team);
        assert_eq!(list.objects[airborne].producer, INVALID_ID);
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
            unreachable!("a parking place");
        };
        assert_eq!(state.spaces[0].object_in_space, list.objects[grounded].id);
        assert_eq!(state.spaces[1].object_in_space, INVALID_ID);

        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, grounded));
    });
}

#[test]
fn capturing_a_garrison_empties_it_without_changing_its_team() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Lookout", computer_team, [300.0, 300.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [300.0, 300.0, 0.0]);
        let module = list.objects[bunker]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .unwrap();
        if let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state {
            state.contain.contained.push(rider);
        }
        list.objects[rider].contained_by = Some(bunker);
        list.objects[rider].contained_by_frame = ctx.frame;
        list.objects[bunker].status |= status_bit("CAN_ATTACK");

        let lotus = spawn(list, ctx, b"Lotus", human_team, [250.0, 300.0, 0.0]);
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", bunker).unwrap();
        for _ in 0..20 {
            update_objects(list, ctx).unwrap();
        }
        // `removeAllContained(TRUE)` empties the garrison and leaves the
        // building neutral; it is not set to the capturer's team.
        assert_eq!(list.objects[bunker].team, computer_team);
        assert_eq!(list.objects[rider].contained_by, None);
        let ModuleState::Garrison(state) = &list.objects[bunker].modules[module].state else {
            unreachable!("a garrison");
        };
        assert!(state.contain.contained.is_empty());
        assert_eq!(list.objects[bunker].status & status_bit("CAN_ATTACK"), 0);
        assert!(!is_undetected_defector(list, bunker));
    });
}

#[test]
fn a_dying_garrison_hurts_its_riders_then_removes_them() {
    with_game(|list, ctx, _human, computer| {
        let team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", team, [300.0, 300.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", team, [300.0, 300.0, 0.0]);
        let module = list.objects[bunker]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .unwrap();
        if let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state {
            state.original_team = Some(team);
            state.contain.contained.push(rider);
        }
        list.objects[rider].contained_by = Some(bunker);
        list.objects[rider].contained_by_frame = ctx.frame;
        list.objects[bunker].status |= status_bit("CAN_ATTACK");
        let bunker_id = list.objects[bunker].id;

        // `OpenContain::onDie`: the riders take 50% of their greatest health,
        // then `GarrisonContain::removeAllContained` removes what is left.
        let info = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 1000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, bunker, &info).unwrap();
        assert_eq!(health(&list.objects[rider]), 50.0);
        assert!(!list.objects[rider].effectively_dead);
        assert_eq!(list.objects[rider].contained_by, None);
        let ModuleState::Garrison(state) = &list.objects[bunker].modules[module].state else {
            unreachable!("a garrison");
        };
        assert!(state.contain.contained.is_empty());
        assert_ne!(list.objects[bunker].status & status_bit("DESTROYED"), 0);
        update_objects(list, ctx).unwrap();
        assert_eq!(list.find(bunker_id), None);
        assert_eq!(list.objects[rider].contained_by, None);
    });
}

#[test]
fn an_undetected_defector_is_neutral_to_itself_and_an_ally_to_others() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let defector = spawn(list, ctx, b"Rifleman", computer_team, [100.0, 100.0, 0.0]);
        let viewer = spawn(list, ctx, b"Rifleman", human_team, [200.0, 100.0, 0.0]);
        // `Object::defect` itself starts the timer, so the status and its
        // helper schedule come from the real defection lifecycle.
        defect_with_detection(list, ctx, defector, human_team, 2).unwrap();
        assert_eq!(list.objects[defector].team, human_team);
        assert!(is_undetected_defector(list, defector));
        assert_eq!(
            list.objects[defector].defection_detection_end,
            ctx.frame + 2
        );
        // `Object::getRelationship`: my own AI sees me as neutral, and
        // everyone else sees me as their own.
        assert_eq!(
            relationship(list, ctx, defector, viewer),
            Relationship::Neutral
        );
        assert_eq!(
            relationship(list, ctx, viewer, defector),
            Relationship::Allies
        );
        // The helper's timer clears it at its absolute end frame.
        update_objects(list, ctx).unwrap();
        assert!(is_undetected_defector(list, defector));
        update_objects(list, ctx).unwrap();
        assert!(is_undetected_defector(list, defector));
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, defector));
        assert_eq!(list.objects[defector].defection_detection_end, 0);
    });
}

#[test]
fn a_destroyed_mine_does_not_follow_its_captured_structure() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lab = spawn(list, ctx, b"Lab", computer_team, [250.0, 200.0, 0.0]);
        let lab_id = list.objects[lab].id;
        let mine = spawn(list, ctx, b"Mine", computer_team, [240.0, 180.0, 0.0]);
        let mine_id = list.objects[mine].id;
        list.objects[mine].producer = lab_id;
        // `processDestroyList` leaves the slot's team and producer behind.
        destroy_object(list, ctx, mine).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.find(mine_id), None);
        assert_eq!(list.objects[mine].producer, lab_id);

        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        capture(list, ctx, lotus, lab, human_team);
        // Upstream walks live objects only, so the dead slot is untouched.
        assert_eq!(list.objects[mine].team, computer_team);
        assert!(!ctx.teams.teams[human_team].members.contains(&mine));
    });
}

#[test]
fn firing_gives_a_defector_away() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;

    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let shooter = spawn(list, ctx, b"Shooter", computer_team, [200.0, 200.0, 0.0]);
        let victim = spawn(list, ctx, b"Rifleman", computer_team, [220.0, 200.0, 0.0]);
        let module = list.objects[shooter]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AIUpdateInterface");
        // Defect the shooter to the human side with a timer far beyond the
        // frames this test runs, through the real `Object::defect` path.
        defect_with_detection(list, ctx, shooter, human_team, 100).unwrap();
        assert_eq!(
            list.objects[shooter].defection_detection_end,
            ctx.frame + 100
        );
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            module,
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        let mut fired = false;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[shooter].status & status_bit("IS_FIRING_WEAPON") != 0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the shooter reached the fire state");
        // `Object::fireCurrentWeapon`/`preFireCurrentWeapon` clear the bit,
        // even though this defector's timer has not ended.
        assert!(!is_undetected_defector(list, shooter));
        assert_eq!(list.objects[shooter].defection_detection_end, 0);
    });
}
