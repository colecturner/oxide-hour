// The parking place's half of the production exit: reserving and
// unreserving a space's door for a unit leaving, and the helipad's
// `HeliPark01` exit and natural rally point. See
// reference/ea-ParkingPlaceBehavior.cpp:719-739 and :843-893.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::art::{ArtLibrary, Matrix3D};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::client_action::{command_availability, Availability};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::parking_place::{
    get_exit_position, get_natural_rally_point, reserve_door_for_exit, unreserve_door_for_exit,
    ParkingExitDoor,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

/// A 1x1 airfield, a jet and a helipad-produced jet. The draw module makes
/// `HeliPark01` public so the synthetic art below can find it, as the stock
/// art does.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Airfield
  KindOf = STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = HeliPark01
    DefaultConditionState
      Model = AIRFIELD
    End
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object BuildingAirfield
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BuildingAirfieldCommandSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object DamagedModelAirfield
  KindOf = STRUCTURE IMMOBILE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_Draw
    ExtraPublicBone = Runway1Parking1
    DefaultConditionState
      Model = AIRFIELD
    End
    ConditionState = DAMAGED
      Model = AIRFIELDD
    End
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Fighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object HeliFighter
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
CommandButton Command_ConstructFighter
  Command = UNIT_BUILD
  Object = Fighter
End
CommandSet BuildingAirfieldCommandSet
  1 = Command_ConstructFighter
End
";

/// A three-player game whose computer player owns the airfield; the art is
/// either absent (every model missing) or the synthetic airfield.
fn with_game<F>(art: Option<&RefCell<ArtLibrary>>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer]
        .default_team
        .expect("a computer default team");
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
        art,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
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

fn parking_module(list: &ObjectList, airfield: usize) -> usize {
    list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

fn parking_state(
    list: &ObjectList,
    airfield: usize,
    module: usize,
) -> &iron_dunes_logic::module::ParkingPlace {
    let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
        unreachable!("a parking place");
    };
    state
}

/// The module's first update builds the spaces; keep updating until it has.
fn build_by_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    airfield: usize,
    module: usize,
) {
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        if parking_state(list, airfield, module).got_info {
            return;
        }
    }
    panic!("the parking place never built its info");
}

#[test]
fn a_free_space_reserves_its_door_for_exit() {
    with_game(None, |list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_by_update(list, ctx, airfield, module);
        let fighter = ctx.things.find_index(b"Fighter").expect("a Fighter");

        assert_eq!(
            reserve_door_for_exit(list, ctx, airfield, module, fighter).unwrap(),
            ParkingExitDoor::Door(0)
        );
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(state.spaces[0].reserved_for_exit);

        // The first exit still holds the only space.
        assert_eq!(
            reserve_door_for_exit(list, ctx, airfield, module, fighter).unwrap(),
            ParkingExitDoor::NoneAvailable
        );
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(state.spaces[0].reserved_for_exit);
    });
}

#[test]
fn a_helipad_unit_needs_no_door() {
    with_game(None, |list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_by_update(list, ctx, airfield, module);
        let heli = ctx
            .things
            .find_index(b"HeliFighter")
            .expect("a HeliFighter");

        assert_eq!(
            reserve_door_for_exit(list, ctx, airfield, module, heli).unwrap(),
            ParkingExitDoor::NoneNeeded
        );
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);
    });
}

#[test]
fn unreserving_a_door_frees_its_space() {
    with_game(None, |list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_by_update(list, ctx, airfield, module);
        let fighter = ctx.things.find_index(b"Fighter").expect("a Fighter");
        assert_eq!(
            reserve_door_for_exit(list, ctx, airfield, module, fighter).unwrap(),
            ParkingExitDoor::Door(0)
        );

        // A helipad exit never reserved anything.
        unreserve_door_for_exit(list, airfield, module, ParkingExitDoor::NoneNeeded);
        assert!(parking_state(list, airfield, module).spaces[0].reserved_for_exit);

        unreserve_door_for_exit(list, airfield, module, ParkingExitDoor::Door(0));
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);

        // A second unreserve finds the same space and leaves it free.
        unreserve_door_for_exit(list, airfield, module, ParkingExitDoor::Door(0));
        let state = parking_state(list, airfield, module);
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);
    });
}

#[test]
fn exit_positions_need_the_helipark_bone() {
    with_game(None, |list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);

        assert_eq!(
            get_exit_position(list, ctx, airfield, module).unwrap(),
            None
        );
        assert_eq!(
            get_natural_rally_point(list, ctx, airfield, module, false).unwrap(),
            None
        );
        assert_eq!(
            get_natural_rally_point(list, ctx, airfield, module, true).unwrap(),
            None
        );
    });
}

