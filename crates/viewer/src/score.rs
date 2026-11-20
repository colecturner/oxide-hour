// Based on EA's ScoreScreen.cpp (initSkirmish, grabMultiPlayerInfo,
// populatePlayerInfo, hideWindows) and Menus/ScoreScreen.wnd.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The skirmish score screen `GameLogic::clearGameData` pushes once the
//! end-game timer runs out: each `player<n>` ordered by
//! `ScoreKeeper::calculateScore`, its name in its colour, its units and
//! buildings built, lost and destroyed, its resources and its side icon,
//! laid out as `ScoreScreen.wnd` places them.

use std::collections::BTreeMap;

use iron_dunes_formats::vfs::FileSystem;

use crate::controlbar::ImageLoader;
use crate::endgame::{draw_window, parse_wnd, rgba, scaled_rect, WndWindow, COLOR_UNDEFINED};
use crate::generals::Text;
use crate::hud::{HudFrame, ImageRef};

/// `MAX_SLOTS`.
pub const MAX_SLOTS: usize = 8;

/// One player's row, as `populatePlayerInfo` fills it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The `player<n>` slot it was found as.
    pub slot: usize,
    /// The player's index.
    pub player: usize,
    pub name: String,
    /// `getPlayerColor`.
    pub colour: [u8; 4],
    pub observer: bool,
    pub score: i32,
    /// Units built, lost, destroyed; buildings built, lost, destroyed;
    /// money earned.
    pub values: [i32; 7],
    /// `PlayerTemplate::getSideIconImage`.
    pub side_icon: Option<ImageRef>,
}

/// `grabMultiPlayerInfo`'s order: a map by score, a score already taken
/// moved up by a growing `adder` (and a player whose moved score is taken
/// too replacing that one), read highest first.
pub fn order(rows: Vec<Row>) -> Vec<Row> {
    let mut by_score: BTreeMap<i32, Row> = BTreeMap::new();
    let mut adder = 1;
    for row in rows {
        let mut score = row.score;
        if by_score.contains_key(&score) {
            score = score.wrapping_add(adder);
            adder += 1;
        }
        by_score.insert(score, row);
    }
    by_score.into_values().rev().collect()
}

/// The column windows of a row, in `Row::values` order.
const COLUMNS: [&str; 7] = [
    "StaticTextUnitsBuilt",
    "StaticTextUnitsLost",
    "StaticTextUnitsDestroyed",
    "StaticTextBuildingsBuilt",
    "StaticTextBuildingsLost",
    "StaticTextBuildingsDestroyed",
    "StaticTextResources",
];

/// The windows `initSkirmish` hides, and those no skirmish shows.
const HIDDEN_IN_SKIRMISH: [&str; 7] = [
    "TextEntryChat",
    "ButtonEmote",
    "ChatBoxBorder",
    "ButtonBuddy",
    "ButtonContinue",
    "ListboxChatWindowScoreScreen",
    "StaticTextGameSaveComplete",
];

/// A window, its images with their sizes, and its text.
#[derive(Debug, Clone)]
pub struct Window {
    pub wnd: WndWindow,
    pub images: Vec<Option<(ImageRef, [f32; 2])>>,
    /// `TheGameText->fetch` of the `TEXT` label.
    pub text: String,
    /// Its font's point size and whether a header template gave it (then
    /// through `adjustFontSize`), as the shell's windows.
    pub font: (u32, bool),
}

impl Window {
    /// The scale its text is set at on a `width` wide display.
    fn text_scale(&self, width: f32) -> f32 {
        match self.font {
            (points, true) => crate::font::adjusted_point_scale(points, width),
            (points, false) => crate::font::point_scale(points),
        }
    }
}

