// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The live skirmish runner and the client's read-only queries: the runner
//! with no commands is `run_scenario` frame for frame, the queries leave the
//! logic's CRC unchanged, and a client's messages go through the normal
//! command path.

use oxide_hour_data::command::GUI_COMMAND_NAMES;
use oxide_hour_logic::client;
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::economy::MSG_QUEUE_UNIT_CREATE;
use oxide_hour_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_tools::headless::{
    run_scenario, run_skirmish, InstallPaths, ScenarioOptions, SkirmishOptions,
};
use std::io;
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

fn crc(list: &ObjectList, ctx: &NewObjectContext<'_>) -> u32 {
    oxide_hour_logic::logic_crc::logic_crc(
        list,
        ctx.weapons,
        ctx.random,
        ctx.players,
        ctx.ai_data,
        &[],
        &mut |crc| oxide_hour_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
    )
}

const FRAMES: u32 = 90;

fn scenario() -> ScenarioOptions {
    ScenarioOptions {
        map: Some("Tournament Desert".to_owned()),
        seed: 0,
        start_frame: 0,
        frames: FRAMES,
    }
}

/// The CRC before each frame of a skirmish, with `each` run before it.
fn skirmish_crcs(
    paths: &InstallPaths,
    mut each: impl FnMut(&mut oxide_hour_tools::headless::LiveFrame<'_, '_>),
) -> io::Result<Vec<u32>> {
    let options = SkirmishOptions {
        scenario: scenario(),
        ..SkirmishOptions::default()
    };
    let mut crcs = Vec::new();
    run_skirmish(paths, &options, |frame| {
        if crcs.len() as u32 == FRAMES {
            return Ok(false);
        }
        crcs.push(crc(frame.list, frame.ctx));
        each(frame);
        Ok(true)
    })?;
    Ok(crcs)
}

/// Every query a client's control bar and placement cursor make, for each
/// of the human's objects.
fn ask_everything(list: &ObjectList, ctx: &mut NewObjectContext<'_>, human: usize) -> usize {
    let mut legal = 0;
    for &object in &list.registered {
        if client::controlling_player(list, ctx, object) != human {
            continue;
        }
        let position = list.objects[object].position;
        for button in client::command_buttons(list, ctx, object) {
            let b = ctx.commands.buttons[button].clone();
            if let Some(thing) = b.thing_template {
                client::is_possible_to_make_unit(list, ctx, object, thing);
                client::cost_to_build(ctx, human, thing);
                if GUI_COMMAND_NAMES[b.command] == "DOZER_CONSTRUCT" {
                    for (dx, dy) in [(120.0, 0.0), (0.0, 120.0), (-120.0, 0.0), (0.0, -120.0)] {
                        let site = [position[0] + dx, position[1] + dy, position[2]];
                        if client::is_placement_legal(list, ctx, site, thing, 0.0, object)
                            .expect("a legality answer")
                        {
                            legal += 1;
                        }
                    }
                }
            }
            if let Some(key) = b.upgrade_template {
                if let Some(u) = ctx
                    .upgrades
                    .templates
                    .iter()
                    .rposition(|u| u.name_key == key)
                {
                    client::can_produce_upgrade(list, ctx, object, u);
                }
            }
        }
        if let Some(production) = oxide_hour_logic::production::production(list, ctx, object) {
            for entry in production.queue.clone() {
                let p = client::percent_complete(list, ctx, object, &entry);
                assert!((0.0..=100.0).contains(&p), "{p}");
            }
        }
    }
    legal
}

#[test]
fn the_live_runner_with_no_commands_is_the_scenario_runner() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let mut scenario_crcs = Vec::new();
    run_scenario(&paths, &scenario(), |list, ctx, _| {
        scenario_crcs.push(crc(list, ctx));
        Ok(())
    })?;
    let live = skirmish_crcs(&paths, |_| {})?;
    assert_eq!(live.len(), FRAMES as usize);
    assert_eq!(live, scenario_crcs);
    Ok(())
}

#[test]
fn client_queries_leave_the_logic_unchanged() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let untouched = skirmish_crcs(&paths, |_| {})?;
    let mut legal = 0;
    let asked = skirmish_crcs(&paths, |frame| {
        let before = crc(frame.list, frame.ctx);
        legal += ask_everything(frame.list, frame.ctx, frame.human);
        assert_eq!(
            crc(frame.list, frame.ctx),
            before,
            "a query changed the logic"
        );
    })?;
    assert_eq!(asked, untouched);
    // The dozer has somewhere to build next to it.
    assert!(legal > 0, "no legal placement found");
    Ok(())
}

#[test]
fn a_queued_unit_goes_through_the_command_list_and_is_paid_for() -> io::Result<()> {
    let Some(paths) = opt_in_install() else {
        return Ok(());
    };
    let options = SkirmishOptions {
        scenario: scenario(),
        ..SkirmishOptions::default()
    };
    let mut start_money = None;
    let mut end_money = 0;
    let mut queued_at = None;
    run_skirmish(&paths, &options, |frame| {
        let (list, ctx) = (&*frame.list, &mut *frame.ctx);
        let money = ctx.players.players[frame.human].money;
        start_money.get_or_insert(money);
        end_money = money;
        if ctx.frame == 5 {
            // Select the command centre, then queue its dozer button's
            // unit with the id a client would request.
            let (cc, dozer) = list
                .registered
                .iter()
                .find_map(|&o| {
                    if client::controlling_player(list, ctx, o) != frame.human {
                        return None;
                    }
                    client::command_buttons(list, ctx, o)
                        .into_iter()
                        .find_map(|b| {
                            let b = &ctx.commands.buttons[b];
                            (GUI_COMMAND_NAMES[b.command] == "UNIT_BUILD")
                                .then_some(b.thing_template)
                                .flatten()
                                .map(|t| (o, t))
                        })
                })
                .expect("a factory");
            let mut select = GameMessage::new(MSG_CREATE_SELECTED_GROUP, frame.human as i32);
            select
                .append_boolean_argument(true)
                .append_object_id_argument(list.objects[cc].id);
            frame.commands.append(select);
            let mut queue = GameMessage::new(MSG_QUEUE_UNIT_CREATE, frame.human as i32);
            queue
                .append_integer_argument(i32::from(ctx.things.templates[dozer].template_id))
                .append_integer_argument(1);
            frame.commands.append(queue);
            queued_at = Some(ctx.frame);
        }
        Ok(ctx.frame < 10)
    })?;
    assert_eq!(queued_at, Some(5));
    let start = start_money.expect("a frame");
    assert!(end_money < start, "money {start} -> {end_money}");
    Ok(())
}
