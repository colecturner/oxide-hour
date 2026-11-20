// `ObjectDefectionHelper`: a Normal-phase sleepy module whose timer clears
// the private `UNDETECTED_DEFECTOR` status, after the Initial-phase AI and
// before the Final-phase helpers, and whose early exits follow the original.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::capture::{defect_with_detection, is_undetected_defector};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{Helper, ModuleKind, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::do_special_power_at_object;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::Phase;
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
Object Target
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object Soldier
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
    PreparationTime = 1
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

fn helper_module(list: &ObjectList, object: usize, helper: Helper) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| m.kind == ModuleKind::Helper(helper))
        .expect("a helper module")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AIUpdateInterface")
}

#[test]
fn the_defection_helper_updates_in_the_normal_phase_between_initial_and_final() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let soldier = spawn(list, ctx, b"Soldier", computer_team, [200.0, 200.0, 0.0]);
        let now = ctx.frame;
        // `Object::defect` sets the status and calls `startDefectionTimer`,
        // which wakes the object's own helper for the next Normal phase.
        defect_with_detection(list, ctx, soldier, team, 2).unwrap();
        assert_eq!(list.objects[soldier].defection_detection_end, now + 2);
        assert!(is_undetected_defector(list, soldier));

        update_objects(list, ctx).unwrap();
        assert!(is_undetected_defector(list, soldier));

        let defection = helper_module(list, soldier, Helper::Defection);
        let status = helper_module(list, soldier, Helper::WeaponStatus);
        let ai = ai_module(list, soldier);
        let template = &ctx.things.templates[list.objects[soldier].template];
        // The helper is a Normal-phase sleepy module; AI is Initial and the
        // weapon status helper is Final.
        assert_eq!(
            list.objects[soldier].modules[defection].update_phase(&template.behavior_modules),
            Phase::Normal
        );
        assert_eq!(
            list.objects[soldier].modules[ai].update_phase(&template.behavior_modules),
            Phase::Initial
        );
        assert_eq!(
            list.objects[soldier].modules[status].update_phase(&template.behavior_modules),
            Phase::Final
        );

        // The helper and the Final helper are due this frame, and the phase
        // bits put them in the original order: Initial, then Normal, then
        // Final. The idle AI may sleep for frames, but its phase bits are
        // still Initial.
        let at = |module: usize| -> u32 {
            list.objects[soldier].modules[module]
                .update
                .expect("an update module")
                .next_call_frame_and_phase
        };
        assert_eq!(at(ai) & 3, Phase::Initial as u32);
        assert_eq!(at(defection) >> 2, ctx.frame);
        assert_eq!(at(status) >> 2, ctx.frame);
        assert_eq!(at(defection) & 3, Phase::Normal as u32);
        assert_eq!(at(status) & 3, Phase::Final as u32);
        assert!(at(defection) < at(status));

        // The absolute end frame, not a counter: one more frame still hides
        // the defector, and the frame after clears it.
        update_objects(list, ctx).unwrap();
        assert!(is_undetected_defector(list, soldier));
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, soldier));
        assert_eq!(list.objects[soldier].defection_detection_end, 0);
    });
}

#[test]
fn a_defection_timer_outlives_the_caster_that_caused_it() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let target = spawn(list, ctx, b"Target", computer_team, [250.0, 200.0, 0.0]);
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let lotus_id = list.objects[lotus].id;
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", target).unwrap();

        let mut captured_at = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if list.objects[target].team == human_team {
                captured_at = Some(ctx.frame - 1);
                break;
            }
        }
        let captured_at = captured_at.expect("the building was captured");
        assert!(is_undetected_defector(list, target));
        // `Object::defect` woke the target's own helper for the next frame
        // in the Normal phase; the timer is not a global after-loop pass.
        let helper = helper_module(list, target, Helper::Defection);
        let schedule = list.objects[target].modules[helper]
            .update
            .expect("an update module");
        assert_eq!(schedule.next_call_frame(), captured_at + 1);
        assert_eq!(schedule.phase(), Phase::Normal as u32);
        assert_eq!(
            list.objects[target].defection_detection_end,
            captured_at + 1
        );

        // The caster dies before the target's timer frame. The helper lives
        // on the defected object, not on the caster, so it still runs.
        destroy_object(list, ctx, lotus).unwrap();
        assert!(is_undetected_defector(list, target));
        update_objects(list, ctx).unwrap();
        assert_eq!(list.find(lotus_id), None);
        assert!(!is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 0);
        assert_eq!(ctx.frame, captured_at + 2);
    });
}

#[test]
fn an_effectively_dead_or_firing_defector_loses_the_status_before_its_timer_ends() {
    with_game(|list, ctx, human, computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let dead = spawn(list, ctx, b"Target", computer_team, [200.0, 200.0, 0.0]);
        let firing = spawn(list, ctx, b"Target", computer_team, [300.0, 200.0, 0.0]);
        for object in [dead, firing] {
            defect_with_detection(list, ctx, object, team, 100).unwrap();
            assert_eq!(
                list.objects[object].defection_detection_end,
                ctx.frame + 100
            );
        }
        list.objects[dead].effectively_dead = true;
        list.objects[firing].status |= status_bit("IS_FIRING_WEAPON");

        // First frame is before the helper's next wake; the second is its
        // Normal-phase update, which sees the early exits long before the
        // absolute end frame.
        update_objects(list, ctx).unwrap();
        assert!(is_undetected_defector(list, dead));
        assert!(is_undetected_defector(list, firing));
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, dead));
        assert!(!is_undetected_defector(list, firing));
        assert_eq!(list.objects[dead].defection_detection_end, 0);
        assert_eq!(list.objects[firing].defection_detection_end, 0);
    });
}
