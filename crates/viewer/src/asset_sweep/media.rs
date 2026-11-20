//! The media part of the asset sweep: what the drawing and the sound
//! read besides models, checked file by file with the port's own decoders.
//! - `texture-decode` (port): a texture under `Art\Textures\` (or the
//!   language's copy) that the port's decoder rejects;
//! - `terrain-decode` (port): a terrain type's `Art\Terrain\` texture
//!   that the terrain's Targa reader rejects;
//! - `audio-file` (retail): a file an audio event names that no folder
//!   holds (`generateFilenamePrefix`, language folder first);
//! - `audio-decode` (port): a file found that the port does not decode,
//!   or decodes to no samples;
//! - `particle-texture` (retail): a particle system's `ParticleName`
//!   texture that no file has, and `particle-drawable` (retail): a
//!   drawable particle's `ParticleName` that names no template;
//! - `image-texture` (retail): a mapped image whose texture no file has;
//! - `image` (retail): an INI key naming a mapped image
//!   (`findImageByName`, which ignores case) that none defines;
//! - `map-load` (port): a map the port's map reader fails on;
//! - `map-object` (retail): a map object naming no template (retail
//!   creates nothing for it);
//! - `road-texture` (retail): a road or bridge type's texture no file has;
//! - `map-terrain` (retail): a map's texture class naming no terrain
//!   type, or one whose texture no file has.

use super::{strip_comment, text, tokens, Finding};
use crate::audio::bank::{decode_sound, filename_prefix, AUDIO_INIS};
use crate::particles::{parse_templates, Kind};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::audio::AudioType;
use oxide_hour_data::GameData;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::texture;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::map_object::{
    FLAG_BRIDGE_POINT1, FLAG_BRIDGE_POINT2, FLAG_ROAD_POINT1, FLAG_ROAD_POINT2,
};
use oxide_hour_map::script::ScriptTemplateKeys;
use std::collections::{BTreeMap, BTreeSet};

const TEXTURE_DIRS: [&[u8]; 2] = [b"Data\\English\\Art\\Textures\\", b"Art\\Textures\\"];
const TERRAIN_DIR: &[u8] = b"Art\\Terrain\\";

fn finding(
    kind: &'static str,
    class: &'static str,
    place: &[u8],
    owner: &[u8],
    name: &str,
) -> Finding {
    Finding {
        kind,
        class,
        place: text(place),
        owner: text(owner),
        name: name.to_owned(),
    }
}

fn exists(fs: &FileSystem, path: &[u8]) -> bool {
    matches!(fs.resolve(path), Ok(Some(_)))
}

/// `W3DAssetManager::Get_Texture`'s file: the language's folder, then
/// `Art\Textures\`, each with the `.dds` before the name's own `.tga`.
pub fn texture_found(fs: &FileSystem, name: &[u8]) -> bool {
    let file = name
        .rsplit(|&b| b == b'\\' || b == b'/')
        .next()
        .unwrap_or(name);
    let stem = match file.iter().rposition(|&b| b == b'.') {
        Some(dot) => &file[..dot],
        None => file,
    };
    [&b".dds"[..], b".tga"].iter().any(|ext| {
        TEXTURE_DIRS.iter().any(|dir| {
            let mut p = dir.to_vec();
            p.extend_from_slice(stem);
            p.extend_from_slice(ext);
            exists(fs, &p)
        })
    })
}

