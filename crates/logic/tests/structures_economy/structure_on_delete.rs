// `GameLogic::destroyObject`'s module `onDelete` work for structures and
// missiles: an executed `PowerPlantUpgrade` gives its `EnergyBonus` back,
// the empty `NeutronMissileUpdate` callback and the prison, propaganda and
// POW behaviours change nothing, and the cost and radar upgrades keep their
// existing cleanup. Values come from the retail 1.04 data:
// target/ini_dump/Data_INI_Object_factionbuilding.ini:4819-4820 and :4854.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage_shared, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::capture::set_team;
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_AmericaAdvancedControlRods
  Type = PLAYER
End
Upgrade Upgrade_Cost
  Type = PLAYER
End
Upgrade Upgrade_Radar
  Type = PLAYER
End
Object AmericaPowerPlant
  KindOf = STRUCTURE POWERED
  EnergyProduction = 5
  EnergyBonus = 5
  Body = StructureBody ModuleTag_Body
    MaxHealth = 800.0
    InitialHealth = 800.0
  End
  Behavior = PowerPlantUpgrade ModuleTag_07
    TriggeredBy = Upgrade_AmericaAdvancedControlRods
  End
End
Object ControlRods
  KindOf = STRUCTURE
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = GrantUpgradeCreate ModuleTag_01
    UpgradeToGrant = Upgrade_AmericaAdvancedControlRods
    ExemptStatus = UNDER_CONSTRUCTION
  End
End
Object NeutronMissile
  KindOf = PROJECTILE
  Behavior = NeutronMissileUpdate ModuleTag_01
  End
End
Object CruiseMissile
  KindOf = PROJECTILE
  Behavior = NeutronMissileUpdate ModuleTag_01
  End
End
Object TechOilRefinery
  KindOf = STRUCTURE
  Body = StructureBody ModuleTag_Body
    MaxHealth = 2000.0
    InitialHealth = 2000.0
  End
  Behavior = GrantUpgradeCreate ModuleTag_01
    UpgradeToGrant = Upgrade_Cost
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = CostModifierUpgrade ModuleTag_02
    TriggeredBy = Upgrade_Cost
    EffectKindOf = VEHICLE
    Percentage = -10%
  End
End
Object RadarBunker
  KindOf = STRUCTURE
  Body = StructureBody ModuleTag_Body
    MaxHealth = 500.0
    InitialHealth = 500.0
  End
  Behavior = GrantUpgradeCreate ModuleTag_01
    UpgradeToGrant = Upgrade_Radar
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = RadarUpgrade ModuleTag_02
    TriggeredBy = Upgrade_Radar
  End
End
Object HighlanderTree
  KindOf = IMMOBILE
  Body = HighlanderBody ModuleTag_Body
    MaxHealth = 50.0
    InitialHealth = 50.0
  End
End
Object TrailRemnant
  KindOf = NO_COLLIDE UNATTACKABLE IMMOBILE
  Body = ImmortalBody ModuleTag_Body
    MaxHealth = 50.0
    InitialHealth = 50.0
  End
End
Object PrisonProbe
  KindOf = STRUCTURE
  Behavior = FloatUpdate ModuleTag_01
  End
End
Object PropagandaProbe
  KindOf = STRUCTURE
  Behavior = FloatUpdate ModuleTag_01
  End
End
Object PowProbe
  KindOf = STRUCTURE
  Behavior = FloatUpdate ModuleTag_01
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
    // The INI registry has no `PrisonBehavior`, `PropagandaCenterBehavior`
    // or `POWTruckAIUpdate` module data (the port has no prison,
    // brainwashing or POW state), so the original names could not be
    // loaded. Rename a loaded no-op behaviour to each of them: the object
    // lifecycle and the destroy callback's name lookup are then real.
    for (template, name) in [
        (b"PrisonProbe".as_slice(), b"PrisonBehavior".as_slice()),
        (
            b"PropagandaProbe".as_slice(),
            b"PropagandaCenterBehavior".as_slice(),
        ),
        (b"PowProbe".as_slice(), b"POWTruckAIUpdate".as_slice()),
    ] {
        let index = data.things.find_index(template).expect("a probe template");
        data.things.templates[index].behavior_modules[0].name = name.to_vec();
    }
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

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap()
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

fn upgrade_executed(list: &ObjectList, object: usize) -> bool {
    let modules: Vec<_> = list.objects[object]
        .modules
        .iter()
        .filter_map(|module| module.upgrade.as_ref())
        .collect();
    assert_eq!(modules.len(), 1, "the template's one upgrade");
    modules[0].executed
}

