//! `FireOCLAfterWeaponCooldownUpdate`: four consecutive secondary shots
//! leave one poison field whose lifetime follows the time spent firing,
//! the cap takes the smaller lifetime, and switching away from a valid
//! slot still fires it. The original is
//! `reference/ea-FireOCLAfterWeaponCooldownUpdate.cpp`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon ToxinTruckGun
  AttackRange = 100.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 0
End
Weapon ToxinTruckSprayer
  AttackRange = 100.0
  PrimaryDamage = 50.0
  DelayBetweenShots = 0
End
ObjectCreationList OCL_PoisonField
  CreateObject
    ObjectNames = PoisonField
    Count = 1
  End
End
Object PoisonField
  Behavior = LifetimeUpdate ModuleTag_Lifetime
    MinLifetime = 2000
    MaxLifetime = 2000
  End
End
Object ToxinTruck
  KindOf = VEHICLE
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY ToxinTruckGun
    Weapon = SECONDARY ToxinTruckSprayer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = FireOCLAfterWeaponCooldownUpdate ModuleTag_Spray
    WeaponSlot = SECONDARY
    OCL = OCL_PoisonField
    MinShotsToCreateOCL = 4
    OCLLifetimePerSecond = 10000
    OCLLifetimeMaxCap = 180000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ToxinTruckCapped
  KindOf = VEHICLE
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY ToxinTruckGun
    Weapon = SECONDARY ToxinTruckSprayer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = FireOCLAfterWeaponCooldownUpdate ModuleTag_Spray
    WeaponSlot = SECONDARY
    OCL = OCL_PoisonField
    MinShotsToCreateOCL = 4
    OCLLifetimePerSecond = 10000
    OCLLifetimeMaxCap = 1000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ToxinTruckPrimarySlot
  KindOf = VEHICLE
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY ToxinTruckGun
    Weapon = SECONDARY ToxinTruckSprayer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = FireOCLAfterWeaponCooldownUpdate ModuleTag_Spray
    WeaponSlot = PRIMARY
    OCL = OCL_PoisonField
    MinShotsToCreateOCL = 4
    OCLLifetimePerSecond = 10000
    OCLLifetimeMaxCap = 180000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Target
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000.0
    InitialHealth = 1000000.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3.0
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
    let team = players.players[1].default_team.expect("a default team");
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
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ocl_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::FireOclAfterWeaponCooldown(_)))
        .expect("a FireOCL module")
}

fn shots(list: &ObjectList, object: usize) -> u32 {
    let module = ocl_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::FireOclAfterWeaponCooldown(state) => state.consecutive_shots,
        _ => unreachable!(),
    }
}

fn poison_fields(list: &ObjectList, poison: usize) -> Vec<usize> {
    list.objects
        .iter()
        .enumerate()
        .filter_map(|(i, o)| (o.template == poison).then_some(i))
        .collect()
}

fn lifetime(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Lifetime { die_frame } => Some(die_frame),
            _ => None,
        })
        .expect("a LifetimeUpdate")
}

/// Put the trucks in range of the target and let the AI modules start.
fn begin(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, truck: usize, victim: usize) {
    set_position(list, ctx, truck, [100.0, 100.0, 0.0]).unwrap();
    set_position(list, ctx, victim, [130.0, 100.0, 0.0]).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let ai = ai_module(list, truck);
    ai_attack_object_with_max_shots(list, ctx, truck, ai, victim, 4, CommandSource::Script)
        .unwrap();
}

#[test]
fn four_secondary_shots_make_one_poison_field_with_the_firing_lifetime() {
    with_game(|list, ctx, team| {
        let theirs = ctx.players.players[0].default_team.expect("a team");
        let truck = spawn(list, ctx, b"ToxinTruck", team);
        let victim = spawn(list, ctx, b"Target", theirs);
        begin(list, ctx, truck, victim);
        assert_eq!(list.objects[truck].weapon_set.current, 1, "the sprayer");
        let poison = ctx.things.find_index(b"PoisonField").unwrap();
        let mut made = None;
        for _ in 0..20 {
            let frame = ctx.frame;
            step(list, ctx);
            if let Some(field) = poison_fields(list, poison).first().copied() {
                made = Some((field, frame));
                break;
            }
        }
        let (field, frame) = made.expect("the poison field");
        assert_eq!(poison_fields(list, poison), [field], "exactly one");
        assert_eq!(list.objects[field].team, list.objects[truck].team);
        assert_eq!(list.objects[field].position, list.objects[truck].position);
        // The attack machine fires every other frame (Aim then Fire), so
        // four shots span seven logic frames; the OCL is made on the
        // frame after the fourth is counted. 7 * 10000 / 1000 = 70.
        assert_eq!(lifetime(list, field), frame + 70, "seven frames of firing");
        assert_eq!(shots(list, truck), 0, "the stats are reset");
    });
}

