// Based on EA's SpecialPowerModule.cpp and ParticleUplinkCannonUpdate.cpp;
// see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Special powers' timers (`SpecialPowerModule`, which every special
//! power module derives from) and `ParticleUplinkCannonUpdate`, the
//! particle cannon's charge cycle around its power's timer.

use crate::art::condition_bit;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_data::module::{
    MissileLauncherBuildingUpdateModuleData, ParticleUplinkCannonUpdateModuleData,
    SpecialPowerModuleData,
};
use iron_dunes_data::special_power::{SpecialPowerStore, SpecialPowerTemplate};
use std::io;

const OBJECT_STATUS_SOLD: u128 = 1 << 19;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

/// `SpecialPowerModule`'s timer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SpecialPowerTimer {
    /// The power's template's name.
    pub power: Vec<u8>,
    pub available_on_frame: u32,
    pub paused_count: u32,
    pub paused_on_frame: u32,
    pub paused_percent: f32,
}

fn template<'a>(
    store: &'a SpecialPowerStore,
    data: &SpecialPowerModuleData,
) -> io::Result<&'a SpecialPowerTemplate> {
    data.special_power
        .as_deref()
        .and_then(|name| store.find(name))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a special power module without its special power",
            )
        })
}

fn shared_timer() -> io::Error {
    unsupported("a player's shared special power timer is not ported")
}

impl SpecialPowerTimer {
    /// The constructor: a power of an object not under construction
    /// starts recharging (`startPowerRecharge`: ready after its reload
    /// time), unless its timer is the player's, shared, which only a
    /// science or its use starts. One that starts paused pauses its
    /// countdown. The public timer is the UI's.
    pub(crate) fn new(
        store: &SpecialPowerStore,
        data: &SpecialPowerModuleData,
        status: u128,
        now: u32,
    ) -> io::Result<Self> {
        let power = template(store, data)?;
        let mut timer = Self {
            power: power.name.clone(),
            ..Self::default()
        };
        if status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 && !power.shared_synced_timer {
            timer.available_on_frame = now.wrapping_add(power.reload_time);
        }
        if data.starts_paused {
            timer.pause_countdown(power, now)?;
        }
        Ok(timer)
    }

    /// `isReady`: unpaused and past its available frame.
    fn is_ready(&self, power: &SpecialPowerTemplate, now: u32) -> io::Result<bool> {
        if power.shared_synced_timer {
            return Err(shared_timer());
        }
        Ok(self.paused_count == 0 && now >= self.available_on_frame)
    }

    /// `getPercentReady`.
    fn percent_ready(&self, power: &SpecialPowerTemplate, now: u32) -> io::Result<f32> {
        if self.paused_count > 0 && self.paused_percent == 1.0 {
            return Ok(0.99999);
        }
        if self.is_ready(power, now)? {
            return Ok(1.0);
        }
        if self.paused_count > 0 {
            return Ok(self.paused_percent);
        }
        let left = self.available_on_frame.wrapping_sub(now);
        Ok(1.0 - (left as f32 / power.reload_time as f32))
    }

    /// `pauseCountdown(TRUE)`: the first pause records its frame and
    /// percent.
    fn pause_countdown(&mut self, power: &SpecialPowerTemplate, now: u32) -> io::Result<()> {
        if self.paused_count == 0 {
            self.paused_on_frame = now;
            self.paused_percent = self.percent_ready(power, now)?;
        }
        self.paused_count += 1;
        Ok(())
    }

    /// `getReadyFrame`: a paused or disabled power's is later by the
    /// frames since it paused.
    fn ready_frame(
        &self,
        power: &SpecialPowerTemplate,
        disabled: bool,
        now: u32,
    ) -> io::Result<u32> {
        if power.shared_synced_timer {
            return Err(shared_timer());
        }
        Ok(if self.paused_count > 0 || disabled {
            let paused = now.wrapping_sub(self.paused_on_frame);
            self.available_on_frame.wrapping_add(paused)
        } else {
            self.available_on_frame
        })
    }
}

/// `PUCStatus`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum UplinkStatus {
    #[default]
    Idle,
    Charging,
    Preparing,
    AlmostReady,
    ReadyToFire,
    Packing,
}

