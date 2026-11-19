//! Not in retail: `glb-to-w3d`, the converter that turns the port's own
//! Blender-made secret unit (a binary glTF 2.0 file) into the W3D files the
//! game draws: a hierarchy, an HLod and its skinned meshes in
//! `<name>.w3d`, one uncompressed animation per action in
//! `<name>_<ANIM>.w3d`, and Targa textures.
//!
//! Its output is committed (`crates/logic/assets/kaiju/`) and is the source
//! of truth: nothing converts at build or run time, so no float behaviour
//! of this tool can reach a game.
//!
//! What it takes from the glTF file: one skin, whose joints become the
//! hierarchy's pivots after a `RootTransform` pivot 0 (each vertex follows
//! the joint of its largest weight, as a W3D skin's vertices each follow one
//! bone); every mesh primitive, one W3D skin mesh each (`HOUSECOLOR`-named
//! meshes keep their name so the client recolours them); each material's
//! base colour texture (opaque first pass) and, with a non-zero emissive
//! factor, its emissive texture as an additive second pass; and each
//! animation, sampled at whole frames of 30 a second. glTF's Y-up axes
//! become W3D's Z-up ones (Blender's own), and lengths are multiplied by
//! the scale.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io;
use std::path::Path;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

// ---------------------------------------------------------------- JSON

/// A JSON value, as much as a glTF file needs.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn at(&self, i: usize) -> Option<&Json> {
        match self {
            Json::Array(items) => items.get(i),
            _ => None,
        }
    }
    pub fn items(&self) -> &[Json] {
        match self {
            Json::Array(items) => items,
            _ => &[],
        }
    }
    pub fn num(&self) -> Option<f64> {
        match self {
            Json::Number(n) => Some(*n),
            _ => None,
        }
    }
    pub fn index(&self) -> Option<usize> {
        self.num().filter(|n| *n >= 0.0).map(|n| n as usize)
    }
    pub fn str(&self) -> Option<&str> {
        match self {
            Json::String(s) => Some(s),
            _ => None,
        }
    }
    fn floats(&self) -> Vec<f64> {
        self.items().iter().filter_map(Json::num).collect()
    }
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }
    fn eat(&mut self, c: u8) -> io::Result<()> {
        self.ws();
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(invalid(format!(
                "JSON: expected '{}' at {}",
                c as char, self.i
            )))
        }
    }
    fn value(&mut self) -> io::Result<Json> {
        self.ws();
        match self.s.get(self.i) {
            Some(b'{') => {
                self.i += 1;
                let mut fields = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(Json::Object(fields));
                }
                loop {
                    self.ws();
                    let Json::String(key) = self.value()? else {
                        return Err(invalid("JSON: an object key is not a string"));
                    };
                    self.eat(b':')?;
                    let v = self.value()?;
                    fields.push((key, v));
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Json::Object(fields));
                        }
                        _ => return Err(invalid("JSON: a bad object")),
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.s.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(Json::Array(items));
                }
                loop {
                    items.push(self.value()?);
                    self.ws();
                    match self.s.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Json::Array(items));
                        }
                        _ => return Err(invalid("JSON: a bad array")),
                    }
                }
            }
            Some(b'"') => {
                self.i += 1;
                let mut out = Vec::new();
                loop {
                    let Some(&c) = self.s.get(self.i) else {
                        return Err(invalid("JSON: an unterminated string"));
                    };
                    self.i += 1;
                    match c {
                        b'"' => break,
                        b'\\' => {
                            let Some(&e) = self.s.get(self.i) else {
                                return Err(invalid("JSON: a bad escape"));
                            };
                            self.i += 1;
                            match e {
                                b'n' => out.push(b'\n'),
                                b't' => out.push(b'\t'),
                                b'r' => out.push(b'\r'),
                                b'b' => out.push(8),
                                b'f' => out.push(12),
                                b'u' => {
                                    let hex = self
                                        .s
                                        .get(self.i..self.i + 4)
                                        .and_then(|h| std::str::from_utf8(h).ok())
                                        .and_then(|h| u32::from_str_radix(h, 16).ok())
                                        .ok_or_else(|| invalid("JSON: a bad \\u escape"))?;
                                    self.i += 4;
                                    let ch = char::from_u32(hex).unwrap_or('?');
                                    let mut buf = [0; 4];
                                    out.extend(ch.encode_utf8(&mut buf).as_bytes());
                                }
                                other => out.push(other),
                            }
                        }
                        other => out.push(other),
                    }
                }
                Ok(Json::String(String::from_utf8_lossy(&out).into_owned()))
            }
            Some(b't') if self.s[self.i..].starts_with(b"true") => {
                self.i += 4;
                Ok(Json::Bool(true))
            }
            Some(b'f') if self.s[self.i..].starts_with(b"false") => {
                self.i += 5;
                Ok(Json::Bool(false))
            }
            Some(b'n') if self.s[self.i..].starts_with(b"null") => {
                self.i += 4;
                Ok(Json::Null)
            }
            Some(_) => {
                let start = self.i;
                while self.i < self.s.len()
                    && matches!(
                        self.s[self.i],
                        b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9'
                    )
                {
                    self.i += 1;
                }
                std::str::from_utf8(&self.s[start..self.i])
                    .ok()
                    .and_then(|t| t.parse().ok())
                    .map(Json::Number)
                    .ok_or_else(|| invalid(format!("JSON: a bad value at {start}")))
            }
            None => Err(invalid("JSON: unexpected end")),
        }
    }
}

pub fn parse_json(text: &[u8]) -> io::Result<Json> {
    let mut p = Parser { s: text, i: 0 };
    let v = p.value()?;
    p.ws();
    if p.i != text.len() {
        return Err(invalid("JSON: trailing data"));
    }
    Ok(v)
}

// ---------------------------------------------------------------- PNG

/// An 8-bit RGBA picture, top row first.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgba: Vec<u8>,
}

