// `NeutronMissileSlowDeathBehavior`: a missile killed in flight starts the
// base slow death, then at each enabled `BlastInfo` delay applies its
// inner/outer-radius damage and topples everything in its outer radius, and
// at `DestructionDelay` the base destroys it. The stock Baikonur missile's
// six damage rings, delays, radii and 3501 ms destruction delay are from
// target/ini_dump/Data_INI_Object_weaponobjects.ini:1879-1968; the scorch,
// ground FX, burned shadows and push force are client-only or commented out
// in `reference/ea-NeutronMissileSlowDeathUpdate.cpp`.
//
// The tests drive the real INI parser, the object lifecycle and
// `GameLogic`'s frame loop: kill the object through `attempt_damage`, then
// update until the missile leaves the destroy list.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::{ModuleData, NeutronMissileSlowDeathBehaviorModuleData};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::slow_death::NeutronMissileState;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::topple::ToppleState;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// The stock six damage rings' `BlastNDelay`, in milliseconds.
const DELAYS_MS: [u32; 6] = [580, 660, 720, 850, 1000, 1180];
/// The stock `BlastNScorchDelay`, in milliseconds.
const SCORCH_DELAYS_MS: [u32; 6] = [100, 180, 260, 340, 420, 500];
/// The stock `BlastNInnerRadius`.
const INNER: [f32; 6] = [60.0, 90.0, 120.0, 150.0, 180.0, 60.0];
/// The stock `BlastNOuterRadius`.
const OUTER: [f32; 6] = [60.0, 90.0, 120.0, 150.0, 180.0, 210.0];
/// The stock `BlastNToppleSpeed`.
const TOPPLE: [f32; 6] = [0.5, 0.45, 0.42, 0.40, 0.38, 0.35];
/// The stock `BlastNPushForce`; the original leaves its application
/// commented out.
const PUSH: [f32; 6] = [10.0, 8.0, 6.0, 6.0, 6.0, 4.0];
/// Per-ring damage used to observe each of the six delays. The sixth ring
/// keeps the stock 3500/300 so its outer falloff can be checked too.
const MAX_DAMAGE: [f32; 6] = [100.0, 200.0, 300.0, 400.0, 500.0, 3500.0];
const MIN_DAMAGE: [f32; 6] = [10.0, 20.0, 30.0, 40.0, 50.0, 300.0];

fn objects(disabled_ring: Option<usize>) -> String {
    let mut ini = String::from(
        "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object TestTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object TestSmallTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 4000
    InitialHealth = 4000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object TestToppleTarget
  KindOf = IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000
    InitialHealth = 1000000
  End
  Behavior = ToppleUpdate ModuleTag_Topple
    KillWhenFinishedToppling = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
FXList TestNukeGround
  Sound
    Name = TestNukeSound
  End
End
Object TestNeutronMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000000000
    InitialHealth = 1000000000
  End
  Behavior = NeutronMissileSlowDeathBehavior ModuleTag_Death
    DestructionDelay = 3501
    ScorchMarkSize = 320
    FXList = TestNukeGround
",
    );
    for i in 0..6 {
        let enabled = if disabled_ring == Some(i) {
            "No"
        } else {
            "Yes"
        };
        ini.push_str(&format!(
            "    Blast{0}Enabled = {enabled}\n\
             \x20   Blast{0}Delay = {1}\n\
             \x20   Blast{0}ScorchDelay = {2}\n\
             \x20   Blast{0}InnerRadius = {3}\n\
             \x20   Blast{0}OuterRadius = {4}\n\
             \x20   Blast{0}MaxDamage = {5}\n\
             \x20   Blast{0}MinDamage = {6}\n\
             \x20   Blast{0}ToppleSpeed = {7}\n\
             \x20   Blast{0}PushForce = {8}\n",
            i + 1,
            DELAYS_MS[i],
            SCORCH_DELAYS_MS[i],
            INNER[i],
            OUTER[i],
            MAX_DAMAGE[i],
            MIN_DAMAGE[i],
            TOPPLE[i],
            PUSH[i],
        ));
    }
    ini.push_str(
        "  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7
  GeometryHeight = 60
End
",
    );
    ini
}

