// `AIAttackFireWeaponState::update`'s continue-range retarget: after a shot
// destroys its victim or masks a mine, a weapon with a positive
// `ContinueAttackRange` searches around the attack's stored original victim
// position for the closest object it could attack as a new target, controlled
// by the same player and with the same map status. A hit becomes the machine
// goal and, on the next attack update, the current victim; the attack keeps
// firing. The stored original position does not move. A miss completes the
// shot normally.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::mood::is_able_to_attack_specific_object;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::contain::relationship;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, AttackState, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

// The mines' 1-unit bounding radius keeps the second one at (100,115) out of
// the dozer's 5-unit attack range: after a retarget the attack pursues it
// rather than disarming it on the same update, so `AIAttackState::update`'s
// one-update delay in copying the machine goal to the current victim is
// observable.
const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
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
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  ClipSize = 0
End
Weapon WorkerMineDisarmingWeapon
  PrimaryDamage = 1.0
  AttackRange = 5.0
  DamageType = DISARM
  DeathType = NORMAL
  DelayBetweenShots = 0
  ClipSize = 0
  AntiGround = No
  AntiMine = Yes
  ContinueAttackRange = 100
End
Weapon WorkerMineDisarmingWeaponNoContinue
  PrimaryDamage = 1.0
  AttackRange = 5.0
  DamageType = DISARM
  DeathType = NORMAL
  DelayBetweenShots = 0
  ClipSize = 0
  AntiGround = No
  AntiMine = Yes
End
Object ChinaStandardMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE NO_HEAL_ICON
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    DetonatedBy = ENEMIES NEUTRAL
    RepeatDetonateMoveThresh = 5.0
    NumVirtualMines = 8
    Regenerates = Yes
    StopsRegenAfterCreatorDies = Yes
    DegenPercentPerSecondAfterCreatorDies = 3.33%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
  GeometryIsSmall = No
End
Object SingleMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE NO_HEAL_ICON
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    DetonatedBy = ENEMIES NEUTRAL
    RepeatDetonateMoveThresh = 5.0
    NumVirtualMines = 8
    Regenerates = No
    StopsRegenAfterCreatorDies = Yes
    DegenPercentPerSecondAfterCreatorDies = 3.33%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
  GeometryIsSmall = No
