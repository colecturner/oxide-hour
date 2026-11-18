// GLA Saboteur power-plant sabotage player state and the AI's supply
// source attack detection, through real templates and object lifecycles.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::energy::adjust_power;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::player::{NewGameContext, Player, PlayerList};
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
Object Dozer
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object CashGenerator
  KindOf = CASH_GENERATOR
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Harvester
  KindOf = HARVESTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Vehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
Object Attacker
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
End
";

/// `DISABLED_UNDERPOWERED`.
const DISABLED_UNDERPOWERED: u32 = 1 << 6;

/// A three-player game, players 1 and 2 being computer players with their
/// own default teams, for making objects through the real entry points.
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
    for name in ["", "Victim", "Attacker"] {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"playerName"),
            DictValue::AsciiString(name.into()),
        );
        // The attacker is the local human so the victim stays a computer
        // player with an AI, which owns the supply-source scan state.
        if name == "Attacker" {
            dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(true));
        }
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

fn new_thing(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[1].default_team;
    new_object(list, ctx, template, team, 0).unwrap()
}

/// Damage `object` from `source` through `attempt_damage`, which records
/// the body's last damage and the victim player's attack frame.
fn damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    source: usize,
    amount: f32,
) {
    let info = DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: Some(source),
        amount,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

#[test]
fn sabotage_expires_the_frame_after_its_last_frame() {
    with_game(|list, ctx| {
        ctx.frame = 100;
        let fence = new_thing(list, ctx, b"PowerFence");
        let player = 1;
        ctx.players.players[player].add_radar(false);
        ctx.players.players[player].energy_production = 10;
        ctx.players.players[player].energy_consumption = 5;

        let p = &mut ctx.players.players[player];
        p.set_power_sabotaged_till_frame(110);
        Player::on_power_brown_out_change(list, ctx, player, true);
        assert_eq!(ctx.players.players[player].power_sabotaged_till_frame, 110);
        assert!(ctx.players.players[player].radar_disabled);
        assert!(!ctx.players.players[player].has_radar());
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);
        // The outage makes even a player with enough raw production
        // powerless, and its supply ratio zero.
        assert!(!ctx.players.players[player].has_sufficient_power(100));
        assert_eq!(ctx.players.players[player].energy_supply_ratio_at(100), 0.0);

        // The stored frame itself is still sabotaged: only a later frame
        // clears it. At that exact frame the original's `<` test already
        // sees power again, but the radar and powered objects wait for
        // `Player::update` to clear the timer.
        ctx.frame = 110;
        assert!(ctx.players.players[player].has_sufficient_power(110));
        assert_eq!(ctx.players.players[player].energy_supply_ratio_at(110), 2.0);
        Player::update(list, ctx, player).unwrap();
        assert_eq!(ctx.players.players[player].power_sabotaged_till_frame, 110);
        assert!(ctx.players.players[player].radar_disabled);
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);

        ctx.frame = 111;
        Player::update(list, ctx, player).unwrap();
        assert_eq!(ctx.players.players[player].power_sabotaged_till_frame, 0);
        assert!(!ctx.players.players[player].radar_disabled);
        assert!(ctx.players.players[player].has_radar());
        assert_eq!(list.objects[fence].disabled_mask, 0);
    });
}

#[test]
fn sabotage_expiry_keeps_powered_objects_off_when_power_is_still_short() {
    with_game(|list, ctx| {
        ctx.frame = 50;
        let fence = new_thing(list, ctx, b"PowerFence");
        let player = 1;
        ctx.players.players[player].add_radar(false);
        ctx.players.players[player].energy_production = 1;
        ctx.players.players[player].energy_consumption = 5;
        ctx.players.players[player].set_power_sabotaged_till_frame(60);
        Player::on_power_brown_out_change(list, ctx, player, true);
        assert!(ctx.players.players[player].radar_disabled);
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);

        ctx.frame = 61;
        Player::update(list, ctx, player).unwrap();
        assert_eq!(ctx.players.players[player].power_sabotaged_till_frame, 0);
        // Production is still below consumption, so the expiry restores
        // the ordinary brownout state, not power.
        assert!(ctx.players.players[player].radar_disabled);
        assert!(!ctx.players.players[player].has_sufficient_power(61));
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);
    });
}

