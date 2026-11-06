// Based on EA's Team.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TeamFactory`, `TeamPrototype`, `TeamTemplateInfo` and `Team` as a new
//! game creates them from the map's teams. Objects, AI state and script
//! execution are not ported yet.
pub mod player_crc;

use crate::dict::{ascii, boolean, int, real};
use iron_dunes_core::dict::Dict;
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_map::terrain_logic::Waypoint;
use std::collections::BTreeMap;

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
    pub production_condition_script: Option<std::rc::Rc<iron_dunes_map::script::Script>>,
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

impl Team {
    /// `setActive`: a team first activated counts as just created.
    pub fn set_active(&mut self) {
        if !self.active {
            self.created = true;
            self.active = true;
        }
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
