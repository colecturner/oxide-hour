//! Object tests: one test binary for the logic of objects, split by topic.
//!
//! Every test builds a small game from the INI in [`templates`] with
//! [`common::new_game`], makes objects and runs frames, then checks what the
//! original engine would have done. Shared set-up lives in [`common`].

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::art::ArtLibrary;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::locomotor::{
    BIGNUM, IS_CLOSE_ENOUGH_DIST_3D, OFFSET_INCREASING, PRECISE_Z_POS,
};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, Helper, ModuleKind, ModuleState};
use oxide_hour_logic::object::{
    new_object, NewObjectContext, Object, ObjectList, CONSTRUCTION_COMPLETE, LAYER_GROUND,
};
use oxide_hour_logic::physics::ALLOW_BOUNCE;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::update::{Phase, UPDATE_SLEEP_FOREVER};
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
