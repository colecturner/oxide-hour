// Based on EA's INI.cpp block table; see reference/ini.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Game data definitions filled from the original INI files.
//!
//! Each module ports one original block parser and the store it fills. Block
//! types the original knows but this crate does not yet parse are reported as
//! `NotPorted` rather than skipped, so no file is half-loaded silently.
/// A field parser named `$name` storing `$parse(ini)?` into the field path
/// `$field` of a `$ty`.
macro_rules! field {
    ($name:ident, $ty:ty, $($field:ident).+, $parse:expr) => {
        fn $name(ini: &mut Ini<'_>, target: &mut $ty) -> IniResult<()> {
            target.$($field).+ = $parse(ini)?;
            Ok(())
        }
    };
}

pub mod ai_data;
pub mod anim2d;
pub mod armor;
pub mod audio;
pub mod campaign;
pub mod challenge;
pub mod color;
pub mod command;
pub mod coverage;
pub mod crate_data;
pub mod credits;
pub mod damage_fx;
pub mod draw_group;
pub mod eva;
pub mod fields;
pub mod fx_list;
pub mod game_lod;
pub mod game_text;
pub mod global_data;
pub mod hash;
pub mod image;
pub mod language;
pub mod locomotor;
pub mod map_cache;
pub mod module;
pub mod mouse;
pub mod multiplayer;
pub mod ocl;
pub mod player_template;
pub mod radius_decal;
pub mod rank;
pub mod roads;
pub mod science;
pub mod shell_menu;
pub mod special_power;
pub mod startup_keys;
pub mod terrain;
pub mod thing;
pub mod upgrade;
pub mod water;
pub mod weapon;
pub mod window_transition;

use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_formats::ini::{Ini, IniErrorKind, IniResult, LoadType, XferCrc, SEPS};

/// `theTypeTable` from INI.cpp: every top-level block type, matched
/// case-sensitively.
pub const BLOCK_TYPES: &[&[u8]] = &[
    b"AIData",
    b"Animation",
    b"Armor",
    b"AudioEvent",
    b"AudioSettings",
    b"Bridge",
    b"Campaign",
    b"ChallengeGenerals",
    b"CommandButton",
    b"CommandMap",
    b"CommandSet",
    b"ControlBarScheme",
    b"ControlBarResizer",
    b"CrateData",
    b"Credits",
    b"WindowTransition",
    b"DamageFX",
    b"DialogEvent",
    b"DrawGroupInfo",
    b"EvaEvent",
    b"FXList",
    b"GameData",
    b"InGameUI",
    b"Locomotor",
    b"Language",
    b"MapCache",
    b"MapData",
    b"MappedImage",
    b"MiscAudio",
    b"Mouse",
    b"MouseCursor",
    b"MultiplayerColor",
    b"MultiplayerStartingMoneyChoice",
    b"OnlineChatColors",
    b"MultiplayerSettings",
    b"MusicTrack",
    b"Object",
    b"ObjectCreationList",
    b"ObjectReskin",
    b"ParticleSystem",
    b"PlayerTemplate",
    b"Road",
    b"Science",
    b"Rank",
    b"SpecialPower",
    b"ShellMenuScheme",
    b"Terrain",
    b"Upgrade",
    b"Video",
    b"WaterSet",
    b"WaterTransparency",
    b"Weather",
    b"Weapon",
    b"WebpageURL",
    b"HeaderTemplate",
    b"StaticGameLOD",
    b"DynamicGameLOD",
    b"LODPreset",
    b"BenchProfile",
    b"ReallyLowMHz",
    b"ScriptAction",
    b"ScriptCondition",
];

/// A label passed to `parseAndTranslateLabel`. The original looks it up in
/// the game's string table immediately; that table is not ported yet, so
/// the label is kept. A missing label in the original yields "MISSING:"
/// text rather than an error.
pub type Label = Vec<u8>;

