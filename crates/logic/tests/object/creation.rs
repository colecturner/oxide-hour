//! Making objects: `new_object`, module constructors and the logic random
//! draws they make, granted and set upgrades, starting veterancy, map
//! properties, riders and payloads made at construction, and the sleepy
//! update heap that schedules modules.

use super::*;

#[test]
fn new_object_follows_the_original() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (rock, tank, unarmed) = (template(b"Rock"), template(b"Tank"), template(b"Unarmed"));
    let neutral = players.players[0].default_team.unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: true,
        frame: 7,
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
    let a = new_object(&mut list, &mut ctx, rock, None, 0).unwrap();
    let b = new_object(&mut list, &mut ctx, tank, Some(player), 1 << 3).unwrap();
    let c = new_object(&mut list, &mut ctx, unarmed, Some(player), 0).unwrap();
    assert_eq!((a, b, c), (0, 1, 2));

    let rock = &list.objects[a];
    assert_eq!((rock.id, rock.team), (1, neutral));
    assert_eq!(rock.original_team_name, b"team");
    assert_eq!(
        kinds(rock),
        [
            ModuleKind::Helper(Helper::SpecialModelCondition),
            ModuleKind::Behavior(0)
        ]
    );
    assert_eq!((rock.layer, rock.status), (LAYER_GROUND, 0));
    assert_eq!(rock.construction_percent, CONSTRUCTION_COMPLETE);
    assert!(!rock.is_selectable && rock.is_receiving_difficulty_bonus);
    assert_eq!((rock.veterancy_level, rock.experience), (0, 0));
    // The default occlusion delay of three seconds.
    assert_eq!(rock.safe_occlusion_frame, 97);
    // `Thing::Thing` makes the transform the identity, whose m01 is +0;
    // `setOrientation(0)` would build -0 there.
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0f32]];
    assert_eq!(
        rock.rotation.map(|r| r.map(|row| row.map(f32::to_bits))),
        Some(identity.map(|row| row.map(f32::to_bits)))
    );

    let tank = &list.objects[b];
    assert_eq!((tank.id, tank.team, tank.status), (2, player, 1 << 3));
    assert_eq!(tank.original_team_name, b"teamPlayer_1");
    let mut expected = helpers(&[
        Helper::SpecialModelCondition,
        Helper::StatusDamage,
        Helper::SubdualDamage,
        Helper::Repulsor,
        Helper::Defection,
        Helper::WeaponStatus,
        Helper::FiringTracker,
        Helper::TempWeaponBonus,
    ]);
    expected.extend([ModuleKind::Behavior(0), ModuleKind::Behavior(1)]);
    assert_eq!(kinds(tank), expected);
    // Helpers sleep forever in the normal phase of `ObjectHelper`, except
    // the weapon status helper, awake next frame in its final phase, and
    // the firing tracker, asleep in its own final phase. The body is no
    // update module; physics wakes next frame in the physics phase
    // (`PhysicsBehavior`'s constructor's `setWakeFrame(..., UPDATE_SLEEP_NONE)`,
    // `reference/ea-PhysicsUpdate.cpp:72,234-236`).
    let (forever, normal, last) = (
        UPDATE_SLEEP_FOREVER,
        Phase::Normal as u32,
        Phase::Final as u32,
    );
    let schedules: Vec<_> = (0..tank.modules.len()).map(|m| schedule(tank, m)).collect();
    assert_eq!(
        schedules,
        [
            Some((forever, normal)),
            Some((forever, normal)),
            Some((forever, normal)),
            Some((forever, normal)),
            Some((forever, normal)),
            Some((8, last)),
            Some((forever, last)),
            Some((forever, normal)),
            None,
            Some((8, Phase::Physics as u32)),
        ]
    );
    assert!(tank.is_selectable);
    // The player produces tanks as veterans, with a veteran's minimum
    // experience.
    assert_eq!((tank.veterancy_level, tank.experience), (1, 50));
    // A shroud clearing range of -1 (the default) is the vision range.
    assert_eq!(
        (tank.vision_range, tank.shroud_clearing_range),
        (150.0, 150.0)
    );
    assert_eq!(tank.safe_occlusion_frame, 37);

    let unarmed = &list.objects[c];
    assert_eq!(unarmed.shroud_clearing_range, 300.0);
    // `Weapon = PRIMARY None` is no weapon.
    assert_eq!(
        kinds(unarmed),
        helpers(&[
            Helper::SpecialModelCondition,
            Helper::StatusDamage,
            Helper::SubdualDamage,
            Helper::Defection,
        ])
    );

    assert_eq!(teams.teams[player].members, [2, 1]);
    assert_eq!(teams.teams[neutral].members, [0]);
    assert_eq!(list.find(2), Some(1));
    assert_eq!(list.find(4), None);
    let ids: Vec<_> = list.iter_list().map(|o| o.id).collect();
    assert_eq!(ids, [3, 2, 1]);
    assert_eq!(list.next_id, 4);
}

#[test]
fn build_variations_are_picked_with_the_logic_random_stream() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let varied = data.things.find_index(b"Varied").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(42);
    let mut expected = random.clone();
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
    for _ in 0..20 {
        let index = new_object(&mut list, &mut ctx, varied, None, 0).unwrap();
        // A pick naming no template keeps the template asked for.
        let name: &[u8] = match expected.inclusive_i32(0, 2) {
            0 => b"Tank",
            1 => b"Varied",
            _ => b"Unarmed",
        };
        let made = &data.things.templates[list.objects[index].template];
        assert_eq!(made.name, name);
    }
    assert_eq!(random, expected);
}

