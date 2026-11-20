//! Update modules run alone: what each does on its frames and when it sleeps
//! (turrets, OCL timers, healers, spawners and slaves, tunnels, demo traps,
//! radars, shroud ranges, scanners, bridges and the like).

use super::*;

#[test]
fn idle_turrets_sleep_until_the_mood_check_or_their_scan() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::pathfind;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 40,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let soldier = data.things.find_index(b"Soldier").unwrap();
    let made = new_object(&mut list, &mut ctx, soldier, player, 0).unwrap();
    let turrets = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai.turrets.clone()),
                _ => None,
            })
            .unwrap()
    };
    let scan = turrets(&list)[0].as_ref().unwrap().next_idle_scan;
    // Scans come 1 to 2 seconds out, after the mood check at frame 40.
    assert!((30..=60).contains(&scan));
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let [main, alt] = turrets(&list);
    let (main, alt) = (main.unwrap(), alt.unwrap());
    let wake = scan.min(40);
    assert_eq!((main.sleep_until, main.machine_sleep_till), (wake, wake));
    // The disabled turret sleeps forever.
    assert_eq!(
        alt.sleep_until,
        1 + iron_dunes_logic::update::UPDATE_SLEEP_FOREVER
    );
}

#[test]
fn an_ocl_update_starts_its_timer_with_a_logic_random_delay() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::module::ModuleState;
    use iron_dunes_logic::ocl::OclUpdate;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let spawner = data.things.find_index(b"Spawner").unwrap();
    let made = new_object(&mut list, &mut ctx, spawner, player, 0).unwrap();
    let mut expected = ctx.random.clone();
    let ocl = |list: &ObjectList| {
        list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ocl(o) => Some(o.clone()),
                _ => None,
            })
            .unwrap()
    };
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ocl(&list), OclUpdate::default());
    // First called on frame 1, which only starts the timer: 30 to 60
    // frames.
    update_objects(&mut list, &mut ctx).unwrap();
    let delay = expected.inclusive_i32(30, 60) as u32;
    assert_eq!(
        ocl(&list),
        OclUpdate {
            next_creation_frame: 1 + delay,
            timer_started_frame: 1,
            ..OclUpdate::default()
        }
    );
    assert_eq!(*ctx.random, expected);
    // When the timer is up it starts again; this list makes nothing.
    while ctx.frame <= 1 + delay {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(list.objects.len(), 1);
    let state = list.objects[made]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ocl(state) => Some(state),
            _ => None,
        });
    assert_eq!(state.unwrap().timer_started_frame, 1 + delay);
}

#[test]
fn a_dozer_goes_clear_mines_and_gets_bored() {
    use iron_dunes_logic::module::DozerIdle;
    run_frames(b"Dozer", 6, |list, made, frame| {
        let o = &list.objects[made];
        // The constructor's idle state wants mines cleared.
        assert_eq!(o.weapon_set_flags, 1 << 8);
        let idle = last_ai(o).dozer.clone().unwrap();
        // Listed as an idle worker from its first update, on frame 1.
        // Bored once idle more than 3 frames, on frame 4, it finds nothing
        // to do and starts again.
        assert_eq!(
            idle,
            DozerIdle {
                idle_too_long_timestamp: if frame > 4 { 4 } else { 0 },
                is_marked_as_idle: frame > 1,
                idle_player_number: if frame > 1 { 1 } else { 0 },
                build_task: None,
                repair_task: None,
                primary: iron_dunes_logic::module::DozerPrimary::Idle,
                goal: 0,
                goal_position: [0.0; 3],
            }
        );
    })
    .unwrap();
}