/// `ScoreScreen.wnd`, loaded with its images and labels.
#[derive(Debug, Clone)]
pub struct ScoreScreen {
    pub windows: Vec<Window>,
    /// `MutiPlayer_ScoreScreen`, which `grabMultiPlayerInfo` gives the
    /// parent.
    pub backdrop: Option<ImageRef>,
    /// The game was a replay's: `initReplayMultiPlayer` also hides the
    /// academy's tactical analysis, and `ButtonSaveReplay` is hidden.
    pub replay: bool,
    /// `WindowTransitions.ini`'s `ScoreScreenShow`: each window's short
    /// name, style and frame delay.
    pub reveal: Vec<(String, usize, i32)>,
}

/// `TransitionStyleNames`' `COUNTUP`, `TEXTONFRAME` and `SCORESCALEUP`.
const COUNT_UP: usize = 7;
const TEXT_ON_FRAME: usize = 9;
const SCORE_SCALE_UP: usize = 13;
/// `SCORESCALEUPTRANSITION_END` and `COUNTUPTRANSITION_END`.
const SCORE_SCALE_UP_END: i32 = 6;
const COUNT_UP_END: i32 = 30;

/// What `ScoreScreenShow` makes of a window at the group's frame `f`
/// (`TransitionGroup::update` moves it by one a window manager update,
/// the first making 1).
#[derive(Debug, Clone, PartialEq)]
pub enum Revealed {
    /// As without the group.
    Shown,
    /// Hidden by its transition.
    Hidden,
    /// `ScoreScaleUpTransition::draw`'s image grown to this step.
    Growing(i32),
    /// `CountUpTransition`'s count so far.
    Count(i32),
}

/// `CountUpTransition::init`'s step and frame length for a count to `value`.
fn count_up_steps(value: i32) -> (i32, i32) {
    if value < COUNT_UP_END {
        (1, value.min(COUNT_UP_END))
    } else if value / 100 < COUNT_UP_END {
        (100, (value / 100).min(COUNT_UP_END))
    } else {
        (1000, (value / 1000).min(COUNT_UP_END))
    }
}

/// The window `style` with `delay` at the group's frame `f`. A window
/// updates only while `f` lies in `[delay, delay + length]`, and keeps
/// its last state after; `init` ran its `update(START)` backwards, which
/// hid it. `text` is the static text a `COUNTUP` counts to.
pub fn revealed(style: usize, delay: i32, f: i32, text: &str) -> Revealed {
    let local = f - delay;
    match style {
        // `TextOnFrameTransition`: shown by `update(END)`, one frame on.
        TEXT_ON_FRAME => {
            if local >= 1 {
                Revealed::Shown
            } else {
                Revealed::Hidden
            }
        }
        // `ScoreScaleUpTransition`: hidden and drawn growing from the
        // window's centre on frames 1-5, shown at the end.
        SCORE_SCALE_UP => match local {
            l if l >= SCORE_SCALE_UP_END => Revealed::Shown,
            l if l >= 1 => Revealed::Growing(l),
            _ => Revealed::Hidden,
        },
        // `CountUpTransition`: `atoi` of the text; shown from frame 1
        // counting by its step, the full text at its length (at once for
        // a length of 0).
        COUNT_UP => {
            let value = parse_leading_int(text);
            let (step, length) = count_up_steps(value);
            if local < 0 || (local == 0 && length > 0) {
                Revealed::Hidden
            } else if local >= length {
                Revealed::Shown
            } else {
                Revealed::Count((local * step).min(value))
            }
        }
        _ => Revealed::Shown,
    }
}