#[test]
fn objects_of_an_inactive_player_are_neutral() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(true);
    let tank = data.things.find_index(b"Tank").unwrap();
    let neutral = players.players[0].default_team.unwrap();
    let player = players.players[1].default_team;
    let mut list = ObjectList::default();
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
    let index = new_object(&mut list, &mut ctx, tank, player, 0).unwrap();
    let object = &list.objects[index];
    assert_eq!(object.team, neutral);
    assert_eq!(object.original_team_name, b"team");
    // The level is the neutral player's, which has none for tanks.
    assert_eq!(object.veterancy_level, 0);
    assert!(!kinds(object).contains(&ModuleKind::Helper(Helper::Repulsor)));
}

#[test]
fn ported_constructors_draw_from_the_logic_random_stream_in_module_order() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let healer = data.things.find_index(b"Healer").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(7);
    let mut expected = random.clone();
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
    let index = new_object(&mut list, &mut ctx, healer, None, 0).unwrap();
    let healer = &list.objects[index];
    // After the four helpers of an unarmed object with a body.
    let first = 4;
    let heal = expected.inclusive_i32(1, 30) as u32;
    let horde = expected.inclusive_i32(1, 15) as u32;
    let detector = expected.inclusive_i32(1, 27) as u32;
    let near = expected.inclusive_i32(0, 60) as u32;
    let checkpoint = expected.inclusive_i32(0, 30) as u32;
    assert_eq!(random, expected);

    let normal = Phase::Normal as u32;
    // A first heal on frame 1 is the frame its upgrade already woke it
    // for; a module that set no frame wakes on frame 1 when registered.
    let schedules: Vec<_> = (first..first + 7).map(|m| schedule(healer, m)).collect();
    assert_eq!(
        schedules,
        [
            Some((heal, normal)),
            Some((UPDATE_SLEEP_FOREVER, normal)),
            Some((horde, normal)),
            Some((detector, normal)),
            Some((UPDATE_SLEEP_FOREVER, normal)),
            Some((1, normal)),
            Some((1, normal)),
        ]
    );
    let states: Vec<_> = healer.modules[first..]
        .iter()
        .map(|m| m.state.clone())
        .collect();
    // The active one gave itself its upgrade.
    let executed = |m: usize| healer.modules[m].upgrade.as_ref().map(|u| u.executed);
    assert_eq!(
        (executed(first), executed(first + 1)),
        (Some(true), Some(false))
    );
    assert_eq!(
        states,
        [
            ModuleState::AutoHeal {
                soonest_heal_frame: 0,
                stopped: false,
            },
            ModuleState::AutoHeal {
                soonest_heal_frame: 0,
                stopped: false,
            },
            ModuleState::Horde {
                in_horde: false,
                has_flag: false,
                last_horde_refresh_frame: 0,
                true_horde_member: false
            },
            ModuleState::StealthDetector { enabled: true },
            ModuleState::StealthDetector { enabled: false },
            ModuleState::EnemyNear {
                enemy_near: false,
                enemy_scan_delay: near
            },
            ModuleState::Checkpoint {
                ally_near: false,
                enemy_near: false,
                enemy_scan_delay: checkpoint,
                max_minor_radius: 12.0
            },
        ]
    );
}

#[test]
fn registered_update_modules_form_the_sleepy_heap() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let names: [&[u8]; 4] = [b"Healer", b"Tank", b"Rock", b"Healer"];
    let mut list = ObjectList::default();
    let mut random = Random::new(3);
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
    for name in names {
        let template = data.things.find_index(name).unwrap();
        new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    }
    let heap = &list.sleepy_updates.heap;
    let count: usize = list
        .objects
        .iter()
        .map(|o| o.modules.iter().filter(|m| m.update.is_some()).count())
        .sum();
    assert_eq!(heap.len(), count);
    let priority = |i: usize| {
        let at = heap[i];
        let update = list.objects[at.object].modules[at.module].update.unwrap();
        assert_eq!(update.index_in_logic, i as i32);
        update.next_call_frame_and_phase
    };
    for i in 1..heap.len() {
        assert!(priority((i - 1) / 2) <= priority(i), "heap order at {i}");
    }
    // The soonest is a module waking on frame 1 in the earliest phase.
    assert_eq!(priority(0) >> 2, 1);
}

