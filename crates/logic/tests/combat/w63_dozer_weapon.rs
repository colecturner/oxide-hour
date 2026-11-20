//! A dozer's `WEAPONSET_MINE_CLEARING_DETAIL` flag and the weapon set it
//! selects: `Object::setWeaponSetFlag`/`clearWeaponSetFlag` reload the set
//! at once (`reference/ea-Object.cpp:3054-3073`), and
//! `WeaponSet::updateWeaponSet` frees the old weapons before loading the new
//! set's (`reference/ea-WeaponSet.cpp:299-346`). `DozerAIUpdate` sets the
//! flag while idle (`reference/ea-DozerAIUpdate.cpp:1044,1090,1620`) but a
//! dozer on a build or repair job clears it every frame
//! (`reference/ea-DozerAIUpdate.cpp:779,786`), so `Object::crc` must see no
//! weapon while it works and the mine-disarming weapon again afterwards.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{LoadType, XferCrc};
use oxide_hour_logic::art::object_crc::crc_object_with_debug;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button_at_position;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::logic_crc::CrcDebug;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, DozerIdle, ModuleState};
use oxide_hour_logic::object::{
    clear_weapon_set_flag, new_object, set_position, NewObjectContext, ObjectList,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `WEAPONSET_MINE_CLEARING_DETAIL`, the ninth `WeaponSetType`
/// (`reference/ea-WeaponSet.h`, `reference/ea-Object.h`).
const WEAPONSET_MINE_CLEARING_DETAIL: u32 = 1 << 8;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Weapon DozerMineDisarmingWeapon
  AttackRange = 20.0
  PrimaryDamage = 1.0
  ClipSize = 1
  ClipReloadTime = 0
End
Object SmallStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 10
  BuildTime = 2.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Damaged
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER VEHICLE
  CommandSet = DozerSet
  WeaponSet
    Conditions = None
    Weapon = PRIMARY None
  End
  WeaponSet
    Conditions = MINE_CLEARING_DETAIL
    Weapon = PRIMARY DozerMineDisarmingWeapon
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 0
    BoredRange = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
CommandButton Command_ConstructSmall
  Command = DOZER_CONSTRUCT
  Object = SmallStructure
End
CommandSet DozerSet
  1 = Command_ConstructSmall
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
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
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
    f(&mut list, &mut ctx, computer_team);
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

fn controlling_player(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn dozer_state(list: &ObjectList, object: usize) -> &DozerIdle {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
}

fn weapon_name(
    ctx: &NewObjectContext<'_>,
    object: &oxide_hour_logic::object::Object,
) -> Option<Vec<u8>> {
    let weapon = object.weapon_set.weapons[0].as_ref()?;
    Some(ctx.weapons.get(weapon.template)?.name.clone())
}

fn weapon_crc_lines(
    ctx: &NewObjectContext<'_>,
    object: &oxide_hour_logic::object::Object,
) -> Vec<String> {
    let mut crc = XferCrc::new();
    let mut debug = CrcDebug::new(0);
    crc_object_with_debug(object, ctx.weapons, &mut crc, None, Some(&mut debug));
    debug
        .lines
        .iter()
        .filter(|line| line.starts_with("CRC of weapon "))
        .cloned()
        .collect()
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

#[test]
fn a_working_dozer_has_no_mine_clearing_weapon_and_gets_it_back() {
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        // The constructor's idle machine sets the flag, and `initObject`
        // loads the mine-disarming set (`reference/ea-DozerAIUpdate.cpp:1508`,
        // `reference/ea-Object.cpp:589-593`).
        assert_ne!(
            list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL,
            0
        );
        assert_eq!(
            weapon_name(ctx, &list.objects[dozer]),
            Some(b"DozerMineDisarmingWeapon".to_vec())
        );
        assert_eq!(
            weapon_crc_lines(ctx, &list.objects[dozer]).len(),
            1,
            "Object::crc hashes the loaded mine-disarming weapon"
        );

        partition::update(list, ctx).unwrap();
        oxide_hour_logic::ai_player::new_map(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.frame = 1;

        do_command_button_at_position(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructSmall"),
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();

        let structure = (0..list.objects.len())
            .find(|&i| i != dozer && list.objects[i].producer == list.objects[dozer].id)
            .expect("the dozer's structure");
        let mut worked_without_weapon = false;
        for _ in 0..5000 {
            update_objects(list, ctx).unwrap();
            let percent = list.objects[structure].construction_percent;
            if percent > 0.0 && percent < 100.0 {
                // `DozerActionDoActionState::update` clears the flag while
                // the dozer is on the job, and the clear reloads the default
                // set, which has no weapon.
                assert_eq!(
                    list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL,
                    0
                );
                assert_eq!(
                    weapon_name(ctx, &list.objects[dozer]),
                    None,
                    "the working dozer's default set has no weapon"
                );
                assert!(
                    weapon_crc_lines(ctx, &list.objects[dozer]).is_empty(),
                    "Object::crc must not hash a weapon while the dozer works"
                );
                worked_without_weapon = true;
            }
            if list.objects[structure].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                break;
            }
        }
        assert!(
            worked_without_weapon,
            "the dozer reached the dock and worked on the structure"
        );

        // Completion sets the flag again (`reference/ea-DozerAIUpdate.cpp:779`),
        // reloading the mine-disarming set.
        assert_ne!(
            list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL,
            0
        );
        assert_eq!(
            weapon_name(ctx, &list.objects[dozer]),
            Some(b"DozerMineDisarmingWeapon".to_vec())
        );
        assert_eq!(
            weapon_crc_lines(ctx, &list.objects[dozer]).len(),
            1,
            "the idle dozer's weapon hashes again"
        );
        assert!(dozer_state(list, dozer).build_task.is_none());
    });
}

#[test]
fn an_idle_dozer_updates_its_weapon_set_every_frame_with_no_task() {
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 100.0, 0.0]);
        // Start from the default set: `clearWeaponSetFlag` frees the mine
        // weapon at once.
        clear_weapon_set_flag(list, ctx, dozer, WEAPONSET_MINE_CLEARING_DETAIL);
        assert_eq!(weapon_name(ctx, &list.objects[dozer]), None);
        assert!(weapon_crc_lines(ctx, &list.objects[dozer]).is_empty());

        // `DozerAIUpdate::update` sets the flag with no current task
        // (`reference/ea-DozerAIUpdate.cpp:1620`), which must reload the set
        // now, not merely set the bit. A module made at frame 0 first wakes
        // on frame 1.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_ne!(
            list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL,
            0
        );
        assert_eq!(
            weapon_name(ctx, &list.objects[dozer]),
            Some(b"DozerMineDisarmingWeapon".to_vec())
        );
        assert_eq!(weapon_crc_lines(ctx, &list.objects[dozer]).len(), 1);
    });
}