fn with_game<F>(disabled_ring: Option<usize>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(objects(disabled_ring).as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    let height_map = WorldHeightMap {
        width: 101,
        height: 101,
        data: vec![0; 101 * 101],
        boundaries: vec![(100, 100)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    data.global_data.partition_cell_size = 20.0;
    list.partition.init(&data.global_data, Some(&terrain));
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn some_team(ctx: &NewObjectContext<'_>) -> usize {
    ctx.players
        .players
        .iter()
        .find_map(|p| p.default_team)
        .expect("a team")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let team = some_team(ctx);
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn neutron_data(ctx: &NewObjectContext<'_>) -> NeutronMissileSlowDeathBehaviorModuleData {
    let template = template(ctx, b"TestNeutronMissile");
    ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::NeutronMissileSlowDeath(d) => Some(d.clone()),
            _ => None,
        })
        .expect("NeutronMissileSlowDeathBehavior data")
}

fn neutron_module(list: &ObjectList, missile: usize) -> usize {
    list.objects[missile]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SlowDeath(_)))
        .expect("a NeutronMissileSlowDeathBehavior")
}

fn neutron_state(list: &ObjectList, missile: usize) -> NeutronMissileState {
    let module = neutron_module(list, missile);
    let ModuleState::SlowDeath(state) = &list.objects[missile].modules[module].state else {
        unreachable!("a NeutronMissileSlowDeathBehavior")
    };
    state.neutron_missile
}

fn topple_state(list: &ObjectList, object: usize) -> (ToppleState, f32) {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Topple(_)))
        .expect("a ToppleUpdate");
    let ModuleState::Topple(state) = &list.objects[object].modules[module].state else {
        unreachable!("a ToppleUpdate")
    };
    (state.state, state.angular_velocity)
}

fn missile_destruction_frame(list: &ObjectList, missile: usize) -> u32 {
    let module = neutron_module(list, missile);
    let ModuleState::SlowDeath(state) = &list.objects[missile].modules[module].state else {
        unreachable!("a NeutronMissileSlowDeathBehavior")
    };
    state.destruction_frame
}

fn lethal() -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 2_000_000_000.0,
        kill: false,
        status_type: 0,
    }
}

/// A model condition as a bit, from the same name table the engine uses.
fn condition_bit(name: &str) -> u128 {
    let index = oxide_hour_data::module::MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

/// The first frame a blast may run: each check is `now - activation >
/// delay`, so an integer frame count just past the delay.
fn due_frame(activation: u32, delay: f32) -> u32 {
    activation + delay.floor() as u32 + 1
}

#[test]
fn six_blasts_damage_and_the_missile_is_destroyed_at_the_destruction_delay() {
    with_game(None, |list, ctx| {
        let d = neutron_data(ctx);
        for (index, blast) in d.blast_info[..6].iter().enumerate() {
            assert_eq!(
                blast.delay,
                oxide_hour_data::fields::duration_msecs_to_frames(DELAYS_MS[index] as f32),
                "Blast{}Delay",
                index + 1
            );
            assert_eq!(
                blast.scorch_delay,
                oxide_hour_data::fields::duration_msecs_to_frames(SCORCH_DELAYS_MS[index] as f32),
                "Blast{}ScorchDelay",
                index + 1
            );
        }
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", [100.0, 100.0, 0.0]);
        let missile_id = list.objects[missile].id;
        let initial_health = health(&list.objects[target]);

        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();

        let mut activation = None;
        let mut destruction_frame = None;
        let mut destroyed_frame = None;
        let mut frames = 0;
        while list.is_live(missile) {
            let now = ctx.frame;
            update_objects(list, ctx).expect("the neutron missile update is ported");
            if activation.is_none() {
                let state = neutron_state(list, missile);
                assert_ne!(state.activation_frame, 0);
                activation = Some(state.activation_frame);
                destruction_frame = Some(missile_destruction_frame(list, missile));
            }
            let activation = activation.expect("an activation frame");
            let mut expected_damage = 0.0;
            for blast in &d.blast_info {
                if blast.enabled && now.wrapping_sub(activation) as f32 > blast.delay {
                    // The target is at the missile: inside every inner
                    // radius, so each ring does its full damage.
                    expected_damage += blast.max_damage;
                }
            }
            assert_eq!(
                health(&list.objects[target]),
                initial_health - expected_damage,
                "damage after frame {now}"
            );
            if !list.is_live(missile) {
                destroyed_frame = Some(now);
            }
            frames += 1;
            assert!(frames < 500, "the missile never left the destroy list");
        }

        assert_eq!(destroyed_frame, destruction_frame);
        // `DestructionDelay = 3501` ms is 106 logic frames.
        assert_eq!(
            destruction_frame.expect("a destruction frame"),
            activation.expect("an activation frame") + 106
        );
        let total_damage: f32 = MAX_DAMAGE.iter().sum();
        assert_eq!(health(&list.objects[target]), initial_health - total_damage);
        assert_eq!(total_damage, 5000.0);
        assert!(list.find(missile_id).is_none());
    });
}

#[test]
fn the_activation_plays_its_fx_list_once_on_the_ground_below_the_missile() {
    with_game(None, |list, ctx| {
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 40.0]);
        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();
        let mut played = Vec::new();
        for _ in 0..5 {
            update_objects(list, ctx).expect("the neutron missile update is ported");
            for e in list.fx_events.iter() {
                if let oxide_hour_logic::fx_events::FxEvent::Fx {
                    cause: oxide_hour_logic::fx_events::FxCause::NeutronMissileActivation,
                    position,
                    primary,
                    ..
                } = e
                {
                    played.push((*position, *primary));
                }
            }
        }
        // `doFXPos` at the missile's x, y and the ground's height (the
        // test map is flat at 0), with no object.
        assert_eq!(played, vec![([100.0, 100.0, 0.0], None)]);
    });
}

