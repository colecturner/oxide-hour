// Based on EA's GameLogic.cpp, AI.cpp and XferCRC.cpp; see
// reference/ea-GameLogic.cpp, reference/ea-AI.cpp and reference/ea-XferCRC.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::getCRC` with the light `XferCRC`: the frame digest retail
//! records as `MSG_LOGIC_CRC`, over objects, the game-logic random seed, the
//! partition manager, the player list and the AI, in that order
//! (`reference/ea-GameLogic.cpp:4012-4121`).
//!
//! The AI section is the pathfinder snapshot followed by the loaded
//! `TAiData` chain and every persistent `AIGroup`
//! (`reference/ea-AI.cpp:1001-1027`). The pathfinder lives in
//! [`crate::object::ObjectList`], so this function writes it. The chain comes
//! from the `AiData` the game loaded (`GameData::ai_data`, the value
//! `NewObjectContext::ai_data` uses) and from the map.ini override links the
//! caller keeps in load order: the original's `AI::newOverride` pushes each
//! parsed override ahead of the link it copied, so the chain is the overrides
//! newest first, then `ai_data` (`reference/ea-AI.cpp:383-410,421-437`).
//! AIGroups are appended by the caller through the `ai_groups` closure, which
//! keeps this function independent of the group registry and lets tests inject
//! arbitrary transfers.
//!
//! `XferCRC` adds each transfer's whole 4-byte words and its 0-3 trailing
//! bytes separately, so the closure must make the same separate transfers
//! the original makes; concatenating a section into one slice would change
//! the digest. The final value is `XferCRC::getCRC`'s byte-swapped `htonl`.
//!
//! The community build's `-LogObjectCRCs` debug text is reproduced when a
//! [`CrcDebug`] sink is installed (see [`set_crc_debug`]). The sink records
//! the exact `CRCDEBUG_LOG`/`CRCGEN_LOG` lines of
//! `reference/community-GameLogic.cpp:4184-4254`,
//! `reference/community-Object.cpp:3975-4085`,
//! `reference/community-Weapon.cpp:3255-3450`,
//! `reference/community-AIPathfind.cpp:7440-7493`,
//! `reference/community-AI.cpp:962-1035`,
//! `reference/community-Player.cpp:4010-4037` and
//! `reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:3322-3347`.
//! The sink is ambient because `frame::update_frame` owns the CRC call site
//! and is outside this change's file ownership; a later change can thread it
//! through `FrameHooks` instead.
use crate::ai_crc::crc_ai_data_with_debug;
use crate::art::object_crc::crc_object_list_with_debug;
use crate::object::ObjectList;
use crate::player::PlayerList;
use crate::team::player_crc::crc_player_list_with_debug;
use iron_dunes_core::random::Random;
use iron_dunes_data::ai_data::AiData;
use iron_dunes_data::weapon::WeaponStore;
use iron_dunes_formats::ini::XferCrc;
use std::cell::RefCell;
use std::collections::BTreeMap;

/// The marker before every linked `TAiData` (`reference/ea-AI.cpp:1012`).
pub const MARKER_TAI_DATA: &[u8] = b"MARKER:TAiData";
/// The marker before every persistent `AIGroup` (`reference/ea-AI.cpp:1023`).
pub const MARKER_AI_GROUP: &[u8] = b"MARKER:AIGroup";

/// One object's header text in the community build's object CRC line.
///
/// `Object::crc` logs the template name, controlling player and team before
/// the fields. The logic CRC only carries the object list, so a caller that
/// has the `ThingFactory` and `TeamFactory` fills these in for the dump.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObjectCrcHeader {
    pub template_name: Vec<u8>,
    pub player_index: i32,
    pub team_id: i32,
}

/// One CRC frame's community-build debug lines.
///
/// Lines are stored without the `frame:index ` prefix; the replay dump adds
/// it (`reference/checkouts/community/Core/GameEngine/Source/Common/CRCDebug.cpp:194-203`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrcDebug {
    pub frame: u32,
    pub lines: Vec<String>,
    /// Header fields for the object lines, by `m_id`.
    pub object_headers: BTreeMap<u32, ObjectCrcHeader>,
    /// Record the oracle build's per-row partition shroud digests. The
    /// replay `--crc-dump` sets this; other debug sinks leave it off.
    pub partition_cells: bool,
}

