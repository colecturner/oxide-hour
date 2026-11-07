//! `Object::crc` and `GameLogic::getCRC`'s object-list prefix, checked
//! against hand-built `XferCRC` transfers in the original's order.
//!
//! See `crates/logic/src/art/object_crc.rs`,
//! `reference/ea-Object.cpp:3885-4017`,
//! `reference/ea-GameLogic.cpp:4054-4059`, `reference/ea-Weapon.cpp:3161-3343`
//! and `reference/ea-XferCRC.cpp:122-178`.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::weapon::{WeaponStore, WeaponTemplate};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::{LoadType, XferCrc};
use iron_dunes_logic::art::object_crc::{crc_object, crc_object_list};
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::capture::UNDETECTED_DEFECTOR;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, Object, ObjectList, INVALID_ID};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::weapon::{Weapon, WeaponStatus};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `OBJECT_STATUS_SOLD`: a public status bit, which is not in
/// `m_privateStatus` and therefore invisible to `Object::crc`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Gun
  MinTargetPitch = -1.0
  MaxTargetPitch = 1.0
  ClipSize = 5
  ShotsPerBarrel = 2
End
Weapon Wide
End
Object TestObject
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1`, both America, as
/// `crates/logic/tests/object.rs` builds one.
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// One freshly made `TestObject`, with its active body at 100 health.
fn make_object(game: &mut Game) -> Object {
    let Game {
        data,
        players,
        teams,
    } = game;
    let template = data.things.find_index(b"TestObject").unwrap();
    let neutral = players.players[0].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players,
        teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: true,
        frame: 0,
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
    let index = new_object(&mut list, &mut ctx, template, Some(neutral), 0).unwrap();
    data.name_keys = keys;
    list.objects.remove(index)
}

fn template<'a>(weapons: &'a WeaponStore, name: &[u8]) -> &'a WeaponTemplate {
    weapons
        .templates
        .iter()
        .find(|weapon| weapon.name == name)
        .unwrap()
}

fn weapon(template: &WeaponTemplate) -> Weapon {
    Weapon {
        template: template.name_key,
        status: WeaponStatus::ReadyToFire,
        ammo_in_clip: 3,
        when_we_can_fire_again: 0x0102_0304,
        pre_attack_finished_frame: 0x1112_1314,
        when_last_reload_started: 0x2122_2324,
        last_fire_frame: 0x3132_3334,
        projectile_stream: 0x4142_4344,
        max_shot_count: 7,
        cur_barrel: 1,
        num_shots_for_cur_barrel: 2,
        scatter_targets_unused: vec![3, 4],
        leech_range_active: false,
    }
}

/// `Xfer::xferAsciiString`: the light `XferCRC` hashes only the string
/// bytes. The length-prefixed version belongs to `XferDeepCRC`, which is not
/// the stored logic CRC (`reference/ea-GameLogic.cpp:4022-4048`).
fn xfer_ascii(crc: &mut XferCrc, value: &[u8]) {
    crc.xfer(value);
}

/// The same rotation `Thing::setOrientation` builds, for expected values.
fn orientation_rotation(angle: f32) -> [[f32; 3]; 3] {
    let cross = |a: [f32; 3], b: [f32; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let z = [0.0, 0.0, 1.0];
    let u = [angle.cos(), angle.sin(), 0.0];
    let y = cross(z, u);
    let x = cross(y, z);
    [[x[0], y[0], z[0]], [x[1], y[1], z[1]], [x[2], y[2], z[2]]]
}

fn transform_bytes(o: &Object) -> [u8; 48] {
    let r = o
        .rotation
        .unwrap_or_else(|| orientation_rotation(o.orientation));
    let p = o.position;
    let matrix = [
        [r[0][0], r[0][1], r[0][2], p[0]],
        [r[1][0], r[1][1], r[1][2], p[1]],
        [r[2][0], r[2][1], r[2][2], p[2]],
    ];
    let mut bytes = [0u8; 48];
    for (i, value) in matrix.iter().flatten().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&value.to_bits().to_le_bytes());
    }
    bytes
}

fn xfer_object(crc: &mut XferCrc, o: &Object, weapons: &WeaponStore, private_status: u8) {
    crc.xfer(&[private_status]);
    crc.xfer(&transform_bytes(o));
    crc.xfer(&o.id.to_le_bytes());
    crc.xfer(&(o.upgrades_completed as u64).to_le_bytes());
    crc.xfer(&o.experience.to_le_bytes());
    crc.xfer(&(o.veterancy_level as i32).to_le_bytes());
    crc.xfer(&body::health(o).to_bits().to_le_bytes());
    crc.xfer(&o.weapon_bonus_condition.to_le_bytes());
    crc.xfer(&1.0f32.to_bits().to_le_bytes());
    for (slot, w) in o.weapon_set.weapons.iter().enumerate() {
        if let Some(w) = w {
            xfer_weapon(crc, w, slot, weapons);
        }
    }
}

fn xfer_weapon(crc: &mut XferCrc, w: &Weapon, slot: usize, weapons: &WeaponStore) {
    let template = weapons.get(w.template).unwrap();
    xfer_ascii(crc, &template.name);
    crc.xfer(&(slot as i32).to_le_bytes());
    crc.xfer(&(w.ammo_in_clip as u32).to_le_bytes());
    crc.xfer(&w.when_we_can_fire_again.to_le_bytes());
    crc.xfer(&w.pre_attack_finished_frame.to_le_bytes());
    crc.xfer(&w.when_last_reload_started.to_le_bytes());
    crc.xfer(&w.last_fire_frame.to_le_bytes());
    crc.xfer(&w.projectile_stream.to_le_bytes());
    crc.xfer(&INVALID_ID.to_le_bytes());
    crc.xfer(&w.max_shot_count.to_le_bytes());
    crc.xfer(&(w.cur_barrel as i32).to_le_bytes());
    crc.xfer(&w.num_shots_for_cur_barrel.to_le_bytes());
    crc.xfer(&(w.scatter_targets_unused.len() as u16).to_le_bytes());
    for target in &w.scatter_targets_unused {
        crc.xfer(&(*target as i32).to_le_bytes());
    }
    let pitch_limited = template.min_target_pitch > -std::f32::consts::PI
        || template.max_target_pitch < std::f32::consts::PI;
    crc.xfer(&[u8::from(pitch_limited)]);
    crc.xfer(&[u8::from(w.leech_range_active)]);
}

fn private_status(o: &Object) -> u8 {
    let mut status = 0;
    if o.effectively_dead {
        status |= 1;
    }
    if o.status & UNDETECTED_DEFECTOR != 0 {
        status |= 2;
    }
    if o.captured {
        status |= 4;
    }
    if o.off_map {
        status |= 8;
    }
    status
}

fn digest_object(o: &Object, weapons: &WeaponStore) -> u32 {
    let mut crc = XferCrc::new();
    xfer_object(&mut crc, o, weapons, private_status(o));
    crc.crc()
}

fn digest_object_with_status(o: &Object, weapons: &WeaponStore, status: u8) -> u32 {
    let mut crc = XferCrc::new();
    xfer_object(&mut crc, o, weapons, status);
    crc.crc()
}

fn digest_list(list: &ObjectList, weapons: &WeaponStore) -> u32 {
    let mut crc = XferCrc::new();
    xfer_ascii(&mut crc, b"MARKER:Objects");
    for o in list.iter_list() {
        xfer_object(&mut crc, o, weapons, private_status(o));
    }
    crc.crc()
}

fn actual_object(o: &Object, weapons: &WeaponStore) -> u32 {
    let mut crc = XferCrc::new();
    crc_object(o, weapons, &mut crc);
    crc.crc()
}

fn actual_list(list: &ObjectList, weapons: &WeaponStore) -> u32 {
    let mut crc = XferCrc::new();
    crc_object_list(list, weapons, &mut crc);
    crc.crc()
}

#[test]
fn an_empty_list_hashes_only_the_marker() {
    let weapons = WeaponStore::default();
    assert_eq!(actual_list(&ObjectList::default(), &weapons), 0xD0B9_2844);

    // Adding the deep-CRC u16 length header shifts the four-byte words and
    // gives a different digest; that is not the stored light logic CRC.
    let mut deep = Vec::new();
    deep.extend((b"MARKER:Objects".len() as u16).to_le_bytes());
    deep.extend(b"MARKER:Objects");
    let mut crc = XferCrc::new();
    crc.xfer(&deep);
    assert_eq!(crc.crc(), 0x97B8_3193);
}

#[test]
fn the_private_status_is_one_byte_in_bit_order() {
    // A single one-byte transfer hashes into the top byte of getCRC.
    for (byte, expected) in [
        (0x01u8, 0x0100_0000),
        (0x02, 0x0200_0000),
        (0x04, 0x0400_0000),
        (0x08, 0x0800_0000),
        (0x0f, 0x0f00_0000),
    ] {
        let mut crc = XferCrc::new();
        crc.xfer(&[byte]);
        assert_eq!(crc.crc(), expected);
    }

    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let mut o = make_object(&mut game);
    o.effectively_dead = false;
    o.status = 0;
    o.captured = false;
    o.off_map = false;

    for (byte, set) in [(0x01u8, 0u8), (0x02, 1), (0x04, 2), (0x08, 3)] {
        o.effectively_dead = set == 0;
        o.status = if set == 1 { UNDETECTED_DEFECTOR } else { 0 };
        o.captured = set == 2;
        o.off_map = set == 3;
        assert_eq!(
            actual_object(&o, &weapons),
            digest_object_with_status(&o, &weapons, byte),
            "private status bit {set}"
        );
        assert_eq!(private_status(&o), byte);
        o.effectively_dead = false;
        o.status = 0;
        o.captured = false;
        o.off_map = false;
    }

    o.effectively_dead = true;
    o.status = UNDETECTED_DEFECTOR;
    o.captured = true;
    o.off_map = true;
    assert_eq!(private_status(&o), 0x0f);
    assert_eq!(
        actual_object(&o, &weapons),
        digest_object_with_status(&o, &weapons, 0x0f)
    );
}

#[test]
fn transform_identity_position_and_rotations_match_the_original() {
    // Identity rotation at (1, 2, 3): 48 bytes in row-major order.
    let mut crc = XferCrc::new();
    let identity = [
        1.0f32, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 2.0, 0.0, 0.0, 1.0, 3.0,
    ];
    let mut bytes = [0u8; 48];
    for (i, value) in identity.iter().enumerate() {
        bytes[i * 4..i * 4 + 4].copy_from_slice(&value.to_bits().to_le_bytes());
    }
    crc.xfer(&bytes);
    assert_eq!(crc.crc(), 0x7E8B_A304);

    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let mut o = make_object(&mut game);
    o.position = [1.0, 2.0, 3.0];
    o.orientation = 0.0;
    o.rotation = None;
    assert_eq!(actual_object(&o, &weapons), digest_object(&o, &weapons));

    let at_origin = {
        o.position = [0.0; 3];
        actual_object(&o, &weapons)
    };
    o.position = [7.0, -8.0, 9.5];
    assert_ne!(actual_object(&o, &weapons), at_origin);

    // A quarter turn from setOrientation, then a whole matrix that must
    // take precedence over the orientation angle.
    o.position = [0.0; 3];
    o.orientation = std::f32::consts::FRAC_PI_2;
    assert_eq!(actual_object(&o, &weapons), digest_object(&o, &weapons));
    let turned = actual_object(&o, &weapons);
    o.rotation = Some([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    assert_eq!(actual_object(&o, &weapons), digest_object(&o, &weapons));
    assert_ne!(actual_object(&o, &weapons), turned);
}

#[test]
fn identity_upgrades_experience_health_and_bonus_fields_hash_alone() {
    let mut crc = XferCrc::new();
    crc.xfer(&0x0102_0304u32.to_le_bytes());
    assert_eq!(crc.crc(), 0x0102_0304);

    let mut crc = XferCrc::new();
    crc.xfer(&0x1122_3344_5566_7788u64.to_le_bytes());
    assert_eq!(crc.crc(), 0xBCEE_2155);

    let mut crc = XferCrc::new();
    crc.xfer(&100.0f32.to_bits().to_le_bytes());
    assert_eq!(crc.crc(), 0x42C8_0000);

    let mut crc = XferCrc::new();
    crc.xfer(&1.0f32.to_bits().to_le_bytes());
    assert_eq!(crc.crc(), 0x3F80_0000);

    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let mut o = make_object(&mut game);
    o.id = 0x0102_0304;
    o.upgrades_completed = 0x1122_3344_5566_7788;
    o.experience = 0x0102_0304;
    o.veterancy_level = 2;
    o.weapon_bonus_condition = 0x2122_2324;
    let body = o.body.unwrap();
    match &mut o.modules[body].state {
        ModuleState::ActiveBody(body) => body.current_health = 100.0,
        _ => panic!("TestObject should have an active body"),
    }
    assert_eq!(body::health(&o), 100.0);
    assert_eq!(actual_object(&o, &weapons), digest_object(&o, &weapons));
}

#[test]
fn only_the_low_64_upgrade_bits_are_hashed() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let mut o = make_object(&mut game);
    o.upgrades_completed = 0x1122_3344_5566_7788;
    let base = actual_object(&o, &weapons);

    o.upgrades_completed |= 1 << 64;
    assert_eq!(actual_object(&o, &weapons), base);

    for bit in 0..64 {
        o.upgrades_completed = 0x1122_3344_5566_7788 ^ (1 << bit);
        assert_ne!(actual_object(&o, &weapons), base, "upgrade bit {bit}");
    }
}

#[test]
fn save_only_object_fields_do_not_change_the_crc() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let mut o = make_object(&mut game);
    let expected = actual_object(&o, &weapons);

    o.name = b"RenamedObject".to_vec();
    o.team = if o.team == 0 { 1 } else { 0 };
    o.original_team_name = b"OtherTeam".to_vec();
    o.status |= OBJECT_STATUS_SOLD;
    o.producer = 0x1234_5678;
    o.builder = 0x2345_6789;
    o.experience_sink = 0x3456_789A;
    o.script_status = 0xFFFF_FFFF;
    o.geometry.height += 10.0;
    o.vision_range += 10.0;
    o.shroud_clearing_range += 10.0;
    o.shroud_range += 10.0;
    o.disabled_till_frame[0] = 99;
    o.disabled_mask = 0xFFFF_FFFF;
    o.contained_by = Some(0);
    o.contained_by_frame = 55;
    o.command_set_override = b"OtherCommandSet".to_vec();

    assert_eq!(actual_object(&o, &weapons), expected);
}

#[test]
fn weapon_fields_are_order_sensitive_and_status_is_invisible() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let gun = template(&weapons, b"Gun").clone();
    let mut o = make_object(&mut game);
    o.weapon_set.weapons[0] = Some(weapon(&gun));
    let expected = digest_object(&o, &weapons);
    assert_eq!(actual_object(&o, &weapons), expected);

    let base = actual_object(&o, &weapons);
    let w = o.weapon_set.weapons[0].as_mut().unwrap();
    w.status = WeaponStatus::OutOfAmmo;
    assert_eq!(actual_object(&o, &weapons), base);

    let changes: [fn(&mut Weapon); 9] = [
        |w| w.ammo_in_clip += 1,
        |w| w.when_we_can_fire_again += 1,
        |w| w.pre_attack_finished_frame += 1,
        |w| w.when_last_reload_started += 1,
        |w| w.last_fire_frame += 1,
        |w| w.max_shot_count += 1,
        |w| w.cur_barrel += 1,
        |w| w.num_shots_for_cur_barrel += 1,
        |w| w.scatter_targets_unused[0] += 1,
    ];
    for change in changes {
        let mut changed = o.clone();
        change(changed.weapon_set.weapons[0].as_mut().unwrap());
        assert_ne!(actual_object(&changed, &weapons), base);
    }

    let mut fewer = o.clone();
    fewer.weapon_set.weapons[0]
        .as_mut()
        .unwrap()
        .scatter_targets_unused
        .pop();
    assert_ne!(actual_object(&fewer, &weapons), base);

    // The same weapon in another slot hashes differently, and swapping
    // two filled slots changes the order.
    let mut secondary = o.clone();
    secondary.weapon_set.weapons[0] = None;
    secondary.weapon_set.weapons[1] = Some(weapon(&gun));
    assert_ne!(actual_object(&secondary, &weapons), base);

    let mut both = o.clone();
    let wide = template(&weapons, b"Wide").clone();
    both.weapon_set.weapons[1] = Some(weapon(&wide));
    let forward = actual_object(&both, &weapons);
    both.weapon_set.weapons.swap(0, 1);
    assert_ne!(actual_object(&both, &weapons), forward);
}

#[test]
fn weapon_template_name_hashes_its_raw_bytes() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let gun = template(&weapons, b"Gun").clone();
    let mut o = make_object(&mut game);
    o.position = [1.0, 2.0, 3.0];
    o.rotation = Some([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    o.effectively_dead = false;
    o.status = 0;
    o.captured = false;
    o.off_map = false;
    o.id = 0x0102_0304;
    o.upgrades_completed = 0x1122_3344_5566_7788;
    o.experience = 0x0102_0304;
    o.veterancy_level = 2;
    o.weapon_bonus_condition = 0x2122_2324;
    let body = o.body.unwrap();
    match &mut o.modules[body].state {
        ModuleState::ActiveBody(body) => body.current_health = 100.0,
        _ => panic!("TestObject should have an active body"),
    }
    o.weapon_set.weapons = [None, None, None];
    o.weapon_set.weapons[0] = Some(weapon(&gun));

    // The light XferCRC used for the stored logic CRC hashes the raw
    // template name bytes, not the deep CRC's u16 length plus bytes.
    assert_eq!(actual_object(&o, &weapons), 0x1943_5C52);
    assert_eq!(actual_object(&o, &weapons), digest_object(&o, &weapons));
}

#[test]
fn pitch_limited_comes_from_the_template_limits() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let gun = template(&weapons, b"Gun").clone();
    let wide = template(&weapons, b"Wide").clone();
    assert!(
        gun.min_target_pitch > -std::f32::consts::PI || gun.max_target_pitch < std::f32::consts::PI
    );
    assert!(
        !(wide.min_target_pitch > -std::f32::consts::PI
            || wide.max_target_pitch < std::f32::consts::PI)
    );

    let mut o = make_object(&mut game);
    o.weapon_set.weapons[0] = Some(weapon(&gun));
    let limited = actual_object(&o, &weapons);
    assert_eq!(limited, digest_object(&o, &weapons));
    o.weapon_set.weapons[0] = Some(weapon(&wide));
    let unlimited = actual_object(&o, &weapons);
    assert_ne!(limited, unlimited);
    assert_eq!(unlimited, digest_object(&o, &weapons));
}

#[test]
fn leech_range_active_hashes_its_live_bool() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let gun = template(&weapons, b"Gun").clone();
    let mut o = make_object(&mut game);
    o.weapon_set.weapons[0] = Some(weapon(&gun));

    let inactive = actual_object(&o, &weapons);
    assert_eq!(inactive, digest_object(&o, &weapons));

    o.weapon_set.weapons[0]
        .as_mut()
        .unwrap()
        .set_leech_range_active(true);
    let active = actual_object(&o, &weapons);
    assert_ne!(active, inactive);
    assert_eq!(active, digest_object(&o, &weapons));
}

#[test]
fn the_list_is_newest_first_and_skips_invalid_ids() {
    let mut game = new_game();
    let weapons = std::mem::take(&mut game.data.weapons);
    let mut a = make_object(&mut game);
    let mut b = make_object(&mut game);
    let mut c = make_object(&mut game);
    a.id = 0x11;
    b.id = 0x22;
    c.id = 0x33;
    a.name = b"A".to_vec();
    b.name = b"B".to_vec();
    c.name = b"C".to_vec();

    let mut list = ObjectList::default();
    list.objects.extend([a, b, c]);
    assert_eq!(actual_list(&list, &weapons), digest_list(&list, &weapons));

    let mut expected = XferCrc::new();
    xfer_ascii(&mut expected, b"MARKER:Objects");
    let objects: Vec<_> = list.iter_list().collect();
    assert_eq!(objects.len(), 3);
    assert_eq!(objects[0].id, 0x33);
    assert_eq!(objects[1].id, 0x22);
    assert_eq!(objects[2].id, 0x11);
    for o in &objects {
        xfer_object(&mut expected, o, &weapons, private_status(o));
    }
    assert_eq!(actual_list(&list, &weapons), expected.crc());

    // A removed object keeps its slot but has INVALID_ID, so it is skipped.
    list.objects[1].id = INVALID_ID;
    let mut expected = XferCrc::new();
    xfer_ascii(&mut expected, b"MARKER:Objects");
    for o in list.iter_list() {
        xfer_object(&mut expected, o, &weapons, private_status(o));
    }
    assert_eq!(actual_list(&list, &weapons), expected.crc());
}