/// A non-interlaced 8-bit greyscale, RGB, grey-alpha or RGBA PNG.
pub fn decode_png(data: &[u8]) -> io::Result<Picture> {
    if data.len() < 8 || &data[..8] != b"\x89PNG\r\n\x1a\n" {
        return Err(invalid("not a PNG"));
    }
    let mut pos = 8;
    let (mut width, mut height, mut depth, mut colour, mut interlace) = (0, 0, 0, 0, 0);
    let mut idat = Vec::new();
    while pos + 8 <= data.len() {
        let len = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
        let kind = &data[pos + 4..pos + 8];
        let body = data
            .get(pos + 8..pos + 8 + len)
            .ok_or_else(|| invalid("a truncated PNG chunk"))?;
        match kind {
            b"IHDR" => {
                width = u32::from_be_bytes(body[0..4].try_into().unwrap()) as usize;
                height = u32::from_be_bytes(body[4..8].try_into().unwrap()) as usize;
                depth = body[8];
                colour = body[9];
                interlace = body[12];
            }
            b"IDAT" => idat.extend_from_slice(body),
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + len;
    }
    let channels = match colour {
        0 => 1,
        2 => 3,
        4 => 2,
        6 => 4,
        _ => {
            return Err(invalid(format!(
                "PNG colour type {colour} is not supported"
            )))
        }
    };
    if depth != 8 || interlace != 0 {
        return Err(invalid("only 8-bit non-interlaced PNGs are supported"));
    }
    let stride = width * channels;
    let raw = iron_dunes_formats::inflate::zlib_decode(&idat, (stride + 1) * height)?;
    if raw.len() < (stride + 1) * height {
        return Err(invalid("a short PNG image"));
    }
    let mut pixels = vec![0u8; stride * height];
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let line = &raw[y * (stride + 1) + 1..(y + 1) * (stride + 1)];
        for x in 0..stride {
            let a = if x >= channels {
                pixels[y * stride + x - channels]
            } else {
                0
            };
            let b = if y > 0 {
                pixels[(y - 1) * stride + x]
            } else {
                0
            };
            let c = if y > 0 && x >= channels {
                pixels[(y - 1) * stride + x - channels]
            } else {
                0
            };
            let predictor = match filter {
                0 => 0,
                1 => a,
                2 => b,
                3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
                4 => {
                    let p = i16::from(a) + i16::from(b) - i16::from(c);
                    let (pa, pb, pc) = (
                        (p - i16::from(a)).abs(),
                        (p - i16::from(b)).abs(),
                        (p - i16::from(c)).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
                _ => return Err(invalid("a bad PNG filter")),
            };
            pixels[y * stride + x] = line[x].wrapping_add(predictor);
        }
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for p in pixels.chunks_exact(channels) {
        match channels {
            1 => rgba.extend([p[0], p[0], p[0], 255]),
            2 => rgba.extend([p[0], p[0], p[0], p[1]]),
            3 => rgba.extend([p[0], p[1], p[2], 255]),
            _ => rgba.extend([p[0], p[1], p[2], p[3]]),
        }
    }
    Ok(Picture {
        width,
        height,
        rgba,
    })
}

/// Halved by 2x2 boxes until neither side exceeds `max`.
pub fn shrink(mut p: Picture, max: usize) -> Picture {
    while (p.width > max || p.height > max) && p.width >= 2 && p.height >= 2 {
        let (w, h) = (p.width / 2, p.height / 2);
        let mut out = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let at = |xx: usize, yy: usize| u32::from(p.rgba[(yy * p.width + xx) * 4 + c]);
                    let sum = at(2 * x, 2 * y)
                        + at(2 * x + 1, 2 * y)
                        + at(2 * x, 2 * y + 1)
                        + at(2 * x + 1, 2 * y + 1);
                    out[(y * w + x) * 4 + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
        p = Picture {
            width: w,
            height: h,
            rgba: out,
        };
    }
    p
}

/// A run-length encoded 24-bit Targa, bottom row first (descriptor 0), as
/// `texture::decode_tga` reads.
pub fn encode_tga(p: &Picture) -> Vec<u8> {
    let mut out = vec![0u8; 18];
    out[2] = 10;
    out[12..14].copy_from_slice(&(p.width as u16).to_le_bytes());
    out[14..16].copy_from_slice(&(p.height as u16).to_le_bytes());
    out[16] = 24;
    for y in (0..p.height).rev() {
        let row: Vec<[u8; 3]> = (0..p.width)
            .map(|x| {
                let i = (y * p.width + x) * 4;
                [p.rgba[i + 2], p.rgba[i + 1], p.rgba[i]]
            })
            .collect();
        let mut x = 0;
        while x < row.len() {
            let mut run = 1;
            while x + run < row.len() && run < 128 && row[x + run] == row[x] {
                run += 1;
            }
            if run > 1 {
                out.push(0x80 | (run - 1) as u8);
                out.extend(row[x]);
                x += run;
                continue;
            }
            let start = x;
            let mut n = 0;
            while x < row.len() && n < 128 && !(x + 1 < row.len() && row[x + 1] == row[x]) {
                x += 1;
                n += 1;
            }
            out.push((n - 1) as u8);
            for px in &row[start..start + n] {
                out.extend(px);
            }
        }
    }
    out
}

// ---------------------------------------------------------------- maths

pub type V3 = [f64; 3];
pub type Q = [f64; 4];

fn qmul(a: Q, b: Q) -> Q {
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
        a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}
fn qconj(q: Q) -> Q {
    [-q[0], -q[1], -q[2], q[3]]
}
fn qnorm(q: Q) -> Q {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l == 0.0 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        q.map(|c| c / l)
    }
}
fn qrot(q: Q, v: V3) -> V3 {
    let p = qmul(qmul(q, [v[0], v[1], v[2], 0.0]), qconj(q));
    [p[0], p[1], p[2]]
}
fn slerp(a: Q, mut b: Q, t: f64) -> Q {
    let mut d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if d < 0.0 {
        b = b.map(|c| -c);
        d = -d;
    }
    if d > 0.9995 {
        return qnorm([0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * t));
    }
    let th = d.acos();
    let s = th.sin();
    let (wa, wb) = (((1.0 - t) * th).sin() / s, (t * th).sin() / s);
    qnorm([0, 1, 2, 3].map(|i| a[i] * wa + b[i] * wb))
}

/// glTF's Y-up to W3D's Z-up: (x, y, z) to (x, -z, y), the inverse of the
/// Blender exporter's change (a proper rotation, so quaternions turn
/// likewise).
fn axes(v: V3) -> V3 {
    [v[0], -v[2], v[1]]
}
fn axes_q(q: Q) -> Q {
    [q[0], -q[2], q[1], q[3]]
}

/// A rigid transform: rotation then translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rigid {
    pub t: V3,
    pub q: Q,
}

impl Rigid {
    const ID: Rigid = Rigid {
        t: [0.0; 3],
        q: [0.0, 0.0, 0.0, 1.0],
    };
    fn then(self, child: Rigid) -> Rigid {
        let r = qrot(self.q, child.t);
        Rigid {
            t: [self.t[0] + r[0], self.t[1] + r[1], self.t[2] + r[2]],
            q: qnorm(qmul(self.q, child.q)),
        }
    }
    fn inverse(self) -> Rigid {
        let qi = qconj(self.q);
        let t = qrot(qi, self.t);
        Rigid {
            t: [-t[0], -t[1], -t[2]],
            q: qi,
        }
    }
    fn point(self, p: V3) -> V3 {
        let r = qrot(self.q, p);
        [r[0] + self.t[0], r[1] + self.t[1], r[2] + self.t[2]]
    }
}

// ---------------------------------------------------------------- glTF

struct Gltf {
    json: Json,
    bin: Vec<u8>,
}

impl Gltf {
    fn read(data: &[u8]) -> io::Result<Self> {
        if data.len() < 20 || &data[0..4] != b"glTF" {
            return Err(invalid("not a binary glTF file"));
        }
        let mut pos = 12;
        let mut json = None;
        let mut bin = Vec::new();
        while pos + 8 <= data.len() {
            let len = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap()) as usize;
            let kind = &data[pos + 4..pos + 8];
            let body = data
                .get(pos + 8..pos + 8 + len)
                .ok_or_else(|| invalid("a truncated glTF chunk"))?;
            match kind {
                b"JSON" => json = Some(parse_json(body)?),
                b"BIN\0" => bin = body.to_vec(),
                _ => {}
            }
            pos += 8 + len;
        }
        Ok(Self {
            json: json.ok_or_else(|| invalid("a glTF file without JSON"))?,
            bin,
        })
    }

    fn view(&self, index: usize) -> io::Result<(&[u8], usize)> {
        let view = self
            .json
            .get("bufferViews")
            .and_then(|v| v.at(index))
            .ok_or_else(|| invalid("a missing buffer view"))?;
        let offset = view.get("byteOffset").and_then(Json::index).unwrap_or(0);
        let len = view.get("byteLength").and_then(Json::index).unwrap_or(0);
        let stride = view.get("byteStride").and_then(Json::index).unwrap_or(0);
        let bytes = self
            .bin
            .get(offset..offset + len)
            .ok_or_else(|| invalid("a buffer view past the buffer"))?;
        Ok((bytes, stride))
    }

    /// An accessor's elements as floats (integers as they are, normalized
    /// ones scaled to 0..1).
    fn accessor(&self, index: usize) -> io::Result<Vec<Vec<f64>>> {
        let a = self
            .json
            .get("accessors")
            .and_then(|v| v.at(index))
            .ok_or_else(|| invalid("a missing accessor"))?;
        let count = a.get("count").and_then(Json::index).unwrap_or(0);
        let width = match a.get("type").and_then(Json::str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            other => return Err(invalid(format!("accessor type {other:?}"))),
        };
        let component = a.get("componentType").and_then(Json::index).unwrap_or(0);
        let normalized = matches!(a.get("normalized"), Some(Json::Bool(true)));
        let size = match component {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(invalid(format!("component type {component}"))),
        };
        let view = a
            .get("bufferView")
            .and_then(Json::index)
            .ok_or_else(|| invalid("a sparse or empty accessor"))?;
        let (bytes, stride) = self.view(view)?;
        let offset = a.get("byteOffset").and_then(Json::index).unwrap_or(0);
        let stride = if stride == 0 { size * width } else { stride };
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let mut e = Vec::with_capacity(width);
            for c in 0..width {
                let at = offset + i * stride + c * size;
                let b = bytes
                    .get(at..at + size)
                    .ok_or_else(|| invalid("an accessor past its view"))?;
                let v = match component {
                    5120 => f64::from(b[0] as i8) / if normalized { 127.0 } else { 1.0 },
                    5121 => f64::from(b[0]) / if normalized { 255.0 } else { 1.0 },
                    5122 => {
                        f64::from(i16::from_le_bytes([b[0], b[1]]))
                            / if normalized { 32767.0 } else { 1.0 }
                    }
                    5123 => {
                        f64::from(u16::from_le_bytes([b[0], b[1]]))
                            / if normalized { 65535.0 } else { 1.0 }
                    }
                    5125 => f64::from(u32::from_le_bytes(b.try_into().unwrap())),
                    _ => f64::from(f32::from_le_bytes(b.try_into().unwrap())),
                };
                e.push(v);
            }
            out.push(e);
        }
        Ok(out)
    }

    fn image(&self, index: usize) -> io::Result<(String, Picture)> {
        let img = self
            .json
            .get("images")
            .and_then(|v| v.at(index))
            .ok_or_else(|| invalid("a missing image"))?;
        let name = img
            .get("name")
            .and_then(Json::str)
            .unwrap_or("")
            .to_string();
        let view = img
            .get("bufferView")
            .and_then(Json::index)
            .ok_or_else(|| invalid("an image outside the file"))?;
        Ok((name, decode_png(self.view(view)?.0)?))
    }

    /// The image a material's texture slot (`baseColorTexture` inside
    /// `pbrMetallicRoughness`, or `emissiveTexture`) uses.
    fn texture_image(&self, slot: Option<&Json>) -> Option<usize> {
        let texture = slot?.get("index")?.index()?;
        self.json
            .get("textures")?
            .at(texture)?
            .get("source")?
            .index()
    }
}

