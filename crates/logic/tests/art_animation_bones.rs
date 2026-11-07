//! Pristine bones from compressed (time coded and adaptive delta) and
//! morph animations, short orientation channels, and bridge models
//! without a hierarchy or whose left piece is not a mesh.

use iron_dunes_logic::art::{fast_acos, fast_sin, fast_slerp, ArtLibrary, Matrix3D};

fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
    let mut out = id.to_le_bytes().to_vec();
    out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
    out.extend(data);
    out
}

fn fixed(s: &str, len: usize) -> Vec<u8> {
    let mut out = s.as_bytes().to_vec();
    out.resize(len, 0);
    out
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// A hierarchy with `ROOTTRANSFORM` and one pivot at the origin.
fn hierarchy(name: &str) -> Vec<u8> {
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(fixed(name, 16));
    header.extend(2u32.to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut pivots = Vec::new();
    for (n, parent) in [("ROOTTRANSFORM", u32::MAX), ("BONE", 0)] {
        pivots.extend(fixed(n, 16));
        pivots.extend(parent.to_le_bytes());
        pivots.extend(floats(&[0.0; 3]));
        pivots.extend(floats(&[0.0; 3]));
        pivots.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
    }
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots));
    chunk(0x100, true, &tree)
}

/// An HLod with one LOD of one sub-object on bone 0.
fn hlod(name: &str, hierarchy: &str, sub: &str) -> Vec<u8> {
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(1u32.to_le_bytes());
    header.extend(fixed(name, 16));
    header.extend(fixed(hierarchy, 16));
    let mut array = chunk(0x703, false, &1u32.to_le_bytes());
    let mut object = 0u32.to_le_bytes().to_vec();
    object.extend(fixed(sub, 32));
    array.extend(chunk(0x704, false, &object));
    let mut model = chunk(0x701, false, &header);
    model.extend(chunk(0x702, true, &array));
    chunk(0x700, true, &model)
}

fn mesh(container: &str, mesh_name: &str, vertices: &[[f32; 3]]) -> Vec<u8> {
    let mut header = (1u32 << 16 | 1).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(fixed(mesh_name, 16));
    header.extend(fixed(container, 16));
    header.extend(0u32.to_le_bytes());
    header.extend((vertices.len() as u32).to_le_bytes());
    header.resize(116, 0);
    let mut out = chunk(0x1f, false, &header);
    out.extend(chunk(
        0x2,
        false,
        &vertices.iter().flat_map(|v| floats(v)).collect::<Vec<_>>(),
    ));
    chunk(0x0, true, &out)
}

fn raw_channel(first: u16, len: u16, kind: u16, pivot: u16, values: &[f32]) -> Vec<u8> {
    let last = first + (values.len() / usize::from(len)) as u16 - 1;
    let mut data = Vec::new();
    for v in [first, last, len, kind, pivot, 0] {
        data.extend(v.to_le_bytes());
    }
    data.extend(floats(values));
    chunk(0x202, false, &data)
}

fn raw_animation(hierarchy: &str, anim: &str, frames: u32, channels: &[Vec<u8>]) -> Vec<u8> {
    let mut header = (4u32 << 16 | 1).to_le_bytes().to_vec();
    header.extend(fixed(anim, 16));
    header.extend(fixed(hierarchy, 16));
    header.extend(frames.to_le_bytes());
    header.extend(30u32.to_le_bytes());
    let mut data = chunk(0x201, false, &header);
    for c in channels {
        data.extend(c);
    }
    chunk(0x200, true, &data)
}

fn compressed_header(hierarchy: &str, anim: &str, frames: u32, flavor: u16) -> Vec<u8> {
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(fixed(anim, 16));
    header.extend(fixed(hierarchy, 16));
    header.extend(frames.to_le_bytes());
    header.extend(30u16.to_le_bytes());
    header.extend(flavor.to_le_bytes());
    chunk(0x281, false, &header)
}

/// A time coded channel of one value per packet; `binary` marks a packet
/// whose values hold until it.
fn time_coded_channel(pivot: u16, kind: u16, packets: &[(u32, [f32; 1], bool)]) -> Vec<u8> {
    let mut data = (packets.len() as u32).to_le_bytes().to_vec();
    data.extend(pivot.to_le_bytes());
    data.push(1);
    data.push(kind as u8);
    for &(time, values, binary) in packets {
        data.extend((time | if binary { 0x8000_0000 } else { 0 }).to_le_bytes());
        data.extend(floats(&values));
    }
    chunk(0x282, false, &data)
}

fn adaptive_channel(
    pivot: u16,
    kind: u16,
    frames: u32,
    scale: f32,
    base: f32,
    packets: &[[u8; 9]],
) -> Vec<u8> {
    let mut data = frames.to_le_bytes().to_vec();
    data.extend(pivot.to_le_bytes());
    data.push(1);
    data.push(kind as u8);
    data.extend(scale.to_le_bytes());
    data.extend(base.to_le_bytes());
    for p in packets {
        data.extend(p);
    }
    chunk(0x282, false, &data)
}