/// `atoi`.
fn parse_leading_int(text: &str) -> i32 {
    let t = text.trim_start();
    let (sign, digits) = match t.strip_prefix('-') {
        Some(rest) => (-1i64, rest),
        None => (1, t.strip_prefix('+').unwrap_or(t)),
    };
    let mut v: i64 = 0;
    for c in digits.chars() {
        let Some(d) = c.to_digit(10) else { break };
        v = (v * 10 + i64::from(d)).min(i64::from(i32::MAX) + 1);
    }
    (sign * v).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `ScoreScreenShow`'s windows, from `WindowTransitions.ini` as the shell
/// reads it.
fn load_reveal(fs: &mut FileSystem) -> Vec<(String, usize, i32)> {
    let mut bytes = Vec::new();
    let name: &[u8] = b"Data\\INI\\WindowTransitions.ini";
    if !(crate::setup::steam_patch_copy(fs, name, &mut bytes)
        || matches!(fs.copy(name, &mut bytes), Ok(Some(_))))
    {
        return Vec::new();
    }
    let mut data = iron_dunes_data::GameData::default();
    let _ = data.load_ini(&bytes, iron_dunes_formats::ini::LoadType::Overwrite, None);
    data.window_transitions
        .iter()
        .find(|g| g.name.eq_ignore_ascii_case(b"ScoreScreenShow"))
        .map(|g| {
            g.windows
                .iter()
                .filter_map(|w| {
                    let full = String::from_utf8_lossy(&w.win_name);
                    let (layout, name) = full.split_once(':')?;
                    layout
                        .eq_ignore_ascii_case("ScoreScreen.wnd")
                        .then(|| (name.to_owned(), w.style, w.frame_delay))
                })
                .collect()
        })
        .unwrap_or_default()
}

impl ScoreScreen {
    pub fn load(fs: &mut FileSystem, images: &mut ImageLoader, text: &Text) -> Option<Self> {
        let mut bytes = Vec::new();
        if !matches!(
            fs.copy(b"Window\\Menus\\ScoreScreen.wnd", &mut bytes),
            Ok(Some(_))
        ) {
            return None;
        }
        let script = String::from_utf8_lossy(&bytes);
        // The same windows in the same order, with their header templates
        // applied.
        let templates = crate::wnd::header_templates(fs);
        let fonts: Vec<(u32, bool)> = crate::wnd::parse(&script)
            .iter()
            .map(|w| {
                iron_dunes_data::language::find_header_template(
                    &templates,
                    w.header_template.as_bytes(),
                )
                .map_or((w.font_size.max(1) as u32, false), |t| {
                    (t.point.max(1) as u32, true)
                })
            })
            .collect();
        let windows: Vec<Window> = parse_wnd(&script)
            .into_iter()
            .enumerate()
            .map(|(k, wnd)| Window {
                font: fonts
                    .get(k)
                    .copied()
                    .unwrap_or((wnd.font_size.max(1) as u32, false)),
                images: wnd
                    .images
                    .iter()
                    .map(|n| n.as_deref().and_then(|n| images.find_sized(fs, n)))
                    .collect(),
                text: if wnd.text.is_empty() {
                    String::new()
                } else {
                    text.fetch_shown(wnd.text.as_bytes())
                },
                wnd,
            })
            .collect();
        let backdrop = images.find(fs, b"MutiPlayer_ScoreScreen");
        let reveal = load_reveal(fs);
        (!windows.is_empty()).then_some(Self {
            windows,
            backdrop,
            replay: false,
            reveal,
        })
    }
}

/// The window's short name (after `ScoreScreen.wnd:`).
fn short(w: &WndWindow) -> &str {
    w.name.strip_prefix("ScoreScreen.wnd:").unwrap_or(&w.name)
}

/// A row window's slot, the trailing digit of a per-player window.
fn row_slot(name: &str) -> Option<(&str, usize)> {
    let digit = name.chars().last()?.to_digit(10)? as usize;
    let base = &name[..name.len() - 1];
    let per_player = COLUMNS.contains(&base)
        || matches!(
            base,
            "StaticTextPlayer" | "StaticTextObserver" | "GameWindowWinner"
        );
    per_player.then_some((base, digit))
}

/// What a window shows: hidden, or its text (replaced for a row), colour
/// and image.
struct Shown<'a> {
    text: &'a str,
    colour: [u8; 4],
    image: Option<ImageRef>,
}