// ---------------------------------------------------------------- W3D out

const NAME_LEN: usize = 16;

fn put_name(out: &mut Vec<u8>, name: &str, len: usize) {
    let mut b = name.as_bytes().to_vec();
    b.truncate(len - 1);
    b.resize(len, 0);
    out.extend(b);
}
fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend(v.to_le_bytes());
}
fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend(v.to_le_bytes());
}
fn put_f32(out: &mut Vec<u8>, v: f64) {
    out.extend((v as f32).to_le_bytes());
}
fn put_v3(out: &mut Vec<u8>, v: V3) {
    for c in v {
        put_f32(out, c);
    }
}
/// A chunk: id, size (top bit set when it holds chunks) and data.
fn chunk(id: u32, data: &[u8], sub: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 8);
    put_u32(&mut out, id);
    put_u32(
        &mut out,
        data.len() as u32 | if sub { 0x8000_0000 } else { 0 },
    );
    out.extend(data);
    out
}

/// A `W3dShaderStruct`: depth test less-or-equal, `PRIGRADIENT_MODULATE`,
/// texturing on; opaque (`ONE`, `ZERO`, depth written) or additive (`ONE`,
/// `ONE`, depth kept).
fn shader(additive: bool) -> [u8; 16] {
    let mut s = [0u8; 16];
    s[0] = 3; // DepthCompare PASS_LEQUAL
    s[1] = u8::from(!additive); // DepthMask
    s[3] = u8::from(additive); // DestBlend ONE
    s[5] = 1; // PriGradient MODULATE
    s[7] = 1; // SrcBlend ONE
    s[8] = 1; // Texturing ENABLE
    s
}