#[test]
fn ai_modules_make_turrets_and_the_normal_locomotors() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let mut list = ObjectList::default();
    let mut random = Random::new(11);
    let mut expected = random.clone();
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
    let mut made = Vec::new();
    for name in [&b"Soldier"[..], b"Statue", b"Idle"] {
        let template = data.things.find_index(name).unwrap();
        made.push(new_object(&mut list, &mut ctx, template, None, 0).unwrap());
    }
    // The main turret's idle scan, the alternate's (both bounds the
    // default), then each normal locomotor's three draws.
    let scan = expected.inclusive_i32(30, 60) as u32;
    let alt_scan = expected.inclusive_i32(9_999_999, 9_999_999) as u32;
    let pi = std::f32::consts::PI;
    let mut draws = Vec::new();
    for length in [1.0f32, 2.0] {
        let angle = expected.real_f32(-pi / 6.0, pi / 6.0);
        let increment = (pi / 40.0) * (expected.real_f32(0.8, 1.2) / length);
        let increasing = expected.inclusive_i32(0, 1) != 0;
        draws.push((angle, increment, increasing));
    }
    // Then each AIStateMachine's construction defines the attack-move and
    // attack-follow waypoint states, whose own machines draw three idle
    // offsets, before the main machine enters the idle state and draws a
    // fourth (`reference/ea-AIStates.cpp:690-696`, `:1328`,
    // `:3518-3519`, `:4373-4374`); the statue and the wanderer draw only
    // those.
    let offsets = [0; 3].map(|_| {
        let attack_move = expected.inclusive_i32(0, 60) as u16;
        let follow_team = expected.inclusive_i32(0, 60) as u16;
        let follow_individuals = expected.inclusive_i32(0, 60) as u16;
        let idle = expected.inclusive_i32(0, 60) as u16;
        (attack_move, follow_team, follow_individuals, idle)
    });
    assert_eq!(random, expected);
    for (&object, &(attack_move, follow_team, follow_individuals, idle)) in
        made.iter().zip(&offsets)
    {
        let state = ai(&list.objects[object], 4);
        let machine = state.machine.as_ref().unwrap();
        assert_eq!(machine.attack_move_idle_sleep_offset, attack_move);
        assert_eq!(machine.attack_follow_team_idle_sleep_offset, follow_team);
        assert_eq!(
            machine.attack_follow_individuals_idle_sleep_offset,
            follow_individuals
        );
        assert_eq!(machine.idle_initial_sleep_offset, idle);
        assert!(machine.idle_inited && state.randomly_offset_mood_check);
    }

    // Four helpers, then the AI module.
    let soldier = &list.objects[made[0]];
    let state = ai(soldier, 4);
    let [Some(main), Some(alt)] = &state.turrets else {
        panic!("two turrets");
    };
    assert_eq!(main.next_idle_scan, scan);
    assert!(main.enabled && (main.angle - pi / 2.0).abs() < 1e-6);
    assert_eq!(alt.next_idle_scan, alt_scan);
    assert!(!alt.enabled);
    assert_eq!(state.current_locomotor_set, Some(0));
    let set = &state.locomotor_set;
    assert_eq!(set.locomotors.len(), 2);
    // GROUND | WATER | AIR (CLIFF lies between).
    assert_eq!(set.valid_surfaces, 0b1011);
    assert!(!set.downhill_only);
    for (locomotor, &(angle, increment, increasing)) in set.locomotors.iter().zip(&draws) {
        assert_eq!(locomotor.angle_offset.to_bits(), angle.to_bits());
        assert_eq!(locomotor.offset_increment.to_bits(), increment.to_bits());
        assert_eq!(locomotor.flags & OFFSET_INCREASING != 0, increasing);
        assert_eq!(
            (locomotor.max_speed, locomotor.braking_factor),
            (BIGNUM, 1.0)
        );
        assert_eq!(locomotor.donut_timer, 75);
    }
    let feet = &set.locomotors[0];
    assert_ne!(feet.flags & IS_CLOSE_ENOUGH_DIST_3D, 0);
    assert_eq!(feet.preferred_height, 3.0);
    assert_eq!(set.locomotors[1].flags & IS_CLOSE_ENOUGH_DIST_3D, 0);
    // The AI module wakes next frame in the initial phase.
    assert_eq!(schedule(soldier, 4), Some((1, Phase::Initial as u32)));

    // A normal set of only `None` is chosen, empty; no set is none.
    let statue = ai(&list.objects[made[1]], 4);
    assert_eq!(statue.current_locomotor_set, Some(0));
    assert!(statue.locomotor_set.locomotors.is_empty());
    let idle = ai(&list.objects[made[2]], 4);
    assert_eq!(idle.current_locomotor_set, None);
    assert_eq!(idle.turrets, [None, None]);
}

#[test]
fn mob_parachute_and_emp_constructors_draw_and_change_the_object() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Paratrooper").unwrap();
    let chute = &data.things.templates[template].behavior_modules[1];
    let (pitch_max, roll_max) = match &data.things.module_data[chute.data].data {
        iron_dunes_data::module::ModuleData::ParachuteContain(d) => {
            (d.pitch_rate_max, d.roll_rate_max)
        }
        _ => unreachable!(),
    };
    let mut list = ObjectList::default();
    let mut random = Random::new(5);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 4,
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
    let index = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    let wait = expected.inclusive_i32(0, 20);
    let color = [0; 3].map(|_| expected.real_f32(0.2, 0.4));
    let pitch = expected.real_f32(-pitch_max, pitch_max);
    let roll = expected.real_f32(-roll_max, roll_max);
    let scale = expected.real_f32(3.0, 5.0);
    let pi = std::f32::consts::PI;
    let angle = expected.real_f32(-pi, pi);
    assert_eq!(random, expected);

    let object = &list.objects[index];
    let first = 4;
    assert_eq!(
        object.modules[first].state,
        ModuleState::MobMemberSlaved {
            frames_to_wait: wait,
            personal_color: color,
            is_self_tasking: false,
            catch_up_crisis_timer: 0,
            slaver: iron_dunes_logic::object::INVALID_ID,
            primary_victim: iron_dunes_logic::object::INVALID_ID,
        }
    );
    assert_eq!(
        object.modules[first + 1].state,
        ModuleState::ParachuteContain(Box::new(iron_dunes_logic::parachute::Parachute::new(
            pitch, roll
        )))
    );
    // 30 frames of life and 15 to the fade, from frame 4.
    assert_eq!(
        object.modules[first + 2].state,
        ModuleState::Emp {
            current_scale: 2.0,
            die_frame: 34,
            tint_env_play_frame: 19,
            tint_env_fade_frames: 15,
            target_scale: scale
        }
    );
    // PARACHUTING, and the EMP's orientation, already within -PI..PI.
    assert_eq!(object.status, 1 << 8);
    assert_eq!(object.orientation.to_bits(), angle.to_bits());
}

