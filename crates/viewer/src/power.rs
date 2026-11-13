// Based on EA's W3DControlBar.cpp (W3DPowerDraw) and ControlBarScheme.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The control bar's power meter, `W3DPowerDraw`: a logarithmic bar of
//! `PowerPoint` pieces as long as the production, coloured by how close the
//! consumption is, and the `PowerBarSlider` needle at the consumption.

use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;

use crate::controlbar::ImageLoader;
use crate::hud::{HudFrame, ImageRef};

/// A mapped image and its `ImageSize`.
#[derive(Debug, Clone, Copy)]
pub struct Piece {
    pub image: ImageRef,
    pub size: [i32; 2],
}

/// Everything the meter needs that does not change during a game.
#[derive(Debug, Clone)]
pub struct PowerBar {
    /// The scheme's `PowerBarUL`, `PowerBarLR` and `ScreenCreationRes`.
    pub ul: [i32; 2],
    pub lr: [i32; 2],
    pub resolution: [i32; 2],
    /// `PowerPointG`, `PowerPointY` and `PowerPointR`.
    pub points: [Option<Piece>; 3],
    pub slider: Option<Piece>,
    /// `GlobalData`'s `PowerBarBase`, `PowerBarIntervals` and
    /// `PowerBarYellowRange`.
    pub base: i32,
    pub intervals: f32,
    pub yellow_range: i32,
}

/// The `PowerBarUL`/`LR` of the `ControlBarScheme` that
/// `setControlBarSchemeByPlayer` picks for `side`: the first scheme of
/// that side (no case) with the largest `ScreenCreationRes` width, else
/// `Default`; a player without a side is an `Observer`.
pub fn scheme_rect(text: &str, side: &str) -> Option<([i32; 2], [i32; 2], [i32; 2])> {
    #[derive(Default, Clone)]
    struct Scheme {
        name: String,
        side: String,
        res: [i32; 2],
        ul: [i32; 2],
        lr: [i32; 2],
    }
    let side = if side.is_empty() { "Observer" } else { side };
    let mut schemes: Vec<Scheme> = Vec::new();
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        let mut words = line.split_whitespace();
        let Some(key) = words.next() else {
            continue;
        };
        let rest: Vec<&str> = words.collect();
        let xy = || {
            let mut v = [0; 2];
            for w in &rest {
                if let Some(n) = w.strip_prefix("X:") {
                    v[0] = n.parse().unwrap_or(0);
                } else if let Some(n) = w.strip_prefix("Y:") {
                    v[1] = n.parse().unwrap_or(0);
                }
            }
            v
        };
        if key.eq_ignore_ascii_case("ControlBarScheme") {
            let name = rest.first().copied().unwrap_or("").to_string();
            // `INI_LOAD_OVERWRITE`: a scheme of the same name is replaced.
            schemes.retain(|s| !s.name.eq_ignore_ascii_case(&name));
            schemes.push(Scheme {
                name,
                ..Scheme::default()
            });
            continue;
        }
        let Some(s) = schemes.last_mut() else {
            continue;
        };
        match key {
            "ScreenCreationRes" => s.res = xy(),
            "Side" => s.side = rest.first().copied().unwrap_or("").to_string(),
            "PowerBarUL" => s.ul = xy(),
            "PowerBarLR" => s.lr = xy(),
            _ => {}
        }
    }
    let mut best: Option<&Scheme> = None;
    for s in schemes.iter().filter(|s| s.side.eq_ignore_ascii_case(side)) {
        if best.is_none_or(|b| b.res[0] < s.res[0]) {
            best = Some(s);
        }
    }
    let best = best.or_else(|| schemes.iter().find(|s| s.name == "Default"))?;
    Some((best.ul, best.lr, best.res))
}

