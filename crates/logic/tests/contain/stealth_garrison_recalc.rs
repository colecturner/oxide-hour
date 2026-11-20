// `StealthUpdate`'s detected/undetected transition tells a garrisonable
// container to recalculate its apparent controlling player
// (`reference/ea-StealthUpdate.cpp:810-826`,
// `reference/ea-GarrisonContain.cpp:1206-1238`): the garrison remembers its
// original team, joins the first rider's player while anyone is inside, and
// goes back to the remembered team when the last rider leaves. A
// non-garrison container is not recalculated.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::deliver::ai_exit;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::stealth::mark_as_detected_by_ability;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Object Garrison
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    TimeForFullHeal = 100000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object StealthRider
  KindOf = INFANTRY STEALTH_GARRISON
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 5
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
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
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// Order a rider in through `AIEnterState`, as a player or script does, and
/// run until the container holds it: the real `addToContain`/`onContaining`.
fn enter_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter the container");
}

/// The garrison's contained list, in entry order.
fn contained(list: &ObjectList, garrison: usize) -> Vec<usize> {
    list.objects[garrison]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
        .expect("a garrison")
}

/// The garrison's remembered team, `GarrisonContain::m_originalTeam`.
fn original_team(list: &ObjectList, garrison: usize) -> Option<usize> {
    list.objects[garrison]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(state.original_team),
            _ => None,
        })
        .expect("a garrison")
}

fn has_status(list: &ObjectList, object: usize, name: &str) -> bool {
    list.objects[object].status & status_bit(name) != 0
}

#[test]
fn detecting_a_garrisoned_stealth_rider_recalculates_without_stopping() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        assert_ne!(human_team, computer_team);

        let garrison = spawn(list, ctx, b"Garrison", human_team, [150.0, 100.0, 0.0]);
        // Before its first rider the building is on its own (original) team
        // and `GarrisonContain::recalcApparentControllingPlayer` has not run.
        assert_eq!(list.objects[garrison].team, human_team);
        assert_eq!(original_team(list, garrison), None);

        let rider = spawn(
            list,
            ctx,
            b"StealthRider",
            computer_team,
            [150.0, 105.0, 0.0],
        );
        enter_container(list, ctx, garrison, rider);
        assert_eq!(list.objects[rider].contained_by, Some(garrison));
        // `onContaining` remembers the team the building had and joins the
        // first rider's player.
        assert_eq!(original_team(list, garrison), Some(human_team));
        assert_eq!(list.objects[garrison].team, computer_team);

        // A second rider from another player pins the reference's
        // `getContainList().begin()`: the first rider still decides. It
        // enters on the first rider's team (another player's collision
        // would put the first rider out) and is then moved with the real
        // `Object::setTeam`, which leaves contained riders inside.
        let second = spawn(
            list,
            ctx,
            b"StealthRider",
            computer_team,
            [150.0, 110.0, 0.0],
        );
        enter_container(list, ctx, garrison, second);
        capture::set_team(list, ctx, second, human_team).unwrap();
        assert_eq!(list.objects[second].contained_by, Some(garrison));
        assert_eq!(list.objects[second].team, human_team);
        assert_eq!(contained(list, garrison), vec![rider, second]);
        assert_eq!(list.objects[garrison].team, computer_team);

        // Put the building back on its original team through the real
        // `Object::setTeam`, leaving the rider inside. The next detection
        // change must recalculate the team from the rider; a no-op helper
        // (or a missed call) would leave it on `human_team`.
        capture::set_team(list, ctx, garrison, human_team).unwrap();
        assert_eq!(list.objects[garrison].team, human_team);
        assert_eq!(list.objects[rider].contained_by, Some(garrison));
        assert_eq!(list.objects[rider].team, computer_team);
        assert_eq!(contained(list, garrison), vec![rider, second]);

        // `markAsDetected` sets the expiry; the next `StealthUpdate` sets
        // `DETECTED` and asks the garrison to recalculate. The first rider
        // is still this rider, so the current team returns to its team.
        mark_as_detected_by_ability(list, ctx, rider).unwrap();
        let mut detected = false;
        for _ in 0..6 {
            update_objects(list, ctx).expect("detection recalculates the garrison");
            if has_status(list, rider, "DETECTED") {
                detected = true;
                break;
            }
        }
        assert!(detected, "the rider is detected");
        assert_eq!(list.objects[rider].team, computer_team);
        assert_eq!(contained(list, garrison), vec![rider, second]);
        assert_eq!(list.objects[garrison].team, computer_team);
        assert_eq!(original_team(list, garrison), Some(human_team));

        // Put it back on the original team while the rider is still
        // detected, so the clearing update's recalculation is observable
        // too.
        capture::set_team(list, ctx, garrison, human_team).unwrap();
        assert_eq!(list.objects[garrison].team, human_team);

        // When detection expires the next update clears `DETECTED` and
        // recalculates again. Retail still reads the first rider, so the
        // building returns to the rider's team while it is inside; only an
        // empty garrison goes back to the remembered team.
        for _ in 0..32 {
            update_objects(list, ctx).expect("clearing detection recalculates the garrison");
            if !has_status(list, rider, "DETECTED") {
                break;
            }
        }
        assert!(!has_status(list, rider, "DETECTED"));
        assert_eq!(list.objects[garrison].team, computer_team);
        assert_eq!(original_team(list, garrison), Some(human_team));

        // Order the first rider out through the AI: the second, now first,
        // takes over the building's team. With both gone the empty garrison
        // returns to the team it had before its first rider.
        let module = ai_module(list, rider);
        ai_exit(list, ctx, rider, module).unwrap();
        for _ in 0..600 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[second].contained_by, Some(garrison));
        assert_eq!(list.objects[garrison].team, human_team);

        let module = ai_module(list, second);
        ai_exit(list, ctx, second, module).unwrap();
        for _ in 0..600 {
            update_objects(list, ctx).unwrap();
            if list.objects[second].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[second].contained_by, None);
        assert_eq!(list.objects[garrison].team, human_team);
        assert_eq!(original_team(list, garrison), Some(human_team));
    });
}

#[test]
fn a_non_garrison_container_and_a_free_stealth_unit_keep_their_teams() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        assert_ne!(human_team, computer_team);

        // A heal pad is an `OpenContain` but not a `GarrisonContain`:
        // detection must not recalculate it.
        let pad = spawn(list, ctx, b"HealPad", human_team, [150.0, 100.0, 0.0]);
        let rider = spawn(
            list,
            ctx,
            b"StealthRider",
            computer_team,
            [150.0, 105.0, 0.0],
        );
        enter_container(list, ctx, pad, rider);
        assert_eq!(list.objects[rider].contained_by, Some(pad));
        assert_eq!(list.objects[pad].team, human_team);

        mark_as_detected_by_ability(list, ctx, rider).unwrap();
        for _ in 0..12 {
            update_objects(list, ctx).expect("a non-garrison container is not recalculated");
        }
        assert_eq!(list.objects[pad].team, human_team);

        // A stealth unit outside any container has no garrison to
        // recalculate either.
        let free = spawn(
            list,
            ctx,
            b"StealthRider",
            computer_team,
            [150.0, 150.0, 0.0],
        );
        mark_as_detected_by_ability(list, ctx, free).unwrap();
        for _ in 0..12 {
            update_objects(list, ctx).expect("a free stealth unit has no garrison");
        }
        assert_eq!(list.objects[free].team, computer_team);
    });
}
