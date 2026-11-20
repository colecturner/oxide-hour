//! A garrisoned rider's attack on a fixed position takes its best fire
//! point, as `AIAttackAimAtTargetState::onEnter` asks the enclosing
//! `GarrisonContain` (`attemptBestFirePointPosition(source, weapon,
//! targetPos)`), and releases it again when the position is out of range.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::{health, BodyGlobals};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiStateId, AttackStage, AttackState, CommandSource, ModuleState, MoveToState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponStatus;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon ShortRangeGun
  AttackRange = 100.0
  MinimumAttackRange = 20.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object GI
  TransportSlotCount = 1
  KindOf = INFANTRY CAN_ATTACK
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = No
    MoodAttackCheckRate = 1
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object ShortGI
  TransportSlotCount = 1
  KindOf = INFANTRY CAN_ATTACK
  VisionRange = 200
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ShortRangeGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = No
    MoodAttackCheckRate = 1
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = BUNKER
    End
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object OpenBunker
  KindOf = STRUCTURE IMMOBILE
  Scale = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Draw = W3DModelDraw ModuleTag_Draw
    DefaultConditionState
      Model = BUNKER
    End
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 4
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Victim
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
";

/// `BUNKER`'s four fire points: 30 east, west, north and south of it.
fn bunker_w3d() -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        out
    };
    let bones = [
        ("FIREPOINT01", [30.0, 0.0, 0.0]),
        ("FIREPOINT02", [-30.0, 0.0, 0.0]),
        ("FIREPOINT03", [0.0, 30.0, 0.0]),
        ("FIREPOINT04", [0.0, -30.0, 0.0]),
    ];
    let mut pivots = vec![pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3])];
    for (n, t) in bones {
        pivots.push(pivot(n, 0, t));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name("BUNKER", 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name("BUNKER", 16));
    header.extend(name("BUNKER", 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

fn bunker_art() -> RefCell<ArtLibrary> {
    let model = bunker_w3d();
    let mut art = ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\BUNKER.w3d")
            .then(|| model.clone()))
    });
    art.standard_public_bones = vec![b"FirePoint".to_vec()];
    RefCell::new(art)
}

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let art = bunker_art();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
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
        art: Some(&art),
    };
    pathfind::new_map(&mut list, &ctx);
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, own, theirs);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("a machine"),
        _ => unreachable!("an AI module"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AttackState {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn weapon(list: &ObjectList, object: usize) -> &iron_dunes_logic::weapon::Weapon {
    list.objects[object].weapon_set.weapons[0]
        .as_ref()
        .expect("a loaded weapon")
}

fn garrison_points(
    list: &ObjectList,
    building: usize,
) -> Option<&iron_dunes_logic::contain::GarrisonPoints> {
    list.objects[building]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => state.points.as_deref(),
            _ => None,
        })
}

fn at_point(list: &ObjectList, building: usize, rider: usize) -> bool {
    garrison_points(list, building).is_some_and(|p| {
        p.data
            .iter()
            .flatten()
            .any(|d| d.object == list.objects[rider].id)
    })
}

fn position(list: &ObjectList, object: usize) -> [f32; 3] {
    list.objects[object].position
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4)
}

/// Order the GI into the building through the real `AIEnterState` path and
/// run frames until it is contained.
fn enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, building: usize, rider: usize) {
    iron_dunes_logic::partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(building) {
            // The frame that contained the rider may have run the garrison's
            // module before it was added; one more loads its points.
            update_objects(list, ctx).unwrap();
            return;
        }
    }
    panic!("the rider did not enter the garrison");
}

/// Put the attack machine in the position-form attack that
/// `chase::ai_attack_position` constructs before it calls `enter_approach`:
/// the approach with the goal position set. The order's own `enter_approach`
/// cannot leave that state for a held rider, because it treats any disabled
/// object as immobile and ends the attack; that lives in `ai/chase.rs`,
/// outside this change. The ordinary update dispatch then runs
/// `AIAttackApproachTargetState`, whose in-range success or failure enters
/// `AIAttackAimAtTargetState::onEnter`.
fn install_position_attack(list: &mut ObjectList, object: usize, position: [f32; 3]) {
    let module = ai_module(list, object);
    let state = match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    };
    let move_to = MoveToState {
        goal_position: [0.0; 3],
        path_goal_position: [0.0; 3],
        blocked_repath_timestamp: 0,
        adjusts_destination: true,
        waiting_for_path: false,
        try_one_more_repath: true,
        path_timestamp: 0,
    };
    let machine = state.machine.as_mut().expect("a machine");
    machine.goal_position = position;
    machine.goal_object = INVALID_ID;
    machine.sleep_till = 0;
    machine.state = AiStateId::Attack(Box::new(AttackState {
        stage: AttackStage::Approach,
        goal: INVALID_ID,
        victim_team: None,
        original_victim_pos: position,
        can_turn_in_place: false,
        set_locomotor: false,
        pursue_move: move_to.clone(),
        approach_move: move_to,
        initial_pursue: true,
        initial_approach: true,
        prev_victim_pos: [0.0; 3],
        approach_timestamp: 0,
        stop_if_in_range: false,
        locked_weapon_on_enter: None,
        follow: false,
        owner_goal: None,
    }));
    list.objects[object].status |= status_bit("IS_ATTACKING");
}