/// A `W3dVertexMaterialStruct`: lit white (ambient and diffuse), or for a
/// glow pass emissive white alone.
fn vertex_material(name: &str, glow: bool) -> Vec<u8> {
    let mut info = Vec::new();
    put_u32(&mut info, 0);
    let (amb, dif, emi) = if glow { (0, 0, 255) } else { (255, 255, 0) };
    for c in [amb, dif, 0, emi] {
        info.extend([c, c, c, 0]);
    }
    put_f32(&mut info, 1.0);
    put_f32(&mut info, 1.0);
    put_f32(&mut info, 0.0);
    let mut name_data = name.as_bytes().to_vec();
    name_data.push(0);
    let mut body = chunk(0x2c, &name_data, false);
    body.extend(chunk(0x2d, &info, false));
    chunk(0x2b, &body, true)
}

/// One skin mesh ready to write.
#[derive(Debug, Clone)]
pub struct SkinMesh {
    pub name: String,
    /// Bone-space positions and normals, W3D axes and units.
    pub positions: Vec<V3>,
    pub normals: Vec<V3>,
    pub uvs: Vec<[f64; 2]>,
    pub bones: Vec<u16>,
    pub triangles: Vec<[u32; 3]>,
    /// Model-space (rest pose) positions, for the header's box and sphere
    /// and the triangles' planes.
    pub rest: Vec<V3>,
    pub texture: String,
    /// The additive emissive pass's texture, if any.
    pub glow: Option<String>,
}

fn mesh_chunk(container: &str, m: &SkinMesh) -> Vec<u8> {
    let mut body = Vec::new();
    // W3dMeshHeader3Struct (116 bytes).
    let mut h = Vec::new();
    put_u32(&mut h, 0x0004_0002);
    put_u32(&mut h, 0x0002_0000); // GEOMETRY_TYPE_SKIN
    put_name(&mut h, &m.name, NAME_LEN);
    put_name(&mut h, container, NAME_LEN);
    put_u32(&mut h, m.triangles.len() as u32);
    put_u32(&mut h, m.positions.len() as u32);
    put_u32(&mut h, if m.glow.is_some() { 2 } else { 1 });
    put_u32(&mut h, 0);
    put_u32(&mut h, 0);
    put_u32(&mut h, 0);
    put_u32(&mut h, 0);
    put_u32(&mut h, 3); // VertexChannels: location, normal
    put_u32(&mut h, 1); // FaceChannels: vertex indices
    let mut min = [f64::MAX; 3];
    let mut max = [f64::MIN; 3];
    for p in &m.rest {
        for c in 0..3 {
            min[c] = min[c].min(p[c]);
            max[c] = max[c].max(p[c]);
        }
    }
    if m.rest.is_empty() {
        (min, max) = ([0.0; 3], [0.0; 3]);
    }
    let centre = [0, 1, 2].map(|c| (min[c] + max[c]) / 2.0);
    let radius = m
        .rest
        .iter()
        .map(|p| {
            ((p[0] - centre[0]).powi(2) + (p[1] - centre[1]).powi(2) + (p[2] - centre[2]).powi(2))
                .sqrt()
        })
        .fold(0.0, f64::max);
    put_v3(&mut h, min);
    put_v3(&mut h, max);
    put_v3(&mut h, centre);
    put_f32(&mut h, radius);
    body.extend(chunk(0x1f, &h, false));
    let mut v = Vec::new();
    m.positions.iter().for_each(|p| put_v3(&mut v, *p));
    body.extend(chunk(0x02, &v, false));
    let mut n = Vec::new();
    m.normals.iter().for_each(|p| put_v3(&mut n, *p));
    body.extend(chunk(0x03, &n, false));
    let mut inf = Vec::new();
    for &b in &m.bones {
        put_u16(&mut inf, b);
        inf.extend([0u8; 6]);
    }
    body.extend(chunk(0x0e, &inf, false));
    let mut tris = Vec::new();
    for t in &m.triangles {
        for &i in t {
            put_u32(&mut tris, i);
        }
        put_u32(&mut tris, 13); // SURFACE_TYPE_DEFAULT
        let [a, b, c] = t.map(|i| m.rest[i as usize]);
        let (u, w) = (
            [0, 1, 2].map(|k| b[k] - a[k]),
            [0, 1, 2].map(|k| c[k] - a[k]),
        );
        let mut nn = [
            u[1] * w[2] - u[2] * w[1],
            u[2] * w[0] - u[0] * w[2],
            u[0] * w[1] - u[1] * w[0],
        ];
        let l = (nn[0] * nn[0] + nn[1] * nn[1] + nn[2] * nn[2]).sqrt();
        if l > 0.0 {
            nn = nn.map(|x| x / l);
        }
        put_v3(&mut tris, nn);
        put_f32(&mut tris, nn[0] * a[0] + nn[1] * a[1] + nn[2] * a[2]);
    }
    body.extend(chunk(0x20, &tris, false));
    // Materials.
    let passes = if m.glow.is_some() { 2 } else { 1 };
    let mut info = Vec::new();
    for c in [passes, passes, passes, passes] {
        put_u32(&mut info, c);
    }
    body.extend(chunk(0x28, &info, false));
    let mut shaders = Vec::new();
    shaders.extend(shader(false));
    if m.glow.is_some() {
        shaders.extend(shader(true));
    }
    body.extend(chunk(0x29, &shaders, false));
    let mut vms = vertex_material(&format!("{}_lit", m.name), false);
    if m.glow.is_some() {
        vms.extend(vertex_material(&format!("{}_glow", m.name), true));
    }
    body.extend(chunk(0x2a, &vms, true));
    let mut textures = Vec::new();
    for name in std::iter::once(&m.texture).chain(m.glow.as_ref()) {
        let mut n = name.as_bytes().to_vec();
        n.push(0);
        textures.extend(chunk(0x31, &chunk(0x32, &n, false), true));
    }
    body.extend(chunk(0x30, &textures, true));
    let mut uv = Vec::new();
    for t in &m.uvs {
        // W3D's V runs up from the bottom; glTF's down from the top.
        put_f32(&mut uv, t[0]);
        put_f32(&mut uv, 1.0 - t[1]);
    }
    for pass in 0..passes {
        let id = pass.to_le_bytes();
        let mut p = chunk(0x39, &id, false);
        p.extend(chunk(0x3a, &id, false));
        let mut stage = chunk(0x49, &id, false);
        stage.extend(chunk(0x4a, &uv, false));
        p.extend(chunk(0x48, &stage, true));
        body.extend(chunk(0x38, &p, true));
    }
    chunk(0x0, &body, true)
}

