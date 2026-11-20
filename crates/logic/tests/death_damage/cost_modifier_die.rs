// `CostModifierUpgrade::onDelete`: an executed tech refinery takes its
// production-cost change back from its controlling player as it is destroyed.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture::set_team;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io::ErrorKind;

/// `Percentage = -10%` through the retail percent scanner (a multiply by
/// `0.01f`, not a division by `100.0f`).
const VEHICLE_COST_CHANGE: f32 = -10.0 * 0.01;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_CostReduction
  Type = PLAYER
End
Upgrade Upgrade_Power
  Type = PLAYER
End
Object TechOilRefinery
  KindOf = STRUCTURE SELECTABLE IMMOBILE CAPTURABLE TECH_BUILDING CONSERVATIVE_BUILDING
  Body = ActiveBody ModuleTag_03
    MaxHealth = 2000.0
    InitialHealth = 2000.0
  End
  Behavior = GrantUpgradeCreate ModuleTag_04
    UpgradeToGrant = Upgrade_CostReduction
  End
  Behavior = CostModifierUpgrade ModuleTag_05
    TriggeredBy = Upgrade_CostReduction
    EffectKindOf = VEHICLE
    Percentage = -10%
  End
End
Object PowerPlant
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500.0
    InitialHealth = 500.0
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Power
  End
  Behavior = PowerPlantUpgrade ModuleTag_Power
    TriggeredBy = Upgrade_Power
  End
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn_under_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
) -> usize {
    new_object(
        list,
        ctx,
        template(ctx, name),
        Some(team),
        OBJECT_STATUS_UNDER_CONSTRUCTION,
    )
    .unwrap()
}

/// `Player::onStructureConstructionComplete`: the flag goes, then the create
/// module grants its player upgrade, which sweeps the upgrade modules.
fn build(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    list.objects[object].status &= !OBJECT_STATUS_UNDER_CONSTRUCTION;
    on_build_complete(list, object, ctx).unwrap();
}

fn kind_of_bit(name: &str) -> u128 {
    let index = KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a kind of");
    1 << index
}

fn upgrade_executed(list: &ObjectList, object: usize) -> bool {
    let upgrade_modules: Vec<_> = list.objects[object]
        .modules
        .iter()
        .filter_map(|module| module.upgrade.as_ref())
        .collect();
    assert_eq!(upgrade_modules.len(), 1, "the template's one upgrade");
    upgrade_modules[0].executed
}

#[test]
fn destroying_an_upgraded_refinery_removes_its_cost_change() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let refinery = spawn_under_construction(list, ctx, b"TechOilRefinery", team);
        build(list, ctx, refinery);

        assert!(upgrade_executed(list, refinery));
        let changes = &ctx.players.players[1].kind_of_production_cost_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].kind_of, changes[0].percent, changes[0].ref_count),
            (kind_of_bit("VEHICLE"), VEHICLE_COST_CHANGE, 1)
        );

        let result = destroy_object(list, ctx, refinery);
        assert!(
            !matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported),
            "CostModifierUpgrade::onDelete must be ported, got {result:?}"
        );
        result.unwrap();
        assert!(ctx.players.players[1]
            .kind_of_production_cost_changes
            .is_empty());
        assert!(!upgrade_executed(list, refinery));
    });
}

#[test]
fn destroying_the_same_refinery_again_leaves_an_unrelated_change() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let refinery = spawn_under_construction(list, ctx, b"TechOilRefinery", team);
        build(list, ctx, refinery);
        destroy_object(list, ctx, refinery).unwrap();

        let infantry = kind_of_bit("INFANTRY");
        ctx.players.players[1].add_kind_of_production_cost_change(infantry, -0.05);
        let before = ctx.players.players[1]
            .kind_of_production_cost_changes
            .clone();

        // A second destroy of the already-flagged object does nothing, and a
        // second removal of the absent change neither removes the unrelated
        // entry nor underflows a reference count.
        destroy_object(list, ctx, refinery).unwrap();
        assert_eq!(
            ctx.players.players[1].kind_of_production_cost_changes,
            before
        );
        ctx.players.players[1]
            .remove_kind_of_production_cost_change(kind_of_bit("VEHICLE"), VEHICLE_COST_CHANGE);
        assert_eq!(
            ctx.players.players[1].kind_of_production_cost_changes,
            before
        );
        assert_eq!(before.len(), 1);
        assert_eq!(
            (before[0].kind_of, before[0].percent, before[0].ref_count),
            (infantry, -0.05, 1)
        );
    });
}

