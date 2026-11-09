// Based on EA's GameNetwork/GameInfo.cpp (Zero Hour 1.04).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `GameInfo`/`GameSlot` setup block and its replay-header string parser.
//!
//! `RecorderClass::readReplayHeader` reads the header's slot-list `AsciiString`
//! and passes it to `ParseAsciiStringToGameInfo`
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameNetwork/GameInfo.cpp:1006-1490`).
//! That parser is ported here together with the `GameSlot` defaults from
//! `GameSlot::reset` (lines 64-80) and the `M=` portable-map conversion
//! (lines 1067-1083, `GameState.cpp:867-930`).
//!
//! Two original behaviours are retained on purpose:
//!
//! * The AI start-position duplicate check compares the new value with
//!   `newSlot[i]` (the slot being filled, still at its default `-1`) rather
//!   than with `newSlot[j]`. It therefore never rejects a duplicate.
//! * `TheMultiplayerSettings` and `ThePlayerTemplateStore` are globals in the
//!   original. This module takes their sizes as [`GameInfoLimits`]; the stock
//!   Zero Hour limits are the defaults.
//!
//! Parse failures return `None`. Retail's `readReplayHeader` then refuses the
//! replay; [`crate::replay::ReplayHeader`] keeps the failure as
//! `game_info: None` so a header can still be inspected.

/// `MAX_SLOTS` from `GameNetwork/NetworkDefs.h`.
pub const MAX_SLOTS: usize = 8;

/// `PLAYERTEMPLATE_RANDOM` from `GameInfo.h`.
pub const PLAYERTEMPLATE_RANDOM: i32 = -1;
/// `PLAYERTEMPLATE_OBSERVER` from `GameInfo.h`.
pub const PLAYERTEMPLATE_OBSERVER: i32 = -2;
/// `PLAYERTEMPLATE_MIN` from `GameInfo.h`.
pub const PLAYERTEMPLATE_MIN: i32 = PLAYERTEMPLATE_OBSERVER;

/// `NET_CRC_INTERVAL`'s retail release value (`Network.cpp:62-64`).
pub const NET_CRC_INTERVAL: i32 = 100;

/// `FirewallHelperClass::FIREWALL_TYPE_SIMPLE`.
pub const FIREWALL_TYPE_SIMPLE: i32 = 1;
/// `FirewallHelperClass::FIREWALL_MIN`.
pub const FIREWALL_MIN: i32 = 0;
/// `FirewallHelperClass::FIREWALL_MAX`.
pub const FIREWALL_MAX: i32 = 128;

/// `SlotState` from `GameInfo.h:39-47`, in declaration order. The order is
/// observable because it is transferred as a 32-bit enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlotState {
    Open,
    #[default]
    Closed,
    EasyAi,
    MedAi,
    BrutalAi,
    Player,
}

/// The labels `GameSlot::setState` fetches from `TheGameText` for the
/// non-player states (`GameInfo.cpp:221-249`). Retail always has the
/// string table loaded; this crate has no game-data dependency, so the
/// stock English labels are the default and a caller with a localized
/// table can supply its own through
/// [`parse_ascii_string_to_game_info_with_labels`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotLabels {
    pub open: Vec<u16>,
    pub easy_ai: Vec<u16>,
    pub medium_ai: Vec<u16>,
    pub brutal_ai: Vec<u16>,
    pub closed: Vec<u16>,
}

impl Default for SlotLabels {
    /// The stock `generals.csf` strings: `GUI:Open`, `GUI:EasyAI`,
    /// `GUI:MediumAI`, `GUI:BrutalAI` and `GUI:Closed`.
    fn default() -> Self {
        fn text(value: &str) -> Vec<u16> {
            value.encode_utf16().collect()
        }
        Self {
            open: text("Open"),
            easy_ai: text("Easy Army"),
            medium_ai: text("Medium Army"),
            brutal_ai: text("Hard Army"),
            closed: text("Closed"),
        }
    }
}

/// One `GameSlot`. `GameSlot::reset` initialises every field to these values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameSlot {
    pub state: SlotState,
    pub is_accepted: bool,
    pub has_map: bool,
    pub is_muted: bool,
    /// Color index, or `-1` for random.
    pub color: i32,
    /// Start position, or `-1` for random.
    pub start_pos: i32,
    /// `PlayerTemplate` index; `-1` random and `-2` observer.
    pub player_template: i32,
    /// Alliance, `-1` for none.
    pub team_number: i32,
    pub orig_color: i32,
    pub orig_start_pos: i32,
    pub orig_player_template: i32,
    /// `UnicodeString` units. Only meaningful for a human slot.
    pub name: Vec<u16>,
    pub ip: u32,
    pub port: u16,
    pub nat_behavior: i32,
    pub last_frame_in_game: u32,
    pub disconnected: bool,
}

impl Default for GameSlot {
    fn default() -> Self {
        Self {
            state: SlotState::Closed,
            is_accepted: false,
            has_map: true,
            is_muted: false,
            color: -1,
            start_pos: -1,
            player_template: PLAYERTEMPLATE_RANDOM,
            team_number: -1,
            orig_color: -1,
            orig_start_pos: -1,
            orig_player_template: PLAYERTEMPLATE_RANDOM,
            name: Vec::new(),
            ip: 0,
            port: 0,
            nat_behavior: FIREWALL_TYPE_SIMPLE,
            last_frame_in_game: 0,
            disconnected: false,
        }
    }
}

impl GameSlot {
    /// `GameSlot::setPlayerTemplate`: an observer or random template clears
    /// the start position.
    pub fn set_player_template(&mut self, player_template: i32) {
        self.player_template = player_template;
        if player_template <= PLAYERTEMPLATE_MIN {
            self.start_pos = -1;
        }
    }

    pub fn is_human(&self) -> bool {
        self.state == SlotState::Player
    }

    pub fn is_ai(&self) -> bool {
        matches!(
            self.state,
            SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi
        )
    }

    pub fn is_occupied(&self) -> bool {
        self.is_human() || self.is_ai()
    }

    /// The human slot name with UTF-16 replacement characters.
    pub fn name_text(&self) -> String {
        String::from_utf16_lossy(&self.name)
    }

    /// `GameSlot::saveOffOriginalInfo`.
    pub fn save_off_original_info(&mut self) {
        self.orig_player_template = self.player_template;
        self.orig_start_pos = self.start_pos;
        self.orig_color = self.color;
    }

    /// `GameSlot::setState`. A player slot resets the slot and keeps the
    /// human name; every other state stores the localized label the original
    /// fetches from `TheGameText` (`GameInfo.cpp:221-249`).
    fn set_state(&mut self, state: SlotState, name: Vec<u16>, ip: u32, labels: &SlotLabels) {
        if !(self.is_ai()
            && matches!(
                state,
                SlotState::EasyAi | SlotState::MedAi | SlotState::BrutalAi
            ))
        {
            self.color = -1;
            self.start_pos = -1;
            self.player_template = PLAYERTEMPLATE_RANDOM;
            self.team_number = -1;
        }
        if state == SlotState::Player {
            self.reset();
            self.state = state;
            self.name = name;
        } else {
            self.state = state;
            self.is_accepted = true;
            self.has_map = true;
            self.name = match state {
                SlotState::Open => labels.open.clone(),
                SlotState::EasyAi => labels.easy_ai.clone(),
                SlotState::MedAi => labels.medium_ai.clone(),
                SlotState::BrutalAi => labels.brutal_ai.clone(),
                SlotState::Closed | SlotState::Player => labels.closed.clone(),
            };
        }
        self.ip = ip;
    }

    /// `GameSlot::reset`, also the default constructor and `GameSlot::reset`
    /// used by `setState(SLOT_PLAYER)`.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// `GameInfo`'s replay-relevant members and the eight slots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfo {
    pub slots: [GameSlot; MAX_SLOTS],
    /// `getMap`: the portable path after `portableMapPathToRealMapPath`.
    pub map: Vec<u8>,
    pub map_crc: u32,
    pub map_size: u32,
    /// `getMapContentsMask`: the two hex characters of `M=` as an integer.
    pub map_contents_mask: i32,
    pub seed: i32,
    /// `setCRCInterval` clamps values above 100; negative values pass through.
    pub crc_interval: i32,
    pub use_stats: i32,
    pub superweapon_restriction: u16,
    /// `Money::countMoney` after `SC=`.
    pub starting_cash: u32,
    pub old_factions_only: bool,
}

impl Default for GameInfo {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| GameSlot::default()),
            map: b"NOMAP".to_vec(),
            map_crc: 0,
            map_size: 0,
            map_contents_mask: 0,
            // `GameInfo::reset` uses `GetTickCount`; a fresh unparsed
            // GameInfo has no replay meaning, so zero is used here.
            seed: 0,
            crc_interval: NET_CRC_INTERVAL,
            use_stats: 1,
            superweapon_restriction: 0,
            starting_cash: 0,
            old_factions_only: false,
        }
    }
}

impl GameInfo {
    pub fn slot(&self, index: usize) -> Option<&GameSlot> {
        self.slots.get(index)
    }

    pub fn slot_mut(&mut self, index: usize) -> Option<&mut GameSlot> {
        self.slots.get_mut(index)
    }

    /// `GameInfo::setCRCInterval`.
    pub fn set_crc_interval(&mut self, value: i32) {
        self.crc_interval = if value < 100 { value } else { 100 };
    }

    /// `GameInfo::isColorTaken`.
    pub fn is_color_taken(&self, color: i32, slot_to_ignore: i32) -> bool {
        self.slots
            .iter()
            .enumerate()
            .any(|(index, slot)| slot.color == color && index as i32 != slot_to_ignore)
    }

    /// `GameInfo::isStartPositionTaken`.
    pub fn is_start_position_taken(&self, position: i32, slot_to_ignore: i32) -> bool {
        self.slots
            .iter()
            .enumerate()
            .any(|(index, slot)| slot.start_pos == position && index as i32 != slot_to_ignore)
    }

    /// The human name in `slot`, if that slot is a human player.
    pub fn player_name(&self, slot: usize) -> Option<String> {
        self.slots
            .get(slot)
            .filter(|slot| slot.is_human())
            .map(GameSlot::name_text)
    }
}

/// `TheMultiplayerSettings->getNumColors()` and
/// `ThePlayerTemplateStore->getPlayerTemplateCount()`, which the original
/// parser reads from global stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameInfoLimits {
    pub num_colors: i32,
    pub player_template_count: i32,
}

impl Default for GameInfoLimits {
    /// Stock Zero Hour: eight multiplayer colors and fifteen player
    /// templates (three base sides and twelve generals).
    fn default() -> Self {
        Self {
            num_colors: 8,
            player_template_count: 15,
        }
    }
}

/// Where the portable map path prefixes point. The original reads the map
/// directory from `MapCache` and the user map directory from global data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfoPaths {
    /// `TheMapCache->getMapDir()`, without a trailing backslash.
    pub map_dir: Vec<u8>,
    /// `TheMapCache->getUserMapDir()`, without a trailing backslash. The
    /// default is the portable `UserData\Maps` marker; callers with an
    /// installation pass the real user-data path.
    pub user_map_dir: Vec<u8>,
    /// `GameState::getSaveDirectory()`, which ends with a backslash.
    pub save_dir: Vec<u8>,
    /// `TheMapCache->getMapExtension()`.
    pub map_extension: Vec<u8>,
}

impl Default for GameInfoPaths {
    fn default() -> Self {
        Self {
            map_dir: b"Maps".to_vec(),
            user_map_dir: b"UserData\\Maps".to_vec(),
            save_dir: b"Save\\".to_vec(),
            map_extension: b"map".to_vec(),
        }
    }
}

/// C `strtok_r` over a byte slice: separators are skipped before a token, and
/// the cursor is left on the separator that ended it.
struct Tokens<'a> {
    rest: &'a [u8],
}

impl<'a> Tokens<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self { rest: input }
    }

    /// `strtok_r`: the cursor advances past the separator that ended the
    /// token.
    fn next(&mut self, separators: &[u8]) -> Option<&'a [u8]> {
        let (token, end) = self.scan(separators)?;
        self.rest = if end < self.rest.len() {
            &self.rest[end + 1..]
        } else {
            &[]
        };
        Some(token)
    }

    /// `AsciiString::nextToken`: the cursor is left on the separator.
    fn next_token(&mut self, separators: &[u8]) -> Option<&'a [u8]> {
        let (token, end) = self.scan(separators)?;
        self.rest = &self.rest[end..];
        Some(token)
    }

    fn scan(&mut self, separators: &[u8]) -> Option<(&'a [u8], usize)> {
        let started = self
            .rest
            .iter()
            .position(|byte| !separators.contains(byte))
            .unwrap_or(self.rest.len());
        let end = self.rest[started..]
            .iter()
            .position(|byte| separators.contains(byte))
            .map_or(self.rest.len(), |offset| started + offset);
        if end > started {
            Some((&self.rest[started..end], end))
        } else {
            self.rest = &[];
            None
        }
    }
}

/// C `isspace` for the ASCII range `sscanf`/`atoi` skip.
fn is_c_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

/// C `atoi`: skip whitespace, optional sign, then decimal digits. No digits
/// gives zero. Overflow wraps instead of being undefined.
pub(crate) fn c_atoi(bytes: &[u8]) -> i32 {
    let mut index = 0;
    while bytes.get(index).is_some_and(|byte| is_c_space(*byte)) {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let mut value = 0i32;
    while let Some(&byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i32::from(byte - b'0'));
        index += 1;
    }
    if negative {
        value.wrapping_neg()
    } else {
        value
    }
}

/// `sscanf("%x", ...)`: whitespace, optional sign, optional `0x`, hex digits.
/// `None` means no conversion happened, so the caller keeps its old value.
fn sscanf_hex(bytes: &[u8]) -> Option<u32> {
    let mut index = 0;
    while bytes.get(index).is_some_and(|byte| is_c_space(*byte)) {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    if bytes.get(index) == Some(&b'0') && matches!(bytes.get(index + 1), Some(b'x' | b'X')) {
        let after_prefix = index + 2;
        if bytes
            .get(after_prefix)
            .is_some_and(|byte| byte.is_ascii_hexdigit())
        {
            index = after_prefix;
        }
    }
    let mut value = 0u32;
    let mut converted = false;
    while let Some(&byte) = bytes.get(index) {
        let Some(digit) = (byte as char).to_digit(16) else {
            break;
        };
        value = value.wrapping_mul(16).wrapping_add(digit);
        converted = true;
        index += 1;
    }
    converted.then(|| {
        if negative {
            value.wrapping_neg()
        } else {
            value
        }
    })
}

/// `sscanf("%d", ...)` for the human slot's port.
fn sscanf_decimal(bytes: &[u8]) -> Option<i32> {
    let mut index = 0;
    while bytes.get(index).is_some_and(|byte| is_c_space(*byte)) {
        index += 1;
    }
    let negative = match bytes.get(index) {
        Some(b'-') => {
            index += 1;
            true
        }
        Some(b'+') => {
            index += 1;
            false
        }
        _ => false,
    };
    let mut value = 0i32;
    let mut converted = false;
    while let Some(&byte) = bytes.get(index) {
        if !byte.is_ascii_digit() {
            break;
        }
        value = value.wrapping_mul(10).wrapping_add(i32::from(byte - b'0'));
        converted = true;
        index += 1;
    }
    converted.then(|| {
        if negative {
            value.wrapping_neg()
        } else {
            value
        }
    })
}

/// `grabHexInt` (`GameInfo.cpp:998-1004`): copies the first two characters
/// behind a `0x` prefix and lets `strtol` stop at the first non-hex digit.
fn grab_hex_int(value: &[u8]) -> i32 {
    let first = value.first().copied().unwrap_or(0);
    let Some(mut parsed) = (first as char).to_digit(16) else {
        // `strtol("0x" + non-hex)` consumes only the leading zero.
        return 0;
    };
    if let Some(digit) = value.get(1).and_then(|byte| (*byte as char).to_digit(16)) {
        parsed = parsed.wrapping_mul(16).wrapping_add(digit);
    }
    parsed as i32
}

fn starts_with_no_case(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack[..needle.len()].eq_ignore_ascii_case(needle)
}

fn to_ascii_lowercase(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().map(u8::to_ascii_lowercase).collect()
}

/// `getMapLeafAndDirName` (`GameState.cpp:815-840`): the last two
/// backslash-separated components.
fn map_leaf_and_dir_name(path: &[u8]) -> &[u8] {
    let Some(last) = path.iter().rposition(|&byte| byte == b'\\') else {
        return path;
    };
    match path[..last].iter().rposition(|&byte| byte == b'\\') {
        Some(second_last) => &path[second_last + 1..],
        None => path,
    }
}

/// `getMapLeafName` (`GameState.cpp:789-812`): everything after the last
/// backslash, or the whole string.
fn map_leaf_name(path: &[u8]) -> &[u8] {
    match path.iter().rposition(|&byte| byte == b'\\') {
        Some(last) => &path[last + 1..],
        None => path,
    }
}

/// `GameState::portableMapPathToRealMapPath` (`GameState.cpp:902-930`).
pub fn portable_map_path_to_real_map_path(path: &[u8], paths: &GameInfoPaths) -> Vec<u8> {
    let mut real = Vec::new();
    if starts_with_no_case(path, b"Save\\") {
        real.extend_from_slice(&paths.save_dir);
        real.extend_from_slice(map_leaf_name(path));
    } else if starts_with_no_case(path, b"Maps\\") {
        real.extend_from_slice(&paths.map_dir);
        real.push(b'\\');
        real.extend_from_slice(map_leaf_and_dir_name(path));
    } else if starts_with_no_case(path, b"UserData\\Maps\\") {
        real.extend_from_slice(&paths.user_map_dir);
        real.push(b'\\');
        real.extend_from_slice(map_leaf_and_dir_name(path));
    } else {
        // The original asserts and keeps the path unchanged.
        real.extend_from_slice(path);
    }
    to_ascii_lowercase(&real)
}

/// `ParseAsciiStringToGameInfo` (`GameInfo.cpp:1006-1490`) with the stock
/// multiplayer/template limits and the default map directories.
pub fn parse_ascii_string_to_game_info(options: &[u8]) -> Option<GameInfo> {
    parse_ascii_string_to_game_info_with(
        options,
        GameInfoLimits::default(),
        &GameInfoPaths::default(),
    )
}

/// `ParseAsciiStringToGameInfo` with caller-supplied store sizes and map
/// directories.
pub fn parse_ascii_string_to_game_info_with(
    options: &[u8],
    limits: GameInfoLimits,
    paths: &GameInfoPaths,
) -> Option<GameInfo> {
    parse_ascii_string_to_game_info_with_labels(options, limits, paths, &SlotLabels::default())
}

/// `ParseAsciiStringToGameInfo` with caller-supplied store sizes, map
/// directories and `TheGameText` labels for open and AI slots.
pub fn parse_ascii_string_to_game_info_with_labels(
    options: &[u8],
    limits: GameInfoLimits,
    paths: &GameInfoPaths,
    labels: &SlotLabels,
) -> Option<GameInfo> {
    let mut slots: [GameSlot; MAX_SLOTS] = std::array::from_fn(|_| GameSlot::default());
    let mut options_ok = true;
    let mut map = Vec::new();
    let mut map_contents_mask = 0;
    let mut map_crc = 0u32;
    let mut map_size = 0u32;
    let mut seed = 0i32;
    let mut crc = 100i32;
    let mut use_stats = 1i32;
    let mut starting_cash = 0u32;
    let mut restriction = 0u16;
    let mut old_factions_only = false;

    let mut saw_map = false;
    let mut saw_map_crc = false;
    let mut saw_map_size = false;
    let mut saw_seed = false;
    let mut saw_slot_list = false;
    let mut saw_use_stats = false;
    let mut saw_superweapon_restriction = false;
    let mut saw_starting_cash = false;
    let mut saw_old_factions = false;
    let mut saw_crc = false;

    let mut pairs = Tokens::new(options);
    while let Some(pair) = pairs.next(b";") {
        let mut key_value = Tokens::new(pair);
        let key = key_value.next(b"=").unwrap_or(b"");
        let value = key_value.next(b"\n").unwrap_or(b"");
        if value.is_empty() {
            options_ok = false;
            break;
        }

        if key == b"US" {
            use_stats = c_atoi(value);
            saw_use_stats = true;
        } else if key == b"M" {
            if value.len() < 3 {
                options_ok = false;
                break;
            }
            map_contents_mask = grab_hex_int(value);
            // `tempstr = val.str() + 2`: skip the two mask characters.
            let mut stream = Tokens::new(&value[2..]);
            let mut token = stream.next_token(b"\\/").unwrap_or(b"").to_vec();
            while !stream.rest.is_empty() {
                map.extend_from_slice(&token);
                map.push(b'\\');
                token = stream.next_token(b"\\/").unwrap_or(b"").to_vec();
            }
            map.extend_from_slice(&token);
            map.push(b'\\');
            map.extend_from_slice(&token);
            map.push(b'.');
            map.extend_from_slice(&paths.map_extension);
            map = portable_map_path_to_real_map_path(&map, paths);
            saw_map = true;
        } else if key == b"MC" {
            map_crc = sscanf_hex(value).unwrap_or(0);
            saw_map_crc = true;
        } else if key == b"MS" {
            map_size = c_atoi(value) as u32;
            saw_map_size = true;
        } else if key == b"SD" {
            seed = c_atoi(value);
            saw_seed = true;
        } else if key == b"C" {
            crc = c_atoi(value);
            saw_crc = true;
        } else if key == b"SR" {
            restriction = c_atoi(value) as u16;
            saw_superweapon_restriction = true;
        } else if key == b"SC" {
            starting_cash = c_atoi(value) as u32;
            saw_starting_cash = true;
        } else if key == b"O" {
            old_factions_only = value.eq_ignore_ascii_case(b"Y");
            saw_old_factions = true;
        } else if key == b"S" {
            saw_slot_list = true;
            if !parse_slots(value, &mut slots, limits, labels) {
                options_ok = false;
            }
        } else {
            options_ok = false;
            break;
        }
    }

    if !(options_ok
        && saw_map
        && saw_map_crc
        && saw_map_size
        && saw_seed
        && saw_slot_list
        && saw_crc
        && saw_use_stats
        && saw_superweapon_restriction
        && saw_starting_cash
        && saw_old_factions)
    {
        return None;
    }

    let mut info = GameInfo {
        slots,
        map,
        map_crc,
        map_size,
        map_contents_mask,
        seed,
        crc_interval: NET_CRC_INTERVAL,
        use_stats,
        superweapon_restriction: restriction,
        starting_cash,
        old_factions_only,
    };
    info.set_crc_interval(crc);
    Some(info)
}

/// The `S=` slot list. Returns `false` when the original sets `optionsOk`
/// false. Parsing continues after some malformed fields, like the original's
/// `break` out of the switch, because the overall result is a failure anyway.
fn parse_slots(
    value: &[u8],
    slots: &mut [GameSlot; MAX_SLOTS],
    limits: GameInfoLimits,
    labels: &SlotLabels,
) -> bool {
    let mut tokens = Tokens::new(value);
    let mut ok = true;
    for (index, slot) in slots.iter_mut().enumerate() {
        let Some(raw) = tokens.next(b":") else {
            // The original constructs an empty AsciiString from the NULL
            // strtok result and falls into the unrecognized-slot default.
            ok = false;
            continue;
        };
        let state = raw.first().copied().unwrap_or(0);
        match state {
            b'H' => {
                if !parse_human_slot(raw, slot, limits, labels) {
                    ok = false;
                }
            }
            b'C' => {
                if !parse_ai_slot(raw, slot, index, limits, labels) {
                    ok = false;
                }
            }
            b'O' => slot.set_state(SlotState::Open, Vec::new(), 0, labels),
            b'X' => slot.set_state(SlotState::Closed, Vec::new(), 0, labels),
            _ => ok = false,
        }
    }
    ok
}

fn parse_human_slot(
    raw: &[u8],
    slot: &mut GameSlot,
    limits: GameInfoLimits,
    labels: &SlotLabels,
) -> bool {
    let mut fields = Tokens::new(raw);
    let Some(name_field) = fields.next(b",") else {
        return false;
    };
    // The field includes the leading `H`; the original offsets by one.
    let name = decode_utf8_single_line(&name_field[1..]);
    let Some(ip_field) = fields.next(b",") else {
        return false;
    };
    let ip = sscanf_hex(ip_field).unwrap_or(0);
    slot.set_state(SlotState::Player, name, ip, labels);

    let Some(port_field) = fields.next(b",") else {
        return false;
    };
    slot.port = sscanf_decimal(port_field).unwrap_or(0) as u16;

    let Some(flags) = fields.next(b",") else {
        return false;
    };
    if flags.len() != 2 {
        return false;
    }
    match flags[0] {
        b'T' => slot.is_accepted = true,
        b'F' => slot.is_accepted = false,
        _ => {}
    }
    slot.has_map = flags[1] == b'T';

    let Some(color_field) = fields.next(b",") else {
        return false;
    };
    let color = c_atoi(color_field);
    if color < -1 || color >= limits.num_colors {
        return false;
    }
    slot.color = color;

    let Some(template_field) = fields.next(b",") else {
        return false;
    };
    let template = c_atoi(template_field);
    if template < PLAYERTEMPLATE_MIN || template >= limits.player_template_count {
        return false;
    }
    slot.set_player_template(template);

    let Some(start_field) = fields.next(b",") else {
        return false;
    };
    let start = c_atoi(start_field);
    if start < -1 || start >= MAX_SLOTS as i32 {
        return false;
    }
    slot.start_pos = start;

    let Some(team_field) = fields.next(b",") else {
        return false;
    };
    let team = c_atoi(team_field);
    if team < -1 || team >= (MAX_SLOTS / 2) as i32 {
        return false;
    }
    slot.team_number = team;

    let Some(nat_field) = fields.next(b",") else {
        return false;
    };
    let nat = c_atoi(nat_field);
    if !(FIREWALL_MIN..=FIREWALL_MAX).contains(&nat) {
        return false;
    }
    slot.nat_behavior = nat;
    true
}

fn parse_ai_slot(
    raw: &[u8],
    slot: &mut GameSlot,
    slot_index: usize,
    limits: GameInfoLimits,
    labels: &SlotLabels,
) -> bool {
    let mut fields = Tokens::new(raw);
    let Some(ai_field) = fields.next(b",") else {
        return false;
    };
    let ai_state = match ai_field.get(1).copied() {
        Some(b'E') => SlotState::EasyAi,
        Some(b'M') => SlotState::MedAi,
        Some(b'H') => SlotState::BrutalAi,
        _ => return false,
    };
    slot.set_state(ai_state, Vec::new(), 0, labels);

    let Some(color_field) = fields.next(b",") else {
        return false;
    };
    let color = c_atoi(color_field);
    if color < -1 || color >= limits.num_colors {
        return false;
    }
    slot.color = color;

    let Some(template_field) = fields.next(b",") else {
        return false;
    };
    let template = c_atoi(template_field);
    if template < PLAYERTEMPLATE_MIN || template >= limits.player_template_count {
        return false;
    }
    slot.set_player_template(template);

    let Some(start_field) = fields.next(b",") else {
        return false;
    };
    let start = c_atoi(start_field);
    let mut start_is_bad = start < -1 || start >= MAX_SLOTS as i32;
    // The original compares against `newSlot[i]` (still at its default
    // `-1`), not `newSlot[j]`; the loop therefore never rejects a duplicate.
    for _ in 0..slot_index {
        if start >= 0 && start == slot.start_pos {
            start_is_bad = true;
        }
    }
    if start_is_bad {
        return false;
    }
    slot.start_pos = start;

    let Some(team_field) = fields.next(b",") else {
        return false;
    };
    let team = c_atoi(team_field);
    if team < -1 || team >= (MAX_SLOTS / 2) as i32 {
        return false;
    }
    slot.team_number = team;
    true
}

/// `MultiByteToWideCharSingleLine` uses CP_UTF8 and turns CR/LF into spaces.
fn decode_utf8_single_line(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes)
        .replace(['\n', '\r'], " ")
        .encode_utf16()
        .collect()
}
