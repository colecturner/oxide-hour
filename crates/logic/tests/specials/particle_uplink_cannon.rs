// `ParticleUplinkCannonUpdate` through INI objects: the charge statuses of
// the retail America cannon's timing, the script-fired S-curve, its damage
// pulse and its decay, the manual beam drive and a scripted waypoint path.
// Reference: reference/ea-ParticleUplinkCannonUpdate.cpp, reference/ea-LaserUpdate.cpp.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{ModuleData, ParticleUplinkCannonUpdateModuleData};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::{
    do_special_power_at_location, do_special_power_using_waypoints, set_overridable_destination,
    LaserStatus, Uplink, UplinkStatus,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

/// The retail America cannon's timing and the test cannon: the latter is
/// short enough to follow frame by frame, with the same original-derived
/// beam and swath arithmetic.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponParticleUplinkCannon
  ReloadTime = 240000 ; in milliseconds, as the retail America power
End
SpecialPower TestUplinkPower
  ReloadTime = 0
End
Object ParticleUplinkCannon_OrbitalLaser
  KindOf = IMMOBILE
  Draw = W3DLaserDraw ModuleTag_Draw
    NumBeams = 12
    InnerBeamWidth = 0.6
    OuterBeamWidth = 26.0
  End
  ClientUpdate = LaserUpdate ModuleTag_Update
  End
End
Object AmericaParticleCannonUplink
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_11
    SpecialPowerTemplate = SuperweaponParticleUplinkCannon
    UpdateModuleStartsAttack = Yes
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_12
    SpecialPowerTemplate            = SuperweaponParticleUplinkCannon
    BeginChargeTime                 = 5000
    RaiseAntennaTime                = 4667
    ReadyDelayTime                  = 2000
    TotalFiringTime                 = 10000
    DamagePerSecond                 = 400
    TotalDamagePulses               = 40
    WidthGrowTime                   = 2000
    BeamTravelTime                  = 2500
    DamageType                      = PARTICLE_BEAM
    DamageRadiusScalar              = 3.4
    RevealRange                     = 50.0
    OuterEffectBoneName             = FX
    OuterEffectNumBones             = 5
    ConnectorBoneName               = FXConnector
    FireBoneName                    = FXMain
    ParticleBeamLaserName           = ParticleUplinkCannon_OrbitalLaser
    GroundHitFX                     = FX_ParticleUplinkCannon_BeamHitsGround
    BeamLaunchFX                    = FX_ParticleUplinkCannon_BeamLaunchIteration
    SwathOfDeathDistance            = 200.0
    SwathOfDeathAmplitude           = 50.0
    ManualDrivingSpeed              = 20
    ManualFastDrivingSpeed          = 40
    PoweringUpSoundLoop             = ParticleUplinkCannon_PowerupSoundLoop
    UnpackToIdleSoundLoop           = ParticleUplinkCannon_UnpackToIdleSoundLoop
    FiringToPackSoundLoop           = ParticleUplinkCannon_FiringToPackSoundLoop
    GroundAnnihilationSoundLoop     = ParticleUplinkCannon_GroundAnnihilationSoundLoop
    DamagePulseRemnantObjectName    = ParticleUplinkCannonTrailRemnant
  End
  Geometry = BOX
  GeometryMajorRadius = 64
  GeometryMinorRadius = 38
  GeometryHeight = 38
End
Object TestUplinkCannon
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = TestUplinkPower
    UpdateModuleStartsAttack = Yes
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_Uplink
    SpecialPowerTemplate            = TestUplinkPower
    BeginChargeTime                 = 0
    RaiseAntennaTime                = 0
    ReadyDelayTime                  = 0
    TotalFiringTime                 = 4000
    DamagePerSecond                 = 10
    TotalDamagePulses               = 1
    WidthGrowTime                   = 0
    BeamTravelTime                  = 0
    DamageType                      = PARTICLE_BEAM
    DamageRadiusScalar              = 1.0
    ParticleBeamLaserName           = ParticleUplinkCannon_OrbitalLaser
    TotalScorchMarks                = 1
    ScorchMarkScalar                = 1.0
    SwathOfDeathDistance            = 200.0
    SwathOfDeathAmplitude           = 50.0
    ManualDrivingSpeed              = 20
    ManualFastDrivingSpeed          = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestUplinkRemnant
  KindOf = IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestNoBeamUplinkCannon
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = TestUplinkPower
    UpdateModuleStartsAttack = Yes
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_Uplink
    SpecialPowerTemplate            = TestUplinkPower
    BeginChargeTime                 = 0
    RaiseAntennaTime                = 0
    ReadyDelayTime                  = 0
    TotalFiringTime                 = 4000
    DamagePerSecond                 = 10
    TotalDamagePulses               = 1
    WidthGrowTime                   = 0
    BeamTravelTime                  = 0
    DamageType                      = PARTICLE_BEAM
    DamageRadiusScalar              = 1.0
    TotalScorchMarks                = 1
    ScorchMarkScalar                = 1.0
    SwathOfDeathDistance            = 200.0
    SwathOfDeathAmplitude           = 50.0
    ManualDrivingSpeed              = 20
    ManualFastDrivingSpeed          = 40
    DamagePulseRemnantObjectName    = TestUplinkRemnant
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestUplinkTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

