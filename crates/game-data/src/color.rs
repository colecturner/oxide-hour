// Based on EA's INI.cpp, BaseType.h and Color.h; see reference/ini.json and
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Colors as INI fields describe them.
use oxide_hour_formats::ini::{scan_int, Ini, IniErrorKind, IniResult, SEPS_COLON};

/// `Color`: packed `0xAARRGGBB`.
pub type Color = u32;

/// `GameMakeColor`.
pub const fn make_color(red: u8, green: u8, blue: u8, alpha: u8) -> Color {
    (alpha as u32) << 24 | (red as u32) << 16 | (green as u32) << 8 | blue as u32
}

/// `RGBColor`: components from 0 to 1.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RgbColor {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
}

impl RgbColor {
    /// `RGBColor::setFromInt`.
    pub fn from_int(color: u32) -> Self {
        let component = |shift: u32| ((color >> shift) & 0xFF) as f32 / 255.0;
        Self {
            red: component(16),
            green: component(8),
            blue: component(0),
        }
    }

    /// `RGBColor::getAsInt`: each component times 255, truncated. The
    /// original multiplies by a double, which `setFPMode`'s 24-bit precision
    /// rounds like an `f32` product.
    pub fn as_int(self) -> u32 {
        let component = |value: f32| (value * 255.0) as i32 as u32;
        component(self.red) << 16 | component(self.green) << 8 | component(self.blue)
    }
}

fn scan_component(ini: &Ini<'_>, token: &[u8]) -> IniResult<i32> {
    match scan_int(token) {
        Some(value) if (0..=255).contains(&value) => Ok(value),
        _ => {
            let detail = format!("bad color component {}", String::from_utf8_lossy(token));
            Err(ini.error(IniErrorKind::InvalidData, detail))
        }
    }
}

/// `INI::parseRGBColor`: `R:<0-255> G:<0-255> B:<0-255>`.
pub fn parse_rgb_color(ini: &mut Ini<'_>) -> IniResult<RgbColor> {
    let mut components = [0.0; 3];
    for (component, name) in components.iter_mut().zip([b"R", b"G", b"B"]) {
        let token = ini.sub_token(name)?.to_vec();
        *component = scan_component(ini, &token)? as f32 / 255.0;
    }
    let [red, green, blue] = components;
    Ok(RgbColor { red, green, blue })
}

/// The components `parseColorInt` and `parseRGBAColorInt` read: `R:`,
/// `G:` and `B:` with an optional `A:` (255 if absent), each 0 to 255.
fn parse_rgba_components(ini: &mut Ini<'_>) -> IniResult<[u8; 4]> {
    let mut components = [255u8; 4];
    for (index, name) in [b"R", b"G", b"B", b"A"].into_iter().enumerate() {
        let Some(token) = ini.token_or_none(SEPS_COLON) else {
            if index < 3 {
                return Err(ini.error(IniErrorKind::InvalidData, "missing color component"));
            }
            break;
        };
        if !token.eq_ignore_ascii_case(name) {
            let detail = format!("expected {}", char::from(name[0]));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        }
        let token = ini.token(SEPS_COLON)?.to_vec();
        components[index] = scan_component(ini, &token)? as u8;
    }
    Ok(components)
}

/// `INI::parseColorInt`: like [`parse_rgb_color`] with an optional
/// `A:<0-255>` (255 if absent), packed as a [`Color`].
pub fn parse_color_int(ini: &mut Ini<'_>) -> IniResult<Color> {
    let [red, green, blue, alpha] = parse_rgba_components(ini)?;
    Ok(make_color(red, green, blue, alpha))
}

/// `RGBAColorInt`: components from 0 to 255.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RgbaColorInt {
    pub red: i32,
    pub green: i32,
    pub blue: i32,
    pub alpha: i32,
}

/// `INI::parseRGBAColorInt`: read as [`parse_color_int`], kept unpacked.
pub fn parse_rgba_color_int(ini: &mut Ini<'_>) -> IniResult<RgbaColorInt> {
    let [red, green, blue, alpha] = parse_rgba_components(ini)?.map(i32::from);
    Ok(RgbaColorInt {
        red,
        green,
        blue,
        alpha,
    })
}
