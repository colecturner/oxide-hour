// The remaining crate collide modules: `SalvageCrateCollide`,
// `UnitCrateCollide`, and the command center, superweapon and supply center
// sabotage modules. The stock values come from Data\INI\Crate.ini and the
// stock GLA Saboteur.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::thing::{ARMOR_SET_NAMES, WEAPON_SET_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::special_power::SpecialPowerTimer;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
FXList FX_CratePickup
  Sound
    Name = CratePickupSound
  End
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_GLA
End
SpecialPower LocalPower
  ReloadTime = 30000
End
SpecialPower SharedPower
  SharedSyncedTimer = Yes
  ReloadTime = 45000
End
Object SalvageCrate
  KindOf = PARACHUTABLE CRATE
  Behavior = SalvageCrateCollide ModuleTag_Crate
    ForbiddenKindOf = PROJECTILE
    PickupScience = SCIENCE_GLA
    WeaponChance = 100%
    LevelChance = 25%
    MoneyChance = 75%
    MinMoney = 25
    MaxMoney = 75
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object WeaponSalvager
  KindOf = VEHICLE SALVAGER WEAPON_SALVAGER
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ArmorSalvager
  KindOf = VEHICLE SALVAGER ARMOR_SALVAGER
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object UnitCrate
  KindOf = PARACHUTABLE CRATE
  Behavior = UnitCrateCollide ModuleTag_Crate
    ForbiddenKindOf = PROJECTILE
    UnitCount = 2
    UnitName = AmericaTankCrusader
    ExecuteFX = FX_CratePickup
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object AmericaTankCrusader
  KindOf = VEHICLE
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object InfantryPicker
  KindOf = INFANTRY
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object SaboteurCommandCenter
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SabotageCommandCenterCrateCollide ModuleTag_Sabotage
    BuildingPickup = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object SaboteurSuperweapon
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SabotageSuperweaponCrateCollide ModuleTag_Sabotage
    BuildingPickup = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object SaboteurSupplyCenter
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SabotageSupplyCenterCrateCollide ModuleTag_Sabotage
    BuildingPickup = Yes
    StealCashAmount = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object StockSaboteur
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SabotagePowerPlantCrateCollide SabotageTag_01
    BuildingPickup = Yes
    SabotagePowerDuration = 30000
  End
  Behavior = SabotageSuperweaponCrateCollide SabotageTag_03
    BuildingPickup = Yes
  End
  Behavior = SabotageCommandCenterCrateCollide SabotageTag_04
    BuildingPickup = Yes
  End
  Behavior = SabotageSupplyCenterCrateCollide SabotageTag_05
    BuildingPickup = Yes
    StealCashAmount = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object CommandCenter
  KindOf = STRUCTURE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpecialAbility ModuleTag_Local
    SpecialPowerTemplate = LocalPower
  End
  Behavior = SpecialAbility ModuleTag_Shared
    SpecialPowerTemplate = SharedPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Superweapon
  KindOf = STRUCTURE FS_SUPERWEAPON
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpecialAbility ModuleTag_Local
    SpecialPowerTemplate = LocalPower
  End
  Behavior = SpecialAbility ModuleTag_Shared
    SpecialPowerTemplate = SharedPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SupplyCenter
  KindOf = STRUCTURE FS_SUPPLY_CENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object WrongKind
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player, `Player_1` and `Player_2`, all America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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

/// A flat 200 by 200 map, `Player_1` (1) and `Player_2` (2) enemies.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    with_game_seed(1, f);
}

/// [`with_game`] with a chosen logic random seed.
fn with_game_seed<F>(seed: u32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let (human, computer) = (1, 2);
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(seed);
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human, computer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player].default_team.unwrap()
}

fn set_bit(names: &[&str], name: &str) -> u32 {
    1 << names.iter().position(|&n| n == name).expect("a flag")
}

