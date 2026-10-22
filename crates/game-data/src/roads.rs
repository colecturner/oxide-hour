// Based on EA's INITerrainRoad.cpp, INITerrainBridge.cpp, TerrainRoads.cpp
// and BodyModule.h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Road` and `Bridge` blocks.
use crate::color::{parse_rgb_color, RgbColor};
use iron_dunes_formats::ini::{scan_index_list, scan_int, Ini, IniErrorKind, IniResult, SEPS};

/// `TheBodyDamageTypeNames`, in `BodyDamageType` order.
pub const BODY_DAMAGE_TYPE_NAMES: [&str; 4] = ["PRISTINE", "DAMAGED", "REALLYDAMAGED", "RUBBLE"];

/// `BODY_DAMAGED`.
const BODY_DAMAGED: usize = 1;

/// `MAX_BRIDGE_BODY_FX`.
pub const MAX_BRIDGE_BODY_FX: usize = 3;

/// Effects per damage state, then per effect number.
pub type BridgeEffects = [[Vec<u8>; MAX_BRIDGE_BODY_FX]; BODY_DAMAGE_TYPE_NAMES.len()];

/// `TerrainRoadType`: a road or a bridge.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainRoadType {
    pub name: Vec<u8>,
    /// Shared numbering of roads and bridges, from 1 in definition order.
    pub id: u32,
    pub is_bridge: bool,
    pub texture: Vec<u8>,
    pub road_width: f32,
    pub road_width_in_texture: f32,
    pub bridge_scale: f32,
    pub scaffold_object_name: Vec<u8>,
    pub scaffold_support_object_name: Vec<u8>,
    pub radar_color: RgbColor,
    pub bridge_model_name: Vec<u8>,
    pub bridge_model_name_damaged: Vec<u8>,
    pub bridge_model_name_really_damaged: Vec<u8>,
    pub bridge_model_name_broken: Vec<u8>,
    pub texture_damaged: Vec<u8>,
    pub texture_really_damaged: Vec<u8>,
    pub texture_broken: Vec<u8>,
    /// From left, from right, to left, to right (`BridgeTowerType`).
    pub tower_object_name: [Vec<u8>; 4],
    pub damage_to_sound: [Vec<u8>; 4],
    pub damage_to_ocl: BridgeEffects,
    pub damage_to_fx: BridgeEffects,
    pub repaired_to_sound: [Vec<u8>; 4],
    pub repaired_to_ocl: BridgeEffects,
    pub repaired_to_fx: BridgeEffects,
    pub transition_effects_height: f32,
    pub num_fx_per_type: i32,
}

impl Default for TerrainRoadType {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            id: 0,
            is_bridge: false,
            texture: Vec::new(),
            road_width: 0.0,
            road_width_in_texture: 0.0,
            bridge_scale: 1.0,
            scaffold_object_name: Vec::new(),
            scaffold_support_object_name: Vec::new(),
            radar_color: RgbColor::default(),
            bridge_model_name: Vec::new(),
            bridge_model_name_damaged: Vec::new(),
            bridge_model_name_really_damaged: Vec::new(),
            bridge_model_name_broken: Vec::new(),
            texture_damaged: Vec::new(),
            texture_really_damaged: Vec::new(),
            texture_broken: Vec::new(),
            tower_object_name: Default::default(),
            damage_to_sound: Default::default(),
            damage_to_ocl: Default::default(),
            damage_to_fx: Default::default(),
            repaired_to_sound: Default::default(),
            repaired_to_ocl: Default::default(),
            repaired_to_fx: Default::default(),
            transition_effects_height: 0.0,
            num_fx_per_type: 0,
        }
    }
}

/// `TerrainRoadCollection`: roads and bridges in definition order, each
/// list searched separately. (The original links new entries at the head;
/// names are unique per list, so lookups agree.)
#[derive(Debug)]
pub struct TerrainRoads {
    pub roads: Vec<TerrainRoadType>,
    pub bridges: Vec<TerrainRoadType>,
    /// `m_idCounter`, which "MUST start at 1".
    pub next_id: u32,
}

impl Default for TerrainRoads {
    fn default() -> Self {
        Self {
            roads: Vec::new(),
            bridges: Vec::new(),
            next_id: 1,
        }
    }
}

