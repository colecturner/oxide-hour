// `ArmorUpgrade::upgradeImplementation` sets `ARMORSET_PLAYER_UPGRADE` on
// the body (`ArmorUpgrade.cpp:87-105`), so later damage takes the
// `PLAYER_UPGRADE` armor set's coefficient. A player upgrade that
// `GrantUpgradeCreate` completes reaches the already-made object, as the
// Countermeasures upgrade reaches a Raptor in 18-13-02. Parsing and the
// object lifecycle are the real ones.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Countermeasures
End
Armor PlainArmor
  Armor = INFANTRY_MISSILE 120%
End
Armor UpgradedArmor
  Armor = INFANTRY_MISSILE 100%
End
Object ArmoredJet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 160
    InitialHealth = 160
  End
  ArmorSet
    Conditions = None
    Armor = PlainArmor
  End
  ArmorSet
    Conditions = PLAYER_UPGRADE
    Armor = UpgradedArmor
  End
  Behavior = ArmorUpgrade ModuleTag_Armor
    TriggeredBy = Upgrade_Countermeasures
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object CountermeasuresLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Countermeasures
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
    for name in ["", "Player_1", "Player_2"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        if name == "Player_1" {
            set(b"playerEnemies", DictValue::AsciiString("Player_2".into()));
        }
        if name == "Player_2" {
            set(b"playerEnemies", DictValue::AsciiString("Player_1".into()));
        }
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
    // Everyone is an enemy, even of itself, so the shot's radius damage
    // mask reaches the target.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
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

fn missile(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "INFANTRY_MISSILE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&n| n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn armor_upgrade_switches_the_body_to_its_player_upgrade_armor_set() {
    with_ini(OBJECTS.as_bytes(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let jet = spawn(list, ctx, b"ArmoredJet", team);
        let lab = spawn(list, ctx, b"CountermeasuresLab", team);

        // Before the upgrade the plain set's 120% applies.
        attempt_damage(list, ctx, jet, &missile(50.0)).unwrap();
        assert_eq!(health(&list.objects[jet]), 100.0);

        // The lab completes the player's upgrade; the jet's ArmorUpgrade
        // flags its body, and the same hit now takes 100%.
        on_build_complete(list, lab, ctx).unwrap();
        attempt_damage(list, ctx, jet, &missile(50.0)).unwrap();
        assert_eq!(health(&list.objects[jet]), 50.0);
    });
}