/// Put the attack machine at the fire stage, as an aim success does, with its
/// clip reloading so the next dispatch takes the fire state's failure
/// transition back into aim. That transition is where `enter_position_aim`
/// asks the garrison for a fire point, even when the order's approach entry
/// cannot be reached for a held rider (`ai/chase.rs`).
fn install_position_attack_at_fire(list: &mut ObjectList, object: usize, position: [f32; 3]) {
    install_position_attack(list, object, position);
    let module = ai_module(list, object);
    let state = match &mut list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.as_mut().expect("a machine"),
        _ => unreachable!("an AI module"),
    };
    match &mut state.state {
        AiStateId::Attack(attack) => attack.stage = AttackStage::Fire,
        _ => unreachable!("an attack"),
    }
    let current = list.objects[object].weapon_set.current;
    if let Some(weapon) = list.objects[object].weapon_set.weapons[current].as_mut() {
        weapon.status = WeaponStatus::ReloadingClip;
        weapon.when_we_can_fire_again = u32::MAX;
    }
}

/// Give the real position-order entry point and then install the attack state
/// it builds. The order itself ends idle for a held rider because
/// `chase::enter_approach` treats a disabled object as immobile; the state it
/// would leave for a mobile unit is what the ordinary update dispatch runs.
fn order_position_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    position: [f32; 3],
) {
    ai_attack_position(
        list,
        ctx,
        object,
        module,
        position,
        60,
        CommandSource::Script,
    )
    .unwrap();
    install_position_attack(list, object, position);
}

#[test]
fn the_fixture_model_has_its_fire_points() {
    // Four fire points 30 from the bunker's center; with the template's
    // scale, the garrison point array starts with these, not its center.
    let art = bunker_art();
    let names: [&[u8]; 1] = [b"FirePoint"];
    let bones = art
        .borrow_mut()
        .pristine_bones(b"bunker", 1.0, None, names)
        .unwrap()
        .clone();
    let found: Vec<_> = bones
        .iter()
        .filter(|(n, _)| n.starts_with(b"firepoint"))
        .map(|(_, m)| m.translation())
        .collect();
    assert_eq!(
        found,
        [
            [30.0, 0.0, 0.0],
            [-30.0, 0.0, 0.0],
            [0.0, 30.0, 0.0],
            [0.0, -30.0, 0.0]
        ]
    );
}

#[test]
fn a_garrisoned_rider_attacks_a_position_from_its_best_fire_point() {
    with_game(|list, ctx, own, _theirs| {
        let bunker = spawn(list, ctx, b"Bunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        enter(list, ctx, bunker, gi);
        let module = ai_module(list, gi);
        order_position_attack(list, ctx, gi, module, [150.0, 100.0, 0.0]);
        // The approach cannot move a held rider; the in-range fallback enters
        // the aim state, which asks the garrison for the fire point nearest
        // the position: 30 east, from the bunker's center.
        update_objects(list, ctx).unwrap();
        assert!(matches!(machine(list, gi).state, AiStateId::Attack(_)));
        assert_eq!(attack_state(list, gi).stage, AttackStage::Aim);
        assert!(
            close(position(list, gi), [130.0, 100.0, 0.0]),
            "{:?}",
            position(list, gi)
        );
        assert!(at_point(list, bunker, gi));
        // Then it aims, fires the position, and stays on its point.
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            if weapon(list, gi).last_fire_frame > 0 {
                break;
            }
        }
        assert!(weapon(list, gi).last_fire_frame > 0);
        assert_eq!(attack_state(list, gi).stage, AttackStage::Aim);
        assert_eq!(list.objects[gi].contained_by, Some(bunker));
        assert!(at_point(list, bunker, gi));
        assert!(close(position(list, gi), [130.0, 100.0, 0.0]));
    });
}

