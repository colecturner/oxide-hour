//! `Weapon::privateFireWeapon`'s deploying and disarming arms and a module
//! weapon's projectile, plus `fireWeaponTemplate`'s special power tracking.
//!
//! A deploying shot begins an assault transport's assault
//! (`reference/ea-Weapon.cpp:2519-2532`: `getAssaultTransportAIInterface`
//! then `beginAssault`); every other source still fires normally. A
//! disarming shot applies its target effect and spends a round without
//! firing (`:2533-2580`). A module's `forceFireWeapon` goes through the same
//! `privateFireWeapon` and may launch a projectile (`:1101-1167`).
//! `fireWeaponTemplate` notifies a firing object's
//! `SpecialPowerCompletionDie` before the projectile's die takes the firing
//! object as creator (`:1121-1139`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::{fire_weapon_at_object, WeaponStatus};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::ScriptList;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io::Result;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponTest
  ReloadTime = 3000
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 30
  Braking = 30
  TurnRate = 90
End
Weapon DeployGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = DEPLOY
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Weapon DisarmGun
  AttackRange = 300.0
  PrimaryDamage = 0.0
  DamageType = DISARM
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
  RadiusDamageAffects = ENEMIES
End
Weapon ModuleProjectileGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 1
  ClipReloadTime = 0
  AutoReloadsClip = No
  ProjectileObject = ModuleShell
  RadiusDamageAffects = ENEMIES
End
Object ModuleShell
  KindOf = PROJECTILE
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object DeployShooter
  KindOf = VEHICLE
  VisionRange = 300
  WeaponSet
    Weapon = PRIMARY DeployGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object DeployTransport
  KindOf = VEHICLE
  VisionRange = 300
  WeaponSet
    Weapon = PRIMARY DeployGun
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object ProjectileTurret
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 300
  Behavior = FireWeaponUpdate ModuleTag_Fire
    Weapon = ModuleProjectileGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object DisarmTurret
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 300
  Behavior = FireWeaponUpdate ModuleTag_Fire
    Weapon = DisarmGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Target
  KindOf = VEHICLE
  VisionRange = 300
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5.0
End
Object DisarmCollider
  KindOf = IMMOBILE
  VisionRange = 300
  Behavior = FireWeaponCollide ModuleTag_Collide
    CollideWeapon = DisarmGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5.0
End
Object BoobyTrap
  KindOf = BOOBY_TRAP
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5.0
End
ObjectCreationList OCL_Delivery
  DeliverPayload
    Transport = DieTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    Payload = DiePayload 1
  End
End
Object DiePayload
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object DieTransport
  KindOf = AIRCRAFT
  VisionRange = 300
  WeaponSet
    Weapon = PRIMARY ModuleProjectileGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object DeliverySite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_Delivery
    MinDelay = 100
    MaxDelay = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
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
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let scripts = ScriptList::default();
    list.scripts = Some(script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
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
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn module_with_fire_weapon(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::FireWeapon { .. }))
        .expect("a FireWeaponUpdate")
}

#[test]
fn a_deploying_weapon_still_fires_from_a_normal_source() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(list, ctx, b"DeployShooter", Some(own), [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", Some(enemy), [120.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();
        assert_eq!(body::health(&list.objects[target]), 90.0);
    });
}

/// The `DAMAGE_DEPLOY` arm (reference/ea-Weapon.cpp:2519-2531): an assault
/// transport's shot begins its assault on the victim, then fires as usual.
#[test]
fn a_deploying_assault_transport_begins_its_assault() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[0].default_team.unwrap();
        let transport = spawn(
            list,
            ctx,
            b"DeployTransport",
            Some(own),
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"Target", Some(enemy), [120.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        fire_weapon_at_object(list, ctx, transport, 0, target).expect("the deploying shot");
        let designated = list.objects[transport]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                iron_dunes_logic::module::ModuleState::Ai(ai) => ai.assault_transport.as_ref(),
                _ => None,
            })
            .expect("an assault transport")
            .designated_target;
        assert_eq!(designated, list.objects[target].id);
        assert_eq!(body::health(&list.objects[target]), 90.0);
    });
}