fn morph_animation(
    hierarchy: &str,
    anim: &str,
    frames: u32,
    pose: &str,
    keys: &[(u32, u32)],
    pivot_channels: &[u32],
) -> Vec<u8> {
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(fixed(anim, 16));
    header.extend(fixed(hierarchy, 16));
    header.extend(frames.to_le_bytes());
    header.extend(30.0f32.to_le_bytes());
    header.extend(1u32.to_le_bytes());
    let mut data = chunk(0x2c1, false, &header);
    let mut pose_name = pose.as_bytes().to_vec();
    pose_name.push(0);
    let mut keydata = Vec::new();
    for &(morph, pose) in keys {
        keydata.extend(morph.to_le_bytes());
        keydata.extend(pose.to_le_bytes());
    }
    let mut channel = chunk(0x2c3, false, &pose_name);
    channel.extend(chunk(0x2c4, false, &keydata));
    data.extend(chunk(0x2c2, true, &channel));
    let pivots = pivot_channels
        .iter()
        .flat_map(|p| p.to_le_bytes())
        .collect::<Vec<_>>();
    data.extend(chunk(0x2c5, false, &pivots));
    chunk(0x2c0, true, &data)
}

fn library(files: Vec<(&str, Vec<u8>)>) -> ArtLibrary {
    let files: Vec<(Vec<u8>, Vec<u8>)> = files
        .into_iter()
        .map(|(n, data)| (format!("Art\\W3D\\{n}.w3d").into_bytes(), data))
        .collect();
    ArtLibrary::new(move |file| {
        Ok(files
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(file))
            .map(|(_, data)| data.clone()))
    })
}

fn model() -> Vec<u8> {
    let mut out = hierarchy("TREE");
    out.extend(hlod("MODEL", "TREE", "MODEL.BRIDGE_LEFT"));
    out
}

#[test]
fn fast_slerp_matches_the_wwmath_tables() {
    // `WWMath::Init`'s tables and `Fast_Slerp`'s formula give these bits
    // for identity p, a 0.6-radian z turn q and alpha 0.37.
    let q = [
        0.0,
        0.0,
        f32::from_bits(0x3e97_4e6d),
        f32::from_bits(0x3f74_90ef),
    ];
    assert_eq!(
        fast_slerp([0.0, 0.0, 0.0, 1.0], q, 0.37).map(f32::to_bits),
        [0, 0, 0x3de2_dc84, 0x3f7e_6c9a]
    );
    assert_eq!(fast_acos(0.955_336_5).to_bits(), 0x3e99_9883);
    assert_eq!(fast_sin(std::f32::consts::FRAC_PI_2).to_bits(), 0x3f80_0000);
}

#[test]
fn a_time_coded_animation_poses_its_first_and_last_frames() -> std::io::Result<()> {
    // X: 10 at frame 0, a binary 50 from frame 2; the last frame is 2.
    let mut anim = compressed_header("TREE", "MOVE", 3, 0);
    anim.extend(time_coded_channel(
        1,
        0,
        &[(0, [10.0], false), (2, [50.0], true)],
    ));
    let wave = chunk(0x280, true, &anim);
    let mut art = library(vec![("MODEL", model()), ("MOVE", wave)]);
    let names: [&[u8]; 1] = [b"Bone"];
    let first = art.pristine_bones(b"model", 1.0, Some((b"tree.move", false)), names)?;
    assert_eq!(first[0].1.translation(), [10.0, 0.0, 0.0]);
    let last = art.pristine_bones(b"model", 1.0, Some((b"tree.move", true)), names)?;
    assert_eq!(last[0].1.translation(), [50.0, 0.0, 0.0]);
    Ok(())
}

#[test]
fn a_time_coded_animation_interpolates_between_time_codes() -> std::io::Result<()> {
    // Two animation frames, time coded 0 and 4: the last frame, 1, lies
    // a quarter of the way from 0's 10 to 4's 30.
    let mut anim = compressed_header("TREE", "MOVE", 2, 0);
    anim.extend(time_coded_channel(
        1,
        0,
        &[(0, [10.0], false), (4, [30.0], false)],
    ));
    let wave = chunk(0x280, true, &anim);
    let mut art = library(vec![("MODEL", model()), ("MOVE", wave)]);
    let names: [&[u8]; 1] = [b"Bone"];
    let first = art.pristine_bones(b"model", 1.0, Some((b"tree.move", false)), names)?;
    assert_eq!(first[0].1.translation(), [10.0, 0.0, 0.0]);
    let last = art.pristine_bones(b"model", 1.0, Some((b"tree.move", true)), names)?;
    assert_eq!(last[0].1.translation(), [15.0, 0.0, 0.0]);
    Ok(())
}