/// A hierarchy pivot.
#[derive(Debug, Clone)]
pub struct Pivot {
    pub name: String,
    pub parent: Option<usize>,
    pub base: Rigid,
}

fn hierarchy_chunk(name: &str, pivots: &[Pivot]) -> Vec<u8> {
    let mut h = Vec::new();
    put_u32(&mut h, 0x0004_0001);
    put_name(&mut h, name, NAME_LEN);
    put_u32(&mut h, pivots.len() as u32);
    put_v3(&mut h, [0.0; 3]);
    let mut body = chunk(0x101, &h, false);
    let mut p = Vec::new();
    for pivot in pivots {
        put_name(&mut p, &pivot.name, NAME_LEN);
        put_u32(&mut p, pivot.parent.map_or(u32::MAX, |i| i as u32));
        put_v3(&mut p, pivot.base.t);
        put_v3(&mut p, [0.0; 3]);
        for c in pivot.base.q {
            put_f32(&mut p, c);
        }
    }
    body.extend(chunk(0x102, &p, false));
    chunk(0x100, &body, true)
}

fn hlod_chunk(name: &str, container: &str, meshes: &[SkinMesh]) -> Vec<u8> {
    let mut h = Vec::new();
    put_u32(&mut h, 0x0001_0000);
    put_u32(&mut h, 1);
    put_name(&mut h, name, NAME_LEN);
    put_name(&mut h, name, NAME_LEN);
    let mut body = chunk(0x701, &h, false);
    let mut arr = Vec::new();
    let mut ah = Vec::new();
    put_u32(&mut ah, meshes.len() as u32);
    put_f32(&mut ah, 0.0);
    arr.extend(chunk(0x703, &ah, false));
    for m in meshes {
        let mut s = Vec::new();
        put_u32(&mut s, 0);
        put_name(&mut s, &format!("{container}.{}", m.name), NAME_LEN * 2);
        arr.extend(chunk(0x704, &s, false));
    }
    body.extend(chunk(0x702, &arr, true));
    chunk(0x700, &body, true)
}

/// One animation: each pivot's translation and rotation relative to its
/// base, per frame (pivot 0 has none).
#[derive(Debug, Clone)]
pub struct Animation {
    pub name: String,
    pub frames: usize,
    /// `deltas[pivot][frame]`.
    pub deltas: Vec<Vec<Rigid>>,
}

fn animation_chunk(hierarchy: &str, a: &Animation) -> Vec<u8> {
    let mut h = Vec::new();
    put_u32(&mut h, 0x0004_0001);
    put_name(&mut h, &a.name, NAME_LEN);
    put_name(&mut h, hierarchy, NAME_LEN);
    put_u32(&mut h, a.frames as u32);
    put_u32(&mut h, 30);
    let mut body = chunk(0x201, &h, false);
    let last = (a.frames - 1) as u16;
    for (pivot, frames) in a.deltas.iter().enumerate().skip(1) {
        let moves = frames.iter().any(|d| d.t.iter().any(|c| c.abs() > 1e-6));
        let turns = frames.iter().any(|d| d.q[3].abs() < 1.0 - 1e-9);
        let header = |kind: u16, len: u16| {
            let mut c = Vec::new();
            put_u16(&mut c, 0);
            put_u16(&mut c, last);
            put_u16(&mut c, len);
            put_u16(&mut c, kind);
            put_u16(&mut c, pivot as u16);
            put_u16(&mut c, 0);
            c
        };
        if moves {
            for axis in 0..3 {
                let mut c = header(axis as u16, 1);
                for d in frames {
                    put_f32(&mut c, d.t[axis]);
                }
                body.extend(chunk(0x202, &c, false));
            }
        }
        if turns {
            let mut c = header(6, 4);
            let mut prev: Option<Q> = None;
            for d in frames {
                // Keep neighbouring frames in one hemisphere.
                let mut q = d.q;
                if let Some(p) = prev {
                    if p[0] * q[0] + p[1] * q[1] + p[2] * q[2] + p[3] * q[3] < 0.0 {
                        q = q.map(|x| -x);
                    }
                }
                prev = Some(q);
                for v in q {
                    put_f32(&mut c, v);
                }
            }
            body.extend(chunk(0x202, &c, false));
        }
    }
    chunk(0x200, &body, true)
}

// ---------------------------------------------------------------- convert

/// The textures made so far, by image and kind (plain or house colour).
struct Textures<'g> {
    g: &'g Gltf,
    name: &'g str,
    max: usize,
    made: HashMap<(usize, bool), String>,
    files: Vec<(String, Vec<u8>)>,
}

