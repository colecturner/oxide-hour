// Based on EA's INIMultiplayer.cpp, MultiplayerSettings.cpp and the GameSpy
// Chat.cpp color table; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MultiplayerSettings`, `MultiplayerColor`, `MultiplayerStartingMoneyChoice`
//! and `OnlineChatColors` blocks. None of them reads the load type; the
//! original only asserts in debug builds when a map overrides them.
use crate::color::{make_color, parse_color_int, parse_rgb_color, Color, RgbColor};
use iron_dunes_formats::ini::{FieldParser, Ini, IniResult, SEPS};

/// `MultiplayerColorDefinition`.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiplayerColor {
    pub tooltip_name: Vec<u8>,
    pub rgb: RgbColor,
    pub rgb_night: RgbColor,
    /// `rgb` packed with full alpha after parsing.
    pub color: Color,
    pub color_night: Color,
}

impl Default for MultiplayerColor {
    fn default() -> Self {
        Self {
            tooltip_name: Vec::new(),
            rgb: RgbColor::from_int(0xFFFF_FFFF),
            rgb_night: RgbColor::from_int(0xFFFF_FFFF),
            color: 0xFFFF_FFFF,
            color_night: 0xFFFF_FFFF,
        }
    }
}

/// `MultiplayerSettings`.
#[derive(Debug, Clone, PartialEq)]
pub struct MultiplayerSettings {
    pub start_countdown_timer_seconds: i32,
    pub max_beacons_per_player: i32,
    pub shroud_in_multiplayer: bool,
    pub show_random_player_template: bool,
    pub show_random_start_pos: bool,
    pub show_random_color: bool,
    /// In definition order; the index is the color's number.
    pub colors: Vec<MultiplayerColor>,
    pub starting_money: Vec<u32>,
    /// The last choice marked `Default` (more than one only asserts).
    pub default_starting_money: Option<u32>,
}

impl Default for MultiplayerSettings {
    fn default() -> Self {
        Self {
            start_countdown_timer_seconds: 0,
            max_beacons_per_player: 3,
            shroud_in_multiplayer: true,
            show_random_player_template: true,
            show_random_start_pos: true,
            show_random_color: true,
            colors: Vec::new(),
            starting_money: Vec::new(),
            default_starting_money: None,
        }
    }
}

fn countdown(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    settings.start_countdown_timer_seconds = ini.parse_int()?;
    Ok(())
}

fn beacons(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    settings.max_beacons_per_player = ini.parse_int()?;
    Ok(())
}

fn shroud(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    settings.shroud_in_multiplayer = ini.parse_bool()?;
    Ok(())
}

fn random_template(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    settings.show_random_player_template = ini.parse_bool()?;
    Ok(())
}

fn random_start(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    settings.show_random_start_pos = ini.parse_bool()?;
    Ok(())
}

fn random_color(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    settings.show_random_color = ini.parse_bool()?;
    Ok(())
}

/// `INI::parseMultiplayerSettingsDefinition`: one shared instance.
pub fn parse_settings(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    ini.init_from_ini(
        settings,
        &[
            (b"StartCountdownTimer", countdown),
            (b"MaxBeaconsPerPlayer", beacons),
            (b"UseShroud", shroud),
            (b"ShowRandomPlayerTemplate", random_template),
            (b"ShowRandomStartPos", random_start),
            (b"ShowRandomColor", random_color),
        ],
    )
}

fn tooltip(ini: &mut Ini<'_>, color: &mut MultiplayerColor) -> IniResult<()> {
    color.tooltip_name = ini.ascii_string();
    Ok(())
}

fn rgb(ini: &mut Ini<'_>, color: &mut MultiplayerColor) -> IniResult<()> {
    color.rgb = parse_rgb_color(ini)?;
    Ok(())
}

fn rgb_night(ini: &mut Ini<'_>, color: &mut MultiplayerColor) -> IniResult<()> {
    color.rgb_night = parse_rgb_color(ini)?;
    Ok(())
}

/// `INI::parseMultiplayerColorDefinition`. The original looks for an
/// existing color whose *tooltip* equals the block's name, so stock blocks
/// (`MultiplayerColor ColorGold` with `TooltipName = Color:Gold`) always add
/// a new color.
pub fn parse_color(ini: &mut Ini<'_>, settings: &mut MultiplayerSettings) -> IniResult<()> {
    let name = ini.token(SEPS)?;
    let index = match settings.colors.iter().position(|c| c.tooltip_name == name) {
        Some(index) => index,
        None => {
            settings.colors.push(MultiplayerColor::default());
            settings.colors.len() - 1
        }
    };
    let color = &mut settings.colors[index];
    ini.init_from_ini(
        color,
        &[
            (b"TooltipName", tooltip),
            (b"RGBColor", rgb),
            (b"RGBNightColor", rgb_night),
        ],
    )?;
    color.color = color.rgb.as_int() | 0xFF00_0000;
    color.color_night = color.rgb_night.as_int() | 0xFF00_0000;
    Ok(())
}

