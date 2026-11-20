// `SpectreGunshipDeploymentUpdate` and `SpectreGunshipUpdate` through real
// INI objects and power use: the deployment chain from an Air Force command
// center, the insertion arc and satellite, the override clamp, the gattling
// strafe and the howitzer follow-up, and the gattling replacement.
// Reference: reference/ea-SpectreGunshipDeploymentUpdate.cpp and
// reference/ea-SpectreGunshipUpdate.cpp.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{
    ModuleData, SpectreGunshipDeploymentUpdateModuleData, SpectreGunshipUpdateModuleData,
};
use iron_dunes_data::science::SCIENCE_INVALID;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleKind, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::spectre::{self, GunshipStatus};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_SpectreGunship1
End
Science SCIENCE_SpectreGunship2
End
Science SCIENCE_SpectreGunship3
End
SpecialPower AirF_SuperweaponSpectreGunship
  ReloadTime = 180000
  SharedSyncedTimer = Yes
End
SpecialPower SuperweaponSpectreGunship
  ReloadTime = 240000
  SharedSyncedTimer = Yes
End
Locomotor SpectreOrbitLocomotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 130
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Locomotor SpectreTransitLocomotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 130
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Weapon TestHowitzer
  AttackRange = 300.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = TestShell
  WeaponSpeed = 60.0
End
Weapon TestGattlingGun
  AttackRange = 300.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 0
End
Object TestShell
  KindOf = PROJECTILE
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object EnemyTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object BigEnemyTarget
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 60.0
  GeometryMinorRadius = 60.0
  GeometryHeight = 10.0
End
Object SpectreGunshipGattlingCannon
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK
  TransportSlotCount = 2
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY TestGattlingGun
  End
  Geometry = BOX
  GeometryMajorRadius = 20.0
  GeometryMinorRadius = 3.0
  GeometryHeight = 3.0
End
Object TestGattlingNoAi
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK
  TransportSlotCount = 2
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY TestGattlingGun
  End
  Geometry = BOX
  GeometryMajorRadius = 20.0
  GeometryMinorRadius = 3.0
  GeometryHeight = 3.0
