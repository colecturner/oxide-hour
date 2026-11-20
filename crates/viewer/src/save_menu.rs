// Based on EA's PopupSaveLoad.cpp (SaveLoadMenuInit, updateMenuActions,
// SaveLoadMenuSystem, setEditDescription) and GameState.cpp
// (populateSaveGameListbox, iterateSaveFiles, findNextSaveFilename,
// getSaveDirectory), and the Menus/PopupSaveLoad.wnd layout.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The quit menu's save and load (`PopupSaveLoad.wnd`): the saves listed
//! newest first under a "new save" row, and the save, load and delete
//! buttons with their confirmations.
//!
//! The saves are `Save\%08d.sav` beside `Options.ini` in the user's
//! configuration directory, never the game's install. Retail's list box
//! has three columns (the description, the time and the date); this one
//! shows them on one line.
use crate::wnd::Layout;
use oxide_hour_formats::save_game::{SaveGameInfo, SAVE_FILE_TYPE_MISSION};
use oxide_hour_tools::save_game::SaveGame;
use std::path::{Path, PathBuf};

/// `TEXTENTRYDATA`'s `MAXLEN` of `EntryDesc`.
const MAX_DESCRIPTION: usize = 128;

/// `getSaveDirectory`: `Save` beside the options.
pub fn save_directory() -> Option<PathBuf> {
    Some(crate::menus::options_path()?.parent()?.join("Save"))
}

/// A save file the menu lists (`AvailableGameInfo`).
#[derive(Debug, Clone)]
pub struct SaveEntry {
    pub path: PathBuf,
    pub info: SaveGameInfo,
}

/// `iterateSaveFiles` and `addGameToAvailableList`: every `.sav` whose
/// `CHUNK_GameState` reads, newest first.
pub fn list_saves(dir: &Path) -> Vec<SaveEntry> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut saves: Vec<SaveEntry> = read
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sav")))
        .filter_map(|path| {
            let bytes = std::fs::read(&path).ok()?;
            let info = SaveGame::read_info(&bytes).ok()?;
            Some(SaveEntry { path, info })
        })
        .collect();
    saves.sort_by(|a, b| {
        if a.info.date.is_newer_than(&b.info.date) {
            std::cmp::Ordering::Less
        } else if b.info.date.is_newer_than(&a.info.date) {
            std::cmp::Ordering::Greater
        } else {
            a.path.cmp(&b.path)
        }
    });
    saves
}

/// `findNextSaveFilename`: the first `%08d.sav` not taken.
pub fn next_save_file(dir: &Path) -> PathBuf {
    (0u32..)
        .map(|i| dir.join(format!("{i:08}.sav")))
        .find(|p| !p.exists())
        .expect("a free save name")
}

/// A map label's shown text.
type LabelText = Box<dyn Fn(&[u8]) -> String>;

/// The confirmation or entry up over the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialog {
    Load,
    Overwrite,
    Describe,
    Delete,
}

impl Dialog {
    fn parent(self) -> &'static str {
        match self {
            Self::Load => "LoadConfirmParent",
            Self::Overwrite => "OverwriteConfirmParent",
            Self::Describe => "SaveDescParent",
            Self::Delete => "DeleteConfirmParent",
        }
    }

    fn buttons(self) -> [&'static str; 2] {
        match self {
            Self::Load => ["ButtonLoadConfirm", "ButtonLoadCancel"],
            Self::Overwrite => ["ButtonOverwriteConfirm", "ButtonOverwriteCancel"],
            Self::Describe => ["ButtonSaveDescConfirm", "ButtonSaveDescCancel"],
            Self::Delete => ["ButtonDeleteConfirm", "ButtonDeleteCancel"],
        }
    }
}

/// What the menu asks of the game.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// `saveGame(filename, desc, SAVE_FILE_TYPE_NORMAL)`: into this file.
    Save { file: PathBuf, description: String },
    /// `loadGame`.
    Load(PathBuf),
    /// The back button: the quit menu again.
    Close,
}

