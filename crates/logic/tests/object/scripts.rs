//! Map scripts: timers, flags, counters and subroutines, conditions on named
//! objects and players, and actions on money, teams, units, sciences and the
//! game's end.

use super::*;

#[test]
fn scripts_run_timers_flags_and_subroutines_in_order() {
    use iron_dunes_map::script_templates::{action, condition};
    let is_true = || when(condition::CONDITION_TRUE, Vec::new());
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![is_true()],
            vec![
                then(
                    action::SET_TIMER,
                    vec![name_parameter(b"T"), int_parameter(3)],
                ),
                then(
                    action::SET_MILLISECOND_TIMER,
                    vec![name_parameter(b"M"), real_parameter(0.5)],
                ),
                then(
                    action::SET_COUNTER,
                    vec![name_parameter(b"C"), int_parameter(5)],
                ),
            ],
        )
    };
    // Fires once its timer has run out, then turns itself off.
    let fire = script(
        b"Fire",
        vec![when(condition::TIMER_EXPIRED, vec![name_parameter(b"T")])],
        vec![
            then(
                action::INCREMENT_COUNTER,
                vec![int_parameter(1), name_parameter(b"C")],
            ),
            then(
                action::SET_FLAG,
                vec![name_parameter(b"F"), int_parameter(1)],
            ),
            then(action::DISABLE_SCRIPT, vec![name_parameter(b"Fire")]),
        ],
    );
    let subroutine = Script {
        is_subroutine: true,
        ..script(
            b"Sub",
            vec![is_true()],
            vec![then(
                action::INCREMENT_COUNTER,
                vec![int_parameter(10), name_parameter(b"C")],
            )],
        )
    };
    // Run on the same frame, as it comes after what set its flag.
    let caller = Script {
        is_one_shot: true,
        ..script(
            b"Caller",
            vec![when(
                condition::FLAG,
                vec![name_parameter(b"F"), int_parameter(1)],
            )],
            vec![then(action::CALL_SUBROUTINE, vec![name_parameter(b"Sub")])],
        )
    };
    // Off until the counter passes 15, when its neighbour enables it.
    let off = Script {
        is_active: false,
        ..script(
            b"Off",
            vec![is_true()],
            vec![then(
                action::SET_FLAG,
                vec![name_parameter(b"Enabled"), int_parameter(1)],
            )],
        )
    };
    let enabler = script(
        b"Enabler",
        vec![when(
            condition::COUNTER,
            vec![name_parameter(b"C"), int_parameter(4), int_parameter(15)],
        )],
        vec![then(action::ENABLE_SCRIPT, vec![name_parameter(b"Off")])],
    );
    let scripts = ScriptList {
        scripts: vec![start, fire, subroutine, caller, off, enabler],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        6,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            let c = engine.counter(b"C");
            match frame {
                // Set on the first update, not yet counted down.
                1 => {
                    assert_eq!(engine.counter(b"T"), Some(3));
                    // Half a second is 15.0 frames, and REAL_TO_INT_CEIL of an
                    // exact 15.0 is 16 (ea-BaseType.h:222-243,
                    // ea-ScriptEngine.cpp:6752).
                    assert_eq!(engine.counter(b"M"), Some(16));
                    assert_eq!(c, Some(5));
                }
                // The timer is at 1 after the third update.
                3 => assert_eq!(c, Some(5)),
                // At 0 on the fourth: the increment, the flag and the call.
                4 => {
                    assert_eq!(c, Some(16));
                    assert_eq!(engine.flag(b"F"), Some(true));
                    assert_eq!(engine.flag(b"Enabled"), None);
                }
                // Enabled by a later script, it runs on the next frame.
                5 => assert_eq!(engine.flag(b"Enabled"), Some(true)),
                // Fire and the caller did not run again.
                6 => {
                    assert_eq!(c, Some(16));
                    assert_eq!(engine.counter(b"T"), Some(-1));
                }
                _ => {}
            }
        },
    )
    .unwrap();
}

