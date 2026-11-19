//! Not in retail: `glb-to-w3d`, the secret unit's model converter, on a
//! tiny skinned glTF file made here: its skeleton, skin, texture and
//! animation come back through the port's own W3D readers as the client
//! draws them.
use iron_dunes_formats::inflate::adler32;
use iron_dunes_formats::texture;
use iron_dunes_formats::w3d_anim::read_animations;
use iron_dunes_formats::w3d_render::read_model_file;
use iron_dunes_tools::glb_to_w3d::{convert, decode_png, encode_tga, parse_json, Json, Picture};

/// A PNG of RGB pixels in one stored (uncompressed) deflate block, rows
/// filtered with `filter` (0 none, 1 sub, 2 up).
fn png(width: usize, height: usize, rgb: &[u8], filter: u8) -> Vec<u8> {
    let stride = width * 3;
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(filter);
        for x in 0..stride {
            let v = rgb[y * stride + x];
            let pred = match filter {
                1 if x >= 3 => rgb[y * stride + x - 3],
                2 if y > 0 => rgb[(y - 1) * stride + x],
                _ => 0,
            };
            raw.push(v.wrapping_sub(pred));
        }
    }
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend((raw.len() as u16).to_le_bytes());
    z.extend((!(raw.len() as u16)).to_le_bytes());
    z.extend(&raw);
    z.extend(adler32(&raw).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], body: &[u8]| {
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(body);
        out.extend([0; 4]); // the CRC is not checked
    };
    let mut ihdr = Vec::new();
    ihdr.extend((width as u32).to_be_bytes());
    ihdr.extend((height as u32).to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &ihdr);
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

