// Regression for retail `PoisonedBehavior`: a recurring dose is unresistable
// damage from no one (`m_sourceID = INVALID_ID`), so the tick that kills the
// victim neither scores it for the poisoner nor records the poisoner as the
// last attacker. The community tree's `m_poisonSource` fix is not adopted;
// the compatibility contract keeps the retail quirk.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, health, ActiveBody, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Poisoner
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
Object FrailVictim
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  ExperienceValue = 25 0 0 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 35.0
    InitialHealth = 35.0
  End
  Behavior = PoisonedBehavior ModuleTag_Poison
    PoisonDamageInterval = 100
    PoisonDuration = 500
  End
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
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human, computer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn death_type(name: &str) -> usize {
    DEATH_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a death type")
}

fn poison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    victim: usize,
    source: usize,
    amount: f32,
) {
    let info = DamageInfo {
        damage_type: damage_type("POISON"),
        death_type: death_type("POISONED"),
        source: Some(source),
        amount,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, victim, &info).unwrap();
}

fn active_body(list: &ObjectList, object: usize) -> &ActiveBody {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ActiveBody(body) => Some(body),
            _ => None,
        })
        .expect("an ActiveBody")
}

/// Forget the initial poison hit's attribution, so only a recurring tick can
/// restore it.
fn forget_attribution(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    victim: usize,
    victim_player: usize,
) {
    for module in &mut list.objects[victim].modules {
        if let ModuleState::ActiveBody(body) = &mut module.state {
            body.last_damage_source = INVALID_ID;
            body.last_damage_source_template = None;
            body.last_damage_source_player = None;
            body.last_damage_timestamp = 0;
        }
    }
    ctx.players.players[victim_player].attacked_by.clear();
}

#[test]
fn a_recurring_poison_tick_that_kills_credits_no_one() {
    with_game(|list, ctx, poisoner_player, victim_player| {
        let poisoner_team = ctx.players.players[poisoner_player].default_team.unwrap();
        let victim_team = ctx.players.players[victim_player].default_team.unwrap();
        let poisoner = spawn(list, ctx, b"Poisoner", poisoner_team, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"FrailVictim", victim_team, [120.0, 100.0, 0.0]);
        let poisoner_id = list.objects[poisoner].id;

        // The initial hit names its source; the recurring doses do not.
        poison(list, ctx, victim, poisoner, 10.0);
        assert_eq!(health(&list.objects[victim]), 25.0);
        assert!(!list.objects[victim].effectively_dead);
        forget_attribution(list, ctx, victim, victim_player);

        // Hit on frame 0, the dose runs on logic frames 3, 6 and 9; the last
        // is the one that kills. `update_objects` advances the frame after
        // running the sleepers, so the tick is seen on its count 4, 7, 10.
        let mut killed_at = None;
        for _ in 0..12 {
            update_objects(list, ctx).unwrap();
            if list.objects[victim].effectively_dead {
                killed_at = Some(ctx.frame);
                break;
            }
        }
        assert_eq!(killed_at, Some(10));
        // Retail's recurring dose has no source: no kill score and no
        // last-attacker record for the poisoner.
        assert_eq!(ctx.players.players[poisoner_player].skill_points, 0);
        assert_eq!(active_body(list, victim).last_damage_source, INVALID_ID);
        assert!(!ctx.players.players[victim_player]
            .attacked_by
            .contains(&poisoner_player));
        assert_ne!(poisoner_id, INVALID_ID);
    });
}