#[test]
fn an_adaptive_delta_animation_decompresses_its_frames() -> std::io::Result<()> {
    // Scale 1, filter index 8 (1.0), base 5: the first nybble, 2, makes
    // frame 1 5 + 2 * 1 = 7. The packet's remaining nybbles are zero.
    let mut packet = [0u8; 9];
    packet[0] = 8;
    packet[1] = 2;
    let mut anim = compressed_header("TREE", "MOVE", 2, 1);
    anim.extend(adaptive_channel(1, 0, 2, 1.0, 5.0, &[packet]));
    let wave = chunk(0x280, true, &anim);
    let mut art = library(vec![("MODEL", model()), ("MOVE", wave)]);
    let names: [&[u8]; 1] = [b"Bone"];
    let first = art.pristine_bones(b"model", 1.0, Some((b"tree.move", false)), names)?;
    assert_eq!(first[0].1.translation(), [5.0, 0.0, 0.0]);
    let last = art.pristine_bones(b"model", 1.0, Some((b"tree.move", true)), names)?;
    assert_eq!(last[0].1.translation(), [7.0, 0.0, 0.0]);
    Ok(())
}

#[test]
fn a_morph_animation_samples_its_pose_animation() -> std::io::Result<()> {
    // TREE.POSE moves 10 then 30 along x and turns a quarter about z.
    let h = 0.5f32.sqrt();
    let pose = raw_animation(
        "TREE",
        "POSE",
        2,
        &[
            raw_channel(0, 1, 0, 1, &[10.0, 30.0]),
            raw_channel(0, 4, 6, 1, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, h, h]),
        ],
    );
    // Morph frames 0..2: frame 0 is pose frame 0, frame 2 is pose frame 1.
    let morph = morph_animation("TREE", "FACE", 3, "TREE.POSE", &[(0, 0), (2, 1)], &[0, 0]);
    let mut art = library(vec![("MODEL", model()), ("FACE", morph), ("POSE", pose)]);
    let names: [&[u8]; 1] = [b"Bone"];
    let first = art.pristine_bones(b"model", 1.0, Some((b"tree.face", false)), names)?;
    let (_, m) = &first[0];
    assert_eq!(m.translation(), [10.0, 0.0, 0.0]);
    assert_eq!(m.z_rotation(), 0.0);
    let last = art.pristine_bones(b"model", 1.0, Some((b"tree.face", true)), names)?;
    let m = last[0].1;
    assert_eq!(m.translation(), [30.0, 0.0, 0.0]);
    assert!((m.z_rotation() - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    Ok(())
}

#[test]
fn a_short_orientation_channel_reads_four_values_across_frames() -> std::io::Result<()> {
    // VectorLen 3: frame 0 reads its three values and frame 1's first;
    // the last frame's fourth value is past the channel.
    let wave = raw_animation(
        "TREE",
        "ODD",
        2,
        &[raw_channel(0, 3, 6, 1, &[0.1, 0.2, 0.3, 0.5, 0.6, 0.7])],
    );
    let mut art = library(vec![("MODEL", model()), ("ODD", wave)]);
    let names: [&[u8]; 1] = [b"Bone"];
    let first = art.pristine_bones(b"model", 1.0, Some((b"tree.odd", false)), names)?;
    assert_eq!(first[0].1, Matrix3D::from_quaternion([0.1, 0.2, 0.3, 0.5]));
    let last = art.pristine_bones(b"model", 1.0, Some((b"tree.odd", true)), names)?;
    assert_eq!(last[0].1, Matrix3D::from_quaternion([0.5, 0.6, 0.7, 0.0]));
    Ok(())
}

#[test]
fn a_bridge_model_without_a_hierarchy_uses_the_default_identity_root() -> std::io::Result<()> {
    let mut model = hierarchy("UNUSED");
    model.extend(hlod("B", "", "B.BRIDGE_LEFT"));
    model.extend(mesh(
        "B",
        "BRIDGE_LEFT",
        &[[0.0, 1.0, 0.0], [0.0, 5.0, 0.0]],
    ));
    let mut art = library(vec![("B", model)]);
    assert_eq!(art.bridge_width(b"b")?, Some([1.0, 5.0]));
    Ok(())
}

#[test]
fn a_bridge_model_whose_left_piece_is_not_a_mesh_has_no_width() -> std::io::Result<()> {
    let mut model = hlod("B", "", "B.BRIDGE_LEFT");
    model.extend(hlod("B.BRIDGE_LEFT", "", "UNUSED"));
    let mut art = library(vec![("B", model)]);
    assert_eq!(art.bridge_width(b"b")?, None);
    Ok(())
}