#[test]
fn a_deletion_update_destroys_its_object_when_its_time_is_up() {
    run_frames(b"Fading", 10, |list, made, frame| {
        // MinLifetime is 100 milliseconds, or 3 frames.
        let status = list.objects[made].status;
        let gone = status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED != 0;
        assert_eq!(gone, frame > 3, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn bone_fx_timers_draw_their_delays_from_the_logic_random_stream() {
    use iron_dunes_logic::bonefx::BoneFx;
    let timers = std::cell::RefCell::new(Vec::new());
    run_frames(b"Smokestack", 40, |list, made, _| {
        let state = list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::BoneFx(b) => Some(b.clone()),
                _ => None,
            })
            .unwrap();
        timers.borrow_mut().push(state);
    })
    .unwrap();
    // Replayed: on frame 1 the FX list's delay (3 to 6 frames) then the
    // OCL's (30) are drawn; the FX list's timer restarts each time it is
    // due. Nothing else draws (the object is made with the stream
    // untouched).
    let mut random = Random::new(1);
    let delay = |random: &mut Random, low: f32, high: f32| random.real_f32(low, high) as i32;
    let mut expected = BoneFx::default();
    let timers = timers.into_inner();
    assert_eq!(timers[0], expected);
    assert_eq!(timers[1], expected);
    for frame in 1..31 {
        if frame == 1 {
            expected.active = true;
            expected.next_fx_frame[0] = 1 + delay(&mut random, 3.0, 6.0);
            expected.next_ocl_frame[1] = 1 + delay(&mut random, 30.0, 30.0);
        }
        if expected.next_fx_frame[0] <= frame {
            expected.next_fx_frame[0] = frame + delay(&mut random, 3.0, 6.0);
        }
        assert_eq!(timers[frame as usize + 1], expected, "frame {frame}");
    }
    // The OCL's timer, 30 frames from frame 1, plays only once.
    assert_eq!(timers[32].next_ocl_frame[1], -1);
}

#[test]
fn countermeasures_sleep_until_their_upgrade_is_active() {
    run_frames(b"Flares", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Countermeasures(_)))
            .unwrap();
        // Loaded with its volleys; due on frame 1, then asleep for good
        // without the upgrade.
        assert_eq!(
            o.modules[module].state,
            ModuleState::Countermeasures(Box::new(
                iron_dunes_logic::countermeasures::Countermeasures {
                    available: 6,
                    ..Default::default()
                }
            ))
        );
        let next = schedule(o, module).unwrap().0;
        let expected = if frame > 1 { UPDATE_SLEEP_FOREVER } else { 1 };
        assert_eq!(next, expected, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn an_empty_transport_updates_every_frame() {
    run_frames(b"Humvee", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .unwrap();
        let ModuleState::Transport(contain) = &o.modules[module].state else {
            unreachable!()
        };
        // The payload (none) is made on the first update, on frame 1;
        // then it is due every frame.
        assert_eq!(contain.payload_created, frame > 1, "frame {frame}");
        assert!(contain.contained.is_empty());
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_idle_deploying_unit_stays_ready_to_move() {
    run_frames(b"Tomahawk", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        // Due every frame from frame 1, whatever its idle AI sleeps.
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_idle_hacker_updates_every_frame() {
    run_frames(b"Hacker", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .unwrap();
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_neutral_spawner_sets_its_slaves_times_and_waits() {
    use iron_dunes_logic::spawn::NONE_SPAWNED_YET;
    // Made on the neutral player's team, which does not spawn.
    let neutral = |players: &mut PlayerList| {
        players.players[1].default_team = players.players[0].default_team;
    };
    run_frames_with(b"Nest", 20, neutral, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)))
            .unwrap();
        let ModuleState::Spawn(spawn) = &o.modules[module].state else {
            unreachable!()
        };
        assert_eq!(spawn.spawn_count, NONE_SPAWNED_YET);
        if frame < 2 {
            assert!(spawn.replacement_times.is_empty());
            assert_eq!(spawn.frames_to_wait, 0);
        } else {
            // Without an initial burst, each slave's index. The check
            // runs on frame 1, then every half second.
            assert_eq!(spawn.replacement_times, [0, 1, 2]);
            let since = (frame - 2) as i32 % 15;
            assert_eq!(spawn.frames_to_wait, 15 - since, "frame {frame}");
        }
    })
    .unwrap();
}

/// `SITE`, whose tree has two spawn points: a quarter turn 10 to the
/// east, and 5 to the north.
fn site_w3d() -> Vec<u8> {
    let h = 0.5f32.sqrt();
    w3d_model(
        "SITE",
        &[
            ("SPAWNPOINT01", [10.0, 0.0, 2.0], [0.0, 0.0, h, h]),
            ("SPAWNPOINT02", [0.0, 5.0, 2.0], [0.0, 0.0, 0.0, 1.0]),
        ],
    )
}

#[test]
fn a_spawner_puts_its_slaves_on_its_spawn_points() {
    use iron_dunes_logic::spawn::NONE_SPAWNED_YET;
    let art = art_of("site", site_w3d());
    // GameData.ini makes the spawn points public, as the stock one does.
    art.borrow_mut().standard_public_bones = vec![b"SpawnPoint".to_vec()];
    run_frames_with_art(
        b"Site",
        40,
        |_| {},
        Some(&art),
        |list, made, frame| {
            let o = &list.objects[made];
            let module = o
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::Spawn(_)))
                .unwrap();
            let ModuleState::Spawn(spawn) = &o.modules[module].state else {
                unreachable!()
            };
            // The first check, on frame 1, makes the first slave; the next,
            // half a second on, the second; the third finds no free point.
            let made_by = match frame {
                0..=1 => 0,
                2..=16 => 1,
                _ => 2,
            };
            assert_eq!(spawn.spawn_ids.len(), made_by, "frame {frame}");
            let count = if made_by == 0 {
                NONE_SPAWNED_YET
            } else {
                made_by as u32
            };
            assert_eq!(spawn.spawn_count, count);
            // The times are set by the first update, on frame 1.
            let times = if frame < 2 { 0 } else { 3 - made_by };
            assert_eq!(spawn.replacement_times.len(), times);
            let expected = [
                ([10.0, 0.0, 0.0], std::f32::consts::FRAC_PI_2),
                ([0.0, 5.0, 0.0], 0.0),
            ];
            for (id, (at, angle)) in spawn.spawn_ids.iter().zip(expected) {
                let slave = &list.objects[list.find(*id).unwrap()];
                assert!(slave
                    .position
                    .iter()
                    .zip(at)
                    .all(|(a, b)| (a - b).abs() < 1e-5));
                assert!((slave.orientation - angle).abs() < 1e-5);
                assert_eq!(slave.producer, o.id);
                // Held, unselectable and enslaved.
                assert_ne!(slave.disabled_mask & 1 << 3, 0);
                assert_ne!(slave.status & 1 << 4, 0);
                let slaved = slave
                    .modules
                    .iter()
                    .find_map(|m| match m.state {
                        ModuleState::Slaved { slaver, .. } => Some(slaver),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(slaved, o.id);
            }
        },
    )
    .unwrap();
}

#[test]
fn a_dead_slave_is_replaced_later() {
    run_frames(b"FleetingSite", 10, |list, made, frame| {
        let o = &list.objects[made];
        let spawn = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Spawn(spawn) => Some(spawn),
                _ => None,
            })
            .unwrap();
        // Made on frame 1 to live a few frames; then its replacement's
        // time joins the two still to come.
        if frame == 10 {
            assert!(spawn.spawn_ids.is_empty());
            assert_eq!(spawn.spawn_count, 0);
            assert_eq!(spawn.replacement_times.len(), 3);
            assert!(*spawn.replacement_times.last().unwrap() > 30);
        }
    })
    .unwrap();
}

#[test]
fn a_dying_spawner_kills_the_slaves_that_need_it_and_frees_them() {
    let art = art_of("site", site_w3d());
    art.borrow_mut().standard_public_bones = vec![b"SpawnPoint".to_vec()];
    let slave = std::cell::Cell::new(None);
    run_frames_with_art(
        b"DoomedSite",
        12,
        |_| {},
        Some(&art),
        |list, made, frame| {
            let o = &list.objects[made];
            if frame == 2 {
                let spawn = o
                    .modules
                    .iter()
                    .find_map(|m| match &m.state {
                        ModuleState::Spawn(spawn) => Some(spawn),
                        _ => None,
                    })
                    .unwrap();
                slave.set(list.find(spawn.spawn_ids[0]));
            }
            if frame == 12 {
                assert!(o.effectively_dead);
                let s = &list.objects[slave.get().unwrap()];
                assert!(s.effectively_dead);
                assert_eq!(s.producer, 0);
                let slaver = s
                    .modules
                    .iter()
                    .find_map(|m| match m.state {
                        ModuleState::Slaved { slaver, .. } => Some(slaver),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(slaver, 0);
                assert_eq!(s.status & 1 << 4, 0);
            }
        },
    )
    .unwrap();
}

#[test]
fn an_empty_tunnel_updates_every_frame() {
    run_frames(b"Tunnel", 4, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.kind, ModuleKind::Behavior(_)) && m.update.is_some())
            .unwrap();
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_idle_terrorist_touching_a_vehicle_does_not_convert_it() {
    use iron_dunes_logic::partition;
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let terrorist = data.things.find_index(b"Terrorist").unwrap();
    let jeep = data.things.find_index(b"Jeep").unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let a = new_object(&mut list, &mut ctx, terrorist, player, 0).unwrap();
    let b = new_object(&mut list, &mut ctx, jeep, player, 0).unwrap();
    list.objects[a].position = [100.0, 100.0, 0.0];
    list.objects[b].position = [104.0, 100.0, 0.0];
    let before = list.objects[b].clone();
    // The jeep is a valid crate taker, but the terrorist has no goal
    // object to convert, so the crate stays and nothing changes.
    partition::update(&mut list, &mut ctx).unwrap();
    assert_eq!(list.objects[b].status, before.status);
    assert_eq!(list.objects[b].team, before.team);
    assert_eq!(list.objects[a].status & 1 << 1, 0, "not destroyed");
}

#[test]
fn an_idle_turret_scans_holds_and_recenters() {
    use iron_dunes_logic::module::TurretState;
    run_frames(b"Scanner", 9, |list, made, frame| {
        let turret = list.objects[made]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => ai.turrets[0].clone(),
                _ => None,
            })
            .unwrap();
        // 20 degrees either way, within half a 60 degree turn a frame.
        assert!((turret.desired_angle.abs() - 20f32.to_radians()).abs() < 1e-6 || frame < 2);
        let state = turret.state;
        // Its first update (frame 1) scans at once; the next turns all the
        // way and holds for its 3 frames; then it recenters, back idle on
        // frame 6 to scan again on frame 7.
        let (expected, angle) = match frame {
            0 | 1 => (TurretState::Idle, 0.0),
            2 => (TurretState::IdleScan, 0.0),
            3..=5 => (TurretState::Hold, turret.desired_angle),
            6 => (TurretState::Recenter, turret.desired_angle),
            7 => (TurretState::Idle, 0.0),
            8 => (TurretState::IdleScan, 0.0),
            _ => (TurretState::Hold, turret.desired_angle),
        };
        assert_eq!((state, turret.angle), (expected, angle), "frame {frame}");
        if state == TurretState::Hold {
            assert_eq!(turret.hold_until, if frame < 9 { 5 } else { 11 });
        }
    })
    .unwrap();
}

#[test]
fn a_healthy_self_healer_sleeps_until_damaged() {
    // Its first heal comes 1 to 30 frames out; at full health it then
    // sleeps forever.
    run_frames(b"Medkit", 32, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::AutoHeal { .. }))
            .unwrap();
        let next = schedule(o, module).unwrap().0;
        if frame == 0 {
            assert!((1..=30).contains(&next));
        }
        if frame == 31 {
            assert_eq!(next, UPDATE_SLEEP_FOREVER);
        }
    })
    .unwrap();
}

