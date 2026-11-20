// Based on EA's Credits.cpp (CreditsManager::update, draw, addText) and
// CreditsMenu.cpp (CreditsMenuInit, CreditsMenuUpdate, CreditsMenuInput).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The main menu's CREDITS screen (`CreditsMenu.wnd`): `Credits.ini`'s
//! lines scrolled over black at `Language.ini`'s credits fonts, as
//! `CreditsManager` does, until they have all gone by or ESC is pressed.

use crate::hud::HudFrame;
use oxide_hour_data::credits::{
    Credits, CREDIT_STYLE_BLANK, CREDIT_STYLE_COLUMN, CREDIT_STYLE_NORMAL, CREDIT_STYLE_POSITION,
    CREDIT_STYLE_TITLE,
};
use oxide_hour_data::language::{FontDesc, GlobalLanguage};

/// `CREDIT_SPACE_OFFSET`.
const CREDIT_SPACE_OFFSET: i32 = 2;

/// A line on screen (`m_displayedCreditLineList`).
#[derive(Debug, Clone)]
struct Shown {
    line: usize,
    /// The first string's left edge (`m_pos.x`), its top (`m_pos.y`) and
    /// `m_height`.
    x: i32,
    y: i32,
    height: i32,
    /// The font's point size, already through `adjustFontSize`, and
    /// whether it is bold.
    points: u32,
    bold: bool,
}

/// `CreditsManager`, with each line's text as `getUnicodeString` gives it.
#[derive(Debug, Clone)]
pub struct CreditsRoll {
    credits: Credits,
    language: GlobalLanguage,
    texts: Vec<(String, String)>,
    shown: Vec<Shown>,
    next: usize,
    frames: u32,
    finished: bool,
}

impl CreditsRoll {
    /// `CreditsManager::load` and `init`: `credits` and `language` as read
    /// from `Credits.ini` and `Language.ini`, `fetch` the game text.
    pub fn new(
        mut credits: Credits,
        language: GlobalLanguage,
        fetch: impl Fn(&[u8]) -> String,
    ) -> Self {
        credits.finish_load();
        let text = |t: &[u8]| {
            if t == b"<BLANK>" {
                String::new()
            } else if t.contains(&b':') {
                fetch(t)
            } else {
                t.iter().map(|&c| char::from(c)).collect()
            }
        };
        let texts = credits
            .lines
            .iter()
            .map(|l| (text(&l.text), text(&l.second_text)))
            .collect();
        CreditsRoll {
            credits,
            language,
            texts,
            shown: Vec::new(),
            next: 0,
            frames: 0,
            finished: false,
        }
    }

    /// `isFinished`: every line has gone by.
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    fn font(&self, style: i32) -> &FontDesc {
        match style {
            CREDIT_STYLE_TITLE => &self.language.credits_title_font,
            CREDIT_STYLE_POSITION => &self.language.credits_position_font,
            _ => &self.language.credits_normal_font,
        }
    }

    fn points(&self, style: i32, width: i32) -> u32 {
        let size = self.font(style).size;
        self.language.adjust_font_size(size, width).max(1) as u32
    }

