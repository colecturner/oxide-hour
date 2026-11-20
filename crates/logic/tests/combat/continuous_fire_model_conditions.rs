//! `FiringTracker::speedUp` and `coolDown` set the drawable's
//! `CONTINUOUS_FIRE_MEAN`/`_FAST`/`_SLOW` model conditions along with the
//! weapon bonus, each exclusive (`reference/ea-FiringTracker.cpp:263-348`).
//! Weapon bones come from the state those conditions pick: a ShockWave
//! Reaper killed at full speed fires its last shot from its
//! `CONTINUOUS_FIRE_FAST ATTACKING` muzzle rather than its bare `RUBBLE`
//! state's origin (z3-sw-bot-2v2, frame 15581).

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::art::condition_bit;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `WEAPONBONUSCONDITION_CONTINUOUS_FIRE_MEAN` and `_FAST`.
const BONUS_MEAN: u32 = 1 << 2;
const BONUS_FAST: u32 = 1 << 3;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
; A shot every 3 frames, mean after two at one victim, fast after three, and
; a 500 ms (15 frame) coast.
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 1.0
  DelayBetweenShots = 100
  ContinuousFireOne = 2
  ContinuousFireTwo = 3
  ContinuousFireCoast = 500
End
Object Battery
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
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

/// The continuous-fire model conditions as (fast, mean, slow).
fn speeds(list: &ObjectList, object: usize) -> (bool, bool, bool) {
    let c = list.objects[object].module_conditions;
    (
        c & condition_bit("CONTINUOUS_FIRE_FAST") != 0,
        c & condition_bit("CONTINUOUS_FIRE_MEAN") != 0,
        c & condition_bit("CONTINUOUS_FIRE_SLOW") != 0,
    )
}

#[test]
fn continuous_fire_sets_and_clears_its_model_conditions() {
    with_game(|list, ctx, own, theirs| {
        let battery = spawn(list, ctx, b"Battery", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [150.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        let module = ai_module(list, battery);
        ai_attack_object_with_max_shots(list, ctx, battery, module, victim, 4, CommandSource::Ai)
            .unwrap();

        // Four shots, then the attack ends; once the coast runs out the
        // tracker cools down to slow, and on its next pass a second later
        // stops.
        let (mut seen_mean, mut seen_fast, mut slow_frame) = (false, false, None);
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            let bonus = list.objects[battery].weapon_bonus_condition;
            let (fast, mean, slow) = speeds(list, battery);
            // The model conditions follow the bonus, one at a time.
            assert_eq!(fast, bonus & BONUS_FAST != 0, "frame {}", ctx.frame);
            assert_eq!(mean, bonus & BONUS_MEAN != 0, "frame {}", ctx.frame);
            assert!(!slow || !(fast || mean), "frame {}", ctx.frame);
            seen_mean |= mean;
            seen_fast |= fast;
            if slow && slow_frame.is_none() {
                assert!(seen_fast, "slow before fast");
                slow_frame = Some(ctx.frame);
            }
            ctx.frame += 1;
        }
        assert!(seen_mean && seen_fast, "never sped up");
        assert!(slow_frame.is_some(), "never cooled down to slow");
        assert_eq!(speeds(list, battery), (false, false, false));
        assert_eq!(
            list.objects[battery].weapon_bonus_condition & (BONUS_FAST | BONUS_MEAN),
            0
        );
    });
}