#[test]
fn constructors_set_wake_frames_and_lifetimes_draw() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (scheduled, bad) = (template(b"Scheduled"), template(b"BadDeath"));
    let mut list = ObjectList::default();
    let mut random = Random::new(9);
    let mut expected = random.clone();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 4,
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
    let index = new_object(&mut list, &mut ctx, scheduled, None, 0).unwrap();
    // Lifetimes of 30 to 60 frames, then a deletion drawn from 0 to 0,
    // which waits a frame.
    let life = expected.inclusive_i32(30, 60) as u32;
    assert_eq!(expected.inclusive_i32(0, 0), 0);
    assert_eq!(*ctx.random, expected);

    let object = &list.objects[index];
    let first = 4;
    let normal = Phase::Normal as u32;
    let (next, never) = (Some((5, normal)), Some((UPDATE_SLEEP_FOREVER, normal)));
    let wakes: Vec<_> = (first..object.modules.len())
        .map(|m| schedule(object, m))
        .collect();
    assert_eq!(
        wakes,
        [
            Some((4 + life, normal)),
            Some((5, normal)),
            next,
            never,
            next,
            never,
            next,
            never,
            never,
            never,
            Some((5, Phase::Physics as u32)),
        ]
    );
    assert_eq!(
        object.modules[first].state,
        ModuleState::Lifetime {
            die_frame: 4 + life
        }
    );
    assert_eq!(
        object.modules[first + 1].state,
        ModuleState::Deletion { die_frame: 5 }
    );
    assert_eq!(
        object.modules[first + 2].state,
        ModuleState::Stealth {
            stealth_allowed_frame: 7,
            enabled: true,
            detection_expires_frame: 0,
            next_black_market_check_frame: 0,
            frames_granted: 0,
            disguise_as_template: None,
            disguise_as_player_index: -1,
            transitioning_to_disguise: false,
            disguised: false,
            disguise_transition_frames: 0,
            disguise_halfpoint_reached: false,
            drawable_template: None,
        }
    );
    assert!(matches!(
        object.modules[first + 5].state,
        ModuleState::FireWhenDamaged { .. }
    ));
    assert!(object.modules[first + 5].upgrade.as_ref().unwrap().executed);
    let ModuleState::Minefield(mine) = &object.modules[first + 6].state else {
        panic!("a MinefieldBehavior");
    };
    assert_eq!(
        (mine.virtual_mines_remaining, mine.scoot_frames_left),
        (1, 0)
    );
    // Physics starts at rest with the data's mass and collide force.
    let ModuleState::Physics(physics) = &object.modules[first + 10].state else {
        panic!("a PhysicsBehavior");
    };
    assert_eq!((physics.mass, physics.flags), (1.0, 0x20));
    // CAN_STEALTH from the innate stealth, NO_ATTACK_FROM_AI from the mine.
    assert_eq!(object.status, 1 << 18 | 1 << 26);

    let error = new_object(&mut list, &mut ctx, bad, None, 0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn granted_upgrades_reach_the_upgrade_modules() {
    use iron_dunes_logic::upgrade::on_build_complete;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = data.things.find_index(b"Refinery").unwrap();
    let player = players.players[1].default_team.unwrap();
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
        frame: 2,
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
    let index = new_object(&mut list, &mut ctx, template, Some(player), 0).unwrap();
    // onCreate grants the player upgrade (the module is exempt while under
    // construction, and this object is not); the radar extends 30 frames
    // from now. The rest wait to be built.
    let object = &list.objects[index];
    let executed: Vec<_> = object.modules[4..]
        .iter()
        .map(|m| m.upgrade.as_ref().map(|u| u.executed))
        .collect();
    assert_eq!(
        executed,
        [
            None,
            None,
            Some(false),
            Some(false),
            Some(false),
            Some(true),
            None,
            Some(false),
            Some(false)
        ]
    );
    assert_eq!(
        (
            ctx.players.players[1].radar_count,
            ctx.players.players[1].disable_proof_radar_count
        ),
        (1, 1)
    );
    assert_eq!(
        object.modules[10].state,
        ModuleState::Radar {
            radar_active: true,
            extend_done_frame: 32,
            extend_complete: false
        }
    );
    // The auto heal sleeps until upgraded.
    assert_eq!(schedule(object, 6), Some((UPDATE_SLEEP_FOREVER, 2)));

    // Built: the object upgrade runs the rest; the second grant had run.
    on_build_complete(&mut list, index, &mut ctx).unwrap();
    let object = &list.objects[index];
    assert!(object.modules[4..]
        .iter()
        .all(|m| m.upgrade.as_ref().is_none_or(|u| u.executed)));
    let changes = &ctx.players.players[1].kind_of_production_cost_changes;
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].percent, changes[0].ref_count),
        (-10.0 * 0.01, 2)
    );
    // The radar upgrade is complete for the player, so the alternate set.
    assert_eq!(object.command_set_override, b"Fancy");
    // Both triggers, no conflict: the first command set upgrade ran too,
    // before the last replaced its set.
    assert!(object.modules[11].upgrade.as_ref().unwrap().executed);
    // The auto heal, already listed, wakes next frame.
    assert_eq!(schedule(object, 6), Some((3, 2)));
    let radar = &ctx.players.players[1].upgrades;
    assert_eq!(radar.len(), 1);

    // Upgrade modules ask for their masks as the object is made.
    let bad = data.things.find_index(b"BadUpgrade").unwrap();
    let error = new_object(&mut list, &mut ctx, bad, None, 0).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

