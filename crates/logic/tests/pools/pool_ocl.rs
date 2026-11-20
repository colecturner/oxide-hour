// `ObjectCreationList`'s `CreateObject` with `PutInContainer`: the chute is
// made first and receives what it can hold, then both get the nugget's
// properties, as `ObjectCreationList.cpp`'s `reallyCreate` does.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, max_health, BodyGlobals, DamageInfo};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::DISABLED_HELD;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
ObjectCreationList OCL_Drop
  CreateObject
    ObjectNames = Pilot
    Count = 1
    PutInContainer = Chute
    Disposition = LIKE_EXISTING
  End
End
ObjectCreationList OCL_DropTwo
  CreateObject
    ObjectNames = Pilot
    Count = 2
    PutInContainer = Chute
    Disposition = LIKE_EXISTING
  End
End
Object Pilot
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Chute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object Source
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CreateObjectDie ModuleTag_Death
    CreationList = OCL_Drop
  End
End
Object SourceTwo
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CreateObjectDie ModuleTag_Death
    CreationList = OCL_DropTwo
  End
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let team = players.players[1].default_team.expect("a default team");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 200.0]).unwrap();
    object
}

/// `Object::kill` through the body, which runs the death modules' `onDie`
/// (the `CreateObjectDie` here) without the frame's destroy-list pass.
fn kill(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

fn made_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    name: &[u8],
    producer: u32,
) -> Vec<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.id != INVALID_ID && o.template == template && o.producer == producer)
        .map(|(i, _)| i)
        .collect()
}

fn parachute_rider(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ParachuteContain(p) => p.rider,
            _ => None,
        })
}

#[test]
fn a_create_object_makes_its_parachute_container_first_and_puts_the_object_inside() {
    with_game(|list, ctx, team| {
        let source = spawn(list, ctx, b"Source", team);
        let source_id = list.objects[source].id;
        kill(list, ctx, source);

        let chutes = made_of(list, ctx, b"Chute", source_id);
        let pilots = made_of(list, ctx, b"Pilot", source_id);
        assert_eq!(chutes.len(), 1);
        assert_eq!(pilots.len(), 1);
        let (chute, pilot) = (chutes[0], pilots[0]);
        // The container is made before what it holds, and is the list's
        // first object.
        assert!(chute < pilot);
        assert_eq!(parachute_rider(list, chute), Some(pilot));
        assert_eq!(list.objects[pilot].contained_by, Some(chute));
        // `doStuffToObj` gives both the source's producer; the rider is
        // held and marked parachuting by `ParachuteContain::addToContain`.
        assert_eq!(list.objects[pilot].producer, source_id);
        assert_ne!(list.objects[pilot].status & status_bit("PARACHUTING"), 0);
        assert_ne!(list.objects[pilot].disabled_mask & (1 << DISABLED_HELD), 0);
        // The container itself gets the nugget's properties after the
        // payload: `doStuffToObj` places it like the payload (it is made at
        // the origin), as well as initializing its body.
        assert_eq!(list.objects[chute].position, [100.0, 100.0, 200.0]);
        assert_eq!(
            oxide_hour_logic::body::health(&list.objects[chute]),
            max_health(&list.objects[chute])
        );
    });
}

#[test]
fn a_container_takes_only_what_it_can_hold_and_the_rest_stay_out() {
    with_game(|list, ctx, team| {
        let source = spawn(list, ctx, b"SourceTwo", team);
        let source_id = list.objects[source].id;
        kill(list, ctx, source);

        let chutes = made_of(list, ctx, b"Chute", source_id);
        let pilots = made_of(list, ctx, b"Pilot", source_id);
        assert_eq!(chutes.len(), 1);
        assert_eq!(pilots.len(), 2);
        // The one chute is already full for the second payload, so the
        // second pilot is made but stays outside, as the original's
        // failed `isValidContainerFor` does.
        let chute = chutes[0];
        assert_eq!(parachute_rider(list, chute), Some(pilots[0]));
        assert_eq!(list.objects[pilots[0]].contained_by, Some(chute));
        assert_eq!(list.objects[pilots[1]].contained_by, None);
        assert_eq!(
            list.objects[pilots[1]].status & status_bit("PARACHUTING"),
            0
        );
        // Both pilots are still the list's objects, with the source as
        // their producer.
        assert_eq!(list.objects[pilots[1]].producer, source_id);
    });
}
