// `JetSlowDeathBehavior`: an airborne jet crashes through its OCL phases and
// is destroyed, while one on the ground or at deck height only leaves debris.
// Client FX and the looping audio are omitted.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{JetSlowDeathBehaviorModuleData, ModuleData};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::process_destroy_list;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::weapon::WeaponStatus;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor JetTaxi
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 180
End
Locomotor Wing
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 10
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Locomotor DeadWing
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = NO_Z_MOTIVE_FORCE
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
  CirclingRadius = 50
  LocomotorWorksWhenDead = Yes
End
Object FallingJet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
    AerodynamicFriction = 0.0
  End
  Behavior = JetAIUpdate ModuleTag_AI
  End
  Behavior = JetSlowDeathBehavior ModuleTag_Death
    RollRate = 0.4
    FallHowFast = 25%
    DestructionDelay = 9999999
  End
  Locomotor = SET_NORMAL DeadWing
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Debris
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object InitialDebris
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object SecondaryDebris
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object HitGroundDebris
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object FinalDebris
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
ObjectCreationList OCL_Ground
  CreateObject
    ObjectNames = Debris
    ParticleSystem = GroundDebrisTrail
  End
End
ObjectCreationList OCL_Initial
  CreateObject
    ObjectNames = InitialDebris
  End
End
ObjectCreationList OCL_Secondary
  CreateObject
    ObjectNames = SecondaryDebris
  End
End
ObjectCreationList OCL_HitGround
  CreateObject
    ObjectNames = HitGroundDebris
  End
End
ObjectCreationList OCL_Final
  CreateObject
    ObjectNames = FinalDebris
  End
End
Object Tree
  KindOf = SHRUBBERY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = SPHERE
  GeometryMajorRadius = 2.0
End
DamageFX BunkerDamageFX
  ThrottleTime = DEFAULT 100
End
Armor BunkerArmor
  Armor = DEFAULT 100%
End
Object Bunker
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  ArmorSet
    Conditions = None
    Armor = BunkerArmor
    DamageFX = BunkerDamageFX
  End
  Geometry = SPHERE
  GeometryMajorRadius = 2.0
End
Object Jet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
    AerodynamicFriction = 0.0
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000
  End
  Behavior = JetSlowDeathBehavior ModuleTag_Death
    OCLOnGroundDeath = OCL_Ground
    OCLInitialDeath = OCL_Initial
    DelaySecondaryFromInitialDeath = 100
    OCLSecondary = OCL_Secondary
    OCLHitGround = OCL_HitGround
    DelayFinalBlowUpFromHitGround = 100
    OCLFinalBlowUp = OCL_Final
    RollRate = 0.4
    RollRateDelta = 50%
    PitchRate = 0.2
    FallHowFast = 25%
    DestructionDelay = 9999999
  End
  Locomotor = SET_NORMAL Wing
  Locomotor = SET_TAXIING JetTaxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Weapon JetMissile
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = RETURN_TO_BASE
  DeathType = NORMAL
End
Object ArmedJet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY JetMissile
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
    AerodynamicFriction = 0.0
  End
  Behavior = JetAIUpdate ModuleTag_AI
  End
  Behavior = JetSlowDeathBehavior ModuleTag_Death
    OCLInitialDeath = OCL_Initial
    RollRate = 0.4
    FallHowFast = 25%
    DestructionDelay = 9999999
  End
  Locomotor = SET_NORMAL Wing
  Locomotor = SET_TAXIING JetTaxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn jet_data(ctx: &NewObjectContext<'_>) -> JetSlowDeathBehaviorModuleData {
    let template = template(ctx, b"Jet");
    ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::JetSlowDeath(d) => Some(d.clone()),
            _ => None,
        })
        .expect("JetSlowDeathBehavior data")
}

fn jet_module(list: &ObjectList, jet: usize) -> usize {
    list.objects[jet]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SlowDeath(_)))
        .expect("a JetSlowDeathBehavior")
}

fn jet_state(list: &ObjectList, jet: usize) -> &iron_dunes_logic::slow_death::JetState {
    let module = jet_module(list, jet);
    let ModuleState::SlowDeath(state) = &list.objects[jet].modules[module].state else {
        unreachable!("a JetSlowDeathBehavior")
    };
    &state.jet
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI")
    };
    state
}

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn count(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = template(ctx, name);
    list.objects
        .iter()
        .filter(|o| o.template == template)
        .count()
}