impl PowerBar {
    pub fn load(fs: &mut FileSystem, images: &mut ImageLoader, side: &str) -> Option<PowerBar> {
        let mut text = String::new();
        for name in [
            &b"Data\\INI\\Default\\ControlBarScheme.ini"[..],
            b"Data\\INI\\ControlBarScheme.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                text.push_str(&String::from_utf8_lossy(&bytes));
                text.push('\n');
            }
        }
        let (ul, lr, resolution) = scheme_rect(&text, side)?;
        let mut piece = |name: &[u8]| {
            images.find_sized(fs, name).map(|(image, size)| Piece {
                image,
                size: [size[0] as i32, size[1] as i32],
            })
        };
        let points = [
            piece(b"PowerPointG"),
            piece(b"PowerPointY"),
            piece(b"PowerPointR"),
        ];
        let slider = piece(b"PowerBarSlider");
        let mut data = iron_dunes_data::GameData::default();
        for name in [
            &b"Data\\INI\\Default\\GameData.ini"[..],
            b"Data\\INI\\GameData.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
        }
        let global = &data.global_data;
        Some(PowerBar {
            ul,
            lr,
            resolution,
            points,
            slider,
            base: global.power_bar_base,
            intervals: global.power_bar_intervals,
            yellow_range: global.power_bar_yellow_range,
        })
    }

    /// The window's screen position and size: `ControlBarScheme::init`
    /// scales the scheme's corners by the display over its creation
    /// resolution, each truncated to the window's integers.
    pub fn window(&self, display: [f32; 2]) -> ([i32; 2], [i32; 2]) {
        let mult = [
            display[0] / self.resolution[0].max(1) as f32,
            display[1] / self.resolution[1].max(1) as f32,
        ];
        let pos = [
            (self.ul[0] as f32 * mult[0]) as i32,
            (self.ul[1] as f32 * mult[1]) as i32,
        ];
        let size = [
            ((self.lr[0] - self.ul[0]) as f32 * mult[0]) as i32,
            ((self.lr[1] - self.ul[1]) as f32 * mult[1]) as i32,
        ];
        (pos, size)
    }
}

/// Which `PowerPoint` the bar is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Colour {
    Green = 0,
    Yellow = 1,
    Red = 2,
}

/// Yellow when the consumption is within `PowerBarYellowRange` below the
/// production (inclusive of equal), red above it, else green.
pub fn colour(production: i32, consumption: i32, delta: i32) -> Colour {
    if consumption > production - delta && consumption <= production {
        Colour::Yellow
    } else if consumption > production {
        Colour::Red
    } else {
        Colour::Green
    }
}

/// `logN(value, base) * (size.x / intervals)` as `W3DPowerDraw` truncates
/// it: `(Real)log10(value) / log10(base)` in double, the product in
/// single. `log10(0)` is minus infinity, which the x87 conversion turns
/// into `INT_MIN` (as Rust's saturating cast does).
pub fn range(value: f32, base: i32, intervals: f32, width: i32) -> i32 {
    let log = (f64::from(value).log10() as f32) as f64 / f64::from(base).log10();
    ((log as f32) * (width as f32 / intervals)) as i32
}

/// The meter's quads: whole pieces, the last piece clipped to the
/// window's end, and the needle.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Meter {
    pub pieces: Vec<[i32; 4]>,
    /// The piece after the whole ones and the region it is clipped to.
    pub clipped: Option<([i32; 4], [i32; 4])>,
    pub needle: Option<[i32; 4]>,
}

