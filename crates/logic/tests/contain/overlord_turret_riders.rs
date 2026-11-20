//! `OpenContain::putObjAtNextFirePoint` with `PassengersInTurret`: each
//! rider goes to `FIREPOINTnn` on `TURRET_MAIN`, turned about the turret's
//! pristine position by the turret's logic angle, through the container's
//! transform. Without the flag the bone is used directly, and without art
//! the rider falls back to the container's position.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::art::{ArtLibrary, Matrix3D};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

const OBJECTS: &str = "\
Upgrade Upgrade_TestArmor
  Type = OBJECT
  BuildTime = 0
  BuildCost = 0
End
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
Locomotor Tracks
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TREADS
End
Object Rider
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Carrier
  KindOf = VEHICLE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = TANK
      Turret = TURRET_MAIN
    End
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersInTurret = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      MinIdleScanInterval = 9999999
      MaxIdleScanInterval = 9999999
    End
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object CarrierDirect
  KindOf = VEHICLE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = TANK
      Turret = TURRET_MAIN
    End
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersInTurret = No
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      MinIdleScanInterval = 9999999
      MaxIdleScanInterval = 9999999
    End
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object CarrierTilt
  KindOf = VEHICLE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = TILT
    End
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersInTurret = No
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      MinIdleScanInterval = 9999999
      MaxIdleScanInterval = 9999999
    End
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object CarrierOffset
  KindOf = VEHICLE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = OFFSET
      Turret = TURRET_MAIN
    End
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersInTurret = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      MinIdleScanInterval = 9999999
      MaxIdleScanInterval = 9999999
    End
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object CarrierArmored
  KindOf = VEHICLE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = OFFSET
      Turret = TURRET_MAIN
    End
  End
  Draw = W3DModelDraw ModuleTag_Armor
    DefaultConditionState
      Model = None
    End
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersInTurret = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      MinIdleScanInterval = 9999999
      MaxIdleScanInterval = 9999999
    End
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object CarrierUpgradedArmor
  KindOf = VEHICLE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = OFFSET
      Turret = TURRET_MAIN
    End
  End
  Draw = W3DModelDraw ModuleTag_Armor
    DefaultConditionState
      Model = None
    End
    ConditionState = POWER_PLANT_UPGRADED
      Model = ARMOR
      Turret = TURRET_MAIN
    End
  End
  Behavior = PowerPlantUpdate ModuleTag_Rods
    RodsExtendTime = 100
  End
  Behavior = PowerPlantUpgrade ModuleTag_ArmorVisual
    TriggeredBy = Upgrade_TestArmor
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersInTurret = Yes
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      MinIdleScanInterval = 9999999
      MaxIdleScanInterval = 9999999
    End
  End
  Locomotor = SET_NORMAL Tracks
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
";

struct Game {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
}

impl Game {
    fn new() -> Self {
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
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
        Self {
            data,
            keys,
            players,
            teams,
            random: Random::new(1),
        }
    }

    fn run<'a>(
        &'a mut self,
        art: Option<&'a RefCell<ArtLibrary>>,
        f: impl FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    ) {
        let mut list = ObjectList::default();
        let mut ctx = NewObjectContext {
            things: &self.data.things,
            locomotors: &self.data.locomotors,
            players: &mut self.players,
            teams: &mut self.teams,
            name_keys: &mut self.keys,
            random: &mut self.random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &self.data.upgrades,
            commands: &self.data.commands,
            ai_data: &self.data.ai_data,
            weapons: &self.data.weapons,
            ocls: &self.data.ocls,
            fx_lists: &self.data.fx_lists,
            crates: &self.data.crates,
            ranks: &self.data.ranks,
            special_powers: &self.data.special_powers,
            sciences: &self.data.sciences,
            armors: &self.data.armor,
            player_templates: &self.data.player_templates,
            body: BodyGlobals::new(&self.data.global_data),
            minefield: MinefieldGlobals::new(&self.data.global_data),
            terrain: None,
            art,
        };
        pathfind::new_map(&mut list, &ctx);
        f(&mut list, &mut ctx);
    }
}

