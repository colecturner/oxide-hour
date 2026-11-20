//! W3D models on the GPU: their parts ([`GpuPart`]), textures and
//! samplers, per-frame instances and bone palettes, and the opaque,
//! translucent and heat-vision draws. Placeholder boxes share the
//! instance path.

use super::*;

pub(super) struct GpuPart {
    /// Its `PartParams`, whose texture matrices a scrolling part
    /// rewrites each draw.
    pub(super) params: wgpu::Buffer,
    pub(super) scroll: [Option<StageMapper>; 2],
    pub(super) vertices: wgpu::Buffer,
    pub(super) indices: wgpu::Buffer,
    pub(super) index_count: u32,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) blend: Blend,
    /// Of its mesh's first material pass.
    pub(super) first_pass: bool,
    /// Drawn without backface culling (`W3D_MESH_FLAG_TWO_SIDED`).
    pub(super) two_sided: bool,
}

impl Renderer {
    /// The objects' boxes for the next draws.
    pub fn set_boxes(&mut self, boxes: &[BoxInstance]) {
        self.set_boxes_with_top(boxes, &[]);
    }

    /// The objects' boxes for the next draws, and boxes drawn after the
    /// scene with additive colour and no depth test (the waypoint and
    /// rally lines, `W3DWaypointBuffer`'s).
    pub fn set_boxes_with_top(&mut self, boxes: &[BoxInstance], top: &[BoxInstance]) {
        let started = Instant::now();
        let all: Vec<BoxInstance>;
        let boxes = if top.is_empty() {
            boxes
        } else {
            all = boxes.iter().chain(top).copied().collect();
            &all
        };
        self.set_boxes_inner(boxes);
        self.top_start = self.instance_count - top.len() as u32;
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    pub(super) fn set_boxes_inner(&mut self, boxes: &[BoxInstance]) {
        let needed = boxes.len() as u64;
        if needed > self.instance_capacity {
            self.instance_capacity = needed.next_power_of_two();
            self.instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances"),
                size: self.instance_capacity * INSTANCE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let mut bytes = Vec::with_capacity(boxes.len() * INSTANCE_BYTES as usize);
        for b in boxes {
            for v in b
                .center
                .iter()
                .chain(&b.half)
                .chain(std::iter::once(&b.angle))
                .chain(&b.colour)
            {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.instances, 0, &bytes);
        }
        self.instance_count = boxes.len() as u32;
    }

    pub fn set_object_lights(&mut self, lights: ObjectLights) {
        self.object_lights = lights;
    }

    /// Uploads a decoded texture and its mips.
    pub fn add_texture(&mut self, id: u32, data: &TextureData) {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("model texture"),
            size: wgpu::Extent3d {
                width: data.width,
                height: data.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: data.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let (mut w, mut h) = (data.width, data.height);
        for (level, pixels) in data.levels.iter().enumerate() {
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                pixels,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        self.set_texture_view(
            id,
            texture.create_view(&wgpu::TextureViewDescriptor::default()),
        );
    }

    /// The texture at `id` is `view` from now on. A bind group made for
    /// the texture that held `id` before (an earlier game's: each game's
    /// model library numbers its textures from 0 again) is dropped, so a
    /// sprite, decal or the standing water never samples the old one.
    pub(super) fn set_texture_view(&mut self, id: u32, view: wgpu::TextureView) {
        if self
            .standing_water
            .as_ref()
            .is_some_and(|(_, _, t)| *t == Some(id))
        {
            self.water_group = None;
        }
        self.textures.set(id, view);
    }

    /// Forgets the textures and models a game uploaded: the next game's
    /// library numbers its own from 0, and until they arrive nothing may
    /// draw with the last game's under the same numbers.
    pub fn forget_game_assets(&mut self) {
        self.textures.clear();
        self.models.clear();
        self.scrolling.clear();
        self.water_group = None;
        self.sparkle_groups = None;
        self.water_sparkles = None;
    }

    /// The models' sampler for a texture's filter: repeating unless a
    /// texture info clamps it, and with `W3DTEXTURE_NO_LOD` only the top
    /// level (mip filter `FILTER_TYPE_NONE`).
    pub(super) fn model_sampler(&mut self, filter: TextureFilter) -> wgpu::Sampler {
        if filter == TextureFilter::default() {
            return self.model_sampler.clone();
        }
        let device = &self.device;
        self.model_samplers
            .entry(filter)
            .or_insert_with(|| {
                let mode = |clamp| {
                    if clamp {
                        wgpu::AddressMode::ClampToEdge
                    } else {
                        wgpu::AddressMode::Repeat
                    }
                };
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("models (texture info)"),
                    address_mode_u: mode(filter.clamp_u),
                    address_mode_v: mode(filter.clamp_v),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    // Anisotropy needs linear filters; the top level alone
                    // is a level of detail clamped to 0.
                    mipmap_filter: wgpu::FilterMode::Linear,
                    lod_max_clamp: if filter.mips { 32.0 } else { 0.0 },
                    anisotropy_clamp: 8,
                    ..Default::default()
                })
            })
            .clone()
    }

    /// Uploads a model's parts; its textures go first.
    pub fn add_model(&mut self, id: u32, model: &Model) {
        self.scrolling.retain(|&(m, _)| m != id);
        let mut parts = Vec::with_capacity(model.parts.len());
        for part in &model.parts {
            let vertex_bytes: Vec<u8> =
                part.vertices.iter().flat_map(|v| v.to_le_bytes()).collect();
            let index_bytes: Vec<u8> = part.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let params: Vec<u8> = [
                f32::from(u8::from(part.blend == Blend::AlphaTest)),
                match part.house {
                    House::None => 0.0,
                    House::Material => 1.0,
                    House::TextureAlpha => 2.0,
                },
                mapping_code(part.mapping),
                f32::from(u8::from(part.decal)),
                part.emissive[0],
                part.emissive[1],
                part.emissive[2],
                f32::from(u8::from(part.blend == Blend::Additive)),
                part.detail.map_or(0.0, |d| f32::from(d.color)),
                part.detail.map_or(0.0, |d| f32::from(d.alpha)),
                mapping_code(part.detail_mapping),
                match part.tread {
                    Tread::None => 0.0,
                    Tread::Left => 1.0,
                    Tread::Right => 2.0,
                    Tread::Middle => 3.0,
                },
            ]
            .into_iter()
            .chain(uv_matrices(&part.scroll, 0.0))
            .flat_map(f32::to_le_bytes)
            .collect();
            debug_assert_eq!(params.len() as u64, PART_PARAMS_BYTES);
            let params = self.buffer(
                "part params",
                &params,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            );
            let [main_sampler, detail_sampler] = part.filters.map(|f| self.model_sampler(f));
            let view = part
                .texture
                .and_then(|t| self.textures.view(t))
                .unwrap_or(&self.white);
            let detail_view = part
                .detail
                .and_then(|d| self.textures.view(d.texture))
                .unwrap_or(&self.white);
            let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("model part"),
                layout: &self.part_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&main_sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(detail_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&detail_sampler),
                    },
                ],
            });
            if part.scroll.iter().any(Option::is_some) {
                self.scrolling.push((id, parts.len()));
            }
            parts.push(GpuPart {
                params: params.clone(),
                scroll: part.scroll,
                vertices: self.buffer("model vertices", &vertex_bytes, wgpu::BufferUsages::VERTEX),
                indices: self.buffer("model indices", &index_bytes, wgpu::BufferUsages::INDEX),
                index_count: part.indices.len() as u32,
                bind_group,
                blend: part.blend,
                first_pass: part.first_pass,
                two_sided: part.two_sided,
            });
        }
        let id = id as usize;
        if self.models.len() <= id {
            self.models.resize_with(id + 1, || None);
        }
        self.models[id] = Some(parts);
    }

    /// The objects drawn with models for the next draws, and the bone
    /// palette their bone bases index.
    pub fn set_models(&mut self, instances: &[ModelInstance], palette: &[Rows]) {
        let started = Instant::now();
        self.set_models_inner(instances, palette);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    /// Replaces the bone palette of the models last set, which keep their
    /// instances (the draw-rate interpolation's blended poses). Returns
    /// false, uploading nothing, when the palette no longer fits.
    pub fn set_bones(&mut self, palette: &[Rows]) -> bool {
        if palette.is_empty() || palette.len() as u64 > self.bone_capacity {
            return false;
        }
        let started = Instant::now();
        let floats = palette.as_flattened().as_flattened();
        let mut bytes = Vec::with_capacity(floats.len() * 4);
        for v in floats {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        self.queue.write_buffer(&self.bones, 0, &bytes);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
        true
    }

    pub(super) fn set_models_inner(&mut self, instances: &[ModelInstance], palette: &[Rows]) {
        let bones = palette.len().max(1) as u64;
        if bones > self.bone_capacity {
            self.bone_capacity = bones.next_power_of_two();
            self.bones = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("bones"),
                size: self.bone_capacity * BONE_BYTES,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.model_globals_group = model_globals_group(
                &self.device,
                &self.model_globals_layout,
                &self.model_globals,
                &self.bones,
                (&self.shroud_view, &self.shroud_sampler),
            );
        }
        if !palette.is_empty() {
            let floats = palette.as_flattened().as_flattened();
            let mut bytes = Vec::with_capacity(floats.len() * 4);
            for v in floats {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            self.queue.write_buffer(&self.bones, 0, &bytes);
        }
        let mut sorted: Vec<&ModelInstance> = instances
            .iter()
            .filter(|i| {
                self.models
                    .get(i.model as usize)
                    .is_some_and(Option::is_some)
            })
            .collect();
        // The translucent drawables go after the rest
        // (`RTS3DScene::flushTranslucentObjects`), then those drawn with
        // the heat vision alone; then a copy of each other one with a heat
        // vision pass.
        let class = |i: &ModelInstance| match (i.heat_only, i.opacity != 1.0) {
            (true, _) => 2,
            (false, translucent) => u8::from(translucent),
        };
        sorted.sort_by_key(|i| (class(i), i.model));
        let mut heat: Vec<&ModelInstance> = sorted
            .iter()
            .copied()
            .filter(|i| i.heat != 0.0 && !i.heat_only)
            .collect();
        heat.sort_by_key(|i| i.model);
        let base = sorted.len();
        sorted.extend(heat);
        let needed = sorted.len() as u64;
        if needed > self.model_instance_capacity {
            self.model_instance_capacity = needed.next_power_of_two();
            self.model_instances = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("model instances"),
                size: self.model_instance_capacity * MODEL_INSTANCE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let mut bytes = Vec::with_capacity(sorted.len() * MODEL_INSTANCE_BYTES as usize);
        self.model_draws.clear();
        self.translucent_draws.clear();
        self.heat_draws.clear();
        self.heat_only_draws.clear();
        for (n, i) in sorted.iter().enumerate() {
            bytes.extend_from_slice(&i.bone_base.to_le_bytes());
            for v in &i.house {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            bytes.extend_from_slice(&i.opacity.to_le_bytes());
            bytes.extend_from_slice(&i.heat.to_le_bytes());
            for v in &i.tint {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            for v in &i.treads.unwrap_or([-1.0; 3]) {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let light_scale = if i.infantry {
                self.object_lights.infantry_scale
            } else {
                0.0
            };
            bytes.extend_from_slice(&light_scale.to_le_bytes());
            let draws = if n >= base {
                &mut self.heat_draws
            } else if i.heat_only {
                &mut self.heat_only_draws
            } else if i.opacity != 1.0 {
                &mut self.translucent_draws
            } else {
                &mut self.model_draws
            };
            let n = n as u32;
            match draws.last_mut() {
                Some((model, range)) if *model == i.model => range.end = n + 1,
                _ => draws.push((i.model, n..n + 1)),
            }
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.model_instances, 0, &bytes);
        }
    }

    /// Draws the models' parts of the given blends.
    pub(super) fn draw_models(&self, pass: &mut wgpu::RenderPass<'_>, blends: &[Blend]) {
        if self.model_draws.is_empty() {
            return;
        }
        let pipeline = match blends[0] {
            Blend::Opaque | Blend::AlphaTest => 0,
            Blend::Alpha => 1,
            Blend::Additive => 2,
            Blend::Screen => 4,
            Blend::Multiply => 5,
        };
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(1, self.model_instances.slice(..));
        for (model, range) in &self.model_draws {
            let Some(Some(parts)) = self.models.get(*model as usize) else {
                continue;
            };
            for part in parts.iter().filter(|p| blends.contains(&p.blend)) {
                pass.set_pipeline(&self.model_pipelines[usize::from(part.two_sided)][pipeline]);
                pass.set_bind_group(1, &part.bind_group, &[]);
                pass.set_vertex_buffer(0, part.vertices.slice(..));
                pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..part.index_count, 0, range.clone());
            }
        }
    }

    /// `RTS3DScene::flushTranslucentObjects`: the drawables with an
    /// opacity, every part alpha blended at that opacity but the additive
    /// ones, which stay additive with their colour scaled.
    pub(super) fn draw_translucent(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.translucent_draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(1, self.model_instances.slice(..));
        for (pipeline, additive) in [(3, false), (2, true)] {
            for (model, range) in &self.translucent_draws {
                let Some(Some(parts)) = self.models.get(*model as usize) else {
                    continue;
                };
                for part in parts
                    .iter()
                    .filter(|p| (p.blend == Blend::Additive) == additive)
                {
                    pass.set_pipeline(&self.model_pipelines[usize::from(part.two_sided)][pipeline]);
                    pass.set_bind_group(1, &part.bind_group, &[]);
                    pass.set_vertex_buffer(0, part.vertices.slice(..));
                    pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..part.index_count, 0, range.clone());
                }
            }
        }
    }

    /// The heat vision passes: over each first material pass of the
    /// drawables' meshes, then the drawables drawn with it alone.
    pub(super) fn draw_heat(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.heat_draws.is_empty() && self.heat_only_draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(1, self.model_instances.slice(..));
        for (pipeline, draws) in [(6, &self.heat_draws), (7, &self.heat_only_draws)] {
            for (model, range) in draws {
                let Some(Some(parts)) = self.models.get(*model as usize) else {
                    continue;
                };
                for part in parts.iter().filter(|p| p.first_pass) {
                    pass.set_pipeline(&self.model_pipelines[usize::from(part.two_sided)][pipeline]);
                    pass.set_bind_group(1, &part.bind_group, &[]);
                    pass.set_vertex_buffer(0, part.vertices.slice(..));
                    pass.set_index_buffer(part.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..part.index_count, 0, range.clone());
                }
            }
        }
    }
}

/// A part's two texture matrices (scale, then offset) at `ms` of sync
/// time: identity for a stage with no linear offset mapper.
/// The model shader's code for a stage's coordinate source.
pub(super) fn mapping_code(mapping: Mapping) -> f32 {
    match mapping {
        Mapping::Uv => 0.0,
        Mapping::Environment => 1.0,
        Mapping::CheapEnvironment => 2.0,
        Mapping::Edge { reflect: false } => 3.0,
        Mapping::Edge { reflect: true } => 4.0,
    }
}

pub(super) fn uv_matrices(scroll: &[Option<StageMapper>; 2], ms: f64) -> [f32; 8] {
    let [a, b] = scroll.map(|s| s.map_or([1.0, 1.0, 0.0, 0.0], |s| s.at(ms)));
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}
