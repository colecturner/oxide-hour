//! A corpus replay's Advanced Control Rods: the drawable conditions
//! `PowerPlantUpdate` sets, which the logic does not keep, follow its
//! rods. Retail shows the extended rods' sparks (the reactor's green
//! glow) in `POWER_PLANT_UPGRADED`, which the port's draw never picked.

use crate::animate::power_plant_conditions;
use oxide_hour_data::module::ModuleData;
use oxide_hour_logic::art::condition_bit;
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::replay::{run_replay_observed, ReplayOptions};
use std::collections::HashMap;

/// The 2v2 corpus replay on which player Nic buys the rods at a USA power
/// plant before frame 4000 (retail's screenshot of frame 4000 shows them).
const REPLAY: &str = "Replays/00-41-30_2v2_Nic_BOMD2MAS_HardAI_HardAI.rep";
const UNTIL: u32 = 4_000;

#[test]
#[cfg_attr(debug_assertions, ignore = "the release suite plays the replay")]
fn extended_rods_turn_upgrading_then_upgraded_after_their_extend_time() {
    let (Ok(paths), Some(corpus)) = (
        InstallPaths::from_env(),
        oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS"),
    ) else {
        eprintln!(
            "skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory and \
             OXIDE_HOUR_REPLAY_CORPUS to the 1.04 replay corpus"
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
    let (upgrading, upgraded) = (
        condition_bit("POWER_PLANT_UPGRADING"),
        condition_bit("POWER_PLANT_UPGRADED"),
    );
    // Each plant's first upgrading and first upgraded frame, and its
    // `RodsExtendTime` in frames.
    let mut seen: HashMap<u32, (Option<u32>, Option<u32>)> = HashMap::new();
    let mut extend_time = None;
    run_replay_observed(&paths, &replay, &options, &mut |list, ctx, _map| {
        for &i in &list.registered {
            let o = &list.objects[i];
            let template = &ctx.things.templates[o.template];
            if template.name != b"AmericaPowerPlant" {
                continue;
            }
            extend_time = extend_time.or_else(|| {
                template.behavior_modules.iter().find_map(|n| {
                    match &ctx.things.module_data[n.data].data {
                        ModuleData::PowerPlantUpdate(d) => Some(d.rods_extend_time),
                        _ => None,
                    }
                })
            });
            let c = power_plant_conditions(list, i);
            assert_ne!(c, upgrading | upgraded, "never both at once");
            let entry = seen.entry(o.id).or_default();
            if c == upgrading && entry.0.is_none() {
                entry.0 = Some(ctx.frame);
            }
            if c == upgraded && entry.1.is_none() {
                assert!(
                    entry.0.is_some(),
                    "plant {} upgraded before upgrading",
                    o.id
                );
                entry.1 = Some(ctx.frame);
            }
        }
        Ok(true)
    })
    .expect("the replay");
    let extend_time = extend_time.expect("a power plant");
    let upgraded: Vec<_> = seen.values().filter_map(|&(a, b)| Some((a?, b?))).collect();
    assert!(
        !upgraded.is_empty(),
        "a plant's rods extend by frame {UNTIL}: {seen:?}"
    );
    for (from, to) in upgraded {
        // The update wakes `RodsExtendTime` frames after `extendRods`.
        assert_eq!(
            to - from,
            extend_time,
            "upgrading at {from}, upgraded at {to}"
        );
    }
}