fn lethal() -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn an_airborne_jet_rolls_and_loses_its_lift() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = jet_data(ctx);
        let jet = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 500.0]);
        ctx.frame = 1;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();

        assert_eq!(count(list, ctx, b"InitialDebris"), 1);
        assert!(ai_state(list, jet).is_ai_dead);
        let ai = ai_state(list, jet);
        let current = ai.current_locomotor.expect("a current locomotor");
        let locomotor = &ai.locomotor_set.locomotors[current];
        assert_eq!(
            locomotor.max_lift,
            -ctx.minefield.gravity * (1.0 - d.fall_how_fast)
        );
        assert_eq!(locomotor.max_turn_rate, 0.0);
        assert_eq!(jet_state(list, jet).roll_rate, d.roll_rate);
        assert_eq!(
            list.objects[jet].status & status_bit("DECK_HEIGHT_OFFSET"),
            0
        );
    });
}

#[test]
fn successive_updates_multiply_the_roll_and_fire_the_secondary_once() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = jet_data(ctx);
        let jet = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 500.0]);
        ctx.frame = 1;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        let death_frame = ctx.frame;
        let mut expected = d.roll_rate;

        let secondary_due = death_frame + d.delay_secondary_from_initial_death;
        for _ in 0..(d.delay_secondary_from_initial_death + 4) {
            let now = ctx.frame;
            update_objects(list, ctx).unwrap();
            let physics = physics_module(list, jet);
            let ModuleState::Physics(p) = &list.objects[jet].modules[physics].state else {
                unreachable!("a physics module")
            };
            assert_eq!(p.roll_rate, expected, "frame {now}");
            expected *= d.roll_rate_delta;
            assert_eq!(jet_state(list, jet).roll_rate, expected, "frame {now}");
            let due = if now < secondary_due { 0 } else { 1 };
            assert_eq!(
                count(list, ctx, b"SecondaryDebris"),
                due,
                "secondary at frame {now}"
            );
        }
        assert!(ctx.frame > secondary_due);
        assert_eq!(count(list, ctx, b"SecondaryDebris"), 1);
    });
}

#[test]
fn a_tree_hit_grounds_the_jet_once_and_starts_its_pitch() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = jet_data(ctx);
        let jet = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 500.0]);
        let tree = spawn(list, ctx, b"Tree", team, [100.0, 100.0, 0.0]);
        let tree_id = list.objects[tree].id;
        let physics = physics_module(list, jet);
        let ModuleState::Physics(p) = &mut list.objects[jet].modules[physics].state else {
            unreachable!("a physics module")
        };
        p.last_collidee = tree_id;

        ctx.frame = 1;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(count(list, ctx, b"HitGroundDebris"), 1);
        assert_ne!(jet_state(list, jet).timer_on_ground_frame, 0);
        let ModuleState::Physics(p) = &list.objects[jet].modules[physics].state else {
            unreachable!("a physics module")
        };
        assert_eq!(p.pitch_rate, d.pitch_rate);

        // Once on the ground, further updates never hit the tree again.
        update_objects(list, ctx).unwrap();
        assert_eq!(count(list, ctx, b"HitGroundDebris"), 1);
    });
}

#[test]
fn the_final_delay_runs_the_final_ocl_and_destroys_the_jet() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let d = jet_data(ctx);
        let jet = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 500.0]);
        let tree = spawn(list, ctx, b"Tree", team, [100.0, 100.0, 0.0]);
        let tree_id = list.objects[tree].id;
        let physics = physics_module(list, jet);
        let ModuleState::Physics(p) = &mut list.objects[jet].modules[physics].state else {
            unreachable!("a physics module")
        };
        p.last_collidee = tree_id;
        let jet_id = list.objects[jet].id;

        ctx.frame = 1;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        let on_ground = ctx.frame;
        update_objects(list, ctx).unwrap();
        assert_eq!(jet_state(list, jet).timer_on_ground_frame, on_ground);
        for _ in 0..d.delay_final_blow_up_from_hit_ground {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(count(list, ctx, b"FinalDebris"), 1);
        assert!(list.find(jet_id).is_none());
    });
}

#[test]
fn a_ground_or_deck_height_death_only_scatters_debris() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        // On the ground: no slow death at all.
        let grounded = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 0.0]);
        ctx.frame = 1;
        attempt_damage(list, ctx, grounded, &lethal()).unwrap();
        assert_eq!(count(list, ctx, b"Debris"), 1);
        assert_ne!(list.objects[grounded].status & OBJECT_STATUS_DESTROYED, 0);
        assert_eq!(
            list.objects[grounded].status & status_bit("DECK_HEIGHT_OFFSET"),
            0
        );
        assert!(!ai_state(list, grounded).is_ai_dead);
        process_destroy_list(list, ctx).unwrap();
        assert!(!list.is_live(grounded));

        // Significantly above the terrain but held at deck height.
        let deck = spawn(list, ctx, b"Jet", team, [200.0, 100.0, 500.0]);
        list.objects[deck].status |= status_bit("DECK_HEIGHT_OFFSET");
        ctx.frame = 2;
        attempt_damage(list, ctx, deck, &lethal()).unwrap();
        assert_eq!(count(list, ctx, b"Debris"), 2);
        assert_ne!(list.objects[deck].status & OBJECT_STATUS_DESTROYED, 0);
        assert_eq!(
            list.objects[deck].status & status_bit("DECK_HEIGHT_OFFSET"),
            0
        );
        assert!(!ai_state(list, deck).is_ai_dead);
    });
}