/// The stores filled so far, and the name keys they allocate.
#[derive(Default)]
pub struct GameData {
    pub name_keys: NameKeyGenerator,
    pub armor: armor::ArmorStore,
    pub fx_lists: fx_list::FxListStore,
    pub sciences: science::ScienceStore,
    pub ranks: rank::RankStore,
    pub multiplayer: multiplayer::MultiplayerSettings,
    pub chat_colors: multiplayer::OnlineChatColors,
    pub terrain: terrain::TerrainTypes,
    pub roads: roads::TerrainRoads,
    pub player_templates: player_template::PlayerTemplateStore,
    pub weapons: weapon::WeaponStore,
    pub ocls: ocl::ObjectCreationListStore,
    pub locomotors: locomotor::LocomotorStore,
    pub special_powers: special_power::SpecialPowerStore,
    pub damage_fxs: damage_fx::DamageFxStore,
    pub things: thing::ThingFactory,
    pub upgrades: upgrade::UpgradeCenter,
    pub ai_data: ai_data::AiData,
    /// `AI::m_aiData`'s override links from `map.ini`'s `AIData` blocks
    /// (`INI_LOAD_CREATE_OVERRIDES`), oldest first. Each is a copy of the
    /// link ahead of it at parse time, parsed over; `logic_crc` writes them
    /// newest first, as the original's linked list is
    /// (`reference/ea-AI.cpp:383-410`, `:1001-1027`).
    pub ai_data_overrides: Vec<ai_data::AiData>,
    pub crates: crate_data::CrateSystem,
    /// `TheWritableGlobalData`.
    pub global_data: global_data::GlobalData,
    pub water: water::Water,
    pub game_lod: game_lod::GameLod,
    pub commands: command::CommandButtons,
    /// `TheCampaignManager`'s campaigns.
    pub campaigns: campaign::CampaignManager,
    /// `TheChallengeGenerals`.
    pub challenge_generals: challenge::ChallengeGenerals,
    /// `TheMapCache`.
    pub map_cache: map_cache::MapCache,
    /// The audio manager's event infos.
    pub audio: audio::AudioEvents,
    /// `TheEva`'s check infos.
    pub eva: eva::Eva,
    /// `TheGlobalLanguageData`.
    pub language: language::GlobalLanguage,
    /// The video player's videos.
    pub videos: Vec<language::Video>,
    /// `TheDrawGroupInfo`.
    pub draw_group_info: draw_group::DrawGroupInfo,
    /// `TheHeaderTemplateManager`'s list, latest first.
    pub header_templates: Vec<language::HeaderTemplate>,
    /// `TheMouse`'s INI fields and cursors.
    pub mouse: mouse::Mouse,
    /// `TheMappedImageCollection`.
    pub images: image::ImageCollection,
    /// `TheCredits`' INI fields and lines.
    pub credits: credits::Credits,
    /// `TheAnim2DCollection`'s templates, latest first.
    pub animations: Vec<anim2d::Anim2DTemplate>,
    /// The shell menu scheme manager's schemes.
    pub shell_menu_schemes: Vec<shell_menu::ShellMenuScheme>,
    /// `WindowTransition` groups, in definition order.
    pub window_transitions: Vec<window_transition::TransitionGroup>,
}

/// The stores [`load_unit_ini`] adds to, and the ones its object modules
/// look names up in. Built from disjoint fields, so a driver can lend them
/// while other parts of its `GameData` stay borrowed.
pub struct UnitIniParts<'s> {
    pub things: &'s mut thing::ThingFactory,
    pub weapons: &'s mut weapon::WeaponStore,
    pub locomotors: &'s mut locomotor::LocomotorStore,
    pub armor: &'s mut armor::ArmorStore,
    pub name_keys: &'s mut NameKeyGenerator,
    pub fx_lists: &'s fx_list::FxListStore,
    pub ocls: &'s mut ocl::ObjectCreationListStore,
    pub special_powers: &'s mut special_power::SpecialPowerStore,
    pub commands: &'s mut command::CommandButtons,
    pub upgrades: &'s upgrade::UpgradeCenter,
    pub damage_fxs: &'s damage_fx::DamageFxStore,
    pub sciences: &'s science::ScienceStore,
}

