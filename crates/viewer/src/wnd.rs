// Based on EA's GameWindowManagerScript.cpp (the .wnd reader) and the
// W3DGadget* draw functions (W3DPushButton.cpp, W3DStaticText.cpp,
// W3DComboBox.cpp, W3DListBox.cpp, W3DCheckBox.cpp, W3DTextEntry.cpp,
// W3DGameWindow.cpp).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A shell layout as a `.wnd` script describes it, drawn the way the W3D
//! gadgets draw: each window at its `SCREENRECT` scaled from its
//! `CREATIONRESOLUTION`, hidden with its parent, its `ENABLED`, `HILITE`
//! or `DISABLED` draw data by its state, and its label in its text colour.
//! The menus fill in the per-window state (texts, list items, the
//! selection, a check) the callbacks would set.

use std::collections::HashMap;

use iron_dunes_formats::vfs::FileSystem;

use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, ImageRef};

/// One `IMAGE:`, `COLOR:`, `BORDERCOLOR:` triple of a draw data list.
#[derive(Debug, Clone, PartialEq)]
pub struct Draw {
    pub image: Option<String>,
    pub color: [u8; 4],
    pub border: [u8; 4],
}

/// `ENABLED`, `DISABLED` and `HILITE`.
pub const ENABLED: usize = 0;
pub const DISABLED: usize = 1;
pub const HILITE: usize = 2;

/// A window as the script defines it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Window {
    /// The name after the file's `<layout>.wnd:`.
    pub name: String,
    pub kind: String,
    pub parent: Option<usize>,
    pub rect: [i32; 4],
    pub resolution: [i32; 2],
    pub hidden: bool,
    pub enabled: bool,
    pub image_status: bool,
    /// `SEE_THRU`: the window draws nothing of its own (`winDrawWindow`
    /// skips its draw function), its children still draw.
    pub see_thru: bool,
    /// `ON_MOUSE_DOWN`: a push button sends `GBM_SELECTED` as it goes down
    /// (`buttonTriggersOnMouseDown`), not as it comes up.
    pub on_mouse_down: bool,
    /// `CHECK_LIKE`: a push button with two states, flipped as it goes down.
    pub check_like: bool,
    /// `ONE_LINE`: a list box's entries never word-wrap.
    pub one_line: bool,
    /// `HOTKEY_TEXT`: a static text draws the character after its first
    /// `&` in `HotKeyTextColor` over the text, the `&` left out
    /// (`W3DStaticText`'s `setUseHotkey`).
    pub hotkey_text: bool,
    /// `TOOLTIPDELAY`, in milliseconds (`WinInstanceData` starts it at -1).
    pub tooltip_delay: i32,
    /// `TEXT`: a string label (or the text itself).
    pub text: String,
    /// `TEXTCOLOR`'s `ENABLED`, `DISABLED` and `HILITE` colours.
    pub text_colors: [[u8; 4]; 3],
    pub font_size: i32,
    /// `HEADERTEMPLATE`: the template whose font replaces `FONT`, its
    /// point size through `adjustFontSize` (`populateGameFonts`).
    pub header_template: String,
    pub font_adjusted: bool,
    /// The font is "Generals": `Create_GDI_Font`'s narrowed Arial.
    pub font_generals: bool,
    /// `FONT`'s (or the header template's) `BOLD`: the font's bold face
    /// (`Create_GDI_Font`'s `FW_BOLD`).
    pub font_bold: bool,
    /// `WRAP_CENTERED`: a static text's wrapped lines are each centred
    /// (`setWordWrapCentered`); without it they start at the block's left.
    pub wrap_centered: bool,
    /// `STATICTEXTDATA`'s `CENTERED`.
    pub centered: bool,
    /// `ENABLEDDRAWDATA`, `DISABLEDDRAWDATA` and `HILITEDRAWDATA`.
    pub draw: [Vec<Draw>; 3],
    /// A combo box's `COMBOBOXDROPDOWNBUTTON*DRAWDATA` and
    /// `COMBOBOXEDITBOX*DRAWDATA`: its drop-down button's and its text
    /// entry's, each enabled, disabled and hilite.
    pub combo_button: [Vec<Draw>; 3],
    pub combo_edit: [Vec<Draw>; 3],
    /// `COMBOBOXLISTBOX*DRAWDATA`: its drop-down list box's.
    pub combo_list: [Vec<Draw>; 3],
    /// `COMBOBOXDATA`'s `MAXDISPLAY`.
    pub max_display: usize,
    /// `SLIDERDATA`'s `MINVALUE` and `MAXVALUE`.
    pub slider: [i32; 2],
    /// `LISTBOXDATA`'s `COLUMNSWIDTH`s: each column's percent of the width.
    pub columns: Vec<i32>,
    /// `LISTBOXDATA`'s `SCROLLBAR`, and the scroll bar's up and down
    /// buttons' `LISTBOX*UPBUTTONDRAWDATA` and `LISTBOX*DOWNBUTTONDRAWDATA`.
    pub scroll_bar: bool,
    pub list_buttons: [[Vec<Draw>; 3]; 2],
    /// `SLIDERTHUMBENABLEDDRAWDATA`: the scroll bar's thumb.
    pub thumb: Vec<Draw>,
}

/// A list box image cell: its column, image, size and colour.
pub type ImageCell = (usize, Option<ImageRef>, [i32; 2], [u8; 4]);

/// A list box row of images (`GadgetListBoxAddEntryImage`): each cell's
/// column, image (none for a spacer), size and colour. A `scaled` row's
/// sizes are at 800 by 600, scaled to the display as `InsertBattleHonor`
/// does; others are in pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImageRow {
    pub cells: Vec<ImageCell>,
    pub scaled: bool,
}

impl ImageRow {
    /// A cell's size in pixels on a `width` by `height` display.
    fn size(&self, [w, h]: [i32; 2], width: f32, height: f32) -> [i32; 2] {
        if self.scaled {
            [
                (w as f32 * (width / 800.0)) as i32,
                (h as f32 * (height / 600.0)) as i32,
            ]
        } else {
            [w, h]
        }
    }

    /// `computeTotalHeight`: the tallest cell, one more than its height.
    fn height(&self, width: f32, height: f32) -> i32 {
        self.cells
            .iter()
            .map(|&(_, _, size, _)| {
                let h = self.size(size, width, height)[1];
                if h > 0 {
                    h + 1
                } else {
                    0
                }
            })
            .max()
            .unwrap_or(0)
    }
}

const UNDEFINED: [u8; 4] = [255, 255, 255, 0];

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
        _ => UNDEFINED,
    }
}

fn quoted(v: &str) -> String {
    let mut parts = v.split('"');
    parts.next();
    parts.next().unwrap_or("").to_string()
}

/// A draw data statement's triples.
fn draw_data(data: &str) -> Vec<Draw> {
    data.split("IMAGE:")
        .skip(1)
        .map(|entry| {
            let name = entry.split(',').next().unwrap_or("").trim();
            Draw {
                image: (!name.is_empty() && name != "NoImage").then(|| name.to_string()),
                color: colour(&numbers_after(entry, "COLOR:")),
                border: colour(&numbers_after(entry, "BORDERCOLOR:")),
            }
        })
        .collect()
}