impl Textures<'_> {
    fn get(
        &mut self,
        image: usize,
        house: bool,
        div: usize,
        report: &mut String,
    ) -> io::Result<String> {
        if let Some(n) = self.made.get(&(image, house)) {
            return Ok(n.clone());
        }
        let (img_name, picture) = self.g.image(image)?;
        let file = texture_name(self.name, &img_name, image, if house { "H" } else { "" });
        let mut picture = shrink(picture, (self.max / div).max(1));
        if house {
            // House colour multiplies the texture: its brightness alone,
            // lifted.
            for px in picture.rgba.as_chunks_mut::<4>().0 {
                let l =
                    0.299 * f64::from(px[0]) + 0.587 * f64::from(px[1]) + 0.114 * f64::from(px[2]);
                let v = (64.0 + l * 0.85).min(255.0) as u8;
                px[0] = v;
                px[1] = v;
                px[2] = v;
            }
        }
        self.files.push((file.clone(), encode_tga(&picture)));
        writeln!(
            report,
            "texture\t{file}\t{}x{}",
            picture.width, picture.height
        )
        .unwrap();
        self.made.insert((image, house), file.clone());
        Ok(file)
    }
}

/// What the converter makes: file names to bytes, and a report.
pub struct Converted {
    pub files: Vec<(String, Vec<u8>)>,
    pub report: String,
    pub pivots: Vec<Pivot>,
    pub meshes: Vec<SkinMesh>,
    pub animations: Vec<Animation>,
}

/// A sampler's keys, values and interpolation.
type Track = (Vec<f64>, Vec<Vec<f64>>, String);

/// Actions split in two, at a frame (of 30 a second, from the first
/// key), the first part's suffix: the breath's wind-up, its jaw opening
/// by frame 24, is its own animation (`PREATTACK_A`, 800 ms), so the
/// beam (`FIRING_A`) comes out of an open mouth.
pub const SPLITS: &[(&str, usize, &str)] = &[("Attack_Breath", 24, "CHGA")];

/// The W3D animation suffix for a Blender action.
pub fn animation_suffix(action: &str) -> String {
    match action {
        "Idle" => "IDLA".into(),
        "Walk" => "WLKA".into(),
        "Attack_Breath" => "ATKA".into(),
        "Attack_Stomp" => "ATKB".into(),
        "Die" => "DIEA".into(),
        other => other
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(4)
            .collect::<String>()
            .to_ascii_uppercase(),
    }
}

fn texture_name(name: &str, image: &str, index: usize, suffix: &str) -> String {
    let tag = image
        .rsplit('_')
        .next()
        .filter(|t| !t.is_empty() && *t != image)
        .map_or_else(|| index.to_string(), str::to_ascii_uppercase);
    format!("{name}_{tag}{suffix}.tga")
}

