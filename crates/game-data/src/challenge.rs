// Based on EA's ChallengeGenerals.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `ChallengeGenerals` block.
use oxide_hour_formats::ini::{FieldParser, Ini, IniResult, SEPS};

/// `NUM_GENERALS`.
pub const NUM_GENERALS: usize = 12;

/// `GeneralPersona`. Images keep the name `INI::parseMappedImage` reads;
/// mapped images are not ported.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeneralPersona {
    /// Uninitialized by the original's constructor; false here.
    pub starts_enabled: bool,
    pub bio_name: Vec<u8>,
    pub bio_dob: Vec<u8>,
    pub bio_birthplace: Vec<u8>,
    pub bio_strategy: Vec<u8>,
    pub bio_rank: Vec<u8>,
    pub bio_branch: Vec<u8>,
    pub bio_class_number: Vec<u8>,
    pub bio_portrait_small: Vec<u8>,
    pub bio_portrait_large: Vec<u8>,
    pub campaign: Vec<u8>,
    pub player_template_name: Vec<u8>,
    pub portrait_movie_left_name: Vec<u8>,
    pub portrait_movie_right_name: Vec<u8>,
    pub defeated_image: Vec<u8>,
    pub victorious_image: Vec<u8>,
    pub defeated: Vec<u8>,
    pub victorious: Vec<u8>,
    pub selection_sound: Vec<u8>,
    pub taunt_sound1: Vec<u8>,
    pub taunt_sound2: Vec<u8>,
    pub taunt_sound3: Vec<u8>,
    pub win_sound: Vec<u8>,
    pub loss_sound: Vec<u8>,
    pub preview_sound: Vec<u8>,
    pub name_sound: Vec<u8>,
}

/// `ChallengeGenerals`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChallengeGenerals {
    pub position: [GeneralPersona; NUM_GENERALS],
}

impl ChallengeGenerals {
    /// `getPlayerGeneralByCampaignName`, without case.
    pub fn by_campaign_name(&self, name: &[u8]) -> Option<&GeneralPersona> {
        self.position
            .iter()
            .find(|p| p.campaign.eq_ignore_ascii_case(name))
    }

    /// `getGeneralByGeneralName`: by the bio name, without case.
    pub fn by_general_name(&self, name: &[u8]) -> Option<&GeneralPersona> {
        self.position
            .iter()
            .find(|p| p.bio_name.eq_ignore_ascii_case(name))
    }

    /// `getGeneralByTemplateName`, without case.
    pub fn by_template_name(&self, name: &[u8]) -> Option<&GeneralPersona> {
        self.position
            .iter()
            .find(|p| p.player_template_name.eq_ignore_ascii_case(name))
    }
}

macro_rules! fields {
    ($(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut GeneralPersona) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

fn image(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.token(SEPS)?.to_vec())
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

/// `ChallengeGenerals::parseGeneralPersona`: a block of fields over the
/// persona at that position, which keeps what it had.
fn parse_general_persona(ini: &mut Ini<'_>, persona: &mut GeneralPersona) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<GeneralPersona>)] = fields!(
        (b"StartsEnabled", starts_enabled, boolean),
        (b"BioNameString", bio_name, ascii),
        (b"BioDOBString", bio_dob, ascii),
        (b"BioBirthplaceString", bio_birthplace, ascii),
        (b"BioStrategyString", bio_strategy, ascii),
        (b"BioRankString", bio_rank, ascii),
        (b"BioBranchString", bio_branch, ascii),
        (b"BioClassNumberString", bio_class_number, ascii),
        (b"BioPortraitSmall", bio_portrait_small, image),
        (b"BioPortraitLarge", bio_portrait_large, image),
        (b"Campaign", campaign, ascii),
        (b"PlayerTemplate", player_template_name, ascii),
        (b"PortraitMovieLeftName", portrait_movie_left_name, ascii),
        (b"PortraitMovieRightName", portrait_movie_right_name, ascii),
        (b"DefeatedImage", defeated_image, image),
        (b"VictoriousImage", victorious_image, image),
        (b"DefeatedString", defeated, ascii),
        (b"VictoriousString", victorious, ascii),
        (b"SelectionSound", selection_sound, ascii),
        (b"TauntSound1", taunt_sound1, ascii),
        (b"TauntSound2", taunt_sound2, ascii),
        (b"TauntSound3", taunt_sound3, ascii),
        (b"WinSound", win_sound, ascii),
        (b"LossSound", loss_sound, ascii),
        (b"PreviewSound", preview_sound, ascii),
        (b"NameSound", name_sound, ascii),
    );
    ini.init_from_ini(persona, fields)
}

macro_rules! positions {
    ($($name:literal => $index:literal),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, generals: &mut ChallengeGenerals) -> IniResult<()> {
                parse_general_persona(ini, &mut generals.position[$index])
            }
            parse
        })),*]
    };
}

/// `INI::parseChallengeModeDefinition`: `ChallengeGenerals` takes no name,
/// and each `GeneralPersona<n>` field opens a block for that position.
pub fn parse_challenge_mode_definition(
    ini: &mut Ini<'_>,
    generals: &mut ChallengeGenerals,
) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<ChallengeGenerals>)] = positions!(
        b"GeneralPersona0" => 0,
        b"GeneralPersona1" => 1,
        b"GeneralPersona2" => 2,
        b"GeneralPersona3" => 3,
        b"GeneralPersona4" => 4,
        b"GeneralPersona5" => 5,
        b"GeneralPersona6" => 6,
        b"GeneralPersona7" => 7,
        b"GeneralPersona8" => 8,
        b"GeneralPersona9" => 9,
        b"GeneralPersona10" => 10,
        b"GeneralPersona11" => 11,
    );
    ini.init_from_ini(generals, fields)
}
