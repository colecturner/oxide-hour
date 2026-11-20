//! The end of a `play` game, as `VictoryConditions` decides it: once a
//! single alliance is left (`m_singleAllianceRemaining`), the human has won
//! unless it is among the defeated (`m_isDefeated`); a defeated human has
//! lost at once. The window only reads those fields.
//!
//! The skirmish scripts then run `ScriptActions::doVictory` or `doDefeat`,
//! which open `Menus/Victorious.wnd` or `Menus/Defeat.wnd`: a blue panel
//! holding the `Victorious` or `Defeated` image, laid out at its
//! `CREATIONRESOLUTION` and scaled to the screen (`parseScreenRect`), each
//! window drawn by `W3DGameWinDefaultDraw`. When the end-game timer
//! runs out, the score screen (`crate::score`) takes its place.

use crate::controlbar::ImageLoader;
use crate::hud::{HudFrame, ImageRef};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::script_engine::ScriptEngine;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Outcome {
    Victory,
    Defeat,
}

impl Outcome {
    pub fn label(self) -> &'static str {
        match self {
            Outcome::Victory => "VICTORY",
            Outcome::Defeat => "DEFEAT",
        }
    }

    /// The window `doVictory` or `doDefeat` opens.
    pub fn window(self) -> &'static [u8] {
        match self {
            Outcome::Victory => b"Window\\Menus\\Victorious.wnd",
            Outcome::Defeat => b"Window\\Menus\\Defeat.wnd",
        }
    }
}

/// The human's outcome, or `None` while the game goes on.
pub fn outcome(single_alliance_remaining: bool, human_defeated: bool) -> Option<Outcome> {
    if human_defeated {
        Some(Outcome::Defeat)
    } else if single_alliance_remaining {
        Some(Outcome::Victory)
    } else {
        None
    }
}

/// A single player mission's outcome: no `VictoryConditions` run outside
/// a multiplayer game, so only the map's scripts end it, by `VICTORY` or
/// `DEFEAT` (`doVictory`, `doDefeat`), which start the end-game timer
/// whose end clears the game for the score screen. `LOCALDEFEAT` leaves
/// the game running and ends nothing.
pub fn script_outcome(scripts: Option<&ScriptEngine>) -> Option<Outcome> {
    let scripts = scripts?;
    if scripts.end_game_timer < 0 {
        return None;
    }
    scripts.victorious.map(|won| {
        if won {
            Outcome::Victory
        } else {
            Outcome::Defeat
        }
    })
}

/// `GAME_COLOR_UNDEFINED`: white at zero alpha.
pub(crate) const COLOR_UNDEFINED: [u8; 4] = [255, 255, 255, 0];

/// One `WINDOW` of a `.wnd` script, as the default draw needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct WndWindow {
    /// `SCREENRECT`'s `UPPERLEFT` and `BOTTOMRIGHT`.
    pub rect: [i32; 4],
    /// `CREATIONRESOLUTION`.
    pub resolution: [i32; 2],
    /// `WIN_STATUS_ENABLED` and `WIN_STATUS_IMAGE`.
    pub enabled: bool,
    pub image_status: bool,
    /// `ENABLEDDRAWDATA`'s first image (`NoImage` is none), colour and
    /// border colour.
    pub image: Option<Vec<u8>>,
    pub color: [u8; 4],
    pub border: [u8; 4],
    /// `NAME`, `WINDOWTYPE` and `WIN_STATUS_HIDDEN`.
    pub name: String,
    pub kind: String,
    pub hidden: bool,
    /// `TEXT` (a string label, or the text itself), `TEXTCOLOR`'s
    /// `ENABLED` colour, `STATICTEXTDATA`'s `CENTERED` and the font size.
    pub text: String,
    pub text_color: [u8; 4],
    pub centered: bool,
    pub font_size: i32,
    /// Every `ENABLEDDRAWDATA` image, `None` for `NoImage`.
    pub images: Vec<Option<Vec<u8>>>,
    /// `DRAWCALLBACK = "W3DNoDraw"`: the window draws nothing of its own.
    pub no_draw: bool,
}

/// The numbers after `key:` in a statement.
fn numbers_after(statement: &str, key: &str) -> Vec<i32> {
    let Some(at) = statement.find(key) else {
        return Vec::new();
    };
    statement[at + key.len()..]
        .split([',', ';'])
        .next()
        .unwrap_or("")
        .split_whitespace()
        .filter_map(|n| n.parse().ok())
        .collect()
}

