// Based on EA's Scripts.cpp and .h and ScriptEngine.cpp; see
// reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Map scripts: the `PlayerScriptsList` chunk inside `SidesList`, with its
//! script lists, groups, scripts, conditions, actions and parameters, and
//! the fix-ups the original applies to old files as it reads them.
use crate::script_templates::{
    action, condition, parameter, ACTION_TEMPLATES, CONDITION_TEMPLATES,
};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_data::weapon::OBJECT_STATUS_NAMES;
use oxide_hour_formats::chunk::{ChunkInfo, ChunkInput};
use std::io;

/// `MAX_PLAYER_COUNT`: the most sides, and script lists, a map holds.
pub const MAX_PLAYER_COUNT: usize = 16;
/// `MAX_PARMS`: the most parameters a condition or action holds.
pub const MAX_PARMS: i32 = 12;
/// `THIS_PLAYER`: the side name the fix-ups give inserted side parameters.
pub const THIS_PLAYER: &[u8] = b"<This Player>";
/// `THIS_TEAM`: the team a team parameter keeps for the script's own team.
pub const THIS_TEAM: &[u8] = b"<This Team>";

/// `K_SCRIPT_DATA_VERSION_2`: scripts carry an evaluation delay.
pub const K_SCRIPT_DATA_VERSION_2: u16 = 2;
/// `K_SCRIPT_GROUP_DATA_VERSION_2`: groups carry a subroutine flag.
pub const K_SCRIPT_GROUP_DATA_VERSION_2: u16 = 2;
/// `K_SCRIPT_CONDITION_VERSION_2`: before it, some area conditions lack
/// their surfaces parameter.
pub const K_SCRIPT_CONDITION_VERSION_2: u16 = 2;
/// `K_SCRIPT_CONDITION_VERSION_4`: conditions carry their name.
pub const K_SCRIPT_CONDITION_VERSION_4: u16 = 4;
/// `K_SCRIPT_ACTION_VERSION_2`: actions carry their name.
pub const K_SCRIPT_ACTION_VERSION_2: u16 = 2;

/// The keys of the templates' internal names, which `ScriptEngine::init`
/// makes at the end: every condition's, then every action's (types without
/// a template key the empty name).
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptTemplateKeys {
    pub conditions: Vec<NameKey>,
    pub actions: Vec<NameKey>,
}

impl ScriptTemplateKeys {
    pub fn new(name_keys: &mut NameKeyGenerator) -> Self {
        let mut key_all = |templates: &[(&str, &[i32])]| {
            templates
                .iter()
                .map(|(name, _)| name_keys.name_to_key(name.as_bytes()))
                .collect()
        };
        Self {
            conditions: key_all(&CONDITION_TEMPLATES),
            actions: key_all(&ACTION_TEMPLATES),
        }
    }
}

/// `Parameter`. Every field is kept whatever the type, as the original
/// does.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    /// A [`parameter`] type, as read.
    pub parameter_type: i32,
    /// True when read from the file, false when a fix-up made it.
    pub initialized: bool,
    pub int: i32,
    pub real: f32,
    pub string: Vec<u8>,
    pub coord: [f32; 3],
    /// `ObjectStatusMaskType`: bits indexed by [`OBJECT_STATUS_NAMES`].
    pub object_status: u64,
}

impl Parameter {
    /// `Parameter(type, val)`.
    pub fn new(parameter_type: i32, int: i32) -> Self {
        Self {
            parameter_type,
            initialized: false,
            int,
            real: 0.0,
            string: Vec::new(),
            coord: [0.0; 3],
            object_status: 0,
        }
    }
}

