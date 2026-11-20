// `SupplyWarehouseCripplingBehavior` and `BaseRegenerateUpdate`'s damage
// paths: a warehouse suppresses its self-heal after damage, then heals on
// its delay and cripples its dock only while really damaged; a base
// regenerator wakes after `BaseRegenDelay` for non-healing damage, heals
// three frames' worth every three frames, and treats healing damage as a
// permanent stop. The source is reference/ea-SupplyWarehouseCripplingBehavior.cpp
// (constructor, `onDamage`, `onBodyDamageStateChange`, `update`,
// `resetSelfHealSupression` and the crippled effects `:65-141`) and
// reference/ea-BaseRenerateUpdate.cpp (`:72-146`). The same logic is in the
// community snapshots.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, health, on_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use oxide_hour_map::sides::{SidesInfo, SidesList};

// `BaseRegenHealthPercentPerSecond` is parsed as a percent: 5 is the
// field's 0.05, so a 100-health structure heals
// 3 * (100 * 0.05) / 30 = 0.5 a heal. A 5000 ms duration is 150 frames.
const OBJECTS: &str = "\
GameData
  UnitDamagedThreshold = 0.5
  UnitReallyDamagedThreshold = 0.2
  BaseRegenHealthPercentPerSecond = 5
  BaseRegenDelay = 5000
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Warehouse
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
  End
  Behavior = SupplyWarehouseCripplingBehavior ModuleTag_Crippling
    SelfHealSupression = 5000
    SelfHealDelay = 1000
    SelfHealAmount = 10
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object Regenerator
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BaseRegenerateUpdate ModuleTag_Regen
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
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
        base_regen_health_percent_per_second: data.global_data.base_regen_health_percent_per_second,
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
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn behavior_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    name: &[u8],
) -> usize {
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    list.objects[object]
        .modules
        .iter()
        .position(|module| match module.kind {
            ModuleKind::Behavior(i) => nuggets[i].name == name,
            ModuleKind::Helper(_) => false,
        })
        .unwrap_or_else(|| panic!("no {} module", String::from_utf8_lossy(name)))
}

fn next_call_frame(list: &ObjectList, object: usize, module: usize) -> u32 {
    list.objects[object].modules[module]
        .update
        .expect("an update module")
        .next_call_frame()
}

fn dock_crippled(list: &ObjectList, object: usize) -> bool {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Dock(dock) => Some(dock.dock_crippled),
            _ => None,
        })
        .expect("a dock")
}

/// `GameLogic::update` until `ctx.frame` is `target`, without running the
/// target frame itself.
fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, target: u32) {
    while ctx.frame < target {
        update_objects(list, ctx).unwrap();
    }
    assert_eq!(ctx.frame, target);
}

fn normal_damage(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn a_crippled_warehouse_suppresses_then_heals_on_its_delay() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let warehouse = spawn(list, ctx, b"Warehouse", team, [100.0, 100.0, 0.0]);
        let crippling = behavior_module(list, ctx, warehouse, b"SupplyWarehouseCripplingBehavior");
        // The constructor sleeps forever until the first damage.
        assert_eq!(
            next_call_frame(list, warehouse, crippling),
            UPDATE_SLEEP_FOREVER
        );
        assert!(!dock_crippled(list, warehouse));

        advance_to(list, ctx, 20);
        attempt_damage(list, ctx, warehouse, &normal_damage(90.0)).unwrap();
        assert_eq!(health(&list.objects[warehouse]), 10.0);
        // 10/100 is REALLY_DAMAGED: the dock is crippled, and the module
        // sleeps SelfHealSupression (150 frames) after the hit.
        assert!(dock_crippled(list, warehouse));
        assert_eq!(next_call_frame(list, warehouse, crippling), 170);

        // At 170 it heals exactly SelfHealAmount and next sleeps
        // SelfHealDelay (30 frames). 20/100 is still REALLY_DAMAGED.
        advance_to(list, ctx, 170);
        update_objects(list, ctx).unwrap();
        assert_eq!(health(&list.objects[warehouse]), 20.0);
        assert_eq!(next_call_frame(list, warehouse, crippling), 200);
        assert!(dock_crippled(list, warehouse));

        // At 200 30/100 is only DAMAGED, so the dock is no longer crippled.
        advance_to(list, ctx, 200);
        update_objects(list, ctx).unwrap();
        assert_eq!(health(&list.objects[warehouse]), 30.0);
        assert_eq!(next_call_frame(list, warehouse, crippling), 230);
        assert!(!dock_crippled(list, warehouse));

        // Heals at 230, 260, ... 410 take it to full health; that update
        // returns UPDATE_SLEEP_FOREVER.
        advance_to(list, ctx, 410);
        assert_eq!(health(&list.objects[warehouse]), 90.0);
        assert_eq!(next_call_frame(list, warehouse, crippling), 410);
        update_objects(list, ctx).unwrap();
        assert_eq!(health(&list.objects[warehouse]), 100.0);
        assert_eq!(
            next_call_frame(list, warehouse, crippling),
            UPDATE_SLEEP_FOREVER
        );
        assert!(!dock_crippled(list, warehouse));
    });
}

