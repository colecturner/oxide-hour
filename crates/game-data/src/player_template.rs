// Based on EA's PlayerTemplate.cpp, PlayerTemplate.h and GameCommon.cpp; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PlayerTemplate` blocks: the factions and generals a player can be.
use crate::color::{parse_rgb_color, RgbColor};
use crate::science::{parse_science_vector, ScienceStore, ScienceType};
use crate::{parse_label, Label};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{scan_percent_to_real, Ini, IniResult, SEPS};
use std::collections::BTreeMap;

/// `TheVeterancyNames`, in `VeterancyLevel` order.
pub const VETERANCY_NAMES: [&str; 4] = ["REGULAR", "VETERAN", "ELITE", "HEROIC"];

/// `MAX_MP_STARTING_UNITS`.
pub const MAX_MP_STARTING_UNITS: usize = 10;

/// The names `findPlayerTemplate` keys in its function-local statics, in
/// declaration order: each faction, then the four names that resolve to it.
pub const TEMPLATE_ALIASES: [&str; 15] = [
    "FactionAmerica",
    "FactionAmericaChooseAGeneral",
    "FactionAmericaTankCommand",
    "FactionAmericaSpecialForces",
    "FactionAmericaAirForce",
    "FactionChina",
    "FactionChinaChooseAGeneral",
    "FactionChinaRedArmy",
    "FactionChinaSpecialWeapons",
    "FactionChinaSecretPolice",
    "FactionGLA",
    "FactionGLAChooseAGeneral",
    "FactionGLATerrorCell",
    "FactionGLABiowarCommand",
    "FactionGLAWarlordCommand",
];

/// `PlayerTemplate`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlayerTemplate {
    pub name_key: NameKey,
    pub side: Vec<u8>,
    pub base_side: Vec<u8>,
    pub playable_side: bool,
    pub display_name: Option<Label>,
    /// The `Money` the player starts with.
    pub start_money: u32,
    pub preferred_color: RgbColor,
    pub starting_building: Vec<u8>,
    pub starting_units: [Vec<u8>; MAX_MP_STARTING_UNITS],
    /// Keyed by the name key of the thing built.
    pub production_cost_changes: BTreeMap<NameKey, f32>,
    pub production_time_changes: BTreeMap<NameKey, f32>,
    /// An index into [`VETERANCY_NAMES`].
    pub production_veterancy_levels: BTreeMap<NameKey, usize>,
    pub intrinsic_sciences: Vec<ScienceType>,
    pub purchase_science_command_set_rank1: Vec<u8>,
    pub purchase_science_command_set_rank3: Vec<u8>,
    pub purchase_science_command_set_rank8: Vec<u8>,
    pub special_power_shortcut_command_set: Vec<u8>,
    pub special_power_shortcut_win_name: Vec<u8>,
    pub special_power_shortcut_button_count: i32,
    pub observer: bool,
    pub old_faction: bool,
    pub intrinsic_science_purchase_points: i32,
    pub score_screen_image: Vec<u8>,
    pub load_screen_image: Vec<u8>,
    pub load_screen_music: Vec<u8>,
    pub score_screen_music: Vec<u8>,
    pub head_water_mark: Vec<u8>,
    pub flag_water_mark: Vec<u8>,
    pub enabled_image: Vec<u8>,
    pub side_icon_image: Vec<u8>,
    pub general_image: Vec<u8>,
    pub beacon_template: Vec<u8>,
    pub tooltip: Vec<u8>,
    pub general_features: Vec<u8>,
    pub medallion_normal: Vec<u8>,
    pub medallion_hilite: Vec<u8>,
    pub medallion_selected: Vec<u8>,
}

/// `PlayerTemplateStore`, in definition order.
#[derive(Debug, Default)]
pub struct PlayerTemplateStore {
    pub templates: Vec<PlayerTemplate>,
    /// The keys of [`TEMPLATE_ALIASES`], allocated on the first lookup.
    aliases: Option<[NameKey; 15]>,
}

