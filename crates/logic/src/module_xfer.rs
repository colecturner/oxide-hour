// Based on EA's Module.cpp (Module::xfer, ObjectModule::xfer),
// BehaviorModule.cpp, UpdateModule.cpp, DieModule.cpp, UpgradeModule.cpp
// (UpgradeModule::xfer, UpgradeMux::upgradeMuxXfer), BodyModule.cpp,
// CollideModule.cpp, CreateModule.cpp, DamageModule.cpp and
// ObjectHelper.cpp; see reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Each behavior module class's `xfer`, found by the class's name.
//!
//! A class's [`ModuleXfer::retail`] writes exactly retail's layout, the
//! base classes' parts included (the helpers below). What the port keeps
//! beyond that layout goes through [`ModuleXfer::extras`] into the port's
//! own block (see [`crate::object_xfer::xfer_object_extras`]).
//!
//! The classes are grouped by retail's directories, one file each:
//! `helpers` (the `ObjectHelper`s and `FiringTracker`), `ai` (the
//! `AIUpdateInterface` family and its locomotors and state machines),
//! `update`, `behavior`, `body`, `collide`, `contain`, `create`, `damage`,
//! `die`, `special_power` and `upgrade`.
use crate::module::{Module, ModuleState};
use crate::object::{NewObjectContext, Object, ObjectList};
use crate::object_xfer::{invalid, version};
use iron_dunes_core::xfer::{Xfer, XferMode};
use std::io;

mod ai;
mod behavior;
mod body;
mod collide;
mod contain;
mod create;
mod damage;
mod die;
mod helpers;
mod special_power;
mod update;
mod upgrade;

/// What a module's `xfer` works on: the module of the object in the list.
pub struct ModuleXferArgs<'l, 'c> {
    pub list: &'l mut ObjectList,
    pub ctx: &'l mut NewObjectContext<'c>,
    pub object: usize,
    pub module: usize,
}

impl ModuleXferArgs<'_, '_> {
    pub fn object(&mut self) -> &mut Object {
        &mut self.list.objects[self.object]
    }

    pub fn module(&mut self) -> &mut Module {
        &mut self.list.objects[self.object].modules[self.module]
    }

    pub fn state(&mut self) -> &mut ModuleState {
        &mut self.module().state
    }
}

/// One module's `xfer`.
pub type ModuleXferFn = fn(&mut dyn Xfer, &mut ModuleXferArgs<'_, '_>) -> io::Result<()>;

/// A module class's layouts: retail's, and the port's own extras.
#[derive(Clone, Copy)]
pub struct ModuleXfer {
    pub retail: ModuleXferFn,
    pub extras: Option<ModuleXferFn>,
}

impl ModuleXfer {
    pub const fn retail(retail: ModuleXferFn) -> Self {
        Self {
            retail,
            extras: None,
        }
    }

    pub const fn with_extras(retail: ModuleXferFn, extras: ModuleXferFn) -> Self {
        Self {
            retail,
            extras: Some(extras),
        }
    }
}

/// The class's layouts, if it has them yet.
pub fn module_xfer(class: &[u8]) -> Option<ModuleXfer> {
    helpers::lookup(class)
        .or_else(|| ai::lookup(class))
        .or_else(|| update::lookup(class))
        .or_else(|| behavior::lookup(class))
        .or_else(|| body::lookup(class))
        .or_else(|| collide::lookup(class))
        .or_else(|| contain::lookup(class))
        .or_else(|| create::lookup(class))
        .or_else(|| damage::lookup(class))
        .or_else(|| die::lookup(class))
        .or_else(|| special_power::lookup(class))
        .or_else(|| upgrade::lookup(class))
}

/// [`module_xfer`]'s retail layout alone.
pub fn module_xfer_fn(class: &[u8]) -> Option<ModuleXferFn> {
    module_xfer(class).map(|m| m.retail)
}

/// `Module::xfer`, `ObjectModule::xfer` and `BehaviorModule::xfer`: their
/// versions, from the most derived.
pub fn behavior_module(xfer: &mut dyn Xfer) -> io::Result<()> {
    version(xfer, 1)?; // BehaviorModule
    version(xfer, 1)?; // ObjectModule
    version(xfer, 1)?; // Module
    Ok(())
}

/// `UpdateModule::xfer` version 1: the behavior module, then
/// `m_nextCallFrameAndPhase`. A load that changes a listed module's
/// priority moves it in the sleepy heap.
pub fn update_module(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    let schedule = args
        .module()
        .update
        .as_mut()
        .ok_or_else(|| invalid("an update module without a schedule"))?;
    let before = schedule.next_call_frame_and_phase;
    let mut value = before;
    xfer.xfer_unsigned_int(&mut value)?;
    if xfer.mode() == XferMode::Load && value != before {
        schedule.next_call_frame_and_phase = value;
        let index = schedule.index_in_logic;
        if index >= 0 {
            let list = &mut *args.list;
            list.sleepy_updates
                .rebalance(&mut list.objects, index as usize);
        }
    }
    Ok(())
}

/// `ObjectHelper::xfer` version 1: an update module.
pub fn object_helper(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    update_module(xfer, args)
}

/// `DieModule::xfer` version 1.
pub fn die_module(xfer: &mut dyn Xfer) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)
}

/// `CollideModule::xfer` version 1.
pub fn collide_module(xfer: &mut dyn Xfer) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)
}

/// `DamageModule::xfer` version 1.
pub fn damage_module(xfer: &mut dyn Xfer) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)
}

/// `CreateModule::xfer` version 1: the behavior module, then
/// `m_needToRunOnBuildComplete`.
pub fn create_module(
    xfer: &mut dyn Xfer,
    need_to_run_on_build_complete: &mut bool,
) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    xfer.xfer_bool(need_to_run_on_build_complete)
}

/// `BodyModule::xfer` version 1: the behavior module, then
/// `m_damageScalar`.
pub fn body_module(xfer: &mut dyn Xfer, damage_scalar: &mut f32) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    xfer.xfer_real(damage_scalar)
}

/// `UpgradeMux::upgradeMuxXfer` version 1: `m_upgradeExecuted`.
pub fn upgrade_mux(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let mux = args
        .module()
        .upgrade
        .as_mut()
        .ok_or_else(|| invalid("an upgrade module without an upgrade mux"))?;
    xfer.xfer_bool(&mut mux.executed)
}

/// `UpgradeModule::xfer` version 1: the behavior module and the mux.
pub fn upgrade_module(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    behavior_module(xfer)?;
    upgrade_mux(xfer, args)
}