impl CrcDebug {
    pub fn new(frame: u32) -> Self {
        Self {
            frame,
            ..Self::default()
        }
    }

    pub fn log(&mut self, line: String) {
        self.lines.push(line);
    }
}

thread_local! {
    /// The sink `frame::update_frame` reaches through [`logic_crc`]. Only the
    /// replay driver installs one; absent, the CRC path is unchanged.
    static CRC_DEBUG_SINK: RefCell<Option<CrcDebug>> = const { RefCell::new(None) };
}

/// Install (or clear) the ambient CRC debug sink, returning the previous one.
pub fn set_crc_debug(debug: Option<CrcDebug>) -> Option<CrcDebug> {
    CRC_DEBUG_SINK.with(|sink| std::mem::replace(&mut *sink.borrow_mut(), debug))
}

/// Take the ambient CRC debug sink, leaving none installed.
pub fn take_crc_debug() -> Option<CrcDebug> {
    CRC_DEBUG_SINK.with(|sink| sink.borrow_mut().take())
}

/// Run `f` with the ambient sink, if any.
pub fn with_crc_debug<R>(f: impl FnOnce(Option<&mut CrcDebug>) -> R) -> R {
    CRC_DEBUG_SINK.with(|sink| f(sink.borrow_mut().as_mut()))
}

