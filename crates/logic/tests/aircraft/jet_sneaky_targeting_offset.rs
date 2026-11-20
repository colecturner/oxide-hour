//! `JetAIUpdate::getSneakyTargetingOffset`: while a jet's
//! `m_attackersMissExpireFrame` runs (set to `AttackersMissPersistTime`
//! past every frame it is attacking), its attackers aim
//! `SneakyOffsetWhenAttacking` along its facing
//! (`reference/ea-JetAIUpdate.cpp:1974-1988, 2081-2100`).
//! `WeaponTemplate::fireWeaponTemplate` then shoots that position with no
//! victim (`reference/ea-Weapon.cpp:826-840`), so the jet is not hit and a
//! missile fired at it is never reported to its countermeasures
//! (`reference/ea-Weapon.cpp:1168-1179`). In 15-07-24 a Patriot's EMP
//! missile fired at an attacking Aurora drew the Aurora's countermeasure
//! evasion roll in the port, one draw retail never made.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::fire_weapon_at_object;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon PlainGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 0
End
Object PlainShooter
  KindOf = VEHICLE
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY PlainGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
End
Object SneakyJet
  KindOf = VEHICLE AIRCRAFT
  VisionRange = 200
  Behavior = JetAIUpdate ModuleTag_AI
    SneakyOffsetWhenAttacking = -20.0
    AttackersMissPersistTime = 1000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 1.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 1.0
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    f(&mut list, &mut ctx, own);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn set_attackers_miss(list: &mut ObjectList, jet: usize, frame: u32) {
    let module = ai_module(list, jet);
    match &mut list.objects[jet].modules[module].state {
        ModuleState::Ai(ai) => {
            ai.jet.as_mut().expect("a jet").attackers_miss_expire_frame = frame;
        }
        _ => unreachable!("an AI module"),
    }
}

#[test]
fn a_jet_whose_attackers_miss_is_shot_at_its_sneaky_offset() {
    with_game(|list, ctx, own| {
        let enemy = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"PlainShooter", own, [100.0, 100.0, 0.0]);
        // Facing +x, so the offset of -20 aims 20 short of it.
        let jet = spawn(list, ctx, b"SneakyJet", enemy, [150.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        set_attackers_miss(list, jet, ctx.frame + 30);

        fire_weapon_at_object(list, ctx, shooter, 0, jet).unwrap();

        // The shot lands at (130, 100), well outside the jet.
        assert_eq!(body::health(&list.objects[jet]), 100.0);
    });
}

#[test]
fn a_jet_whose_miss_time_has_run_out_is_hit() {
    with_game(|list, ctx, own| {
        let enemy = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"PlainShooter", own, [100.0, 100.0, 0.0]);
        let jet = spawn(list, ctx, b"SneakyJet", enemy, [150.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        // `getSneakyTargetingOffset` needs the frame still ahead.
        set_attackers_miss(list, jet, ctx.frame);

        fire_weapon_at_object(list, ctx, shooter, 0, jet).unwrap();

        assert_eq!(body::health(&list.objects[jet]), 90.0);
    });
}
