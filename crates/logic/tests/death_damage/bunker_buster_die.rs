// `BunkerBusterBehavior::onDie` and `bustTheBunker`: an upgraded buster
// empties its AI's current victim when that victim is a bustable garrison,
// cave or tunnel, damaging each rider with the occupant weapon's own types
// at 100 (or killing them when no weapon is named), then fires the shockwave
// weapon where the victim is.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_logic::weapon::WeaponStatus;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Upgrade Upgrade_Bunker
  Type = PLAYER
End
Weapon OccupantWeapon
  AttackRange = 1000.0
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = BURNED
  WeaponSpeed = 99999.0
End
Weapon ShockwaveWeapon
  AttackRange = 1000.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 20.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ENEMIES
End
ObjectCreationList OCL_BurnedMarker
  CreateObject
    ObjectNames = BurnedMarker
  End
End
Object Buster
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BunkerBusterBehavior ModuleTag_Buster
    UpgradeRequired = Upgrade_Bunker
    OccupantDamageWeaponTemplate = OccupantWeapon
    ShockwaveWeaponTemplate = ShockwaveWeapon
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
FXList FX_Crash
End
Object BusterCrash
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BunkerBusterBehavior ModuleTag_Buster
    CrashThroughBunkerFX = FX_Crash
    CrashThroughBunkerFXFrequency = 133
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object BusterOccupantOnly
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BunkerBusterBehavior ModuleTag_Buster
    OccupantDamageWeaponTemplate = OccupantWeapon
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object BusterKillAll
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BunkerBusterBehavior ModuleTag_Buster
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object BusterShockwaveOnly
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BunkerBusterBehavior ModuleTag_Buster
    ShockwaveWeaponTemplate = ShockwaveWeapon
    DetonationFX = FX_Crash
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object UpgradeLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Bunker
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object Garrison
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Tunnel
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Cave
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = CaveContain ModuleTag_Contain
    CaveIndex = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Transport
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Rider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 150
    InitialHealth = 150
  End
  Behavior = CreateObjectDie ModuleTag_Die
    DeathTypes = NONE +BURNED
    CreationList = OCL_BurnedMarker
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object FragileRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CreateObjectDie ModuleTag_Die
    DeathTypes = NONE +BURNED
    CreationList = OCL_BurnedMarker
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HighlanderRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = HighlanderBody ModuleTag_Body
    MaxHealth = 150
    InitialHealth = 30
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object BurnedMarker
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Weapon DelayedShockwaveWeapon
  AttackRange = 1000.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 20.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  RadiusDamageAffects = ENEMIES
  DelayBetweenShots = 300
End
Weapon BatteryGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100
  ClipSize = 3
  ClipReloadTime = 2000
End
Object BusterDelayed
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = BunkerBusterBehavior ModuleTag_Buster
    ShockwaveWeaponTemplate = DelayedShockwaveWeapon
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object SharedBattery
  KindOf = STRUCTURE IMMOBILE
  WeaponSet
    Conditions = None
    ShareWeaponReloadTime = Yes
    Weapon = PRIMARY BatteryGun
    Weapon = SECONDARY BatteryGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000
    InitialHealth = 100000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object OwnBattery
  KindOf = STRUCTURE IMMOBILE
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BatteryGun
    Weapon = SECONDARY BatteryGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000
    InitialHealth = 100000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Witness
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    data.global_data.partition_cell_size = 20.0;
    let height_map = WorldHeightMap {
        width: 101,
        height: 101,
        data: vec![0; 101 * 101],
        boundaries: vec![(100, 100)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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

/// Two real frame-loop updates: the first advances to frame 1, the second
/// wakes the modules a fresh object schedules for frame 1, including
/// `BunkerBusterBehavior`.
fn run_frames(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// The first awake frame of a fresh object, where `AIIdleState::onEnter`'s
/// `m_inited` makes `doInitIdleState` run once and clear the current victim
/// (`reference/ea-AIStates.cpp:1335-1342,1386`). A victim a test wants the
/// behavior module to keep must be set after this.
fn run_idle_init(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|name| *name == "UNRESISTABLE")
            .expect("a damage type"),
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

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn set_current_victim(list: &mut ObjectList, object: usize, victim: usize) {
    let id = list.objects[victim].id;
    let ai = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(state) => Some(state),
            _ => None,
        })
        .expect("an AI module");
    ai.current_victim = id;
}

fn garrison_riders(list: &ObjectList, building: usize) -> Vec<usize> {
    list.objects[building]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
        .expect("a garrison")
}

fn transport_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(state) => Some(state.contained.clone()),
            _ => None,
        })
        .expect("a transport")
}

