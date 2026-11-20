// Based on EA's Team.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TeamFactory`, `TeamPrototype`, `TeamTemplateInfo` and `Team` as a new
//! game creates them from the map's teams. Objects, AI state and script
//! execution are not ported yet.
//!
//! [`TeamFactory::xfer`] is the `CHUNK_TeamFactory` snapshot
//! (`reference/community-Team.cpp:432-542`). Prototypes are written in the
//! factory map's `NameKeyType` order, not the creation order of
//! [`TeamFactory::prototypes`], so a duplicate name that the map rejects is
//! not written (`reference/ea-Team.cpp:255-269`). Team instances are kept
//! newest first, as the port's `Vec`s already are. `TeamRelationMap` and
//! `PlayerRelationMap` are `std::hash_map`s in retail, whose save iteration
//! order is unspecified; this port writes their entries in ascending key
//! order, so a retail save's bytes are not guaranteed to match, while the
//! loader accepts any order.
//!
//! Member object IDs and the current waypoint ID are resolved on load:
//! [`TeamFactory::xfer`] returns the pending member IDs and
//! [`TeamFactory::load_post_process`] turns them into object indexes after
//! every object has loaded, as `Team::loadPostProcess` does
//! (`reference/community-Team.cpp:2703-2745`). `m_enteredOrExited` and the
//! 16 `m_shouldAttemptGenericScript` bytes live on [`ObjectList`] in the
//! port, so the snapshot transfers them through the list instead of
//! duplicating the state on [`Team`].
pub mod player_crc;

use crate::dict::{ascii, boolean, int, real};
use crate::object::ObjectList;
use oxide_hour_core::dict::Dict;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_core::xfer::{Xfer, XferMode, XferVersion};
use oxide_hour_map::terrain_logic::Waypoint;
use std::collections::BTreeMap;
use std::io;

/// `TeamID`; 0 is `TEAM_ID_INVALID`.
pub type TeamId = u32;
/// `TeamPrototypeID`; 0 is `TEAM_PROTOTYPE_ID_INVALID`.
pub type TeamPrototypeId = u32;

/// `MAX_GENERIC_SCRIPTS`.
pub const MAX_GENERIC_SCRIPTS: usize = 16;
/// `TeamTemplateInfo::MAX_UNIT_TYPES`.
pub const MAX_UNIT_TYPES: usize = 7;
/// `AI_NORMAL`, the attitude a team without `teamAggressiveness` takes.
pub const AI_NORMAL: i32 = 0;

/// `TCreateUnitsInfo`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CreateUnitsInfo {
    pub min_units: i32,
    pub max_units: i32,
    pub unit_thing_name: Vec<u8>,
}

/// `TeamTemplateInfo`: a team's settings from its dictionary. Values
/// missing (or of another type) are 0, false or empty.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamTemplateInfo {
    /// At most [`MAX_UNIT_TYPES`].
    pub units_info: Vec<CreateUnitsInfo>,
    pub home_location: [f32; 3],
    pub has_home_location: bool,
    pub script_on_create: Vec<u8>,
    pub script_on_idle: Vec<u8>,
    pub initial_idle_frames: i32,
    pub script_on_enemy_sighted: Vec<u8>,
    pub script_on_all_clear: Vec<u8>,
    pub script_on_unit_destroyed: Vec<u8>,
    pub script_on_destroyed: Vec<u8>,
    pub destroyed_threshold: f32,
    pub is_ai_recruitable: bool,
    pub is_base_defense: bool,
    pub is_perimeter_defense: bool,
    pub automatically_reinforce: bool,
    pub transports_return: bool,
    pub avoid_threats: bool,
    pub attack_common_target: bool,
    pub max_instances: i32,
    pub production_priority: i32,
    pub production_priority_success_increase: i32,
    pub production_priority_failure_decrease: i32,
    /// `AttitudeType`.
    pub initial_team_attitude: i32,
    pub transport_unit_type: Vec<u8>,
    pub start_reinforce_waypoint: Vec<u8>,
    pub team_starts_full: bool,
    pub transports_exit: bool,
    /// `VeterancyLevel`, unchecked.
    pub veterancy: i32,
    pub production_condition: Vec<u8>,
    pub execute_actions: bool,
    pub team_generic_scripts: [Vec<u8>; MAX_GENERIC_SCRIPTS],
}