/// The windows of a script, parents before their children.
pub fn parse(text: &str) -> Vec<Window> {
    let mut windows: Vec<Window> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut statement = String::new();
    for line in text.lines() {
        let line = line.trim();
        match line {
            "WINDOW" => {
                open.push(windows.len());
                windows.push(Window {
                    parent: open.len().checked_sub(2).map(|i| open[i]),
                    resolution: [800, 600],
                    text_colors: [UNDEFINED; 3],
                    max_display: 5,
                    tooltip_delay: -1,
                    ..Window::default()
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
            if let ([x0, y0], [x1, y1]) = (
                &numbers_after(s, "UPPERLEFT:")[..],
                &numbers_after(s, "BOTTOMRIGHT:")[..],
            ) {
                w.rect = [*x0, *y0, *x1, *y1];
            }
            if let [rx, ry] = numbers_after(s, "CREATIONRESOLUTION:")[..] {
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
            w.see_thru = flags.contains(&"SEE_THRU");
            w.on_mouse_down = flags.contains(&"ON_MOUSE_DOWN");
            w.check_like = flags.contains(&"CHECK_LIKE");
            w.one_line = flags.contains(&"ONE_LINE");
            w.hotkey_text = flags.contains(&"HOTKEY_TEXT");
            w.wrap_centered = flags.contains(&"WRAP_CENTERED");
        } else if let Some(v) = s.strip_prefix("NAME =") {
            let name = quoted(v);
            w.name = name
                .split_once(':')
                .map_or(name.clone(), |(_, n)| n.to_string());
        } else if let Some(v) = s.strip_prefix("WINDOWTYPE =") {
            w.kind = v.trim().trim_end_matches(';').trim().to_string();
        } else if let Some(v) = s.strip_prefix("TEXT =") {
            w.text = quoted(v);
        } else if s.starts_with("TEXTCOLOR =") {
            w.text_colors = [
                colour(&numbers_after(s, "ENABLED:")),
                colour(&numbers_after(s, "DISABLED:")),
                colour(&numbers_after(s, "HILITE:")),
            ];
        } else if s.starts_with("STATICTEXTDATA =") {
            w.centered = numbers_after(s, "CENTERED:") == [1];
        } else if let Some(rest) = s
            .strip_prefix("LISTBOX")
            .filter(|r| r.contains("BUTTONDRAWDATA ="))
        {
            for (key, k) in [
                ("ENABLED", ENABLED),
                ("DISABLED", DISABLED),
                ("HILITE", HILITE),
            ] {
                for (part, b) in [("UP", 0), ("DOWN", 1)] {
                    if let Some(d) = rest.strip_prefix(&format!("{key}{part}BUTTONDRAWDATA =")) {
                        w.list_buttons[b][k] = draw_data(d);
                    }
                }
            }
        } else if let Some(d) = s.strip_prefix("SLIDERTHUMBENABLEDDRAWDATA =") {
            w.thumb = draw_data(d);
        } else if s.starts_with("LISTBOXDATA =") {
            w.scroll_bar = numbers_after(s, "SCROLLBAR:") == [1];
            w.columns = s
                .split("COLUMNSWIDTH:")
                .skip(1)
                .filter_map(|c| c.split([',', ';']).next()?.trim().parse().ok())
                .collect();
        } else if s.starts_with("COMBOBOXDATA =") {
            if let Some(&n) = numbers_after(s, "MAXDISPLAY:").first() {
                w.max_display = n.max(1) as usize;
            }
        } else if s.starts_with("SLIDERDATA =") {
            if let (Some(&lo), Some(&hi)) = (
                numbers_after(s, "MINVALUE:").first(),
                numbers_after(s, "MAXVALUE:").first(),
            ) {
                w.slider = [lo, hi];
            }
        } else if let Some(v) = s.strip_prefix("HEADERTEMPLATE =") {
            w.header_template = quoted(v);
        } else if let Some(v) = s.strip_prefix("TOOLTIPDELAY =") {
            w.tooltip_delay = v.trim().trim_end_matches(';').trim().parse().unwrap_or(-1);
        } else if let Some(v) = s.strip_prefix("FONT =") {
            w.font_size = numbers_after(s, "SIZE:").first().copied().unwrap_or(0);
            w.font_generals = quoted(v) == "Generals";
            w.font_bold = numbers_after(s, "BOLD:").first().copied().unwrap_or(0) != 0;
        } else if let Some(d) = s.strip_prefix("ENABLEDDRAWDATA =") {
            w.draw[ENABLED] = draw_data(d);
        } else if let Some(d) = s.strip_prefix("DISABLEDDRAWDATA =") {
            w.draw[DISABLED] = draw_data(d);
        } else if let Some(d) = s.strip_prefix("HILITEDRAWDATA =") {
            w.draw[HILITE] = draw_data(d);
        } else if let Some(rest) = s.strip_prefix("COMBOBOXDROPDOWNBUTTON") {
            for (key, k) in [
                ("ENABLED", ENABLED),
                ("DISABLED", DISABLED),
                ("HILITE", HILITE),
            ] {
                if let Some(d) = rest.strip_prefix(&format!("{key}DRAWDATA =")) {
                    w.combo_button[k] = draw_data(d);
                }
            }
        } else if let Some(rest) = s.strip_prefix("COMBOBOXLISTBOX") {
            for (key, k) in [
                ("ENABLED", ENABLED),
                ("DISABLED", DISABLED),
                ("HILITE", HILITE),
            ] {
                if let Some(d) = rest.strip_prefix(&format!("{key}DRAWDATA =")) {
                    w.combo_list[k] = draw_data(d);
                }
            }
        } else if let Some(rest) = s.strip_prefix("COMBOBOXEDITBOX") {
            for (key, k) in [
                ("ENABLED", ENABLED),
                ("DISABLED", DISABLED),
                ("HILITE", HILITE),
            ] {
                if let Some(d) = rest.strip_prefix(&format!("{key}DRAWDATA =")) {
                    w.combo_edit[k] = draw_data(d);
                }
            }
        }
    }
    windows
}

/// What a menu's callbacks have set on a window.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    /// Replaces the label (`GadgetStaticTextSetText` and the like).
    pub text: Option<String>,
    pub text_color: Option<[u8; 4]>,
    /// `winHide`, over the script's.
    pub hidden: Option<bool>,
    /// `winEnable(FALSE)`.
    pub disabled: bool,
    /// A check box's check, a radio button's selection.
    pub checked: bool,
    /// A list box's or combo box's entries and their colours.
    pub items: Vec<(String, [u8; 4])>,
    pub selected: Option<usize>,
    /// The first list row shown.
    pub scroll: usize,
    /// An image drawn over the window (a map preview).
    pub picture: Option<ImageRef>,
    /// `winSetEnabledImage(0, ...)`: the image an image window draws in
    /// place of its script's.
    pub enabled_image: Option<ImageRef>,
    /// `winSetPosition`: the top left in the creation resolution, over the
    /// script's.
    pub position: Option<[i32; 2]>,
    /// `winSetSize` in the creation resolution, over the script's.
    pub size: Option<[i32; 2]>,
    /// `winSetSize` after the layout was made, in screen pixels: what a
    /// callback sets at run time (`ChallengeMenu`'s medallions take their
    /// image's width), which the display does not scale.
    pub screen_size: Option<[i32; 2]>,
    /// `GadgetComboBoxSetItemData`: each entry's value.
    pub item_data: Vec<i32>,
    /// `GadgetSliderSetPosition`.
    pub value: i32,
    /// A list box's rows of images, drawn in place of its text items.
    pub image_rows: Vec<ImageRow>,
    /// `W3DDrawMapPreview`'s map (`winSetUserData(mmd)`): the picture
    /// keeps the map's shape, and the supply and tech icons go over it.
    pub map_preview: Option<MapPreview>,
}

/// What `W3DDrawMapPreview` reads of a map's `MapMetaData`: its extent's
/// low and high x and y (none without a map), its supply and tech
/// positions, and the images it draws: `Cash`, `TecBuilding` and
/// `drawSkinnyBorder`'s [`SKINNY_BORDER`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapPreview {
    pub extent: Option<[f32; 4]>,
    pub supply: Vec<[f32; 2]>,
    pub tech: Vec<[f32; 2]>,
    pub cash: Option<ImageRef>,
    pub tech_image: Option<ImageRef>,
    pub border: [Option<ImageRef>; 8],
}

/// `drawSkinnyBorder`'s images: top, bottom, left, right, then the upper
/// left, upper right, lower left and lower right corners.
pub const SKINNY_BORDER: [&str; 8] = [
    "FrameT",
    "FrameB",
    "FrameL",
    "FrameR",
    "FrameCornerUL",
    "FrameCornerUR",
    "FrameCornerLL",
    "FrameCornerLR",
];

/// `drawSkinnyBorder(x, y, width, height)`: five pixel pieces two pixels
/// outside the rectangle, a half piece (or one moved back to keep the
/// art's two pixel repeat) where a whole one does not fit, then the
/// corners over the ends.
fn draw_skinny_border(
    frame: &mut HudFrame,
    images: &[Option<ImageRef>; 8],
    x: i32,
    y: i32,
    width: i32,
    height: i32,
) {
    const LINE: i32 = 5;
    const SIZE: i32 = 5;
    const HALF: i32 = SIZE / 2;
    let mut draw = |k: usize, x0: i32, y0: i32, x1: i32, y1: i32| {
        if let Some(image) = &images[k] {
            frame.image(
                image,
                x0 as f32,
                y0 as f32,
                (x1 - x0) as f32,
                (y1 - y0) as f32,
                [1.0; 4],
            );
        }
    };
    let (max_x, max_y) = (x + width, y + height);
    // Horizontal.
    let (ty, by) = (y - 2, max_y - 5);
    let x2 = max_x - (5 + LINE);
    let mut at = x + 3;
    while at <= x2 {
        draw(0, at, ty, at + SIZE, ty + SIZE);
        draw(1, at, by, at + SIZE, by + SIZE);
        at += LINE;
    }
    let x2 = max_x - 5;
    if x2 - at >= LINE / 2 {
        draw(0, at, ty, at + HALF, ty + SIZE);
        draw(1, at, by, at + HALF, by + SIZE);
        at += LINE / 2;
    }
    if at < x2 {
        at -= LINE / 2 - (((x2 - at) + 1) & !1);
        draw(0, at, ty, at + HALF, ty + SIZE);
        draw(1, at, by, at + HALF, by + SIZE);
    }
    // Vertical.
    let (lx, rx) = (x - 2, max_x - 5);
    let y2 = max_y - (5 + LINE);
    let mut at = y + 3;
    while at <= y2 {
        draw(2, lx, at, lx + SIZE, at + SIZE);
        draw(3, rx, at, rx + SIZE, at + SIZE);
        at += LINE;
    }
    let y2 = max_y - 5;
    if y2 - at >= LINE / 2 {
        draw(2, lx, at, lx + SIZE, at + HALF);
        draw(3, rx, at, rx + SIZE, at + HALF);
        at += LINE / 2;
    }
    if at < y2 {
        at -= LINE / 2 - (((y2 - at) + 1) & !1);
        draw(2, lx, at, lx + SIZE, at + HALF);
        draw(3, rx, at, rx + SIZE, at + HALF);
    }
    // Corners.
    draw(4, x - 2, y - 2, x + 3, y + 3);
    draw(5, max_x - 5, y - 2, max_x, y + 3);
    draw(6, x - 2, max_y - 5, x + 3, max_y);
    draw(7, max_x - 5, max_y - 5, max_x, max_y);
}

/// `SUPPLY_TECH_SIZE`: the icons' size in screen pixels.
const SUPPLY_TECH_SIZE: i32 = 15;

/// `findDrawPositions`: the part of the `width` by `height` window at
/// (`x`, `y`) that a map of `extent` fills without being stretched, as its
/// upper left and lower right corners.
pub fn find_draw_positions(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    extent: [f32; 4],
) -> ([i32; 2], [i32; 2]) {
    let (ew, eh) = (extent[2] - extent[0], extent[3] - extent[1]);
    let (ratio_w, ratio_h) = (ew / width as f32, eh / height as f32);
    let (ul, lr) = if ratio_w >= ratio_h {
        let uly = ((height as f32 - eh / ratio_w) / 2.0) as i32;
        ([0, uly], [(ew / ratio_w) as i32, height - uly])
    } else {
        let ulx = ((width as f32 - ew / ratio_h) / 2.0) as i32;
        ([ulx, 0], [width - ulx, (eh / ratio_h) as i32])
    };
    ([ul[0] + x, ul[1] + y], [lr[0] + x, lr[1] + y])
}

/// `W3DDrawMapPreview` with a map: black bars where the map does not
/// reach, edged in grey, the picture in the rest (grey without one), then
/// `positionAdditionalImages`' tech and supply icons.
fn draw_map_preview(
    frame: &mut HudFrame,
    r: [f32; 4],
    picture: Option<&ImageRef>,
    mp: &MapPreview,
) {
    let (px, py, width, height) = (r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32);
    let Some(extent) = mp.extent.filter(|_| width > 0 && height > 0) else {
        return;
    };
    let (ul, lr) = find_draw_positions(px, py, width, height, extent);
    let fill = [0.0, 0.0, 0.0, 1.0];
    let line = [50.0 / 255.0, 50.0 / 255.0, 50.0 / 255.0, 1.0];
    let mut rect = |x: i32, y: i32, w: i32, h: i32, c: [f32; 4]| {
        if w > 0 && h > 0 {
            frame.rect(x as f32, y as f32, w as f32, h as f32, c);
        }
    };
    let (ew, eh) = (extent[2] - extent[0], extent[3] - extent[1]);
    if ew / width as f32 >= eh / height as f32 {
        rect(px, py, width, ul[1] - py - 1, fill);
        rect(px, lr[1] + 1, width, py + height - lr[1] - 1, fill);
        rect(px, ul[1], width, 1, line);
        rect(px, lr[1] + 1, width, 1, line);
    } else {
        rect(px, py, ul[0] - px - 1, height, fill);
        rect(lr[0] + 1, py, width - (lr[0] - px) - 1, height, fill);
        rect(ul[0], py, 1, height, line);
        rect(lr[0] + 1, py, 1, height, line);
    }
    match picture {
        Some(p) => frame.image(
            p,
            ul[0] as f32,
            ul[1] as f32,
            (lr[0] - ul[0]) as f32,
            (lr[1] - ul[1]) as f32,
            [1.0; 4],
        ),
        None => rect(ul[0], ul[1], lr[0] - ul[0], lr[1] - ul[1], line),
    }
    // `positionAdditionalImages`: from the window's corner, in the part
    // the map fills; each list was built by `push_front`, so it draws in
    // reverse.
    let (small_w, small_h) = ((lr[0] - ul[0]) as f32, (lr[1] - ul[1]) as f32);
    let (ox, oy) = (ul[0] - px, ul[1] - py);
    for (image, spots) in [(&mp.tech_image, &mp.tech), (&mp.cash, &mp.supply)] {
        let Some(image) = image else { continue };
        for p in spots.iter().rev() {
            let fx = (p[0] - extent[0]) / ew;
            let fy = (p[1] - extent[1]) / eh;
            let x = (fx * small_w - (SUPPLY_TECH_SIZE / 2) as f32 + ox as f32) as i32;
            let y = ((1.0 - fy) * small_h - (SUPPLY_TECH_SIZE / 2) as f32 + oy as f32) as i32;
            frame.image(
                image,
                (px + x) as f32,
                (py + y) as f32,
                SUPPLY_TECH_SIZE as f32,
                SUPPLY_TECH_SIZE as f32,
                [1.0; 4],
            );
        }
    }
}

/// A loaded layout: its windows, their images and labels, and their state.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub windows: Vec<Window>,
    images: HashMap<String, (ImageRef, [f32; 2])>,
    labels: Vec<String>,
    pub state: Vec<State>,
    /// The combo box whose list is down.
    pub open: Option<usize>,
    /// The push button held down (`WIN_STATE_SELECTED`), drawn pushed.
    pub pressed: Option<usize>,
}

/// The text a `TEXT` label shows: a `CATEGORY:Label` is fetched, anything
/// else is the text itself.
fn label(text: &Text, raw: &str) -> String {
    if raw.is_empty() {
        String::new()
    } else if raw.contains(':') && !raw.contains(' ') {
        text.fetch_shown(raw.as_bytes())
    } else {
        raw.to_string()
    }
}

/// `GlobalData::m_hotKeyTextColor`: GameData.ini sets no `HotKeyTextColor`,
/// so its default, yellow (`GameMakeColor(255, 255, 0, 255)`).
pub const HOTKEY_TEXT_COLOUR: [f32; 4] = [1.0, 1.0, 0.0, 1.0];

fn rgba(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// `line` broken at spaces into lines no wider than `room` at `scale`; a
/// word wider than that stands alone.
fn wrap(line: &str, scale: f32, room: f32) -> Vec<String> {
    wrap_styled(line, scale, false, room)
}

/// [`wrap`] measured in a bold font's face when `bold`.
fn wrap_styled(line: &str, scale: f32, bold: bool, room: f32) -> Vec<String> {
    if HudFrame::text_width_styled(line, scale, bold) <= room {
        return vec![line.to_owned()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in line.split(' ') {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        if !current.is_empty() && HudFrame::text_width_styled(&candidate, scale, bold) > room {
            lines.push(std::mem::replace(&mut current, word.to_owned()));
        } else {
            current = candidate;
        }
    }
    lines.push(current);
    lines
}

/// `gogoGadgetComboBox`'s drop-down button width, in screen pixels.
const COMBO_BUTTON_WIDTH: f32 = 21.0;

/// A list box's scroll bar width (`GadgetListboxCreateScrollbar`'s
/// buttons and slider), in screen pixels.
const LIST_SLIDER_WIDTH: i32 = 21;

/// `Gadget.h`'s `TEXT_X_OFFSET` and `TEXT_WIDTH_OFFSET`.
const TEXT_X_OFFSET: i32 = 5;
const TEXT_WIDTH_OFFSET: i32 = 7;

/// A text list box's layout ([`Layout::list_text`]).
struct ListText {
    x: i32,
    /// The width the selection bar spans.
    draw_width: i32,
    columns: Vec<i32>,
    /// The font's line height.
    line: i32,
    scale: f32,
    squeeze: f32,
    rows: Vec<ListRow>,
}

/// One entry of a text list box: its lines per cell, top and height.
struct ListRow {
    item: usize,
    y: i32,
    height: i32,
    cells: Vec<Vec<String>>,
    colour: [u8; 4],
}

/// `HeaderTemplateManager::init`'s templates (`Data\English\HeaderTemplate.ini`).
pub(crate) fn header_templates(
    fs: &mut FileSystem,
) -> Vec<iron_dunes_data::language::HeaderTemplate> {
    let mut bytes = Vec::new();
    let name = iron_dunes_data::language::header_template_file_name("English");
    if !matches!(fs.copy(&name, &mut bytes), Ok(Some(_))) {
        return Vec::new();
    }
    let mut data = iron_dunes_data::GameData::default();
    let _ = data.load_ini(&bytes, iron_dunes_formats::ini::LoadType::Overwrite, None);
    data.header_templates
}

impl Layout {
    /// `Window\<name>`, its images found among the mapped images.
    pub fn load(
        fs: &mut FileSystem,
        images: &mut ImageLoader,
        text: &Text,
        name: &[u8],
    ) -> Option<Self> {
        let mut bytes = Vec::new();
        if !matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            return None;
        }
        let mut windows = parse(&String::from_utf8_lossy(&bytes));
        // `parseGameWindow`'s `END`: a header template's font replaces the
        // window's own.
        let templates = header_templates(fs);
        for w in &mut windows {
            if let Some(t) = iron_dunes_data::language::find_header_template(
                &templates,
                w.header_template.as_bytes(),
            ) {
                w.font_size = t.point;
                w.font_adjusted = true;
                w.font_generals = t.font_name == b"Generals";
                w.font_bold = t.bold;
            }
        }
        let mut found = HashMap::new();
        for w in &windows {
            for d in w
                .draw
                .iter()
                .chain(&w.combo_button)
                .chain(&w.combo_edit)
                .chain(w.list_buttons.iter().flatten())
                .chain(std::iter::once(&w.thumb))
                .flatten()
            {
                if let Some(n) = &d.image {
                    if !found.contains_key(n) {
                        if let Some(i) = images.find_sized(fs, n.as_bytes()) {
                            found.insert(n.clone(), i);
                        }
                    }
                }
            }
        }
        let labels = windows.iter().map(|w| label(text, &w.text)).collect();
        let state = vec![State::default(); windows.len()];
        (!windows.is_empty()).then_some(Self {
            windows,
            images: found,
            labels,
            state,
            open: None,
            pressed: None,
        })
    }

    /// Whether window `i` is a push button that clicks as it comes up: one
    /// that `GWM_LEFT_DOWN` only selects (not `ON_MOUSE_DOWN`, not
    /// `CHECK_LIKE`).
    pub fn clicks_on_release(&self, i: usize) -> bool {
        let w = &self.windows[i];
        w.kind == "PUSHBUTTON" && !w.on_mouse_down && !w.check_like
    }

    /// `GadgetPushButtonInput`'s `GWM_LEFT_DOWN` at `p`: a push button
    /// under it goes down (`WIN_STATE_SELECTED`). Returns it.
    pub fn push_down(&mut self, p: [f32; 2], width: f32, height: f32) -> Option<usize> {
        self.pressed = None;
        let (i, _) = self.hit(p, width, height)?;
        let w = &self.windows[i];
        (w.kind == "PUSHBUTTON" && !w.check_like).then(|| {
            self.pressed = Some(i);
            i
        })
    }

    /// The mouse moved to `p`: `GWM_MOUSE_LEAVING` clears a held push
    /// button's selection once the mouse is off it, and coming back does
    /// not select it again.
    pub fn track(&mut self, p: [f32; 2], width: f32, height: f32) {
        if let Some(i) = self.pressed {
            if self.hit(p, width, height).map(|(j, _)| j) != Some(i) {
                self.pressed = None;
            }
        }
    }

    /// `GWM_LEFT_UP` at `p`: the held push button comes up, and is
    /// returned when the mouse is still on it (its `GBM_SELECTED`, unless
    /// it sent that going down).
    pub fn push_up(&mut self, p: [f32; 2], width: f32, height: f32) -> Option<usize> {
        let i = self.pressed.take()?;
        (self.hit(p, width, height).map(|(j, _)| j) == Some(i)).then_some(i)
    }

    /// The first image of the window's `ENABLEDDRAWDATA`.
    pub fn image_of(&self, i: usize) -> Option<ImageRef> {
        let name = self.windows[i].draw[ENABLED].first()?.image.as_ref()?;
        self.images.get(name).map(|(image, _)| *image)
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        self.windows.iter().position(|w| w.name == name)
    }

    /// The named window's state, for its menu to fill.
    pub fn state_of(&mut self, name: &str) -> Option<&mut State> {
        let i = self.find(name)?;
        self.state.get_mut(i)
    }

    /// A copy holding only the named windows and their children, the named
    /// ones made top level: a context parent of a large layout (the
    /// control bar's) drawn and hit on its own. `None` without them all.
    pub fn subtrees(&self, roots: &[&str]) -> Option<Layout> {
        let roots: Vec<usize> = roots.iter().map(|n| self.find(n)).collect::<Option<_>>()?;
        let mut copy = self.clone();
        for &r in &roots {
            copy.windows[r].parent = None;
        }
        for i in 0..copy.windows.len() {
            let mut at = Some(i);
            let mut kept = false;
            while let Some(j) = at {
                if roots.contains(&j) {
                    kept = true;
                    break;
                }
                at = copy.windows[j].parent;
            }
            if !kept {
                copy.state[i].hidden = Some(true);
            }
        }
        Some(copy)
    }

    /// `winSetEnabledImage(k, image)` on the named window: its enabled
    /// draw data's entry `k` shows the image `image_name`.
    pub fn set_enabled_image(
        &mut self,
        name: &str,
        k: usize,
        image_name: &str,
        image: (ImageRef, [f32; 2]),
    ) {
        let Some(i) = self.find(name) else { return };
        if let Some(d) = self.windows[i].draw[ENABLED].get_mut(k) {
            d.image = Some(image_name.to_owned());
            self.images.insert(image_name.to_owned(), image);
        }
    }

    pub fn hide(&mut self, name: &str, hidden: bool) {
        if let Some(s) = self.state_of(name) {
            s.hidden = Some(hidden);
        }
    }

    fn hidden_self(&self, i: usize) -> bool {
        self.state[i].hidden.unwrap_or(self.windows[i].hidden)
    }

    /// Shown: neither it nor a parent is hidden.
    pub fn visible(&self, i: usize) -> bool {
        let mut at = Some(i);
        while let Some(j) = at {
            if self.hidden_self(j) {
                return false;
            }
            at = self.windows[j].parent;
        }
        true
    }

    /// The window's screen rectangle, x, y, width and height.
    pub fn rect(&self, i: usize, width: f32, height: f32) -> [f32; 4] {
        let w = &self.windows[i];
        let sx = width / w.resolution[0].max(1) as f32;
        let sy = height / w.resolution[1].max(1) as f32;
        let [mut x0, mut y0, mut x1, mut y1] = w.rect;
        if let Some([px, py]) = self.state[i].position {
            (x1, y1) = (px + x1 - x0, py + y1 - y0);
            (x0, y0) = (px, py);
        }
        if let Some([sw, sh]) = self.state[i].size {
            (x1, y1) = (x0 + sw, y0 + sh);
        }
        let x = (x0 as f32 * sx).trunc();
        let y = (y0 as f32 * sy).trunc();
        if let Some([sw, sh]) = self.state[i].screen_size {
            return [x, y, sw as f32, sh as f32];
        }
        [
            x,
            y,
            (x1 as f32 * sx).trunc() - x,
            (y1 as f32 * sy).trunc() - y,
        ]
    }

    fn enabled(&self, i: usize) -> bool {
        self.windows[i].enabled && !self.state[i].disabled
    }

    /// Whether the window takes clicks.
    fn control(&self, i: usize) -> bool {
        matches!(
            self.windows[i].kind.as_str(),
            "PUSHBUTTON"
                | "CHECKBOX"
                | "RADIOBUTTON"
                | "COMBOBOX"
                | "SCROLLLISTBOX"
                | "ENTRYFIELD"
                | "HORZSLIDER"
        )
    }

    /// The open combo box's drop-down list as a layout of its one list
    /// box, in screen pixels. `gogoGadgetComboBox` makes it a one-line
    /// scroll list box without `WIN_STATUS_IMAGE`, its draw data the
    /// `COMBOBOXLISTBOX` ones; `GadgetComboBoxInput` shows it under the
    /// box, the box's width and `winFontHeight * n + 2n + 4` high for the
    /// `n` entries shown (at most `MAXDISPLAY`, the scroll bar shown only
    /// past it).
    pub fn drop_list(&self, width: f32, height: f32) -> Option<Layout> {
        let i = self.open?;
        let w = &self.windows[i];
        let s = &self.state[i];
        let [x, y, cw, ch] = self.rect(i, width, height);
        let n = s.items.len().min(w.max_display) as i32;
        let list_height = self.font_height(i, width) * n + 2 * n + 4;
        let (x, y) = (x as i32, (y + ch) as i32);
        let window = Window {
            name: format!("{}:ListBox", w.name),
            kind: "SCROLLLISTBOX".into(),
            rect: [x, y, x + cw as i32, y + list_height],
            resolution: [width as i32, height as i32],
            enabled: w.enabled,
            one_line: true,
            text_colors: w.text_colors,
            font_size: w.font_size,
            header_template: w.header_template.clone(),
            font_adjusted: w.font_adjusted,
            font_generals: w.font_generals,
            font_bold: w.font_bold,
            draw: w.combo_list.clone(),
            scroll_bar: s.items.len() > w.max_display,
            list_buttons: w.list_buttons.clone(),
            thumb: w.thumb.clone(),
            ..Window::default()
        };
        let state = State {
            items: s.items.clone(),
            selected: s.selected,
            scroll: s.scroll,
            disabled: s.disabled,
            ..State::default()
        };
        Some(Layout {
            windows: vec![window],
            images: self.images.clone(),
            labels: vec![String::new()],
            state: vec![state],
            open: None,
            pressed: None,
        })
    }

    /// The topmost shown, enabled control under `p`, and for a list box the
    /// row.
    pub fn hit(&self, p: [f32; 2], width: f32, height: f32) -> Option<(usize, Option<usize>)> {
        let inside =
            |r: [f32; 4]| p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3];
        if let (Some(open), Some(list)) = (self.open, self.drop_list(width, height)) {
            if inside(list.rect(0, width, height)) {
                return Some((open, list.hit(p, width, height).and_then(|(_, row)| row)));
            }
        }
        for i in (0..self.windows.len()).rev() {
            if !self.control(i) || !self.visible(i) || !self.enabled(i) {
                continue;
            }
            let r = self.rect(i, width, height);
            if !inside(r) {
                continue;
            }
            let row = (self.windows[i].kind == "SCROLLLISTBOX").then(|| {
                if self.state[i].image_rows.is_empty() {
                    // The text rows as `drawListBoxText` lays them out; past
                    // the last, the row after it.
                    let text = self.list_text(i, width, height);
                    match text
                        .rows
                        .iter()
                        .find(|row| p[1] < (row.y + row.height + 1) as f32)
                    {
                        Some(row) => row.item,
                        None => text
                            .rows
                            .last()
                            .map_or(self.state[i].scroll, |r| r.item + 1),
                    }
                } else {
                    let line = self.row_height(i, width);
                    self.state[i].scroll + ((p[1] - r[1] - 2.0) / line).max(0.0) as usize
                }
            });
            return Some((i, row));
        }
        None
    }

    /// The scale `HudFrame::text` sets window `i`'s font at on a screen
    /// `width` wide: its point size (`Create_GDI_Font`, not scaled to the
    /// screen), through `adjustFontSize` when a header template gave it.
    pub fn text_scale(&self, i: usize, width: f32) -> f32 {
        let w = &self.windows[i];
        let points = w.font_size.max(1) as u32;
        if w.font_adjusted {
            crate::font::adjusted_point_scale(points, width)
        } else {
            crate::font::point_scale(points)
        }
    }

    /// `winFontHeight` of window `i`'s font on a screen `width` wide: the
    /// GDI Arial's `tmHeight` at its pixel em (`Create_GDI_Font`:
    /// `-MulDiv(points, 96, 72)`), its rounded ascent plus its rounded
    /// descent (Arial's `usWinAscent` 1854 and `usWinDescent` 434 of 2048).
    pub fn font_height(&self, i: usize, width: f32) -> i32 {
        let w = &self.windows[i];
        let points = if w.font_adjusted {
            let language = iron_dunes_data::language::GlobalLanguage::default();
            language.adjust_font_size(w.font_size.max(1), width as i32)
        } else {
            w.font_size
        }
        .max(1);
        let em = (points * 96 + 36) / 72;
        let part = |units: i32| (em * units + 1024) / 2048;
        part(1854) + part(434)
    }

    /// A list box's row height.
    pub fn row_height(&self, i: usize, width: f32) -> f32 {
        (self.text_scale(i, width) * 7.0 + 6.0).round()
    }

    /// The list rows a list box shows.
    pub fn rows_shown(&self, i: usize, width: f32, height: f32) -> usize {
        let r = self.rect(i, width, height);
        ((r[3] - 4.0) / self.row_height(i, width)).max(1.0) as usize
    }

    /// A text list box's rows as `drawListBoxText` lays them out, from
    /// the first one scrolled to: each cell word-wrapped to its column
    /// less `TEXT_WIDTH_OFFSET` (`GadgetListBoxAddEntryText`, unless the
    /// list is `ONE_LINE`), a row as tall as its tallest cell
    /// (`computeTotalHeight`) and one pixel between rows, from 4 below the
    /// list's top. The columns share the width less the scroll bar's
    /// (`GadgetListBox`'s resize: `columnWidthPercentage * totalWidth /
    /// 100`); the selection bar spans the drawn width, which the colour
    /// draw narrows by the slider and 3 more (`W3DGadgetListBoxDraw`).
    fn list_text(&self, i: usize, width: f32, height: f32) -> ListText {
        let w = &self.windows[i];
        let s = &self.state[i];
        let r = self.rect(i, width, height);
        let (x, top) = (r[0] as i32, r[1] as i32 + 4);
        let slider = if w.scroll_bar { LIST_SLIDER_WIDTH } else { 0 };
        let total = r[2] as i32 - slider;
        let draw_width = if !w.scroll_bar {
            r[2] as i32
        } else if w.image_status {
            r[2] as i32 - slider
        } else {
            r[2] as i32 - (slider + 3)
        };
        let columns: Vec<i32> = if w.columns.len() > 1 {
            w.columns.iter().map(|p| p * total / 100).collect()
        } else {
            vec![total]
        };
        let scale = self.text_scale(i, width);
        let squeeze = if w.font_generals {
            crate::font::atlas().map_or(1.0, |a| a.generals_squeeze())
        } else {
            1.0
        };
        let line = self.font_height(i, width);
        let bottom = r[1] as i32 + r[3] as i32 - 1;
        let mut rows = Vec::new();
        let mut y = top;
        for (k, (t, colour)) in s.items.iter().enumerate().skip(s.scroll) {
            let cells: Vec<Vec<String>> = t
                .split('\t')
                .zip(&columns)
                .map(|(cell, &cw)| {
                    let room = if w.one_line {
                        f32::INFINITY
                    } else {
                        (cw - TEXT_WIDTH_OFFSET) as f32 / squeeze
                    };
                    cell.split('\n')
                        .flat_map(|l| wrap(l, scale, room))
                        .collect()
                })
                .collect();
            // A wrapped cell's lines a pixel apart (as the shots measure).
            let lines = cells.iter().map(Vec::len).max().unwrap_or(1) as i32;
            let row_height = lines * line + (lines - 1);
            if y + row_height > bottom && !rows.is_empty() {
                break;
            }
            rows.push(ListRow {
                item: k,
                y,
                height: row_height,
                cells,
                colour: *colour,
            });
            y += row_height + 1;
        }
        ListText {
            x,
            draw_width,
            columns,
            line,
            scale,
            squeeze,
            rows,
        }
    }

    /// `drawHiliteBar`: the selected row's left end, the centre repeated
    /// whole, the small centre repeated (clipped) up to the right end,
    /// then both ends, from `x0` to `x1` and `y0` to `y1`. False without
    /// the four images.
    fn hilite_bar(&self, frame: &mut HudFrame, d: &[Draw], [x0, y0, x1, y1]: [i32; 4]) -> bool {
        let (Some(left), Some(right), Some(center), Some(small)) = (
            self.image(d.get(1)),
            self.image(d.get(2)),
            self.image(d.get(3)),
            self.image(d.get(4)),
        ) else {
            return false;
        };
        let (lw, rw) = (left.1[0] as i32, right.1[0] as i32);
        let bar_w = (x1 - x0).max(lw + rw);
        let bar_h = (y1 - y0) as f32;
        let left_end = x0 + lw;
        let right_start = x0 + bar_w - rw;
        let (cw, sw) = (center.1[0].max(1.0) as i32, small.1[0].max(1.0) as i32);
        let center_width = right_start - left_end;
        let mut sx = left_end;
        for _ in 0..(center_width / cw).max(0) {
            frame.image(&center.0, sx as f32, y0 as f32, cw as f32, bar_h, [1.0; 4]);
            sx += cw;
        }
        let gap = right_start - sx;
        if gap > 0 {
            let mark = frame.mark();
            for _ in 0..gap / sw + 1 {
                frame.image(&small.0, sx as f32, y0 as f32, sw as f32, bar_h, [1.0; 4]);
                sx += sw;
            }
            frame.clip_x_since(mark, left_end as f32, (left_end + center_width) as f32);
        }
        frame.image(&left.0, x0 as f32, y0 as f32, lw as f32, bar_h, [1.0; 4]);
        frame.image(
            &right.0,
            right_start as f32,
            y0 as f32,
            rw as f32,
            bar_h,
            [1.0; 4],
        );
        true
    }

    /// `winGetEnabledImage(0)` (`winSetEnabledImage`'s over the script's)
    /// or `winGetDisabledImage(0)`.
    pub fn window_image(&self, i: usize, which: usize) -> Option<ImageRef> {
        if which == ENABLED {
            if let Some(image) = self.state[i].enabled_image {
                return Some(image);
            }
        }
        self.image(self.windows[i].draw[which].first())
            .map(|(r, _)| r)
    }

    fn image(&self, d: Option<&Draw>) -> Option<(ImageRef, [f32; 2])> {
        self.images.get(d?.image.as_ref()?).copied()
    }

    /// `GadgetListboxCreateScrollbar`'s buttons, made after the layout is
    /// scaled: 21 by 22 screen pixels, 2 in from the list's right, top and
    /// bottom; each drawn as `W3DGadgetPushButtonImageDraw` its image 0.
    /// Between them the slider (`top + 25` down, 50 shorter than the list)
    /// and its thumb (`gogoGadgetSlider`'s button, the slider's width by
    /// one more), at the slider's top until the list scrolls, then down
    /// the rest of the slider as far as the list has scrolled.
    fn list_scroll_buttons(&self, frame: &mut HudFrame, i: usize, r: [f32; 4], rows: usize) {
        let w = &self.windows[i];
        if !w.scroll_bar {
            return;
        }
        let (bw, bh) = (21.0, 22.0);
        let x = (r[0] + r[2]).floor() - bw - 2.0;
        let (top, bottom) = (r[1].floor(), (r[1] + r[3]).floor());
        for (b, y) in [(0, top + 2.0), (1, bottom - bh - 2.0)] {
            let list = &w.list_buttons[b];
            let d = list[ENABLED].first();
            if self.image(d).is_some() {
                self.plain(frame, d, true, [x, y, bw, bh]);
            }
        }
        let d = w.thumb.first();
        if self.image(d).is_some() {
            let s = &self.state[i];
            let slider_h = (bottom - top) - 2.0 * bh - 6.0;
            let thumb_h = bw + 1.0;
            let most = s.items.len().saturating_sub(rows);
            let t = if most == 0 {
                0.0
            } else {
                s.scroll.min(most) as f32 / most as f32
            };
            let y = top + bh + 3.0 + ((slider_h - thumb_h).max(0.0) * t).floor();
            self.plain(frame, d, true, [x, y, bw, thumb_h]);
        }
    }

    /// `W3DGameWinDefaultDraw`: the image, else the fill and the border.
    fn plain(&self, frame: &mut HudFrame, d: Option<&Draw>, image: bool, r: [f32; 4]) {
        let [x, y, w, h] = r;
        if image {
            if let Some((i, _)) = self.image(d) {
                frame.image(&i, x, y, w, h, [1.0; 4]);
            }
            return;
        }
        let Some(d) = d else { return };
        if d.color[3] > 0 {
            frame.rect(x, y, w, h, rgba(d.color));
        }
        if d.border[3] > 0 {
            frame.frame(x, y, w, h, 1.0, rgba(d.border));
        }
    }

    /// The three-piece image (`W3DGadgetPushButtonImageDrawThree` and the
    /// text entry's): the ends at their widths, the centre tiled between.
    fn three(
        &self,
        frame: &mut HudFrame,
        list: &[Draw],
        [l, rt, c]: [usize; 3],
        r: [f32; 4],
    ) -> bool {
        let (Some((left, ls)), Some((right, rs)), Some((centre, cs))) = (
            self.image(list.get(l)),
            self.image(list.get(rt)),
            self.image(list.get(c)),
        ) else {
            return false;
        };
        let [x, y, w, h] = r;
        let left_end = x + ls[0];
        let right_start = x + w - rs[0];
        if right_start - left_end <= 0.0 {
            frame.image(&left, x, y, w / 2.0, h, [1.0; 4]);
            frame.image(&right, x + w / 2.0, y, w / 2.0, h, [1.0; 4]);
            return true;
        }
        frame.image(&left, x, y, ls[0], h, [1.0; 4]);
        frame.image(&right, right_start, y, rs[0], h, [1.0; 4]);
        let mut at = left_end;
        let piece = cs[0].max(1.0);
        while at < right_start {
            let pw = piece.min(right_start - at);
            let mut part = centre;
            part.hi[0] = part.lo[0] + (centre.hi[0] - centre.lo[0]) * pw / piece;
            frame.image(&part, at, y, pw, h, [1.0; 4]);
            at += pw;
        }
        true
    }

    /// `W3DGadgetPushButtonImageDraw` (and `W3DGadgetPushButtonDraw`
    /// without `IMAGE`) for push button `i` in state `which` (disabled,
    /// hilited or enabled), `selected` when held or on.
    ///
    /// With `IMAGE` and a middle enabled image (entry 5), the three pieces
    /// of the state's list: left 0, right 6, middle 5, or 1, 4 and 3 when
    /// selected. Otherwise the one image or colour: the state's entry 0,
    /// or entry 1 when selected, where an enabled button that is selected
    /// but not hilited takes the hilite list's entry 1
    /// (`W3DGadgetPushButtonImageDrawOne`; the colour draw uses the
    /// enabled list's).
    fn push_button(
        &self,
        frame: &mut HudFrame,
        i: usize,
        which: usize,
        selected: bool,
        r: [f32; 4],
    ) {
        let w = &self.windows[i];
        let pick = |k: usize| {
            if w.draw[k].is_empty() {
                &w.draw[ENABLED]
            } else {
                &w.draw[k]
            }
        };
        let list = pick(which);
        let three = w.image_status && self.image(w.draw[ENABLED].get(5)).is_some();
        if three {
            let pieces = if selected { [1, 4, 3] } else { [0, 6, 5] };
            // A state without its selected pieces draws its plain ones.
            if self.three(frame, list, pieces, r) || self.three(frame, list, [0, 6, 5], r) {
                return;
            }
        }
        let entry = match (selected, which) {
            (false, _) => list.first(),
            (true, ENABLED) if w.image_status => pick(HILITE).get(1),
            (true, _) => list.get(1),
        };
        // A selected state with no entry of its own draws its plain one.
        let entry = entry.or(list.first());
        self.plain(frame, entry, w.image_status, r);
    }

    /// `W3DGadgetProgressBarImageDraw` at `progress` percent: the back's
    /// centre (entry 2) repeated whole between its left (0) and right (1)
    /// ends and once more clipped up to the right end, the ends over it;
    /// then 10 in and 5 down, `(width - 20) * progress / 100` of whole bar
    /// centres (6) and after them the bar's right image (5) for each
    /// centre's width left, the empty "grey pieces". Nothing without the
    /// back's three images and the bar's right.
    fn progress_bar(&self, frame: &mut HudFrame, list: &[Draw], r: [f32; 4], progress: i32) {
        let image = |k: usize| self.image(list.get(k));
        let (
            Some((back_left, ls)),
            Some((back_right, rs)),
            Some((back_centre, cs)),
            Some(bar_right),
        ) = (image(0), image(1), image(2), image(5))
        else {
            return;
        };
        let white = [1.0; 4];
        let (ox, oy, sx, sy) = (r[0] as i32, r[1] as i32, r[2] as i32, r[3] as i32);
        let left_end = ox + ls[0] as i32;
        let right_start = ox + sx - rs[0] as i32;
        let cw = cs[0] as i32;
        let mut x = left_end;
        if cw > 0 {
            for _ in 0..(right_start - left_end) / cw {
                frame.image(
                    &back_centre,
                    x as f32,
                    oy as f32,
                    cw as f32,
                    sy as f32,
                    white,
                );
                x += cw;
            }
            let rest = (right_start - x).min(cw);
            if rest > 0 {
                let mut part = back_centre;
                part.hi[0] =
                    part.lo[0] + (back_centre.hi[0] - back_centre.lo[0]) * rest as f32 / cw as f32;
                frame.image(&part, x as f32, oy as f32, rest as f32, sy as f32, white);
            }
        }
        frame.image(&back_left, ox as f32, oy as f32, ls[0], sy as f32, white);
        frame.image(
            &back_right,
            right_start as f32,
            oy as f32,
            rs[0],
            sy as f32,
            white,
        );
        let Some((bar_centre, bcs)) = image(6) else {
            return;
        };
        let bw = bcs[0] as i32;
        if bw <= 0 {
            return;
        }
        let pieces = ((sx - 20) * progress.clamp(0, 100) / 100) / bw;
        let (mut x, y, h) = (ox + 10, (oy + 5) as f32, (sy - 10) as f32);
        for _ in 0..pieces {
            frame.image(&bar_centre, x as f32, y, bw as f32, h, white);
            x += bw;
        }
        let (bar_right, brs) = bar_right;
        for _ in 0..((sx - 20) / bw - pieces) {
            frame.image(&bar_right, x as f32, y, brs[0], h, white);
            x += brs[0] as i32;
        }
    }

    /// A slider's value from a click at `x` across its rectangle.
    pub fn slider_value_at(&self, i: usize, x: f32, width: f32, height: f32) -> i32 {
        let [lo, hi] = self.windows[i].slider;
        let r = self.rect(i, width, height);
        let t = ((x - r[0]) / r[2].max(1.0)).clamp(0.0, 1.0);
        lo + (t * (hi - lo) as f32).round() as i32
    }

    /// `W3DGadgetHorizontalSliderImageDraw`: a row of square boxes of the
    /// disabled left image's width (at 800 wide), filled up to the value
    /// with that image and blank after with the disabled right one, over a
    /// row of the hilite image when the slider is hilited.
    fn slider(&self, frame: &mut HudFrame, i: usize, hilited: bool, r: [f32; 4], width: f32) {
        let w = &self.windows[i];
        let (Some((fill, fill_size)), Some((blank, _))) = (
            self.image(w.draw[DISABLED].first()),
            self.image(w.draw[DISABLED].get(1)),
        ) else {
            return;
        };
        let highlight = self.image(w.draw[HILITE].first());
        let x_multi = width / 800.0;
        let box_width = (fill_size[0] * x_multi).trunc() as i32;
        if box_width <= 0 {
            return;
        }
        let padding = 2;
        let [lo, hi] = w.slider;
        let position = self.state[i].value;
        let (ox, oy, sw) = (r[0] as i32, r[1] as i32, r[2] as i32);
        let percent = (position - lo) as f32 / (hi - lo).max(1) as f32;
        let max_selected = ox + (percent * sw as f32) as i32;
        let (mut start, mut end) = (ox, ox + box_width);
        let (mut boxes, mut selected) = (0, 0);
        while end < ox + sw {
            if start <= max_selected && end < ox + sw && position != lo {
                selected += 1;
            }
            start = end + padding;
            end = start + box_width;
            boxes += 1;
        }
        let covered = end - ox - box_width;
        let origin_x = ox + (sw - covered) / 2;
        if hilited {
            if let Some((image, _)) = highlight {
                let (hx, hy) = (-(box_width + padding) / 2, box_width / 3);
                for k in 0..=boxes {
                    let x = origin_x + hx + k * (box_width + padding);
                    let s = (box_width + padding) as f32;
                    frame.image(&image, x as f32, (oy + hy) as f32, s, s, [1.0; 4]);
                }
            }
        }
        for k in 0..boxes {
            let x = origin_x + k * (box_width + padding);
            let image = if k < selected { &fill } else { &blank };
            let b = box_width as f32;
            frame.image(image, x as f32, oy as f32, b, b, [1.0; 4]);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        frame: &mut HudFrame,
        i: usize,
        r: [f32; 4],
        text: &str,
        colour: [u8; 4],
        centred: bool,
        width: f32,
    ) {
        if text.is_empty() || colour[3] == 0 {
            return;
        }
        let scale = self.text_scale(i, width);
        let squeeze = if self.windows[i].font_generals {
            crate::font::atlas().map_or(1.0, |a| a.generals_squeeze())
        } else {
            1.0
        };
        // A static text's `DisplayString::setWordWrap` at the window's
        // width: a line too wide breaks at its spaces.
        let room = match (self.windows[i].kind.as_str(), centred) {
            ("STATICTEXT", true) => r[2],
            ("STATICTEXT", false) => r[2] - 14.0,
            _ => f32::INFINITY,
        };
        // `HOTKEY_TEXT`: the sentence is built without its first `&`, and
        // the character after it is drawn again in the hotkey colour.
        let (text, mut hotkey) = match text.find('&') {
            Some(at) if self.windows[i].hotkey_text && at + 1 < text.len() => {
                let mut plain = String::with_capacity(text.len());
                plain.push_str(&text[..at]);
                plain.push_str(&text[at + 1..]);
                (std::borrow::Cow::Owned(plain), Some(at))
            }
            _ => (std::borrow::Cow::Borrowed(text), None),
        };
        let bold = self.windows[i].font_bold;
        let lines: Vec<String> = text
            .split('\n')
            .flat_map(|line| wrap_styled(line, scale, bold, room / squeeze))
            .collect();
        // Each line's byte offset in `text`, to find the hotkey's line.
        let mut starts = Vec::with_capacity(lines.len());
        let mut from = 0;
        for line in &lines {
            let at = text[from..].find(line.as_str()).map_or(from, |k| from + k);
            starts.push(at);
            from = at + line.len();
        }
        let mut step = 10.0 * scale;
        let block = 7.0 * scale + step * (lines.len() - 1) as f32;
        let mut y = r[1] + (r[3] - block) / 2.0;
        // A wrapped static text is one `Render2DSentence`: its lines a
        // font height apart (`Cursor.Y += char_height`, GDI's `tmHeight`),
        // the block `getSize` high and centred in whole pixels
        // (`drawStaticTextText`'s `size.y / 2 - textHeight / 2`), each
        // line's capitals the face's ascent less its capital height below
        // its cell's top.
        if self.windows[i].kind == "STATICTEXT" && lines.len() > 1 {
            if let Some((face, _)) =
                crate::font::atlas_for(bold).and_then(|(a, _)| a.face_for(7.0 * scale))
            {
                let height = self.font_height(i, width);
                let total = height * lines.len() as i32;
                let top = r[1].round() as i32 + r[3].round() as i32 / 2 - total / 2;
                step = height as f32;
                y = top as f32 + face.ascent - face.cap;
            }
        }
        let width_of = |line: &str| HudFrame::text_width_styled(line, scale, bold) * squeeze;
        // `drawStaticTextText`: a centred static text centres the block
        // (`getSize`'s widest line); its lines start at the block's left
        // unless `WRAP_CENTERED` centres each (`setWordWrapCentered`).
        let block_left =
            (self.windows[i].kind == "STATICTEXT" && centred && !self.windows[i].wrap_centered)
                .then(|| {
                    let widest = lines.iter().map(|l| width_of(l)).fold(0.0, f32::max);
                    r[0] + (r[2] - widest) / 2.0
                });
        for (k, line) in lines.iter().enumerate() {
            let tw = width_of(line);
            let x = match block_left {
                Some(x) => x,
                None if centred => r[0] + (r[2] - tw) / 2.0,
                None => r[0] + 7.0,
            };
            frame.text_styled(x, y, scale, squeeze, bold, line, rgba(colour));
            if let Some(at) = hotkey {
                let start = starts[k];
                if (start..start + line.len()).contains(&at) {
                    let before = &line[..at - start];
                    let c: String = line[at - start..].chars().take(1).collect();
                    let hx = x + width_of(before);
                    frame.text_styled(hx, y, scale, squeeze, bold, &c, HOTKEY_TEXT_COLOUR);
                    hotkey = None;
                }
            }
            y += step;
        }
    }

    /// Window `i`'s text: as set, else its label.
    pub fn label(&self, i: usize) -> &str {
        self.state[i].text.as_deref().unwrap_or(&self.labels[i])
    }

    /// `drawTypeText`: the first `chars` characters of static text `i`'s
    /// label where its whole label would stand (centred or 7 in, by the
    /// whole text's size), in its enabled colour, hidden or not.
    pub fn draw_typed(
        &self,
        frame: &mut HudFrame,
        i: usize,
        width: f32,
        height: f32,
        chars: usize,
    ) {
        let w = &self.windows[i];
        let s = &self.state[i];
        let full = s.text.as_deref().unwrap_or(&self.labels[i]);
        if full.is_empty() {
            return;
        }
        let colour = s.text_color.unwrap_or(w.text_colors[ENABLED]);
        if colour[3] == 0 {
            return;
        }
        let r = self.rect(i, width, height);
        let scale = self.text_scale(i, width);
        let squeeze = if w.font_generals {
            crate::font::atlas().map_or(1.0, |a| a.generals_squeeze())
        } else {
            1.0
        };
        let tw = HudFrame::text_width_squeezed(full, scale, squeeze);
        let x = if w.centered {
            r[0] + (r[2] - tw) / 2.0
        } else {
            r[0] + 7.0
        };
        let y = r[1] + (r[3] - 7.0 * scale) / 2.0;
        let partial: String = full.chars().take(chars).collect();
        frame.text_squeezed(x, y, scale, squeeze, &partial, rgba(colour));
    }

    /// Everything shown, `cursor` hiliting the control under it.
    /// `PushButtonImageDrawThree`: a push button's enabled left, right and
    /// middle images over its rectangle, without its text, hidden or not.
    pub fn draw_three_enabled(&self, frame: &mut HudFrame, i: usize, width: f32, height: f32) {
        let r = self.rect(i, width, height);
        self.three(frame, &self.windows[i].draw[ENABLED], [0, 6, 5], r);
    }

    pub fn draw(&self, frame: &mut HudFrame, width: f32, height: f32, cursor: [f32; 2]) {
        let hover = self.hit(cursor, width, height).map(|(i, _)| i);
        for i in 0..self.windows.len() {
            if !self.visible(i) {
                continue;
            }
            let w = &self.windows[i];
            let s = &self.state[i];
            let r = self.rect(i, width, height);
            let which = if !self.enabled(i) {
                DISABLED
            } else if hover == Some(i) {
                HILITE
            } else {
                ENABLED
            };
            let list = if w.draw[which].is_empty() {
                &w.draw[ENABLED]
            } else {
                &w.draw[which]
            };
            let label = s.text.as_deref().unwrap_or(&self.labels[i]);
            let text_colour = s.text_color.unwrap_or_else(|| {
                let c = w.text_colors[which];
                if c[3] == 0 {
                    w.text_colors[ENABLED]
                } else {
                    c
                }
            });
            if w.see_thru {
                continue;
            }
            match w.kind.as_str() {
                "PUSHBUTTON" => {
                    // `WIN_STATE_SELECTED`: held down, or a `CHECK_LIKE`
                    // button that is on.
                    let selected = self.pressed == Some(i) || (w.check_like && s.checked);
                    self.push_button(frame, i, which, selected, r);
                    self.text(
                        frame,
                        i,
                        r,
                        &label.replace('&', ""),
                        text_colour,
                        true,
                        width,
                    );
                }
                "RADIOBUTTON" => {
                    // `W3DGadgetRadioButtonImageDraw`: the left end, the
                    // repeated middle and the right end, entries 0, 1 and 2
                    // of the state's list; a selected button (whatever the
                    // mouse) takes the hilite list's 3, 4 and 5. The text
                    // keeps the state's colour (`drawRadioButtonText`).
                    let (pieces, idx) = if s.checked && which != DISABLED {
                        let hilite = if w.draw[HILITE].is_empty() {
                            list
                        } else {
                            &w.draw[HILITE]
                        };
                        (hilite, [3, 5, 4])
                    } else {
                        (list, [0, 2, 1])
                    };
                    if !(w.image_status && self.three(frame, pieces, idx, r)) {
                        self.plain(frame, list.first(), w.image_status, r);
                    }
                    self.text(
                        frame,
                        i,
                        r,
                        &label.replace('&', ""),
                        text_colour,
                        true,
                        width,
                    );
                }
                "STATICTEXT" => {
                    self.plain(frame, list.first(), w.image_status, r);
                    self.text(frame, i, r, label, text_colour, w.centered, width);
                }
                "ENTRYFIELD" => {
                    if !(w.image_status && self.three(frame, list, [0, 1, 2], r)) {
                        self.plain(frame, list.first(), false, r);
                    }
                    self.text(frame, i, r, label, text_colour, false, width);
                }
                "CHECKBOX" => {
                    // The box (1 unchecked, 2 checked) at the left, a
                    // square of the window's height, then the label.
                    let b = [r[0], r[1], r[3], r[3]];
                    let k = if s.checked { 2 } else { 1 };
                    if !(w.image_status && self.image(list.get(k)).is_some()) {
                        self.plain(frame, list.get(k), false, b);
                    } else {
                        self.plain(frame, list.get(k), true, b);
                    }
                    let t = [r[0] + r[3], r[1], r[2] - r[3], r[3]];
                    self.text(frame, i, t, label, text_colour, false, width);
                }
                "COMBOBOX" => {
                    // `W3DGadgetComboBoxImageDraw` under `IMAGE`: image 0
                    // alone; else the fill and the border.
                    self.plain(frame, list.first(), w.image_status, r);
                    // `gogoGadgetComboBox`'s children: the text entry over
                    // all but the 21 pixels at the right, which the
                    // drop-down push button takes.
                    let pick = |lists: &[Vec<Draw>; 3]| -> Vec<Draw> {
                        if lists[which].is_empty() {
                            lists[ENABLED].clone()
                        } else {
                            lists[which].clone()
                        }
                    };
                    let button_width = COMBO_BUTTON_WIDTH.min(r[2]);
                    let edit = [r[0], r[1], r[2] - button_width, r[3]];
                    let button = [r[0] + r[2] - button_width, r[1], button_width, r[3]];
                    let edit_list = pick(&w.combo_edit);
                    let button_list = pick(&w.combo_button);
                    if w.image_status {
                        // `W3DGadgetTextEntryImageDraw`: the ends and the
                        // repeating centre.
                        self.three(frame, &edit_list, [0, 1, 2], edit);
                    }
                    let shown = s.selected.and_then(|k| s.items.get(k));
                    if let Some((t, c)) = shown {
                        self.text(frame, i, edit, t, *c, false, width);
                    }
                    // `W3DGadgetPushButtonImageDraw`: image 0 over the
                    // button.
                    if w.image_status && self.image(button_list.first()).is_some() {
                        self.plain(frame, button_list.first(), true, button);
                        continue;
                    }
                    // The drop-down button's arrow.
                    let a = r[3] * 0.3;
                    let (cx, cy) = (r[0] + r[2] - r[3] / 2.0, r[1] + r[3] / 2.0);
                    for k in 0..(a as i32).max(1) {
                        let half = a - k as f32;
                        frame.rect(
                            cx - half,
                            cy - a / 2.0 + k as f32,
                            half * 2.0,
                            1.0,
                            rgba(text_colour),
                        );
                    }
                }
                "SCROLLLISTBOX" if !s.image_rows.is_empty() => {
                    self.plain(frame, list.first(), false, r);
                    // `W3DGadgetListBoxImageDraw`'s `drawListBoxText`: rows
                    // from 4 below the top, each a line one more than its
                    // height; a cell centred in its column (the first one
                    // pixel narrower), one pixel down.
                    let total = r[2] as i32;
                    let widths: Vec<i32> = w.columns.iter().map(|p| p * total / 100).collect();
                    let mut y = r[1] as i32 + 4;
                    for row in &s.image_rows {
                        let row_height = row.height(width, height);
                        for &(column, image, size, colour) in &row.cells {
                            let [cw, ch] = row.size(size, width, height);
                            let Some(image) = image else { continue };
                            let Some(&col_width) = widths.get(column) else {
                                continue;
                            };
                            let x = r[0] as i32 + widths[..column].iter().sum::<i32>();
                            let cw = if column == 0 { cw - 1 } else { cw };
                            let ox = if cw < col_width {
                                x + (col_width - cw) / 2
                            } else {
                                x
                            };
                            let oy = if ch < row_height {
                                y + (row_height - ch) / 2
                            } else {
                                y
                            } + 1;
                            let ox = ox.max(r[0] as i32 + 1);
                            frame.image(
                                &image,
                                ox as f32,
                                oy as f32,
                                cw as f32,
                                ch as f32,
                                rgba(colour),
                            );
                        }
                        y += row_height + 1;
                    }
                }
                "SCROLLLISTBOX" => {
                    self.plain(frame, list.first(), false, r);
                    let rows = self.rows_shown(i, width, height);
                    self.list_scroll_buttons(frame, i, r, rows);
                    // `drawListBoxText`: the selected row's hilite bar (the
                    // state's images 1 to 4; none without them), then each
                    // cell's lines from its column's left plus
                    // `TEXT_X_OFFSET`, clipped to the column.
                    let text = self.list_text(i, width, height);
                    let bottom = (r[1] + r[3]) as i32 - 1;
                    for row in &text.rows {
                        if s.selected == Some(row.item) {
                            let y1 = (row.y + row.height + 1).min(bottom);
                            let bar = [text.x + 1, row.y, text.x + text.draw_width, y1];
                            self.hilite_bar(frame, list, bar);
                        }
                        let mut cx = text.x;
                        for (cell, &cw) in row.cells.iter().zip(&text.columns) {
                            let mark = frame.mark();
                            for (l, line) in cell.iter().enumerate() {
                                if line.is_empty() || row.colour[3] == 0 {
                                    continue;
                                }
                                let ly = (row.y + l as i32 * (text.line + 1)) as f32;
                                let ty = ly + (text.line as f32 - 7.0 * text.scale) / 2.0;
                                frame.text_squeezed(
                                    (cx + TEXT_X_OFFSET) as f32,
                                    ty,
                                    text.scale,
                                    text.squeeze,
                                    line,
                                    rgba(row.colour),
                                );
                            }
                            frame.clip_x_since(mark, cx as f32, (cx + cw) as f32);
                            cx += cw;
                        }
                    }
                }
                "PROGRESSBAR" if w.image_status => {
                    self.progress_bar(frame, list, r, s.value);
                }
                "HORZSLIDER" if w.image_status => {
                    self.slider(frame, i, which == HILITE, r, width);
                }
                // `W3DDrawMapPreview` with a map draws in place of the
                // window's own draw.
                _ if s.map_preview.as_ref().is_some_and(|m| m.extent.is_some()) => {}
                _ => match (&s.enabled_image, w.image_status) {
                    (Some(image), true) => frame.image(image, r[0], r[1], r[2], r[3], [1.0; 4]),
                    _ => self.plain(frame, list.first(), w.image_status, r),
                },
            }
            if let Some(mp) = &s.map_preview {
                draw_map_preview(frame, r, s.picture.as_ref(), mp);
                let [x, y, w, h] = r.map(|v| v as i32);
                draw_skinny_border(frame, &mp.border, x - 1, y - 1, w + 2, h + 2);
            } else if let Some(picture) = &s.picture {
                frame.image(picture, r[0], r[1], r[2], r[3], [1.0; 4]);
            }
        }
        // The open combo box's list over everything (`WIN_STATUS_ABOVE`).
        if let Some(list) = self.drop_list(width, height) {
            list.draw(frame, width, height, cursor);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_preview_keeps_the_maps_shape() {
        // A tall map in a square window: bars at the sides.
        let (ul, lr) = find_draw_positions(10, 20, 128, 128, [0.0, 0.0, 2000.0, 2800.0]);
        assert_eq!((ul, lr), ([28, 20], [120, 148]));
        // A wide one: bars above and below.
        let (ul, lr) = find_draw_positions(0, 0, 100, 100, [0.0, 0.0, 1000.0, 500.0]);
        assert_eq!((ul, lr), ([0, 25], [100, 75]));
    }

    const SCRIPT: &str = "WINDOW
  WINDOWTYPE = USER;
  SCREENRECT = UPPERLEFT: 0 0,
               BOTTOMRIGHT: 800 600,
               CREATIONRESOLUTION: 800 600;
  NAME = \"Menu.wnd:Parent\";
  STATUS = ENABLED+IMAGE;
  ENABLEDDRAWDATA = IMAGE: Backdrop, COLOR: 0 0 128 255, BORDERCOLOR: 254 254 254 255;
  CHILD
  WINDOW
    WINDOWTYPE = PUSHBUTTON;
    SCREENRECT = UPPERLEFT: 100 50,
                 BOTTOMRIGHT: 300 80,
                 CREATIONRESOLUTION: 800 600;
    NAME = \"Menu.wnd:ButtonGo\";
    STATUS = ENABLED+HIDDEN+IMAGE;
    TEXT = \"GUI:Go\";
    TEXTCOLOR = ENABLED: 255 254 254 255, ENABLEDBORDER: 0 0 0 255,
                DISABLED: 122 48 1 255, DISABLEDBORDER: 64 64 64 255,
                HILITE: 168 255 12 255, HILITEBORDER: 1 1 1 255;
    ENABLEDDRAWDATA = IMAGE: Left, COLOR: 1 2 3 4, BORDERCOLOR: 5 6 7 8,
                      IMAGE: NoImage, COLOR: 0 0 0 0, BORDERCOLOR: 0 0 0 0;
  END
  ENDALLCHILDREN
END
";

    /// `SCRIPT`'s layout with its button shown, at 800 by 600: the button
    /// covers 100..300 by 50..80.
    fn button_layout() -> Layout {
        let mut windows = parse(SCRIPT);
        windows[1].hidden = false;
        let n = windows.len();
        Layout {
            windows,
            labels: vec![String::new(); n],
            state: vec![State::default(); n],
            ..Layout::default()
        }
    }

    #[test]
    fn a_runtime_size_is_in_screen_pixels_whatever_the_resolution() {
        let mut l = button_layout();
        assert_eq!(l.rect(1, 1600.0, 1200.0), [200.0, 100.0, 400.0, 60.0]);
        l.state[1].screen_size = Some([64, 64]);
        // `winSetSize`: the place scales, the size does not.
        assert_eq!(l.rect(1, 1600.0, 1200.0), [200.0, 100.0, 64.0, 64.0]);
    }

    const ON: [f32; 2] = [150.0, 60.0];
    const OFF: [f32; 2] = [50.0, 300.0];

    #[test]
    fn a_push_button_is_selected_while_held_and_clicks_as_it_comes_up_on_it() {
        let mut l = button_layout();
        assert!(l.clicks_on_release(1));
        // Down on it: selected, nothing sent yet.
        assert_eq!(l.push_down(ON, 800.0, 600.0), Some(1));
        assert_eq!(l.pressed, Some(1));
        // Moving about on it keeps it down.
        l.track([290.0, 75.0], 800.0, 600.0);
        assert_eq!(l.pressed, Some(1));
        // Up on it: `GBM_SELECTED`, and it is up again.
        assert_eq!(l.push_up([290.0, 75.0], 800.0, 600.0), Some(1));
        assert_eq!(l.pressed, None);
    }

    #[test]
    fn a_held_push_button_the_mouse_leaves_comes_up_and_does_not_click() {
        let mut l = button_layout();
        l.push_down(ON, 800.0, 600.0);
        // `GWM_MOUSE_LEAVING` clears the selection.
        l.track(OFF, 800.0, 600.0);
        assert_eq!(l.pressed, None);
        // Coming back hilites it but does not select it again.
        l.track(ON, 800.0, 600.0);
        assert_eq!(l.pressed, None);
        // So the up on it is not meant for it.
        assert_eq!(l.push_up(ON, 800.0, 600.0), None);
    }

    #[test]
    fn an_up_off_the_held_button_does_not_click() {
        let mut l = button_layout();
        l.push_down(ON, 800.0, 600.0);
        assert_eq!(l.push_up(OFF, 800.0, 600.0), None);
        assert_eq!(l.pressed, None);
        // A down off every button holds nothing.
        assert_eq!(l.push_down(OFF, 800.0, 600.0), None);
        assert_eq!(l.pressed, None);
    }

    #[test]
    fn mouse_down_and_check_like_buttons_do_not_wait_for_the_up() {
        let mut l = button_layout();
        l.windows[1].on_mouse_down = true;
        assert!(!l.clicks_on_release(1));
        // It still shows pushed while held.
        assert_eq!(l.push_down(ON, 800.0, 600.0), Some(1));
        l.windows[1].on_mouse_down = false;
        l.windows[1].check_like = true;
        assert!(!l.clicks_on_release(1));
        // A check-like button's down flips its check instead.
        assert_eq!(l.push_down(ON, 800.0, 600.0), None);
    }

    #[test]
    fn a_disabled_button_is_not_held() {
        let mut l = button_layout();
        l.state[1].disabled = true;
        assert_eq!(l.push_down(ON, 800.0, 600.0), None);
    }

    #[test]
    fn the_status_names_on_mouse_down_and_check_like() {
        let script = SCRIPT.replace(
            "STATUS = ENABLED+HIDDEN+IMAGE;",
            "STATUS = ENABLED+IMAGE+ON_MOUSE_DOWN+CHECK_LIKE;",
        );
        let w = parse(&script);
        assert!(w[1].on_mouse_down && w[1].check_like);
        assert!(!parse(SCRIPT)[1].on_mouse_down);
    }

    #[test]
    fn hotkey_text_and_the_tooltip_delay_are_read() {
        let script = SCRIPT.replace(
            "STATUS = ENABLED+HIDDEN+IMAGE;",
            "STATUS = ENABLED+WRAP_CENTERED+HOTKEY_TEXT;\n  TOOLTIPDELAY = 100;",
        );
        let w = parse(&script);
        assert!(w[1].hotkey_text);
        assert_eq!(w[1].tooltip_delay, 100);
        // `WinInstanceData`'s -1 when the script names none.
        let plain = parse(SCRIPT);
        assert!(!plain[1].hotkey_text);
        assert_eq!(plain[1].tooltip_delay, -1);
    }

    #[test]
    fn a_fonts_bold_and_wrap_centred_status_are_read() {
        let script = SCRIPT
            .replace(
                "STATUS = ENABLED+HIDDEN+IMAGE;",
                "STATUS = ENABLED+WRAP_CENTERED;",
            )
            .replace(
                "TEXT = \"GUI:Go\";",
                "TEXT = \"GUI:Go\";\n    FONT = NAME: \"Arial\", SIZE: 10, BOLD: 1;",
            );
        let w = parse(&script);
        assert!(w[1].font_bold && w[1].wrap_centered);
        let plain = parse(&SCRIPT.replace(
            "TEXT = \"GUI:Go\";",
            "TEXT = \"GUI:Go\";\n    FONT = NAME: \"Arial\", SIZE: 10, BOLD: 0;",
        ));
        assert!(!plain[1].font_bold && !plain[1].wrap_centered);
    }

    #[test]
    fn a_centred_static_texts_lines_start_at_the_blocks_left_unless_wrap_centred() {
        // `drawStaticTextText` centres the block by its widest line; only
        // `setWordWrapCentered` centres each line.
        let starts = |wrap_centered: bool| {
            let mut l = button_layout();
            l.windows[1].kind = "STATICTEXT".into();
            l.windows[1].draw = Default::default();
            l.windows[1].centered = true;
            l.windows[1].wrap_centered = wrap_centered;
            l.windows[1].rect = [100, 50, 500, 250];
            l.windows[1].font_size = 10;
            l.windows[1].text_colors = [[255, 255, 255, 255]; 3];
            l.state[1].text = Some("MOAB\nCountermeasures".into());
            let mut frame = HudFrame::new(800.0, 600.0, false);
            l.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
            let (xs, ys) = (frame.vertex_xs(), frame.vertex_ys());
            let top = ys.iter().copied().fold(f32::MIN, f32::max);
            // Clip y grows upwards: the first line's glyphs are the
            // highest; the rest are the second line's.
            let mut first = f32::MAX;
            let mut second = f32::MAX;
            for (x, y) in xs.iter().zip(&ys) {
                // Within 4 pixels of the top, else a line lower.
                if (top - y).abs() < 4.0 / 300.0 {
                    first = first.min(*x);
                } else if top - y > 8.0 / 300.0 {
                    second = second.min(*x);
                }
            }
            // In screen pixels.
            ((first + 1.0) * 400.0, (second + 1.0) * 400.0)
        };
        let (a, b) = starts(false);
        assert!((a - b).abs() <= 3.0, "block-left lines at {a} and {b}");
        let (a, b) = starts(true);
        assert!(a - b > 20.0, "centred lines at {a} and {b}");
    }

    #[test]
    fn a_hotkey_static_text_draws_its_hotkey_in_the_hotkey_colour() {
        let yellow = |hotkey: bool| {
            let mut l = button_layout();
            l.windows[1].kind = "STATICTEXT".into();
            l.windows[1].draw = Default::default();
            l.windows[1].text_colors = [[255, 255, 255, 255]; 3];
            l.windows[1].hotkey_text = hotkey;
            l.state[1].text = Some("&Dozer".into());
            let mut frame = HudFrame::new(800.0, 600.0, false);
            l.draw(&mut frame, 800.0, 600.0, [-1.0, -1.0]);
            frame
                .vertex_colours()
                .iter()
                .filter(|c| **c == HOTKEY_TEXT_COLOUR)
                .count()
        };
        // One glyph's six vertices, over the text drawn without its `&`.
        assert_eq!(yellow(true), 6);
        assert_eq!(yellow(false), 0);
    }

    #[test]
    fn the_script_gives_names_parents_states_and_draw_data() {
        let w = parse(SCRIPT);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].name, "Parent");
        assert_eq!(w[1].name, "ButtonGo");
        assert_eq!(w[1].parent, Some(0));
        assert_eq!(w[0].parent, None);
        assert_eq!(w[1].rect, [100, 50, 300, 80]);
        assert!(w[1].hidden && w[1].enabled && w[1].image_status);
        assert_eq!(w[1].text, "GUI:Go");
        assert_eq!(w[1].text_colors[HILITE], [168, 255, 12, 255]);
        assert_eq!(
            w[1].draw[ENABLED],
            vec![
                Draw {
                    image: Some("Left".into()),
                    color: [1, 2, 3, 4],
                    border: [5, 6, 7, 8]
                },
                Draw {
                    image: None,
                    color: [0; 4],
                    border: [0; 4]
                }
            ]
        );
    }
}
