// Based on EA's INIMappedImage.cpp, Image.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MappedImage` blocks.
use crate::fields::parse_bit_string32;
use crate::mouse::ICoord2D;
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_formats::ini::{scan_int, FieldParser, Ini, IniErrorKind, IniResult, SEPS};
use std::collections::HashMap;

/// `imageStatusNames`.
pub const IMAGE_STATUS_NAMES: [&str; 2] = ["ROTATED_90_CLOCKWISE", "RAW_TEXTURE"];
/// `IMAGE_STATUS_ROTATED_90_CLOCKWISE`.
pub const IMAGE_STATUS_ROTATED_90_CLOCKWISE: u32 = 0x1;

/// `Image`.
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub name: Vec<u8>,
    pub filename: Vec<u8>,
    pub texture_size: ICoord2D,
    /// `lo` and `hi` corners, each `[x, y]`.
    pub uv_coords: ([f32; 2], [f32; 2]),
    pub image_size: ICoord2D,
    pub status: u32,
}

impl Image {
    fn new(name: Vec<u8>) -> Self {
        Image {
            name,
            filename: Vec::new(),
            texture_size: ICoord2D::default(),
            uv_coords: ([0.0, 0.0], [1.0, 1.0]),
            image_size: ICoord2D::default(),
            status: 0,
        }
    }
}

/// `ImageCollection`: by the name's lowercase name key.
#[derive(Debug, Clone, Default)]
pub struct ImageCollection {
    pub images: HashMap<NameKey, Image>,
}

impl ImageCollection {
    /// `ImageCollection::findImageByName`, which keys the lowercased name.
    pub fn find(&self, name_keys: &mut NameKeyGenerator, name: &[u8]) -> Option<&Image> {
        self.images.get(&name_keys.name_to_lowercase_key(name))
    }
}

fn scan(ini: &mut Ini<'_>, name: &[u8]) -> IniResult<i32> {
    let token = ini.sub_token(name)?.to_vec();
    scan_int(&token).ok_or_else(|| {
        let detail = format!("cannot scan {}", String::from_utf8_lossy(&token));
        ini.error(IniErrorKind::InvalidData, detail)
    })
}

fn texture(ini: &mut Ini<'_>, image: &mut Image) -> IniResult<()> {
    image.filename = ini.ascii_string();
    Ok(())
}

fn texture_width(ini: &mut Ini<'_>, image: &mut Image) -> IniResult<()> {
    image.texture_size.x = ini.parse_int()?;
    Ok(())
}

fn texture_height(ini: &mut Ini<'_>, image: &mut Image) -> IniResult<()> {
    image.texture_size.y = ini.parse_int()?;
    Ok(())
}

/// `Image::parseImageCoords`: `Left: Top: Right: Bottom:` in texels,
/// divided by the texture size read so far where it is not zero; the
/// image size is right - left by bottom - top.
fn coords(ini: &mut Ini<'_>, image: &mut Image) -> IniResult<()> {
    let left = scan(ini, b"Left")?;
    let top = scan(ini, b"Top")?;
    let right = scan(ini, b"Right")?;
    let bottom = scan(ini, b"Bottom")?;
    let (mut lo, mut hi) = ([left as f32, top as f32], [right as f32, bottom as f32]);
    if image.texture_size.x != 0 {
        lo[0] /= image.texture_size.x as f32;
        hi[0] /= image.texture_size.x as f32;
    }
    if image.texture_size.y != 0 {
        lo[1] /= image.texture_size.y as f32;
        hi[1] /= image.texture_size.y as f32;
    }
    image.uv_coords = (lo, hi);
    image.image_size = ICoord2D {
        x: right - left,
        y: bottom - top,
    };
    Ok(())
}

/// `Image::parseImageStatus`: the status bits; when rotated, the image
/// size read so far is swapped.
fn status(ini: &mut Ini<'_>, image: &mut Image) -> IniResult<()> {
    parse_bit_string32(ini, &IMAGE_STATUS_NAMES, &mut image.status)?;
    if image.status & IMAGE_STATUS_ROTATED_90_CLOCKWISE != 0 {
        let ICoord2D { x, y } = image.image_size;
        image.image_size = ICoord2D { x: y, y: x };
    }
    Ok(())
}

/// `INI::parseMappedImageDefinition`: `MappedImage <name>`. An image of
/// the same name without case is read again; otherwise a new one is
/// added. Finding and adding each key the lowercased name.
pub fn parse_mapped_image_definition(
    ini: &mut Ini<'_>,
    collection: &mut ImageCollection,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let key = name_keys.name_to_lowercase_key(&name);
    let image = collection
        .images
        .entry(key)
        .or_insert_with(|| Image::new(name));
    let fields: &[(&[u8], FieldParser<Image>)] = &[
        (b"Texture", texture),
        (b"TextureWidth", texture_width),
        (b"TextureHeight", texture_height),
        (b"Coords", coords),
        (b"Status", status),
    ];
    ini.init_from_ini(image, fields)
}