/// A static text: its text centred down the window and, when `CENTERED`,
/// across it.
fn draw_text(
    frame: &mut HudFrame,
    w: &WndWindow,
    r: [i32; 4],
    text: &str,
    colour: [u8; 4],
    scale: f32,
) {
    if text.is_empty() || colour[3] == 0 {
        return;
    }
    let [x0, y0, x1, y1] = r.map(|v| v as f32);
    // A label's `\n` breaks it into lines, each centred on its own.
    let lines: Vec<&str> = text.split('\n').collect();
    let step = 10.0 * scale;
    let block = 7.0 * scale + step * (lines.len() - 1) as f32;
    let mut y = y0 + ((y1 - y0) - block) / 2.0;
    for line in lines {
        let tw = HudFrame::text_width(line, scale);
        let x = if w.centered {
            x0 + ((x1 - x0) - tw) / 2.0
        } else {
            // `parseStaticTextData`'s `leftMargin` of 7.
            x0 + 7.0
        };
        frame.text(x, y, scale, line, rgba(colour));
        y += step;
    }
}

/// `TEXT_X_OFFSET`.
const TEXT_X_OFFSET: f32 = 5.0;

/// `W3DGadgetListBoxDraw`'s text: each entry, word wrapped to the list's
/// width, from its top at `TEXT_X_OFFSET`, a line apart and one more
/// between entries, clipped to the list (`GSCOLOR_DEFAULT`'s white, as
/// `GadgetListBoxAddEntryText` gives them).
fn draw_entries(frame: &mut HudFrame, r: [i32; 4], entries: &[String], scale: f32) {
    let [x0, y0, x1, y1] = r.map(|v| v as f32);
    let step = 10.0 * scale;
    let width = (x1 - x0) - 2.0 * TEXT_X_OFFSET;
    let mut y = y0;
    for entry in entries {
        for line in crate::controlbar::wrap(entry, scale, width) {
            if y + 7.0 * scale > y1 {
                return;
            }
            frame.text(x0 + TEXT_X_OFFSET, y, scale, &line, [1.0; 4]);
            y += step;
        }
        y += 1.0;
    }
}

/// A push button's image draw: the left and right ends at their width and
/// the centre stretched between, then its label.
fn draw_button(frame: &mut HudFrame, win: &Window, r: [i32; 4], width: f32) {
    let [x0, y0, x1, y1] = r.map(|v| v as f32);
    let (bw, bh, white) = (x1 - x0, y1 - y0, [1.0; 4]);
    let size = |i: usize| win.images.get(i).cloned().flatten();
    // `W3DGadgetPushButtonImageDraw`: with `IMAGE` and a middle image
    // (entry 5), the left end (0) and right end (6) at their own widths
    // and the middle repeated whole between them, the last piece clipped;
    // ends that meet split the button in half.
    let three = match (w_image(win), size(0), size(6), size(5)) {
        (true, Some(l), Some(rt), Some(c)) => Some((l, rt, c)),
        _ => None,
    };
    if let Some(((left, ls), (right, rs), (centre, cs))) = three {
        let left_end = x0 + ls[0];
        let right_start = x0 + bw - rs[0];
        if right_start - left_end <= 0.0 {
            frame.image(&left, x0, y0, bw / 2.0, bh, white);
            frame.image(&right, x0 + bw / 2.0, y0, bw / 2.0, bh, white);
        } else {
            frame.image(&left, x0, y0, ls[0], bh, white);
            frame.image(&right, right_start, y0, rs[0], bh, white);
            let piece = cs[0].max(1.0);
            let mut at = left_end;
            while at < right_start {
                let pw = piece.min(right_start - at);
                let mut part = centre;
                part.hi[0] = part.lo[0] + (centre.hi[0] - centre.lo[0]) * pw / piece;
                frame.image(&part, at, y0, pw, bh, white);
                at += pw;
            }
        }
    } else {
        draw_window(frame, &win.wnd, size(0).map(|i| i.0).as_ref(), r);
    }
    let mut label = win.wnd.clone();
    label.centered = true;
    draw_text(
        frame,
        &label,
        r,
        &win.text.replace('&', ""),
        win.wnd.text_color,
        win.text_scale(width),
    );
}