/// `Parameter::ReadParameter`: the type, then a coordinate for `COORD3D`
/// or an int, real and string otherwise, with the name fix-ups.
pub fn read_parameter<U>(file: &mut ChunkInput<'_, U>) -> io::Result<Parameter> {
    let mut parm = Parameter::new(file.read_int()?, 0);
    parm.initialized = true;
    if parm.parameter_type == parameter::COORD3D {
        for value in &mut parm.coord {
            *value = file.read_real()?;
        }
    } else {
        parm.int = file.read_int()?;
        parm.real = file.read_real()?;
        parm.string = file.read_ascii_string()?;
    }
    match parm.parameter_type {
        parameter::OBJECT_TYPE => {
            if let Some(rest) = parm.string.strip_prefix(b"Fundamentalist") {
                parm.string = [b"GLA", rest].concat();
            }
        }
        parameter::UPGRADE => {
            if [
                &b"Upgrade_AmericaRangerCaptureBuilding"[..],
                b"Upgrade_ChinaRedguardCaptureBuilding",
                b"Upgrade_GLARebelCaptureBuilding",
            ]
            .contains(&&parm.string[..])
            {
                parm.string = b"Upgrade_InfantryCaptureBuilding".to_vec();
            }
        }
        parameter::OBJECT_STATUS => {
            if let Some(bit) = OBJECT_STATUS_NAMES
                .iter()
                .position(|name| parm.string.eq_ignore_ascii_case(name.as_bytes()))
            {
                parm.object_status = 1 << bit;
            }
        }
        parameter::KIND_OF_PARAM => read_kind_of(&mut parm)?,
        _ => {}
    }
    Ok(parm)
}

/// The `KIND_OF_PARAM` fix-up: the name becomes its kind-of index, or an
/// empty name takes the index's name. The retired `CRUSHER`, `CRUSHABLE`
/// and `OVERLAPPABLE` become index 0 (`OBSTACLE`). `MISSILE` becomes
/// `SMALL_MISSILE`: the original's inner search sets index 0 and resets the
/// shared loop counter, and the outer loop then finds `SMALL_MISSILE`. An
/// unknown name throws.
fn read_kind_of(parm: &mut Parameter) -> io::Result<()> {
    if parm.string.is_empty() {
        // An index past the names is out of bounds in the original.
        let name = usize::try_from(parm.int)
            .ok()
            .and_then(|i| KIND_OF_NAMES.get(i))
            .ok_or_else(|| invalid(format!("kind-of index {}", parm.int)))?;
        parm.string = name.as_bytes().to_vec();
        return Ok(());
    }
    let mut found = false;
    let mut i = 0;
    while i < KIND_OF_NAMES.len() {
        if parm
            .string
            .eq_ignore_ascii_case(KIND_OF_NAMES[i].as_bytes())
        {
            parm.int = i as i32;
            found = true;
            break;
        }
        if [&b"CRUSHER"[..], b"CRUSHABLE", b"OVERLAPPABLE"]
            .iter()
            .any(|retired| parm.string.eq_ignore_ascii_case(retired))
        {
            parm.int = i as i32;
            found = true;
            break;
        } else if parm.string.eq_ignore_ascii_case(b"MISSILE") {
            parm.string = b"SMALL_MISSILE".to_vec();
            // Its test is of the string just set, so the first name wins.
            i = 0;
            parm.int = 0;
            found = true;
        }
        i += 1;
    }
    if !found {
        return Err(invalid(format!(
            "unknown kind-of {}",
            String::from_utf8_lossy(&parm.string)
        )));
    }
    Ok(())
}

/// `Condition`.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    /// A [`condition`] type: as read, rematched by name, or
    /// `CONDITION_FALSE` when invalid.
    pub condition_type: i32,
    pub parameters: Vec<Parameter>,
}

/// `ScriptAction`.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptAction {
    /// An [`action`] type: as read, rematched by name, healed, or `NO_OP`
    /// when invalid.
    pub action_type: i32,
    pub parameters: Vec<Parameter>,
}

/// `Script`.
#[derive(Debug, Clone, PartialEq)]
pub struct Script {
    pub name: Vec<u8>,
    pub comment: Vec<u8>,
    pub condition_comment: Vec<u8>,
    pub action_comment: Vec<u8>,
    pub is_active: bool,
    pub is_one_shot: bool,
    pub easy: bool,
    pub normal: bool,
    pub hard: bool,
    pub is_subroutine: bool,
    pub delay_evaluation_seconds: i32,
    /// `OrCondition`s, each a list of conditions that must all hold.
    pub or_conditions: Vec<Vec<Condition>>,
    pub actions: Vec<ScriptAction>,
    /// Actions run when the conditions are false.
    pub false_actions: Vec<ScriptAction>,
}

/// `ScriptGroup`. The original first names a group `Script Group <n>` from
/// a running count, then replaces the name with the one read.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptGroup {
    pub name: Vec<u8>,
    pub is_active: bool,
    pub is_subroutine: bool,
    pub scripts: Vec<Script>,
}

/// `ScriptList`: one side's scripts and groups.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptList {
    pub scripts: Vec<Script>,
    pub groups: Vec<ScriptGroup>,
}

