// Based on EA's RankInfo.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Rank` blocks: general's ranks, their thresholds and granted sciences.
use crate::science::{parse_science_vector, ScienceStore, ScienceType};
use crate::{parse_label, require_overwrite, Label};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::ini::{scan_int, Ini, IniErrorKind, IniResult, SEPS};

/// `RankInfo`. The original leaves unset numbers uninitialized; here they
/// are zero. Stock data sets every field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RankInfo {
    pub name: Option<Label>,
    pub skill_points_needed: i32,
    pub sciences_granted: Vec<ScienceType>,
    /// An `Int` filled by `parseUnsignedInt`.
    pub science_purchase_points_granted: i32,
}

/// `RankInfoStore`: rank `n` is at index `n - 1`.
#[derive(Debug, Default)]
pub struct RankStore {
    pub ranks: Vec<RankInfo>,
}

struct Parse<'s> {
    info: RankInfo,
    sciences: &'s ScienceStore,
    name_keys: &'s mut NameKeyGenerator,
}

fn name(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.name = Some(parse_label(ini)?);
    Ok(())
}

fn skill_points(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.skill_points_needed = ini.parse_int()?;
    Ok(())
}

fn sciences_granted(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.sciences_granted = parse_science_vector(ini, parse.sciences, parse.name_keys)?;
    Ok(())
}

fn purchase_points(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse.info.science_purchase_points_granted = ini.parse_unsigned_int()? as i32;
    Ok(())
}

/// `RankInfoStore::friend_parseRankDefinition` for startup loading: ranks
/// must be defined in order 1, 2, 3, ...
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut RankStore,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let rank = ini.scan_token(scan_int, SEPS)?;
    require_overwrite(ini)?;
    if usize::try_from(rank).ok() != Some(store.ranks.len() + 1) {
        let detail = format!("rank {rank} after {} ranks", store.ranks.len());
        return Err(ini.error(IniErrorKind::InvalidData, detail));
    }
    let mut parse = Parse {
        info: RankInfo::default(),
        sciences,
        name_keys,
    };
    ini.init_from_ini(
        &mut parse,
        &[
            (b"RankName", name),
            (b"SkillPointsNeeded", skill_points),
            (b"SciencesGranted", sciences_granted),
            (b"SciencePurchasePointsGranted", purchase_points),
        ],
    )?;
    store.ranks.push(parse.info);
    Ok(())
}
