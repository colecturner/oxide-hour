//! Not in retail: the port's built-in art (the secret unit's model,
//! animations and textures) resolves through every file system, before
//! and without the game's files, and parses as the client reads W3D.
use iron_dunes_formats::texture;
use iron_dunes_formats::vfs::{FileSystem, Source, BUILTIN};
use iron_dunes_formats::w3d_anim::read_animations;
use iron_dunes_formats::w3d_render::read_model_file;
use std::path::Path;

fn empty_game() -> FileSystem {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("vfs-builtin-empty");
    std::fs::create_dir_all(&dir).unwrap();
    FileSystem::open(&dir, None).unwrap()
}

fn read(fs: &mut FileSystem, name: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    fs.copy(name, &mut out).unwrap().map(|_| out)
}

#[test]
fn builtin_names_resolve_in_any_case_and_separator() {
    let mut fs = empty_game();
    for name in [
        &b"Art\\W3D\\IDTectonyx.w3d"[..],
        b"art\\w3d\\idtectonyx.W3D",
        b"Art/W3D/IDTectonyx.w3d",
        b"Art\\W3D\\IDTectonyx.w3d\0junk",
    ] {
        assert_eq!(
            fs.resolve(name).unwrap(),
            Some(Source::Builtin(0)),
            "{name:?}"
        );
    }
    let bytes = read(&mut fs, b"Art\\Textures\\IDTectonyx_D.tga").unwrap();
    let (_, expected) = BUILTIN
        .iter()
        .find(|(n, _)| n.ends_with(b"IDTectonyx_D.tga"))
        .unwrap();
    assert_eq!(&bytes, expected);
    // Everything else is the game's, and an empty game has none of it.
    assert_eq!(fs.resolve(b"Art\\W3D\\NVOvrlrd.w3d").unwrap(), None);
    assert_eq!(
        fs.resolve(b"Data\\English\\Art\\W3D\\IDTectonyx.w3d")
            .unwrap(),
        None
    );
    assert_eq!(fs.resolve(b"Art\\W3D\\IDTectonyx2.w3d").unwrap(), None);
    // Nothing lists them, so a directory walk of the game is unchanged.
    assert!(fs.list_files(b"Art\\W3D\\", b"*.w3d").unwrap().is_empty());
}

#[test]
fn every_builtin_name_is_the_secret_units() {
    for (name, bytes) in BUILTIN {
        let name = String::from_utf8_lossy(name);
        assert!(name.contains("\\IDTect"), "{name}");
        assert!(!bytes.is_empty(), "{name}");
    }
}

#[test]
fn the_builtin_model_parses_as_a_skinned_hlod() {
    let mut fs = empty_game();
    let model = read_model_file(&read(&mut fs, b"Art\\W3D\\IDTectonyx.w3d").unwrap());
    assert_eq!(model.hierarchies.len(), 1);
    let tree = &model.hierarchies[0];
    assert_eq!(tree.name, b"IDTectonyx");
    assert_eq!(tree.pivots[0].name, b"RootTransform");
    assert_eq!(tree.pivots[0].parent, None);
    let pivots = tree.pivots.len();
    assert!(pivots > 20, "{pivots} pivots");
    for (i, p) in tree.pivots.iter().enumerate().skip(1) {
        assert!(
            p.parent.is_some_and(|q| q < i),
            "pivot {i}'s parent comes first"
        );
    }
    assert!(tree
        .pivots
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case(b"MouthFX01")));
    assert_eq!(model.hlods.len(), 1);
    let hlod = &model.hlods[0];
    assert_eq!(hlod.name, b"IDTectonyx");
    assert_eq!(hlod.hierarchy_name, b"IDTectonyx");
    assert_eq!(hlod.lods.len(), 1);
    assert_eq!(hlod.lods[0].len(), model.meshes.len());
    assert!(model
        .meshes
        .iter()
        .any(|m| m.mesh_name.starts_with(b"HOUSECOLOR")));
    for (sub, mesh) in hlod.lods[0].iter().zip(&model.meshes) {
        assert_eq!(sub.name, mesh.name);
        assert!(mesh.is_skin());
        assert_eq!(mesh.influences.len(), mesh.vertices.len());
        assert_eq!(mesh.normals.len(), mesh.vertices.len());
        assert!(mesh.influences.iter().all(|&b| (b as usize) < pivots));
        assert!(!mesh.triangles.is_empty());
        // Each texture is built in too and decodes.
        for t in &mesh.textures {
            let mut path = b"Art\\Textures\\".to_vec();
            path.extend(t);
            let image = texture::decode(&read(&mut fs, &path).unwrap()).unwrap();
            assert!(image.width <= 1024 && image.height <= 1024);
        }
        assert_eq!(
            mesh.passes[0].stages[0].texcoords.len(),
            mesh.vertices.len()
        );
    }
}

#[test]
fn the_builtin_animations_play_on_the_model() {
    let mut fs = empty_game();
    for (suffix, frames) in [
        ("IDLA", 61),
        ("WLKA", 49),
        ("CHGA", 25),
        ("ATKA", 111),
        ("ATKB", 41),
        ("DIEA", 81),
        ("EMER", 91),
        ("STOM", 40),
        ("ROAR", 60),
    ] {
        let file = format!("Art\\W3D\\IDTectonyx_{suffix}.w3d");
        let anims = read_animations(&read(&mut fs, file.as_bytes()).unwrap());
        assert_eq!(anims.len(), 1, "{file}");
        let a = &anims[0];
        assert_eq!(a.hierarchy_name, b"IDTectonyx");
        assert_eq!(a.name, format!("IDTectonyx_{suffix}").as_bytes());
        assert_eq!(a.num_frames, frames, "{file}");
        assert_eq!(a.frame_rate, 30.0);
    }
    // The breath's wind-up ends on the frame its beam starts from.
    let anim = |suffix: &str| {
        let file = format!("Art\\W3D\\IDTectonyx_{suffix}.w3d");
        read_animations(&read(&mut empty_game(), file.as_bytes()).unwrap()).remove(0)
    };
    let (charge, breath) = (anim("CHGA"), anim("ATKA"));
    // To float noise: a channel constant over the wind-up's 25 frames is
    // written as its one value, and a rotation within about 1e-8 of none as
    // none.
    for pivot in 0..charge.pivots.len() {
        let ((ct, cq), (bt, bq)) = (charge.sample(pivot, 24.0), breath.sample(pivot, 0.0));
        let close = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
        assert!(
            close(&ct, &bt) && close(&cq, &bq),
            "pivot {pivot}: {ct:?} {cq:?} against {bt:?} {bq:?}"
        );
    }
}