/// `doStuffToObj`'s `ParticleSystem`: the client is told to attach a
/// system of that template to each object the nugget made, and nothing
/// for a nugget without one.
#[test]
fn an_ocl_nuggets_particle_system_is_recorded_for_its_object() {
    use iron_dunes_logic::fx_events::FxEvent;
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let grounded = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 0.0]);
        ctx.frame = 1;
        attempt_damage(list, ctx, grounded, &lethal()).unwrap();
        let debris = list
            .objects
            .iter()
            .find(|o| o.template == template(ctx, b"Debris"))
            .expect("the ground OCL's debris")
            .id;
        let recorded: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                FxEvent::OclParticles { object, system } => Some((*object, system.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(recorded, vec![(debris, b"GroundDebrisTrail".to_vec())]);

        // OCL_Initial's nugget names no system.
        list.fx_events.clear();
        let airborne = spawn(list, ctx, b"Jet", team, [300.0, 100.0, 500.0]);
        ctx.frame = 2;
        attempt_damage(list, ctx, airborne, &lethal()).unwrap();
        assert!(!list
            .fx_events
            .iter()
            .any(|e| matches!(e, FxEvent::OclParticles { .. })));
    });
}

/// `ActiveBody::doDamageFX`: damage to a body whose armor set names a
/// `DamageFX` is noted for the client with the damage dealt; a body
/// without one notes nothing. The record changes no state.
#[test]
fn damage_to_a_body_with_damage_fx_is_recorded_for_the_client() {
    use iron_dunes_logic::fx_events::FxEvent;
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let bunker = spawn(list, ctx, b"Bunker", team, [100.0, 100.0, 0.0]);
        let tree = spawn(list, ctx, b"Tree", team, [200.0, 100.0, 0.0]);
        let expected = ctx.things.templates[template(ctx, b"Bunker")].armor_sets[0]
            .damage_fx
            .expect("the bunker's DamageFX");
        ctx.frame = 1;
        let hit = DamageInfo {
            amount: 10.0,
            ..lethal()
        };
        attempt_damage(list, ctx, bunker, &hit).unwrap();
        attempt_damage(list, ctx, tree, &hit).unwrap();
        let recorded: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                FxEvent::DamageFx {
                    object,
                    damage_fx,
                    damage_type,
                    amount,
                    source,
                    ..
                } => Some((*object, *damage_fx, *damage_type, *amount, *source)),
                _ => None,
            })
            .collect();
        let id = list.objects[bunker].id;
        assert_eq!(recorded, vec![(id, expected, 0, 10.0, None)]);
    });
}

/// `Object::attemptDamage` ends in `Radar::tryUnderAttackEvent`: each hit
/// that dealt damage, other than healing, from no source of the object's
/// own player, is noted in the order dealt (the radar's suppression lets
/// only the first of a frame's hits through, so in stock crafted t7 the
/// structure hit before a dozer gave China's `BASEUNDERATTACK`).
#[test]
fn damage_dealt_is_noted_for_the_radar_in_the_order_dealt() {
    use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
    use iron_dunes_logic::fx_events::FxEvent;
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let bunker = spawn(list, ctx, b"Bunker", team, [100.0, 100.0, 0.0]);
        let tree = spawn(list, ctx, b"Tree", team, [200.0, 100.0, 0.0]);
        let own = spawn(list, ctx, b"Tree", team, [300.0, 100.0, 0.0]);
        ctx.frame = 1;
        let hit = DamageInfo {
            amount: 10.0,
            ..lethal()
        };
        attempt_damage(list, ctx, tree, &hit).unwrap();
        attempt_damage(list, ctx, bunker, &hit).unwrap();
        // Healing and a hit from the object's own player are not attacks.
        let healing = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "HEALING")
            .unwrap();
        let heal = DamageInfo {
            damage_type: healing,
            ..hit
        };
        attempt_damage(list, ctx, bunker, &heal).unwrap();
        let friendly = DamageInfo {
            source: Some(own),
            ..hit
        };
        attempt_damage(list, ctx, tree, &friendly).unwrap();
        let noted: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                FxEvent::UnderAttack {
                    object, position, ..
                } => Some((*object, *position)),
                _ => None,
            })
            .collect();
        let at = |i: usize| (list.objects[i].id, list.objects[i].position);
        assert_eq!(noted, vec![at(tree), at(bunker)]);
    });
}

