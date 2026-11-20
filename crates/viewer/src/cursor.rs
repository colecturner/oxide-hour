//! The mouse cursors: retail's Windows cursors (`GlobalData::m_winCursors`
//! is on by default, so `W3DMouse` hands each cursor to `Win32Mouse`).
//!
//! - `Mouse.ini`'s `MouseCursor <name>` blocks name each cursor's
//!   `Texture`; `Win32Mouse::initCursorResources` loads
//!   `Data\Cursors\<Texture>.ANI`, or `<Texture><n>.ANI` for each of a
//!   cursor's `Directions`.
//! - An `.ANI` is a RIFF `ACON`: `anih` (frame and step counts, the default
//!   rate in 1/60 s jiffies), optional `rate` and `seq `, and a `fram` list
//!   of `.CUR` images (hotspot in the directory entry, a bitmap with its
//!   AND mask).
//! - `W3DMouse::setCursorDirection`: while scrolling, a directional
//!   cursor's frame is the scroll direction on the screen, frame 0 pointing
//!   right and going clockwise.
//! - `InGameUI::createCommandHint` and `updateCursor` pick the cursor from
//!   what a click would do ([`for_hint`]).

use crate::context::Hint;
use oxide_hour_formats::vfs::FileSystem;
use std::collections::HashMap;

/// One frame of a cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub width: u16,
    pub height: u16,
    pub hotspot: (u16, u16),
    pub rgba: Vec<u8>,
}

/// An animated cursor: its frames and the steps through them, each with
/// its time in milliseconds.
#[derive(Debug, Clone, PartialEq)]
pub struct Animated {
    pub frames: Vec<Frame>,
    pub steps: Vec<(usize, u32)>,
}

impl Animated {
    /// The frame shown `ms` milliseconds into the animation.
    pub fn frame_at(&self, ms: u64) -> usize {
        let total: u64 = self.steps.iter().map(|&(_, t)| u64::from(t)).sum();
        if total == 0 {
            return self.steps.first().map_or(0, |s| s.0);
        }
        let mut t = ms % total;
        for &(frame, time) in &self.steps {
            if t < u64::from(time) {
                return frame;
            }
            t -= u64::from(time);
        }
        self.steps.last().map_or(0, |s| s.0)
    }
}

fn u16_at(d: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(i..i + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(i..i + 4)?.try_into().ok()?))
}

/// The first image of a `.CUR` (or `.ICO`) file.
pub fn parse_cur(d: &[u8]) -> Option<Frame> {
    let count = u16_at(d, 4)?;
    if count == 0 {
        return None;
    }
    let (w, h) = (*d.get(6)?, *d.get(7)?);
    let hotspot = (u16_at(d, 10)?, u16_at(d, 12)?);
    let offset = u32_at(d, 18)? as usize;
    let bmp = d.get(offset..)?;
    if bmp.starts_with(b"\x89PNG") {
        // Not used by the game's cursors.
        return None;
    }
    let header = u32_at(bmp, 0)? as usize;
    let width = u32_at(bmp, 4)? as usize;
    // The height counts the XOR image and the AND mask.
    let height = (u32_at(bmp, 8)? as i32).unsigned_abs() as usize / 2;
    let bits = u16_at(bmp, 14)? as usize;
    let used = u32_at(bmp, 32)? as usize;
    let width = if width == 0 {
        usize::from(w).max(256)
    } else {
        width
    };
    let height = if height == 0 {
        usize::from(h).max(256)
    } else {
        height
    };
    let palette_len = if bits <= 8 {
        if used == 0 {
            1 << bits
        } else {
            used
        }
    } else {
        0
    };
    let palette = bmp.get(header..header + palette_len * 4)?;
    let xor_stride = (width * bits).div_ceil(32) * 4;
    let and_stride = width.div_ceil(32) * 4;
    let xor = bmp.get(header + palette_len * 4..)?;
    let and = xor.get(xor_stride * height..)?;
    let mut rgba = vec![0u8; width * height * 4];
    for y in 0..height {
        // Bottom-up rows.
        let row = height - 1 - y;
        let xr = xor.get(row * xor_stride..(row + 1) * xor_stride)?;
        let ar = and.get(row * and_stride..(row + 1) * and_stride);
        for x in 0..width {
            let (b, g, r, mut a) = match bits {
                32 => (xr[x * 4], xr[x * 4 + 1], xr[x * 4 + 2], xr[x * 4 + 3]),
                24 => (xr[x * 3], xr[x * 3 + 1], xr[x * 3 + 2], 255),
                1 | 4 | 8 => {
                    let bit = x * bits;
                    let byte = xr[bit / 8];
                    let shift = 8 - bits - bit % 8;
                    let i = usize::from(byte >> shift) & ((1 << bits) - 1);
                    let p = palette.get(i * 4..i * 4 + 4)?;
                    (p[0], p[1], p[2], 255)
                }
                _ => return None,
            };
            if bits != 32 {
                // A set AND bit is see-through.
                let masked = ar.is_some_and(|ar| ar[x / 8] & (0x80 >> (x % 8)) != 0);
                if masked {
                    a = 0;
                }
            }
            let o = (y * width + x) * 4;
            rgba[o..o + 4].copy_from_slice(&[r, g, b, a]);
        }
    }
    Some(Frame {
        width: width as u16,
        height: height as u16,
        hotspot,
        rgba,
    })
}