/// Not in retail: [`GameData::load_ini`] for a unit's own file, with only
/// `Object`, `Weapon`, `Locomotor`, `Armor`, `SpecialPower`,
/// `ObjectCreationList`, `CommandButton` and `CommandSet` blocks, read as startup
/// reads them (`INI_LOAD_OVERWRITE`: new definitions, not overrides). Its
/// names must be new ones. Any other block is an
/// error, so the file can add nothing the stores outside `parts` would
/// need. Blocks read before an error stay added, as `INI::load` leaves
/// them.
pub fn load_unit_ini(data: &[u8], parts: UnitIniParts<'_>) -> IniResult<()> {
    let UnitIniParts {
        things,
        weapons,
        locomotors,
        armor,
        name_keys,
        fx_lists,
        ocls,
        special_powers,
        commands,
        upgrades,
        damage_fxs,
        sciences,
    } = parts;
    let mut ini = Ini::new(data, LoadType::Overwrite, None);
    ini.parse_blocks(|block, ini| match block {
        b"Armor" => armor::parse_definition(ini, armor, name_keys),
        b"SpecialPower" => {
            special_power::parse_definition(ini, special_powers, sciences, name_keys)
        }
        b"ObjectCreationList" => ocl::parse_definition(ini, ocls, fx_lists, &*weapons, name_keys),
        b"CommandButton" => {
            let lookups = command::Lookups {
                things: &*things,
                upgrades,
                sciences,
                special_powers: &*special_powers,
                name_keys,
            };
            command::parse_button_definition(ini, commands, lookups)
        }
        b"CommandSet" => command::parse_set_definition(ini, commands),
        b"Locomotor" => locomotor::parse_definition(ini, locomotors, name_keys),
        b"Weapon" => weapon::parse_definition(ini, weapons, fx_lists, name_keys),
        b"Object" => {
            let mut refs = module::ModuleRefs {
                fx_lists,
                weapons,
                ocls: &*ocls,
                special_powers: &*special_powers,
                armor,
                damage_fxs,
                locomotors,
                sciences,
                name_keys,
            };
            thing::parse_definition(ini, things, &mut refs, false)
        }
        other => Err(ini.error(
            IniErrorKind::NotPorted,
            format!(
                "a unit file has no {} block",
                String::from_utf8_lossy(other)
            ),
        )),
    })
}

impl GameData {
    /// `UpgradeCenter::init`, which `GameEngine::init` runs just before
    /// loading the upgrade files.
    pub fn init_upgrade_center(&mut self) {
        self.upgrades.init(&mut self.name_keys);
    }

    /// `TheAI->getAiData()`: the newest `map.ini` override link, or the
    /// loaded `AIData` when the map has none (`reference/ea-AI.cpp:386-410`;
    /// `AI::newOverride` makes the new link `m_aiData`).
    pub fn active_ai_data(&self) -> &ai_data::AiData {
        self.ai_data_overrides.last().unwrap_or(&self.ai_data)
    }