impl TeamTemplateInfo {
    /// The `TeamTemplateInfo(Dict*)` constructor, keying names in its
    /// order. A unit slot counts when its maximum is above 0 and its type
    /// exists. The home is the last waypoint in the list with the
    /// `teamHome` name, at its location then.
    pub fn new(dict: &Dict, name_keys: &mut NameKeyGenerator, waypoints: &[Waypoint]) -> Self {
        let mut key = |name: &str| name_keys.name_to_key(name.as_bytes());
        let mut info = Self::default();
        for slot in 1..=MAX_UNIT_TYPES {
            let min = int(dict, key(&format!("teamUnitMinCount{slot}"))).unwrap_or(0);
            let max = int(dict, key(&format!("teamUnitMaxCount{slot}"))).unwrap_or(0);
            let name = ascii(dict, key(&format!("teamUnitType{slot}")));
            if let (true, Some(unit_thing_name)) = (max > 0, name) {
                info.units_info.push(CreateUnitsInfo {
                    min_units: min,
                    max_units: max,
                    unit_thing_name,
                });
            }
        }
        if let Some(home) = ascii(dict, key("teamHome")) {
            for way in waypoints.iter().filter(|way| way.name == home) {
                info.home_location = way.location;
                info.has_home_location = true;
            }
        }
        let text = |key: NameKey| ascii(dict, key).unwrap_or_default();
        let flag = |key: NameKey| boolean(dict, key).unwrap_or(false);
        let number = |key: NameKey| int(dict, key).unwrap_or(0);
        info.script_on_create = text(key("teamOnCreateScript"));
        info.is_ai_recruitable = flag(key("teamIsAIRecruitable"));
        info.is_base_defense = flag(key("teamIsBaseDefense"));
        info.is_perimeter_defense = flag(key("teamIsPerimeterDefense"));
        info.automatically_reinforce = flag(key("teamAutoReinforce"));
        info.initial_team_attitude = int(dict, key("teamAggressiveness")).unwrap_or(AI_NORMAL);
        info.transports_return = flag(key("teamTransportsReturn"));
        info.avoid_threats = flag(key("teamAvoidThreats"));
        info.attack_common_target = flag(key("teamAttackCommonTarget"));
        info.max_instances = number(key("teamMaxInstances"));
        info.script_on_idle = text(key("teamOnIdleScript"));
        info.initial_idle_frames = number(key("teamInitialIdleFrames"));
        info.script_on_enemy_sighted = text(key("teamEnemySightedScript"));
        info.script_on_all_clear = text(key("teamAllClearScript"));
        info.script_on_destroyed = text(key("teamOnDestroyedScript"));
        info.destroyed_threshold = real(dict, key("teamDestroyedThreshold")).unwrap_or(0.0);
        info.script_on_unit_destroyed = text(key("teamOnUnitDestroyedScript"));
        info.production_priority = number(key("teamProductionPriority"));
        info.production_priority_success_increase =
            number(key("teamProductionPrioritySuccessIncrease"));
        info.production_priority_failure_decrease =
            number(key("teamProductionPriorityFailureDecrease"));
        info.production_condition = text(key("teamProductionCondition"));
        info.execute_actions = flag(key("teamExecutesActionsOnCreate"));
        for (i, script) in info.team_generic_scripts.iter_mut().enumerate() {
            // The hook's own key is static, keyed on its first use.
            key("teamGenericScriptHook");
            *script = text(key(&format!("teamGenericScriptHook{i}")));
        }
        info.transport_unit_type = text(key("teamTransport"));
        info.transports_exit = flag(key("teamTransportsExit"));
        info.team_starts_full = flag(key("teamStartsFull"));
        info.start_reinforce_waypoint = text(key("teamReinforcementOrigin"));
        info.veterancy = number(key("teamVeterancy"));
        info
    }

    /// `TeamTemplateInfo::xfer` version 1: only `m_productionPriority` is
    /// saved; the rest comes back from the map's team dictionary
    /// (`reference/community-Team.cpp:776-788`).
    pub fn xfer(&mut self, xfer: &mut dyn Xfer) -> io::Result<()> {
        let mut version: XferVersion = 1;
        xfer.xfer_version(&mut version, 1)?;
        let mut production_priority = self.production_priority;
        xfer.xfer_int(&mut production_priority)?;
        if xfer.mode() == XferMode::Load {
            self.production_priority = production_priority;
        }
        Ok(())
    }
}

/// `TeamPrototype`.
#[derive(Debug, Clone, PartialEq)]
pub struct TeamPrototype {
    pub id: TeamPrototypeId,
    pub name: Vec<u8>,
    /// The owning player's index.
    pub owner: usize,
    pub is_singleton: bool,
    pub template: TeamTemplateInfo,
    /// `m_attackPriorityName`, which a script sets.
    pub attack_priority_name: Vec<u8>,
    /// Indexes into [`TeamFactory::teams`], the newest first.
    pub instances: Vec<usize>,
    /// `m_productionConditionAlwaysFalse`, `m_productionConditionScript` and
    /// that copy's `m_frameToEvaluate`.
    pub production_condition_always_false: bool,
    pub production_condition_script: Option<std::rc::Rc<oxide_hour_map::script::Script>>,
    pub production_condition_frame: u32,
}

impl TeamPrototype {
    /// `increaseAIPriorityForSuccess`: a success makes the AI more likely to
    /// pick this team again.
    pub fn increase_ai_priority_for_success(&mut self) {
        self.template.production_priority += self.template.production_priority_success_increase;
    }

