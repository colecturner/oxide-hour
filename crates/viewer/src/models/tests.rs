use super::*;
use oxide_hour_formats::w3d::Pivot;

#[test]
fn a_texture_no_file_gives_is_retails_missing_texture() {
    // `Begin_Load` fails, so `Apply_Missing_Texture` gives it
    // `MissingTexture`: half-transparent magenta, not untextured white
    // (a machine gun's `TracerCore.tga` lens flare draws with it).
    let dir = std::env::temp_dir().join(format!("iron-dunes-missing-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("Art").join("Textures")).unwrap();
    let mut fs = oxide_hour_formats::vfs::FileSystem::open(&dir, None).unwrap();
    let mut library = ModelLibrary::new();
    let id = library.texture(&mut fs, b"TracerCore.tga");
    assert_eq!(id, Some(0));
    let (_, data) = library.new_textures.drain(..).next().unwrap();
    assert_eq!(data.levels[0], MISSING_TEXEL.to_vec());
    // Asked again, the same texture.
    assert_eq!(library.texture(&mut fs, b"tracercore.tga"), id);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn vertex_colours_follow_post_load_process() {
    let vmat = VertexMaterial {
        ambient: [255, 0, 0],
        diffuse: [128, 128, 128],
        emissive: [0; 3],
        opacity: 0.5,
        ..VertexMaterial::default()
    };
    // No colour array: both colours are the material's, lit.
    let (d, a, s) = vertex_colours(&vmat, None, (true, true, false), false);
    assert_eq!(d, [128.0 / 255.0, 128.0 / 255.0, 128.0 / 255.0, 0.5]);
    assert_eq!(a, [1.0, 0.0, 0.0]);
    assert_eq!(s, 7.0);
    // Diffuse and ambient with an array: the array scaled by the
    // diffuse colour is both, and the alpha is scaled by the opacity.
    let (d, a, s) = vertex_colours(&vmat, Some([255, 0, 255, 255]), (true, true, false), false);
    assert_eq!(d, [128.0 / 255.0, 0.0, 128.0 / 255.0, 0.5]);
    assert_eq!(a, [128.0 / 255.0, 0.0, 128.0 / 255.0]);
    assert_eq!(s, 4.0);
    // Diffuse alone: the ambient colour stays the material's.
    let (_, a, s) = vertex_colours(&vmat, Some([255; 4]), (true, false, false), true);
    assert_eq!(a, [1.0, 0.0, 0.0]);
    assert_eq!(s, 2.0);
    // Every colour in use: the raw array, alpha unscaled.
    let (d, _, _) = vertex_colours(&vmat, Some([255; 4]), (true, true, true), false);
    assert_eq!(d, [1.0; 4]);
}

fn pivot(parent: Option<usize>, t: [f32; 3], q: [f32; 4]) -> Pivot {
    Pivot {
        name: Vec::new(),
        parent,
        translation: t,
        rotation: q,
    }
}

#[test]
fn the_base_pose_chains_each_pivot_to_its_parent() {
    let half = std::f32::consts::FRAC_1_SQRT_2;
    // A root, a child 10 along x turned a quarter about z, and its child
    // 5 along its own x.
    let tree = Hierarchy {
        name: b"T".to_vec(),
        version: 0,
        pivots: vec![
            pivot(None, [3.0, 3.0, 3.0], [0.0, 0.0, 0.0, 1.0]),
            pivot(Some(0), [10.0, 0.0, 0.0], [0.0, 0.0, half, half]),
            pivot(Some(1), [5.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    };
    let skeleton = Skeleton::from_hierarchy(&tree);
    let mut pose = Vec::new();
    skeleton.pose(&IDENTITY, None, &[], &mut pose);
    // The root takes the identity whatever its own pivot says.
    assert_eq!(transform_point(&pose[0], [0.0; 3]), [0.0; 3]);
    let p = transform_point(&pose[2], [0.0; 3]);
    assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 5.0).abs() < 1e-5);
    let n = transform_normal(&pose[1], [1.0, 0.0, 0.0]);
    assert!(n[0].abs() < 1e-5 && (n[1] - 1.0).abs() < 1e-5);

    // A captured bone turns its children with it: a quarter turn
    // back about z on pivot 1 puts pivot 2 at 15 along x.
    let back = [
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ];
    let mut root = IDENTITY;
    root[2][3] = 7.0;
    pose.clear();
    skeleton.pose(&root, None, &[(1, back)], &mut pose);
    let p = transform_point(&pose[2], [0.0; 3]);
    assert!((p[0] - 15.0).abs() < 1e-5 && p[1].abs() < 1e-5 && (p[2] - 7.0).abs() < 1e-5);

    // An animation translates in the pivot's base frame, then rotates.
    let anim = Animation {
        name: b"A".to_vec(),
        hierarchy_name: b"T".to_vec(),
        num_frames: 1,
        frame_rate: 30.0,
        raw: true,
        pivots: vec![
            Default::default(),
            oxide_hour_formats::w3d_anim::PivotMotion {
                x: Some(oxide_hour_formats::w3d_anim::Channel::Raw {
                    first: 0,
                    last: 0,
                    len: 1,
                    data: vec![2.0],
                }),
                ..Default::default()
            },
        ],
    };
    pose.clear();
    skeleton.pose(&IDENTITY, Some((&anim, 0.0)), &[], &mut pose);
    // Pivot 1's x is +y after its base turn: (10, 2), then 5 along y.
    let p = transform_point(&pose[2], [0.0; 3]);
    assert!(
        (p[0] - 10.0).abs() < 1e-5 && (p[1] - 7.0).abs() < 1e-5,
        "{p:?}"
    );
}

#[test]
fn blends_follow_the_shader() {
    let s = |src, dest, test| Shader {
        src_blend: src,
        dest_blend: dest,
        alpha_test: test,
        ..Shader::default()
    };
    assert_eq!(blend_of(&s(1, 0, 0)), Some(Blend::Opaque));
    assert_eq!(blend_of(&s(1, 0, 1)), Some(Blend::AlphaTest));
    assert_eq!(blend_of(&s(2, 5, 0)), Some(Blend::Alpha));
    assert_eq!(blend_of(&s(2, 5, 1)), Some(Blend::AlphaTest));
    assert_eq!(blend_of(&s(1, 1, 0)), Some(Blend::Additive));
    assert_eq!(blend_of(&s(1, 3, 0)), Some(Blend::Screen));
    assert_eq!(blend_of(&s(0, 2, 0)), Some(Blend::Multiply));
    assert_eq!(blend_of(&s(0, 3, 0)), None);
}

#[test]
fn a_linear_offset_mapper_scrolls_as_its_arguments_say() {
    // Stage 0 LINEAR_OFFSET (0x0004_0000), stage 1 UV.
    let args = b"UPerSec=0.5\r\nvpersec = -2\r\nUScale=2\r\n";
    let s = UvScroll::of(0x0004_0000, args, 0).expect("stage 0 scrolls");
    assert_eq!(s.per_ms, [0.5 * -0.001, -2.0 * -0.001]);
    assert_eq!(s.scale, [2.0, 1.0]);
    assert!(!s.clamp);
    assert_eq!(UvScroll::of(0x0004_0000, args, 1), None);
    // After 1 s: u = -0.5 wraps to 0.5, v = 2 wraps to 0.
    let m = s.at(1000.0);
    assert_eq!(m[..2], [2.0, 1.0]);
    assert!((m[2] - 0.5).abs() < 1e-5 && m[3].abs() < 1e-5, "{m:?}");
    // ClampFix holds the offset within the scale instead.
    let c = UvScroll::of(0x0000_0400, b"UPerSec=-3\nClampFix=yes", 1).expect("stage 1");
    assert!(c.clamp);
    assert_eq!(c.at(1000.0)[2], 1.0);
    // Unparsable values read as atof does.
    assert_eq!(atof(b"1.5abc"), 1.5);
    assert_eq!(atof(b"x"), 0.0);
}

#[test]
fn stage_zero_mappers_come_from_the_vertex_material() {
    let mapping_of = |a| stage_mapping(a, b"", 0);
    // The Comanche's chrome pass, then its paint pass.
    assert_eq!(mapping_of(0x0001_0000), Mapping::Environment);
    assert_eq!(mapping_of(0), Mapping::Uv);
    assert_eq!(mapping_of(0x0002_0000), Mapping::CheapEnvironment);
    // Stage 1's mapper bits are not stage 0's.
    assert_eq!(mapping_of(0x0100_0000), Mapping::Uv);
    assert_eq!(mapping_of(0x0000_0100), Mapping::Uv);
    assert_eq!(stage_mapping(0x0000_0100, b"", 1), Mapping::Environment);
    // EDGE (17) reads UseReflect from its own stage's arguments.
    assert_eq!(
        stage_mapping(0x0000_1100, b"VPerSec=0.5\nUseReflect=TRUE", 1),
        Mapping::Edge { reflect: true }
    );
    assert_eq!(
        stage_mapping(0x0011_0000, b"UseReflect=no", 0),
        Mapping::Edge { reflect: false }
    );
}

#[test]
fn a_tread_is_a_treads_sub_object_with_a_linear_offset_mapper() {
    let linear = StageMapper::of(0x0004_0000, b"UPerSec=-1", 0);
    assert!(matches!(linear, Some(StageMapper::Linear(_))));
    assert_eq!(Tread::of(b"TREADSL", linear), Tread::Left);
    assert_eq!(Tread::of(b"treadsr01", linear), Tread::Right);
    assert_eq!(Tread::of(b"TREADS", linear), Tread::Middle);
    assert_eq!(Tread::of(b"TREADS02", linear), Tread::Middle);
    assert_eq!(Tread::of(b"TREAD", linear), Tread::None);
    assert_eq!(Tread::of(b"XTREADSL", linear), Tread::None);
    assert_eq!(Tread::of(b"TREADSL", None), Tread::None);
    let grid = StageMapper::of(0x0007_0000, b"", 0);
    assert_eq!(Tread::of(b"TREADSL", grid), Tread::None);
}

#[test]
fn a_grid_mapper_steps_through_its_cells() {
    // exempsphere.w3d's arguments: its "Log1Width" is no key, so the
    // grid is Log2Width's default 2 x 2, four frames at 30 a second.
    let args = b"FPS=30; The frames per second \r\nLog1Width=1; So 0=width 1\r\nLast=4\0";
    let Some(StageMapper::Grid(g)) = StageMapper::of(0x0007_0000, args, 0) else {
        panic!("a grid mapper");
    };
    assert_eq!(
        (g.ms_per_frame, g.sign, g.log2_width, g.last_frame),
        (33, 1, 1, 4)
    );
    assert_eq!(g.at(0.0), [1.0, 1.0, 0.0, 0.0]);
    assert_eq!(g.at(32.0), [1.0, 1.0, 0.0, 0.0]);
    // Frame 1 is the top right cell, 2 the bottom left, then 3 and 0.
    assert_eq!(g.at(33.0), [1.0, 1.0, 0.5, 0.0]);
    assert_eq!(g.at(66.0), [1.0, 1.0, 0.0, 0.5]);
    assert_eq!(g.at(99.0), [1.0, 1.0, 0.5, 0.5]);
    assert_eq!(g.at(132.0), [1.0, 1.0, 0.0, 0.0]);
    // Backwards from the last frame less the offset; still at FPS 0.
    let b = GridMapper::of(b"FPS=-10\nLog2Width=2\nOffset=1");
    assert_eq!((b.ms_per_frame, b.last_frame, b.frame(0.0)), (100, 16, 14));
    assert_eq!(b.frame(1500.0), 15);
    assert_eq!(GridMapper::of(b"FPS=0\nOffset=6").frame(1e6), 2);
}

#[test]
fn an_edge_mapper_runs_its_v_offset_on() {
    let Some(StageMapper::Edge(e)) = StageMapper::of(0x0000_1100, b"VPerSec=0.25\nVStart=0.9", 1)
    else {
        panic!("an edge mapper");
    };
    let m = e.at(1000.0);
    assert_eq!(m[..3], [0.5, 0.0, 0.5]);
    assert!((m[3] - 0.15).abs() < 1e-5, "{m:?}");
    assert!(StageMapper::of(0x0000_1100, b"", 0).is_none());
}

#[test]
fn a_texture_info_sets_mip_levels_and_address_modes() {
    // NO_LOD: one level, whatever the mip level bits.
    assert_eq!(texture_info_levels(0x0004 | 0x0080), Some(1));
    assert_eq!(texture_info_levels(0x0040), Some(2));
    assert_eq!(texture_info_levels(0x00c0), Some(4));
    // ALPHA_BITMAP (most of the game's texture infos) changes nothing.
    assert_eq!(texture_info_levels(0x0020), None);
    let mut lib = ModelLibrary::default();
    lib.set_texture_filter(3, 0x0004 | 0x0008);
    let f = lib.filter(3);
    assert!(f.clamp_u && !f.clamp_v && !f.mips);
    // A later info sets the address modes again; mip mapping stays off.
    lib.set_texture_filter(3, 0x0010);
    let f = lib.filter(3);
    assert!(!f.clamp_u && f.clamp_v && !f.mips);
    assert_eq!(lib.filter(4), TextureFilter::default());
}

#[test]
fn house_colour_names() {
    assert!(is_house_mesh(b"HouseColor01"));
    assert!(!is_house_mesh(b"HOUSE"));
    assert!(is_house_alpha_texture(b"ZHCA_AVTank.tga"));
    assert!(!is_house_alpha_texture(b"ZHCD_x.tga"));
}

#[test]
fn mips_halve_down_to_one_texel() {
    let top = vec![
        0, 0, 0, 255, 255, 255, 255, 255, //
        255, 255, 255, 255, 0, 0, 0, 255,
    ];
    let levels = mip_levels(2, 2, top);
    assert_eq!(levels.len(), 2);
    assert_eq!(levels[1], vec![127, 127, 127, 255]);
}

#[test]
fn the_best_state_matches_the_most_bits() {
    let state = |bits: &[u128], name: &[u8]| ModelConditionInfo {
        conditions_yes: bits.to_vec(),
        model_name: name.to_vec(),
        ..ModelConditionInfo::default()
    };
    let draw = W3DModelDrawModuleData {
        condition_states: vec![
            state(&[0], b"a"),
            state(&[1], b"damaged"),
            state(&[3], b"both"),
        ],
        ..W3DModelDrawModuleData::default()
    };
    assert_eq!(find_best_info(&draw, 0).unwrap().model_name, b"a");
    assert_eq!(find_best_info(&draw, 1).unwrap().model_name, b"damaged");
    assert_eq!(find_best_info(&draw, 3).unwrap().model_name, b"both");
    // Extra bits nobody asks for change nothing.
    assert_eq!(find_best_info(&draw, 1 | 8).unwrap().model_name, b"damaged");
}

#[test]
fn a_flash_named_by_one_state_of_a_model_is_a_flash_in_all_of_them() {
    // ShockWave's Ravage: the plain state names PRIMARY TurretFX, its
    // USING_WEAPON_C state only TERTIARY MuzzleFX, on the same NVT80
    // render object; the damaged model's states name TurretFX.
    let state = |model: &[u8], slot: usize, flash: &[u8]| {
        let mut info = ModelConditionInfo {
            model_name: model.to_vec(),
            ..ModelConditionInfo::default()
        };
        info.weapon_muzzle_flash[slot] = flash.to_vec();
        info
    };
    let draw = W3DModelDrawModuleData {
        condition_states: vec![
            state(b"NVT80", 0, b"TurretFX"),
            state(b"NVT80", 2, b"MuzzleFX"),
            state(b"NVT80_D", 0, b"TurretFX"),
            state(b"NVT80", 1, b""),
        ],
        ..W3DModelDrawModuleData::default()
    };
    assert_eq!(
        model_muzzle_flashes(&draw, b"nvt80"),
        vec![b"muzzlefx".to_vec(), b"turretfx".to_vec()]
    );
    assert_eq!(
        model_muzzle_flashes(&draw, b"NVT80_D"),
        vec![b"turretfx".to_vec()]
    );
    assert!(model_muzzle_flashes(&draw, b"other").is_empty());
}

/// `doHideShowBoneSubObjs`: a hidden sub-object takes every sub-object
/// on a bone below its own with it, not those on its bone or beside
/// it. ShockWave's UVQuadTnk hull hides TURRET, and with it the barrels
/// and their flashes (BARRELFX01) that hang below.
#[test]
fn a_hidden_sub_object_hides_the_bones_below_it() {
    let skeleton = Skeleton {
        // ROOT, CHASSIS, TURRET, BARREL01, BARRELFX01, TURRETEL01.
        parents: vec![None, Some(0), Some(0), Some(2), Some(3), Some(2)],
        base: vec![IDENTITY; 6],
        names: [
            "root",
            "chassis",
            "turret",
            "barrel01",
            "barrelfx01",
            "turretel01",
        ]
        .iter()
        .map(|n| n.as_bytes().to_vec())
        .collect(),
    };
    assert!(skeleton.below(3, 2));
    assert!(skeleton.below(4, 2));
    assert!(skeleton.below(5, 2));
    assert!(!skeleton.below(2, 2));
    assert!(!skeleton.below(1, 2));
    assert!(!skeleton.below(0, 2));
    // Everything but the root lies below the root.
    assert!(skeleton.below(1, 0));
    assert!(!skeleton.below(0, 0));
}

#[test]
fn a_weapon_bone_is_a_bone_else_a_sub_object_by_name() {
    let skeleton = |names: &[&str]| Skeleton {
        parents: vec![None; names.len()],
        base: vec![IDENTITY; names.len()],
        names: names
            .iter()
            .map(|n| n.to_ascii_lowercase().into_bytes())
            .collect(),
    };
    let mut library = ModelLibrary::new();
    // AIRNGR_SKN: the flash is the sub-object MUZZLEFX01 on the
    // skeleton's MUZZLE01; no bone is called MuzzleFX.
    library
        .skeletons
        .push(skeleton(&["ROOTTRANSFORM", "BIP01", "MUZZLE01"]));
    library.sub_objects.push(vec![
        (b"airngr_skn.airngr-skn".to_vec(), b"airngr-skn".to_vec(), 0),
        (b"airngr_skn.muzzlefx01".to_vec(), b"muzzlefx01".to_vec(), 2),
    ]);
    assert_eq!(library.weapon_bone(0, b"MuzzleFX", 1), Some(2));
    // A sub-object on the root bone counts as none.
    assert_eq!(library.weapon_bone(0, b"airngr-skn", 1), None);
    // A model with the name's bones uses them, never its sub-objects;
    // numbered bones count from 01 up to the first missing.
    library.skeletons.push(skeleton(&[
        "ROOT",
        "TURRETFX01",
        "TURRETFX02",
        "MUZZLE",
        "FX04",
    ]));
    library
        .sub_objects
        .push(vec![(b"m.muzzle".to_vec(), b"muzzle".to_vec(), 1)]);
    assert_eq!(library.weapon_bone(1, b"TurretFX", 1), Some(1));
    assert_eq!(library.weapon_bone(1, b"turretfx", 2), Some(2));
    assert_eq!(library.weapon_bone(1, b"muzzle", 1), Some(3));
    assert_eq!(library.weapon_bone(1, b"fx", 4), None);
}

/// `hideAllHeadlights` finds a headlight by `strstr`, so only an
/// upper-case `HEADLIGHT` anywhere in the full name counts.
#[test]
fn headlights_are_named_in_upper_case() {
    assert!(is_headlight(b"CVSUPPLYTK.HEADLIGHT01"));
    assert!(is_headlight(b"HEADLIGHTS"));
    assert!(!is_headlight(b"NVDEVA_U2.headlight01"));
    assert!(!is_headlight(b"CVSUPPLYTK.HEADLITE"));
}

/// A China supply truck's model draw shows its headlight cones only
/// at night (`replaceModelConditionState`'s `m_hideHeadlights`).
#[test]
#[cfg_attr(debug_assertions, ignore = "loads the game data")]
fn a_supply_trucks_headlights_show_only_at_night() {
    let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let mut fs = FileSystem::open(&paths.game, paths.base.as_deref()).expect("the game");
    let data = oxide_hour_tools::headless::load_game_data(&mut fs).expect("the game data");
    let truck = data
        .things
        .templates
        .iter()
        .position(|t| t.name == b"ChinaVehicleSupplyTruck")
        .expect("the supply truck");
    let mut library = ModelLibrary::new();
    let modules = library.module_count(&data.things, truck);
    let mut lit = [0, 0];
    for module in 0..modules {
        let states = library
            .module_data(truck, module)
            .map_or(0, |d| d.condition_states.len());
        for state in 0..states {
            for (night, count) in [false, true].into_iter().zip(&mut lit) {
                let shown = library.state_model_with(
                    &mut fs,
                    &data.things,
                    truck,
                    module,
                    StateRef::State(state),
                    &[],
                    night,
                );
                if let Shown::Model(model) = shown {
                    *count += usize::from(library.draws_headlights(model));
                }
            }
        }
    }
    assert_eq!(lit[0], 0, "headlights drawn by day");
    assert!(lit[1] > 0, "no headlights at night");
}
