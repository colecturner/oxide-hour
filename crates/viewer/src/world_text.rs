//! Text drawn over the world: `InGameUI`'s floating text (the cash a
//! deposit, a hack or a bounty pays) and `Drawable::drawConstructPercent`'s
//! `Building: n%` over a site being built, laid out for the HUD; and
//! `Drawable::drawIconUI`'s icons over a living drawable.

use crate::hud::HudFrame;
use crate::particles::Rng;
use oxide_hour_data::thing::GEOMETRY_NAMES;
use oxide_hour_logic::fx_events::FxEvent;
use oxide_hour_logic::object::{
    ObjectId, ObjectList, OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
};

/// InGameUI.ini's `FloatingTextTimeOut` (333 ms) in frames, as
/// `parseDurationUnsignedInt` rounds it up.
pub const FLOATING_TEXT_TIMEOUT: u32 = 10;
/// `FloatingTextMoveUpSpeed` (30 a second) a frame.
pub const FLOATING_TEXT_MOVE_UP_SPEED: f32 = 1.0;
/// `FloatingTextVanishRate` (3 a second) a frame.
pub const FLOATING_TEXT_VANISH_RATE: f32 = 0.1;

/// The text scale the HUD's font draws a default display string at
/// (as `play`'s construction percent).
pub const TEXT_SCALE: f32 = 1.5;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// One `FloatingTextData`.
#[derive(Debug, Clone, PartialEq)]
struct Floating {
    text: String,
    at: [f32; 3],
    /// ARGB.
    color: u32,
    frame_count: u32,
    frame_timeout: u32,
}

/// `InGameUI`'s floating text list, newest first.
#[derive(Debug, Clone)]
pub struct FloatingTexts {
    list: Vec<Floating>,
    /// `GUI:AddCash`.
    cash_format: String,
    rng: Rng,
}

/// Text to draw at a world position: centred on its pixel, `rise` pixels
/// up, over a black drop shadow of the same alpha.
#[derive(Debug, Clone, PartialEq)]
pub struct WorldLabel {
    pub at: [f32; 3],
    pub text: String,
    pub colour: [f32; 4],
    pub rise: f32,
    /// Off the view, it is not drawn (`worldToScreen`'s answer); a
    /// construction percent draws anyway.
    pub needs_view: bool,
    /// Its font's point size, and whether `adjustFontSize` scales it for
    /// the screen's width.
    pub points: u32,
    pub adjusted: bool,
    /// Set in the default display string font, Times New Roman
    /// ([`crate::font::serif_atlas`]), instead of Arial.
    pub serif: bool,
}

impl FloatingTexts {
    pub fn new(cash_format: Option<String>) -> Self {
        Self {
            list: Vec::new(),
            cash_format: cash_format.unwrap_or_else(|| "$%d".into()),
            rng: Rng::new(0x5eed_f10a),
        }
    }

    /// `addFloatingText` for the frame's recorded cash, as the local
    /// player (`None`, an observer, sees no stealthed source's), then
    /// `updateFloatingText` for the new frame `now`.
    pub fn step(&mut self, list: &ObjectList, local: Option<usize>, now: u32) {
        for event in list.fx_events.iter() {
            let FxEvent::FloatingCash {
                amount,
                position,
                color,
                only_for,
                jitter,
            } = event
            else {
                continue;
            };
            if only_for.is_some_and(|p| Some(p) != local) {
                continue;
            }
            let mut at = *position;
            if *jitter != [0.0; 2] {
                // `GameClientRandomValue` takes integers.
                let (w, d) = (jitter[0] as i32, jitter[1] as i32);
                at[0] += self.rng.int(-w, w) as f32;
                at[1] += self.rng.int(-d, d) as f32;
            }
            self.list.insert(
                0,
                Floating {
                    text: self.cash_format.replacen("%d", &amount.to_string(), 1),
                    at,
                    color: *color,
                    frame_count: 0,
                    frame_timeout: now + FLOATING_TEXT_TIMEOUT,
                },
            );
        }
        self.update(now);
    }

