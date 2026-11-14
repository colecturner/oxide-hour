//! The tactical view's screen filters (`W3DShaderManager`'s
//! `ScreenBWFilter` and `ScreenMotionBlurFilter`): the scene is drawn to a
//! texture, which full-screen quads then draw to the frame, grey (blended
//! toward by the fade), or zoomed in layers for the motion blur. With
//! `skip_scene` the texture keeps the last scene drawn, as the motion
//! blur's frozen frames do.

/// What a frame's filter draws.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ScreenFilter {
    #[default]
    None,
    /// The `monochrome` pixel shader: the luminance tinted by `colour`,
    /// `fade` of the way from the scene.
    Grey { fade: f32, colour: [f32; 3] },
    /// The motion blur's quads: the first opaque, then alpha-blended (or
    /// added).
    Layers { additive: bool, quads: Vec<Quad> },
}

/// A full-screen quad's texture corners (top left, top right, bottom
/// left, bottom right) and alpha.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub uv: [[f32; 2]; 4],
    pub alpha: f32,
}

/// `ScreenMotionBlurFilter`'s `MAX_COUNT`.
pub const MAX_COUNT: i32 = 60;

/// `ScreenMotionBlurFilter::postRender`'s quads at `count`: about
/// `center`, the first zoomed in by `sqrt(1 - count / MAX_COUNT * 0.9)`
/// (not when panning), then up to 30 more, each 1% (2% added) further in,
/// at alpha 0x15 (added: 0x09, more past 30 and 60 more at the peak).
/// Panning stretches each layer a little more across.
pub fn blur_quads(count: i32, additive: bool, center: [f32; 2], pan: bool) -> Vec<Quad> {
    let mut uv = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]];
    if !pan {
        let factor = (1.0 - (count as f32 / MAX_COUNT as f32) * 0.90).sqrt();
        for p in &mut uv {
            p[0] = (p[0] - center[0]) * factor + center[0];
            p[1] = (p[1] - center[1]) * factor + center[1];
        }
    }
    let mut quads = vec![Quad { uv, alpha: 1.0 }];
    let limit = count.min(30);
    for _ in 0..limit {
        let factor: f32 = if additive { 0.98 } else { 0.99 };
        let mut alpha = 0x15;
        if additive {
            alpha = 0x09;
            if count > limit {
                alpha += (count - limit) / 5;
            }
            if count == MAX_COUNT {
                alpha += 60;
            }
        }
        for p in &mut uv {
            let across = if pan { factor + 0.006 } else { factor };
            p[0] = (p[0] - center[0]) * across + center[0];
            p[1] = (p[1] - center[1]) * factor + center[1];
        }
        quads.push(Quad {
            uv,
            alpha: alpha as f32 / 255.0,
        });
    }
    quads
}

const SHADER: &str = "
struct Post {
    mode: f32,
    fade: f32,
    srgb: f32,
    pad: f32,
    colour: vec4<f32>,
};
@group(0) @binding(0) var scene: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> post: Post;

struct VOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
};

@vertex
fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) alpha: f32) -> VOut {
    var out: VOut;
    out.clip = vec4<f32>(pos, 0.0, 1.0);
    out.uv = uv;
    out.alpha = alpha;
    return out;
}