/// An `.ANI` file, or a lone `.CUR` image.
pub fn parse_ani(d: &[u8]) -> Option<Animated> {
    if !(d.starts_with(b"RIFF") && d.get(8..12) == Some(b"ACON")) {
        let frame = parse_cur(d)?;
        return Some(Animated {
            frames: vec![frame],
            steps: vec![(0, 0)],
        });
    }
    let mut frames = Vec::new();
    let (mut steps_n, mut rate) = (0usize, 10u32);
    let mut rates: Option<Vec<u32>> = None;
    let mut seq: Option<Vec<u32>> = None;
    fn walk(d: &[u8], mut i: usize, end: usize, f: &mut dyn FnMut(&[u8; 4], &[u8])) -> Option<()> {
        while i + 8 <= end {
            let id: [u8; 4] = d.get(i..i + 4)?.try_into().ok()?;
            let size = u32_at(d, i + 4)? as usize;
            let body = d.get(i + 8..(i + 8 + size).min(end))?;
            if &id == b"LIST" {
                walk(d, i + 12, i + 8 + size, f)?;
            } else {
                f(&id, body);
            }
            i += 8 + size + (size & 1);
        }
        Some(())
    }
    walk(d, 12, d.len(), &mut |id, body| match id {
        b"anih" => {
            steps_n = u32_at(body, 8).unwrap_or(0) as usize;
            rate = u32_at(body, 28).unwrap_or(10);
        }
        b"rate" => {
            rates = Some(
                body.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect(),
            )
        }
        b"seq " => {
            seq = Some(
                body.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect(),
            )
        }
        b"icon" => {
            if let Some(f) = parse_cur(body) {
                frames.push(f);
            }
        }
        _ => {}
    })?;
    if frames.is_empty() {
        return None;
    }
    let n = if steps_n == 0 { frames.len() } else { steps_n };
    let steps = (0..n)
        .map(|s| {
            let frame = seq
                .as_ref()
                .and_then(|q| q.get(s))
                .map_or(s, |&f| f as usize)
                .min(frames.len() - 1);
            let jiffies = rates
                .as_ref()
                .and_then(|r| r.get(s))
                .copied()
                .unwrap_or(rate);
            (frame, jiffies * 1000 / 60)
        })
        .collect();
    Some(Animated { frames, steps })
}

