// The damage-state and slow-death callbacks the port's guards name:
// `TransitionDamageFX` aims its object creation list at the source of the
// `DamageInfo` the state change came from (reference/ea-TransitionDamageFX.cpp
// :310-426), and a die rolls among every applicable `SlowDeathBehavior` by
// its probability modifier (reference/ea-SlowDeathBehavior.cpp:480-526).
// Client FX, sounds and particles are omitted.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo, BODY_REALLYDAMAGED};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::slow_death::SlowDeathState;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `SLOW_DEATH_ACTIVATED` in reference/ea-SlowDeathBehavior.h.
const SLOW_DEATH_ACTIVATED_FLAG: u32 = 1 << 0;

const OBJECTS: &str = "\
GameData
  UnitDamagedThreshold = 0.5
  UnitReallyDamagedThreshold = 0.1
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  Appearance = TWO_LEGS
End
Locomotor Rocket
  Surfaces = AIR
  Speed = 100
  Acceleration = 600
  TurnRate = 360
  Appearance = THRUST
End
Weapon MarkerMissileLauncher
  AttackRange = 500.0
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 100.0
  ProjectileObject = MarkerMissile
End
Object MarkerMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = No
    FuelLifetime = 100
    IgnitionDelay = 0
    InitialVelocity = 50
    DistanceToTravelBeforeTurning = 0
    DistanceToTargetForLock = 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = SPHERE
  GeometryMajorRadius = 0.5
End
ObjectCreationList OCL_AtTarget
  FireWeapon
    Weapon = MarkerMissileLauncher
  End
End
Object DamageBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransitionDamageFX ModuleTag_FX
    ReallyDamagedOCL1 = Loc: X:0 Y:0 Z:0 OCL:OCL_AtTarget
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Tank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Tower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Roller
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SlowDeathBehavior ModuleTag_DeathA
    ProbabilityModifier = 1
    SinkDelay = 10
    SinkDelayVariance = 0
    DestructionDelay = 20
    DestructionDelayVariance = 0
  End
  Behavior = SlowDeathBehavior ModuleTag_DeathB
    ProbabilityModifier = 3
    SinkDelay = 30
    SinkDelayVariance = 0
    DestructionDelay = 40
    DestructionDelayVariance = 0
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 2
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
    for name in ["", "Human"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(name == "Human"));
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
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = iron_dunes_logic::terrain::Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(7);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 1,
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn team(ctx: &NewObjectContext<'_>) -> usize {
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
    let template = ctx.things.find_index(name).expect("a template");
    let team = team(ctx);
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn damage(source: usize, amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "SMALL_ARMS")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&n| n == "NORMAL")
            .expect("a death type"),
        source: Some(source),
        amount,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn transition_damage_fx_ocl_targets_the_state_changes_own_source() {
    with_game(|list, ctx| {
        let building = spawn(list, ctx, b"DamageBuilding", [0.0, 0.0, 0.0]);
        let tank = spawn(list, ctx, b"Tank", [10.0, 0.0, 0.0]);
        let tower = spawn(list, ctx, b"Tower", [100.0, 0.0, 0.0]);

        // A vehicle hit is retained as the body's last damage source.
        attempt_damage(list, ctx, building, &damage(tank, 60.0)).unwrap();
        // A second hit in the same frame from a non-faction structure does
        // not replace it, so the body's retained source stays the tank.
        attempt_damage(list, ctx, building, &damage(tower, 31.0)).unwrap();
        assert_eq!(iron_dunes_logic::body::health(&list.objects[building]), 9.0);
        let module = list.objects[building].body.expect("a body");
        let ModuleState::ActiveBody(body) = &list.objects[building].modules[module].state else {
            panic!("an active body");
        };
        assert_eq!(body.last_damage_source, list.objects[tank].id);
        assert_eq!(body.damage_state, BODY_REALLYDAMAGED);

        // The OCL's missile aims where the original passes
        // `damageInfo->in.m_sourceID`'s position, the tower, not the
        // retained last damage source.
        let missile_template = ctx.things.find_index(b"MarkerMissile").expect("a missile");
        let missile = list
            .objects
            .iter()
            .position(|o| o.template == missile_template)
            .expect("the OCL's missile");
        let module = list.objects[missile]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("a missile AI");
        let ModuleState::Ai(ai) = &list.objects[missile].modules[module].state else {
            panic!("a missile AI");
        };
        let target = ai.missile.as_ref().expect("a missile").original_target_pos;
        assert_eq!(target, [100.0, 0.0, 0.0]);
    });
}

