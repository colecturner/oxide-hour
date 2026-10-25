use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_formats::w3d::{Hierarchy, Pivot};
use iron_dunes_logic::art::{base_pose, ArtLibrary, Matrix3D};
use std::path::Path;

fn pivot(name: &str, parent: Option<usize>, t: [f32; 3], q: [f32; 4]) -> Pivot {
    Pivot {
        name: name.as_bytes().to_vec(),
        parent,
        translation: t,
        rotation: q,
    }
}

#[test]
fn a_base_pose_chains_each_pivot_on_its_parent() {
    // A quarter turn about z, then a child one unit along its parent's x.
    let s = 0.5f32.sqrt();
    let tree = Hierarchy {
        name: b"T".to_vec(),
        version: 4 << 16,
        pivots: vec![
            pivot("ROOTTRANSFORM", None, [9.0; 3], [0.0, 0.0, 0.0, 1.0]),
            pivot("ARM", Some(0), [1.0, 2.0, 0.0], [0.0, 0.0, s, s]),
            pivot("HAND", Some(1), [1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    };
    let pose = base_pose(&tree, &Matrix3D::IDENTITY, None).unwrap();
    assert_eq!(pose[0], Matrix3D::IDENTITY);
    assert_eq!(pose[1].translation(), [1.0, 2.0, 0.0]);
    let hand = pose[2].translation();
    assert!(
        (hand[0] - 1.0).abs() < 1e-6 && (hand[1] - 3.0).abs() < 1e-6,
        "{hand:?}"
    );
    assert!((pose[2].z_rotation() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    // A scaled copy scales the translations; the root transform too.
    let mut root = Matrix3D::IDENTITY;
    root.scale(2.0);
    let scaled = base_pose(&tree, &root, Some(2.0)).unwrap();
    assert_eq!(scaled[1].translation(), [4.0, 8.0, 0.0]);
}

#[test]
fn a_missing_model_has_no_bones() {
    let mut art = ArtLibrary::empty();
    let names: [&[u8]; 1] = [b"SpawnPoint"];
    assert!(art
        .pristine_bones(b"Nothing", 1.0, names)
        .unwrap()
        .is_empty());
}

/// Opt-in: IRON_DUNES_INSTALL=<Zero Hour dir> [IRON_DUNES_BASE_INSTALL=<Generals dir>].
/// The Stinger site's spawn points, from its model's base pose.
#[test]
fn finds_the_stinger_sites_spawn_points_in_a_local_installation() -> std::io::Result<()> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let mut art = ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    });
    let names: [&[u8]; 2] = [b"FirePoint", b"SpawnPoint"];
    let bones = art.pristine_bones(b"UBStingerS", 1.0, names)?;
    for (name, m) in bones {
        println!(
            "{} {:?} {}",
            String::from_utf8_lossy(name),
            m.translation(),
            m.z_rotation()
        );
    }
    let spawn: Vec<_> = bones
        .iter()
        .filter(|(n, _)| n.starts_with(b"spawnpoint"))
        .map(|(n, _)| n.clone())
        .collect();
    assert_eq!(
        spawn,
        [&b"spawnpoint01"[..], b"spawnpoint02", b"spawnpoint03"]
    );
    Ok(())
}
