// Based on EA's ControlBar.cpp and .h, INICommandButton.cpp and
// InGameUI.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CommandButton` and `CommandSet` blocks, which `ControlBar::init` reads
//! from `Default\CommandButton.ini`, `CommandButton.ini` and
//! `CommandSet.ini`. The post-processing after them and the button images
//! are not ported.
use crate::fields::{parse_audio_event_rts, parse_bit_string32};
use crate::ocl::WEAPON_SLOT_NAMES;
use crate::science::{parse_science_vector, ScienceStore, ScienceType};
use crate::special_power::SpecialPowerStore;
use crate::thing::ThingFactory;
use crate::upgrade::UpgradeCenter;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, LoadType, SEPS};

/// `TheGuiCommandNames`.
pub const GUI_COMMAND_NAMES: [&str; 35] = [
    "NONE",
    "DOZER_CONSTRUCT",
    "DOZER_CONSTRUCT_CANCEL",
    "UNIT_BUILD",
    "CANCEL_UNIT_BUILD",
    "PLAYER_UPGRADE",
    "OBJECT_UPGRADE",
    "CANCEL_UPGRADE",
    "ATTACK_MOVE",
    "GUARD",
    "GUARD_WITHOUT_PURSUIT",
    "GUARD_FLYING_UNITS_ONLY",
    "STOP",
    "WAYPOINTS",
    "EXIT_CONTAINER",
    "EVACUATE",
    "EXECUTE_RAILED_TRANSPORT",
    "BEACON_DELETE",
    "SET_RALLY_POINT",
    "SELL",
    "FIRE_WEAPON",
    "SPECIAL_POWER",
    "PURCHASE_SCIENCE",
    "HACK_INTERNET",
    "TOGGLE_OVERCHARGE",
    "COMBATDROP",
    "SWITCH_WEAPON",
    "HIJACK_VEHICLE",
    "CONVERT_TO_CARBOMB",
    "SABOTAGE_BUILDING",
    "PLACE_BEACON",
    "SPECIAL_POWER_FROM_SHORTCUT",
    "SPECIAL_POWER_CONSTRUCT",
    "SPECIAL_POWER_CONSTRUCT_FROM_SHORTCUT",
    "SELECT_ALL_UNITS_OF_TYPE",
];
/// `TheCommandOptionNames`.
pub const COMMAND_OPTION_NAMES: [&str; 24] = [
    "NEED_TARGET_ENEMY_OBJECT",
    "NEED_TARGET_NEUTRAL_OBJECT",
    "NEED_TARGET_ALLY_OBJECT",
    "unused-reserved",
    "ALLOW_SHRUBBERY_TARGET",
    "NEED_TARGET_POS",
    "NEED_UPGRADE",
    "NEED_SPECIAL_POWER_SCIENCE",
    "OK_FOR_MULTI_SELECT",
    "CONTEXTMODE_COMMAND",
    "CHECK_LIKE",
    "ALLOW_MINE_TARGET",
    "ATTACK_OBJECTS_POSITION",
    "OPTION_ONE",
    "OPTION_TWO",
    "OPTION_THREE",
    "NOT_QUEUEABLE",
    "SINGLE_USE_COMMAND",
    "---DO-NOT-USE---",
    "SCRIPT_ONLY",
    "IGNORES_UNDERPOWERED",
    "USES_MINE_CLEARING_WEAPONSET",
    "CAN_USE_WAYPOINTS",
    "MUST_BE_STOPPED",
];
/// `TheRadiusCursorNames`.
pub const RADIUS_CURSOR_NAMES: [&str; 30] = [
    "NONE",
    "ATTACK_DAMAGE_AREA",
    "ATTACK_SCATTER_AREA",
    "ATTACK_CONTINUE_AREA",
    "GUARD_AREA",
    "EMERGENCY_REPAIR",
    "FRIENDLY_SPECIALPOWER",
    "OFFENSIVE_SPECIALPOWER",
    "SUPERWEAPON_SCATTER_AREA",
    "PARTICLECANNON",
    "A10STRIKE",
    "CARPETBOMB",
    "DAISYCUTTER",
    "PARADROP",
    "SPYSATELLITE",
    "SPECTREGUNSHIP",
    "HELIX_NAPALM_BOMB",
    "NUCLEARMISSILE",
    "EMPPULSE",
    "ARTILLERYBARRAGE",
    "NAPALMSTRIKE",
    "CLUSTERMINES",
    "SCUDSTORM",
    "ANTHRAXBOMB",
    "AMBUSH",
    "RADAR",
    "SPYDRONE",
    "FRENZY",
    "CLEARMINES",
    "AMBULANCE",
];
/// `CommandButtonMappedBorderTypeNames`, valued by position.
pub const BORDER_NAMES: [&str; 5] = ["NONE", "BUILD", "UPGRADE", "ACTION", "SYSTEM"];
/// `MAX_COMMANDS_PER_SET`: the interface shows 14, scripts use the rest.
pub const MAX_COMMANDS_PER_SET: usize = 18;