/// `Mouse.ini`'s `MouseCursor` blocks: name to texture and directions.
pub fn parse_mouse_ini(text: &str) -> HashMap<String, (String, u32)> {
    let mut out = HashMap::new();
    let mut current: Option<(String, String, u32)> = None;
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        let mut words = line.split_whitespace();
        match words.next() {
            Some(w) if w.eq_ignore_ascii_case("MouseCursor") => {
                if let Some(name) = words.next() {
                    current = Some((name.to_ascii_lowercase(), String::new(), 1));
                }
            }
            Some(w) if w.eq_ignore_ascii_case("End") => {
                if let Some((name, texture, dirs)) = current.take() {
                    if !texture.is_empty() {
                        out.insert(name, (texture, dirs));
                    }
                }
            }
            Some(_) => {
                if let (Some(c), Some((key, value))) = (current.as_mut(), line.split_once('=')) {
                    let (key, value) = (key.trim(), value.trim());
                    if key.eq_ignore_ascii_case("Texture") {
                        c.1 = value.to_owned();
                    } else if key.eq_ignore_ascii_case("Directions") {
                        c.2 = value.parse().unwrap_or(1).max(1);
                    }
                }
            }
            None => {}
        }
    }
    out
}

/// Every cursor `Mouse.ini` names, by lowercase name, one animation per
/// direction.
pub fn load(fs: &mut FileSystem) -> HashMap<String, Vec<Animated>> {
    let mut ini = Vec::new();
    if !matches!(fs.copy(b"Data\\INI\\Mouse.ini", &mut ini), Ok(Some(_))) {
        return HashMap::new();
    }
    let mut out = HashMap::new();
    let mut files: HashMap<String, Option<Animated>> = HashMap::new();
    for (name, (texture, dirs)) in parse_mouse_ini(&String::from_utf8_lossy(&ini)) {
        let mut all = Vec::new();
        for d in 0..dirs {
            let file = if dirs > 1 {
                format!("Data\\Cursors\\{texture}{d}.ANI")
            } else {
                format!("Data\\Cursors\\{texture}.ANI")
            };
            let loaded = files
                .entry(file.to_ascii_lowercase())
                .or_insert_with(|| {
                    let mut bytes = Vec::new();
                    match fs.copy(file.as_bytes(), &mut bytes) {
                        Ok(Some(_)) => parse_ani(&bytes),
                        _ => None,
                    }
                })
                .clone();
            match loaded {
                Some(a) => all.push(a),
                None => break,
            }
        }
        if all.len() == dirs as usize {
            out.insert(name, all);
        }
    }
    out
}

/// What the cursor knows of the mouse's place.
#[derive(Debug, Clone, Copy, Default)]
pub struct Situation<'a> {
    /// Over the command bar or another opaque window.
    pub under_window: bool,
    /// The human's own selectable object is under the cursor.
    pub over_own: bool,
    /// What a click would select is under the cursor: a click with no
    /// command for it shows `Mouse::SELECTING` there when
    /// `CanSelectDrawable(draw, FALSE)` (`SelectionXlat.cpp:549-595`),
    /// whoever owns it.
    pub over_selectable: bool,
    pub has_selection: bool,
    /// A target mode's button cursors (`CursorName`, `InvalidCursorName`).
    pub command: Option<(&'a str, &'a str)>,
    pub placing: bool,
    /// The screen scroll (x right, y down), when scrolling.
    pub scroll: Option<[f32; 2]>,
}