/// A W3D file of one model and its tree: a root, then each bone with its
/// parent, translation and quaternion.
fn w3d_model(model: &str, bones: &[(&str, u32, [f32; 3], [f32; 4])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, parent, t, q) in bones {
        pivots.push(pivot(n, parent, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// `Art\W3D\TANK.w3d`: `TURRET_MAIN` at local (0, 0, 10) and its child
/// `FIREPOINT01` at (0, 2, 0) relative to it, so (0, 2, 10) in the model.
fn tank_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "TANK",
        &[
            ("TURRET_MAIN", 0, [0.0, 0.0, 10.0], [0.0, 0.0, 0.0, 1.0]),
            ("FIREPOINT01", 1, [0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    );
    let file = "Art\\W3D\\TANK.w3d".to_owned();
    let art = RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(file.as_bytes())
            .then(|| w3d.clone()))
    }));
    art.borrow_mut().standard_public_bones = vec![b"FirePoint".to_vec(), b"TURRET_MAIN".to_vec()];
    art
}

/// `Art\W3D\TILT.w3d`: `FIREPOINT01` at (-10.48, 1.77, -5.2) off the root.
fn tilt_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "TILT",
        &[("FIREPOINT01", 0, [-10.48, 1.77, -5.2], [0.0, 0.0, 0.0, 1.0])],
    );
    let file = "Art\\W3D\\TILT.w3d".to_owned();
    let art = RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(file.as_bytes())
            .then(|| w3d.clone()))
    }));
    art.borrow_mut().standard_public_bones = vec![b"FirePoint".to_vec()];
    art
}

fn ai_module(object: &oxide_hour_logic::object::Object) -> usize {
    object
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn set_turret_angle(list: &mut ObjectList, object: usize, angle: f32) {
    let module = ai_module(&list.objects[object]);
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.turrets[0].as_mut().expect("a main turret").angle = angle;
}

/// Make a carrier at (100, 100, 0), enter one rider, and return both.
fn enter_one(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    carrier_name: &[u8],
    angle: f32,
) -> (usize, usize) {
    let carrier = ctx.things.find_index(carrier_name).unwrap();
    let rider = ctx.things.find_index(b"Rider").unwrap();
    let team = ctx.players.players[1].default_team;
    let carrier = new_object(list, ctx, carrier, team, 0).unwrap();
    let rider = new_object(list, ctx, rider, team, 0).unwrap();
    set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
    set_position(list, ctx, rider, [100.0, 100.0, 0.0]).unwrap();
    set_turret_angle(list, carrier, angle);
    // Past the first frame, when an idle AI snaps to its pathfinder goal
    // cell; the acceptance coordinates are the container's exact position.
    ctx.frame = 2;
    let module = ai_module(&list.objects[rider]);
    ai_enter(list, ctx, rider, module, carrier, CommandSource::Script).unwrap();
    for _ in 0..30 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(carrier) {
            break;
        }
    }
    (carrier, rider)
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

#[test]
fn a_turret_rider_turns_with_the_turret() {
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", std::f32::consts::FRAC_PI_2);
        let o = &list.objects[rider];
        assert_eq!(o.contained_by, Some(carrier));
        assert!(close(o.position, [98.0, 100.0, 10.0]), "{:?}", o.position);
        assert!(
            (o.orientation - std::f32::consts::FRAC_PI_2).abs() < 1e-5,
            "{:?}",
            o.orientation
        );
    });
}

#[test]
fn a_turret_rider_with_no_turn_sits_on_the_bone() {
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", 0.0);
        let o = &list.objects[rider];
        assert_eq!(o.contained_by, Some(carrier));
        assert!(close(o.position, [100.0, 102.0, 10.0]), "{:?}", o.position);
        assert!(o.orientation.abs() < 1e-5, "{:?}", o.orientation);
    });
}

#[test]
fn an_overlord_not_redirecting_shows_no_pips_even_loaded() {
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", 0.0);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        // `OverlordContain::getContainerPipsToShow` is false without a
        // redirected contain, whatever rides in it.
        assert_eq!(
            oxide_hour_logic::client::container_pips(list, ctx, carrier),
            None
        );
    });
}

#[test]
fn without_passengers_in_turret_the_fire_point_is_used_directly() {
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"CarrierDirect", std::f32::consts::FRAC_PI_2);
        let o = &list.objects[rider];
        assert_eq!(o.contained_by, Some(carrier));
        // The same bone in model space, without the turret's quarter turn.
        assert!(close(o.position, [100.0, 102.0, 10.0]), "{:?}", o.position);
        assert!(o.orientation.abs() < 1e-5, "{:?}", o.orientation);
    });
}

