//! The pre-game skirmish setup `play` shows when it is started without
//! arguments: the multiplayer maps of `Maps\MapCache.ini` with the
//! selected map's preview picture, the player's side, the computer's side,
//! its difficulty, and a start button. Retail's skirmish menu is a WND
//! layout this port does not load; this is the port's own layout in the
//! shell's colours (dark panels, thin steel frames, gold highlights).

use crate::hud::{HudFrame, HudTexture, ImageRef};
use iron_dunes_data::game_text::GameText;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;

/// The HUD texture id of the selected map's preview.
pub const PREVIEW_TEXTURE: u32 = 0xFFFE_0001;

/// The playable sides (`PlayerTemplate.ini`'s `PlayableSide = Yes`, the
/// boss general aside).
pub const FACTIONS: [&str; 12] = [
    "FactionAmerica",
    "FactionChina",
    "FactionGLA",
    "FactionAmericaSuperWeaponGeneral",
    "FactionAmericaLaserGeneral",
    "FactionAmericaAirForceGeneral",
    "FactionChinaTankGeneral",
    "FactionChinaInfantryGeneral",
    "FactionChinaNukeGeneral",
    "FactionGLAToxinGeneral",
    "FactionGLADemolitionGeneral",
    "FactionGLAStealthGeneral",
];

const DIFFICULTIES: [&str; 3] = ["EASY", "NORMAL", "HARD"];

const BACKDROP: [f32; 4] = [0.03, 0.04, 0.06, 1.0];
const PANEL: [f32; 4] = [0.07, 0.09, 0.12, 0.95];
const STEEL: [f32; 4] = [0.36, 0.43, 0.52, 1.0];
const GOLD: [f32; 4] = [1.0, 0.8, 0.25, 1.0];
const TEXT: [f32; 4] = [0.82, 0.86, 0.9, 1.0];
const DIM: [f32; 4] = [0.5, 0.55, 0.6, 1.0];
const ROW: f32 = 24.0;

/// A map the list offers.
#[derive(Debug, Clone, PartialEq)]
pub struct MapEntry {
    /// The archive path, which `--map` matches.
    pub file: String,
    pub label: String,
    pub players: i32,
}

/// What the player chose.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub map: String,
    pub faction: String,
    pub ai_faction: String,
    pub difficulty: i32,
}

/// What a click or key asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Start(Choice),
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Map(usize),
    Side(usize, i32),
    Difficulty(i32),
    Start,
    Quit,
}

pub struct Setup {
    pub maps: Vec<MapEntry>,
    pub map: usize,
    scroll: usize,
    sides: Vec<String>,
    pub faction: usize,
    pub ai_faction: usize,
    pub difficulty: i32,
    /// Started: the screen says the map is loading.
    pub starting: bool,
    fs: Option<FileSystem>,
    /// The map whose preview the HUD has, and its picture's size.
    preview: Option<(usize, Option<(u32, u32)>)>,
}

/// The rectangles of the layout.
struct Layout {
    list: [f32; 4],
    rows: usize,
    side: [f32; 4],
    preview: [f32; 4],
    options: [f32; 2],
    start: [f32; 4],
    quit: [f32; 4],
}

fn layout(w: f32, h: f32) -> Layout {
    let m = 40.0;
    let top = 110.0;
    let list_w = (w * 0.46).max(280.0);
    let list = [m, top, list_w, h - top - m];
    let rows = (((list[3] - 50.0) / ROW).floor() as usize).max(1);
    let sx = m + list_w + 30.0;
    let side = [sx, top, w - sx - m, h - top - m];
    let p = (side[2] - 40.0).min(side[3] * 0.42).max(80.0);
    let preview = [sx + (side[2] - p) / 2.0, top + 20.0, p, p];
    let options = [sx + 20.0, preview[1] + p + 30.0];
    let bw = 150.0;
    let start = [side[0] + side[2] - bw - 20.0, h - m - 60.0, bw, 40.0];
    let quit = [side[0] + 20.0, h - m - 60.0, 110.0, 40.0];
    Layout {
        list,
        rows,
        side,
        preview,
        options,
        start,
        quit,
    }
}

