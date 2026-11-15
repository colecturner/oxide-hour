//! `LANPreferences`' game settings in `Network.ini`, beside the name
//! (`UserName`, [`super::save_lan_name`]) and the direct connect addresses
//! (`RemoteIP0`.., [`super::lan_direct`]).
//!
//! Retail's keys: `PlayerTemplate` and `Color` (our own slot), and for the
//! host `Map` (quoted-printable), `StartingCash` and `SuperweaponRestrict`
//! (`Yes`/`No`). `LANAPI::OnGameStart` writes them all as the game starts;
//! `OnPlayerLeave` writes the first three when we leave the game options
//! (`LANAPICallbacks.cpp`). `LanGameOptionsMenuInit` reads them back for a
//! game we host, and `OnGameJoin` sends our faction and colour.
//!
//! Not in retail: `NetProfile` (`Enhanced` or `Retail`, set with the
//! lobby's `/profile` command) and the host's other slots, `Slot1` to
//! `Slot7` = `state,faction,colour,team` (`state` one of `Open`, `Closed`,
//! `EasyAI`, `MediumAI`, `HardAI`). A human's slot is saved open, and so
//! is a closed one: the map closes the slots it has no seat for, and a
//! remembered close would keep a friend out of the next game. A new game
//! we host puts each saved computer (or a `Closed` written by hand) back
//! on a slot the map left open. Command-line flags (`--lan-retail`, the `--lan-name` and
//! `--lan-auto-*` choices) override what is saved.

use crate::menus::Prefs;
use iron_dunes_formats::game_info::{GameSlot, SlotState, MAX_SLOTS};

/// `superweaponRestrictionKey`.
const SUPERWEAPON_KEY: &str = "SuperweaponRestrict";
/// `startingCashKey`.
const CASH_KEY: &str = "StartingCash";
/// Port addition: the network profile.
const PROFILE_KEY: &str = "NetProfile";

/// A slot of a game we host, as saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SavedSlot {
    pub state: SlotState,
    pub player_template: i32,
    pub color: i32,
    pub team: i32,
}

/// The saved settings; `None` (or nothing) where `Network.ini` has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanSettings {
    pub player_template: Option<i32>,
    pub color: Option<i32>,
    /// The map path, as the game names it.
    pub map: Option<String>,
    pub starting_cash: Option<u32>,
    pub superweapon_restricted: Option<bool>,
    /// Port addition: `Some(true)` for the retail profile.
    pub retail_profile: Option<bool>,
    /// Port addition: the host's other slots, by index.
    pub slots: Vec<(usize, SavedSlot)>,
}

fn state_name(state: SlotState) -> &'static str {
    match state {
        SlotState::EasyAi => "EasyAI",
        SlotState::MedAi => "MediumAI",
        SlotState::BrutalAi => "HardAI",
        SlotState::Open | SlotState::Player | SlotState::Closed => "Open",
    }
}

fn state_from_name(name: &str) -> Option<SlotState> {
    Some(match name {
        "Open" => SlotState::Open,
        "Closed" => SlotState::Closed,
        "EasyAI" => SlotState::EasyAi,
        "MediumAI" => SlotState::MedAi,
        "HardAI" => SlotState::BrutalAi,
        _ => return None,
    })
}

/// `AsciiStringToQuotedPrintable`: an alphanumeric byte as itself, any
/// other as `_` and two upper-case hex digits.
pub fn ascii_to_quoted_printable(text: &[u8]) -> String {
    let mut out = String::new();
    for &byte in text {
        if byte.is_ascii_alphanumeric() {
            out.push(byte as char);
        } else {
            out.push_str(&format!("_{byte:02X}"));
        }
    }
    out
}

impl LanSettings {
    /// The settings in `prefs` (retail's `atoi`/`strtoul` read a bad
    /// number as 0; this drops it instead).
    pub fn read(prefs: &Prefs) -> Self {
        let get = |key: &str| prefs.entries.get(key).map(String::as_str);
        let number = |key: &str| get(key).and_then(|v| v.trim().parse::<i32>().ok());
        let map = get("Map").map(|v| {
            let bytes = iron_dunes_data::map_cache::quoted_printable_to_ascii(v.as_bytes());
            String::from_utf8_lossy(&bytes).trim().to_owned()
        });
        let slots = (1..MAX_SLOTS)
            .filter_map(|i| {
                let value = get(&format!("Slot{i}"))?;
                let mut parts = value.split(',').map(str::trim);
                let state = state_from_name(parts.next()?)?;
                let mut next = || {
                    parts
                        .next()
                        .and_then(|v| v.parse::<i32>().ok())
                        .unwrap_or(-1)
                };
                let (player_template, color, team) = (next(), next(), next());
                Some((
                    i,
                    SavedSlot {
                        state,
                        player_template,
                        color,
                        team,
                    },
                ))
            })
            .collect();
        Self {
            player_template: number("PlayerTemplate"),
            color: number("Color"),
            map: map.filter(|m| !m.is_empty()),
            starting_cash: get(CASH_KEY).and_then(|v| v.trim().parse().ok()),
            superweapon_restricted: get(SUPERWEAPON_KEY).map(|v| v.eq_ignore_ascii_case("yes")),
            retail_profile: get(PROFILE_KEY).and_then(|v| {
                if v.eq_ignore_ascii_case("retail") {
                    Some(true)
                } else if v.eq_ignore_ascii_case("enhanced") {
                    Some(false)
                } else {
                    None
                }
            }),
            slots,
        }
    }