    /// `INI::load` for one file's bytes, optionally feeding the INI CRC.
    pub fn load_ini<'a>(
        &mut self,
        data: &'a [u8],
        load_type: LoadType,
        crc: Option<&'a mut XferCrc>,
    ) -> IniResult<()> {
        let mut ini = Ini::new(data, load_type, crc);
        ini.parse_blocks(|block, ini| match block {
            b"AIData" => {
                if ini.load_type() == LoadType::CreateOverrides {
                    let previous = self.ai_data_overrides.last().unwrap_or(&self.ai_data);
                    let link = ai_data::parse_override_definition(
                        ini,
                        previous,
                        &self.sciences,
                        &mut self.name_keys,
                    )?;
                    self.ai_data_overrides.push(link);
                    Ok(())
                } else {
                    ai_data::parse_definition(
                        ini,
                        &mut self.ai_data,
                        &self.sciences,
                        &mut self.name_keys,
                    )
                }
            }
            b"Armor" => armor::parse_definition(ini, &mut self.armor, &mut self.name_keys),
            b"Bridge" => roads::parse_bridge(ini, &mut self.roads),
            b"CrateData" => crate_data::parse_definition(
                ini,
                &mut self.crates,
                &self.sciences,
                &mut self.name_keys,
            ),
            b"DamageFX" => damage_fx::parse_definition(
                ini,
                &mut self.damage_fxs,
                &self.fx_lists,
                &mut self.name_keys,
            ),
            b"FXList" => fx_list::parse_definition(ini, &mut self.fx_lists, &mut self.name_keys),
            b"GameData" => global_data::parse_definition(ini, &mut self.global_data),
            b"WaterSet" => water::parse_water_setting(ini, &mut self.water),
            b"WaterTransparency" => water::parse_water_transparency(ini, &mut self.water),
            b"Weather" => water::parse_weather(ini, &mut self.water),
            b"CommandButton" => {
                let lookups = command::Lookups {
                    things: &self.things,
                    upgrades: &self.upgrades,
                    sciences: &self.sciences,
                    special_powers: &self.special_powers,
                    name_keys: &mut self.name_keys,
                };
                command::parse_button_definition(ini, &mut self.commands, lookups)
            }
            b"Campaign" => campaign::parse_campaign_definition(ini, &mut self.campaigns),
            b"ChallengeGenerals" => {
                challenge::parse_challenge_mode_definition(ini, &mut self.challenge_generals)
            }
            b"MapCache" => map_cache::parse_map_cache_definition(ini, &mut self.map_cache),
            b"MusicTrack" => {
                audio::parse_event_definition(ini, &mut self.audio, audio::AudioType::Music)
            }
            b"AudioEvent" => {
                audio::parse_event_definition(ini, &mut self.audio, audio::AudioType::SoundEffect)
            }
            b"DialogEvent" => {
                audio::parse_event_definition(ini, &mut self.audio, audio::AudioType::Streaming)
            }
            b"AudioSettings" => {
                audio::parse_audio_settings_definition(ini, &mut self.audio.settings)
            }
            b"MiscAudio" => audio::parse_misc_audio(ini, &mut self.audio.misc),
            b"EvaEvent" => eva::parse_eva_event(ini, &mut self.eva),
            b"Language" => language::parse_language_definition(ini, &mut self.language),
            b"Video" => language::parse_video_definition(ini, &mut self.videos),
            b"DrawGroupInfo" => {
                draw_group::parse_draw_group_number_definition(ini, &mut self.draw_group_info)
            }
            b"HeaderTemplate" => {
                language::parse_header_template_definition(ini, &mut self.header_templates)
            }
            b"Mouse" => mouse::parse_mouse_definition(ini, &mut self.mouse),
            b"MouseCursor" => mouse::parse_mouse_cursor_definition(ini, &mut self.mouse),
            b"MappedImage" => {
                image::parse_mapped_image_definition(ini, &mut self.images, &mut self.name_keys)
            }
            b"Credits" => credits::parse_credits(ini, &mut self.credits),
            // `INI::parseControlBarResizerDefinition`'s body is commented
            // out: it reads nothing, leaving the block's lines to be read
            // as blocks.
            b"ControlBarResizer" => Ok(()),
            b"Animation" => anim2d::parse_anim2d_definition(
                ini,
                &mut self.animations,
                &self.images,
                &mut self.name_keys,
            ),
            b"ShellMenuScheme" => shell_menu::parse_shell_menu_scheme_definition(
                ini,
                &mut self.shell_menu_schemes,
                &self.images,
                &mut self.name_keys,
            ),
            b"WindowTransition" => {
                window_transition::parse_window_transitions(ini, &mut self.window_transitions)
            }
            b"CommandSet" => command::parse_set_definition(ini, &mut self.commands),
            b"StaticGameLOD" => game_lod::parse_static_definition(ini, &mut self.game_lod),
            b"DynamicGameLOD" => game_lod::parse_dynamic_definition(ini, &mut self.game_lod),
            b"LODPreset" => game_lod::parse_lod_preset(ini, &mut self.game_lod),
            b"BenchProfile" => game_lod::parse_bench_profile(ini, &mut self.game_lod),
            b"ReallyLowMHz" => game_lod::parse_really_low_mhz(ini, &mut self.game_lod),
            b"Locomotor" => {
                locomotor::parse_definition(ini, &mut self.locomotors, &mut self.name_keys)
            }
            b"MultiplayerColor" => multiplayer::parse_color(ini, &mut self.multiplayer),
            b"MultiplayerSettings" => multiplayer::parse_settings(ini, &mut self.multiplayer),
            b"MultiplayerStartingMoneyChoice" => {
                multiplayer::parse_starting_money(ini, &mut self.multiplayer)
            }
            b"Object" | b"ObjectReskin" => {
                let mut refs = module::ModuleRefs {
                    fx_lists: &self.fx_lists,
                    weapons: &self.weapons,
                    ocls: &self.ocls,
                    special_powers: &self.special_powers,
                    armor: &self.armor,
                    damage_fxs: &self.damage_fxs,
                    locomotors: &self.locomotors,
                    sciences: &self.sciences,
                    name_keys: &mut self.name_keys,
                };
                let reskin = block == b"ObjectReskin";
                thing::parse_definition(ini, &mut self.things, &mut refs, reskin)
            }
            b"ObjectCreationList" => ocl::parse_definition(
                ini,
                &mut self.ocls,
                &self.fx_lists,
                &self.weapons,
                &mut self.name_keys,
            ),
            b"OnlineChatColors" => multiplayer::parse_chat_colors(ini, &mut self.chat_colors),
            b"PlayerTemplate" => player_template::parse_definition(
                ini,
                &mut self.player_templates,
                &self.sciences,
                &mut self.name_keys,
            ),
            b"Rank" => {
                rank::parse_definition(ini, &mut self.ranks, &self.sciences, &mut self.name_keys)
            }
            b"Road" => roads::parse_road(ini, &mut self.roads),
            b"Science" => science::parse_definition(ini, &mut self.sciences, &mut self.name_keys),
            b"SpecialPower" => special_power::parse_definition(
                ini,
                &mut self.special_powers,
                &self.sciences,
                &mut self.name_keys,
            ),
            b"Terrain" => terrain::parse_definition(ini, &mut self.terrain),
            // `TheParticleSystemManager`'s templates are the client's (the
            // viewer reads `ParticleSystem.ini` itself); a map's are read
            // past.
            b"ParticleSystem" => ini.init_from_ini_any(&mut (), |_, _, _| Ok(())),
            b"Upgrade" => upgrade::parse_definition(ini, &mut self.upgrades, &mut self.name_keys),
            b"Weapon" => weapon::parse_definition(
                ini,
                &mut self.weapons,
                &self.fx_lists,
                &mut self.name_keys,
            ),
            other => {
                let kind = if BLOCK_TYPES.contains(&other) {
                    IniErrorKind::NotPorted
                } else {
                    IniErrorKind::UnknownToken
                };
                Err(ini.error(kind, String::from_utf8_lossy(other)))
            }
        })
    }
}

/// Overrides from `map.ini` (`INI_LOAD_CREATE_OVERRIDES`) are not ported.
fn require_overwrite(ini: &Ini<'_>) -> IniResult<()> {
    match ini.load_type() {
        LoadType::Overwrite => Ok(()),
        other => Err(ini.error(IniErrorKind::NotPorted, format!("{other:?} loading"))),
    }
}

/// `INI::parseAndTranslateLabel`, keeping the label.
pub(crate) fn parse_label(ini: &mut Ini<'_>) -> IniResult<Label> {
    ini.token(SEPS).map(<[u8]>::to_vec)
}
