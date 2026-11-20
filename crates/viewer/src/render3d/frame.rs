//! One frame: [`Renderer::draw`] uploads what changed and
//! [`Renderer::encode`] records the passes in retail's draw order: the
//! terrain and roads, ground decals, opaque models and their stencil
//! shadows, the water and its tracks, translucent models, heat vision and
//! the late decals, then the screen filter and the 2D overlay (the comments
//! in `encode` name retail's calls). [`FrameStats`] times frames when
//! `OXIDE_HOUR_FRAME_STATS` is set.

use super::*;

/// `OXIDE_HOUR_FRAME_STATS=1` draws without waiting for the display's
/// refresh and prints, every few seconds, the frames drawn a second and
/// where a frame's time went on the drawing thread: the frame's uploads
/// (`set_models`, `set_sprites` and the other per-frame setters), encoding
/// the passes, and submitting and presenting them. `=gpu` also waits for
/// the GPU after each frame, so the submit time includes its work (and the
/// frame rate loses the overlap of the two).
pub(super) struct FrameStats {
    pub(super) wait_gpu: bool,
    pub(super) since: Instant,
    pub(super) last_frame: Option<Instant>,
    pub(super) intervals: Vec<f32>,
    pub(super) uploads: Duration,
    pub(super) encode: Duration,
    pub(super) submit: Duration,
    /// The uploads since the last frame.
    pub(super) pending_uploads: Duration,
}

impl FrameStats {
    pub(super) fn from_env() -> Option<Self> {
        let value = oxide_hour_core::env::var("OXIDE_HOUR_FRAME_STATS").ok()?;
        Some(Self {
            wait_gpu: value == "gpu",
            since: Instant::now(),
            last_frame: None,
            intervals: Vec::new(),
            uploads: Duration::ZERO,
            encode: Duration::ZERO,
            submit: Duration::ZERO,
            pending_uploads: Duration::ZERO,
        })
    }

    pub(super) fn frame(
        &mut self,
        uploads: Duration,
        encode: Duration,
        submit: Duration,
        counts: [usize; 3],
    ) {
        let now = Instant::now();
        if let Some(last) = self.last_frame {
            self.intervals.push((now - last).as_secs_f32() * 1000.0);
        }
        self.last_frame = Some(now);
        self.uploads += uploads;
        self.encode += encode;
        self.submit += submit;
        let elapsed = now - self.since;
        if elapsed < Duration::from_secs(3) || self.intervals.is_empty() {
            return;
        }
        let n = self.intervals.len();
        let ms = |d: Duration| d.as_secs_f32() * 1000.0 / n as f32;
        let mut sorted = self.intervals.clone();
        sorted.sort_by(f32::total_cmp);
        let mean = sorted.iter().sum::<f32>() / n as f32;
        eprintln!(
            "frame stats: {:.1} fps, frame ms mean {mean:.2} p95 {:.2} max {:.2}; \
             uploads {:.2} encode {:.2} submit{} {:.2}; {} model draws {} sprites {} shadow triangles",
            n as f32 / elapsed.as_secs_f32(),
            sorted[(n * 95 / 100).min(n - 1)],
            sorted[n - 1],
            ms(self.uploads),
            ms(self.encode),
            if self.wait_gpu { "+gpu" } else { "" },
            ms(self.submit),
            counts[0],
            counts[1],
            counts[2],
        );
        self.since = now;
        self.intervals.clear();
        self.uploads = Duration::ZERO;
        self.encode = Duration::ZERO;
        self.submit = Duration::ZERO;
    }
}

impl Renderer {
    /// Whether `OXIDE_HOUR_FRAME_STATS` is on, which draws continuously.
    pub fn stats_on(&self) -> bool {
        self.stats.is_some()
    }

    /// The shadow volumes' world-space triangles for the next draws.
    /// Times the terrain's cloud scroll from the logic frame drawn.
    pub fn set_logic_frame(&mut self, frame: u32) {
        self.logic_frame = frame;
    }

