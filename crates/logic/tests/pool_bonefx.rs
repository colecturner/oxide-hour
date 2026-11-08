//! Unit test of the `stop_all_bone_fx` helper, which matches
//! `BoneFXUpdate::stopAllBoneFX`: every logic timer is cleared, and the
//! module stays active, so a damage state entered later still starts its
//! timers. Its retail callers, `StructureCollapseUpdate::doCollapseDoneStuff`
//! and `StructureToppleUpdate::doToppleDoneStuff`, are not ported yet
//! (`crates/logic/src/death.rs`'s `UNPORTED_DIE_MODULES`), so nothing calls
//! the helper in production; this exercises it directly until those die
//! modules land.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::BONE_FX_MAX_BONES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::bonefx::{stop_all_bone_fx, BoneFx};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
FXList FX_BonePuff
End
ObjectCreationList OCL_BoneSpawn
  CreateObject
    ObjectNames = BoneSpawn
  End
End
Object BoneSpawn
  KindOf = INERT
End
Object BoneTower
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = BoneFXUpdate ModuleTag_BoneFX
    PristineFXList1 = Bone:Root OnlyOnce:No 100 100 FXList:FX_BonePuff
    PristineOCL1 = Bone:Root OnlyOnce:No 100 100 OCL:OCL_BoneSpawn
    DamagedOCL1 = Bone:Root OnlyOnce:Yes 100 100 OCL:OCL_BoneSpawn
  End
  Behavior = BoneFXDamage ModuleTag_BoneFXDamage
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1`, both America.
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

fn bone_fx(list: &ObjectList, made: usize) -> BoneFx {
    list.objects[made]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::BoneFx(state) => Some(state.clone()),
            _ => None,
        })
        .expect("a BoneFXUpdate")
}

#[test]
fn stopping_bone_fx_clears_its_timers_until_the_next_damage_state() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let tower = data.things.find_index(b"BoneTower").unwrap();
    let spawn = data.things.find_index(b"BoneSpawn").unwrap();
    let made = new_object(&mut list, &mut ctx, tower, player, 0).unwrap();

    let damage = DamageInfo {
        damage_type: 0, // EXPLOSION
        death_type: 0,
        source: None,
        amount: 60.0,
        kill: false,
        status_type: 0,
    };
    let spawned = |list: &ObjectList| list.objects.iter().filter(|o| o.template == spawn).count();

    // The repeating PRISTINE OCL is due on frames 4, 7, ...; the frame-6
    // stop is what a finished collapse or topple calls. Frame 15 damages
    // into DAMAGED, whose timer starts again despite the stop.
    let mut states = Vec::new();
    let mut spawns = Vec::new();
    while ctx.frame <= 24 {
        let frame = ctx.frame;
        match frame {
            6 => stop_all_bone_fx(&mut list, &ctx, made),
            15 => attempt_damage(&mut list, &mut ctx, made, &damage).unwrap(),
            _ => {}
        }
        update_objects(&mut list, &mut ctx).unwrap();
        states.push(bone_fx(&list, made));
        spawns.push(spawned(&list));
    }

    assert_eq!(spawns[3], 0);
    assert_eq!(
        spawns[4], 1,
        "the pristine timer starts on its first update"
    );
    assert_eq!(states[5].next_ocl_frame[0], 7);
    assert!(
        states[5].next_fx_frame[0] >= 0,
        "the FX timer is due before the stop"
    );
    // The stop cleared the due repeating timers and both timer arrays. It
    // did not deactivate the module.
    assert_eq!(spawns[6], 1);
    assert!(states[6].active);
    assert_eq!(states[6].next_fx_frame, [-1; BONE_FX_MAX_BONES]);
    assert_eq!(states[6].next_ocl_frame, [-1; BONE_FX_MAX_BONES]);
    for (frame, spawns) in spawns.iter().enumerate().take(15).skip(7) {
        assert_eq!(*spawns, 1, "no timer runs after the stop, frame {frame}");
    }
    // Entering DAMAGED initializes that state's OCL timer (frame 15 plus
    // three); its own only-once play still happens, so stopAllBoneFX is not
    // a permanent disable.
    assert_eq!(states[15].body_state, 1);
    assert_eq!(spawns[17], 1);
    assert_eq!(spawns[18], 2);
    assert_eq!(states[18].next_ocl_frame[0], -1);
    assert_eq!(spawns[24], 2);
}