End
Object Dozer
  KindOf = INFANTRY DOZER
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY WorkerMineDisarmingWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
Object DozerNoContinue
  KindOf = INFANTRY DOZER
  VisionRange = 100.0
  WeaponSet
    Weapon = PRIMARY WorkerMineDisarmingWeaponNoContinue
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 10.0
End
Object UnattackableTarget
  KindOf = IMMOBILE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Third", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionChina".into()),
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
    // The dozer's human player sees the mine owners as enemies.
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    players.players[1]
        .relations
        .insert(2, Relationship::Enemies);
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
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 5,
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
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AIUpdateInterface")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AIUpdateInterface"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &AttackState {
    match &ai_state(list, object)
        .machine
        .as_ref()
        .expect("a machine")
        .state
    {
        AiStateId::Attack(state) => state,
        other => panic!("an attack, not {other:?}"),
    }
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn masked(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & status_bit("MASKED") != 0
}

fn spawn_mines(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> (usize, usize, usize) {
    let mine_team = ctx.players.players[0].default_team.unwrap();
    let dozer_team = ctx.players.players[1].default_team.unwrap();
    let dozer = spawn(list, ctx, b"Dozer", dozer_team, [100.0, 100.0, 0.0]);
    let first = spawn(
        list,
        ctx,
        b"ChinaStandardMine",
        mine_team,
        [100.0, 105.0, 0.0],
    );
    let second = spawn(
        list,
        ctx,
        b"ChinaStandardMine",
        mine_team,
        [100.0, 115.0, 0.0],
    );
    partition::update(list, ctx).unwrap();
    (dozer, first, second)
}

fn fire_at(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, dozer: usize, victim: usize) {
    let module = ai_module(list, dozer);
    ai_attack_object_with_max_shots(
        list,
        ctx,
        dozer,
        module,
        victim,
        i32::MAX,
        CommandSource::Player,
    )
    .unwrap();
}

/// Updates until the first mine is masked by the disarming shot.
fn update_until_masked(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, mine: usize) {
    for _ in 0..300 {
        update_objects(list, ctx).unwrap();
        if masked(list, mine) {
            return;
        }
    }
    panic!("the disarming shot never masked the mine");
}

#[test]
fn a_destroyed_mine_retargets_to_the_next_mine() {
    with_game(|list, ctx| {
        let mine_team = ctx.players.players[0].default_team.unwrap();
        let dozer_team = ctx.players.players[1].default_team.unwrap();
        let dozer = spawn(list, ctx, b"Dozer", dozer_team, [100.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"SingleMine", mine_team, [100.0, 105.0, 0.0]);
        let second = spawn(
            list,
            ctx,
            b"ChinaStandardMine",
            mine_team,
            [100.0, 115.0, 0.0],
        );
        let second_id = list.objects[second].id;
        partition::update(list, ctx).unwrap();
        fire_at(list, ctx, dozer, first);

        for _ in 0..300 {
            update_objects(list, ctx).unwrap();
            if list.objects[first].status & OBJECT_STATUS_DESTROYED != 0 {
                break;
            }
        }
        assert_ne!(list.objects[first].status & OBJECT_STATUS_DESTROYED, 0);
        assert_eq!(attack_state(list, dozer).goal, second_id);
        // `notifyNewVictimChosen` sets the machine goals; the AI copies the
        // goal into `current_victim` on the next `AIAttackState::update`.
        update_objects(list, ctx).unwrap();
        assert_eq!(ai_state(list, dozer).current_victim, second_id);
        assert_eq!(
            attack_state(list, dozer).original_victim_pos,
            [100.0, 105.0, 0.0]
        );
        assert!(!masked(
            list,
            list.find(second_id).expect("the second mine")
        ));
    });
}

#[test]
fn a_disarmed_mine_retargets_to_the_next_mine_and_keeps_the_original_position() {
    with_game(|list, ctx| {
        let (dozer, first, second) = spawn_mines(list, ctx);
        fire_at(list, ctx, dozer, first);
        assert_eq!(
            attack_state(list, dozer).original_victim_pos,
            [100.0, 105.0, 0.0]
        );

        update_until_masked(list, ctx, first);

        let state = attack_state(list, dozer);
        assert_eq!(state.goal, list.objects[second].id);
        // `notifyNewVictimChosen` sets the machine goals only: on this frame
        // the AI's current victim is still the cleared one.
        assert_eq!(ai_state(list, dozer).current_victim, list.objects[first].id);
        // The AI copies the goal into `current_victim` on the next
        // `AIAttackState::update`.
        update_objects(list, ctx).unwrap();
        assert_eq!(
            ai_state(list, dozer).current_victim,
            list.objects[second].id
        );
        // `notifyNewVictimChosen` must not move the original victim's
        // position to the new victim.
        assert_eq!(
            attack_state(list, dozer).original_victim_pos,
            [100.0, 105.0, 0.0]
        );
        assert!(!masked(list, second));
    });
}

#[test]
fn retargeting_applies_the_same_player_same_map_status_and_attackability_filters() {
    with_game(|list, ctx| {
        let (dozer, first, second) = spawn_mines(list, ctx);
        let mine_team = ctx.players.players[0].default_team.unwrap();
        let other_player_team = ctx.players.players[2].default_team.unwrap();
        // A closer mine of a different player, an enemy of the dozer but
        // not the cleared victim's player: `PartitionFilterSamePlayer`.
        let other_player = spawn(
            list,
            ctx,
            b"ChinaStandardMine",
            other_player_team,
            [100.0, 107.0, 0.0],
        );
        // A closer mine of the same player but off the map:
        // `PartitionFilterSameMapStatus`.
        let off_map = spawn(
            list,
            ctx,
            b"ChinaStandardMine",
            mine_team,
            [100.0, 108.0, 0.0],
        );
        list.objects[off_map].off_map = true;
        // A closer object of the same player the AI cannot attack.
        let unattackable = spawn(
            list,
            ctx,
            b"UnattackableTarget",
            mine_team,
            [100.0, 109.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        fire_at(list, ctx, dozer, first);
        // The third player's mine is an enemy of the dozer, but not the
        // cleared victim's player.
        assert_eq!(
            relationship(list, ctx, dozer, other_player),
            Relationship::Enemies
        );
        // The closer candidates are otherwise acceptable to the attack
        // filter; only the two partition filters reject them.
        assert!(is_able_to_attack_specific_object(
            list,
            ctx,
            dozer,
            other_player,
            CommandSource::Player,
        )
        .unwrap());
        assert!(is_able_to_attack_specific_object(
            list,
            ctx,
            dozer,
            off_map,
            CommandSource::Player
        )
        .unwrap());
        assert!(!is_able_to_attack_specific_object(
            list,
            ctx,
            dozer,
            unattackable,
            CommandSource::Player,
        )
        .unwrap());

        update_until_masked(list, ctx, first);

        assert_eq!(attack_state(list, dozer).goal, list.objects[second].id);
        // `notifyNewVictimChosen` sets the machine goals; the AI copies the
        // goal into `current_victim` on the next `AIAttackState::update`.
        update_objects(list, ctx).unwrap();
        assert_eq!(
            ai_state(list, dozer).current_victim,
            list.objects[second].id
        );
        assert_eq!(
            attack_state(list, dozer).original_victim_pos,
            [100.0, 105.0, 0.0]
        );
    });
}

#[test]
fn no_candidate_completes_the_shot_without_an_unsupported_error() {
    with_game(|list, ctx| {
        let mine_team = ctx.players.players[0].default_team.unwrap();
        let dozer_team = ctx.players.players[1].default_team.unwrap();
        let dozer = spawn(list, ctx, b"Dozer", dozer_team, [100.0, 100.0, 0.0]);
        let mine = spawn(
            list,
            ctx,
            b"ChinaStandardMine",
            mine_team,
            [100.0, 105.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        fire_at(list, ctx, dozer, mine);
        // The shot disarms and masks the only mine; the search around its
        // original position finds nothing, so the shot finishes normally and
        // the now-attackless victim ends the attack on the next frame.
        update_until_masked(list, ctx, mine);

        assert!(matches!(
            ai_state(list, dozer)
                .machine
                .as_ref()
                .expect("a machine")
                .state,
            AiStateId::Idle
        ));
        assert_eq!(ai_state(list, dozer).current_victim, INVALID_ID);
        // The successful shot clears this status and does not stop with
        // `ErrorKind::Unsupported`.
        assert_eq!(
            list.objects[dozer].status & status_bit("IGNORING_STEALTH"),
            0
        );
    });
}

#[test]
fn a_zero_continue_range_weapon_keeps_the_shot_on_the_cleared_victim() {
    with_game(|list, ctx| {
        let mine_team = ctx.players.players[0].default_team.unwrap();
        let dozer_team = ctx.players.players[1].default_team.unwrap();
        let dozer = spawn(
            list,
            ctx,
            b"DozerNoContinue",
            dozer_team,
            [100.0, 100.0, 0.0],
        );
        let first = spawn(
            list,
            ctx,
            b"ChinaStandardMine",
            mine_team,
            [100.0, 105.0, 0.0],
        );
        let second = spawn(
            list,
            ctx,
            b"ChinaStandardMine",
            mine_team,
            [100.0, 115.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        fire_at(list, ctx, dozer, first);
        update_until_masked(list, ctx, first);

        // No search: the attack ends on its cleared victim and the second
        // mine is untouched.
        assert!(matches!(
            ai_state(list, dozer)
                .machine
                .as_ref()
                .expect("a machine")
                .state,
            AiStateId::Idle
        ));
        assert_eq!(ai_state(list, dozer).current_victim, INVALID_ID);
        assert!(!masked(list, second));
    });
}