impl Parameter {
    /// `Parameter::qualify`: `SIDE` names take the new player when the
    /// qualifier makes them the skirmish side's player; a `TEAM` keeps
    /// [`THIS_TEAM`]; every other named script or team value takes the
    /// qualifier. Other parameter types are unchanged.
    pub fn qualify(
        &mut self,
        qualifier: &[u8],
        player_template_name: &[u8],
        new_player_name: &[u8],
    ) {
        match self.parameter_type {
            parameter::SIDE => {
                let mut qualified = self.string.clone();
                qualified.extend_from_slice(qualifier);
                if qualified == player_template_name {
                    self.string = new_player_name.to_vec();
                }
            }
            parameter::TEAM => {
                if self.string != THIS_TEAM {
                    self.string.extend_from_slice(qualifier);
                }
            }
            parameter::SCRIPT
            | parameter::COUNTER
            | parameter::FLAG
            | parameter::SCRIPT_SUBROUTINE => self.string.extend_from_slice(qualifier),
            _ => {}
        }
    }
}

impl Condition {
    /// `Condition::duplicateAndQualify`: the condition's type and
    /// parameters, each qualified.
    pub fn duplicate_and_qualify(
        &self,
        qualifier: &[u8],
        player_template_name: &[u8],
        new_player_name: &[u8],
    ) -> Self {
        let mut copy = self.clone();
        for parameter in &mut copy.parameters {
            parameter.qualify(qualifier, player_template_name, new_player_name);
        }
        copy
    }
}

impl ScriptAction {
    /// `ScriptAction::duplicateAndQualify`: the action's type and
    /// parameters, each qualified.
    pub fn duplicate_and_qualify(
        &self,
        qualifier: &[u8],
        player_template_name: &[u8],
        new_player_name: &[u8],
    ) -> Self {
        let mut copy = self.clone();
        for parameter in &mut copy.parameters {
            parameter.qualify(qualifier, player_template_name, new_player_name);
        }
        copy
    }
}

impl Script {
    /// `Script::duplicateAndQualify`: a deep copy whose name and whose
    /// conditions and actions all take the qualifier.
    pub fn duplicate_and_qualify(
        &self,
        qualifier: &[u8],
        player_template_name: &[u8],
        new_player_name: &[u8],
    ) -> Self {
        let mut copy = self.clone();
        copy.name.extend_from_slice(qualifier);
        copy.or_conditions = self
            .or_conditions
            .iter()
            .map(|conditions| {
                conditions
                    .iter()
                    .map(|condition| {
                        condition.duplicate_and_qualify(
                            qualifier,
                            player_template_name,
                            new_player_name,
                        )
                    })
                    .collect()
            })
            .collect();
        copy.actions = self
            .actions
            .iter()
            .map(|action| {
                action.duplicate_and_qualify(qualifier, player_template_name, new_player_name)
            })
            .collect();
        copy.false_actions = self
            .false_actions
            .iter()
            .map(|action| {
                action.duplicate_and_qualify(qualifier, player_template_name, new_player_name)
            })
            .collect();
        copy
    }
}

impl ScriptGroup {
    /// `ScriptGroup::duplicateAndQualify`: a deep copy whose name and
    /// scripts take the qualifier.
    pub fn duplicate_and_qualify(
        &self,
        qualifier: &[u8],
        player_template_name: &[u8],
        new_player_name: &[u8],
    ) -> Self {
        let mut copy = self.clone();
        copy.name.extend_from_slice(qualifier);
        copy.scripts = self
            .scripts
            .iter()
            .map(|script| {
                script.duplicate_and_qualify(qualifier, player_template_name, new_player_name)
            })
            .collect();
        copy
    }
}

impl ScriptList {
    /// `ScriptList::duplicateAndQualify`: deep copies the groups, then the
    /// scripts, qualifying each.
    pub fn duplicate_and_qualify(
        &self,
        qualifier: &[u8],
        player_template_name: &[u8],
        new_player_name: &[u8],
    ) -> Self {
        Self {
            scripts: self
                .scripts
                .iter()
                .map(|script| {
                    script.duplicate_and_qualify(qualifier, player_template_name, new_player_name)
                })
                .collect(),
            groups: self
                .groups
                .iter()
                .map(|group| {
                    group.duplicate_and_qualify(qualifier, player_template_name, new_player_name)
                })
                .collect(),
        }
    }
}

