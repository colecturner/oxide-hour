// Based on EA's Mouse.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Mouse` and `MouseCursor` blocks.
use crate::color::{parse_rgba_color_int, RgbaColorInt};
use iron_dunes_formats::ini::{scan_int, FieldParser, Ini, IniErrorKind, IniResult, SEPS};

/// `Mouse::getCursorIndex`'s `CursorININames` in a retail build (without
/// the demoralize and surrender cursors), indexed by `MouseCursor`.
pub const CURSOR_NAMES: [&str; 40] = [
    "None",
    "Normal",
    "Arrow",
    "Scroll",
    "Target",
    "Move",
    "AttackMove",
    "AttackObj",
    "ForceAttackObj",
    "ForceAttackGround",
    "Build",
    "InvalidBuild",
    "GenericInvalid",
    "Select",
    "EnterFriendly",
    "EnterAggressive",
    "SetRallyPoint",
    "GetRepaired",
    "GetHealed",
    "DoRepair",
    "ResumeConstruction",
    "CaptureBuilding",
    "SnipeVehicle",
    "LaserGuidedMissiles",
    "TankHunterTNTAttack",
    "StabAttack",
    "PlaceRemoteCharge",
    "PlaceTimedCharge",
    "Defector",
    "Dock",
    "FireFlame",
    "FireBomb",
    "PlaceBeacon",
    "DisguiseAsVehicle",
    "Waypoint",
    "OutRange",
    "StabAttackInvalid",
    "PlaceChargeInvalid",
    "Hack",
    "ParticleUplinkCannon",
];

/// `RM_WINDOWS`, the redraw mode with Windows cursors.
pub const RM_WINDOWS: i32 = 0;
/// `RM_W3D`.
pub const RM_W3D: i32 = 1;

/// `ICoord2D`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ICoord2D {
    pub x: i32,
    pub y: i32,
}

/// `CursorInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct CursorInfo {
    pub cursor_name: Vec<u8>,
    pub cursor_text: Vec<u8>,
    /// The constructor leaves the alpha uninitialized; zero here.
    pub cursor_text_color: RgbaColorInt,
    pub cursor_text_drop_color: RgbaColorInt,
    pub texture_name: Vec<u8>,
    pub image_name: Vec<u8>,
    pub w3d_model_name: Vec<u8>,
    pub w3d_anim_name: Vec<u8>,
    pub w3d_scale: f32,
    pub looping: bool,
    pub hot_spot_position: ICoord2D,
    pub num_frames: i32,
    pub fps: f32,
    pub num_directions: i32,
}

impl Default for CursorInfo {
    fn default() -> Self {
        CursorInfo {
            cursor_name: Vec::new(),
            cursor_text: Vec::new(),
            cursor_text_color: RgbaColorInt::default(),
            cursor_text_drop_color: RgbaColorInt::default(),
            texture_name: Vec::new(),
            image_name: Vec::new(),
            w3d_model_name: Vec::new(),
            w3d_anim_name: Vec::new(),
            w3d_scale: 1.0,
            looping: true,
            hot_spot_position: ICoord2D { x: 16, y: 16 },
            num_frames: 1,
            fps: 20.0,
            num_directions: 1,
        }
    }
}

/// The INI fields of `Mouse`, with its cursors.
#[derive(Debug, Clone, PartialEq)]
pub struct Mouse {
    pub tooltip_font_name: Vec<u8>,
    pub tooltip_font_size: i32,
    pub tooltip_font_is_bold: bool,
    pub tooltip_animate_background: bool,
    pub tooltip_fill_time: i32,
    pub tooltip_delay_time: i32,
    pub tooltip_color_text: RgbaColorInt,
    pub tooltip_color_highlight: RgbaColorInt,
    pub tooltip_color_shadow: RgbaColorInt,
    pub tooltip_color_background: RgbaColorInt,
    pub tooltip_color_border: RgbaColorInt,
    pub tooltip_width: f32,
    /// `RedrawMode`.
    pub current_redraw_mode: i32,
    pub use_tooltip_alt_text_color: bool,
    pub use_tooltip_alt_back_color: bool,
    pub adjust_tooltip_alt_color: bool,
    pub ortho_camera: bool,
    pub ortho_zoom: f32,
    pub drag_tolerance: u32,
    pub drag_tolerance_3d: u32,
    pub drag_tolerance_ms: u32,
    /// Indexed by [`CURSOR_NAMES`].
    pub cursor_info: Vec<CursorInfo>,
}

fn rgba(red: i32, green: i32, blue: i32, alpha: i32) -> RgbaColorInt {
    RgbaColorInt {
        red,
        green,
        blue,
        alpha,
    }
}

impl Mouse {
    /// `Mouse::Mouse`: Windows cursors when `GlobalData`'s `m_winCursors`
    /// (on by default) says so, else W3D ones.
    pub fn new(win_cursors: bool) -> Self {
        Mouse {
            tooltip_font_name: b"Times New Roman".to_vec(),
            tooltip_font_size: 12,
            tooltip_font_is_bold: false,
            tooltip_animate_background: true,
            tooltip_fill_time: 50,
            tooltip_delay_time: 50,
            tooltip_color_text: rgba(220, 220, 220, 255),
            tooltip_color_highlight: rgba(255, 255, 0, 255),
            tooltip_color_shadow: rgba(0, 0, 0, 255),
            tooltip_color_background: rgba(20, 20, 0, 127),
            tooltip_color_border: rgba(0, 0, 0, 255),
            tooltip_width: 15.0,
            current_redraw_mode: if win_cursors { RM_WINDOWS } else { RM_W3D },
            use_tooltip_alt_text_color: false,
            use_tooltip_alt_back_color: false,
            adjust_tooltip_alt_color: false,
            ortho_camera: false,
            ortho_zoom: 1.0,
            drag_tolerance: 0,
            drag_tolerance_3d: 0,
            drag_tolerance_ms: 0,
            cursor_info: vec![CursorInfo::default(); CURSOR_NAMES.len()],
        }
    }