#[test]
fn a_repairing_dozer_has_no_mine_clearing_weapon_and_gets_it_back() {
    with_game(|list, ctx, team| {
        let damaged = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        oxide_hour_logic::ai_player::new_map(list, ctx).unwrap();

        // The bored idle dozer repairs the damaged structure
        // (`reference/ea-DozerAIUpdate.cpp:1122-1141`).
        let mut started = false;
        for _ in 0..20 {
            update_objects(list, ctx).unwrap();
            if dozer_state(list, dozer)
                .repair_task
                .as_ref()
                .is_some_and(|task| task.target == list.objects[damaged].id)
            {
                started = true;
                break;
            }
        }
        assert!(started, "the idle dozer took the repair");

        let mut repaired_without_weapon = false;
        for _ in 0..5000 {
            update_objects(list, ctx).unwrap();
            let health = oxide_hour_logic::body::health(&list.objects[damaged]);
            let max = oxide_hour_logic::body::max_health(&list.objects[damaged]);
            if health > 40.0 && health < max {
                assert_eq!(
                    list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL,
                    0
                );
                assert_eq!(weapon_name(ctx, &list.objects[dozer]), None);
                assert!(weapon_crc_lines(ctx, &list.objects[dozer]).is_empty());
                repaired_without_weapon = true;
            }
            if health == max {
                break;
            }
        }
        assert!(repaired_without_weapon, "the dozer healed the structure");

        // The repair completes on the frame after the last healing; the
        // completion sets the flag again
        // (`reference/ea-DozerAIUpdate.cpp:779`).
        for _ in 0..5 {
            if list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL != 0 {
                break;
            }
            update_objects(list, ctx).unwrap();
        }
        assert_ne!(
            list.objects[dozer].weapon_set_flags & WEAPONSET_MINE_CLEARING_DETAIL,
            0
        );
        assert_eq!(
            weapon_name(ctx, &list.objects[dozer]),
            Some(b"DozerMineDisarmingWeapon".to_vec())
        );
        assert_eq!(weapon_crc_lines(ctx, &list.objects[dozer]).len(), 1);
        assert!(dozer_state(list, dozer).repair_task.is_none());
    });
}
