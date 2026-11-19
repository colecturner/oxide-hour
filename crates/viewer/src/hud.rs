//! `play`'s HUD: textured, alpha-blended quads drawn over the 3D scene
//! through `render3d`'s overlay hook. Texture 0 holds a small built-in
//! 5x7 font and a white block for solid quads; the others are the game's
//! UI textures the command bar's button images come from.

use crate::render3d::Overlay;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

/// An RGBA8 picture, top row first.
#[derive(Debug, Clone)]
pub struct HudTexture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A part of a texture: the texture's id and its corners in UV.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageRef {
    pub texture: u32,
    pub lo: [f32; 2],
    pub hi: [f32; 2],
}

const GLYPHS: &str = " 0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ.,:/%$+-()!?'_=";
/// Each glyph's seven rows, five bits each, the left pixel highest.
const GLYPH_ROWS: [[u8; 7]; 52] = [
    [0, 0, 0, 0, 0, 0, 0],
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
    [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
    [0x0E, 0x11, 0x11, 0x11, 0x1F, 0x11, 0x11],
    [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
    [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
    [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
    [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
    [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
    [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
    [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
    [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
    [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
    [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
    [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
    [0x11, 0x11, 0x19, 0x15, 0x13, 0x11, 0x11],
    [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
    [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
    [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
    [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
    [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
    [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
    [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
    [0x11, 0x11, 0x11, 0x15, 0x15, 0x15, 0x0A],
    [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
    [0x11, 0x11, 0x11, 0x0A, 0x04, 0x04, 0x04],
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
    [0, 0, 0, 0, 0, 0x0C, 0x0C],
    [0, 0, 0, 0, 0x0C, 0x04, 0x08],
    [0, 0x0C, 0x0C, 0, 0x0C, 0x0C, 0],
    [0, 0x01, 0x02, 0x04, 0x08, 0x10, 0],
    [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
    [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04],
    [0, 0x04, 0x04, 0x1F, 0x04, 0x04, 0],
    [0, 0, 0, 0x1F, 0, 0, 0],
    [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
    [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
    [0x04, 0x04, 0x04, 0x04, 0x04, 0, 0x04],
    [0x0E, 0x11, 0x01, 0x02, 0x04, 0, 0x04],
    [0x0C, 0x04, 0x08, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0x1F],
    [0, 0, 0x1F, 0, 0x1F, 0, 0],
];
const FONT_WIDTH: u32 = 128;
const FONT_HEIGHT: u32 = 64;
const CELL: (u32, u32) = (6, 8);
const COLUMNS: u32 = 16;

/// The glyph's cell in texture 0 for `c` (letters are upper-cased; an
/// unknown character draws as `?`).
fn glyph_cell(c: char) -> (u32, u32) {
    let c = c.to_ascii_uppercase();
    let i = GLYPHS
        .find(c)
        .unwrap_or_else(|| GLYPHS.find('?').expect("a ?")) as u32;
    ((i % COLUMNS) * CELL.0, CELL.1 + (i / COLUMNS) * CELL.1)
}

/// Texture 0: the glyphs, and a white block at the top right.
pub fn font_texture() -> HudTexture {
    let mut rgba = vec![0u8; (FONT_WIDTH * FONT_HEIGHT * 4) as usize];
    let mut set = |x: u32, y: u32| {
        let i = ((y * FONT_WIDTH + x) * 4) as usize;
        rgba[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
    };
    for y in 0..8 {
        for x in FONT_WIDTH - 8..FONT_WIDTH {
            set(x, y);
        }
    }
    for (c, rows) in GLYPHS.chars().zip(GLYPH_ROWS) {
        let (cx, cy) = glyph_cell(c);
        for (y, row) in rows.iter().enumerate() {
            for x in 0..5 {
                if row & (0x10 >> x) != 0 {
                    set(cx + x, cy + y as u32);
                }
            }
        }
    }
    HudTexture {
        width: FONT_WIDTH,
        height: FONT_HEIGHT,
        rgba,
    }
}

const WHITE_UV: [f32; 2] = [
    (FONT_WIDTH as f32 - 4.0) / FONT_WIDTH as f32,
    4.0 / FONT_HEIGHT as f32,
];

/// How a quad meets the target: alpha blended, or one of the script
/// fades' blends (`W3DStatusCircle::render`'s screen quad).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    #[default]
    Alpha,
    /// `SC_ADD`: the target plus the colour.
    Add,
    /// `D3DBLENDOP_REVSUBTRACT`: the target less the colour.
    Subtract,
    /// `D3DBLEND_DESTCOLOR` by `D3DBLEND_SRCCOLOR`: twice the product.
    Saturate,
    /// `D3DBLEND_ZERO` by `D3DBLEND_SRCCOLOR`: the product.
    Multiply,
}

impl Blend {
    const ALL: [Blend; 5] = [
        Blend::Alpha,
        Blend::Add,
        Blend::Subtract,
        Blend::Saturate,
        Blend::Multiply,
    ];

    fn state(self) -> wgpu::BlendState {
        use wgpu::{BlendComponent, BlendFactor as F, BlendOperation as Op};
        let colour = |src, dst, operation| BlendComponent {
            src_factor: src,
            dst_factor: dst,
            operation,
        };
        // The fades leave the target's alpha.
        let keep = colour(F::Zero, F::One, Op::Add);
        match self {
            Blend::Alpha => wgpu::BlendState::ALPHA_BLENDING,
            Blend::Add => wgpu::BlendState {
                color: colour(F::One, F::One, Op::Add),
                alpha: keep,
            },
            Blend::Subtract => wgpu::BlendState {
                color: colour(F::One, F::One, Op::ReverseSubtract),
                alpha: keep,
            },
            Blend::Saturate => wgpu::BlendState {
                color: colour(F::Dst, F::Src, Op::Add),
                alpha: keep,
            },
            Blend::Multiply => wgpu::BlendState {
                color: colour(F::Zero, F::Src, Op::Add),
                alpha: keep,
            },
        }
    }
}

/// The quads of one frame, in batches of one texture and blend each.
#[derive(Debug, Clone, Default)]
pub struct HudFrame {
    width: f32,
    height: f32,
    /// Linear colours for an sRGB target.
    srgb: bool,
    vertices: Vec<f32>,
    batches: Vec<(u32, Range<u32>, Blend)>,
    /// The blend quads take.
    blend: Blend,
}

const FLOATS_PER_VERTEX: usize = 10;

impl HudFrame {
    pub fn new(width: f32, height: f32, srgb: bool) -> Self {
        Self {
            width: width.max(1.0),
            height: height.max(1.0),
            srgb,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.vertices.is_empty()
    }

    fn colour(&self, c: [f32; 4]) -> [f32; 4] {
        if self.srgb {
            [c[0].powf(2.2), c[1].powf(2.2), c[2].powf(2.2), c[3]]
        } else {
            c
        }
    }

    /// Two triangles with corners in clip space, in order around.
    fn quad(&mut self, texture: u32, clip: [[f32; 4]; 4], uv: [[f32; 2]; 4], colour: [f32; 4]) {
        let colour = self.colour(colour);
        let start = (self.vertices.len() / FLOATS_PER_VERTEX) as u32;
        for i in [0, 1, 2, 0, 2, 3] {
            self.vertices.extend_from_slice(&clip[i]);
            self.vertices.extend_from_slice(&uv[i]);
            self.vertices.extend_from_slice(&colour);
        }
        let end = start + 6;
        let blend = self.blend;
        match self.batches.last_mut() {
            Some((t, range, b)) if *t == texture && *b == blend && range.end == start => {
                range.end = end
            }
            _ => self.batches.push((texture, start..end, blend)),
        }
    }

    /// Where the next quad goes, for [`HudFrame::shift_since`].
    pub fn mark(&self) -> usize {
        self.vertices.len()
    }

    /// Moves every quad drawn since `mark` `dy` pixels down.
    pub fn shift_since(&mut self, mark: usize, dy: f32) {
        if dy == 0.0 {
            return;
        }
        let clip_dy = dy / self.height * 2.0;
        for vertex in self.vertices[mark..].as_chunks_mut::<FLOATS_PER_VERTEX>().0 {
            vertex[1] -= clip_dy;
        }
    }

    /// Clips every quad drawn since `mark` to the pixel columns `x0..x1`
    /// (a `DisplayString`'s clip region, left and right): each quad is
    /// cut there with its texture coordinates, or dropped when outside.
    /// The quads are the axis-aligned ones [`HudFrame::quad`] makes.
    pub fn clip_x_since(&mut self, mark: usize, x0: f32, x1: f32) {
        let (lo, hi) = (x0 / self.width * 2.0 - 1.0, x1 / self.width * 2.0 - 1.0);
        const QUAD: usize = 6 * FLOATS_PER_VERTEX;
        for quad in self.vertices[mark..].as_chunks_mut::<QUAD>().0 {
            let xs: Vec<f32> = (0..6).map(|v| quad[v * FLOATS_PER_VERTEX]).collect();
            let left = xs.iter().copied().fold(f32::INFINITY, f32::min);
            let right = xs.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            if right <= lo || left >= hi {
                for v in 0..6 {
                    quad[v * FLOATS_PER_VERTEX] = lo;
                    quad[v * FLOATS_PER_VERTEX + 9] = 0.0;
                }
                continue;
            }
            if left >= lo && right <= hi || right - left <= 0.0 {
                continue;
            }
            let u_at = |x: f32| {
                let v = (0..6).find(|&v| xs[v] == x).unwrap_or(0);
                quad[v * FLOATS_PER_VERTEX + 4]
            };
            let (u_left, u_right) = (u_at(left), u_at(right));
            for v in 0..6 {
                let x = xs[v].clamp(lo, hi);
                quad[v * FLOATS_PER_VERTEX] = x;
                quad[v * FLOATS_PER_VERTEX + 4] =
                    u_left + (x - left) / (right - left) * (u_right - u_left);
            }
        }
    }

    /// Each vertex's clip y, for tests.
    #[cfg(test)]
    pub fn vertex_ys(&self) -> Vec<f32> {
        self.vertices
            .as_chunks::<FLOATS_PER_VERTEX>()
            .0
            .iter()
            .map(|v| v[1])
            .collect()
    }

    /// Each vertex's clip x, for tests.
    #[cfg(test)]
    pub fn vertex_xs(&self) -> Vec<f32> {
        self.vertices
            .as_chunks::<FLOATS_PER_VERTEX>()
            .0
            .iter()
            .map(|v| v[0])
            .collect()
    }

    /// Each vertex's colour, for tests.
    #[cfg(test)]
    pub fn vertex_colours(&self) -> Vec<[f32; 4]> {
        self.vertices
            .as_chunks::<FLOATS_PER_VERTEX>()
            .0
            .iter()
            .map(|v| [v[6], v[7], v[8], v[9]])
            .collect()
    }

    /// The blend the quads after it take.
    pub fn set_blend(&mut self, blend: Blend) {
        self.blend = blend;
    }

    fn to_clip(&self, x: f32, y: f32) -> [f32; 4] {
        [
            x / self.width * 2.0 - 1.0,
            1.0 - y / self.height * 2.0,
            0.0,
            1.0,
        ]
    }

    pub(crate) fn screen_quad(
        &mut self,
        texture: u32,
        r: [f32; 4],
        lo: [f32; 2],
        hi: [f32; 2],
        c: [f32; 4],
    ) {
        let [x, y, w, h] = r;
        let clip = [
            self.to_clip(x, y),
            self.to_clip(x + w, y),
            self.to_clip(x + w, y + h),
            self.to_clip(x, y + h),
        ];
        let uv = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
        self.quad(texture, clip, uv, c);
    }

    /// A solid triangle with pixel corners.
    pub fn tri(&mut self, a: [f32; 2], b: [f32; 2], c: [f32; 2], colour: [f32; 4]) {
        let clip = [a, b, c, c].map(|p| self.to_clip(p[0], p[1]));
        self.quad(0, clip, [WHITE_UV; 4], colour);
    }

    /// `W3DDisplay::drawRemainingRectClock`: what is left of a charge as a
    /// sweep clockwise from twelve o'clock, uncovered as `percent` (0 to
    /// 99; nothing outside that) grows, over the whole window at 0.
    pub fn remaining_rect_clock(&mut self, r: [f32; 4], percent: i32, colour: [f32; 4]) {
        if !(0..=99).contains(&percent) {
            return;
        }
        let [x, y, w, h] = r.map(|v| v as i32);
        let (sx, sy, ex, ey) = (x as f32, y as f32, (x + w) as f32, (y + h) as f32);
        let (mx, my) = ((x + w / 2) as f32, (y + h / 2) as f32);
        let (hw, hh) = ((w / 2) as f32, (h / 2) as f32);
        let mid = [mx, my];
        let p = percent;
        let rect = |frame: &mut Self, x0: f32, y0: f32, x1: f32, y1: f32| {
            frame.rect(x0, y0, x1 - x0, y1 - y0, colour);
        };
        if p == 0 {
            rect(self, sx, sy, ex, ey);
        } else if p < 25 {
            rect(self, sx, sy, mx, ey);
            rect(self, mx, my, ex, ey);
            if p < 13 {
                self.tri(mid, [ex, my], [ex, sy], colour);
                let d = (13 - p) as f32 / 13.0;
                self.tri(mid, [ex, sy], [ex - hw * d, sy], colour);
            } else {
                let d = (p - 13) as f32 / 12.0;
                self.tri(mid, [ex, my], [ex, sy + hh * d], colour);
            }
        } else if p < 50 {
            rect(self, sx, sy, mx, ey);
            if p < 38 {
                self.tri(mid, [mx, ey], [ex, ey], colour);
                let d = (p - 25) as f32 / 13.0;
                self.tri(mid, [ex, ey], [ex, my + hh * d], colour);
            } else {
                let d = (p - 38) as f32 / 12.0;
                self.tri(mid, [mx, ey], [ex - hw * d, ey], colour);
            }
        } else if p < 75 {
            rect(self, sx, sy, mx, my);
            if p < 63 {
                self.tri(mid, [sx, my], [sx, ey], colour);
                let d = (p - 50) as f32 / 13.0;
                self.tri(mid, [sx, ey], [mx - hw * d, ey], colour);
            } else {
                let d = (p - 62) as f32 / 12.0;
                self.tri(mid, [sx, my], [sx, ey - hh * d], colour);
            }
        } else if p < 87 {
            self.tri(mid, [mx, sy], [sx, sy], colour);
            let d = (p - 75) as f32 / 13.0;
            self.tri(mid, [sx, sy], [sx, my - hh * d], colour);
        } else {
            let d = (p - 88) as f32 / 12.0;
            self.tri(mid, [mx, sy], [sx + hw * d, sy], colour);
        }
    }

    /// A solid rectangle at pixel `(x, y)`, `w` by `h`.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, colour: [f32; 4]) {
        self.screen_quad(0, [x, y, w, h], WHITE_UV, WHITE_UV, colour);
    }

    /// A rectangle's outline, `t` pixels thick.
    pub fn frame(&mut self, x: f32, y: f32, w: f32, h: f32, t: f32, colour: [f32; 4]) {
        self.rect(x, y, w, t, colour);
        self.rect(x, y + h - t, w, t, colour);
        self.rect(x, y, t, h, colour);
        self.rect(x + w - t, y, t, h, colour);
    }

    /// A line from pixel `a` to `b`, `t` pixels wide.
    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], t: f32, colour: [f32; 4]) {
        let d = [b[0] - a[0], b[1] - a[1]];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        if len < 1e-3 {
            return;
        }
        let n = [-d[1] / len * t / 2.0, d[0] / len * t / 2.0];
        let clip = [
            self.to_clip(a[0] + n[0], a[1] + n[1]),
            self.to_clip(b[0] + n[0], b[1] + n[1]),
            self.to_clip(b[0] - n[0], b[1] - n[1]),
            self.to_clip(a[0] - n[0], a[1] - n[1]),
        ];
        self.quad(0, clip, [WHITE_UV; 4], colour);
    }

    pub fn image(&mut self, image: &ImageRef, x: f32, y: f32, w: f32, h: f32, tint: [f32; 4]) {
        self.screen_quad(image.texture, [x, y, w, h], image.lo, image.hi, tint);
    }

    /// `drawImage` in `DRAW_IMAGE_GRAYSCALE` (`Render2DClass` with
    /// `IsGrayScale`): opaque, the texture's colour through
    /// `D3DTOP_MULTIPLYADD` by the factor `0x80A5CA8E`'s alpha and then
    /// `D3DTOP_DOTPRODUCT3` with its colour, a grey of
    /// `4 * sum((0.5 + c / 2 - 0.5) * (f - 0.5))` clamped.
    pub fn image_grayscale(&mut self, image: &ImageRef, x: f32, y: f32, w: f32, h: f32) {
        // A negative alpha tells the fragment shader to grey the sample
        // (in the texture's sRGB values when the target decodes them).
        let flag = if self.srgb { -2.0 } else { -1.0 };
        let start = self.vertices.len();
        self.screen_quad(image.texture, [x, y, w, h], image.lo, image.hi, [1.0; 4]);
        for v in self.vertices[start..].chunks_mut(FLOATS_PER_VERTEX) {
            v[9] = flag;
        }
    }

    /// The width of `text` at `scale` pixels per font pixel: capitals
    /// `7 * scale` high in the system font, else the 5x7 cells.
    pub fn text_width(text: &str, scale: f32) -> f32 {
        Self::text_width_styled(text, scale, false)
    }

    /// [`Self::text_width`] in a bold font's face when `bold`
    /// ([`crate::font::bold_atlas`]).
    pub fn text_width_styled(text: &str, scale: f32, bold: bool) -> f32 {
        match crate::font::atlas_for(bold) {
            Some((atlas, _)) => atlas.width(text, 7.0 * scale),
            None => Self::bitmap_text_width(text, scale),
        }
    }

    /// [`Self::text_width`] with the glyphs narrowed by `squeeze`.
    pub fn text_width_squeezed(text: &str, scale: f32, squeeze: f32) -> f32 {
        Self::text_width(text, scale) * squeeze
    }

    /// The width of `text` in the built-in 5x7 cells.
    pub fn bitmap_text_width(text: &str, scale: f32) -> f32 {
        text.chars().count() as f32 * CELL.0 as f32 * scale
    }

    /// `text` with its top left at pixel `(x, y)`: the capitals' tops at
    /// `y`, `7 * scale` high.
    pub fn text(&mut self, x: f32, y: f32, scale: f32, text: &str, colour: [f32; 4]) {
        self.text_squeezed(x, y, scale, 1.0, text, colour);
    }

    /// [`Self::text`] with the glyphs and their advances narrowed by
    /// `squeeze` (a font asked for narrower characters, as GDI's
    /// `lfWidth`).
    pub fn text_squeezed(
        &mut self,
        x: f32,
        y: f32,
        scale: f32,
        squeeze: f32,
        text: &str,
        colour: [f32; 4],
    ) {
        self.text_styled(x, y, scale, squeeze, false, text, colour);
    }

    /// [`Self::text_squeezed`] in a bold font's face when `bold`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_styled(
        &mut self,
        x: f32,
        y: f32,
        scale: f32,
        squeeze: f32,
        bold: bool,
        text: &str,
        colour: [f32; 4],
    ) {
        if let Some((atlas, texture)) = crate::font::atlas_for(bold) {
            let Some((face, s)) = atlas.face_for(7.0 * scale) else {
                return;
            };
            let (aw, ah) = (atlas.width as f32, atlas.height as f32);
            // Whole pixels for the baseline keep the glyphs sharp.
            let baseline = (y + face.cap * s).round();
            let mut pen = x.round();
            let mut last = None;
            for c in text.chars() {
                if let Some(p) = last {
                    pen += face.kerning.get(&(p, c)).copied().unwrap_or(0.0) * s * squeeze;
                }
                last = Some(c);
                let Some(g) = face.glyphs.get(&c).or(face.glyphs.get(&'?')) else {
                    continue;
                };
                if g.rect[2] > 0 {
                    let [gx, gy, gw, gh] = g.rect.map(|v| v as f32);
                    self.screen_quad(
                        texture,
                        [
                            (pen + g.offset[0] * s * squeeze).round(),
                            baseline + g.offset[1] * s,
                            gw * s * squeeze,
                            gh * s,
                        ],
                        [gx / aw, gy / ah],
                        [(gx + gw) / aw, (gy + gh) / ah],
                        colour,
                    );
                }
                pen += g.advance * s * squeeze;
            }
            return;
        }
        let (fw, fh) = (FONT_WIDTH as f32, FONT_HEIGHT as f32);
        for (i, c) in text.chars().enumerate() {
            if c == ' ' {
                continue;
            }
            let (cx, cy) = glyph_cell(c);
            let lo = [cx as f32 / fw, cy as f32 / fh];
            let hi = [(cx + 5) as f32 / fw, (cy + 7) as f32 / fh];
            let px = x + i as f32 * CELL.0 as f32 * scale;
            self.screen_quad(0, [px, y, 5.0 * scale, 7.0 * scale], lo, hi, colour);
        }
    }

    /// A solid quad with world corners, through `view_proj`.
    pub fn world_quad(&mut self, view_proj: &[f32; 16], corners: [[f32; 3]; 4], colour: [f32; 4]) {
        let clip = corners.map(|p| {
            let mut out = [0.0; 4];
            for (r, o) in out.iter_mut().enumerate() {
                *o = (0..3).map(|c| view_proj[c * 4 + r] * p[c]).sum::<f32>() + view_proj[12 + r];
            }
            // Drawn over the scene: no depth.
            out[2] = 0.0;
            out
        });
        if clip.iter().any(|c| c[3] <= 0.0) {
            return;
        }
        self.quad(0, clip, [WHITE_UV; 4], colour);
    }
}

const SHADER: &str = r"
struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) colour: vec4<f32>,
};
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

@vertex
fn vs(@location(0) clip: vec4<f32>, @location(1) uv: vec2<f32>, @location(2) colour: vec4<f32>) -> VOut {
    var out: VOut;
    out.clip = clip;
    out.uv = uv;
    out.colour = colour;
    return out;
}

@fragment
fn fs(v: VOut) -> @location(0) vec4<f32> {
    let t = textureSample(tex, samp, v.uv);
    if (v.colour.a < 0.0) {
        // `DRAW_IMAGE_GRAYSCALE`: stage 0 is `0x80 + texture * 0x80`
        // (the factor's alpha twice), stage 1 its `DOTPRODUCT3` with the
        // factor's colour (0xA5, 0xCA, 0x8E), both in 8-bit steps.
        var c = t.rgb;
        if (v.colour.a < -1.5) {
            c = pow(c, vec3<f32>(1.0 / 2.2));
        }
        let a = vec3<f32>(128.0 / 255.0) + c * (128.0 / 255.0) - vec3<f32>(0.5);
        let f = vec3<f32>(165.0, 202.0, 142.0) / 255.0 - vec3<f32>(0.5);
        var g = clamp(4.0 * dot(a, f), 0.0, 1.0);
        if (v.colour.a < -1.5) {
            g = pow(g, 2.2);
        }
        return vec4<f32>(g, g, g, 1.0);
    }
    return t * v.colour;
}
";

/// The HUD's GPU side: its pipeline and textures, and the frame to draw.
pub struct Hud {
    device: wgpu::Device,
    queue: wgpu::Queue,
    srgb: bool,
    pipelines: HashMap<Blend, wgpu::RenderPipeline>,
    layout: wgpu::BindGroupLayout,
    nearest: wgpu::Sampler,
    linear: wgpu::Sampler,
    /// By texture id. A map, as the ids are sparse (the radar's shroud is
    /// `u32::MAX`): a table indexed by id would be as long as the largest.
    textures: Mutex<HashMap<u32, wgpu::BindGroup>>,
    pub frame: Mutex<HudFrame>,
}

impl Hud {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("hud"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("hud"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("hud"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let pipeline = |blend: Blend| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("hud"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: (FLOATS_PER_VERTEX * 4) as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x2, 2 => Float32x4],
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(blend.state()),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
        };
        let pipelines = Blend::ALL.into_iter().map(|b| (b, pipeline(b))).collect();
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("hud"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let hud = Self {
            device: device.clone(),
            queue: queue.clone(),
            srgb: format.is_srgb(),
            pipelines,
            layout,
            nearest: sampler(wgpu::FilterMode::Nearest),
            linear: sampler(wgpu::FilterMode::Linear),
            textures: Mutex::new(HashMap::new()),
            frame: Mutex::new(HudFrame::default()),
        };
        hud.add_texture(0, &font_texture());
        if let Some(atlas) = crate::font::atlas() {
            hud.add_texture(
                crate::font::FONT_TEXTURE,
                &HudTexture {
                    width: atlas.width,
                    height: atlas.height,
                    rgba: atlas.rgba.clone(),
                },
            );
        }
        if let Some(atlas) = crate::font::bold_atlas() {
            hud.add_texture(
                crate::font::BOLD_FONT_TEXTURE,
                &HudTexture {
                    width: atlas.width,
                    height: atlas.height,
                    rgba: atlas.rgba.clone(),
                },
            );
        }
        if let Some(atlas) = crate::font::serif_atlas() {
            hud.add_texture(
                crate::font::SERIF_FONT_TEXTURE,
                &HudTexture {
                    width: atlas.width,
                    height: atlas.height,
                    rgba: atlas.rgba.clone(),
                },
            );
        }
        hud
    }

    pub fn srgb(&self) -> bool {
        self.srgb
    }

    pub fn add_texture(&self, id: u32, data: &HudTexture) {
        let size = wgpu::Extent3d {
            width: data.width,
            height: data.height,
            depth_or_array_layers: 1,
        };
        let format = if self.srgb {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("hud texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            &data.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(data.width * 4),
                rows_per_image: Some(data.height),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("hud texture"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(if id == 0 {
                        &self.nearest
                    } else {
                        &self.linear
                    }),
                },
            ],
        });
        let mut textures = self.textures.lock().unwrap_or_else(|p| p.into_inner());
        textures.insert(id, group);
    }
}

/// The overlay the renderer holds: the shared HUD.
pub struct HudOverlay(pub Arc<Hud>);

impl Overlay for HudOverlay {
    fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let hud = &self.0;
        let frame = hud.frame.lock().unwrap_or_else(|p| p.into_inner());
        if frame.is_empty() {
            return;
        }
        let bytes: Vec<u8> = frame
            .vertices
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let buffer = hud.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("hud vertices"),
            size: bytes.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        hud.queue.write_buffer(&buffer, 0, &bytes);
        let textures = hud.textures.lock().unwrap_or_else(|p| p.into_inner());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("hud"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_vertex_buffer(0, buffer.slice(..));
        for (texture, range, blend) in &frame.batches {
            let (Some(group), Some(pipeline)) = (textures.get(texture), hud.pipelines.get(blend))
            else {
                continue;
            };
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(range.clone(), 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_cuts_quads_at_the_column_and_drops_those_outside() {
        let mut f = HudFrame::new(100.0, 100.0, false);
        let mark = f.mark();
        // Pixels 10..30 (u 0..1) straddle the right edge at 20; 40..50 is
        // outside.
        f.screen_quad(1, [10.0, 0.0, 20.0, 10.0], [0.0, 0.0], [1.0, 1.0], [1.0; 4]);
        f.screen_quad(1, [40.0, 0.0, 10.0, 10.0], [0.0, 0.0], [1.0, 1.0], [1.0; 4]);
        f.clip_x_since(mark, 0.0, 20.0);
        let v = f.vertices.as_chunks::<FLOATS_PER_VERTEX>().0;
        let px = |x: f32| (x + 1.0) * 50.0;
        let right = v[..6].iter().map(|v| px(v[0])).fold(0.0, f32::max);
        assert!((right - 20.0).abs() < 1e-4, "{right}");
        let u_max = v[..6].iter().map(|v| v[4]).fold(0.0, f32::max);
        assert!((u_max - 0.5).abs() < 1e-4, "{u_max}");
        assert!(
            v[6..].iter().all(|v| v[9] == 0.0),
            "the outside quad is invisible"
        );
    }

    #[test]
    fn the_remaining_clock_shrinks_in_retail_steps() {
        let quads = |percent| {
            let mut f = HudFrame::new(100.0, 100.0, false);
            f.remaining_rect_clock([0.0, 0.0, 40.0, 40.0], percent, [0.0, 0.0, 0.0, 0.6]);
            f.vertices.len() / FLOATS_PER_VERTEX / 6
        };
        // Whole at 0, two rectangles and two wedges early, one wedge late,
        // nothing once done.
        assert_eq!(quads(0), 1);
        assert_eq!(quads(5), 4);
        assert_eq!(quads(90), 1);
        assert_eq!(quads(100), 0);
        assert_eq!(quads(-1), 0);
    }

    #[test]
    fn every_glyph_has_rows_and_a_cell_inside_the_texture() {
        assert_eq!(GLYPHS.chars().count(), GLYPH_ROWS.len());
        for c in GLYPHS.chars() {
            let (x, y) = glyph_cell(c);
            assert!(x + 5 <= FONT_WIDTH - 8 && y + 7 <= FONT_HEIGHT, "{c}");
        }
        // Lower case draws as upper case, unknowns as `?`.
        assert_eq!(glyph_cell('a'), glyph_cell('A'));
        assert_eq!(glyph_cell('~'), glyph_cell('?'));
    }

    #[test]
    fn the_font_texture_has_the_white_block_and_the_glyphs() {
        let t = font_texture();
        let at = |x: u32, y: u32| t.rgba[((y * t.width + x) * 4) as usize];
        assert_eq!(at(FONT_WIDTH - 4, 4), 255);
        // `1`'s top row is 0x04: only its third pixel.
        let (x, y) = glyph_cell('1');
        assert_eq!(
            (0..5).map(|i| at(x + i, y)).collect::<Vec<_>>(),
            [0, 0, 255, 0, 0]
        );
    }

    #[test]
    fn quads_batch_by_texture_and_map_pixels_to_clip_space() {
        let mut f = HudFrame::new(200.0, 100.0, false);
        f.rect(0.0, 0.0, 100.0, 50.0, [1.0; 4]);
        f.rect(10.0, 10.0, 5.0, 5.0, [1.0; 4]);
        let image = ImageRef {
            texture: 3,
            lo: [0.0; 2],
            hi: [1.0; 2],
        };
        f.image(&image, 0.0, 0.0, 1.0, 1.0, [1.0; 4]);
        assert_eq!(
            f.batches,
            vec![(0, 0..12, Blend::Alpha), (3, 12..18, Blend::Alpha)]
        );
        // The first corner of the first quad is the top left: (-1, 1).
        assert_eq!(&f.vertices[0..4], &[-1.0, 1.0, 0.0, 1.0]);
        // Its third corner is pixel (100, 50): the centre.
        let third = &f.vertices[2 * FLOATS_PER_VERTEX..2 * FLOATS_PER_VERTEX + 2];
        assert_eq!(third, &[0.0, 0.0]);
        assert_eq!(HudFrame::bitmap_text_width("ABC", 2.0), 36.0);
        // A system font, where there is one, is proportional.
        if crate::font::atlas().is_some() {
            assert!(HudFrame::text_width("iii", 2.0) < HudFrame::text_width("WWW", 2.0));
        }
    }
}