#[test]
fn starting_veterancy_gives_the_veterancy_upgrades() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (recruit, untrained) = (template(b"Recruit"), template(b"Untrained"));
    let player = players.players[1].default_team.unwrap();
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
        frame: 2,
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
    let mask = |level: &str, ctx: &mut NewObjectContext<'_>| {
        let name = format!("Upgrade_Veterancy_{level}");
        1u128
            << ctx
                .upgrades
                .find(name.as_bytes(), ctx.name_keys)
                .unwrap()
                .mask_bit
    };
    let (veteran, elite) = (mask("VETERAN", &mut ctx), mask("ELITE", &mut ctx));

    // Produced veteran, then raised to elite by the module without a
    // science; the heroic one needs a science the player lacks, and the
    // regular one never lowers the level. Each level keeps its upgrade.
    let index = new_object(&mut list, &mut ctx, recruit, Some(player), 0).unwrap();
    let object = &list.objects[index];
    assert_eq!((object.veterancy_level, object.experience), (2, 100));
    assert_eq!(object.upgrades_completed, veteran | elite);
    assert_eq!(
        (object.weapon_set_flags, object.weapon_bonus_condition),
        (1 << 1, 1 << 10)
    );
    assert!(object
        .modules
        .iter()
        .any(|m| m.upgrade.as_ref().is_some_and(|u| u.executed)));

    // An untrainable object keeps its level.
    let index = new_object(&mut list, &mut ctx, untrained, Some(player), 0).unwrap();
    let object = &list.objects[index];
    assert_eq!((object.veterancy_level, object.upgrades_completed), (0, 0));
}

#[test]
fn map_properties_reach_the_body_and_the_script_status() {
    use iron_dunes_core::dict::Dict;
    use iron_dunes_logic::body::{health, ActiveBody, BODY_RUBBLE};
    use iron_dunes_logic::properties::update_obj_values_from_map_properties;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (bunker, ruin, rock) = (template(b"Bunker"), template(b"Ruin"), template(b"Rock"));
    let player = players.players[1].default_team.unwrap();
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
        frame: 2,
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
    ctx.body.health_bonus = [1.0, 1.2, 1.3, 1.5];

    // An inactive body has no health and is dead from the start; a
    // structure made with none is rubble.
    let index = new_object(&mut list, &mut ctx, rock, None, 0).unwrap();
    assert!(list.objects[index].effectively_dead);
    assert_eq!(health(&list.objects[index]), 0.0);
    let index = new_object(&mut list, &mut ctx, ruin, None, 0).unwrap();
    let object = &list.objects[index];
    let body = object.modules[object.body.unwrap()].state.clone();
    assert!(matches!(
        body,
        ModuleState::ActiveBody(ActiveBody {
            damage_state: BODY_RUBBLE,
            ..
        })
    ));
    assert_eq!((object.geometry.height, object.status), (1.0, 1 << 5));
    assert!(!object.effectively_dead);

    // The radar is granted as the bunker is made.
    let index = new_object(&mut list, &mut ctx, bunker, Some(player), 0).unwrap();
    assert_eq!(ctx.players.players[1].radar_count, 1);
    let mut properties = Dict::default();
    let mut set = |ctx: &mut NewObjectContext<'_>, key: &str, value| {
        properties.set(ctx.name_keys.name_to_key(key.as_bytes()), value)
    };
    set(
        &mut ctx,
        "objectName",
        DictValue::AsciiString(b"Bunker1".to_vec()),
    );
    set(&mut ctx, "objectMaxHPs", DictValue::Int(300));
    set(&mut ctx, "objectInitialHealth", DictValue::Int(50));
    set(&mut ctx, "objectVeterancy", DictValue::Int(1));
    set(&mut ctx, "objectAggressiveness", DictValue::Int(2));
    set(&mut ctx, "objectRecruitableAI", DictValue::Bool(false));
    set(&mut ctx, "objectSelectable", DictValue::Bool(false));
    set(&mut ctx, "objectEnabled", DictValue::Bool(false));
    set(&mut ctx, "objectPowered", DictValue::Bool(true));
    set(&mut ctx, "objectIndestructible", DictValue::Bool(true));
    set(&mut ctx, "objectTargetable", DictValue::Bool(true));
    set(&mut ctx, "objectVisualRange", DictValue::Int(-5));
    set(
        &mut ctx,
        "objectGrantUpgrade0",
        DictValue::AsciiString(b"Nope".to_vec()),
    );
    set(
        &mut ctx,
        "objectGrantUpgrade1",
        DictValue::AsciiString(b"Upgrade_Other".to_vec()),
    );
    set(
        &mut ctx,
        "objectGrantUpgrade3",
        DictValue::AsciiString(b"Upgrade_Cost".to_vec()),
    );
    update_obj_values_from_map_properties(&mut list, index, &properties, &mut ctx).unwrap();

    let object = &list.objects[index];
    assert_eq!(object.name, b"Bunker1");
    // 300 most, then half of it, then a veteran's 1.2 times, half kept.
    let ModuleState::ActiveBody(body) = &object.modules[object.body.unwrap()].state else {
        panic!("no active body");
    };
    assert_eq!(
        (body.max_health, body.initial_health, body.current_health),
        (360.0, 360.0, 180.0)
    );
    assert_eq!((body.indestructible, body.armor_set_flags), (true, 1));
    assert_eq!(object.veterancy_level, 1);
    let ai = object.modules.iter().find_map(|m| match &m.state {
        ModuleState::Ai(ai) => Some(ai),
        _ => None,
    });
    let ai = ai.unwrap();
    assert_eq!((ai.attitude, ai.is_recruitable), (2, false));
    assert!(!object.is_selectable);
    // Script disabled (not unpowered) and targetable; disabling takes the
    // radar back.
    assert_eq!(object.script_status, 0x01 | 0x10);
    assert_eq!(object.disabled_mask, 1 << 11);
    assert_eq!(ctx.players.players[1].radar_count, 0);
    assert_eq!(object.vision_range, 0.0);
    // An unknown upgrade is skipped; the missing third key ends the list.
    let upgrade = |name: &[u8], ctx: &mut NewObjectContext<'_>| {
        1u128 << ctx.upgrades.find(name, ctx.name_keys).unwrap().mask_bit
    };
    let other = upgrade(b"Upgrade_Other", &mut ctx);
    let cost = upgrade(b"Upgrade_Cost", &mut ctx);
    let object = &list.objects[index];
    assert_ne!(object.upgrades_completed & other, 0);
    assert_eq!(object.upgrades_completed & cost, 0);
}