fn set_ai_goal(list: &mut ObjectList, object: usize, goal: u32) {
    let module = iron_dunes_logic::pathfind::ai_module(list, object).expect("an AI");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        panic!("an AI module");
    };
    ai.machine.as_mut().expect("an AI machine").goal_object = goal;
}

fn power_timer<'a>(list: &'a ObjectList, object: usize, power: &[u8]) -> &'a SpecialPowerTimer {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        })
        .expect("a special power timer")
}

fn player_ready_frame(ctx: &NewObjectContext<'_>, player: usize, power: &[u8]) -> Option<u32> {
    ctx.players.players[player]
        .special_power_ready_timers
        .iter()
        .find_map(|(name, frame)| (name == power).then_some(*frame))
}

fn collect_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    crate_object: usize,
) -> u32 {
    partition::update(list, ctx).unwrap();
    let money = ctx.players.players[1].money;
    assert_ne!(
        list.objects[crate_object].status & status_bit("DESTROYED"),
        0
    );
    destroy::process_destroy_list(list, ctx).unwrap();
    assert_eq!(
        list.objects[crate_object].id,
        iron_dunes_logic::object::INVALID_ID
    );
    money
}

#[test]
fn a_salvage_crate_upgrades_a_weapon_salvager_then_promotes_or_pays_it() {
    with_game_seed(9_000_000, |list, ctx, human, _computer| {
        let science = ctx.name_keys.name_to_key(b"SCIENCE_GLA");
        ctx.players.players[human].sciences.push(science);
        let human_team = team(ctx, human);
        let salvager = spawn(
            list,
            ctx,
            b"WeaponSalvager",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        // The salvager's AI machine draws four idle offsets when its state
        // machine is constructed: three attack-move sub-machines, then its
        // own (`reference/ea-AIStates.cpp:690-696`, `:1328`, `:3518-3519`,
        // `:4373-4374`). The first two crates upgrade the weapon without
        // drawing (WeaponChance = 100%), so this seed's next draw is the
        // third crate's 25% level chance: 0.0246, below the chance.
        let mut expected = Random::new(9_000_000);
        for _ in 0..4 {
            expected.inclusive_i32(0, 60);
        }
        assert_eq!(ctx.random.state(), expected.state());
        let one = set_bit(&WEAPON_SET_NAMES, "CRATEUPGRADE_ONE");
        let two = set_bit(&WEAPON_SET_NAMES, "CRATEUPGRADE_TWO");

        let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
        collect_crate(list, ctx, crate_object);
        assert_eq!(list.objects[salvager].weapon_set_flags & one, one);

        // The second crate takes the first upgrade to the second.
        let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
        collect_crate(list, ctx, crate_object);
        assert_eq!(list.objects[salvager].weapon_set_flags & two, two);
        assert_eq!(list.objects[salvager].weapon_set_flags & one, 0);

        let level_before = list.objects[salvager].veterancy_level;
        let money_before = ctx.players.players[human].money;
        let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
        let money_after = collect_crate(list, ctx, crate_object);
        let level_after = list.objects[salvager].veterancy_level;
        // With the draws above, the fixed seed's 25% chance promotes it and
        // leaves the money alone.
        assert_eq!(level_after, level_before + 1);
        assert_eq!(money_after, money_before);

        // A heroic salvager cannot gain a level, so the crate pays
        // MinMoney..MaxMoney.
        list.objects[salvager].veterancy_level = 3;
        list.objects[salvager].experience = 20;
        let money_before = ctx.players.players[human].money;
        let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
        let money_after = collect_crate(list, ctx, crate_object);
        assert_eq!(list.objects[salvager].veterancy_level, 3);
        assert!((25..=75).contains(&(money_after as i32 - money_before as i32)));
    });
}

/// The client's record of a crate pickup: `executeCrateBehavior`'s
/// `MiscAudio` sound on the picker (`setObjectID`), then
/// `CrateCollide::onCollide`'s `ExecuteFX` (`doFXObj` on the picker);
/// a sabotage's `doSabotageFeedbackFX` sound at the victim.
#[test]
fn crate_pickups_record_their_sounds_and_execute_fx() {
    use iron_dunes_logic::fx_events::{FxCause, FxEvent};
    let misc = |list: &ObjectList| -> Vec<(&'static str, u32)> {
        list.fx_events
            .iter()
            .filter_map(|e| match *e {
                FxEvent::MiscSound { field, object, .. } => Some((field, object)),
                _ => None,
            })
            .collect()
    };
    // A unit crate: CrateFreeUnit on the picker, then its ExecuteFX.
    with_game(|list, ctx, human, _computer| {
        let human_team = team(ctx, human);
        let picker = spawn(
            list,
            ctx,
            b"InfantryPicker",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let crate_object = spawn(list, ctx, b"UnitCrate", None, [104.0, 100.0, 0.0]);
        list.fx_events.clear();
        collect_crate(list, ctx, crate_object);
        let id = list.objects[picker].id;
        assert_eq!(misc(list), [("CrateFreeUnit", id)]);
        let fx = ctx.name_keys.name_to_key(b"FX_CratePickup");
        let played: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match *e {
                FxEvent::Fx {
                    fx, cause, primary, ..
                } => Some((fx, cause, primary)),
                _ => None,
            })
            .collect();
        assert_eq!(played, [(fx, FxCause::CrateExecute, Some(id))]);
        let sound_first = list
            .fx_events
            .iter()
            .position(|e| matches!(e, FxEvent::MiscSound { .. }))
            < list
                .fx_events
                .iter()
                .position(|e| matches!(e, FxEvent::Fx { .. }));
        assert!(sound_first);
    });
    // A salvage crate: CrateSalvage for each weapon upgrade, CrateMoney for
    // the money of a salvager that cannot gain a level.
    with_game(|list, ctx, human, _computer| {
        let science = ctx.name_keys.name_to_key(b"SCIENCE_GLA");
        ctx.players.players[human].sciences.push(science);
        let human_team = team(ctx, human);
        let salvager = spawn(
            list,
            ctx,
            b"WeaponSalvager",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        list.objects[salvager].veterancy_level = 3;
        list.objects[salvager].experience = 20;
        list.fx_events.clear();
        for _ in 0..3 {
            let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
            collect_crate(list, ctx, crate_object);
        }
        let id = list.objects[salvager].id;
        assert_eq!(
            misc(list),
            [
                ("CrateSalvage", id),
                ("CrateSalvage", id),
                ("CrateMoney", id)
            ]
        );
    });
    // A supply center sabotage: MoneyWithdrawSound at the victim.
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        ctx.players.players[computer].money = 500;
        spawn(
            list,
            ctx,
            b"SaboteurSupplyCenter",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"SupplyCenter",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        list.fx_events.clear();
        partition::update(list, ctx).unwrap();
        let at: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                FxEvent::MiscSoundAt {
                    field, position, ..
                } => Some((*field, *position)),
                _ => None,
            })
            .collect();
        assert_eq!(
            at,
            [("MoneyWithdrawSound", Some(list.objects[target].position))]
        );
        // Then the victim's drawable flashes as if selected.
        let flashes: Vec<_> = list
            .fx_events
            .iter()
            .filter(|e| matches!(e, FxEvent::Flash { .. }))
            .cloned()
            .collect();
        assert_eq!(
            flashes,
            [FxEvent::Flash {
                object: list.objects[target].id,
                colour: iron_dunes_logic::fx_events::FlashColour::Selection,
            }]
        );
    });
}