    /// `Mouse::getCursorIndex`: without case.
    pub fn cursor_index(name: &[u8]) -> Option<usize> {
        CURSOR_NAMES
            .iter()
            .position(|n| n.as_bytes().eq_ignore_ascii_case(name))
    }
}

impl Default for Mouse {
    fn default() -> Self {
        Mouse::new(true)
    }
}

macro_rules! fields {
    ($ty:ty, $(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut $ty) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn real(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_real()
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn unsigned(ini: &mut Ini<'_>) -> IniResult<u32> {
    ini.parse_unsigned_int()
}

fn percent(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_percent_to_real()
}

/// `INI::parseICoord2D`: `X:<int> Y:<int>`.
fn icoord2d(ini: &mut Ini<'_>) -> IniResult<ICoord2D> {
    let mut values = [0; 2];
    for (value, name) in values.iter_mut().zip([b"X", b"Y"]) {
        let token = ini.sub_token(name)?.to_vec();
        let Some(scanned) = scan_int(&token) else {
            let detail = format!("cannot scan {}", String::from_utf8_lossy(&token));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        };
        *value = scanned;
    }
    Ok(ICoord2D {
        x: values[0],
        y: values[1],
    })
}

/// `INI::parseMouseDefinition`: `Mouse`, without a name. The original's
/// table has no end marker, so an unknown field reads past it; here it is
/// an unknown field.
pub fn parse_mouse_definition(ini: &mut Ini<'_>, mouse: &mut Mouse) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<Mouse>)] = fields!(
        Mouse,
        (b"TooltipFontName", tooltip_font_name, ascii),
        (b"TooltipFontSize", tooltip_font_size, int),
        (b"TooltipFontIsBold", tooltip_font_is_bold, boolean),
        (
            b"TooltipAnimateBackground",
            tooltip_animate_background,
            boolean
        ),
        (b"TooltipFillTime", tooltip_fill_time, int),
        (b"TooltipDelayTime", tooltip_delay_time, int),
        (
            b"TooltipTextColor",
            tooltip_color_text,
            parse_rgba_color_int
        ),
        (
            b"TooltipHighlightColor",
            tooltip_color_highlight,
            parse_rgba_color_int
        ),
        (
            b"TooltipShadowColor",
            tooltip_color_shadow,
            parse_rgba_color_int
        ),
        (
            b"TooltipBackgroundColor",
            tooltip_color_background,
            parse_rgba_color_int
        ),
        (
            b"TooltipBorderColor",
            tooltip_color_border,
            parse_rgba_color_int
        ),
        (b"TooltipWidth", tooltip_width, percent),
        (b"CursorMode", current_redraw_mode, int),
        (
            b"UseTooltipAltTextColor",
            use_tooltip_alt_text_color,
            boolean
        ),
        (
            b"UseTooltipAltBackColor",
            use_tooltip_alt_back_color,
            boolean
        ),
        (b"AdjustTooltipAltColor", adjust_tooltip_alt_color, boolean),
        (b"OrthoCamera", ortho_camera, boolean),
        (b"OrthoZoom", ortho_zoom, real),
        (b"DragTolerance", drag_tolerance, unsigned),
        (b"DragTolerance3D", drag_tolerance_3d, unsigned),
        (b"DragToleranceMS", drag_tolerance_ms, unsigned),
    );
    ini.init_from_ini(mouse, fields)
}

/// `INI::parseMouseCursorDefinition`: `MouseCursor <name>`, matched
/// without case and keeping the name as written. An unknown name reads
/// nothing, leaving the block's lines to be read as blocks. The table has
/// no end marker either.
pub fn parse_mouse_cursor_definition(ini: &mut Ini<'_>, mouse: &mut Mouse) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let Some(index) = Mouse::cursor_index(&name) else {
        return Ok(());
    };
    let info = &mut mouse.cursor_info[index];
    info.cursor_name = name;
    let fields: &[(&[u8], FieldParser<CursorInfo>)] = fields!(
        CursorInfo,
        (b"CursorText", cursor_text, ascii),
        (b"CursorTextColor", cursor_text_color, parse_rgba_color_int),
        (
            b"CursorTextDropColor",
            cursor_text_drop_color,
            parse_rgba_color_int
        ),
        (b"W3DModel", w3d_model_name, ascii),
        (b"W3DAnim", w3d_anim_name, ascii),
        (b"W3DScale", w3d_scale, real),
        (b"Loop", looping, boolean),
        (b"Image", image_name, ascii),
        (b"Texture", texture_name, ascii),
        (b"HotSpot", hot_spot_position, icoord2d),
        (b"Frames", num_frames, int),
        (b"FPS", fps, real),
        (b"Directions", num_directions, int),
    );
    ini.init_from_ini(info, fields)
}
