// `ParticleUplinkCannonUpdate`'s manual retarget entry through real INI
// objects and the object lifecycle: only the uplink module for the named
// power changes, a disabled object and an unknown power do nothing, and a
// retargeted beam drives toward the new destination.
// Reference: reference/ea-ParticleUplinkCannonUpdate.cpp:369-378.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::particle_uplink::{retarget_manual_destination, Uplink};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::do_special_power_at_location;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

/// A dual-power cannon whose two uplink modules let the retarget find prove
/// it picks the module by `SpecialPowerTemplate`, and a single-power cannon
/// with the original's short firing timing for the driven-beam check.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponParticleUplinkCannon
  ReloadTime = 240000
End
SpecialPower TestUplinkPower
  ReloadTime = 0
End
SpecialPower TestOtherUplinkPower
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
Object TestDualUplinkCannon
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_MainPower
    SpecialPowerTemplate = SuperweaponParticleUplinkCannon
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbility ModuleTag_OtherPower
    SpecialPowerTemplate = TestOtherUplinkPower
    UpdateModuleStartsAttack = Yes
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_MainUplink
    SpecialPowerTemplate            = SuperweaponParticleUplinkCannon
  End
  Behavior = ParticleUplinkCannonUpdate ModuleTag_OtherUplink
    SpecialPowerTemplate            = TestOtherUplinkPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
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
    let waypoints: Vec<Waypoint> = Vec::new();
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
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap()
}

/// The uplink module that `on_object_created` paired with the power's
/// special power module.
fn uplink_module_for_power(list: &ObjectList, object: usize, power: &[u8]) -> usize {
    let special_power = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(&m.state, ModuleState::SpecialPower(timer) if timer.power == power))
        .expect("a special power module");
    list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                &m.state,
                ModuleState::Uplink(uplink)
                    if uplink.special_power_module == Some(special_power)
            )
        })
        .expect("a ParticleUplinkCannonUpdate")
}

fn uplink(list: &ObjectList, object: usize, module: usize) -> &Uplink {
    let ModuleState::Uplink(uplink) = &list.objects[object].modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    uplink
}

fn set_driving_click_frames(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    last: u32,
    second_last: u32,
) {
    let ModuleState::Uplink(uplink) = &mut list.objects[object].modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    uplink.last_driving_click_frame = last;
    uplink.second_last_driving_click_frame = second_last;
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
fn retargets_only_the_matching_uplink_module() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let object = spawn(list, ctx, b"TestDualUplinkCannon", team);
        let main = uplink_module_for_power(list, object, b"SuperweaponParticleUplinkCannon");
        let other = uplink_module_for_power(list, object, b"TestOtherUplinkPower");
        set_driving_click_frames(list, object, main, 11, 4);
        set_driving_click_frames(list, object, other, 21, 8);
        ctx.frame = 100;

        assert!(retarget_manual_destination(
            list,
            ctx,
            object,
            b"SuperweaponParticleUplinkCannon",
            [321.0, 123.0, 7.0],
        )
        .unwrap());

        let main_state = uplink(list, object, main);
        assert_eq!(main_state.override_target_destination, [321.0, 123.0, 7.0]);
        assert!(main_state.manual_target_mode);
        assert_eq!(main_state.last_driving_click_frame, 100);
        assert_eq!(main_state.second_last_driving_click_frame, 11);

        let other_state = uplink(list, object, other);
        assert_eq!(other_state.override_target_destination, [0.0; 3]);
        assert!(!other_state.manual_target_mode);
        assert_eq!(other_state.last_driving_click_frame, 21);
        assert_eq!(other_state.second_last_driving_click_frame, 8);

        // A power that names no uplink module changes neither one.
        ctx.frame = 101;
        assert!(!retarget_manual_destination(
            list,
            ctx,
            object,
            b"NotAnUplinkPower",
            [9.0, 9.0, 9.0],
        )
        .unwrap());
        let main_state = uplink(list, object, main);
        assert_eq!(main_state.override_target_destination, [321.0, 123.0, 7.0]);
        assert_eq!(main_state.last_driving_click_frame, 100);
        assert_eq!(main_state.second_last_driving_click_frame, 11);
        let other_state = uplink(list, object, other);
        assert_eq!(other_state.override_target_destination, [0.0; 3]);
        assert!(!other_state.manual_target_mode);
    });
}