#[test]
fn a_hurt_self_healer_heals_at_its_delay() {
    // 5 at each pulse, 30 frames apart, the first up to 30 frames out.
    use iron_dunes_logic::body::health;
    run_frames(b"HurtMedkit", 90, |list, made, frame| {
        let healed = health(&list.objects[made]) - 50.0;
        assert_eq!(healed % 5.0, 0.0);
        if frame == 90 {
            assert!((10.0..=15.0).contains(&healed), "{healed}");
        }
    })
    .unwrap();
}

#[test]
fn a_demo_trap_scans_in_proximity_mode_and_waits_in_manual_mode() {
    use iron_dunes_logic::demo_trap::DemoTrap;
    for (name, slot) in [(b"DemoTrap".as_slice(), 1), (b"ManualTrap".as_slice(), 2)] {
        run_frames(name, 8, |list, made, frame| {
            let o = &list.objects[made];
            let ModuleState::DemoTrap(trap) = o
                .modules
                .iter()
                .map(|m| &m.state)
                .find(|s| matches!(s, ModuleState::DemoTrap(_)))
                .unwrap()
            else {
                unreachable!()
            };
            // The veteran set, with the mode's slot locked as current.
            assert_eq!(o.weapon_set_flags & 1, 1);
            assert_eq!((trap.current_slot, trap.weapon_set), (slot, Some(1)));
            // In proximity mode it scans on frame 1 (finding only itself,
            // a friend) and then every 3 frames; in manual mode the
            // countdown never restarts.
            let expected = match (slot, frame) {
                (1, 2..) => 3 - (frame as i32 - 2) % 4,
                _ => 0,
            };
            assert_eq!(
                *trap,
                DemoTrap {
                    next_scan_frames: expected,
                    detonated: false,
                    current_slot: slot,
                    weapon_set: Some(1),
                },
                "{} frame {frame}",
                String::from_utf8_lossy(name)
            );
        })
        .unwrap();
    }
}

