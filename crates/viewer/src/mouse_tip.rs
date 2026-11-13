//! The cursor tooltip over an object: `InGameUI::createMouseoverHint` names
//! the moused-over object (its `DisplayName`, a warehouse's remaining
//! money and, in a multiplayer game, a playable side's player) in the
//! owner's colour, and `Mouse::drawTooltip` shows it beside the cursor once
//! the mouse has kept still for `TooltipDelayTime`, the text swept out in
//! the highlight colour over `TooltipFillTime`. The style is `Mouse.ini`'s.

use crate::hud::HudFrame;
use iron_dunes_data::color::RgbaColorInt;
use iron_dunes_data::mouse::Mouse;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::object::ObjectId;

/// `drawTooltip`'s `HIGHLIGHT_WIDTH`.
const HIGHLIGHT_WIDTH: i32 = 15;
/// The tooltip font's pixels per font pixel, and its line height.
const SCALE: f32 = 1.5;
const LINE: f32 = 13.0;

/// `Mouse.ini`'s tooltip settings.
#[derive(Debug, Clone, PartialEq)]
pub struct Style {
    pub delay_ms: u64,
    pub fill_ms: u64,
    pub animate_background: bool,
    pub text: [u8; 4],
    pub highlight: [u8; 4],
    pub shadow: [u8; 4],
    pub background: [u8; 4],
    pub border: [u8; 4],
    /// `m_tooltipWidth`: the wrap width over the screen's width.
    pub width: f32,
    pub alt_text: bool,
    pub alt_back: bool,
    pub adjust_alt: bool,
}

fn bytes(c: &RgbaColorInt) -> [u8; 4] {
    [c.red, c.green, c.blue, c.alpha].map(|v| v.clamp(0, 255) as u8)
}

impl Style {
    pub fn of(mouse: &Mouse) -> Self {
        Self {
            delay_ms: mouse.tooltip_delay_time.max(0) as u64,
            fill_ms: mouse.tooltip_fill_time.max(1) as u64,
            animate_background: mouse.tooltip_animate_background,
            text: bytes(&mouse.tooltip_color_text),
            highlight: bytes(&mouse.tooltip_color_highlight),
            shadow: bytes(&mouse.tooltip_color_shadow),
            background: bytes(&mouse.tooltip_color_background),
            border: bytes(&mouse.tooltip_color_border),
            width: mouse.tooltip_width,
            alt_text: mouse.use_tooltip_alt_text_color,
            alt_back: mouse.use_tooltip_alt_back_color,
            adjust_alt: mouse.adjust_tooltip_alt_color,
        }
    }

    /// `Mouse.ini` (its `Default\` copy first), else `Mouse::Mouse`'s
    /// defaults.
    pub fn load(fs: &mut FileSystem) -> Self {
        let mut data = iron_dunes_data::GameData::default();
        for name in [
            &b"Data\\INI\\Default\\Mouse.ini"[..],
            b"Data\\INI\\Mouse.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
        }
        Self::of(&data.mouse)
    }

    /// `setCursorTooltip`'s text and background colours for an object
    /// whose indicator colour is `rgb`.
    pub fn colours(&self, rgb: [u8; 3]) -> ([u8; 4], [u8; 4]) {
        // `RGBColor::setFromInt`, then `REAL_TO_INT`'s truncation.
        let real = rgb.map(|c| f32::from(c) / 255.0);
        let mut text = self.text;
        if self.alt_text {
            for i in 0..3 {
                text[i] = if self.adjust_alt {
                    ((real[i] + 1.0) * 255.0 / 2.0) as i32 as u8
                } else {
                    (real[i] * 255.0) as i32 as u8
                };
            }
        }
        let mut back = self.background;
        if self.alt_back {
            for i in 0..3 {
                back[i] = if self.adjust_alt {
                    (real[i] * 255.0 * 0.5) as i32 as u8
                } else {
                    (real[i] * 255.0) as i32 as u8
                };
            }
        }
        (text, back)
    }
}

/// What the logic says of the moused-over object.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectTip {
    pub id: ObjectId,
    pub text: String,
    /// `getIndicatorColor`.
    pub colour: [u8; 3],
}

/// `Mouse`'s tooltip timing: `m_stillTime`, `m_displayTooltip`,
/// `m_highlightPos` and `m_highlightUpdateStart`, in milliseconds.
#[derive(Debug, Clone, Default)]
pub struct Timer {
    still: u64,
    display: bool,
    highlight: i32,
    highlight_start: u64,
    /// The moused-over object last frame (`resetTooltipDelay` on change).
    last: Option<ObjectId>,
}

impl Timer {
    /// `Mouse::update` for a frame at `now`: the delay since the mouse
    /// last moved or the moused-over object changed.
    pub fn update(&mut self, style: &Style, now: u64, moved: bool, over: Option<ObjectId>) {
        if over != self.last {
            self.last = over;
            self.still = now;
        }
        if now.saturating_sub(self.still) >= style.delay_ms {
            if !self.display {
                self.highlight = 0;
                self.highlight_start = now;
            }
            self.display = true;
        } else {
            self.display = false;
        }
        if moved {
            self.still = now;
        }
    }

