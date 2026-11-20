// Based on EA's INIDrawGroupInfo.cpp, DrawGroupInfo.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `DrawGroupInfo` block.
use crate::color::{make_color, parse_color_int, Color};
use oxide_hour_formats::ini::{FieldParser, Ini, IniResult};

/// A pixel or percent offset: the original's union of the two, read as
/// the `m_usingPixelOffset` flag says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Offset {
    Pixel(i32),
    Percent(f32),
}

/// `DrawGroupInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct DrawGroupInfo {
    pub font_name: Vec<u8>,
    pub font_size: i32,
    pub font_is_bold: bool,
    pub use_player_color: bool,
    pub color_for_text: Color,
    pub color_for_text_drop_shadow: Color,
    pub drop_shadow_offset_x: i32,
    pub drop_shadow_offset_y: i32,
    pub offset_x: Offset,
    pub offset_y: Offset,
}

impl Default for DrawGroupInfo {
    fn default() -> Self {
        DrawGroupInfo {
            font_name: b"Arial".to_vec(),
            font_size: 10,
            font_is_bold: false,
            use_player_color: true,
            color_for_text: make_color(255, 255, 255, 255),
            color_for_text_drop_shadow: make_color(0, 0, 0, 255),
            drop_shadow_offset_x: -1,
            drop_shadow_offset_y: -1,
            offset_x: Offset::Percent(-0.05),
            offset_y: Offset::Pixel(-10),
        }
    }
}

macro_rules! fields {
    ($(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut DrawGroupInfo) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

/// `INI::parseQuotedAsciiString`.
fn quoted(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    ini.quoted_ascii_string()
}

fn pixel(ini: &mut Ini<'_>) -> IniResult<Offset> {
    Ok(Offset::Pixel(ini.parse_int()?))
}

fn percent(ini: &mut Ini<'_>) -> IniResult<Offset> {
    Ok(Offset::Percent(ini.parse_percent_to_real()?))
}

/// `INI::parseDrawGroupNumberDefinition`: `DrawGroupInfo`, without a
/// name, over the one `DrawGroupInfo`.
pub fn parse_draw_group_number_definition(
    ini: &mut Ini<'_>,
    info: &mut DrawGroupInfo,
) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<DrawGroupInfo>)] = fields!(
        (b"UsePlayerColor", use_player_color, boolean),
        (b"ColorForText", color_for_text, parse_color_int),
        (
            b"ColorForTextDropShadow",
            color_for_text_drop_shadow,
            parse_color_int
        ),
        (b"FontName", font_name, quoted),
        (b"FontSize", font_size, int),
        (b"FontIsBold", font_is_bold, boolean),
        (b"DropShadowOffsetX", drop_shadow_offset_x, int),
        (b"DropShadowOffsetY", drop_shadow_offset_y, int),
        (b"DrawPositionXPixel", offset_x, pixel),
        (b"DrawPositionXPercent", offset_x, percent),
        (b"DrawPositionYPixel", offset_y, pixel),
        (b"DrawPositionYPercent", offset_y, percent),
    );
    ini.init_from_ini(info, fields)
}