#[test]
fn a_blast_topples_an_upright_object_at_its_topple_speed() {
    with_game(None, |list, ctx| {
        let d = neutron_data(ctx);
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"TestToppleTarget", [100.0, 100.0, 0.0]);

        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();

        update_objects(list, ctx).expect("the neutron missile update is ported");
        let activation = neutron_state(list, missile).activation_frame;
        let due = due_frame(activation, d.blast_info[0].delay);
        while ctx.frame < due {
            update_objects(list, ctx).expect("the neutron missile update is ported");
        }
        update_objects(list, ctx).expect("the neutron missile update is ported");
        let (state, angular_velocity) = topple_state(list, target);
        assert_eq!(state, ToppleState::Falling);
        // `ToppleUpdate`'s default InitialVelocityPercent is 20%.
        assert_eq!(angular_velocity, d.blast_info[0].topple_speed * 0.2);
    });
}

#[test]
fn a_disabled_blast_ring_does_nothing() {
    with_game(Some(2), |list, ctx| {
        let d = neutron_data(ctx);
        assert!(!d.blast_info[2].enabled);
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", [100.0, 100.0, 0.0]);
        // Inside the third ring (120) but outside the first two (60, 90):
        // only the disabled ring's scorch could mark it this early.
        let scorch_target = spawn(list, ctx, b"TestTarget", [200.0, 100.0, 0.0]);
        let burned = condition_bit("BURNED");
        let initial_health = health(&list.objects[target]);

        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();

        let mut activation = None;
        let mut disabled_due = None;
        let mut disabled_scorch_due = None;
        let mut enabled_scorch_due = None;
        let mut frames = 0;
        while list.is_live(missile) {
            let now = ctx.frame;
            update_objects(list, ctx).expect("the neutron missile update is ported");
            if activation.is_none() {
                let activated = neutron_state(list, missile).activation_frame;
                activation = Some(activated);
                disabled_due = Some(due_frame(activated, d.blast_info[2].delay));
                disabled_scorch_due = Some(due_frame(activated, d.blast_info[2].scorch_delay));
                enabled_scorch_due = Some(due_frame(activated, d.blast_info[3].scorch_delay));
            }
            let activation = activation.expect("an activation frame");
            let mut expected_damage = 0.0;
            for (index, blast) in d.blast_info.iter().enumerate() {
                if blast.enabled && now.wrapping_sub(activation) as f32 > blast.delay {
                    expected_damage += MAX_DAMAGE[index];
                }
            }
            assert_eq!(
                health(&list.objects[target]),
                initial_health - expected_damage,
                "damage after frame {now}"
            );
            if now == disabled_due.expect("the disabled ring's due frame") {
                // The third ring's delay has passed without its 300 damage.
                assert_eq!(
                    health(&list.objects[target]),
                    initial_health - MAX_DAMAGE[0] - MAX_DAMAGE[1],
                    "the disabled ring dealt damage at frame {now}"
                );
            }
            if now == disabled_scorch_due.expect("the disabled ring's scorch frame") {
                assert_eq!(
                    list.objects[scorch_target].module_conditions & burned,
                    0,
                    "the disabled ring scorched at frame {now}"
                );
            }
            if now == enabled_scorch_due.expect("the next enabled scorch frame") {
                assert_ne!(
                    list.objects[scorch_target].module_conditions & burned,
                    0,
                    "the next enabled ring did not scorch at frame {now}"
                );
            }
            frames += 1;
            assert!(frames < 500, "the missile never left the destroy list");
        }
        let enabled_total: f32 = MAX_DAMAGE
            .iter()
            .enumerate()
            .filter(|(index, _)| d.blast_info[*index].enabled)
            .map(|(_, damage)| *damage)
            .sum();
        assert_eq!(enabled_total, 4700.0);
        assert_eq!(
            health(&list.objects[target]),
            initial_health - enabled_total
        );
    });
}

