// `GenericObjectCreationNugget::InvulnerableTime` through
// `Object::goInvulnerable`: the private `UNDETECTED_DEFECTOR` status and the
// object's `ObjectDefectionHelper` timer, so an ejected pilot is hidden for
// the stock 2000 ms. See `reference/ea-ObjectCreationList.cpp:1032-1035`,
// `reference/ea-Object.cpp:6247-6258` and `reference/ea-Object.cpp:1570-1594`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, max_health, BodyGlobals, DamageInfo};
use oxide_hour_logic::capture::is_undetected_defector;
use oxide_hour_logic::contain::relationship;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Weapon Rifle
  AttackRange = 500.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 10
End
ObjectCreationList OCL_EjectPilotOnGround
  CreateObject
    ObjectNames = Pilot
    Count = 1
    InvulnerableTime = 2000
    Disposition = LIKE_EXISTING
  End
End
ObjectCreationList OCL_EjectPilotViaParachute
  CreateObject
    ObjectNames = PilotAir
    Count = 1
    InvulnerableTime = 2000
    Disposition = LIKE_EXISTING
  End
End
ObjectCreationList OCL_EjectPilotNoInvulnerable
  CreateObject
    ObjectNames = Pilot
    Count = 1
    Disposition = LIKE_EXISTING
  End
End
ObjectCreationList OCL_EjectPilotZeroInvulnerable
  CreateObject
    ObjectNames = Pilot
    Count = 1
    InvulnerableTime = 0
    Disposition = LIKE_EXISTING
  End
End
Object Pilot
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
Object PilotAir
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
Object PilotDying
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EjectPilotDie ModuleTag_Eject
    GroundCreationList = OCL_EjectPilotOnGround
    AirCreationList = OCL_EjectPilotViaParachute
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object PilotDyingNoInvulnerable
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EjectPilotDie ModuleTag_Eject
    GroundCreationList = OCL_EjectPilotNoInvulnerable
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object PilotDyingZeroInvulnerable
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = EjectPilotDie ModuleTag_Eject
    GroundCreationList = OCL_EjectPilotZeroInvulnerable
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Dummy
  KindOf = INFANTRY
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
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human, enemies) in [
        ("", false, ""),
        ("Human", true, "Computer"),
        ("Computer", false, "Human"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerEnemies", DictValue::AsciiString(enemies.into()));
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

/// `Object::kill` through the body, which runs the death modules' `onDie`
/// (the `EjectPilotDie` here) without the frame's destroy-list pass.
fn kill(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

fn made_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    name: &[u8],
    producer: u32,
) -> Vec<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.id != INVALID_ID && o.template == template && o.producer == producer)
        .map(|(i, _)| i)
        .collect()
}

fn the_pilot(list: &ObjectList, ctx: &NewObjectContext<'_>, source: usize) -> usize {
    let source_id = list.objects[source].id;
    let pilots = made_of(list, ctx, b"Pilot", source_id);
    assert_eq!(pilots.len(), 1, "the ejection made one pilot");
    pilots[0]
}

/// `EjectPilotDie` picks the ground list at z = 0 because the default
/// global gravity is -1, so `isSignificantlyAboveTerrain` is false. The
/// pilot is made at frame 100; the stock 2000 ms `InvulnerableTime` is
/// `ceil(2000 * 30 / 1000) = 60` frames.
#[test]
fn the_stock_ejection_ocls_start_the_pilot_timer_at_the_creation_frame() {
    with_game(|list, ctx, _, computer| {
        let team = ctx.players.players[computer].default_team.unwrap();
        ctx.frame = 100;
        let source = spawn(list, ctx, b"PilotDying", team, [100.0, 100.0, 0.0]);
        kill(list, ctx, source);
        let pilot = the_pilot(list, ctx, source);
        assert_eq!(list.objects[pilot].team, team);
        assert!(is_undetected_defector(list, pilot));
        assert_eq!(list.objects[pilot].defection_detection_end, 160);
    });
}

/// The air branch is `EjectPilotDie`'s other stock ejection list; it goes
/// through the same OCL `CreateObject` nugget and must not stop either.
#[test]
fn the_airborne_stock_ejection_ocl_starts_the_same_timer() {
    with_game(|list, ctx, _, computer| {
        let team = ctx.players.players[computer].default_team.unwrap();
        ctx.frame = 100;
        let source = spawn(list, ctx, b"PilotDying", team, [100.0, 100.0, 100.0]);
        kill(list, ctx, source);
        // The airborne branch must have chosen the air list, not the ground
        // one: the two lists make differently named objects here.
        let source_id = list.objects[source].id;
        let pilots = made_of(list, ctx, b"PilotAir", source_id);
        assert_eq!(pilots.len(), 1, "the air ejection made its pilot");
        let pilot = pilots[0];
        assert!(is_undetected_defector(list, pilot));
        assert_eq!(list.objects[pilot].defection_detection_end, 160);
    });
}

