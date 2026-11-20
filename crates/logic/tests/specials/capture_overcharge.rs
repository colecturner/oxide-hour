// `OverchargeBehavior::onCapture` and `SpyVisionUpdate::onCapture` while
// inactive: the port has no toggle for either module, so the constructor's
// false state is the only one and capture must leave both players' power and
// every player's spied-vision state alone. The ordinary production of a power
// plant still moves through `becomingTeamMember`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{health, BodyGlobals};
use oxide_hour_logic::capture::set_team;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::OBJECT_STATUS_SCRIPT_UNSELLABLE;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object ChinaPowerPlant
  KindOf = STRUCTURE POWERED CAPTURABLE
  EnergyProduction = 10
  EnergyBonus = 5
  Body = StructureBody ModuleTag_Body
    MaxHealth = 1500
    InitialHealth = 1500
  End
  Behavior = OverchargeBehavior ModuleTag_06
    HealthPercentToDrainPerSecond = 3%
    NotAllowedWhenHealthBelowPercent = 0%
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 30
End
Object SmallChinaPowerPlant
  KindOf = STRUCTURE POWERED CAPTURABLE
  EnergyProduction = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverchargeBehavior ModuleTag_06
    HealthPercentToDrainPerSecond = 3%
    NotAllowedWhenHealthBelowPercent = 0%
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 30
End
Object PlainPowerPlant
  KindOf = STRUCTURE POWERED CAPTURABLE
  EnergyProduction = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 30
End
Object AmericaStrategyCenter
  KindOf = STRUCTURE SELECTABLE IMMOBILE SCORE CAPTURABLE
  Body = StructureBody ModuleTag_10
    MaxHealth = 1500
    InitialHealth = 1500
  End
  Behavior = SpyVisionUpdate SpyTag_2
  End
  Geometry = BOX
  GeometryMajorRadius = 25
  GeometryMinorRadius = 25
  GeometryHeight = 30
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, [usize; 3]),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Player1", false),
        ("Player2", true),
        ("Player3", false),
    ] {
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
    // The neutral player comes first; the three named sides follow it.
    let owners = [1, 2, 3];
    assert_eq!(players.players[owners[0]].name, b"Player1");
    assert_eq!(players.players[owners[1]].name, b"Player2");
    assert_eq!(players.players[owners[2]].name, b"Player3");

    let mut list = ObjectList::default();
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
        minefield: oxide_hour_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, owners);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn has_behavior(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, name: &[u8]) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    list.objects[object].modules.iter().any(|module| {
        matches!(
            module.kind,
            ModuleKind::Behavior(i) if thing.behavior_modules[i].name.as_slice() == name
        )
    })
}

