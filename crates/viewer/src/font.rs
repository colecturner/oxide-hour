//! The HUD's proportional font: a TrueType font of the user's system (the
//! one fontconfig matches for Arial, the face the game's `Language.ini`
//! asks for), rasterised once into an atlas at a few pixel sizes. No font
//! ships with the port; without fontconfig or a match the HUD keeps its
//! built-in 5x7 capitals.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::collections::HashMap;
use std::process::Command;
use std::sync::OnceLock;

/// The HUD texture id the atlas goes to.
pub const FONT_TEXTURE: u32 = 0xFFFF_0001;

/// The sizes rasterised, in pixels per em. 16 is a 12 point font's
/// (`FontCharsClass`'s `-MulDiv(point size, 96, 72)` pixel height).
const SIZES: [f32; 9] = [9.0, 11.0, 13.0, 15.0, 16.0, 18.0, 22.0, 28.0, 36.0];

const ATLAS_WIDTH: u32 = 1024;

/// One glyph at one size.
#[derive(Debug, Clone, Copy)]
pub struct Glyph {
    /// Its pixels in the atlas.
    pub rect: [u32; 4],
    /// Its box from the pen on the baseline.
    pub offset: [f32; 2],
    pub advance: f32,
}

/// The glyphs of one size.
#[derive(Debug, Default)]
pub struct Face {
    /// Its pixels per em.
    pub em: f32,
    /// The ascent above the baseline, whole pixels as GDI gives it.
    pub ascent: f32,
    /// The capital height, from the baseline up.
    pub cap: f32,
    pub glyphs: HashMap<char, Glyph>,
    /// Kerning by pair.
    pub kerning: HashMap<(char, char), f32>,
}

/// The atlas: its pixels (white, alpha the coverage) and each size.
#[derive(Debug, Default)]
pub struct Atlas {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub faces: Vec<Face>,
}

impl Atlas {
    /// The face whose capitals are nearest `cap` pixels, and the scale
    /// from it to that height.
    pub fn face_for(&self, cap: f32) -> Option<(&Face, f32)> {
        let face = self.faces.iter().min_by(|a, b| {
            (a.cap - cap)
                .abs()
                .partial_cmp(&(b.cap - cap).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })?;
        Some((face, cap / face.cap.max(1.0)))
    }

    /// The face rasterised at `em` pixels per em, if one is.
    pub fn face_at(&self, em: f32) -> Option<&Face> {
        self.faces.iter().find(|f| f.em == em)
    }

    /// The width of `text` set with capitals `cap` pixels high.
    pub fn width(&self, text: &str, cap: f32) -> f32 {
        let Some((face, s)) = self.face_for(cap) else {
            return 0.0;
        };
        let mut w = 0.0;
        let mut last = None;
        for c in text.chars() {
            if let Some(p) = last {
                w += face.kerning.get(&(p, c)).copied().unwrap_or(0.0);
            }
            w += face
                .glyphs
                .get(&c)
                .or(face.glyphs.get(&'?'))
                .map_or(0.0, |g| g.advance);
            last = Some(c);
        }
        w * s
    }
}

/// The characters set: printable ASCII and Latin-1.
fn charset() -> impl Iterator<Item = char> {
    (32u32..127).chain(160..256).filter_map(char::from_u32)
}

/// `fc-match`'s file for the family.
fn system_font(family: &str) -> Option<String> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", family])
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    (!path.is_empty()).then_some(path)
}

fn build(path: String, bytes: Vec<u8>) -> Option<Atlas> {
    let font = FontVec::try_from_vec(bytes).ok()?;
    let mut atlas = Atlas {
        path,
        width: ATLAS_WIDTH,
        ..Atlas::default()
    };
    // Rows of glyph cells, packed left to right.
    let mut cells: Vec<(u32, u32, Vec<f32>, u32, u32)> = Vec::new();
    let (mut x, mut y, mut row) = (1u32, 1u32, 0u32);
    for px in SIZES {
        let scaled = font.as_scaled(PxScale::from(px));
        let mut face = Face {
            em: px,
            ascent: scaled.ascent().round(),
            ..Face::default()
        };
        let h = font.glyph_id('H').with_scale(PxScale::from(px));
        face.cap = font
            .outline_glyph(h)
            .map_or(px * 0.716, |o| -o.px_bounds().min.y);
        let chars: Vec<char> = charset().collect();
        for &c in &chars {
            let id = font.glyph_id(c);
            let advance = scaled.h_advance(id);
            let mut glyph = Glyph {
                rect: [0; 4],
                offset: [0.0; 2],
                advance,
            };
            if let Some(outline) = font.outline_glyph(id.with_scale(PxScale::from(px))) {
                let b = outline.px_bounds();
                let (w, h) = (b.width().ceil() as u32, b.height().ceil() as u32);
                if x + w + 1 > ATLAS_WIDTH {
                    x = 1;
                    y += row + 1;
                    row = 0;
                }
                let mut coverage = vec![0.0; (w * h) as usize];
                outline.draw(|gx, gy, c| {
                    if gx < w && gy < h {
                        coverage[(gy * w + gx) as usize] = c;
                    }
                });
                glyph.rect = [x, y, w, h];
                glyph.offset = [b.min.x, b.min.y];
                cells.push((x, y, coverage, w, h));
                x += w + 1;
                row = row.max(h);
            }
            face.glyphs.insert(c, glyph);
        }
        for &a in &chars {
            for &b in &chars {
                let k = scaled.kern(font.glyph_id(a), font.glyph_id(b));
                if k != 0.0 {
                    face.kerning.insert((a, b), k);
                }
            }
        }
        atlas.faces.push(face);
    }
    atlas.height = (y + row + 1).next_power_of_two();
    atlas.rgba = vec![0; (atlas.width * atlas.height * 4) as usize];
    for (cx, cy, coverage, w, h) in cells {
        for gy in 0..h {
            for gx in 0..w {
                let i = (((cy + gy) * atlas.width + cx + gx) * 4) as usize;
                let a = (coverage[(gy * w + gx) as usize].clamp(0.0, 1.0) * 255.0) as u8;
                atlas.rgba[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
            }
        }
    }
    Some(atlas)
}

/// The atlas, made at first use; `None` without a system font.
pub fn atlas() -> Option<&'static Atlas> {
    static ATLAS: OnceLock<Option<Atlas>> = OnceLock::new();
    ATLAS
        .get_or_init(|| {
            if std::env::var_os("IRON_DUNES_BITMAP_FONT").is_some() {
                return None;
            }
            let path = system_font("Arial").or_else(|| system_font("sans-serif"))?;
            let bytes = std::fs::read(&path).ok()?;
            let atlas = build(path, bytes);
            if let Some(a) = &atlas {
                eprintln!("font: {} ({}x{} atlas)", a.path, a.width, a.height);
            }
            atlas
        })
        .as_ref()
}
