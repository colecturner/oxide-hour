// Based on EA's Upgrade.cpp and .h and AcademyStats.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `UpgradeTemplate` and `UpgradeCenter`: player and object upgrades, read
//! from `Upgrade` blocks.
use crate::fields::parse_audio_event_rts;
use crate::player_template::VETERANCY_NAMES;
use crate::special_power::ACADEMY_CLASSIFICATION_NAMES;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator, NAMEKEY_INVALID};
use oxide_hour_formats::ini::{FieldParser, Ini, IniErrorKind, IniResult, SEPS};

/// `TheUpgradeTypeNames`, in `UpgradeType` order.
pub const UPGRADE_TYPE_NAMES: [&str; 2] = ["PLAYER", "OBJECT"];

/// `UPGRADE_TYPE_OBJECT`, an index into [`UPGRADE_TYPE_NAMES`].
pub const UPGRADE_TYPE_OBJECT: usize = 1;

/// `UPGRADE_MAX_COUNT` in EA's tree: the bits in an `UpgradeMaskType`. The
/// community tree raises it to 512.
pub const UPGRADE_MAX_COUNT: usize = 128;

/// The template new `Upgrade` blocks copy once it is defined.
pub const DEFAULT_UPGRADE: &[u8] = b"DefaultUpgrade";

/// `UpgradeTemplate`.
#[derive(Debug, Clone, PartialEq)]
pub struct UpgradeTemplate {
    /// An index into [`UPGRADE_TYPE_NAMES`]; `PLAYER` by default.
    pub upgrade_type: usize,
    pub name: Vec<u8>,
    pub name_key: NameKey,
    /// `DisplayName`: a string table label, kept as written.
    pub display_name_label: Vec<u8>,
    /// Seconds, as written.
    pub build_time: f32,
    /// `BuildCost`.
    pub cost: i32,
    /// The one bit set in the template's `UpgradeMaskType`.
    pub mask_bit: usize,
    /// Audio event names, kept as written.
    pub research_sound: Vec<u8>,
    pub unit_specific_sound: Vec<u8>,
    /// `AcademyClassify`: an index into
    /// [`ACADEMY_CLASSIFICATION_NAMES`].
    pub academy_classification: usize,
    /// `ButtonImage`, kept as written (the image is looked up later).
    pub button_image_name: Vec<u8>,
}

impl Default for UpgradeTemplate {
    fn default() -> Self {
        Self {
            upgrade_type: 0,
            name: Vec::new(),
            name_key: NAMEKEY_INVALID,
            display_name_label: Vec::new(),
            build_time: 0.0,
            cost: 0,
            mask_bit: 0,
            research_sound: Vec::new(),
            unit_specific_sound: Vec::new(),
            academy_classification: 0,
            button_image_name: Vec::new(),
        }
    }
}

/// `UpgradeCenter`. The original links each new template at the head of
/// its list; `templates` keeps creation order, so the list is its reverse.
#[derive(Debug, Default)]
pub struct UpgradeCenter {
    pub templates: Vec<UpgradeTemplate>,
    /// `m_nextTemplateMaskBit`.
    pub next_template_mask_bit: usize,
}

impl UpgradeCenter {
    /// `UpgradeCenter::init`: one object upgrade for each veterancy level
    /// above `REGULAR`, named `Upgrade_Veterancy_<level>`, before any
    /// upgrade file loads. Each is made by `newUpgrade("")`, which keys
    /// `DefaultUpgrade` (looking it up) and the empty name before the
    /// veterancy name.
    pub fn init(&mut self, name_keys: &mut NameKeyGenerator) {
        for level in &VETERANCY_NAMES[1..] {
            let index = self
                .new_upgrade(b"", name_keys)
                .expect("the first upgrades fit the mask");
            let upgrade = &mut self.templates[index];
            // `friend_makeVeterancyUpgrade`.
            upgrade.upgrade_type = UPGRADE_TYPE_OBJECT;
            upgrade.name = [b"Upgrade_Veterancy_".as_slice(), level.as_bytes()].concat();
            upgrade.name_key = name_keys.name_to_key(&upgrade.name);
            upgrade.display_name_label.clear();
            upgrade.build_time = 0.0;
            upgrade.cost = 0;
        }
    }

    /// `findUpgradeByKey`: the newest template with the key.
    pub fn find_by_key(&self, key: NameKey) -> Option<&UpgradeTemplate> {
        self.templates
            .iter()
            .rev()
            .find(|upgrade| upgrade.name_key == key)
    }