/// `TScriptListReadInfo`, plus the script being read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptReadInfo {
    pub lists: Vec<ScriptList>,
    script: Option<Script>,
}

/// User data that can read scripts: the read state, the game's name keys
/// and the template keys.
pub trait ScriptUserData {
    fn script_parts(
        &mut self,
    ) -> (
        &mut ScriptReadInfo,
        &mut NameKeyGenerator,
        &ScriptTemplateKeys,
    );
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// `ScriptList::ParseScriptsDataChunk`, the `PlayerScriptsList` handler:
/// starts a new set of lists and reads them.
pub fn parse_scripts_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    file.register_parser(b"ScriptList", &info.label, parse_script_list_chunk::<U>);
    *user.script_parts().0 = ScriptReadInfo::default();
    file.parse(user)
}

/// `ParseScriptListDataChunk`: a 17th list fails the parse.
fn parse_script_list_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    let lists = &mut user.script_parts().0.lists;
    if lists.len() >= MAX_PLAYER_COUNT {
        return Ok(false);
    }
    lists.push(ScriptList::default());
    file.register_parser(b"Script", &info.label, parse_script_in_list_chunk::<U>);
    file.register_parser(b"ScriptGroup", &info.label, parse_group_chunk::<U>);
    file.parse(user)
}

fn last_list(read: &mut ScriptReadInfo) -> io::Result<&mut ScriptList> {
    read.lists
        .last_mut()
        .ok_or_else(|| invalid("script list content outside a list".into()))
}

/// `ScriptGroup::ParseGroupDataChunk`: the subroutine flag is read only by
/// version 2 exactly.
fn parse_group_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    let name = file.read_ascii_string()?;
    let is_active = file.read_byte()? != 0;
    let is_subroutine = info.version == K_SCRIPT_GROUP_DATA_VERSION_2 && file.read_byte()? != 0;
    last_list(user.script_parts().0)?.groups.push(ScriptGroup {
        name,
        is_active,
        is_subroutine,
        scripts: Vec::new(),
    });
    file.register_parser(b"Script", &info.label, parse_script_in_group_chunk::<U>);
    file.parse(user)
}

/// `Script::ParseScript`: the script's fields, then its condition and
/// action chunks. `None` when that parse fails, which the callers then
/// ignore.
fn parse_script<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<Option<Script>> {
    let name = file.read_ascii_string()?;
    let comment = file.read_ascii_string()?;
    let condition_comment = file.read_ascii_string()?;
    let action_comment = file.read_ascii_string()?;
    let mut flags = [false; 6];
    for flag in &mut flags {
        *flag = file.read_byte()? != 0;
    }
    let [is_active, is_one_shot, easy, normal, hard, is_subroutine] = flags;
    let delay_evaluation_seconds = if info.version >= K_SCRIPT_DATA_VERSION_2 {
        file.read_int()?
    } else {
        0
    };
    user.script_parts().0.script = Some(Script {
        name,
        comment,
        condition_comment,
        action_comment,
        is_active,
        is_one_shot,
        easy,
        normal,
        hard,
        is_subroutine,
        delay_evaluation_seconds,
        or_conditions: Vec::new(),
        actions: Vec::new(),
        false_actions: Vec::new(),
    });
    file.register_parser(b"OrCondition", b"Script", parse_or_condition_chunk::<U>);
    file.register_parser(b"ScriptAction", b"Script", parse_action_chunk::<U>);
    file.register_parser(
        b"ScriptActionFalse",
        b"Script",
        parse_action_false_chunk::<U>,
    );
    let parsed = file.parse(user)?;
    let script = user.script_parts().0.script.take();
    Ok(script.filter(|_| parsed))
}

fn parse_script_in_list_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    if let Some(script) = parse_script(file, info, user)? {
        last_list(user.script_parts().0)?.scripts.push(script);
    }
    Ok(true)
}

fn parse_script_in_group_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    if let Some(script) = parse_script(file, info, user)? {
        let group = last_list(user.script_parts().0)?.groups.last_mut();
        group
            .ok_or_else(|| invalid("group script outside a group".into()))?
            .scripts
            .push(script);
    }
    Ok(true)
}

fn current_script(read: &mut ScriptReadInfo) -> io::Result<&mut Script> {
    read.script
        .as_mut()
        .ok_or_else(|| invalid("script content outside a script".into()))
}

