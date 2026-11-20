//! `Object::isAbleToAttack`'s stinger-soldier branch: a portable structure
//! or spawner infantry whose slaved update names a live slaver cannot attack
//! while that slaver is `DISABLED_SUBDUED`, and falls through when the
//! slaver is gone. The stock stinger soldier's `INFANTRY
//! SPAWNS_ARE_THE_WEAPONS` kind is exercised through both `SlavedUpdate` and
//! `MobMemberSlavedUpdate`; the objects go through the real INI and object
//! lifecycle.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::mood;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `DISABLED_SUBDUED`.
const DISABLED_SUBDUED: u32 = 1 << 10;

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
Object SlavedStingerSoldier
  KindOf = INFANTRY PORTABLE_STRUCTURE SPAWNS_ARE_THE_WEAPONS CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object MobStingerSoldier
  KindOf = INFANTRY PORTABLE_STRUCTURE SPAWNS_ARE_THE_WEAPONS CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = MobMemberSlavedUpdate ModuleTag_Mob
    MustCatchUpRadius = 40
    NoNeedToCatchUpRadius = 15
    Squirrelliness = 0.5
    CatchUpCrisisBailTime = 30
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object PlainInfantry
  KindOf = INFANTRY CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 4
End
Object Slaver
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    // Past the idle state's frame-0/1 cell-centre placement, so the
    // objects keep the positions the tests put them at.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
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

/// The first `SlavedUpdateInterface` module's slaver, as the original's
/// behavior-module walk takes it.
fn set_slaver(list: &mut ObjectList, object: usize, slaver: ObjectId) {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                m.state,
                ModuleState::Slaved { .. } | ModuleState::MobMemberSlaved { .. }
            )
        })
        .expect("a slaved update");
    match &mut list.objects[object].modules[module].state {
        ModuleState::Slaved { slaver: field, .. }
        | ModuleState::MobMemberSlaved { slaver: field, .. } => *field = slaver,
        _ => unreachable!("a slaved update"),
    }
}

fn subdued_slaver_disables(template: &[u8]) {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let slaver = spawn(list, ctx, b"Slaver", team, [100.0, 100.0, 0.0]);
        let soldier = spawn(list, ctx, template, team, [120.0, 100.0, 0.0]);
        let slaver_id = list.objects[slaver].id;
        set_slaver(list, soldier, slaver_id);

        assert_eq!(list.objects[soldier].disabled_mask, 0);
        assert!(
            mood::is_able_to_attack(list, ctx, soldier).unwrap(),
            "the stinger soldier can attack before its slaver is subdued"
        );

        list.objects[slaver].disabled_mask = DISABLED_SUBDUED;
        assert!(
            !mood::is_able_to_attack(list, ctx, soldier).unwrap(),
            "the stinger soldier is disabled with its subdued slaver"
        );

        list.objects[slaver].disabled_mask = 0;
        assert!(
            mood::is_able_to_attack(list, ctx, soldier).unwrap(),
            "clearing the slaver's subdual lets the stinger soldier attack again"
        );
    });
}

fn missing_slaver_still_attacks(template: &[u8]) {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let slaver = spawn(list, ctx, b"Slaver", team, [100.0, 100.0, 0.0]);
        let gone_id = list.objects[slaver].id;
        let soldier = spawn(list, ctx, template, team, [120.0, 100.0, 0.0]);
        set_slaver(list, soldier, gone_id);

        destroy_object(list, ctx, slaver).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(gone_id).is_none(), "the slaver is gone");

        assert!(
            mood::is_able_to_attack(list, ctx, soldier).unwrap(),
            "a null slaver falls through and leaves the soldier able to attack"
        );
    });
}

#[test]
fn a_subdued_slaver_disables_a_slaved_stinger_soldier() {
    subdued_slaver_disables(b"SlavedStingerSoldier");
}

#[test]
fn a_subdued_slaver_disables_a_mob_member_stinger_soldier() {
    subdued_slaver_disables(b"MobStingerSoldier");
}

#[test]
fn a_stinger_soldier_whose_slaver_is_gone_still_attacks() {
    missing_slaver_still_attacks(b"SlavedStingerSoldier");
    missing_slaver_still_attacks(b"MobStingerSoldier");
}

#[test]
fn ordinary_infantry_is_not_disabled_by_its_slaver() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let slaver = spawn(list, ctx, b"Slaver", team, [100.0, 100.0, 0.0]);
        let soldier = spawn(list, ctx, b"PlainInfantry", team, [120.0, 100.0, 0.0]);
        set_slaver(list, soldier, list.objects[slaver].id);

        list.objects[slaver].disabled_mask = DISABLED_SUBDUED;
        assert!(
            mood::is_able_to_attack(list, ctx, soldier).unwrap(),
            "only portable-structure or spawner infantry follow their slaver"
        );
    });
}