/// `InGameUI::createCommandHint` and `updateCursor`: the cursor's name and
/// direction for what a click would do.
pub fn for_hint(hint: Hint, s: &Situation<'_>) -> (String, Option<[f32; 2]>) {
    if let Some(scroll) = s.scroll {
        return ("scroll".into(), Some(scroll));
    }
    let name = if s.under_window {
        "arrow"
    } else if s.placing {
        // `MOUSEMODE_BUILD_PLACE`: `Build`/`InvalidBuild` have no cursor in
        // Mouse.ini, so the arrow stays.
        "arrow"
    } else if let Some((valid, invalid)) = s.command {
        let chosen = if hint == Hint::Invalid {
            invalid
        } else {
            valid
        };
        return (
            if chosen.is_empty() {
                // `Mouse::CROSS` is the `Target` cursor.
                "target".into()
            } else {
                chosen.to_ascii_lowercase()
            },
            None,
        );
    } else if !s.has_selection {
        if s.over_selectable {
            "select"
        } else {
            "arrow"
        }
    } else {
        match hint {
            Hint::Nothing => {
                if s.over_selectable {
                    "select"
                } else {
                    "arrow"
                }
            }
            Hint::Move | Hint::AttackMove | Hint::RallyPoint if s.over_own => "select",
            Hint::Move | Hint::Salvage => "move",
            Hint::AttackMove => "attackmove",
            Hint::RallyPoint => "setrallypoint",
            Hint::Waypoint => "waypoint",
            Hint::Attack => "attackobj",
            Hint::ForceAttack => "forceattackobj",
            Hint::ForceAttackGround => "forceattackground",
            Hint::GetRepaired => "getrepaired",
            Hint::Dock => "dock",
            Hint::GetHealed => "gethealed",
            Hint::Repair => "dorepair",
            Hint::Resume => "resumeconstruction",
            Hint::Enter => "enterfriendly",
            Hint::Hijack | Hint::CarBomb | Hint::Sabotage => "enteraggressive",
            Hint::Capture => "capturebuilding",
            Hint::Hack => "hack",
            Hint::Invalid => "genericinvalid",
            Hint::Special | Hint::Weapon | Hint::Guard | Hint::CombatDrop | Hint::Evacuate => {
                "target"
            }
        }
    };
    (name.into(), None)
}