#[test]
fn without_art_a_turret_rider_falls_back_to_the_container() {
    let mut game = Game::new();
    game.run(None, |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", std::f32::consts::FRAC_PI_2);
        let o = &list.objects[rider];
        assert_eq!(o.contained_by, Some(carrier));
        assert!(close(o.position, [100.0, 100.0, 0.0]), "{:?}", o.position);
    });
}

/// `Thing::convertBonePosToWorldPos` inlines `Matrix3D::mul`, which sums a
/// row's second and third products before the first (e5 at frame 21717:
/// an Avenger's laser turret one bit off in height).
#[test]
fn a_fire_point_on_a_tilted_container_sums_as_retail() {
    let mut game = Game::new();
    let art = tilt_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"CarrierTilt", 0.0);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        let bits = |v: [u32; 3]| v.map(f32::from_bits);
        // An Avenger's pitched and rolled rotation from that frame.
        let r = [
            bits([0xBEA64AD4, 0x3F67FB36, 0x3E8AABAD]),
            bits([0xBF71BBB8, 0xBE96C69D, 0xBE169B9B]),
            bits([0xBD5B381C, 0xBE9B668A, 0x3F7389D3]),
        ];
        list.objects[carrier].rotation = Some(r);
        set_position(list, ctx, carrier, [100.0, 100.0, 1.0]).unwrap();
        let p = [100.0, 100.0, 1.0];
        let t = Matrix3D([0, 1, 2].map(|i| [r[i][0], r[i][1], r[i][2], p[i]]));
        let mut bone = Matrix3D::IDENTITY;
        bone.translate([-10.48, 1.77, -5.2]);
        let retail = Matrix3D::multiply_retail(&t, &bone).translation();
        let plain = Matrix3D::multiply(&t, &bone).translation();
        assert_ne!(retail[2].to_bits(), plain[2].to_bits());
        assert_eq!(
            list.objects[rider].position.map(f32::to_bits),
            retail.map(f32::to_bits)
        );
    });
}

/// `Object::getSingleLogicalBonePositionOnTurret` builds the bone's logic
/// transform with `Matrix3D::mul` and puts it in the world through
/// `convertBonePosToWorldPos`; both sum as `Matrix3D::mul` is compiled
/// (sw12craft x2 at frame 13134: a Paladin's laser turret one bit off).
#[test]
fn a_turret_fire_point_on_a_tilted_container_sums_as_retail() {
    let bits = |v: [u32; 3]| v.map(f32::from_bits);
    let r = [
        bits([0xBEA64AD4, 0x3F67FB36, 0x3E8AABAD]),
        bits([0xBF71BBB8, 0xBE96C69D, 0xBE169B9B]),
        bits([0xBD5B381C, 0xBE9B668A, 0x3F7389D3]),
    ];
    let p = [1745.3, 3651.7, 61.875];
    let t = Matrix3D([0, 1, 2].map(|i| [r[i][0], r[i][1], r[i][2], p[i]]));
    let mut bone = Matrix3D::IDENTITY;
    bone.translate([0.0, 2.0, 10.0]);
    let at = |angle: f32| {
        let mut turn = Matrix3D::IDENTITY;
        turn.translate([0.0, 0.0, 10.0]);
        turn.pre_rotate_z(angle);
        turn.translate([0.0, 0.0, -10.0]);
        let retail = Matrix3D::multiply_retail(&t, &Matrix3D::multiply_retail(&turn, &bone));
        let plain = Matrix3D::multiply(&t, &Matrix3D::multiply(&turn, &bone));
        (retail.translation(), plain.translation())
    };
    // The first turret angle, in tenths of a radian, where the two orders
    // round differently.
    let angle = (1..64)
        .map(|k| k as f32 * 0.1)
        .find(|&a| {
            let (retail, plain) = at(a);
            retail.map(f32::to_bits) != plain.map(f32::to_bits)
        })
        .expect("an angle where the sums differ");
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", angle);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        list.objects[carrier].rotation = Some(r);
        set_position(list, ctx, carrier, p).unwrap();
        assert_eq!(
            list.objects[rider].position.map(f32::to_bits),
            at(angle).0.map(f32::to_bits)
        );
    });
}

