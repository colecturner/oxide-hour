// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The load screens (`LoadScreen.cpp`): the campaign's mission briefing
//! screen, the multiplayer/skirmish screen with each player's side and
//! progress, and a loaded save's screen.

use super::*;

impl Setup {
    /// The single player game's load screen (`getLoadScreen`): the
    /// challenge's `ChallengeLoadScreen.wnd` for a challenge campaign,
    /// else `SinglePlayerLoadScreen.wnd`. Bink is not played: each comes up
    /// as it stands once its movie has run (`activatePiecesMinSpec` for
    /// the challenge's two generals, the campaign's background behind the
    /// finished movie), with the movie's name.
    pub fn campaign_load_screen(&mut self, game: &CampaignGame) {
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = None;
        let Some(campaign) = self.campaigns.campaign(game).cloned() else {
            return;
        };
        let Some(mission) = self.campaigns.mission(game).cloned() else {
            return;
        };
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        let movie = String::from_utf8_lossy(&mission.movie_label).into_owned();
        if campaign.is_challenge_campaign {
            let Some(mut layout) =
                Layout::load(fs, images, text, b"Window\\Menus\\ChallengeLoadScreen.wnd")
            else {
                return;
            };
            let generals = &self.campaigns.generals;
            let player = generals.by_campaign_name(&campaign.name);
            let opponent = generals.by_general_name(&mission.general_name);
            for (side, general) in [("Left", player), ("Right", opponent)] {
                let Some(g) = general else { continue };
                let portrait = images.find(fs, &g.bio_portrait_large);
                if let Some(s) = layout.state_of(&format!("Portrait{side}")) {
                    s.picture = portrait;
                    s.hidden = Some(false);
                }
                let fetch = |label: &[u8]| text.fetch_shown(label);
                for (window, label) in [
                    ("BioBigNameEntry", &g.bio_name),
                    ("BioNameEntry", &g.bio_name),
                    ("BioBirthplaceEntry", &g.bio_rank),
                    ("BioStrategyEntry", &g.bio_strategy),
                ] {
                    if let Some(s) = layout.state_of(&format!("{window}{side}")) {
                        s.text = Some(fetch(label));
                        s.hidden = Some(false);
                    }
                }
                for window in ["BioName", "BioBirthplace", "BioStrategy"] {
                    layout.hide(&format!("{window}{side}"), false);
                }
            }
            for window in [
                "CircleAlphaOuter",
                "CircleAlphaInner",
                "VersusBackdrop",
                "OverlayVs",
            ] {
                layout.hide(window, false);
            }
            self.load_screen = Some((layout, movie));
            return;
        }
        let Some(mut layout) = Layout::load(
            fs,
            images,
            text,
            b"Window\\Menus\\SinglePlayerLoadScreen.wnd",
        ) else {
            return;
        };
        // `init`: the objectives stay hidden (their animation was pulled
        // from the mission disk) and the campaign's picture is the
        // background.
        layout.hide("ObjectivesWin", true);
        layout.hide("Percent", true);
        let background: &[u8] = match campaign.name.to_ascii_lowercase().as_slice() {
            b"usa" => b"MissionLoad_USA",
            b"gla" => b"MissionLoad_GLA",
            b"china" => b"MissionLoad_China",
            _ => b"",
        };
        if let Some(picture) = images.find(fs, background) {
            if let Some(s) = layout.state_of("ParentSinglePlayerLoadScreen") {
                s.picture = Some(picture);
            }
        }
        self.load_screen = Some((layout, movie));
    }

    /// A skirmish or LAN game starts: its `MultiPlayerLoadScreen` waits
    /// for the logic thread to resolve the random sides, colours and start
    /// spots ([`Self::resolve_load_screen`]), as retail's `startNewGame`
    /// does before `LoadScreen::init`; the shell stays up until then.
    pub fn multiplayer_load_screen(&mut self, _game: &GameInfo, local_slot: usize) {
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = Some(local_slot);
    }