fn colour(values: &[i32]) -> [u8; 4] {
    match values {
        [r, g, b, a] => [*r, *g, *b, *a].map(|v| v.clamp(0, 255) as u8),
        _ => COLOR_UNDEFINED,
    }
}

/// The text between a statement's first pair of quotes.
fn quoted(v: &str) -> String {
    let mut parts = v.split('"');
    parts.next();
    parts.next().unwrap_or("").to_string()
}

/// The windows of a `.wnd` script, parents before their children.
pub fn parse_wnd(text: &str) -> Vec<WndWindow> {
    let mut windows = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut statement = String::new();
    for line in text.lines() {
        let line = line.trim();
        match line {
            "WINDOW" => {
                open.push(windows.len());
                windows.push(WndWindow {
                    rect: [0; 4],
                    resolution: [800, 600],
                    enabled: false,
                    image_status: false,
                    image: None,
                    color: COLOR_UNDEFINED,
                    border: COLOR_UNDEFINED,
                    name: String::new(),
                    kind: String::new(),
                    hidden: false,
                    text: String::new(),
                    text_color: COLOR_UNDEFINED,
                    centered: false,
                    font_size: 0,
                    images: Vec::new(),
                    no_draw: false,
                });
                continue;
            }
            "END" => {
                open.pop();
                continue;
            }
            "CHILD" | "ENDALLCHILDREN" | "" => continue,
            _ => {}
        }
        statement.push_str(line);
        statement.push(' ');
        if !line.ends_with(';') {
            continue;
        }
        let s = std::mem::take(&mut statement);
        let Some(&current) = open.last() else {
            continue;
        };
        let w = &mut windows[current];
        let s = s.trim();
        if s.starts_with("SCREENRECT") {
            let ul = numbers_after(s, "UPPERLEFT:");
            let br = numbers_after(s, "BOTTOMRIGHT:");
            let res = numbers_after(s, "CREATIONRESOLUTION:");
            if let ([x0, y0], [x1, y1]) = (&ul[..], &br[..]) {
                w.rect = [*x0, *y0, *x1, *y1];
            }
            if let [rx, ry] = res[..] {
                w.resolution = [rx, ry];
            }
        } else if let Some(status) = s.strip_prefix("STATUS =") {
            let flags: Vec<&str> = status
                .trim_end_matches(';')
                .split('+')
                .map(str::trim)
                .collect();
            w.enabled = flags.contains(&"ENABLED");
            w.image_status = flags.contains(&"IMAGE");
            w.hidden = flags.contains(&"HIDDEN");
        } else if let Some(v) = s.strip_prefix("NAME =") {
            w.name = quoted(v);
        } else if let Some(v) = s.strip_prefix("DRAWCALLBACK =") {
            w.no_draw = quoted(v) == "W3DNoDraw";
        } else if let Some(v) = s.strip_prefix("WINDOWTYPE =") {
            w.kind = v.trim().trim_end_matches(';').trim().to_string();
        } else if let Some(v) = s.strip_prefix("TEXT =") {
            w.text = quoted(v);
        } else if s.starts_with("TEXTCOLOR =") {
            w.text_color = colour(&numbers_after(s, "ENABLED:"));
        } else if s.starts_with("STATICTEXTDATA =") {
            w.centered = numbers_after(s, "CENTERED:") == [1];
        } else if s.starts_with("FONT =") {
            w.font_size = numbers_after(s, "SIZE:").first().copied().unwrap_or(0);
        } else if let Some(data) = s.strip_prefix("ENABLEDDRAWDATA =") {
            w.images = data
                .split("IMAGE:")
                .skip(1)
                .map(|r| r.split(',').next().unwrap_or("").trim())
                .map(|n| (!n.is_empty() && n != "NoImage").then(|| n.as_bytes().to_vec()))
                .collect();
            let image = data
                .trim()
                .strip_prefix("IMAGE:")
                .and_then(|r| r.split(',').next())
                .map(str::trim)
                .filter(|n| !n.is_empty() && *n != "NoImage");
            w.image = image.map(|n| n.as_bytes().to_vec());
            w.color = colour(&numbers_after(data, "COLOR:"));
            w.border = colour(&numbers_after(data, "BORDERCOLOR:"));
        }
    }
    windows
}

