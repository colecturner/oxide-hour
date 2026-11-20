//! Object tests: one test binary for the logic of objects, split by topic.
//!
//! Every test builds a small game from the INI in [`templates`] with
//! [`common::new_game`], makes objects and runs frames, then checks what the
//! original engine would have done. Shared set-up lives in [`common`].

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::locomotor::{
    BIGNUM, IS_CLOSE_ENOUGH_DIST_3D, OFFSET_INCREASING, PRECISE_Z_POS,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, Helper, ModuleKind, ModuleState};
use iron_dunes_logic::object::{
    new_object, NewObjectContext, Object, ObjectList, CONSTRUCTION_COMPLETE, LAYER_GROUND,
};
use iron_dunes_logic::physics::ALLOW_BOUNCE;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::{Phase, UPDATE_SLEEP_FOREVER};
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::sides::{SidesInfo, SidesList};

mod common;
mod templates;

mod aircraft;
mod combat;
mod contain;
mod creation;
mod death;
mod movement;
mod orders;
mod scripts;
mod supply;
mod updates;

use common::*;
use templates::OBJECTS;