fn tunnel_riders(ctx: &NewObjectContext<'_>, player: usize) -> Vec<usize> {
    ctx.players.players[player]
        .tunnel_system
        .as_ref()
        .map_or(Vec::new(), |tunnels| tunnels.contained.clone())
}

fn contain_in_garrison(list: &mut ObjectList, building: usize, riders: &[usize]) {
    let module = list.objects[building]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison");
    for &rider in riders {
        if let ModuleState::Garrison(state) = &mut list.objects[building].modules[module].state {
            state.contain.contained.push(rider);
        }
        list.set_contained_by(rider, Some(building));
    }
}

fn contain_in_transport(list: &mut ObjectList, container: usize, riders: &[usize]) {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport");
    for &rider in riders {
        if let ModuleState::Transport(state) = &mut list.objects[container].modules[module].state {
            state.contained.push(rider);
        }
        list.set_contained_by(rider, Some(container));
    }
}

fn contain_in_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    tunnel: usize,
    rider: usize,
) {
    list.set_contained_by(rider, Some(tunnel));
    ctx.players.players[player]
        .tunnel_system
        .as_mut()
        .expect("a tunnel system")
        .contained
        .push(rider);
}

fn contain_in_cave(list: &mut ObjectList, cave: usize, rider: usize) {
    let index = list.objects[cave]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Cave(state) => Some(state.cave_index),
            _ => None,
        })
        .expect("a cave");
    let index = usize::try_from(index).expect("a cave index");
    list.set_contained_by(rider, Some(cave));
    list.cave_trackers[index]
        .as_mut()
        .expect("a cave tracker")
        .contained
        .push(rider);
}

fn last_damage_type(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ActiveBody(body) => Some(body.last_damage_type),
            _ => None,
        })
        .expect("an active body")
}

fn made_of_template(
    ctx: &NewObjectContext<'_>,
    list: &ObjectList,
    from: usize,
    name: &[u8],
) -> Option<usize> {
    (from..list.objects.len())
        .find(|&object| ctx.things.templates[list.objects[object].template].name == name)
}

#[test]
fn an_occupied_garrison_takes_the_occupant_weapons_types_at_100() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(
            list,
            ctx,
            b"BusterOccupantOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let garrison = spawn(list, ctx, b"Garrison", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        let fragile = spawn(
            list,
            ctx,
            b"FragileRider",
            computer_team,
            [151.0, 100.0, 0.0],
        );
        contain_in_garrison(list, garrison, &[rider, fragile]);
        let before = list.objects.len();
        // The first AI update runs the idle init and clears the victim
        // (`reference/ea-AIStates.cpp:1335-1342,1386`); set it afterwards so
        // BunkerBusterBehavior::update records it.
        run_idle_init(list, ctx);
        set_current_victim(list, buster, garrison);
        run_frames(list, ctx);

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        // The riders left the garrison, and the weapon's own damage type and
        // 100 damage were applied, not its PrimaryDamage of 0.
        assert!(garrison_riders(list, garrison).is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(health(&list.objects[rider]), 50.0);
        assert_eq!(last_damage_type(list, rider), damage_type("EXPLOSION"));
        // Its own death type (BURNED) ran the rider's CreateObjectDie.
        assert!(list.objects[fragile].effectively_dead);
        assert_eq!(list.objects.len(), before + 1);
        let marker = made_of_template(ctx, list, before, b"BurnedMarker")
            .expect("the BURNED death's marker");
        assert!(!list.objects[marker].effectively_dead);
        // The victim's body is not itself a bustable contain.
        assert_eq!(health(&list.objects[garrison]), 200.0);
        assert!(!list.objects[garrison].effectively_dead);
    });
}

