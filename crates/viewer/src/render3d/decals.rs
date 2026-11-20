//! Everything drawn as textured quads: particles (sprites), ground decals
//! and streaks, water tracks, ribbons, and the volume shadows' triangles.
//! Decals are sorted and batched by texture and blend in
//! [`Renderer::upload_decals`].

use super::*;

impl Renderer {
    pub(super) fn sprite_count(&self) -> usize {
        self.sprite_draws.iter().map(|(_, _, r)| r.len()).sum()
    }

    /// The camera's right and up directions, which particles face.
    pub fn set_camera_axes(&mut self, right: [f32; 3], up: [f32; 3]) {
        self.axes = (right, up);
    }

    /// The particles for the next draws, grouped by blend and texture.
    pub fn set_sprites(&mut self, sprites: &[Sprite]) {
        let started = Instant::now();
        self.set_sprites_inner(sprites);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    pub(super) fn set_sprites_inner(&mut self, sprites: &[Sprite]) {
        let pipeline = |s: &Sprite| match s.shader {
            ParticleShader::AlphaTest => 0,
            ParticleShader::Alpha => 1,
            ParticleShader::Multiply => 2,
            _ => 3,
        };
        let mut order: Vec<&Sprite> = sprites
            .iter()
            .filter(|s| s.shader != ParticleShader::Invalid)
            .collect();
        // Alpha-tested particles draw at once; every other blend goes
        // through `SortingRendererClass`, which draws the translucent
        // polygons of all systems together, farthest first, whatever their
        // shader (`Flush_Sorting_Pool` sorts by view-space depth). So
        // smoke drawn nearer than an explosion dims it.
        let (right, up) = self.axes;
        let forward = [
            up[1] * right[2] - up[2] * right[1],
            up[2] * right[0] - up[0] * right[2],
            up[0] * right[1] - up[1] * right[0],
        ];
        let depth =
            |s: &Sprite| s.pos[0] * forward[0] + s.pos[1] * forward[1] + s.pos[2] * forward[2];
        order.sort_by(|a, b| {
            let (pa, pb) = (pipeline(a) == 0, pipeline(b) == 0);
            pb.cmp(&pa).then_with(|| {
                if pa {
                    a.texture.cmp(&b.texture)
                } else {
                    depth(b).total_cmp(&depth(a))
                }
            })
        });
        let needed = order.len() as u64;
        if needed > self.sprite_capacity {
            self.sprite_capacity = needed.next_power_of_two();
            self.sprites = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sprites"),
                size: self.sprite_capacity * SPRITE_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let mut bytes = Vec::with_capacity(order.len() * SPRITE_BYTES as usize);
        self.sprite_draws.clear();
        for (n, s) in order.iter().enumerate() {
            let ground = if s.ground_aligned { 1.0 } else { 0.0 };
            for v in s
                .pos
                .iter()
                .chain(std::iter::once(&s.size))
                .chain(&s.colour)
                .chain([&s.angle, &ground])
                .chain(&s.uv)
            {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            let n = n as u32;
            let key = (pipeline(s), s.texture);
            match self.sprite_draws.last_mut() {
                Some((p, t, range)) if (*p, *t) == key => range.end = n + 1,
                _ => self.sprite_draws.push((key.0, key.1, n..n + 1)),
            }
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.sprites, 0, &bytes);
        }
        for &(_, texture, _) in &self.sprite_draws {
            let (device, layout) = (&self.device, &self.sprite_texture_layout);
            let (white, sampler) = (&self.white, &self.sprite_sampler);
            // A texture still on its way waits for a later frame.
            self.textures.group(texture, false, |view| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("sprite texture"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view.unwrap_or(white)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            });
        }
    }

    /// The decals on the ground and the streaks for the next draws.
    pub fn set_decals(&mut self, ground: &[Decal], streaks: &[Streak]) {
        let started = Instant::now();
        self.set_decals_inner(ground, streaks);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    pub(super) fn set_decals_inner(&mut self, ground: &[Decal], streaks: &[Streak]) {
        self.ground_decals = ground.to_vec();
        self.streaks = streaks.to_vec();
    }

    /// The shoreline waves' quads for the next draws
    /// ([`crate::water_tracks`]).
    pub fn set_water_tracks(&mut self, tracks: &[Decal]) {
        self.water_track_decals = tracks.to_vec();
    }

    /// The streak particle systems for the next draws
    /// ([`crate::streak_line`]).
    pub fn set_ribbons(&mut self, ribbons: &[crate::streak_line::Ribbon]) {
        self.ribbons = ribbons.to_vec();
    }

    pub fn set_shadows(&mut self, triangles: &[[f32; 3]]) {
        let started = Instant::now();
        self.set_shadows_inner(triangles);
        if let Some(stats) = &mut self.stats {
            stats.pending_uploads += started.elapsed();
        }
    }

    pub(super) fn set_shadows_inner(&mut self, triangles: &[[f32; 3]]) {
        let needed = triangles.len() as u64;
        if needed > self.volume_capacity {
            self.volume_capacity = needed.next_power_of_two();
            self.volumes = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("shadow volumes"),
                size: self.volume_capacity * 12,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let bytes: Vec<u8> = triangles
            .iter()
            .flatten()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.volumes, 0, &bytes);
        }
        self.volume_count = triangles.len() as u32;
    }

    /// The decals' and streaks' triangles for this camera, batched by
    /// blend and texture, and the textures' bind groups.
    pub(super) fn upload_decals(&mut self, eye: [f32; 3]) {
        let index = |b: DecalBlend| match b {
            DecalBlend::Multiply => 0,
            DecalBlend::Ground | DecalBlend::Alpha => 1,
            DecalBlend::Additive => 2,
        };
        let (right, up) = self.axes;
        // Towards the camera.
        let toward = unit(cross(right, up));
        let mut streak_decals = Vec::with_capacity(self.streaks.len());
        for s in &self.streaks {
            let along = sub(s.b, s.a);
            let side = cross(along, toward);
            let l = dot(side, side).sqrt();
            if l < 1e-4 {
                continue;
            }
            let h = side.map(|c| c / l * s.width / 2.0);
            let corner = |p: [f32; 3], sign: f32, v: f32| DecalVertex {
                pos: [p[0] + h[0] * sign, p[1] + h[1] * sign, p[2] + h[2] * sign],
                // `TILED_TEXTURE_MAP`: u along the line.
                uv: [v, if sign > 0.0 { 1.0 } else { 0.0 }],
                colour: s.colour,
            };
            let (a0, a1) = (corner(s.a, -1.0, s.v[0]), corner(s.a, 1.0, s.v[0]));
            let (b0, b1) = (corner(s.b, -1.0, s.v[1]), corner(s.b, 1.0, s.v[1]));
            streak_decals.push(Decal {
                texture: s.texture,
                blend: s.blend,
                top_mip: false,
                vertices: vec![a0, a1, b1, a0, b1, b0],
            });
        }
        for r in &self.ribbons {
            let vertices = crate::streak_line::triangles(r, eye);
            if !vertices.is_empty() {
                streak_decals.push(Decal {
                    texture: r.texture,
                    blend: r.blend,
                    top_mip: false,
                    vertices,
                });
            }
        }
        let mut bytes = Vec::new();
        let mut count = 0u32;
        let mut batch = |decals: &[Decal], draws: &mut Vec<DecalDraw>| {
            let mut order: Vec<&Decal> = decals.iter().collect();
            order.sort_by_key(|d| (d.blend, d.texture, d.top_mip));
            draws.clear();
            for d in order {
                let start = count;
                for v in &d.vertices {
                    for f in v.pos.iter().chain(&v.uv).chain(&v.colour) {
                        bytes.extend_from_slice(&f.to_le_bytes());
                    }
                }
                count += d.vertices.len() as u32;
                let key = (index(d.blend), d.texture, d.top_mip);
                match draws.last_mut() {
                    Some((p, t, top, range)) if (*p, *t, *top) == key && range.end == start => {
                        range.end = count;
                    }
                    _ => draws.push((key.0, key.1, key.2, start..count)),
                }
            }
        };
        let mut ground = std::mem::take(&mut self.decal_draws);
        let mut late = std::mem::take(&mut self.late_decal_draws);
        batch(&self.ground_decals, &mut ground);
        batch(&streak_decals, &mut late);
        let mut waves = std::mem::take(&mut self.water_track_draws);
        batch(&self.water_track_decals, &mut waves);
        self.decal_draws = ground;
        self.late_decal_draws = late;
        self.water_track_draws = waves;
        let needed = u64::from(count);
        if needed > self.decal_capacity {
            self.decal_capacity = needed.next_power_of_two();
            self.decal_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("decals"),
                size: self.decal_capacity * DECAL_VERTEX_BYTES,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.decal_buffer, 0, &bytes);
        }
        let textures: Vec<(Option<u32>, bool)> = self
            .decal_draws
            .iter()
            .chain(&self.late_decal_draws)
            .chain(&self.water_track_draws)
            .map(|d| (d.1, d.2))
            .collect();
        for (texture, top_mip) in textures {
            let (device, layout) = (&self.device, &self.sprite_texture_layout);
            let white = &self.white;
            let sampler = if top_mip {
                &self.top_mip_sampler
            } else {
                &self.sprite_sampler
            };
            // A texture still on its way waits for a later frame.
            self.textures.group(texture, top_mip, |view| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("decal texture"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view.unwrap_or(white)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                })
            });
        }
        if let (None, Some((_, _, Some(t)))) = (&self.water_group, &self.standing_water) {
            if let Some(view) = self.textures.view(*t) {
                self.water_group =
                    Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("water texture"),
                        layout: &self.sprite_texture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.water_sampler),
                            },
                        ],
                    }));
            }
        }
        if let (None, Some(textures)) = (&self.sparkle_groups, self.water_sparkles) {
            let views = textures.map(|t| self.textures.view(t));
            if let [Some(sparkles), Some(noise)] = views {
                let group = |label: &str, view: &wgpu::TextureView| {
                    self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(label),
                        layout: &self.sprite_texture_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.water_sampler),
                            },
                        ],
                    })
                };
                self.sparkle_groups = Some([
                    group("water sparkles", sparkles),
                    group("water noise", noise),
                ]);
            }
        }
    }

    pub(super) fn draw_decals(&self, pass: &mut wgpu::RenderPass<'_>, draws: &[DecalDraw]) {
        if draws.is_empty() {
            return;
        }
        pass.set_bind_group(0, &self.sprite_globals_group, &[]);
        pass.set_vertex_buffer(0, self.decal_buffer.slice(..));
        for (pipeline, texture, top_mip, range) in draws {
            let Some(group) = self.textures.made(*texture, *top_mip) else {
                continue;
            };
            pass.set_pipeline(&self.decal_pipelines[*pipeline]);
            pass.set_bind_group(1, group, &[]);
            pass.draw(range.clone(), 0..1);
        }
    }

    /// The volume shadows (`renderShadows`): the volumes counted into the
    /// stencil, then the shadow colour multiplied in where they left it.
    pub(super) fn draw_shadows(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.volume_count == 0 {
            return;
        }
        pass.set_bind_group(0, &self.model_globals_group, &[]);
        pass.set_vertex_buffer(0, self.volumes.slice(..));
        for pipeline in &self.volume_pipelines {
            pass.set_pipeline(pipeline);
            pass.draw(0..self.volume_count, 0..1);
        }
        pass.set_pipeline(&self.fill_pipeline);
        pass.set_stencil_reference(1);
        pass.draw(0..3, 0..1);
    }
}
