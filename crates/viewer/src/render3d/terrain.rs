//! The map's ground: terrain and water buffers ([`MapBuffers`]), the
//! cloud and noise textures, the shroud texture, standing water and its
//! sparkles, and the roads.

use super::*;

/// What the GPU holds for one map.
pub(super) struct MapBuffers {
    pub(super) terrain_vertices: wgpu::Buffer,
    pub(super) terrain_indices: wgpu::Buffer,
    pub(super) terrain_index_count: u32,
    pub(super) water_vertices: wgpu::Buffer,
    pub(super) water_vertex_count: u32,
    pub(super) bind_group: wgpu::BindGroup,
    pub(super) atlas: wgpu::TextureView,
    pub(super) atlas_size: [f32; 2],
    pub(super) cloud: wgpu::TextureView,
    pub(super) light_map: wgpu::TextureView,
    /// `renderExtraBlendTiles`' triangles and the atlas bound as their
    /// texture.
    pub(super) extra_blend: Option<(wgpu::Buffer, u32)>,
    pub(super) extra_blend_group: wgpu::BindGroup,
}

impl Renderer {
    /// Hands the GPU the map's terrain, atlas and water triangles.
    pub fn set_map(&mut self, mesh: &Mesh, atlas: &Atlas, water: &[[f32; 3]]) {
        self.standing_water = None;
        self.water_group = None;
        self.water_track_decals.clear();
        let mut vertex_bytes = Vec::with_capacity(mesh.vertices.len() * VERTEX_BYTES);
        for v in &mesh.vertices {
            v.write(&mut vertex_bytes);
        }
        let index_bytes: Vec<u8> = mesh.indices.iter().flat_map(|i| i.to_le_bytes()).collect();
        let water_bytes: Vec<u8> = water
            .iter()
            .flatten()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let (width, height, _) = atlas.levels[0];
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("atlas"),
            size: wgpu::Extent3d {
                width: width as u32,
                height: height as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: atlas.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, (w, h, pixels)) in atlas.levels.iter().enumerate() {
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
                    bytes_per_row: Some(*w as u32 * 4),
                    rows_per_image: Some(*h as u32),
                },
                wgpu::Extent3d {
                    width: *w as u32,
                    height: *h as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let cloud = self.noise_texture("cloud", atlas.cloud.as_ref());
        let light_map = self.noise_texture("light map", atlas.light_map.as_ref());
        let bind_group = self.map_group(&view, &cloud, &light_map);
        let mut extra_bytes =
            Vec::with_capacity(mesh.extra_blend.len() * DECAL_VERTEX_BYTES as usize);
        for v in &mesh.extra_blend {
            for f in v.position.iter().chain(&v.uv).chain(&v.colour) {
                extra_bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        let extra_blend = (!extra_bytes.is_empty()).then(|| {
            (
                self.buffer(
                    "extra blend tiles",
                    &extra_bytes,
                    wgpu::BufferUsages::VERTEX,
                ),
                mesh.extra_blend.len() as u32,
            )
        });
        let extra_blend_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("extra blend tiles"),
            layout: &self.sprite_texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        self.map = Some(MapBuffers {
            terrain_vertices: self.buffer("terrain", &vertex_bytes, wgpu::BufferUsages::VERTEX),
            terrain_indices: self.buffer(
                "terrain indices",
                &index_bytes,
                wgpu::BufferUsages::INDEX,
            ),
            terrain_index_count: mesh.indices.len() as u32,
            water_vertices: self.buffer("water", &water_bytes, wgpu::BufferUsages::VERTEX),
            water_vertex_count: water.len() as u32,
            bind_group,
            atlas: view,
            atlas_size: [width as f32, height as f32],
            cloud,
            light_map,
            extra_blend,
            extra_blend_group,
        });
        let _ = NO_TILE;
    }

    /// A cloud or light map texture with its levels, or one white texel.
    pub(super) fn noise_texture(
        &self,
        label: &str,
        noise: Option<&NoiseTexture>,
    ) -> wgpu::TextureView {
        let Some(noise) = noise.filter(|n| !n.levels.is_empty()) else {
            return single_texel(&self.device, &self.queue, [255; 4]);
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: noise.width as u32,
                height: noise.height as u32,
                depth_or_array_layers: 1,
            },
            mip_level_count: noise.levels.len() as u32,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, pixels) in noise.levels.iter().enumerate() {
            let (w, h) = (
                (noise.width >> level).max(1),
                (noise.height >> level).max(1),
            );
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
                    bytes_per_row: Some(w as u32 * 4),
                    rows_per_image: Some(h as u32),
                },
                wgpu::Extent3d {
                    width: w as u32,
                    height: h as u32,
                    depth_or_array_layers: 1,
                },
            );
        }
        texture.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// The terrain's bind group: globals, atlas, shroud, cloud and light
    /// map.
    pub(super) fn map_group(
        &self,
        atlas: &wgpu::TextureView,
        cloud: &wgpu::TextureView,
        light_map: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(atlas),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.shroud_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(&self.shroud_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(cloud),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::Sampler(&self.cloud_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 7,
                    resource: wgpu::BindingResource::TextureView(light_map),
                },
                wgpu::BindGroupEntry {
                    binding: 8,
                    resource: wgpu::BindingResource::Sampler(&self.light_map_sampler),
                },
            ],
        })
    }

    /// The shroud the next draws darken by, or none.
    pub fn set_shroud(&mut self, shroud: Option<&Shroud>) {
        let started = Instant::now();
        self.set_shroud_inner(shroud);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    pub(super) fn set_shroud_inner(&mut self, shroud: Option<&Shroud>) {
        let Some(shroud) = shroud else {
            self.shroud_params[2] = 0.0;
            return;
        };
        let size = wgpu::Extent3d {
            width: shroud.width.max(1),
            height: shroud.height.max(1),
            depth_or_array_layers: 1,
        };
        let fits = self
            .shroud_texture
            .as_ref()
            .is_some_and(|t| t.size() == size);
        if !fits {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("shroud"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.shroud_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.shroud_texture = Some(texture);
            if let Some(map) = &self.map {
                let group = self.map_group(&map.atlas, &map.cloud, &map.light_map);
                if let Some(map) = &mut self.map {
                    map.bind_group = group;
                }
            }
            self.model_globals_group = model_globals_group(
                &self.device,
                &self.model_globals_layout,
                &self.model_globals,
                &self.bones,
                (&self.shroud_view, &self.shroud_sampler),
            );
            self.sprite_globals_group = sprite_globals_group(
                &self.device,
                &self.sprite_globals_layout,
                &self.sprite_globals,
                (&self.shroud_view, &self.shroud_sampler),
            );
        }
        if shroud.levels.len() as u64 >= u64::from(size.width) * u64::from(size.height) {
            if let Some(texture) = &self.shroud_texture {
                self.queue.write_texture(
                    texture.as_image_copy(),
                    &shroud.levels,
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size.width),
                        rows_per_image: Some(size.height),
                    },
                    size,
                );
            }
        }
        self.shroud_params = [
            1.0 / (shroud.cell_size * size.width as f32),
            1.0 / (shroud.cell_size * size.height as f32),
            1.0,
            0.0,
        ];
    }

    /// Draws the water triangles textured as `vertices` say, with
    /// `texture`, in place of the plain water; their alphas clamp per
    /// pixel to [0, `alpha_limit`].
    pub fn set_water(&mut self, vertices: &[DecalVertex], texture: Option<u32>, alpha_limit: f32) {
        self.water_alpha_limit = alpha_limit;
        let mut bytes = Vec::with_capacity(vertices.len() * DECAL_VERTEX_BYTES as usize);
        for v in vertices {
            for f in v.pos.iter().chain(&v.uv).chain(&v.colour) {
                bytes.extend_from_slice(&f.to_le_bytes());
            }
        }
        self.water_group = None;
        self.standing_water = (!vertices.is_empty()).then(|| {
            (
                self.buffer("standing water", &bytes, wgpu::BufferUsages::VERTEX),
                vertices.len() as u32,
                texture,
            )
        });
    }

    /// The standing water's sparkle (`WaterSurfaceBubbles`) and noise
    /// (`Noise0000`) textures, for `m_trapezoidWaterPixelShader`; without
    /// both the water draws as the fixed-function path does.
    pub fn set_water_sparkles(&mut self, textures: Option<[u32; 2]>) {
        self.water_sparkles = textures;
        self.sparkle_groups = None;
    }

    /// `WaterRenderObjClass::update`'s step of the ripple, once a frame.
    pub fn step_water(&mut self) {
        self.river_origin += 0.002;
    }

    /// The ripple as `update` leaves it after `frame` drawn frames, one a
    /// logic frame (retail's 30 drawn frames a second), for a view that
    /// shows only some frames.
    pub fn set_water_frame(&mut self, frame: u32) {
        let mut origin = 0.0f32;
        for _ in 0..frame {
            origin += 0.002;
        }
        self.river_origin = origin;
    }

    /// The map's roads, one decal a road type in drawing order; their
    /// textures must already be added.
    pub fn set_roads(&mut self, roads: &[Decal]) {
        let mut bytes = Vec::new();
        let mut draws = Vec::new();
        let mut count = 0u32;
        for road in roads {
            let view = road.texture.and_then(|t| self.textures.view(t));
            let Some(view) = view else {
                continue;
            };
            let start = count;
            for v in &road.vertices {
                for f in v.pos.iter().chain(&v.uv).chain(&v.colour) {
                    bytes.extend_from_slice(&f.to_le_bytes());
                }
            }
            count += road.vertices.len() as u32;
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("road texture"),
                layout: &self.sprite_texture_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.road_sampler),
                    },
                ],
            });
            draws.push((group, start..count));
        }
        self.road_draws = draws;
        self.road_buffer = (!bytes.is_empty()).then(|| {
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("roads"),
                size: bytes.len() as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.queue.write_buffer(&buffer, 0, &bytes);
            buffer
        });
    }

    /// The roads, after the terrain and before what lies on it.
    pub(super) fn draw_roads(&self, pass: &mut wgpu::RenderPass<'_>, map_group: &wgpu::BindGroup) {
        let Some(buffer) = &self.road_buffer else {
            return;
        };
        pass.set_pipeline(&self.road_pipeline);
        pass.set_bind_group(0, map_group, &[]);
        pass.set_vertex_buffer(0, buffer.slice(..));
        for (group, range) in &self.road_draws {
            pass.set_bind_group(1, group, &[]);
            pass.draw(range.clone(), 0..1);
        }
    }
}

/// TerrainShader's cloud offsets after `frame` logic frames: (-0.02, -0.03)
/// a second, wrapped into (-1, 1) as `updateNoise1` keeps them.
pub(super) fn cloud_offset(frame: u32) -> [f32; 2] {
    let seconds = f64::from(frame) / 30.0;
    [-0.02f64, 1.5 * -0.02].map(|per_second| ((per_second * seconds) % 1.0) as f32)
}
