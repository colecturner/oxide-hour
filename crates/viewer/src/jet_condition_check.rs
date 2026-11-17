//! A corpus replay's MiGs: the drawable conditions `JetAIUpdate` sets,
//! which the port's logic leaves to the client. Retail's flying MiGs trail
//! the wingtip contrails their `JETEXHAUST` state's `ParticleSysBone`s
//! name (retail's screenshot of frame 8000 shows them); the port's draw
//! never picked that state, so it drew none.

use crate::animate::jet_conditions;
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::replay::{run_replay_observed, ReplayOptions};

/// The 2v2 corpus replay with China MiGs in the air by frame 8000.
const REPLAY: &str = "Replays/00-31-22_2v2_Derky_DESKTOPJ_HardAI_HardAI.rep";
const UNTIL: u32 = 8_000;

#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the replay")]
fn a_flying_jet_has_its_exhaust_and_a_parked_one_none() {
    let (Ok(paths), Some(corpus)) = (
        InstallPaths::from_env(),
        std::env::var_os("IRON_DUNES_REPLAY_CORPUS"),
    ) else {
        eprintln!(
            "skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory and \
             IRON_DUNES_REPLAY_CORPUS to the 1.04 replay corpus"
        );
        return;
    };
    let root = std::path::PathBuf::from(&corpus);
    let replay = root.join(REPLAY);
    let options = ReplayOptions {
        frames: Some(UNTIL),
        user_data_root: Some(root),
        continue_on_mismatch: true,
        ..ReplayOptions::default()
    };
    let (exhaust, afterburner) = (
        condition_bit("JETEXHAUST"),
        condition_bit("JETAFTERBURNER"),
    );
    let (mut flying, mut parked, mut burning) = (0u32, 0u32, 0u32);
    run_replay_observed(&paths, &replay, &options, &mut |list, ctx, _map| {
        for &i in &list.registered {
            let o = &list.objects[i];
            let Some(jet) = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::Ai(ai) => ai.jet.as_ref().map(|j| (j, ai.machine.as_ref())),
                _ => None,
            }) else {
                continue;
            };
            let c = jet_conditions(list, i);
            let moving = o.modules.iter().any(|m| match &m.state {
                ModuleState::Physics(p) => p.vel.iter().any(|v| *v != 0.0),
                _ => false,
            });
            // `JetAIUpdate::update`: exhaust exactly while moving with the
            // air locomotor allowed.
            assert_eq!(
                c & exhaust != 0,
                jet.0.allow_air_loco && moving,
                "jet {} at {}",
                o.id,
                ctx.frame
            );
            if c & exhaust != 0 {
                flying += 1;
            } else if !jet.0.allow_air_loco {
                parked += 1;
            }
            if c & afterburner != 0 {
                burning += 1;
                // Only the pause before takeoff and the takeoff run burn.
                assert!(
                    jet.1.is_some_and(|m| matches!(
                        m.state,
                        AiStateId::PauseBeforeTakeoff(_) | AiStateId::JetFlight(_)
                    )),
                    "jet {} burns outside its takeoff at {}",
                    o.id,
                    ctx.frame
                );
            }
        }
        Ok(true)
    })
    .expect("the replay");
    assert!(flying > 0, "a MiG flies by frame {UNTIL}");
    assert!(parked > 0, "a MiG sits parked by frame {UNTIL}");
    assert!(burning > 0, "a MiG takes off by frame {UNTIL}");
}
