//! The values callers hand the renderer each frame: boxes, the shroud,
//! decals and streaks, object lights, and the per-game texture table
//! ([`GameTextures`]) that keeps one game's texture numbers from reaching
//! the next game's draws.

use super::*;

/// One object's box: centre, half extents, angle about z, colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxInstance {
    pub center: [f32; 3],
    pub half: [f32; 3],
    pub angle: f32,
    pub colour: [f32; 3],
}

/// A player's view of the partition cells (`W3DShroud`): each cell's
/// level, `ClearAlpha` where it sees, `FogAlpha` where it has seen and
/// `ShroudAlpha` where it never has. Cell `(x, y)` is at `y * width + x`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shroud {
    pub width: u32,
    pub height: u32,
    pub cell_size: f32,
    pub levels: Vec<u8>,
}

/// How a decal blends: `SHADOW_DECAL`'s multiplicative shader,
/// `SHADOW_ALPHA_DECAL`'s alpha and `SHADOW_ADDITIVE_DECAL`'s additive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum DecalBlend {
    /// Alpha-blended with the terrain, under the shadows: scorch marks and
    /// tracks.
    Ground,
    Multiply,
    Alpha,
    Additive,
}

/// A game's textures on the GPU by the number its model library gave each
/// (`ModelLibrary::texture`), and the bind groups made for sprites' and
/// decals' (`None`: untextured). Each game's library numbers its textures
/// from 0 again, so a number names another picture from one game to the
/// next: a group holds the texture it was made for and goes when its
/// number gets another ([`Self::set`]), and a new game starts the table
/// afresh ([`Self::clear`]).
#[derive(Debug)]
pub struct GameTextures<V, G> {
    pub(super) views: Vec<Option<V>>,
    /// By texture and whether it samples only its top level (a
    /// projected decal's, [`Decal::top_mip`]).
    pub(super) groups: std::collections::HashMap<(Option<u32>, bool), G>,
}

impl<V, G> Default for GameTextures<V, G> {
    fn default() -> Self {
        Self {
            views: Vec::new(),
            groups: std::collections::HashMap::new(),
        }
    }
}

impl<V, G> GameTextures<V, G> {
    /// Texture `id`, if it has arrived.
    pub fn view(&self, id: u32) -> Option<&V> {
        self.views.get(id as usize).and_then(Option::as_ref)
    }

    /// Texture `id` is `view` from now on; a group made for the texture it
    /// replaces is made again when next drawn.
    pub fn set(&mut self, id: u32, view: V) {
        self.groups.remove(&(Some(id), false));
        self.groups.remove(&(Some(id), true));
        let id = id as usize;
        if self.views.len() <= id {
            self.views.resize_with(id + 1, || None);
        }
        self.views[id] = Some(view);
    }

    /// The group for `texture` sampled with all its levels or (`top_mip`)
    /// its top one alone, made by `make` from its view (`None`:
    /// untextured) the first time; none for a texture still on its way.
    pub fn group(
        &mut self,
        texture: Option<u32>,
        top_mip: bool,
        make: impl FnOnce(Option<&V>) -> G,
    ) -> Option<&G> {
        let key = (texture, top_mip);
        if !self.groups.contains_key(&key) {
            let view = texture.and_then(|t| self.view(t));
            if texture.is_some() && view.is_none() {
                return None;
            }
            let group = make(view);
            self.groups.insert(key, group);
        }
        self.groups.get(&key)
    }

    /// The group made for `texture` and `top_mip`, if any.
    pub fn made(&self, texture: Option<u32>, top_mip: bool) -> Option<&G> {
        self.groups.get(&(texture, top_mip))
    }

    /// Forgets every texture and group: the next game's arrive afresh.
    pub fn clear(&mut self) {
        self.views.clear();
        self.groups.clear();
    }
}

/// One corner of a decal's triangles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DecalVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub colour: [f32; 4],
}

/// Triangles laid on the ground (a decal shadow), three corners each.
#[derive(Debug, Clone, PartialEq)]
pub struct Decal {
    pub texture: Option<u32>,
    pub blend: DecalBlend,
    /// Sampled from its texture's top level alone: a
    /// `W3DProjectedShadowManager` decal (an object's or tree's decal
    /// shadow, a radius cursor), whose texture `Set_Mip_Mapping(
    /// FILTER_TYPE_NONE)` leaves without mip mapping. The coarser levels of
    /// `shadow.dds` have grey edges, so sampling them darkens a far
    /// shadow's whole square.
    pub top_mip: bool,
    pub vertices: Vec<DecalVertex>,
}

/// A batch of decal triangles: the pipeline (by blend), texture, whether
/// it samples the top level alone, and the vertices.
pub(super) type DecalDraw = (usize, Option<u32>, bool, std::ops::Range<u32>);

/// A line drawn as a band facing the camera (`Line3DClass`, a stream's
/// segment): from `a` to `b`, `width` wide; the texture runs along it
/// from `v[0]` to `v[1]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Streak {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub width: f32,
    pub colour: [f32; 4],
    pub texture: Option<u32>,
    pub blend: DecalBlend,
    pub v: [f32; 2],
}

/// The lights a map shines on its objects: ambient, then each light's
/// direction towards it and diffuse colour.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ObjectLights {
    pub ambient: [f32; 3],
    pub lights: [([f32; 3], [f32; 3]); 3],
    /// `W3DShadowManager`'s shadow colour (the map's, else `0x7fa0a0a0`):
    /// what a volume shadow multiplies the ground by.
    pub shadow: [f32; 3],
    /// `InfantryLight<time>Scale` at the map's time of day:
    /// `RTS3DScene::updateFixedLightEnvironments` lights infantry with
    /// each light's diffuse times it, capped at 1 (`m_infantryLight`).
    pub infantry_scale: f32,
}

impl Default for ObjectLights {
    fn default() -> Self {
        let s = unit([0.45, -0.35, 0.82]);
        Self {
            ambient: [0.35; 3],
            lights: [
                (s, [0.7; 3]),
                ([0.0, 0.0, 1.0], [0.0; 3]),
                ([0.0, 0.0, 1.0], [0.0; 3]),
            ],
            shadow: [160.0 / 255.0; 3],
            infantry_scale: 1.5,
        }
    }
}

/// A hook for `play`'s HUD (crates/viewer/src/hud.rs): encoded after the
/// scene into each frame's target (the window's and a screenshot's).
pub trait Overlay {
    fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView);
}
