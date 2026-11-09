// Based on EA's AI.cpp and .h, INIAiData.cpp and SidesList.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TAiData`: the AI tuning values, per-side skirmish settings and skirmish
//! build lists read from the `AIData` block.
use crate::fields::{
    parse_angle_real, parse_coord2d, parse_duration_unsigned_int, Coord2D, Coord3D,
    LOGICFRAMES_PER_SECOND,
};
use crate::science::{scan_science, ScienceStore, ScienceType};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, LoadType};

/// `MAX_AI_UPGRADES`: the sciences a skill set holds.
pub const MAX_AI_UPGRADES: usize = 20;

/// `TSkillSet`: the sciences a skirmish AI buys, in order. Its memory pool
/// zeroes a new side's skill sets, so they start empty.
pub type SkillSet = Vec<ScienceType>;

/// `AISideInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct AiSideInfo {
    pub side: Vec<u8>,
    /// Resource gatherers for each difficulty.
    pub easy: i32,
    pub normal: i32,
    pub hard: i32,
    /// `SkillSet1` to `SkillSet5`.
    pub skill_sets: [SkillSet; 5],
    pub base_defense_structure1: Vec<u8>,
}

impl Default for AiSideInfo {
    fn default() -> Self {
        Self {
            side: Vec::new(),
            easy: 0,
            normal: 1,
            hard: 2,
            skill_sets: Default::default(),
            base_defense_structure1: Vec::new(),
        }
    }
}

/// The `BuildListInfo` fields a `Structure` block reads; the rest are game
/// state.
#[derive(Debug, Clone, PartialEq)]
pub struct BuildListInfo {
    /// `Name`.
    pub building_name: Vec<u8>,
    pub template_name: Vec<u8>,
    /// `Location` reads only `X` and `Y`; `Z` stays zero.
    pub location: Coord3D,
    pub rally_point_offset: Coord2D,
    /// Radians.
    pub angle: f32,
    pub is_initially_built: bool,
    /// `Rebuilds`: read as a signed int into an unsigned field.
    pub num_rebuilds: u32,
    pub automatically_build: bool,
}

impl Default for BuildListInfo {
    fn default() -> Self {
        Self {
            building_name: Vec::new(),
            template_name: Vec::new(),
            location: Coord3D::default(),
            rally_point_offset: Coord2D::default(),
            angle: 0.0,
            is_initially_built: false,
            num_rebuilds: 0,
            automatically_build: true,
        }
    }
}

/// `AISideBuildList`: a faction's skirmish build list, in file order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiSideBuildList {
    pub side: Vec<u8>,
    pub build_list: Vec<BuildListInfo>,
}

/// `TAiData`. The original links each new side info and build list at the
/// head of its list; these keep creation order, so the lists are their
/// reverse. Sides are unique in both.
#[derive(Debug, Clone, PartialEq)]
pub struct AiData {
    /// Seconds, as written.
    pub structure_seconds: f32,
    pub team_seconds: f32,
    pub resources_wealthy: i32,
    pub resources_poor: i32,
    /// Frames.
    pub force_idle_frames_count: u32,
    pub structures_wealthy_mod: f32,
    pub team_wealthy_mod: f32,
    pub structures_poor_mod: f32,
    pub team_poor_mod: f32,
    pub team_resources_to_build: f32,
    pub guard_inner_modifier_ai: f32,
    pub guard_outer_modifier_ai: f32,
    pub guard_inner_modifier_human: f32,
    pub guard_outer_modifier_human: f32,
    /// Frames.
    pub guard_chase_unit_frames: u32,
    pub guard_enemy_scan_rate: u32,
    pub guard_enemy_return_scan_rate: u32,
    pub wall_height: f32,
    pub alert_range_modifier: f32,
    pub aggressive_range_modifier: f32,
    pub attack_priority_distance_modifier: f32,
    pub skirmish_group_fudge_value: f32,
    pub max_recruit_distance: f32,
    pub skirmish_base_defense_extra_distance: f32,
    pub repulsed_distance: f32,
    pub enable_repulsors: bool,
    pub force_skirmish_ai: bool,
    pub rotate_skirmish_bases: bool,
    pub attack_uses_line_of_sight: bool,
    pub attack_ignore_insignificant_buildings: bool,
    pub min_infantry_for_group: i32,
    pub min_vehicles_for_group: i32,
    pub min_distance_for_group: f32,
    pub distance_requires_group: f32,
    pub min_clump_density: f32,
    pub infantry_pathfind_diameter: i32,
    pub vehicle_pathfind_diameter: i32,
    pub rebuild_delay_seconds: i32,
    pub supply_center_safe_radius: f32,
    pub ai_dozer_bored_radius_modifier: f32,
    pub ai_crushes_infantry: bool,
    pub max_retaliate_distance: f32,
    pub retaliate_friends_radius: f32,
    pub side_info: Vec<AiSideInfo>,
    pub side_build_lists: Vec<AiSideBuildList>,
}

