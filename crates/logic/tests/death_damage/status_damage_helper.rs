//! `DAMAGE_STATUS` through `ActiveBody::attemptDamage`, `Object::doStatusDamage`
//! and `StatusDamageHelper` (reference/ea-ActiveBody.cpp:484-491,
//! reference/ea-Object.cpp:5281-5286, reference/ea-StatusDamageHelper.cpp):
//! the hit's `m_damageStatusType` is set for the amount's msecs, rounded up
//! to frames, and the helper's wake clears it through the frame loop.
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::weapon::OBJECT_STATUS_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Victim
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    list.partition.init(&data.global_data, Some(&terrain));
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
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn index(names: &[&str], name: &str) -> usize {
    names.iter().position(|&n| n == name).expect("a name")
}

fn status_hit(msecs: f32, status: &str) -> DamageInfo {
    DamageInfo {
        damage_type: index(&DAMAGE_TYPE_NAMES, "STATUS"),
        death_type: index(&DEATH_NAMES, "NORMAL"),
        source: None,
        amount: msecs,
        kill: false,
        status_type: index(&OBJECT_STATUS_NAMES, status),
    }
}

fn has(list: &ObjectList, object: usize, status: &str) -> bool {
    list.objects[object].status & (1u128 << index(&OBJECT_STATUS_NAMES, status)) != 0
}

#[test]
fn status_damage_sets_the_status_for_its_frames_and_the_helper_clears_it() {
    with_game(|list, ctx| {
        let victim = spawn(list, ctx, b"Victim", [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let hit_frame = ctx.frame;
        // 990 ms is 29.7 frames, rounded up to 30; status damage never
        // touches health.
        attempt_damage(list, ctx, victim, &status_hit(990.0, "FAERIE_FIRE")).unwrap();
        assert!(has(list, victim, "FAERIE_FIRE"));
        assert_eq!(health(&list.objects[victim]), 100.0);
        while ctx.frame < hit_frame + 30 {
            update_objects(list, ctx).unwrap();
            assert!(has(list, victim, "FAERIE_FIRE"), "frame {}", ctx.frame);
        }
        // The helper wakes on `now + 30` and clears it.
        update_objects(list, ctx).unwrap();
        assert!(!has(list, victim, "FAERIE_FIRE"));
    });
}

#[test]
fn a_different_status_replaces_the_first_and_restarts_the_timer() {
    with_game(|list, ctx| {
        let victim = spawn(list, ctx, b"Victim", [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        attempt_damage(list, ctx, victim, &status_hit(990.0, "FAERIE_FIRE")).unwrap();
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
        }
        let second = ctx.frame;
        attempt_damage(list, ctx, victim, &status_hit(490.0, "BOOBY_TRAPPED")).unwrap();
        // `clearStatusCondition` drops the first one at once.
        assert!(!has(list, victim, "FAERIE_FIRE"));
        assert!(has(list, victim, "BOOBY_TRAPPED"));
        // 490 ms is 15 frames from the second hit.
        while ctx.frame <= second + 15 {
            assert!(has(list, victim, "BOOBY_TRAPPED"), "frame {}", ctx.frame);
            update_objects(list, ctx).unwrap();
        }
        assert!(!has(list, victim, "BOOBY_TRAPPED"));
    });
}