    /// `findUpgrade`: keys the name to look it up.
    pub fn find(&self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<&UpgradeTemplate> {
        self.find_by_key(name_keys.name_to_key(name))
    }

    /// `findVeterancyUpgrade` for an index into [`VETERANCY_NAMES`].
    pub fn find_veterancy(
        &self,
        level: usize,
        name_keys: &mut NameKeyGenerator,
    ) -> Option<&UpgradeTemplate> {
        let name = [
            b"Upgrade_Veterancy_".as_slice(),
            VETERANCY_NAMES[level].as_bytes(),
        ]
        .concat();
        self.find(&name, name_keys)
    }

    fn index_by_key(&self, key: NameKey) -> Option<usize> {
        self.templates
            .iter()
            .rposition(|upgrade| upgrade.name_key == key)
    }

    /// `newUpgrade`: a copy of `DefaultUpgrade` when that exists, with the
    /// name, its key and the next mask bit. Returns its index, or `None`
    /// when the mask has no bit left: EA's `std::bitset::set` throws there.
    fn new_upgrade(&mut self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<usize> {
        let default = name_keys.name_to_key(DEFAULT_UPGRADE);
        let mut upgrade = self.find_by_key(default).cloned().unwrap_or_default();
        upgrade.name = name.to_vec();
        upgrade.name_key = name_keys.name_to_key(name);
        if self.next_template_mask_bit >= UPGRADE_MAX_COUNT {
            return None;
        }
        upgrade.mask_bit = self.next_template_mask_bit;
        self.next_template_mask_bit += 1;
        self.templates.push(upgrade);
        Some(self.templates.len() - 1)
    }
}

fn research_sound(ini: &mut Ini<'_>, upgrade: &mut UpgradeTemplate) -> IniResult<()> {
    parse_audio_event_rts(ini, &mut upgrade.research_sound)
}

fn unit_specific_sound(ini: &mut Ini<'_>, upgrade: &mut UpgradeTemplate) -> IniResult<()> {
    parse_audio_event_rts(ini, &mut upgrade.unit_specific_sound)
}

field!(
    display_name,
    UpgradeTemplate,
    display_name_label,
    |ini: &mut Ini<'_>| { Ok(ini.ascii_string()) }
);
field!(
    upgrade_type,
    UpgradeTemplate,
    upgrade_type,
    |ini: &mut Ini<'_>| ini.parse_index_list(&UPGRADE_TYPE_NAMES)
);
field!(build_time, UpgradeTemplate, build_time, Ini::parse_real);
field!(build_cost, UpgradeTemplate, cost, Ini::parse_int);
field!(
    button_image,
    UpgradeTemplate,
    button_image_name,
    |ini: &mut Ini<'_>| { Ok(ini.ascii_string()) }
);
field!(
    academy_classify,
    UpgradeTemplate,
    academy_classification,
    |ini: &mut Ini<'_>| ini.parse_index_list(&ACADEMY_CLASSIFICATION_NAMES)
);

/// `UpgradeCenter::parseUpgradeDefinition`. The name is keyed first; a
/// name already defined is read again into the same template, otherwise a
/// new one is made (see [`UpgradeCenter::init`] for what that keys) and
/// stored before its block is read, so a failed block keeps the fields
/// read so far. Upgrades are not overridable: a map's `map.ini` reads
/// into the stored template as any file does
/// (`reference/ea-Upgrade.cpp:475-497`). Retail keeps the change for the
/// rest of the session, as `UpgradeCenter::reset` does not reload; this
/// port loads the store afresh for each game.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    center: &mut UpgradeCenter,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let key = name_keys.name_to_key(&name);
    let index = match center.index_by_key(key) {
        Some(index) => index,
        None => center.new_upgrade(&name, name_keys).ok_or_else(|| {
            let detail = format!("more than {UPGRADE_MAX_COUNT} upgrades");
            ini.error(IniErrorKind::InvalidData, detail)
        })?,
    };
    let fields: &[(&[u8], FieldParser<UpgradeTemplate>)] = &[
        (b"DisplayName", display_name),
        (b"Type", upgrade_type),
        (b"BuildTime", build_time),
        (b"BuildCost", build_cost),
        (b"ButtonImage", button_image),
        (b"ResearchSound", research_sound),
        (b"UnitSpecificSound", unit_specific_sound),
        (b"AcademyClassify", academy_classify),
    ];
    ini.init_from_ini(&mut center.templates[index], fields)
}