/// `WIN_STATUS_IMAGE`.
fn w_image(win: &Window) -> bool {
    win.wnd.image_status
}

/// Whether a single player screen shows the window: `finishSinglePlayerInit`
/// shows `ButtonContinue` with its label (`continue_label`), which a
/// skirmish hides.
fn hidden(name: &str, continue_label: Option<&str>, replay: bool) -> bool {
    if name == "ButtonContinue" && continue_label.is_some() {
        return false;
    }
    HIDDEN_IN_SKIRMISH.contains(&name) || (replay && HIDDEN_IN_REPLAY.contains(&name))
}

/// The windows a replay's score screen hides besides the skirmish's.
const HIDDEN_IN_REPLAY: [&str; 3] = [
    "ButtonSaveReplay",
    "ListboxWarschoolAdvice",
    "StaticTextWarSchool",
];

/// The shown push button under `p`, by its short name.
pub fn button_at<'a>(
    screen: &'a ScoreScreen,
    p: [f32; 2],
    width: f32,
    height: f32,
    continue_label: Option<&str>,
) -> Option<&'a str> {
    screen.windows.iter().rev().find_map(|win| {
        let w = &win.wnd;
        let name = short(w);
        if w.kind != "PUSHBUTTON" || w.hidden || hidden(name, continue_label, screen.replay) {
            return None;
        }
        let [x0, y0, x1, y1] = scaled_rect(w, width, height).map(|v| v as f32);
        (p[0] >= x0 && p[0] < x1 && p[1] >= y0 && p[1] < y1).then_some(name)
    })
}