End
Object AirF_AmericaJetSpectreGunship3
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpecialAbility ModuleTag_32
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpectreGunshipUpdate ModuleTag_10
    GattlingStrafeFXParticleSystem = SpectreGattlingArmsSmoke
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    HowitzerWeaponTemplate = TestHowitzer
    GattlingTemplateName = SpectreGunshipGattlingCannon
    RandomOffsetForHowitzer = 20
    TargetingReticleRadius = 25
    OrbitInsertionSlope = 0.7
    GunshipOrbitRadius = 250
    HowitzerFiringRate = 300
    HowitzerFollowLag = 400
    StrafingIncrement = 20
    AttackAreaRadius = 200
    OrbitTime = 15000
  End
  Behavior = HelixContain ModuleTag_09
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
  End
  WeaponSet
    Weapon = PRIMARY TestHowitzer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_PANIC SpectreTransitLocomotor
  Locomotor = SET_NORMAL SpectreOrbitLocomotor
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object AirF_AmericaJetSpectreGunship2
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpecialAbility ModuleTag_32
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpectreGunshipUpdate ModuleTag_10
    GattlingStrafeFXParticleSystem = SpectreGattlingArmsSmoke
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    HowitzerWeaponTemplate = TestHowitzer
    GattlingTemplateName = TestGattlingNoAi
    RandomOffsetForHowitzer = 20
    TargetingReticleRadius = 25
    OrbitInsertionSlope = 0.7
    GunshipOrbitRadius = 250
    HowitzerFiringRate = 300
    HowitzerFollowLag = 400
    StrafingIncrement = 20
    AttackAreaRadius = 200
    OrbitTime = 15000
  End
  Behavior = HelixContain ModuleTag_09
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
  End
  WeaponSet
    Weapon = PRIMARY TestHowitzer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_PANIC SpectreTransitLocomotor
  Locomotor = SET_NORMAL SpectreOrbitLocomotor
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object AirF_AmericaJetSpectreGunship1
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpecialAbility ModuleTag_32
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpectreGunshipUpdate ModuleTag_10
    GattlingStrafeFXParticleSystem = SpectreGattlingArmsSmoke
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    HowitzerWeaponTemplate = TestHowitzer
    GattlingTemplateName = SpectreGunshipGattlingCannon
    RandomOffsetForHowitzer = 20
    TargetingReticleRadius = 25
    OrbitInsertionSlope = 0.7
    GunshipOrbitRadius = 250
    HowitzerFiringRate = 300
    HowitzerFollowLag = 400
    StrafingIncrement = 20
    AttackAreaRadius = 200
    OrbitTime = 15000
  End
  Behavior = HelixContain ModuleTag_09
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
  End
  WeaponSet
    Weapon = PRIMARY TestHowitzer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_PANIC SpectreTransitLocomotor
  Locomotor = SET_NORMAL SpectreOrbitLocomotor
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object AirF_AmericaJetSpectreGunshipNoGattling
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpecialAbility ModuleTag_32
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpectreGunshipUpdate ModuleTag_10
    GattlingStrafeFXParticleSystem = SpectreGattlingArmsSmoke
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    HowitzerWeaponTemplate = TestHowitzer
    GattlingTemplateName = MissingGattlingTemplate
    RandomOffsetForHowitzer = 20
    TargetingReticleRadius = 25
    OrbitInsertionSlope = 0.7
    GunshipOrbitRadius = 250
    HowitzerFiringRate = 300
    HowitzerFollowLag = 400
    StrafingIncrement = 20
    AttackAreaRadius = 200
    OrbitTime = 15000
  End
  Behavior = HelixContain ModuleTag_09
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
  End
  WeaponSet
    Weapon = PRIMARY TestHowitzer
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_PANIC SpectreTransitLocomotor
  Locomotor = SET_NORMAL SpectreOrbitLocomotor
  Geometry = BOX
  GeometryMajorRadius = 40.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object AirF_AmericaCommandCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 5000.0
    InitialHealth = 5000.0
  End
  Behavior = SpecialAbility ModuleTag_32
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpectreGunshipDeploymentUpdate ModuleSpectre_3
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    RequiredScience = SCIENCE_SpectreGunship3
    GunshipTemplateName = AirF_AmericaJetSpectreGunship3
    AttackAreaRadius = 200
    CreateLocation = CREATE_AT_EDGE_FARTHEST_FROM_TARGET
  End
  Behavior = SpectreGunshipDeploymentUpdate ModuleSpectre_2
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    RequiredScience = SCIENCE_SpectreGunship2
    GunshipTemplateName = AirF_AmericaJetSpectreGunship2
    AttackAreaRadius = 200
    CreateLocation = CREATE_AT_EDGE_FARTHEST_FROM_TARGET
  End
  Behavior = SpectreGunshipDeploymentUpdate ModuleSpectre_1
    SpecialPowerTemplate = AirF_SuperweaponSpectreGunship
    RequiredScience = SCIENCE_SpectreGunship1
    GunshipTemplateName = AirF_AmericaJetSpectreGunship1
    AttackAreaRadius = 200
    CreateLocation = CREATE_AT_EDGE_FARTHEST_FROM_TARGET
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
";

/// A game with one human player and the flat 1000-by-1000 test map.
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
    let player = players.local;
    // 100 cells at MAP_XY_FACTOR 10 is the plan's 1000-by-1000 world map.
    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![0; 100 * 100],
        boundaries: vec![(100, 100)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    // A 10-unit partition cell keeps the test map's initialization quick
    // while the active boundary still spans the whole 1000-by-1000 map.
    data.global_data.partition_cell_size = 10.0;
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
    f(&mut list, &mut ctx, player);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// The index of the object's behavior module with this data, by data kind.
fn module_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    want: fn(&ModuleData) -> bool,
) -> usize {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules
        .iter()
        .position(|m| match m.kind {
            ModuleKind::Behavior(i) => want(&ctx.things.module_data[nuggets[i].data].data),
            ModuleKind::Helper(_) => false,
        })
        .expect("a module of that kind")
}

fn gunship_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    module_of(list, ctx, object, |d| {
        matches!(d, ModuleData::SpectreGunshipUpdate(_))
    })
}

fn deployment_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    module_of(list, ctx, object, |d| {
        matches!(d, ModuleData::SpectreGunshipDeploymentUpdate(_))
    })
}