#[test]
fn a_salvage_crate_prefers_an_armor_upgrade() {
    with_game(|list, ctx, human, _computer| {
        let science = ctx.name_keys.name_to_key(b"SCIENCE_GLA");
        ctx.players.players[human].sciences.push(science);
        let human_team = team(ctx, human);
        let salvager = spawn(
            list,
            ctx,
            b"ArmorSalvager",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let one = set_bit(&ARMOR_SET_NAMES, "CRATE_UPGRADE_ONE");
        let two = set_bit(&ARMOR_SET_NAMES, "CRATE_UPGRADE_TWO");

        let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
        collect_crate(list, ctx, crate_object);
        let ModuleState::ActiveBody(body) =
            &list.objects[salvager].modules[list.objects[salvager].body.unwrap()].state
        else {
            panic!("an active body");
        };
        assert_eq!(body.armor_set_flags & one, one);
        assert_eq!(body.armor_set_flags & two, 0);
        // `doArmorSet` switches the art with the armor
        // (`SalvageCrateCollide.cpp:212-226`).
        let art_one = iron_dunes_logic::art::condition_bit("ARMORSET_CRATEUPGRADE_ONE");
        let art_two = iron_dunes_logic::art::condition_bit("ARMORSET_CRATEUPGRADE_TWO");
        let art = list.objects[salvager].module_conditions & (art_one | art_two);
        assert_eq!(art, art_one);

        let crate_object = spawn(list, ctx, b"SalvageCrate", None, [104.0, 100.0, 0.0]);
        collect_crate(list, ctx, crate_object);
        let ModuleState::ActiveBody(body) =
            &list.objects[salvager].modules[list.objects[salvager].body.unwrap()].state
        else {
            panic!("an active body");
        };
        assert_eq!(body.armor_set_flags & two, two);
        assert_eq!(body.armor_set_flags & one, 0);
        let art = list.objects[salvager].module_conditions & (art_one | art_two);
        assert_eq!(art, art_two);
    });
}

#[test]
fn a_unit_crate_makes_two_crusaders_on_the_pickers_team_near_it() {
    with_game(|list, ctx, human, _computer| {
        let human_team = team(ctx, human);
        let picker = spawn(
            list,
            ctx,
            b"InfantryPicker",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        list.objects[picker].orientation = 0.5;
        let crate_object = spawn(list, ctx, b"UnitCrate", None, [104.0, 100.0, 0.0]);
        let crusader = ctx.things.find_index(b"AmericaTankCrusader").unwrap();

        partition::update(list, ctx).unwrap();
        assert_ne!(
            list.objects[crate_object].status & status_bit("DESTROYED"),
            0
        );

        let made: Vec<_> = list
            .objects
            .iter()
            .filter(|object| object.template == crusader)
            .collect();
        assert_eq!(made.len(), 2);
        let picker_position = list.objects[picker].position;
        for object in made {
            assert_eq!(object.team, human_team);
            let dx = object.position[0] - picker_position[0];
            let dy = object.position[1] - picker_position[1];
            assert!(dx * dx + dy * dy <= 20.0 * 20.0 + 1e-3);
            assert_eq!(object.orientation, list.objects[picker].orientation);
        }
    });
}

#[test]
fn sabotage_recharges_every_special_power_of_a_command_center_or_superweapon() {
    for (saboteur, target) in [
        (
            b"SaboteurCommandCenter".as_slice(),
            b"CommandCenter".as_slice(),
        ),
        (b"SaboteurSuperweapon".as_slice(), b"Superweapon".as_slice()),
    ] {
        with_game(|list, ctx, human, computer| {
            let human_team = team(ctx, human);
            let computer_team = team(ctx, computer);
            let saboteur = spawn(list, ctx, saboteur, Some(human_team), [100.0, 100.0, 0.0]);
            let target = spawn(list, ctx, target, Some(computer_team), [104.0, 100.0, 0.0]);
            // A shared power that has already started is reset to the new
            // recharge; one never started would only start ready now.
            ctx.players.players[computer]
                .special_power_ready_timers
                .push((b"SharedPower".to_vec(), 7));
            ctx.frame = 1234;

            partition::update(list, ctx).unwrap();

            // The INI's milliseconds become logic frames: 30000 ms is 900
            // and 45000 ms is 1350.
            assert_eq!(
                power_timer(list, target, b"LocalPower").available_on_frame,
                1234 + 900
            );
            assert_eq!(
                player_ready_frame(ctx, computer, b"SharedPower"),
                Some(1234 + 1350)
            );
            assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
        });
    }
}

#[test]
fn sabotage_steals_the_supply_centers_cash_up_to_the_stock_amount() {
    for (held, stolen) in [(1500, 1000), (400, 400)] {
        with_game(|list, ctx, human, computer| {
            let human_team = team(ctx, human);
            let computer_team = team(ctx, computer);
            ctx.players.players[human].money = 0;
            ctx.players.players[human].money_earned = 0;
            ctx.players.players[computer].money = held;
            let saboteur = spawn(
                list,
                ctx,
                b"SaboteurSupplyCenter",
                Some(human_team),
                [100.0, 100.0, 0.0],
            );
            let target = spawn(
                list,
                ctx,
                b"SupplyCenter",
                Some(computer_team),
                [104.0, 100.0, 0.0],
            );

            partition::update(list, ctx).unwrap();

            assert_eq!(ctx.players.players[computer].money, held - stolen);
            assert_eq!(ctx.players.players[human].money, stolen);
            assert_eq!(ctx.players.players[human].money_earned, stolen as i32);
            assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
            assert!(!list.objects[target].effectively_dead);
        });
    }
}

#[test]
fn a_non_enemy_or_wrong_kind_target_leaves_the_sabotage_crate_alive() {
    // An ally supply center.
    with_game(|list, ctx, human, _computer| {
        let human_team = team(ctx, human);
        let saboteur = spawn(
            list,
            ctx,
            b"SaboteurSupplyCenter",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        spawn(
            list,
            ctx,
            b"SupplyCenter",
            Some(human_team),
            [104.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
    // An enemy structure of another kind.
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let saboteur = spawn(
            list,
            ctx,
            b"SaboteurSupplyCenter",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        spawn(
            list,
            ctx,
            b"WrongKind",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn a_stock_saboteur_skips_its_power_plant_module_for_a_command_center() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let saboteur = spawn(
            list,
            ctx,
            b"StockSaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"CommandCenter",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        set_ai_goal(list, saboteur, list.objects[target].id);
        ctx.players.players[computer]
            .special_power_ready_timers
            .push((b"SharedPower".to_vec(), 7));
        ctx.frame = 1234;

        partition::update(list, ctx).unwrap();

        assert_eq!(
            power_timer(list, target, b"LocalPower").available_on_frame,
            1234 + 900
        );
        assert_eq!(
            player_ready_frame(ctx, computer, b"SharedPower"),
            Some(1234 + 1350)
        );
        assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn a_saboteurs_ai_goal_gates_the_stock_supply_center_module() {
    // The goal object takes the cash and the saboteur is used up.
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        ctx.players.players[human].money = 0;
        ctx.players.players[human].money_earned = 0;
        ctx.players.players[computer].money = 1500;
        let saboteur = spawn(
            list,
            ctx,
            b"StockSaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"SupplyCenter",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        set_ai_goal(list, saboteur, list.objects[target].id);

        partition::update(list, ctx).unwrap();

        assert_eq!(ctx.players.players[computer].money, 500);
        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
        assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
    // A different goal object leaves the supply center and the saboteur alone.
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        ctx.players.players[human].money = 0;
        ctx.players.players[computer].money = 1500;
        let saboteur = spawn(
            list,
            ctx,
            b"StockSaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        spawn(
            list,
            ctx,
            b"SupplyCenter",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        let elsewhere = spawn(
            list,
            ctx,
            b"WrongKind",
            Some(computer_team),
            [150.0, 150.0, 0.0],
        );
        set_ai_goal(list, saboteur, list.objects[elsewhere].id);

        partition::update(list, ctx).unwrap();

        assert_eq!(ctx.players.players[computer].money, 1500);
        assert_eq!(ctx.players.players[human].money, 0);
        assert_eq!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
}