// `harmAndForceExitAllContained` hands every rider the buster's one damage
// info (retail OpenContain 0x65d7f3), so a highlander rider at 30 health,
// which binds the 100 to 29, leaves only 29 for the riders after it.
#[test]
fn a_highlander_rider_binds_the_busters_damage_for_the_riders_after_it() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(
            list,
            ctx,
            b"BusterOccupantOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let garrison = spawn(list, ctx, b"Garrison", computer_team, [150.0, 100.0, 0.0]);
        let highlander = spawn(
            list,
            ctx,
            b"HighlanderRider",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rider", computer_team, [151.0, 100.0, 0.0]);
        contain_in_garrison(list, garrison, &[highlander, rider]);
        run_idle_init(list, ctx);
        set_current_victim(list, buster, garrison);
        run_frames(list, ctx);

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        assert!(garrison_riders(list, garrison).is_empty());
        assert_eq!(health(&list.objects[highlander]), 1.0);
        assert_eq!(health(&list.objects[rider]), 150.0 - 29.0);
    });
}

#[test]
fn a_bunker_buster_updates_through_the_frame_loop_before_it_dies() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(
            list,
            ctx,
            b"BusterOccupantOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let garrison = spawn(list, ctx, b"Garrison", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_garrison(list, garrison, &[rider]);

        // The object's update modules wake on frame 1; the second frame runs
        // the AI idle init, which clears the current victim
        // (`reference/ea-AIStates.cpp:1335-1342,1386`). The next frame's
        // BunkerBusterBehavior::update, which must not be Unsupported,
        // records the victim set after the init.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(ctx.frame, 2);
        set_current_victim(list, buster, garrison);
        update_objects(list, ctx).unwrap();

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();
        assert!(garrison_riders(list, garrison).is_empty());
        assert_eq!(health(&list.objects[rider]), 50.0);
    });
}

#[test]
fn the_upgrade_gates_busting_and_the_shockwave_fires_at_the_victim() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(list, ctx, b"Buster", human_team, [100.0, 100.0, 0.0]);
        let garrison = spawn(list, ctx, b"Garrison", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_garrison(list, garrison, &[rider]);
        let near = spawn(list, ctx, b"Witness", human_team, [150.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"Witness", human_team, [20.0, 20.0, 0.0]);
        // The first AI update clears the victim in its idle init
        // (`reference/ea-AIStates.cpp:1335-1342,1386`); set it afterwards.
        run_idle_init(list, ctx);
        set_current_victim(list, buster, garrison);
        run_frames(list, ctx);

        // Without the player's upgrade, the buster dies without busting or
        // firing its shockwave.
        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();
        assert_eq!(garrison_riders(list, garrison), vec![rider]);
        assert_eq!(health(&list.objects[rider]), 150.0);
        assert_eq!(health(&list.objects[near]), 100.0);
        assert_eq!(health(&list.objects[far]), 100.0);

        // A completed GrantUpgradeCreate gives the controlling player the
        // upgrade through the real player-upgrade path.
        let lab = spawn(list, ctx, b"UpgradeLab", human_team, [80.0, 80.0, 0.0]);
        on_build_complete(list, lab, ctx).unwrap();
        let upgraded = spawn(list, ctx, b"Buster", human_team, [100.0, 100.0, 0.0]);
        // The upgraded buster's first AI update also clears the victim in
        // its idle init (`reference/ea-AIStates.cpp:1335-1342,1386`).
        run_idle_init(list, ctx);
        set_current_victim(list, upgraded, garrison);
        run_frames(list, ctx);

        attempt_damage(list, ctx, upgraded, &lethal("NORMAL")).unwrap();

        // The rider is emptied and takes 100; the shockwave hits the enemy
        // witness at the victim's position but not the one far away.
        assert!(garrison_riders(list, garrison).is_empty());
        assert_eq!(health(&list.objects[rider]), 50.0);
        assert_eq!(health(&list.objects[near]), 90.0);
        assert_eq!(health(&list.objects[far]), 100.0);
    });
}