#[test]
fn an_executed_power_plant_upgrade_removes_its_bonus_on_delete() {
    with_game(|list, ctx| {
        let player = 1;
        let team = ctx.players.players[player].default_team.unwrap();
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team);
        assert_eq!(ctx.players.players[player].energy_production, 5);
        assert!(!upgrade_executed(list, plant));

        // `Player::onStructureConstructionComplete` grants the player's
        // advanced control rods; the plant's upgrade module executes.
        let granter = spawn_under_construction(list, ctx, b"ControlRods", team);
        build(list, ctx, granter);
        assert!(upgrade_executed(list, plant));

        // `PowerPlantUpgrade::upgradeImplementation` calls
        // `Player::addPowerBonus` (`PowerPlantUpgrade.cpp:110-117` ->
        // `Energy::addPowerBonus`, `Energy.cpp:189-196`), which adds the
        // template's `EnergyBonus`.
        let bonus = ctx.things.templates[list.objects[plant].template].energy_bonus;
        assert_eq!(bonus, 5);
        assert_eq!(ctx.players.players[player].energy_production, 10);

        // `PowerPlantUpgrade::onDelete`: `removePowerBonus`, then clear the
        // executed flag. The base production stays until the object leaves
        // the destroy list.
        destroy_object(list, ctx, plant).unwrap();
        assert_eq!(ctx.players.players[player].energy_production, 5);
        assert!(!upgrade_executed(list, plant));

        process_destroy_list(list, ctx).unwrap();
        assert_eq!(ctx.players.players[player].energy_production, 0);
    });
}

// `PowerPlantUpgrade::onCapture`
// (reference/checkouts/ea/GeneralsMD/.../Upgrade/PowerPlantUpgrade.cpp:78-106):
// an executed upgrade moves its `EnergyBonus` from the old owner to the new
// one along with the ordinary production. The e6-demo-2v2 replay's capture
// of an upgraded laser power plant at frame 21759 moves 16 power in retail.
#[test]
fn capturing_an_upgraded_power_plant_moves_its_bonus_too() {
    with_game(|list, ctx| {
        let (old, new) = (1, 2);
        let old_team = ctx.players.players[old].default_team.unwrap();
        let new_team = ctx.players.players[new].default_team.unwrap();
        let plant = spawn(list, ctx, b"AmericaPowerPlant", old_team);
        let granter = spawn_under_construction(list, ctx, b"ControlRods", old_team);
        build(list, ctx, granter);
        assert!(upgrade_executed(list, plant));
        assert_eq!(ctx.players.players[old].energy_production, 10);
        assert_eq!(ctx.players.players[new].energy_production, 0);

        set_team(list, ctx, plant, new_team).unwrap();
        assert_eq!(ctx.players.players[old].energy_production, 0);
        assert_eq!(ctx.players.players[new].energy_production, 10);
        assert!(upgrade_executed(list, plant));

        // Deleting it afterwards takes the bonus from the new owner.
        destroy_object(list, ctx, plant).unwrap();
        assert_eq!(ctx.players.players[new].energy_production, 5);
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(ctx.players.players[new].energy_production, 0);
    });
}

// A disabled plant keeps its bonus where it is, as its ordinary production
// does (`friend_adjustPowerForPlayer`).
#[test]
fn capturing_a_disabled_upgraded_power_plant_moves_no_power() {
    with_game(|list, ctx| {
        let (old, new) = (1, 2);
        let old_team = ctx.players.players[old].default_team.unwrap();
        let new_team = ctx.players.players[new].default_team.unwrap();
        let plant = spawn(list, ctx, b"AmericaPowerPlant", old_team);
        let granter = spawn_under_construction(list, ctx, b"ControlRods", old_team);
        build(list, ctx, granter);
        list.objects[plant].disabled_mask = 1;
        set_team(list, ctx, plant, new_team).unwrap();
        assert_eq!(ctx.players.players[old].energy_production, 10);
        assert_eq!(ctx.players.players[new].energy_production, 0);
        assert!(upgrade_executed(list, plant));
    });
}

