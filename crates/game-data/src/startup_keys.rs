// Based on EA's GameEngine.cpp, NameKeyGenerator.cpp, ModuleFactory.cpp and
// W3DModuleFactory.cpp; see reference/name_key.json and reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The name keys the engine registers before the first named INI store, in
//! retail order.
//!
//! Key ids are first-use order (`reference/ea-NameKeyGenerator.cpp:126-146`).
//! The data stores alone therefore start too low: `GameEngine::init` first
//! registers the file-existence cache names, the UI function lexicon and the
//! module factory (`reference/ea-GameEngine.cpp:446-447`), and those keys
//! precede `Rank`, `PlayerTemplate` and the other stores that follow. The
//! oracle trace `target/retail-traces/_Golden_-nk/DebugLogFile_Instance02.txt`
//! records the resulting ids 97-605.
use crate::module::{ModuleType, MODULES};
use iron_dunes_core::name_key::NameKeyGenerator;

/// `NameKeyGenerator::syncNameKeyID` for Zero Hour
/// (`reference/community-NameKeyGenerator.cpp:132-136`). Retail hashes the
/// same three paths through its file-existence cache, with
/// `nameToLowercaseKey`, before the function lexicon is created.
pub fn register_file_exist_cache(name_keys: &mut NameKeyGenerator) {
    for name in [
        &b"data\\english\\language9x.ini"[..],
        b"data\\audio\\tracks\\english\\gla_02.mp3",
        b"data\\audio\\tracks\\gla_02.mp3",
    ] {
        name_keys.name_to_lowercase_key(name);
    }
}

