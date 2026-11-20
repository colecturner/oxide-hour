//! Per-player text the HUD and the score screen show: player names, the
//! diplomacy and score screens' rows, defeat announcements, and the
//! academy's advice (`AcademyStats`) built from what the client records.

use super::*;

/// The local player's client-side academy records since the last frame.
/// `recordDoubleClickAttackMoveOrderGiven` needs `m_doubleClickAttackMove`,
/// off by default and not offered by the port, so it never records.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct AcademyClient {
    pub(super) drag_selections: u32,
}

/// Adds the client's academy records to the local player's stats, which
/// the original keeps on the logic's player object (no CRC reads them).
pub(super) fn take_academy_client(shared: &Shared, frame: &mut LiveFrame<'_, '_>) {
    let client = std::mem::take(&mut *lock(&shared.academy_client));
    if let Some(p) = frame.ctx.players.players.get_mut(frame.human) {
        let a = &mut p.academy;
        a.drag_select_units = a.drag_select_units.wrapping_add(client.drag_selections);
    }
}

/// `populatePlayerInfo`'s academy block for the local player: in a
/// skirmish or an internet game, its `calculateAcademyAdvice` tips, each
/// fetched (`"\n\n"` and the label's text); otherwise none, the list left
/// empty. The draws are `GameClientRandomValue`'s, from the client's own
/// generator.
pub(super) fn academy_advice(
    ctx: &NewObjectContext<'_>,
    local: usize,
    listed: bool,
    text: &generals::Text,
) -> Vec<String> {
    use oxide_hour_logic::academy::{client_random_value, AdviceContext};
    use oxide_hour_logic::player::GameMode;
    if !listed
        || !matches!(
            ctx.players.game_mode,
            GameMode::Skirmish | GameMode::Internet
        )
    {
        return Vec::new();
    }
    let Some(player) = ctx.players.players.get(local) else {
        return Vec::new();
    };
    let neutral_vehicles_sniped = ctx
        .players
        .players
        .first()
        .map_or(0, |n| n.academy.vehicles_sniped);
    let advice = AdviceContext {
        now: ctx.frame,
        // `m_useAlternateMouse`: the port has only the default interface.
        alternate_mouse: false,
        local_mines: player.academy.mines,
        neutral_vehicles_sniped,
    };
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0x2545_f491, |d| d.as_nanos() as u64);
    let mut rand = |lo: i32, hi: i32| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        client_random_value((seed >> 32) as u32, lo, hi)
    };
    player
        .academy
        .calculate_advice(&advice, &mut rand)
        .unwrap_or_default()
        .into_iter()
        .map(|label| format!("\n\n{}", text.fetch_shown(label.as_bytes())))
        .collect()
}

/// `getPlayerDisplayName` as a retail skirmish sets it from its slots
/// (`GameSlot::setState`): the human's `SkirmishPreferences::getUserName`,
/// which without a `Skirmish.ini` is the machine's name
/// (`IPEnumeration::getMachineName`), and the computer's `GUI:EasyAI`,
/// `GUI:MediumAI` or `GUI:HardAI` (a negative `difficulty`: the shell's
/// game, whose slots name every computer). Other players keep their own.
pub(super) fn player_names(
    ctx: &NewObjectContext<'_>,
    human: usize,
    computer: usize,
    difficulty: i32,
    text: &generals::Text,
) -> Vec<String> {
    ctx.players
        .players
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i == human {
                machine_name().unwrap_or_else(|| String::from_utf16_lossy(&p.display_name))
            } else if i == computer && difficulty >= 0 {
                let label: &[u8] = match difficulty {
                    0 => b"GUI:EasyAI",
                    2 => b"GUI:HardAI",
                    _ => b"GUI:MediumAI",
                };
                text.fetch_shown(label)
            } else {
                String::from_utf16_lossy(&p.display_name)
            }
        })
        .collect()
}

/// `gethostname`, trimmed; `None` when it is empty or unreadable.
pub(crate) fn machine_name() -> Option<String> {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .ok()
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok())?;
    let name = name.trim().to_string();
    (!name.is_empty()).then_some(name)
}

/// The defeated players `VictoryConditions::update` has told of, seen on
/// the snapshot of `frame` (the state the update of `frame - 1` left).
/// `untold` keeps the defeats it never tells: one on frame 1 or before,
/// and those already there when the client first looked.
pub(super) fn told_defeats(
    untold: &mut Option<Vec<usize>>,
    defeated: &[usize],
    frame: u32,
) -> Vec<usize> {
    let untold = untold.get_or_insert_with(|| defeated.to_vec());
    for &i in defeated {
        if !untold.contains(&i) && frame.saturating_sub(1) <= 1 {
            untold.push(i);
        }
    }
    defeated
        .iter()
        .copied()
        .filter(|i| !untold.contains(i))
        .collect()
}

