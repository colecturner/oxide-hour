// `WeaponSetUpgrade::upgradeImplementation` calls
// `Object::setWeaponSetFlag` (`reference/ea-WeaponSetUpgrade.cpp:56`), which
// sets the player-upgrade flag and rebuilds the weapon set at once
// (`reference/ea-Object.cpp:3054-3063`). The retrofit pass of
// `Player::onUpgradeCompleted` must therefore give an existing unit the
// upgraded set in the same frame the player upgrade completes
// (`reference/ea-Player.cpp:3086-3113`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::upgrade;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_TestPlayer
  Type = PLAYER
  BuildTime = 0
  BuildCost = 0
End
Weapon TestRifle
  AttackRange = 100.0
  PrimaryDamage = 5.0
End
Weapon TestGrenade
  AttackRange = 60.0
  PrimaryDamage = 15.0
End
Object TestRanger
  KindOf = INFANTRY SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WeaponSetUpgrade ModuleTag_WeaponUpgrade
    TriggeredBy = Upgrade_TestPlayer
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TestRifle
  End
  WeaponSet
    Conditions = PLAYER_UPGRADE
    Weapon = PRIMARY TestRifle
    Weapon = SECONDARY TestGrenade
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TestGranter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_TestPlayer
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    // The human's default team, so the retrofit pass walks a prototype in
    // the player's team-prototype list.
    let mut team = Dict::default();
    let mut set = |key: &[u8], value| team.set(keys.name_to_key(key), value);
    set(b"teamName", DictValue::AsciiString("teamHuman".into()));
    set(b"teamOwner", DictValue::AsciiString("Human".into()));
    set(b"teamIsSingleton", DictValue::Bool(false));
    sides.teams.push(team);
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
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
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

#[test]
fn a_completed_player_weapon_set_upgrade_rebuilds_an_existing_units_set() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the human's team");
        let ranger = spawn(list, ctx, b"TestRanger", team, [100.0, 100.0, 0.0]);
        assert_eq!(
            list.objects[ranger]
                .weapon_set
                .weapons
                .iter()
                .flatten()
                .count(),
            1
        );
        let granter = spawn(list, ctx, b"TestGranter", team, [200.0, 200.0, 0.0]);

        upgrade::on_build_complete(list, granter, ctx).unwrap();

        let player_upgrade = ctx
            .upgrades
            .find(b"Upgrade_TestPlayer", ctx.name_keys)
            .expect("the test upgrade");
        let mask = oxide_hour_logic::upgrade::template_mask(player_upgrade);
        assert_ne!(ctx.players.players[human].upgrades_completed & mask, 0);
        assert_ne!(list.objects[ranger].weapon_set_flags & (1 << 3), 0);
        assert_eq!(list.objects[ranger].weapon_set.set, Some(1));
        assert_eq!(
            list.objects[ranger]
                .weapon_set
                .weapons
                .iter()
                .flatten()
                .count(),
            2
        );
    });
}