    /// `OnGameStart` (`starting`) or `OnPlayerLeave`: our faction and
    /// colour; for the host the map, and as the game starts the cash and
    /// the superweapon limit. Not in retail: the host's other slots.
    pub fn save_game(
        prefs: &mut Prefs,
        slots: &[GameSlot],
        local: usize,
        host: Option<(&[u8], u32, bool)>,
        starting: bool,
    ) {
        let mut set = |key: &str, value: String| {
            prefs.entries.insert(key.to_owned(), value);
        };
        if let Some(slot) = slots.get(local) {
            set("PlayerTemplate", slot.player_template.to_string());
            set("Color", slot.color.to_string());
        }
        let Some((map, cash, superweapons)) = host else {
            return;
        };
        set("Map", ascii_to_quoted_printable(map));
        if starting {
            set(
                SUPERWEAPON_KEY,
                if superweapons { "Yes" } else { "No" }.to_owned(),
            );
            set(CASH_KEY, cash.to_string());
        }
        for (i, slot) in slots.iter().enumerate().take(MAX_SLOTS).skip(1) {
            let ai = matches!(
                slot.state,
                SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi
            );
            let (template, color, team) = if ai {
                (slot.player_template, slot.color, slot.team_number)
            } else {
                (-1, -1, -1)
            };
            set(
                &format!("Slot{i}"),
                format!("{},{template},{color},{team}", state_name(slot.state)),
            );
        }
    }

    /// Not in retail: the `/profile` choice.
    pub fn save_profile(prefs: &mut Prefs, retail: bool) {
        prefs.entries.insert(
            PROFILE_KEY.to_owned(),
            if retail { "Retail" } else { "Enhanced" }.to_owned(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(state: SlotState, template: i32, color: i32, team: i32) -> GameSlot {
        GameSlot {
            state,
            player_template: template,
            color,
            team_number: team,
            ..GameSlot::default()
        }
    }

    #[test]
    fn a_hosted_game_round_trips_through_network_ini() {
        let mut slots: [GameSlot; MAX_SLOTS] = Default::default();
        slots[0] = slot(SlotState::Player, 3, 5, 1);
        slots[1] = slot(SlotState::Player, 2, 1, 2);
        slots[2] = slot(SlotState::BrutalAi, 4, 2, 2);
        slots[3] = slot(SlotState::Closed, 0, 0, 0);
        let mut prefs = Prefs::parse("UserName = Bob\nRemoteIP0 = 192.168.1.20:\n");
        let map = b"maps\\tournament desert\\tournament desert.map";
        LanSettings::save_game(&mut prefs, &slots, 0, Some((map, 20000, true)), true);
        LanSettings::save_profile(&mut prefs, true);
        let text = prefs.to_text();
        assert!(text.contains("Map = maps_5Ctournament_20desert_5Ctournament_20desert_2Emap\n"));
        assert!(text.contains("SuperweaponRestrict = Yes\n"));
        assert!(text.contains("StartingCash = 20000\n"));
        assert!(text.contains("Slot2 = HardAI,4,2,2\n"));
        // The name and addresses stay.
        assert!(text.contains("UserName = Bob\n"));

        let read = LanSettings::read(&Prefs::parse(&text));
        assert_eq!(read.player_template, Some(3));
        assert_eq!(read.color, Some(5));
        assert_eq!(read.map.as_deref().map(str::as_bytes), Some(&map[..]));
        assert_eq!(read.starting_cash, Some(20000));
        assert_eq!(read.superweapon_restricted, Some(true));
        assert_eq!(read.retail_profile, Some(true));
        let saved = |state, player_template, color, team| SavedSlot {
            state,
            player_template,
            color,
            team,
        };
        let open = saved(SlotState::Open, -1, -1, -1);
        assert_eq!(
            read.slots,
            [
                (1, open),
                (2, saved(SlotState::BrutalAi, 4, 2, 2)),
                (3, open),
                (4, open),
                (5, open),
                (6, open),
                (7, open),
            ]
        );
    }

    #[test]
    fn a_joiner_leaving_saves_only_its_own_slot() {
        let mut slots: [GameSlot; MAX_SLOTS] = Default::default();
        slots[1] = slot(SlotState::Player, 2, 6, -1);
        let mut prefs = Prefs::default();
        LanSettings::save_game(&mut prefs, &slots, 1, None, false);
        let read = LanSettings::read(&prefs);
        assert_eq!(
            read,
            LanSettings {
                player_template: Some(2),
                color: Some(6),
                ..LanSettings::default()
            }
        );
        // Retail's `OnPlayerLeave` keeps the cash and limit as they were.
        LanSettings::save_game(&mut prefs, &slots, 1, Some((b"m", 5000, true)), false);
        let read = LanSettings::read(&prefs);
        assert_eq!(
            (
                read.map.as_deref(),
                read.starting_cash,
                read.superweapon_restricted
            ),
            (Some("m"), None, None)
        );
    }

    #[test]
    fn retail_values_read_as_retail_does() {
        let read = LanSettings::read(&Prefs::parse(
            "SuperweaponRestrict = no\nNetProfile = Enhanced\nSlot4 = Bogus,1,1,1\nColor = x\nSlot5 = Closed\n",
        ));
        assert_eq!(read.superweapon_restricted, Some(false));
        assert_eq!(read.retail_profile, Some(false));
        let closed = SavedSlot {
            state: SlotState::Closed,
            player_template: -1,
            color: -1,
            team: -1,
        };
        assert_eq!(read.slots, [(5, closed)]);
        assert_eq!(read.color, None);
    }
}