/// `W3DPowerDraw`'s layout for a window at `pos`, `size`; each quad is
/// `[x0, y0, x1, y1]`.
#[allow(clippy::too_many_arguments)]
pub fn meter(
    production: i32,
    consumption: i32,
    pos: [i32; 2],
    size: [i32; 2],
    piece_width: i32,
    slider: [i32; 2],
    base: i32,
    intervals: f32,
) -> Meter {
    let mut meter = Meter::default();
    let range = range(production as f32, base, intervals, size[0]).min(size[0]);
    let mut center_width = range;
    if center_width > 0 && piece_width > 0 {
        let pieces = center_width / piece_width;
        let mut x = pos[0];
        let (y0, y1) = (pos[1], pos[1] + size[1]);
        for _ in 0..pieces {
            meter.pieces.push([x, y0, x + piece_width, y1]);
            x += piece_width;
        }
        // The next piece, clipped to the window's end (not the range's): the
        // bar rounds up to a whole piece.
        center_width = pos[0] + size[0] - x;
        if center_width > 0 {
            meter.clipped = Some(([x, y0, x + piece_width, y1], [x, y0, pos[0] + size[0], y1]));
        }
    }
    // `Log(1) == 0`, but one unit of power used still shows.
    let needle_at = if consumption == 1 {
        1.5
    } else {
        consumption as f32
    };
    let range = self::range(needle_at, base, intervals, size[0]);
    if center_width <= 0 && range <= 0 {
        return meter;
    }
    let (mut x0, mut x1) = if range >= size[0] {
        (pos[0] + size[0] - slider[0], pos[0] + size[0])
    } else {
        (
            pos[0] + range - slider[0] / 2,
            pos[0] + range + slider[0] / 2,
        )
    };
    if x0 <= pos[0] {
        x0 = pos[0];
        x1 = pos[0] + slider[0];
    }
    meter.needle = Some([x0, pos[1] + size[1] - slider[1], x1, pos[1] + size[1]]);
    meter
}

/// Draws the meter in the window at `pos`, `size`.
pub fn draw(
    frame: &mut HudFrame,
    bar: &PowerBar,
    pos: [i32; 2],
    size: [i32; 2],
    power: (i32, i32),
) {
    let (production, consumption) = power;
    let colour = colour(production, consumption, bar.yellow_range);
    let (Some(point), Some(slider)) = (bar.points[colour as usize], bar.slider) else {
        return;
    };
    let m = meter(
        production,
        consumption,
        pos,
        size,
        point.size[0],
        slider.size,
        bar.base,
        bar.intervals,
    );
    let quad = |frame: &mut HudFrame, image: &ImageRef, q: [i32; 4]| {
        let [x0, y0, x1, y1] = q.map(|v| v as f32);
        frame.image(image, x0, y0, x1 - x0, y1 - y0, [1.0; 4]);
    };
    for q in &m.pieces {
        quad(frame, &point.image, *q);
    }
    if let Some((q, clip)) = m.clipped {
        // The clip only cuts the right edge: draw that share of the image.
        let full = (q[2] - q[0]).max(1) as f32;
        let shown = (clip[2] - q[0]).min(q[2] - q[0]) as f32;
        let mut image = point.image;
        image.hi[0] = image.lo[0] + (image.hi[0] - image.lo[0]) * shown / full;
        quad(frame, &image, [q[0], q[1], q[0] + shown as i32, q[3]]);
    }
    if let Some(q) = m.needle {
        quad(frame, &slider.image, q);
    }
}