impl PlayerTemplateStore {
    /// `findPlayerTemplate`. The first call keys every alias name, which
    /// in the original happens while parsing the first `PlayerTemplate`
    /// block. A general's name resolves to its faction's template.
    pub fn find_index(&mut self, key: NameKey, name_keys: &mut NameKeyGenerator) -> Option<usize> {
        let aliases = *self.aliases.get_or_insert_with(|| {
            TEMPLATE_ALIASES.map(|name| name_keys.name_to_key(name.as_bytes()))
        });
        let key = match aliases.iter().position(|&alias| alias == key) {
            Some(index) if index % 5 != 0 => aliases[index - index % 5],
            _ => key,
        };
        self.templates
            .iter()
            .position(|template| template.name_key == key)
    }
}

struct Parse<'s> {
    template: &'s mut PlayerTemplate,
    sciences: &'s ScienceStore,
    name_keys: &'s mut NameKeyGenerator,
}

/// Field parsers for `AsciiString` members, one per member.
macro_rules! string_field {
    ($name:ident, $($member:tt)+) => {
        fn $name(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
            parse.template.$($member)+ = ini.ascii_string();
            Ok(())
        }
    };
}

string_field!(side, side);
string_field!(base_side, base_side);
string_field!(starting_building, starting_building);
string_field!(starting_unit_0, starting_units[0]);
string_field!(starting_unit_1, starting_units[1]);
string_field!(starting_unit_2, starting_units[2]);
string_field!(starting_unit_3, starting_units[3]);
string_field!(starting_unit_4, starting_units[4]);
string_field!(starting_unit_5, starting_units[5]);
string_field!(starting_unit_6, starting_units[6]);
string_field!(starting_unit_7, starting_units[7]);
string_field!(starting_unit_8, starting_units[8]);
string_field!(starting_unit_9, starting_units[9]);
string_field!(rank1_command_set, purchase_science_command_set_rank1);
string_field!(rank3_command_set, purchase_science_command_set_rank3);
string_field!(rank8_command_set, purchase_science_command_set_rank8);
string_field!(shortcut_command_set, special_power_shortcut_command_set);
string_field!(shortcut_win_name, special_power_shortcut_win_name);
string_field!(score_screen_image, score_screen_image);
string_field!(load_screen_image, load_screen_image);
string_field!(load_screen_music, load_screen_music);
string_field!(score_screen_music, score_screen_music);
string_field!(head_water_mark, head_water_mark);
string_field!(flag_water_mark, flag_water_mark);
string_field!(enabled_image, enabled_image);
string_field!(side_icon_image, side_icon_image);
string_field!(general_image, general_image);
string_field!(beacon_name, beacon_template);
string_field!(army_tooltip, tooltip);
string_field!(features, general_features);
string_field!(medallion_regular, medallion_normal);
string_field!(medallion_hilite, medallion_hilite);
string_field!(medallion_select, medallion_selected);

fn playable_side(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.playable_side = ini.parse_bool()?;
    Ok(())
}

fn display_name(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.display_name = Some(parse_label(ini)?);
    Ok(())
}

/// `parseStartMoney`: an `Int` deposited as an unsigned amount. (EA's
/// deposit also queues the deposit sound; the community sets it silently.)
fn start_money(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.start_money = ini.parse_int()? as u32;
    Ok(())
}

fn preferred_color(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.preferred_color = parse_rgb_color(ini)?;
    Ok(())
}

