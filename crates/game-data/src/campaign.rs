// Based on EA's CampaignManager.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Campaign` blocks.
use crate::fields::parse_audio_event_rts;
use oxide_hour_formats::ini::{FieldParser, Ini, IniResult, SEPS};

/// `MAX_OBJECTIVE_LINES`.
pub const MAX_OBJECTIVE_LINES: usize = 5;
/// `MAX_DISPLAYED_UNITS`.
pub const MAX_DISPLAYED_UNITS: usize = 3;
/// `CampaignManager::INVALID_MISSION_NUMBER`.
pub const INVALID_MISSION_NUMBER: i32 = -1;

/// `GameDifficulty`, as the original's `Int`-backed enum.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(i32)]
pub enum GameDifficulty {
    Easy = 0,
    #[default]
    Normal = 1,
    Hard = 2,
}

/// `Mission`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mission {
    /// Lowercased.
    pub name: Vec<u8>,
    pub map_name: Vec<u8>,
    pub next_mission: Vec<u8>,
    pub movie_label: Vec<u8>,
    pub mission_objectives_label: [Vec<u8>; MAX_OBJECTIVE_LINES],
    /// The briefing voice event's name.
    pub briefing_voice: Vec<u8>,
    pub location_name_label: Vec<u8>,
    pub unit_names: [Vec<u8>; MAX_DISPLAYED_UNITS],
    pub voice_length: i32,
    pub general_name: Vec<u8>,
}

/// `Campaign`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Campaign {
    /// Lowercased.
    pub name: Vec<u8>,
    pub first_mission: Vec<u8>,
    pub campaign_name_label: Vec<u8>,
    pub missions: Vec<Mission>,
    pub final_movie_name: Vec<u8>,
    pub is_challenge_campaign: bool,
    pub player_faction_name: Vec<u8>,
}

impl Campaign {
    /// `Campaign::newMission`: a mission of the same name (without case)
    /// is removed, and the new one added last.
    fn new_mission(&mut self, name: &[u8]) -> &mut Mission {
        let name = name.to_ascii_lowercase();
        if let Some(index) = self.missions.iter().position(|m| m.name == name) {
            self.missions.remove(index);
        }
        self.missions.push(Mission {
            name,
            ..Mission::default()
        });
        self.missions.last_mut().unwrap()
    }

    /// `Campaign::getMission`: compared as given, so only a lowercase name
    /// finds one.
    pub fn mission(&self, name: &[u8]) -> Option<&Mission> {
        if name.is_empty() {
            return None;
        }
        self.missions.iter().find(|m| m.name == name)
    }

    /// `Campaign::getNextMission`: the first mission without a current one,
    /// else the current one's next, either lowercased.
    pub fn next_mission(&self, current: Option<&Mission>) -> Option<&Mission> {
        let name = match current {
            None => &self.first_mission,
            Some(current) => &current.next_mission,
        }
        .to_ascii_lowercase();
        self.mission(&name)
    }
}

/// `CampaignManager`'s campaign list and runtime selection.
///
/// Parsing a campaign or mission definition again replaces and moves the
/// entry, so the selection indexes are only meaningful for the list as it
/// stands after the INI load; select after loading.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CampaignManager {
    pub campaigns: Vec<Campaign>,
    /// Index into [`Self::campaigns`]; `None` is the original's null pointer.
    pub current_campaign: Option<usize>,
    /// Index into the current campaign's missions; `None` is null.
    pub current_mission: Option<usize>,
    pub victorious: bool,
    pub current_rank_points: i32,
    pub current_difficulty: GameDifficulty,
}

impl CampaignManager {
    /// `CampaignManager::INVALID_MISSION_NUMBER`.
    pub const INVALID_MISSION_NUMBER: i32 = INVALID_MISSION_NUMBER;

    /// `CampaignManager::newCampaign`: a campaign of the same name (without
    /// case) is removed, and the new one added last.
    fn new_campaign(&mut self, name: &[u8]) -> &mut Campaign {
        let name = name.to_ascii_lowercase();
        if let Some(index) = self.campaigns.iter().position(|c| c.name == name) {
            self.campaigns.remove(index);
        }
        self.campaigns.push(Campaign {
            name,
            ..Campaign::default()
        });
        self.campaigns.last_mut().unwrap()
    }

    /// The campaign `setCampaign` finds, by its name without case.
    pub fn find(&self, name: &[u8]) -> Option<&Campaign> {
        let name = name.to_ascii_lowercase();
        self.campaigns.iter().find(|c| c.name == name)
    }

    /// `CampaignManager::getCurrentCampaign`.
    pub fn current_campaign(&self) -> Option<&Campaign> {
        self.current_campaign
            .and_then(|index| self.campaigns.get(index))
    }

    /// `CampaignManager::getCurrentMission`.
    pub fn current_mission(&self) -> Option<&Mission> {
        let campaign = self.current_campaign()?;
        campaign.missions.get(self.current_mission?)
    }

    /// `CampaignManager::setCampaign`: the campaign is matched without case
    /// and starts at its first mission. A campaign that is not found clears
    /// the campaign, mission and rank points and resets the difficulty;
    /// victory is left as it was.
    pub fn set_campaign(&mut self, campaign: &[u8]) {
        let name = campaign.to_ascii_lowercase();
        if let Some(index) = self.campaigns.iter().position(|c| c.name == name) {
            let first = self.campaigns[index].next_mission(None).and_then(|first| {
                self.campaigns[index]
                    .missions
                    .iter()
                    .position(|mission| std::ptr::eq(mission, first))
            });
            self.current_campaign = Some(index);
            self.current_mission = first;
            return;
        }
        self.current_campaign = None;
        self.current_mission = None;
        self.current_rank_points = 0;
        self.current_difficulty = GameDifficulty::Normal;
    }