#[test]
fn a_jet_death_does_not_report_unsupported() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let jet = spawn(list, ctx, b"Jet", team, [100.0, 100.0, 500.0]);
        ctx.frame = 1;
        // Both the death and the following frame must run the ported path.
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(list.is_live(jet));
        assert_eq!(count(list, ctx, b"InitialDebris"), 1);
    });
}

/// `AIUpdateInterface::update` locks the machine as it enters `AI_DEAD`
/// (ea-AIUpdate.cpp:1109-1114), and a locked `StateMachine::setState`
/// refuses (ea-StateMachine.cpp:542-552). So when `JetAIUpdate::update`
/// finds a dead jet out of its return-to-base ammo during a guard, its
/// flags change but the jet stays dead: no return path, no thrust toward
/// an airfield. In ShockWave crafted w2-homeland-2v2 a MiG died having fired
/// its last missile, and the port flew it back toward its airfield for a
/// frame (first divergence 6194).
#[test]
fn a_dead_jet_out_of_ammo_in_a_guard_stays_dead() {
    with_game(|list, ctx| {
        let team = some_team(ctx);
        let jet = spawn(list, ctx, b"ArmedJet", team, [100.0, 100.0, 500.0]);
        let module = list.objects[jet]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI");
        ctx.frame = 1;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(matches!(
            ai_state(list, jet).machine.as_ref().map(|m| &m.state),
            Some(AiStateId::Dead)
        ));

        // Out of its return-to-base clip while a guard allowed the reload.
        let now = ctx.frame;
        let weapon = list.objects[jet].weapon_set.weapons[0]
            .as_mut()
            .expect("the missile");
        weapon.ammo_in_clip = 0;
        weapon.status = WeaponStatus::OutOfAmmo;
        weapon.when_we_can_fire_again = now;
        let ModuleState::Ai(state) = &mut list.objects[jet].modules[module].state else {
            unreachable!("an AI");
        };
        let flags = state.jet.as_mut().expect("a jet");
        flags.allow_air_loco = true;
        flags.allow_interrupt_for_reload = true;

        update_objects(list, ctx).unwrap();
        let ai = ai_state(list, jet);
        assert!(matches!(
            ai.machine.as_ref().map(|m| &m.state),
            Some(AiStateId::Dead)
        ));
        assert!(
            ai.path.is_none(),
            "the locked dead machine refuses the return for landing, so no path"
        );
        let flags = ai.jet.as_ref().expect("a jet");
        assert!(flags.use_special_return_loco);
        assert!(flags.has_pending_command);
        assert!(!flags.allow_interrupt_for_reload);
    });
}

/// The roll about the jet's forward axis its matrix shows.
fn roll_angle(list: &ObjectList, jet: usize) -> f32 {
    let r = list.objects[jet].rotation.expect("a rotation");
    r[2][1].atan2(r[2][2])
}

#[test]
fn a_dying_jet_circles_while_its_cached_height_is_above_the_terrain() {
    // `maintainCurrentPositionWings` asks `isAboveTerrain`, the cached
    // height, and `JetSlowDeathBehavior::update` asks `getHeightAboveTerrain`
    // on the ground layer. Each frame the circling turns the jet level at
    // its heading before physics rolls it once; a layer change keeps the
    // cache, so on the frame after a jet moves onto a bridge's layer it is
    // still circling (crafted r7-mountainfox-hard-ffa4 at 7438).
    with_game(|list, ctx| {
        let team = some_team(ctx);
        // Its locomotor works when it is dead, and it keeps its roll rate
        // (no RollRateDelta).
        let jet = spawn(list, ctx, b"FallingJet", team, [100.0, 100.0, 500.0]);
        ctx.frame = 1;
        attempt_damage(list, ctx, jet, &lethal()).unwrap();
        // A jet killed in flight is still under its locomotor's force.
        let physics = physics_module(list, jet);
        let ModuleState::Physics(p) = &mut list.objects[jet].modules[physics].state else {
            unreachable!("a physics module")
        };
        p.motive_force_expires = u32::MAX;
        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
        }
        let single = roll_angle(list, jet);
        update_objects(list, ctx).unwrap();
        assert_eq!(roll_angle(list, jet), single, "a fresh roll each frame");

        // Below the ground, yet the cached height says it is above.
        list.objects[jet].position[2] = -5.0;
        list.objects[jet].altitude_cache.set(Some(50.0));
        update_objects(list, ctx).unwrap();
        assert_eq!(roll_angle(list, jet), single, "still circling");

        // Physics put it on the ground and cached that: it no longer
        // circles, so the roll adds up.
        update_objects(list, ctx).unwrap();
        assert_ne!(roll_angle(list, jet), single);
    });
}