#[test]
fn counters_and_flags_past_the_limit_share_slot_zero() {
    // Retail's m_counters and m_flags hold 256 slots, slot 0 unnamed, so
    // allocateCounter and allocateFlag return 0 for every name past the
    // 255th (ScriptEngine.cpp:6130, :6268). ScriptEngine::update counts
    // down from slot 1, so a timer in slot 0 never expires. ShockWave's
    // six-AI defcon6 (sw15craft a3) names 257 counters, and China's
    // "Invasion Alert - Catch0" never fires in retail.
    use iron_dunes_map::script_templates::{action, condition};
    let mut fill = Vec::new();
    for i in 0..255 {
        let name = format!("C{i}");
        fill.push(then(
            action::SET_COUNTER,
            vec![name_parameter(name.as_bytes()), int_parameter(1)],
        ));
        let name = format!("F{i}");
        fill.push(then(
            action::SET_FLAG,
            vec![name_parameter(name.as_bytes()), int_parameter(0)],
        ));
    }
    fill.push(then(
        action::SET_TIMER,
        vec![name_parameter(b"Late"), int_parameter(2)],
    ));
    fill.push(then(
        action::SET_FLAG,
        vec![name_parameter(b"ExtraFlag"), int_parameter(1)],
    ));
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            fill,
        )
    };
    let fire = script(
        b"Fire",
        vec![when(
            condition::TIMER_EXPIRED,
            vec![name_parameter(b"Late")],
        )],
        vec![then(
            action::SET_COUNTER,
            vec![name_parameter(b"C0"), int_parameter(99)],
        )],
    );
    // Another name past the limit reads the same slot.
    let shared = Script {
        is_one_shot: true,
        ..script(
            b"Shared",
            vec![when(
                condition::FLAG,
                vec![name_parameter(b"OtherFlag"), int_parameter(1)],
            )],
            vec![then(
                action::SET_COUNTER,
                vec![name_parameter(b"C1"), int_parameter(7)],
            )],
        )
    };
    let scripts = ScriptList {
        scripts: vec![start, fire, shared],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        6,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            if frame == 0 {
                return;
            }
            let engine = list.scripts.as_ref().unwrap();
            assert_eq!(engine.counters.len(), 255);
            assert_eq!(engine.flags.len(), 255);
            assert_eq!(engine.counter(b"Late"), None);
            assert_eq!(engine.flag(b"ExtraFlag"), None);
            assert_eq!(engine.spare_counter.value, 2, "frame {frame}");
            assert!(engine.spare_counter.is_countdown_timer);
            assert!(engine.spare_flag.1);
            assert_eq!(engine.counter(b"C0"), Some(1), "frame {frame}");
            assert_eq!(engine.counter(b"C1"), Some(7));
        },
    )
    .unwrap();
}

#[test]
fn script_conditions_ask_of_named_objects_and_players() {
    use iron_dunes_map::script_templates::{action, condition};
    let set = |flag: &[u8]| {
        vec![then(
            action::SET_FLAG,
            vec![name_parameter(flag), int_parameter(1)],
        )]
    };
    // Player_1 has one dozer, none of the others, and no money.
    let has = script(
        b"Has",
        vec![when(
            condition::PLAYER_HAS_OBJECT_COMPARISON,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(2),
                int_parameter(1),
                name_parameter(b"Dozer"),
            ],
        )],
        set(b"Has"),
    );
    let has_not = script(
        b"HasNot",
        vec![when(
            condition::PLAYER_HAS_OBJECT_COMPARISON,
            vec![
                name_parameter(b"Player_1"),
                int_parameter(2),
                int_parameter(1),
                name_parameter(b"Rock"),
            ],
        )],
        set(b"HasNot"),
    );
    // The current player's side, by <This Player>.
    let faction = script(
        b"Faction",
        vec![when(
            condition::SKIRMISH_PLAYER_FACTION,
            vec![name_parameter(b"<This Player>"), name_parameter(b"America")],
        )],
        set(b"Faction"),
    );
    // Nothing was ever named this.
    let destroyed = script(
        b"Destroyed",
        vec![when(
            condition::NAMED_DESTROYED,
            vec![name_parameter(b"Nobody")],
        )],
        set(b"Destroyed"),
    );
    let not_all_destroyed = script(
        b"AllDestroyed",
        vec![when(
            condition::PLAYER_ALL_DESTROYED,
            vec![name_parameter(b"Player_1")],
        )],
        set(b"AllDestroyed"),
    );
    let scripts = ScriptList {
        scripts: vec![has, has_not, faction, destroyed, not_all_destroyed],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        2,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            if frame == 2 {
                let engine = list.scripts.as_ref().unwrap();
                assert_eq!(engine.flag(b"Has"), Some(true));
                assert_eq!(engine.flag(b"HasNot"), None);
                assert_eq!(engine.flag(b"Faction"), Some(true));
                assert_eq!(engine.flag(b"Destroyed"), None);
                assert_eq!(engine.flag(b"AllDestroyed"), None);
            }
        },
    )
    .unwrap();
}