    /// `updateFloatingText`: each text rises a step, and past its time
    /// out fades by a growing amount until it is gone.
    fn update(&mut self, now: u32) {
        self.list.retain_mut(|f| {
            f.frame_count += 1;
            if now > f.frame_timeout {
                let mut a = (f.color >> 24) as i32;
                let amount = ((now - f.frame_timeout) as f32 * FLOATING_TEXT_VANISH_RATE) as i32;
                a = (a - amount).max(0);
                f.color = (f.color & 0x00ff_ffff) | ((a as u32) << 24);
                if a <= 0 {
                    return false;
                }
            }
            true
        });
    }

    /// The texts to draw, oldest last (`drawFloatingText` walks the
    /// list from its front).
    pub fn labels(&self, out: &mut Vec<WorldLabel>) {
        for f in &self.list {
            out.push(WorldLabel {
                at: f.at,
                text: f.text.clone(),
                colour: argb(f.color),
                rise: f.frame_count as f32 * FLOATING_TEXT_MOVE_UP_SPEED,
                needs_view: true,
                // `addFloatingText` sets no font, so the display string
                // keeps `newDisplayString`'s default: `Language.ini`'s
                // `DefaultDisplayStringFont`, "Times New Roman" 12, not
                // adjusted. (Arial 8 is `DEBUG_addFloatingText`'s.)
                points: 12,
                adjusted: false,
                serif: true,
            });
        }
    }
}

fn argb(c: u32) -> [f32; 4] {
    [16, 8, 0, 24].map(|s| ((c >> s) & 0xff) as f32 / 255.0)
}

/// `CONTROLBAR:UnderConstructionDesc` with the percent, as `play` writes
/// it.
pub fn construct_labels(
    list: &ObjectList,
    format: &str,
    shown: impl Fn(usize) -> bool,
    out: &mut Vec<WorldLabel>,
) {
    let sphere = GEOMETRY_NAMES.iter().position(|n| *n == "SPHERE");
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0
            || o.status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
            || o.status & OBJECT_STATUS_SOLD != 0
            || o.contained_by.is_some()
            || !shown(index)
        {
            continue;
        }
        // `GeometryInfo::getCenterPosition`.
        let g = &o.geometry;
        let lift = if Some(g.geometry_type) == sphere {
            0.0
        } else {
            g.height * 0.5
        };
        let p = o.position;
        out.push(WorldLabel {
            at: [p[0], p[1], p[2] + lift],
            text: crate::icons::construct_text(format, o.construction_percent.clamp(0.0, 100.0)),
            colour: [1.0; 4],
            rise: 0.0,
            needs_view: false,
            // `Drawable`'s constructor: `DrawableCaptionFont` (Arial 10)
            // through `adjustFontSize`.
            points: 10,
            adjusted: true,
            serif: false,
        });
    }
}

/// One living drawable's `drawIconUI` (the icons a replay's view shows:
/// no health bar, ammo or contained pips, which need a selection): its
/// `getHealthBoxPosition`, the health box's width, its veterancy level
/// and what `drawHealing` .. `drawDisabled` read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IconMark {
    pub id: ObjectId,
    pub at: [f32; 3],
    pub box_width: f32,
    pub veterancy: usize,
    pub conditions: crate::anim2d::Conditions,
}

/// What [`draw_icon_marks`] draws with: the `Anim2D` templates, the
/// drawables' icon instances and `SCVeter1` to `SCVeter3`.
#[derive(Debug, Default)]
pub struct IconArt {
    pub library: std::sync::Arc<crate::anim2d::Library>,
    pub icons: crate::anim2d::Icons,
    pub veterancy: [Option<crate::icons::Icon>; 3],
}