#[test]
fn exit_positions_are_the_helipark_bone_in_the_world() {
    let art = airfield_art();
    with_game(Some(&art), |list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [100.0, 200.0, 5.0]);
        set_orientation(list, ctx, airfield, std::f32::consts::FRAC_PI_2).unwrap();
        let module = parking_module(list, airfield);
        build_by_update(list, ctx, airfield, module);

        // The bone is 10 along the model's x and 2 up; the object's quarter
        // turn sends the 10 along world y.
        let expected = [100.0, 210.0, 7.0];
        let close = |got: [f32; 3]| {
            assert!(
                got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-5),
                "{got:?}"
            );
        };
        close(
            get_exit_position(list, ctx, airfield, module)
                .unwrap()
                .unwrap(),
        );
        let no_offset = get_natural_rally_point(list, ctx, airfield, module, false)
            .unwrap()
            .unwrap();
        let shifted = get_natural_rally_point(list, ctx, airfield, module, true)
            .unwrap()
            .unwrap();
        close(no_offset);
        // The original ignores the offset argument.
        assert_eq!(no_offset, shifted);
    });
}

/// `getSingleLogicalBonePosition("HeliPark01", &pos, &mtx)` takes the
/// position from `Thing::convertBonePosToWorldPos`'s point branch, whose
/// inlined `Transform_Vector` sums each row in its own order (0x55cb5e in
/// the rng build), not from the translation of its matrix product. On an
/// upright airfield one of each row's products is zero and the orders
/// agree; tilted (here the swaying chute matrix of
/// f3-fallenempiregen-base-2v2 frame 34027) they differ.
#[test]
fn a_tilted_helipads_bone_reaches_the_world_in_convert_bone_pos_order() {
    let f = f32::from_bits;
    let bone = [f(0xBF43B230), f(0xBE3AC8BC), f(0xBE3AE9B0)];
    let w3d = w3d_model("AIRFIELD", &[("HELIPARK01", bone, [0.0, 0.0, 0.0, 1.0])]);
    let art = RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\AIRFIELD.w3d")
            .then(|| w3d.clone()))
    }));
    let rows = [
        [0x3F7E78FF, 0xBB813FA8, 0x3DDF3C5A, 0x449DB73E],
        [0xBC02C895, 0x3F7E791B, 0x3DDEC040, 0x3F6917FC],
        [0xBDDEC868, 0xBDDF3436, 0x3F7CF25E, 0x42F75CAC],
    ];
    let transform = Matrix3D(rows.map(|r| r.map(f)));
    with_game(Some(&art), |list, ctx, team| {
        let position = [0, 1, 2].map(|i| transform.0[i][3]);
        let airfield = spawn(list, ctx, b"Airfield", team, position);
        list.objects[airfield].rotation = Some([0, 1, 2].map(|i| {
            let r = transform.0[i];
            [r[0], r[1], r[2]]
        }));
        let module = parking_module(list, airfield);
        let got = get_exit_position(list, ctx, airfield, module)
            .unwrap()
            .unwrap();
        let retail = transform.bone_pos_to_world_retail(bone);
        assert_eq!(got.map(f32::to_bits), retail.map(f32::to_bits));
        // The plain left-to-right order lands elsewhere.
        assert_ne!(
            transform.transform_vector(bone).map(f32::to_bits),
            retail.map(f32::to_bits)
        );
    });
}

/// A W3D file of one model and its tree, named `name`: a root, then
/// each bone on it with its translation and quaternion.
fn w3d_model(model: &str, bones: &[(&str, [f32; 3], [f32; 4])]) -> Vec<u8> {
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
    let pivot = |n: &str, parent: u32, t: [f32; 3], q: [f32; 4]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&q));
        out
    };
    let mut pivots = vec![pivot(
        "ROOTTRANSFORM",
        u32::MAX,
        [0.0; 3],
        [0.0, 0.0, 0.0, 1.0],
    )];
    for &(n, t, q) in bones {
        pivots.push(pivot(n, 0, t, q));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

/// `AIRFIELD.w3d` with `RUNWAY1PARKING1` at the model's (10, 0, 0), and
/// the damaged `AIRFIELDD.w3d` with it at (20, 0, 0).
fn damaged_model_airfield_art() -> RefCell<ArtLibrary> {
    let pristine = w3d_model(
        "AIRFIELD",
        &[("RUNWAY1PARKING1", [10.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])],
    );
    let damaged = w3d_model(
        "AIRFIELDD",
        &[("RUNWAY1PARKING1", [20.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0])],
    );
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(if name.eq_ignore_ascii_case(b"Art\\W3D\\AIRFIELD.w3d") {
            Some(pristine.clone())
        } else if name.eq_ignore_ascii_case(b"Art\\W3D\\AIRFIELDD.w3d") {
            Some(damaged.clone())
        } else {
            None
        })
    }))
}