/// `CommandButton`. Names index the lists above; templates are indexes
/// into their stores, None for `None` or a name not found.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandButton {
    pub name: Vec<u8>,
    /// Into [`GUI_COMMAND_NAMES`].
    pub command: usize,
    /// Bits by [`COMMAND_OPTION_NAMES`].
    pub options: u32,
    pub thing_template: Option<usize>,
    /// The upgrade's name key.
    pub upgrade_template: Option<NameKey>,
    /// Into `WeaponSlotType`.
    pub weapon_slot: i32,
    pub max_shots_to_fire: i32,
    pub science: Vec<ScienceType>,
    /// The special power's name.
    pub special_power: Option<Vec<u8>>,
    pub text_label: Vec<u8>,
    pub description_label: Vec<u8>,
    pub purchased_label: Vec<u8>,
    pub conflicting_label: Vec<u8>,
    pub button_image_name: Vec<u8>,
    pub cursor_name: Vec<u8>,
    pub invalid_cursor_name: Vec<u8>,
    /// Into [`BORDER_NAMES`].
    pub border: i32,
    /// Into [`RADIUS_CURSOR_NAMES`].
    pub radius_cursor: usize,
    pub unit_specific_sound: Vec<u8>,
}

impl CommandButton {
    fn new(name: Vec<u8>) -> Self {
        Self {
            name,
            command: 0,
            options: 0,
            thing_template: None,
            upgrade_template: None,
            weapon_slot: 0,
            max_shots_to_fire: 0x7fff_ffff,
            science: Vec::new(),
            special_power: None,
            text_label: Vec::new(),
            description_label: Vec::new(),
            purchased_label: Vec::new(),
            conflicting_label: Vec::new(),
            button_image_name: Vec::new(),
            cursor_name: Vec::new(),
            invalid_cursor_name: Vec::new(),
            border: 0,
            radius_cursor: 0,
            unit_specific_sound: Vec::new(),
        }
    }
}

/// `CommandSet`: buttons by position, as indexes into
/// [`CommandButtons::buttons`].
#[derive(Debug, Clone, PartialEq)]
pub struct CommandSet {
    pub name: Vec<u8>,
    pub buttons: [Option<usize>; MAX_COMMANDS_PER_SET],
}

/// The control bar's buttons and sets, in definition order. Names match
/// with case.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandButtons {
    pub buttons: Vec<CommandButton>,
    pub sets: Vec<CommandSet>,
}

impl CommandButtons {
    /// `findCommandButton`.
    pub fn find_button(&self, name: &[u8]) -> Option<usize> {
        self.buttons.iter().position(|button| button.name == name)
    }

    /// `findCommandSet`.
    pub fn find_set(&self, name: &[u8]) -> Option<usize> {
        self.sets.iter().position(|set| set.name == name)
    }
}

