//! `W3DModelDraw::getProjectileLaunchOffset` with `CACHE_ATTACH_BONE`
//! (defined in `W3DModelDraw.h`, "helps solve a projectile-launch-offset
//! problem for double-upgraded technicals"): a module attached to another
//! module's bone (`AttachToBoneInAnotherModule`) launches from its own
//! barrel, turned by the turret's art angle and not moved to that bone; the
//! bone's pristine translation moves the turret's turn and pitch positions
//! instead (`getAttachToDrawableBoneOffset`).

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::art::ArtLibrary;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::projectile_launch_position;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Cannon
  AttackRange = 150.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Technical
  KindOf = VEHICLE
  Scale = 1.0
  Draw = W3DModelDraw ModuleTag_01
    ExtraPublicBone = Dum_Turret
    DefaultConditionState
      Model = TRUCK
    End
  End
  Draw = W3DModelDraw ModuleTag_02
    AttachToBoneInAnotherModule = Dum_Turret
    DefaultConditionState
      Model = GUN
      Turret = TurretBone
      TurretArtAngle = 180
      WeaponLaunchBone = PRIMARY Muzzle
    End
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 180
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Cannon
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// The truck's turret mount and the gun's turret and muzzle bones.
const DUM_TURRET: [f32; 3] = [-8.0, 0.0, 3.0];
const TURRET_BONE: [f32; 3] = [1.0, 0.0, 0.0];
const MUZZLE: [f32; 3] = [-10.0, 0.0, 8.0];

fn w3d(model: &str, bones: &[(&str, [f32; 3])]) -> Vec<u8> {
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
    let mut pivots = vec![pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3])];
    for &(n, t) in bones {
        pivots.push(pivot(n, 0, t));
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

fn art() -> RefCell<ArtLibrary> {
    let truck = w3d("TRUCK", &[("DUM_TURRET", DUM_TURRET)]);
    let gun = w3d("GUN", &[("TURRETBONE", TURRET_BONE), ("MUZZLE", MUZZLE)]);
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(if name.eq_ignore_ascii_case(b"Art\\W3D\\TRUCK.w3d") {
            Some(truck.clone())
        } else if name.eq_ignore_ascii_case(b"Art\\W3D\\GUN.w3d") {
            Some(gun.clone())
        } else {
            None
        })
    }))
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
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
    let art = art();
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
    let team = players.players[1].default_team.unwrap();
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
        terrain: Some(&terrain),
        art: Some(&art),
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
}

#[test]
fn an_attached_turret_launches_from_its_barrel_and_turns_about_the_mount() {
    with_game(|list, ctx, team| {
        let template = ctx.things.find_index(b"Technical").unwrap();
        let technical = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, technical, [100.0, 100.0, 0.0]).unwrap();
        let module = pathfind::ai_module(list, technical).unwrap();
        let angle = 0.5f32;
        match &mut list.objects[technical].modules[module].state {
            ModuleState::Ai(ai) => ai.turrets[0].as_mut().expect("a turret").angle = angle,
            _ => unreachable!("an AI module"),
        }
        let launch = projectile_launch_position(list, ctx, technical, 0, 0).unwrap();
        // The muzzle turned 180 degrees by the art angle, then about the
        // turret bone moved by the mount (not the muzzle moved by it).
        let barrel = [-MUZZLE[0], -MUZZLE[1], MUZZLE[2]];
        let pivot = [
            TURRET_BONE[0] + DUM_TURRET[0],
            TURRET_BONE[1] + DUM_TURRET[1],
        ];
        let (dx, dy) = (barrel[0] - pivot[0], barrel[1] - pivot[1]);
        let (sin, cos) = angle.sin_cos();
        let expected = [
            100.0 + pivot[0] + dx * cos - dy * sin,
            100.0 + pivot[1] + dx * sin + dy * cos,
            barrel[2],
        ];
        let got = launch.translation();
        for c in 0..3 {
            assert!(
                (got[c] - expected[c]).abs() < 1e-3,
                "launch {got:?}, expected {expected:?}"
            );
        }
    });
}