/// `OrCondition::ParseOrConditionDataChunk`.
fn parse_or_condition_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    current_script(user.script_parts().0)?
        .or_conditions
        .push(Vec::new());
    file.register_parser(b"Condition", &info.label, parse_condition_chunk::<U>);
    file.parse(user)
}

fn parse_condition_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    let (read, name_keys, keys) = user.script_parts();
    let condition = parse_condition(file, info, name_keys, keys)?;
    current_script(read)?
        .or_conditions
        .last_mut()
        .ok_or_else(|| invalid("condition outside an or-condition".into()))?
        .push(condition);
    Ok(true)
}

/// `getConditionTemplate` and `getActionTemplate`: an out-of-range type
/// takes template 0.
fn template_index(kind: i32, len: usize) -> usize {
    usize::try_from(kind).ok().filter(|&i| i < len).unwrap_or(0)
}

/// From version 4, the name read must match the type's template, or the
/// type is rematched by name; failing that it becomes `CONDITION_FALSE`,
/// and the template checked below is the last one searched.
fn rematch(
    kind: &mut i32,
    template: &mut usize,
    key: NameKey,
    keys: &[NameKey],
    invalid_kind: i32,
) {
    if keys[*template] == key {
        return;
    }
    match keys.iter().position(|&k| k == key) {
        Some(i) => {
            *kind = i as i32;
            *template = i;
        }
        None => {
            *kind = invalid_kind;
            *template = keys.len() - 1;
        }
    }
}

/// Reads `count` parameters; more than [`MAX_PARMS`] overrun the
/// original's array.
fn read_parameters<U>(file: &mut ChunkInput<'_, U>, count: i32) -> io::Result<Vec<Parameter>> {
    if count > MAX_PARMS {
        return Err(invalid(format!("{count} script parameters")));
    }
    (0..count).map(|_| read_parameter(file)).collect()
}

/// `Condition::ParseConditionDataChunk`.
pub fn parse_condition<U>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    name_keys: &mut NameKeyGenerator,
    keys: &ScriptTemplateKeys,
) -> io::Result<Condition> {
    let mut kind = file.read_int()?;
    let mut template = template_index(kind, CONDITION_TEMPLATES.len());
    if info.version >= K_SCRIPT_CONDITION_VERSION_4 {
        let key = file.read_name_key(name_keys)?;
        let invalid_kind = condition::CONDITION_FALSE;
        rematch(
            &mut kind,
            &mut template,
            key,
            &keys.conditions,
            invalid_kind,
        );
    }
    let mut count = file.read_int()?;
    let mut parameters = read_parameters(file, count)?;
    const PARAMETER_CHANGES_VER2: [i32; 7] = [
        condition::TEAM_INSIDE_AREA_PARTIALLY,
        condition::TEAM_INSIDE_AREA_ENTIRELY,
        condition::TEAM_OUTSIDE_AREA_ENTIRELY,
        condition::TEAM_ENTERED_AREA_PARTIALLY,
        condition::TEAM_ENTERED_AREA_ENTIRELY,
        condition::TEAM_EXITED_AREA_ENTIRELY,
        condition::TEAM_EXITED_AREA_PARTIALLY,
    ];
    if info.version < K_SCRIPT_CONDITION_VERSION_2 && PARAMETER_CHANGES_VER2.contains(&kind) {
        // The surfaces parameter goes after those read and the count
        // becomes 3, leaving a gap (a null parameter) after fewer than 2
        // and hiding it after more.
        if !(2..MAX_PARMS).contains(&count) {
            return Err(invalid(format!(
                "version 1 area condition with {count} parameters"
            )));
        }
        parameters.push(Parameter::new(parameter::SURFACES_ALLOWED, 3));
        parameters.truncate(3);
        count = 3;
    }
    if kind == condition::SKIRMISH_SPECIAL_POWER_READY && count == 1 {
        let mut side = Parameter::new(parameter::SIDE, 0);
        side.string = THIS_PLAYER.to_vec();
        parameters.insert(0, side);
        count = 2;
    }
    if CONDITION_TEMPLATES[template].1.len() as i32 != count {
        kind = condition::CONDITION_FALSE;
        parameters.clear();
    }
    Ok(Condition {
        condition_type: kind,
        parameters,
    })
}