/// The thing built is keyed (allocating a key) before its value is read.
fn production_key(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<NameKey> {
    Ok(parse.name_keys.name_to_key(ini.token(SEPS)?))
}

fn cost_change(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let key = production_key(ini, parse)?;
    let change = ini.scan_token(scan_percent_to_real, SEPS)?;
    parse.template.production_cost_changes.insert(key, change);
    Ok(())
}

fn time_change(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let key = production_key(ini, parse)?;
    let change = ini.scan_token(scan_percent_to_real, SEPS)?;
    parse.template.production_time_changes.insert(key, change);
    Ok(())
}

fn veterancy_level(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let key = production_key(ini, parse)?;
    let level = ini.parse_index_list(&VETERANCY_NAMES)?;
    parse
        .template
        .production_veterancy_levels
        .insert(key, level);
    Ok(())
}

fn intrinsic_sciences(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.intrinsic_sciences = parse_science_vector(ini, parse.sciences, parse.name_keys)?;
    Ok(())
}

fn shortcut_button_count(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.special_power_shortcut_button_count = ini.parse_int()?;
    Ok(())
}

fn observer(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.observer = ini.parse_bool()?;
    Ok(())
}

fn old_faction(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.old_faction = ini.parse_bool()?;
    Ok(())
}

fn intrinsic_points(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.template.intrinsic_science_purchase_points = ini.parse_int()?;
    Ok(())
}

/// `PlayerTemplateStore::parsePlayerTemplateDefinition`. A name that
/// resolves to an existing template (including a general's alias of its
/// faction) continues that template and then gives it the new name's key;
/// otherwise a new template is added. The load type is not read.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut PlayerTemplateStore,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let key = name_keys.name_to_key(ini.token(SEPS)?);
    let index = match store.find_index(key, name_keys) {
        Some(index) => index,
        None => {
            store.templates.push(PlayerTemplate::default());
            store.templates.len() - 1
        }
    };
    let template = &mut store.templates[index];
    let mut parse = Parse {
        template,
        sciences,
        name_keys,
    };
    let result = ini.init_from_ini(
        &mut parse,
        &[
            (b"Side", side),
            (b"BaseSide", base_side),
            (b"PlayableSide", playable_side),
            (b"DisplayName", display_name),
            (b"StartMoney", start_money),
            (b"PreferredColor", preferred_color),
            (b"StartingBuilding", starting_building),
            (b"StartingUnit0", starting_unit_0),
            (b"StartingUnit1", starting_unit_1),
            (b"StartingUnit2", starting_unit_2),
            (b"StartingUnit3", starting_unit_3),
            (b"StartingUnit4", starting_unit_4),
            (b"StartingUnit5", starting_unit_5),
            (b"StartingUnit6", starting_unit_6),
            (b"StartingUnit7", starting_unit_7),
            (b"StartingUnit8", starting_unit_8),
            (b"StartingUnit9", starting_unit_9),
            (b"ProductionCostChange", cost_change),
            (b"ProductionTimeChange", time_change),
            (b"ProductionVeterancyLevel", veterancy_level),
            (b"IntrinsicSciences", intrinsic_sciences),
            (b"PurchaseScienceCommandSetRank1", rank1_command_set),
            (b"PurchaseScienceCommandSetRank3", rank3_command_set),
            (b"PurchaseScienceCommandSetRank8", rank8_command_set),
            (b"SpecialPowerShortcutCommandSet", shortcut_command_set),
            (b"SpecialPowerShortcutWinName", shortcut_win_name),
            (b"SpecialPowerShortcutButtonCount", shortcut_button_count),
            (b"IsObserver", observer),
            (b"OldFaction", old_faction),
            (b"IntrinsicSciencePurchasePoints", intrinsic_points),
            (b"ScoreScreenImage", score_screen_image),
            (b"LoadScreenImage", load_screen_image),
            (b"LoadScreenMusic", load_screen_music),
            (b"ScoreScreenMusic", score_screen_music),
            (b"HeadWaterMark", head_water_mark),
            (b"FlagWaterMark", flag_water_mark),
            (b"EnabledImage", enabled_image),
            (b"SideIconImage", side_icon_image),
            (b"GeneralImage", general_image),
            (b"BeaconName", beacon_name),
            (b"ArmyTooltip", army_tooltip),
            (b"Features", features),
            (b"MedallionRegular", medallion_regular),
            (b"MedallionHilite", medallion_hilite),
            (b"MedallionSelect", medallion_select),
        ],
    );
    // The original adds a new template only after it parses; an existing
    // one keeps whatever was read before an error.
    if result.is_err() && store.templates[index].name_key == 0 {
        store.templates.pop();
        return result;
    }
    result?;
    store.templates[index].name_key = key;
    Ok(())
}