/// `convertBonePosToWorldPos` runs on the x87 with 24-bit precision: a
/// product below `f32::MIN_POSITIVE` keeps its full significand until the
/// store, where an `f32` product would already be denormal. An Overlord's
/// tilt drifts to denormal entries in its Z row, and its turret rider
/// takes the whole fire point transform (sw12craft x2 at frame 15731: a
/// propaganda tower's Z row one bit off).
#[test]
fn a_turret_fire_point_on_a_denormal_tilt_rounds_as_the_x87() {
    let bits = |v: [u32; 3]| v.map(f32::from_bits);
    // The tower's rotation at that frame, as the Overlord's.
    let r = [
        bits([0xBF077083, 0xBF593CCF, 0x80D8AFC2]),
        bits([0x3F593CCF, 0xBF077083, 0x80E25474]),
        bits([0x004D6B6C, 0x8117CF3B, 0x3F800000]),
    ];
    let p = [2769.4, 1945.1, 57.87];
    let t = Matrix3D([0, 1, 2].map(|i| [r[i][0], r[i][1], r[i][2], p[i]]));
    let mut bone = Matrix3D::IDENTITY;
    bone.translate([0.0, 2.0, 10.0]);
    let at = |angle: f32| {
        let mut turn = Matrix3D::IDENTITY;
        turn.translate([0.0, 0.0, 10.0]);
        turn.pre_rotate_z(angle);
        turn.translate([0.0, 0.0, -10.0]);
        let logic = Matrix3D::multiply_retail_x87(&turn, &bone);
        let x87 = Matrix3D::multiply_retail_x87(&t, &logic);
        let f32s = Matrix3D::multiply_retail(&t, &Matrix3D::multiply_retail(&turn, &bone));
        (x87, f32s)
    };
    let rotation = |m: &Matrix3D| m.0.map(|row| [row[0], row[1], row[2]].map(f32::to_bits));
    let angle = (1..64)
        .map(|k| k as f32 * 0.1)
        .find(|&a| {
            let (x87, f32s) = at(a);
            rotation(&x87) != rotation(&f32s)
        })
        .expect("an angle where the roundings differ");
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", angle);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        list.objects[carrier].rotation = Some(r);
        set_position(list, ctx, carrier, p).unwrap();
        let got = list.objects[rider]
            .rotation
            .expect("a rider with the whole transform")
            .map(|row| row.map(f32::to_bits));
        assert_eq!(got, rotation(&at(angle).0));
    });
}

/// `getSingleLogicalBonePositionOnTurret`'s `turnAdjustment` starts as the
/// literal identity, and the compiler folds `In_Place_Pre_Rotate_Z`'s third
/// column to `+0.0`. With the turret past -pi/2 (sine and cosine both
/// negative) the generic sum gives `-0.0` in its second row, and the
/// rider's first row then ends in `+0.0` instead of retail's `-0.0`
/// (ShockWave crafted a4 at frame 32300: an Overlord's propaganda tower).
#[test]
fn a_turret_turned_past_a_quarter_back_keeps_retail_signed_zeros() {
    let bits = |v: [u32; 3]| v.map(f32::from_bits);
    // The Overlord's flat rotation at that frame, a negative zero included.
    let r = [
        bits([0xBF7FB23E, 0xBD4778B4, 0x80000000]),
        bits([0x3D4778B4, 0xBF7FB23E, 0x00000000]),
        bits([0x00000000, 0x00000000, 0x3F800000]),
    ];
    let p = [2512.5, 1327.15, 12.5];
    let angle = f32::from_bits(0xBFDC4A7E);
    let mut game = Game::new();
    let art = tank_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"Carrier", angle);
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        list.objects[carrier].rotation = Some(r);
        set_position(list, ctx, carrier, p).unwrap();
        let got = list.objects[rider]
            .rotation
            .expect("a rider with the whole transform");
        assert_eq!(got[0][2].to_bits(), 0x8000_0000, "{got:?}");
    });
}

/// `Art\W3D\OFFSET.w3d`: `TURRET_MAIN` at (4, 0, 10) off the model's
/// origin and its child `FIREPOINT01` at (0, 2, 0) relative to it, so
/// (4, 2, 10) in the model.
fn offset_turret_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "OFFSET",
        &[
            ("TURRET_MAIN", 0, [4.0, 0.0, 10.0], [0.0, 0.0, 0.0, 1.0]),
            ("FIREPOINT01", 1, [0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    );
    let file = "Art\\W3D\\OFFSET.w3d".to_owned();
    let art = RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(file.as_bytes())
            .then(|| w3d.clone()))
    }));
    art.borrow_mut().standard_public_bones = vec![b"FirePoint".to_vec(), b"TURRET_MAIN".to_vec()];
    art
}