#[test]
fn an_occupied_tunnel_is_busted_through_its_shared_tracker() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(
            list,
            ctx,
            b"BusterOccupantOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let tunnel = spawn(list, ctx, b"Tunnel", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_tunnel(list, ctx, computer, tunnel, rider);
        // The first AI update clears the victim in its idle init
        // (`reference/ea-AIStates.cpp:1335-1342,1386`); set it afterwards.
        run_idle_init(list, ctx);
        set_current_victim(list, buster, tunnel);
        run_frames(list, ctx);

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        assert!(tunnel_riders(ctx, computer).is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(health(&list.objects[rider]), 50.0);
        assert_eq!(health(&list.objects[tunnel]), 200.0);
    });
}

#[test]
fn an_occupied_cave_keeps_its_riders_because_its_base_list_is_empty() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(
            list,
            ctx,
            b"BusterOccupantOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let cave = spawn(list, ctx, b"Cave", computer_team, [150.0, 100.0, 0.0]);
        on_build_complete(list, cave, ctx).unwrap();
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_cave(list, cave, rider);
        set_current_victim(list, buster, cave);
        run_frames(list, ctx);

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        // `CaveContain` is bustable, but it inherits the base
        // `harmAndForceExitAllContained`/`killAllContained`, whose
        // `m_containList` a cave leaves empty (its riders are on the cave
        // tracker).
        assert_eq!(
            list.cave_trackers[0]
                .as_ref()
                .expect("a cave tracker")
                .contained,
            vec![rider]
        );
        assert_eq!(list.objects[rider].contained_by, Some(cave));
        assert_eq!(health(&list.objects[rider]), 150.0);
        assert_eq!(health(&list.objects[cave]), 200.0);
    });
}

#[test]
fn a_cave_keeps_its_riders_when_killed_in_place_too() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(list, ctx, b"BusterKillAll", human_team, [100.0, 100.0, 0.0]);
        let cave = spawn(list, ctx, b"Cave", computer_team, [150.0, 100.0, 0.0]);
        on_build_complete(list, cave, ctx).unwrap();
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_cave(list, cave, rider);
        set_current_victim(list, buster, cave);
        run_frames(list, ctx);

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        assert_eq!(
            list.cave_trackers[0]
                .as_ref()
                .expect("a cave tracker")
                .contained,
            vec![rider]
        );
        assert_eq!(list.objects[rider].contained_by, Some(cave));
        assert!(!list.objects[rider].effectively_dead);
        assert_eq!(health(&list.objects[rider]), 150.0);
    });
}

#[test]
fn without_an_occupant_weapon_each_rider_is_killed_in_place() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(list, ctx, b"BusterKillAll", human_team, [100.0, 100.0, 0.0]);
        let garrison = spawn(list, ctx, b"Garrison", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_garrison(list, garrison, &[rider]);
        // The first AI update clears the victim in its idle init
        // (`reference/ea-AIStates.cpp:1335-1342,1386`); set it afterwards.
        run_idle_init(list, ctx);
        set_current_victim(list, buster, garrison);
        run_frames(list, ctx);

        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        assert!(garrison_riders(list, garrison).is_empty());
        assert!(list.objects[rider].effectively_dead);
    });
}

#[test]
fn a_victimless_shockwave_fires_at_the_buster() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let buster = spawn(
            list,
            ctx,
            b"BusterShockwaveOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let near = spawn(list, ctx, b"Witness", computer_team, [100.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"Witness", computer_team, [20.0, 20.0, 0.0]);
        run_frames(list, ctx);

        list.fx_events.clear();
        attempt_damage(list, ctx, buster, &lethal("NORMAL")).unwrap();

        assert_eq!(health(&list.objects[near]), 90.0);
        assert_eq!(health(&list.objects[far]), 100.0);
        // `doFXObj(detonationFX, objectForFX)`: with no victim, on the buster.
        let id = list.objects[buster].id;
        let detonations: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                oxide_hour_logic::fx_events::FxEvent::Fx {
                    cause: oxide_hour_logic::fx_events::FxCause::BunkerBusterDetonation,
                    primary,
                    ..
                } => Some(*primary),
                _ => None,
            })
            .collect();
        assert_eq!(detonations, vec![Some(id)]);
    });
}

