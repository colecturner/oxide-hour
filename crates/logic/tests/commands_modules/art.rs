use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_formats::w3d::{Hierarchy, Pivot};
use oxide_hour_logic::art::{base_pose, ArtLibrary, Matrix3D};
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
        .pristine_bones(b"Nothing", 1.0, None, names)
        .unwrap()
        .is_empty());
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// The Stinger site's spawn points, from its model's base pose.
#[test]
fn finds_the_stinger_sites_spawn_points_in_a_local_installation() -> std::io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let mut art = ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    });
    let names: [&[u8]; 2] = [b"FirePoint", b"SpawnPoint"];
    let bones = art.pristine_bones(b"UBStingerS", 1.0, None, names)?;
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

/// A `W3dAnimChannelStruct` and its values.
fn channel(first: u16, len: u16, kind: u16, pivot: u16, values: &[f32]) -> Vec<u8> {
    let last = first + (values.len() / usize::from(len)) as u16 - 1;
    let mut data = Vec::new();
    for v in [first, last, len, kind, pivot, 0] {
        data.extend(v.to_le_bytes());
    }
    for v in values {
        data.extend(v.to_le_bytes());
    }
    chunk(0x202, false, &data)
}

#[test]
fn an_animated_state_poses_its_bones_at_its_first_or_last_frame() -> std::io::Result<()> {
    // MODEL's tree TREE has a fire point one along x.
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        out
    };
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name("TREE", 16));
    header.extend(2u32.to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    let pivots = [
        pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3]),
        pivot("FIREPOINT01", 0, [1.0, 0.0, 0.0]),
    ];
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut model = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name("MODEL", 16));
    header.extend(name("TREE", 16));
    model.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    // TREE.WAVE, in WAVE.w3d, moves it 10 then 20 along x, and on its
    // last frame turns it a quarter; a channel for a pivot past the
    // tree's is dropped.
    let mut header = (4u32 << 16 | 1).to_le_bytes().to_vec();
    header.extend(name("WAVE", 16));
    header.extend(name("TREE", 16));
    header.extend(2u32.to_le_bytes());
    header.extend(30u32.to_le_bytes());
    let h = 0.5f32.sqrt();
    let mut anim = chunk(0x201, false, &header);
    anim.extend(channel(0, 1, 0, 1, &[10.0, 20.0]));
    anim.extend(channel(1, 4, 6, 1, &[0.0, 0.0, h, h]));
    anim.extend(channel(0, 1, 1, 2, &[5.0, 5.0]));
    let wave = chunk(0x200, true, &anim);
    // TREE.LOCAL moves it 30 along x from the language's directory, which
    // is looked in first, and 40 from the plain one.
    let local = |x: f32| {
        let mut header = (4u32 << 16 | 1).to_le_bytes().to_vec();
        header.extend(name("LOCAL", 16));
        header.extend(name("TREE", 16));
        header.extend(1u32.to_le_bytes());
        header.extend(30u32.to_le_bytes());
        let mut anim = chunk(0x201, false, &header);
        anim.extend(channel(0, 1, 0, 1, &[x]));
        chunk(0x200, true, &anim)
    };
    let (localized, plain) = (local(30.0), local(40.0));
    let mut art = ArtLibrary::new(move |file| {
        Ok(if file.eq_ignore_ascii_case(b"Art\\W3D\\MODEL.w3d") {
            Some(model.clone())
        } else if file.eq_ignore_ascii_case(b"Art\\W3D\\WAVE.w3d") {
            Some(wave.clone())
        } else if file.eq_ignore_ascii_case(b"Data\\English\\Art\\W3D\\LOCAL.w3d") {
            Some(localized.clone())
        } else if file.eq_ignore_ascii_case(b"Art\\W3D\\LOCAL.w3d") {
            Some(plain.clone())
        } else {
            None
        })
    });
    let names: [&[u8]; 1] = [b"FirePoint"];
    let first = art.pristine_bones(b"model", 1.0, Some((b"tree.wave", false)), names)?;
    let (n, m) = &first.clone()[0];
    assert_eq!(
        (n.as_slice(), m.translation()),
        (&b"firepoint01"[..], [11.0, 0.0, 0.0])
    );
    assert_eq!(m.z_rotation(), 0.0);
    let last = art.pristine_bones(b"model", 1.0, Some((b"tree.wave", true)), names)?;
    let m = last[0].1;
    assert_eq!(m.translation(), [21.0, 0.0, 0.0]);
    assert!((m.z_rotation() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    // A missing animation leaves the base pose.
    let base = art.pristine_bones(b"model", 1.0, Some((b"tree.none", false)), names)?;
    assert_eq!(base[0].1.translation(), [1.0, 0.0, 0.0]);
    // `GameFileClass::Set_Name` tries Data/<language>/Art/W3D first, as
    // ShockWave's terrorist combat-bike rider's `UITer_Local` animations
    // need (sw15craft a6-dogsofwar-2v2, a paradropped bike, 7581).
    let local = art.pristine_bones(b"model", 1.0, Some((b"tree.local", false)), names)?;
    assert_eq!(local[0].1.translation(), [31.0, 0.0, 0.0]);
    Ok(())
}
