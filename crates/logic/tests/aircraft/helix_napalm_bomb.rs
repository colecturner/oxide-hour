// `SPECIAL_HELIX_NAPALM_BOMB`: the trigger makes the bomb special object at
// the ability owner's position, not at the ordered location, and leaves it
// there past the preparation. Persistent preparation repeats its trigger and
// waits for its power's recharge. The tests run the real
// `SpecialAbilityUpdate` lifecycle through the special-power dispatch and
// object updates.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_ability::SpecialAbility;
use oxide_hour_logic::special_power::{do_special_power_at_location, do_special_power_at_object};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// The synthetic Helix special power and ability shape. `PreparationTime = 2`
/// rounds up to one logic frame at 30 Hz. `PersistentPrepTime` is omitted
/// here: this fixture isolates the location order's ability path. The stock
/// shape, including persistence and its recharge, is `HelixStock` below.
const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor Air
  MinSpeed = 1
  Surfaces = AIR
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = WINGS
End
SpecialPower NapalmBomb
  Enum = SPECIAL_HELIX_NAPALM_BOMB
  ReloadTime = 0
End
SpecialPower StockNapalmBomb
  Enum = SPECIAL_HELIX_NAPALM_BOMB
  ReloadTime = 10000
End
Object NapalmBomb
  KindOf = IMMOBILE
End
Object NapalmTarget
  KindOf = IMMOBILE
End
Object Helix
  KindOf = AIRCRAFT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Air
  ; The stock Helix's power is a plain `SpecialAbility`, which the location
  ; entry point does not yet dispatch. This extra OCL power routes the same
  ; order to the ability through the existing location path; it has no `OCL`,
  ; so it makes no objects of its own. Remove it once the location entry
  ; point dispatches a plain `SpecialAbility` directly.
  Behavior = OCLSpecialPower ModuleTag_Route
    SpecialPowerTemplate = NapalmBomb
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = NapalmBomb
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = NapalmBomb
    PreparationTime = 2
    StartAbilityRange = 150
    UnpackTime = 0
    PackTime = 0
    SpecialObject = NapalmBomb
    MaxSpecialObjects = 1
    SpecialObjectsPersistent = Yes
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
Object HelixStock
  KindOf = AIRCRAFT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Air
  ; `ChinaVehicleHelix`'s values from INIZH.big's `Data/INI/Object/
  ; ChinaAir.ini`: `SpecialPower SpecialAbilityHelixNapalmBomb` reloads for
  ; 10000 ms, and `SpecialAbilityUpdate ModuleTag_33` starts range 3.0,
  ; prepares for 0, persists every 100 ms and requires a recharge. The
  ; stock `StartsPaused` is omitted because `UnpauseSpecialPowerUpgrade` is
  ; not ported; the unpaused shape is what the ability must handle.
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = StockNapalmBomb
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = StockNapalmBomb
    StartAbilityRange = 3.0
    PreparationTime = 0
    PersistentPrepTime = 100
    PersistenceRequiresRecharge = Yes
    SpecialObject = NapalmBomb
    MaxSpecialObjects = 1
    SpecialObjectsPersistWhenOwnerDies = Yes
    SpecialObjectsPersistent = Yes
    UniqueSpecialObjectTargets = No
    UnpackTime = 500
    FlipOwnerAfterUnpacking = No
    FleeRangeAfterCompletion = 0.0
    LoseStealthOnTrigger = No
    ApproachRequiresLOS = No
    NeedToFaceTarget = No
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
            DictValue::AsciiString("FactionChina".into()),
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
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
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

/// Run until the bomb is in the world. The stock shape's 500 ms unpack is 15
/// frames, so allow well over it.
fn run_until_bomb(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, bombs: usize) {
    for _ in 0..120 {
        update_objects(list, ctx).unwrap();
        if bomb_indices(list, ctx).len() == bombs {
            return;
        }
    }
    panic!("expected {bombs} bomb object(s)");
}

fn bomb_indices(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<usize> {
    let bomb = template(ctx, b"NapalmBomb");
    list.objects
        .iter()
        .enumerate()
        .filter_map(|(index, object)| (object.template == bomb).then_some(index))
        .collect()
}

#[test]
fn helix_napalm_bomb_is_made_at_the_owner_after_the_ordered_location() {
    with_game(|list, ctx, human| {
        let owner = spawn(list, ctx, b"Helix", human, [200.0, 200.0, 0.0]);
        do_special_power_at_location(list, ctx, owner, b"NapalmBomb", [300.0, 200.0, 0.0])
            .expect("the location order is admitted");

        run_until_bomb(list, ctx, 1);
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        let bombs = bomb_indices(list, ctx);
        assert_eq!(bombs.len(), 1, "exactly one bomb, still");
        let bomb = bombs[0];
        // `createSpecialObject` uses the ability owner's transform, not the
        // location the power was ordered at.
        assert_eq!(list.objects[bomb].position, [200.0, 200.0, 0.0]);
        assert_eq!(list.objects[bomb].team, list.objects[owner].team);
        let ids = &ability(list, owner).special_object_ids;
        assert_eq!(ids.len(), 1);
        assert_eq!(ids[0], list.objects[bomb].id);
    });
}

#[test]
fn a_stock_special_ability_shape_persists_and_waits_for_its_recharge() {
    with_game(|list, ctx, human| {
        let owner = spawn(list, ctx, b"HelixStock", human, [200.0, 200.0, 0.0]);
        // Stock `StartAbilityRange` is 3.0; the target stays distinct from
        // the owner so the bomb's position still proves which one it uses.
        let target = spawn(list, ctx, b"NapalmTarget", human, [201.0, 200.0, 0.0]);
        do_special_power_at_object(list, ctx, owner, b"StockNapalmBomb", target)
            .expect("the stock special ability is admitted");

        run_until_bomb(list, ctx, 1);
        // `PersistenceRequiresRecharge = Yes` freezes the 100 ms (3 frame)
        // preparation until the 10000 ms power recharges.
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ability(list, owner).prep_frames, 3);
        // Let the next persistent trigger come and go: the old bomb still
        // takes the one persistent slot, and the ability remains active.
        for _ in 0..400 {
            update_objects(list, ctx).unwrap();
        }
        let bombs = bomb_indices(list, ctx);
        assert_eq!(bombs.len(), 1, "exactly one bomb, still");
        let bomb = bombs[0];
        assert_eq!(list.objects[bomb].position, [200.0, 200.0, 0.0]);
        assert_eq!(list.objects[bomb].team, list.objects[owner].team);
        let state = ability(list, owner);
        assert!(state.active, "a persistent ability does not end");
        assert_eq!(state.prep_frames, 3);
        assert_eq!(state.special_object_ids.len(), 1);
        assert_eq!(state.special_object_ids[0], list.objects[bomb].id);
    });
}