#[test]
fn no_victim_without_a_shockwave_is_a_no_op() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();

        let no_victim = spawn(
            list,
            ctx,
            b"BusterOccupantOnly",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let witness = spawn(list, ctx, b"Witness", computer_team, [100.0, 100.0, 0.0]);
        run_frames(list, ctx);
        attempt_damage(list, ctx, no_victim, &lethal("NORMAL")).unwrap();
        assert_eq!(health(&list.objects[witness]), 100.0);
    });
}

#[test]
fn a_non_bustable_victim_keeps_its_riders_but_still_takes_the_shockwave() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lab = spawn(list, ctx, b"UpgradeLab", human_team, [80.0, 80.0, 0.0]);
        on_build_complete(list, lab, ctx).unwrap();

        // A transport's riders are not bustable, but retail still fires the
        // shockwave at the target it was aimed at.
        let transport_buster = spawn(list, ctx, b"Buster", human_team, [100.0, 100.0, 0.0]);
        let transport = spawn(list, ctx, b"Transport", computer_team, [150.0, 100.0, 0.0]);
        let transport_rider = spawn(list, ctx, b"Rider", computer_team, [150.0, 100.0, 0.0]);
        contain_in_transport(list, transport, &[transport_rider]);
        let near = spawn(list, ctx, b"Witness", human_team, [150.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"Witness", human_team, [20.0, 20.0, 0.0]);
        // The first AI update clears the victim in its idle init
        // (`reference/ea-AIStates.cpp:1335-1342,1386`); set it afterwards.
        run_idle_init(list, ctx);
        set_current_victim(list, transport_buster, transport);
        run_frames(list, ctx);
        attempt_damage(list, ctx, transport_buster, &lethal("NORMAL")).unwrap();
        assert_eq!(transport_riders(list, transport), vec![transport_rider]);
        assert_eq!(health(&list.objects[transport_rider]), 150.0);
        assert_eq!(health(&list.objects[near]), 90.0);
        assert_eq!(health(&list.objects[far]), 100.0);

        // A plain body has no contain to bust, but takes the shockwave too.
        let body_buster = spawn(list, ctx, b"Buster", human_team, [100.0, 100.0, 0.0]);
        let plain = spawn(list, ctx, b"Witness", computer_team, [200.0, 100.0, 0.0]);
        let plain_near = spawn(list, ctx, b"Witness", human_team, [200.0, 100.0, 0.0]);
        // The body buster's first AI update also clears the victim in its
        // idle init (`reference/ea-AIStates.cpp:1335-1342,1386`).
        run_idle_init(list, ctx);
        set_current_victim(list, body_buster, plain);
        run_frames(list, ctx);
        attempt_damage(list, ctx, body_buster, &lethal("NORMAL")).unwrap();
        assert_eq!(health(&list.objects[plain]), 100.0);
        assert!(!list.objects[plain].effectively_dead);
        assert_eq!(health(&list.objects[plain_near]), 90.0);
        assert_eq!(health(&list.objects[far]), 100.0);
    });
}

/// Each battery weapon's next shot frame and status.
fn battery_timers(list: &ObjectList, battery: usize) -> Vec<(u32, WeaponStatus)> {
    list.objects[battery]
        .weapon_set
        .weapons
        .iter()
        .flatten()
        .map(|w| (w.when_we_can_fire_again, w.status))
        .collect()
}

fn hold_battery_fire(list: &mut ObjectList, battery: usize, frame: u32) {
    for weapon in list.objects[battery]
        .weapon_set
        .weapons
        .iter_mut()
        .flatten()
    {
        weapon.when_we_can_fire_again = frame;
        weapon.status = WeaponStatus::ReloadingClip;
    }
}