#[test]
fn set_upgrades_change_the_locomotors_and_weapon_flags() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let hero = data.things.find_index(b"Hero").unwrap();
    let player = players.players[1].default_team.unwrap();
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
        frame: 2,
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
    // Made elite, the hero's AI chooses its upgraded normal set, drawing
    // for its two locomotors, and gets the upgraded weapon set flag.
    let index = new_object(&mut list, &mut ctx, hero, Some(player), 0).unwrap();
    let object = &list.objects[index];
    let ai = object.modules.iter().find_map(|m| match &m.state {
        ModuleState::Ai(ai) => Some(ai),
        _ => None,
    });
    let ai = ai.unwrap();
    assert!(ai.upgraded_locomotors);
    assert_eq!(ai.current_locomotor_set, Some(1));
    assert_eq!(ai.locomotor_set.locomotors.len(), 2);
    assert_eq!(object.weapon_set_flags, 1 << 1 | 1 << 3);
}

#[test]
fn an_overlords_turret_rides_its_fire_point() {
    use iron_dunes_logic::object::{set_orientation, set_position};
    use std::f32::consts::FRAC_PI_2;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let avenger = data.things.find_index(b"Avenger").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    // The fire point is 7 behind and 8 up, turned a quarter.
    let h = 0.5f32.sqrt();
    let art = art_of(
        "tank",
        w3d_model(
            "TANK",
            &[("FIREPOINT01", [-7.0, 0.0, 8.0], [0.0, 0.0, h, h])],
        ),
    );
    art.borrow_mut().standard_public_bones = vec![b"FirePoint".to_vec()];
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
        art: Some(&art),
    };
    let tank = new_object(&mut list, &mut ctx, avenger, Some(player), 0).unwrap();
    let turret = list
        .objects
        .iter()
        .position(|o| o.contained_by == Some(tank))
        .unwrap();
    // The payload registers from the tank's `onObjectCreated`, before the
    // tank itself; retail prepends each registration, so its list has the
    // tank first even though the turret was registered first.
    let listed: Vec<_> = list.iter_list().map(|o| o.id).collect();
    assert_eq!(listed, [list.objects[tank].id, list.objects[turret].id]);
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
    // Made at the origin: the fire point's own transform, as the tank's
    // first rider is not enclosed.
    let o = &list.objects[turret];
    assert!(close(o.position, [-7.0, 0.0, 8.0]), "{:?}", o.position);
    assert!((o.orientation - FRAC_PI_2).abs() < 1e-5);
    assert!(o.rotation.is_some());
    // Turned and moved, the tank takes its turret along.
    set_orientation(&mut list, &ctx, tank, FRAC_PI_2).unwrap();
    set_position(&mut list, &ctx, tank, [100.0, 50.0, 0.0]).unwrap();
    let o = &list.objects[turret];
    assert!(close(o.position, [100.0, 43.0, 8.0]), "{:?}", o.position);
    assert!((o.orientation - std::f32::consts::PI).abs() < 1e-5);
    // A turret without a contain goes with the tank.
    iron_dunes_logic::destroy::destroy_object(&mut list, &mut ctx, tank).unwrap();
    let destroyed = iron_dunes_logic::object::OBJECT_STATUS_DESTROYED;
    assert_ne!(list.objects[turret].status & destroyed, 0);
}