/// `ParticleUplinkCannonUpdate`'s state. No attack is started (only a
/// command initiates one), so its laser and swath stay unborn.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Uplink {
    pub status: UplinkStatus,
    pub invalid_settings: bool,
    /// The object's module with its power, which `onObjectCreated`
    /// finds.
    pub special_power_module: Option<usize>,
}

/// `ParticleUplinkCannonUpdate::onObjectCreated`: without a power its
/// settings are invalid; otherwise it finds the object's special power
/// module for it (the first one whose power is the same). Its connector
/// and laser origin positions and its sounds are only the client's
/// effects'.
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
) -> io::Result<()> {
    let o = &mut list.objects[object];
    let found = data.special_power.as_ref().map(|name| {
        o.modules
            .iter()
            .position(|m| matches!(&m.state, ModuleState::SpecialPower(t) if &t.power == name))
    });
    let ModuleState::Uplink(uplink) = &mut o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    match found {
        None => uplink.invalid_settings = true,
        Some(None) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a particle cannon without its special power module",
            ))
        }
        Some(Some(m)) => uplink.special_power_module = Some(m),
    }
    Ok(())
}

/// `ParticleUplinkCannonUpdate::update`, every frame: nothing with
/// invalid settings, sold (a busy sold cannon's going idle and killing its
/// effects is not ported), under construction or effectively dead.
/// Otherwise its power's ready frame (now, when ready) less its ready
/// delay, then its antenna raising, then its charging time (in unsigned
/// frames) give its status: ready to fire, almost ready, preparing or
/// charging once each has come; before that an idle one stays idle, one
/// almost ready stays so, and one ready to fire (its timer reset) packs.
/// Each status sets its model conditions (unpacking, deployed or
/// packing); its sounds and the effects shown while the local player
/// sees it are the client's.
pub(crate) fn update_uplink(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &ParticleUplinkCannonUpdateModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    let ModuleState::Uplink(uplink) = &o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    if uplink.invalid_settings {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & OBJECT_STATUS_SOLD != 0 {
        if uplink.status != UplinkStatus::Idle {
            return Err(unsupported(
                "a sold particle cannon's effects are not ported",
            ));
        }
        return Ok(UPDATE_SLEEP_NONE);
    }
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 || o.effectively_dead {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let m = uplink.special_power_module.expect("a special power module");
    let ModuleState::SpecialPower(timer) = &o.modules[m].state else {
        unreachable!("a special power module");
    };
    let power = ctx
        .special_powers
        .find(&timer.power)
        .expect("a special power template");
    let now = ctx.frame;
    let ready = if timer.is_ready(power, now)? {
        now
    } else {
        timer.ready_frame(power, o.disabled_mask != 0, now)?
    };
    let almost_ready = ready.wrapping_sub(data.ready_delay_frames);
    let raise_antenna = almost_ready.wrapping_sub(data.raise_antenna_frames);
    let begin_charge = raise_antenna.wrapping_sub(data.begin_charge_frames);
    let status = uplink.status;
    let new_status = if ready <= now {
        UplinkStatus::ReadyToFire
    } else if almost_ready <= now {
        UplinkStatus::AlmostReady
    } else if raise_antenna <= now {
        UplinkStatus::Preparing
    } else if begin_charge <= now {
        UplinkStatus::Charging
    } else if status == UplinkStatus::ReadyToFire {
        UplinkStatus::Packing
    } else {
        status
    };
    set_logical_status(list, object, module, new_status);
    Ok(UPDATE_SLEEP_NONE)
}

/// `ParticleUplinkCannonUpdate::setLogicalStatus`: the new status's
/// model conditions.
fn set_logical_status(list: &mut ObjectList, object: usize, module: usize, status: UplinkStatus) {
    let o = &mut list.objects[object];
    let ModuleState::Uplink(uplink) = &mut o.modules[module].state else {
        unreachable!("a ParticleUplinkCannonUpdate");
    };
    if uplink.status == status {
        return;
    }
    uplink.status = status;
    let (packing, unpacking, deployed) = (
        condition_bit("PACKING"),
        condition_bit("UNPACKING"),
        condition_bit("DEPLOYED"),
    );
    let (clear, set) = match status {
        UplinkStatus::Idle => (packing | unpacking | deployed, 0),
        UplinkStatus::Charging => (0, 0),
        UplinkStatus::Preparing => (packing | deployed, unpacking),
        UplinkStatus::AlmostReady | UplinkStatus::ReadyToFire => (packing | unpacking, deployed),
        UplinkStatus::Packing => (unpacking | deployed, packing),
    };
    o.module_conditions = (o.module_conditions & !clear) | set;
}

/// `MissileLauncherBuildingUpdate`'s `DoorStateType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DoorState {
    #[default]
    Closed,
    Opening,
    Open,
    WaitingToClose,
    Closing,
}

/// `MissileLauncherBuildingUpdate`'s state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MissileLauncherState {
    pub door_state: DoorState,
    pub timeout_state: DoorState,
    pub timeout_frame: u32,
    pub special_power_module: Option<usize>,
}