impl Default for AiData {
    fn default() -> Self {
        Self {
            structure_seconds: 0.0,
            team_seconds: 0.0,
            resources_wealthy: 0,
            resources_poor: 0,
            force_idle_frames_count: 1,
            structures_wealthy_mod: 0.0,
            team_wealthy_mod: 0.0,
            structures_poor_mod: 0.0,
            team_poor_mod: 0.0,
            team_resources_to_build: 0.0,
            guard_inner_modifier_ai: 0.0,
            guard_outer_modifier_ai: 0.0,
            guard_inner_modifier_human: 0.0,
            guard_outer_modifier_human: 0.0,
            guard_chase_unit_frames: 0,
            guard_enemy_scan_rate: LOGICFRAMES_PER_SECOND / 2,
            guard_enemy_return_scan_rate: LOGICFRAMES_PER_SECOND,
            wall_height: 0.0,
            alert_range_modifier: 0.0,
            aggressive_range_modifier: 0.0,
            attack_priority_distance_modifier: 0.0,
            skirmish_group_fudge_value: 0.0,
            max_recruit_distance: 0.0,
            skirmish_base_defense_extra_distance: 0.0,
            repulsed_distance: 0.0,
            enable_repulsors: false,
            force_skirmish_ai: false,
            rotate_skirmish_bases: false,
            attack_uses_line_of_sight: true,
            attack_ignore_insignificant_buildings: false,
            min_infantry_for_group: 3,
            min_vehicles_for_group: 4,
            min_distance_for_group: 100.0,
            distance_requires_group: 0.0,
            min_clump_density: 0.5,
            infantry_pathfind_diameter: 6,
            vehicle_pathfind_diameter: 6,
            rebuild_delay_seconds: 10,
            supply_center_safe_radius: 250.0,
            ai_dozer_bored_radius_modifier: 2.0,
            ai_crushes_infantry: true,
            max_retaliate_distance: 210.0,
            retaliate_friends_radius: 120.0,
            side_info: Vec::new(),
            side_build_lists: Vec::new(),
        }
    }
}

impl AiData {
    /// The side info for a side, matched with case.
    pub fn side_info(&self, side: &[u8]) -> Option<&AiSideInfo> {
        self.side_info.iter().find(|info| info.side == side)
    }

    /// The skirmish build list for a side, matched with case.
    pub fn build_list(&self, side: &[u8]) -> Option<&AiSideBuildList> {
        self.side_build_lists.iter().find(|list| list.side == side)
    }

    /// `TAiData::addFactionBuildList`: a side already listed takes the new
    /// list in its place; otherwise the list is added.
    fn add_faction_build_list(&mut self, build: AiSideBuildList) {
        match self
            .side_build_lists
            .iter_mut()
            .find(|list| list.side == build.side)
        {
            Some(list) => list.build_list = build.build_list,
            None => self.side_build_lists.push(build),
        }
    }
}

