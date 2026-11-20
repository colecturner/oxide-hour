// Based on EA's MainMenu.cpp, SkirmishGameOptionsMenu.cpp,
// SkirmishMapSelectMenu.cpp and GUIUtil.cpp, and the Menus/MainMenu.wnd,
// SkirmishGameOptionsMenu.wnd and SkirmishMapSelectMenu.wnd layouts.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The campaigns and the Generals' Challenge: the campaign and difficulty
//! drop-downs (`prepareCampaignGame`), the challenge's general select
//! (`ChallengeMenu.cpp`: bios, hover sounds, battle honors) and the scripted
//! walk through a campaign.

use super::*;

impl Setup {
    /// `ChallengeMenuInit`'s and the callbacks' state of the general
    /// select: the generals with a start shown with their medallions
    /// (`setEnabledButtons`), the chosen one checked, the bio of the last
    /// general shown typing out (`setGeneralBio`, `updateBio`), and the
    /// play button once a general is chosen.
    pub(super) fn sync_challenge(&mut self) {
        let Some(c) = &mut self.challenge else {
            return;
        };
        // The gadgets come up at once in place of `ChallengeMenuFade`.
        c.hide("GadgetParent", false);
        c.hide("ButtonPlay", self.general.is_none());
        for (i, g) in self.generals.iter().enumerate().take(NUM_GENERALS) {
            let Some(s) = c.state_of(&format!("GeneralPosition{i}")) else {
                continue;
            };
            s.hidden = Some(!g.shown);
            s.disabled = !g.shown;
            s.checked = self.general == Some(i);
            s.text = Some(String::new());
            let picture = if s.checked {
                g.selected
            } else if self.hovered == Some(i) {
                g.hilite
            } else {
                g.normal.map(|(r, _)| r)
            };
            s.picture = picture;
            // "image size keeps changing, so it'll drive the window size
            // directly": `winSetSize` in screen pixels, unscaled.
            if let Some((_, [w, _])) = g.normal {
                s.screen_size = Some([w as i32, w as i32]);
            }
        }
        let bio = self
            .bio
            .and_then(|(i, at)| Some((self.generals.get(i)?, at)));
        c.hide("GeneralsBioParent", bio.is_none());
        let Some((g, at)) = bio else {
            return;
        };
        if let Some(s) = c.state_of("BioPortrait") {
            s.picture = g.portrait;
        }
        // `updateBio(TELETYPE_SKIP)` each update: the lines fill in turn.
        let updates = (at.elapsed().as_secs_f32() * SHELL_UPDATES_PER_SECOND) as usize;
        let mut left = updates.saturating_mul(TELETYPE_SKIP);
        for (line, name) in g.bio.iter().zip([
            "BioNameEntry",
            "BioDOBEntry",
            "BioBirthplaceEntry",
            "BioStrategyEntry",
        ]) {
            let shown: String = line.chars().take(left).collect();
            left = left.saturating_sub(line.chars().count());
            if let Some(s) = c.state_of(name) {
                s.text = Some(shown);
            }
        }
    }

    /// `setGeneralBio`: the general's bio starts typing.
    pub(super) fn set_general_bio(&mut self, general: Option<usize>) {
        if let Some(i) = general.filter(|&i| i < NUM_GENERALS) {
            self.bio = Some((i, std::time::Instant::now()));
        }
    }

    /// The general select's `GBM_MOUSE_ENTERING` and `GBM_MOUSE_LEAVING`:
    /// a general other than the chosen one shows its bio while the mouse
    /// is on it, the chosen one's after.
    pub(super) fn hover_general(&mut self, cursor: [f32; 2], w: f32, h: f32) {
        if self.screen != Screen::Challenge {
            return;
        }
        let Some(c) = &self.challenge else {
            return;
        };
        let now = c.hit(cursor, w, h).and_then(|(i, _)| {
            c.windows[i]
                .name
                .strip_prefix("GeneralPosition")
                .and_then(|n| n.parse::<usize>().ok())
        });
        if now == self.hovered {
            return;
        }
        if self.hovered.is_some_and(|o| Some(o) != self.general) {
            self.set_general_bio(self.general);
        }
        if let Some(i) = now.filter(|&i| Some(i) != self.general) {
            self.set_general_bio(Some(i));
            // "special sound for Harvard"
            self.sounds
                .push(ShellSound::Play(b"GUILogoMouseOver".to_vec()));
        }
        self.hovered = now;
    }

    /// A campaign button: `setCampaign` and the difficulty drop-down.
    pub(super) fn select_campaign(&mut self, campaign: &[u8], faction_window: &'static str) {
        self.campaign = campaign.to_vec();
        self.faction_window = faction_window;
        self.screen = Screen::Difficulty;
    }

    /// `prepareCampaignGame` and `setupGameStart`: the challenge's general
    /// select opens at the difficulty; a campaign starts its first
    /// mission.
    pub(super) fn campaign_difficulty(&mut self, difficulty: i32) -> Option<Action> {
        if self.campaign.is_empty() {
            self.challenge_difficulty = difficulty;
            self.general = None;
            self.hovered = None;
            self.bio = None;
            self.intro_audio = Some(std::time::Instant::now());
            self.screen = Screen::Challenge;
            return None;
        }
        let game = self.campaigns.first(&self.campaign, difficulty)?;
        self.start_campaign(game)
    }

