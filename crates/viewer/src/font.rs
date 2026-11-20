//! The HUD's proportional font: a TrueType font of the user's system (the
//! one fontconfig matches for Arial, the face the game's `Language.ini`
//! asks for), rasterised once into an atlas at a few pixel sizes. No font
//! ships with the port; without fontconfig or a match the HUD keeps its
//! built-in 5x7 capitals.

use ab_glyph::{Font, FontVec, PxScale, ScaleFont};
use std::collections::HashMap;
#[cfg(not(windows))]
use std::process::Command;
use std::sync::OnceLock;

/// The HUD texture id the atlas goes to.
pub const FONT_TEXTURE: u32 = 0xFFFF_0001;

/// The sizes rasterised, in whole pixels per em: retail sets each font
/// at its own size (`FontCharsClass::Create_GDI_Font`), never scaled.
const SIZES: std::ops::RangeInclusive<u32> = 8..=40;

/// Arial's `gasp` table, which GDI's `ANTIALIASED_QUALITY` follows: from 9
/// to 16 pixels per em the glyphs are drawn without grey levels.
fn monochrome(px: u32) -> bool {
    (9..=16).contains(&px)
}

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
    /// Its size in pixels per em.
    pub px: u32,
    /// The same, as a real.
    pub em: f32,
    /// The ascent above the baseline, whole pixels as GDI gives it.
    pub ascent: f32,
    /// The capital height, from the baseline up.
    pub cap: f32,
    /// The cell's height, ascent and descent in whole pixels (GDI's
    /// `tmHeight`).
    pub height: f32,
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
    /// The font's average character width in ems (its `OS/2` table's
    /// `xAvgCharWidth`, which GDI reports as `tmAveCharWidth`).
    pub average_width: f32,
}