fn deployment_modules(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Vec<usize> {
    let o = &list.objects[object];
    o.modules
        .iter()
        .enumerate()
        .filter_map(|(module, m)| match m.kind {
            ModuleKind::Behavior(i) => {
                let data = &ctx.things.module_data
                    [ctx.things.templates[o.template].behavior_modules[i].data]
                    .data;
                matches!(data, ModuleData::SpectreGunshipDeploymentUpdate(_)).then_some(module)
            }
            ModuleKind::Helper(_) => None,
        })
        .collect()
}

fn gunship_state(list: &ObjectList, object: usize, module: usize) -> spectre::Gunship {
    match &list.objects[object].modules[module].state {
        ModuleState::Spectre(state) => state.as_ref().clone(),
        _ => panic!("a SpectreGunshipUpdate"),
    }
}

fn deployment_state(list: &ObjectList, object: usize, module: usize) -> spectre::Deployment {
    match &list.objects[object].modules[module].state {
        ModuleState::SpectreDeployment(state) => state.as_ref().clone(),
        _ => panic!("a SpectreGunshipDeploymentUpdate"),
    }
}

fn gunship_data<'a>(
    ctx: &NewObjectContext<'a>,
    list: &ObjectList,
    object: usize,
    module: usize,
) -> &'a SpectreGunshipUpdateModuleData {
    let o = &list.objects[object];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        panic!("a behavior module");
    };
    let nugget = &ctx.things.templates[o.template].behavior_modules[i];
    match &ctx.things.module_data[nugget.data].data {
        ModuleData::SpectreGunshipUpdate(d) => d,
        _ => panic!("a SpectreGunshipUpdate"),
    }
}

fn deployment_data<'a>(
    ctx: &NewObjectContext<'a>,
    list: &ObjectList,
    object: usize,
    module: usize,
) -> &'a SpectreGunshipDeploymentUpdateModuleData {
    let o = &list.objects[object];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        panic!("a behavior module");
    };
    let nugget = &ctx.things.templates[o.template].behavior_modules[i];
    match &ctx.things.module_data[nugget.data].data {
        ModuleData::SpectreGunshipDeploymentUpdate(d) => d,
        _ => panic!("a SpectreGunshipDeploymentUpdate"),
    }
}

/// Grants the player every science the command center's deployment modules
/// ask for: the stock Air Force player's three levels.
fn grant_deployment_sciences(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    command_center: usize,
    player: usize,
) {
    let modules = list.objects[command_center].modules.len();
    let mut sciences = Vec::new();
    for module in 0..modules {
        if let ModuleKind::Behavior(i) = list.objects[command_center].modules[module].kind {
            let nugget =
                &ctx.things.templates[list.objects[command_center].template].behavior_modules[i];
            if let ModuleData::SpectreGunshipDeploymentUpdate(d) =
                &ctx.things.module_data[nugget.data].data
            {
                if d.extra_required_science != SCIENCE_INVALID {
                    sciences.push(d.extra_required_science);
                }
            }
        }
    }
    ctx.players.players[player].sciences.extend(sciences);
}

fn gunship_template_names(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<Vec<u8>> {
    list.objects
        .iter()
        .filter(|o| o.id != INVALID_ID)
        .map(|o| ctx.things.templates[o.template].name.clone())
        .collect()
}

fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
    assert_eq!(ctx.frame, frame);
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

fn shared_ready_frame(ctx: &NewObjectContext<'_>, player: usize, power: &[u8]) -> Option<u32> {
    ctx.players.players[player]
        .special_power_ready_timers
        .iter()
        .find(|(name, _)| name == power)
        .map(|(_, frame)| *frame)
}

#[test]
fn air_force_deployment_prefers_the_highest_science_and_fires_the_gunship_power() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(
            list,
            ctx,
            b"AirF_AmericaCommandCenter",
            team,
            [500.0, 500.0, 0.0],
        );
        grant_deployment_sciences(list, ctx, center, player);
        assert_eq!(ctx.players.players[player].sciences.len(), 3);

        let power = b"AirF_SuperweaponSpectreGunship";
        iron_dunes_logic::special_power::do_special_power_at_location(
            list,
            ctx,
            center,
            power,
            [200.0, 300.0, 0.0],
        )
        .unwrap();

        // The modules run in INI order, highest science first: exactly one
        // gunship, the level 3 template.
        let names = gunship_template_names(list, ctx);
        assert!(
            names.contains(&b"AirF_AmericaJetSpectreGunship3".to_vec()),
            "{names:?}"
        );
        assert_eq!(
            names
                .iter()
                .filter(|n| n.starts_with(b"AirF_AmericaJetSpectreGunship"))
                .count(),
            1
        );
        let ships: Vec<usize> = (0..list.objects.len())
            .filter(|&o| {
                list.objects[o].id != INVALID_ID
                    && ctx.things.templates[list.objects[o].template].name
                        == b"AirF_AmericaJetSpectreGunship3"
            })
            .collect();
        let ship = ships[0];
        assert_eq!(list.objects[ship].team, team);
        assert_eq!(list.objects[ship].producer, list.objects[center].id);
        // Creation at the farthest edge, pushed out by the (unparsed, zero)
        // gunship orbit radius, at the orbit locomotor's preferred height.
        assert!((list.objects[ship].position[0] - 1000.0).abs() < 0.01);
        assert!((list.objects[ship].position[1] - 1000.0).abs() < 0.01);
        assert_eq!(list.objects[ship].position[2], 130.0);
        let expected = -2.4227627_f32;
        assert!(
            (list.objects[ship].orientation - expected).abs() < 1e-5,
            "{}",
            list.objects[ship].orientation
        );

        let module = gunship_module(list, ctx, ship);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Inserting);
        assert_ne!(state.gattling_id, INVALID_ID);
        assert_eq!(
            deployment_state(list, center, deployment_module(list, ctx, center)).gunship_id,
            list.objects[ship].id
        );
        // Both marks (the gunship's own and the command center's) reset the
        // shared Air Force timer at frame 0 to 180000 ms.
        assert_eq!(shared_ready_frame(ctx, player, power), Some(5400));
    });
}