fn overcharge_values(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<(f32, f32)> {
    let thing = &ctx.things.templates[list.objects[object].template];
    list.objects[object].modules.iter().find_map(|module| {
        let ModuleKind::Behavior(i) = module.kind else {
            return None;
        };
        match &ctx.things.module_data[thing.behavior_modules[i].data].data {
            ModuleData::OverchargeBehavior(data) => Some((
                data.health_percent_to_drain_per_second,
                data.not_allowed_when_health_below_percent,
            )),
            _ => None,
        }
    })
}

#[test]
fn capturing_an_inactive_overcharge_power_plant_moves_only_its_power() {
    with_game(|list, ctx, [p1, p2, _p3]| {
        let old_team = ctx.players.players[p1].default_team.unwrap();
        let new_team = ctx.players.players[p2].default_team.unwrap();
        let plant = spawn(list, ctx, b"ChinaPowerPlant", old_team, [300.0, 300.0, 0.0]);

        // `newObject` gives the old owner the finished plant's ordinary
        // production; the overcharge constructor is asleep and inactive.
        assert_eq!(ctx.players.players[p1].energy_production, 10);
        assert_eq!(ctx.players.players[p2].energy_production, 0);
        assert_eq!(health(&list.objects[plant]), 1500.0);
        assert_eq!(overcharge_values(list, ctx, plant), Some((0.03, 0.0)));
        assert!(has_behavior(list, ctx, plant, b"OverchargeBehavior"));

        // Capturing clears the script's unsellable bit, as `Object::onCapture`
        // does after the module callbacks.
        list.objects[plant].script_status |= OBJECT_STATUS_SCRIPT_UNSELLABLE;
        set_team(list, ctx, plant, new_team).unwrap();
        assert_eq!(list.objects[plant].team, new_team);
        assert_eq!(
            list.objects[plant].script_status & OBJECT_STATUS_SCRIPT_UNSELLABLE,
            0
        );
        assert_eq!(ctx.players.players[p1].energy_production, 0);
        assert_eq!(ctx.players.players[p2].energy_production, 10);
        assert_eq!(overcharge_values(list, ctx, plant), Some((0.03, 0.0)));
        assert!(has_behavior(list, ctx, plant, b"OverchargeBehavior"));

        // The inactive overcharge does not drain 1500 * 3% / 30 = 1.5
        // health a frame, nor add its power bonus.
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(health(&list.objects[plant]), 1500.0);
        assert_eq!(ctx.players.players[p1].energy_production, 0);
        assert_eq!(ctx.players.players[p2].energy_production, 10);
    });
}

#[test]
fn capturing_an_inactive_overcharge_building_moves_power_once_and_deletes_cleanly() {
    with_game(|list, ctx, [p1, p2, p3]| {
        let team1 = ctx.players.players[p1].default_team.unwrap();
        let team2 = ctx.players.players[p2].default_team.unwrap();
        let team3 = ctx.players.players[p3].default_team.unwrap();
        let plant = spawn(
            list,
            ctx,
            b"SmallChinaPowerPlant",
            team1,
            [300.0, 300.0, 0.0],
        );

        assert_eq!(ctx.players.players[p1].energy_production, 5);
        assert_eq!(health(&list.objects[plant]), 200.0);
        assert_eq!(overcharge_values(list, ctx, plant), Some((0.03, 0.0)));

        // The ordinary `becomingTeamMember` move, once per capture. The
        // inactive overcharge adds nothing on either side.
        set_team(list, ctx, plant, team2).unwrap();
        assert_eq!(list.objects[plant].team, team2);
        assert_eq!(ctx.players.players[p1].energy_production, 0);
        assert_eq!(ctx.players.players[p2].energy_production, 5);
        assert_eq!(ctx.players.players[p3].energy_production, 0);
        assert!(has_behavior(list, ctx, plant, b"OverchargeBehavior"));

        set_team(list, ctx, plant, team3).unwrap();
        assert_eq!(list.objects[plant].team, team3);
        assert_eq!(ctx.players.players[p1].energy_production, 0);
        assert_eq!(ctx.players.players[p2].energy_production, 0);
        assert_eq!(ctx.players.players[p3].energy_production, 5);
        assert!(has_behavior(list, ctx, plant, b"OverchargeBehavior"));

        // `OverchargeBehavior::onDelete` returns while inactive, so
        // destroying the captured plant must not trip an Unsupported stop.
        // Only its ordinary production leaves.
        destroy_object(list, ctx, plant).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(ctx.players.players[p1].energy_production, 0);
        assert_eq!(ctx.players.players[p2].energy_production, 0);
        assert_eq!(ctx.players.players[p3].energy_production, 0);
    });
}

#[test]
fn capturing_a_disabled_inactive_overcharge_power_plant_changes_no_power() {
    with_game(|list, ctx, [p1, p2, _p3]| {
        let old_team = ctx.players.players[p1].default_team.unwrap();
        let new_team = ctx.players.players[p2].default_team.unwrap();
        let plant = spawn(list, ctx, b"ChinaPowerPlant", old_team, [300.0, 300.0, 0.0]);
        let old_power = ctx.players.players[p1].energy_production;
        let new_power = ctx.players.players[p2].energy_production;

        // `OverchargeBehavior::onCapture` checks the active flag before the
        // disabled edge, so a disabled plant still takes the inactive early
        // return. The ordinary production does not move either while a
        // producer is disabled (`friend_adjustPowerForPlayer`).
        list.objects[plant].disabled_mask = 1;
        set_team(list, ctx, plant, new_team).unwrap();
        assert_eq!(list.objects[plant].team, new_team);
        assert_eq!(ctx.players.players[p1].energy_production, old_power);
        assert_eq!(ctx.players.players[p2].energy_production, new_power);
        assert!(has_behavior(list, ctx, plant, b"OverchargeBehavior"));
    });
}

#[test]
fn a_captured_building_without_overcharge_still_moves_its_power() {
    with_game(|list, ctx, [p1, p2, _p3]| {
        let old_team = ctx.players.players[p1].default_team.unwrap();
        let new_team = ctx.players.players[p2].default_team.unwrap();
        let plant = spawn(list, ctx, b"PlainPowerPlant", old_team, [300.0, 300.0, 0.0]);
        assert_eq!(ctx.players.players[p1].energy_production, 5);
        assert!(!has_behavior(list, ctx, plant, b"OverchargeBehavior"));

        set_team(list, ctx, plant, new_team).unwrap();
        assert_eq!(list.objects[plant].team, new_team);
        assert_eq!(ctx.players.players[p1].energy_production, 0);
        assert_eq!(ctx.players.players[p2].energy_production, 5);
    });
}

#[test]
fn capturing_an_inactive_spy_vision_building_changes_no_vision_state() {
    with_game(|list, ctx, [p1, p2, _p3]| {
        let old_team = ctx.players.players[p1].default_team.unwrap();
        let new_team = ctx.players.players[p2].default_team.unwrap();
        let spy = spawn(
            list,
            ctx,
            b"AmericaStrategyCenter",
            old_team,
            [500.0, 500.0, 0.0],
        );
        assert!(has_behavior(list, ctx, spy, b"SpyVisionUpdate"));

        // `SpyVisionUpdate`'s constructor leaves `m_currentlyActive` false
        // and sleeps forever. The module's active state is not modelled, so
        // the only faithful capture effect is the early return. The
        // vision-spied marks are object properties in the original and are
        // not modelled here: no player and no object state may change
        // but the new owner's `ScoreKeeper::addObjectCaptured`.
        let before_players = ctx.players.clone();
        let before_statuses: Vec<u128> = list.objects.iter().map(|object| object.status).collect();
        let before_modules: Vec<Vec<ModuleState>> = list
            .objects
            .iter()
            .map(|object| {
                object
                    .modules
                    .iter()
                    .map(|module| module.state.clone())
                    .collect()
            })
            .collect();

        list.objects[spy].script_status |= OBJECT_STATUS_SCRIPT_UNSELLABLE;
        set_team(list, ctx, spy, new_team).unwrap();
        assert_eq!(list.objects[spy].team, new_team);
        assert_eq!(
            list.objects[spy].script_status & OBJECT_STATUS_SCRIPT_UNSELLABLE,
            0
        );
        let captured = &ctx.players.players[p2].score_keeper;
        assert_eq!(
            captured.total_faction_buildings_captured + captured.total_tech_buildings_captured,
            1
        );
        let mut after_players = ctx.players.clone();
        after_players.players[p2].score_keeper = before_players.players[p2].score_keeper.clone();
        assert_eq!(after_players, before_players);
        assert_eq!(
            before_statuses,
            list.objects
                .iter()
                .map(|object| object.status)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            before_modules,
            list.objects
                .iter()
                .map(|object| object
                    .modules
                    .iter()
                    .map(|module| module.state.clone())
                    .collect())
                .collect::<Vec<Vec<ModuleState>>>()
        );

        // The module stays asleep, so later frames do not turn it on either.
        // Only the object's own state is compared here: the campaign AIs may
        // advance their own timers, which is unrelated to spy vision.
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(
            before_modules,
            list.objects
                .iter()
                .map(|object| object
                    .modules
                    .iter()
                    .map(|module| module.state.clone())
                    .collect())
                .collect::<Vec<Vec<ModuleState>>>()
        );
        assert_eq!(
            before_statuses,
            list.objects
                .iter()
                .map(|object| object.status)
                .collect::<Vec<_>>()
        );
    });
}