/// `TheFunctionLexicon`'s code-registered names, in initialization order:
/// the window systems and inputs, the init, update and shutdown handlers, and
/// the W3D draw handlers. `GameEngine::init` creates the lexicon before the
/// module factory (`reference/ea-GameEngine.cpp:446-447`); the names and order
/// are the retail trace's ids 100-388
/// (`target/retail-traces/_Golden_-nk/DebugLogFile_Instance02.txt:317-805`).
/// They are code registrations, not INI data, so the replay load path must
/// key them even while the client UI itself is not ported.
pub const FUNCTION_LEXICON_NAMES: &[&str] = &[
    "IMECandidateMainDraw",
    "IMECandidateTextAreaDraw",
    "PassSelectedButtonsToParentSystem",
    "PassMessagesToParentSystem",
    "GameWinDefaultSystem",
    "GadgetPushButtonSystem",
    "GadgetCheckBoxSystem",
    "GadgetRadioButtonSystem",
    "GadgetTabControlSystem",
    "GadgetListBoxSystem",
    "GadgetComboBoxSystem",
    "GadgetHorizontalSliderSystem",
    "GadgetVerticalSliderSystem",
    "GadgetProgressBarSystem",
    "GadgetStaticTextSystem",
    "GadgetTextEntrySystem",
    "MessageBoxSystem",
    "QuitMessageBoxSystem",
    "ExtendedMessageBoxSystem",
    "MOTDSystem",
    "MainMenuSystem",
    "OptionsMenuSystem",
    "SinglePlayerMenuSystem",
    "QuitMenuSystem",
    "MapSelectMenuSystem",
    "ReplayMenuSystem",
    "CreditsMenuSystem",
    "LanLobbyMenuSystem",
    "LanGameOptionsMenuSystem",
    "LanMapSelectMenuSystem",
    "SkirmishGameOptionsMenuSystem",
    "SkirmishMapSelectMenuSystem",
    "ChallengeMenuSystem",
    "SaveLoadMenuSystem",
    "PopupCommunicatorSystem",
    "PopupBuddyNotificationSystem",
    "PopupReplaySystem",
    "KeyboardOptionsMenuSystem",
    "WOLLadderScreenSystem",
    "WOLLoginMenuSystem",
    "WOLLocaleSelectSystem",
    "WOLLobbyMenuSystem",
    "WOLGameSetupMenuSystem",
    "WOLMapSelectMenuSystem",
    "WOLBuddyOverlaySystem",
    "WOLBuddyOverlayRCMenuSystem",
    "RCGameDetailsMenuSystem",
    "GameSpyPlayerInfoOverlaySystem",
    "WOLMessageWindowSystem",
    "WOLQuickMatchMenuSystem",
    "WOLWelcomeMenuSystem",
    "WOLStatusMenuSystem",
    "WOLQMScoreScreenSystem",
    "WOLCustomScoreScreenSystem",
    "NetworkDirectConnectSystem",
    "PopupHostGameSystem",
    "PopupJoinGameSystem",
    "PopupLadderSelectSystem",
    "InGamePopupMessageSystem",
    "ControlBarSystem",
    "ControlBarObserverSystem",
    "IMECandidateWindowSystem",
    "ReplayControlSystem",
    "InGameChatSystem",
    "DisconnectControlSystem",
    "DiplomacySystem",
    "GeneralsExpPointsSystem",
    "DifficultySelectSystem",
    "IdleWorkerSystem",
    "EstablishConnectionsControlSystem",
    "GameInfoWindowSystem",
    "ScoreScreenSystem",
    "DownloadMenuSystem",
    "GameWinDefaultInput",
    "GameWinBlockInput",
    "GadgetPushButtonInput",
    "GadgetCheckBoxInput",
    "GadgetRadioButtonInput",
    "GadgetTabControlInput",
    "GadgetListBoxInput",
    "GadgetListBoxMultiInput",
    "GadgetComboBoxInput",
    "GadgetHorizontalSliderInput",
    "GadgetVerticalSliderInput",
    "GadgetStaticTextInput",
    "GadgetTextEntryInput",
    "MainMenuInput",
    "MapSelectMenuInput",
    "OptionsMenuInput",
    "SinglePlayerMenuInput",
    "LanLobbyMenuInput",
    "ReplayMenuInput",
    "CreditsMenuInput",
    "KeyboardOptionsMenuInput",
    "PopupCommunicatorInput",
    "LanGameOptionsMenuInput",
    "LanMapSelectMenuInput",
    "SkirmishGameOptionsMenuInput",
    "SkirmishMapSelectMenuInput",
    "ChallengeMenuInput",
    "WOLLadderScreenInput",
    "WOLLoginMenuInput",
    "WOLLocaleSelectInput",
    "WOLLobbyMenuInput",
    "WOLGameSetupMenuInput",
    "WOLMapSelectMenuInput",
    "WOLBuddyOverlayInput",
    "GameSpyPlayerInfoOverlayInput",
    "WOLMessageWindowInput",
    "WOLQuickMatchMenuInput",
    "WOLWelcomeMenuInput",
    "WOLStatusMenuInput",
    "WOLQMScoreScreenInput",
    "WOLCustomScoreScreenInput",
    "NetworkDirectConnectInput",
    "PopupHostGameInput",
    "PopupJoinGameInput",
    "PopupLadderSelectInput",
    "InGamePopupMessageInput",
    "ControlBarInput",
    "ReplayControlInput",
    "InGameChatInput",
    "DisconnectControlInput",
    "DiplomacyInput",
    "EstablishConnectionsControlInput",
    "LeftHUDInput",
    "ScoreScreenInput",
    "SaveLoadMenuInput",
    "BeaconWindowInput",
    "DifficultySelectInput",
    "PopupReplayInput",
    "GeneralsExpPointsInput",
    "DownloadMenuInput",
    "IMECandidateWindowInput",
    "GameWinDefaultTooltip",
    "MainMenuInit",
    "OptionsMenuInit",
    "SaveLoadMenuInit",
    "SaveLoadMenuFullScreenInit",
    "PopupCommunicatorInit",
    "KeyboardOptionsMenuInit",
    "SinglePlayerMenuInit",
    "MapSelectMenuInit",
    "LanLobbyMenuInit",
    "ReplayMenuInit",
    "CreditsMenuInit",
    "LanGameOptionsMenuInit",
    "LanMapSelectMenuInit",
    "SkirmishGameOptionsMenuInit",
    "SkirmishMapSelectMenuInit",
    "ChallengeMenuInit",
    "WOLLadderScreenInit",
    "WOLLoginMenuInit",
    "WOLLocaleSelectInit",
    "WOLLobbyMenuInit",
    "WOLGameSetupMenuInit",
    "WOLMapSelectMenuInit",
    "WOLBuddyOverlayInit",
    "WOLBuddyOverlayRCMenuInit",
    "RCGameDetailsMenuInit",
    "GameSpyPlayerInfoOverlayInit",
    "WOLMessageWindowInit",
    "WOLQuickMatchMenuInit",
    "WOLWelcomeMenuInit",
    "WOLStatusMenuInit",
    "WOLQMScoreScreenInit",
    "WOLCustomScoreScreenInit",
    "NetworkDirectConnectInit",
    "PopupHostGameInit",
    "PopupJoinGameInit",
    "PopupLadderSelectInit",
    "InGamePopupMessageInit",
    "GameInfoWindowInit",
    "ScoreScreenInit",
    "DownloadMenuInit",
    "DifficultySelectInit",
    "PopupReplayInit",
    "MainMenuUpdate",
    "OptionsMenuUpdate",
    "SinglePlayerMenuUpdate",
    "MapSelectMenuUpdate",
    "LanLobbyMenuUpdate",
    "ReplayMenuUpdate",
    "SaveLoadMenuUpdate",
    "CreditsMenuUpdate",
    "LanGameOptionsMenuUpdate",
    "LanMapSelectMenuUpdate",
    "SkirmishGameOptionsMenuUpdate",
    "SkirmishMapSelectMenuUpdate",
    "ChallengeMenuUpdate",
    "WOLLadderScreenUpdate",
    "WOLLoginMenuUpdate",
    "WOLLocaleSelectUpdate",
    "WOLLobbyMenuUpdate",
    "WOLGameSetupMenuUpdate",
    "PopupHostGameUpdate",
    "WOLMapSelectMenuUpdate",
    "WOLBuddyOverlayUpdate",
    "GameSpyPlayerInfoOverlayUpdate",
    "WOLMessageWindowUpdate",
    "WOLQuickMatchMenuUpdate",
    "WOLWelcomeMenuUpdate",
    "WOLStatusMenuUpdate",
    "WOLQMScoreScreenUpdate",
    "WOLCustomScoreScreenUpdate",
    "NetworkDirectConnectUpdate",
    "ScoreScreenUpdate",
    "DownloadMenuUpdate",
    "PopupReplayUpdate",
    "MainMenuShutdown",
    "OptionsMenuShutdown",
    "SaveLoadMenuShutdown",
    "PopupCommunicatorShutdown",
    "KeyboardOptionsMenuShutdown",
    "SinglePlayerMenuShutdown",
    "MapSelectMenuShutdown",
    "LanLobbyMenuShutdown",
    "ReplayMenuShutdown",
    "CreditsMenuShutdown",
    "LanGameOptionsMenuShutdown",
    "LanMapSelectMenuShutdown",
    "SkirmishGameOptionsMenuShutdown",
    "SkirmishMapSelectMenuShutdown",
    "ChallengeMenuShutdown",
    "WOLLadderScreenShutdown",
    "WOLLoginMenuShutdown",
    "WOLLocaleSelectShutdown",
    "WOLLobbyMenuShutdown",
    "WOLGameSetupMenuShutdown",
    "WOLMapSelectMenuShutdown",
    "WOLBuddyOverlayShutdown",
    "GameSpyPlayerInfoOverlayShutdown",
    "WOLMessageWindowShutdown",
    "WOLQuickMatchMenuShutdown",
    "WOLWelcomeMenuShutdown",
    "WOLStatusMenuShutdown",
    "WOLQMScoreScreenShutdown",
    "WOLCustomScoreScreenShutdown",
    "NetworkDirectConnectShutdown",
    "ScoreScreenShutdown",
    "DownloadMenuShutdown",
    "PopupReplayShutdown",
    "GameWinDefaultDraw",
    "W3DGameWinDefaultDraw",
    "W3DGadgetPushButtonDraw",
    "W3DGadgetPushButtonImageDraw",
    "W3DGadgetCheckBoxDraw",
    "W3DGadgetCheckBoxImageDraw",
    "W3DGadgetRadioButtonDraw",
    "W3DGadgetRadioButtonImageDraw",
    "W3DGadgetTabControlDraw",
    "W3DGadgetTabControlImageDraw",
    "W3DGadgetListBoxDraw",
    "W3DGadgetListBoxImageDraw",
    "W3DGadgetComboBoxDraw",
    "W3DGadgetComboBoxImageDraw",
    "W3DGadgetHorizontalSliderDraw",
    "W3DGadgetHorizontalSliderImageDraw",
    "W3DGadgetVerticalSliderDraw",
    "W3DGadgetVerticalSliderImageDraw",
    "W3DGadgetProgressBarDraw",
    "W3DGadgetProgressBarImageDraw",
    "W3DGadgetStaticTextDraw",
    "W3DGadgetStaticTextImageDraw",
    "W3DGadgetTextEntryDraw",
    "W3DGadgetTextEntryImageDraw",
    "W3DLeftHUDDraw",
    "W3DCameoMovieDraw",
    "W3DRightHUDDraw",
    "W3DPowerDraw",
    "W3DMainMenuDraw",
    "W3DMainMenuFourDraw",
    "W3DMetalBarMenuDraw",
    "W3DCreditsMenuDraw",
    "W3DClockDraw",
    "W3DMainMenuMapBorder",
    "W3DMainMenuButtonDropShadowDraw",
    "W3DMainMenuRandomTextDraw",
    "W3DThinBorderDraw",
    "W3DShellMenuSchemeDraw",
    "W3DCommandBarBackgroundDraw",
    "W3DCommandBarTopDraw",
    "W3DCommandBarGenExpDraw",
    "W3DCommandBarHelpPopupDraw",
    "W3DCommandBarGridDraw",
    "W3DCommandBarForegroundDraw",
    "W3DNoDraw",
    "W3DDrawMapPreview",
    "W3DMainMenuInit",
];