#[test]
fn air_force_deployment_uses_the_lowest_science_when_it_is_the_only_one() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(
            list,
            ctx,
            b"AirF_AmericaCommandCenter",
            team,
            [500.0, 500.0, 0.0],
        );
        let modules = deployment_modules(list, ctx, center);
        assert_eq!(modules.len(), 3);
        // The INI order is 3, 2, 1; only SCIENCE_SpectreGunship1 passes, so
        // the last deployment module fires.
        let module = modules[0];
        let module_one = *modules
            .iter()
            .find(|&&m| {
                deployment_data(ctx, list, center, m)
                    .gunship_template_name
                    .as_slice()
                    == b"AirF_AmericaJetSpectreGunship1"
            })
            .unwrap();
        assert_ne!(module, module_one);
        let science = deployment_data(ctx, list, center, module_one).extra_required_science;
        ctx.players.players[player].sciences.push(science);

        iron_dunes_logic::special_power::do_special_power_at_location(
            list,
            ctx,
            center,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
        )
        .unwrap();
        let names = gunship_template_names(list, ctx);
        assert!(names.contains(&b"AirF_AmericaJetSpectreGunship1".to_vec()));
        assert_eq!(
            names
                .iter()
                .filter(|n| n.starts_with(b"AirF_AmericaJetSpectreGunship"))
                .count(),
            1
        );
    });
}

