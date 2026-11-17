// Based on EA's ReplayMenu.cpp (PopulateReplayFileListbox,
// GetReplayFilenameFromListbox, ReplayMenuInit, ReplayMenuSystem,
// deleteReplay, copyReplay), GameState.cpp (getUnicodeTimeBuffer,
// getUnicodeDateBuffer), TheSuperHackers' ReplayMenu.cpp (the time and
// date in one column, createMapName) and the Menus/ReplayMenu.wnd layout.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The main menu's LOAD REPLAY screen (`ReplayMenu.wnd`): the replays in
//! the user's `Replays` directory, one row each of four columns (the name,
//! the time, the version and the map), and the load, delete, copy and back
//! buttons.
//!
//! The directory is `Replays` beside `Options.ini`
//! ([`iron_dunes_tools::lan_replay::default_replay_dir`]), where the port's
//! LAN games record. A row is greyed when the replay is not 1.04's
//! (`header.versionNumber`), as retail greys a replay of another version.
use crate::wnd::Layout;
use iron_dunes_formats::replay::{parse_replay_header, ReplayHeader, ReplaySystemTime};
use std::path::{Path, PathBuf};

/// Retail 1.04's `Version::getVersionNumber`.
const VERSION_NUMBER: u32 = (1 << 16) | 4;

/// `getLastReplayFileName` in the port (`LastReplay.rep`'s stem).
const LAST_REPLAY: &str = "LastReplay";

/// A replay the list shows.
#[derive(Debug, Clone)]
pub struct ReplayEntry {
    pub path: PathBuf,
    pub header: ReplayHeader,
}

/// `getFileListInDirectory(getReplayDir(), "*.rep", TRUE)`, a sorted set
/// of the paths ([`collect_replays`]), and `readReplayHeader` with `ParseAsciiStringToGameInfo`: the
/// replays whose headers and game options read.
pub fn list_replays(dir: &Path) -> Vec<ReplayEntry> {
    let mut paths = Vec::new();
    collect_replays(dir, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            let header = parse_replay_header(&bytes).ok()?;
            header.game_info.as_ref()?;
            Some(ReplayEntry { path, header })
        })
        .collect()
}

/// The `.rep` files directly in `dir`. `getFileListInDirectory` searches
/// the subdirectories too, but `readReplayHeader` opens the bare file name
/// in the replay directory, so a replay in a subdirectory never lists.
fn collect_replays(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(read) = std::fs::read_dir(dir) else {
        return;
    };
    for path in read.flatten().map(|e| e.path()) {
        if path.is_file()
            && path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("rep"))
        {
            out.push(path);
        }
    }
}

/// `getUnicodeTimeBuffer`: `GetTimeFormatW` with `TIME_NOSECONDS` in the
/// default (US English) locale, `h:mm tt`.
pub fn time_text(t: &ReplaySystemTime) -> String {
    let h = match t.hour % 12 {
        0 => 12,
        h => h,
    };
    let tt = if t.hour < 12 { "AM" } else { "PM" };
    format!("{h}:{:02} {tt}", t.minute)
}

/// `getUnicodeDateBuffer`: `GetDateFormatW` with `DATE_SHORTDATE` in the
/// default (US English) locale, `M/d/yyyy`.
pub fn date_text(t: &ReplaySystemTime) -> String {
    format!("{}/{}/{}", t.month, t.day, t.year)
}

/// The time column of the oracle's four-column list (TheSuperHackers'
/// `PopulateReplayFileListbox`): `"%s %s"` of the time and the date.
pub fn time_date_text(t: &ReplaySystemTime) -> String {
    format!("{} {}", time_text(t), date_text(t))
}

/// `createMapName`: the map cache's display name, else the map path's
/// file name (after its last backslash).
fn map_name(label: Option<String>, map: &[u8]) -> String {
    label.unwrap_or_else(|| {
        let name = map.rsplit(|&b| b == b'\\').next().unwrap_or(map);
        String::from_utf8_lossy(name).into_owned()
    })
}

/// What the menu asks of the shell.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// `TheRecorder->playbackFile`.
    Play(PathBuf),
    /// The back button (`TheShell->pop()`).
    Close,
}

/// The yes/no box over the list (`MessageBoxYesNo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confirm {
    Delete,
    Copy,
}

/// A map's label (`TheMapCache->findMap(...)->m_displayName`), else none.
type MapLabel = Box<dyn Fn(&[u8]) -> Option<String>>;

/// The menu up.
pub struct ReplayMenu {
    pub layout: Layout,
    dir: PathBuf,
    entries: Vec<ReplayEntry>,
    /// `GUI:LastReplay`.
    last_replay: String,
    map_label: MapLabel,
    /// The delete or copy question up, answered by [`Self::answer`].
    pub confirm: Option<Confirm>,
    /// Where `copyReplay` copies to: the user's desktop.
    copy_dir: Option<PathBuf>,
}

impl ReplayMenu {
    /// `ReplayMenuInit`: the list filled, its first row selected.
    pub fn open(
        layout: Layout,
        dir: PathBuf,
        last_replay: String,
        map_label: impl Fn(&[u8]) -> Option<String> + 'static,
        copy_dir: Option<PathBuf>,
    ) -> Self {
        let mut menu = Self {
            layout,
            dir,
            entries: Vec::new(),
            last_replay,
            map_label: Box::new(map_label),
            confirm: None,
            copy_dir,
        };
        // TheSuperHackers' `ReplayMenuInit` (`ENABLE_GUI_HACKS`): the time
        // column, now with the date, swaps widths with the wider version
        // column.
        if let Some(i) = menu.layout.find("ListboxReplayFiles") {
            let columns = &mut menu.layout.windows[i].columns;
            if columns.len() == 4 && columns[1] < columns[2] {
                columns.swap(1, 2);
            }
        }
        menu.populate();
        menu
    }