/// The marks drawn over a `size` screen seen through `view_proj` at the
/// view's `zoom` on logic frame `now`, each as `drawIconUI` draws a
/// living drawable: `drawHealing`, `drawBombed`, `drawEnthusiastic`,
/// `drawDisabled`, then `drawVeterancy`. A mark whose position is off the
/// view (`worldToScreen` failing) has no health region and no veterancy.
#[allow(clippy::too_many_arguments)]
pub fn draw_icon_marks(
    frame: &mut HudFrame,
    marks: &[IconMark],
    art: &mut IconArt,
    view_proj: &[f32; 16],
    size: [f32; 2],
    zoom: f32,
    now: u32,
) {
    // `Anim2DCollection::update`, in `GameClient::update` before drawing.
    art.icons.update(now);
    let m = view_proj;
    for mark in marks {
        let p = mark.at;
        let clip =
            [0, 1, 2, 3].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
        let ndc = (clip[3] > 0.0).then(|| [clip[0] / clip[3], clip[1] / clip[3]]);
        let center = ndc
            .filter(|n| n[0].abs() <= 1.0 && n[1].abs() <= 1.0)
            .map(|n| {
                crate::icons::screen_pixel([
                    (n[0] + 1.0) / 2.0 * size[0],
                    (1.0 - n[1]) / 2.0 * size[1],
                ])
            });
        let region = center.map(|c| crate::icons::health_region(c, mark.box_width, zoom));
        art.icons
            .draw_object(frame, &art.library, mark.id, &mark.conditions, region, now);
        if let Some(center) = center {
            let origin = crate::icons::veterancy_origin(center, mark.box_width, zoom);
            crate::icons::draw_veterancy(frame, &art.veterancy, mark.veterancy, origin);
        }
    }
    // A destroyed drawable's icons go with it.
    let alive: std::collections::HashSet<ObjectId> = marks.iter().map(|m| m.id).collect();
    art.icons.retain(&alive);
}

/// The labels drawn over a `width` by `height` screen seen through
/// `view_proj` (its clip space the whole screen): the construction
/// percent left of the first column is skipped; a floating text off the
/// view is.
pub fn draw_labels(
    frame: &mut HudFrame,
    labels: &[WorldLabel],
    view_proj: &[f32; 16],
    size: [f32; 2],
) {
    let m = view_proj;
    for l in labels {
        let p = l.at;
        let clip =
            [0, 1, 2, 3].map(|r| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r]);
        if clip[3] <= 0.0 {
            continue;
        }
        let ndc = [clip[0] / clip[3], clip[1] / clip[3]];
        if l.needs_view && (ndc[0].abs() > 1.0 || ndc[1].abs() > 1.0) {
            continue;
        }
        let px = [
            ((ndc[0] + 1.0) / 2.0 * size[0]).floor(),
            ((1.0 - ndc[1]) / 2.0 * size[1]).floor(),
        ];
        if !l.needs_view && px[0] < 1.0 {
            continue;
        }
        let y = px[1] - l.rise;
        let a = l.colour[3];
        let points = if l.adjusted {
            oxide_hour_data::language::GlobalLanguage::default()
                .adjust_font_size(l.points as i32, size[0] as i32)
                .max(1) as u32
        } else {
            l.points
        };
        // `Create_GDI_Font`: `-MulDiv(points, 96, 72)` pixels per em.
        let em = ((points * 96 + 36) / 72) as f32;
        let (atlas, texture) = if l.serif {
            (crate::font::serif_atlas(), crate::font::SERIF_FONT_TEXTURE)
        } else {
            (crate::font::atlas(), crate::font::FONT_TEXTURE)
        };
        if let Some((atlas, face)) = atlas.and_then(|f| Some((f, f.face_at(em)?))) {
            // `DisplayString::draw`: the string's cell from its top left,
            // the drop shadow a pixel down and right first.
            let x = px[0] - (cell_width(face, &l.text) / 2.0).trunc();
            let shadow = [0.0, 0.0, 0.0, a];
            draw_cell(
                frame,
                (atlas, texture),
                face,
                x + 1.0,
                y + 1.0,
                &l.text,
                shadow,
            );
            draw_cell(frame, (atlas, texture), face, x, y, &l.text, l.colour);
            continue;
        }
        let x = px[0] - (HudFrame::text_width(&l.text, TEXT_SCALE) / 2.0).trunc();
        frame.text(x + 1.0, y + 1.0, TEXT_SCALE, &l.text, [0.0, 0.0, 0.0, a]);
        frame.text(x, y, TEXT_SCALE, &l.text, l.colour);
    }
}

