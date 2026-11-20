//! `setPortraitByObject`'s disguised-enemy swap: an enemy of a
//! disguised bomb truck sees its disguise's template and player; its
//! owner and its allies see the truck itself.
use super::disguised_enemy;
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::stealth;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object BombTruck
  KindOf = VEHICLE DISGUISER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    DisguisesAsTeam = Yes
    DisguiseTransitionTime = 100
    DisguiseRevealTransitionTime = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
Object LookModel
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
";

fn relate(ctx: &mut NewObjectContext<'_>, a: usize, b: usize, r: Relationship) {
    ctx.players.players[a].relations.insert(b, r);
    ctx.players.players[b].relations.insert(a, r);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

#[test]
fn an_enemys_disguised_truck_shows_its_disguise_and_the_disguises_player() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Truck", false),
        ("Seen", true),
        ("Model", false),
    ] {
        let mut dict = Dict::default();
        let mut put = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        put(b"playerName", DictValue::AsciiString(name.into()));
        put(b"playerIsHuman", DictValue::Bool(human));
        put(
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
    let index = |name: &[u8]| players.players.iter().position(|p| p.name == name).unwrap();
    let (owner, seen, model_player) = (index(b"Truck"), index(b"Seen"), index(b"Model"));
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    relate(&mut ctx, owner, seen, Relationship::Enemies);
    relate(&mut ctx, owner, model_player, Relationship::Allies);
    let truck = spawn(
        &mut list,
        &mut ctx,
        b"BombTruck",
        owner,
        [100.0, 100.0, 0.0],
    );
    let model = spawn(
        &mut list,
        &mut ctx,
        b"LookModel",
        model_player,
        [300.0, 300.0, 0.0],
    );
    let model_template = list.objects[model].template;

    assert_eq!(
        disguised_enemy(&list, &ctx, truck, seen),
        None,
        "an undisguised truck is the truck"
    );
    stealth::disguise_as_object(&mut list, &ctx, truck, Some(model)).unwrap();
    for _ in 0..4 {
        update_objects(&mut list, &mut ctx).unwrap();
    }

    assert_eq!(
        disguised_enemy(&list, &ctx, truck, seen),
        Some((model_template, Some(Some(model_player)))),
        "the enemy sees the disguise and its player's upgrades"
    );
    assert_eq!(
        disguised_enemy(&list, &ctx, truck, model_player),
        None,
        "an ally of the truck sees the truck"
    );
    assert_eq!(
        disguised_enemy(&list, &ctx, truck, owner),
        None,
        "the owner sees the truck"
    );

    // `createMouseoverHint`: the same swap names and colours the
    // tooltip, unless the human is an observer.
    let tip = |viewer| crate::play::tip_identity(&list, &ctx, truck, viewer);
    let truck_template = list.objects[truck].template;
    assert_eq!(
        tip(seen),
        (model_template, Some(model_player), Some(model_player)),
        "an enemy's tooltip is the disguise's, in its player's colour"
    );
    assert_eq!(
        tip(model_player),
        (truck_template, Some(owner), Some(owner)),
        "an ally's tooltip is the truck's"
    );
    assert_eq!(tip(owner), (truck_template, Some(owner), Some(owner)));

    // `changeVisualDisguise`: everyone's drawable is the disguise's,
    // and an enemy's is in the disguise's player's colour.
    assert_eq!(crate::animate::drawn_template(&list, truck), model_template);
    ctx.players.players[owner].color = 0xff00_00ff;
    ctx.players.players[model_player].color = 0xff00_ff00;
    let colour = |viewer| crate::watch3d::drawn_house_colour(&list, &ctx, truck, viewer);
    let (blue, green) = ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
    assert_eq!(
        colour(Some(seen)),
        green,
        "an enemy sees the disguise's colour"
    );
    assert_eq!(colour(Some(model_player)), blue, "an ally sees the truck's");
    assert_eq!(colour(Some(owner)), blue);
    assert_eq!(colour(None), blue);
    ctx.players.players[seen].observer = true;
    assert_eq!(
        crate::watch3d::drawn_house_colour(&list, &ctx, truck, Some(seen)),
        blue,
        "an observer sees the truck's colour"
    );
    assert_eq!(
        crate::play::tip_identity(&list, &ctx, truck, seen),
        (truck_template, Some(owner), Some(owner)),
        "an observer, as in a replay, sees the truck"
    );
}