#[derive(Default)]
struct StartingMoney {
    money: u32,
    is_default: bool,
}

fn money_value(ini: &mut Ini<'_>, choice: &mut StartingMoney) -> IniResult<()> {
    choice.money = ini.parse_unsigned_int()?;
    Ok(())
}

fn money_default(ini: &mut Ini<'_>, choice: &mut StartingMoney) -> IniResult<()> {
    choice.is_default = ini.parse_bool()?;
    Ok(())
}

/// `INI::parseMultiplayerStartingMoneyChoiceDefinition`.
pub fn parse_starting_money(
    ini: &mut Ini<'_>,
    settings: &mut MultiplayerSettings,
) -> IniResult<()> {
    let mut choice = StartingMoney::default();
    ini.init_from_ini(
        &mut choice,
        &[(b"Value", money_value), (b"Default", money_default)],
    )?;
    settings.starting_money.push(choice.money);
    if choice.is_default {
        settings.default_starting_money = Some(choice.money);
    }
    Ok(())
}

/// The `GSCOLOR_*` names, in `GameSpyColor` order.
pub const CHAT_COLOR_NAMES: [&str; 27] = [
    "Default",
    "CurrentRoom",
    "ChatRoom",
    "Game",
    "GameFull",
    "GameCRCMismatch",
    "PlayerNormal",
    "PlayerOwner",
    "PlayerBuddy",
    "PlayerSelf",
    "PlayerIgnored",
    "ChatNormal",
    "ChatEmote",
    "ChatOwner",
    "ChatOwnerEmote",
    "ChatPriv",
    "ChatPrivEmote",
    "ChatPrivOwner",
    "ChatPrivOwnerEmote",
    "ChatBuddy",
    "ChatSelf",
    "AcceptTrue",
    "AcceptFalse",
    "MapSelected",
    "MapUnselected",
    "MOTD",
    "MOTDHeading",
];

/// `GameSpyColor`: online lobby colors, with Zero Hour's defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnlineChatColors(pub [Color; 27]);

impl Default for OnlineChatColors {
    fn default() -> Self {
        let white = make_color(255, 255, 255, 255);
        let yellow = make_color(255, 255, 0, 255);
        let grey = make_color(128, 128, 128, 255);
        let magenta = make_color(255, 0, 255, 255);
        let pink = make_color(255, 0, 128, 255);
        let red = make_color(255, 0, 0, 255);
        Self([
            white,
            yellow,
            white,
            make_color(128, 128, 0, 255),
            grey,
            grey,
            white,
            magenta,
            pink,
            red,
            grey,
            white,
            make_color(255, 128, 0, 255),
            yellow,
            make_color(128, 255, 0, 255),
            make_color(0, 0, 255, 255),
            make_color(0, 255, 255, 255),
            magenta,
            make_color(255, 128, 255, 255),
            magenta,
            pink,
            make_color(0, 255, 0, 255),
            red,
            yellow,
            white,
            white,
            yellow,
        ])
    }
}

fn chat_color<const I: usize>(ini: &mut Ini<'_>, colors: &mut OnlineChatColors) -> IniResult<()> {
    colors.0[I] = parse_color_int(ini)?;
    Ok(())
}

const CHAT_COLOR_FIELDS: [FieldParser<OnlineChatColors>; 27] = [
    chat_color::<0>,
    chat_color::<1>,
    chat_color::<2>,
    chat_color::<3>,
    chat_color::<4>,
    chat_color::<5>,
    chat_color::<6>,
    chat_color::<7>,
    chat_color::<8>,
    chat_color::<9>,
    chat_color::<10>,
    chat_color::<11>,
    chat_color::<12>,
    chat_color::<13>,
    chat_color::<14>,
    chat_color::<15>,
    chat_color::<16>,
    chat_color::<17>,
    chat_color::<18>,
    chat_color::<19>,
    chat_color::<20>,
    chat_color::<21>,
    chat_color::<22>,
    chat_color::<23>,
    chat_color::<24>,
    chat_color::<25>,
    chat_color::<26>,
];

/// `INI::parseOnlineChatColorDefinition`.
pub fn parse_chat_colors(ini: &mut Ini<'_>, colors: &mut OnlineChatColors) -> IniResult<()> {
    let fields: Vec<(&[u8], FieldParser<OnlineChatColors>)> = CHAT_COLOR_NAMES
        .iter()
        .map(|name| name.as_bytes())
        .zip(CHAT_COLOR_FIELDS)
        .collect();
    ini.init_from_ini(colors, &fields)
}
