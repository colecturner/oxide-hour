// Regression for `HordeUpdate`'s retail `PartitionFilterHordeMember`: it
// does not skip a unit that is effectively dead but still in the list, so a
// dying unit keeps counting toward a live unit's horde and its true
// membership still rubs off. This is the retail quirk the compatibility
// contract preserves; the community dead-unit bugfix is not adopted.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `WEAPONBONUSCONDITION_HORDE`.
const HORDE_BONUS: u32 = 1 << 1;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object HordePair
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HordeUpdate ModuleTag_Horde
    UpdateRate = 1
    Count = 2
    Radius = 100
    RubOffRadius = 20
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HordeTrio
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HordeUpdate ModuleTag_Horde
    UpdateRate = 1
    Count = 3
    Radius = 15
    RubOffRadius = 20
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    // One large partition cell covers the test's positions without a
    // terrain height map, as the horde query only buckets by cell.
    data.global_data.partition_cell_size = 1000.0;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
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
    f(&mut list, &mut ctx, human);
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
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn tick(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

/// The first horde module's `(true_horde_member, in_horde)`.
fn horde_state(list: &ObjectList, object: usize) -> (bool, bool) {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Horde {
                true_horde_member,
                in_horde,
                ..
            } => Some((*true_horde_member, *in_horde)),
            _ => None,
        })
        .expect("a HordeUpdate")
}

fn horde_bonus(list: &ObjectList, object: usize) -> bool {
    list.objects[object].weapon_bonus_condition & HORDE_BONUS != 0
}

#[test]
fn allied_infantry_reaching_count_join_the_horde_and_take_its_bonus() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let a = spawn(list, ctx, b"HordePair", team, [100.0, 100.0, 0.0]);
        let b = spawn(list, ctx, b"HordePair", team, [108.0, 100.0, 0.0]);
        // The first membership refresh needs every unit's previous state,
        // so both are true members on the second frame.
        tick(list, ctx, 2);
        for object in [a, b] {
            assert_eq!(horde_state(list, object), (true, true), "object {object}");
            assert!(horde_bonus(list, object), "object {object}");
        }
    });
}

#[test]
fn a_dead_unit_still_counts_toward_a_live_units_horde() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let a = spawn(list, ctx, b"HordePair", team, [100.0, 100.0, 0.0]);
        let b = spawn(list, ctx, b"HordePair", team, [108.0, 100.0, 0.0]);
        tick(list, ctx, 2);
        assert_eq!(horde_state(list, a), (true, true));
        assert_eq!(horde_state(list, b), (true, true));

        // The window between the death marking and the object's removal
        // from the list: the retail filter has no dead check, so it still
        // counts.
        list.objects[b].effectively_dead = true;
        tick(list, ctx, 1);
        assert_eq!(horde_state(list, a), (true, true));
        assert!(horde_bonus(list, a));
    });
}

#[test]
fn a_dead_true_member_still_rubs_off_onto_a_neighbor() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        // Three units count each other (Count = 3). The fourth sees only
        // the third within Radius, is short of the count, and is within
        // RubOffRadius of the third's true membership.
        let a = spawn(list, ctx, b"HordeTrio", team, [100.0, 100.0, 0.0]);
        let b = spawn(list, ctx, b"HordeTrio", team, [108.0, 100.0, 0.0]);
        let c = spawn(list, ctx, b"HordeTrio", team, [116.0, 100.0, 0.0]);
        let d = spawn(list, ctx, b"HordeTrio", team, [132.0, 100.0, 0.0]);
        tick(list, ctx, 2);
        for object in [a, b, c] {
            assert_eq!(horde_state(list, object), (true, true), "object {object}");
        }
        assert_eq!(horde_state(list, d), (false, true));
        assert!(horde_bonus(list, d));

        // The third is still a true member while effectively dead, and
        // retail does not filter it out, so it keeps pulling the fourth in.
        list.objects[c].effectively_dead = true;
        tick(list, ctx, 1);
        assert_eq!(horde_state(list, c), (true, true), "the dead member");
        assert_eq!(horde_state(list, d), (false, true));
        assert!(horde_bonus(list, d));
        assert_eq!(horde_state(list, a), (true, true));
        assert_eq!(horde_state(list, b), (true, true));
    });
}