fn gamma(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

fn linear(c: vec3<f32>) -> vec3<f32> {
    return pow(max(c, vec3<f32>(0.0)), vec3<f32>(2.2));
}

@fragment
fn fs(v: VOut) -> @location(0) vec4<f32> {
    var c = textureSample(scene, samp, v.uv).rgb;
    if (post.mode > 0.5) {
        if (post.srgb > 0.5) {
            c = gamma(c);
        }
        let grey = dot(c, vec3<f32>(0.3, 0.59, 0.11)) * post.colour.rgb;
        c = mix(c, grey, post.fade);
        if (post.srgb > 0.5) {
            c = linear(c);
        }
    }
    return vec4<f32>(c, v.alpha);
}
";

const FLOATS_PER_VERTEX: usize = 5;
const MAX_QUADS: usize = 32;

/// The filter's GPU side.
pub struct FilterPass {
    format: wgpu::TextureFormat,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniform: wgpu::Buffer,
    vertices: wgpu::Buffer,
    /// Opaque, alpha-blended and added.
    pipelines: [wgpu::RenderPipeline; 3],
    /// The scene's texture, its size and bind group.
    scene: Option<(wgpu::TextureView, (u32, u32), wgpu::BindGroup)>,
    /// The frame's quads: how many, the blend of all but the first.
    quads: usize,
    additive: bool,
    pub filter: ScreenFilter,
    /// Draw no new scene: the texture keeps the last.
    pub skip_scene: bool,
    /// The texture holds a scene.
    drawn: std::cell::Cell<bool>,
}

impl FilterPass {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("screen filter"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("screen filter"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("screen filter"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let alpha = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        };
        let added = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let keep = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let pipeline = |blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("screen filter"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: (FLOATS_PER_VERTEX * 4) as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32],
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let pipelines = [
            pipeline(None),
            pipeline(Some(wgpu::BlendState {
                color: alpha,
                alpha: keep,
            })),
            pipeline(Some(wgpu::BlendState {
                color: added,
                alpha: keep,
            })),
        ];
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("screen filter"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen filter"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("screen filter"),
            size: (MAX_QUADS * 6 * FLOATS_PER_VERTEX * 4) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            format,
            layout,
            sampler,
            uniform,
            vertices,
            pipelines,
            scene: None,
            quads: 0,
            additive: false,
            filter: ScreenFilter::None,
            skip_scene: false,
            drawn: std::cell::Cell::new(false),
        }
    }

    /// Whether the scene goes through the filter.
    pub fn active(&self) -> bool {
        self.filter != ScreenFilter::None
    }

    /// Readies the texture for a `size` frame and uploads the quads.
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        srgb: bool,
    ) {
        if !self.active() {
            return;
        }
        if self.scene.as_ref().is_none_or(|(_, s, _)| *s != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("filtered scene"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("screen filter"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.uniform.as_entire_binding(),
                    },
                ],
            });
            self.scene = Some((view, size, group));
            self.drawn.set(false);
        }
        let (mode, fade, colour, quads, additive) = match &self.filter {
            ScreenFilter::None => return,
            ScreenFilter::Grey { fade, colour } => (
                1.0,
                *fade,
                *colour,
                vec![Quad {
                    uv: [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]],
                    alpha: 1.0,
                }],
                false,
            ),
            ScreenFilter::Layers { additive, quads } => {
                (0.0, 0.0, [1.0; 3], quads.clone(), *additive)
            }
        };
        let uniform: Vec<u8> = [
            mode,
            fade,
            if srgb { 1.0 } else { 0.0 },
            0.0,
            colour[0],
            colour[1],
            colour[2],
            1.0,
        ]
        .iter()
        .flat_map(|v: &f32| v.to_le_bytes())
        .collect();
        queue.write_buffer(&self.uniform, 0, &uniform);
        let mut floats = Vec::with_capacity(MAX_QUADS * 6 * FLOATS_PER_VERTEX);
        for q in quads.iter().take(MAX_QUADS) {
            let corners = [
                ([-1.0, 1.0], q.uv[0]),
                ([1.0, 1.0], q.uv[1]),
                ([-1.0, -1.0], q.uv[2]),
                ([1.0, -1.0], q.uv[3]),
            ];
            for i in [0, 2, 1, 1, 2, 3] {
                let (p, uv) = corners[i];
                floats.extend_from_slice(&[p[0], p[1], uv[0], uv[1], q.alpha]);
            }
        }
        let bytes: Vec<u8> = floats.iter().flat_map(|v| v.to_le_bytes()).collect();
        queue.write_buffer(&self.vertices, 0, &bytes);
        self.quads = quads.len().min(MAX_QUADS);
        self.additive = additive;
    }

    /// Where the scene is drawn this frame, and whether to draw it: the
    /// texture, unless it already holds the scene to keep.
    pub fn scene_target(&self) -> Option<(&wgpu::TextureView, bool)> {
        let (view, _, _) = self.scene.as_ref().filter(|_| self.active())?;
        let draw = !(self.skip_scene && self.drawn.get());
        if draw {
            self.drawn.set(true);
        }
        Some((view, draw))
    }

    /// Draws the filtered scene to `target`.
    pub fn encode(&self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let Some((_, _, group)) = self.scene.as_ref().filter(|_| self.active()) else {
            return;
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("screen filter"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, group, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for i in 0..self.quads as u32 {
            let pipeline = match (i, self.additive) {
                (0, _) => &self.pipelines[0],
                (_, false) => &self.pipelines[1],
                (_, true) => &self.pipelines[2],
            };
            pass.set_pipeline(pipeline);
            pass.draw(i * 6..i * 6 + 6, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_blur_zooms_in_layers() {
        // At rest: the one opaque quad, unzoomed.
        let q = blur_quads(0, false, [0.5, 0.5], false);
        assert_eq!(q.len(), 1);
        assert_eq!(q[0].uv[0], [0.0, 0.0]);
        // At the peak: sqrt(0.1) of the screen, then 30 layers of 0x15.
        let q = blur_quads(MAX_COUNT, false, [0.5, 0.5], false);
        assert_eq!(q.len(), 31);
        let f = 0.1f32.sqrt();
        assert!((q[0].uv[0][0] - (0.5 - 0.5 * f)).abs() < 1e-6);
        assert!((q[1].uv[0][0] - (0.5 - 0.5 * f * 0.99)).abs() < 1e-6);
        assert_eq!(q[1].alpha, 21.0 / 255.0);
        // Added at the peak: 0x09 + 30 / 5 + 60.
        let q = blur_quads(MAX_COUNT, true, [0.5, 0.5], false);
        assert_eq!(q[1].alpha, (9 + 6 + 60) as f32 / 255.0);
        // Panning about the top's middle stretches across.
        let q = blur_quads(10, false, [0.5, 0.0], true);
        assert_eq!(q[0].uv[3], [1.0, 1.0]);
        assert!((q[1].uv[3][0] - (0.5 + 0.5 * 0.996)).abs() < 1e-6);
        assert!((q[1].uv[3][1] - 0.99).abs() < 1e-6);
    }
}