/// Register `TheFunctionLexicon`'s names.
pub fn register_function_lexicon(name_keys: &mut NameKeyGenerator) {
    for name in FUNCTION_LEXICON_NAMES {
        name_keys.name_to_key(name.as_bytes());
    }
}

/// `ModuleFactory::makeDecoratedNameKey`: the module type's enum value as a
/// digit, then the class name (`reference/ea-ModuleFactory.cpp:623-629`).
fn module_type_prefix(module_type: ModuleType) -> u8 {
    match module_type {
        ModuleType::Behavior => b'0',
        ModuleType::Draw => b'1',
        ModuleType::ClientUpdate => b'2',
    }
}

/// Register every `ModuleFactory::init` and `W3DModuleFactory::init` module
/// (`reference/ea-ModuleFactory.cpp:324-566`,
/// `reference/ea-W3DModuleFactory.cpp:55-80`). The first registration of a
/// decorated name allocates the key; a duplicate, such as
/// `WeaponBonusUpgrade`, finds the key it already has.
pub fn register_module_factory(name_keys: &mut NameKeyGenerator) {
    for module in MODULES {
        let mut name = Vec::with_capacity(module.name.len() + 1);
        name.push(module_type_prefix(module.module_type));
        name.extend_from_slice(module.name.as_bytes());
        name_keys.name_to_key(&name);
    }
}

/// The code-registered keys that precede `Rank.ini` in `GameEngine::init`.
pub fn register_startup_keys(name_keys: &mut NameKeyGenerator) {
    register_file_exist_cache(name_keys);
    register_function_lexicon(name_keys);
    register_module_factory(name_keys);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_keys_are_509_names_in_retail_order() {
        let mut keys = NameKeyGenerator::new();
        register_startup_keys(&mut keys);
        // The Science store owns keys 1-96, so these become 97-605.
        assert_eq!(keys.next_id(), 510);
        assert_eq!(
            keys.key_to_name(1),
            Some(&b"data\\english\\language9x.ini"[..])
        );
        assert_eq!(
            keys.key_to_name(3),
            Some(&b"data\\audio\\tracks\\gla_02.mp3"[..])
        );
        assert_eq!(keys.key_to_name(4), Some(&b"IMECandidateMainDraw"[..]));
        assert_eq!(keys.key_to_name(292), Some(&b"W3DMainMenuInit"[..]));
        assert_eq!(keys.key_to_name(293), Some(&b"0AutoHealBehavior"[..]));
        assert_eq!(keys.key_to_name(509), Some(&b"1W3DPropDraw"[..]));
    }
}