    /// `PopulateReplayFileListbox`.
    pub fn populate(&mut self) {
        self.entries = list_replays(&self.dir);
        let items = self
            .entries
            .iter()
            .map(|e| {
                let h = &e.header;
                let stem = e
                    .path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let name = if stem.eq_ignore_ascii_case(LAST_REPLAY) {
                    self.last_replay.clone()
                } else {
                    stem
                };
                let map = h.game_info.as_ref().map_or(Vec::new(), |i| i.map.clone());
                let map = map_name((self.map_label)(&map), &map);
                let version = String::from_utf16_lossy(&h.version_string);
                let colour = if h.version_number == VERSION_NUMBER {
                    [255, 255, 255, 255]
                } else {
                    [128, 128, 128, 255]
                };
                let time = time_date_text(&h.system_time);
                (format!("{name}\t{time}\t{version}\t{map}"), colour)
            })
            .collect();
        if let Some(s) = self.layout.state_of("ListboxReplayFiles") {
            s.items = items;
            // `GadgetListBoxSetSelected(listbox, 0)`: none when empty.
            s.selected = (!s.items.is_empty()).then_some(0);
            s.scroll = 0;
        }
    }

    fn selected(&self) -> Option<&ReplayEntry> {
        let i = self.layout.find("ListboxReplayFiles")?;
        self.entries.get(self.layout.state[i].selected?)
    }

    /// A click on the list (its row) or a button. Under a question only
    /// [`Self::answer`] answers.
    pub fn click(&mut self, name: &str, row: Option<usize>) -> Option<Request> {
        if self.confirm.is_some() {
            return None;
        }
        match name {
            "ListboxReplayFiles" => {
                let rows = self.entries.len();
                if let (Some(row), Some(s)) = (row, self.layout.state_of("ListboxReplayFiles")) {
                    if row < rows {
                        s.selected = Some(row);
                    }
                }
                None
            }
            "ButtonLoadReplay" => self.selected().map(|e| Request::Play(e.path.clone())),
            "ButtonDeleteReplay" => {
                self.selected()?;
                self.confirm = Some(Confirm::Delete);
                None
            }
            "ButtonCopyReplay" => {
                self.selected()?;
                self.confirm = Some(Confirm::Copy);
                None
            }
            "ButtonBack" => Some(Request::Close),
            _ => None,
        }
    }

    /// `deleteReplay` and `copyReplay` on a yes: the file removed (the list
    /// filled again), or copied to the desktop under its own name.
    pub fn answer(&mut self, yes: bool) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        if !yes {
            return;
        }
        let Some(entry) = self.selected().cloned() else {
            return;
        };
        match confirm {
            Confirm::Delete => {
                if let Err(error) = std::fs::remove_file(&entry.path) {
                    eprintln!("replay menu: {}: {error}", entry.path.display());
                }
                self.populate();
            }
            Confirm::Copy => {
                let (Some(dir), Some(name)) = (&self.copy_dir, entry.path.file_name()) else {
                    return;
                };
                if let Err(error) = std::fs::copy(&entry.path, dir.join(name)) {
                    eprintln!("replay menu: {}: {error}", entry.path.display());
                }
            }
        }
    }

    /// `ReplayMenuInput`'s escape: the question's no, else the back button.
    pub fn escape(&mut self) -> Option<Request> {
        if self.confirm.take().is_some() {
            return None;
        }
        Some(Request::Close)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wnd::{State, Window};

    fn layout() -> Layout {
        let names = [
            ("ParentReplayMenu", "USER"),
            ("ListboxReplayFiles", "SCROLLLISTBOX"),
            ("ButtonLoadReplay", "PUSHBUTTON"),
            ("ButtonDeleteReplay", "PUSHBUTTON"),
            ("ButtonCopyReplay", "PUSHBUTTON"),
            ("ButtonBack", "PUSHBUTTON"),
        ];
        let mut l = Layout::default();
        l.windows = names
            .iter()
            .map(|(n, k)| Window {
                name: (*n).into(),
                kind: (*k).into(),
                enabled: true,
                ..Window::default()
            })
            .collect();
        l.state = vec![State::default(); l.windows.len()];
        l
    }

    #[test]
    fn time_is_twelve_hour_without_seconds() {
        let t = |hour, minute| ReplaySystemTime {
            hour,
            minute,
            ..ReplaySystemTime::default()
        };
        assert_eq!(time_text(&t(0, 5)), "12:05 AM");
        assert_eq!(time_text(&t(13, 40)), "1:40 PM");
        assert_eq!(time_text(&t(12, 0)), "12:00 PM");
        let dated = ReplaySystemTime {
            year: 2025,
            month: 4,
            day: 27,
            ..t(13, 40)
        };
        assert_eq!(time_date_text(&dated), "1:40 PM 4/27/2025");
        assert_eq!(
            map_name(None, b"maps\\tournament island\\tournament island.map"),
            "tournament island.map"
        );
    }

    #[test]
    fn an_empty_directory_lists_nothing_and_loads_nothing() {
        let dir = std::env::temp_dir().join(format!("iron-dunes-replays-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("broken.rep"), b"not a replay").unwrap();
        let mut m = ReplayMenu::open(layout(), dir.clone(), "Last Replay".into(), |_| None, None);
        let list = &m.layout.state[m.layout.find("ListboxReplayFiles").unwrap()];
        assert!(list.items.is_empty());
        assert_eq!(list.selected, None);
        assert_eq!(m.click("ButtonLoadReplay", None), None);
        assert_eq!(m.click("ButtonDeleteReplay", None), None);
        assert_eq!(m.confirm, None);
        assert_eq!(m.click("ButtonBack", None), Some(Request::Close));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