#[test]
fn a_garrisoned_rider_on_an_out_of_range_position_releases_the_failed_fire_point() {
    with_game(|list, ctx, own, _theirs| {
        let bunker = spawn(list, ctx, b"Bunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        enter(list, ctx, bunker, gi);
        let module = ai_module(list, gi);
        order_position_attack(list, ctx, gi, module, [400.0, 100.0, 0.0]);
        // The order's own approach entry stops in `ai/chase.rs` for a held
        // rider; the fire-to-aim transition is the one that asks the
        // garrison for the point. The position is out of range from both the
        // center and the nearest free point, so the helper must remove the
        // rider again.
        install_position_attack_at_fire(list, gi, [400.0, 100.0, 0.0]);
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(weapon(list, gi).last_fire_frame, 0);
        assert_eq!(list.objects[gi].contained_by, Some(bunker));
        assert!(close(position(list, gi), [100.0, 100.0, 0.0]));
        assert!(!at_point(list, bunker, gi));
    });
}

#[test]
fn a_fire_point_below_the_minimum_range_releases_the_rider() {
    // A position 35 east is in range from the center, but the nearest free
    // point, 30 east, is too close for a weapon whose minimum range is 20:
    // the position overload places the rider there, fails the range check
    // and puts it back at the center. The garrison's own update then runs
    // `addValidObjectsToGarrisonPoints`, which puts a rider attacking a
    // position (`getCurrentVictimPos`) back at the point nearest it.
    with_game(|list, ctx, own, _theirs| {
        let bunker = spawn(list, ctx, b"Bunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"ShortGI", own, [110.0, 100.0, 0.0]);
        enter(list, ctx, bunker, gi);
        let module = ai_module(list, gi);
        order_position_attack(list, ctx, gi, module, [135.0, 100.0, 0.0]);
        update_objects(list, ctx).unwrap();
        assert!(matches!(machine(list, gi).state, AiStateId::Attack(_)));
        assert_eq!(attack_state(list, gi).stage, AttackStage::Aim);
        assert!(close(position(list, gi), [130.0, 100.0, 0.0]));
        assert!(at_point(list, bunker, gi));
    });
}

#[test]
fn a_non_enclosing_garrison_has_no_fire_point_and_does_not_error() {
    with_game(|list, ctx, own, _theirs| {
        let bunker = spawn(list, ctx, b"OpenBunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        enter(list, ctx, bunker, gi);
        let module = ai_module(list, gi);
        order_position_attack(list, ctx, gi, module, [150.0, 100.0, 0.0]);
        assert!(garrison_points(list, bunker).is_none());
        let mut fired = false;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            fired |= weapon(list, gi).last_fire_frame > 0;
        }
        assert!(fired);
        assert!(garrison_points(list, bunker).is_none());
        assert_eq!(list.objects[gi].contained_by, Some(bunker));
    });
}

#[test]
fn an_object_victim_still_selects_and_keeps_its_best_fire_point() {
    with_game(|list, ctx, own, theirs| {
        let bunker = spawn(list, ctx, b"Bunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [150.0, 100.0, 0.0]);
        enter(list, ctx, bunker, gi);
        let module = ai_module(list, gi);
        ai_attack_object_with_max_shots(list, ctx, gi, module, victim, 60, CommandSource::Script)
            .unwrap();
        let mut seen_at_point = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            seen_at_point |= at_point(list, bunker, gi);
            if health(&list.objects[victim]) < 100.0 {
                break;
            }
        }
        assert!(seen_at_point);
        assert!(health(&list.objects[victim]) < 100.0);
        assert_eq!(list.objects[gi].contained_by, Some(bunker));
        assert!(at_point(list, bunker, gi));
        assert!(close(position(list, gi), [130.0, 100.0, 0.0]));
    });
}

/// `WeaponSet::getAbleToUseWeaponAgainstTarget` tests a rider of an
/// enclosing garrison as if at the free fire point closest to the victim
/// (`calcBestGarrisonPosition`, `isSourceObjectWithGoalPositionWithinAttackRange`),
/// not at its own position, and a contained rider out of range there cannot
/// attack. The circles' radii are 4 and 4√2, the range 100 less a quarter
/// cell.
#[test]
fn a_garrisoned_riders_range_is_from_the_closest_free_fire_point() {
    use iron_dunes_logic::ai::mood::is_able_to_attack_specific_object;
    with_game(|list, ctx, own, theirs| {
        let bunker = spawn(list, ctx, b"Bunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        // 95.5 from the east point, 125.5 from the bunker's center.
        let near = spawn(list, ctx, b"Victim", theirs, [235.157, 100.0, 0.0]);
        // 120.3 from the east point.
        let far = spawn(list, ctx, b"Victim", theirs, [260.0, 100.0, 0.0]);
        enter(list, ctx, bunker, gi);
        assert!(garrison_points(list, bunker).is_some());
        assert!(!at_point(list, bunker, gi));
        assert!(close(position(list, gi), [100.0, 100.0, 0.0]));
        let can = |list: &ObjectList, ctx: &NewObjectContext<'_>, victim| {
            is_able_to_attack_specific_object(list, ctx, gi, victim, CommandSource::Script).unwrap()
        };
        assert!(can(list, ctx, near));
        assert!(!can(list, ctx, far));
    });
}

/// `GarrisonContain::addValidObjectsToGarrisonPoints` places a rider that
/// has no current victim at the point nearest `getCurrentVictimPos`: while
/// the rider is attacking with no victim recorded, the AI machine's goal
/// position. An attack begun from idle has not yet recorded its victim (only
/// `AIAttackState::update` does), so the garrison's own update puts the
/// rider back on a point at the position `setGoalObject` took, with no
/// target id.
#[test]
fn an_attacking_rider_without_a_victim_goes_to_the_point_nearest_its_goal() {
    with_game(|list, ctx, own, theirs| {
        let bunker = spawn(list, ctx, b"Bunker", own, [100.0, 100.0, 0.0]);
        let gi = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [100.0, 150.0, 0.0]);
        enter(list, ctx, bunker, gi);
        assert!(!at_point(list, bunker, gi));
        let module = ai_module(list, gi);
        // A rider idle in the center, still attacking by its status, with no
        // victim and a goal to the north.
        match &mut list.objects[gi].modules[module].state {
            ModuleState::Ai(ai) => {
                ai.current_victim = INVALID_ID;
                ai.machine.as_mut().expect("a machine").goal_position = [100.0, 150.0, 0.0];
            }
            _ => unreachable!("an AI module"),
        }
        list.objects[gi].status |= status_bit("IS_ATTACKING");
        update_objects(list, ctx).unwrap();
        assert!(at_point(list, bunker, gi));
        assert!(
            close(position(list, gi), [100.0, 130.0, 0.0]),
            "{:?}",
            position(list, gi)
        );
        let point = garrison_points(list, bunker)
            .unwrap()
            .data
            .iter()
            .flatten()
            .find(|d| d.object == list.objects[gi].id)
            .copied()
            .unwrap();
        assert_eq!(point.target, INVALID_ID);
        // An attack order takes the victim's position as the machine's goal.
        ai_attack_object_with_max_shots(list, ctx, gi, module, victim, 60, CommandSource::Script)
            .unwrap();
        assert!(close(machine(list, gi).goal_position, [100.0, 150.0, 0.0]));
    });
}

/// `Object::onContainedBy` masks a rider only when its container is
/// enclosing for it (`GarrisonContain::isEnclosingContainerFor`, the
/// module's `IsEnclosingContainer`): a rider of an open garrison, like a
/// fire base's, stays attackable, and an enclosed one cannot be attacked
/// directly.
#[test]
fn only_an_enclosing_garrison_masks_its_rider() {
    use iron_dunes_logic::ai::mood::is_able_to_attack_specific_object;
    with_game(|list, ctx, own, theirs| {
        let open = spawn(list, ctx, b"OpenBunker", own, [100.0, 100.0, 0.0]);
        let closed = spawn(list, ctx, b"Bunker", own, [400.0, 100.0, 0.0]);
        let open_rider = spawn(list, ctx, b"GI", own, [110.0, 100.0, 0.0]);
        let closed_rider = spawn(list, ctx, b"GI", own, [410.0, 100.0, 0.0]);
        enter(list, ctx, open, open_rider);
        enter(list, ctx, closed, closed_rider);
        let masked = status_bit("MASKED");
        let unselectable = status_bit("UNSELECTABLE");
        assert_eq!(list.objects[open_rider].status & masked, 0);
        assert_ne!(list.objects[open_rider].status & unselectable, 0);
        assert_ne!(list.objects[closed_rider].status & masked, 0);
        let enemy = spawn(list, ctx, b"GI", theirs, [150.0, 150.0, 0.0]);
        let can = |list: &ObjectList, ctx: &NewObjectContext<'_>, victim| {
            is_able_to_attack_specific_object(list, ctx, enemy, victim, CommandSource::Ai).unwrap()
        };
        assert!(can(list, ctx, open_rider));
        assert!(!can(list, ctx, closed_rider));
    });
}
