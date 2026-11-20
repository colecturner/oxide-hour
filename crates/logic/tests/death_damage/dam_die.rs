// `DamDie::onDie`: every `KINDOF_WAVEGUIDE` object loses `DISABLED_DEFAULT`,
// leaving its other disabled types; `clearDisabled`'s edge runs only when
// that was the last disabled type.
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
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

/// `DISABLED_DEFAULT` and `DISABLED_HELD` from `DisabledTypes.h`.
const DISABLED_DEFAULT: usize = 0;
const DISABLED_HELD: usize = 3;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Radar
  Type = OBJECT
End
Object WaveGuideBoth
  KindOf = WAVEGUIDE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Radar
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = RadarUpgrade ModuleTag_Radar
    TriggeredBy = Upgrade_Radar
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object WaveGuideOnly
  KindOf = WAVEGUIDE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Radar
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = RadarUpgrade ModuleTag_Radar
    TriggeredBy = Upgrade_Radar
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object NotWaveGuide
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object SimpleWaveGuide
  KindOf = WAVEGUIDE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object MuxDam
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = DamDie ModuleTag_DamDie
    DeathTypes = NONE +BURNED
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 40
End
Object Dam
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = DamDie ModuleTag_DamDie
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 40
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
        amount: 2000.0,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn a_dead_dam_enables_every_waveguide_but_leaves_other_disable_types() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let both = spawn(list, ctx, b"WaveGuideBoth", team, [100.0, 100.0, 0.0]);
        let only = spawn(list, ctx, b"WaveGuideOnly", team, [110.0, 100.0, 0.0]);
        let rock = spawn(list, ctx, b"NotWaveGuide", team, [120.0, 100.0, 0.0]);
        let dam = spawn(list, ctx, b"Dam", team, [300.0, 300.0, 0.0]);
        // Each waveguide's `RadarUpgrade` ran as it was made.
        assert_eq!(ctx.players.players[1].radar_count, 2);
        list.objects[both].disabled_mask = (1 << DISABLED_DEFAULT) | (1 << DISABLED_HELD);
        list.objects[only].disabled_mask = 1 << DISABLED_DEFAULT;
        list.objects[rock].disabled_mask = 1 << DISABLED_DEFAULT;

        let result = attempt_damage(list, ctx, dam, &lethal("NORMAL"));
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "DamDie::onDie must be ported, got {result:?}"
        );
        result.unwrap();

        // `clearDisabled( DISABLED_DEFAULT )`, not every disabled type.
        assert_eq!(list.objects[both].disabled_mask, 1 << DISABLED_HELD);
        assert_eq!(list.objects[both].disabled_till_frame[DISABLED_DEFAULT], 0);
        assert_eq!(list.objects[only].disabled_mask, 0);
        assert_eq!(list.objects[only].disabled_till_frame[DISABLED_DEFAULT], 0);
        // An object that is not a `KINDOF_WAVEGUIDE` keeps its disabledness.
        assert_eq!(list.objects[rock].disabled_mask, 1 << DISABLED_DEFAULT);
        // The object with only the default bit cleared its last bit, so
        // `clearDisabled` ran the disabled edge and gave its radar back; the
        // object with `DISABLED_HELD` left does not.
        assert_eq!(ctx.players.players[1].radar_count, 3);
    });
}

#[test]
fn dam_die_honors_its_death_types() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let first = spawn(list, ctx, b"SimpleWaveGuide", team, [100.0, 100.0, 0.0]);
        let dam = spawn(list, ctx, b"MuxDam", team, [300.0, 300.0, 0.0]);
        list.objects[first].disabled_mask = 1 << DISABLED_DEFAULT;
        // `DeathTypes = NONE +BURNED` rejects a NORMAL death.
        attempt_damage(list, ctx, dam, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[first].disabled_mask, 1 << DISABLED_DEFAULT);

        let second = spawn(list, ctx, b"SimpleWaveGuide", team, [110.0, 100.0, 0.0]);
        let dam = spawn(list, ctx, b"MuxDam", team, [300.0, 300.0, 0.0]);
        list.objects[second].disabled_mask = 1 << DISABLED_DEFAULT;
        attempt_damage(list, ctx, dam, &lethal("BURNED")).unwrap();
        assert_eq!(list.objects[second].disabled_mask, 0);
    });
}