    /// `MultiPlayerLoadScreen::init`: `MultiplayerLoadScreen.wnd` for a
    /// skirmish or LAN game. The local player's general
    /// (`TheChallengeGenerals`' portrait and bio name, else the faction's
    /// logo and display name) and its features; then each occupied slot in
    /// turn on the next row, its name, side and team in its house colour,
    /// its progress bar drawn in the colour's
    /// `LoadingBar_ProgressCenter<n>` (an AI's hidden); the rows past them
    /// hidden; the map preview with its start spots and supply and tech
    /// icons. `resolved` once `startNewGame` has saved each slot's
    /// original choices and resolved the random ones, so the slots show as
    /// `getApparentPlayerTemplateDisplayName` and `getApparentColor` show
    /// them.
    pub(super) fn multiplayer_load_screen_as(
        &mut self,
        game: &GameInfo,
        local_slot: usize,
        resolved: bool,
    ) {
        self.load_screen = None;
        self.load_bar = None;
        self.load_local = None;
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        let Some(mut layout) = Layout::load(
            fs,
            images,
            text,
            b"Window\\Menus\\MultiplayerLoadScreen.wnd",
        ) else {
            return;
        };
        let template = |index: i32| {
            usize::try_from(index)
                .ok()
                .and_then(|i| self.templates.get(i))
        };
        let local = game
            .slot(local_slot)
            .and_then(|s| template(s.player_template));
        let observer = self
            .templates
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case(b"FactionObserver"));
        if let Some(pt) = local.or(observer) {
            let general = self.campaigns.generals.by_template_name(&pt.name);
            let (portrait, name) = match general {
                Some(g) => (
                    images.find(fs, &g.bio_portrait_large),
                    text.fetch_shown(&g.bio_name),
                ),
                None => {
                    let logo: &[u8] = match pt.name.as_slice() {
                        b"FactionAmerica" => b"SAFactionLogoLg_US",
                        b"FactionGLA" => b"SUFactionLogoLg_GLA",
                        b"FactionChina" => b"SNFactionLogoLg_China",
                        _ => b"",
                    };
                    (images.find(fs, logo), pt.display.clone())
                }
            };
            if let Some(s) = layout.state_of("LocalGeneralPortrait") {
                s.enabled_image = portrait;
            }
            let features: &[u8] = if pt.features.is_empty() {
                b"GUI:PlayerObserver"
            } else {
                &pt.features
            };
            if let Some(s) = layout.state_of("LocalGeneralFeatures") {
                s.text = Some(text.fetch_shown(features));
            }
            if let Some(s) = layout.state_of("LocalGeneralName") {
                s.text = Some(name);
            }
        }
        let mut row = 0;
        let mut local_row = None;
        for (index, slot) in (0..MAX_SLOTS).filter_map(|i| game.slot(i).map(|s| (i, s))) {
            if !slot.is_occupied() {
                continue;
            }
            if index == local_slot {
                local_row = Some(row);
            }
            let ally = local_ally(game, index, local_slot);
            let colour_index = match resolved {
                true if slot.orig_player_template == PLAYERTEMPLATE_MIN => -1,
                true if self.show_random.1 && !ally => slot.orig_color,
                _ => slot.color,
            };
            let colour = usize::try_from(colour_index)
                .ok()
                .and_then(|c| self.colour_names.get(c))
                .map(|(_, rgba)| *rgba);
            let bar = format!("LoadingBar_ProgressCenter{colour_index}");
            let house = images
                .find_sized(fs, bar.as_bytes())
                .map(|i| (bar.clone(), i))
                .or_else(|| {
                    images
                        .find_sized(fs, b"LoadingBar_Progress")
                        .map(|i| ("LoadingBar_Progress".to_owned(), i))
                });
            let progress = format!("ProgressLoad{row}");
            if let Some((name, image)) = house {
                layout.set_enabled_image(&progress, 6, &name, image);
            }
            if slot.is_ai() {
                layout.hide(&progress, true);
            }
            let hidden_random = resolved
                && self.show_random.0
                && slot.orig_player_template == PLAYERTEMPLATE_RANDOM
                && !ally;
            let observer = if resolved {
                slot.orig_player_template == PLAYERTEMPLATE_MIN
            } else {
                slot.player_template == PLAYERTEMPLATE_MIN
            };
            let side = match template(slot.player_template) {
                _ if hidden_random => text.fetch_shown(b"GUI:Random"),
                _ if observer => text.fetch_shown(b"GUI:Observer"),
                Some(t) => t.display.clone(),
                None => text.fetch_shown(b"GUI:Random"),
            };
            let team = text.fetch_shown(format!("Team:{}", slot.team_number + 1).as_bytes());
            for (window, shown) in [
                (format!("StaticTextPlayer{row}"), slot.name_text()),
                (format!("StaticTextSide{row}"), side),
                (format!("StaticTextTeam{row}"), team),
            ] {
                if let Some(s) = layout.state_of(&window) {
                    s.text = Some(shown);
                    if colour.is_some() {
                        s.text_color = colour;
                    }
                }
            }
            row += 1;
        }
        for hidden in row..MAX_SLOTS {
            for window in [
                "ProgressLoad",
                "StaticTextPlayer",
                "StaticTextSide",
                "StaticTextTeam",
            ] {
                layout.hide(&format!("{window}{hidden}"), true);
            }
        }
        // `m_mapPreview`: the game's map preview, its start spots placed
        // (`positionStartSpots`), when the shell has the map's preview.
        let wanted = String::from_utf8_lossy(&game.map)
            .replace('/', "\\")
            .to_ascii_lowercase();
        let map = self
            .maps
            .get(self.map)
            .filter(|m| {
                let file = m.file.replace('/', "\\").to_ascii_lowercase();
                wanted.ends_with(&file) || file.ends_with(&wanted)
            })
            .cloned();
        let preview = self.preview.and_then(|(_, size)| size).map(|_| ImageRef {
            texture: PREVIEW_TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        });
        if map.is_some() {
            if let Some(s) = layout.state_of("WinMapPreview") {
                s.map_preview = Some(map_preview(fs, images, map.as_ref()));
                s.picture = preview;
            }
        }
        Self::position_start_spots(&mut layout, map.as_ref(), "WinMapPreview");
        self.load_screen = Some((layout, String::new()));
        self.load_bar = local_row.map(|r| format!("ProgressLoad{r}"));
        self.load_local = Some(local_slot);
    }

    /// `LoadScreen::update(percent)`: the local player's bar
    /// (`processProgress` for `MultiPlayerLoadScreen`, `m_progressBar` for
    /// the shell's). Past 100 is the wait for the other players.
    pub fn set_load_progress(&mut self, percent: i32) {
        if !(0..=100).contains(&percent) {
            return;
        }
        let (Some((layout, _)), Some(bar)) = (&mut self.load_screen, &self.load_bar) else {
            return;
        };
        if let Some(s) = layout.state_of(bar) {
            s.value = percent;
        }
    }

    /// The game as `startNewGame` resolved it before `LoadScreen::init`
    /// (random sides, colours and start spots): `MultiPlayerLoadScreen`'s
    /// rows again, its progress kept.
    pub fn resolve_load_screen(&mut self, game: &GameInfo) {
        let Some(local) = self.load_local else {
            return;
        };
        let value = self.load_screen.as_mut().and_then(|(layout, _)| {
            let bar = self.load_bar.as_deref()?;
            layout.state_of(bar).map(|s| s.value)
        });
        self.multiplayer_load_screen_as(game, local, true);
        self.stats_game = (self.screen == Screen::Options).then(|| (game.clone(), local));
        if let Some(value) = value {
            self.set_load_progress(value);
        }
    }

    /// `ShellGameLoadScreen::init`: `ShellGameLoadScreen.wnd`, its progress
    /// bar at 0. The first load of the run shows the title screen and the
    /// legal text for its first `TITLE_SECONDS` with the bar hidden
    /// (retail holds the load there; here the load goes on behind it).
    /// The port has no load progress to report, so the bar stays at 0.
    pub fn shell_game_load_screen(&mut self) {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FIRST_LOAD: AtomicBool = AtomicBool::new(true);
        self.load_screen = None;
        self.load_bar = Some("ProgressLoad".to_owned());
        self.load_local = None;
        let (Some(fs), Some(images), Some(text)) = (&mut self.fs, &mut self.images, &self.text)
        else {
            return;
        };
        let Some(mut layout) =
            Layout::load(fs, images, text, b"Window\\Menus\\ShellGameLoadScreen.wnd")
        else {
            return;
        };
        if let Some(s) = layout.state_of("ProgressLoad") {
            s.value = 0;
        }
        if FIRST_LOAD.swap(false, Ordering::Relaxed) {
            if let Some(title) = images.find(fs, b"TitleScreen") {
                if let Some(s) = layout.state_of("ParentShellGameLoadScreen") {
                    s.enabled_image = Some(title);
                }
            }
            layout.hide("StaticTextLegal", false);
            layout.hide("ProgressLoad", true);
            self.title_until =
                Some(std::time::Instant::now() + std::time::Duration::from_secs(TITLE_SECONDS));
        }
        self.load_screen = Some((layout, String::new()));
    }
}