fn with_game<F>(waypoints: Vec<Waypoint>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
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
        waypoints: &waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![16; 81 * 81],
        boundaries: vec![(80, 80)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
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
    f(&mut list, &mut ctx);
    let _ = human;
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap()
}

fn uplink_data<'a>(
    ctx: &NewObjectContext<'a>,
    template: usize,
) -> &'a ParticleUplinkCannonUpdateModuleData {
    let nugget = ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find(|nugget| {
            matches!(
                ctx.things.module_data[nugget.data].data,
                ModuleData::ParticleUplinkCannonUpdate(_)
            )
        })
        .expect("a ParticleUplinkCannonUpdate");
    match &ctx.things.module_data[nugget.data].data {
        ModuleData::ParticleUplinkCannonUpdate(data) => data,
        _ => unreachable!(),
    }
}

fn uplink(list: &ObjectList, object: usize) -> &Uplink {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Uplink(uplink) => Some(uplink),
            _ => None,
        })
        .expect("a ParticleUplinkCannonUpdate")
}

fn uplink_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Uplink(_)))
        .expect("a ParticleUplinkCannonUpdate")
}

/// Update through `frame`, leaving the state the module set there.
fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame <= frame {
        update_objects(list, ctx).unwrap();
    }
}

fn close(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 0.01,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn retail_ini_values_drive_the_charge_statuses() {
    with_game(Vec::new(), |list, ctx| {
        let cannon_template = template(ctx, b"AmericaParticleCannonUplink");
        let data = uplink_data(ctx, cannon_template);
        // INI durations are milliseconds and become frames.
        assert_eq!(data.begin_charge_frames, 150);
        assert_eq!(data.raise_antenna_frames, 141);
        assert_eq!(data.ready_delay_frames, 60);
        assert_eq!(data.total_firing_frames, 300);
        assert_eq!(data.width_grow_frames, 60);
        assert_eq!(data.beam_travel_frames, 75);
        assert_eq!(data.damage_per_second, 400.0);
        assert_eq!(data.total_damage_pulses, 40);
        assert_eq!(data.damage_radius_scalar, 3.4);
        assert_eq!(data.swath_of_death_distance, 200.0);
        assert_eq!(data.swath_of_death_amplitude, 50.0);
        assert_eq!(data.manual_driving_speed, 20.0);
        assert_eq!(data.manual_fast_driving_speed, 40.0);
        // The retail object omits these, so the constructor's defaults
        // remain.
        assert_eq!(data.total_scorch_marks, 0);
        assert_eq!(data.scorch_mark_scalar, 1.0);
        assert_eq!(data.frames_between_launch_fx_refresh, 30);
        assert_eq!(data.double_click_to_fast_drive_delay, 500);

        let team = ctx.players.players[1].default_team.unwrap();
        let object = spawn(list, ctx, b"AmericaParticleCannonUplink", team);
        advance_to(list, ctx, 1);
        assert_eq!(uplink(list, object).status, UplinkStatus::Idle);

        // `readyToFireFrame` is the power's 240000 ms reload, or 7200
        // frames; the charge begins 5+4.667+2 seconds before it.
        ctx.frame = 6849;
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink(list, object).status, UplinkStatus::Charging);
        ctx.frame = 6999;
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink(list, object).status, UplinkStatus::Preparing);
        ctx.frame = 7140;
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink(list, object).status, UplinkStatus::AlmostReady);
        ctx.frame = 7200;
        update_objects(list, ctx).unwrap();
        assert_eq!(uplink(list, object).status, UplinkStatus::ReadyToFire);
    });
}

