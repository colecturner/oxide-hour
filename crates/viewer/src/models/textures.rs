//! Textures of the models: lookup and loading with their mip levels,
//! `TextureInfo`'s filter and clamp settings, house-colour alpha textures and
//! retail's missing-texture colour.

use super::*;

/// How a texture is sampled (`TextureFilterClass`), as the meshes'
/// `W3D_CHUNK_TEXTURE_INFO` last set it: `Load_Texture` sets the shared
/// texture's U and V address modes from `W3DTEXTURE_CLAMP_U` and `_V`,
/// and turns its mip mapping off for `W3DTEXTURE_NO_LOD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureFilter {
    pub clamp_u: bool,
    pub clamp_v: bool,
    /// Mip mapping on (`FILTER_TYPE_DEFAULT`) or off (`FILTER_TYPE_NONE`).
    pub mips: bool,
}

impl Default for TextureFilter {
    fn default() -> Self {
        Self {
            clamp_u: false,
            clamp_v: false,
            mips: true,
        }
    }
}

/// `W3DTEXTURE_NO_LOD`, `_CLAMP_U`, `_CLAMP_V` and `_MIP_LEVELS_MASK`.
pub(super) const W3DTEXTURE_NO_LOD: u16 = 0x0004;

pub(super) const W3DTEXTURE_CLAMP_U: u16 = 0x0008;

pub(super) const W3DTEXTURE_CLAMP_V: u16 = 0x0010;

pub(super) const W3DTEXTURE_MIP_LEVELS_MASK: u16 = 0x00c0;

/// `MissingTexture::_Init`'s picture: every texel `0x7FFF00FF`
/// (A8R8G8B8), a half-transparent magenta, what retail draws for a texture
/// no file gives. Its 128 by 128 texels are all one colour, so one does.
pub const MISSING_TEXEL: [u8; 4] = [0xFF, 0x00, 0xFF, 0x7F];

pub(super) fn missing_texture() -> Rgba {
    Rgba {
        width: 1,
        height: 1,
        top_down: true,
        pixels: MISSING_TEXEL.to_vec(),
    }
}

/// The mip levels `Load_Texture` asks a new texture for: 1 without LOD,
/// else `W3DTEXTURE_MIP_LEVELS_*` (None: all of them).
pub fn texture_info_levels(attributes: u16) -> Option<usize> {
    if attributes & W3DTEXTURE_NO_LOD != 0 {
        return Some(1);
    }
    match attributes & W3DTEXTURE_MIP_LEVELS_MASK {
        0x0040 => Some(2),
        0x0080 => Some(3),
        0x00c0 => Some(4),
        _ => None,
    }
}

/// `remapAlphaTexture32Bit`'s test: a texture `ZHCA...`.
pub fn is_house_alpha_texture(name: &[u8]) -> bool {
    name.len() >= 4 && name[..4].eq_ignore_ascii_case(b"ZHCA")
}

/// Box-filtered mip levels of an RGBA8 picture, down to 1x1.
pub fn mip_levels(width: u32, height: u32, top: Vec<u8>) -> Vec<Vec<u8>> {
    let mut levels = vec![top];
    let (mut w, mut h) = (width as usize, height as usize);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = levels.last().unwrap();
        let mut dst = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let mut sum = 0u32;
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        sum += u32::from(src[(sy * w + sx) * 4 + c]);
                    }
                    dst[(y * nw + x) * 4 + c] = (sum / 4) as u8;
                }
            }
        }
        levels.push(dst);
        w = nw;
        h = nh;
    }
    levels
}