/// `switchToState`: the door's model conditions, effects and sounds are
/// the client's. An opening door times out a frame before the power is
/// ready, and a closing door within half the time to it. Waiting to close
/// follows the power's use, and closing that wait, neither of which is
/// reached without firing; they are kept for when firing is ported.
fn switch_door(
    state: &mut MissileLauncherState,
    dst: DoorState,
    data: &MissileLauncherBuildingUpdateModuleData,
    ready_frame: u32,
    now: u32,
) {
    if state.door_state == dst {
        return;
    }
    match dst {
        DoorState::Closed => {
            state.timeout_frame = 0;
            state.timeout_state = DoorState::Closed;
        }
        DoorState::Opening => {
            state.timeout_frame = ready_frame.wrapping_sub(1);
            state.timeout_state = DoorState::Open;
        }
        DoorState::Open => {
            state.timeout_frame = 0;
            state.timeout_state = DoorState::Open;
        }
        DoorState::WaitingToClose => {
            state.timeout_frame = now + data.door_wait_open_time;
            state.timeout_state = DoorState::Closing;
        }
        DoorState::Closing => {
            state.timeout_frame = now + data.door_closing_time;
            let delta = ready_frame.wrapping_sub(now) as i32;
            let half = now.wrapping_add_signed(delta / 2);
            if state.timeout_frame > half {
                state.timeout_frame = half;
            }
            state.timeout_state = DoorState::Closed;
        }
    }
    state.door_state = dst;
}

/// `MissileLauncherBuildingUpdate::update`, every frame: nothing under
/// construction. It finds its power's module the first time, by the
/// power's template; a door past its timeout changes, one that is not open
/// when the power is ready pops open, and a closed one starts opening its
/// open time before the power will be ready.
pub(crate) fn update_missile_launcher(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &MissileLauncherBuildingUpdateModuleData,
) -> io::Result<u32> {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let ModuleState::MissileLauncher(state) = &o.modules[module].state else {
        unreachable!("a MissileLauncherBuildingUpdate");
    };
    let mut state = state.clone();
    if state.special_power_module.is_none() {
        let wanted = data
            .special_power
            .as_deref()
            .and_then(|name| ctx.special_powers.find(name));
        state.special_power_module = wanted.and_then(|wanted| {
            o.modules.iter().position(
                |m| matches!(&m.state, ModuleState::SpecialPower(t) if t.power == wanted.name),
            )
        });
    }
    if let Some(m) = state.special_power_module {
        let ModuleState::SpecialPower(timer) = &o.modules[m].state else {
            unreachable!("a special power module");
        };
        let power = ctx
            .special_powers
            .find(&timer.power)
            .expect("a special power template");
        let now = ctx.frame;
        let ready_frame = timer.ready_frame(power, o.disabled_mask != 0, now)?;
        let when_to_start_opening = ready_frame.saturating_sub(data.door_open_time);
        if state.timeout_frame != 0 && now > state.timeout_frame {
            let dst = state.timeout_state;
            switch_door(&mut state, dst, data, ready_frame, now);
        }
        if state.door_state != DoorState::Open && timer.is_ready(power, now)? {
            switch_door(&mut state, DoorState::Open, data, ready_frame, now);
        } else if state.door_state == DoorState::Closed && now >= when_to_start_opening {
            switch_door(&mut state, DoorState::Opening, data, ready_frame, now);
        }
    }
    let ModuleState::MissileLauncher(s) = &mut list.objects[object].modules[module].state else {
        unreachable!("a MissileLauncherBuildingUpdate");
    };
    *s = state;
    Ok(UPDATE_SLEEP_NONE)
}