    pub(super) fn encode(
        &self,
        target: &wgpu::TextureView,
        view_proj: &[f32; 16],
    ) -> wgpu::CommandBuffer {
        // `Calculate_Texture_Matrix` of each linear offset mapper at the
        // sync time of the logic frame drawn.
        let sync_ms = f64::from(self.logic_frame) * SYNC_MS_PER_FRAME;
        for &(model, index) in &self.scrolling {
            if let Some(Some(part)) = self
                .models
                .get(model as usize)
                .map(|m| m.as_ref().and_then(|p| p.get(index)))
            {
                let bytes: Vec<u8> = uv_matrices(&part.scroll, sync_ms)
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect();
                self.queue
                    .write_buffer(&part.params, PART_UV_OFFSET, &bytes);
            }
        }
        let mut model_globals = Vec::with_capacity(MODEL_GLOBALS_BYTES as usize);
        let l = &self.object_lights;
        let mut floats: Vec<f32> = view_proj.to_vec();
        floats.extend_from_slice(&[
            if self.srgb { 1.0 } else { 0.0 },
            l.shadow[0],
            l.shadow[1],
            l.shadow[2],
        ]);
        floats.extend_from_slice(&[l.ambient[0], l.ambient[1], l.ambient[2], 0.0]);
        for (dir, _) in &l.lights {
            floats.extend_from_slice(&[dir[0], dir[1], dir[2], 0.0]);
        }
        for (_, colour) in &l.lights {
            floats.extend_from_slice(&[colour[0], colour[1], colour[2], 0.0]);
        }
        floats.extend_from_slice(&self.shroud_params);
        let eye = eye_of(view_proj);
        let (right, up) = self.axes;
        floats.extend_from_slice(&[eye[0], eye[1], eye[2], 0.0]);
        floats.extend_from_slice(&[right[0], right[1], right[2], 0.0]);
        floats.extend_from_slice(&[up[0], up[1], up[2], 0.0]);
        for v in floats {
            model_globals.extend_from_slice(&v.to_le_bytes());
        }
        debug_assert_eq!(model_globals.len() as u64, MODEL_GLOBALS_BYTES);
        self.queue
            .write_buffer(&self.model_globals, 0, &model_globals);
        let (right, up) = self.axes;
        let mut sprite_globals: Vec<f32> = view_proj.to_vec();
        sprite_globals.extend_from_slice(&[right[0], right[1], right[2], self.river_origin]);
        sprite_globals.extend_from_slice(&[up[0], up[1], up[2], 0.0]);
        sprite_globals.extend_from_slice(&[
            if self.srgb { 1.0 } else { 0.0 },
            self.water_alpha_limit,
            0.0,
            0.0,
        ]);
        sprite_globals.extend_from_slice(&self.shroud_params);
        let sprite_bytes: Vec<u8> = sprite_globals
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        debug_assert_eq!(sprite_bytes.len() as u64, SPRITE_GLOBALS_BYTES);
        self.queue
            .write_buffer(&self.sprite_globals, 0, &sprite_bytes);
        // `updateNoise1`: the clouds slide (-0.02, -0.03) a second, the
        // offsets kept within (-1, 1). Retail steps them by GetTickCount
        // deltas from whenever the shader started, an absolute offset no
        // replay can reproduce; here the time is the logic frame's
        // (`LOGICFRAMES_PER_SECOND`), so a frame draws the same every run.
        let cloud_offset = cloud_offset(self.logic_frame);
        let mut globals = Vec::with_capacity(GLOBALS_BYTES as usize);
        let atlas_size = self.map.as_ref().map_or([1.0; 2], |m| m.atlas_size);
        let sun = {
            let s: [f32; 3] = [0.45, -0.35, 0.82];
            let l = (s[0] * s[0] + s[1] * s[1] + s[2] * s[2]).sqrt();
            s.map(|c| c / l)
        };
        for v in view_proj
            .iter()
            .chain(&[
                atlas_size[0],
                atlas_size[1],
                0.0,
                if self.srgb { 1.0 } else { 0.0 },
            ])
            .chain(&[sun[0], sun[1], sun[2], 0.0])
            .chain(&self.shroud_params)
            .chain(&[cloud_offset[0], cloud_offset[1], 0.0, 0.0])
        {
            globals.extend_from_slice(&v.to_le_bytes());
        }
        debug_assert_eq!(globals.len() as u64, GLOBALS_BYTES);
        self.queue.write_buffer(&self.globals, 0, &globals);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        // Through the screen filter, the scene goes to its texture (unless
        // it keeps the last), and the filter draws that to the target.
        let filtered = self.filter.scene_target();
        let scene = match filtered {
            Some((view, draw)) => draw.then_some(view),
            None => Some(target),
        };
        if let Some(scene) = scene {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: scene,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.06,
                            b: 0.08,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0),
                        store: wgpu::StoreOp::Discard,
                    }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            if let Some(map) = &self.map {
                pass.set_bind_group(0, &map.bind_group, &[]);
                pass.set_pipeline(&self.terrain_pipeline);
                pass.set_vertex_buffer(0, map.terrain_vertices.slice(..));
                pass.set_index_buffer(map.terrain_indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..map.terrain_index_count, 0, 0..1);
                // `renderExtraBlendTiles`: the third texture where three
                // meet, through the road shader, before the roads.
                if let Some((buffer, count)) = &map.extra_blend {
                    pass.set_pipeline(&self.road_pipeline);
                    pass.set_bind_group(1, &map.extra_blend_group, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                }
                self.draw_roads(&mut pass, &map.bind_group);
                if self.top_start > 0 {
                    // The roads leave the sprite globals bound.
                    pass.set_bind_group(0, &map.bind_group, &[]);
                    pass.set_pipeline(&self.box_pipeline);
                    pass.set_vertex_buffer(0, self.cube.slice(..));
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    pass.draw(0..36, 0..self.top_start);
                }
                // Decal shadows on the ground, under what stands on it
                // (`DoShadows(rinfo, false)`); the stencil shadows over the
                // opaque models and trees (`DoShadows(rinfo, true)`).
                self.draw_decals(&mut pass, &self.decal_draws);
                self.draw_models(&mut pass, &[Blend::Opaque, Blend::AlphaTest]);
                self.draw_shadows(&mut pass);
                if let (Some((buffer, count, _)), Some(group)) =
                    (&self.standing_water, &self.water_group)
                {
                    if let Some([sparkles, noise]) = &self.sparkle_groups {
                        pass.set_pipeline(&self.sparkle_water_pipeline);
                        pass.set_bind_group(2, sparkles, &[]);
                        pass.set_bind_group(3, noise, &[]);
                    } else {
                        pass.set_pipeline(&self.standing_water_pipeline);
                    }
                    pass.set_bind_group(0, &self.sprite_globals_group, &[]);
                    pass.set_bind_group(1, group, &[]);
                    pass.set_vertex_buffer(0, buffer.slice(..));
                    pass.draw(0..*count, 0..1);
                } else if map.water_vertex_count > 0 {
                    pass.set_pipeline(&self.water_pipeline);
                    pass.set_bind_group(0, &map.bind_group, &[]);
                    pass.set_vertex_buffer(0, map.water_vertices.slice(..));
                    pass.draw(0..map.water_vertex_count, 0..1);
                }
                // `WaterRenderObjClass::Render` flushes the water tracks
                // after the water.
                self.draw_decals(&mut pass, &self.water_track_draws);
                self.draw_models(&mut pass, &[Blend::Alpha]);
                self.draw_models(&mut pass, &[Blend::Additive]);
                self.draw_models(&mut pass, &[Blend::Screen]);
                self.draw_models(&mut pass, &[Blend::Multiply]);
                self.draw_translucent(&mut pass);
                self.draw_heat(&mut pass);
                self.draw_decals(&mut pass, &self.late_decal_draws);
                if !self.sprite_draws.is_empty() {
                    pass.set_bind_group(0, &self.sprite_globals_group, &[]);
                    pass.set_vertex_buffer(0, self.sprites.slice(..));
                    for (pipeline, texture, range) in &self.sprite_draws {
                        let Some(group) = self.textures.made(*texture, false) else {
                            continue;
                        };
                        pass.set_pipeline(&self.sprite_pipelines[*pipeline]);
                        pass.set_bind_group(1, group, &[]);
                        pass.draw(0..6, range.clone());
                    }
                }
                if self.instance_count > self.top_start {
                    pass.set_bind_group(0, &map.bind_group, &[]);
                    pass.set_pipeline(&self.box_top_pipeline);
                    pass.set_vertex_buffer(0, self.cube.slice(..));
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    pass.draw(0..36, self.top_start..self.instance_count);
                }
            }
        }
        if filtered.is_some() {
            self.filter.encode(&mut encoder, target);
        }
        if let Some(overlay) = &self.overlay {
            overlay.encode(&mut encoder, target);
        }
        encoder.finish()
    }

    /// Draws a frame to the window; with `capture`, also reads it back as
    /// RGB8 rows, top first.
    pub fn draw(
        &mut self,
        view_proj: &[f32; 16],
        capture: bool,
    ) -> io::Result<Option<(usize, usize, Vec<u8>)>> {
        let frame = match self.surface.get_current_texture() {
            Ok(frame) => frame,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                return Ok(None);
            }
            Err(wgpu::SurfaceError::Timeout) => return Ok(None),
            Err(error) => return Err(other(error)),
        };
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let started = Instant::now();
        self.upload_decals(eye_of(view_proj));
        self.filter.prepare(
            &self.device,
            &self.queue,
            (self.config.width, self.config.height),
            self.srgb,
        );
        let commands = self.encode(&view, view_proj);
        let encoded = Instant::now();
        let readback = capture.then(|| {
            let (w, h) = (self.config.width, self.config.height);
            // The surface may not allow copies: draw again to a texture.
            let offscreen = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("screenshot"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.config.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let offscreen_commands = self.encode(
                &offscreen.create_view(&wgpu::TextureViewDescriptor::default()),
                view_proj,
            );
            let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
            let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("screenshot"),
                size: u64::from(row * h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("copy"),
                });
            encoder.copy_texture_to_buffer(
                offscreen.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            (buffer, row, w, h, offscreen_commands, encoder.finish())
        });
        match readback {
            None => {
                self.queue.submit([commands]);
                frame.present();
                if let Some(stats) = &mut self.stats {
                    if stats.wait_gpu {
                        self.device.poll(wgpu::PollType::Wait).map_err(other)?;
                    }
                    let uploads = std::mem::take(&mut stats.pending_uploads);
                    let shadow = (self.volume_count / 3) as usize;
                    let counts = [self.model_draws.len(), self.sprite_count(), shadow];
                    let stats = self.stats.as_mut().expect("stats");
                    stats.frame(uploads, encoded - started, encoded.elapsed(), counts);
                }
                Ok(None)
            }
            Some((buffer, row, w, h, offscreen_commands, copy)) => {
                self.queue.submit([commands, offscreen_commands, copy]);
                let slice = buffer.slice(..);
                slice.map_async(wgpu::MapMode::Read, |_| {});
                self.device.poll(wgpu::PollType::Wait).map_err(other)?;
                let data = slice.get_mapped_range();
                let bgra = matches!(
                    self.config.format,
                    wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
                );
                let mut rgb = Vec::with_capacity((w * h * 3) as usize);
                for y in 0..h {
                    let line = &data[(y * row) as usize..][..(w * 4) as usize];
                    for p in line.as_chunks::<4>().0 {
                        if bgra {
                            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
                        } else {
                            rgb.extend_from_slice(&p[..3]);
                        }
                    }
                }
                drop(data);
                buffer.unmap();
                frame.present();
                Ok(Some((w as usize, h as usize, rgb)))
            }
        }
    }
}
