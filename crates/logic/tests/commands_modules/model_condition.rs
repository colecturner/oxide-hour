// `art::model_condition`: an object being sold keeps its damage, time and
// weather, weapon-set and module conditions; an under-construction object
// keeps those except the damage bit, which the body suppresses during
// buildup. Both gain the construction conditions the original drawable sets
// imperatively.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::module::MODEL_CONDITION_NAMES;
use oxide_hour_data::thing::WEAPON_SET_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::art::{model_condition, ArtLibrary};
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// A structure with an active body and the `TransitionDamageFX` a damaged
/// building carries. Its first `DAMAGED` slot names a bone, so the damage
/// path asks the art for a pristine bone position.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
FXList FX_Hit
End
Object Building
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransitionDamageFX ModuleTag_FX
    DamagedFXList1 = Bone:FirePoint RandomBone:Yes FXList:FX_Hit
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

fn with_game<F>(art: Option<&RefCell<ArtLibrary>>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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
        force_idle_frames: 0,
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
        art,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

/// The bit of a model condition in the table the original's flag names use.
fn bit(name: &str) -> u128 {
    1 << MODEL_CONDITION_NAMES
        .iter()
        .position(|n| *n == name)
        .unwrap_or_else(|| panic!("{name} is not a model condition"))
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, status: u128) -> usize {
    let template = ctx.things.find_index(b"Building").expect("a Building");
    new_object(list, ctx, template, None, status).expect("a new Building")
}

/// `ActiveBody::attemptDamage` through the real damage path; a structure's
/// `DAMAGED` threshold is half of its 100 hit points.
fn damage(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "EXPLOSION")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: 60.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

fn set_weapon_set(list: &mut ObjectList, object: usize, name: &str) {
    let index = WEAPON_SET_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("a weapon set");
    list.objects[object].weapon_set_flags = 1 << index;
}

#[test]
fn construction_adds_the_scaffold_and_suppresses_damage() {
    with_game(None, |list, ctx| {
        let object = spawn(list, ctx, OBJECT_STATUS_UNDER_CONSTRUCTION);
        // `DozerAIUpdate` at its build site: part way through construction.
        // `ActiveBody::internalChangeHealth` does not apply visual damage
        // states while the object is under construction, so the body's
        // damage does not add `DAMAGED`.
        list.objects[object].construction_percent = 50.0;
        damage(list, ctx, object);
        assert_eq!(
            model_condition(list, ctx, object).unwrap(),
            bit("PARTIALLY_CONSTRUCTED") | bit("ACTIVELY_BEING_CONSTRUCTED")
        );
    });
}

#[test]
fn construction_awaits_at_zero_and_has_no_complete_condition() {
    with_game(None, |list, ctx| {
        // `DozerAIUpdate::construct` makes the site at 0 percent and sets
        // `AWAITING_CONSTRUCTION`; the dozer clears it only when it starts
        // building (`DozerAIUpdate::update`).
        let awaiting = spawn(list, ctx, OBJECT_STATUS_UNDER_CONSTRUCTION);
        list.objects[awaiting].construction_percent = 0.0;
        damage(list, ctx, awaiting);
        assert_eq!(
            model_condition(list, ctx, awaiting).unwrap(),
            bit("AWAITING_CONSTRUCTION")
        );

        // `BuildAssistant::buildObjectNow` makes an instant structure with
        // `UNDER_CONSTRUCTION` but leaves the default `CONSTRUCTION_COMPLETE`
        // percent and sets no construction model condition. The only
        // `CONSTRUCTION_COMPLETE` writer is `ProductionUpdate` on a producing
        // factory, whose condition its own `module_conditions` already holds.
        let instant = spawn(list, ctx, OBJECT_STATUS_UNDER_CONSTRUCTION);
        list.objects[instant].construction_percent = CONSTRUCTION_COMPLETE;
        damage(list, ctx, instant);
        let condition = model_condition(list, ctx, instant).unwrap();
        assert_eq!(condition, 0);
        assert_eq!(
            condition
                & (bit("AWAITING_CONSTRUCTION")
                    | bit("PARTIALLY_CONSTRUCTED")
                    | bit("ACTIVELY_BEING_CONSTRUCTED")
                    | bit("CONSTRUCTION_COMPLETE")
                    | bit("DAMAGED")),
            0
        );
    });
}

#[test]
fn sold_objects_keep_damage_and_completed_objects_are_unchanged() {
    with_game(None, |list, ctx| {
        // `BuildAssistant` after the sale crossed zero: `SOLD` replaces the
        // scaffold at the completed construction percent. Damage was part of
        // the drawable's condition before the sale and is kept.
        let sold = spawn(list, ctx, OBJECT_STATUS_SOLD);
        damage(list, ctx, sold);
        assert_eq!(
            model_condition(list, ctx, sold).unwrap(),
            bit("SOLD") | bit("DAMAGED")
        );
        // At exactly zero the sale has crossed the threshold.
        list.objects[sold].construction_percent = 0.0;
        assert_eq!(
            model_condition(list, ctx, sold).unwrap(),
            bit("SOLD") | bit("DAMAGED")
        );
        // `sellObject` starts at 99.9%, where the drawable shows the
        // scaffold and has not set `SOLD` yet; it still shows the damage.
        let selling = spawn(list, ctx, OBJECT_STATUS_SOLD);
        list.objects[selling].construction_percent = 99.9;
        damage(list, ctx, selling);
        assert_eq!(
            model_condition(list, ctx, selling).unwrap(),
            bit("PARTIALLY_CONSTRUCTED") | bit("ACTIVELY_BEING_CONSTRUCTED") | bit("DAMAGED")
        );
        // A completed unsold structure has exactly the condition it had
        // before this change: its body's damage and nothing construction's.
        let complete = spawn(list, ctx, 0);
        damage(list, ctx, complete);
        assert_eq!(
            model_condition(list, ctx, complete).unwrap(),
            bit("DAMAGED")
        );
    });
}

#[test]
fn a_weapon_set_is_additive_to_every_state() {
    with_game(None, |list, ctx| {
        let under_construction = spawn(list, ctx, OBJECT_STATUS_UNDER_CONSTRUCTION);
        list.objects[under_construction].construction_percent = 50.0;
        set_weapon_set(list, under_construction, "VETERAN");
        assert_eq!(
            model_condition(list, ctx, under_construction).unwrap(),
            bit("PARTIALLY_CONSTRUCTED")
                | bit("ACTIVELY_BEING_CONSTRUCTED")
                | bit("WEAPONSET_VETERAN")
        );

        let sold = spawn(list, ctx, OBJECT_STATUS_SOLD);
        set_weapon_set(list, sold, "VETERAN");
        assert_eq!(
            model_condition(list, ctx, sold).unwrap(),
            bit("SOLD") | bit("WEAPONSET_VETERAN")
        );

        let complete = spawn(list, ctx, 0);
        set_weapon_set(list, complete, "VETERAN");
        assert_eq!(
            model_condition(list, ctx, complete).unwrap(),
            bit("WEAPONSET_VETERAN")
        );
    });
}

#[test]
fn construction_keeps_time_weather_and_module_conditions() {
    with_game(None, |list, ctx| {
        let under_construction = spawn(list, ctx, OBJECT_STATUS_UNDER_CONSTRUCTION);
        list.objects[under_construction].construction_percent = 50.0;
        list.objects[under_construction].time_and_weather = bit("NIGHT");
        list.objects[under_construction].module_conditions = bit("DOOR_1_OPENING");
        assert_eq!(
            model_condition(list, ctx, under_construction).unwrap(),
            bit("PARTIALLY_CONSTRUCTED")
                | bit("ACTIVELY_BEING_CONSTRUCTED")
                | bit("NIGHT")
                | bit("DOOR_1_OPENING")
        );

        let sold = spawn(list, ctx, OBJECT_STATUS_SOLD);
        list.objects[sold].time_and_weather = bit("SNOW");
        list.objects[sold].module_conditions = bit("DOOR_1_OPENING");
        assert_eq!(
            model_condition(list, ctx, sold).unwrap(),
            bit("SOLD") | bit("SNOW") | bit("DOOR_1_OPENING")
        );
    });
}

#[test]
fn construction_damage_does_not_abort_with_an_art_library() {
    // The `TransitionDamageFX` slot asks `pristine_bone_transforms` for a
    // bone, which needs the drawable's condition. With an art library
    // present this used to stop by name for a building under construction
    // or being sold.
    let art = RefCell::new(ArtLibrary::empty());
    with_game(Some(&art), |list, ctx| {
        let building = spawn(list, ctx, OBJECT_STATUS_UNDER_CONSTRUCTION);
        list.objects[building].construction_percent = 50.0;
        damage(list, ctx, building);
        let condition = model_condition(list, ctx, building).unwrap();
        assert!(
            condition & (bit("PARTIALLY_CONSTRUCTED") | bit("ACTIVELY_BEING_CONSTRUCTED"))
                == bit("PARTIALLY_CONSTRUCTED") | bit("ACTIVELY_BEING_CONSTRUCTED")
        );
        assert_eq!(condition & bit("DAMAGED"), 0);

        let sold = spawn(list, ctx, OBJECT_STATUS_SOLD);
        damage(list, ctx, sold);
        assert_eq!(
            model_condition(list, ctx, sold).unwrap(),
            bit("SOLD") | bit("DAMAGED")
        );
    });
}