/// A load rebuilds the spaces before the drawable is loaded, and the
/// body's damage state never reached the new drawable: a damaged
/// airfield's spaces come from its pristine model, as the live game's
/// did when they were first built (ParkingPlaceBehavior.cpp:967,
/// ActiveBody.cpp's `xfer`).
#[test]
fn a_load_builds_the_spaces_on_a_new_drawables_bones() {
    let art = damaged_model_airfield_art();
    with_game(Some(&art), |list, ctx, team| {
        let airfield = spawn(
            list,
            ctx,
            b"DamagedModelAirfield",
            team,
            [100.0, 200.0, 0.0],
        );
        let module = parking_module(list, airfield);
        build_by_update(list, ctx, airfield, module);
        assert_eq!(
            parking_state(list, airfield, module).spaces[0].location,
            [110.0, 200.0, 0.0]
        );

        let body = list.objects[airfield].body.expect("a body");
        let ModuleState::ActiveBody(state) = &mut list.objects[airfield].modules[body].state else {
            unreachable!("an active body");
        };
        state.damage_state = 1;
        let forget = |list: &mut ObjectList| {
            let ModuleState::ParkingPlace(state) =
                &mut list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            state.got_info = false;
            state.spaces.clear();
        };

        // Built while the game runs, the damaged model's bone.
        forget(list);
        build_by_update(list, ctx, airfield, module);
        assert_eq!(
            parking_state(list, airfield, module).spaces[0].location,
            [120.0, 200.0, 0.0]
        );

        // Built by a load, the new drawable's.
        forget(list);
        iron_dunes_logic::parking_place::build_info_on_load(list, ctx, airfield, module).unwrap();
        assert_eq!(
            parking_state(list, airfield, module).spaces[0].location,
            [110.0, 200.0, 0.0]
        );
    });
}

/// `Art\W3D\AIRFIELD.w3d`: `HELIPARK01` at the model's (10, 0, 2).
fn airfield_art() -> RefCell<ArtLibrary> {
    let w3d = w3d_model(
        "AIRFIELD",
        &[("HELIPARK01", [10.0, 0.0, 2.0], [0.0, 0.0, 0.0, 1.0])],
    );
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(name
            .eq_ignore_ascii_case(b"Art\\W3D\\AIRFIELD.w3d")
            .then(|| w3d.clone()))
    }))
}

/// `getCommandAvailability`'s unit build: `canMakeUnit` answers
/// `CANMAKE_PARKING_PLACES_FULL` while every space is taken or reserved
/// (`ProductionUpdate::canQueueCreateUnit`), which greys the button, and
/// the button comes back once a space frees.
#[test]
fn a_full_airfield_greys_its_jet_build_button() {
    with_game(None, |list, ctx, team| {
        let airfield = spawn(list, ctx, b"BuildingAirfield", team, [500.0, 500.0, 0.0]);
        let module = parking_module(list, airfield);
        build_by_update(list, ctx, airfield, module);
        let fighter = ctx.things.find_index(b"Fighter").expect("a Fighter");
        let button = ctx
            .commands
            .find_button(b"Command_ConstructFighter")
            .expect("the build button");
        // A script computer player builds no units of itself; let it.
        for p in &mut ctx.players.players {
            p.can_build_units = true;
        }
        assert_eq!(
            command_availability(list, ctx, airfield, button),
            Availability::Available
        );

        // The only space is held for a jet on its way out.
        assert_eq!(
            reserve_door_for_exit(list, ctx, airfield, module, fighter).unwrap(),
            ParkingExitDoor::Door(0)
        );
        assert_eq!(
            command_availability(list, ctx, airfield, button),
            Availability::Restricted
        );

        unreserve_door_for_exit(list, airfield, module, ParkingExitDoor::Door(0));
        assert_eq!(
            command_availability(list, ctx, airfield, button),
            Availability::Available
        );
    });
}
