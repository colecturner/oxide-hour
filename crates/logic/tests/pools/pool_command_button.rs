// `Object::doCommandButton`'s unit-build buttons (`UNIT_BUILD` and
// `DOZER_CONSTRUCT`): EA asks the factory's `ProductionUpdate` to queue the
// button's `ThingTemplate` (`queueCreateUnit`), which first asks
// `BuildAssistant::canMakeUnit` whether the player may make it, whether the
// queue has room and whether the player can pay. The queue then charges the
// template's cost and its quantity modifier makes the extra units free.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::CommandSource;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::production::production;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BarracksSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 2
    QuantityModifier = Rifleman 2
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Rifleman
  KindOf = INFANTRY
  BuildCost = 100
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Tank
  KindOf = VEHICLE
  BuildCost = 100
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 6
End
CommandButton Command_Rifleman
  Command = UNIT_BUILD
  Object = Rifleman
End
CommandButton Command_Tank
  Command = UNIT_BUILD
  Object = Tank
End
CommandSet BarracksSet
  1 = Command_Rifleman
End
";

/// A game with one human player and a finished barracks, which owns the
/// only command set that builds anything.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    let player = players.local;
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
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let barracks = data.things.find_index(b"Barracks").unwrap();
    let team = ctx.players.players[player].default_team;
    let factory = new_object(&mut list, &mut ctx, barracks, team, 0).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    ctx.players.players[player].energy_production = 1;
    f(&mut list, &mut ctx, player, factory);
}

#[test]
fn a_unit_build_button_queues_charges_and_produces_over_frames() {
    with_game(|list, ctx, player, factory| {
        let button = ctx.commands.find_button(b"Command_Rifleman").unwrap();
        let ghost = ctx.commands.find_button(b"Command_Tank").unwrap();
        let rifleman = ctx.things.find_index(b"Rifleman").unwrap();
        let money = |ctx: &NewObjectContext<'_>| ctx.players.players[player].money;
        let queue = |list: &ObjectList, ctx: &NewObjectContext<'_>| {
            production(list, ctx, factory).unwrap().clone()
        };
        let count = |list: &ObjectList| {
            list.objects
                .iter()
                .filter(|o| o.template == rifleman)
                .count()
        };
        ctx.players.players[player].money = 250;

        // A disabled factory ignores the button.
        list.objects[factory].disabled_mask = 1;
        do_command_button(list, ctx, factory, button, CommandSource::Script).unwrap();
        assert_eq!(money(ctx), 250);
        assert!(queue(list, ctx).queue.is_empty());
        list.objects[factory].disabled_mask = 0;

        // The button is not in this factory's command set, so
        // `isPossibleToMakeUnit` refuses it even when pressed directly.
        // `requestUniqueUnitID` ran first, so the refused press consumes id 1.
        do_command_button(list, ctx, factory, ghost, CommandSource::Script).unwrap();
        assert_eq!(money(ctx), 250);
        assert!(queue(list, ctx).queue.is_empty());
        assert_eq!(queue(list, ctx).unique_id, 2);

        // The player cannot pay; that refusal consumes id 2.
        ctx.players.players[player].money = 50;
        do_command_button(list, ctx, factory, button, CommandSource::Script).unwrap();
        assert_eq!(money(ctx), 50);
        assert!(queue(list, ctx).queue.is_empty());
        assert_eq!(queue(list, ctx).unique_id, 3);

        // The first press pays once and queues the entry with the
        // production id requested at the button branch, and the quantity
        // modifier's count.
        ctx.players.players[player].money = 250;
        do_command_button(list, ctx, factory, button, CommandSource::Script).unwrap();
        assert_eq!(money(ctx), 150);
        let first = queue(list, ctx);
        assert_eq!((first.unique_id, first.queue.len()), (4, 1));
        assert_eq!(
            (first.queue[0].production_id, first.queue[0].unit),
            (3, rifleman)
        );
        assert_eq!(first.queue[0].quantity_total, 2);

        // A second press queues behind the first with id 4.
        do_command_button(list, ctx, factory, button, CommandSource::Script).unwrap();
        assert_eq!(money(ctx), 50);
        let second = queue(list, ctx);
        assert_eq!((second.unique_id, second.queue.len()), (5, 2));
        assert_eq!(
            (second.queue[1].production_id, second.queue[1].unit),
            (4, rifleman)
        );

        // With money to spare, a full queue still refuses another entry,
        // but the press has already consumed id 5.
        ctx.players.players[player].money = 1000;
        do_command_button(list, ctx, factory, button, CommandSource::Script).unwrap();
        assert_eq!(money(ctx), 1000);
        assert_eq!(queue(list, ctx).queue.len(), 2);
        assert_eq!(queue(list, ctx).unique_id, 6);

        // The real production lifecycle puts the four units (two per
        // paid entry) out of the exit, then empties the queue.
        let factory_id = list.objects[factory].id;
        for _ in 0..40 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(count(list), 4);
        assert!(queue(list, ctx).queue.is_empty());
        assert_eq!(money(ctx), 1000);
        let made: Vec<_> = list
            .objects
            .iter()
            .filter(|o| o.template == rifleman)
            .collect();
        for o in made {
            assert_eq!(o.producer, factory_id);
            assert_eq!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
            assert_eq!([o.position[0], o.position[1]], [10.0, 20.0]);
        }
    });
}