    /// `CampaignManager::setCampaignAndMission`: an empty mission means
    /// [`Self::set_campaign`]; the mission name is compared as given. A
    /// campaign that is not found leaves the current selection alone.
    pub fn set_campaign_and_mission(&mut self, campaign: &[u8], mission: &[u8]) {
        if mission.is_empty() {
            self.set_campaign(campaign);
            return;
        }
        let name = campaign.to_ascii_lowercase();
        let Some(campaign_index) = self.campaigns.iter().position(|c| c.name == name) else {
            return;
        };
        let mission_index = self.campaigns[campaign_index]
            .missions
            .iter()
            .position(|current| current.name == mission);
        self.current_campaign = Some(campaign_index);
        self.current_mission = mission_index;
    }

    /// `CampaignManager::gotoNextMission`: without both a current campaign
    /// and mission this does nothing; otherwise the next mission becomes
    /// current, possibly none at the end of the chain.
    pub fn goto_next_mission(&mut self) -> Option<&Mission> {
        let campaign_index = self.current_campaign?;
        let mission_index = self.current_mission?;
        let campaign = self.campaigns.get(campaign_index)?;
        let current = campaign.missions.get(mission_index)?;
        let next_index = campaign.next_mission(Some(current)).and_then(|next| {
            campaign
                .missions
                .iter()
                .position(|mission| std::ptr::eq(mission, next))
        });
        self.current_mission = next_index;
        self.current_mission()
    }

    /// `CampaignManager::getCurrentMap`: the current mission's map, or an
    /// empty name without one.
    pub fn current_map(&self) -> &[u8] {
        match self.current_mission() {
            Some(mission) => &mission.map_name,
            None => &[],
        }
    }

    /// `CampaignManager::getCurrentMissionNumber`: 0-based, starting at
    /// [`INVALID_MISSION_NUMBER`]. Like the original, a current campaign
    /// without a current mission walks the list to its last index.
    pub fn current_mission_number(&self) -> i32 {
        let mut number = INVALID_MISSION_NUMBER;
        if let Some(campaign) = self.current_campaign() {
            for (index, _) in campaign.missions.iter().enumerate() {
                number += 1;
                if self.current_mission == Some(index) {
                    return number;
                }
            }
        }
        number
    }

    /// `CampaignManager::SetVictorious`.
    pub fn set_victorious(&mut self, victorious: bool) {
        self.victorious = victorious;
    }

    /// `CampaignManager::isVictorious`.
    pub fn is_victorious(&self) -> bool {
        self.victorious
    }

    /// `CampaignManager::setRankPoints`.
    pub fn set_rank_points(&mut self, rank_points: i32) {
        self.current_rank_points = rank_points;
    }

    /// `CampaignManager::getRankPoints`, which always returns 0 so every
    /// campaign map starts at rank 0.
    pub fn rank_points(&self) -> i32 {
        0
    }
}

macro_rules! fields {
    ($ty:ty, $(($name:literal, $field:ident $([$index:literal])?, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut $ty) -> IniResult<()> {
                target.$field $([$index])? = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

/// `CampaignManager::parseMissionPart`: `Mission <name>`, replacing a
/// mission of that name.
fn parse_mission_part(ini: &mut Ini<'_>, campaign: &mut Campaign) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let mission = campaign.new_mission(&name);
    let fields: &[(&[u8], FieldParser<Mission>)] = fields!(
        Mission,
        (b"Map", map_name, ascii),
        (b"NextMission", next_mission, ascii),
        (b"IntroMovie", movie_label, ascii),
        (b"ObjectiveLine0", mission_objectives_label[0], ascii),
        (b"ObjectiveLine1", mission_objectives_label[1], ascii),
        (b"ObjectiveLine2", mission_objectives_label[2], ascii),
        (b"ObjectiveLine3", mission_objectives_label[3], ascii),
        (b"ObjectiveLine4", mission_objectives_label[4], ascii),
        (b"UnitNames0", unit_names[0], ascii),
        (b"UnitNames1", unit_names[1], ascii),
        (b"UnitNames2", unit_names[2], ascii),
        (b"GeneralName", general_name, ascii),
        (b"LocationNameLabel", location_name_label, ascii),
        (b"VoiceLength", voice_length, int),
    );
    let mut fields = fields.to_vec();
    fields.push((b"BriefingVoice", briefing_voice));
    ini.init_from_ini(mission, &fields)
}

fn briefing_voice(ini: &mut Ini<'_>, mission: &mut Mission) -> IniResult<()> {
    parse_audio_event_rts(ini, &mut mission.briefing_voice)
}

/// `INI::parseCampaignDefinition`: `Campaign <name>`, replacing a campaign
/// of that name.
pub fn parse_campaign_definition(
    ini: &mut Ini<'_>,
    manager: &mut CampaignManager,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let campaign = manager.new_campaign(&name);
    let mut fields: Vec<(&[u8], FieldParser<Campaign>)> = vec![(b"Mission", parse_mission_part)];
    let rest: &[(&[u8], FieldParser<Campaign>)] = fields!(
        Campaign,
        (b"FirstMission", first_mission, ascii),
        (b"CampaignNameLabel", campaign_name_label, ascii),
        (b"FinalVictoryMovie", final_movie_name, ascii),
        (b"IsChallengeCampaign", is_challenge_campaign, boolean),
        (b"PlayerFaction", player_faction_name, ascii),
    );
    fields.extend_from_slice(rest);
    ini.init_from_ini(campaign, &fields)
}
