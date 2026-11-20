// `MaxHealthUpgrade`'s three stock change types, through a player upgrade
// completed by `GrantUpgradeCreate` on a built object.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Armor
End
Object ArmoredTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 100
  End
  Behavior = MaxHealthUpgrade ModuleTag_Preserve
    TriggeredBy = Upgrade_Armor
    AddMaxHealth = 50
    ChangeType = PRESERVE_RATIO
  End
  Behavior = MaxHealthUpgrade ModuleTag_Add
    TriggeredBy = Upgrade_Armor
    AddMaxHealth = 50
    ChangeType = ADD_CURRENT_HEALTH_TOO
  End
  Behavior = MaxHealthUpgrade ModuleTag_Same
    TriggeredBy = Upgrade_Armor
    AddMaxHealth = 50
    ChangeType = SAME_CURRENTHEALTH
  End
End
Object ArmorLab
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Armor
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

#[test]
fn a_completed_player_upgrade_applies_each_max_health_change_type() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let tank_template = data.things.find_index(b"ArmoredTank").unwrap();
    let lab_template = data.things.find_index(b"ArmorLab").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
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
        body: body::BodyGlobals::new(&data.global_data),
        minefield: oxide_hour_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let tank = new_object(&mut list, &mut ctx, tank_template, Some(player), 0).unwrap();
    let lab = new_object(&mut list, &mut ctx, lab_template, Some(player), 0).unwrap();
    assert_eq!(
        (
            body::health(&list.objects[tank]),
            body::max_health(&list.objects[tank])
        ),
        (100.0, 200.0)
    );
    assert!(list.objects[tank]
        .modules
        .iter()
        .all(|m| m.upgrade.as_ref().is_none_or(|u| !u.executed)));

    // Building the lab completes Upgrade_Armor for its player, whose sweep
    // reaches the already-made tank and runs its modules in order:
    // preserve 50%, then add the new maximum's difference, then keep the
    // current health while the maximum rises again.
    on_build_complete(&mut list, lab, &mut ctx).unwrap();
    let tank = &list.objects[tank];
    assert_eq!((body::health(tank), body::max_health(tank)), (175.0, 350.0));
    let active = tank
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ActiveBody(body) => Some(body),
            _ => None,
        })
        .unwrap();
    assert_eq!(active.initial_health, 350.0);
    let executed: Vec<_> = tank
        .modules
        .iter()
        .filter_map(|m| m.upgrade.as_ref().map(|u| u.executed))
        .collect();
    assert_eq!(executed, [true, true, true]);
    let armor = ctx.upgrades.find(b"Upgrade_Armor", ctx.name_keys).unwrap();
    assert_ne!(
        ctx.players.players[1].upgrades_completed & (1 << armor.mask_bit),
        0
    );
}
