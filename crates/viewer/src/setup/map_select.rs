// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The map list (`SkirmishMapSelectMenu.cpp`): its rows, folders and
//! selection, scrolling, and the selected map's preview (`W3DDrawMapPreview`).

use super::*;

/// What `W3DDrawMapPreview` draws for `map`: its extent and supply and
/// tech positions (`positionAdditionalImages`), and the images it uses.
pub(super) fn map_preview(
    fs: &mut FileSystem,
    images: &mut ImageLoader,
    map: Option<&MapEntry>,
) -> MapPreview {
    let mut find = |n: &str| images.find(fs, n.as_bytes());
    MapPreview {
        extent: map.map(|m| m.extent),
        supply: map.map(|m| m.supply.clone()).unwrap_or_default(),
        tech: map.map(|m| m.tech.clone()).unwrap_or_default(),
        cash: find("Cash"),
        tech_image: find("TecBuilding"),
        border: SKINNY_BORDER.map(&mut find),
    }
}

impl Setup {
    /// What `W3DDrawMapPreview` draws for `map` (`positionStartSpots`'
    /// `winSetUserData` and `positionAdditionalImages`).
    pub(crate) fn map_preview(&mut self, map: Option<&MapEntry>) -> MapPreview {
        match (&mut self.fs, &mut self.images) {
            (Some(fs), Some(images)) => map_preview(fs, images, map),
            _ => MapPreview::default(),
        }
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

    /// `populateMapListboxNoReset`'s rows for one directory: the maps by
    /// player count, then by display name without case; of the maps with
    /// one name and count (a set of names) the last by file; then those
    /// of the directory (`Maps\` or the user data's) with `multiplayer`
    /// and a name, but for the two broken Generals maps patch 1.03 hides.
    pub(super) fn map_rows_of(&self, official: bool, multiplayer: bool) -> Vec<usize> {
        let mut rows: Vec<usize> = (0..self.maps.len()).collect();
        let key = |k: usize| {
            let m = &self.maps[k];
            (m.players, m.label.to_lowercase())
        };
        rows.sort_by(|&a, &b| {
            key(a)
                .cmp(&key(b))
                .then_with(|| self.maps[a].file.cmp(&self.maps[b].file))
        });
        let mut kept: Vec<usize> = Vec::with_capacity(rows.len());
        for k in rows {
            if kept.last().is_some_and(|&last| key(last) == key(k)) {
                kept.pop();
            }
            kept.push(k);
        }
        kept.retain(|&k| {
            let m = &self.maps[k];
            let file = m.file.to_ascii_lowercase();
            m.official == official
                && m.multiplayer == multiplayer
                && !m.label.is_empty()
                && file != "maps\\armored fury\\armored fury.map"
                && file != "maps\\scorched earth\\scorched earth.map"
        });
        kept
    }

    /// The map list's rows, as `SkirmishMapSelectMenuInit` fills it: the
    /// game's multiplayer maps, or the user data's maps (its other maps
    /// first, then its multiplayer ones).
    pub(super) fn map_rows(&self) -> Vec<usize> {
        if self.user_maps {
            let mut rows = self.map_rows_of(false, false);
            rows.extend(self.map_rows_of(false, true));
            rows
        } else {
            self.map_rows_of(true, true)
        }
    }

    /// `populateMapListbox` selecting the game's map: its row, else the
    /// first (`selectionIndex` starts at 0, "always select *something*").
    /// The user list's second pass sets the selection again, so a map of
    /// its first pass loses it to row 0.
    pub(super) fn select_map_row(&mut self) {
        let wanted = self.map_before;
        let last_pass = if self.user_maps {
            self.map_rows_of(false, true)
        } else {
            self.map_rows_of(true, true)
        };
        let rows = self.map_rows();
        self.map = if last_pass.contains(&wanted) {
            wanted
        } else {
            rows.first().copied().unwrap_or(wanted)
        };
    }

    /// `SkirmishMapSelectMenuInit`: the list of the game's map's directory
    /// (`m_isOfficial`).
    pub(super) fn open_map_list(&mut self) {
        self.user_maps = self.maps.get(self.map_before).is_some_and(|m| !m.official);
        self.select_map_row();
    }

    /// `GBM_SELECTED` on `RadioButtonSystemMaps` or `RadioButtonUserMaps`.
    pub(super) fn show_map_dir(&mut self, user: bool) {
        self.user_maps = user;
        self.select_map_row();
    }

    /// `GLM_SELECTED`: the preview follows the row's map.
    pub(super) fn map_row_selected(&mut self, row: Option<usize>) {
        if let Some(k) = row.and_then(|r| self.map_rows().get(r).copied()) {
            self.map = k;
        }
    }

    /// The map list's OK: the map is chosen and every start spot cleared.
    pub(super) fn accept_map(&mut self) {
        for slot in &mut self.slots {
            slot.start_pos = -1;
        }
        self.screen = Screen::Options;
    }

    /// The skirmish's or the LAN game's map list is up.
    pub(super) fn in_map_select(&self) -> bool {
        matches!(
            self.screen,
            Screen::MapSelect | Screen::Lan(lan_shell::LanScreen::MapSelect)
        )
    }

    pub(super) fn scroll_to_map(&mut self, h: f32) {
        let Some(map) = self.map_rows().iter().position(|&k| k == self.map) else {
            return;
        };
        let Some(m) = &mut self.map_select else {
            return;
        };
        let Some(i) = m.find("ListboxMap") else {
            return;
        };
        let rows = m.rows_shown(i, h * 1.6, h);
        let s = &mut m.state[i];
        if map < s.scroll {
            s.scroll = map;
        } else if map >= s.scroll + rows {
            s.scroll = map + 1 - rows;
        }
    }

    /// The wheel scrolls an open combo box's list or the map list.
    pub fn wheel(&mut self, notches: f32, h: f32) {
        let step = if notches > 0.0 { -1 } else { 1 };
        let map_select = self.in_map_select();
        let Some(layout) = self.layout_mut() else {
            return;
        };
        let target = layout
            .open
            .or_else(|| map_select.then(|| layout.find("ListboxMap")).flatten());
        let Some(i) = target else { return };
        let len = layout.state[i].items.len();
        let shown = if layout.open == Some(i) {
            layout.windows[i].max_display
        } else {
            layout.rows_shown(i, h * 1.6, h)
        };
        let s = &mut layout.state[i];
        s.scroll = (s.scroll as i32 + step).clamp(0, len.saturating_sub(shown) as i32) as usize;
    }
}

pub(super) fn folder_name(file: &str) -> String {
    file.rsplit(['\\', '/']).nth(1).unwrap_or(file).to_owned()
}