impl TerrainRoads {
    /// `findRoad`: exact, case-sensitive names.
    pub fn find_road(&self, name: &[u8]) -> Option<&TerrainRoadType> {
        self.roads.iter().find(|road| road.name == name)
    }

    /// `findBridge`.
    pub fn find_bridge(&self, name: &[u8]) -> Option<&TerrainRoadType> {
        self.bridges.iter().find(|bridge| bridge.name == name)
    }

    fn allocate(&mut self, name: Vec<u8>, is_bridge: bool) -> TerrainRoadType {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        TerrainRoadType {
            name,
            id,
            is_bridge,
            ..TerrainRoadType::default()
        }
    }

    /// `newRoad`: copies only texture and widths from `DefaultRoad`.
    fn new_road(&mut self, name: Vec<u8>) -> &mut TerrainRoadType {
        let mut road = self.allocate(name, false);
        if let Some(default) = self.find_road(b"DefaultRoad") {
            road.texture = default.texture.clone();
            road.road_width = default.road_width;
            road.road_width_in_texture = default.road_width_in_texture;
        }
        self.roads.push(road);
        self.roads.last_mut().unwrap()
    }

    /// `newBridge`: copies the texture, scale, models, damage textures,
    /// effect height and effect count from `DefaultBridge`. The original's
    /// loop meant to copy sounds and effects copies the new bridge's own
    /// empty values instead, so those are never inherited.
    fn new_bridge(&mut self, name: Vec<u8>) -> &mut TerrainRoadType {
        let mut bridge = self.allocate(name, true);
        if let Some(default) = self.find_bridge(b"DefaultBridge") {
            bridge.texture = default.texture.clone();
            bridge.bridge_scale = default.bridge_scale;
            bridge.bridge_model_name = default.bridge_model_name.clone();
            bridge.bridge_model_name_damaged = default.bridge_model_name_damaged.clone();
            bridge.bridge_model_name_really_damaged =
                default.bridge_model_name_really_damaged.clone();
            bridge.bridge_model_name_broken = default.bridge_model_name_broken.clone();
            bridge.texture_damaged = default.texture_damaged.clone();
            bridge.texture_really_damaged = default.texture_really_damaged.clone();
            bridge.texture_broken = default.texture_broken.clone();
            bridge.transition_effects_height = default.transition_effects_height;
            bridge.num_fx_per_type = default.num_fx_per_type;
        }
        self.bridges.push(bridge);
        self.bridges.last_mut().unwrap()
    }
}

/// Field parsers for `AsciiString` members, one per member.
macro_rules! string_field {
    ($name:ident, $($member:tt)+) => {
        fn $name(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
            road.$($member)+ = ini.ascii_string();
            Ok(())
        }
    };
}

string_field!(texture, texture);
string_field!(scaffold, scaffold_object_name);
string_field!(scaffold_support, scaffold_support_object_name);
string_field!(model, bridge_model_name);
string_field!(model_damaged, bridge_model_name_damaged);
string_field!(model_really_damaged, bridge_model_name_really_damaged);
string_field!(model_broken, bridge_model_name_broken);
string_field!(texture_damaged, texture_damaged);
string_field!(texture_really_damaged, texture_really_damaged);
string_field!(texture_broken, texture_broken);
string_field!(tower_from_left, tower_object_name[0]);
string_field!(tower_from_right, tower_object_name[1]);
string_field!(tower_to_left, tower_object_name[2]);
string_field!(tower_to_right, tower_object_name[3]);
// Both sounds are stored for the DAMAGED state only.
string_field!(damaged_to_sound, damage_to_sound[BODY_DAMAGED]);
string_field!(repaired_to_sound, repaired_to_sound[BODY_DAMAGED]);

fn road_width(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    road.road_width = ini.parse_real()?;
    Ok(())
}

fn road_width_in_texture(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    road.road_width_in_texture = ini.parse_real()?;
    Ok(())
}

fn bridge_scale(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    road.bridge_scale = ini.parse_real()?;
    Ok(())
}

fn radar_color(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    road.radar_color = parse_rgb_color(ini)?;
    Ok(())
}

fn transition_height(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    road.transition_effects_height = ini.parse_real()?;
    Ok(())
}

fn num_fx(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    road.num_fx_per_type = ini.parse_int()?;
    Ok(())
}