#[test]
fn script_actions_set_money_relations_and_lists() {
    use iron_dunes_map::script_templates::action;
    // Scripts run in order, so this asks after the money has changed.
    let credits = script(
        b"Credits",
        vec![when(
            iron_dunes_map::script_templates::condition::PLAYER_HAS_CREDITS,
            vec![
                int_parameter(75),
                int_parameter(2),
                name_parameter(b"Player_1"),
            ],
        )],
        vec![then(
            action::SET_FLAG,
            vec![name_parameter(b"Credits"), int_parameter(1)],
        )],
    );
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Once",
                vec![when(
                    iron_dunes_map::script_templates::condition::CONDITION_TRUE,
                    Vec::new(),
                )],
                vec![
                    then(
                        action::PLAYER_SET_MONEY,
                        vec![name_parameter(b"Player_1"), int_parameter(100)],
                    ),
                    then(
                        action::PLAYER_GIVE_MONEY,
                        vec![name_parameter(b"Player_1"), int_parameter(-30)],
                    ),
                    then(
                        action::PLAYER_GIVE_MONEY,
                        vec![name_parameter(b"Player_1"), int_parameter(5)],
                    ),
                    then(
                        action::PLAYER_AFFECT_RECEIVING_EXPERIENCE,
                        vec![name_parameter(b"Player_1"), real_parameter(0.5)],
                    ),
                    then(
                        action::PLAYER_DISABLE_UNIT_CONSTRUCTION,
                        vec![name_parameter(b"Player_1")],
                    ),
                    then(
                        action::SCRIPTING_OVERRIDE_HULK_LIFETIME,
                        vec![real_parameter(2.0)],
                    ),
                ],
            ),
            credits,
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            if frame == 1 {
                let engine = list.scripts.as_ref().unwrap();
                assert_eq!(engine.flag(b"Credits"), Some(true));
                assert_eq!(list.hulk_max_lifetime_override, 60);
            }
        },
    )
    .unwrap();
}

#[test]
fn script_actions_set_a_teams_attitude_and_repulsor() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let scripts = ScriptList {
        scripts: vec![script(
            b"Once",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![
                then(action::TEAM_SET_ATTITUDE, vec![team(), int_parameter(2)]),
                then(action::TEAM_SET_REPULSOR, vec![team(), int_parameter(1)]),
                then(action::TEAM_STOP, vec![team()]),
            ],
        )],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, made, frame| {
            let o = &list.objects[made];
            if frame == 1 {
                assert_eq!(last_ai(o).attitude, 2);
                assert_ne!(o.status & 1 << 9, 0);
                assert_eq!(
                    last_ai(o).last_command_source,
                    iron_dunes_logic::module::CommandSource::Script
                );
            }
        },
    )
    .unwrap();
}

