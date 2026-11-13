//! The shell's single player campaigns: `TheCampaignManager`'s
//! `Campaign.ini` and `TheChallengeGenerals`' `ChallengeMode.ini`, which
//! the main menu, the load screen and the score screen read. A game is a
//! [`CampaignGame`]: the campaign, its mission, the difficulty, the rank
//! points carried and, in the Generals' Challenge, the player's general.
//!
//! The score screen moves on as `finishSinglePlayerInit` does: a victory
//! calls `gotoNextMission` (the mission's `NextMission`), and its
//! `ButtonContinue` reads `GUI:SaveAndContinue`, or `GUI:EndCampaign`
//! with no mission left; a defeat keeps the mission for `GUI:Retry`.
//! `startNextCampaignGame` then starts it at the campaign manager's
//! difficulty with the rank points `initSinglePlayer` took from the local
//! player's `getSkillPoints`.

use iron_dunes_data::campaign::{Campaign, CampaignManager, Mission};
use iron_dunes_data::challenge::ChallengeGenerals;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_tools::headless::CampaignGame;

#[derive(Debug, Clone, Default)]
pub struct Campaigns {
    pub manager: CampaignManager,
    pub generals: ChallengeGenerals,
}

impl Campaigns {
    /// `CampaignManager::init` and `ChallengeGenerals::init`'s INI files.
    pub fn load(fs: &mut FileSystem) -> Self {
        let mut data = iron_dunes_data::GameData::default();
        for name in [
            &b"Data\\INI\\Campaign.ini"[..],
            b"Data\\INI\\ChallengeMode.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                if let Err(error) = data.load_ini(&bytes, LoadType::Overwrite, None) {
                    eprintln!("{}: {error:?}", String::from_utf8_lossy(name));
                }
            }
        }
        Self {
            manager: data.campaigns,
            generals: data.challenge_generals,
        }
    }

    pub fn campaign(&self, game: &CampaignGame) -> Option<&Campaign> {
        self.manager.find(&game.campaign)
    }

    pub fn mission(&self, game: &CampaignGame) -> Option<&Mission> {
        self.campaign(game)?.missions.get(game.mission)
    }

    /// `setCampaign`'s game: the campaign's first mission.
    pub fn first(&self, campaign: &[u8], difficulty: i32) -> Option<CampaignGame> {
        let c = self.manager.find(campaign)?;
        let first = c.next_mission(None)?;
        let mission = c.missions.iter().position(|m| std::ptr::eq(m, first))?;
        Some(CampaignGame {
            campaign: campaign.to_vec(),
            mission,
            difficulty,
            rank_points: 0,
            general: None,
        })
    }

    /// `ChallengeMenu`'s play: `setGeneralCampaign` sets the persona's
    /// campaign and its general plays it.
    pub fn challenge(&self, general: usize, difficulty: i32) -> Option<CampaignGame> {
        let persona = self.generals.position.get(general)?;
        let mut game = self.first(&persona.campaign, difficulty)?;
        game.general = Some(general);
        Some(game)
    }

    /// `gotoNextMission`: the mission's `NextMission`, none at the end.
    pub fn next(&self, game: &CampaignGame, rank_points: i32) -> Option<CampaignGame> {
        let campaign = self.campaign(game)?;
        let current = campaign.missions.get(game.mission)?;
        let next = campaign.next_mission(Some(current))?;
        let mission = campaign
            .missions
            .iter()
            .position(|m| std::ptr::eq(m, next))?;
        Some(CampaignGame {
            mission,
            rank_points,
            ..game.clone()
        })
    }
}

/// What the score screen's `ButtonContinue` does for a finished mission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continue {
    /// `GUI:SaveAndContinue`: the next mission.
    Next(CampaignGame),
    /// `GUI:EndCampaign`: the campaign is done; the button is hidden.
    End,
    /// `GUI:Retry`: the same mission again.
    Retry(CampaignGame),
}

impl Continue {
    /// `finishSinglePlayerInit`.
    pub fn after(
        campaigns: &Campaigns,
        game: &CampaignGame,
        victorious: bool,
        rank_points: i32,
    ) -> Self {
        if !victorious {
            return Continue::Retry(CampaignGame {
                rank_points,
                ..game.clone()
            });
        }
        match campaigns.next(game, rank_points) {
            Some(next) => Continue::Next(next),
            None => Continue::End,
        }
    }

    /// The button's label, `None` when it is hidden.
    pub fn label(&self) -> Option<&'static [u8]> {
        match self {
            Continue::Next(_) => Some(b"GUI:SaveAndContinue"),
            Continue::End => None,
            Continue::Retry(_) => Some(b"GUI:Retry"),
        }
    }

    pub fn game(&self) -> Option<&CampaignGame> {
        match self {
            Continue::Next(game) | Continue::Retry(game) => Some(game),
            Continue::End => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn campaigns() -> Campaigns {
        let mut data = iron_dunes_data::GameData::default();
        data.load_ini(
            b"Campaign USA\n  FirstMission M1\n  Mission M1\n    Map a.map\n    NextMission M2\n  End\n  Mission M2\n    Map b.map\n  End\nEnd\n",
            LoadType::Overwrite,
            None,
        )
        .unwrap();
        Campaigns {
            manager: data.campaigns,
            generals: ChallengeGenerals::default(),
        }
    }

    #[test]
    fn a_victory_moves_on_and_a_defeat_retries() {
        let c = campaigns();
        let first = CampaignGame {
            campaign: b"USA".to_vec(),
            mission: 0,
            difficulty: 2,
            rank_points: 0,
            general: None,
        };
        assert_eq!(c.campaign(&first).unwrap().missions[0].map_name, b"a.map");
        let won = Continue::after(&c, &first, true, 7);
        assert_eq!(won.label(), Some(&b"GUI:SaveAndContinue"[..]));
        let next = won.game().unwrap();
        assert_eq!((next.mission, next.rank_points, next.difficulty), (1, 7, 2));
        assert_eq!(Continue::after(&c, next, true, 9), Continue::End);
        let lost = Continue::after(&c, next, false, 9);
        assert_eq!(lost.label(), Some(&b"GUI:Retry"[..]));
        assert_eq!(lost.game().unwrap().mission, 1);
    }
}