/// The shared part of `parseTransitionToOCL` and `parseTransitionToFX`:
/// `Transition:<Damage|Repair> ToState:<state> EffectNum:<1-3> <kind>:<name>`.
fn parse_transition(
    ini: &mut Ini<'_>,
    road: &mut TerrainRoadType,
    kind: &[u8],
    damage: fn(&mut TerrainRoadType) -> &mut BridgeEffects,
    repair: fn(&mut TerrainRoadType) -> &mut BridgeEffects,
) -> IniResult<()> {
    let invalid = |ini: &Ini<'_>, detail: &str| ini.error(IniErrorKind::InvalidData, detail);
    let transition = ini.sub_token(b"Transition")?;
    let is_damage = if transition.eq_ignore_ascii_case(b"Damage") {
        true
    } else if transition.eq_ignore_ascii_case(b"Repair") {
        false
    } else {
        return Err(invalid(ini, "expected Damage or Repair"));
    };
    let state = ini.sub_token(b"ToState")?;
    let Some(state) = scan_index_list(state, &BODY_DAMAGE_TYPE_NAMES) else {
        return Err(invalid(ini, "unknown body damage state"));
    };
    let effect = ini.sub_token(b"EffectNum")?;
    let Some(effect) = scan_int(effect) else {
        return Err(invalid(ini, "bad effect number"));
    };
    let effect = usize::try_from(effect.wrapping_sub(1))
        .ok()
        .filter(|&effect| effect < MAX_BRIDGE_BODY_FX);
    let Some(effect) = effect else {
        return Err(invalid(ini, "effect number out of range"));
    };
    let name = ini.sub_token(kind)?.to_vec();
    let effects = if is_damage {
        damage(road)
    } else {
        repair(road)
    };
    effects[state][effect] = name;
    Ok(())
}

fn transition_to_ocl(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    parse_transition(
        ini,
        road,
        b"OCL",
        |r| &mut r.damage_to_ocl,
        |r| &mut r.repaired_to_ocl,
    )
}

fn transition_to_fx(ini: &mut Ini<'_>, road: &mut TerrainRoadType) -> IniResult<()> {
    parse_transition(
        ini,
        road,
        b"FX",
        |r| &mut r.damage_to_fx,
        |r| &mut r.repaired_to_fx,
    )
}

/// `INI::parseTerrainRoadDefinition`: defining a road name twice is
/// `INI_INVALID_DATA`.
pub fn parse_road(ini: &mut Ini<'_>, store: &mut TerrainRoads) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    if store.find_road(&name).is_some() {
        return Err(ini.error(IniErrorKind::InvalidData, "road defined twice"));
    }
    ini.init_from_ini(
        store.new_road(name),
        &[
            (b"Texture", texture),
            (b"RoadWidth", road_width),
            (b"RoadWidthInTexture", road_width_in_texture),
        ],
    )
}

/// `INI::parseTerrainBridgeDefinition`: defining a bridge name twice is
/// `INI_INVALID_DATA`.
pub fn parse_bridge(ini: &mut Ini<'_>, store: &mut TerrainRoads) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    if store.find_bridge(&name).is_some() {
        return Err(ini.error(IniErrorKind::InvalidData, "bridge defined twice"));
    }
    ini.init_from_ini(
        store.new_bridge(name),
        &[
            (b"BridgeScale", bridge_scale),
            (b"ScaffoldObjectName", scaffold),
            (b"ScaffoldSupportObjectName", scaffold_support),
            (b"RadarColor", radar_color),
            (b"TransitionEffectsHeight", transition_height),
            (b"NumFXPerType", num_fx),
            (b"BridgeModelName", model),
            (b"Texture", texture),
            (b"BridgeModelNameDamaged", model_damaged),
            (b"TextureDamaged", texture_damaged),
            (b"BridgeModelNameReallyDamaged", model_really_damaged),
            (b"TextureReallyDamaged", texture_really_damaged),
            (b"BridgeModelNameBroken", model_broken),
            (b"TextureBroken", texture_broken),
            (b"TowerObjectNameFromLeft", tower_from_left),
            (b"TowerObjectNameFromRight", tower_from_right),
            (b"TowerObjectNameToLeft", tower_to_left),
            (b"TowerObjectNameToRight", tower_to_right),
            (b"DamagedToSound", damaged_to_sound),
            (b"RepairedToSound", repaired_to_sound),
            (b"TransitionToOCL", transition_to_ocl),
            (b"TransitionToFX", transition_to_fx),
        ],
    )
}