#[test]
fn a_disabled_or_unknown_power_does_not_retarget() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let object = spawn(list, ctx, b"TestUplinkCannon", team);
        let module = uplink_module_for_power(list, object, b"TestUplinkPower");
        set_driving_click_frames(list, object, module, 13, 7);

        // `Object::doSpecialPowerAtLocation` returns before the module when
        // the object is disabled, and the setter itself checks again.
        list.objects[object].disabled_mask = 1 << 1;
        ctx.frame = 50;
        assert!(!retarget_manual_destination(
            list,
            ctx,
            object,
            b"TestUplinkPower",
            [400.0, 0.0, 0.0],
        )
        .unwrap());
        let state = uplink(list, object, module);
        assert_eq!(state.override_target_destination, [0.0; 3]);
        assert!(!state.manual_target_mode);
        assert_eq!(state.last_driving_click_frame, 13);
        assert_eq!(state.second_last_driving_click_frame, 7);

        list.objects[object].disabled_mask = 0;
        ctx.frame = 51;
        assert!(!retarget_manual_destination(
            list,
            ctx,
            object,
            b"UnknownUplinkPower",
            [400.0, 0.0, 0.0],
        )
        .unwrap());
        let state = uplink(list, object, module);
        assert_eq!(state.override_target_destination, [0.0; 3]);
        assert!(!state.manual_target_mode);
        assert_eq!(state.last_driving_click_frame, 13);
        assert_eq!(state.second_last_driving_click_frame, 7);

        // The same module retargets once enabled and named.
        assert!(retarget_manual_destination(
            list,
            ctx,
            object,
            b"TestUplinkPower",
            [400.0, 0.0, 0.0],
        )
        .unwrap());
        let state = uplink(list, object, module);
        assert_eq!(state.override_target_destination, [400.0, 0.0, 0.0]);
        assert!(state.manual_target_mode);
        assert_eq!(state.last_driving_click_frame, 51);
        assert_eq!(state.second_last_driving_click_frame, 13);
    });
}

#[test]
fn a_retargeted_beam_drives_toward_the_new_destination() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let object = spawn(list, ctx, b"TestUplinkCannon", team);
        let module = uplink_module_for_power(list, object, b"TestUplinkPower");
        set_position(list, ctx, object, [0.0, 0.0, 0.0]).unwrap();

        // A script-fired command starts the automatic S-curve toward 200.
        ctx.frame = 1;
        do_special_power_at_location(list, ctx, object, b"TestUplinkPower", [200.0, 0.0, 0.0])
            .unwrap();
        assert!(!uplink(list, object, module).manual_target_mode);
        advance_to(list, ctx, 1);
        let before = uplink(list, object, module).current_target_position;
        close(before[0], 99.999);
        assert_eq!(ctx.frame, 2);

        // Retargeting the live power to the cannon's own position drives the
        // beam left, away from the automatic path's rightward motion.
        assert!(retarget_manual_destination(
            list,
            ctx,
            object,
            b"TestUplinkPower",
            [0.0, 0.0, 0.0],
        )
        .unwrap());
        assert!(uplink(list, object, module).manual_target_mode);
        assert_eq!(
            uplink(list, object, module).override_target_destination,
            [0.0, 0.0, 0.0]
        );

        advance_to(list, ctx, 2);
        let after = uplink(list, object, module).current_target_position;
        let dx = after[0] - before[0];
        let dy = after[1] - before[1];
        close((dx * dx + dy * dy).sqrt(), 40.0 / 30.0);
        assert!(
            after[0] < before[0],
            "the beam drove toward the new destination"
        );
    });
}