struct Parse<'s, T> {
    target: &'s mut T,
    sciences: &'s ScienceStore,
    name_keys: &'s mut NameKeyGenerator,
}

type P<'s> = Parse<'s, AiData>;
type SideP<'s> = Parse<'s, AiSideInfo>;
type SkillP<'s> = Parse<'s, SkillSet>;

field!(
    structure_seconds,
    P<'_>,
    target.structure_seconds,
    Ini::parse_real
);
field!(team_seconds, P<'_>, target.team_seconds, Ini::parse_real);
field!(wealthy, P<'_>, target.resources_wealthy, Ini::parse_int);
field!(poor, P<'_>, target.resources_poor, Ini::parse_int);
field!(
    force_idle,
    P<'_>,
    target.force_idle_frames_count,
    parse_duration_unsigned_int
);
field!(
    structures_wealthy_rate,
    P<'_>,
    target.structures_wealthy_mod,
    Ini::parse_real
);
field!(
    teams_wealthy_rate,
    P<'_>,
    target.team_wealthy_mod,
    Ini::parse_real
);
field!(
    structures_poor_rate,
    P<'_>,
    target.structures_poor_mod,
    Ini::parse_real
);
field!(
    teams_poor_rate,
    P<'_>,
    target.team_poor_mod,
    Ini::parse_real
);
field!(
    team_resources_to_start,
    P<'_>,
    target.team_resources_to_build,
    Ini::parse_real
);
field!(
    guard_inner_ai,
    P<'_>,
    target.guard_inner_modifier_ai,
    Ini::parse_real
);
field!(
    guard_outer_ai,
    P<'_>,
    target.guard_outer_modifier_ai,
    Ini::parse_real
);
field!(
    guard_inner_human,
    P<'_>,
    target.guard_inner_modifier_human,
    Ini::parse_real
);
field!(
    guard_outer_human,
    P<'_>,
    target.guard_outer_modifier_human,
    Ini::parse_real
);
field!(
    guard_chase,
    P<'_>,
    target.guard_chase_unit_frames,
    parse_duration_unsigned_int
);
field!(
    guard_scan,
    P<'_>,
    target.guard_enemy_scan_rate,
    parse_duration_unsigned_int
);
field!(
    guard_return_scan,
    P<'_>,
    target.guard_enemy_return_scan_rate,
    parse_duration_unsigned_int
);
field!(
    fudge,
    P<'_>,
    target.skirmish_group_fudge_value,
    Ini::parse_real
);
field!(repulsed, P<'_>, target.repulsed_distance, Ini::parse_real);
field!(repulsors, P<'_>, target.enable_repulsors, Ini::parse_bool);
field!(alert, P<'_>, target.alert_range_modifier, Ini::parse_real);
field!(
    aggressive,
    P<'_>,
    target.aggressive_range_modifier,
    Ini::parse_real
);
field!(
    force_skirmish,
    P<'_>,
    target.force_skirmish_ai,
    Ini::parse_bool
);
field!(
    rotate_bases,
    P<'_>,
    target.rotate_skirmish_bases,
    Ini::parse_bool
);
field!(
    line_of_sight,
    P<'_>,
    target.attack_uses_line_of_sight,
    Ini::parse_bool
);
field!(
    ignore_insignificant,
    P<'_>,
    target.attack_ignore_insignificant_buildings,
    Ini::parse_bool
);
field!(
    priority_distance,
    P<'_>,
    target.attack_priority_distance_modifier,
    Ini::parse_real
);
field!(recruit, P<'_>, target.max_recruit_distance, Ini::parse_real);
field!(
    base_defense_distance,
    P<'_>,
    target.skirmish_base_defense_extra_distance,
    Ini::parse_real
);
field!(wall_height, P<'_>, target.wall_height, Ini::parse_real);
field!(
    min_infantry,
    P<'_>,
    target.min_infantry_for_group,
    Ini::parse_int
);
field!(
    min_vehicles,
    P<'_>,
    target.min_vehicles_for_group,
    Ini::parse_int
);
field!(
    min_distance,
    P<'_>,
    target.min_distance_for_group,
    Ini::parse_real
);
field!(
    distance_requires,
    P<'_>,
    target.distance_requires_group,
    Ini::parse_real
);
field!(clump, P<'_>, target.min_clump_density, Ini::parse_real);
field!(
    infantry_diameter,
    P<'_>,
    target.infantry_pathfind_diameter,
    Ini::parse_int
);
field!(
    vehicle_diameter,
    P<'_>,
    target.vehicle_pathfind_diameter,
    Ini::parse_int
);
field!(
    rebuild_delay,
    P<'_>,
    target.rebuild_delay_seconds,
    Ini::parse_int
);
field!(
    supply_safe,
    P<'_>,
    target.supply_center_safe_radius,
    Ini::parse_real
);
field!(
    dozer_bored,
    P<'_>,
    target.ai_dozer_bored_radius_modifier,
    Ini::parse_real
);
field!(crushes, P<'_>, target.ai_crushes_infantry, Ini::parse_bool);
field!(
    max_retaliation,
    P<'_>,
    target.max_retaliate_distance,
    Ini::parse_real
);
field!(
    retaliation_friends,
    P<'_>,
    target.retaliate_friends_radius,
    Ini::parse_real
);

field!(gatherers_easy, SideP<'_>, target.easy, Ini::parse_int);
field!(gatherers_normal, SideP<'_>, target.normal, Ini::parse_int);
field!(gatherers_hard, SideP<'_>, target.hard, Ini::parse_int);
field!(
    base_defense,
    SideP<'_>,
    target.base_defense_structure1,
    |ini: &mut Ini<'_>| Ok(ini.ascii_string())
);

/// `AI::parseScience`. A full skill set ignores the line; a science that
/// cannot be purchased is keyed and checked but not kept (the original
/// crashes there in debug builds only).
fn science(ini: &mut Ini<'_>, parse: &mut SkillP<'_>) -> IniResult<()> {
    if parse.target.len() >= MAX_AI_UPGRADES {
        return Ok(());
    }
    let token = ini.owned_token()?;
    let science = scan_science(ini, &token, parse.sciences, parse.name_keys)?;
    let purchasable = parse
        .sciences
        .find(science)
        .is_some_and(|info| info.purchase_point_cost != 0);
    if purchasable {
        parse.target.push(science);
    }
    Ok(())
}

/// `AI::parseSkillSet`: the set is emptied, then read as a block.
fn skill_set(ini: &mut Ini<'_>, parse: &mut SideP<'_>, index: usize) -> IniResult<()> {
    let set = &mut parse.target.skill_sets[index];
    set.clear();
    let mut skills = Parse {
        target: set,
        sciences: parse.sciences,
        name_keys: parse.name_keys,
    };
    let fields: &[(&[u8], FieldParser<SkillP<'_>>)] = &[(b"Science", science)];
    ini.init_from_ini(&mut skills, fields)
}

fn skill_set1(ini: &mut Ini<'_>, parse: &mut SideP<'_>) -> IniResult<()> {
    skill_set(ini, parse, 0)
}

fn skill_set2(ini: &mut Ini<'_>, parse: &mut SideP<'_>) -> IniResult<()> {
    skill_set(ini, parse, 1)
}

fn skill_set3(ini: &mut Ini<'_>, parse: &mut SideP<'_>) -> IniResult<()> {
    skill_set(ini, parse, 2)
}

fn skill_set4(ini: &mut Ini<'_>, parse: &mut SideP<'_>) -> IniResult<()> {
    skill_set(ini, parse, 3)
}

fn skill_set5(ini: &mut Ini<'_>, parse: &mut SideP<'_>) -> IniResult<()> {
    skill_set(ini, parse, 4)
}

/// `AI::parseSideInfo`: a side already listed (matched with case) is read
/// again; otherwise a new one is added before its block is read.
fn side_info(ini: &mut Ini<'_>, parse: &mut P<'_>) -> IniResult<()> {
    let side = ini.owned_token()?;
    let infos = &mut parse.target.side_info;
    let index = match infos.iter().position(|info| info.side == side) {
        Some(index) => index,
        None => {
            infos.push(AiSideInfo::default());
            infos.len() - 1
        }
    };
    infos[index].side = side;
    let mut info = Parse {
        target: &mut infos[index],
        sciences: parse.sciences,
        name_keys: parse.name_keys,
    };
    let fields: &[(&[u8], FieldParser<SideP<'_>>)] = &[
        (b"ResourceGatherersEasy", gatherers_easy),
        (b"ResourceGatherersNormal", gatherers_normal),
        (b"ResourceGatherersHard", gatherers_hard),
        (b"BaseDefenseStructure1", base_defense),
        (b"SkillSet1", skill_set1),
        (b"SkillSet2", skill_set2),
        (b"SkillSet3", skill_set3),
        (b"SkillSet4", skill_set4),
        (b"SkillSet5", skill_set5),
    ];
    ini.init_from_ini(&mut info, fields)
}

field!(
    building_name,
    BuildListInfo,
    building_name,
    |ini: &mut Ini<'_>| { Ok(ini.ascii_string()) }
);
field!(rebuilds, BuildListInfo, num_rebuilds, |ini: &mut Ini<
    '_,
>| ini
    .parse_int()
    .map(|rebuilds| rebuilds as u32));
field!(angle, BuildListInfo, angle, parse_angle_real);
field!(
    initially_built,
    BuildListInfo,
    is_initially_built,
    Ini::parse_bool
);
field!(
    rally_point,
    BuildListInfo,
    rally_point_offset,
    parse_coord2d
);
field!(
    automatically_build,
    BuildListInfo,
    automatically_build,
    Ini::parse_bool
);

fn location(ini: &mut Ini<'_>, info: &mut BuildListInfo) -> IniResult<()> {
    let Coord2D { x, y } = parse_coord2d(ini)?;
    (info.location.x, info.location.y) = (x, y);
    Ok(())
}

/// `BuildListInfo::parseStructure`: the structure joins the list once its
/// block is read.
fn structure(ini: &mut Ini<'_>, build: &mut AiSideBuildList) -> IniResult<()> {
    let mut info = BuildListInfo {
        template_name: ini.owned_token()?,
        ..BuildListInfo::default()
    };
    let fields: &[(&[u8], FieldParser<BuildListInfo>)] = &[
        (b"Name", building_name),
        (b"Location", location),
        (b"Rebuilds", rebuilds),
        (b"Angle", angle),
        (b"InitiallyBuilt", initially_built),
        (b"RallyPointOffset", rally_point),
        (b"AutomaticallyBuild", automatically_build),
    ];
    ini.init_from_ini(&mut info, fields)?;
    build.build_list.push(info);
    Ok(())
}

/// `AI::parseSkirmishBuildList`: the list is stored once its block is read,
/// so a failed list is dropped.
fn skirmish_build_list(ini: &mut Ini<'_>, parse: &mut P<'_>) -> IniResult<()> {
    let mut build = AiSideBuildList {
        side: ini.owned_token()?,
        build_list: Vec::new(),
    };
    let fields: &[(&[u8], FieldParser<AiSideBuildList>)] = &[(b"Structure", structure)];
    ini.init_from_ini(&mut build, fields)?;
    parse.target.add_faction_build_list(build);
    Ok(())
}

/// `AI::parseAiDataDefinition`: the block has no name and reads into the
/// one `TAiData`. This is the `INI_LOAD_OVERWRITE` path; an
/// `INI_LOAD_CREATE_OVERRIDES` block goes through
/// [`parse_override_definition`], which `AI::newOverride` models as a copy
/// linked ahead of the current head.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    data: &mut AiData,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    if ini.load_type() == LoadType::CreateOverrides {
        return Err(ini.error(IniErrorKind::NotPorted, "AI data overrides"));
    }
    parse_fields(ini, data, sciences, name_keys)
}

/// `AI::newOverride` followed by `AI::parseAiDataDefinition`'s block parse
/// for `INI_LOAD_CREATE_OVERRIDES`: the new link is a copy of the current
/// head (its side info and build lists included), parsed over, and the
/// caller links it ahead of `previous_head`, as `m_aiData->m_next = cur`
/// does (`reference/ea-AI.cpp:383-410`). The block's own values override
/// the copied ones; fields it omits keep the copied value.
pub fn parse_override_definition(
    ini: &mut Ini<'_>,
    previous_head: &AiData,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<AiData> {
    let mut head = previous_head.clone();
    parse_fields(ini, &mut head, sciences, name_keys)?;
    Ok(head)
}

fn parse_fields(
    ini: &mut Ini<'_>,
    data: &mut AiData,
    sciences: &ScienceStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let mut parse = Parse {
        target: data,
        sciences,
        name_keys,
    };
    let fields: &[(&[u8], FieldParser<P<'_>>)] = &[
        (b"StructureSeconds", structure_seconds),
        (b"TeamSeconds", team_seconds),
        (b"Wealthy", wealthy),
        (b"Poor", poor),
        (b"ForceIdleMSEC", force_idle),
        (b"StructuresWealthyRate", structures_wealthy_rate),
        (b"TeamsWealthyRate", teams_wealthy_rate),
        (b"StructuresPoorRate", structures_poor_rate),
        (b"TeamsPoorRate", teams_poor_rate),
        (b"TeamResourcesToStart", team_resources_to_start),
        (b"GuardInnerModifierAI", guard_inner_ai),
        (b"GuardOuterModifierAI", guard_outer_ai),
        (b"GuardInnerModifierHuman", guard_inner_human),
        (b"GuardOuterModifierHuman", guard_outer_human),
        (b"GuardChaseUnitsDuration", guard_chase),
        (b"GuardEnemyScanRate", guard_scan),
        (b"GuardEnemyReturnScanRate", guard_return_scan),
        (b"SkirmishGroupFudgeDistance", fudge),
        (b"RepulsedDistance", repulsed),
        (b"EnableRepulsors", repulsors),
        (b"AlertRangeModifier", alert),
        (b"AggressiveRangeModifier", aggressive),
        (b"ForceSkirmishAI", force_skirmish),
        (b"RotateSkirmishBases", rotate_bases),
        (b"AttackUsesLineOfSight", line_of_sight),
        (b"AttackIgnoreInsignificantBuildings", ignore_insignificant),
        (b"AttackPriorityDistanceModifier", priority_distance),
        (b"MaxRecruitRadius", recruit),
        (b"SkirmishBaseDefenseExtraDistance", base_defense_distance),
        (b"WallHeight", wall_height),
        (b"SideInfo", side_info),
        (b"SkirmishBuildList", skirmish_build_list),
        (b"MinInfantryForGroup", min_infantry),
        (b"MinVehiclesForGroup", min_vehicles),
        (b"MinDistanceForGroup", min_distance),
        (b"DistanceRequiresGroup", distance_requires),
        (b"MinClumpDensity", clump),
        (b"InfantryPathfindDiameter", infantry_diameter),
        (b"VehiclePathfindDiameter", vehicle_diameter),
        (b"RebuildDelayTimeSeconds", rebuild_delay),
        (b"SupplyCenterSafeRadius", supply_safe),
        (b"AIDozerBoredRadiusModifier", dozer_bored),
        (b"AICrushesInfantry", crushes),
        (b"MaxRetaliationDistance", max_retaliation),
        (b"RetaliationFriendsRadius", retaliation_friends),
    ];
    ini.init_from_ini(&mut parse, fields)
}
