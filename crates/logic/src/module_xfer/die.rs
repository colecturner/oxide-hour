// Based on EA's CreateCrateDie.cpp, CreateObjectDie.cpp, CrushDie.cpp,
// DamDie.cpp, DestroyDie.cpp, EjectPilotDie.cpp, FXListDie.cpp,
// KeepObjectDie.cpp, RebuildHoleExposeDie.cpp, SpecialPowerCompletionDie.cpp
// and UpgradeDie.cpp (each class's xfer), in Source/GameLogic/Object/Die/;
// see reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `Die` directory's module classes' `xfer`s.
use super::{die_module, upgrade_mux, ModuleXfer, ModuleXferArgs};
use crate::death::{SpecialPowerCompletion, StructureCollapse};
use crate::module::ModuleState;
use crate::object::INVALID_ID;
use crate::object_xfer::version;
use iron_dunes_core::xfer::{Xfer, XferMode};
use std::io;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"CreateCrateDie"
        | b"CreateObjectDie"
        | b"CrushDie"
        | b"DamDie"
        | b"DestroyDie"
        | b"EjectPilotDie"
        | b"KeepObjectDie"
        | b"RebuildHoleExposeDie"
        | b"UpgradeDie" => ModuleXfer::retail(plain_die),
        b"FXListDie" => ModuleXfer::with_extras(plain_die, fx_list_die_extras),
        b"SpecialPowerCompletionDie" => ModuleXfer::retail(special_power_completion_die),
        _ => return None,
    })
}

/// A class whose own `xfer` adds only its version to `DieModule::xfer`
/// (version 1 each): `CreateCrateDie` (`CreateCrateDie.cpp:271`),
/// `CreateObjectDie` (`CreateObjectDie.cpp:167`), `CrushDie`
/// (`CrushDie.cpp:226`), `DamDie` (`DamDie.cpp:127`), `DestroyDie`
/// (`DestroyDie.cpp:83`), `EjectPilotDie` (`EjectPilotDie.cpp:130`),
/// `FXListDie` (`FXListDie.cpp:115`), `KeepObjectDie`
/// (`KeepObjectDie.cpp:80`), `RebuildHoleExposeDie`
/// (`RebuildHoleExposeDie.cpp:209`) and `UpgradeDie` (`UpgradeDie.cpp:105`).
fn plain_die(xfer: &mut dyn Xfer, _args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    die_module(xfer)
}

/// `FXListDie`'s upgrade mux, which its `xfer` leaves out.
fn fx_list_die_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    if args.module().upgrade.is_some() {
        upgrade_mux(xfer, args)?;
    }
    Ok(())
}

/// `SpecialPowerCompletionDie::xfer` version 1
/// (`SpecialPowerCompletionDie.cpp:103`): the die module, `m_creatorID` and
/// `m_creatorSet`. The port makes the die's state (held as a
/// `StructureCollapse` that carries it) when `setCreator` is first called;
/// until then it is the constructor's `INVALID_ID` and false.
fn special_power_completion_die(
    xfer: &mut dyn Xfer,
    args: &mut ModuleXferArgs<'_, '_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    die_module(xfer)?;
    special_power_completion_fields(xfer, args.state())
}

fn special_power_completion_fields(xfer: &mut dyn Xfer, state: &mut ModuleState) -> io::Result<()> {
    let completion = match state {
        ModuleState::StructureCollapse(c) => c.special_power_completion,
        _ => None,
    };
    let mut creator = completion.map_or(INVALID_ID, |c| c.creator);
    let mut creator_set = completion.is_some_and(|c| c.creator_set);
    xfer.xfer_object_id(&mut creator)?;
    xfer.xfer_bool(&mut creator_set)?;
    if xfer.mode() == XferMode::Load {
        let loaded = SpecialPowerCompletion {
            creator,
            creator_set,
        };
        match state {
            ModuleState::StructureCollapse(c) => c.special_power_completion = Some(loaded),
            _ if creator_set || creator != INVALID_ID => {
                *state = ModuleState::StructureCollapse(Box::new(StructureCollapse {
                    special_power_completion: Some(loaded),
                    ..Default::default()
                }));
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;

    #[test]
    fn special_power_completion_round_trips() {
        let mut from = ModuleState::StructureCollapse(Box::new(StructureCollapse {
            special_power_completion: Some(SpecialPowerCompletion {
                creator: 42,
                creator_set: true,
            }),
            ..Default::default()
        }));
        let mut save = XferSave::new(Cursor::new(Vec::new()));
        special_power_completion_fields(&mut save, &mut from).unwrap();
        let bytes = save.into_inner().into_inner();
        let mut into = ModuleState::Unported;
        let mut load = XferLoad::new(Cursor::new(bytes.clone()));
        special_power_completion_fields(&mut load, &mut into).unwrap();
        assert_eq!(from, into);

        // The constructor's values load as no state.
        let mut none = ModuleState::Unported;
        let mut save = XferSave::new(Cursor::new(Vec::new()));
        special_power_completion_fields(&mut save, &mut none).unwrap();
        let mut load = XferLoad::new(Cursor::new(save.into_inner().into_inner()));
        special_power_completion_fields(&mut load, &mut none).unwrap();
        assert_eq!(none, ModuleState::Unported);
    }
}
