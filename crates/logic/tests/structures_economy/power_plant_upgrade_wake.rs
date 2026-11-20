// `PowerPlantUpgrade::upgradeImplementation` extends the rods of every
// `PowerPlantUpdate` module of its object; `PowerPlantUpdate::extendRods`
// wakes the update after `RodsExtendTime`, whose update then sleeps
// forever (`reference/community-PowerPlantUpgrade.cpp:118-137`,
// `reference/community-PowerPlantUpdate.cpp:75-120`). The 18-13-02 replay
// depends on the wake: its frame-2500 heap has the plant's update at
// 2513 rather than forever. Golden's frame-1858 heap shape also depends
// on it: object 206's upgrade at 1733 wakes its rods, and without that
// entry the equal-priority AI updates at 1858 pop the turret (object 134)
// before the worker (object 232) that draws `findPositionAround`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
Upgrade Upgrade_TestRods
  Type = OBJECT
  BuildTime = 0
  BuildCost = 0
End
Object TestPowerPlant
  KindOf = STRUCTURE POWERED
  EnergyProduction = 10
  EnergyBonus = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PowerPlantUpdate ModuleTag_Rods
    RodsExtendTime = 400
  End
  Behavior = PowerPlantUpgrade ModuleTag_Upgrade
    TriggeredBy = Upgrade_TestRods
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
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
    for (name, human) in [("", false), ("Player1", false), ("Player2", true)] {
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
    // The neutral player comes first; the two named sides follow it.
    let owners = [1, 2, 0];
    assert_eq!(players.players[owners[0]].name, b"Player1");
    assert_eq!(players.players[owners[1]].name, b"Player2");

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

fn rods_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|module| matches!(module.state, ModuleState::PowerPlant { .. }))
        .expect("a PowerPlantUpdate")
}

#[test]
fn a_completed_power_plant_upgrade_wakes_the_rods_for_their_extend_time() {
    with_game(|list, ctx, [owner, _, _]| {
        let template = ctx.things.find_index(b"TestPowerPlant").unwrap();
        let mask_bit = {
            let key = ctx.name_keys.name_to_key(b"Upgrade_TestRods");
            ctx.upgrades
                .templates
                .iter()
                .find(|upgrade| upgrade.name_key == key)
                .expect("the test upgrade")
                .mask_bit
        };
        ctx.players.players[owner].upgrades_completed |= 1 << mask_bit;
        let team = ctx.players.players[owner].default_team.unwrap();
        let object = new_object(list, ctx, template, Some(team), 0).unwrap();
        assert!(ctx.things.templates[list.objects[object].template]
            .behavior_modules
            .iter()
            .any(|nugget| nugget.name == b"PowerPlantUpdate"));
        let module = rods_module(list, object);
        let ModuleKind::Behavior(index) = list.objects[object].modules[module].kind else {
            panic!("a behavior module");
        };
        assert_eq!(
            ctx.things.templates[list.objects[object].template].behavior_modules[index].name,
            b"PowerPlantUpdate"
        );
        assert_eq!(
            list.objects[object].modules[module].state,
            ModuleState::PowerPlant { extended: true }
        );
        let update = list.objects[object].modules[module]
            .update
            .expect("an update module");
        assert_eq!(update.next_call_frame(), 12);
        assert_eq!(update.phase(), 2);

        // The update ends the extension: the rods stay extended and the
        // module sleeps forever.
        for _ in 0..14 {
            update_objects(list, ctx).unwrap();
        }
        let update = list.objects[object].modules[module]
            .update
            .expect("an update module");
        assert_eq!(update.next_call_frame(), UPDATE_SLEEP_FOREVER);
        assert_eq!(
            list.objects[object].modules[module].state,
            ModuleState::PowerPlant { extended: true }
        );
    });
}