    /// `CreditsManager::update`, once a shell update on a `width` by
    /// `height` display.
    pub fn update(&mut self, width: i32, height: i32) {
        if self.finished {
            return;
        }
        self.frames += 1;
        if !self
            .frames
            .is_multiple_of(self.credits.scroll_rate_per_frames.max(1) as u32)
        {
            return;
        }
        let down = self.credits.scroll_down;
        let (start, end) = if down { (0, height) } else { (height, 0) };
        let offset_start = if down { -1 } else { 0 };
        let offset_end = if down { 0 } else { 1 };
        let direction = if down { 1 } else { -1 };
        let (mut y, mut y_test, mut last_height) = (0, 0, 0);
        let rate = self.credits.scroll_rate;
        self.shown.retain_mut(|line| {
            line.y += rate * direction;
            y = line.y;
            last_height = line.height;
            y_test = y + (last_height + CREDIT_SPACE_OFFSET) * offset_end;
            !((down && y_test > end) || (!down && y_test < end))
        });
        // Is it time to add a new string?
        if !((down && y_test >= start) || (!down && y_test <= start)) {
            return;
        }
        if self.shown.is_empty() && self.next == self.credits.lines.len() {
            self.finished = true;
        }
        let Some(line) = self.credits.lines.get(self.next) else {
            return;
        };
        let style = line.style;
        let (first, second) = &self.texts[self.next];
        let points = self.points(style, width);
        let bold = self.font(style).bold;
        let (x, height) = match style {
            CREDIT_STYLE_BLANK => (0, self.normal_font_height(width)),
            CREDIT_STYLE_COLUMN if first.is_empty() && second.is_empty() => (0, 0),
            _ => {
                // The second string, when there is one, sets the height
                // last, as `update` does.
                let text = if style == CREDIT_STYLE_COLUMN && !second.is_empty() {
                    second
                } else {
                    first
                };
                let (w, h) = string_size(text, points, bold);
                (width / 2 - w / 2, h)
            }
        };
        self.shown.push(Shown {
            line: self.next,
            x,
            y: start + height * offset_start,
            height,
            points,
            bold,
        });
        self.next += 1;
    }

    /// `m_normalFontHeight`: the normal credits font's height.
    fn normal_font_height(&self, width: i32) -> i32 {
        let bold = self.language.credits_normal_font.bold;
        string_size("", self.points(CREDIT_STYLE_NORMAL, width), bold).1
    }

    /// `CreditsManager::draw` on a `width` by `height` display: each line
    /// in its colour, fading out over the top and bottom thirds, with
    /// `DisplayString::draw`'s black drop shadow a pixel down and right.
    pub fn draw(&self, frame: &mut HudFrame, width: f32, height: f32) {
        let (w, h) = (width as i32, height as i32);
        let chunk = h / 3;
        for shown in &self.shown {
            let line = &self.credits.lines[shown.line];
            let perc = if shown.y < chunk || shown.y > chunk * 2 {
                if shown.y < 0 || shown.y > h {
                    0.0
                } else if shown.y < chunk {
                    shown.y as f32 / chunk as f32
                } else {
                    1.0 - (shown.y - 2 * chunk) as f32 / chunk as f32
                }
            } else {
                1.0
            };
            let colour = match line.style {
                CREDIT_STYLE_TITLE => self.credits.title_color,
                CREDIT_STYLE_POSITION => self.credits.position_color,
                _ => self.credits.normal_color,
            };
            let [r, g, b, a] = colour_components(colour);
            // `GameMakeColor(r, g, b, a * perc)`: the alpha truncated.
            let alpha = (a as f32 * perc) as u8 as f32 / 255.0;
            let fg = [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, alpha];
            let (first, second) = &self.texts[shown.line];
            match line.style {
                CREDIT_STYLE_TITLE | CREDIT_STYLE_POSITION | CREDIT_STYLE_NORMAL => {
                    draw_string(frame, first, shown, shown.x, fg);
                }
                CREDIT_STYLE_COLUMN => {
                    let third = w / 3;
                    if !first.is_empty() {
                        let (sw, _) = string_size(first, shown.points, shown.bold);
                        draw_string(frame, first, shown, third - sw / 2, fg);
                    }
                    if !second.is_empty() {
                        let (sw, _) = string_size(second, shown.points, shown.bold);
                        draw_string(frame, second, shown, 2 * third - sw / 2, fg);
                    }
                }
                _ => {}
            }
        }
    }
}

/// `GameGetColorComponents`: a packed ARGB colour's r, g, b and a.
fn colour_components(c: oxide_hour_data::color::Color) -> [u8; 4] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8]
}