/// `HEAL_RATE * (max * percent) / LOGICFRAMES_PER_SECOND` is one multiply by
/// the folded constant `0.1f` in retail (`BaseRegenerateUpdate::update`,
/// 0x67d0e3-0x67d0eb): 100 health at 5% heals `(100 * 0.05f) * 0.1f`, which
/// takes 0.25 to exactly 0.75. Dividing three times the product by 30
/// rounds the amount one unit lower and gives 0x3F3FFFFF.
#[test]
fn a_regenerating_structure_heals_by_the_folded_tenth() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let structure = spawn(list, ctx, b"Regenerator", team, [100.0, 100.0, 0.0]);
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 20);
        attempt_damage(list, ctx, structure, &normal_damage(99.75)).unwrap();
        assert_eq!(health(&list.objects[structure]), 0.25);
        advance_to(list, ctx, 170);
        update_objects(list, ctx).unwrap();
        assert_eq!(health(&list.objects[structure]).to_bits(), 0x3F40_0000);
    });
}

#[test]
fn a_regenerating_structure_waits_the_base_regen_delay_and_heals() {
    with_game(|list, ctx, human| {
        // The INI's 5% is the field's 0.05, and 5000 ms is 150 frames.
        assert!((ctx.base_regen_health_percent_per_second - 0.05).abs() < 0.000_001);
        assert_eq!(ctx.body.base_regen_delay, 150);
        let team = ctx.players.players[human].default_team.unwrap();
        let structure = spawn(list, ctx, b"Regenerator", team, [100.0, 100.0, 0.0]);
        let regen = behavior_module(list, ctx, structure, b"BaseRegenerateUpdate");
        // The constructor wakes at once (frame 1) with regeneration on, and
        // its first update at full health sleeps forever.
        assert_eq!(next_call_frame(list, structure, regen), UPDATE_SLEEP_NONE);
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        assert_eq!(
            next_call_frame(list, structure, regen),
            UPDATE_SLEEP_FOREVER
        );

        advance_to(list, ctx, 20);
        attempt_damage(list, ctx, structure, &normal_damage(10.0)).unwrap();
        assert_eq!(health(&list.objects[structure]), 90.0);
        // Non-healing damage wakes it after BaseRegenDelay (150 frames).
        assert_eq!(next_call_frame(list, structure, regen), 170);

        // It heals 3 * (100 * 0.05) / 30 = 0.5 and sleeps 3 frames.
        advance_to(list, ctx, 170);
        update_objects(list, ctx).unwrap();
        assert!((health(&list.objects[structure]) - 90.5).abs() < 0.0001);
        assert_eq!(next_call_frame(list, structure, regen), 173);

        // A DAMAGE_HEALING hit takes the onDamage branch that stops the
        // regeneration until it is damaged again. The body fans onDamage
        // out only for health-losing hits, so exercise the same callback
        // the real damage path calls.
        let healing = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "HEALING")
            .expect("the healing damage type");
        let heal = DamageInfo {
            damage_type: healing,
            death_type: 0,
            source: None,
            amount: 10.0,
            kill: false,
            status_type: 0,
        };
        on_damage(list, ctx, structure, &heal, 0.0).unwrap();
        assert_eq!(
            next_call_frame(list, structure, regen),
            UPDATE_SLEEP_FOREVER
        );

        advance_to(list, ctx, 173);
        update_objects(list, ctx).unwrap();
        assert!((health(&list.objects[structure]) - 90.5).abs() < 0.0001);
        assert_eq!(
            next_call_frame(list, structure, regen),
            UPDATE_SLEEP_FOREVER
        );
    });
}