#[test]
fn insertion_arc_reaches_the_satellite_then_orbits_and_departs() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunship3",
            team,
            [1000.0, 1000.0, 130.0],
        );
        iron_dunes_logic::special_power::do_special_power_at_location(
            list,
            ctx,
            ship,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
        )
        .unwrap();
        let module = gunship_module(list, ctx, ship);
        assert_eq!(
            gunship_state(list, ship, module).status,
            GunshipStatus::Inserting
        );

        ctx.frame = 10;
        step(list, ctx);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Inserting);
        assert!((state.satellite_position[0] - 282.31305).abs() < 1e-3);
        assert!((state.satellite_position[1] - 471.68158).abs() < 1e-3);
        let ai = pathfind::ai_module(list, ship).unwrap();
        let goal = match &list.objects[ship].modules[ai].state {
            ModuleState::Ai(ai) => ai.machine.as_ref().unwrap().goal_position,
            _ => panic!("an AI module"),
        };
        assert!((goal[0] - state.satellite_position[0]).abs() < 1e-3);
        assert!((goal[1] - state.satellite_position[1]).abs() < 1e-3);

        // At frame 20 the ship is within the orbit radius: ORBITING, the
        // escape frame is 450 frames later, the gattling is released and
        // the orbit locomotor and opening door are chosen.
        ctx.frame = 20;
        set_position(list, ctx, ship, [200.0, 500.0, 130.0]).unwrap();
        step(list, ctx);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Orbiting);
        assert!((state.satellite_position[0] - 125.0).abs() < 1e-3);
        assert!((state.satellite_position[1] - 475.0).abs() < 1e-3);
        assert_eq!(state.orbit_escape_frame, 20 + 450);
        assert_eq!(
            list.objects[ship].module_conditions & condition_bit("DOOR_1_OPENING"),
            condition_bit("DOOR_1_OPENING")
        );
        assert_eq!(
            list.objects[ship].module_conditions & condition_bit("DOOR_1_CLOSING"),
            0
        );
        assert_eq!(
            list.objects[ship].module_conditions & condition_bit("JETAFTERBURNER"),
            0
        );
        let gattling = list.find(state.gattling_id).unwrap();
        assert_eq!(list.objects[gattling].disabled_mask & (1 << 4), 0);
        let ship_ai = module_of(list, ctx, ship, |d| matches!(d, ModuleData::AiUpdate(_)));
        assert_eq!(
            match &list.objects[ship].modules[ship_ai].state {
                ModuleState::Ai(ai) => ai.current_locomotor_set,
                _ => None,
            },
            Some(0)
        );

        // Give the ship a pitched facing (the transform's X column is
        // (0.8, 0, 0.6)) so the departure goal proves only x and y are
        // scaled by 99999; z is the direction's z plus the position's.
        list.objects[ship].rotation = Some([[0.8, 0.0, -0.6], [0.0, 1.0, 0.0], [0.6, 0.0, 0.8]]);

        // At the escape frame the ship departs toward the facing direction
        // and the gattling is destroyed.
        ctx.frame = 470;
        step(list, ctx);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Departing);
        assert!(list.find(state.gattling_id).is_none());
        // The departure clears the opening door, sets the closing one and
        // lights the afterburner.
        assert_eq!(
            list.objects[ship].module_conditions & condition_bit("DOOR_1_OPENING"),
            0
        );
        assert_eq!(
            list.objects[ship].module_conditions & condition_bit("DOOR_1_CLOSING"),
            condition_bit("DOOR_1_CLOSING")
        );
        assert_eq!(
            list.objects[ship].module_conditions & condition_bit("JETAFTERBURNER"),
            condition_bit("JETAFTERBURNER")
        );

        let goal = match &list.objects[ship].modules[ship_ai].state {
            ModuleState::Ai(ai) => ai.machine.as_ref().unwrap().goal_position,
            _ => panic!("an AI module"),
        };
        assert!((goal[0] - 80199.2).abs() < 0.5);
        assert!((goal[1] - 500.0).abs() < 0.5);
        assert!((goal[2] - 130.6).abs() < 0.01);

        // Once it is outside the bordered extent the departing gunship is
        // destroyed and goes idle.
        let ship_id = list.objects[ship].id;
        set_position(list, ctx, ship, [2000.0, 500.0, 130.0]).unwrap();
        step(list, ctx);
        assert_eq!(list.objects[ship].id, INVALID_ID);
        assert!(list.find(ship_id).is_none());
    });
}

#[test]
fn override_is_clamped_to_the_attack_ring_without_changing_z() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunship3",
            team,
            [200.0, 500.0, 130.0],
        );
        iron_dunes_logic::special_power::do_special_power_at_location_with_options(
            list,
            ctx,
            ship,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
            iron_dunes_logic::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
        )
        .unwrap();
        let module = gunship_module(list, ctx, ship);
        assert!(
            spectre::does_special_power_have_overridable_destination_active(list, ship, module)
        );
        spectre::set_overridable_destination(list, ship, module, [1000.0, 1000.0, 0.0]);
        assert!(spectre::does_special_power_have_overridable_destination());

        advance_to(list, ctx, 1);
        step(list, ctx);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Orbiting);
        assert!((state.override_target_destination[0] - 331.70093).abs() < 1e-3);
        assert!((state.override_target_destination[1] - 415.238_3).abs() < 1e-3);
        assert_eq!(state.override_target_destination[2], 0.0);
    });
}