/// `parseScreenRect`: the rectangle at the screen's size.
pub fn scaled_rect(w: &WndWindow, width: f32, height: f32) -> [i32; 4] {
    let x_scale = width / w.resolution[0].max(1) as f32;
    let y_scale = height / w.resolution[1].max(1) as f32;
    [
        (w.rect[0] as f32 * x_scale) as i32,
        (w.rect[1] as f32 * y_scale) as i32,
        (w.rect[2] as f32 * x_scale) as i32,
        (w.rect[3] as f32 * y_scale) as i32,
    ]
}

/// An outcome's window and its images.
#[derive(Debug, Clone, Default)]
pub struct EndScreen {
    pub windows: Vec<(WndWindow, Option<ImageRef>)>,
}

impl EndScreen {
    /// The outcome's `.wnd`, its images found among the mapped images.
    pub fn load(outcome: Outcome, fs: &mut FileSystem, images: &mut ImageLoader) -> Option<Self> {
        let mut bytes = Vec::new();
        if !matches!(fs.copy(outcome.window(), &mut bytes), Ok(Some(_))) {
            return None;
        }
        let windows: Vec<_> = parse_wnd(&String::from_utf8_lossy(&bytes))
            .into_iter()
            .map(|w| {
                let image = w.image.as_deref().and_then(|n| images.find(fs, n));
                (w, image)
            })
            .collect();
        (!windows.is_empty()).then_some(Self { windows })
    }
}

