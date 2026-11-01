// Based on EA's ScriptActions.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptActions`: what scripts do to the game. The camera, sound, radar
//! events, captions and the rest of the client's are not part of the game's
//! logic.

use crate::object::{NewObjectContext, ObjectList};
use iron_dunes_map::script::ScriptAction;
use iron_dunes_map::script_templates::{action, ACTION_TEMPLATES};
use std::io;

/// `ScriptActions::executeAction`.
pub(crate) fn execute_action(
    _list: &mut ObjectList,
    _ctx: &mut NewObjectContext<'_>,
    a: &ScriptAction,
) -> io::Result<()> {
    match a.action_type {
        // The camera.
        action::MOVE_CAMERA_TO
        | action::SETUP_CAMERA
        | action::ZOOM_CAMERA
        | action::PITCH_CAMERA
        | action::ROTATE_CAMERA
        | action::RESET_CAMERA
        | action::CAMERA_MOD_LOOK_TOWARD
        | action::CAMERA_MOD_SET_FINAL_ZOOM
        | action::CAMERA_MOD_SET_FINAL_PITCH
        | action::CAMERA_MOD_FINAL_LOOK_TOWARD
        | action::CAMERA_MOD_FREEZE_ANGLE
        | action::CAMERA_LOOK_TOWARD_WAYPOINT
        | action::CAMERA_LOOK_TOWARD_OBJECT
        | action::CAMERA_FOLLOW_NAMED
        | action::CAMERA_STOP_FOLLOW
        | action::CAMERA_TETHER_NAMED
        | action::CAMERA_STOP_TETHER_NAMED
        | action::CAMERA_MOTION_BLUR_JUMP
        | action::CAMERA_LETTERBOX_BEGIN
        | action::CAMERA_LETTERBOX_END
        | action::CAMERA_BW_MODE_BEGIN
        | action::CAMERA_BW_MODE_END
        | action::CAMERA_ADD_SHAKER_AT
        | action::CAMERA_FADE_ADD
        | action::CAMERA_FADE_MULTIPLY
        | action::CAMERA_FADE_SUBTRACT
        | action::MOVE_CAMERA_ALONG_WAYPOINT_PATH
        | action::SCREEN_SHAKE
        | action::RESIZE_VIEW_GUARDBAND
        | action::OVERSIZE_TERRAIN
        // Sound and music.
        | action::SPEECH_PLAY
        | action::PLAY_SOUND_EFFECT
        | action::PLAY_SOUND_EFFECT_AT
        | action::SOUND_PLAY_NAMED
        | action::MUSIC_SET_TRACK
        | action::MUSIC_SET_VOLUME
        | action::SOUND_SET_VOLUME
        | action::SPEECH_SET_VOLUME
        | action::SOUND_DISABLE_TYPE
        | action::SOUND_ENABLE_TYPE
        | action::SOUND_ENABLE_ALL
        | action::SOUND_REMOVE_ALL_DISABLED
        | action::SOUND_REMOVE_TYPE
        | action::SOUND_AMBIENT_PAUSE
        | action::SOUND_AMBIENT_RESUME
        | action::AUDIO_OVERRIDE_VOLUME_TYPE
        | action::AUDIO_RESTORE_VOLUME_TYPE
        | action::AUDIO_RESTORE_VOLUME_ALL_TYPE
        | action::RESUME_BACKGROUND_SOUNDS
        | action::SUSPEND_BACKGROUND_SOUNDS
        | action::ENABLE_OBJECT_SOUND
        | action::DISABLE_OBJECT_SOUND
        | action::EVA_SET_ENABLED_DISABLED
        // The radar's events and the screen's text, flashes and input.
        | action::RADAR_CREATE_EVENT
        | action::OBJECT_CREATE_RADAR_EVENT
        | action::TEAM_CREATE_RADAR_EVENT
        | action::RADAR_FORCE_ENABLE
        | action::RADAR_ENABLE
        | action::REFRESH_RADAR
        | action::SHOW_MILITARY_CAPTION
        | action::INGAME_POPUP_MESSAGE
        | action::DISPLAY_COUNTER
        | action::HIDE_COUNTER
        | action::DISPLAY_COUNTDOWN_TIMER
        | action::HIDE_COUNTDOWN_TIMER
        | action::DISABLE_COUNTDOWN_TIMER_DISPLAY
        | action::DISABLE_SPECIAL_POWER_DISPLAY
        | action::ENABLE_SPECIAL_POWER_DISPLAY
        | action::NAMED_HIDE_SPECIAL_POWER_DISPLAY
        | action::NAMED_SHOW_SPECIAL_POWER_DISPLAY
        | action::CAMEO_FLASH
        | action::NAMED_FLASH
        | action::NAMED_FLASH_WHITE
        | action::TEAM_FLASH
        | action::TEAM_FLASH_WHITE
        | action::NAMED_CUSTOM_COLOR
        | action::DISABLE_INPUT
        | action::ENABLE_INPUT
        | action::DISABLE_BORDER_SHROUD
        | action::ENABLE_BORDER_SHROUD
        | action::OPTIONS_SET_OCCLUSION_MODE
        | action::OPTIONS_SET_DRAWICON_UI_MODE
        | action::OPTIONS_SET_PARTICLE_CAP_MODE
        | action::SET_FPS_LIMIT
        | action::DRAW_SKYBOX_BEGIN
        | action::DRAW_SKYBOX_END
        | action::SHOW_WEATHER
        | action::SET_INFANTRY_LIGHTING_OVERRIDE
        | action::RESET_INFANTRY_LIGHTING_OVERRIDE
        | action::DEBUG_MESSAGE_BOX
        | action::DEBUG_STRING => Ok(()),
        _ => {
            let name = ACTION_TEMPLATES
                .get(a.action_type as usize)
                .map_or("?", |template| template.0);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("the script action {name} is not ported"),
            ))
        }
    }
}
