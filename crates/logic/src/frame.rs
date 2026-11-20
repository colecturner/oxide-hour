// Based on EA's GameLogic.cpp, UpdateModule.h, Object.cpp and the update
// modules' own sources; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The objects' part of `GameLogic::update`: the sleepy update modules
//! whose frame has come, each object's disabledness, and the frame count.
//! Module updates that are not ported yet stop the frame with an error
//! naming the module.
use crate::ai;
use crate::ai_player;
use crate::bonefx;
use crate::contain;
use crate::deposit;
use crate::dispatch::misc::NetworkCrc;
use crate::heal;
use crate::horde;
use crate::module::{slow_death, ModuleKind, ModuleState, AI_UPDATE_MODULES};
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::ocl;
use crate::partition;
use crate::pathfind;
use crate::physics;
use crate::player::{Relationship, VICTORY_NOBUILDINGS, VICTORY_NOUNITS};
use crate::spawn;
use crate::stealth;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{ModuleData, DISABLED_HELD};
use iron_dunes_data::thing::KIND_OF_NAMES;
use std::io;

/// `DISABLED_UNDERPOWERED`, `DISABLED_EMP`, `DISABLED_HACKED` and
/// `DISABLED_SUBDUED`.
const DISABLED_HACKED: usize = 1;
const DISABLED_EMP: usize = 2;
const DISABLED_UNDERPOWERED: usize = 6;
const DISABLED_SUBDUED: usize = 10;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `DISABLEDMASK_ALL`.
const DISABLED_MASK_ALL: u32 = u32::MAX;

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// The module's name, as its template gives it, or the helper's.
fn module_name(list: &ObjectList, ctx: &NewObjectContext<'_>, at: UpdateRef) -> String {
    module_name_in(list, ctx.things, at).into_owned()
}

/// [`module_name`] borrowed from the templates where it can be (every
/// module the sleepy loop updates asks), without allocating.
fn module_name_in<'a>(
    list: &ObjectList,
    things: &'a iron_dunes_data::thing::ThingFactory,
    at: UpdateRef,
) -> std::borrow::Cow<'a, str> {
    let object = &list.objects[at.object];
    match object.modules[at.module].kind {
        ModuleKind::Behavior(i) => {
            let nuggets = &things.templates[object.template].behavior_modules;
            String::from_utf8_lossy(&nuggets[i].name)
        }
        ModuleKind::Helper(helper) => std::borrow::Cow::Borrowed(helper_name(helper)),
    }
}

/// A helper's name for [`module_name`]: `format!("{helper:?} helper")`.
fn helper_name(helper: crate::module::Helper) -> &'static str {
    use crate::module::Helper;
    match helper {
        Helper::SpecialModelCondition => "SpecialModelCondition helper",
        Helper::StatusDamage => "StatusDamage helper",
        Helper::SubdualDamage => "SubdualDamage helper",
        Helper::Repulsor => "Repulsor helper",
        Helper::Defection => "Defection helper",
        Helper::WeaponStatus => "WeaponStatus helper",
        Helper::FiringTracker => "FiringTracker helper",
        Helper::TempWeaponBonus => "TempWeaponBonus helper",
    }
}

/// `getDisabledTypesToProcess`: the disabled types under which the module
/// still updates. Most modules update only when the object is not
/// disabled.
fn disabled_types_to_process(list: &ObjectList, ctx: &NewObjectContext<'_>, at: UpdateRef) -> u32 {
    use crate::module::Helper;
    let object = &list.objects[at.object];
    let ModuleKind::Behavior(i) = object.modules[at.module].kind else {
        return match object.modules[at.module].kind {
            ModuleKind::Helper(
                Helper::FiringTracker
                | Helper::Defection
                | Helper::SubdualDamage
                | Helper::TempWeaponBonus
                | Helper::StatusDamage,
            ) => DISABLED_MASK_ALL,
            _ => 0,
        };
    };
    let name = ctx.things.templates[object.template].behavior_modules[i]
        .name
        .as_slice();
    let data = module_data(list, ctx, at.object, at.module);
    if let Some(ModuleData::ProductionUpdate(d)) = data {
        return d.disabled_types_to_process as u32;
    }
    if data.is_some_and(|d| slow_death(d).is_some()) {
        return DISABLED_MASK_ALL;
    }
    let held = 1 << DISABLED_HELD;
    if AI_UPDATE_MODULES.contains(&name) {
        return held;
    }
    match name {
        b"CountermeasuresBehavior"
        | b"AutoHealBehavior"
        | b"StealthUpdate"
        | b"StealthDetectorUpdate" => held,
        b"BaseRegenerateUpdate" => 1 << DISABLED_UNDERPOWERED,
        b"OCLUpdate"
        | b"PoisonedBehavior"
        | b"PropagandaTowerBehavior"
        | b"PhysicsBehavior"
        | b"RailroadBehavior" => DISABLED_MASK_ALL,
        b"ParticleUplinkCannonUpdate"
        | b"SpectreGunshipUpdate"
        | b"SpectreGunshipDeploymentUpdate" => {
            1 << DISABLED_SUBDUED
                | 1 << DISABLED_UNDERPOWERED
                | 1 << DISABLED_EMP
                | 1 << DISABLED_HACKED
        }
        _ => 0,
    }
}