#[test]
fn a_script_fired_cannon_swaths_damages_and_decays() {
    with_game(Vec::new(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let cannon = spawn(list, ctx, b"TestUplinkCannon", team);
        let target = spawn(list, ctx, b"TestUplinkTarget", team);
        let damage_target = spawn(list, ctx, b"TestUplinkTarget", team);
        set_position(list, ctx, cannon, [0.0, 0.0, 0.0]).unwrap();
        set_position(list, ctx, target, [200.0, 0.0, 0.0]).unwrap();
        // The first pulse is at the swath's starting offset, 100 before the
        // target axis.
        set_position(list, ctx, damage_target, [100.0, 0.0, 0.0]).unwrap();

        do_special_power_at_location(list, ctx, cannon, b"TestUplinkPower", [200.0, 0.0, 0.0])
            .unwrap();
        assert_eq!(uplink(list, cannon).start_attack_frame, 1);
        assert_eq!(uplink(list, cannon).start_decay_frame, 121);
        assert!(!uplink(list, cannon).manual_target_mode);
        assert!(!uplink(list, cannon).scripted_waypoint_mode);

        // The beam is born at frame 1 and its first damage pulse lands at
        // once: (4000 ms / 30) seconds * 10 damage / one pulse = 40. The
        // S curve starts half its 200-unit distance before the target axis.
        advance_to(list, ctx, 1);
        close(uplink(list, cannon).current_target_position[0], 99.999);
        close(uplink(list, cannon).current_target_position[1], 0.4475);
        close(body::health(&list.objects[damage_target]), 960.0);
        close(body::health(&list.objects[target]), 1000.0);

        // One quarter through the 120-frame firing window: the S curve is
        // at x = 150, y = 50 (the original's Matrix3D mirrors y here).
        advance_to(list, ctx, 31);
        close(uplink(list, cannon).current_target_position[0], 150.0);
        close(uplink(list, cannon).current_target_position[1], 50.0);
        close(body::health(&list.objects[damage_target]), 960.0);

        // Halfway: the S curve passes through the target's axis.
        advance_to(list, ctx, 61);
        close(uplink(list, cannon).current_target_position[0], 199.998);
        close(uplink(list, cannon).current_target_position[1], 0.894);

        // The beam dies one width-growth after decay starts (zero here),
        // and the cannon packs away.
        advance_to(list, ctx, 122);
        assert_eq!(uplink(list, cannon).status, UplinkStatus::Packing);
        assert_eq!(uplink(list, cannon).start_attack_frame, 0);
    });
}

#[test]
fn a_missing_beam_stays_born_skips_its_target_and_never_finishes_firing() {
    with_game(Vec::new(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let cannon = spawn(list, ctx, b"TestNoBeamUplinkCannon", team);
        let target = spawn(list, ctx, b"TestUplinkTarget", team);
        set_position(list, ctx, cannon, [0.0, 0.0, 0.0]).unwrap();
        set_position(list, ctx, target, [200.0, 0.0, 0.0]).unwrap();
        let objects = list.objects.len();

        // The cannon has no ParticleBeamLaserName, so
        // `createOrbitToTargetLaser` makes no beam. The original still
        // enters LASERSTATUS_BORN but its update finds no drawable, so it
        // never decays, resets its attack frame or runs its target block.
        do_special_power_at_location(list, ctx, cannon, b"TestUplinkPower", [200.0, 0.0, 0.0])
            .unwrap();
        advance_to(list, ctx, 1);
        assert_eq!(uplink(list, cannon).laser_status, LaserStatus::Born);
        assert!(!uplink(list, cannon).beam_exists);
        assert_eq!(uplink(list, cannon).start_attack_frame, 1);
        assert_eq!(uplink(list, cannon).status, UplinkStatus::Firing);
        assert_eq!(uplink(list, cannon).scorch_marks_made, 0);
        assert_eq!(uplink(list, cannon).damage_pulses_made, 0);
        close(body::health(&list.objects[target]), 1000.0);
        assert_eq!(list.objects.len(), objects);

        advance_to(list, ctx, 61);
        assert_eq!(uplink(list, cannon).laser_status, LaserStatus::Born);
        assert_eq!(uplink(list, cannon).start_attack_frame, 1);
        assert_eq!(uplink(list, cannon).status, UplinkStatus::Firing);
        assert_eq!(uplink(list, cannon).scorch_marks_made, 0);
        assert_eq!(uplink(list, cannon).damage_pulses_made, 0);
        close(body::health(&list.objects[target]), 1000.0);
        assert_eq!(list.objects.len(), objects);

        // Past the orbital death frame the original's missing drawable
        // still stops the laser from dying: it packs away with the attack
        // frame live and no damage pulses or remnants.
        advance_to(list, ctx, 200);
        assert_eq!(uplink(list, cannon).laser_status, LaserStatus::Born);
        assert_eq!(uplink(list, cannon).start_attack_frame, 1);
        assert_eq!(uplink(list, cannon).status, UplinkStatus::Packing);
        assert_eq!(uplink(list, cannon).scorch_marks_made, 0);
        assert_eq!(uplink(list, cannon).damage_pulses_made, 0);
        close(body::health(&list.objects[target]), 1000.0);
        assert_eq!(list.objects.len(), objects);
    });
}