    /// `Mouse::drawTooltip`: the box right of the cursor (or left and up at
    /// the screen's edges), its text drawn up to the highlight sweep and
    /// the sweep's last `HIGHLIGHT_WIDTH` pixels in the highlight colour.
    pub fn draw(
        &mut self,
        frame: &mut HudFrame,
        style: &Style,
        tip: &ObjectTip,
        cursor: [f32; 2],
        screen: [f32; 2],
        now: u64,
    ) {
        if !self.display || tip.text.is_empty() {
            return;
        }
        let wrap = (screen[0] * style.width) as i32;
        let wrap = if wrap < 10 {
            120
        } else {
            wrap.min(screen[0] as i32)
        };
        let lines = crate::controlbar::wrap(&tip.text, SCALE, wrap as f32);
        let width = lines
            .iter()
            .map(|l| HudFrame::text_width(l, SCALE).ceil() as i32)
            .max()
            .unwrap_or(0);
        let height = (lines.len() as f32 * LINE) as i32;
        let mut x = cursor[0] as i32 + 20;
        let mut y = cursor[1] as i32;
        if x + width + 4 > screen[0] as i32 {
            x -= 20 + width;
        }
        if y + height + 4 > screen[1] as i32 {
            y -= height;
        }
        let (text, back) = style.colours(tip.colour);
        let box_width = if style.animate_background {
            width.min(self.highlight)
        } else {
            width
        };
        let (fx, fy) = (x as f32, y as f32);
        frame.rect(
            fx,
            fy,
            (box_width + 2) as f32,
            (height + 2) as f32,
            rgba(back),
        );
        frame.frame(
            fx,
            fy,
            (box_width + 2) as f32,
            (height + 2) as f32,
            1.0,
            rgba(style.border),
        );
        let left = (x + 2) as f32;
        let sweep = left + self.highlight as f32;
        for (i, line) in lines.iter().enumerate() {
            let ly = (y + 1) as f32 + i as f32 * LINE;
            clipped_text(frame, left, ly, line, [left, sweep], text, style.shadow);
            let band = [sweep - HIGHLIGHT_WIDTH as f32, sweep];
            clipped_text(frame, left, ly, line, band, style.highlight, style.shadow);
        }
        if self.highlight < width + HIGHLIGHT_WIDTH {
            let elapsed = now.saturating_sub(self.highlight_start);
            self.highlight = (width as u64 * elapsed / style.fill_ms) as i32;
        }
    }
}

fn rgba(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// The glyphs of `text` at `(x, y)` whose middles fall in the clip span,
/// over a drop shadow one pixel down and right.
fn clipped_text(
    frame: &mut HudFrame,
    x: f32,
    y: f32,
    text: &str,
    clip: [f32; 2],
    colour: [u8; 4],
    shadow: [u8; 4],
) {
    if clip[1] <= clip[0] {
        return;
    }
    let mut buf = [0u8; 4];
    for (at, c) in text.char_indices() {
        let start = x + HudFrame::text_width(&text[..at], SCALE);
        let s = c.encode_utf8(&mut buf);
        let middle = start + HudFrame::text_width(s, SCALE) / 2.0;
        if c == ' ' || middle < clip[0] || middle >= clip[1] {
            continue;
        }
        frame.text(start + 1.0, y + 1.0, SCALE, s, rgba(shadow));
        frame.text(start, y, SCALE, s, rgba(colour));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Mouse.ini`'s retail tooltip block.
    fn retail() -> Style {
        Style {
            delay_ms: 800,
            fill_ms: 250,
            animate_background: false,
            text: [220, 220, 220, 255],
            highlight: [255, 255, 0, 255],
            shadow: [0, 0, 0, 255],
            background: [20, 20, 20, 255],
            border: [60, 60, 155, 255],
            width: 0.2,
            alt_text: false,
            alt_back: true,
            adjust_alt: true,
        }
    }

    #[test]
    fn the_back_is_the_owner_colour_halved() {
        let (text, back) = retail().colours([255, 100, 0]);
        assert_eq!(text, [220, 220, 220, 255]);
        assert_eq!(back, [127, 50, 0, 255]);
    }

    #[test]
    fn the_tooltip_waits_for_the_delay_after_the_last_move() {
        let style = retail();
        let mut t = Timer::default();
        t.update(&style, 1000, false, Some(7));
        assert!(!t.display);
        t.update(&style, 1700, true, Some(7));
        assert!(!t.display);
        // 800 ms after the move.
        t.update(&style, 2499, false, Some(7));
        assert!(!t.display);
        t.update(&style, 2500, false, Some(7));
        assert!(t.display);
        // Another object resets the delay.
        t.update(&style, 2600, false, Some(8));
        assert!(!t.display);
    }

    #[test]
    fn the_highlight_sweeps_over_the_fill_time() {
        let style = retail();
        let mut t = Timer::default();
        t.update(&style, 0, false, Some(1));
        t.update(&style, 800, false, Some(1));
        let tip = ObjectTip {
            id: 1,
            text: "Ranger".into(),
            colour: [0, 0, 255],
        };
        let mut frame = HudFrame::new(800.0, 600.0, false);
        t.draw(
            &mut frame,
            &style,
            &tip,
            [100.0, 100.0],
            [800.0, 600.0],
            800,
        );
        assert_eq!(t.highlight, 0);
        // The box and its outline, but no text yet.
        assert!(!frame.is_empty());
        t.draw(
            &mut frame,
            &style,
            &tip,
            [100.0, 100.0],
            [800.0, 600.0],
            925,
        );
        let width = HudFrame::text_width("Ranger", SCALE).ceil() as i32;
        assert_eq!(t.highlight, width / 2);
    }
}