    /// `doGameStart`: the single player game at the shell's frame rate.
    pub(super) fn start_campaign(&mut self, game: CampaignGame) -> Option<Action> {
        let map = self
            .campaigns
            .mission(&game)
            .map(|m| m.map_name.clone())
            .unwrap_or_default();
        let choice = Choice {
            game: SkirmishGame {
                game_info: GameInfo {
                    map,
                    ..GameInfo::default()
                },
                local_slot: 0,
            },
            fps: self.default_fps.max(15) as u32,
            campaign: Some(game.clone()),
            lan: None,
        };
        self.starting = true;
        self.campaign_load_screen(&game);
        Some(Action::Start(Box::new(choice)))
    }

    /// The general select's play: `setGeneralCampaign` of the chosen
    /// general at `TheChallengeGenerals`' difficulty.
    pub(super) fn play_challenge(&mut self) -> Option<Action> {
        let general = self.general?;
        let game = self
            .campaigns
            .challenge(general, self.challenge_difficulty)?;
        self.general = None;
        self.start_campaign(game)
    }

    /// A scripted run's way into a campaign, a screen at a time, each a
    /// click on its button: the campaign's (`USA`, `GLA`, `China`, else
    /// the challenge's), the difficulty, then for the challenge the
    /// general and its play. The start ends the walk.
    pub fn script_campaign_step(
        &mut self,
        campaign: &str,
        difficulty: i32,
        general: usize,
    ) -> Option<Action> {
        match self.screen {
            Screen::Main { .. } => {
                let button = match campaign.to_ascii_lowercase().as_str() {
                    "usa" => "ButtonUSA",
                    "gla" => "ButtonGLA",
                    "china" => "ButtonChina",
                    _ => "ButtonChallenge",
                };
                if self.screen == (Screen::Main { single: false }) {
                    self.press("ButtonSinglePlayer");
                }
                self.press(button)
            }
            Screen::Difficulty => {
                let buttons = ["ButtonEasy", "ButtonMedium", "ButtonHard"];
                self.press(buttons[difficulty.clamp(0, 2) as usize])
            }
            Screen::Challenge if self.general.is_none() => {
                let action = self.press(&format!("GeneralPosition{general}"));
                // The mouse stays on the general and its bio has typed out.
                let typed = std::time::Instant::now()
                    .checked_sub(std::time::Duration::from_secs(60))
                    .unwrap_or_else(std::time::Instant::now);
                self.bio = self.general.map(|i| (i, typed));
                action
            }
            Screen::Challenge => self.press("ButtonPlay"),
            _ => None,
        }
    }
}

/// `populateSkirmishBattleHonors`' list of medals: each earned one in
/// white, else in `InsertBattleHonor`'s disabled grey, a spacer row (an
/// empty 10 by 10 image) above each row of six.
pub(super) fn battle_honor_rows(
    cells: [[(&'static str, bool); 6]; 2],
    mut find: impl FnMut(&str) -> Option<ImageRef>,
) -> Vec<crate::wnd::ImageRow> {
    const DISABLED: [u8; 4] = [80, 80, 80, 255];
    let spacer = || crate::wnd::ImageRow {
        cells: vec![(0, None, [10, 10], [255; 4])],
        scaled: false,
    };
    let medals = |row: [(&'static str, bool); 6],
                  find: &mut dyn FnMut(&str) -> Option<ImageRef>| {
        crate::wnd::ImageRow {
            cells: row
                .iter()
                .enumerate()
                .map(|(column, (n, earned))| {
                    let tint = if *earned { [255; 4] } else { DISABLED };
                    (column, find(n), [40, 41], tint)
                })
                .collect(),
            scaled: true,
        }
    };
    let [first, second] = cells;
    vec![
        spacer(),
        medals(first, &mut find),
        spacer(),
        medals(second, &mut find),
    ]
}

/// `setEnabledButtons`' and `setGeneralBio`'s look of each challenge
/// general: shown when it starts enabled, its player template's medallions
/// (the button's size is the normal one's width, square), its small
/// portrait and its bio's name, rank, branch and strategy.
pub(super) fn general_buttons(
    fs: &mut FileSystem,
    images: &mut ImageLoader,
    data: &GameData,
    campaigns: &Campaigns,
    fetch: impl Fn(&[u8]) -> String,
) -> Vec<GeneralButton> {
    campaigns
        .generals
        .position
        .iter()
        .map(|g| {
            let template =
                data.player_templates.templates.iter().find(|t| {
                    data.name_keys.key_to_name(t.name_key) == Some(&g.player_template_name)
                });
            let (normal, hilite, selected) = match template {
                Some(t) => (
                    images.find_sized(fs, &t.medallion_normal),
                    images.find(fs, &t.medallion_hilite),
                    images.find(fs, &t.medallion_selected),
                ),
                None => (None, None, None),
            };
            let portrait = images.find(fs, &g.bio_portrait_small);
            GeneralButton {
                shown: g.starts_enabled,
                normal,
                hilite,
                selected,
                portrait,
                bio: [&g.bio_name, &g.bio_rank, &g.bio_branch, &g.bio_strategy]
                    .map(|label| fetch(label)),
                preview_sound: g.preview_sound.clone(),
            }
        })
        .collect()
}
