// `DeliverPayloadAIUpdate`'s `FireWeapon` delivery branch: a transport
// carrying a payload and a weapon fires that weapon at its target plus its
// `DropOffset`, destroys the payload, and still leaves the map. The
// contrast is the ordinary delivery, which puts the payload out.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::weapon::WeaponStatus;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
; A position shot whose damage is delayed, so its exact impact point is
; observable through the two bystanders' health.
Weapon NapalmMissileWeapon
  AttackRange = 500.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ClipSize = 2
  ClipReloadTime = 10000
End
Weapon FireOnceMissileWeapon
  AttackRange = 500.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 100 200
  ClipSize = 1
  ClipReloadTime = 10000
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 300
  Braking = 300
  TurnRate = 90
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 10
  TurnRate = 90
  Acceleration = 100
  Braking = 100
End
Object NapalmPlane
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY NapalmMissileWeapon
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
End
Object FireOncePlane
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY FireOnceMissileWeapon
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
End
Object Payload
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object Bystander
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
ObjectCreationList OCL_FireDeliver
  DeliverPayload
    Transport = NapalmPlane
    StartAtPreferredHeight = Yes
    StartAtMaxSpeed = Yes
    MaxAttempts = 1
    DeliveryDistance = 20
    DropOffset = X:5 Y:0 Z:0
    DropDelay = 0
    FireWeapon = Yes
    Payload = Payload 1
  End
End
ObjectCreationList OCL_OrdinaryDeliver
  DeliverPayload
    Transport = NapalmPlane
    StartAtPreferredHeight = Yes
    StartAtMaxSpeed = Yes
    MaxAttempts = 1
    DeliveryDistance = 20
    DropOffset = X:5 Y:0 Z:0
    DropDelay = 0
    Payload = Payload 1
  End
End
Object FireSite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_FireDeliver
    MinDelay = 10000
    MaxDelay = 10000
  End
End
ObjectCreationList OCL_FireOnceDeliver
  DeliverPayload
    Transport = FireOncePlane
    StartAtPreferredHeight = Yes
    StartAtMaxSpeed = Yes
    MaxAttempts = 1
    DeliveryDistance = 20
    DropOffset = X:5 Y:0 Z:0
    DropDelay = 0
    FireWeapon = Yes
    Payload = Payload 1
  End
End
Object FireOnceSite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_FireOnceDeliver
    MinDelay = 10000
    MaxDelay = 10000
  End
End
Object OrdinarySite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_OrdinaryDeliver
    MinDelay = 10000
    MaxDelay = 10000
  End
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
    // The delivery target sits at the origin of the terrain-less world, whose
    // partition is one cell wide; make that cell cover the shot's offset.
    data.global_data.partition_cell_size = 40.0;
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
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn found(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects.iter().position(|o| o.template == template)
}

fn deliver_state(
    list: &ObjectList,
    object: usize,
) -> Option<oxide_hour_logic::ai::deliver::DeliverState> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => ai.deliver.as_ref().map(|d| d.state),
            _ => None,
        })
}

fn step(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frame: u32,
) -> Result<(), (u32, String)> {
    update_objects(list, ctx).map_err(|e| (frame, e.to_string()))
}