#[test]
fn gattling_strafe_accumulates_then_the_howitzer_follows() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunship2",
            team,
            [200.0, 500.0, 130.0],
        );
        // A command button's power use, not a script's: the initial,
        // override and gattling targets all start at the click.
        iron_dunes_logic::special_power::do_special_power_at_location_with_options(
            list,
            ctx,
            ship,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
            0,
        )
        .unwrap();
        let module = gunship_module(list, ctx, ship);
        spectre::set_overridable_destination(list, ship, module, [260.0, 300.0, 0.0]);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.gattling_target_position, [200.0, 300.0, 0.0]);
        let gattling = list.find(state.gattling_id).unwrap();

        // The orbit starts on the first update. The gattling starts firing
        // at the first modulo frame, when the aim point is first set to the
        // override (the original leaves `m_positionToShootAt` zero until
        // then). It walks 20, 20 and 20 (the last not being strictly less
        // than the increment, so it takes one more frame), then counts one
        // per frame.
        advance_to(list, ctx, 9);
        list.objects[gattling].status |= status_bit("IS_FIRING_WEAPON");
        step(list, ctx); // frame 9
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Orbiting);
        assert_eq!(state.position_to_shoot_at, [260.0, 300.0, 0.0]);
        assert_eq!(state.gattling_target_position, [220.0, 300.0, 0.0]);
        assert_eq!(state.ok_to_fire_howitzer_counter, 0);
        advance_to(list, ctx, 10);
        step(list, ctx); // frame 10
        assert_eq!(
            gunship_state(list, ship, module).gattling_target_position,
            [240.0, 300.0, 0.0]
        );
        advance_to(list, ctx, 11);
        step(list, ctx); // frame 11: distance 20 is not less than 20
        let state = gunship_state(list, ship, module);
        assert_eq!(state.gattling_target_position, [260.0, 300.0, 0.0]);
        assert_eq!(state.ok_to_fire_howitzer_counter, 0);
        advance_to(list, ctx, 12);
        step(list, ctx); // frame 12: at the aim point
        assert_eq!(
            gunship_state(list, ship, module).ok_to_fire_howitzer_counter,
            1
        );

        advance_to(list, ctx, 27);
        let state = gunship_state(list, ship, module);
        assert_eq!(state.gattling_target_position, [260.0, 300.0, 0.0]);
        assert_eq!(state.ok_to_fire_howitzer_counter, 15);
        assert_eq!(shell_count(list, ctx), 0);

        let before = ctx.random.clone();
        let mut rng = before.clone();
        let dx = rng.inclusive_i32(-20, 20) as f32;
        let dy = rng.inclusive_i32(-20, 20) as f32;
        step(list, ctx); // frame 27: the first modulo frame past the lag.
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Orbiting);
        assert_eq!(state.ok_to_fire_howitzer_counter, 16);
        assert_eq!(shell_count(list, ctx), 1);
        assert_eq!(ctx.random.state(), rng.state());
        let shell = list
            .objects
            .iter()
            .find(|o| o.id != INVALID_ID && ctx.things.templates[o.template].name == b"TestShell")
            .unwrap();
        assert_eq!(shell.position, [260.0 + dx, 300.0 + dy, 0.0]);
        assert!(shell.producer == list.objects[ship].id);
    });
}

#[test]
fn missing_gattling_template_still_marks_the_power() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunshipNoGattling",
            team,
            [200.0, 500.0, 130.0],
        );
        let module = gunship_module(list, ctx, ship);
        // At frame 7 the first ever shared-timer use starts the player's
        // timer ready now, proving the power was still marked.
        ctx.frame = 7;
        let data = gunship_data(ctx, list, ship, module);
        assert!(spectre::gunship_initiate_intent(
            list,
            ctx,
            ship,
            module,
            data,
            b"AirF_SuperweaponSpectreGunship",
            Some([200.0, 300.0, 0.0]),
            0,
        )
        .unwrap());
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Inserting);
        assert_eq!(state.gattling_id, INVALID_ID);
        assert_eq!(
            shared_ready_frame(ctx, player, b"AirF_SuperweaponSpectreGunship"),
            Some(7)
        );
    });
}

