// Based on EA's INIAnimation.cpp, Anim2D.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Animation` blocks (2D animation templates).
use crate::fields::duration_msecs_to_frames;
use crate::image::ImageCollection;
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_formats::ini::{scan_unsigned_int, Ini, IniErrorKind, IniResult, SEPS};

/// `Anim2DModeNames`, indexed by `Anim2DMode` (`NONE` being
/// `ANIM_2D_INVALID`).
pub const ANIM_2D_MODE_NAMES: [&str; 7] = [
    "NONE",
    "ONCE",
    "ONCE_BACKWARDS",
    "LOOP",
    "LOOP_BACKWARDS",
    "PING_PONG",
    "PING_PONG_BACKWARDS",
];
/// `ANIM_2D_LOOP`.
pub const ANIM_2D_LOOP: usize = 3;

/// `Anim2DTemplate`. The frames hold the images' name keys in the image
/// collection, `None` for a slot not yet filled.
#[derive(Debug, Clone, PartialEq)]
pub struct Anim2DTemplate {
    pub name: Vec<u8>,
    pub images: Vec<Option<NameKey>>,
    pub frames_between_updates: u16,
    pub anim_mode: usize,
    pub randomize_start_frame: bool,
}

/// The parsing context: the template and the images it looks up.
struct Parse<'a> {
    template: &'a mut Anim2DTemplate,
    images: &'a ImageCollection,
    name_keys: &'a mut NameKeyGenerator,
}

impl Parse<'_> {
    /// `ImageCollection::findImageByName`, as a key into the collection.
    fn find_image(&mut self, name: &[u8]) -> Option<NameKey> {
        let key = self.name_keys.name_to_lowercase_key(name);
        self.images.images.contains_key(&key).then_some(key)
    }
}

/// `Anim2DTemplate::storeImage`: the first empty frame; with none left
/// it is invalid data.
fn store_image(ini: &Ini<'_>, template: &mut Anim2DTemplate, image: NameKey) -> IniResult<()> {
    match template.images.iter_mut().find(|slot| slot.is_none()) {
        Some(slot) => {
            *slot = Some(image);
            Ok(())
        }
        None => Err(ini.error(IniErrorKind::InvalidData, "no frame left for the image")),
    }
}

/// `Anim2DTemplate::parseNumImages`: at least one; frames allocated again
/// start empty.
fn number_images(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    let frames = ini.parse_unsigned_int()?;
    if frames < 1 {
        return Err(ini.error(IniErrorKind::InvalidData, "an animation needs a frame"));
    }
    p.template.images = vec![None; usize::from(frames as u16)];
    Ok(())
}

/// `Anim2DTemplate::parseImage`: an image not found is skipped.
fn image(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    match p.find_image(&name) {
        Some(key) => store_image(ini, p.template, key),
        None => Ok(()),
    }
}

/// `Anim2DTemplate::parseImageSequence`: `<base>` names `<base>000`
/// onwards, one per frame, each of which must exist; the frame count must
/// come first.
fn image_sequence(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    if p.template.images.is_empty() {
        return Err(ini.error(
            IniErrorKind::InvalidData,
            "no frame count before the sequence",
        ));
    }
    let base = ini.ascii_string();
    for i in 0..p.template.images.len() {
        let mut name = base.clone();
        name.extend(format!("{i:03}").bytes());
        let Some(key) = p.find_image(&name) else {
            let detail = format!("no image {}", String::from_utf8_lossy(&name));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        };
        store_image(ini, p.template, key)?;
    }
    Ok(())
}

fn animation_mode(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    p.template.anim_mode = ini.parse_index_list(&ANIM_2D_MODE_NAMES)?;
    Ok(())
}

/// `INI::parseDurationUnsignedShort`: frames, rounded up and cut to 16
/// bits.
fn animation_delay(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    let msec = ini.scan_token(scan_unsigned_int, SEPS)?;
    p.template.frames_between_updates = duration_msecs_to_frames(msec as f32).ceil() as u32 as u16;
    Ok(())
}

fn randomize_start_frame(ini: &mut Ini<'_>, p: &mut Parse<'_>) -> IniResult<()> {
    p.template.randomize_start_frame = ini.parse_bool()?;
    Ok(())
}

/// `INI::parseAnim2DDefinition`: `Animation <name>`. A name already
/// defined (exactly) reads nothing, leaving the block's lines to be read as
/// blocks; a new template goes first in the list.
pub fn parse_anim2d_definition(
    ini: &mut Ini<'_>,
    templates: &mut Vec<Anim2DTemplate>,
    images: &ImageCollection,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    if templates.iter().any(|t| t.name == name) {
        return Ok(());
    }
    templates.insert(
        0,
        Anim2DTemplate {
            name,
            images: Vec::new(),
            frames_between_updates: 0,
            anim_mode: ANIM_2D_LOOP,
            randomize_start_frame: false,
        },
    );
    let mut parse = Parse {
        template: &mut templates[0],
        images,
        name_keys,
    };
    ini.init_from_ini_any(&mut parse, field)
}

/// `Anim2DTemplate::s_anim2DFieldParseTable`.
fn field(ini: &mut Ini<'_>, p: &mut Parse<'_>, name: &[u8]) -> IniResult<()> {
    match name {
        b"NumberImages" => number_images(ini, p),
        b"Image" => image(ini, p),
        b"ImageSequence" => image_sequence(ini, p),
        b"AnimationMode" => animation_mode(ini, p),
        b"AnimationDelay" => animation_delay(ini, p),
        b"RandomizeStartFrame" => randomize_start_frame(ini, p),
        _ => Err(ini.unknown_field(name)),
    }
}