impl ModelLibrary {
    /// The texture names looked up that no file has.
    pub fn missing_textures(&self) -> BTreeSet<Vec<u8>> {
        self.textures
            .iter()
            .filter(|(_, id)| id.is_none())
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// A texture by the name a mesh or tree gives it: `Art\Textures\`, the
    /// `.dds` of the name tried before the name itself, as the texture
    /// loader does.
    pub fn texture(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<u32> {
        self.texture_with_levels(fs, name, None)
    }

    /// A texture's sampling, as the texture infos loaded so far left it.
    pub fn filter(&self, id: u32) -> TextureFilter {
        self.texture_filters.get(&id).copied().unwrap_or_default()
    }

    /// `Load_Texture` of a texture with a `W3dTextureInfoStruct`: the
    /// asset manager's `Get_Texture` with its mip count (which only a
    /// texture not loaded yet takes), then the filter's address modes and,
    /// without LOD, no mip mapping. `W3DTEXTURE_TYPE_BUMPMAP`'s format is
    /// not made: only `BumpEnvTextureMapperClass` reads it.
    pub(super) fn apply_texture_info(&mut self, fs: &mut FileSystem, name: &[u8], attributes: u16) {
        if let Some(id) = self.texture_with_levels(fs, name, texture_info_levels(attributes)) {
            self.set_texture_filter(id, attributes);
        }
    }

    /// The filter part of `Load_Texture` on a loaded texture.
    pub(super) fn set_texture_filter(&mut self, id: u32, attributes: u16) {
        let filter = self.texture_filters.entry(id).or_default();
        if attributes & W3DTEXTURE_NO_LOD != 0 {
            filter.mips = false;
        }
        filter.clamp_u = attributes & W3DTEXTURE_CLAMP_U != 0;
        filter.clamp_v = attributes & W3DTEXTURE_CLAMP_V != 0;
    }

    /// [`Self::texture`], a new texture keeping at most `levels` mip
    /// levels.
    pub(super) fn texture_with_levels(
        &mut self,
        fs: &mut FileSystem,
        name: &[u8],
        levels: Option<usize>,
    ) -> Option<u32> {
        let file = name
            .rsplit(|&b| b == b'\\' || b == b'/')
            .next()
            .unwrap_or(name);
        let key = upper(file);
        if let Some(id) = self.textures.get(&key) {
            return *id;
        }
        let stem = match file.iter().rposition(|&b| b == b'.') {
            Some(dot) => &file[..dot],
            None => file,
        };
        // Each name `GameFileClass::Set_Name` tries the language's
        // `Data\<Language>\Art\Textures\` for first, then
        // `Art\Textures\`.
        let mut candidates = Vec::new();
        for ext in [&b".dds"[..], b".tga"] {
            for dir in [LOCALIZED_TEXTURE_DIR, &b"Art\\Textures\\"[..]] {
                let mut p = dir.to_vec();
                p.extend_from_slice(stem);
                p.extend_from_slice(ext);
                candidates.push(p);
            }
        }
        if self.check_only {
            // The sweep only asks whether a file is there.
            let found = candidates
                .iter()
                .any(|p| matches!(fs.resolve(p), Ok(Some(_))));
            let id = found.then(|| {
                self.texture_count += 1;
                self.texture_count - 1
            });
            self.textures.insert(key, id);
            return id;
        }
        let mut decoded: Option<Rgba> = None;
        let mut undecoded = Vec::new();
        for path in &candidates {
            let mut bytes = Vec::new();
            if matches!(fs.copy(path, &mut bytes), Ok(Some(_))) {
                match texture::decode(&bytes) {
                    Ok(image) => {
                        decoded = Some(image.into_top_down());
                        break;
                    }
                    Err(e) => undecoded.push(format!("{} ({e})", String::from_utf8_lossy(path))),
                }
            }
        }
        if decoded.is_none() {
            if undecoded.is_empty() {
                // `Begin_Load` finds no file, so the load task applies
                // `MissingTexture` (`Apply_Missing_Texture`).
                eprintln!("texture: {} has no file", String::from_utf8_lossy(file));
                decoded = Some(missing_texture());
            } else {
                // A file this decoder cannot read: drawn untextured.
                eprintln!("texture: {} did not decode", undecoded.join(", "));
            }
        }
        let id = decoded.map(|image| {
            let id = self.texture_count;
            self.texture_count += 1;
            let (w, h) = (image.width as u32, image.height as u32);
            self.texture_sizes.insert(id, (w, h));
            self.new_textures.push((
                id,
                TextureData {
                    width: w,
                    height: h,
                    levels: {
                        let mut all = mip_levels(w, h, image.pixels);
                        all.truncate(levels.unwrap_or(usize::MAX).max(1));
                        all
                    },
                },
            ));
            id
        });
        self.textures.insert(key, id);
        id
    }

    /// A loaded texture's width over its height.
    pub fn texture_aspect(&self, id: u32) -> Option<f32> {
        self.texture_sizes
            .get(&id)
            .filter(|(_, h)| *h > 0)
            .map(|&(w, h)| w as f32 / h as f32)
    }
}