/// `bustTheBunker` fires the shockwave from the victim
/// (`createAndFireTempWeapon(wt, objectForFX, ...)`,
/// `reference/community-BunkerBusterBehavior.cpp:186-248`). The thrown
/// away weapon's `loadAmmoNow` and `privateFireWeapon` take a source that
/// shares its reload time as their own: `reloadWithBonus` and the shot's
/// delay set every slot's next shot frame
/// (`reference/community-Weapon.cpp:1609-1638,1993-2027,2743-2786`). A
/// struck Lazr patriot battery fires again on the shockwave's delay, not on
/// its own reload (crafted e2-air-2v2, frame 13074).
#[test]
fn a_shockwave_from_a_shared_reload_victim_resets_its_weapons_to_the_shot_delay() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lab = spawn(list, ctx, b"UpgradeLab", human_team, [80.0, 80.0, 0.0]);
        on_build_complete(list, lab, ctx).unwrap();

        let shared = spawn(
            list,
            ctx,
            b"SharedBattery",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let own = spawn(list, ctx, b"OwnBattery", computer_team, [400.0, 100.0, 0.0]);
        let shared_buster = spawn(list, ctx, b"BusterDelayed", human_team, [100.0, 100.0, 0.0]);
        let own_buster = spawn(list, ctx, b"BusterDelayed", human_team, [350.0, 100.0, 0.0]);
        run_idle_init(list, ctx);
        set_current_victim(list, shared_buster, shared);
        set_current_victim(list, own_buster, own);
        run_frames(list, ctx);

        let held = ctx.frame + 60;
        hold_battery_fire(list, shared, held);
        hold_battery_fire(list, own, held);
        attempt_damage(list, ctx, shared_buster, &lethal("NORMAL")).unwrap();
        attempt_damage(list, ctx, own_buster, &lethal("NORMAL")).unwrap();

        // 300 ms between shots is 9 frames: the shared set's weapons follow
        // the thrown away weapon, between firing shots as the shot leaves
        // them (`reference/ea-Weapon.cpp:2680-2690`), and the other set's
        // keep their own wait.
        let delayed = ctx.frame + 9;
        assert_eq!(
            battery_timers(list, shared),
            vec![(delayed, WeaponStatus::BetweenFiringShots); 2]
        );
        assert_eq!(
            battery_timers(list, own),
            vec![(held, WeaponStatus::ReloadingClip); 2]
        );
    });
}

#[test]
fn a_missile_killing_itself_plays_its_crash_through_list_every_frequency_frames() {
    use oxide_hour_logic::fx_events::{FxCause, FxEvent};
    with_game(|list, ctx, human, _| {
        let team = ctx.players.players[human].default_team.unwrap();
        let buster = spawn(list, ctx, b"BusterCrash", team, [100.0, 100.0, 0.0]);
        let crashes = |list: &ObjectList| {
            list.fx_events
                .iter()
                .filter(|e| {
                    matches!(
                        e,
                        FxEvent::Fx {
                            cause: FxCause::BunkerBusterCrash,
                            ..
                        }
                    )
                })
                .count()
        };
        // Not yet killing itself: nothing.
        for _ in 0..6 {
            list.fx_events.clear();
            update_objects(list, ctx).unwrap();
            assert_eq!(crashes(list), 0);
        }
        // `OBJECT_STATUS_MISSILE_KILLING_SELF`; 133 ms is 4 frames.
        list.objects[buster].status |= 1 << 39;
        let mut frames = Vec::new();
        for _ in 0..10 {
            list.fx_events.clear();
            // The modules run on the frame before the loop advances it.
            let frame = ctx.frame;
            update_objects(list, ctx).unwrap();
            if crashes(list) > 0 {
                frames.push(frame);
            }
        }
        assert!(!frames.is_empty());
        assert!(frames.iter().all(|f| f % 4 == 1), "{frames:?}");
        assert_eq!(
            frames.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>(),
            vec![4; frames.len() - 1]
        );
    });
}