#[test]
fn orbit_target_scan_filters_and_widens_for_a_computer_player() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let enemy_team = ctx.players.players[0].default_team.unwrap();
        ctx.players.players[player]
            .relations
            .insert(0, Relationship::Enemies);
        ctx.players.players[0]
            .relations
            .insert(player, Relationship::Enemies);
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunship3",
            team,
            [200.0, 500.0, 130.0],
        );
        iron_dunes_logic::special_power::do_special_power_at_location_with_options(
            list,
            ctx,
            ship,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
            0,
        )
        .unwrap();
        let module = gunship_module(list, ctx, ship);
        spectre::set_overridable_destination(list, ship, module, [260.0, 300.0, 0.0]);
        // Inside the attack area but 60 from the override, so outside the
        // targeting reticle at (260,300); 206 from the ship, so fair.
        let enemy = spawn(list, ctx, b"EnemyTarget", enemy_team, [200.0, 300.0, 0.0]);
        list.partition.reveal_map_for_player_permanently(player);

        ctx.frame = 9;
        step(list, ctx); // frame 9: human, only the reticle is searched
        let state = gunship_state(list, ship, module);
        assert_eq!(state.position_to_shoot_at, [260.0, 300.0, 0.0]);
        let gattling = list.find(state.gattling_id).unwrap();
        let gattling_ai = pathfind::ai_module(list, gattling).unwrap();
        assert_eq!(attack_goal(list, gattling, gattling_ai), INVALID_ID);
        // The no-target branch ordered the gattling to attack the current
        // gattling target position, not an object.
        assert_eq!(
            match &list.objects[gattling].modules[gattling_ai].state {
                ModuleState::Ai(ai) => ai.machine.as_ref().unwrap().goal_position,
                _ => panic!("an AI module"),
            },
            [200.0, 300.0, 0.0]
        );

        // A computer player also scans the wide attack area and aims the
        // howitzer at the enemy it finds.
        ctx.players.players[player].set_player_type(PlayerType::Computer, false, false);
        ctx.frame = 18;
        step(list, ctx); // frame 18
        let state = gunship_state(list, ship, module);
        assert_eq!(state.position_to_shoot_at, [200.0, 300.0, 0.0]);
        assert_eq!(
            attack_goal(list, gattling, gattling_ai),
            list.objects[enemy].id
        );
    });
}

#[test]
fn orbit_target_scan_skips_an_enemy_only_partly_clear_of_fog() {
    // `PartitionFilterFreeOfFog` allows only `OBJECTSHROUD_CLEAR`, which
    // `PartitionData::getShroudedStatus` gives only when every cell the
    // object is on is clear; with some cells fogged it is
    // `OBJECTSHROUD_PARTIAL_CLEAR`, and the reticle search passes it by.
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let enemy_team = ctx.players.players[0].default_team.unwrap();
        ctx.players.players[player]
            .relations
            .insert(0, Relationship::Enemies);
        ctx.players.players[0]
            .relations
            .insert(player, Relationship::Enemies);
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunship3",
            team,
            [200.0, 500.0, 130.0],
        );
        iron_dunes_logic::special_power::do_special_power_at_location_with_options(
            list,
            ctx,
            ship,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
            0,
        )
        .unwrap();
        let module = gunship_module(list, ctx, ship);
        spectre::set_overridable_destination(list, ship, module, [260.0, 300.0, 0.0]);
        // In the targeting reticle at (260,300), 209 from the ship: fair.
        let enemy = spawn(
            list,
            ctx,
            b"BigEnemyTarget",
            enemy_team,
            [260.0, 300.0, 0.0],
        );
        list.partition.reveal_map_for_player_permanently(player);
        ctx.frame = 8;
        step(list, ctx); // frame 8: no scan; the partition places the target
        let cells = list.partition.data[enemy].as_ref().unwrap().cells.clone();
        assert!(cells.len() > 1, "the target spans several cells");
        // One of its cells fogged, the rest clear.
        let fogged = cells[0];
        list.partition.cells[fogged].shroud[player].current = 0;

        ctx.frame = 9;
        step(list, ctx); // frame 9: partly clear, so no target
        let state = gunship_state(list, ship, module);
        let gattling = list.find(state.gattling_id).unwrap();
        let gattling_ai = pathfind::ai_module(list, gattling).unwrap();
        assert_eq!(attack_goal(list, gattling, gattling_ai), INVALID_ID);

        // Wholly clear again, it is the gattling's target at the next scan.
        list.partition.cells[fogged].shroud[player].current = -1;
        ctx.frame = 18;
        step(list, ctx); // frame 18
        assert_eq!(
            attack_goal(list, gattling, gattling_ai),
            list.objects[enemy].id
        );
    });
}

fn attack_goal(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> iron_dunes_logic::object::ObjectId {
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => match ai.machine.as_ref().map(|m| &m.state) {
            Some(AiStateId::Attack(attack)) => attack.goal,
            _ => INVALID_ID,
        },
        _ => panic!("an AI module"),
    }
}

fn shell_count(list: &ObjectList, ctx: &NewObjectContext<'_>) -> usize {
    list.objects
        .iter()
        .filter(|o| o.id != INVALID_ID && ctx.things.templates[o.template].name == b"TestShell")
        .count()
}