// `HighlanderBody::attemptDamage` writes its one-hit-point bound into the
// caller's damage info, which a particle cannon pulse hands to every object
// in range in turn (retail d5-infantry-2v2-island frame 22746: a palm tree
// at one hit point leaves nothing of the pulse for the remnants after it).
#[test]
fn a_highlander_body_binds_a_shared_damage_info_for_later_victims() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let tree = spawn(list, ctx, b"HighlanderTree", team);
        let remnant = spawn(list, ctx, b"TrailRemnant", team);
        let beam = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "PARTICLE_BEAM")
            .unwrap();
        let pulse = || DamageInfo {
            damage_type: beam,
            death_type: 0,
            source: None,
            amount: 100.0,
            kill: false,
            status_type: 0,
        };

        // 50 health binds the pulse to 49: the tree keeps one hit point and
        // the remnant takes the 49 its immortal body leaves at one.
        let mut info = pulse();
        attempt_damage_shared(list, ctx, tree, &mut info).unwrap();
        assert_eq!(info.amount, 49.0);
        assert_eq!(health(&list.objects[tree]), 1.0);
        attempt_damage_shared(list, ctx, remnant, &mut info).unwrap();
        assert_eq!(info.amount, 49.0);
        assert_eq!(health(&list.objects[remnant]), 1.0);

        // At one hit point the tree binds the next pulse to nothing, so a
        // fresh remnant after it is left alone.
        let fresh = spawn(list, ctx, b"TrailRemnant", team);
        let mut info = pulse();
        attempt_damage_shared(list, ctx, tree, &mut info).unwrap();
        assert_eq!(info.amount, 0.0);
        attempt_damage_shared(list, ctx, fresh, &mut info).unwrap();
        assert_eq!(health(&list.objects[fresh]), 50.0);
    });
}

#[test]
fn an_unupgraded_power_plant_destroys_cleanly() {
    with_game(|list, ctx| {
        let player = 1;
        let team = ctx.players.players[player].default_team.unwrap();
        let plant = spawn(list, ctx, b"AmericaPowerPlant", team);
        assert_eq!(ctx.players.players[player].energy_production, 5);
        assert!(!upgrade_executed(list, plant));

        // The unupgraded early return removes no bonus.
        destroy_object(list, ctx, plant).unwrap();
        assert_eq!(ctx.players.players[player].energy_production, 5);
        assert!(!upgrade_executed(list, plant));

        // Only the ordinary `becomingTeamMember` production leaves here.
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(ctx.players.players[player].energy_production, 0);
    });
}

#[test]
fn neutron_missiles_delete_with_an_empty_callback() {
    with_game(|list, ctx| {
        let player = 1;
        let team = ctx.players.players[player].default_team.unwrap();
        for name in [b"NeutronMissile".as_slice(), b"CruiseMissile".as_slice()] {
            let missile = spawn(list, ctx, name, team);
            let production = ctx.players.players[player].energy_production;
            destroy_object(list, ctx, missile).unwrap();
            assert_eq!(ctx.players.players[player].energy_production, production);
        }
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(ctx.players.players[player].energy_production, 0);
    });
}

#[test]
fn the_remaining_on_delete_names_are_no_ops_and_upgrade_cleanup_still_runs() {
    with_game(|list, ctx| {
        let player = 1;
        let team = ctx.players.players[player].default_team.unwrap();

        // `PrisonBehavior::onDelete` and `PropagandaCenterBehavior::onDelete`
        // only destroy their `OpenContain` riders (the generic rider path,
        // with no riders here) and client visuals / brainwashing the port
        // does not model. `POWTruckAIUpdate::onDelete` is empty.
        for name in [
            b"PrisonProbe".as_slice(),
            b"PropagandaProbe".as_slice(),
            b"PowProbe".as_slice(),
        ] {
            let probe = spawn(list, ctx, name, team);
            destroy_object(list, ctx, probe).unwrap();
        }

        // An executed `CostModifierUpgrade` still gives its production-cost
        // change back.
        let refinery = spawn_under_construction(list, ctx, b"TechOilRefinery", team);
        build(list, ctx, refinery);
        assert!(upgrade_executed(list, refinery));
        assert_eq!(
            ctx.players.players[player]
                .kind_of_production_cost_changes
                .len(),
            1
        );
        destroy_object(list, ctx, refinery).unwrap();
        assert!(ctx.players.players[player]
            .kind_of_production_cost_changes
            .is_empty());
        assert!(!upgrade_executed(list, refinery));

        // An upgraded `RadarUpgrade` still gives the radar back and clears
        // its executed flag.
        let bunker = spawn_under_construction(list, ctx, b"RadarBunker", team);
        build(list, ctx, bunker);
        assert!(upgrade_executed(list, bunker));
        assert_eq!(ctx.players.players[player].radar_count, 1);
        destroy_object(list, ctx, bunker).unwrap();
        assert_eq!(ctx.players.players[player].radar_count, 0);
        assert!(!upgrade_executed(list, bunker));
    });
}
