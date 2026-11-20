// `ModelConditionUpgrade::upgradeImplementation` sets its `ConditionFlag`
// on the object (`ModelConditionUpgrade.cpp:71-79`). The condition is
// logic-visible: it picks the model whose bones the logic reads. A
// fortified GLA Palace's `USER_1 GARRISONED` art (`UBPalaceEGX`) has only
// `FIREPOINT01` and `FIREPOINT02` in sequence, so
// `GarrisonContain::loadGarrisonPoints` leaves its other points at the
// building's center. In 00-41-30, Tunnel Defender 534 in fortified Palace
// 2196 stayed at the center while it aimed at a Spectre gunship at 36347;
// the port, never setting `USER_1`, read `UBPalace_G`'s twenty fire points
// and moved it to the closest. Parsing and the object lifecycle are the
// real ones.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::art::condition_bit;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Fortified
End
Object FortifiedHut
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ModelConditionUpgrade ModuleTag_Visual
    ConditionFlag = USER_1
    TriggeredBy = Upgrade_Fortified
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object FortifyLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Fortified
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
";

fn with_ini<F>(ini: &[u8], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(ini, LoadType::Overwrite, None).unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    data.global_data.partition_cell_size = 40.0;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

#[test]
fn a_model_condition_upgrade_sets_its_condition_on_the_object() {
    with_ini(OBJECTS.as_bytes(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let hut = spawn(list, ctx, b"FortifiedHut", team);
        let lab = spawn(list, ctx, b"FortifyLab", team);
        let user_1 = condition_bit("USER_1");
        assert_eq!(list.objects[hut].module_conditions & user_1, 0);

        // The lab completes the player's upgrade; the hut's
        // ModelConditionUpgrade sets USER_1.
        on_build_complete(list, lab, ctx).unwrap();
        assert_eq!(list.objects[hut].module_conditions & user_1, user_1);
    });
}