/// `DisplayString::getSize`: the glyphs' whole advances across and the
/// font's height (`Create_GDI_Font`: `-MulDiv(points, 96, 72)` pixels per
/// em) down, in the bold face for a bold font ([`crate::font::bold_atlas`]).
/// Without a bold face the regular one is struck twice a pixel apart, so
/// each glyph is a pixel wider.
fn string_size(text: &str, points: u32, bold: bool) -> (i32, i32) {
    let em = ((points * 96 + 36) / 72) as f32;
    let extra = if bold && !has_bold_face() {
        text.chars().count() as i32
    } else {
        0
    };
    match crate::font::atlas_for(bold).and_then(|(a, _)| a.face_at(em)) {
        Some(face) => (
            crate::world_text::cell_width(face, text) as i32 + extra,
            face.height as i32,
        ),
        None => (
            HudFrame::text_width(text, crate::font::point_scale(points)) as i32 + extra,
            em.round() as i32,
        ),
    }
}

/// A bold face to draw bold credits in.
fn has_bold_face() -> bool {
    crate::font::bold_atlas().is_some()
}

/// `DisplayString::draw(x, y, colour, black, 1, 1)`: the shadow first; a
/// bold font in its bold face, else a second stroke a pixel right.
fn draw_string(frame: &mut HudFrame, text: &str, line: &Shown, x: i32, fg: [f32; 4]) {
    if text.is_empty() || fg[3] <= 0.0 {
        return;
    }
    let em = ((line.points * 96 + 36) / 72) as f32;
    let shadow = [0.0, 0.0, 0.0, fg[3]];
    let strokes: &[f32] = if line.bold && !has_bold_face() {
        &[0.0, 1.0]
    } else {
        &[0.0]
    };
    let (x, y) = (x as f32, line.y as f32);
    match crate::font::atlas_for(line.bold).and_then(|(a, t)| Some((a, t, a.face_at(em)?))) {
        Some((atlas, texture, face)) => {
            let font = (atlas, texture);
            // Glyph by glyph, a bold one a pixel wider.
            let spacing = strokes.len() as f32 - 1.0;
            for (offset, colour) in [(1.0, shadow), (0.0, fg)] {
                let mut pen = x + offset;
                for c in text.chars() {
                    let glyph = c.to_string();
                    for dx in strokes {
                        let at = pen + dx;
                        crate::world_text::draw_cell(
                            frame,
                            font,
                            face,
                            at,
                            y + offset,
                            &glyph,
                            colour,
                        );
                    }
                    pen += crate::world_text::cell_width(face, &glyph) + spacing;
                }
            }
        }
        None => {
            let scale = crate::font::point_scale(line.points);
            for dx in strokes {
                frame.text(x + 1.0 + dx, y + 1.0, scale, text, shadow);
            }
            for dx in strokes {
                frame.text(x + dx, y, scale, text, fg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_data::credits::CreditsLine;

    fn roll(lines: &[(i32, &str)]) -> CreditsRoll {
        let mut credits = Credits {
            scroll_rate: 1,
            scroll_rate_per_frames: 1,
            scroll_down: false,
            ..Credits::default()
        };
        credits.lines = lines
            .iter()
            .map(|&(style, text)| CreditsLine {
                style,
                text: text.as_bytes().to_vec(),
                second_text: Vec::new(),
                use_second: false,
                done: false,
            })
            .collect();
        CreditsRoll::new(credits, GlobalLanguage::default(), |_| "fetched".into())
    }

    #[test]
    fn scrolling_up_a_line_enters_at_the_bottom_and_the_roll_ends_after_it_leaves() {
        let mut r = roll(&[(CREDIT_STYLE_TITLE, "A"), (CREDIT_STYLE_NORMAL, "GUI:X")]);
        assert_eq!(r.texts[1].0, "fetched");
        r.update(800, 600);
        assert_eq!(r.shown.len(), 1);
        assert_eq!(r.shown[0].y, 600);
        // The next line waits until the first has moved a line and the
        // space up.
        let h = r.shown[0].height;
        for _ in 0..(h + CREDIT_SPACE_OFFSET) {
            r.update(800, 600);
        }
        assert_eq!(r.shown.len(), 2);
        let mut frames = 0;
        while !r.is_finished() && frames < 10_000 {
            r.update(800, 600);
            frames += 1;
        }
        assert!(r.is_finished());
        assert!(r.shown.is_empty());
    }
}