#[test]
fn an_overridable_destination_drives_the_beam_toward_a_new_destination() {
    with_game(Vec::new(), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let cannon = spawn(list, ctx, b"TestUplinkCannon", team);
        set_position(list, ctx, cannon, [0.0, 0.0, 0.0]).unwrap();
        // A script-fired command starts the automatic beam at frame 1.
        ctx.frame = 1;
        do_special_power_at_location(list, ctx, cannon, b"TestUplinkPower", [200.0, 0.0, 0.0])
            .unwrap();
        assert!(!uplink(list, cannon).manual_target_mode);
        assert_eq!(uplink(list, cannon).start_attack_frame, 1);
        assert_eq!(
            uplink(list, cannon).initial_target_position,
            [200.0, 0.0, 0.0]
        );

        // The first update places the automatic swath at its start.
        advance_to(list, ctx, 1);
        let before = uplink(list, cannon).current_target_position;
        close(before[0], 99.999);
        close(before[1], 0.4475);

        // A click on the ground overrides the automatic path and drives the
        // beam like the original's target cursor does.
        let module = uplink_module(list, cannon);
        set_overridable_destination(list, ctx, cannon, module, [300.0, 0.0, 0.0]);
        assert!(uplink(list, cannon).manual_target_mode);
        advance_to(list, ctx, 2);
        // Both click frames start at zero, so the original's unsigned
        // difference is below the double-click delay and the fast 40/s
        // speed applies (40 / 30 frames).
        let after = uplink(list, cannon).current_target_position;
        let dx = after[0] - before[0];
        let dy = after[1] - before[1];
        close((dx * dx + dy * dy).sqrt(), 40.0 / 30.0);
        assert!(after[0] > before[0]);
    });
}

#[test]
fn a_scripted_waypoint_path_advances_with_the_logic_random_link() {
    let waypoints = vec![
        Waypoint {
            id: 5,
            name: b"Start".to_vec(),
            location: [100.0, 0.0, 10.0],
            path_labels: Default::default(),
            bi_directional: false,
            links: vec![1],
        },
        Waypoint {
            id: 6,
            name: b"Middle".to_vec(),
            location: [200.0, 0.0, 10.0],
            path_labels: Default::default(),
            bi_directional: false,
            links: vec![2],
        },
        Waypoint {
            id: 7,
            name: b"End".to_vec(),
            location: [300.0, 0.0, 10.0],
            path_labels: Default::default(),
            bi_directional: false,
            links: vec![2],
        },
    ];
    with_game(waypoints, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let cannon = spawn(list, ctx, b"TestUplinkCannon", team);
        set_position(list, ctx, cannon, [0.0, 0.0, 0.0]).unwrap();
        do_special_power_using_waypoints(list, ctx, cannon, b"TestUplinkPower", 0).unwrap();
        let state = uplink(list, cannon);
        assert!(state.scripted_waypoint_mode);
        assert_eq!(state.initial_target_position, [100.0, 0.0, 10.0]);
        assert_eq!(state.current_target_position, [100.0, 0.0, 10.0]);
        assert_eq!(state.next_dest_waypoint_id, 6);
        assert_eq!(state.override_target_destination, [200.0, 0.0, 10.0]);

        advance_to(list, ctx, 1);
        close(
            uplink(list, cannon).current_target_position[0],
            100.0 + 40.0 / 30.0,
        );

        // At the middle waypoint the link is picked with
        // `GameLogicRandomValue(0, linkCount - 1)`.
        advance_to(list, ctx, 80);
        assert_eq!(uplink(list, cannon).next_dest_waypoint_id, 7);
        assert_eq!(
            uplink(list, cannon).override_target_destination,
            [300.0, 0.0, 10.0]
        );
    });
}