#[test]
fn the_outer_radius_falloff_interpolates_before_the_minimum() {
    with_game(None, |list, ctx| {
        let d = neutron_data(ctx);
        // Only the sixth ring reaches 185: its stock 60/210 radii make the
        // falloff 1 - (185-60)/(210-60+0.01), above the 300 minimum.
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", [285.0, 100.0, 0.0]);
        let initial_health = health(&list.objects[target]);
        let blast = d.blast_info[5];
        let expected = blast.max_damage
            * (1.0
                - ((185.0 - blast.inner_radius)
                    / (blast.outer_radius - blast.inner_radius + 0.01)));
        assert!(expected > blast.min_damage);

        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();

        let mut activation = None;
        let mut ring_due = None;
        let mut frames = 0;
        while list.is_live(missile) {
            let now = ctx.frame;
            update_objects(list, ctx).expect("the neutron missile update is ported");
            if activation.is_none() {
                let activated = neutron_state(list, missile).activation_frame;
                activation = Some(activated);
                ring_due = Some(due_frame(activated, blast.delay));
            }
            let due = ring_due.expect("the sixth ring's due frame");
            let damage = if now >= due { expected } else { 0.0 };
            assert_eq!(
                health(&list.objects[target]),
                initial_health - damage,
                "damage after frame {now}"
            );
            frames += 1;
            assert!(frames < 500, "the missile never left the destroy list");
        }
        assert_eq!(health(&list.objects[target]), initial_health - expected);
    });
}

#[test]
fn the_outer_radius_falloff_stops_at_the_minimum_damage() {
    with_game(None, |list, ctx| {
        let d = neutron_data(ctx);
        // Only the sixth ring reaches 200: its stock inner/outer radii are
        // 60/210, and its falloff at 200 is below the stock 300 minimum.
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", [300.0, 100.0, 0.0]);
        let initial_health = health(&list.objects[target]);

        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();

        let mut activation = None;
        let mut ring_due = None;
        let mut frames = 0;
        while list.is_live(missile) {
            let now = ctx.frame;
            update_objects(list, ctx).expect("the neutron missile update is ported");
            if activation.is_none() {
                activation = Some(neutron_state(list, missile).activation_frame);
                ring_due = Some(due_frame(
                    activation.expect("an activation frame"),
                    d.blast_info[5].delay,
                ));
            }
            let due = ring_due.expect("the sixth ring's due frame");
            let expected = if now >= due { 300.0 } else { 0.0 };
            assert_eq!(
                health(&list.objects[target]),
                initial_health - expected,
                "damage after frame {now}"
            );
            frames += 1;
            assert!(frames < 500, "the missile never left the destroy list");
        }
        assert_eq!(health(&list.objects[target]), initial_health - 300.0);
    });
}

#[test]
fn the_blast_distance_sums_y_then_z_then_x_squared() {
    with_game(None, |list, ctx| {
        let d = neutron_data(ctx);
        // `doBlast`'s inlined `forceVector.length()` adds y², z² and then
        // x² (1.04 at 0x65e6a9). Only the sixth ring reaches this target
        // (181.4 away in 2D), and at this offset the order changes the f32
        // distance and with it the ring's falloff damage.
        let missile = spawn(list, ctx, b"TestNeutronMissile", [100.0, 100.0, 50.0]);
        let target = spawn(list, ctx, b"TestSmallTarget", [281.37, 101.11, 87.53]);
        let (m, t) = (
            list.objects[missile].position,
            list.objects[target].position,
        );
        let (x, y, z) = (t[0] - m[0], t[1] - m[1], t[2] - m[2]);
        let blast = d.blast_info[5];
        let damage = |dist: f32| {
            blast.max_damage
                * (1.0
                    - ((dist - blast.inner_radius)
                        / (blast.outer_radius - blast.inner_radius + 0.01)))
        };
        let retail = (y * y + z * z + x * x).sqrt();
        let in_order = (x * x + y * y + z * z).sqrt();
        assert!(damage(retail) > blast.min_damage && retail < blast.outer_radius);
        let initial_health = health(&list.objects[target]);
        let expected = initial_health - damage(retail);
        assert_ne!(expected, initial_health - damage(in_order));

        ctx.frame = 1;
        attempt_damage(list, ctx, missile, &lethal()).unwrap();
        let mut frames = 0;
        while list.is_live(missile) {
            update_objects(list, ctx).expect("the neutron missile update is ported");
            frames += 1;
            assert!(frames < 500, "the missile never left the destroy list");
        }
        assert_eq!(health(&list.objects[target]), expected);
    });
}