/// The score screen over the whole display; a single player game's
/// `ButtonContinue` reads `continue_label`. `reveal` is the frame
/// `ScoreScreenShow` has reached (`None` once it no longer runs, or for
/// a campaign's screen, which a challenge does not reveal). `advice` is
/// `ListboxWarschoolAdvice`'s entries, the local player's academy tips.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    frame: &mut HudFrame,
    screen: &ScoreScreen,
    rows: &[Row],
    advice: &[String],
    width: f32,
    height: f32,
    continue_label: Option<&str>,
    reveal: Option<i32>,
) {
    let ordered = order(rows.to_vec());
    // The tactical analysis's text, drawn over the windows after it in the
    // list (its grid backdrop) as the original's child list draws last.
    let mut entries = None;
    for win in &screen.windows {
        let w = &win.wnd;
        let name = short(w);
        if w.hidden || hidden(name, continue_label, screen.replay) {
            continue;
        }
        let r = scaled_rect(w, width, height);
        let mut shown = Shown {
            text: &win.text,
            colour: w.text_color,
            image: win.images.first().cloned().flatten().map(|i| i.0),
        };
        let value;
        if let Some((base, slot)) = row_slot(name) {
            // `hideWindows` hides the rows past the player count;
            // `populatePlayerInfo` fills the others in score order.
            let Some(row) = ordered.get(slot) else {
                continue;
            };
            match base {
                "StaticTextObserver" if !row.observer => continue,
                "StaticTextPlayer" => {
                    shown.text = &row.name;
                    shown.colour = row.colour;
                }
                "GameWindowWinner" => {
                    if row.side_icon.is_none() {
                        continue;
                    }
                    shown.image = row.side_icon;
                }
                _ => {
                    if row.observer {
                        continue;
                    }
                    let Some(column) = COLUMNS.iter().position(|c| *c == base) else {
                        continue;
                    };
                    value = row.values[column].to_string();
                    shown.text = &value;
                    shown.colour = row.colour;
                }
            }
        }
        let transition = reveal.and_then(|f| {
            screen
                .reveal
                .iter()
                .find(|(n, _, _)| n.eq_ignore_ascii_case(name))
                .map(|(_, style, delay)| revealed(*style, *delay, f, shown.text))
        });
        let counted;
        match transition {
            Some(Revealed::Hidden) => continue,
            Some(Revealed::Growing(step)) => {
                // `ScoreScaleUpTransition::draw`: the enabled image from
                // the centre, `size / END` more each step.
                if let Some(image) = win.images.first().cloned().flatten().map(|i| i.0) {
                    let (sx, sy) = (r[2] - r[0], r[3] - r[1]);
                    let (cx, cy) = (r[0] + sx / 2, r[1] + sy / 2);
                    let (ix, iy) = (sx / SCORE_SCALE_UP_END, sy / SCORE_SCALE_UP_END);
                    let x = cx - (ix * step) / 2;
                    let y = cy - (iy * step) / 2;
                    frame.image(
                        &image,
                        x as f32,
                        y as f32,
                        (ix * step) as f32,
                        (iy * step) as f32,
                        [1.0; 4],
                    );
                }
                continue;
            }
            Some(Revealed::Count(v)) => {
                counted = v.to_string();
                shown.text = &counted;
            }
            Some(Revealed::Shown) | None => {}
        }
        if name == "ParentScoreScreen" {
            if let Some(backdrop) = screen.backdrop {
                frame.image(
                    &backdrop,
                    r[0] as f32,
                    r[1] as f32,
                    (r[2] - r[0]) as f32,
                    (r[3] - r[1]) as f32,
                    [1.0; 4],
                );
                continue;
            }
        }
        match w.kind.as_str() {
            "PUSHBUTTON" if name == "ButtonContinue" => {
                // `GadgetButtonSetText`.
                let mut labelled = win.clone();
                labelled.text = continue_label.unwrap_or_default().to_owned();
                draw_button(frame, &labelled, r, width)
            }
            "PUSHBUTTON" => draw_button(frame, win, r, width),
            "STATICTEXT" => draw_text(frame, w, r, shown.text, shown.colour, win.text_scale(width)),
            "SCROLLLISTBOX" if name == "ListboxWarschoolAdvice" => {
                if w.image_status || w.color != COLOR_UNDEFINED || w.border != COLOR_UNDEFINED {
                    draw_window(frame, w, shown.image.as_ref(), r);
                }
                entries = Some((r, win.text_scale(width)));
            }
            _ => {
                if w.image_status || w.color != COLOR_UNDEFINED || w.border != COLOR_UNDEFINED {
                    draw_window(frame, w, shown.image.as_ref(), r);
                }
            }
        }
    }
    if let Some((r, scale)) = entries {
        draw_entries(frame, r, advice, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(slot: usize, score: i32) -> Row {
        Row {
            slot,
            player: slot,
            name: format!("P{slot}"),
            colour: [255; 4],
            observer: false,
            score,
            values: [0; 7],
            side_icon: None,
        }
    }

    #[test]
    fn score_screen_show_reveals_the_columns_as_its_transitions_do() {
        use super::{revealed, Revealed, COUNT_UP, SCORE_SCALE_UP, TEXT_ON_FRAME};
        // A header with delay 16 shows at frame 17.
        assert_eq!(revealed(TEXT_ON_FRAME, 16, 16, ""), Revealed::Hidden);
        assert_eq!(revealed(TEXT_ON_FRAME, 16, 17, ""), Revealed::Shown);
        // A cameo grows on frames 1-5 after its delay.
        assert_eq!(revealed(SCORE_SCALE_UP, 8, 8, ""), Revealed::Hidden);
        assert_eq!(revealed(SCORE_SCALE_UP, 8, 11, ""), Revealed::Growing(3));
        assert_eq!(revealed(SCORE_SCALE_UP, 8, 14, ""), Revealed::Shown);
        // 45 counts in hundreds over 0 frames: shown whole at its delay,
        // as retail's frame-16 shot has the Bot's 45 and not Hard Army's 102,
        // which takes one frame more.
        assert_eq!(revealed(COUNT_UP, 16, 16, "45"), Revealed::Shown);
        assert_eq!(revealed(COUNT_UP, 16, 16, "102"), Revealed::Hidden);
        assert_eq!(revealed(COUNT_UP, 16, 17, "102"), Revealed::Shown);
        // 21 counts by ones.
        assert_eq!(revealed(COUNT_UP, 24, 24, "21"), Revealed::Hidden);
        assert_eq!(revealed(COUNT_UP, 24, 30, "21"), Revealed::Count(6));
        assert_eq!(revealed(COUNT_UP, 24, 45, "21"), Revealed::Shown);
        // 22380 counts in thousands.
        assert_eq!(revealed(COUNT_UP, 48, 50, "22380"), Revealed::Count(2000));
        assert_eq!(revealed(COUNT_UP, 48, 70, "22380"), Revealed::Shown);
        // A zero is shown at once.
        assert_eq!(revealed(COUNT_UP, 32, 32, "0"), Revealed::Shown);
    }

    #[test]
    fn rows_go_highest_score_first_and_ties_move_up() {
        let got: Vec<usize> = order(vec![row(0, 500), row(1, 900), row(2, 500)])
            .iter()
            .map(|r| r.slot)
            .collect();
        // Slot 2's 500 is taken and becomes 501.
        assert_eq!(got, [1, 2, 0]);
        // A moved score that is taken replaces that row.
        let got: Vec<usize> = order(vec![row(0, 5), row(1, 6), row(2, 5)])
            .iter()
            .map(|r| r.slot)
            .collect();
        assert_eq!(got, [2, 0]);
    }

    #[test]
    fn the_tactical_analysis_lists_its_tips_under_two_blank_lines() {
        let tip = vec!["\n\nBuild a radar to see more of the map.".to_owned()];
        let mut none = HudFrame::new(800.0, 600.0, false);
        draw_entries(&mut none, [100, 100, 400, 200], &[], 1.0);
        assert!(none.is_empty());
        let mut shown = HudFrame::new(800.0, 600.0, false);
        draw_entries(&mut shown, [100, 100, 400, 200], &tip, 1.0);
        assert!(!shown.is_empty());
        // `calculateAcademyAdvice`'s "\n\n" takes the first two lines: a
        // list only two lines high shows nothing of the tip.
        let mut short = HudFrame::new(800.0, 600.0, false);
        draw_entries(&mut short, [100, 100, 400, 120], &tip, 1.0);
        assert!(short.is_empty());
    }

    #[test]
    fn row_windows_name_their_slot() {
        assert_eq!(
            row_slot("StaticTextUnitsBuilt3"),
            Some(("StaticTextUnitsBuilt", 3))
        );
        assert_eq!(row_slot("GameWindowWinner0"), Some(("GameWindowWinner", 0)));
        assert_eq!(row_slot("StaticTextUnitsBuilt"), None);
        assert_eq!(row_slot("ButtonOk"), None);
    }

    #[test]
    fn the_screen_loads_from_the_install() {
        // Needs the game's install; skipped without it.
        let Ok(mut fs) =
            iron_dunes_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
        else {
            return;
        };
        let mut images = ImageLoader::new(&mut fs);
        let text = Text::load(&mut fs);
        let screen = ScoreScreen::load(&mut fs, &mut images, &text).expect("ScoreScreen.wnd");
        let find = |n: &str| screen.windows.iter().find(|w| short(&w.wnd) == n).unwrap();
        assert_eq!(find("StaticTextPlayer0").wnd.rect, [65, 124, 189, 156]);
        assert_eq!(find("ButtonOk").wnd.kind, "PUSHBUTTON");
        // The tactical analysis, which a skirmish leaves shown.
        let advice = find("ListboxWarschoolAdvice");
        assert_eq!(advice.wnd.kind, "SCROLLLISTBOX");
        assert!(!hidden("ListboxWarschoolAdvice", None, false));
        assert!(!hidden("StaticTextWarSchool", None, false));
        assert!(find("StaticTextUnitsBuilt").wnd.centered);
        assert!(screen.backdrop.is_some());
    }
}
