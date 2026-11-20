//! `Object::fireCurrentWeapon` releases a temporary weapon lock only when
//! `Weapon::fireWeapon` returns `reloaded`, the shot having emptied the clip
//! (`reference/ea-Object.cpp:1484-1491`, `ea-Weapon.cpp:2650-2696`). The
//! firing tracker's `shotFired`, which comes in between, may change a weapon
//! bonus condition (`TARGET_FAERIE_FIRE` against a victim that is not
//! burning), and `Weapon::onWeaponBonusChange` then marks every slot of a
//! shared-reload set `RELOADING_CLIP` (`ea-Weapon.cpp:1959-1998`). That
//! status is not a reload, and the lock stays.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::group::group_set_weapon_lock;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::{set_weapon_bonus_condition, WeaponLock, WeaponStatus};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `WEAPONBONUSCONDITION_TARGET_FAERIE_FIRE`.
const TARGET_FAERIE_FIRE: u32 = 1 << 22;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
; Four rounds a clip, 100 ms (3 frames) between them.
Weapon Missile
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 100
  ClipSize = 4
  ClipReloadTime = 2000
End
Object Battery
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Conditions = None
    ShareWeaponReloadTime = Yes
    Weapon = PRIMARY Gun
    Weapon = SECONDARY Missile
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Victim
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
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
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 1,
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
    f(&mut list, &mut ctx, own, theirs);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    oxide_hour_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn is_attacking(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => matches!(
            ai.machine.as_ref().expect("a machine").state,
            AiStateId::Attack(_)
        ),
        _ => unreachable!("an AI module"),
    }
}

#[test]
fn a_bonus_change_after_a_locked_shot_is_not_a_reload_and_keeps_the_lock() {
    with_game(|list, ctx, own, theirs| {
        let battery = spawn(list, ctx, b"Battery", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [150.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        // `AssistedTargetingUpdate::assistAttack`: the secondary is locked
        // temporarily, then the AI attacks with it.
        assert!(group_set_weapon_lock(
            list,
            &[battery],
            1,
            WeaponLock::Temporarily
        ));
        // The last shot was at a burning target, so the condition is on.
        set_weapon_bonus_condition(list, ctx, battery, TARGET_FAERIE_FIRE, true).unwrap();
        let module = ai_module(list, battery);
        ai_attack_object_with_max_shots(list, ctx, battery, module, victim, 4, CommandSource::Ai)
            .unwrap();
        assert!(is_attacking(list, battery));

        let mut shot = None;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            let missile = list.objects[battery].weapon_set.weapons[1]
                .as_ref()
                .expect("the secondary");
            if missile.last_fire_frame != 0 {
                shot = Some(ctx.frame);
                break;
            }
            ctx.frame += 1;
        }
        assert!(shot.is_some(), "the locked secondary never fired");
        // The shot left three rounds. The victim is not burning, so the
        // tracker cleared the condition and the shared set now reads as
        // reloading, but the clip did not empty.
        let set = &list.objects[battery].weapon_set;
        let missile = set.weapons[1].as_ref().unwrap();
        assert_eq!(missile.ammo_in_clip, 3);
        assert_eq!(missile.status, WeaponStatus::ReloadingClip);
        assert_eq!(
            list.objects[battery].weapon_bonus_condition & TARGET_FAERIE_FIRE,
            0
        );
        assert_eq!(set.lock, WeaponLock::Temporarily);
        assert_eq!(set.current, 1);

        // The next frame's `chooseWeapon` keeps the locked secondary, so the
        // attack goes on rather than failing its locked-weapon check.
        ctx.frame += 1;
        update_objects(list, ctx).unwrap();
        assert!(is_attacking(list, battery));
        assert_eq!(list.objects[battery].weapon_set.current, 1);
        assert_eq!(
            list.objects[battery].weapon_set.lock,
            WeaponLock::Temporarily
        );
    });
}