#[test]
fn a_fire_weapon_delivery_fires_and_destroys_its_payload() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let site = spawn(list, ctx, b"FireSite", [0.0, 0.0, 0.0], team);
        let victim = spawn(list, ctx, b"Bystander", [5.0, 0.0, 0.0], team);
        let bystander = spawn(list, ctx, b"Bystander", [0.5, 0.0, 0.0], team);
        let _ = site;
        let mut was_contained = false;
        let mut ejected_alive = false;
        let mut fired_on = None;
        let mut saw_head_off_map = false;
        let mut plane_destroyed = false;
        while ctx.frame < 500 {
            let frame = ctx.frame;
            if let Err((at, message)) = step(list, ctx, frame) {
                panic!("frame {at}: {message}");
            }
            if let Some(plane) = found(list, ctx, b"NapalmPlane") {
                if deliver_state(list, plane)
                    == Some(oxide_hour_logic::ai::deliver::DeliverState::HeadOffMap)
                {
                    saw_head_off_map = true;
                }
                plane_destroyed |= list.objects[plane].status & OBJECT_STATUS_DESTROYED != 0;
            }
            if let Some(payload) = found(list, ctx, b"Payload") {
                let o = &list.objects[payload];
                let alive = o.status & OBJECT_STATUS_DESTROYED == 0;
                if alive {
                    was_contained |= o.contained_by.is_some();
                    ejected_alive |= o.contained_by.is_none();
                }
                if !alive && fired_on.is_none() {
                    fired_on = Some(frame);
                    // The fire branch never positions the payload, so it is
                    // still with the transport, not at the target.
                    let at = list.objects[payload].position;
                    let off = [at[0] - 5.0, at[1], at[2]];
                    assert!(
                        off[0] * off[0] + off[1] * off[1] + off[2] * off[2] > 1.0,
                        "the payload was dropped instead of fired at"
                    );
                    // The shot's speed leaves it in flight for many
                    // frames, so it is still queued after the update that
                    // fired it.
                    assert_eq!(list.delayed_damage.len(), 1, "one shot fired");
                    let plane = found(list, ctx, b"NapalmPlane").expect("the plane");
                    let set = &list.objects[plane].weapon_set;
                    let weapon = set.weapons[set.current]
                        .as_ref()
                        .expect("the plane's weapon");
                    assert_eq!(weapon.ammo_in_clip, 1, "one round fired");
                    assert_eq!(
                        weapon.status,
                        WeaponStatus::BetweenFiringShots,
                        "the weapon waits for its next shot"
                    );
                    assert_eq!(weapon.last_fire_frame, frame);
                }
            }
        }
        assert!(fired_on.is_some(), "the payload was never destroyed");
        assert!(was_contained, "the payload was never carried");
        assert!(
            !ejected_alive,
            "the payload left the transport before dying"
        );
        assert!(saw_head_off_map, "the transport never headed off the map");
        assert!(plane_destroyed, "the transport was never destroyed");
        assert!(
            list.delayed_damage.is_empty(),
            "the shot never landed (fired on {fired_on:?}, now {})",
            ctx.frame
        );
        // The shot hit the target + offset, not the plain target: the
        // bystander at the target is untouched.
        assert_eq!(body::health(&list.objects[victim]), 90.0);
        assert_eq!(body::health(&list.objects[bystander]), 100.0);
    });
}

#[test]
fn emptying_a_clip_does_not_draw_a_shot_delay() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        spawn(list, ctx, b"FireOnceSite", [0.0, 0.0, 0.0], team);
        let mut fired = None;
        while ctx.frame < 500 {
            let frame = ctx.frame;
            let random_before = ctx.random.state();
            let alive_before = found(list, ctx, b"Payload")
                .is_some_and(|p| list.objects[p].status & OBJECT_STATUS_DESTROYED == 0);
            if let Err((at, message)) = step(list, ctx, frame) {
                panic!("frame {at}: {message}");
            }
            let destroyed = found(list, ctx, b"Payload")
                .is_some_and(|p| list.objects[p].status & OBJECT_STATUS_DESTROYED != 0);
            if alive_before && destroyed {
                fired = Some((frame, random_before));
                break;
            }
        }
        let (frame, random_before) = fired.expect("the payload was never fired at and destroyed");
        // The clip empties on this shot, so retail never calls
        // `getDelayBetweenShots`: no random value is drawn.
        assert_eq!(
            ctx.random.state(),
            random_before,
            "frame {frame}: emptying the clip drew a shot delay"
        );
        let plane = found(list, ctx, b"FireOncePlane").expect("the plane");
        let set = &list.objects[plane].weapon_set;
        let weapon = set.weapons[set.current]
            .as_ref()
            .expect("the plane's weapon");
        let template = ctx.weapons.get(weapon.template).expect("its template");
        assert_eq!(weapon.ammo_in_clip, template.clip_size);
        assert_eq!(weapon.status, WeaponStatus::ReloadingClip);
        assert_eq!(
            weapon.when_we_can_fire_again,
            frame + template.clip_reload_time
        );
    });
}

#[test]
fn an_ordinary_delivery_ejects_its_payload() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        spawn(list, ctx, b"OrdinarySite", [0.0, 0.0, 0.0], team);
        let mut ejected = false;
        let mut saw_payload = false;
        while ctx.frame < 500 {
            let frame = ctx.frame;
            if let Err((at, message)) = step(list, ctx, frame) {
                panic!("frame {at}: {message}");
            }
            if let Some(payload) = found(list, ctx, b"Payload") {
                saw_payload = true;
                let o = &list.objects[payload];
                if o.status & OBJECT_STATUS_DESTROYED == 0 && o.contained_by.is_none() {
                    ejected = true;
                    break;
                }
            }
        }
        assert!(saw_payload, "the payload was never made");
        assert!(ejected, "the payload was never put out");
    });
}
