// `TechBuildingBehavior::onDie`: the captured condition goes and the dead
// building joins the neutral player's default team, without a die mux check.
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
use oxide_hour_data::module::MODEL_CONDITION_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io::ErrorKind;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object TechBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TechBuildingBehavior ModuleTag_Tech
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object PlainBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = oxide_hour_core::dict::Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(
            b"playerName",
            oxide_hour_core::dict::DictValue::AsciiString(name.into()),
        );
        set(
            b"playerIsHuman",
            oxide_hour_core::dict::DictValue::Bool(human),
        );
        set(
            b"playerFaction",
            oxide_hour_core::dict::DictValue::AsciiString("FactionAmerica".into()),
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
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

/// A model condition as a bit, from the same name table the engine uses.
fn condition_bit(name: &str) -> u128 {
    let index = MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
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

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn a_dead_tech_building_goes_to_the_neutral_team_and_loses_captured() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let neutral = ctx.players.players[0]
            .default_team
            .expect("the neutral player's default team");
        let tech = spawn(list, ctx, b"TechBuilding", team, [100.0, 100.0, 0.0]);
        let plain = spawn(list, ctx, b"PlainBuilding", team, [150.0, 100.0, 0.0]);
        list.objects[tech].module_conditions |= condition_bit("CAPTURED");
        assert_eq!(list.objects[tech].team, team);

        let result = attempt_damage(list, ctx, tech, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "TechBuildingBehavior::onDie must be ported, got {result:?}"
        );
        result.unwrap();

        // `clearModelConditionState( MODELCONDITION_CAPTURED )` and
        // `setTeam( ThePlayerList->getNeutralPlayer()->getDefaultTeam() )`.
        assert_eq!(
            list.objects[tech].module_conditions & condition_bit("CAPTURED"),
            0
        );
        assert_eq!(list.objects[tech].team, neutral);
        assert!(!ctx.teams.teams[team].members.contains(&tech));
        assert!(ctx.teams.teams[neutral].members.contains(&tech));
        // An object without the module keeps its team.
        assert_eq!(list.objects[plain].team, team);
    });
}

#[test]
fn the_tech_building_callback_does_not_consult_a_die_mux() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let neutral = ctx.players.players[0].default_team.unwrap();
        let tech = spawn(list, ctx, b"TechBuilding", team, [100.0, 100.0, 0.0]);
        list.objects[tech].module_conditions |= condition_bit("CAPTURED");
        // EA's TechBuildingBehavior::onDie has no isDieApplicable call, so a
        // death type or veterancy that a die mux could exclude changes
        // nothing.
        list.objects[tech].veterancy_level = 3;
        let result = attempt_damage(list, ctx, tech, &lethal("BURNED"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "TechBuildingBehavior::onDie must be ported, got {result:?}"
        );
        result.unwrap();
        assert_eq!(list.objects[tech].team, neutral);
        assert_eq!(
            list.objects[tech].module_conditions & condition_bit("CAPTURED"),
            0
        );
    });
}