#[test]
fn adjusting_power_during_sabotage_keeps_the_brownout() {
    with_game(|list, ctx| {
        ctx.frame = 100;
        let fence = new_thing(list, ctx, b"PowerFence");
        let player = 1;
        ctx.players.players[player].add_radar(false);
        ctx.players.players[player].energy_production = 10;
        ctx.players.players[player].energy_consumption = 5;
        ctx.players.players[player].set_power_sabotaged_till_frame(110);
        Player::on_power_brown_out_change(list, ctx, player, true);
        assert!(ctx.players.players[player].radar_disabled);
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);

        // Raw production now equals consumption, which would normally be
        // enough, but the sabotage timer still says no power.
        ctx.frame = 105;
        adjust_power(list, ctx, player, 5, false);
        assert_eq!(ctx.players.players[player].energy_production, 5);
        assert!(!ctx.players.players[player].has_sufficient_power(105));
        assert_eq!(ctx.players.players[player].energy_supply_ratio_at(105), 0.0);
        assert!(ctx.players.players[player].radar_disabled);
        assert_eq!(list.objects[fence].disabled_mask, DISABLED_UNDERPOWERED);

        // At the stored frame the sabotage predicate is already false, as
        // in the original's `frame < power_sabotaged_till_frame` test, so
        // an adjustment with enough power restores it; the timer itself
        // waits for a later `Player::update`.
        ctx.frame = 110;
        adjust_power(list, ctx, player, 5, true);
        assert_eq!(ctx.players.players[player].energy_production, 10);
        assert!(ctx.players.players[player].has_sufficient_power(110));
        assert!(!ctx.players.players[player].radar_disabled);
        assert_eq!(list.objects[fence].disabled_mask, 0);
        assert_eq!(ctx.players.players[player].power_sabotaged_till_frame, 110);
    });
}