/// `getWidth`: the glyphs' whole pixel advances, as `FontCharsClass`
/// keeps them (no kerning).
pub(crate) fn cell_width(face: &crate::font::Face, text: &str) -> f32 {
    text.chars()
        .map(|c| glyph(face, c).map_or(0.0, |g| g.advance.round()))
        .sum()
}

fn glyph(face: &crate::font::Face, c: char) -> Option<&crate::font::Glyph> {
    face.glyphs.get(&c).or(face.glyphs.get(&'?'))
}

/// `Render2DSentenceClass`: each glyph unscaled at whole pixels, the
/// baseline the font's ascent below the cell's top.
pub(crate) fn draw_cell(
    frame: &mut HudFrame,
    (atlas, texture): (&crate::font::Atlas, u32),
    face: &crate::font::Face,
    x: f32,
    y: f32,
    text: &str,
    colour: [f32; 4],
) {
    let (aw, ah) = (atlas.width as f32, atlas.height as f32);
    let baseline = y.round() + face.ascent;
    let mut pen = x.round();
    for c in text.chars() {
        let Some(g) = glyph(face, c) else {
            continue;
        };
        if g.rect[2] > 0 {
            let [gx, gy, gw, gh] = g.rect.map(|v| v as f32);
            frame.screen_quad(
                texture,
                [
                    pen + g.offset[0].floor(),
                    baseline + g.offset[1].floor(),
                    gw,
                    gh,
                ],
                [gx / aw, gy / ah],
                [(gx + gw) / aw, (gy + gh) / ah],
                colour,
            );
        }
        pen += g.advance.round();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floating_text_rises_then_fades_by_a_growing_amount() {
        let mut t = FloatingTexts::new(None);
        t.list.push(Floating {
            text: "$75".into(),
            at: [0.0; 3],
            color: 0xff00_ff00,
            frame_count: 0,
            frame_timeout: 100 + FLOATING_TEXT_TIMEOUT,
        });
        let mut now = 100;
        let mut frames = 0;
        while !t.list.is_empty() {
            now += 1;
            frames += 1;
            t.update(now);
            if frames == 20 {
                // Ten frames past the timeout, one off the alpha.
                assert_eq!(t.list[0].color >> 24, 254);
                assert_eq!(t.list[0].frame_count, 20);
            }
        }
        // 255 is gone seven tens of frames past the timeout, at most.
        assert!((80..=90).contains(&frames), "{frames}");
    }

    /// `addFloatingText` sets no font: its display string keeps the
    /// default, `DefaultDisplayStringFont` (Times New Roman 12, not
    /// adjusted), not `DEBUG_addFloatingText`'s Arial 8.
    #[test]
    fn floating_text_is_in_the_default_display_string_font() {
        let mut t = FloatingTexts::new(None);
        t.list.push(Floating {
            text: "$20".into(),
            at: [0.0; 3],
            color: 0xff43_68fe,
            frame_count: 0,
            frame_timeout: 10,
        });
        let mut labels = Vec::new();
        t.labels(&mut labels);
        let l = &labels[0];
        assert_eq!((l.points, l.adjusted, l.serif), (12, false, true));
    }
}
