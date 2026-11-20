//! [`ImageLoader`]: the game's mapped images (`ImageCollection::load(512)`)
//! and the UI textures they cut from, loaded as the bar and the shell need
//! them, plus the secret unit's built-in cameos.

use super::*;

/// The built-in mapped images of the secret unit's cameos.
pub const KAIJU_IMAGES: &[u8] = b"Data\\INI\\IDTectImages.ini";

/// The game's mapped images (`ImageCollection::load(512)`) and the UI
/// textures they cut from, loaded as the bar needs them.
pub struct ImageLoader {
    pub(super) data: oxide_hour_data::GameData,
    pub(super) textures: HashMap<Vec<u8>, Option<u32>>,
    pub(super) next: u32,
    /// Textures loaded since the window last took them.
    pub new_textures: Vec<(u32, HudTexture)>,
}

impl ImageLoader {
    pub fn new(fs: &mut FileSystem) -> Self {
        let mut data = oxide_hour_data::GameData::default();
        for dir in [
            &b"Data\\INI\\MappedImages\\TextureSize_512"[..],
            b"Data\\INI\\MappedImages\\HandCreated",
        ] {
            for name in ini_directory_files(fs, dir).unwrap_or_default() {
                let mut bytes = Vec::new();
                if matches!(fs.copy(&name, &mut bytes), Ok(Some(_))) {
                    let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
                }
            }
        }
        // Not in retail: the secret unit's cameos, built into the program
        // (`oxide_hour_formats::vfs::BUILTIN`). Their names are the port's
        // own, so they replace no game image.
        let mut bytes = Vec::new();
        if matches!(fs.copy(KAIJU_IMAGES, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
        Self {
            data,
            textures: HashMap::new(),
            // Texture 1 is the radar's.
            next: 2,
            new_textures: Vec::new(),
        }
    }

    /// Its texture ids from `first` on, for a loader beside a game's (the
    /// shell's), whose textures the HUD keeps beside the game's.
    pub fn numbered_from(mut self, first: u32) -> Self {
        self.next = first;
        self
    }

    pub fn find(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<ImageRef> {
        if name.is_empty() {
            return None;
        }
        let image = self
            .data
            .images
            .find(&mut self.data.name_keys, name)?
            .clone();
        let texture = self.texture(fs, &image.filename)?;
        Some(ImageRef {
            texture,
            lo: image.uv_coords.0,
            hi: image.uv_coords.1,
        })
    }

    /// `Anim2DCollection::init`: the `Animation` templates of
    /// `Data\INI\Animation2D` (the file, then its directory), each frame
    /// as its image and size.
    pub fn animations(&mut self, fs: &mut FileSystem) -> Vec<crate::anim2d::Template> {
        let mut names = vec![b"Data\\INI\\Animation2D.ini".to_vec()];
        names.extend(ini_directory_files(fs, b"Data\\INI\\Animation2D").unwrap_or_default());
        for name in names {
            let mut bytes = Vec::new();
            if matches!(fs.copy(&name, &mut bytes), Ok(Some(_))) {
                let _ = self.data.load_ini(&bytes, LoadType::Overwrite, None);
            }
        }
        let templates = self.data.animations.clone();
        templates
            .into_iter()
            .map(|t| crate::anim2d::Template {
                name: String::from_utf8_lossy(&t.name).into_owned(),
                frames: t
                    .images
                    .iter()
                    .map(|key| {
                        let image = self.data.images.images.get(key.as_ref()?)?.clone();
                        let texture = self.texture(fs, &image.filename)?;
                        Some(crate::icons::Icon {
                            image: ImageRef {
                                texture,
                                lo: image.uv_coords.0,
                                hi: image.uv_coords.1,
                            },
                            size: [image.image_size.x as f32, image.image_size.y as f32],
                        })
                    })
                    .collect(),
                delay: u32::from(t.frames_between_updates),
                mode: t.anim_mode,
                random_start: t.randomize_start_frame,
            })
            .collect()
    }

    /// An image and its size in pixels (`getImageWidth`, `getImageHeight`).
    pub fn find_sized(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<(ImageRef, [f32; 2])> {
        let size = self
            .data
            .images
            .find(&mut self.data.name_keys, name)?
            .image_size;
        let image = self.find(fs, name)?;
        Some((image, [size.x as f32, size.y as f32]))
    }

    /// A UI texture from the English `Data\English\Art\Textures\` (where the
    /// localised UI textures are), else `Art\Textures\`, its `.dds` tried
    /// before its `.tga`.
    pub(super) fn texture(&mut self, fs: &mut FileSystem, file: &[u8]) -> Option<u32> {
        let key = file.to_ascii_lowercase();
        if let Some(id) = self.textures.get(&key) {
            return *id;
        }
        let stem = match file.iter().rposition(|&b| b == b'.') {
            Some(dot) => &file[..dot],
            None => file,
        };
        let mut decoded = None;
        'found: for dir in [&b"Data\\English\\Art\\Textures\\"[..], b"Art\\Textures\\"] {
            for ext in [&b".dds"[..], b".tga"] {
                let mut path = dir.to_vec();
                path.extend_from_slice(stem);
                path.extend_from_slice(ext);
                let mut bytes = Vec::new();
                if matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
                    if let Ok(image) = texture::decode(&bytes) {
                        decoded = Some(image.into_top_down());
                        break 'found;
                    }
                }
            }
        }
        let id = decoded.map(|image| {
            let id = self.next;
            self.next += 1;
            self.new_textures.push((
                id,
                HudTexture {
                    width: image.width as u32,
                    height: image.height as u32,
                    rgba: image.pixels,
                },
            ));
            id
        });
        self.textures.insert(key, id);
        id
    }
}