#[test]
fn supply_source_attacks_scan_on_the_ten_frame_cadence() {
    with_game(|list, ctx| {
        let victim = 1;
        let attacker_team = ctx.players.players[2].default_team;
        let attacker_template = ctx.things.find_index(b"Attacker").unwrap();
        let attacker = new_object(list, ctx, attacker_template, attacker_team, 0).unwrap();
        let dozer = new_thing(list, ctx, b"Dozer");
        let cash_generator = new_thing(list, ctx, b"CashGenerator");
        let harvester = new_thing(list, ctx, b"Harvester");
        let vehicle = new_thing(list, ctx, b"Vehicle");

        // Frame 0 cannot be attacked; it only starts the scan cadence.
        ctx.frame = 0;
        assert!(
            !ctx.players.players[victim].is_supply_source_attacked(list, ctx.teams, ctx.things, 0)
        );
        assert_eq!(
            ctx.players.players[victim].supply_source_attack_check_frame,
            10
        );
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            INVALID_ID
        );

        // A dozer damaged ten frames ago is still recent at frame 100.
        ctx.frame = 95;
        damage(list, ctx, dozer, attacker, 1.0);
        assert_eq!(ctx.players.players[victim].attacked_frame, 95);
        ctx.frame = 100;
        assert!(
            ctx.players.players[victim].is_supply_source_attacked(list, ctx.teams, ctx.things, 100)
        );
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            list.objects[dozer].id
        );
        assert_eq!(
            ctx.players.players[victim].supply_source_attack_check_frame,
            110
        );

        // Before the next check frame the answer is false and the recorded
        // center is cleared, even though a cash generator was hit.
        ctx.frame = 101;
        damage(list, ctx, cash_generator, attacker, 1.0);
        ctx.frame = 105;
        assert!(!ctx.players.players[victim]
            .is_supply_source_attacked(list, ctx.teams, ctx.things, 105));
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            INVALID_ID
        );
        assert_eq!(
            ctx.players.players[victim].supply_source_attack_check_frame,
            110
        );

        ctx.frame = 110;
        assert!(
            ctx.players.players[victim].is_supply_source_attacked(list, ctx.teams, ctx.things, 110)
        );
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            list.objects[cash_generator].id
        );
        assert_eq!(
            ctx.players.players[victim].supply_source_attack_check_frame,
            120
        );

        // A vehicle is not a supply source, and the earlier supply-source
        // damage is now older than ten frames.
        ctx.frame = 120;
        damage(list, ctx, vehicle, attacker, 1.0);
        assert!(!ctx.players.players[victim]
            .is_supply_source_attacked(list, ctx.teams, ctx.things, 120));
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            INVALID_ID
        );

        // An old body timestamp is ignored even when the player itself was
        // attacked recently.
        list.objects[harvester]
            .modules
            .iter_mut()
            .find_map(|module| match &mut module.state {
                iron_dunes_logic::module::ModuleState::ActiveBody(body) => Some(body),
                _ => None,
            })
            .unwrap()
            .last_damage_timestamp = 100;
        ctx.players.players[victim].attacked_frame = 130;
        ctx.players.players[victim].supply_source_attack_check_frame = 0;
        ctx.frame = 132;
        assert!(!ctx.players.players[victim]
            .is_supply_source_attacked(list, ctx.teams, ctx.things, 132));
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            INVALID_ID
        );

        // `clearLastAttacker` sets `m_lastDamageCleared` for
        // `getClearableLastAttacker`; the supply-source scan reads the last
        // damage itself and only skips a no-effect hit. Recent harvester
        // damage therefore still counts after a guard clears the attacker.
        {
            let body = list.objects[harvester]
                .modules
                .iter_mut()
                .find_map(|module| match &mut module.state {
                    iron_dunes_logic::module::ModuleState::ActiveBody(body) => Some(body),
                    _ => None,
                })
                .unwrap();
            body.last_damage_timestamp = 132;
            body.last_damage_cleared = true;
        }
        ctx.players.players[victim].attacked_frame = 132;
        ctx.players.players[victim].supply_source_attack_check_frame = 0;
        assert!(
            ctx.players.players[victim].is_supply_source_attacked(list, ctx.teams, ctx.things, 132)
        );
        assert_eq!(
            ctx.players.players[victim].attacked_supply_center,
            list.objects[harvester].id
        );
    });
}

/// The client's sounds of a brownout and its end: `setDisabledUntil` and
/// `clearDisabled` sound a structure's disabling and reenabling at its
/// position, and `disableRadar` / `enableRadar` the radar going offline
/// and online for the player (`okToPlayRadarEdgeSound`: past frame 0).
#[test]
fn a_brownout_sounds_the_buildings_and_the_radar() {
    use iron_dunes_logic::fx_events::FxEvent;
    with_game(|list, ctx| {
        ctx.frame = 100;
        let fence = new_thing(list, ctx, b"PowerFence");
        let at = list.objects[fence].position;
        let player = 1;
        ctx.players.players[player].add_radar(false);
        list.fx_events.clear();
        Player::on_power_brown_out_change(list, ctx, player, true);
        let sounds: Vec<_> = list
            .fx_events
            .iter()
            .filter(|e| matches!(e, FxEvent::MiscSoundAt { .. }))
            .cloned()
            .collect();
        assert_eq!(
            sounds,
            [
                FxEvent::MiscSoundAt {
                    field: "RadarNotifyOfflineSound",
                    position: None,
                    player: Some(player),
                },
                FxEvent::MiscSoundAt {
                    field: "BuildingDisabled",
                    position: Some(at),
                    player: None,
                },
            ]
        );
        // Already disabled by a power type: no second sound.
        list.fx_events.clear();
        Player::on_power_brown_out_change(list, ctx, player, true);
        assert!(!list
            .fx_events
            .iter()
            .any(|e| matches!(e, FxEvent::MiscSoundAt { .. })));

        list.fx_events.clear();
        Player::on_power_brown_out_change(list, ctx, player, false);
        let sounds: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                FxEvent::MiscSoundAt { field, .. } => Some(*field),
                _ => None,
            })
            .collect();
        assert_eq!(sounds, ["RadarNotifyOnlineSound", "BuildingReenabled"]);
    });
}