/// Every texture file, decoded.
fn textures(fs: &mut FileSystem, out: &mut BTreeSet<Finding>) -> std::io::Result<()> {
    for dir in TEXTURE_DIRS {
        for pattern in [&b"*.tga"[..], b"*.dds"] {
            for path in fs.list_files(dir, pattern)? {
                let mut bytes = Vec::new();
                if fs.copy(&path, &mut bytes)?.is_none() {
                    continue;
                }
                if let Err(e) = texture::decode(&bytes) {
                    out.insert(finding(
                        "texture-decode",
                        "port",
                        &path,
                        b"-",
                        &e.to_string(),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Every terrain type's texture, read as the terrain reads it.
fn terrain(fs: &mut FileSystem, data: &GameData, out: &mut BTreeSet<Finding>) {
    let mut seen = BTreeSet::new();
    for t in &data.terrain.types {
        if !seen.insert(t.texture.to_ascii_lowercase()) {
            continue;
        }
        let mut path = TERRAIN_DIR.to_vec();
        path.extend_from_slice(&t.texture);
        let mut bytes = Vec::new();
        if !matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
            continue; // listed by the maps that use it
        }
        if let Err(e) = texture::decode_tga(&bytes) {
            out.insert(finding(
                "terrain-decode",
                "port",
                &path,
                &t.name,
                &e.to_string(),
            ));
        }
    }
}

/// The audio INIs as `AudioManager::init` reads them.
fn audio_events(fs: &mut FileSystem) -> oxide_hour_data::audio::AudioEvents {
    let mut data = GameData::default();
    for name in AUDIO_INIS {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
    }
    data.audio
}

/// Every file every audio event can play: found (language folder first)
/// and decoded once each.
fn audio(fs: &mut FileSystem, out: &mut BTreeSet<Finding>) {
    let events = audio_events(fs);
    let settings = &events.settings;
    let mut decoded: BTreeMap<Vec<u8>, Option<String>> = BTreeMap::new();
    let mut names: Vec<_> = events.infos.iter().collect();
    names.sort_by(|a, b| a.0.cmp(b.0));
    for (event, info) in names {
        let mut files: Vec<(&[u8], &Vec<u8>, bool)> = Vec::new();
        match info.sound_type {
            AudioType::Music | AudioType::Streaming => {
                if !info.filename.is_empty() {
                    files.push((b"Filename", &info.filename, false));
                }
            }
            AudioType::SoundEffect => {
                for (key, list) in [
                    (&b"Sounds"[..], &info.sounds),
                    (b"SoundsMorning", &info.sounds_morning),
                    (b"SoundsNight", &info.sounds_night),
                    (b"SoundsEvening", &info.sounds_evening),
                    (b"Attack", &info.attack_sounds),
                    (b"Decay", &info.decay_sounds),
                ] {
                    files.extend(list.iter().map(|f| (key, f, true)));
                }
            }
        }
        for (key, name, extension) in files {
            let mut file = name.clone();
            if extension {
                file.push(b'.');
                file.extend_from_slice(&settings.sounds_extension);
            }
            let path = [true, false].into_iter().find_map(|localized| {
                let mut p = filename_prefix(settings, info.sound_type, localized);
                p.extend_from_slice(&file);
                exists(fs, &p).then_some(p)
            });
            let Some(path) = path else {
                out.insert(finding("audio-file", "retail", event, key, &text(&file)));
                continue;
            };
            let error = decoded.entry(path.clone()).or_insert_with(|| {
                let mut bytes = Vec::new();
                if !matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
                    return Some("unreadable".to_owned());
                }
                match decode_sound(&bytes) {
                    Ok(pcm) if pcm.frames() > 0 => None,
                    Ok(_) => Some("no samples".to_owned()),
                    Err(e) => Some(e),
                }
            });
            if let Some(e) = error {
                out.insert(finding("audio-decode", "port", &path, b"-", e));
            }
        }
    }
}

/// Every particle system's texture, or its drawable's template.
fn particles(fs: &mut FileSystem, data: &GameData, out: &mut BTreeSet<Finding>) {
    let mut templates = Vec::new();
    for name in [
        &b"Data\\INI\\Default\\ParticleSystem.ini"[..],
        b"Data\\INI\\ParticleSystem.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            parse_templates(&bytes, &mut templates);
        }
    }
    for t in &templates {
        if t.texture.is_empty() {
            continue;
        }
        match t.kind {
            Kind::Drawable => {
                if data.things.find(&t.texture).is_none() {
                    out.insert(finding(
                        "particle-drawable",
                        "retail",
                        &t.name,
                        b"ParticleName",
                        &text(&t.texture),
                    ));
                }
            }
            // A smudge draws what is behind it (`W3DSmudgeManager`), not
            // its `ParticleName`.
            Kind::Invalid | Kind::Smudge => {}
            _ => {
                if !texture_found(fs, &t.texture) {
                    out.insert(finding(
                        "particle-texture",
                        "retail",
                        &t.name,
                        b"ParticleName",
                        &text(&t.texture),
                    ));
                }
            }
        }
    }
}

/// The INI keys whose value is a mapped image name: every key ending in
/// `Image` (command buttons, upgrades, player templates, control bar
/// schemes), `SelectPortrait`, `ImageName` and 2D animations' `Image`.
fn is_image_key(key: &[u8]) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.ends_with(b"image") || lower == b"selectportrait" || lower == b"imagename"
}

/// Image references in every INI file, and each image's texture.
fn images(
    fs: &mut FileSystem,
    data: &mut GameData,
    out: &mut BTreeSet<Finding>,
) -> std::io::Result<()> {
    let mut files = fs.list_files(b"Data\\INI\\", b"*.ini")?;
    files.sort();
    for name in files {
        let mut bytes = Vec::new();
        if fs.copy(&name, &mut bytes)?.is_none() {
            continue;
        }
        // The mapped image definitions themselves are not references.
        if name
            .to_ascii_lowercase()
            .windows(12)
            .any(|w| w == b"mappedimages")
        {
            continue;
        }
        for line in bytes.split(|&b| b == b'\n') {
            let line = strip_comment(line);
            let Some(eq) = line.iter().position(|&b| b == b'=') else {
                continue;
            };
            let key = line[..eq].trim_ascii();
            if !is_image_key(key) {
                continue;
            }
            let Some(value) = tokens(&line[eq + 1..]).next() else {
                continue;
            };
            if value.eq_ignore_ascii_case(b"None") || value.eq_ignore_ascii_case(b"NoImage") {
                continue;
            }
            if data.images.find(&mut data.name_keys, value).is_none() {
                out.insert(finding("image", "retail", &name, key, &text(value)));
            }
        }
    }
    let mut seen = BTreeSet::new();
    for image in data.images.images.values() {
        if image.filename.is_empty() || !seen.insert(image.filename.to_ascii_lowercase()) {
            continue;
        }
        if !texture_found(fs, &image.filename) {
            out.insert(finding(
                "image-texture",
                "retail",
                &image.name,
                b"Texture",
                &text(&image.filename),
            ));
        }
    }
    Ok(())
}

/// Every map: read as the logic and the terrain read it, its objects'
/// templates and its texture classes' terrain.
fn maps(fs: &mut FileSystem, data: &GameData, out: &mut BTreeSet<Finding>) -> std::io::Result<()> {
    let mut missing_terrain = BTreeSet::new();
    for path in fs.list_files(b"Maps\\", b"*.map")? {
        let mut bytes = Vec::new();
        if fs.copy(&path, &mut bytes)?.is_none() {
            continue;
        }
        // `CachedFileInputStream`: a compressed map is expanded first.
        let bytes = match read_chunk_file(bytes) {
            Ok(b) => b,
            Err(e) => {
                out.insert(finding(
                    "map-load",
                    "port",
                    &path,
                    b"expand",
                    &e.to_string(),
                ));
                continue;
            }
        };
        let mut keys = NameKeyGenerator::default();
        let templates = ScriptTemplateKeys::new(&mut keys);
        let mut map = LogicalMap::new(keys, templates);
        if let Err(e) = map.load(&bytes) {
            out.insert(finding("map-load", "port", &path, b"logic", &e.to_string()));
            continue;
        }
        let mut objects = BTreeSet::new();
        for o in &map.objects {
            if o.is_waypoint() || o.is_light() || o.is_scorch() {
                continue;
            }
            // A road or bridge end names a `Road` or `Bridge` type, not a
            // template.
            let found = if o.flags & (FLAG_ROAD_POINT1 | FLAG_ROAD_POINT2) != 0 {
                data.roads.find_road(&o.name).is_some()
            } else if o.flags & (FLAG_BRIDGE_POINT1 | FLAG_BRIDGE_POINT2) != 0 {
                data.roads.find_bridge(&o.name).is_some()
            } else {
                data.things.find(&o.name).is_some()
            };
            if !found {
                objects.insert(o.name.clone());
            }
        }
        for name in objects {
            out.insert(finding("map-object", "retail", &path, b"-", &text(&name)));
        }
        let height_map = match WorldHeightMap::load(&bytes, 1) {
            Ok(h) => h,
            Err(e) => {
                out.insert(finding(
                    "map-load",
                    "port",
                    &path,
                    b"terrain",
                    &e.to_string(),
                ));
                continue;
            }
        };
        for class in &height_map.texture_classes {
            match data.terrain.find(&class.name) {
                None => {
                    out.insert(finding(
                        "map-terrain",
                        "retail",
                        &path,
                        b"no type",
                        &text(&class.name),
                    ));
                }
                Some(t) => {
                    let mut p = TERRAIN_DIR.to_vec();
                    p.extend_from_slice(&t.texture);
                    if !exists(fs, &p) && missing_terrain.insert(p.clone()) {
                        out.insert(finding(
                            "map-terrain",
                            "retail",
                            &t.name,
                            b"no file",
                            &text(&p),
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Every road and bridge type's textures (`W3DRoadBuffer` and
/// `W3DBridge` read them through the asset manager).
fn roads(fs: &mut FileSystem, data: &GameData, out: &mut BTreeSet<Finding>) {
    for r in data.roads.roads.iter().chain(&data.roads.bridges) {
        for (key, t) in [
            (&b"Texture"[..], &r.texture),
            (b"TextureDamaged", &r.texture_damaged),
            (b"TextureReallyDamaged", &r.texture_really_damaged),
            (b"TextureBroken", &r.texture_broken),
        ] {
            if !t.is_empty() && !texture_found(fs, t) {
                out.insert(finding("road-texture", "retail", &r.name, key, &text(t)));
            }
        }
    }
}

/// Every media finding.
pub fn sweep(fs: &mut FileSystem, data: &mut GameData) -> std::io::Result<BTreeSet<Finding>> {
    let mut out = BTreeSet::new();
    textures(fs, &mut out)?;
    terrain(fs, data, &mut out);
    audio(fs, &mut out);
    particles(fs, data, &mut out);
    roads(fs, data, &mut out);
    images(fs, data, &mut out)?;
    maps(fs, data, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_keys_are_the_ones_naming_mapped_images() {
        for key in [
            "ButtonImage",
            "SelectPortrait",
            "ImageName",
            "Image",
            "LoadScreenImage",
        ] {
            assert!(is_image_key(key.as_bytes()), "{key}");
        }
        for key in ["Texture", "Name", "ImageSize", "ButtonBorderType"] {
            assert!(!is_image_key(key.as_bytes()), "{key}");
        }
    }
}