#[test]
fn wrong_power_is_declined_and_a_second_intent_replaces_the_gattling_id() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let ship = spawn(
            list,
            ctx,
            b"AirF_AmericaJetSpectreGunship3",
            team,
            [200.0, 500.0, 130.0],
        );
        let module = gunship_module(list, ctx, ship);
        let data = gunship_data(ctx, list, ship, module);
        assert!(!spectre::gunship_initiate_intent(
            list,
            ctx,
            ship,
            module,
            data,
            b"SuperweaponSpectreGunship",
            Some([200.0, 300.0, 0.0]),
            iron_dunes_logic::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
        )
        .unwrap());
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Idle);
        assert_eq!(state.gattling_id, INVALID_ID);

        let data = gunship_data(ctx, list, ship, module);
        assert!(spectre::gunship_initiate_intent(
            list,
            ctx,
            ship,
            module,
            data,
            b"AirF_SuperweaponSpectreGunship",
            Some([200.0, 300.0, 0.0]),
            iron_dunes_logic::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
        )
        .unwrap());
        let state = gunship_state(list, ship, module);
        assert_eq!(state.status, GunshipStatus::Inserting);
        let first = list.find(state.gattling_id).unwrap();
        assert_ne!(list.objects[first].disabled_mask & (1 << 4), 0); // PARALYZED

        // HelixContain::addToContain: the first portable structure rides
        // off the contained list and becomes the designated structure.
        let contain = list.objects[ship]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(c) => Some(c),
                _ => None,
            })
            .expect("a HelixContain");
        assert_eq!(contain.portable_structure_id, Some(list.objects[first].id));
        assert!(contain.contained.is_empty());
        assert_eq!(list.objects[first].contained_by, Some(ship));

        let data = gunship_data(ctx, list, ship, module);
        assert!(spectre::gunship_initiate_intent(
            list,
            ctx,
            ship,
            module,
            data,
            b"AirF_SuperweaponSpectreGunship",
            Some([200.0, 300.0, 0.0]),
            iron_dunes_logic::particle_uplink::COMMAND_FIRED_BY_SCRIPT,
        )
        .unwrap());
        let state = gunship_state(list, ship, module);
        let second = list.find(state.gattling_id).unwrap();
        assert_ne!(second, first);
        // The old gattling is disowned, not destroyed; the new one falls
        // back to the contained list of the Helix.
        assert!(list.objects[first].id != INVALID_ID);
        let contain = list.objects[ship]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(c) => Some(c),
                _ => None,
            })
            .expect("a HelixContain");
        assert_eq!(contain.portable_structure_id, Some(list.objects[first].id));
        assert_eq!(contain.contained, vec![second]);
        assert_ne!(list.objects[second].disabled_mask & (1 << 4), 0);
    });
}

/// `SpectreGunshipDeploymentUpdate` ends by selecting the new gunship for
/// the command centre's controller (`SpectreGunshipDeploymentUpdate.cpp:
/// 245`). `GameLogic::selectObject` builds and destroys a temporary AI
/// group, so the group counter moves, and the player's selection becomes
/// the gunship alone. In 00-41-30 at frame 21610 retail's group ids ran one
/// ahead of the port's after an AI player's gunship arrived.
#[test]
fn the_deployed_gunship_is_selected_for_its_player() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(
            list,
            ctx,
            b"AirF_AmericaCommandCenter",
            team,
            [500.0, 500.0, 0.0],
        );
        grant_deployment_sciences(list, ctx, center, player);
        let groups_before = list.ai_groups.next_group_id();
        iron_dunes_logic::special_power::do_special_power_at_location(
            list,
            ctx,
            center,
            b"AirF_SuperweaponSpectreGunship",
            [200.0, 300.0, 0.0],
        )
        .unwrap();
        let ship = (0..list.objects.len())
            .find(|&o| {
                list.objects[o].id != INVALID_ID
                    && ctx.things.templates[list.objects[o].template].name
                        == b"AirF_AmericaJetSpectreGunship3"
            })
            .expect("a gunship");
        assert!(
            list.ai_groups.next_group_id() > groups_before,
            "selecting the gunship takes a group id"
        );
        assert_eq!(
            list.selections.current(player).map(|s| s.ids().to_vec()),
            Some(vec![list.objects[ship].id]),
            "the player's selection is the gunship"
        );
    });
}