#[test]
fn a_module_weapon_launches_its_projectile() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1].default_team.unwrap();
        let turret = spawn(
            list,
            ctx,
            b"ProjectileTurret",
            Some(own),
            [100.0, 100.0, 0.0],
        );
        let module = module_with_fire_weapon(list, turret);
        let turret_id = list.objects[turret].id;
        // Made on frame 0, the module first updates on frame 1.
        frame::update_objects(list, ctx).unwrap();
        frame::update_objects(list, ctx).unwrap();

        let shell = ctx.things.find_index(b"ModuleShell").expect("a projectile");
        let projectile = list
            .objects
            .iter()
            .position(|o| o.id != INVALID_ID && o.template == shell)
            .expect("the module weapon's projectile");
        assert_eq!(list.objects[projectile].producer, turret_id);
        assert_eq!(list.objects[projectile].position, [100.0, 100.0, 0.0]);

        let ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } = &list.objects[turret].modules[module].state
        else {
            unreachable!("a loaded FireWeaponUpdate weapon");
        };
        assert_eq!(weapon.ammo_in_clip, 0);
        assert_eq!(weapon.status, WeaponStatus::OutOfAmmo);
    });
}

#[test]
fn a_module_weapon_disarms_without_firing_a_shot() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1].default_team.unwrap();
        let turret = spawn(list, ctx, b"DisarmTurret", Some(own), [100.0, 100.0, 0.0]);
        let module = module_with_fire_weapon(list, turret);
        // Made on frame 0, the module first updates on frame 1.
        frame::update_objects(list, ctx).unwrap();
        frame::update_objects(list, ctx).unwrap();
        let ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } = &list.objects[turret].modules[module].state
        else {
            unreachable!("a loaded FireWeaponUpdate weapon");
        };
        assert_eq!(weapon.ammo_in_clip, 0);
        frame::update_objects(list, ctx).unwrap();
        let ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } = &list.objects[turret].modules[module].state
        else {
            unreachable!("a loaded FireWeaponUpdate weapon");
        };
        assert_eq!(weapon.status, WeaponStatus::OutOfAmmo);
    });
}

#[test]
fn a_disarming_temp_weapon_destroys_its_target() {
    with_game(|list, ctx| {
        // Same team, so the trap does not consider the collider its enemy and
        // detonate before `FireWeaponCollide` fires.
        let team = ctx.players.players[0].default_team.unwrap();
        let trap = spawn(list, ctx, b"BoobyTrap", Some(team), [100.0, 100.0, 0.0]);
        let collider = spawn(
            list,
            ctx,
            b"DisarmCollider",
            Some(team),
            [103.0, 100.0, 0.0],
        );
        let trap_id = list.objects[trap].id;
        assert_eq!(list.objects[collider].position, [103.0, 100.0, 0.0]);
        frame::update_objects(list, ctx).unwrap();
        assert!(list.find(trap_id).is_none(), "the trap was disarmed");
    });
}

#[test]
fn a_projectile_source_notes_its_completed_power_at_launch() -> Result<()> {
    let mut notes = Vec::new();
    let mut site_id = INVALID_ID;
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let site = spawn(list, ctx, b"DeliverySite", Some(team), [100.0, 100.0, 0.0]);
        site_id = list.objects[site].id;
        let target = spawn(
            list,
            ctx,
            b"Target",
            ctx.players.players[0].default_team,
            [120.0, 100.0, 0.0],
        );

        let transport_template = ctx.things.find_index(b"DieTransport").expect("a transport");
        let mut transport = None;
        while ctx.frame < 20 && transport.is_none() {
            frame::update_objects(list, ctx).unwrap();
            transport = list
                .objects
                .iter()
                .position(|o| o.id != INVALID_ID && o.template == transport_template);
        }
        let transport = transport.expect("the delivery transport");
        fire_weapon_at_object(list, ctx, transport, 0, target).unwrap();
        notes = list
            .scripts
            .as_ref()
            .expect("the script engine")
            .finished_special_powers
            .clone();
        assert_eq!(
            list.objects[transport].producer, site_id,
            "the transport was made from the site"
        );
    });
    assert_eq!(
        notes,
        [(1, b"SuperweaponTest".to_vec(), site_id)],
        "the source's die notes its power at launch"
    );
    Ok(())
}