fn floats(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// A glTF file: joints `root` (at the origin) and `arm` (1 m up glTF's Y,
/// which is W3D's Z), a quad whose two upper vertices follow `arm`, a 2x2
/// texture, and a `Walk` turning `arm` a quarter turn about glTF's Y over
/// two frames.
fn model() -> Vec<u8> {
    let mut bin = Vec::new();
    let mut views = Vec::new();
    let mut add = |bytes: Vec<u8>, bin: &mut Vec<u8>| {
        while !bin.len().is_multiple_of(4) {
            bin.push(0);
        }
        views.push(format!(
            r#"{{"buffer":0,"byteOffset":{},"byteLength":{}}}"#,
            bin.len(),
            bytes.len()
        ));
        bin.extend(bytes);
        views.len() - 1
    };
    let pos = add(
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]),
        &mut bin,
    );
    let nor = add(floats(&[0.0, 0.0, 1.0].repeat(4)), &mut bin);
    let uv = add(floats(&[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]), &mut bin);
    let joints = add(
        vec![0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0],
        &mut bin,
    );
    let weights = add(floats(&[1.0, 0.0, 0.0, 0.0].repeat(4)), &mut bin);
    let idx = add(
        [0u16, 1, 2, 0, 2, 3]
            .iter()
            .flat_map(|i| i.to_le_bytes())
            .collect(),
        &mut bin,
    );
    // Inverse bind matrices (column-major): identity, and a -1 Y shift.
    let mut ibm = vec![
        1.0, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.,
    ];
    ibm.extend([
        1.0, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., -1., 0., 1.,
    ]);
    let ibm = add(floats(&ibm), &mut bin);
    let times = add(floats(&[0.0, 1.0 / 30.0, 2.0 / 30.0]), &mut bin);
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let (h, hc) = (
        (std::f32::consts::PI / 8.0).sin(),
        (std::f32::consts::PI / 8.0).cos(),
    );
    let rots = add(
        floats(&[0.0, 0.0, 0.0, 1.0, 0.0, h, 0.0, hc, 0.0, s, 0.0, s]),
        &mut bin,
    );
    // Red, green / blue, white: the top row is red and green.
    let image = add(
        png(2, 2, &[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255], 1),
        &mut bin,
    );
    let json = format!(
        r#"{{"asset":{{"version":"2.0"}},
"nodes":[{{"name":"root","children":[1]}},{{"name":"arm","translation":[0,1,0]}},
 {{"name":"Body","mesh":0,"skin":0}},{{"name":"Rig","children":[0,2]}}],
"skins":[{{"joints":[0,1],"inverseBindMatrices":6}}],
"meshes":[{{"name":"Body","primitives":[{{"attributes":{{"POSITION":0,"NORMAL":1,"TEXCOORD_0":2,"JOINTS_0":3,"WEIGHTS_0":4}},"indices":5,"material":0}}]}}],
"materials":[{{"name":"Skin","pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],
"textures":[{{"source":0}}],
"images":[{{"name":"tex_d","mimeType":"image/png","bufferView":{image}}}],
"animations":[{{"name":"Walk","samplers":[{{"input":7,"output":8,"interpolation":"LINEAR"}}],
 "channels":[{{"sampler":0,"target":{{"node":1,"path":"rotation"}}}}]}}],
"accessors":[
 {{"bufferView":{pos},"componentType":5126,"count":4,"type":"VEC3"}},
 {{"bufferView":{nor},"componentType":5126,"count":4,"type":"VEC3"}},
 {{"bufferView":{uv},"componentType":5126,"count":4,"type":"VEC2"}},
 {{"bufferView":{joints},"componentType":5121,"count":4,"type":"VEC4"}},
 {{"bufferView":{weights},"componentType":5126,"count":4,"type":"VEC4"}},
 {{"bufferView":{idx},"componentType":5123,"count":6,"type":"SCALAR"}},
 {{"bufferView":{ibm},"componentType":5126,"count":2,"type":"MAT4"}},
 {{"bufferView":{times},"componentType":5126,"count":3,"type":"SCALAR"}},
 {{"bufferView":{rots},"componentType":5126,"count":3,"type":"VEC4"}}],
"bufferViews":[{}],
"buffers":[{{"byteLength":{}}}]}}"#,
        views.join(","),
        bin.len()
    );
    let mut json = json.into_bytes();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    while !bin.len().is_multiple_of(4) {
        bin.push(0);
    }
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 8 + bin.len()) as u32).to_le_bytes());
    out.extend((json.len() as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend((bin.len() as u32).to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-4
}

#[test]
fn json_reads_what_gltf_writes() {
    let v = parse_json(br#"{"a":[1,-2.5e1,true,null],"b":"x\"A"}"#).unwrap();
    assert_eq!(
        v.get("a").and_then(|a| a.at(1)).and_then(Json::num),
        Some(-25.0)
    );
    assert_eq!(v.get("a").and_then(|a| a.at(2)), Some(&Json::Bool(true)));
    assert_eq!(v.get("b").and_then(Json::str), Some("x\"A"));
    assert!(parse_json(b"{\"a\":1} x").is_err());
}

#[test]
fn png_filters_decode_and_targa_round_trips() {
    let rgb: Vec<u8> = (0..3 * 3 * 3).map(|i| (i * 37 % 251) as u8).collect();
    for filter in [0, 1, 2] {
        let p = decode_png(&png(3, 3, &rgb, filter)).unwrap();
        assert_eq!((p.width, p.height), (3, 3));
        for (i, px) in p.rgba.as_chunks::<4>().0.iter().enumerate() {
            assert_eq!(
                &px[..3],
                &rgb[i * 3..i * 3 + 3],
                "filter {filter} pixel {i}"
            );
        }
        let tga = texture::decode(&encode_tga(&p)).unwrap().into_top_down();
        assert_eq!(tga.pixels, p.rgba);
    }
    // Runs: a flat picture packs into run packets and decodes the same.
    let flat = Picture {
        width: 300,
        height: 2,
        rgba: [9, 8, 7, 255].repeat(600),
    };
    let tga = encode_tga(&flat);
    assert!(tga.len() < 18 + 100);
    assert_eq!(
        texture::decode(&tga).unwrap().into_top_down().pixels,
        flat.rgba
    );
}

#[test]
fn a_skinned_gltf_comes_back_as_the_client_reads_w3d() {
    let out = convert(&model(), "IDTest", 10.0, 1024).unwrap();
    let names: Vec<&str> = out.files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["IDTest.w3d", "IDTest_D.tga", "IDTest_WLKA.w3d"]);
    let model = read_model_file(&out.files[0].1);
    let tree = &model.hierarchies[0];
    let pivot_names: Vec<&[u8]> = tree.pivots.iter().map(|p| p.name.as_slice()).collect();
    assert_eq!(pivot_names, [&b"RootTransform"[..], b"root", b"arm"]);
    assert_eq!(tree.pivots[1].parent, Some(0));
    assert_eq!(tree.pivots[2].parent, Some(1));
    // glTF's Y up is W3D's Z up, ten units a metre.
    let t = tree.pivots[2].translation;
    assert!(
        close(t[0], 0.0) && close(t[1], 0.0) && close(t[2], 10.0),
        "{t:?}"
    );
    let mesh = &model.meshes[0];
    assert_eq!(mesh.name, b"IDTest.BODY");
    assert!(mesh.is_skin());
    assert_eq!(mesh.influences, [1, 1, 2, 2]);
    assert_eq!(mesh.triangles, [[0, 1, 2], [0, 2, 3]]);
    // Each vertex is in its bone's space: the upper ones sit 1 m below
    // `arm`'s rest origin in the glTF, so at its origin in W3D's z.
    let v = mesh.vertices[2];
    assert!(
        close(v[0], 10.0) && close(v[1], 0.0) && close(v[2], 0.0),
        "{v:?}"
    );
    let n = mesh.normals[0];
    assert!(close(n[1], -1.0), "glTF +Z is W3D -Y: {n:?}");
    assert_eq!(mesh.textures, [b"IDTest_D.tga".to_vec()]);
    // `uv` flips V back, so (0, 0) is the picture's top left.
    assert_eq!(mesh.passes.len(), 1);
    assert_eq!(mesh.passes[0].stages[0].uv(0), [0.0, 0.0]);
    let hlod = &model.hlods[0];
    assert_eq!(hlod.lods[0][0].name, b"IDTest.BODY");
    let tga = texture::decode(&out.files[1].1).unwrap().into_top_down();
    assert_eq!(&tga.pixels[0..4], &[255, 0, 0, 255], "top left red");
    assert_eq!(&tga.pixels[8..12], &[0, 0, 255, 255], "bottom left blue");
    // The animation: frames 0, 1, 2, `arm` turning an eighth then a
    // quarter turn about glTF's Y, which is W3D's Z, as a delta from its
    // base (which has no turn).
    let anims = read_animations(&out.files[2].1);
    let a = &anims[0];
    assert_eq!(a.name, b"IDTest_WLKA");
    assert_eq!(a.hierarchy_name, b"IDTest");
    assert_eq!(a.num_frames, 3);
    let (t, q) = a.sample(2, 2.0);
    assert!(t.iter().all(|c| close(*c, 0.0)), "{t:?}");
    let s = std::f32::consts::FRAC_1_SQRT_2;
    assert!(
        close(q[0], 0.0) && close(q[1], 0.0) && close(q[2].abs(), s) && close(q[3].abs(), s),
        "{q:?}"
    );
    let (_, q1) = a.sample(2, 1.0);
    assert!(
        close(q1[3].abs(), (std::f32::consts::PI / 8.0).cos()),
        "{q1:?}"
    );
    // `root` never moves, so it has no channels and samples the identity.
    assert_eq!(a.sample(1, 1.0), ([0.0; 3], [0.0, 0.0, 0.0, 1.0]));
}

#[test]
fn a_glow_material_gets_an_additive_second_pass() {
    // The same model with an emissive texture and factor on its material.
    let data = model();
    let text = String::from_utf8_lossy(&data);
    assert!(text.contains(r#""name":"Skin","#));
    let glowing = {
        let marker = br#""name":"Skin","pbrMetallicRoughness":{"baseColorTexture":{"index":0}}"#;
        let replacement = br#""name":"Skin","emissiveFactor":[1,1,1],"emissiveTexture":{"index":0},"pbrMetallicRoughness":{"baseColorTexture":{"index":0}}"#;
        let at = data
            .windows(marker.len())
            .position(|w| w == marker)
            .unwrap();
        let mut json_len = u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
        let mut out = data[..at].to_vec();
        out.extend_from_slice(replacement);
        out.extend_from_slice(&data[at + marker.len()..20 + json_len]);
        // Keep the JSON chunk 4-aligned.
        json_len = json_len + replacement.len() - marker.len();
        while !json_len.is_multiple_of(4) {
            out.push(b' ');
            json_len += 1;
        }
        out[12..16].copy_from_slice(&(json_len as u32).to_le_bytes());
        let old_json = u32::from_le_bytes(data[12..16].try_into().unwrap()) as usize;
        out.extend_from_slice(&data[20 + old_json..]);
        let total = out.len() as u32;
        out[8..12].copy_from_slice(&total.to_le_bytes());
        out
    };
    let out = convert(&glowing, "IDTest", 1.0, 1024).unwrap();
    let model = read_model_file(&out.files[0].1);
    let mesh = &model.meshes[0];
    assert_eq!(mesh.passes.len(), 2);
    assert_eq!(mesh.shaders.len(), 2);
    assert_eq!(
        (mesh.shaders[0].src_blend, mesh.shaders[0].dest_blend),
        (1, 0)
    );
    assert_eq!(
        (mesh.shaders[1].src_blend, mesh.shaders[1].dest_blend),
        (1, 1)
    );
    assert_eq!(mesh.shaders[1].depth_mask, 0);
    assert_eq!(mesh.vertex_materials[1].emissive, [255; 3]);
    assert_eq!(mesh.vertex_materials[1].diffuse, [0; 3]);
}

#[test]
fn a_model_without_a_skin_is_refused() {
    let json = br#"{"asset":{"version":"2.0"},"nodes":[]}"#;
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(((12 + 8 + json.len() + 2) as u32).to_le_bytes());
    out.extend(((json.len() + 2) as u32).to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend(b"  ");
    assert!(convert(&out, "IDTest", 1.0, 1024).is_err());
    assert!(convert(&model(), "IDTectonyxLong", 1.0, 1024).is_err());
}
