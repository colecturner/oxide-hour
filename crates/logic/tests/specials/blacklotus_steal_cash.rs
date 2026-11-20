// `SPECIAL_BLACKLOTUS_STEAL_CASH_HACK`: the stock Black Lotus cash theft
// through the real `SpecialAbilityUpdate` lifecycle. The preparation makes
// the `BinaryDataStream` special object and sets `FIRING_A`; the trigger
// withdraws from the target's controlling player, deposits to the caster's
// and counts the cash as earned; finishing removes the special object.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_ability::{PackingState, SpecialAbility};
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;

/// The stock `SpecialAbilityBlackLotusStealCashHack` shape: `StartAbilityRange`
/// 150, `UnpackTime` 6730 ms, `PackTime` 5800 ms, `PreparationTime` 6000 ms
/// (180 frames), `EffectValue` 1000 and `SpecialObject` `BinaryDataStream`.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
SpecialPower BlackLotusStealCash
  Enum = SPECIAL_BLACKLOTUS_STEAL_CASH_HACK
  ReloadTime = 2000
End
SpecialPower HackerDisable
  Enum = SPECIAL_HACKER_DISABLE_BUILDING
  ReloadTime = 0
End
SpecialPower UnportedPower
  Enum = SPECIAL_CIA_INTELLIGENCE
  ReloadTime = 0
End
Object BinaryDataStream
  KindOf = IMMOBILE
End
Object SupplyCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object Lotus
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BlackLotusStealCash
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = BlackLotusStealCash
    StartAbilityRange = 150.0
    UnpackTime = 6730
    PackTime = 5800
    PreparationTime = 6000
    EffectValue = 1000
    SpecialObject = BinaryDataStream
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object GreedyLotus
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BlackLotusStealCash
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = BlackLotusStealCash
    StartAbilityRange = 150.0
    UnpackTime = 6730
    PackTime = 5800
    PreparationTime = 6000
    EffectValue = 250
    SpecialObject = BinaryDataStream
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Hacker
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = HackerDisable
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = HackerDisable
    StartAbilityRange = 150.0
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object UnportedUnit
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = UnportedPower
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = UnportedPower
    StartAbilityRange = 150.0
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A three-player game with no build lists or map objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn module_of(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn ability(list: &ObjectList, object: usize) -> &SpecialAbility {
    let ModuleState::SpecialAbility(state) =
        &list.objects[object].modules[module_of(list, object)].state
    else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

/// A model condition as a bit, from the same name table the engine uses.
fn condition_bit(name: &str) -> u128 {
    let index = oxide_hour_data::module::MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn set_money(ctx: &mut NewObjectContext<'_>, player: usize, money: u32) {
    let p = &mut ctx.players.players[player];
    p.money = money;
    p.money_earned = 0;
}

/// Run frames until `done`, at most `limit` updates; whether it is.
fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    limit: u32,
    mut done: impl FnMut(&ObjectList) -> bool,
) -> bool {
    for _ in 0..limit {
        if done(list) {
            return true;
        }
        update_objects(list, ctx).unwrap();
    }
    done(list)
}

fn run_frames(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: u32) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

/// The ability spends its stock unpack time first; stop where the 180-frame
/// stock preparation has just started.
fn run_to_preparation_start(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, lotus: usize) {
    assert!(
        run_until(list, ctx, 400, |list| ability(list, lotus).prep_frames
            == 180),
        "the preparation started"
    );
}

#[test]
fn lotus_steals_1000_after_the_stock_preparation() {
    with_game(|list, ctx, human, computer| {
        let lotus = spawn(list, ctx, b"Lotus", human, [200.0, 200.0, 0.0]);
        let target = spawn(list, ctx, b"SupplyCenter", computer, [250.0, 200.0, 0.0]);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);

        do_special_power_at_object(list, ctx, lotus, b"BlackLotusStealCash", target)
            .expect("the cash theft is admitted");

        run_to_preparation_start(list, ctx, lotus);
        // `startPreparation` made the stream and set FIRING_A, and the cash
        // has not moved yet.
        let ids = ability(list, lotus).special_object_ids.clone();
        assert_eq!(ids.len(), 1);
        let stream = list.find(ids[0]).expect("the data stream");
        assert_eq!(
            list.objects[stream].template,
            template(ctx, b"BinaryDataStream")
        );
        assert_ne!(
            list.objects[lotus].module_conditions & condition_bit("FIRING_A"),
            0
        );
        assert_eq!(ability(list, lotus).packing, PackingState::Unpacked);
        assert_eq!(ctx.players.players[computer].money, 1500);

        // 6000 ms at 30 Hz: exactly 180 countdown frames.
        run_frames(list, ctx, 180);
        assert_eq!(ctx.players.players[computer].money, 500);
        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
        // `endPreparation` killed the stream before packing.
        assert!(ability(list, lotus).special_object_ids.is_empty());
        assert_eq!(ability(list, lotus).packing, PackingState::Packing);

        // The stock pack time then finishes the ability without touching the
        // cash or making another stream.
        assert!(run_until(list, ctx, 400, |list| !ability(list, lotus).active));
        assert!(ability(list, lotus).special_object_ids.is_empty());
        assert_eq!(ctx.players.players[computer].money, 500);
        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
    });
}

#[test]
fn lotus_takes_only_what_the_target_player_has() {
    for (target_money, stolen) in [(500u32, 500u32), (0, 0)] {
        with_game(|list, ctx, human, computer| {
            let lotus = spawn(list, ctx, b"Lotus", human, [200.0, 200.0, 0.0]);
            let target = spawn(list, ctx, b"SupplyCenter", computer, [250.0, 200.0, 0.0]);
            set_money(ctx, human, 100);
            set_money(ctx, computer, target_money);

            do_special_power_at_object(list, ctx, lotus, b"BlackLotusStealCash", target).unwrap();
            run_to_preparation_start(list, ctx, lotus);
            run_frames(list, ctx, 180);

            assert_eq!(
                ctx.players.players[computer].money,
                target_money - stolen,
                "target money {target_money}"
            );
            assert_eq!(ctx.players.players[human].money, 100 + stolen);
            assert_eq!(ctx.players.players[human].money_earned, stolen as i32);
            assert!(ability(list, lotus).special_object_ids.is_empty());
        });
    }
}

#[test]
fn the_theft_amount_is_the_hardcoded_1000_not_effect_value() {
    with_game(|list, ctx, human, computer| {
        // `EffectValue` is 250, but the original ignores it.
        let lotus = spawn(list, ctx, b"GreedyLotus", human, [200.0, 200.0, 0.0]);
        let target = spawn(list, ctx, b"SupplyCenter", computer, [250.0, 200.0, 0.0]);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 5000);

        do_special_power_at_object(list, ctx, lotus, b"BlackLotusStealCash", target).unwrap();
        run_to_preparation_start(list, ctx, lotus);
        run_frames(list, ctx, 180);

        assert_eq!(ctx.players.players[computer].money, 4000);
        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
    });
}

