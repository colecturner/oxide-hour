// The player's radar through a power brownout: `Player::hasRadar` and the
// disable/enable edge that `Energy::adjustPower` runs.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::energy::adjust_power;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object PowerFence
  KindOf = STRUCTURE POWERED
End
";

/// `DISABLED_UNDERPOWERED`.
const DISABLED_UNDERPOWERED: u32 = 1 << 6;

/// A two-player game from an INI, for making objects and adjusting power
/// through the public entry points.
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
    for name in ["", "Power"] {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"playerName"),
            DictValue::AsciiString(name.into()),
        );
        dict.set(
            keys.name_to_key(b"playerFaction"),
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
    f(&mut list, &mut ctx);
}

#[test]
fn brownout_takes_an_ordinary_radar_and_disables_a_powered_object() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let template = ctx.things.find_index(b"PowerFence").unwrap();
        let fence = new_object(list, ctx, template, team, 0).unwrap();
        ctx.players.players[1].add_radar(false);

        assert_eq!(ctx.players.players[1].radar_count, 1);
        assert_eq!(ctx.players.players[1].disable_proof_radar_count, 0);
        assert!(!ctx.players.players[1].radar_disabled);
        assert!(ctx.players.players[1].has_radar());
        assert_eq!(ctx.players.players[1].energy_production, 0);
        assert_eq!(ctx.players.players[1].energy_consumption, 0);
        assert_eq!(list.objects[fence].disabled_mask, 0);

        // One consumer with no production is a brownout.
        adjust_power(list, ctx, 1, -1, true);
        assert_eq!(ctx.players.players[1].energy_production, 0);
        assert_eq!(ctx.players.players[1].energy_consumption, 1);
        assert!(ctx.players.players[1].radar_disabled);
        assert!(!ctx.players.players[1].has_radar());
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);

        // Enough production for the consumer clears both the radar
        // restriction and the powered object's disabledness.
        adjust_power(list, ctx, 1, 1, true);
        assert_eq!(ctx.players.players[1].energy_production, 1);
        assert_eq!(ctx.players.players[1].energy_consumption, 1);
        assert!(!ctx.players.players[1].radar_disabled);
        assert!(ctx.players.players[1].has_radar());
        assert_eq!(list.objects[fence].disabled_mask, 0);
    });
}

#[test]
fn a_disable_proof_radar_survives_a_brownout_until_it_is_removed() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let template = ctx.things.find_index(b"PowerFence").unwrap();
        let _fence = new_object(list, ctx, template, team, 0).unwrap();
        ctx.players.players[1].add_radar(true);

        assert_eq!(ctx.players.players[1].radar_count, 1);
        assert_eq!(ctx.players.players[1].disable_proof_radar_count, 1);
        assert!(ctx.players.players[1].has_radar());

        adjust_power(list, ctx, 1, -1, true);
        assert!(ctx.players.players[1].radar_disabled);
        assert!(ctx.players.players[1].has_radar());

        adjust_power(list, ctx, 1, 1, true);
        assert!(!ctx.players.players[1].radar_disabled);
        assert!(ctx.players.players[1].has_radar());

        adjust_power(list, ctx, 1, -1, true);
        assert!(ctx.players.players[1].radar_disabled);
        assert!(ctx.players.players[1].has_radar());

        // Disable-proof is also in the normal count, so this leaves none.
        ctx.players.players[1].remove_radar(true);
        assert_eq!(ctx.players.players[1].radar_count, 0);
        assert_eq!(ctx.players.players[1].disable_proof_radar_count, 0);
        assert!(!ctx.players.players[1].has_radar());

        // Removing the restriction does not give a radar the player no
        // longer owns.
        adjust_power(list, ctx, 1, 1, true);
        assert!(!ctx.players.players[1].radar_disabled);
        assert!(!ctx.players.players[1].has_radar());
    });
}

#[test]
fn no_radar_is_no_radar_without_a_brownout() {
    with_game(|list, ctx| {
        assert_eq!(ctx.players.players[1].radar_count, 0);
        assert_eq!(ctx.players.players[1].disable_proof_radar_count, 0);
        assert!(!ctx.players.players[1].radar_disabled);
        assert!(!ctx.players.players[1].has_radar());

        adjust_power(list, ctx, 1, -1, true);
        assert!(ctx.players.players[1].radar_disabled);
        assert!(!ctx.players.players[1].has_radar());

        adjust_power(list, ctx, 1, 1, true);
        assert!(!ctx.players.players[1].radar_disabled);
        assert!(!ctx.players.players[1].has_radar());
    });
}