/// `CONTROLBAR:PowerDescription` formatted with the production and the
/// consumption (its `%d`s in order); the label's `\n` breaks the line.
pub fn description(format: &str, power: (i32, i32)) -> String {
    let mut out = String::new();
    let mut values = [power.0, power.1].into_iter();
    let mut rest = format;
    while let Some(at) = rest.find("%d") {
        out.push_str(&rest[..at]);
        out.push_str(&values.next().map_or(String::new(), |v| v.to_string()));
        rest = &rest[at + 2..];
    }
    out.push_str(rest);
    out.replace("\\n", "\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCHEMES: &str = "\
ControlBarScheme America8x6
  ScreenCreationRes X:800 Y:600
  Side America
  PowerBarUL X:260 Y:470 ; a comment
  PowerBarLR X:538 Y:476
End
ControlBarScheme China8x6
  ScreenCreationRes X:800 Y:600
  Side China
  PowerBarUL X:260 Y:469
  PowerBarLR X:538 Y:475
End
ControlBarScheme Default
  ScreenCreationRes X:800 Y:600
  PowerBarUL X:256 Y:466
  PowerBarLR X:542 Y:481
End
";

    #[test]
    fn the_scheme_follows_the_side_and_falls_back_to_default() {
        let america = ([260, 470], [538, 476], [800, 600]);
        assert_eq!(scheme_rect(SCHEMES, "America"), Some(america));
        assert_eq!(scheme_rect(SCHEMES, "aMERICA"), Some(america));
        assert_eq!(
            scheme_rect(SCHEMES, "China"),
            Some(([260, 469], [538, 475], [800, 600]))
        );
        assert_eq!(
            scheme_rect(SCHEMES, "GLA"),
            Some(([256, 466], [542, 481], [800, 600]))
        );
    }

    #[test]
    fn the_colour_turns_yellow_within_the_range_and_red_above() {
        assert_eq!(colour(10, 0, 5), Colour::Green);
        assert_eq!(colour(10, 5, 5), Colour::Green);
        assert_eq!(colour(10, 6, 5), Colour::Yellow);
        assert_eq!(colour(10, 10, 5), Colour::Yellow);
        assert_eq!(colour(10, 11, 5), Colour::Red);
        assert_eq!(colour(0, 0, 5), Colour::Yellow);
    }

    #[test]
    fn the_range_is_logarithmic_and_truncated() {
        // 7^3 fills the 278 pixel window at three intervals.
        assert_eq!(range(343.0, 7, 3.0, 278), 278);
        assert_eq!(range(7.0, 7, 3.0, 278), 92);
        assert_eq!(range(1.0, 7, 3.0, 278), 0);
        assert_eq!(range(0.0, 7, 3.0, 278), i32::MIN);
        // 10 power: log7(10) = 1.1833 -> 109.6.
        assert_eq!(range(10.0, 7, 3.0, 278), 109);
    }

    #[test]
    fn the_meter_rounds_the_bar_up_and_places_the_needle() {
        let m = meter(10, 5, [260, 470], [278, 6], 6, [11, 6], 7, 3.0);
        // 109 pixels: 18 whole pieces, then one clipped to the window end.
        assert_eq!(m.pieces.len(), 18);
        assert_eq!(m.pieces[0], [260, 470, 266, 476]);
        assert_eq!(
            m.clipped,
            Some(([368, 470, 374, 476], [368, 470, 538, 476]))
        );
        // log7(5) * 92.67 = 76.
        let r = range(5.0, 7, 3.0, 278);
        assert_eq!(m.needle, Some([260 + r - 5, 470, 260 + r + 5, 476]));
    }

    #[test]
    fn no_power_draws_nothing_and_one_used_still_shows() {
        let m = meter(0, 0, [0, 0], [278, 6], 6, [11, 6], 7, 3.0);
        assert_eq!(m, Meter::default());
        // No production, one used: the needle at log7(1.5), 19 pixels in.
        let m = meter(0, 1, [0, 0], [278, 6], 6, [11, 6], 7, 3.0);
        assert!(m.pieces.is_empty() && m.clipped.is_none());
        assert_eq!(m.needle, Some([14, 0, 24, 6]));
        // Over-consumption pins the needle to the window's end.
        let m = meter(400, 1000, [0, 0], [278, 6], 6, [11, 6], 7, 3.0);
        assert_eq!(m.needle, Some([267, 0, 278, 6]));
        assert_eq!(m.pieces.len(), 46);
        assert_eq!(m.clipped, Some(([276, 0, 282, 6], [276, 0, 278, 6])));
    }

    #[test]
    fn the_description_takes_production_then_consumption() {
        assert_eq!(
            description("Current Power: %d \\n Required Power: %d", (10, 4)),
            "Current Power: 10 \n Required Power: 4"
        );
    }

    #[test]
    fn the_window_scales_the_scheme() {
        let bar = PowerBar {
            ul: [260, 470],
            lr: [538, 476],
            resolution: [800, 600],
            points: [None; 3],
            slider: None,
            base: 7,
            intervals: 3.0,
            yellow_range: 5,
        };
        assert_eq!(bar.window([1280.0, 720.0]), ([416, 564], [444, 7]));
        assert_eq!(bar.window([800.0, 600.0]), ([260, 470], [278, 6]));
    }
}