/// C `printf("%g", value)` for the health and damage-scalar fields.
///
/// `%g` uses six significant digits and switches to scientific notation
/// below 1e-4 or at 1e6 and above. Rust's `Display` is not `%g`, so the
/// trace would differ for fractional or large health without this.
pub fn format_real_g(value: f32) -> String {
    let value = f64::from(value);
    if value.is_nan() {
        return "nan".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-inf".to_string()
        } else {
            "inf".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    const PRECISION: usize = 6;
    let (digits, exponent) = significant_digits_half_away(value.abs(), PRECISION);
    let sign = if value < 0.0 { "-" } else { "" };
    if exponent < -4 || exponent >= PRECISION as i32 {
        let mantissa = format!("{}.{}", &digits[..1], &digits[1..]);
        format!(
            "{sign}{}e{}{:02}",
            trim_decimal_zeros(&mantissa),
            if exponent < 0 { '-' } else { '+' },
            exponent.abs()
        )
    } else {
        let point = exponent + 1;
        let fixed = if point <= 0 {
            format!("0.{}{}", "0".repeat((-point) as usize), digits)
        } else {
            let point = point as usize;
            format!("{}.{}", &digits[..point], &digits[point..])
        };
        format!("{sign}{}", trim_decimal_zeros(&fixed))
    }
}

/// The first `precision` significant decimal digits of a positive finite
/// `value` and its decimal exponent, rounded as the retail CRT's `printf`
/// does: an exact tie rounds away from zero (`1945.625` prints `1945.63`),
/// where Rust's formatting rounds it to even.
fn significant_digits_half_away(value: f64, precision: usize) -> (String, i32) {
    // Every f64 has a finite decimal expansion; 1100 digits hold it exactly.
    let exact = format!("{value:.1100e}");
    let (mantissa, exponent) = exact.split_once('e').expect("an exponent");
    let mut exponent: i32 = exponent.parse().expect("a decimal exponent");
    let all: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let mut kept: Vec<u8> = all[..precision].to_vec();
    if all[precision] >= b'5' {
        let mut i = precision;
        loop {
            if i == 0 {
                kept.insert(0, b'1');
                kept.pop();
                exponent += 1;
                break;
            }
            i -= 1;
            if kept[i] == b'9' {
                kept[i] = b'0';
            } else {
                kept[i] += 1;
                break;
            }
        }
    }
    (String::from_utf8(kept).expect("ASCII digits"), exponent)
}

fn trim_decimal_zeros(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

fn log_section(debug: &mut Option<CrcDebug>, label: &str, crc: &XferCrc) {
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "{label} for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }
}

/// `GameLogic::getCRC` in CRC mode: objects, seed, partition manager,
/// player list and AI, in retail order, and `XferCRC::getCRC`'s `htonl` of
/// the running value.
///
/// `ai_data` is the loaded `AIData` block. `ai_overrides` are map.ini
/// override links in load order (oldest first, as a port appends them); the
/// original's list is newest first, so they are written in reverse and then
/// `ai_data`. `ai_groups` appends the AIGroup transfers after the
/// `TAiData` chain, each `MARKER:AIGroup` followed by the group's fields.
///
/// When a [`CrcDebug`] sink is installed, this records the community
/// build's CRC lines. The sink is installed by [`set_crc_debug`] and left in
/// place for the caller to collect with [`take_crc_debug`].
pub fn logic_crc(
    list: &ObjectList,
    weapons: &WeaponStore,
    random: &Random,
    players: &PlayerList,
    ai_data: &AiData,
    ai_overrides: &[AiData],
    ai_groups: &mut dyn FnMut(&mut XferCrc),
) -> u32 {
    let mut debug = take_crc_debug();
    let mut crc = XferCrc::new();

    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC at start of frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }

    // "MARKER:Objects", then m_objList newest first
    // (`reference/ea-GameLogic.cpp:4054-4059`).
    crc_object_list_with_debug(list, weapons, &mut crc, debug.as_mut());
    log_section(&mut debug, "CRC after objects", &crc);

    // GetGameLogicRandomSeedCRC, then xferUnsignedInt under XFER_CRC
    // (`reference/ea-GameLogic.cpp:4060-4073`).
    let seed = random.seed_crc();
    if let Some(debug) = debug.as_mut() {
        debug.log(format!("RandomSeed: {}", seed as i32));
    }
    crc.xfer_u32(seed);

    // "MARKER:ThePartitionManager" + PartitionManager::crc
    // (`reference/ea-GameLogic.cpp:4074-4076`).
    crc.xfer_ascii_string(b"MARKER:ThePartitionManager");
    list.partition.crc_with_debug(&mut crc, debug.as_mut());
    log_section(&mut debug, "CRC after partition manager", &crc);

    // "MARKER:ThePlayerList" + PlayerList::crc
    // (`reference/ea-GameLogic.cpp:4096-4098`).
    crc.xfer_ascii_string(b"MARKER:ThePlayerList");
    crc_player_list_with_debug(players, &mut crc, debug.as_mut());
    log_section(&mut debug, "CRC after PlayerList", &crc);

    // "MARKER:TheAI", AI::crc's pathfinder snapshot, then the TAiData chain
    // and the AIGroups (`reference/ea-GameLogic.cpp:4104-4106`,
    // `reference/ea-AI.cpp:1001-1027`).
    crc.xfer_ascii_string(b"MARKER:TheAI");
    list.pathfinder.crc_with_debug(&mut crc, debug.as_mut());
    log_section(&mut debug, "CRC after AI pathfinder", &crc);
    // `m_aiData` is newest first: each override was copied ahead of the
    // link it overrode. The slice keeps load order, so walk it backwards.
    for override_data in ai_overrides.iter().rev() {
        write_taidata_with_debug(override_data, &mut crc, debug.as_mut());
    }
    write_taidata_with_debug(ai_data, &mut crc, debug.as_mut());
    // The group closure's `crc_ai_groups` reads the ambient sink itself; put
    // it back for the duration so the closure needs no extra argument.
    set_crc_debug(debug.take());
    ai_groups(&mut crc);
    debug = take_crc_debug();
    log_section(&mut debug, "CRC after AI", &crc);
    if let Some(debug) = debug.as_mut() {
        debug.log(format!(
            "CRC for frame {} is 0x{:08X}",
            debug.frame,
            crc.crc()
        ));
    }

    // Leave the sink installed for the replay driver to collect.
    set_crc_debug(debug);

    // `XferCRC::getCRC` returns htonl(m_crc) (`reference/ea-XferCRC.cpp:179-184`).
    crc.crc()
}

/// `TAiData::crc` (`reference/ea-AI.cpp:953-981`): the marker, then the 24
/// fields in the original's order. `m_wallHeight`, the side info, the build
/// lists and the other non-CRC fields are not transferred.
pub fn write_taidata(data: &AiData, crc: &mut XferCrc) {
    write_taidata_with_debug(data, crc, None);
}

/// [`write_taidata`] with the community build's TAiData line.
pub fn write_taidata_with_debug(data: &AiData, crc: &mut XferCrc, debug: Option<&mut CrcDebug>) {
    crc.xfer_ascii_string(MARKER_TAI_DATA);
    crc_ai_data_with_debug(data, crc, debug);
}