    /// `decreaseAIPriorityForFailure`.
    pub fn decrease_ai_priority_for_failure(&mut self) {
        self.template.production_priority -= self.template.production_priority_failure_decrease;
    }
}

/// `Team`.
#[derive(Debug, Clone, PartialEq)]
pub struct Team {
    pub id: TeamId,
    /// An index into [`TeamFactory::prototypes`].
    pub prototype: usize,
    pub active: bool,
    /// Set when the template has an enemy sighted or all clear script.
    pub check_enemy_sighted: bool,
    /// `m_created`: true when first activated, until the next update of
    /// the teams' states.
    pub created: bool,
    /// `m_teamRelations` and `m_playerRelations`: overrides toward teams
    /// and players, by index.
    pub team_relations: BTreeMap<usize, crate::player::Relationship>,
    pub player_relations: BTreeMap<usize, crate::player::Relationship>,
    /// `m_state`, set by scripts.
    pub state: Vec<u8>,
    /// `m_isRecruitablitySet` and `m_isRecruitable`.
    pub recruitable: Option<bool>,
    /// `m_seeEnemy` and `m_prevSeeEnemy`.
    pub see_enemy: bool,
    pub prev_see_enemy: bool,
    /// `m_wasIdle`.
    pub was_idle: bool,
    /// `m_curUnits` and `m_destroyThreshold`.
    pub cur_units: i32,
    pub destroy_threshold: i32,
    /// The team member list: indexes into the object list's objects, the
    /// newest first.
    pub members: Vec<usize>,
    /// `m_currentWaypoint`, an index into the terrain's.
    pub current_waypoint: Option<usize>,
    /// `m_commonAttackTarget`.
    pub common_attack_target: crate::object::ObjectId,
}

/// `TeamFactory`. Prototypes are kept in creation order; the original
/// keeps them in a map by name key, which only lookups by name use.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TeamFactory {
    pub unique_team_prototype_id: TeamPrototypeId,
    pub unique_team_id: TeamId,
    pub prototypes: Vec<TeamPrototype>,
    /// The factory's map: a second prototype with a name already present
    /// is not entered.
    by_name: BTreeMap<NameKey, usize>,
    pub teams: Vec<Team>,
    /// The `teamProductionCondition` of each team created with
    /// `teamExecutesActionsOnCreate`, in order. Retail looks the name up in
    /// the script engine and runs that script's actions as the team is
    /// created; the factory has no script engine, so it only records the
    /// condition. `ai_team::create_inactive_team` removes the record and
    /// executes the matching script when the object list has a script engine.
    pub actions_on_create: Vec<Vec<u8>>,
}

/// A loaded team whose member IDs wait for the objects to exist, the port's
/// `m_xferMemberIDList` (`reference/community-Team.cpp:2571-2698`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingTeamMembers {
    /// An index into [`TeamFactory::teams`].
    pub team: usize,
    /// `ObjectID`s in the team's newest-first order, as saved.
    pub member_ids: Vec<crate::object::ObjectId>,
}

/// Raw `TeamRelationMap` entries read before every team instance exists.
/// Retail stores `TeamID`s and only compares them when a relationship is
/// asked for (`reference/ea-Team.cpp:1470-1490`), so the port postpones
/// mapping them to its team indexes until the whole factory has loaded.
struct PendingTeamRelations {
    /// An index into [`TeamFactory::teams`].
    team: usize,
    relations: Vec<(TeamId, crate::player::Relationship)>,
}

impl Team {
    /// `setActive`: a team first activated counts as just created.
    pub fn set_active(&mut self) {
        if !self.active {
            self.created = true;
            self.active = true;
        }
    }

    /// `Team::loadPostProcess` (`reference/community-Team.cpp:2703-2745`):
    /// turn the member IDs saved by [`TeamFactory::xfer`] into object
    /// indexes, keeping the file's newest-first order. The original also
    /// verified that each object's own xfer put it on the team; the port's
    /// objects do not carry team xfer yet, so this sets the list directly.
    pub fn load_post_process(
        &mut self,
        objects: &ObjectList,
        member_ids: &[crate::object::ObjectId],
    ) -> io::Result<()> {
        let mut members = Vec::with_capacity(member_ids.len());
        for &id in member_ids {
            let index = objects.find(id).ok_or_else(|| {
                invalid_data(format!(
                    "team member object ID {id} is not in the object list"
                ))
            })?;
            members.push(index);
        }
        self.members = members;
        Ok(())
    }
}

impl TeamFactory {
    /// `reset`: the ids start again.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `clear`: every prototype and team goes, along with the production
    /// conditions recorded for them; the ids continue. The owners' team
    /// lists are emptied by the caller.
    pub fn clear(&mut self) {
        self.prototypes.clear();
        self.by_name.clear();
        self.teams.clear();
        self.actions_on_create.clear();
    }

