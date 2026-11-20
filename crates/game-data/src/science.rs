// Based on EA's Science.cpp and INI.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Science` blocks: general's promotions and the prerequisites between them.
use crate::{parse_label, Label};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{Ini, IniErrorKind, IniResult, LoadType, SEPS};

/// `ScienceType`: the name key of the science's name.
pub type ScienceType = NameKey;

/// `SCIENCE_INVALID` (-1).
pub const SCIENCE_INVALID: ScienceType = u32::MAX;

/// `ScienceInfo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScienceInfo {
    pub science: ScienceType,
    pub name: Option<Label>,
    pub description: Option<Label>,
    /// Computed after parsing: the prerequisite-free sciences this one needs.
    pub root_sciences: Vec<ScienceType>,
    pub prerequisite_sciences: Vec<ScienceType>,
    /// 0 means "cannot be purchased".
    pub purchase_point_cost: i32,
    pub grantable: bool,
}

impl Default for ScienceInfo {
    fn default() -> Self {
        Self {
            science: SCIENCE_INVALID,
            name: None,
            description: None,
            root_sciences: Vec::new(),
            prerequisite_sciences: Vec::new(),
            purchase_point_cost: 0,
            grantable: true,
        }
    }
}

/// `ScienceStore`, in definition order.
#[derive(Debug, Default)]
pub struct ScienceStore {
    pub sciences: Vec<ScienceInfo>,
}

impl ScienceStore {
    /// `findScienceInfo`.
    pub fn find(&self, science: ScienceType) -> Option<&ScienceInfo> {
        self.sciences.iter().find(|info| info.science == science)
    }

    /// `ScienceInfo::addRootSciences`, appending without duplicates.
    fn add_root_sciences(&self, info: &ScienceInfo, roots: &mut Vec<ScienceType>) {
        if info.prerequisite_sciences.is_empty() {
            if !roots.contains(&info.science) {
                roots.push(info.science);
            }
            return;
        }
        for prerequisite in &info.prerequisite_sciences {
            if let Some(found) = self.find(*prerequisite) {
                self.add_root_sciences(found, roots);
            }
        }
    }
}

/// `ScienceStore::friend_lookupScience`: the name is keyed (allocating a key
/// if new) before checking that a science of that name exists.
pub fn scan_science(
    ini: &Ini<'_>,
    token: &[u8],
    store: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<ScienceType> {
    let science = name_keys.name_to_key(token);
    match store.find(science) {
        Some(_) => Ok(science),
        None => {
            let detail = format!("unknown science {}", String::from_utf8_lossy(token));
            Err(ini.error(IniErrorKind::InvalidData, detail))
        }
    }
}

/// `INI::parseScienceVector`: names to the end of the line; `None` (any
/// case) clears the list and stops.
pub fn parse_science_vector(
    ini: &mut Ini<'_>,
    store: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<Vec<ScienceType>> {
    let mut sciences = Vec::new();
    while let Some(token) = ini.token_or_none(SEPS) {
        if token.eq_ignore_ascii_case(b"None") {
            return Ok(Vec::new());
        }
        let token = token.to_vec();
        sciences.push(scan_science(ini, &token, store, name_keys)?);
    }
    Ok(sciences)
}

struct Parse<'s> {
    info: ScienceInfo,
    store: &'s ScienceStore,
    name_keys: &'s mut NameKeyGenerator,
}

fn prerequisites(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.prerequisite_sciences = parse_science_vector(ini, parse.store, parse.name_keys)?;
    Ok(())
}

fn cost(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.purchase_point_cost = ini.parse_int()?;
    Ok(())
}

fn grantable(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.grantable = ini.parse_bool()?;
    Ok(())
}

fn display_name(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.name = Some(parse_label(ini)?);
    Ok(())
}

fn description(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.description = Some(parse_label(ini)?);
    Ok(())
}

/// `ScienceStore::friend_parseScienceDefinition`
/// (`reference/ea-Science.cpp:162-233`). The original adds a new science to
/// the store before reading its fields, still marked invalid; no lookup
/// can match it then, so adding it after is equivalent. At startup,
/// defining a science twice is `INI_INVALID_DATA`.
///
/// A map's `INI_LOAD_CREATE_OVERRIDES` adds a science it does not know
/// as at startup. One it knows gets an override that starts as a copy of
/// the final override, root sciences included, which every lookup then
/// reads (`getFinalOverride`); the port's stores are loaded afresh for
/// each game, so the stored science takes the override's values in place.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let science = name_keys.name_to_key(&name);
    let existing = store
        .sciences
        .iter()
        .position(|info| info.science == science);
    let info = match (ini.load_type(), existing) {
        (LoadType::CreateOverrides, Some(index)) => store.sciences[index].clone(),
        (_, None) => ScienceInfo::default(),
        (_, Some(_)) => {
            let detail = format!("duplicate science {}", String::from_utf8_lossy(&name));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        }
    };
    let mut parse = Parse {
        info,
        store,
        name_keys,
    };
    ini.init_from_ini(
        &mut parse,
        &[
            (b"PrerequisiteSciences", prerequisites),
            (b"SciencePurchasePointCost", cost),
            (b"IsGrantable", grantable),
            (b"DisplayName", display_name),
            (b"Description", description),
        ],
    )?;
    let mut info = parse.info;
    info.science = science;
    let mut roots = std::mem::take(&mut info.root_sciences);
    store.add_root_sciences(&info, &mut roots);
    info.root_sciences = roots;
    match existing.filter(|_| ini.load_type() == LoadType::CreateOverrides) {
        Some(index) => store.sciences[index] = info,
        None => store.sciences.push(info),
    }
    Ok(())
}