#[test]
fn script_attack_priority_sets_reach_the_team_and_new_buildability() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let set = || name_parameter(b"Set");
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Once",
                vec![when(condition::CONDITION_TRUE, Vec::new())],
                vec![
                    then(
                        action::SET_ATTACK_PRIORITY_THING,
                        vec![set(), name_parameter(b"Dozer"), int_parameter(7)],
                    ),
                    then(
                        action::SET_DEFAULT_ATTACK_PRIORITY,
                        vec![set(), int_parameter(3)],
                    ),
                    then(action::TEAM_APPLY_ATTACK_PRIORITY_SET, vec![team(), set()]),
                    then(
                        action::TECHTREE_MODIFY_BUILDABILITY_OBJECT,
                        vec![name_parameter(b"Dozer"), int_parameter(2)],
                    ),
                    then(
                        action::CHOOSE_VICTIM_ALWAYS_USES_NORMAL,
                        vec![int_parameter(1)],
                    ),
                ],
            ),
            // A power nothing has is never ready, and nothing noted it.
            script(
                b"Power",
                vec![when(
                    condition::SKIRMISH_SPECIAL_POWER_READY,
                    vec![name_parameter(b"Player_1"), name_parameter(b"NoSuchPower")],
                )],
                vec![then(
                    action::SET_FLAG,
                    vec![name_parameter(b"Power"), int_parameter(1)],
                )],
            ),
            script(
                b"Triggered",
                vec![when(
                    condition::PLAYER_TRIGGERED_SPECIAL_POWER,
                    vec![name_parameter(b"Player_1"), name_parameter(b"NoSuchPower")],
                )],
                vec![then(
                    action::SET_FLAG,
                    vec![name_parameter(b"Triggered"), int_parameter(1)],
                )],
            ),
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        2,
        |_| {},
        None,
        Some(scripts),
        |list, made, frame| {
            if frame < 1 {
                return;
            }
            let engine = list.scripts.as_ref().unwrap();
            assert_eq!(engine.attack_infos.len(), 2);
            let info = &engine.attack_infos[1];
            assert_eq!(info.name, b"Set");
            assert_eq!(info.default_priority, 3);
            assert_eq!(info.priorities.get(&list.objects[made].template), Some(&7));
            assert_eq!(last_ai(&list.objects[made]).attack_info, Some(1));
            assert_eq!(
                list.buildable_overrides.get(&list.objects[made].template),
                Some(&2)
            );
            assert!(engine.choose_victim_always_uses_normal);
            assert_ne!(engine.flag(b"Power"), Some(true));
            assert_ne!(engine.flag(b"Triggered"), Some(true));
        },
    )
    .unwrap();
}

#[test]
fn script_actions_freeze_time_and_end_the_game() {
    use iron_dunes_map::script_templates::{action, condition};
    let is_true = || vec![when(condition::CONDITION_TRUE, Vec::new())];
    let flag = |name: &[u8]| vec![name_parameter(name), int_parameter(1)];
    // Frozen on the first update, thawed on the next, so a frame takes two.
    let scripts = ScriptList {
        scripts: vec![
            script(
                b"Thaw",
                vec![when(condition::FLAG, flag(b"Frozen"))],
                vec![then(action::UNFREEZE_TIME, Vec::new())],
            ),
            Script {
                is_one_shot: true,
                ..script(
                    b"Freeze",
                    is_true(),
                    vec![
                        then(action::FREEZE_TIME, Vec::new()),
                        then(action::SET_FLAG, flag(b"Frozen")),
                    ],
                )
            },
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame == 1 {
                assert!(!engine.freeze_by_script);
                assert_eq!(engine.flag(b"Frozen"), Some(true));
            }
        },
    )
    .unwrap();
    // The game ends: the win is noted, and scripts stop as the timer runs.
    let scripts = ScriptList {
        scripts: vec![script(
            b"Win",
            is_true(),
            vec![then(action::VICTORY, Vec::new())],
        )],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        3,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame >= 1 {
                assert_eq!(engine.victorious, Some(true));
                assert_eq!(engine.end_game_timer, 120 - (frame as i32 - 1));
            }
        },
    )
    .unwrap();
}

#[test]
fn script_actions_give_a_unit_orders_by_name_and_change_its_flags() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let scripts = ScriptList {
        scripts: vec![script(
            b"Once",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![
                then(
                    action::TEAM_AFFECT_OBJECT_PANEL_FLAGS,
                    vec![team(), name_parameter(b"AI Recruitable"), int_parameter(0)],
                ),
                then(
                    action::TEAM_AFFECT_OBJECT_PANEL_FLAGS,
                    vec![team(), name_parameter(b"Unsellable"), int_parameter(1)],
                ),
                then(
                    action::TEAM_AVAILABLE_FOR_RECRUITMENT,
                    vec![team(), int_parameter(0)],
                ),
                then(action::TEAM_SET_UNMANNED_STATUS, vec![team()]),
            ],
        )],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        1,
        |_| {},
        None,
        Some(scripts),
        |list, made, frame| {
            let o = &list.objects[made];
            if frame == 1 {
                assert!(!last_ai(o).is_recruitable);
                assert_ne!(o.disabled_mask & 1 << 5, 0);
                assert_eq!(o.team, 0, "the neutral default team");
            }
        },
    )
    .unwrap();
}