pub(crate) fn rgba(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// `W3DGameWinDefaultDraw` of an enabled, unhilited window: its image, or
/// its border and its fill one pixel inside.
pub(crate) fn draw_window(
    frame: &mut HudFrame,
    w: &WndWindow,
    image: Option<&ImageRef>,
    r: [i32; 4],
) {
    if w.no_draw {
        return;
    }
    let [x0, y0, x1, y1] = r.map(|v| v as f32);
    let (cw, ch) = (x1 - x0, y1 - y0);
    if w.image_status {
        if let Some(image) = image {
            frame.image(image, x0, y0, cw, ch, [1.0, 1.0, 1.0, 1.0]);
        }
        return;
    }
    if w.border != COLOR_UNDEFINED {
        frame.frame(x0, y0, cw, ch, 1.0, rgba(w.border));
    }
    if w.color != COLOR_UNDEFINED {
        frame.rect(x0 + 1.0, y0 + 1.0, cw - 2.0, ch - 2.0, rgba(w.color));
    }
}

/// The outcome's window (else its name in large letters) and how to leave.
pub fn draw(
    frame: &mut HudFrame,
    outcome: Outcome,
    screen: Option<&EndScreen>,
    width: f32,
    height: f32,
    seconds: u32,
) {
    let mut bottom = height * 0.38;
    match screen {
        Some(screen) => {
            for (w, image) in &screen.windows {
                let r = scaled_rect(w, width, height);
                draw_window(frame, w, image.as_ref(), r);
                bottom = bottom.max(r[3] as f32);
            }
        }
        None => {
            let colour = match outcome {
                Outcome::Victory => [1.0, 0.85, 0.25, 1.0],
                Outcome::Defeat => [0.95, 0.25, 0.2, 1.0],
            };
            let label = outcome.label();
            let scale = (width / 160.0).clamp(4.0, 12.0);
            let w = HudFrame::text_width(label, scale);
            frame.text((width - w) / 2.0, bottom, scale, label, colour);
            bottom += scale * 8.0;
        }
    }
    let note = format!(
        "GAME OVER AT {}:{:02}  -  PRESS ESC TO LEAVE",
        seconds / 60,
        seconds % 60
    );
    let small = 2.0;
    let nw = HudFrame::text_width(&note, small);
    let y = bottom + 12.0;
    frame.rect(
        (width - nw) / 2.0 - 6.0,
        y - 4.0,
        nw + 12.0,
        22.0,
        [0.0, 0.0, 0.0, 0.6],
    );
    frame.text((width - nw) / 2.0, y, small, &note, [0.9, 0.9, 0.9, 1.0]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_no_draw_window_draws_nothing_of_its_own() {
        let w = parse_wnd(
            "WINDOW\n  NAME = \"ScoreScreen.wnd:GadgetParent\";\n  STATUS = ENABLED;\n  \
             DRAWCALLBACK = \"W3DNoDraw\";\n  ENABLEDDRAWDATA = IMAGE: NoImage, COLOR: 0 0 0 0, \
             BORDERCOLOR: 1 0 124 255;\nEND\nWINDOW\n  DRAWCALLBACK = \"[None]\";\nEND\n",
        );
        assert!(w[0].no_draw, "W3DNoDraw");
        assert_eq!(w[0].border, [1, 0, 124, 255]);
        assert!(!w[1].no_draw);
    }

    const VICTORIOUS: &str = r#"FILE_VERSION = 2;
STARTLAYOUTBLOCK
  LAYOUTINIT = [None];
ENDLAYOUTBLOCK
WINDOW
  WINDOWTYPE = USER;
  SCREENRECT = UPPERLEFT: 96 120,
               BOTTOMRIGHT: 702 345,
               CREATIONRESOLUTION: 800 600;
  NAME = "Victorious.wnd:";
  STATUS = ENABLED;
  ENABLEDDRAWDATA = IMAGE: NoImage, COLOR: 47 55 168 255, BORDERCOLOR: 47 55 168 255,
                    IMAGE: NoImage, COLOR: 255 255 255 0, BORDERCOLOR: 255 255 255 0;
  CHILD
  WINDOW
    WINDOWTYPE = USER;
    SCREENRECT = UPPERLEFT: 99 123,
                 BOTTOMRIGHT: 699 342,
                 CREATIONRESOLUTION: 800 600;
    STATUS = ENABLED+IMAGE;
    ENABLEDDRAWDATA = IMAGE: Victorious, COLOR: 0 0 128 255, BORDERCOLOR: 254 254 254 255,
                      IMAGE: NoImage, COLOR: 255 255 255 0, BORDERCOLOR: 255 255 255 0;
  END
  ENDALLCHILDREN
END
"#;

    #[test]
    fn the_outcome_follows_the_victory_conditions() {
        assert_eq!(outcome(false, false), None);
        assert_eq!(outcome(true, false), Some(Outcome::Victory));
        assert_eq!(outcome(true, true), Some(Outcome::Defeat));
        // Eliminated while others still fight: lost already.
        assert_eq!(outcome(false, true), Some(Outcome::Defeat));
    }

    #[test]
    fn the_wnd_gives_the_panel_and_its_image() {
        let windows = parse_wnd(VICTORIOUS);
        assert_eq!(windows.len(), 2);
        let (panel, image) = (&windows[0], &windows[1]);
        assert_eq!(panel.rect, [96, 120, 702, 345]);
        assert!(panel.enabled && !panel.image_status);
        assert_eq!(panel.image, None);
        assert_eq!(panel.color, [47, 55, 168, 255]);
        assert_eq!(image.rect, [99, 123, 699, 342]);
        assert!(image.image_status);
        assert_eq!(image.image.as_deref(), Some(&b"Victorious"[..]));
        // Scaled from 800x600 to 1280x800, truncated.
        assert_eq!(scaled_rect(image, 1280.0, 800.0), [158, 164, 1118, 456]);
    }

    #[test]
    fn both_retail_windows_load_with_their_images() {
        // Needs the game's install; skipped without it.
        let Ok(mut fs) =
            oxide_hour_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
        else {
            return;
        };
        let mut images = ImageLoader::new(&mut fs);
        for outcome in [Outcome::Victory, Outcome::Defeat] {
            let screen = EndScreen::load(outcome, &mut fs, &mut images).expect("the window");
            assert_eq!(screen.windows.len(), 2, "{outcome:?}");
            assert!(screen.windows[1].0.image_status);
            assert!(screen.windows[1].1.is_some(), "{outcome:?}'s image");
        }
    }

    #[test]
    fn the_overlay_draws() {
        let mut frame = HudFrame::new(1280.0, 800.0, false);
        draw(&mut frame, Outcome::Victory, None, 1280.0, 800.0, 75);
        assert!(!frame.is_empty());
        let screen = EndScreen {
            windows: parse_wnd(VICTORIOUS)
                .into_iter()
                .map(|w| (w, None))
                .collect(),
        };
        let mut frame = HudFrame::new(1280.0, 800.0, false);
        draw(
            &mut frame,
            Outcome::Defeat,
            Some(&screen),
            1280.0,
            800.0,
            75,
        );
        assert!(!frame.is_empty());
    }
}
