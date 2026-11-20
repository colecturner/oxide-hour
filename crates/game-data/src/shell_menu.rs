// Based on EA's ShellMenuScheme.cpp and .h; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ShellMenuScheme` blocks.
use crate::color::{parse_color_int, Color};
use crate::image::ImageCollection;
use crate::mouse::ICoord2D;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{scan_int, Ini, IniErrorKind, IniResult, SEPS};

/// `GAME_COLOR_UNDEFINED`: white with zero alpha.
pub const GAME_COLOR_UNDEFINED: Color = 0x00FF_FFFF;

/// `ShellMenuSchemeLine`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellMenuSchemeLine {
    pub start_pos: ICoord2D,
    pub end_pos: ICoord2D,
    pub width: i32,
    pub color: Color,
}

/// `ShellMenuSchemeImage`. Its constructor sets the size's x twice and
/// leaves y uninitialized; zero here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShellMenuSchemeImage {
    pub position: ICoord2D,
    pub size: ICoord2D,
    /// The mapped image's name key, `None` when not found.
    pub image: Option<NameKey>,
}

/// `ShellMenuScheme`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShellMenuScheme {
    /// Lowercased.
    pub name: Vec<u8>,
    pub images: Vec<ShellMenuSchemeImage>,
    pub lines: Vec<ShellMenuSchemeLine>,
}

struct Parse<'a> {
    scheme: &'a mut ShellMenuScheme,
    images: &'a ImageCollection,
    name_keys: &'a mut NameKeyGenerator,
}

/// `INI::parseICoord2D`.
fn icoord2d(ini: &mut Ini<'_>) -> IniResult<ICoord2D> {
    let mut values = [0; 2];
    for (value, name) in values.iter_mut().zip([b"X", b"Y"]) {
        let token = ini.sub_token(name)?.to_vec();
        *value = scan_int(&token).ok_or_else(|| {
            let detail = format!("cannot scan {}", String::from_utf8_lossy(&token));
            ini.error(IniErrorKind::InvalidData, detail)
        })?;
    }
    Ok(ICoord2D {
        x: values[0],
        y: values[1],
    })
}

/// `ShellMenuSchemeManager::parseImagePart`: a block added to the images.
fn image_part(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    let mut part = (ShellMenuSchemeImage::default(), p.images, &mut *p.name_keys);
    ini.init_from_ini_any(&mut part, |ini, (image, images, name_keys), field| {
        match field {
            b"Position" => image.position = icoord2d(ini)?,
            b"Size" => image.size = icoord2d(ini)?,
            // `INI::parseMappedImage`.
            b"ImageName" => {
                let key = name_keys.name_to_lowercase_key(ini.token(SEPS)?);
                image.image = images.images.contains_key(&key).then_some(key);
            }
            _ => return Err(ini.unknown_field(field)),
        }
        Ok(())
    })?;
    p.scheme.images.push(part.0);
    Ok(())
}

/// `ShellMenuSchemeManager::parseLinePart`: a block added to the lines.
fn line_part(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    let mut line = ShellMenuSchemeLine {
        start_pos: ICoord2D::default(),
        end_pos: ICoord2D::default(),
        width: 1,
        color: GAME_COLOR_UNDEFINED,
    };
    ini.init_from_ini_any(&mut line, |ini, line, field| {
        match field {
            b"StartPosition" => line.start_pos = icoord2d(ini)?,
            b"EndPosition" => line.end_pos = icoord2d(ini)?,
            b"Color" => line.color = parse_color_int(ini)?,
            b"Width" => line.width = ini.parse_int()?,
            _ => return Err(ini.unknown_field(field)),
        }
        Ok(())
    })?;
    p.scheme.lines.push(line);
    Ok(())
}

/// `INI::parseShellMenuSchemeDefinition`: `ShellMenuScheme <name>`,
/// lowercased; one of the same name is removed and the new one goes last.
pub fn parse_shell_menu_scheme_definition(
    ini: &mut Ini<'_>,
    schemes: &mut Vec<ShellMenuScheme>,
    images: &ImageCollection,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_ascii_lowercase();
    schemes.retain(|s| s.name != name);
    schemes.push(ShellMenuScheme {
        name,
        ..ShellMenuScheme::default()
    });
    let mut parse = Parse {
        scheme: schemes.last_mut().unwrap(),
        images,
        name_keys,
    };
    ini.init_from_ini_any(&mut parse, |ini, p, field| match field {
        b"ImagePart" => image_part(ini, p),
        b"LinePart" => line_part(ini, p),
        _ => Err(ini.unknown_field(field)),
    })
}
