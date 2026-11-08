// Regression for retail `InactiveBody::attemptDamage`: healing arriving
// through the damage entry point is handed to `attemptHealing`, which has no
// health to raise, so it is swallowed without a health change or a module
// callback. Unresistable damage still runs the die modules, once
// (`m_dieCalled`), and no damage or damage FX is dealt.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, health, max_health, BodyGlobals, DamageInfo};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::poison::PoisonedState;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::UPDATE_SLEEP_NONE;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
GameData
  BaseRegenHealthPercentPerSecond = 5
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
ObjectCreationList OCL_Remains
  CreateObject
    ObjectNames = Remains
    Count = 1
  End
End
Object Remains
  KindOf = INERT
End
Object InactiveRelic
  KindOf = SHRUBBERY
  Body = InactiveBody ModuleTag_Body
  End
  Behavior = PoisonedBehavior ModuleTag_Poison
    PoisonDamageInterval = 100
    PoisonDuration = 500
  End
  Behavior = BaseRegenerateUpdate ModuleTag_Regen
  End
  Behavior = CreateObjectDie ModuleTag_Death
    CreationList = OCL_Remains
  End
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
    let team = players.players[1].default_team.expect("a team");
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
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn damage(kind: &str, amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == kind)
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

fn remains(list: &ObjectList, ctx: &NewObjectContext<'_>) -> usize {
    let template = ctx.things.find_index(b"Remains").expect("a template");
    list.objects
        .iter()
        .filter(|o| o.id != INVALID_ID && o.template == template)
        .count()
}

fn die_called(list: &ObjectList, object: usize) -> bool {
    let body = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[body].state {
        ModuleState::InactiveBody { die_called } => *die_called,
        _ => panic!("an inactive body"),
    }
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

#[test]
fn healing_an_inactive_body_changes_no_health_and_runs_no_modules() {
    with_game(|list, ctx, team| {
        let relic = spawn(list, ctx, b"InactiveRelic", team);
        let poison = list.objects[relic]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Poisoned(_)))
            .expect("a PoisonedBehavior");
        // A dose already running, as a poisoned body would have: healing a
        // real body clears it through `onHealing`, and a damage hit would
        // reach `onDamage`; neither may hear of an inactive body's healing.
        let dose = PoisonedState {
            damage_frame: 10,
            overall_stop_frame: 500,
            damage_amount: 3.0,
            death_type: DEATH_NAMES
                .iter()
                .position(|n| *n == "POISONED")
                .expect("a death type"),
        };
        list.objects[relic].modules[poison].state = ModuleState::Poisoned(dose);
        // With base regeneration on, the constructor wakes the regenerator
        // at once. A `DAMAGE_HEALING` hit reaching its `onDamage` would put
        // it to sleep forever (`reference/ea-BaseRenerateUpdate.cpp:95-106`),
        // so its schedule also shows whether any damage module heard of the
        // inactive body's healing.
        assert!(ctx.base_regen_health_percent_per_second > 0.0);
        let regen = behavior_module(list, ctx, relic, b"BaseRegenerateUpdate");
        let regen_frame = next_call_frame(list, relic, regen);
        assert_eq!(regen_frame, UPDATE_SLEEP_NONE);
        let before = remains(list, ctx);

        let result = attempt_damage(list, ctx, relic, &damage("HEALING", 50.0));

        assert!(result.is_ok());
        assert_eq!(health(&list.objects[relic]), 0.0);
        assert_eq!(max_health(&list.objects[relic]), 0.0);
        assert_eq!(remains(list, ctx), before);
        assert!(!die_called(list, relic));
        assert_eq!(
            list.objects[relic].modules[poison].state,
            ModuleState::Poisoned(dose)
        );
        assert_eq!(next_call_frame(list, relic, regen), regen_frame);
    });
}

#[test]
fn unresistable_damage_still_runs_an_inactive_bodys_die_modules_once() {
    with_game(|list, ctx, team| {
        let relic = spawn(list, ctx, b"InactiveRelic", team);
        let before = remains(list, ctx);

        attempt_damage(list, ctx, relic, &damage("UNRESISTABLE", 50.0)).unwrap();
        let after_first = remains(list, ctx);
        assert_eq!(after_first, before + 1);
        assert!(die_called(list, relic));

        attempt_damage(list, ctx, relic, &damage("UNRESISTABLE", 50.0)).unwrap();
        assert_eq!(remains(list, ctx), after_first);
        assert!(die_called(list, relic));
        assert_eq!(health(&list.objects[relic]), 0.0);
    });
}