/// The stores a button's fields look names up in.
pub struct Lookups<'a> {
    pub things: &'a ThingFactory,
    pub upgrades: &'a UpgradeCenter,
    pub sciences: &'a ScienceStore,
    pub special_powers: &'a SpecialPowerStore,
    pub name_keys: &'a mut NameKeyGenerator,
}

struct Parse<'a, 'b> {
    button: &'b mut CommandButton,
    lookups: Lookups<'a>,
}

fn invalid(ini: &Ini<'_>, detail: String) -> oxide_hour_formats::ini::IniError {
    ini.error(IniErrorKind::InvalidData, detail)
}

/// `CommandButton::parseCommand`: a command name without case.
fn command(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    let token = ini.token(SEPS)?.to_vec();
    match GUI_COMMAND_NAMES
        .iter()
        .position(|n| n.as_bytes().eq_ignore_ascii_case(&token))
    {
        Some(index) => p.button.command = index,
        None => {
            return Err(invalid(
                ini,
                format!("command {}", String::from_utf8_lossy(&token)),
            ))
        }
    }
    Ok(())
}

fn options(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    parse_bit_string32(ini, &COMMAND_OPTION_NAMES, &mut p.button.options)
}

/// `INI::parseThingTemplate`: `None` (any case) or a template name, which
/// may not exist.
fn object(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    p.button.thing_template = match token.eq_ignore_ascii_case(b"None") {
        true => None,
        false => p.lookups.things.find_index(token),
    };
    Ok(())
}

/// `INI::parseUpgradeTemplate`: the upgrade the name keys to, if any.
fn upgrade(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    let token = ini.token(SEPS)?.to_vec();
    let found = p.lookups.upgrades.find(&token, p.lookups.name_keys);
    p.button.upgrade_template = found.map(|upgrade| upgrade.name_key);
    Ok(())
}

/// `INI::parseLookupList` over `TheWeaponSlotTypeNamesLookupList`.
fn weapon_slot(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    p.button.weapon_slot = ini.parse_index_list(&WEAPON_SLOT_NAMES)? as i32;
    Ok(())
}

fn max_shots_to_fire(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    p.button.max_shots_to_fire = ini.parse_int()?;
    Ok(())
}

fn science(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    p.button.science = parse_science_vector(ini, p.lookups.sciences, p.lookups.name_keys)?;
    Ok(())
}

/// `INI::parseSpecialPowerTemplate`: by exact name; not found is nothing.
fn special_power(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    p.button.special_power = p
        .lookups
        .special_powers
        .find(token)
        .map(|sp| sp.name.clone());
    Ok(())
}

macro_rules! text_fields {
    ($($fn:ident => $field:ident),* $(,)?) => {$(
        fn $fn(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
            p.button.$field = ini.ascii_string();
            Ok(())
        }
    )*};
}

text_fields!(
    text_label => text_label,
    description_label => description_label,
    purchased_label => purchased_label,
    conflicting_label => conflicting_label,
    button_image => button_image_name,
    cursor_name => cursor_name,
    invalid_cursor_name => invalid_cursor_name,
);

/// `INI::parseLookupList` over `CommandButtonMappedBorderTypeNames`.
fn border(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    p.button.border = ini.parse_index_list(&BORDER_NAMES)? as i32;
    Ok(())
}

fn radius_cursor(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    p.button.radius_cursor = ini.parse_index_list(&RADIUS_CURSOR_NAMES)?;
    Ok(())
}

fn unit_specific_sound(ini: &mut Ini<'_>, p: &mut Parse<'_, '_>) -> IniResult<()> {
    parse_audio_event_rts(ini, &mut p.button.unit_specific_sound)
}