/// The menu up.
pub struct SaveLoadMenu {
    pub layout: Layout,
    dir: PathBuf,
    /// The list's rows after the "new save" one.
    entries: Vec<SaveEntry>,
    dialog: Option<Dialog>,
    /// `EntryDesc`'s text.
    description: String,
    /// `setEditDescription`'s default.
    default_description: String,
    /// `GUI:NewSaveGame`.
    new_save: String,
    /// A map label's text (`TheGameText->fetch`).
    label: LabelText,
    /// `SLLT_LOAD_ONLY`: the main menu's `SaveLoad.wnd`, with no new-save
    /// row and its save button disabled.
    load_only: bool,
}

impl SaveLoadMenu {
    /// `SaveLoadMenuInit` with `SLLT_SAVE_AND_LOAD`.
    pub fn open(
        mut layout: Layout,
        dir: PathBuf,
        default_description: String,
        new_save: String,
        label: impl Fn(&[u8]) -> String + 'static,
    ) -> Self {
        for d in [
            Dialog::Load,
            Dialog::Overwrite,
            Dialog::Describe,
            Dialog::Delete,
        ] {
            layout.hide(d.parent(), true);
        }
        let mut menu = Self {
            layout,
            dir,
            entries: Vec::new(),
            dialog: None,
            description: String::new(),
            default_description,
            new_save,
            label: Box::new(label),
            load_only: false,
        };
        menu.populate();
        menu
    }

    /// `SaveLoadMenuFullScreenInit`: the main menu's load list
    /// (`SLLT_LOAD_ONLY`).
    pub fn open_load_only(
        layout: Layout,
        dir: PathBuf,
        label: impl Fn(&[u8]) -> String + 'static,
    ) -> Self {
        let mut menu = Self::open(layout, dir, String::new(), String::new(), label);
        menu.load_only = true;
        menu.populate();
        menu
    }

    /// The rows before the first save: the new-save row when saving.
    fn first_save_row(&self) -> usize {
        usize::from(!self.load_only)
    }

    /// `populateSaveGameListbox`: the new-save row, then each save's
    /// description (else its map's label), time and date, mission saves
    /// green and the rest alternating; the first row selected.
    fn populate(&mut self) {
        self.entries = list_saves(&self.dir);
        let mut items = Vec::new();
        if !self.load_only {
            items.push((self.new_save.clone(), [200, 200, 255, 255]));
        }
        for (count, e) in self.entries.iter().enumerate() {
            let i = &e.info;
            let mut shown = String::from_utf16_lossy(&i.description);
            if shown.is_empty() {
                shown = (self.label)(&i.map_label);
            }
            let d = i.date;
            let text = format!(
                "{shown}   {:02}:{:02}   {}/{}/{}",
                d.hour, d.minute, d.month, d.day, d.year
            );
            let colour = if i.save_file_type == SAVE_FILE_TYPE_MISSION {
                [200, 255, 200, 255]
            } else if count & 1 == 1 {
                [255, 255, 255, 255]
            } else {
                [170, 170, 235, 255]
            };
            items.push((text, colour));
        }
        if let Some(s) = self.layout.state_of("ListboxGames") {
            s.items = items;
            s.selected = Some(0);
            s.scroll = 0;
        }
        self.update_actions();
    }

    fn selected(&self) -> Option<&SaveEntry> {
        let i = self.layout.find("ListboxGames")?;
        let row = self.layout.state[i].selected?;
        row.checked_sub(self.first_save_row())
            .and_then(|k| self.entries.get(k))
    }

    /// `updateMenuActions`: no saving when loading only; load and delete
    /// need a save selected.
    fn update_actions(&mut self) {
        let load_only = self.load_only;
        if let Some(s) = self.layout.state_of("ButtonSave") {
            s.disabled = load_only;
        }
        let has = self.selected().is_some();
        for name in ["ButtonLoad", "ButtonDelete"] {
            if let Some(s) = self.layout.state_of(name) {
                s.disabled = !has;
            }
        }
    }