impl Atlas {
    /// The face whose capitals are nearest `cap` pixels, set at its own
    /// size (a scale of 1) so each texel lands on one pixel.
    pub fn face_for(&self, cap: f32) -> Option<(&Face, f32)> {
        let face = self.faces.iter().min_by(|a, b| {
            (a.cap - cap)
                .abs()
                .partial_cmp(&(b.cap - cap).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })?;
        Some((face, 1.0))
    }

    /// The face rasterised at `em` pixels per em, if one is.
    pub fn face_at(&self, em: f32) -> Option<&Face> {
        self.faces.iter().find(|f| f.em == em)
    }

    /// The width of `text` set with capitals `cap` pixels high.
    /// `Create_GDI_Font`'s horizontal scale for the "Generals" font: Arial
    /// asked for characters 0.4 of the em wide on average (`lfWidth`), so
    /// GDI narrows the glyphs by that over the font's own average.
    pub fn generals_squeeze(&self) -> f32 {
        if self.average_width > 0.0 {
            (0.4 / self.average_width).min(1.0)
        } else {
            1.0
        }
    }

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

/// `HudFrame::text`'s scale for a font of `points` (`Create_GDI_Font`:
/// `-MulDiv(points, 96, 72)` pixels per em), so the text takes that size's
/// face; without the atlas, a 7-pixel capital per 7 pixels.
pub fn point_scale(points: u32) -> f32 {
    let em = (points * 96 + 36) / 72;
    atlas()
        .and_then(|a| a.faces.iter().find(|f| f.px == em))
        .map_or(em as f32 * 0.716, |f| f.cap)
        / 7.0
}

/// [`point_scale`] for an in-game font of `points` that retail sizes with
/// `GlobalLanguage::adjustFontSize` (`Language.ini`'s
/// `ResolutionFontAdjustment`, 0.7) on a screen `width` pixels wide.
pub fn adjusted_point_scale(points: u32, width: f32) -> f32 {
    let language = oxide_hour_data::language::GlobalLanguage::default();
    let points = language.adjust_font_size(points as i32, width as i32);
    point_scale(points.max(1) as u32)
}

/// The characters set: printable ASCII and Latin-1.
fn charset() -> impl Iterator<Item = char> {
    (32u32..127).chain(160..256).filter_map(char::from_u32)
}

/// Windows has no `fc-match`; Arial ships in `%WINDIR%\Fonts`.
#[cfg(windows)]
fn system_font(family: &str) -> Option<String> {
    let file = match family {
        "Arial" => "arial.ttf",
        "Arial:bold" => "arialbd.ttf",
        "Times New Roman" => "times.ttf",
        _ => "segoeui.ttf",
    };
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let path = std::path::Path::new(&windir).join("Fonts").join(file);
    path.is_file().then(|| path.to_string_lossy().into_owned())
}

/// `fc-match`'s file for the family.
#[cfg(not(windows))]
fn system_font(family: &str) -> Option<String> {
    let out = Command::new("fc-match")
        .args(["-f", "%{file}", family])
        .output()
        .ok()?;
    let path = String::from_utf8(out.stdout).ok()?;
    (!path.is_empty()).then_some(path)
}

/// A TrueType font's `xAvgCharWidth` over its `unitsPerEm`, from the
/// `OS/2` and `head` tables.
fn average_char_width(bytes: &[u8]) -> Option<f32> {
    let u16_at = |o: usize| Some(u16::from_be_bytes([*bytes.get(o)?, *bytes.get(o + 1)?]));
    let u32_at = |o: usize| {
        Some(u32::from_be_bytes([
            *bytes.get(o)?,
            *bytes.get(o + 1)?,
            *bytes.get(o + 2)?,
            *bytes.get(o + 3)?,
        ]))
    };
    let tables = u16_at(4)? as usize;
    let mut os2 = None;
    let mut head = None;
    for k in 0..tables {
        let entry = 12 + 16 * k;
        let tag = bytes.get(entry..entry + 4)?;
        let offset = u32_at(entry + 8)? as usize;
        match tag {
            b"OS/2" => os2 = Some(offset),
            b"head" => head = Some(offset),
            _ => {}
        }
    }
    let average = u16_at(os2? + 2)? as i16 as f32;
    let units = u16_at(head? + 18)? as f32;
    (units > 0.0 && average > 0.0).then(|| average / units)
}

fn build(path: String, bytes: Vec<u8>) -> Option<Atlas> {
    let average_width = average_char_width(&bytes).unwrap_or(0.0);
    let font = FontVec::try_from_vec(bytes).ok()?;
    let mut atlas = Atlas {
        path,
        width: ATLAS_WIDTH,
        average_width,
        ..Atlas::default()
    };
    // Rows of glyph cells, packed left to right.
    let mut cells: Vec<(u32, u32, Vec<f32>, u32, u32)> = Vec::new();
    let (mut x, mut y, mut row) = (1u32, 1u32, 0u32);
    let units = font.units_per_em().unwrap_or(2048.0);
    // The capital height in ems, from the H's outline.
    let cap_em = font
        .outline(font.glyph_id('H'))
        .map_or(0.716, |o| (o.bounds.max.y - o.bounds.min.y).abs() / units);
    for size in SIZES {
        let px = size as f32;
        let mono = monochrome(size);
        // `PxScale` is the font's whole height; GDI's is its em.
        let scale = PxScale::from(px * font.height_unscaled() / units);
        let scaled = font.as_scaled(scale);
        let mut face = Face {
            px: size,
            em: px,
            ascent: scaled.ascent().round(),
            cap: px * cap_em,
            height: scaled.ascent().round() + (-scaled.descent()).round(),
            ..Face::default()
        };
        let chars: Vec<char> = charset().collect();
        for &c in &chars {
            let id = font.glyph_id(c);
            let advance = scaled.h_advance(id);
            let mut glyph = Glyph {
                rect: [0; 4],
                offset: [0.0; 2],
                advance,
            };
            if let Some(outline) = font.outline_glyph(id.with_scale(scale)) {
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
                        let c = if mono {
                            f32::from(u8::from(c >= 0.4))
                        } else {
                            c
                        };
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
        .get_or_init(|| load(&["Arial", "sans-serif"]))
        .as_ref()
}

/// The texture id of [`serif_atlas`].
pub const SERIF_FONT_TEXTURE: u32 = 0xFFFF_0002;

/// `Language.ini`'s `DefaultDisplayStringFont` ("Times New Roman" 12),
/// the font of a display string that sets none (`addFloatingText`'s):
/// fontconfig's match for it (Liberation Serif, metric-compatible, where
/// the Microsoft face is missing), made at first use.
pub fn serif_atlas() -> Option<&'static Atlas> {
    static ATLAS: OnceLock<Option<Atlas>> = OnceLock::new();
    ATLAS
        .get_or_init(|| load(&["Times New Roman", "serif"]))
        .as_ref()
}

/// The texture id of [`bold_atlas`].
pub const BOLD_FONT_TEXTURE: u32 = 0xFFFF_0003;

/// A bold font's atlas (`Create_GDI_Font` with `FW_BOLD`): fontconfig's
/// bold Arial (Liberation Sans Bold where the Microsoft face is missing;
/// `arialbd.ttf` on Windows), made at first use. GDI picks the family's
/// bold face, which is drawn wider than the regular one, not the regular
/// one struck twice.
pub fn bold_atlas() -> Option<&'static Atlas> {
    static ATLAS: OnceLock<Option<Atlas>> = OnceLock::new();
    ATLAS
        .get_or_init(|| load(&["Arial:bold", "sans-serif:bold"]))
        .as_ref()
}

/// [`bold_atlas`] for a bold font, else [`atlas`], with its texture id.
pub fn atlas_for(bold: bool) -> Option<(&'static Atlas, u32)> {
    match bold.then(bold_atlas).flatten() {
        Some(a) => Some((a, BOLD_FONT_TEXTURE)),
        None => atlas().map(|a| (a, FONT_TEXTURE)),
    }
}

/// The first family's system font, as an atlas.
fn load(families: &[&str]) -> Option<Atlas> {
    if oxide_hour_core::env::var_os("OXIDE_HOUR_BITMAP_FONT").is_some() {
        return None;
    }
    let path = families.iter().find_map(|f| system_font(f))?;
    let bytes = std::fs::read(&path).ok()?;
    let atlas = build(path, bytes);
    if let Some(a) = &atlas {
        eprintln!("font: {} ({}x{} atlas)", a.path, a.width, a.height);
    }
    atlas
}