/// `W3DMouse::setCursorDirection`: the frame for a screen scroll, 0
/// pointing right and going clockwise.
pub fn direction(scroll: [f32; 2], directions: usize) -> usize {
    if directions <= 1 || (scroll[0] == 0.0 && scroll[1] == 0.0) {
        return 0;
    }
    let theta = scroll[1].atan2(scroll[0]).rem_euclid(std::f32::consts::TAU);
    let d = (theta / (std::f32::consts::TAU / directions as f32) + 0.5) as usize;
    if d >= directions {
        0
    } else {
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2x2 4-bit cursor: palette 0 black, 1 white; the AND mask clears
    /// the top-right pixel.
    fn cur() -> Vec<u8> {
        let mut d = vec![0, 0, 2, 0, 1, 0];
        d.extend_from_slice(&[2, 2, 0, 0, 1, 0, 1, 0]);
        let bmp_len = 40 + 16 * 4 + 2 * 4 + 2 * 4;
        d.extend_from_slice(&(bmp_len as u32).to_le_bytes());
        d.extend_from_slice(&22u32.to_le_bytes());
        // BITMAPINFOHEADER.
        d.extend_from_slice(&40u32.to_le_bytes());
        d.extend_from_slice(&2u32.to_le_bytes());
        d.extend_from_slice(&4u32.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&4u16.to_le_bytes());
        d.extend_from_slice(&[0; 16]);
        d.extend_from_slice(&0u32.to_le_bytes());
        d.extend_from_slice(&0u32.to_le_bytes());
        let mut palette = vec![0u8; 16 * 4];
        palette[4..8].copy_from_slice(&[255, 255, 255, 0]);
        d.extend_from_slice(&palette);
        // XOR rows, bottom first: bottom "1 0", top "0 1".
        d.extend_from_slice(&[0x10, 0, 0, 0]);
        d.extend_from_slice(&[0x01, 0, 0, 0]);
        // AND rows, bottom first: bottom clear, top-right masked.
        d.extend_from_slice(&[0x00, 0, 0, 0]);
        d.extend_from_slice(&[0x40, 0, 0, 0]);
        d
    }

    #[test]
    fn a_cursor_image_decodes_top_down_with_its_mask_and_hotspot() {
        let f = parse_cur(&cur()).expect("decodes");
        assert_eq!((f.width, f.height, f.hotspot), (2, 2, (1, 1)));
        let px = |x: usize, y: usize| &f.rgba[(y * 2 + x) * 4..(y * 2 + x) * 4 + 4];
        assert_eq!(px(0, 0), [0, 0, 0, 255]);
        assert_eq!(px(1, 0)[3], 0);
        assert_eq!(px(0, 1), [255, 255, 255, 255]);
        assert_eq!(px(1, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn an_animation_follows_its_sequence_and_rates() {
        let icon = cur();
        let mut fram = b"fram".to_vec();
        for _ in 0..2 {
            fram.extend_from_slice(b"icon");
            fram.extend_from_slice(&(icon.len() as u32).to_le_bytes());
            fram.extend_from_slice(&icon);
        }
        let mut body = b"ACON".to_vec();
        body.extend_from_slice(b"anih");
        body.extend_from_slice(&36u32.to_le_bytes());
        for v in [36u32, 2, 3, 0, 0, 0, 0, 6, 3] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        body.extend_from_slice(b"seq ");
        body.extend_from_slice(&12u32.to_le_bytes());
        for v in [0u32, 1, 0] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        body.extend_from_slice(b"LIST");
        body.extend_from_slice(&(fram.len() as u32).to_le_bytes());
        body.extend_from_slice(&fram);
        let mut d = b"RIFF".to_vec();
        d.extend_from_slice(&(body.len() as u32).to_le_bytes());
        d.extend_from_slice(&body);
        let a = parse_ani(&d).expect("parses");
        assert_eq!(a.frames.len(), 2);
        // Six jiffies a step: 100 ms.
        assert_eq!(a.steps, vec![(0, 100), (1, 100), (0, 100)]);
        assert_eq!(a.frame_at(150), 1);
        assert_eq!(a.frame_at(250), 0);
        assert_eq!(a.frame_at(350), 0);
    }

    #[test]
    fn the_scroll_direction_goes_clockwise_from_right() {
        assert_eq!(direction([1.0, 0.0], 8), 0);
        assert_eq!(direction([0.0, 1.0], 8), 2);
        assert_eq!(direction([-1.0, 0.0], 8), 4);
        assert_eq!(direction([0.0, -1.0], 8), 6);
        assert_eq!(direction([1.0, -0.05], 8), 0);
    }

    #[test]
    fn hints_pick_retail_cursors() {
        let s = Situation {
            has_selection: true,
            ..Situation::default()
        };
        assert_eq!(for_hint(Hint::Attack, &s).0, "attackobj");
        assert_eq!(for_hint(Hint::Hijack, &s).0, "enteraggressive");
        let over = Situation {
            over_own: true,
            ..s
        };
        assert_eq!(for_hint(Hint::Move, &over).0, "select");
        let mode = Situation {
            command: Some(("Guard", "GenericInvalid")),
            ..s
        };
        assert_eq!(for_hint(Hint::Invalid, &mode).0, "genericinvalid");
        assert_eq!(for_hint(Hint::Guard, &mode).0, "guard");
    }

    #[test]
    fn an_enemy_that_a_click_would_select_shows_the_select_cursor() {
        // Nothing selected, or a selection with no command for it (an
        // enemy's, whose orders `evaluateContextCommand` refuses).
        let enemy = Situation {
            over_selectable: true,
            ..Situation::default()
        };
        assert_eq!(for_hint(Hint::Nothing, &enemy).0, "select");
        let held = Situation {
            has_selection: true,
            ..enemy
        };
        assert_eq!(for_hint(Hint::Nothing, &held).0, "select");
        // A command over it still wins.
        assert_eq!(for_hint(Hint::Attack, &held).0, "attackobj");
        assert_eq!(for_hint(Hint::Nothing, &Situation::default()).0, "arrow");
    }
}
