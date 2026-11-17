// `CreateObjectDie::onDie` with `TransferPreviousHealth`: before the lost
// health, the dead object's subdual damage passes to the made object as
// `SUBDUAL_UNRESISTABLE` damage from no source
// (`reference/ea-CreateObjectDie.cpp:107-124`). A GLA sneak attack start
// that dies subdued makes a tunnel that is subdued as it appears, so its AI and turret sit out until the damage heals away.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

// The stock start and tunnel bodies (`SubdualDamageCap = 1200` over 1000
// health), with the start's subdual healing slowed so the cap is still
// there when it dies.
const OBJECTS: &str = "\
PlayerTemplate FactionGLA
  Side = GLA
  PlayableSide = Yes
End
ObjectCreationList OCL_CreateSneakAttackTunnel
  CreateObject
    ObjectNames = GLASneakAttackTunnelNetwork
    Disposition = LIKE_EXISTING
  End
End
Object GLASneakAttackTunnelNetworkStart
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
    SubdualDamageCap = 1200
    SubdualDamageHealRate = 100000
    SubdualDamageHealAmount = 100
  End
  Behavior = CreateObjectDie ModuleTag_Die
    CreationList = OCL_CreateSneakAttackTunnel
    TransferPreviousHealth = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 25.0
  GeometryHeight = 20.0
End
Object GLASneakAttackTunnelNetwork
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
    SubdualDamageCap = 1200
    SubdualDamageHealRate = 500
    SubdualDamageHealAmount = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 25.0
  GeometryHeight = 20.0
End
";

/// `DISABLED_SUBDUED`'s bit in the disabled mask.
const SUBDUED: u32 = 1 << 10;

fn subdual_damage(list: &ObjectList, object: usize) -> f32 {
    let o = &list.objects[object];
    match &o.modules[o.body.expect("a body")].state {
        ModuleState::ActiveBody(body) => body.current_subdual_damage,
        _ => unreachable!(),
    }
}

#[test]
fn a_subdued_start_makes_a_subdued_tunnel() {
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
            DictValue::AsciiString("FactionGLA".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    let own = players.players[1].default_team;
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
    let thing = data
        .things
        .find_index(b"GLASneakAttackTunnelNetworkStart")
        .unwrap();
    let start = new_object(&mut list, &mut ctx, thing, own, 0).unwrap();
    let start_id = list.objects[start].id;
    let subdual = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "SUBDUAL_MISSILE")
        .unwrap();
    let info = DamageInfo {
        damage_type: subdual,
        death_type: 0,
        source: None,
        amount: 1500.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(&mut list, &mut ctx, start, &info).unwrap();
    // Capped, and past its greatest health: subdued, its health untouched.
    assert_eq!(subdual_damage(&list, start), 1200.0);
    assert!(list.objects[start].disabled_mask & SUBDUED != 0);

    // Then it is shot down from 1000 health, as crafted batch 8's m7
    // start was (its last hit took it from 52.5).
    let explosion = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "EXPLOSION")
        .unwrap();
    let lethal = DamageInfo {
        damage_type: explosion,
        amount: 2000.0,
        ..info
    };
    attempt_damage(&mut list, &mut ctx, start, &lethal).unwrap();

    let mut tunnel = None;
    for _ in 0..10 {
        update_objects(&mut list, &mut ctx).unwrap();
        tunnel = list
            .objects
            .iter()
            .position(|o| o.producer == start_id && o.id != start_id);
        if tunnel.is_some() {
            break;
        }
    }
    let tunnel = tunnel.expect("the start's death makes the tunnel");
    // The whole 1200 passes as unresistable subdual damage, so the tunnel
    // is subdued as it appears; its health was full before the lethal hit,
    // so none is taken from the tunnel.
    assert_eq!(subdual_damage(&list, tunnel), 1200.0);
    assert!(list.objects[tunnel].disabled_mask & SUBDUED != 0);
    assert_eq!(health(&list.objects[tunnel]), 1000.0);
}