/// `ControlBar::parseCommandButtonDefinition`: `CommandButton <name>`. A
/// name already defined is read again into the same button (the original
/// complains only in debug builds); overrides are not ported.
pub fn parse_button_definition(
    ini: &mut Ini<'_>,
    store: &mut CommandButtons,
    lookups: Lookups<'_>,
) -> IniResult<()> {
    if ini.load_type() == LoadType::CreateOverrides {
        return Err(ini.error(IniErrorKind::NotPorted, "command button overrides"));
    }
    let name = ini.token(SEPS)?.to_vec();
    let index = match store.find_button(&name) {
        Some(index) => index,
        None => {
            store.buttons.push(CommandButton::new(name));
            store.buttons.len() - 1
        }
    };
    let fields: &[(&[u8], FieldParser<Parse<'_, '_>>)] = &[
        (b"Command", command),
        (b"Options", options),
        (b"Object", object),
        (b"Upgrade", upgrade),
        (b"WeaponSlot", weapon_slot),
        (b"MaxShotsToFire", max_shots_to_fire),
        (b"Science", science),
        (b"SpecialPower", special_power),
        (b"TextLabel", text_label),
        (b"DescriptLabel", description_label),
        (b"PurchasedLabel", purchased_label),
        (b"ConflictingLabel", conflicting_label),
        (b"ButtonImage", button_image),
        (b"CursorName", cursor_name),
        (b"InvalidCursorName", invalid_cursor_name),
        (b"ButtonBorderType", border),
        (b"RadiusCursorType", radius_cursor),
        (b"UnitSpecificSound", unit_specific_sound),
    ];
    let mut parse = Parse {
        button: &mut store.buttons[index],
        lookups,
    };
    ini.init_from_ini(&mut parse, fields)
}

/// A set being read, and the buttons it names.
type SetParse<'a, 'b> = (&'a mut CommandSet, &'b CommandButtons);

/// `ControlBar::parseCommandSetDefinition`: `CommandSet <name>`, then
/// `<position> = <button>` for positions 1 to 18; a button not defined
/// is invalid data. A name already defined is invalid data, except in a
/// map's `INI_LOAD_CREATE_OVERRIDES`: there `newCommandSetOverride` copies
/// the defined set and reads over the copy, which `findCommandSet` then
/// finds (`friend_getFinalOverride`, `reference/ea-ControlBar.cpp:
/// 1973-2090`), so the copy takes the set's place.
pub fn parse_set_definition(ini: &mut Ini<'_>, store: &mut CommandButtons) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let existing = store.find_set(&name);
    if existing.is_some() && ini.load_type() != LoadType::CreateOverrides {
        let detail = format!("duplicate command set {}", String::from_utf8_lossy(&name));
        return Err(invalid(ini, detail));
    }
    let mut set = match existing {
        Some(index) => store.sets[index].clone(),
        None => CommandSet {
            name,
            buttons: [None; MAX_COMMANDS_PER_SET],
        },
    };
    macro_rules! slots {
        ($($slot:literal),*) => {
            &[$((stringify!($slot).as_bytes(), {
                fn parse(ini: &mut Ini<'_>, p: &mut SetParse<'_, '_>) -> IniResult<()> {
                    let token = ini.token(SEPS)?.to_vec();
                    match p.1.find_button(&token) {
                        Some(button) => p.0.buttons[$slot - 1] = Some(button),
                        None => {
                            let detail = format!("unknown command {}", String::from_utf8_lossy(&token));
                            return Err(invalid(ini, detail));
                        }
                    }
                    Ok(())
                }
                parse
            })),*]
        };
    }
    let fields: &[(&[u8], FieldParser<SetParse<'_, '_>>)] =
        slots!(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18);
    let read = ini.init_from_ini(&mut (&mut set, &*store), fields);
    // The override is chained before it is read, so what it read before
    // a failure stands.
    match existing {
        Some(index) => store.sets[index] = set,
        None if read.is_ok() => store.sets.push(set),
        None => {}
    }
    read
}