pub(super) fn player_name(names: &[String], player: usize) -> String {
    names.get(player).cloned().unwrap_or_default()
}

/// `PopulateInGameDiplomacyPopup`: a row per occupied slot, its player
/// found by its `player<n>` name key. Every slot of a replay or a skirmish
/// is in the game (`isInGame`: a computer, or the skirmish's human).
pub(super) fn diplomacy_rows(
    ctx: &NewObjectContext<'_>,
    names: &[String],
    slots: &[oxide_hour_formats::game_info::GameSlot],
    text: &generals::Text,
) -> Vec<diplomacy::Row> {
    let mut rows = Vec::new();
    for (slot_num, slot) in slots.iter().enumerate().take(diplomacy::MAX_SLOTS) {
        if !slot.is_occupied() {
            continue;
        }
        let wanted = format!("player{slot_num}");
        let Some((index, p)) = ctx
            .players
            .players
            .iter()
            .enumerate()
            .take(ctx.players.player_count)
            .find(|(_, p)| ctx.name_keys.key_to_name(p.name_key) == Some(wanted.as_bytes()))
        else {
            continue;
        };
        let alive = !ctx.players.is_defeated.get(index).copied().unwrap_or(false);
        let side = if slot.orig_player_template
            == oxide_hour_formats::game_info::PLAYERTEMPLATE_OBSERVER
        {
            text.fetch_shown(b"GUI:Observer")
        } else if slot.player_template < 0 && p.template.is_none() {
            text.fetch_shown(b"GUI:Random")
        } else {
            p.template
                .and_then(|t| ctx.player_templates.templates.get(t))
                .and_then(|t| t.display_name.as_deref())
                .map(|l| text.fetch_shown(l))
                .unwrap_or_default()
        };
        let team = if slot.is_ai() && slot.team_number == -1 {
            text.fetch_shown(b"Team:AI")
        } else {
            text.fetch_shown(format!("Team:{}", slot.team_number + 1).as_bytes())
        };
        let (status, status_colour) = if alive {
            ("GUI:PlayerAlive", diplomacy::ALIVE)
        } else if p.observer {
            ("GUI:PlayerObserver", diplomacy::OBSERVER)
        } else {
            ("GUI:PlayerDead", diplomacy::DEAD)
        };
        let c = p.color;
        rows.push(diplomacy::Row {
            name: player_name(names, index),
            side,
            team,
            colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8, 255],
            status: text.fetch_shown(status.as_bytes()),
            status_colour,
        });
    }
    rows
}

/// `grabMultiPlayerInfo`'s players: each `player<n>` slot's score, name,
/// colour and side icon, and `populatePlayerInfo`'s counts. The slot is
/// found by its name key (`findPlayerWithNameKey`), which keeps the slot's
/// name after a computer's `m_playerName` becomes its qualified skirmish
/// side (`Player::initFromDict`); the key is read back, not made, so the
/// logic's name keys are left alone.
pub(super) fn score_rows(
    ctx: &NewObjectContext<'_>,
    names: &[String],
    only: Option<usize>,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Vec<score::Row> {
    let mut rows = Vec::new();
    for slot in 0..score::MAX_SLOTS {
        let wanted = format!("player{slot}");
        let found = match only {
            // `grabSinglePlayerInfo`: the local player alone, first.
            Some(local) => ctx
                .players
                .players
                .get(local)
                .filter(|_| slot == 0)
                .map(|p| (local, p)),
            None => ctx
                .players
                .players
                .iter()
                .enumerate()
                .take(ctx.players.player_count)
                .find(|(_, p)| ctx.name_keys.key_to_name(p.name_key) == Some(wanted.as_bytes())),
        };
        let Some((index, p)) = found else {
            continue;
        };
        let k = &p.score_keeper;
        let side_icon = p
            .template
            .and_then(|t| ctx.player_templates.templates.get(t))
            .and_then(|t| images.find(fs, &t.side_icon_image));
        let c = p.color;
        rows.push(score::Row {
            slot,
            player: index,
            name: player_name(names, index),
            colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8, (c >> 24) as u8],
            observer: p.observer,
            score: k.calculate_score(p.money_earned),
            values: [
                k.total_units_built,
                k.total_units_lost,
                k.total_units_destroyed(),
                k.total_buildings_built,
                k.total_buildings_lost,
                k.total_buildings_destroyed(),
                p.money_earned,
            ],
            side_icon,
        });
    }
    rows
}