/// Convert a binary glTF file. `name` is the hierarchy, HLod and container
/// name (at most 10 characters, so `<name>_XXXX` fits a W3D name);
/// `scale` multiplies every length; textures are halved until no side
/// exceeds `max_texture`.
pub fn convert(data: &[u8], name: &str, scale: f64, max_texture: usize) -> io::Result<Converted> {
    if name.len() > 10 || name.is_empty() {
        return Err(invalid("the name must be 1 to 10 characters"));
    }
    let g = Gltf::read(data)?;
    let nodes = g.json.get("nodes").map(Json::items).unwrap_or(&[]);
    let skin = g
        .json
        .get("skins")
        .and_then(|s| s.at(0))
        .ok_or_else(|| invalid("the model has no skin"))?;
    let joints: Vec<usize> = skin
        .get("joints")
        .map(Json::items)
        .unwrap_or(&[])
        .iter()
        .filter_map(Json::index)
        .collect();
    let ibm = match skin.get("inverseBindMatrices").and_then(Json::index) {
        Some(a) => g.accessor(a)?,
        None => vec![
            {
                let mut m = vec![0.0; 16];
                for i in 0..4 {
                    m[i * 5] = 1.0;
                }
                m
            };
            joints.len()
        ],
    };
    let mut parent_of = vec![None; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for c in n.get("children").map(Json::items).unwrap_or(&[]) {
            if let Some(c) = c.index() {
                parent_of[c] = Some(i);
            }
        }
    }
    let local = |i: usize| -> Rigid {
        let n = &nodes[i];
        let t = n.get("translation").map(Json::floats).unwrap_or_default();
        let r = n.get("rotation").map(Json::floats).unwrap_or_default();
        let t = if t.len() == 3 {
            [t[0], t[1], t[2]]
        } else {
            [0.0; 3]
        };
        let q = if r.len() == 4 {
            [r[0], r[1], r[2], r[3]]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let t = axes(t).map(|c| c * scale);
        Rigid {
            t,
            q: qnorm(axes_q(q)),
        }
    };
    // Pivots: RootTransform, then the joints, parents first.
    let joint_slot: HashMap<usize, usize> =
        joints.iter().enumerate().map(|(s, &n)| (n, s)).collect();
    let joint_parent = |n: usize| -> Option<usize> {
        let mut p = parent_of[n];
        while let Some(pp) = p {
            if joint_slot.contains_key(&pp) {
                return Some(pp);
            }
            p = parent_of[pp];
        }
        None
    };
    let mut order: Vec<usize> = Vec::new();
    let mut placed = vec![false; nodes.len()];
    while order.len() < joints.len() {
        let before = order.len();
        for &j in &joints {
            if !placed[j] && joint_parent(j).is_none_or(|p| placed[p]) {
                placed[j] = true;
                order.push(j);
            }
        }
        if order.len() == before {
            return Err(invalid("the skin's joints form a loop"));
        }
    }
    let mut pivot_of = HashMap::new();
    let mut pivots = vec![Pivot {
        name: "RootTransform".into(),
        parent: None,
        base: Rigid::ID,
    }];
    for &j in &order {
        // A joint under non-joint nodes takes their transforms into its base.
        let mut base = local(j);
        let mut p = parent_of[j];
        while let Some(pp) = p {
            if joint_slot.contains_key(&pp) {
                break;
            }
            base = local(pp).then(base);
            p = parent_of[pp];
        }
        let parent = joint_parent(j).map(|p| pivot_of[&p]).unwrap_or(0);
        let name = nodes[j]
            .get("name")
            .and_then(Json::str)
            .unwrap_or("bone")
            .to_string();
        pivot_of.insert(j, pivots.len());
        pivots.push(Pivot {
            name,
            parent: Some(parent),
            base,
        });
    }
    let mut world = Vec::with_capacity(pivots.len());
    for p in &pivots {
        let w = match p.parent {
            Some(parent) => world[parent],
            None => Rigid::ID,
        };
        world.push(w.then(p.base));
    }
    let mut report = String::new();
    // Bind check: the rest pose against the inverse bind matrices.
    let mut worst = 0.0f64;
    for (slot, &j) in joints.iter().enumerate() {
        let m = &ibm[slot];
        let w = world[pivot_of[&j]];
        // The joint's rest origin through its inverse bind matrix lands at 0.
        let o = {
            let origin = [w.t[0] / scale, w.t[2] / scale, -w.t[1] / scale];
            [0, 1, 2]
                .map(|r| m[r] * origin[0] + m[4 + r] * origin[1] + m[8 + r] * origin[2] + m[12 + r])
        };
        worst = worst.max((o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt());
    }
    writeln!(report, "pivots\t{}", pivots.len()).unwrap();
    writeln!(report, "bind offset\t{worst:.6}").unwrap();
    // Textures.
    let materials = g.json.get("materials").map(Json::items).unwrap_or(&[]);
    let mut textures = Textures {
        g: &g,
        name,
        max: max_texture,
        made: HashMap::new(),
        files: Vec::new(),
    };
    // Meshes.
    let mut meshes = Vec::new();
    let skinned_nodes: Vec<usize> = (0..nodes.len())
        .filter(|&i| nodes[i].get("mesh").is_some() && nodes[i].get("skin").is_some())
        .collect();
    let gl_meshes = g.json.get("meshes").map(Json::items).unwrap_or(&[]);
    for &node in &skinned_nodes {
        let Some(mesh) = nodes[node]
            .get("mesh")
            .and_then(Json::index)
            .and_then(|m| gl_meshes.get(m))
        else {
            continue;
        };
        let mesh_name = mesh
            .get("name")
            .and_then(Json::str)
            .unwrap_or("MESH")
            .to_ascii_uppercase();
        let prims = mesh.get("primitives").map(Json::items).unwrap_or(&[]);
        for (pi, prim) in prims.iter().enumerate() {
            let attrs = prim
                .get("attributes")
                .ok_or_else(|| invalid("a primitive without attributes"))?;
            let read = |key: &str| -> io::Result<Vec<Vec<f64>>> {
                match attrs.get(key).and_then(Json::index) {
                    Some(a) => g.accessor(a),
                    None => Ok(Vec::new()),
                }
            };
            let pos = read("POSITION")?;
            let nor = read("NORMAL")?;
            let uv = read("TEXCOORD_0")?;
            let jo = read("JOINTS_0")?;
            let we = read("WEIGHTS_0")?;
            let indices: Vec<u32> = match prim.get("indices").and_then(Json::index) {
                Some(a) => g.accessor(a)?.iter().map(|e| e[0] as u32).collect(),
                None => (0..pos.len() as u32).collect(),
            };
            let material = prim
                .get("material")
                .and_then(Json::index)
                .and_then(|m| materials.get(m));
            let house = mesh_name.starts_with("HOUSECOLOR")
                || material
                    .and_then(|m| m.get("name"))
                    .and_then(Json::str)
                    .is_some_and(|n| n.to_ascii_uppercase().starts_with("HOUSECOLOR"));
            let base_image = material
                .and_then(|m| m.get("pbrMetallicRoughness"))
                .and_then(|p| g.texture_image(p.get("baseColorTexture")));
            let emissive_on = material
                .and_then(|m| m.get("emissiveFactor"))
                .map(Json::floats)
                .is_some_and(|f| f.iter().any(|&c| c > 0.0));
            let glow_image = material
                .filter(|_| emissive_on && !house)
                .and_then(|m| g.texture_image(m.get("emissiveTexture")));
            let texture = match base_image {
                Some(i) => textures.get(i, house, if house { 4 } else { 1 }, &mut report)?,
                None => {
                    return Err(invalid(format!(
                        "{mesh_name}: a primitive without a base colour texture"
                    )))
                }
            };
            let glow = glow_image
                .map(|i| textures.get(i, false, 2, &mut report))
                .transpose()?;
            let mut m = SkinMesh {
                name: if house {
                    if prims.len() > 1 {
                        format!("HOUSECOLOR{pi}")
                    } else {
                        "HOUSECOLOR".into()
                    }
                } else if prims.len() > 1 {
                    let tag = material
                        .and_then(|m| m.get("name"))
                        .and_then(Json::str)
                        .map(|n| n.rsplit('_').next().unwrap_or(n).to_ascii_uppercase())
                        .unwrap_or_else(|| pi.to_string());
                    tag.chars().take(15).collect()
                } else {
                    mesh_name.chars().take(15).collect()
                },
                positions: Vec::new(),
                normals: Vec::new(),
                uvs: Vec::new(),
                bones: Vec::new(),
                triangles: Vec::new(),
                rest: Vec::new(),
                texture,
                glow,
            };
            for v in 0..pos.len() {
                // The joint of the largest weight.
                let slot = (0..jo.get(v).map_or(0, Vec::len))
                    .max_by(|&a, &b| {
                        we[v][a]
                            .partial_cmp(&we[v][b])
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map_or(0, |k| jo[v][k] as usize);
                let ib = &ibm[slot.min(ibm.len() - 1)];
                let p = &pos[v];
                let bp = [0, 1, 2]
                    .map(|r| ib[r] * p[0] + ib[4 + r] * p[1] + ib[8 + r] * p[2] + ib[12 + r]);
                let n = nor.get(v).map_or([0.0, 1.0, 0.0], |n| [n[0], n[1], n[2]]);
                let bn = [0, 1, 2].map(|r| ib[r] * n[0] + ib[4 + r] * n[1] + ib[8 + r] * n[2]);
                let l = (bn[0] * bn[0] + bn[1] * bn[1] + bn[2] * bn[2])
                    .sqrt()
                    .max(1e-12);
                let pivot = pivot_of[&joints[slot]];
                let local_p = axes(bp).map(|c| c * scale);
                m.positions.push(local_p);
                m.normals.push(axes(bn.map(|c| c / l)));
                m.uvs.push(uv.get(v).map_or([0.0, 0.0], |t| [t[0], t[1]]));
                m.bones.push(pivot as u16);
                m.rest.push(world[pivot].point(local_p));
            }
            for t in indices.as_chunks::<3>().0 {
                m.triangles.push([t[0], t[1], t[2]]);
            }
            writeln!(
                report,
                "mesh\t{}\t{} vertices\t{} triangles\t{}{}",
                m.name,
                m.positions.len(),
                m.triangles.len(),
                m.texture,
                m.glow
                    .as_ref()
                    .map(|g| format!(" + glow {g}"))
                    .unwrap_or_default()
            )
            .unwrap();
            meshes.push(m);
        }
    }
    if meshes.is_empty() {
        return Err(invalid("the model has no skinned mesh"));
    }
    // Animations.
    let mut animations = Vec::new();
    for a in g.json.get("animations").map(Json::items).unwrap_or(&[]) {
        let action = a.get("name").and_then(Json::str).unwrap_or("Anim");
        let samplers = a.get("samplers").map(Json::items).unwrap_or(&[]);
        let mut tracks: HashMap<(usize, String), Track> = HashMap::new();
        let (mut start, mut end) = (f64::MAX, 0.0f64);
        for c in a.get("channels").map(Json::items).unwrap_or(&[]) {
            let Some(target) = c.get("target") else {
                continue;
            };
            let (Some(node), Some(path)) = (
                target.get("node").and_then(Json::index),
                target.get("path").and_then(Json::str),
            ) else {
                continue;
            };
            let Some(s) = c
                .get("sampler")
                .and_then(Json::index)
                .and_then(|s| samplers.get(s))
            else {
                continue;
            };
            let (Some(input), Some(output)) = (
                s.get("input").and_then(Json::index),
                s.get("output").and_then(Json::index),
            ) else {
                continue;
            };
            let times: Vec<f64> = g.accessor(input)?.into_iter().map(|e| e[0]).collect();
            end = end.max(times.last().copied().unwrap_or(0.0));
            start = start.min(times.first().copied().unwrap_or(0.0));
            let values = g.accessor(output)?;
            let interp = s
                .get("interpolation")
                .and_then(Json::str)
                .unwrap_or("LINEAR")
                .to_string();
            tracks.insert((node, path.to_string()), (times, values, interp));
        }
        let start = if start > end { 0.0 } else { start };
        let frames = ((end - start) * 30.0).round() as usize + 1;
        let sample = |node: usize, path: &str, time: f64| -> Option<Vec<f64>> {
            let (times, values, interp) = tracks.get(&(node, path.to_string()))?;
            if times.is_empty() {
                return None;
            }
            let k = times.partition_point(|&t| t <= time + 1e-9);
            if k == 0 {
                return Some(values[0].clone());
            }
            if k >= times.len() || interp == "STEP" {
                return Some(values[k - 1].clone());
            }
            let (t0, t1) = (times[k - 1], times[k]);
            let u = if t1 > t0 {
                (time - t0) / (t1 - t0)
            } else {
                0.0
            };
            let (a, b) = (&values[k - 1], &values[k]);
            Some(if path == "rotation" {
                slerp([a[0], a[1], a[2], a[3]], [b[0], b[1], b[2], b[3]], u).to_vec()
            } else {
                a.iter().zip(b).map(|(x, y)| x + (y - x) * u).collect()
            })
        };
        let mut deltas = vec![vec![Rigid::ID; frames]; pivots.len()];
        for &j in &order {
            let pivot = pivot_of[&j];
            let base = pivots[pivot].base;
            for (f, slot) in deltas[pivot].iter_mut().enumerate() {
                let time = start + f as f64 / 30.0;
                let mut l = local(j);
                if let Some(t) = sample(j, "translation", time) {
                    l.t = axes([t[0], t[1], t[2]]).map(|c| c * scale);
                }
                if let Some(r) = sample(j, "rotation", time) {
                    l.q = qnorm(axes_q([r[0], r[1], r[2], r[3]]));
                }
                // Non-joint parents between joints stay at rest.
                let mut full = l;
                let mut p = parent_of[j];
                while let Some(pp) = p {
                    if joint_slot.contains_key(&pp) {
                        break;
                    }
                    full = local(pp).then(full);
                    p = parent_of[pp];
                }
                *slot = base.inverse().then(full);
            }
        }
        let anim_name = format!("{name}_{}", animation_suffix(action));
        // An action with a wind-up becomes the wind-up (its first frames,
        // to the split) and the rest, both holding the split frame.
        let mut frames = frames;
        if let Some(&(_, split, suffix)) = SPLITS
            .iter()
            .find(|(a, s, _)| *a == action && *s + 1 < frames)
        {
            let head_name = format!("{name}_{suffix}");
            let head: Vec<Vec<Rigid>> = deltas.iter().map(|d| d[..=split].to_vec()).collect();
            writeln!(
                report,
                "animation\t{head_name}\t{action} 0-{split}\t{} frames",
                split + 1
            )
            .unwrap();
            animations.push(Animation {
                name: head_name,
                frames: split + 1,
                deltas: head,
            });
            for d in &mut deltas {
                d.drain(..split);
            }
            frames -= split;
        }
        writeln!(report, "animation\t{anim_name}\t{action}\t{frames} frames").unwrap();
        animations.push(Animation {
            name: anim_name,
            frames,
            deltas,
        });
    }
    // Files.
    let mut files = textures.files;
    let mut model = hierarchy_chunk(name, &pivots);
    for m in &meshes {
        model.extend(mesh_chunk(name, m));
    }
    model.extend(hlod_chunk(name, name, &meshes));
    files.insert(0, (format!("{name}.w3d"), model));
    for a in &animations {
        files.push((format!("{}.w3d", a.name), animation_chunk(name, a)));
    }
    Ok(Converted {
        files,
        report,
        pivots,
        meshes,
        animations,
    })
}

/// `glb-to-w3d <in.glb> <out dir> [name] [scale] [max texture]`.
pub fn run(
    input: &Path,
    out: &Path,
    name: &str,
    scale: f64,
    max_texture: usize,
) -> io::Result<String> {
    let data = std::fs::read(input)?;
    let converted = convert(&data, name, scale, max_texture)?;
    std::fs::create_dir_all(out)?;
    let mut report = converted.report;
    let mut total = 0;
    for (file, bytes) in &converted.files {
        std::fs::write(out.join(file), bytes)?;
        total += bytes.len();
        writeln!(report, "wrote\t{file}\t{} bytes", bytes.len()).unwrap();
    }
    writeln!(report, "total\t{total} bytes").unwrap();
    Ok(report)
}