    /// `TeamFactory::xfer` version 1 (`reference/community-Team.cpp:432-542`):
    /// the unique team ID counter, then each prototype in the factory map's
    /// name-key order, its raw ID and `TeamPrototype::xfer`. On load the
    /// factory must already hold the same prototypes (a reset followed by
    /// `PlayerList::new_game` on the same sides); an unknown ID is an
    /// `InvalidData` error instead of retail's debug crash.
    ///
    /// Team member IDs cannot be object indexes before the objects load, so
    /// a load returns them in [`PendingTeamMembers`]; pass the result to
    /// [`Self::load_post_process`]. A save returns an empty vector. Team
    /// relation IDs are held raw until every prototype and instance has
    /// been read, then mapped to team indexes; an ID with no surviving team
    /// is dropped, like retail's inert dangling map entry.
    pub fn xfer(
        &mut self,
        xfer: &mut dyn Xfer,
        objects: &mut ObjectList,
        waypoints: &[Waypoint],
    ) -> io::Result<Vec<PendingTeamMembers>> {
        let mut version: XferVersion = 1;
        xfer.xfer_version(&mut version, 1)?;

        let mut unique_team_id = self.unique_team_id;
        xfer.xfer_unsigned_int(&mut unique_team_id)?;
        if xfer.mode() == XferMode::Load {
            self.unique_team_id = unique_team_id;
        }

        // `m_prototypes` is a map keyed by name, so this is name-key order
        // and its length counts unique names only.
        let prototypes: Vec<usize> = self.by_name.values().copied().collect();
        let mut prototype_count = u16::try_from(prototypes.len())
            .map_err(|_| invalid_data("team prototype count does not fit an UnsignedShort"))?;
        xfer.xfer_unsigned_short(&mut prototype_count)?;
        if usize::from(prototype_count) != prototypes.len() {
            return Err(invalid_data(format!(
                "team prototype count {} does not match the factory's {}",
                prototype_count,
                prototypes.len()
            )));
        }

        let mut pending = Vec::new();
        let mut pending_relations = Vec::new();
        match xfer.mode() {
            XferMode::Save => {
                for prototype in prototypes {
                    let mut id = self.prototypes[prototype].id;
                    xfer.xfer_unsigned_int(&mut id)?;
                    self.xfer_prototype(
                        prototype,
                        xfer,
                        objects,
                        waypoints,
                        &mut pending,
                        &mut pending_relations,
                    )?;
                }
            }
            XferMode::Load => {
                for _ in 0..prototype_count {
                    let mut id = 0;
                    xfer.xfer_unsigned_int(&mut id)?;
                    let prototype = self.find_team_prototype_by_id(id).ok_or_else(|| {
                        invalid_data(format!("team prototype ID {id} is not in the factory"))
                    })?;
                    self.xfer_prototype(
                        prototype,
                        xfer,
                        objects,
                        waypoints,
                        &mut pending,
                        &mut pending_relations,
                    )?;
                }
                // Every team ID now exists, including instances created
                // while reading this block, so the raw relation IDs can be
                // mapped to the port's team indexes.
                self.resolve_pending_team_relations(pending_relations);
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "team factory xfer only supports save and load",
                ))
            }
        }
        Ok(pending)
    }

    /// `TeamPrototype::xfer` version 2
    /// (`reference/community-Team.cpp:1192-1286`): owner index, the attack
    /// priority name from version 2, the production condition flag, the
    /// template's production priority and the team instances newest first.
    fn xfer_prototype(
        &mut self,
        prototype: usize,
        xfer: &mut dyn Xfer,
        objects: &mut ObjectList,
        waypoints: &[Waypoint],
        pending: &mut Vec<PendingTeamMembers>,
        pending_relations: &mut Vec<PendingTeamRelations>,
    ) -> io::Result<()> {
        let mut version: XferVersion = 2;
        xfer.xfer_version(&mut version, 2)?;

        let mut owner = i32::try_from(self.prototypes[prototype].owner)
            .map_err(|_| invalid_data("team prototype owner index does not fit an Int"))?;
        xfer.xfer_int(&mut owner)?;
        if xfer.mode() == XferMode::Load {
            let owner = usize::try_from(owner)
                .ok()
                .filter(|&index| index < crate::player::MAX_PLAYER_COUNT)
                .ok_or_else(|| {
                    invalid_data(format!(
                        "team prototype owner index {owner} is outside 0..{}",
                        crate::player::MAX_PLAYER_COUNT
                    ))
                })?;
            self.prototypes[prototype].owner = owner;
        }

        if version >= 2 {
            let mut attack_priority_name = self.prototypes[prototype].attack_priority_name.clone();
            xfer.xfer_ascii_string(&mut attack_priority_name)?;
            if xfer.mode() == XferMode::Load {
                self.prototypes[prototype].attack_priority_name = attack_priority_name;
            }
        }

        let mut production_condition_always_false =
            self.prototypes[prototype].production_condition_always_false;
        xfer.xfer_bool(&mut production_condition_always_false)?;
        if xfer.mode() == XferMode::Load {
            self.prototypes[prototype].production_condition_always_false =
                production_condition_always_false;
            // The script pointer is not saved; find the script again when
            // the condition is next evaluated.
            self.prototypes[prototype].production_condition_script = None;
            self.prototypes[prototype].production_condition_frame = 0;
        }

        self.prototypes[prototype].template.xfer(xfer)?;

        let instances = self.prototypes[prototype].instances.clone();
        let mut instance_count = u16::try_from(instances.len())
            .map_err(|_| invalid_data("team instance count does not fit an UnsignedShort"))?;
        xfer.xfer_unsigned_short(&mut instance_count)?;

        match xfer.mode() {
            XferMode::Save => {
                for team in instances {
                    let mut id = self.teams[team].id;
                    xfer.xfer_unsigned_int(&mut id)?;
                    self.xfer_team(team, xfer, objects, waypoints, pending, pending_relations)?;
                }
            }
            XferMode::Load => {
                let mut loaded = Vec::with_capacity(usize::from(instance_count));
                for _ in 0..instance_count {
                    let mut id = 0;
                    xfer.xfer_unsigned_int(&mut id)?;
                    let team = match self.find_team_by_id(id) {
                        Some(team) => team,
                        None => {
                            // `createTeamOnPrototype` then restore the ID
                            // read from the file, as the original does.
                            let team = self.new_team(prototype);
                            self.teams[team].id = id;
                            team
                        }
                    };
                    loaded.push(team);
                    self.xfer_team(team, xfer, objects, waypoints, pending, pending_relations)?;
                }
                // The file lists instances newest first. Replacing the list
                // with that order keeps a factory whose teams were created
                // on demand in the same order as the saved factory.
                self.prototypes[prototype].instances = loaded;
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "team prototype xfer only supports save and load",
                ))
            }
        }
        Ok(())
    }

    /// `Team::xfer` version 1 (`reference/community-Team.cpp:2571-2698`).
    /// Members are object IDs on disk; `m_enteredOrExited` and the generic
    /// script bytes come from [`ObjectList`], and the waypoint ID maps back
    /// through `waypoints`.
    fn xfer_team(
        &mut self,
        team: usize,
        xfer: &mut dyn Xfer,
        objects: &mut ObjectList,
        waypoints: &[Waypoint],
        pending: &mut Vec<PendingTeamMembers>,
        pending_relations: &mut Vec<PendingTeamRelations>,
    ) -> io::Result<()> {
        let mut version: XferVersion = 1;
        xfer.xfer_version(&mut version, 1)?;

        // `m_id` is a sanity check: the file must name the team the factory
        // already has, or the team it created from the file's own ID.
        let mut team_id = self.teams[team].id;
        xfer.xfer_unsigned_int(&mut team_id)?;
        if team_id != self.teams[team].id {
            return Err(invalid_data(format!(
                "team ID {team_id} does not match the factory's {}",
                self.teams[team].id
            )));
        }

        let saving = xfer.mode() == XferMode::Save;
        let member_ids: Vec<crate::object::ObjectId> = if saving {
            self.teams[team]
                .members
                .iter()
                .map(|&index| {
                    objects
                        .objects
                        .get(index)
                        .map(|object| object.id)
                        .ok_or_else(|| {
                            invalid_data(format!("team member index {index} is not an object"))
                        })
                })
                .collect::<io::Result<_>>()?
        } else {
            Vec::new()
        };
        let mut member_count = u16::try_from(member_ids.len())
            .map_err(|_| invalid_data("team member count does not fit an UnsignedShort"))?;
        xfer.xfer_unsigned_short(&mut member_count)?;
        if saving {
            for mut id in member_ids {
                xfer.xfer_object_id(&mut id)?;
            }
        } else {
            let mut ids = Vec::with_capacity(usize::from(member_count));
            for _ in 0..member_count {
                let mut id = crate::object::INVALID_ID;
                xfer.xfer_object_id(&mut id)?;
                ids.push(id);
            }
            // No object xfer sets the port's member list, so it is empty
            // until load_post_process resolves these IDs.
            self.teams[team].members.clear();
            if !ids.is_empty() {
                pending.push(PendingTeamMembers {
                    team,
                    member_ids: ids,
                });
            }
        }

        let mut state = self.teams[team].state.clone();
        xfer.xfer_ascii_string(&mut state)?;
        if !saving {
            self.teams[team].state = state;
        }

        let mut entered_or_exited = objects.teams_entered_or_exited.contains(&team);
        xfer.xfer_bool(&mut entered_or_exited)?;
        if !saving {
            if entered_or_exited {
                objects.teams_entered_or_exited.insert(team);
            } else {
                objects.teams_entered_or_exited.remove(&team);
            }
        }

        let mut active = self.teams[team].active;
        xfer.xfer_bool(&mut active)?;
        let mut created = self.teams[team].created;
        xfer.xfer_bool(&mut created)?;
        let mut check_enemy_sighted = self.teams[team].check_enemy_sighted;
        xfer.xfer_bool(&mut check_enemy_sighted)?;
        let mut see_enemy = self.teams[team].see_enemy;
        xfer.xfer_bool(&mut see_enemy)?;
        let mut prev_see_enemy = self.teams[team].prev_see_enemy;
        xfer.xfer_bool(&mut prev_see_enemy)?;
        let mut was_idle = self.teams[team].was_idle;
        xfer.xfer_bool(&mut was_idle)?;
        let mut destroy_threshold = self.teams[team].destroy_threshold;
        xfer.xfer_int(&mut destroy_threshold)?;
        let mut cur_units = self.teams[team].cur_units;
        xfer.xfer_int(&mut cur_units)?;
        if !saving {
            let team = &mut self.teams[team];
            team.active = active;
            team.created = created;
            team.check_enemy_sighted = check_enemy_sighted;
            team.see_enemy = see_enemy;
            team.prev_see_enemy = prev_see_enemy;
            team.was_idle = was_idle;
            team.destroy_threshold = destroy_threshold;
            team.cur_units = cur_units;
        }

        let mut current_waypoint_id = match self.teams[team].current_waypoint {
            Some(index) => waypoints
                .get(index)
                .map(|waypoint| waypoint.id)
                .ok_or_else(|| {
                    invalid_data(format!(
                        "team current waypoint index {index} is not a waypoint"
                    ))
                })?,
            None => 0,
        };
        xfer.xfer_unsigned_int(&mut current_waypoint_id)?;
        if !saving {
            // `getWaypointByID` has no zero special case; 0 is only "none"
            // when the map has no waypoint 0.
            self.teams[team].current_waypoint = waypoints
                .iter()
                .position(|waypoint| waypoint.id == current_waypoint_id);
        }

        // The original versions this count; a change means the chunk needs
        // a new version, so anything but 16 is corrupt.
        let mut generic_script_count = MAX_GENERIC_SCRIPTS as u16;
        xfer.xfer_unsigned_short(&mut generic_script_count)?;
        if generic_script_count as usize != MAX_GENERIC_SCRIPTS {
            return Err(invalid_data(format!(
                "team generic script count {generic_script_count} is not {MAX_GENERIC_SCRIPTS}"
            )));
        }
        let mut generic_scripts = objects
            .team_generic_script_attempted
            .get(&team)
            .copied()
            .unwrap_or([true; MAX_GENERIC_SCRIPTS]);
        for should_attempt in &mut generic_scripts {
            xfer.xfer_bool(should_attempt)?;
        }
        if !saving {
            objects
                .team_generic_script_attempted
                .insert(team, generic_scripts);
        }

        let mut recruitability_set = self.teams[team].recruitable.is_some();
        let mut recruitable = self.teams[team].recruitable.unwrap_or(false);
        xfer.xfer_bool(&mut recruitability_set)?;
        xfer.xfer_bool(&mut recruitable)?;
        if !saving {
            self.teams[team].recruitable = if recruitability_set {
                Some(recruitable)
            } else {
                None
            };
        }

        let mut common_attack_target = self.teams[team].common_attack_target;
        xfer.xfer_object_id(&mut common_attack_target)?;
        if !saving {
            self.teams[team].common_attack_target = common_attack_target;
        }

        let mut team_relations = self.teams[team].team_relations.clone();
        self.xfer_team_relations(xfer, team, &mut team_relations, pending_relations)?;
        if !saving {
            self.teams[team].team_relations = team_relations;
        }

        let mut player_relations = self.teams[team].player_relations.clone();
        xfer_player_relations(xfer, &mut player_relations)?;
        if !saving {
            self.teams[team].player_relations = player_relations;
        }
        Ok(())
    }

    /// `TeamRelationMap::xfer` version 1
    /// (`reference/community-Team.cpp:90-143`). The map's keys are team
    /// indexes in the port and `TeamID`s on disk. Ascending index order is
    /// deterministic; retail's `std::hash_map` order is unspecified.
    fn xfer_team_relations(
        &self,
        xfer: &mut dyn Xfer,
        team: usize,
        relations: &mut BTreeMap<usize, crate::player::Relationship>,
        pending_relations: &mut Vec<PendingTeamRelations>,
    ) -> io::Result<()> {
        let mut version: XferVersion = 1;
        xfer.xfer_version(&mut version, 1)?;
        let mut count = u16::try_from(relations.len())
            .map_err(|_| invalid_data("team relation count does not fit an UnsignedShort"))?;
        xfer.xfer_unsigned_short(&mut count)?;

        match xfer.mode() {
            XferMode::Save => {
                for (&index, &relationship) in relations.iter() {
                    let mut team_id =
                        self.teams.get(index).map(|team| team.id).ok_or_else(|| {
                            invalid_data(format!("team relation index {index} is not a team"))
                        })?;
                    xfer.xfer_unsigned_int(&mut team_id)?;
                    let mut value = relationship_value(relationship);
                    xfer.xfer_int(&mut value)?;
                }
            }
            XferMode::Load => {
                // Keep the raw IDs: this team may name an instance that the
                // factory creates later in this same block. They are mapped
                // after every prototype has been read.
                let mut loaded = Vec::with_capacity(usize::from(count));
                for _ in 0..count {
                    let mut team_id = 0;
                    xfer.xfer_unsigned_int(&mut team_id)?;
                    let mut value = 0;
                    xfer.xfer_int(&mut value)?;
                    loaded.push((team_id, relationship_from_value(value)?));
                }
                relations.clear();
                if !loaded.is_empty() {
                    pending_relations.push(PendingTeamRelations {
                        team,
                        relations: loaded,
                    });
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "team relation xfer only supports save and load",
                ))
            }
        }
        Ok(())
    }

    /// Map the raw `TeamID`s read by [`Self::xfer_team_relations`] to the
    /// factory's team indexes. An ID with no surviving team is dropped, like
    /// retail's inert dangling map entry: team IDs are not reused during a
    /// game, so it can never match again.
    fn resolve_pending_team_relations(&mut self, pending: Vec<PendingTeamRelations>) {
        for entry in pending {
            let mut relations = BTreeMap::new();
            for (team_id, relationship) in entry.relations {
                if let Some(index) = self.find_team_by_id(team_id) {
                    relations.insert(index, relationship);
                }
            }
            if let Some(team) = self.teams.get_mut(entry.team) {
                team.team_relations = relations;
            }
        }
    }

    /// The load half of `TeamFactory::loadPostProcess`
    /// (`reference/community-Team.cpp:535-580`): resolve the pending member
    /// IDs to object indexes and set the next unique IDs just past the
    /// highest in use.
    pub fn load_post_process<P: AsRef<[PendingTeamMembers]>>(
        &mut self,
        objects: &ObjectList,
        pending: P,
    ) -> io::Result<()> {
        for entry in pending.as_ref() {
            let team = self.teams.get_mut(entry.team).ok_or_else(|| {
                invalid_data(format!("pending team index {} is not a team", entry.team))
            })?;
            team.load_post_process(objects, &entry.member_ids)?;
        }

        let mut unique_team_id = 0;
        let mut unique_team_prototype_id = 0;
        for &prototype in self.by_name.values() {
            let prototype_id = self.prototypes[prototype].id;
            if prototype_id >= unique_team_prototype_id {
                unique_team_prototype_id = prototype_id.wrapping_add(1);
            }
            for &team in &self.prototypes[prototype].instances {
                let team_id = self.teams[team].id;
                if team_id >= unique_team_id {
                    unique_team_id = team_id.wrapping_add(1);
                }
            }
        }
        self.unique_team_id = unique_team_id;
        self.unique_team_prototype_id = unique_team_prototype_id;
        Ok(())
    }

    /// `findTeamPrototype`.
    pub fn find_team_prototype(
        &self,
        name: &[u8],
        name_keys: &mut NameKeyGenerator,
    ) -> Option<usize> {
        self.by_name.get(&name_keys.name_to_key(name)).copied()
    }

    /// `findTeamPrototypeByID`.
    pub fn find_team_prototype_by_id(&self, id: TeamPrototypeId) -> Option<usize> {
        let mut entered = self.by_name.values();
        entered
            .find(|&&index| self.prototypes[index].id == id)
            .copied()
    }

    /// `findTeamByID`: among the teams of the prototypes in the factory's
    /// map.
    pub fn find_team_by_id(&self, id: TeamId) -> Option<usize> {
        if id == 0 {
            return None;
        }
        self.by_name.values().find_map(|&proto| {
            let instances = &self.prototypes[proto].instances;
            instances
                .iter()
                .copied()
                .find(|&team| self.teams[team].id == id)
        })
    }

    /// The `TeamPrototype` constructor: entered in the factory unless the
    /// name is there already, and in the owner's list (`owner_teams`).
    pub(crate) fn add_prototype(
        &mut self,
        name: Vec<u8>,
        owner: usize,
        is_singleton: bool,
        template: TeamTemplateInfo,
        name_keys: &mut NameKeyGenerator,
    ) -> usize {
        self.unique_team_prototype_id = self.unique_team_prototype_id.wrapping_add(1);
        let index = self.prototypes.len();
        let key = name_keys.name_to_key(&name);
        self.by_name.entry(key).or_insert(index);
        self.prototypes.push(TeamPrototype {
            id: self.unique_team_prototype_id,
            name,
            owner,
            is_singleton,
            attack_priority_name: Vec::new(),
            template,
            instances: Vec::new(),
            production_condition_always_false: false,
            production_condition_script: None,
            production_condition_frame: 0,
        });
        index
    }

    /// `createInactiveTeam`: a singleton's existing team, or a new one.
    /// None where the original throws (no such prototype). A template
    /// that executes actions on create has its production condition
    /// recorded in [`Self::actions_on_create`]; a caller with a script
    /// engine runs the matching script, as the original does here.
    pub fn create_inactive_team(
        &mut self,
        name: &[u8],
        name_keys: &mut NameKeyGenerator,
    ) -> Option<usize> {
        let proto = self.find_team_prototype(name, name_keys)?;
        let prototype = &self.prototypes[proto];
        let existing = match prototype.is_singleton {
            true => prototype.instances.first().copied(),
            false => None,
        };
        let team = match existing {
            Some(team) => team,
            None => self.new_team(proto),
        };
        let template = &self.prototypes[proto].template;
        if template.execute_actions {
            let condition = template.production_condition.clone();
            self.actions_on_create.push(condition);
        }
        Some(team)
    }

    /// `createTeam`: `createInactiveTeam`'s team, singleton or new, then
    /// activated. A production condition is recorded on every call, as the
    /// original runs the named script's actions for an existing singleton
    /// too.
    pub fn create_team(&mut self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<usize> {
        let team = self.create_inactive_team(name, name_keys)?;
        self.teams[team].set_active();
        Some(team)
    }

    /// `findTeam`: the prototype's newest team, creating an inactive one
    /// when a team that is not a singleton has none.
    pub fn find_team(&mut self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<usize> {
        let proto = self.find_team_prototype(name, name_keys)?;
        let prototype = &self.prototypes[proto];
        match prototype.instances.first() {
            Some(&team) => Some(team),
            None if !prototype.is_singleton => self.create_inactive_team(name, name_keys),
            None => None,
        }
    }

    /// The `Team` constructor: put first in its prototype's list.
    fn new_team(&mut self, proto: usize) -> usize {
        self.unique_team_id = self.unique_team_id.wrapping_add(1);
        let prototype = &mut self.prototypes[proto];
        let template = &prototype.template;
        let index = self.teams.len();
        self.teams.push(Team {
            id: self.unique_team_id,
            prototype: proto,
            active: false,
            check_enemy_sighted: !template.script_on_all_clear.is_empty()
                || !template.script_on_enemy_sighted.is_empty(),
            created: false,
            team_relations: BTreeMap::new(),
            player_relations: BTreeMap::new(),
            state: Vec::new(),
            recruitable: None,
            see_enemy: false,
            prev_see_enemy: false,
            was_idle: false,
            cur_units: 0,
            destroy_threshold: 0,
            members: Vec::new(),
            current_waypoint: None,
            common_attack_target: crate::object::INVALID_ID,
        });
        prototype.instances.insert(0, index);
        index
    }
}

/// `PlayerRelationMap::xfer` version 1
/// (`reference/community-Player.cpp:234-287`): a player index `Int` and a
/// four-byte `Relationship` per entry. Ascending index order is
/// deterministic; retail's `std::hash_map` order is unspecified.
pub(crate) fn xfer_player_relations(
    xfer: &mut dyn Xfer,
    relations: &mut BTreeMap<usize, crate::player::Relationship>,
) -> io::Result<()> {
    let mut version: XferVersion = 1;
    xfer.xfer_version(&mut version, 1)?;
    let mut count = u16::try_from(relations.len())
        .map_err(|_| invalid_data("player relation count does not fit an UnsignedShort"))?;
    xfer.xfer_unsigned_short(&mut count)?;

    match xfer.mode() {
        XferMode::Save => {
            for (&index, &relationship) in relations.iter() {
                let mut player_index = i32::try_from(index)
                    .map_err(|_| invalid_data("player relation index does not fit an Int"))?;
                xfer.xfer_int(&mut player_index)?;
                let mut value = relationship_value(relationship);
                xfer.xfer_int(&mut value)?;
            }
        }
        XferMode::Load => {
            let mut loaded = BTreeMap::new();
            for _ in 0..count {
                let mut player_index = 0;
                xfer.xfer_int(&mut player_index)?;
                let mut value = 0;
                xfer.xfer_int(&mut value)?;
                let index = usize::try_from(player_index).map_err(|_| {
                    invalid_data(format!("player relation index {player_index} is negative"))
                })?;
                loaded.insert(index, relationship_from_value(value)?);
            }
            *relations = loaded;
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "player relation xfer only supports save and load",
            ))
        }
    }
    Ok(())
}

/// The four-byte value of `Relationship`
/// (`reference/ea-GameCommon.h:498-503`).
pub(crate) fn relationship_value(relationship: crate::player::Relationship) -> i32 {
    use crate::player::Relationship;
    match relationship {
        Relationship::Enemies => 0,
        Relationship::Neutral => 1,
        Relationship::Allies => 2,
    }
}

/// The `Relationship` an on-disk enum value names. A value outside the
/// three retail constants is corrupt data rather than a fourth state.
pub(crate) fn relationship_from_value(value: i32) -> io::Result<crate::player::Relationship> {
    use crate::player::Relationship;
    match value {
        0 => Ok(Relationship::Enemies),
        1 => Ok(Relationship::Neutral),
        2 => Ok(Relationship::Allies),
        _ => Err(invalid_data(format!(
            "relationship value {value} is not ENEMIES, NEUTRAL or ALLIES"
        ))),
    }
}

fn invalid_data(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}