    fn show(&mut self, dialog: Option<Dialog>) {
        if let Some(d) = self.dialog {
            self.layout.hide(d.parent(), true);
        }
        if let Some(d) = dialog {
            self.layout.hide(d.parent(), false);
        }
        self.dialog = dialog;
        self.update_actions();
    }

    fn set_entry_text(&mut self) {
        let text = self.description.clone();
        if let Some(s) = self.layout.state_of("EntryDesc") {
            s.text = Some(text);
        }
    }

    /// A click on the list (its row) or a button.
    pub fn click(&mut self, name: &str, row: Option<usize>) -> Option<Request> {
        if let Some(d) = self.dialog {
            // The list and the menu's buttons are disabled under it.
            if !d.buttons().contains(&name) {
                return None;
            }
            return self.confirm(d, name == d.buttons()[0]);
        }
        match name {
            "ListboxGames" => {
                let rows = self.entries.len() + self.first_save_row();
                if let (Some(row), Some(s)) = (row, self.layout.state_of("ListboxGames")) {
                    if row < rows {
                        s.selected = Some(row);
                    }
                }
                self.update_actions();
                None
            }
            "ButtonSave" if self.load_only => None,
            "ButtonSave" => {
                if self.selected().is_some() {
                    self.show(Some(Dialog::Overwrite));
                } else {
                    self.description = self.default_description.clone();
                    self.set_entry_text();
                    self.show(Some(Dialog::Describe));
                }
                None
            }
            "ButtonLoad" => {
                self.selected()?;
                self.show(Some(Dialog::Load));
                None
            }
            "ButtonDelete" => {
                self.selected()?;
                self.show(Some(Dialog::Delete));
                None
            }
            "ButtonBack" => Some(Request::Close),
            _ => None,
        }
    }

    fn confirm(&mut self, dialog: Dialog, yes: bool) -> Option<Request> {
        self.show(None);
        if !yes {
            return None;
        }
        let selected = self.selected().cloned();
        match dialog {
            Dialog::Load => selected.map(|e| Request::Load(e.path)),
            Dialog::Overwrite => selected.map(|e| Request::Save {
                file: e.path,
                description: String::from_utf16_lossy(&e.info.description),
            }),
            Dialog::Describe => Some(Request::Save {
                file: next_save_file(&self.dir),
                description: self.description.clone(),
            }),
            Dialog::Delete => {
                if let Some(e) = selected {
                    if let Err(error) = std::fs::remove_file(&e.path) {
                        eprintln!("save/load: {}: {error}", e.path.display());
                    }
                }
                self.populate();
                None
            }
        }
    }

    /// Typed text reaches `EntryDesc` while it is up.
    pub fn type_text(&mut self, text: &str) {
        if self.dialog != Some(Dialog::Describe) {
            return;
        }
        for c in text.chars() {
            match c {
                '\u{8}' => {
                    self.description.pop();
                }
                c if !c.is_control() && self.description.chars().count() < MAX_DESCRIPTION => {
                    self.description.push(c);
                }
                _ => {}
            }
        }
        self.set_entry_text();
    }

    /// Enter in `EntryDesc` confirms, Escape backs out of a dialog.
    pub fn key_enter(&mut self) -> Option<Request> {
        match self.dialog {
            Some(Dialog::Describe) => self.confirm(Dialog::Describe, true),
            _ => None,
        }
    }

