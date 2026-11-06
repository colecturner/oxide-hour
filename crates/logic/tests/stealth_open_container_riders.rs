// `StealthUpdate::calcStealthOwner` and `isAnyRiderAttacking` read the
// container's `getContainedItemsList`. Heal pads keep no list in their module
// state, so `ai::group::rider_list` supplies it from `contained_by_frame` and
// object index; tunnels and caves use their shared tracker, as their overrides
// do (reference/ea-StealthUpdate.cpp:555-580, 395-406; ea-TunnelContain.cpp:283-287).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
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
Object RiderStealthHealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 100000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = No
    StealthDelay = 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object AttackingRiderHealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 100000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
    PassengersAllowedToFire = Yes
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    StealthForbiddenConditions = RIDERS_ATTACKING
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Tunnel
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    PassengersAllowedToFire = Yes
    TimeForFullHeal = 100000
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    UseRiderStealth = Yes
    InnateStealth = No
    StealthDelay = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object StealthInfantry
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HurtInfantry
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Ghost
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object PlainRider
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
    for name in ["", "Player_1"] {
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn is_stealthed(list: &ObjectList, object: usize) -> bool {
    // `OBJECT_STATUS_STEALTHED`.
    list.objects[object].status & status_bit("STEALTHED") != 0
}

/// Put a rider in a `HealContain`, whose list is the objects naming it.
fn contain_in_heal(list: &mut ObjectList, pad: usize, rider: usize, frame: u32) {
    list.objects[rider].contained_by = Some(pad);
    list.objects[rider].contained_by_frame = frame;
}

/// `TunnelContain::addToContain`, as much as an integration test can reach:
/// the rider names the tunnel and joins the player's shared tracker, whose
/// list `TunnelContain::getContainedItemsList` returns.
fn contain_in_tunnel(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    rider: usize,
    frame: u32,
) {
    list.objects[rider].contained_by = Some(tunnel);
    list.objects[rider].contained_by_frame = frame;
    ctx.players.players[1]
        .tunnel_system
        .as_mut()
        .expect("a tunnel system")
        .contained
        .push(rider);
}

#[test]
fn a_heal_pads_rider_rules_stealth_the_pad() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"RiderStealthHealPad", [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"StealthInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        contain_in_heal(list, pad, rider, 0);
        assert_eq!(list.objects[rider].contained_by, Some(pad));

        // The pad itself has no innate stealth; only the rider carries
        // `CAN_STEALTH`, so `calcStealthOwner` must reach through the pad's
        // contained list rather than stop on the unmodelled list.
        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
            if is_stealthed(list, pad) {
                break;
            }
        }
        assert!(is_stealthed(list, pad));
        // A rider inside a non-garrison container may not stealth itself;
        // only its rules decide the pad's stealth.
        assert!(!is_stealthed(list, rider));
    });
}

#[test]
fn an_attacking_rider_keeps_its_heal_pad_visible() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"AttackingRiderHealPad", [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"HurtInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        contain_in_heal(list, pad, rider, 0);
        assert_eq!(list.objects[rider].contained_by, Some(pad));
        list.objects[rider].status |= status_bit("IS_ATTACKING");

        // `isAnyRiderAttacking` walks the heal pad's rider list; before that
        // list was reconstructed this update stopped with Unsupported.
        for _ in 0..4 {
            update_objects(list, ctx).expect("the rider list is modelled");
            assert!(!is_stealthed(list, pad));
        }
    });
}

#[test]
fn a_heal_pads_rider_list_is_ordered_by_entry_frame() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"RiderStealthHealPad", [100.0, 100.0, 0.0]);
        // The plain rider is spawned first and has the later entry frame.
        // The fallback list is ordered by `contained_by_frame`, then object
        // index, so the stealth rider must still be the first owner.
        let plain = spawn(list, ctx, b"PlainRider", [100.0, 100.0, 0.0]);
        let ghost = spawn(list, ctx, b"StealthInfantry", [100.0, 100.0, 0.0]);
        ctx.frame = 10;
        contain_in_heal(list, pad, plain, 10);
        contain_in_heal(list, pad, ghost, 9);

        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
            if is_stealthed(list, pad) {
                break;
            }
        }
        assert!(is_stealthed(list, pad));
    });
}

#[test]
fn a_tunnels_shared_rider_list_keeps_its_containment_order() {
    with_game(|list, ctx| {
        let tunnel = spawn(list, ctx, b"Tunnel", [100.0, 100.0, 0.0]);
        // Spawn the plain rider first and give it the earlier containment
        // frame: only `rider_list`'s shared-tracker order can make the ghost
        // the first rider and therefore the stealth owner.
        let plain = spawn(list, ctx, b"PlainRider", [100.0, 100.0, 0.0]);
        let ghost = spawn(list, ctx, b"Ghost", [100.0, 100.0, 0.0]);
        // TunnelContain heals by `now - containedByFrame`, so the entry
        // frames must not lie in the future.
        ctx.frame = 10;
        contain_in_tunnel(list, ctx, tunnel, ghost, 5);
        contain_in_tunnel(list, ctx, tunnel, plain, 1);
        assert_eq!(
            ctx.players.players[1]
                .tunnel_system
                .as_ref()
                .unwrap()
                .contained,
            [ghost, plain]
        );

        for _ in 0..4 {
            update_objects(list, ctx).unwrap();
            if is_stealthed(list, tunnel) {
                break;
            }
        }
        assert!(is_stealthed(list, tunnel));
    });
}
