//! The damage modules' `onBodyDamageStateChange` through real objects:
//! `ActiveBody::attemptDamage`/`attemptHealing` walk every module with
//! `DamageModuleInterface` in order (reference/ea-ActiveBody.cpp:622-631 and
//! :859-868). `HelixContain` passes a non-rubble state to the portable
//! structure it carries (reference/ea-HelixContain.cpp:198-209), on both the
//! damage and healing state-change paths.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{
    attempt_damage, attempt_healing, health, DamageInfo, BODY_DAMAGED, BODY_REALLYDAMAGED,
};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
GameData
  UnitDamagedThreshold = 0.5
  UnitReallyDamagedThreshold = 0.2
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object ChinaHelix
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY VEHICLE PORTABLE_STRUCTURE
    PassengersAllowedToFire = No
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
  GeometryHeight = 6
End
Object HelixGattlingCannon
  KindOf = STRUCTURE IMMOBILE PORTABLE_STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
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
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = iron_dunes_logic::terrain::Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
        body: iron_dunes_logic::body::BodyGlobals::new(&data.global_data),
        minefield: iron_dunes_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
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

/// The state `HelixContain::addToContain` leaves for the portable structure
/// it carries: `friend_setContainedBy` and `m_portableStructureID`, but not
/// a slot in the ordinary contain list (reference/ea-HelixContain.cpp:250-265).
fn carry_portable_structure(list: &mut ObjectList, helix: usize, rider: usize) {
    list.objects[rider].contained_by = Some(helix);
    let id = list.objects[rider].id;
    let contain = list.objects[helix]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Transport(contain) => Some(contain),
            _ => None,
        })
        .expect("the Helix's contain");
    contain.portable_structure_id = Some(id);
}

fn body_state(list: &ObjectList, object: usize) -> u8 {
    let module = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body.damage_state,
        _ => panic!("an active body"),
    }
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn death_type(name: &str) -> usize {
    DEATH_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a death type")
}

fn normal_info(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: damage_type("SMALL_ARMS"),
        death_type: death_type("NORMAL"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn a_helix_portable_structure_follows_a_non_rubble_damage_state_change() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let helix = spawn(list, ctx, b"ChinaHelix", team, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", team, [100.0, 100.0, 0.0]);
        carry_portable_structure(list, helix, portable);

        attempt_damage(list, ctx, helix, &normal_info(60.0)).unwrap();

        // `HelixContain::onBodyDamageStateChange` calls the portable's
        // `ActiveBody::setDamageState`, which sets its health just under the
        // state's threshold (reference/ea-HelixContain.cpp,
        // reference/ea-ActiveBody.cpp setDamageState).
        assert_eq!(health(&list.objects[helix]), 40.0);
        assert_eq!(body_state(list, helix), BODY_DAMAGED);
        let expected = (100.0 * ctx.body.unit_damaged_thresh - 1.0).max(0.0);
        assert_eq!(health(&list.objects[portable]), expected);
        assert_eq!(body_state(list, portable), BODY_DAMAGED);
    });
}

#[test]
fn the_healing_state_change_path_passes_the_state_to_a_helix_portable_structure() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let helix = spawn(list, ctx, b"ChinaHelix", team, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", team, [100.0, 100.0, 0.0]);

        // Damage first, before the portable structure is attached, so only
        // the healing's state change reaches it.
        attempt_damage(list, ctx, helix, &normal_info(90.0)).unwrap();
        assert_eq!(health(&list.objects[helix]), 10.0);
        assert_eq!(body_state(list, helix), BODY_REALLYDAMAGED);
        assert_eq!(health(&list.objects[portable]), 100.0);
        carry_portable_structure(list, helix, portable);

        attempt_healing(list, ctx, helix, 30.0, None).unwrap();

        // `attemptHealing` raises the health and runs the same state-change
        // callback as damage (reference/ea-ActiveBody.cpp:859-868), which
        // lowers the pristine portable structure to the Helix's state.
        assert_eq!(health(&list.objects[helix]), 40.0);
        assert_eq!(body_state(list, helix), BODY_DAMAGED);
        let expected = (100.0 * ctx.body.unit_damaged_thresh - 1.0).max(0.0);
        assert_eq!(health(&list.objects[portable]), expected);
        assert_eq!(body_state(list, portable), BODY_DAMAGED);
    });
}
