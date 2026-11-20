// `DemoTrapUpdate::detonate`: a proximity trigger, a trigger in the
// detonation weapon slot and a dead trap that detonates when killed all
// fire the detonation weapon and kill the trap, rather than stopping by
// name.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, max_health, BodyGlobals, DamageInfo};
use iron_dunes_logic::contain::relationship;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::process_destroy_list;
use iron_dunes_logic::frame::update_sleepy_modules;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Gun
End
Weapon Blast
  ProjectileObject = TrapShell
End
Object TrapShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object Trap
  WeaponSet
    Weapon = PRIMARY Gun
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY Gun
    Weapon = SECONDARY Gun
    Weapon = TERTIARY Gun
  End
  Behavior = DemoTrapUpdate ModuleTag_Trap
    DefaultProximityMode = Yes
    DetonationWeaponSlot = PRIMARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = TERTIARY
    TriggerDetonationRange = 40.0
    ScanRate = 0
    DetonationWeapon = Blast
    DetonateWhenKilled = Yes
    AutoDetonationWithFriendsInvolved = Yes
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Enemy
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    // A flat map, so the partition has cells to find objects in.
    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![0; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    list.partition.init(&data.global_data, Some(&terrain));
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
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn trap_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::DemoTrap(_)))
        .expect("a DemoTrapUpdate")
}

fn trap_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::demo_trap::DemoTrap {
    let module = trap_module(list, object);
    let ModuleState::DemoTrap(state) = &list.objects[object].modules[module].state else {
        unreachable!("a DemoTrapUpdate")
    };
    state
}

/// The trap's temporary weapon's projectile, if it fired.
fn shell(list: &ObjectList, ctx: &NewObjectContext<'_>, trap_id: u32) -> Option<usize> {
    let shell = template(ctx, b"TrapShell");
    list.objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == shell && o.producer == trap_id)
}

/// `Object::kill`, without the frame's destroy list processing.
fn kill(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

/// Modules wake on frame 1 after registration.
fn update_modules(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> std::io::Result<()> {
    ctx.frame = 1;
    update_sleepy_modules(list, ctx)
}

#[test]
fn an_enemy_in_range_fires_the_detonation_weapon_and_kills_the_trap() {
    with_game(|list, ctx, human, computer| {
        ctx.players.players[human]
            .relations
            .insert(computer, Relationship::Enemies);
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let trap = spawn(list, ctx, b"Trap", human_team, [100.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, b"Enemy", computer_team, [120.0, 100.0, 0.0]);
        assert_eq!(relationship(list, ctx, trap, enemy), Relationship::Enemies);
        let trap_id = list.objects[trap].id;

        // `iterateObjectsInRange` reads the partition's cells, which the
        // enemy made this frame is not in until `PartitionManager::update`
        // (f2 at frame 11675: a trap one frame early on new cluster mines).
        update_modules(list, ctx).unwrap();
        assert!(!trap_state(list, trap).detonated);
        assert!(!list.objects[trap].effectively_dead);

        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ctx.frame = 2;
        update_sleepy_modules(list, ctx).unwrap();

        assert!(trap_state(list, trap).detonated);
        assert!(list.objects[trap].effectively_dead);
        let shell = shell(list, ctx, trap_id).expect("the detonation weapon's projectile");
        assert_eq!(list.objects[shell].position, [100.0, 100.0, 0.0]);
        assert_eq!(list.objects[shell].producer, trap_id);

        process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[trap].id, INVALID_ID);
        assert!(list.find(trap_id).is_none());
    });
}

#[test]
fn a_trigger_in_the_detonation_weapon_slot_fires_and_kills_the_trap() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let trap = spawn(list, ctx, b"Trap", team, [100.0, 100.0, 0.0]);
        let trap_id = list.objects[trap].id;
        // An external command switches the current weapon to the
        // detonation slot, PRIMARY; `update` reads the slot from the
        // object's live weapon set.
        list.objects[trap].weapon_set.current = 0;

        update_modules(list, ctx).unwrap();

        assert!(trap_state(list, trap).detonated);
        assert!(list.objects[trap].effectively_dead);
        assert!(shell(list, ctx, trap_id).is_some());
    });
}

#[test]
fn a_dead_trap_detonates_when_killed_without_an_unsupported_error() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let trap = spawn(list, ctx, b"Trap", team, [100.0, 100.0, 0.0]);
        let trap_id = list.objects[trap].id;
        kill(list, ctx, trap);
        assert!(list.objects[trap].effectively_dead);
        assert!(list.objects_to_destroy.contains(&trap));

        let result = update_modules(list, ctx);
        assert!(result.is_ok(), "{}", result.unwrap_err());

        assert!(trap_state(list, trap).detonated);
        assert!(shell(list, ctx, trap_id).is_some());

        process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[trap].id, INVALID_ID);
    });
}

#[test]
fn a_trap_being_built_or_sold_does_not_detonate() {
    for status in [status_bit("UNDER_CONSTRUCTION"), status_bit("SOLD")] {
        with_game(|list, ctx, human, computer| {
            ctx.players.players[human]
                .relations
                .insert(computer, Relationship::Enemies);
            let human_team = ctx.players.players[human].default_team.unwrap();
            let computer_team = ctx.players.players[computer].default_team.unwrap();
            let trap =
                new_object(list, ctx, template(ctx, b"Trap"), Some(human_team), status).unwrap();
            set_position(list, ctx, trap, [100.0, 100.0, 0.0]).unwrap();
            let trap_id = list.objects[trap].id;
            spawn(list, ctx, b"Enemy", computer_team, [120.0, 100.0, 0.0]);

            update_modules(list, ctx).unwrap();

            assert!(!trap_state(list, trap).detonated);
            assert!(!list.objects[trap].effectively_dead);
            assert!(shell(list, ctx, trap_id).is_none());
        });
    }
}