#[test]
fn a_transport_makes_its_payload_inside_at_its_first_update() {
    use iron_dunes_logic::contain::TransportContain;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::object::set_position;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let crawler = data.things.find_index(b"Crawler").unwrap();
    let rifleman = data.things.find_index(b"Rifleman").unwrap();
    let player = players.players[1].default_team.unwrap();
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
        force_idle_frames: 1000,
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
    let transport = new_object(&mut list, &mut ctx, crawler, Some(player), 0).unwrap();
    set_position(&mut list, &ctx, transport, [100.0, 50.0, 0.0]).unwrap();
    // Its first update is on frame 1.
    for _ in 0..2 {
        assert_eq!(list.objects.len(), 1);
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // Three are made; with two slots each, only the first fits.
    let made: Vec<_> = list.objects.iter().map(|o| o.template).collect();
    assert_eq!(made, [crawler, rifleman, rifleman, rifleman]);
    let module = list.objects[transport]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .unwrap();
    let ModuleState::Transport(contain) = &list.objects[transport].modules[module].state else {
        unreachable!()
    };
    assert_eq!(
        **contain,
        TransportContain {
            contained: vec![1],
            stealth_units_contained: 0,
            // The update forgets who entered.
            player_entered_mask: 0,
            load_sounds_enabled: true,
            extra_slots_in_use: 1,
            redirection_activated: false,
            portable_structure_id: None,
            payload_created: true,
            // LOADED and WEAPONSET_PLAYER_UPGRADE, at the update's check.
            condition_state: 1 << 70 | 1 << 17,
            frame_exit_not_busy: 0,
            containing: false,
            door_close_countdown: 0,
            which_exit_path: 1,
            passengers_allowed_to_fire_set: false,
        }
    );
    // Its rifle (not its knife) arms the transport.
    assert_eq!(list.objects[transport].weapon_set_flags, 1 << 3);
    // Enclosed: out of the partition, masked and unselectable, held, and
    // at the transport (it has no art).
    let rider = &list.objects[1];
    assert_eq!(rider.contained_by, Some(transport));
    assert_eq!(rider.position, [100.0, 50.0, 0.0]);
    assert_eq!(rider.status & (1 << 22 | 1 << 4), 1 << 22 | 1 << 4);
    assert_eq!(rider.disabled_mask, 1 << 3);
    assert!(list.partition.data[1].is_none());
    assert!(!list.partition.modules.contains(&1));
    for other in [2, 3] {
        assert_eq!(list.objects[other].contained_by, None);
        assert!(list.partition.data[other].is_some());
    }
}

#[test]
fn a_bike_takes_its_riders_weapons_status_and_locomotors() {
    use iron_dunes_logic::frame::update_objects;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let bike = data.things.find_index(b"RiderBike").unwrap();
    let player = players.players[1].default_team.unwrap();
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
        force_idle_frames: 1000,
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    let made = new_object(&mut list, &mut ctx, bike, Some(player), 0).unwrap();
    for _ in 0..2 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    // A bike ignores its slots: both riders get on.
    let module = list.objects[made]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .unwrap();
    let ModuleState::Transport(contain) = &list.objects[made].modules[module].state else {
        unreachable!()
    };
    assert_eq!(contain.contained, [1, 2]);
    assert_eq!(contain.extra_slots_in_use, 2);
    // LOADED and RIDER1.
    assert_eq!(contain.condition_state, 1 << 70 | 1 << 100);
    let o = &list.objects[made];
    assert_eq!(o.weapon_set_flags, 1 << 9);
    assert_eq!(o.status & 1 << 30, 1 << 30);
    let taxiing = iron_dunes_data::module::LOCOMOTOR_SET_NAMES
        .iter()
        .position(|&n| n == "SET_TAXIING");
    let ai = last_ai(o);
    assert_eq!(ai.current_locomotor_set, taxiing);
    assert_eq!(ai.current_locomotor, Some(0));
    for rider in [1, 2] {
        assert_eq!(list.objects[rider].contained_by, Some(made));
    }
    // When the bike dies, its riders are destroyed with it.
    let info = iron_dunes_logic::body::DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    iron_dunes_logic::body::attempt_damage(&mut list, &mut ctx, made, &info).unwrap();
    assert!(list.objects[made].effectively_dead);
    let ModuleState::Transport(contain) = &list.objects[made].modules[module].state else {
        unreachable!()
    };
    assert!(contain.contained.is_empty());
    for rider in [1, 2] {
        assert_eq!(list.objects[rider].contained_by, None);
        assert_ne!(
            list.objects[rider].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
            0
        );
    }
}

#[test]
fn capturing_an_overlord_takes_its_rider_along() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let carrier = data.things.find_index(b"Carrier").unwrap();
    let player = players.players[1].default_team.unwrap();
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
        frame: 2,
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
    let index = new_object(&mut list, &mut ctx, carrier, Some(player), 0).unwrap();
    let rider = 1;
    assert_eq!(list.objects[rider].contained_by, Some(index));
    let other = ctx.players.players[0].default_team.unwrap();
    iron_dunes_logic::capture::set_team(&mut list, &mut ctx, index, other).unwrap();
    assert_eq!(list.objects[index].team, other);
    assert_eq!(list.objects[rider].team, other);
}

#[test]
fn an_overlord_makes_its_payload_inside_its_constructor() {
    use iron_dunes_logic::contain::TransportContain;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let carrier = data.things.find_index(b"Carrier").unwrap();
    let player = players.players[1].default_team.unwrap();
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
        frame: 2,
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
    let index = new_object(&mut list, &mut ctx, carrier, Some(player), 0).unwrap();
    assert_eq!(index, 0);
    // The payload is made in order (a missing template is skipped), each
    // registered before the carrier; only the first turret fits.
    let made: Vec<_> = list.objects.iter().map(|o| (o.id, o.template)).collect();
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    assert_eq!(
        made,
        [
            (1, carrier),
            (2, template(b"Turret")),
            (3, template(b"Unarmed")),
            (4, template(b"Turret"))
        ]
    );
    assert_eq!(list.registered, [1, 2, 3, 0]);
    let ModuleState::Overlord(contain) =
        &list.objects[0].modules[list.objects[0].modules.len() - 2].state
    else {
        panic!("no overlord");
    };
    assert_eq!(
        **contain,
        TransportContain {
            contained: vec![1],
            stealth_units_contained: 0,
            player_entered_mask: 1 << 1,
            load_sounds_enabled: true,
            extra_slots_in_use: 0,
            redirection_activated: true,
            portable_structure_id: None,
            payload_created: true,
            condition_state: 0,
            frame_exit_not_busy: 0,
            containing: false,
            door_close_countdown: 0,
            which_exit_path: 1,
            passengers_allowed_to_fire_set: false,
        }
    );
    let turret = &list.objects[1];
    assert_eq!(
        (turret.contained_by, turret.contained_by_frame),
        (Some(0), 2)
    );
    assert_eq!((turret.disabled_mask, turret.experience_sink), (1 << 3, 1));
    assert_eq!(turret.status & (1 << 4), 1 << 4);
    for other in [2, 3] {
        assert_eq!(list.objects[other].contained_by, None);
    }

    // Each AI machine's construction draws the three attack-move
    // sub-machines' idle offsets and its own; the payload's AI modules draw
    // before the carrier's own.
    let machine_offsets = |o: usize| {
        list.objects[o].modules.iter().find_map(|m| match &m.state {
            ModuleState::Ai(ai) => ai.machine.as_ref().map(|m| {
                (
                    m.attack_move_idle_sleep_offset,
                    m.attack_follow_team_idle_sleep_offset,
                    m.attack_follow_individuals_idle_sleep_offset,
                    m.idle_initial_sleep_offset,
                )
            }),
            _ => None,
        })
    };
    let offsets: Vec<_> = [1, 3, 0].iter().map(|&o| machine_offsets(o)).collect();
    let mut expected = Random::new(1);
    let draws: Vec<_> = (0..3)
        .map(|_| {
            let attack_move = expected.inclusive_i32(0, 60) as u16;
            let follow_team = expected.inclusive_i32(0, 60) as u16;
            let follow_individuals = expected.inclusive_i32(0, 60) as u16;
            let idle = expected.inclusive_i32(0, 60) as u16;
            (attack_move, follow_team, follow_individuals, idle)
        })
        .collect();
    assert_eq!(offsets, draws.into_iter().map(Some).collect::<Vec<_>>());
}

