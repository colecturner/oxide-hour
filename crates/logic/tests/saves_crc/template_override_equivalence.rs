// A map.ini override of a template is equivalent to it
// (`ThingTemplate::isEquivalentTo`'s `getFinalOverride` comparison,
// `reference/ea-ThingTemplate.cpp:1488-1489`): a dozer's button, which names
// the template as it was before the map's overrides, still builds the
// overridden one (MD_GLA05's America base rebuilds its Patriots).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::client::is_possible_to_make_unit;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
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
Object Battery
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 1000
End
Object Dozer
  KindOf = DOZER VEHICLE
  CommandSet = DozerSet
End
CommandButton Command_Battery
  Command = DOZER_CONSTRUCT
  Object = Battery
End
CommandSet DozerSet
  1 = Command_Battery
End
";

const MAP_INI: &str = "\
Object Battery
  BuildCost = 1200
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
    // The map's map.ini, loaded after the command buttons resolved their
    // templates.
    data.load_ini(MAP_INI.as_bytes(), LoadType::CreateOverrides, None)
        .unwrap();
    let mut keys: NameKeyGenerator = std::mem::take(&mut data.name_keys);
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
    sides.validate_sides(&mut keys).unwrap();

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        waypoints: &[],
        ranks: &data.ranks,
        network: false,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);

    let mut random = Random::new(1);
    let mut list = ObjectList::default();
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
    list.partition.init(&data.global_data, Some(&terrain));
    f(&mut list, &mut ctx);
}

#[test]
fn a_dozer_button_builds_the_map_override_of_its_template() {
    with_game(|list, ctx| {
        let battery = ctx.things.find_index(b"Battery").unwrap();
        assert!(ctx.things.templates[battery].is_override);
        let dozer_template = ctx.things.find_index(b"Dozer").unwrap();
        let team = ctx.players.players[ctx.players.local].default_team.unwrap();
        let dozer = new_object(list, ctx, dozer_template, Some(team), 0).unwrap();
        assert!(is_possible_to_make_unit(list, ctx, dozer, battery));
    });
}