#[test]
fn a_sequential_script_runs_its_actions_in_turn_and_waits_when_told() {
    use iron_dunes_map::script_templates::{action, condition};
    let team = || name_parameter(b"teamPlayer_1");
    let set = |flag: &[u8]| {
        then(
            action::SET_FLAG,
            vec![name_parameter(flag), int_parameter(1)],
        )
    };
    let sequence = Script {
        is_subroutine: true,
        ..script(
            b"Sequence",
            Vec::new(),
            vec![
                set(b"First"),
                then(
                    action::TEAM_IDLE_FOR_FRAMECOUNT,
                    vec![team(), int_parameter(5)],
                ),
                set(b"Second"),
            ],
        )
    };
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![then(
                action::TEAM_EXECUTE_SEQUENTIAL_SCRIPT,
                vec![team(), name_parameter(b"Sequence")],
            )],
        )
    };
    let scripts = ScriptList {
        scripts: vec![sequence, start],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        8,
        |_| {},
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame >= 1 {
                assert_eq!(engine.flag(b"First"), Some(true));
            }
            // The first update starts the count; five more use it up.
            assert_eq!(engine.flag(b"Second") == Some(true), frame >= 6, "{frame}");
            assert_eq!(
                engine.sequential_scripts.is_empty(),
                frame == 0 || frame >= 6
            );
        },
    )
    .unwrap();
}

#[test]
fn a_script_buys_a_science_its_player_can_afford() {
    use iron_dunes_map::script_templates::{action, condition};
    let buy = |science: &[u8]| {
        then(
            action::PLAYER_PURCHASE_SCIENCE,
            vec![name_parameter(b"Player_1"), name_parameter(science)],
        )
    };
    let has = |science: &[u8], flag: &[u8]| {
        script(
            flag,
            vec![when(
                condition::PLAYER_ACQUIRED_SCIENCE,
                vec![name_parameter(b"Player_1"), name_parameter(science)],
            )],
            vec![then(
                action::SET_FLAG,
                vec![name_parameter(flag), int_parameter(1)],
            )],
        )
    };
    let start = Script {
        is_one_shot: true,
        ..script(
            b"Start",
            vec![when(condition::CONDITION_TRUE, Vec::new())],
            vec![
                buy(b"SCIENCE_Dear"),
                buy(b"SCIENCE_Bought"),
                buy(b"SCIENCE_Nothing"),
            ],
        )
    };
    let scripts = ScriptList {
        scripts: vec![
            start,
            has(b"SCIENCE_Bought", b"Bought"),
            has(b"SCIENCE_Dear", b"Dear"),
        ],
        groups: Vec::new(),
    };
    run_frames_with_scripts(
        b"Dozer",
        3,
        |players| players.players[1].science_purchase_points = 1,
        None,
        Some(scripts),
        |list, _, frame| {
            let engine = list.scripts.as_ref().unwrap();
            if frame >= 2 {
                // One point buys the cheap one; the dear one is out of reach.
                assert_eq!(engine.flag(b"Bought"), Some(true));
                assert_ne!(engine.flag(b"Dear"), Some(true));
            }
        },
    )
    .unwrap();
}

#[test]
fn a_script_launches_the_rocket_and_the_pad_opens() {
    use iron_dunes_logic::command_button::do_command_button;
    use iron_dunes_logic::module::CommandSource;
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
    pathfind::new_map(&mut list, &ctx);
    let pad = data.things.find_index(b"RocketPad").unwrap();
    let pad = new_object(&mut list, &mut ctx, pad, player, 0).unwrap();
    let button = data.commands.find_button(b"Command_LaunchRocket").unwrap();
    let opening = 1u128
        << iron_dunes_data::module::MODEL_CONDITION_NAMES
            .iter()
            .position(|&n| n == "DOOR_1_OPENING")
            .unwrap();
    let ready = |list: &ObjectList| {
        list.objects[pad]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
                _ => None,
            })
            .unwrap()
    };
    ctx.frame = 10;
    // Disabled, it does nothing.
    list.objects[pad].disabled_mask = 1;
    do_command_button(&mut list, &mut ctx, pad, button, CommandSource::Script).unwrap();
    assert_eq!(list.objects[pad].module_conditions & opening, 0);
    list.objects[pad].disabled_mask = 0;
    do_command_button(&mut list, &mut ctx, pad, button, CommandSource::Script).unwrap();
    // The door opens and the power recharges from now: a second.
    assert_ne!(list.objects[pad].module_conditions & opening, 0);
    assert_eq!(ready(&list), 40);
}