fn parse_action_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    let (read, name_keys, keys) = user.script_parts();
    let action = parse_action(file, info, name_keys, keys)?;
    current_script(read)?.actions.push(action);
    Ok(true)
}

fn parse_action_false_chunk<U: ScriptUserData>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    user: &mut U,
) -> io::Result<bool> {
    let (read, name_keys, keys) = user.script_parts();
    let action = parse_action(file, info, name_keys, keys)?;
    current_script(read)?.false_actions.push(action);
    Ok(true)
}

/// `ScriptAction::ParseAction`.
pub fn parse_action<U>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    name_keys: &mut NameKeyGenerator,
    keys: &ScriptTemplateKeys,
) -> io::Result<ScriptAction> {
    let mut kind = file.read_int()?;
    let mut template = template_index(kind, ACTION_TEMPLATES.len());
    if info.version >= K_SCRIPT_ACTION_VERSION_2 {
        let key = file.read_name_key(name_keys)?;
        rematch(&mut kind, &mut template, key, &keys.actions, action::NO_OP);
    }
    let count = file.read_int()?;
    let mut parameters = read_parameters(file, count)?;
    // Fills in parameters added since, when `from` were read.
    let pad = |parameters: &mut Vec<Parameter>, from: i32, added: &[(i32, i32)]| {
        if count == from {
            parameters.extend(added.iter().map(|&(kind, int)| Parameter::new(kind, int)));
        }
    };
    let (real, boolean) = (parameter::REAL, parameter::BOOLEAN);
    match kind {
        action::SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST if count == 1 => {
            let mut side = Parameter::new(parameter::SIDE, 0);
            side.string = THIS_PLAYER.to_vec();
            parameters.insert(0, side);
        }
        action::TEAM_FOLLOW_WAYPOINTS => pad(&mut parameters, 2, &[(boolean, 1)]),
        action::SKIRMISH_BUILD_BASE_DEFENSE_FRONT if count == 1 => {
            // The template checked stays the front's.
            if parameters[0].int != 0 {
                kind = action::SKIRMISH_BUILD_BASE_DEFENSE_FLANK;
            }
            parameters.clear();
        }
        action::NAMED_SET_ATTITUDE | action::TEAM_SET_ATTITUDE
            if count >= 2 && parameters[1].parameter_type == parameter::INT =>
        {
            parameters[1] = Parameter::new(parameter::AI_MOOD, parameters[1].int);
        }
        action::MAP_REVEAL_AT_WAYPOINT | action::MAP_SHROUD_AT_WAYPOINT => {
            pad(&mut parameters, 2, &[(parameter::SIDE, 0)])
        }
        action::MAP_REVEAL_ALL
        | action::MAP_REVEAL_ALL_PERM
        | action::MAP_REVEAL_ALL_UNDO_PERM
        | action::MAP_SHROUD_ALL => pad(&mut parameters, 0, &[(parameter::SIDE, 0)]),
        // With another count it falls into the camera cases, which then
        // change nothing.
        action::SPEECH_PLAY => pad(&mut parameters, 1, &[(boolean, 1)]),
        action::CAMERA_MOD_SET_FINAL_ZOOM | action::CAMERA_MOD_SET_FINAL_PITCH => {
            let percent = parameter::PERCENT;
            pad(&mut parameters, 1, &[(percent, 0), (percent, 0)])
        }
        action::MOVE_CAMERA_TO
        | action::MOVE_CAMERA_ALONG_WAYPOINT_PATH
        | action::CAMERA_LOOK_TOWARD_OBJECT => pad(&mut parameters, 3, &[(real, 0), (real, 0)]),
        action::RESET_CAMERA
        | action::ZOOM_CAMERA
        | action::PITCH_CAMERA
        | action::ROTATE_CAMERA => pad(&mut parameters, 2, &[(real, 0), (real, 0)]),
        action::CAMERA_LOOK_TOWARD_WAYPOINT => {
            pad(&mut parameters, 2, &[(real, 0), (real, 0), (boolean, 0)]);
            pad(&mut parameters, 4, &[(boolean, 0)]);
        }
        _ => {}
    }
    let count = if count < 0 {
        count
    } else {
        parameters.len() as i32
    };
    if ACTION_TEMPLATES[template].1.len() as i32 != count {
        kind = action::NO_OP;
        parameters.clear();
    }
    Ok(ScriptAction {
        action_type: kind,
        parameters,
    })
}