fn inside(r: [f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

/// The option rows: the label's line and its arrows or choices.
fn option_row(l: &Layout, row: usize) -> f32 {
    l.options[1] + row as f32 * 44.0
}

impl Setup {
    /// The multiplayer maps of two or more players from `MapCache.ini`,
    /// named as the game names them; the defaults selected.
    pub fn new(
        mut fs: Option<FileSystem>,
        text: Option<&GameText>,
        map: Option<&str>,
        faction: &str,
        ai_faction: &str,
        difficulty: i32,
    ) -> Self {
        let mut maps = Vec::new();
        if let Some(fs) = &mut fs {
            let mut data = iron_dunes_data::GameData::default();
            let mut bytes = Vec::new();
            if matches!(fs.copy(b"Maps\\MapCache.ini", &mut bytes), Ok(Some(_))) {
                let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
            }
            for (key, meta) in &data.map_cache {
                if !meta.is_multiplayer || meta.num_players < 2 {
                    continue;
                }
                let label = match text {
                    Some(t) => String::from_utf16_lossy(&meta.display_text(t)),
                    None => String::new(),
                };
                let file = String::from_utf8_lossy(key).into_owned();
                let label = if label.trim().is_empty() {
                    folder_name(&file)
                } else {
                    label
                };
                maps.push(MapEntry {
                    file,
                    label,
                    players: meta.num_players,
                });
            }
        }
        maps.sort_by(|a, b| {
            a.label
                .to_ascii_lowercase()
                .cmp(&b.label.to_ascii_lowercase())
        });
        let wanted = map.unwrap_or("Tournament Desert").to_ascii_lowercase();
        let selected = maps
            .iter()
            .position(|m| m.file.to_ascii_lowercase().contains(&wanted))
            .unwrap_or(0);
        let sides: Vec<String> = FACTIONS
            .iter()
            .map(|f| {
                let label = format!("INI:{f}");
                match text {
                    Some(t) => {
                        let (s, found) = t.fetch(label.as_bytes());
                        if found {
                            String::from_utf16_lossy(&s)
                        } else {
                            f.trim_start_matches("Faction").to_owned()
                        }
                    }
                    None => f.trim_start_matches("Faction").to_owned(),
                }
            })
            .collect();
        let side = |name: &str| FACTIONS.iter().position(|f| *f == name).unwrap_or(0);
        let scroll = selected
            .saturating_sub(4)
            .min(maps.len().saturating_sub(layout(1280.0, 800.0).rows));
        Self {
            maps,
            map: selected,
            scroll,
            sides,
            faction: side(faction),
            ai_faction: side(ai_faction),
            difficulty: difficulty.clamp(0, 2),
            starting: false,
            fs,
            preview: None,
        }
    }

    /// The choice as it stands.
    pub fn choice(&self) -> Option<Choice> {
        let map = self.maps.get(self.map)?;
        Some(Choice {
            map: map.file.clone(),
            faction: FACTIONS[self.faction].to_owned(),
            ai_faction: FACTIONS[self.ai_faction].to_owned(),
            difficulty: self.difficulty,
        })
    }

    /// The selected map's preview (`<map>.tga` beside it) when the
    /// selection has changed since the HUD was given one.
    pub fn preview_texture(&mut self) -> Option<HudTexture> {
        if self.preview.is_some_and(|(m, _)| m == self.map) {
            return None;
        }
        let file = self.maps.get(self.map)?.file.clone();
        let tga = format!("{}.tga", file.trim_end_matches(".map"));
        let mut bytes = Vec::new();
        let found = self
            .fs
            .as_mut()
            .is_some_and(|fs| matches!(fs.copy(tga.as_bytes(), &mut bytes), Ok(Some(_))));
        let picture = found
            .then(|| iron_dunes_formats::texture::decode_tga(&bytes).ok())
            .flatten()
            .map(|rgba| {
                let (w, h) = (rgba.width, rgba.height);
                let mut out = vec![0u8; w * h * 4];
                for y in 0..h {
                    let src = if rgba.top_down { y } else { h - 1 - y };
                    out[y * w * 4..(y + 1) * w * 4]
                        .copy_from_slice(&rgba.pixels[src * w * 4..(src + 1) * w * 4]);
                }
                for px in out.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
                HudTexture {
                    width: w as u32,
                    height: h as u32,
                    rgba: out,
                }
            });
        self.preview = Some((self.map, picture.as_ref().map(|p| (p.width, p.height))));
        picture
    }

    fn hit(&self, l: &Layout, p: [f32; 2]) -> Option<Hit> {
        if inside(l.start, p) {
            return Some(Hit::Start);
        }
        if inside(l.quit, p) {
            return Some(Hit::Quit);
        }
        let first = l.list[1] + 40.0;
        if inside([l.list[0], first, l.list[2], l.rows as f32 * ROW], p) {
            let i = self.scroll + ((p[1] - first) / ROW) as usize;
            return (i < self.maps.len()).then_some(Hit::Map(i));
        }
        let x = l.options[0];
        let right = l.side[0] + l.side[2] - 20.0;
        for row in 0..2 {
            let y = option_row(l, row) + 20.0;
            if p[1] >= y - 4.0 && p[1] < y + 22.0 {
                if p[0] >= x && p[0] < x + 30.0 {
                    return Some(Hit::Side(row, -1));
                }
                if p[0] >= right - 30.0 && p[0] < right {
                    return Some(Hit::Side(row, 1));
                }
            }
        }
        let y = option_row(l, 2) + 20.0;
        if p[1] >= y - 4.0 && p[1] < y + 22.0 {
            let w = (right - x) / 3.0;
            let i = ((p[0] - x) / w).floor();
            if (0.0..3.0).contains(&i) {
                return Some(Hit::Difficulty(i as i32));
            }
        }
        None
    }

    /// A left click at `p` on a `w` by `h` window.
    pub fn click(&mut self, p: [f32; 2], w: f32, h: f32) -> Option<Action> {
        if self.starting {
            return None;
        }
        match self.hit(&layout(w, h), p)? {
            Hit::Map(i) => self.map = i,
            Hit::Side(row, d) => {
                let n = FACTIONS.len() as i32;
                let s = if row == 0 {
                    &mut self.faction
                } else {
                    &mut self.ai_faction
                };
                *s = ((*s as i32 + d).rem_euclid(n)) as usize;
            }
            Hit::Difficulty(d) => self.difficulty = d,
            Hit::Start => return self.start(),
            Hit::Quit => return Some(Action::Quit),
        }
        None
    }

    /// Starts with the choice as it stands.
    pub fn start(&mut self) -> Option<Action> {
        let choice = self.choice()?;
        self.starting = true;
        Some(Action::Start(choice))
    }

    /// Moves the selection by `d` maps, keeping it in view.
    pub fn step(&mut self, d: i32, h: f32) {
        if self.maps.is_empty() || self.starting {
            return;
        }
        let n = self.maps.len() as i32;
        self.map = (self.map as i32 + d).clamp(0, n - 1) as usize;
        let rows = layout(1280.0, h).rows;
        if self.map < self.scroll {
            self.scroll = self.map;
        } else if self.map >= self.scroll + rows {
            self.scroll = self.map + 1 - rows;
        }
    }

    /// Scrolls the list by mouse wheel notches.
    pub fn wheel(&mut self, notches: f32, h: f32) {
        let rows = layout(1280.0, h).rows;
        let max = self.maps.len().saturating_sub(rows) as i32;
        self.scroll = (self.scroll as i32 - notches.round() as i32 * 3).clamp(0, max) as usize;
    }

    pub fn draw(&self, frame: &mut HudFrame, w: f32, h: f32, cursor: [f32; 2]) {
        let l = layout(w, h);
        let hover = self.hit(&l, cursor);
        frame.rect(0.0, 0.0, w, h, BACKDROP);
        frame.rect(0.0, 0.0, w, 84.0, [0.0, 0.0, 0.0, 0.6]);
        frame.rect(0.0, 84.0, w, 2.0, STEEL);
        frame.text(40.0, 28.0, 4.0, "SKIRMISH", GOLD);
        let sub = "IRON DUNES  -  CHOOSE A MAP, YOUR SIDE AND YOUR OPPONENT";
        frame.text(
            40.0 + HudFrame::text_width("SKIRMISH", 4.0) + 30.0,
            42.0,
            1.6,
            sub,
            DIM,
        );
        // The map list.
        panel(frame, l.list);
        frame.text(l.list[0] + 14.0, l.list[1] + 12.0, 2.0, "MAPS", GOLD);
        let players = "PLAYERS";
        let pw = HudFrame::text_width(players, 1.6);
        frame.text(
            l.list[0] + l.list[2] - pw - 14.0,
            l.list[1] + 14.0,
            1.6,
            players,
            DIM,
        );
        let first = l.list[1] + 40.0;
        for (row, i) in (self.scroll..self.maps.len()).take(l.rows).enumerate() {
            let m = &self.maps[i];
            let y = first + row as f32 * ROW;
            if i == self.map {
                frame.rect(
                    l.list[0] + 4.0,
                    y,
                    l.list[2] - 8.0,
                    ROW,
                    [0.85, 0.62, 0.12, 0.35],
                );
                frame.rect(l.list[0] + 4.0, y, 3.0, ROW, GOLD);
            } else if hover == Some(Hit::Map(i)) {
                frame.rect(
                    l.list[0] + 4.0,
                    y,
                    l.list[2] - 8.0,
                    ROW,
                    [1.0, 1.0, 1.0, 0.07],
                );
            }
            let colour = if i == self.map { GOLD } else { TEXT };
            frame.text(l.list[0] + 16.0, y + 6.0, 1.8, &m.label, colour);
            let n = m.players.to_string();
            let nw = HudFrame::text_width(&n, 1.8);
            frame.text(l.list[0] + l.list[2] - nw - 24.0, y + 6.0, 1.8, &n, DIM);
        }
        if self.maps.len() > l.rows {
            // The scroll bar.
            let track = [l.list[0] + l.list[2] - 8.0, first, 4.0, l.rows as f32 * ROW];
            frame.rect(
                track[0],
                track[1],
                track[2],
                track[3],
                [1.0, 1.0, 1.0, 0.08],
            );
            let f = l.rows as f32 / self.maps.len() as f32;
            let at = self.scroll as f32 / self.maps.len() as f32;
            frame.rect(track[0], track[1] + at * track[3], 4.0, f * track[3], STEEL);
        }
        if self.maps.is_empty() {
            frame.text(l.list[0] + 16.0, first + 6.0, 1.8, "NO MAPS FOUND", DIM);
        }
        // The selected map and the sides.
        panel(frame, l.side);
        let pv = l.preview;
        frame.rect(pv[0] - 3.0, pv[1] - 3.0, pv[2] + 6.0, pv[3] + 6.0, STEEL);
        frame.rect(pv[0], pv[1], pv[2], pv[3], [0.0, 0.0, 0.0, 1.0]);
        if let Some((_, Some((iw, ih)))) = self.preview.filter(|(m, _)| *m == self.map) {
            let image = ImageRef {
                texture: PREVIEW_TEXTURE,
                lo: [0.0, 0.0],
                hi: [1.0, 1.0],
            };
            // Fitted, keeping the picture's shape.
            let k = (pv[2] / iw as f32).min(pv[3] / ih as f32);
            let (w, h) = (iw as f32 * k, ih as f32 * k);
            let (x, y) = (pv[0] + (pv[2] - w) / 2.0, pv[1] + (pv[3] - h) / 2.0);
            frame.image(&image, x, y, w, h, [1.0; 4]);
        }
        if let Some(m) = self.maps.get(self.map) {
            let tw = HudFrame::text_width(&m.label, 2.2);
            frame.text(
                pv[0] + (pv[2] - tw) / 2.0,
                pv[1] + pv[3] + 8.0,
                2.2,
                &m.label,
                GOLD,
            );
        }
        let x = l.options[0];
        let right = l.side[0] + l.side[2] - 20.0;
        for (row, (label, side)) in [
            ("YOUR SIDE", self.faction),
            ("OPPONENT (COMPUTER)", self.ai_faction),
        ]
        .into_iter()
        .enumerate()
        {
            let y = option_row(&l, row);
            frame.text(x, y, 1.5, label, DIM);
            let y = y + 20.0;
            frame.rect(x, y - 4.0, right - x, 26.0, [0.0, 0.0, 0.0, 0.4]);
            frame.frame(x, y - 4.0, right - x, 26.0, 1.0, STEEL);
            for (d, arrow, ax) in [(-1, "<", x + 10.0), (1, ">", right - 20.0)] {
                let c = if hover == Some(Hit::Side(row, d)) {
                    GOLD
                } else {
                    TEXT
                };
                frame.text(ax, y + 2.0, 2.0, arrow, c);
            }
            let name = &self.sides[side];
            let nw = HudFrame::text_width(name, 2.0);
            frame.text(x + (right - x - nw) / 2.0, y + 2.0, 2.0, name, TEXT);
        }
        let y = option_row(&l, 2);
        frame.text(x, y, 1.5, "COMPUTER DIFFICULTY", DIM);
        let y = y + 20.0;
        let bw = (right - x) / 3.0;
        for (i, name) in DIFFICULTIES.iter().enumerate() {
            let bx = x + i as f32 * bw;
            let on = i as i32 == self.difficulty;
            let fill = if on {
                [0.85, 0.62, 0.12, 0.45]
            } else if hover == Some(Hit::Difficulty(i as i32)) {
                [1.0, 1.0, 1.0, 0.08]
            } else {
                [0.0, 0.0, 0.0, 0.4]
            };
            frame.rect(bx + 2.0, y - 4.0, bw - 4.0, 26.0, fill);
            frame.frame(
                bx + 2.0,
                y - 4.0,
                bw - 4.0,
                26.0,
                1.0,
                if on { GOLD } else { STEEL },
            );
            let nw = HudFrame::text_width(name, 1.8);
            frame.text(
                bx + (bw - nw) / 2.0,
                y + 3.0,
                1.8,
                name,
                if on { GOLD } else { TEXT },
            );
        }
        button(frame, l.quit, "QUIT", hover == Some(Hit::Quit), false);
        let label = if self.starting { "LOADING..." } else { "START" };
        button(frame, l.start, label, hover == Some(Hit::Start), true);
        if self.starting {
            frame.rect(0.0, 0.0, w, h, [0.0, 0.0, 0.0, 0.35]);
            let msg = "LOADING THE MAP...";
            let mw = HudFrame::text_width(msg, 3.0);
            frame.text((w - mw) / 2.0, h / 2.0 - 10.0, 3.0, msg, GOLD);
        }
    }
}

fn panel(frame: &mut HudFrame, r: [f32; 4]) {
    frame.rect(r[0], r[1], r[2], r[3], PANEL);
    frame.frame(r[0], r[1], r[2], r[3], 1.5, STEEL);
    frame.rect(r[0], r[1], r[2], 3.0, [0.85, 0.62, 0.12, 0.8]);
}

fn button(frame: &mut HudFrame, r: [f32; 4], label: &str, hover: bool, primary: bool) {
    let fill = match (primary, hover) {
        (true, true) => [0.95, 0.72, 0.18, 1.0],
        (true, false) => [0.78, 0.56, 0.12, 1.0],
        (false, true) => [0.25, 0.3, 0.36, 1.0],
        (false, false) => [0.15, 0.18, 0.22, 1.0],
    };
    frame.rect(r[0], r[1], r[2], r[3], fill);
    frame.frame(r[0], r[1], r[2], r[3], 1.5, STEEL);
    let colour = if primary {
        [0.08, 0.06, 0.02, 1.0]
    } else {
        TEXT
    };
    let w = HudFrame::text_width(label, 2.4);
    frame.text(
        r[0] + (r[2] - w) / 2.0,
        r[1] + (r[3] - 17.0) / 2.0,
        2.4,
        label,
        colour,
    );
}

/// `maps\tournament desert\tournament desert.map` as `tournament desert`.
fn folder_name(file: &str) -> String {
    file.rsplit(['\\', '/']).nth(1).unwrap_or(file).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Setup {
        let mut s = Setup::new(None, None, None, "FactionChina", "FactionGLA", 1);
        s.maps = ["Alpha", "Bravo", "Tournament Desert"]
            .iter()
            .map(|n| MapEntry {
                file: format!("maps\\{n}\\{n}.map").to_ascii_lowercase(),
                label: (*n).to_owned(),
                players: 2,
            })
            .collect();
        s
    }

    #[test]
    fn clicks_choose_the_map_the_sides_and_the_difficulty_then_start() {
        let mut s = setup();
        assert_eq!(s.faction, 1);
        assert_eq!(s.ai_faction, 2);
        let l = layout(1280.0, 800.0);
        s.click(
            [l.list[0] + 30.0, l.list[1] + 40.0 + ROW * 1.5],
            1280.0,
            800.0,
        );
        assert_eq!(s.map, 1);
        let right = l.side[0] + l.side[2] - 20.0;
        s.click([right - 10.0, option_row(&l, 0) + 20.0], 1280.0, 800.0);
        assert_eq!(s.faction, 2);
        s.click(
            [l.options[0] + 10.0, option_row(&l, 1) + 20.0],
            1280.0,
            800.0,
        );
        assert_eq!(s.ai_faction, 1);
        s.click([right - 5.0, option_row(&l, 2) + 20.0], 1280.0, 800.0);
        assert_eq!(s.difficulty, 2);
        let start = s.click([l.start[0] + 5.0, l.start[1] + 5.0], 1280.0, 800.0);
        assert_eq!(
            start,
            Some(Action::Start(Choice {
                map: "maps\\bravo\\bravo.map".into(),
                faction: "FactionGLA".into(),
                ai_faction: "FactionChina".into(),
                difficulty: 2,
            }))
        );
        assert!(s.starting);
        let mut frame = HudFrame::new(1280.0, 800.0, false);
        s.draw(&mut frame, 1280.0, 800.0, [0.0, 0.0]);
        assert!(!frame.is_empty());
    }

    #[test]
    fn a_map_folder_names_it_without_a_cached_name() {
        assert_eq!(
            folder_name("maps\\tournament desert\\tournament desert.map"),
            "tournament desert"
        );
    }
}