#[test]
fn three_shots_do_not_make_a_poison_field() {
    with_game(|list, ctx, team| {
        let theirs = ctx.players.players[0].default_team.expect("a team");
        let truck = spawn(list, ctx, b"ToxinTruck", team);
        let victim = spawn(list, ctx, b"Target", theirs);
        set_position(list, ctx, truck, [100.0, 100.0, 0.0]).unwrap();
        set_position(list, ctx, victim, [130.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let ai = ai_module(list, truck);
        ai_attack_object_with_max_shots(list, ctx, truck, ai, victim, 3, CommandSource::Script)
            .unwrap();
        for _ in 0..25 {
            step(list, ctx);
        }
        let poison = ctx.things.find_index(b"PoisonField").unwrap();
        assert!(poison_fields(list, poison).is_empty());
        assert_eq!(shots(list, truck), 3);
    });
}

#[test]
fn a_smaller_lifetime_cap_takes_the_minimum() {
    with_game(|list, ctx, team| {
        let theirs = ctx.players.players[0].default_team.expect("a team");
        let truck = spawn(list, ctx, b"ToxinTruckCapped", team);
        let victim = spawn(list, ctx, b"Target", theirs);
        set_position(list, ctx, truck, [100.0, 100.0, 0.0]).unwrap();
        set_position(list, ctx, victim, [130.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let ai = ai_module(list, truck);
        ai_attack_object_with_max_shots(list, ctx, truck, ai, victim, 10, CommandSource::Script)
            .unwrap();
        let poison = ctx.things.find_index(b"PoisonField").unwrap();
        let mut made = None;
        for _ in 0..30 {
            let frame = ctx.frame;
            step(list, ctx);
            if let Some(field) = poison_fields(list, poison).first().copied() {
                made = Some((field, frame));
                break;
            }
        }
        let (field, frame) = made.expect("the poison field");
        assert_eq!(lifetime(list, field), frame + 30, "OCLLifetimeMaxCap");
    });
}

#[test]
fn shots_in_another_slot_do_not_count() {
    with_game(|list, ctx, team| {
        let theirs = ctx.players.players[0].default_team.expect("a team");
        let truck = spawn(list, ctx, b"ToxinTruckPrimarySlot", team);
        let victim = spawn(list, ctx, b"Target", theirs);
        begin(list, ctx, truck, victim);
        assert_eq!(list.objects[truck].weapon_set.current, 1, "the sprayer");
        for _ in 0..20 {
            step(list, ctx);
        }
        let poison = ctx.things.find_index(b"PoisonField").unwrap();
        assert!(poison_fields(list, poison).is_empty());
        assert_eq!(shots(list, truck), 0, "the primary slot is not current");
    });
}

#[test]
fn switching_away_from_a_valid_slot_fires_the_ocl_once() {
    with_game(|list, ctx, team| {
        let theirs = ctx.players.players[0].default_team.expect("a team");
        let truck = spawn(list, ctx, b"ToxinTruck", team);
        let victim = spawn(list, ctx, b"Target", theirs);
        begin(list, ctx, truck, victim);
        let poison = ctx.things.find_index(b"PoisonField").unwrap();
        for _ in 0..20 {
            step(list, ctx);
            if shots(list, truck) == 4 {
                break;
            }
        }
        assert_eq!(shots(list, truck), 4);
        assert!(
            poison_fields(list, poison).is_empty(),
            "the current weapon is still valid"
        );
        // Switching to the primary slot is the `validToFireOCL` branch.
        list.objects[truck].weapon_set.current = 0;
        let frame = ctx.frame;
        step(list, ctx);
        let fields = poison_fields(list, poison);
        assert_eq!(fields.len(), 1, "one poison field");
        assert_eq!(lifetime(list, fields[0]), frame + 70);
        for _ in 0..10 {
            step(list, ctx);
        }
        assert_eq!(poison_fields(list, poison).len(), 1, "only once");
    });
}
