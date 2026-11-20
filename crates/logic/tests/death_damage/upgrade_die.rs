// `UpgradeDie::onDie`: with an applicable death, the object that produced
// this one loses the named object upgrade. The upgrade's effects stay; its
// module may run again. Kills go through `attemptDamage` and the real
// `Object::onDie` dispatch.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{self, attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::{on_build_complete, template_mask, UpgradeMask};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Armor
  Type = OBJECT
End
Object ArmorLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Armor
  End
  Behavior = MaxHealthUpgrade ModuleTag_Health
    TriggeredBy = Upgrade_Armor
    AddMaxHealth = 50
    ChangeType = ADD_CURRENT_HEALTH_TOO
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object Scout
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = UpgradeDie ModuleTag_Remove
    UpgradeToRemove = Upgrade_Armor
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object BurnedScout
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = UpgradeDie ModuleTag_Remove
    DeathTypes = NONE +BURNED
    UpgradeToRemove = Upgrade_Armor
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object NotUpgradeScout
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = UpgradeDie ModuleTag_Remove
    UpgradeToRemove = NotAnUpgrade
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object DoubleScout
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = UpgradeDie ModuleTag_RemoveFirst
    UpgradeToRemove = Upgrade_Armor
  End
  Behavior = UpgradeDie ModuleTag_RemoveSecond
    UpgradeToRemove = Upgrade_Armor
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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
        frame: 2,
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

fn upgrade_mask(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> UpgradeMask {
    template_mask(ctx.upgrades.find(name, ctx.name_keys).expect("an upgrade"))
}

fn upgrade_executed(list: &ObjectList, object: usize) -> bool {
    let modules: Vec<_> = list.objects[object]
        .modules
        .iter()
        .filter_map(|module| module.upgrade.as_ref())
        .collect();
    assert_eq!(modules.len(), 1, "the template's one upgrade module");
    modules[0].executed
}

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|name| *name == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn a_normal_death_removes_the_producers_upgrade_but_keeps_its_effects() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let producer = spawn(list, ctx, b"ArmorLab", team);
        let mask = upgrade_mask(ctx, b"Upgrade_Armor");
        assert_eq!(
            (
                body::health(&list.objects[producer]),
                body::max_health(&list.objects[producer])
            ),
            (100.0, 100.0)
        );
        assert_eq!(list.objects[producer].upgrades_completed & mask, 0);

        // `GrantUpgradeCreate` completes the object upgrade on the lab,
        // whose `MaxHealthUpgrade` then executes.
        on_build_complete(list, producer, ctx).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, mask);
        assert!(upgrade_executed(list, producer));
        assert_eq!(
            (
                body::health(&list.objects[producer]),
                body::max_health(&list.objects[producer])
            ),
            (150.0, 150.0)
        );

        let scout = spawn(list, ctx, b"Scout", team);
        list.objects[scout].producer = list.objects[producer].id;
        attempt_damage(list, ctx, scout, &lethal("NORMAL")).unwrap();

        // The object bit and the executed upgrade mux go; the added maximum
        // and current health stay, as `Object::removeUpgrade` only resets
        // the upgrade for a possible re-run.
        assert_eq!(list.objects[producer].upgrades_completed & mask, 0);
        assert!(!upgrade_executed(list, producer));
        assert_eq!(
            (
                body::health(&list.objects[producer]),
                body::max_health(&list.objects[producer])
            ),
            (150.0, 150.0)
        );
    });
}

#[test]
fn a_death_the_mux_rejects_leaves_the_producer_alone() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let producer = spawn(list, ctx, b"ArmorLab", team);
        let mask = upgrade_mask(ctx, b"Upgrade_Armor");
        on_build_complete(list, producer, ctx).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, mask);
        assert!(upgrade_executed(list, producer));

        let not_burned = spawn(list, ctx, b"BurnedScout", team);
        list.objects[not_burned].producer = list.objects[producer].id;
        attempt_damage(list, ctx, not_burned, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, mask);
        assert!(upgrade_executed(list, producer));

        // The same module applies to a burned death.
        let burned = spawn(list, ctx, b"BurnedScout", team);
        list.objects[burned].producer = list.objects[producer].id;
        attempt_damage(list, ctx, burned, &lethal("BURNED")).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, 0);
        assert!(!upgrade_executed(list, producer));
    });
}

#[test]
fn missing_producer_upgrade_or_name_is_a_no_op() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let producer = spawn(list, ctx, b"ArmorLab", team);
        let mask = upgrade_mask(ctx, b"Upgrade_Armor");
        on_build_complete(list, producer, ctx).unwrap();

        // No producer at all.
        let no_producer = spawn(list, ctx, b"Scout", team);
        attempt_damage(list, ctx, no_producer, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, mask);
        assert!(upgrade_executed(list, producer));

        // A producer ID that no object in the list has.
        let gone = list.allocate_object_id();
        let missing = spawn(list, ctx, b"Scout", team);
        list.objects[missing].producer = gone;
        attempt_damage(list, ctx, missing, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, mask);
        assert!(upgrade_executed(list, producer));

        // `UpgradeToRemove` naming something that is not an upgrade.
        let not_upgrade = spawn(list, ctx, b"NotUpgradeScout", team);
        list.objects[not_upgrade].producer = list.objects[producer].id;
        attempt_damage(list, ctx, not_upgrade, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, mask);
        assert!(upgrade_executed(list, producer));

        // A producer that does not have the upgrade: retail's debug
        // assertion is not compiled in, so this is not an error.
        let bare = spawn(list, ctx, b"ArmorLab", team);
        let scout = spawn(list, ctx, b"Scout", team);
        list.objects[scout].producer = list.objects[bare].id;
        attempt_damage(list, ctx, scout, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[bare].upgrades_completed & mask, 0);
        assert!(!upgrade_executed(list, bare));
    });
}

#[test]
fn a_second_upgrade_die_module_sees_the_upgrade_already_gone() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let producer = spawn(list, ctx, b"ArmorLab", team);
        let mask = upgrade_mask(ctx, b"Upgrade_Armor");
        on_build_complete(list, producer, ctx).unwrap();

        let scout = spawn(list, ctx, b"DoubleScout", team);
        list.objects[scout].producer = list.objects[producer].id;

        // `Object::onDie` runs both modules in order; the second finds the
        // upgrade already gone and must not turn that into an error.
        attempt_damage(list, ctx, scout, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[producer].upgrades_completed & mask, 0);
        assert!(!upgrade_executed(list, producer));
    });
}