/// A module's `update`, returning how long it sleeps.
fn update_module(
    list: &mut ObjectList,
    at: UpdateRef,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<u32> {
    let data = module_data(list, ctx, at.object, at.module);
    let things = ctx.things;
    match &*module_name_in(list, things, at) {
        // TransportAIUpdate only adds orders for its passengers.
        "AIUpdateInterface" | "TransportAIUpdate" => {
            return ai::update(list, ctx, at.object, at.module)
        }
        // WanderAIUpdate::update: standing still, it sets off somewhere
        // 5 to 50 off on each axis; it never sleeps.
        "WanderAIUpdate" => {
            let idle = match &list.objects[at.object].modules[at.module].state {
                ModuleState::Ai(state) => state.is_idle(),
                _ => false,
            };
            if idle {
                let mut dest = list.objects[at.object].position;
                dest[0] += ctx.random.inclusive_i32(5, 50) as f32;
                dest[1] += ctx.random.inclusive_i32(5, 50) as f32;
                ai::moving::ai_move_to_position(
                    list,
                    ctx,
                    at.object,
                    at.module,
                    dest,
                    crate::module::CommandSource::Ai,
                )?;
            }
            ai::update(list, ctx, at.object, at.module)?;
            return Ok(UPDATE_SLEEP_NONE);
        }
        "PhysicsBehavior" => return physics::update(list, ctx, at.object, at.module),
        "ProjectileStreamUpdate" => {
            return crate::projectile::update_stream(list, ctx, at.object, at.module)
        }
        "BaseRegenerateUpdate" => return base_regenerate(list, ctx, at),
        // RadiusDecalUpdate::update: once its attack has ended it drops the
        // decal and sleeps forever; until then it throbs the decal (a
        // client effect) every frame.
        "RadiusDecalUpdate" => {
            let ModuleState::RadiusDecal {
                kill_when_no_longer_attacking,
            } = list.objects[at.object].modules[at.module].state
            else {
                unreachable!("a RadiusDecalUpdate module");
            };
            let attacking = list.objects[at.object].status & status_bit!("IS_ATTACKING") != 0;
            return Ok(if kill_when_no_longer_attacking && !attacking {
                UPDATE_SLEEP_FOREVER
            } else {
                UPDATE_SLEEP_NONE
            });
        }
        // ObjectWeaponStatusHelper.h: adjustModelConditionForWeaponStatus
        // sets the drawable's firing conditions every frame in the final
        // phase. They are logic-visible: a container whose condition
        // changes redeploys its riders (`OpenContain::monitorConditionChanges`).
        "WeaponStatus helper" => {
            ai::attack::adjust_model_condition_for_weapon_status(list, ctx, at.object);
            return Ok(UPDATE_SLEEP_NONE);
        }
        // FiringTracker.cpp: the consecutive-shot conditions and the idle
        // reload timer run in the final phase.
        "FiringTracker helper" => return crate::firing_tracker::update(list, ctx, at.object),
        // TempWeaponBonusHelper.cpp: one that wakes has reached its timer
        // and clears the condition it granted.
        "TempWeaponBonus helper" => {
            return crate::frame_updates::update_temp_weapon_bonus(list, ctx, at.object, at.module)
        }
        // ObjectDefectionHelper.cpp: the timer runs in the Normal phase
        // among the other sleepy modules, not after them.
        "Defection helper" => return crate::capture::update_helper(list, at.object, ctx.frame),
        // ObjectSMCHelper::update: the special conditions end, and it
        // sleeps until a new one wakes it.
        "SpecialModelCondition helper" => {
            crate::dispatch::misc::clear_special_model_condition_states(list, at.object);
            return Ok(UPDATE_SLEEP_FOREVER);
        }
        "SubdualDamage helper" => {
            return crate::body::update_subdual_damage_helper(list, ctx, at.object, at.module)
        }
        "StatusDamage helper" => {
            return crate::body::update_status_damage_helper(list, ctx, at.object, at.module)
        }
        // ObjectRepulsorHelper.cpp: woken two seconds after the status was
        // set, it clears it.
        "Repulsor helper" => return Ok(crate::body::update_repulsor_helper(list, at.object)),
        _ => {}
    }
    match data {
        // TechBuildingBehavior.cpp: the captured model condition follows
        // whether a playable side controls the building (a drawable
        // state); it then sleeps, pulsing its FX (a client effect) while
        // captured.
        Some(ModuleData::TechBuildingBehavior(d)) => {
            let player = controlling_player(list, ctx, at.object);
            let captured = ctx.players.players[player]
                .template
                .is_some_and(|t| ctx.player_templates.templates[t].playable_side);
            Ok(if d.pulse_fx.is_some() && d.pulse_fx_rate > 0 && captured {
                d.pulse_fx_rate
            } else {
                UPDATE_SLEEP_FOREVER
            })
        }
        // GenerateMinefieldBehavior.cpp: an upgradable field watches, every
        // frame once generated, for the object's EMP mine upgrade.
        Some(ModuleData::GenerateMinefieldBehavior(d)) => {
            crate::minefield::update_generate_minefield(list, ctx, at.object, at.module, d)
        }
        // HealContain.cpp and TunnelContain.cpp, with OpenContain's update:
        // an empty container's door closes (contain::update_door) and no
        // one waits to enter or exit; its model condition changes redeploy
        // only occupants. It updates every frame.
        // RepairDockUpdate.cpp has no update of its own.
        Some(
            ModuleData::SupplyWarehouseDockUpdate(_)
            | ModuleData::SupplyCenterDockUpdate(_)
            | ModuleData::RepairDockUpdate(_),
        ) => Ok(crate::dock::update(list, at.object, at.module)),
        // SupplyWarehouseCripplingBehavior.cpp: damage sleeps it for the
        // suppression interval; then it heals and sleeps a delay at a time.
        Some(ModuleData::SupplyWarehouseCripplingBehavior(_)) => {
            crate::body::update_supply_warehouse_crippling(list, ctx, at.object, at.module)
        }
        // A railed transport's dock (RailedTransportDockUpdate.cpp)
        // unloads only once told to, which nothing does yet.
        Some(ModuleData::RailedTransportDockUpdate(_)) => Ok(UPDATE_SLEEP_NONE),
        Some(ModuleData::FlightDeckBehavior(d)) => {
            crate::flight_deck::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::ToppleUpdate(d)) => {
            crate::topple::update(list, ctx, at.object, at.module, d)
        }
        // StructureCollapseUpdate.cpp: the pause, the fall, its phases and
        // the final one, then asleep forever.
        Some(ModuleData::StructureCollapseUpdate(d)) => {
            crate::death::update_structure_collapse(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::StructureToppleUpdate(d)) => {
            crate::structure_topple::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::TensileFormationUpdate(_)) => {
            crate::tensile::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::RailedTransportAiUpdate(d)) => {
            ai::update_railed_transport(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::JetAiUpdate(d)) => ai::jet::update_jet(list, ctx, at.object, at.module, d),
        Some(ModuleData::MissileAiUpdate(d)) => {
            ai::missile::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::NeutronMissileUpdate(d)) => {
            ai::missile::update_neutron(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::DozerAiUpdate(d)) => ai::update_dozer(list, ctx, at.object, at.module, d),
        Some(ModuleData::WorkerAiUpdate(d)) => {
            ai::update_worker(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::SupplyTruckAiUpdate(_)) => {
            ai::update_supply_truck(list, ctx, at.object, at.module)
        }
        // DeletionUpdate.cpp: destroyed, not killed, as its time is up.
        Some(ModuleData::DeletionUpdate(_)) => {
            crate::destroy::destroy_object(list, ctx, at.object)?;
            Ok(UPDATE_SLEEP_FOREVER)
        }
        Some(ModuleData::StickyBombUpdate(d)) => {
            crate::sticky_bomb::update(list, ctx, at.object, at.module, d)
        }
        // LifetimeUpdate.cpp: killed, not destroyed, as its time is up.
        Some(ModuleData::LifetimeUpdate(_)) => {
            crate::death::kill(list, ctx, at.object)?;
            Ok(UPDATE_SLEEP_FOREVER)
        }
        Some(ModuleData::AssaultTransportAiUpdate(_)) => {
            ai::update_assault_transport(list, ctx, at.object, at.module)
        }
        Some(ModuleData::DeliverPayloadAiUpdate(_)) => {
            ai::deliver::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::DeployStyleAiUpdate(d)) => {
            ai::deploy::update_deploy_style(list, ctx, at.object, at.module, d)
        }
        // HackInternetAIUpdate.cpp: once the base machine is idle, a
        // command kept while hacking runs; then the AI update. It must
        // not sleep.
        Some(ModuleData::HackInternetAiUpdate(_)) => {
            ai::hack::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::ChinookAiUpdate(_)) => {
            ai::chinook::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::OCLUpdate(d)) => ocl::update(list, ctx, at.object, at.module, d),
        Some(ModuleData::StealthDetectorUpdate(d)) => {
            stealth::update_detector(list, ctx, at.object, d)
        }
        Some(ModuleData::GrantStealthBehavior(d)) => {
            crate::frame_updates::update_grant_stealth(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::WeaponBonusUpdate(d)) => {
            crate::frame_updates::update_weapon_bonus(list, ctx, at.object, d)
        }
        Some(ModuleData::OverchargeBehavior(d)) => {
            crate::frame_updates::update_overcharge(list, ctx, at.object, at.module, d)
        }
        // PowerPlantUpdate.cpp: the rods are extended (POWER_PLANT_UPGRADED)
        // and the update sleeps forever.
        Some(ModuleData::PowerPlantUpdate(_)) => Ok(crate::frame_updates::update_power_plant(
            list, at.object, at.module,
        )),
        Some(ModuleData::SpyVisionUpdate(_)) => {
            crate::frame_updates::update_spy_vision(list, ctx, at.object, at.module)
        }
        Some(ModuleData::ProneUpdate(_)) => {
            crate::frame_updates::update_prone(list, at.object, at.module)
        }
        Some(ModuleData::DumbProjectileBehavior(d)) => {
            crate::projectile::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::HeightDieUpdate(d)) => {
            crate::projectile::update_height_die(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::SmartBombTargetHomingUpdate(d)) => {
            ai::deliver::update_smart_bomb(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::StealthUpdate(d)) => stealth::update(list, ctx, at.object, at.module, d),
        Some(ModuleData::BridgeBehavior(d)) => {
            crate::bridge::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::CommandButtonHuntUpdate(d)) => {
            crate::command_button::hunt_update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::FireWeaponUpdate(d)) => {
            crate::weapon::update_fire_weapon(list, ctx, at.object, at.module, d)?;
            Ok(UPDATE_SLEEP_NONE)
        }
        Some(ModuleData::CheckpointUpdate(_)) => {
            crate::checkpoint::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::PilotFindVehicleUpdate(d)) => {
            crate::checkpoint::update_pilot(list, ctx, at.object, at.module, d)
        }
        // EnemyNearUpdate.cpp: every scan delay it looks for the closest
        // enemy it can see within its vision range; whether one is near
        // sets the drawable's condition. Every frame.
        Some(ModuleData::EnemyNearUpdate(d)) => {
            let ModuleState::EnemyNear {
                enemy_scan_delay, ..
            } = list.objects[at.object].modules[at.module].state
            else {
                unreachable!("an EnemyNearUpdate");
            };
            let delay = if enemy_scan_delay == 0 {
                let range = list.objects[at.object].vision_range;
                let enemy = ai::find_closest_enemy(list, ctx, at.object, range)?;
                let ModuleState::EnemyNear { enemy_near, .. } =
                    &mut list.objects[at.object].modules[at.module].state
                else {
                    unreachable!("an EnemyNearUpdate");
                };
                let was_near = std::mem::replace(enemy_near, enemy.is_some());
                // The art switches to `ENEMYNEAR` as an enemy comes near
                // and back as none is.
                let bit = crate::art::condition_bit("ENEMYNEAR");
                match (was_near, enemy.is_some()) {
                    (false, true) => list.objects[at.object].module_conditions |= bit,
                    (true, false) => list.objects[at.object].module_conditions &= !bit,
                    _ => {}
                }
                d.enemy_scan_delay_time
            } else {
                enemy_scan_delay - 1
            };
            let ModuleState::EnemyNear {
                enemy_scan_delay, ..
            } = &mut list.objects[at.object].modules[at.module].state
            else {
                unreachable!("an EnemyNearUpdate");
            };
            *enemy_scan_delay = delay;
            Ok(UPDATE_SLEEP_NONE)
        }
        // SpectreGunshipUpdate.cpp.
        Some(ModuleData::SpectreGunshipUpdate(d)) => {
            crate::spectre::gunship_update(list, ctx, at.object, at.module, d)
        }
        // SpectreGunshipDeploymentUpdate.cpp.
        Some(ModuleData::SpectreGunshipDeploymentUpdate(_)) => {
            crate::spectre::deployment_update(list, at.object)
        }
        Some(ModuleData::FireWeaponWhenDamagedBehavior(_)) => {
            crate::weapon::update_fire_when_damaged(list, ctx, at.object, at.module)
        }
        Some(ModuleData::EMPUpdate(d)) => {
            crate::frame_updates::update_emp(list, ctx, at.object, at.module, d)
        }
        // EMPUpdate.cpp's LeafletDropBehavior: fire its client effect once,
        // sleep forever until `Delay` has passed, then disable enemies every
        // frame.
        Some(ModuleData::LeafletDropBehavior(d)) => {
            crate::leaflet::update(list, ctx, at.object, at.module, d)
        }
        // FloatUpdate.cpp: enabled, the object snaps to the water's
        // height at its point, whatever `isUnderwater` answers; the
        // original then leaves `waterZ` untouched when there is no water
        // handle, so the port deterministically uses zero there. The
        // bobbing is the drawable's. Every frame.
        Some(ModuleData::FloatUpdate(d)) => {
            if d.enabled {
                let [x, y, _] = list.objects[at.object].position;
                let water = match ctx.terrain {
                    Some(terrain) => terrain.water_height(x, y)?,
                    None => None,
                };
                let z = water.unwrap_or(0.0);
                crate::object::set_position(list, ctx, at.object, [x, y, z])?;
            }
            Ok(UPDATE_SLEEP_NONE)
        }
        // RadarUpdate.cpp: once its extension (begun by a radar upgrade)
        // has passed its done frame, it is complete; the extending and
        // extended conditions are the drawable's. Every frame.
        Some(ModuleData::RadarUpdate(_)) => {
            let ModuleState::Radar {
                extend_done_frame,
                extend_complete,
                ..
            } = &mut list.objects[at.object].modules[at.module].state
            else {
                unreachable!("a RadarUpdate");
            };
            if *extend_done_frame != 0 && !*extend_complete && ctx.frame > *extend_done_frame {
                *extend_complete = true;
                *extend_done_frame = 0;
            }
            Ok(UPDATE_SLEEP_NONE)
        }
        Some(ModuleData::DynamicGeometryInfoUpdate(d)) => {
            crate::frame_updates::update_geometry(list, at.object, at.module, d)
        }
        Some(ModuleData::FirestormDynamicGeometryInfoUpdate(d)) => {
            crate::frame_updates::update_firestorm(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::DynamicShroudClearingRangeUpdate(d)) => Ok(crate::shroud_range::update(
            list, ctx, at.object, at.module, d,
        )),
        Some(ModuleData::ParkingPlaceBehavior(d)) => {
            crate::parking_place::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::FireOCLAfterWeaponCooldownUpdate(d)) => {
            crate::module::fire_ocl::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::SpecialAbilityUpdate(d)) => {
            crate::special_ability::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::CleanupHazardUpdate(d)) => {
            heal::update_cleanup_hazard(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::PointDefenseLaserUpdate(d)) => {
            heal::update_point_defense_laser(list, ctx, at.object, at.module, d)
        }
        // AssistedTargetingUpdate.cpp: it looks up its laser templates,
        // then sleeps forever.
        Some(ModuleData::AssistedTargetingUpdate(_)) => Ok(UPDATE_SLEEP_FOREVER),
        Some(ModuleData::DemoTrapUpdate(d)) => {
            crate::demo_trap::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::SpawnBehavior(d)) => spawn::update(list, ctx, at.object, at.module, d),
        Some(ModuleData::SlavedUpdate(d)) => {
            spawn::update_slaved(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::BoneFXUpdate(d)) => bonefx::update(list, ctx, at.object, at.module, d),
        Some(ModuleData::CountermeasuresBehavior(d)) => {
            crate::countermeasures::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::MinefieldBehavior(d)) => {
            crate::minefield::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::FlammableUpdate(d)) => {
            crate::flammable::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::FireSpreadUpdate(d)) => {
            crate::firespread::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::SlowDeath(d)) => {
            crate::slow_death::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::RebuildHoleBehavior(d)) => {
            crate::rebuild_hole::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::BattleBusSlowDeath(d)) => {
            crate::slow_death::update_battle_bus(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::HelicopterSlowDeath(d)) => {
            crate::slow_death::update_helicopter(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::JetSlowDeath(d)) => {
            crate::slow_death::update_jet(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::NeutronMissileSlowDeath(d)) => {
            crate::slow_death::update_neutron_missile(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::PoisonedBehavior(d)) => {
            crate::poison::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::AutoHealBehavior(d)) => {
            heal::update_auto_heal(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::AutoFindHealingUpdate(d)) => {
            heal::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::HordeUpdate(d)) => horde::update(list, ctx, at.object, at.module, d),
        Some(ModuleData::RailroadBehavior(_)) => {
            crate::railroad::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::QueueProductionExitUpdate(_)) => {
            Ok(spawn::update_queue_exit(list, at.object, at.module))
        }
        Some(ModuleData::BattlePlanUpdate(_)) => {
            crate::battle_plan::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::AnimationSteeringUpdate(d)) => {
            update_animation_steering(list, ctx, at, d.transition_frames)
        }
        Some(ModuleData::WaveGuideUpdate(d)) => {
            crate::wave_guide::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::ProductionUpdate(_)) => {
            crate::production::update(list, ctx, at.object, at.module)
        }
        Some(ModuleData::HijackerUpdate(d)) => {
            crate::collide::update_hijacker(list, ctx, at.object, at.module, d)
        }
        // BunkerBusterBehavior.cpp: record the AI's current victim in its
        // own `m_victimID` the first time it has one, and on every
        // frequency'th frame play the crash-through list on a missile
        // killing itself.
        Some(ModuleData::BunkerBusterBehavior(d)) => {
            let ai = crate::pathfind::ai_module(list, at.object);
            if ai.is_some()
                && d.crash_through_bunker_fx_frequency != 0
                && ctx.frame % d.crash_through_bunker_fx_frequency == 1
                && list.objects[at.object].status
                    & crate::ai::missile::OBJECT_STATUS_MISSILE_KILLING_SELF
                    != 0
            {
                crate::fx_events::record_fx_obj(
                    list,
                    ctx,
                    d.crash_through_bunker_fx,
                    crate::fx_events::FxCause::BunkerBusterCrash,
                    at.object,
                    0,
                );
            }
            let current = ai
                .and_then(
                    |module| match &list.objects[at.object].modules[module].state {
                        crate::module::ModuleState::Ai(ai) => list.find(ai.current_victim),
                        _ => None,
                    },
                )
                .map(|victim| list.objects[victim].id);
            let stored = match &mut list.objects[at.object].modules[at.module].state {
                crate::module::ModuleState::BunkerBuster { victim } => victim,
                _ => unreachable!("a BunkerBusterBehavior module"),
            };
            if *stored == crate::object::INVALID_ID {
                if let Some(current) = current {
                    *stored = current;
                }
            }
            Ok(UPDATE_SLEEP_NONE)
        }
        Some(ModuleData::MobMemberSlavedUpdate(_)) => {
            spawn::update_mob_member(list, ctx, at.object, at.module)
        }
        Some(ModuleData::PropagandaTowerBehavior(d)) => {
            crate::propaganda::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::MissileLauncherBuildingUpdate(d)) => {
            crate::special_power::update_missile_launcher(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::ParticleUplinkCannonUpdate(d)) => {
            crate::special_power::update_uplink(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::AutoDepositUpdate(d)) => {
            Ok(deposit::update(list, ctx, at.object, at.module, d))
        }
        Some(ModuleData::ParachuteContain(d)) => {
            crate::parachute::update(list, ctx, at.object, at.module, d)
        }
        Some(ModuleData::TransportContain(d)) => {
            contain::update_transport(list, ctx, at.object, at.module, d, contain::Kind::Transport)
        }
        // OverlordContain.cpp: TransportContain's update.
        Some(ModuleData::OverlordContain(d)) => {
            let kind = contain::Kind::Overlord(d);
            contain::update_transport(list, ctx, at.object, at.module, &d.transport, kind)
        }
        // RiderChangeContain.cpp: a bike being scuttled is killed once its
        // scuttle time passes, which needs a rider to have left it (not
        // ported), so its scuttle frame is unset; then TransportContain's
        // update.
        Some(ModuleData::RiderChangeContain(d)) => {
            let kind = contain::Kind::RiderChange(d);
            contain::update_transport(list, ctx, at.object, at.module, &d.transport, kind)
        }
        // InternetHackContain.cpp: TransportContain's update; only a rider
        // entering (which sets it hacking) differs.
        Some(ModuleData::InternetHackContain(d)) => contain::update_transport(
            list,
            ctx,
            at.object,
            at.module,
            &d.transport,
            contain::Kind::InternetHack,
        ),
        // HelixContain.cpp: the portable structure it carries follows it;
        // then TransportContain's update.
        Some(ModuleData::HelixContain(d)) => contain::update_transport(
            list,
            ctx,
            at.object,
            at.module,
            &d.transport,
            contain::Kind::Helix,
        ),
        Some(ModuleData::GarrisonContain(d)) => {
            contain::update_garrison(list, ctx, at.object, at.module, d)
        }
        // CaveContain.cpp: only OpenContain's update, its door, every frame.
        Some(ModuleData::CaveContain(_)) => {
            contain::update_door(list, at.object, at.module);
            Ok(UPDATE_SLEEP_NONE)
        }
        Some(ModuleData::TunnelContain(d)) => {
            contain::update_tunnel(list, ctx, at.object, at.module, d)?;
            Ok(UPDATE_SLEEP_NONE)
        }
        Some(ModuleData::HealContain(d)) => {
            contain::update_heal(list, ctx, at.object, at.module, d)?;
            Ok(UPDATE_SLEEP_NONE)
        }
        _ => Err(unsupported(format!(
            "{}'s update is not ported",
            module_name(list, ctx, at)
        ))),
    }
}

/// `AnimationSteeringUpdate::update`: once its transition frame has
/// come, a straight object starting to turn (physics' turning) takes the
/// center-to-right or center-to-left condition for the minimum
/// transition time; a turn that stops (or reverses) goes back to center,
/// and back at center with no turn the conditions clear, at once ready
/// to turn again. The object always has a drawable. Every frame.
fn update_animation_steering(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    at: UpdateRef,
    transition_frames: u32,
) -> io::Result<u32> {
    use crate::ai::locomotion::{TURN_NEGATIVE, TURN_NONE, TURN_POSITIVE};
    use crate::art::condition_bit;
    let now = ctx.frame;
    let Some(turn) = physics::physics(list, ctx, at.object).map(|p| p.turning) else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    let ModuleState::AnimationSteering {
        current_turn_anim,
        next_transition_frame,
    } = list.objects[at.object].modules[at.module].state
    else {
        unreachable!("an AnimationSteeringUpdate");
    };
    if now < next_transition_frame {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let [center_to_right, center_to_left, right_to_center, left_to_center] = [
        "CENTER_TO_RIGHT",
        "CENTER_TO_LEFT",
        "RIGHT_TO_CENTER",
        "LEFT_TO_CENTER",
    ]
    .map(condition_bit);
    // The conditions cleared and set, and the next turn's state.
    let (clear, set, next) = match current_turn_anim {
        0 if turn == TURN_NEGATIVE => (0, center_to_right, Some(center_to_right)),
        0 if turn == TURN_POSITIVE => (0, center_to_left, Some(center_to_left)),
        c if c == center_to_right && turn != TURN_NEGATIVE => {
            (center_to_right, right_to_center, Some(right_to_center))
        }
        c if c == center_to_left && turn != TURN_POSITIVE => {
            (center_to_left, left_to_center, Some(left_to_center))
        }
        c if (c == left_to_center || c == right_to_center) && turn == TURN_NONE => {
            (left_to_center | right_to_center, 0, None)
        }
        _ => return Ok(UPDATE_SLEEP_NONE),
    };
    let o = &mut list.objects[at.object];
    o.module_conditions = (o.module_conditions & !clear) | set;
    o.modules[at.module].state = ModuleState::AnimationSteering {
        current_turn_anim: next.unwrap_or(0),
        next_transition_frame: if next.is_some() {
            now + transition_frames
        } else {
            now
        },
    };
    Ok(UPDATE_SLEEP_NONE)
}

/// `BaseRegenerateUpdate::update`: waits out construction, then sleeps
/// forever once sold or at full health (until damaged); otherwise it
/// heals itself 3 frames' worth of the base regeneration rate every 3
/// frames.
fn base_regenerate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    at: UpdateRef,
) -> io::Result<u32> {
    let object = &list.objects[at.object];
    if object.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if object.status & OBJECT_STATUS_SOLD != 0 {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let (health, max) = match object.body.map(|m| &object.modules[m].state) {
        Some(ModuleState::ActiveBody(body)) => (body.current_health, body.max_health),
        _ => (0.0, 0.0),
    };
    if health == max {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    const HEAL_RATE: u32 = 3;
    // `HEAL_RATE * (max * percent) / LOGICFRAMES_PER_SECOND`: retail folds the
    // two constants into one multiply by `0.1f` (0x67d0e3-0x67d0eb).
    let amount = (max * ctx.base_regen_health_percent_per_second) * 0.1;
    crate::body::attempt_healing(list, ctx, at.object, amount, Some(at.object))?;
    Ok(HEAL_RATE)
}

/// The sleepy update loop of `GameLogic::update`: while the soonest
/// module's frame has come, it updates (unless its object is disabled in
/// a way it does not process, when it waits a frame), then sleeps from
/// now, in its own phase, and the heap rebalances.
pub fn update_sleepy_modules(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let now = ctx.frame;
    while let Some(&at) = list.sleepy_updates.heap.first() {
        let update = list.objects[at.object].modules[at.module]
            .update
            .expect("an update module");
        if update.next_call_frame() > now {
            break;
        }
        let disabled = list.objects[at.object].disabled_mask;
        let mut sleep = UPDATE_SLEEP_NONE;
        if disabled == 0 || disabled & disabled_types_to_process(list, ctx, at) != 0 {
            // `m_curUpdateModule`, which makes the module's own
            // `setWakeFrame` calls during its update do nothing.
            list.sleepy_updates.current = Some(at);
            let started = crate::frame_profile::enabled().then(std::time::Instant::now);
            let result = update_module(list, at, ctx);
            if let Some(started) = started {
                crate::frame_profile::module(|| module_name(list, ctx, at), started);
            }
            list.sleepy_updates.current = None;
            sleep = result?.max(1);
        }
        let template = &ctx.things.templates[list.objects[at.object].template];
        let module = &mut list.objects[at.object].modules[at.module];
        let phase = module.update_phase(&template.behavior_modules);
        let update = module.update.as_mut().expect("an update module");
        update.set_next_call_frame(now.saturating_add(sleep), phase);
        list.sleepy_updates.rebalance(&mut list.objects, 0);
    }
    Ok(())
}

/// `Object::checkDisabledStatus` of each disabled object, in the object
/// list's order: a disabledness whose frame has come is cleared through
/// [`crate::properties::clear_disabled`], which unpauses the special powers,
/// clears a forever disabledness from the first rider, clears a weapons
/// spawner's slaves, and runs the no-disabledness edge.
pub fn check_disabled_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let now = ctx.frame;
    // `processDestroyList` clears an emptied slot's mask, so the slots in
    // use are every slot that can pass the test.
    let slots: Vec<usize> = list.slots().collect();
    for object in slots {
        if list.objects[object].disabled_mask == 0 {
            continue;
        }
        for disabled in 0..list.objects[object].disabled_till_frame.len() {
            if list.objects[object].disabled_mask & (1 << disabled) != 0
                && now >= list.objects[object].disabled_till_frame[disabled]
            {
                crate::properties::clear_disabled(list, object, disabled, ctx);
            }
        }
    }
    Ok(())
}

/// The mask bit of a `KindOf` name, as `MAKE_KINDOF_MASK` makes it.
fn kind_of_mask(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|&kind| kind == name)
        .expect("a KindOf name")
}

/// `ThePlayerTemplateStore->findPlayerTemplate(NAMEKEY("FactionCivilian"))`,
/// looked up once per frame as `cachePlayerPtrs` does.
fn civilian_template(ctx: &NewObjectContext<'_>) -> Option<usize> {
    ctx.player_templates.templates.iter().position(|template| {
        ctx.name_keys.key_to_name(template.name_key) == Some(&b"FactionCivilian"[..])
    })
}

/// `VictoryConditions::cachePlayerPtrs` leaves out the neutral player, a
/// player without a template, observers and the civilian faction. The
/// recorder's multiplayer gate and the cached pointer list are not
/// modelled; this list is walked in the player index order instead.
fn is_victory_player(
    ctx: &NewObjectContext<'_>,
    player: usize,
    civilian_template: Option<usize>,
) -> bool {
    if player == 0 {
        return false;
    }
    // `cachePlayerPtrs` picks the players once, at the start: one that
    // dies later (a self-destruct) is still checked and found defeated.
    let p = &ctx.players.players[player];
    if p.observer {
        return false;
    }
    p.template.is_some() && p.template != civilian_template
}

/// `VictoryConditions::areAllies`: both players must name the other's
/// default team as allied. A missing default team, half of the pair or a
/// player with no relationship entry counts as neutral.
fn are_allies(ctx: &NewObjectContext<'_>, p1: usize, p2: usize) -> bool {
    if p1 == p2 {
        return false;
    }
    let (Some(team1), Some(team2)) = (
        ctx.players.players[p1].default_team,
        ctx.players.players[p2].default_team,
    ) else {
        return false;
    };
    // `Player::getRelationship(const Team *)`: a team override first, then
    // the relationship to that team's controlling player, else neutral.
    let relationship = |from: usize, team: usize| {
        let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
        ctx.players.players[from]
            .team_relations
            .get(&team)
            .copied()
            .or_else(|| ctx.players.players[from].relations.get(&owner).copied())
            .unwrap_or(Relationship::Neutral)
    };
    relationship(p1, team2) == Relationship::Allies
        && relationship(p2, team1) == Relationship::Allies
}

/// `VictoryConditions::hasSinglePlayerBeenDefeated`: combined conditions
/// ask for any object that `hasAnyObjects` counts, units alone for a unit,
/// and buildings alone for a living undestroyed `MP_COUNT_FOR_VICTORY`
/// structure.
fn has_single_player_been_defeated(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
) -> bool {
    let conditions = ctx.players.victory_conditions;
    let no_units = conditions & VICTORY_NOUNITS != 0;
    let no_buildings = conditions & VICTORY_NOBUILDINGS != 0;
    if no_units && no_buildings {
        !crate::player::has_any_objects(list, ctx, player)
    } else if no_units {
        !crate::player::has_any_units(list, ctx, player)
    } else if no_buildings {
        let mask = kind_of_mask("STRUCTURE") | kind_of_mask("MP_COUNT_FOR_VICTORY");
        !ctx.players.players[player].has_any_buildings_with(list, ctx.teams, ctx.things, mask)
    } else {
        false
    }
}

/// `VictoryConditions::UPDATE`'s single-alliance scan and per-player
/// elimination pass, then the local player's own defeat. The client's
/// messages, sounds, radar and chat changes and the AI slots' last frames
/// are not ported. The scan
/// runs before eliminations, as in the original, and an already-defeated
/// player is not defeated again.
pub fn update_victory(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    // `VictoryConditions::update` returns at once outside a multiplayer game.
    if !ctx.players.victory_is_tracked() {
        return Ok(());
    }
    if ctx.players.victory_conditions & (VICTORY_NOUNITS | VICTORY_NOBUILDINGS) == 0 {
        return Ok(());
    }
    let civilian = civilian_template(ctx);
    if !ctx.players.single_alliance_remaining {
        let mut multiple_alliances = false;
        let mut alive: Option<usize> = None;
        for player in 1..ctx.players.player_count {
            if !is_victory_player(ctx, player, civilian) {
                continue;
            }
            if has_single_player_been_defeated(list, ctx, player) {
                continue;
            }
            if let Some(first) = alive {
                if !are_allies(ctx, first, player) {
                    multiple_alliances = true;
                    break;
                }
            } else {
                alive = Some(player);
            }
        }
        if !multiple_alliances {
            ctx.players.single_alliance_remaining = true;
            ctx.players.end_frame = ctx.frame;
        }
    }
    for player in 1..ctx.players.player_count {
        if !is_victory_player(ctx, player, civilian) {
            continue;
        }
        if !ctx.players.is_defeated[player] && has_single_player_been_defeated(list, ctx, player) {
            ctx.players.is_defeated[player] = true;
            // A defeat after the first frames reveals the whole map to the
            // defeated player for good.
            if ctx.frame > 1 {
                list.partition.reveal_map_for_player_permanently(player);
            }
            crate::player::Player::kill_player(list, ctx, player)?;
        }
    }
    // Then whether the local player has been eliminated, checked until it is.
    if !ctx.players.local_player_defeated {
        if let Some(local) = victory_local_player(ctx, civilian) {
            if has_single_player_been_defeated(list, ctx, local) {
                ctx.players.local_player_defeated = true;
            }
        }
    }
    Ok(())
}

/// `VictoryConditions::m_players[m_localSlotNum]`, or `None` for
/// `m_isObserver`: `cachePlayerPtrs` caches the local slot's player only when
/// it is one of the victory players, and otherwise marks the local machine
/// an observer.
fn victory_local_player(ctx: &NewObjectContext<'_>, civilian: Option<usize>) -> Option<usize> {
    let local = usize::try_from(ctx.players.local_slot_num).ok()?;
    (local < ctx.players.player_count && is_victory_player(ctx, local, civilian)).then_some(local)
}

/// `VictoryConditions::hasAchievedVictory`: once a single alliance is left,
/// a cached player still standing that is `player` or allied with it.
fn has_achieved_victory(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    civilian: Option<usize>,
) -> bool {
    ctx.players.single_alliance_remaining
        && (1..ctx.players.player_count).any(|other| {
            is_victory_player(ctx, other, civilian)
                && !has_single_player_been_defeated(list, ctx, other)
                && (other == player || are_allies(ctx, other, player))
        })
}

/// `VictoryConditions::isLocalAlliedVictory`, for the
/// `MULTIPLAYER_ALLIED_VICTORY` script condition. An observer never wins.
pub fn is_local_allied_victory(list: &ObjectList, ctx: &NewObjectContext<'_>) -> bool {
    let civilian = civilian_template(ctx);
    match victory_local_player(ctx, civilian) {
        Some(local) => has_achieved_victory(list, ctx, local, civilian),
        None => false,
    }
}

/// `VictoryConditions::isLocalAlliedDefeat` (`hasBeenDefeated` of the local
/// player), for `MULTIPLAYER_ALLIED_DEFEAT`. An observer sees a defeat as
/// soon as a single alliance is left.
pub fn is_local_allied_defeat(list: &ObjectList, ctx: &NewObjectContext<'_>) -> bool {
    let civilian = civilian_template(ctx);
    match victory_local_player(ctx, civilian) {
        Some(local) => {
            ctx.players.single_alliance_remaining
                && !has_achieved_victory(list, ctx, local, civilian)
        }
        None => ctx.players.single_alliance_remaining,
    }
}

/// `VictoryConditions::isLocalDefeat`: the local player was eliminated. An
/// observer never is.
pub fn is_local_defeat(ctx: &NewObjectContext<'_>) -> bool {
    victory_local_player(ctx, civilian_template(ctx)).is_some() && ctx.players.local_player_defeated
}

/// The replay frame hook: the recorder's command queue and the logic-CRC
/// interval. Retail runs the CRC at `m_frame % TheGameInfo->getCRCInterval()
/// == 0`, then `TheRecorder->UPDATE()` appends this frame's commands, then
/// `processCommandList` dispatches them (`reference/ea-GameLogic.cpp:
/// 3651-3693`).
pub struct FrameHooks<'a> {
    /// `TheCommandList`: messages to dispatch this frame, in FIFO order. The
    /// hook clears it after dispatch, as retail does at `:3795`.
    pub commands: Option<&'a mut crate::command_list::CommandList>,
    /// The playback schedule `RecorderClass::updatePlayback` advances.
    pub scheduled:
        Option<&'a mut std::collections::VecDeque<crate::command_list::ScheduledCommand>>,
    /// The CRC interval and history hook, `None` to skip the CRC.
    pub crc: Option<&'a mut LogicCrc>,
    /// `AI::m_aiData`'s `map.ini` override links, oldest first, for the AI
    /// section of the logic CRC (`reference/ea-AI.cpp:1001-1027`).
    pub ai_overrides: &'a [iron_dunes_data::ai_data::AiData],
    /// The loaded `AIData` the override chain ends with; `None` when the
    /// map has no overrides, so `ctx.ai_data` is that block.
    pub ai_base: Option<&'a iron_dunes_data::ai_data::AiData>,
}

/// `TheGameInfo->getCRCInterval()` for the frame hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogicCrc {
    pub interval: u32,
}

impl LogicCrc {
    pub fn new(interval: u32) -> Self {
        Self { interval }
    }
}

/// One `GameLogic::update`: scripts, the freeze check, terrain water, the
/// logic CRC and command dispatch, the sleepy updates, the pathfinder, the
/// players' AI, the build assistant's sell list, the partition manager, the
/// destroy list, delayed damage, victory, disabledness and the next frame.
///
/// The CRC is computed at retail's point, after the terrain update and
/// before the sleepy module updates (`reference/ea-GameLogic.cpp:3646-3693`).
/// A computed CRC is recorded in [`crate::dispatch::misc`] and posted as
/// `MSG_LOGIC_CRC(Integer, Boolean(playback=TRUE))`; it reaches the command
/// list for the next frame, matching `MessageStream::propagateMessages`'s
/// one-frame delay. The recorded `MSG_LOGIC_CRC` values from the replay file
/// are dispatched FIFO and compared by the `1095` handler.
pub fn update_frame(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    hooks: Option<&mut FrameHooks<'_>>,
) -> io::Result<()> {
    update_frame_with(list, ctx, hooks, None)
}

/// [`update_frame`] in a network game (opt-in; replays and skirmishes use
/// [`update_frame`]). The CRC computed at `hooks.crc`'s interval is left in
/// [`NetworkCrc::outgoing`] for the driver to send as `MSG_LOGIC_CRC(crc,
/// FALSE)` instead of being appended to the command list, and the frame's
/// commands are dispatched by
/// [`crate::dispatch::process_network_command_list`], which caches the
/// relayed CRCs and validates them (`reference/ea-GameLogic.cpp:2540-2605`,
/// `:3650-3693`).
pub fn update_network_frame(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    hooks: &mut FrameHooks<'_>,
    network_crc: &mut NetworkCrc,
) -> io::Result<()> {
    update_frame_with(list, ctx, Some(hooks), Some(network_crc))
}

fn update_frame_with(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    hooks: Option<&mut FrameHooks<'_>>,
    mut network_crc: Option<&mut NetworkCrc>,
) -> io::Result<()> {
    // The client's record holds one frame's effects.
    list.fx_events.clear();
    crate::frame_profile::begin();
    crate::script_engine::update(list, ctx)?;
    crate::frame_profile::phase("script");
    // Time frozen by a script, or by the view for its camera movement
    // (`reference/ea-GameLogic.cpp:3627-3640`): nothing else runs, and the
    // frame stays.
    if list.scripts.as_ref().is_some_and(|e| e.freeze_by_script)
        || crate::script_engine::time_frozen_by_view(list)
    {
        return Ok(());
    }
    // `TerrainLogic::update`: bridge damage states have not changed this frame now.
    list.bridge_damage_states_changed = false;
    // `TerrainLogic::update`'s changing water tables.
    crate::terrain::update_water(list, ctx)?;

    let mut computed_crc = None;
    if let Some(hooks) = hooks {
        if let Some(crc) = hooks.crc.as_deref_mut() {
            if crc.interval != 0 && ctx.frame.is_multiple_of(crc.interval) {
                let value = crate::logic_crc::logic_crc(
                    list,
                    ctx.weapons,
                    ctx.random,
                    ctx.players,
                    hooks.ai_base.unwrap_or(ctx.ai_data),
                    hooks.ai_overrides,
                    &mut |crc| crate::ai_crc::crc_ai_groups(&list.ai_groups, crc),
                );
                crate::dispatch::misc::record_crc(ctx.frame, value);
                match network_crc.as_deref_mut() {
                    Some(net) => net.outgoing = Some(value),
                    None => computed_crc = Some(value),
                }
            }
        }
        // `TheRecorder->UPDATE()` -> `updatePlayback`: queue this frame's
        // recorded commands, then dispatch the list (`GameLogic.cpp:3688-3693`).
        if let (Some(commands), Some(scheduled)) = (
            hooks.commands.as_deref_mut(),
            hooks.scheduled.as_deref_mut(),
        ) {
            crate::command_list::append_frame_commands(commands, scheduled, ctx.frame);
        }
        if let Some(commands) = hooks.commands.as_deref_mut() {
            match network_crc {
                Some(net) => {
                    crate::dispatch::process_network_command_list(list, ctx, commands, net)?
                }
                None => crate::dispatch::process_command_list(list, ctx, commands)?,
            }
            // `TheCommandList->reset()` at the end of the frame
            // (`reference/ea-GameLogic.cpp:3795`).
            commands.reset();
            if let Some(value) = computed_crc {
                let mut message = crate::command_list::GameMessage::new(
                    crate::command_list::MSG_LOGIC_CRC,
                    ctx.players.local as i32,
                );
                message
                    .append_integer_argument(value as i32)
                    .append_boolean_argument(true);
                commands.append(message);
            }
        }
    }

    // Not in retail: the port's secret unit coming up out of the ground,
    // only in a game that asked for it (nothing runs otherwise).
    crate::frame_profile::phase("crc_commands");
    crate::kaiju::update(list, ctx)?;
    // `ObjectDefectionHelper::update`: the helper is a Normal-phase sleepy
    // module, so it updates in its own phase, not after the whole loop.
    update_sleepy_modules(list, ctx)?;
    crate::frame_profile::phase("modules");
    pathfind::process_pathfind_queue(list, ctx, ctx.frame)?;
    crate::frame_profile::phase("pathfind_queue");
    ai_player::update_players(list, ctx)?;
    crate::frame_profile::phase("ai_players");
    // `TheBuildAssistant->UPDATE()`, after the AI and before the
    // partition manager.
    crate::sell::update_sell_list(list, ctx)?;
    partition::update(list, ctx)?;
    crate::frame_profile::phase("sell_partition");
    crate::destroy::process_destroy_list(list, ctx)?;
    crate::weapon::update_delayed_damage(list, ctx)?;
    update_victory(list, ctx)?;
    check_disabled_status(list, ctx)?;
    announce_pathfinding_failover(list, ctx.frame);
    crate::frame_profile::phase("rest");
    crate::frame_profile::end(ctx.frame);
    ctx.frame += 1;
    Ok(())
}

/// The message and cheer of `Pathfinder::forceCleanCells` (community
/// `AIPathfind.cpp:116-122`), for a failover this frame: the community
/// build prints the message, shows it in game and plays every player's
/// `AllCheerSound`.
fn announce_pathfinding_failover(list: &mut ObjectList, frame: u32) {
    if !std::mem::take(&mut list.pathfinder.failover.announce) {
        return;
    }
    eprintln!(
        "A pathfinding crash was prevented at frame {frame}, now switching to the crash fixed pathfinding."
    );
    list.fx_events
        .push(crate::fx_events::FxEvent::PathfindingFailover { frame });
    list.fx_events.push(crate::fx_events::FxEvent::MiscSoundAt {
        field: "AllCheerSound",
        position: None,
        player: None,
    });
}

/// The objects' part of one `GameLogic::update` without the replay hooks:
/// [`update_frame`] with no command list and no CRC. Existing scenario
/// callers keep this entry point.
pub fn update_objects(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    update_frame(list, ctx, None)
}

#[cfg(test)]
mod tests {
    use crate::module::Helper;

    /// The helpers' names are their `Debug` names, as `module_name` gave
    /// them when it formatted them.
    #[test]
    fn helper_names_are_their_debug_names() {
        for helper in [
            Helper::SpecialModelCondition,
            Helper::StatusDamage,
            Helper::SubdualDamage,
            Helper::Repulsor,
            Helper::Defection,
            Helper::WeaponStatus,
            Helper::FiringTracker,
            Helper::TempWeaponBonus,
        ] {
            assert_eq!(super::helper_name(helper), format!("{helper:?} helper"));
        }
    }
}
