// `ReplaceObjectUpgrade`: the completing object is removed from the
// pathfinder, destroyed, and replaced at the same transform on the same
// team; the replacement's create modules run as if built.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
    OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::upgrade::on_build_complete;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade TestUpgrade
End
Object ReplaceLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = TestUpgrade
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object ReplaceFake
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = ReplaceObjectUpgrade ModuleTag_Replace
    TriggeredBy = TestUpgrade
    ReplaceObject = ReplaceReal
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object ReplaceReal
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 2000
    InitialHealth = 2000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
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
    for name in ["", "Player_1", "Player_2"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        if name == "Player_1" {
            set(b"playerEnemies", DictValue::AsciiString("Player_2".into()));
        }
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
        frame: 2,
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

#[test]
fn a_completed_replace_object_upgrade_keeps_the_transform_and_team() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let fake = spawn(list, ctx, b"ReplaceFake", team);
        let old_id = list.objects[fake].id;
        set_position(list, ctx, fake, [123.25, -45.5, 7.0]).unwrap();
        set_orientation(list, ctx, fake, 0.75).unwrap();
        let old_position = list.objects[fake].position;
        let old_orientation = list.objects[fake].orientation;
        let lab = spawn(list, ctx, b"ReplaceLab", team);

        on_build_complete(list, lab, ctx).unwrap();

        assert_ne!(
            list.objects[fake].status & OBJECT_STATUS_DESTROYED,
            0,
            "the fake object was destroyed"
        );
        assert!(
            list.objects_to_destroy.contains(&fake),
            "the fake object is queued for destruction"
        );
        let real = list
            .objects
            .iter()
            .position(|o| {
                o.status & OBJECT_STATUS_DESTROYED == 0
                    && ctx.things.templates[o.template].name == b"ReplaceReal"
            })
            .expect("the replacement object exists");
        assert_ne!(list.objects[real].id, old_id);
        assert_eq!(list.objects[real].team, team);
        assert_eq!(list.objects[real].position, old_position);
        assert_eq!(list.objects[real].orientation, old_orientation);
        assert_eq!(
            list.objects[real].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0,
            "the replacement is built, not under construction"
        );
    });
}
