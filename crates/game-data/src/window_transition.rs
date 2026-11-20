// Based on EA's GameWindowTransitions.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `WindowTransition` blocks.
use crate::fields::parse_lookup_list;
use oxide_hour_formats::ini::{Ini, IniErrorKind, IniResult, SEPS};

/// `TransitionStyleNames`, indexed by style.
pub const TRANSITION_STYLE_NAMES: [&str; 15] = [
    "FLASH",
    "BUTTONFLASH",
    "WINFADE",
    "WINSCALEUP",
    "MAINMENUSCALEUP",
    "TYPETEXT",
    "SCREENFADE",
    "COUNTUP",
    "FULLFADE",
    "TEXTONFRAME",
    "MAINMENUMEDIUMSCALEUP",
    "MAINMENUSMALLSCALEDOWN",
    "CONTROLBARARROW",
    "SCORESCALEUP",
    "REVERSESOUND",
];

/// `TransitionWindow`'s parsed fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TransitionWindow {
    pub win_name: Vec<u8>,
    /// An index into [`TRANSITION_STYLE_NAMES`].
    pub style: usize,
    pub frame_delay: i32,
}

/// `TransitionGroup`'s parsed fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TransitionGroup {
    /// As written.
    pub name: Vec<u8>,
    pub fire_once: bool,
    pub windows: Vec<TransitionWindow>,
}

/// `GameWindowTransitionsHandler::parseWindow`: a block added to the
/// group's windows.
fn parse_window(ini: &mut Ini<'_>, group: &mut TransitionGroup) -> IniResult<()> {
    let mut window = TransitionWindow::default();
    ini.init_from_ini_any(&mut window, |ini, window, field| {
        match field {
            b"WinName" => window.win_name = ini.ascii_string(),
            b"Style" => {
                let styles: [(&str, usize); 15] =
                    std::array::from_fn(|i| (TRANSITION_STYLE_NAMES[i], i));
                window.style = parse_lookup_list(ini, &styles)?;
            }
            b"FrameDelay" => window.frame_delay = ini.parse_int()?,
            _ => return Err(ini.unknown_field(field)),
        }
        Ok(())
    })?;
    group.windows.push(window);
    Ok(())
}

/// `INI::parseWindowTransitions`: `WindowTransition <name>`. A name
/// already used, in any case, gets no group from `getNewGroup`, and the
/// original then parses into a null group and crashes; it is
/// `INI_INVALID_DATA` here.
pub fn parse_window_transitions(
    ini: &mut Ini<'_>,
    groups: &mut Vec<TransitionGroup>,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    if groups.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
        let detail = format!("duplicate group {}", String::from_utf8_lossy(&name));
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    }
    let mut group = TransitionGroup {
        name,
        ..TransitionGroup::default()
    };
    ini.init_from_ini_any(&mut group, |ini, group, field| match field {
        b"FireOnce" => {
            group.fire_once = ini.parse_bool()?;
            Ok(())
        }
        b"Window" => parse_window(ini, group),
        _ => Err(ini.unknown_field(field)),
    })?;
    groups.push(group);
    Ok(())
}