#[test]
fn a_turret_rider_turns_about_the_turret_bone() {
    let mut game = Game::new();
    let art = offset_turret_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"CarrierOffset", std::f32::consts::FRAC_PI_2);
        let o = &list.objects[rider];
        assert_eq!(o.contained_by, Some(carrier));
        // (0, 2) off the turret at (4, 0), turned a quarter: (-2, 0).
        assert!(close(o.position, [102.0, 100.0, 10.0]), "{:?}", o.position);
    });
}

/// `Drawable::getProjectileLaunchOffset` with no launch transform asks every
/// draw module, and each zeroes and resets `turretRotPos`, so the last
/// module's answer stands. A second module whose state names no turret bone
/// (as ShockWave's Emperor's armor art) leaves it zero, and the rider turns
/// about the model's origin (sw18craft c4-destruction-quit-3v3 at 16202).
#[test]
fn a_last_draw_module_without_a_turret_bone_turns_riders_about_the_origin() {
    let mut game = Game::new();
    let art = offset_turret_art();
    game.run(Some(&art), |list, ctx| {
        let (carrier, rider) = enter_one(list, ctx, b"CarrierArmored", std::f32::consts::FRAC_PI_2);
        let o = &list.objects[rider];
        assert_eq!(o.contained_by, Some(carrier));
        // (4, 2) off the origin, turned a quarter: (-2, 4).
        assert!(close(o.position, [98.0, 104.0, 10.0]), "{:?}", o.position);
    });
}

/// `OFFSET.w3d` as above, and `ARMOR.w3d`, whose `TURRET_MAIN` is at
/// (-4, 0, 10).
fn armored_art() -> RefCell<ArtLibrary> {
    let offset = w3d_model(
        "OFFSET",
        &[
            ("TURRET_MAIN", 0, [4.0, 0.0, 10.0], [0.0, 0.0, 0.0, 1.0]),
            ("FIREPOINT01", 1, [0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    );
    let armor = w3d_model(
        "ARMOR",
        &[("TURRET_MAIN", 0, [-4.0, 0.0, 10.0], [0.0, 0.0, 0.0, 1.0])],
    );
    let art = RefCell::new(ArtLibrary::new(move |name| {
        Ok(if name.eq_ignore_ascii_case(b"Art\\W3D\\OFFSET.w3d") {
            Some(offset.clone())
        } else if name.eq_ignore_ascii_case(b"Art\\W3D\\ARMOR.w3d") {
            Some(armor.clone())
        } else {
            None
        })
    }));
    art.borrow_mut().standard_public_bones = vec![b"FirePoint".to_vec(), b"TURRET_MAIN".to_vec()];
    art
}

/// `PowerPlantUpdate` sets the drawable's `POWER_PLANT_UPGRADED` once its
/// rods have extended (ShockWave's Emperor shows its armor art so after
/// `Upgrade_TankLightArmor`). The armor module's state for it names the
/// turret bone of its own model, and as the last draw module its answer is
/// the pivot riders turn about (sw13craft y1-flame-4v4 at 23454).
#[test]
fn an_upgraded_last_draw_module_turns_riders_about_its_own_turret_bone() {
    let mut game = Game::new();
    let art = armored_art();
    game.run(Some(&art), |list, ctx| {
        let key = ctx.name_keys.name_to_key(b"Upgrade_TestArmor");
        let bit = ctx
            .upgrades
            .templates
            .iter()
            .find(|upgrade| upgrade.name_key == key)
            .expect("the test upgrade")
            .mask_bit;
        ctx.players.players[1].upgrades_completed |= 1 << bit;
        let (carrier, rider) = enter_one(
            list,
            ctx,
            b"CarrierUpgradedArmor",
            std::f32::consts::FRAC_PI_2,
        );
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        let upgraded = oxide_hour_logic::art::condition_bit("POWER_PLANT_UPGRADED");
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
        }
        let condition = oxide_hour_logic::art::model_condition(list, ctx, carrier).unwrap();
        assert_ne!(condition & upgraded, 0);
        // A move redeploys the rider: (4, 2) off the armor's turret at
        // (-4, 0) is (8, 2), turned a quarter (-2, 8), back at (-6, 8).
        set_position(list, ctx, carrier, [100.0, 100.0, 0.0]).unwrap();
        let o = &list.objects[rider];
        assert!(close(o.position, [94.0, 108.0, 10.0]), "{:?}", o.position);
    });
}