#[test]
fn a_minefield_rings_its_object_once_upgraded() {
    use iron_dunes_logic::minefield::GenerateMinefield;
    use iron_dunes_logic::properties::update_obj_values_from_map_properties;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let layer = data.things.find_index(b"Minelayer").unwrap();
    let mine = data.things.find_index(b"FieldMine").unwrap();
    let player = players.players[1].default_team.unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(3);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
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
    let index = new_object(&mut list, &mut ctx, layer, Some(player), 0).unwrap();
    list.objects[index].position = [100.0, 200.0, 0.0];
    let mut expected = ctx.random.clone();
    let mut properties = Dict::default();
    let key = ctx.name_keys.name_to_key(b"objectGrantUpgrade0");
    properties.set(key, DictValue::AsciiString(b"Upgrade_Mines".to_vec()));
    update_obj_values_from_map_properties(&mut list, index, &properties, &mut ctx).unwrap();

    // The box's bounding circle (50) and a mine's radius: one ring of
    // ceil(2 pi 80 / 60) mines, as the next would be past 40.
    let radius = 80.0f32;
    let pi = std::f32::consts::PI;
    let inc = 2.0 * pi / 9.0;
    // FieldMine's bounding radius (30) times the retail-parsed 10% jitter.
    let mine_jitter = 30.0 * (10.0 * 0.01);
    let mines: Vec<_> = list.objects.iter().skip(1).collect();
    assert_eq!(mines.len(), 9);
    let mut angle = 0.0f32;
    for made in &mines {
        // `placeMinesAroundCircle` multiplies by the extended `Cos`/`Sin`
        // on the x87 stack (0x66f2ce-0x66f2e4).
        let (sin, cos) = iron_dunes_core::fast_math::x87_sin_cos_ext(angle);
        let x = 100.0
            + iron_dunes_core::fast_math::x87_mul_ext(radius, cos)
            + expected.real_f32(-mine_jitter, mine_jitter);
        let y = 200.0
            + iron_dunes_core::fast_math::x87_mul_ext(radius, sin)
            + expected.real_f32(-mine_jitter, mine_jitter);
        let orient = expected.real_f32(-pi, pi);
        assert_eq!(made.template, mine);
        assert_eq!(made.team, player);
        assert_eq!((made.position, made.orientation), ([x, y, 0.0], orient));
        assert_eq!(made.producer, list.objects[index].id);
        let ModuleState::Minefield(field) = &made.modules[made.modules.len() - 1].state else {
            panic!("a MinefieldBehavior");
        };
        assert_eq!(
            (field.virtual_mines_remaining, field.scoot_frames_left),
            (8, 0)
        );
        angle += inc;
    }
    assert_eq!(*ctx.random, expected);
    let state = list.objects[index]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(g) => Some(g),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        **state,
        GenerateMinefield {
            generated: true,
            mine_list: (2..=10).collect(),
            ..GenerateMinefield::default()
        }
    );
}

#[test]
fn due_update_modules_run_in_heap_order_and_sleep() {
    use iron_dunes_logic::frame::update_objects;
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game(false);
    let template = |name: &[u8]| data.things.find_index(name).unwrap();
    let (hut, trap, field) = (
        template(b"TechHut"),
        template(b"Trap"),
        template(b"Minefield"),
    );
    let (neutral, player) = (
        players.players[0].default_team,
        players.players[1].default_team,
    );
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
    let neutral_hut = new_object(&mut list, &mut ctx, hut, neutral, 0).unwrap();
    let captured_hut = new_object(&mut list, &mut ctx, hut, player, 0).unwrap();
    let held_trap = new_object(&mut list, &mut ctx, trap, player, 0).unwrap();
    let watching = new_object(&mut list, &mut ctx, field, player, 0).unwrap();
    // Held, the trap does not update, so its detonation is not reached.
    list.objects[held_trap].disabled_mask = 1 << 3;
    list.objects[held_trap].disabled_till_frame[3] = UPDATE_SLEEP_FOREVER;

    // Nothing is due on frame 0: registration wakes modules on frame 1.
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.frame, 1);
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.frame, 2);
    let last = |object: usize| {
        schedule(
            &list.objects[object],
            list.objects[object].modules.len() - 1,
        )
    };
    // A neutral tech building sleeps forever; a playable side's pulses
    // every 500 ms.
    assert_eq!(last(neutral_hut), Some((UPDATE_SLEEP_FOREVER, 2)));
    assert_eq!(last(captured_hut), Some((1 + 15, 2)));
    // The held trap and the upgradable minefield wake next frame.
    assert_eq!(last(held_trap), Some((2, 2)));
    assert_eq!(last(watching), Some((2, 2)));

    // Once the trap is no longer disabled, its update is reached: with
    // every slot primary, it is in its detonation slot. This fixture has no
    // body, so the kill is a no-op, but the trap records the detonation.
    list.objects[held_trap].disabled_mask = 0;
    update_objects(&mut list, &mut ctx).expect("the trap detonates");
    let trap = list.objects[held_trap]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::DemoTrap(trap) => Some(trap),
            _ => None,
        })
        .expect("a demo trap");
    assert!(trap.detonated);
}