/// `ObjectDefectionHelper::update` clears the status when
/// `now >= m_defectionDetectionEnd`. The helper's first wake is frame 101,
/// so frames 101..=159 are 59 updates that keep the pilot hidden, and the
/// update at frame 160 is the 60th, which gives it away.
#[test]
fn the_helper_keeps_the_pilot_hidden_for_fifty_nine_updates_and_clears_it_on_the_sixtieth() {
    with_game(|list, ctx, _, computer| {
        let team = ctx.players.players[computer].default_team.unwrap();
        ctx.frame = 100;
        let source = spawn(list, ctx, b"PilotDying", team, [100.0, 100.0, 0.0]);
        kill(list, ctx, source);
        let pilot = the_pilot(list, ctx, source);
        assert_eq!(list.objects[pilot].defection_detection_end, 160);

        // The helper was woken for frame 101; this update runs frame 100.
        update_objects(list, ctx).unwrap();
        assert_eq!(ctx.frame, 101);
        for update in 1..=59 {
            assert!(
                is_undetected_defector(list, pilot),
                "hidden before helper update {update}"
            );
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ctx.frame, 160);
        assert!(is_undetected_defector(list, pilot));

        // The absolute end frame, not a counter.
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, pilot));
        assert_eq!(list.objects[pilot].defection_detection_end, 0);
    });
}

/// `Object::getRelationship` returns neutral when the object itself is an
/// undetected defector, so a pilot's AI does not give it away, and allies
/// when the other object is one. Nothing changes the pilot's team; only
/// the private status does this. Once the helper clears it, the ordinary
/// enemy relationship applies both ways.
#[test]
fn an_enemy_treats_the_invulnerable_pilot_as_an_ally_until_the_timer_ends() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.frame = 100;
        let source = spawn(list, ctx, b"PilotDying", computer_team, [100.0, 100.0, 0.0]);
        kill(list, ctx, source);
        let pilot = the_pilot(list, ctx, source);
        let enemy = spawn(list, ctx, b"Dummy", human_team, [200.0, 100.0, 0.0]);

        // The pilot sees its team's enemy as neutral, and the enemy sees
        // the pilot as its own.
        assert_eq!(relationship(list, ctx, pilot, enemy), Relationship::Neutral);
        assert_eq!(relationship(list, ctx, enemy, pilot), Relationship::Allies);

        // Run through the helper's 60th update at frame 160.
        for _ in 0..61 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ctx.frame, 161);
        assert!(!is_undetected_defector(list, pilot));
        assert_eq!(relationship(list, ctx, pilot, enemy), Relationship::Enemies);
        assert_eq!(relationship(list, ctx, enemy, pilot), Relationship::Enemies);
    });
}

/// `doStuffToObj` only calls `goInvulnerable` for a positive time, so an
/// absent or zero field leaves the object's own constructor state: no
/// status and no timer.
#[test]
fn no_or_zero_invulnerable_time_leaves_no_status_or_timer() {
    with_game(|list, ctx, _, computer| {
        let team = ctx.players.players[computer].default_team.unwrap();
        ctx.frame = 100;
        for name in [
            &b"PilotDyingNoInvulnerable"[..],
            b"PilotDyingZeroInvulnerable",
        ] {
            let source = spawn(list, ctx, name, team, [100.0, 100.0, 0.0]);
            kill(list, ctx, source);
            let pilot = the_pilot(list, ctx, source);
            assert!(!is_undetected_defector(list, pilot));
            assert_eq!(list.objects[pilot].defection_detection_end, 0);
        }
    });
}

/// The invulnerability is only the defection helper's status: an
/// OCL-created pilot still fires through the AI and weapon paths, and
/// `clear_undetected_defector` on the way gives it away before its timer.
#[test]
fn an_invulnerable_pilot_still_gives_itself_away_by_firing() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        ctx.frame = 100;
        let source = spawn(list, ctx, b"PilotDying", computer_team, [100.0, 100.0, 0.0]);
        kill(list, ctx, source);
        let pilot = the_pilot(list, ctx, source);
        assert!(is_undetected_defector(list, pilot));
        let target = spawn(list, ctx, b"Dummy", human_team, [150.0, 100.0, 0.0]);
        let module = list.objects[pilot]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AIUpdateInterface");
        ai_attack_object_with_max_shots(
            list,
            ctx,
            pilot,
            module,
            target,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let mut fired = false;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[pilot].status & status_bit("IS_FIRING_WEAPON") != 0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the pilot reached the fire state");
        assert!(!is_undetected_defector(list, pilot));
        assert_eq!(list.objects[pilot].defection_detection_end, 0);
    });
}