    /// Escape: a dialog's cancel, else the back button.
    pub fn escape(&mut self) -> Option<Request> {
        match self.dialog {
            Some(_) => {
                self.show(None);
                None
            }
            None => Some(Request::Close),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wnd::{State, Window};
    use oxide_hour_formats::save_game::SaveDate;

    fn layout() -> Layout {
        let names = [
            ("SaveLoadMenu", "USER"),
            ("ListboxGames", "SCROLLLISTBOX"),
            ("ButtonSave", "PUSHBUTTON"),
            ("ButtonLoad", "PUSHBUTTON"),
            ("ButtonDelete", "PUSHBUTTON"),
            ("ButtonBack", "PUSHBUTTON"),
            ("LoadConfirmParent", "USER"),
            ("ButtonLoadConfirm", "PUSHBUTTON"),
            ("ButtonLoadCancel", "PUSHBUTTON"),
            ("OverwriteConfirmParent", "USER"),
            ("ButtonOverwriteConfirm", "PUSHBUTTON"),
            ("ButtonOverwriteCancel", "PUSHBUTTON"),
            ("SaveDescParent", "USER"),
            ("ButtonSaveDescConfirm", "PUSHBUTTON"),
            ("ButtonSaveDescCancel", "PUSHBUTTON"),
            ("EntryDesc", "ENTRYFIELD"),
            ("DeleteConfirmParent", "USER"),
            ("ButtonDeleteConfirm", "PUSHBUTTON"),
            ("ButtonDeleteCancel", "PUSHBUTTON"),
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

    fn write_save(dir: &Path, name: &str, description: &str, minute: u16) {
        let mut save = SaveGame::default();
        save.info.description = description.encode_utf16().collect();
        save.info.date = SaveDate {
            year: 2026,
            month: 11,
            day: 14,
            hour: 9,
            minute,
            ..SaveDate::default()
        };
        std::fs::write(dir.join(name), save.write().unwrap()).unwrap();
    }

    #[test]
    fn saves_list_newest_first_and_the_buttons_confirm() {
        let dir = std::env::temp_dir().join(format!("iron-dunes-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        write_save(&dir, "00000000.sav", "older", 5);
        write_save(&dir, "00000001.sav", "newer", 40);
        assert_eq!(next_save_file(&dir), dir.join("00000002.sav"));

        let mut m = SaveLoadMenu::open(
            layout(),
            dir.clone(),
            "USA 3".into(),
            "New Save".into(),
            |l| String::from_utf8_lossy(l).into_owned(),
        );
        let list = &m.layout.state[m.layout.find("ListboxGames").unwrap()];
        assert_eq!(list.items.len(), 3);
        assert_eq!(list.items[0].0, "New Save");
        assert!(list.items[1].0.starts_with("newer"), "{:?}", list.items);
        // The new-save row: no load or delete.
        let disabled =
            |m: &SaveLoadMenu, n: &str| m.layout.state[m.layout.find(n).unwrap()].disabled;
        assert!(disabled(&m, "ButtonLoad"));

        // A new save takes the default description, typed over.
        assert_eq!(m.click("ButtonSave", None), None);
        m.type_text("\u{8}\u{8}!");
        assert_eq!(
            m.click("ButtonSaveDescConfirm", None),
            Some(Request::Save {
                file: dir.join("00000002.sav"),
                description: "USA!".into()
            })
        );

        // A save selected: overwritten with its description, or loaded.
        assert_eq!(m.click("ListboxGames", Some(1)), None);
        assert!(!disabled(&m, "ButtonLoad"));
        assert_eq!(m.click("ButtonSave", None), None);
        // Under a dialog only its buttons answer.
        assert_eq!(m.click("ButtonBack", None), None);
        assert_eq!(
            m.click("ButtonOverwriteConfirm", None),
            Some(Request::Save {
                file: dir.join("00000001.sav"),
                description: "newer".into()
            })
        );
        assert_eq!(m.click("ButtonLoad", None), None);
        assert_eq!(
            m.click("ButtonLoadConfirm", None),
            Some(Request::Load(dir.join("00000001.sav")))
        );
        // Deleted, the list fills again.
        m.click("ButtonDelete", None);
        assert_eq!(m.click("ButtonDeleteConfirm", None), None);
        assert!(!dir.join("00000001.sav").exists());
        let list = &m.layout.state[m.layout.find("ListboxGames").unwrap()];
        assert_eq!(list.items.len(), 2);
        assert_eq!(m.click("ButtonBack", None), Some(Request::Close));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