#[test]
fn a_target_gone_before_the_trigger_steals_nothing() {
    with_game(|list, ctx, human, computer| {
        let lotus = spawn(list, ctx, b"Lotus", human, [200.0, 200.0, 0.0]);
        let target = spawn(list, ctx, b"SupplyCenter", computer, [250.0, 200.0, 0.0]);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);

        do_special_power_at_object(list, ctx, lotus, b"BlackLotusStealCash", target).unwrap();
        run_to_preparation_start(list, ctx, lotus);
        assert!(!ability(list, lotus).special_object_ids.is_empty());
        destroy_object(list, ctx, target).unwrap();

        assert!(run_until(list, ctx, 600, |list| !ability(list, lotus).active));
        assert_eq!(ctx.players.players[computer].money, 1500);
        assert_eq!(ctx.players.players[human].money, 0);
        assert_eq!(ctx.players.players[human].money_earned, 0);
        assert!(ability(list, lotus).special_object_ids.is_empty());
    });
}

#[test]
fn a_stealthed_undetected_target_aborts_before_the_trigger() {
    with_game(|list, ctx, human, computer| {
        let lotus = spawn(list, ctx, b"Lotus", human, [200.0, 200.0, 0.0]);
        let target = spawn(list, ctx, b"SupplyCenter", computer, [250.0, 200.0, 0.0]);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);

        do_special_power_at_object(list, ctx, lotus, b"BlackLotusStealCash", target).unwrap();
        run_to_preparation_start(list, ctx, lotus);

        list.objects[target].status |= status_bit("STEALTHED");
        list.objects[target].status &= !status_bit("DETECTED");
        update_objects(list, ctx).unwrap();

        // The abort is checked before the countdown, so no preparation frame
        // was spent and no cash moved.
        assert!(!ability(list, lotus).active);
        assert_eq!(ability(list, lotus).prep_frames, 180);
        assert_eq!(ctx.players.players[computer].money, 1500);
        assert_eq!(ctx.players.players[human].money, 0);
        assert_eq!(ctx.players.players[human].money_earned, 0);
        assert!(ability(list, lotus).special_object_ids.is_empty());
    });
}

#[test]
fn hacker_disable_is_admitted_and_other_unported_kinds_still_stop_by_name() {
    with_game(|list, ctx, human, computer| {
        let target = spawn(list, ctx, b"SupplyCenter", computer, [250.0, 200.0, 0.0]);
        let hacker = spawn(list, ctx, b"Hacker", human, [200.0, 200.0, 0.0]);
        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", target)
            .expect("the hacker's building disable is ported");
        assert!(ability(list, hacker).active);

        // Cash theft no longer reaches that stop either.
        let lotus = spawn(list, ctx, b"Lotus", human, [200.0, 200.0, 0.0]);
        do_special_power_at_object(list, ctx, lotus, b"BlackLotusStealCash", target)
            .expect("cash theft is ported");
        assert!(ability(list, lotus).active);

        // A power this module still does not implement stops by name.
        let unported = spawn(list, ctx, b"UnportedUnit", human, [200.0, 200.0, 0.0]);
        let error =
            do_special_power_at_object(list, ctx, unported, b"UnportedPower", target).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(
            error.to_string().contains("SPECIAL_CIA_INTELLIGENCE"),
            "{error}"
        );
        assert!(!ability(list, unported).active);
    });
}