#[test]
fn two_refineries_count_their_change_and_each_destruction_removes_one() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let first = spawn_under_construction(list, ctx, b"TechOilRefinery", team);
        let second = spawn_under_construction(list, ctx, b"TechOilRefinery", team);
        build(list, ctx, first);
        build(list, ctx, second);
        assert!(upgrade_executed(list, first));
        assert!(upgrade_executed(list, second));

        let changes = &ctx.players.players[1].kind_of_production_cost_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].kind_of, changes[0].percent, changes[0].ref_count),
            (kind_of_bit("VEHICLE"), VEHICLE_COST_CHANGE, 2)
        );

        destroy_object(list, ctx, first).unwrap();
        let changes = &ctx.players.players[1].kind_of_production_cost_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].kind_of, changes[0].percent, changes[0].ref_count),
            (kind_of_bit("VEHICLE"), VEHICLE_COST_CHANGE, 1)
        );

        destroy_object(list, ctx, second).unwrap();
        assert!(ctx.players.players[1]
            .kind_of_production_cost_changes
            .is_empty());
    });
}

#[test]
fn an_unbuilt_refinery_destroys_without_touching_the_cost_changes() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let infantry = kind_of_bit("INFANTRY");
        ctx.players.players[1].add_kind_of_production_cost_change(infantry, -0.05);
        let refinery = spawn_under_construction(list, ctx, b"TechOilRefinery", team);
        assert!(!upgrade_executed(list, refinery));

        destroy_object(list, ctx, refinery).unwrap();
        assert!(!upgrade_executed(list, refinery));
        let changes = &ctx.players.players[1].kind_of_production_cost_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].kind_of, changes[0].percent, changes[0].ref_count),
            (infantry, -0.05, 1)
        );
    });
}

#[test]
fn capture_moves_the_change_and_destruction_takes_it_from_the_new_owner() {
    with_game(|list, ctx| {
        let old_team = ctx.players.players[1].default_team.unwrap();
        let new_team = ctx.players.players[2].default_team.unwrap();
        let refinery = spawn_under_construction(list, ctx, b"TechOilRefinery", old_team);
        build(list, ctx, refinery);
        assert_eq!(
            ctx.players.players[1].kind_of_production_cost_changes.len(),
            1
        );

        set_team(list, ctx, refinery, new_team).unwrap();
        assert!(ctx.players.players[1]
            .kind_of_production_cost_changes
            .is_empty());
        let changes = &ctx.players.players[2].kind_of_production_cost_changes;
        assert_eq!(changes.len(), 1);
        assert_eq!(
            (changes[0].kind_of, changes[0].percent, changes[0].ref_count),
            (kind_of_bit("VEHICLE"), VEHICLE_COST_CHANGE, 1)
        );
        assert!(upgrade_executed(list, refinery));

        destroy_object(list, ctx, refinery).unwrap();
        assert!(ctx.players.players[2]
            .kind_of_production_cost_changes
            .is_empty());
        assert!(!upgrade_executed(list, refinery));
    });
}

#[test]
fn an_upgraded_power_plant_is_destroyed() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plant = spawn_under_construction(list, ctx, b"PowerPlant", team);
        build(list, ctx, plant);
        assert!(upgrade_executed(list, plant));

        // `PowerPlantUpgrade::onDelete` is ported (tests/structures_economy/structure_on_delete.rs
        // covers the energy it gives back).
        destroy_object(list, ctx, plant).unwrap();
    });
}