#[test]
fn a_radar_completes_its_extension_after_the_done_frame() {
    use iron_dunes_logic::frame::update_objects;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let dish = data.things.find_index(b"Dish").unwrap();
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let made = new_object(&mut list, &mut ctx, dish, player, 0).unwrap();
    let radar = |list: &ObjectList| list.objects[made].modules.last().unwrap().state.clone();
    // As a radar upgrade would extend it on frame 0, done on frame 3.
    list.objects[made].modules.last_mut().unwrap().state = ModuleState::Radar {
        radar_active: true,
        extend_done_frame: 3,
        extend_complete: false,
    };
    for frame in 0..5 {
        update_objects(&mut list, &mut ctx).unwrap();
        let done = frame > 3;
        assert_eq!(
            radar(&list),
            ModuleState::Radar {
                radar_active: true,
                extend_done_frame: if done { 0 } else { 3 },
                extend_complete: done,
            },
            "frame {frame}"
        );
    }
}

#[test]
fn a_dynamic_shroud_clearing_range_grows_holds_and_shrinks() {
    // 9 frames growing to 100 (after none's delay), held until the
    // shrink, 9 frames shrinking to 20, then set once more and asleep,
    // the range set every frame (at the origin, without relooking).
    use iron_dunes_logic::shroud_range::ShroudRangeState;
    run_frames(b"Scan", 40, |list, made, frame| {
        let o = &list.objects[made];
        let updates = frame.saturating_sub(1) as f32;
        let want = if updates <= 9.0 {
            100.0 * updates / 9.0
        } else if updates <= 18.0 {
            100.0
        } else if updates <= 27.0 {
            100.0 - 80.0 * (updates - 18.0) / 9.0
        } else {
            20.0
        };
        let range = if updates == 0.0 { 100.0 } else { want };
        assert!(
            (o.shroud_clearing_range - range).abs() < 1e-3,
            "frame {frame}: {} not {range}",
            o.shroud_clearing_range
        );
        let s = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::ShroudRange(s) => Some(s),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            s.state == ShroudRangeState::Sleeping,
            updates >= 28.0,
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_point_defense_laser_scans_every_so_often() {
    // Scanning on its first update, then counting 3 frames down.
    run_frames(b"Laser", 9, |list, made, frame| {
        let o = &list.objects[made];
        let state = o
            .modules
            .iter()
            .find(|m| matches!(m.state, ModuleState::PointDefenseLaser { .. }))
            .map(|m| m.state.clone())
            .unwrap();
        let scan = match frame {
            0 | 1 => 0,
            f => 3 - (f as i32 - 2) % 4,
        };
        assert_eq!(
            state,
            ModuleState::PointDefenseLaser {
                best_target: iron_dunes_logic::object::INVALID_ID,
                in_range: false,
                next_scan_frames: scan,
                next_shot_available_in_frames: 0,
            },
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_hazard_cleaner_is_a_veteran_and_scans_every_so_often() {
    // Scanning on its first update, then counting 3 frames down.
    run_frames(b"Ambulance", 9, |list, made, frame| {
        let o = &list.objects[made];
        assert_eq!(o.weapon_set_flags, 1, "frame {frame}");
        let state = o
            .modules
            .iter()
            .find(|m| matches!(m.state, ModuleState::CleanupHazard { .. }))
            .map(|m| m.state.clone())
            .unwrap();
        let scan = match frame {
            0 | 1 => 0,
            f => 3 - (f as i32 - 2) % 4,
        };
        assert_eq!(
            state,
            ModuleState::CleanupHazard {
                best_target: iron_dunes_logic::object::INVALID_ID,
                next_scan_frames: scan,
                next_shot_available_in_frames: 0,
                in_range: false,
                move_range: 0.0,
                pos: [0.0; 3],
            },
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_ocl_after_cooldown_waits_for_its_current_weapon() {
    // With no weapon in its slot, never valid nor firing; with one, it
    // counts the weapon's shots (tests/specials/fire_ocl.rs covers the firing).
    run_frames(b"Sprayer", 3, |_, _, _| {}).unwrap();
    run_frames(b"PrimarySprayer", 3, |_, _, _| {}).unwrap();
}

#[test]
fn an_empty_internet_hack_center_updates_as_a_transport() {
    run_frames(b"HackVan", 3, |list, made, frame| {
        let o = &list.objects[made];
        let contain = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(c) => Some(c),
                _ => None,
            })
            .unwrap();
        assert_eq!(contain.payload_created, frame > 1, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_floating_object_snaps_only_when_enabled() {
    // Disabled, it only bobs, which is the drawable's; enabled away from
    // water, the original reads an unset height, which the port answers
    // with zero.
    run_frames(b"Wreck", 3, |list, made, _| {
        assert_eq!(list.objects[made].position[2], 0.0);
    })
    .unwrap();
    run_frames(b"Buoy", 3, |list, made, _| {
        assert_eq!(list.objects[made].position[2], 0.0);
    })
    .unwrap();
}

#[test]
fn a_continuous_weapon_waits_for_its_damage_state() {
    // Pristine, its damaged weapon does not fire; it updates every frame.
    run_frames(b"Burner", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
    // Hurt, its weapon fires whenever it is ready, on the same schedule.
    run_frames(b"HurtBurner", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_spectre_deployment_waits_every_frame() {
    run_frames(b"Spectre", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_enemy_near_scan_counts_down_and_finds_no_one_alone() {
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let lookout = data.things.find_index(b"Lookout").unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let player = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let made = new_object(&mut list, &mut ctx, lookout, player, 0).unwrap();
    list.objects[made].position = [100.0, 100.0, 0.0];
    let state = |list: &ObjectList| match list.objects[made].modules.last().unwrap().state {
        ModuleState::EnemyNear {
            enemy_near,
            enemy_scan_delay,
        } => (enemy_near, enemy_scan_delay),
        _ => unreachable!(),
    };
    // A random delay of up to 3 frames first; from frame 1 it counts down
    // and scans (finding no enemy alone) at 0, waiting 3 frames again.
    let mut previous = state(&list).1;
    assert!(previous <= 3);
    update_objects(&mut list, &mut ctx).unwrap();
    for frame in 1..12 {
        update_objects(&mut list, &mut ctx).unwrap();
        let (near, delay) = state(&list);
        assert!(!near);
        let expected = if previous == 0 { 3 } else { previous - 1 };
        assert_eq!(delay, expected, "frame {frame}");
        previous = delay;
    }
}

#[test]
fn a_stealth_detector_alone_sleeps_its_rate() {
    // Due on the frame its constructor drew; finding no one, it then
    // sleeps its 15 frames each time.
    let first = std::cell::Cell::new(0);
    run_frames(b"Detector", 40, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        let next = schedule(o, module).unwrap().0;
        if frame == 0 {
            assert!((1..=15).contains(&next));
            first.set(next);
        }
        let w = first.get();
        let expected = if frame <= w {
            w
        } else {
            w + 15 * (frame - w).div_ceil(15)
        };
        assert_eq!(next, expected, "frame {frame}");
    })
    .unwrap();
}

#[test]
fn a_living_bridge_waits_every_frame() {
    run_frames(b"Span", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o.modules.len() - 1;
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn an_empty_bike_updates_as_a_transport() {
    run_frames(b"Bike", 3, |list, made, frame| {
        let o = &list.objects[made];
        let module = o
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .unwrap();
        assert_eq!(
            schedule(o, module).unwrap().0,
            frame.max(1),
            "frame {frame}"
        );
    })
    .unwrap();
}

#[test]
fn a_hive_passes_its_damage_to_the_slave_nearest_the_shooter() {
    use iron_dunes_logic::body::{attempt_damage, health, DamageInfo};
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::player::Relationship;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_logic::{partition, pathfind};
    use iron_dunes_map::height_map::WorldHeightMap;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let (mine, theirs) = (
        players.players[1].default_team,
        players.players[0].default_team,
    );
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let _ = theirs;
    let hive = data.things.find_index(b"HiveSite").unwrap();
    let walker = data.things.find_index(b"Walker").unwrap();
    let hive = new_object(&mut list, &mut ctx, hive, mine, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, hive, [105.0, 105.0, 0.0]).unwrap();
    let shooter = new_object(&mut list, &mut ctx, walker, theirs, 0).unwrap();
    iron_dunes_logic::object::set_position(&mut list, &ctx, shooter, [205.0, 105.0, 0.0]).unwrap();
    for _ in 0..3 {
        partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
    }
    let drone = data.things.find_index(b"HiveDrone").unwrap();
    let drone = list
        .objects
        .iter()
        .position(|o| o.template == drone)
        .expect("a slave");
    let explosion = iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == "EXPLOSION")
        .unwrap();
    let blow = |amount, source| DamageInfo {
        damage_type: explosion,
        death_type: 0,
        source,
        amount,
        kill: false,
        status_type: 0,
    };
    // With a slave, the slave takes it.
    attempt_damage(&mut list, &mut ctx, hive, &blow(10.0, Some(shooter))).unwrap();
    assert_eq!(health(&list.objects[hive]), 100.0);
    assert_eq!(health(&list.objects[drone]), 40.0);
    // With no shooter, the hive does.
    attempt_damage(&mut list, &mut ctx, hive, &blow(10.0, None)).unwrap();
    assert_eq!(health(&list.objects[hive]), 90.0);
    // With no slave left, it is swallowed.
    attempt_damage(&mut list, &mut ctx, hive, &blow(1000.0, Some(shooter))).unwrap();
    assert!(list.objects[drone].effectively_dead);
    partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    attempt_damage(&mut list, &mut ctx, hive, &blow(10.0, Some(shooter))).unwrap();
    assert_eq!(health(&list.objects[hive]), 90.0);
}

#[test]
fn completing_a_structure_clears_friendly_mines_under_it() {
    use iron_dunes_logic::object::{
        finish_structure_construction, set_position, CONSTRUCTION_COMPLETE,
        OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
    };
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let depot = data.things.find_index(b"Depot").unwrap();
    let mine = data.things.find_index(b"ClearableMine").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 0,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    let structure = new_object(
        &mut list,
        &mut ctx,
        depot,
        Some(player),
        OBJECT_STATUS_UNDER_CONSTRUCTION,
    )
    .unwrap();
    let mine = new_object(&mut list, &mut ctx, mine, Some(player), 0).unwrap();
    set_position(&mut list, &ctx, structure, [0.5, 0.5, 0.0]).unwrap();
    set_position(&mut list, &ctx, mine, [0.5, 0.5, 0.0]).unwrap();
    iron_dunes_logic::partition::update(&mut list, &mut ctx).unwrap();

    finish_structure_construction(&mut list, &mut ctx, structure).unwrap();

    assert_ne!(list.objects[mine].status & OBJECT_STATUS_DESTROYED, 0);
    assert_eq!(
        list.objects[structure].construction_percent,
        CONSTRUCTION_COMPLETE
    );
    assert_eq!(
        list.objects[structure].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
        0
    );
}