#[test]
fn a_die_rolls_once_for_all_applicable_slow_deaths() {
    with_game(|list, ctx| {
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|&n| n == "SMALL_ARMS")
                .expect("a damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|&n| n == "NORMAL")
                .expect("a death type"),
            source: None,
            amount: 1000.0,
            kill: false,
            status_type: 0,
        };
        let mut seen_one = false;
        let mut seen_three = false;
        // The roll is the first draw after object creation. The seed sweep
        // covers both `ProbabilityModifier` sides; the AI's dead flag makes
        // the later SlowDeathBehavior die callbacks decline, so one death
        // begins whatever the roll is.
        for seed in 1..=64 {
            *ctx.random = Random::new(seed);
            // The generator's first value is always odd, so its first
            // 1..=4 roll cannot be 1. Spend one draw to cover both sides of
            // the probability split.
            ctx.random.next_u32();
            let roller = spawn(list, ctx, b"Roller", [50.0 + seed as f32, 50.0, 0.0]);
            let now = ctx.frame;
            let mut expected = ctx.random.clone();
            let roll = expected.inclusive_i32(1, 4);
            assert!((1..=4).contains(&roll), "seed {seed}");

            attempt_damage(list, ctx, roller, &info).unwrap();

            let slow: Vec<(usize, SlowDeathState)> = list.objects[roller]
                .modules
                .iter()
                .enumerate()
                .filter_map(|(module, m)| match &m.state {
                    ModuleState::SlowDeath(state) => Some((module, *state)),
                    _ => None,
                })
                .collect();
            assert_eq!(slow.len(), 2, "seed {seed}");
            let activated: Vec<(usize, SlowDeathState)> = slow
                .iter()
                .filter_map(|&(module, state)| {
                    (state.flags & SLOW_DEATH_ACTIVATED_FLAG != 0).then_some((module, state))
                })
                .collect();
            assert_eq!(activated.len(), 1, "seed {seed}: one slow death begins");
            let (module, state) = activated[0];
            // The one-modifier module is first; the three-modifier one takes
            // every roll but 1 (reference/ea-SlowDeathBehavior.cpp:508-525).
            let expected_module = if roll == 1 { slow[0].0 } else { slow[1].0 };
            assert_eq!(module, expected_module, "seed {seed}, roll {roll}");

            let ModuleKind::Behavior(i) = list.objects[roller].modules[module].kind else {
                panic!("a behavior module");
            };
            let ModuleData::SlowDeath(data) = &ctx.things.module_data
                [ctx.things.templates[list.objects[roller].template].behavior_modules[i].data]
                .data
            else {
                panic!("a SlowDeathBehavior");
            };
            assert_eq!(state.sink_frame, now + data.sink_delay, "seed {seed}");
            assert_eq!(
                state.destruction_frame,
                now + data.destruction_delay,
                "seed {seed}"
            );
            assert!(
                state.midpoint_frame >= now + (0.35 * data.destruction_delay as f32) as u32
                    && state.midpoint_frame <= now + (0.65 * data.destruction_delay as f32) as u32,
                "seed {seed}"
            );
            if module == slow[0].0 {
                seen_one = true;
            } else {
                seen_three = true;
            }
        }
        assert!(seen_one, "the one-modifier death is reached on a roll of 1");
        assert!(
            seen_three,
            "the three-modifier death is reached on rolls above 1"
        );
    });
}
