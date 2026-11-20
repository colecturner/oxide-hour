//! Creating the renderer ([`Renderer::new`]): the device and surface, the
//! bind group layouts, samplers and every pipeline, and the small GPU
//! resources they share (the unit cube, single-texel textures, the depth
//! buffer).

use super::*;

/// The window's composite alpha: opaque, as a D3D8 swap chain presents,
/// whenever the driver offers it. The frame's alpha channel is not kept at
/// one (passes write their own alpha or blend it `OVER`), so a compositor
/// that honoured it could show the desktop or black through those pixels,
/// and which mode a driver lists first differs between drivers.
pub(super) fn surface_alpha_mode(modes: &[wgpu::CompositeAlphaMode]) -> wgpu::CompositeAlphaMode {
    if modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    }
}

/// The unit cube's 36 corners (-1..1 in x and y, 0..2 in z, so a box
/// stands on its centre's ground point), each with its face normal.
pub(super) fn cube() -> Vec<u8> {
    let faces: [([f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [0.0, 0.0, 1.0],
            [[-1., -1., 2.], [1., -1., 2.], [1., 1., 2.], [-1., 1., 2.]],
        ),
        (
            [0.0, 0.0, -1.0],
            [[-1., 1., 0.], [1., 1., 0.], [1., -1., 0.], [-1., -1., 0.]],
        ),
        (
            [1.0, 0.0, 0.0],
            [[1., -1., 0.], [1., 1., 0.], [1., 1., 2.], [1., -1., 2.]],
        ),
        (
            [-1.0, 0.0, 0.0],
            [[-1., 1., 0.], [-1., -1., 0.], [-1., -1., 2.], [-1., 1., 2.]],
        ),
        (
            [0.0, 1.0, 0.0],
            [[1., 1., 0.], [-1., 1., 0.], [-1., 1., 2.], [1., 1., 2.]],
        ),
        (
            [0.0, -1.0, 0.0],
            [[-1., -1., 0.], [1., -1., 0.], [1., -1., 2.], [-1., -1., 2.]],
        ),
    ];
    let mut out = Vec::new();
    for (normal, quad) in faces {
        for i in [0, 1, 2, 0, 2, 3] {
            for v in quad[i].iter().chain(&normal) {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

pub(super) fn model_globals_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    bones: &wgpu::Buffer,
    shroud: (&wgpu::TextureView, &wgpu::Sampler),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("model globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: bones.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(shroud.0),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(shroud.1),
            },
        ],
    })
}

pub(super) fn sprite_globals_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    shroud: (&wgpu::TextureView, &wgpu::Sampler),
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("sprite globals"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(shroud.0),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(shroud.1),
            },
        ],
    })
}

/// A texture binding and a filtering sampler binding for the fragment
/// stage.
pub(super) fn texture_entries(binding: u32) -> [wgpu::BindGroupLayoutEntry; 2] {
    [
        wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: binding + 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

pub(super) fn single_texel(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    rgba: [u8; 4],
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("texel"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        texture.as_image_copy(),
        &rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4),
            rows_per_image: Some(1),
        },
        wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
    );
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(super) fn depth_view(device: &wgpu::Device, width: u32, height: u32) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("depth"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl Renderer {
    pub fn new(window: Arc<Window>) -> io::Result<Self> {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor::default());
        let surface = instance.create_surface(window).map_err(other)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .map_err(other)?;
        let info = adapter.get_info();
        eprintln!("GPU: {} ({:?})", info.name, info.backend);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .map_err(other)?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: if oxide_hour_core::env::var_os("OXIDE_HOUR_FRAME_STATS").is_some() {
                if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
                    wgpu::PresentMode::Immediate
                } else {
                    wgpu::PresentMode::AutoNoVsync
                }
            } else {
                wgpu::PresentMode::AutoVsync
            },
            desired_maximum_frame_latency: 2,
            alpha_mode: surface_alpha_mode(&caps.alpha_modes),
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        let depth = depth_view(&device, config.width, config.height);
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("viewer"),
            source: wgpu::ShaderSource::Wgsl(format!("{SHADER}{SHROUD_WGSL}").into()),
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("globals"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                texture_entries(3)[0],
                texture_entries(3)[1],
                texture_entries(5)[0],
                texture_entries(5)[1],
                texture_entries(7)[0],
                texture_entries(7)[1],
            ],
        });
        // `CloudMapTerrainTextureClass` (linear, its mips `FILTER_TYPE_FAST`)
        // and `LightMapTerrainTextureClass` (the pixel shader's point
        // minification, linear magnification), both repeating.
        let cloud_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let light_map_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("light map"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // `TerrainShader2Stage::set` with `BilinearTerrainTex` and
        // `TrilinearTerrainTex`: linear filters and mips, clamped, no
        // anisotropy.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("viewer"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let depth_state = |write: bool| wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: write,
            depth_compare: wgpu::CompareFunction::LessEqual,
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let pipeline = |label: &str,
                        vs: &str,
                        fs: &str,
                        buffers: &[wgpu::VertexBufferLayout<'_>],
                        blend: Option<wgpu::BlendState>,
                        write_depth: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(write_depth)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let terrain_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x2,
            4 => Float32, 5 => Uint32, 6 => Uint32
        ];
        let terrain_pipeline = pipeline(
            "terrain",
            "terrain_vs",
            "terrain_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: VERTEX_BYTES as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &terrain_attributes,
            }],
            None,
            true,
        );
        let cube_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3];
        let instance_attributes = wgpu::vertex_attr_array![
            2 => Float32x3, 3 => Float32x3, 4 => Float32, 5 => Float32x3
        ];
        let box_pipeline = pipeline(
            "boxes",
            "box_vs",
            "box_fs",
            &[
                wgpu::VertexBufferLayout {
                    array_stride: 24,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &cube_attributes,
                },
                wgpu::VertexBufferLayout {
                    array_stride: INSTANCE_BYTES,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &instance_attributes,
                },
            ],
            None,
            true,
        );
        // `W3DWaypointBuffer`'s line: `_PresetAdditiveShader` with
        // `PASS_ALWAYS`, over everything already drawn. Back faces are
        // culled so that a flat box adds its colour once.
        let box_top_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("boxes on top"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("box_vs"),
                compilation_options: Default::default(),
                buffers: &[
                    wgpu::VertexBufferLayout {
                        array_stride: 24,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &cube_attributes,
                    },
                    wgpu::VertexBufferLayout {
                        array_stride: INSTANCE_BYTES,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &instance_attributes,
                    },
                ],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("box_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: wgpu::BlendComponent {
                            src_factor: wgpu::BlendFactor::One,
                            dst_factor: wgpu::BlendFactor::One,
                            operation: wgpu::BlendOperation::Add,
                        },
                        alpha: wgpu::BlendComponent::OVER,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                ..depth_state(false)
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let water_attributes = wgpu::vertex_attr_array![0 => Float32x3];
        let water_pipeline = pipeline(
            "water",
            "water_vs",
            "water_fs",
            &[wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &water_attributes,
            }],
            Some(wgpu::BlendState::ALPHA_BLENDING),
            false,
        );
        let cube_bytes = cube();
        let cube = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cube"),
            size: cube_bytes.len() as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&cube, 0, &cube_bytes);
        let instance_capacity = 1024;
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: instance_capacity * INSTANCE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // The models' pipelines.
        let model_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("models"),
            source: wgpu::ShaderSource::Wgsl(format!("{MODEL_SHADER}{SHROUD_WGSL}").into()),
        });
        let uniform_entry = |binding, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let model_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("model globals"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::VERTEX,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    texture_entries(2)[0],
                    texture_entries(2)[1],
                ],
            });
        let part_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("model part"),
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
                uniform_entry(2, wgpu::ShaderStages::VERTEX_FRAGMENT),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let model_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model globals"),
            size: MODEL_GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bone_capacity = 16 * 1024;
        let bones = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bones"),
            size: bone_capacity * BONE_BYTES,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shroud_view = single_texel(&device, &queue, [255; 4]);
        let shroud_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shroud"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let model_globals_group = model_globals_group(
            &device,
            &model_globals_layout,
            &model_globals,
            &bones,
            (&shroud_view, &shroud_sampler),
        );
        let model_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("models"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let model_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("models"),
            bind_group_layouts: &[&model_globals_layout, &part_layout],
            push_constant_ranges: &[],
        });
        let model_vertex_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4, 4 => Float32,
            9 => Float32x2, 10 => Float32x3, 11 => Float32
        ];
        let model_instance_attributes = wgpu::vertex_attr_array![
            5 => Uint32, 6 => Float32x3, 7 => Float32, 8 => Float32, 12 => Float32x3,
            13 => Float32x3, 14 => Float32
        ];
        let additive = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let screen = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let multiply = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::Src,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let model_pipeline_with = |label: &str,
                                   fs: &str,
                                   blend: Option<wgpu::BlendState>,
                                   write: bool,
                                   compare: wgpu::CompareFunction,
                                   cull: Option<wgpu::Face>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&model_layout),
                vertex: wgpu::VertexState {
                    module: &model_shader,
                    entry_point: Some("model_vs"),
                    compilation_options: Default::default(),
                    buffers: &[
                        wgpu::VertexBufferLayout {
                            array_stride: (MODEL_VERTEX_FLOATS * 4) as u64,
                            step_mode: wgpu::VertexStepMode::Vertex,
                            attributes: &model_vertex_attributes,
                        },
                        wgpu::VertexBufferLayout {
                            array_stride: MODEL_INSTANCE_BYTES,
                            step_mode: wgpu::VertexStepMode::Instance,
                            attributes: &model_instance_attributes,
                        },
                    ],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &model_shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                // `ShaderClass::Apply`'s `D3DRS_CULLMODE`: the back
                // faces culled, but for a two-sided mesh's.
                primitive: wgpu::PrimitiveState {
                    cull_mode: cull,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    depth_compare: compare,
                    ..depth_state(write)
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let model_pipelines = [Some(wgpu::Face::Back), None].map(|cull| {
            let model_pipeline = |label: &str, blend: Option<wgpu::BlendState>, write: bool| {
                model_pipeline_with(
                    label,
                    "model_fs",
                    blend,
                    write,
                    wgpu::CompareFunction::LessEqual,
                    cull,
                )
            };
            [
                model_pipeline("models opaque", None, true),
                model_pipeline(
                    "models alpha",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    false,
                ),
                model_pipeline("models additive", Some(additive), false),
                // `flushTranslucentObjects`: the alpha shader keeps writing depth.
                model_pipeline(
                    "models translucent",
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                    true,
                ),
                model_pipeline("models screen", Some(screen), false),
                model_pipeline("models multiply", Some(multiply), false),
                // The heat vision: `_PresetAdditiveSolidShader` at
                // `PASS_EQUAL` over the drawn mesh, or at `PASS_LEQUAL` with no
                // depth writes alone.
                model_pipeline_with(
                    "models heat",
                    "heat_fs",
                    Some(additive),
                    false,
                    wgpu::CompareFunction::Equal,
                    cull,
                ),
                model_pipeline_with(
                    "models heat only",
                    "heat_fs",
                    Some(additive),
                    false,
                    wgpu::CompareFunction::LessEqual,
                    cull,
                ),
            ]
        });
        let white = single_texel(&device, &queue, [255; 4]);
        // The particles' pipelines.
        let sprite_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sprites"),
            source: wgpu::ShaderSource::Wgsl(format!("{SPRITE_SHADER}{SHROUD_WGSL}").into()),
        });
        let [shroud_entry, shroud_sampler_entry] = texture_entries(1);
        let sprite_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sprite globals"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                    shroud_entry,
                    shroud_sampler_entry,
                ],
            });
        let sprite_texture_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("sprite texture"),
                entries: &texture_entries(0),
            });
        let sprite_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite globals"),
            size: SPRITE_GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sprite_globals_group = sprite_globals_group(
            &device,
            &sprite_globals_layout,
            &sprite_globals,
            (&shroud_view, &shroud_sampler),
        );
        let sprite_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sprites"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let top_mip_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("projected decals"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Nearest,
            lod_max_clamp: 0.0,
            ..Default::default()
        });
        let sprite_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sprites"),
            bind_group_layouts: &[&sprite_globals_layout, &sprite_texture_layout],
            push_constant_ranges: &[],
        });
        let sprite_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32, 2 => Float32x4, 3 => Float32, 4 => Float32,
            5 => Float32x4
        ];
        let multiply_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::Src,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent::OVER,
        };
        let sprite_pipeline = |label: &str, fs: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sprite_layout),
                vertex: wgpu::VertexState {
                    module: &sprite_shader,
                    entry_point: Some("sprite_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: SPRITE_BYTES,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &sprite_attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sprite_shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let sprite_pipelines = [
            sprite_pipeline(
                "sprites alpha test",
                "sprite_test_fs",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            sprite_pipeline(
                "sprites alpha",
                "sprite_alpha_fs",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            sprite_pipeline("sprites multiply", "sprite_mul_fs", multiply_blend),
            sprite_pipeline("sprites additive", "sprite_add_fs", additive),
        ];
        let decal_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x4
        ];
        let decal_pipeline_with = |label: &str, vs: &str, fs: &str, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&sprite_layout),
                vertex: wgpu::VertexState {
                    module: &sprite_shader,
                    entry_point: Some(vs),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: DECAL_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &decal_attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sprite_shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let decal_pipeline = |label: &str, fs: &str, blend: wgpu::BlendState| {
            decal_pipeline_with(label, "decal_vs", fs, blend)
        };
        let standing_water_pipeline = decal_pipeline_with(
            "standing water",
            "standing_water_vs",
            "standing_water_fs",
            wgpu::BlendState::ALPHA_BLENDING,
        );
        // The standing water with its sparkles and noise: the water's
        // texture, then the two extra stages, each its own group.
        let sparkle_water_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("standing water sparkles"),
            bind_group_layouts: &[
                &sprite_globals_layout,
                &sprite_texture_layout,
                &sprite_texture_layout,
                &sprite_texture_layout,
            ],
            push_constant_ranges: &[],
        });
        let sparkle_water_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("standing water sparkles"),
                layout: Some(&sparkle_water_layout),
                vertex: wgpu::VertexState {
                    module: &sprite_shader,
                    entry_point: Some("standing_water_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: DECAL_VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &decal_attributes,
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &sprite_shader,
                    entry_point: Some("standing_water_sparkle_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(depth_state(false)),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let decal_pipelines = [
            decal_pipeline("decals multiply", "sprite_mul_fs", multiply_blend),
            decal_pipeline(
                "decals alpha",
                "sprite_alpha_fs",
                wgpu::BlendState::ALPHA_BLENDING,
            ),
            decal_pipeline("decals additive", "sprite_add_fs", additive),
        ];
        // `RoadShaderPixelShader`: the terrain's globals, cloud and light
        // map, and the road type's texture; alpha blended over the terrain,
        // depth tested without writing.
        let road_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("roads"),
            bind_group_layouts: &[&layout, &sprite_texture_layout],
            push_constant_ranges: &[],
        });
        let road_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("roads"),
            layout: Some(&road_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("road_vs"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: DECAL_VERTEX_BYTES,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &decal_attributes,
                }],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("road_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(depth_state(false)),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let decal_capacity = 1024;
        let decal_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("decals"),
            size: decal_capacity * DECAL_VERTEX_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // `W3DVolumetricShadowManager::renderShadows`: the volumes in
        // the stencil, colour writes off, tested against the scene's depth
        // without writing it; `D3DCULL_CW` with `D3DSTENCILOP_INCR`, then
        // `D3DCULL_CCW` with `D3DSTENCILOP_DECRSAT`.
        let volume_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow volumes"),
            bind_group_layouts: &[&model_globals_layout],
            push_constant_ranges: &[],
        });
        let volume_pipeline = |label: &str, cull: wgpu::Face, op: wgpu::StencilOperation| {
            let face = wgpu::StencilFaceState {
                compare: wgpu::CompareFunction::Always,
                fail_op: wgpu::StencilOperation::Keep,
                depth_fail_op: wgpu::StencilOperation::Keep,
                pass_op: op,
            };
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&volume_layout),
                vertex: wgpu::VertexState {
                    module: &model_shader,
                    entry_point: Some("volume_vs"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: 12,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    }],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &model_shader,
                    entry_point: Some("volume_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::empty(),
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(cull),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH,
                    depth_write_enabled: false,
                    depth_compare: wgpu::CompareFunction::LessEqual,
                    stencil: wgpu::StencilState {
                        front: face,
                        back: face,
                        read_mask: 0xff,
                        write_mask: 0xff,
                    },
                    bias: wgpu::DepthBiasState::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        let volume_pipelines = [
            volume_pipeline(
                "shadow volumes in",
                wgpu::Face::Back,
                wgpu::StencilOperation::IncrementWrap,
            ),
            volume_pipeline(
                "shadow volumes out",
                wgpu::Face::Front,
                wgpu::StencilOperation::DecrementClamp,
            ),
        ];
        // `renderStencilShadows`: `D3DBLEND_DESTCOLOR` by `D3DBLEND_ZERO`,
        // depth `D3DCMP_ALWAYS`, where 1 is at most the stencil.
        let keep = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::LessEqual,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Keep,
        };
        let fill_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shadow fill"),
            layout: Some(&volume_layout),
            vertex: wgpu::VertexState {
                module: &model_shader,
                entry_point: Some("fill_vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &model_shader,
                entry_point: Some("fill_fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(multiply_blend),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: wgpu::StencilState {
                    front: keep,
                    back: keep,
                    read_mask: 0xff,
                    write_mask: 0,
                },
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });
        let volume_capacity = 4096;
        let volumes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shadow volumes"),
            size: volume_capacity * 12,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sprite_capacity = 1024;
        let sprites = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprites"),
            size: sprite_capacity * SPRITE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let model_instance_capacity = 1024;
        let model_instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("model instances"),
            size: model_instance_capacity * MODEL_INSTANCE_BYTES,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            shroud_texture: None,
            shroud_view,
            shroud_sampler,
            shroud_params: [0.0; 4],
            sprite_globals,
            sprite_globals_layout,
            sprite_globals_group,
            sprite_texture_layout,
            sprite_sampler,
            top_mip_sampler,
            sprite_pipelines,
            sprites,
            sprite_capacity,
            sprite_draws: Vec::new(),
            axes: ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            decal_pipelines,
            road_pipeline,
            road_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("roads"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            road_buffer: None,
            road_draws: Vec::new(),
            standing_water_pipeline,
            water_sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("water"),
                address_mode_u: wgpu::AddressMode::Repeat,
                address_mode_v: wgpu::AddressMode::Repeat,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                mipmap_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            standing_water: None,
            water_group: None,
            sparkle_water_pipeline,
            water_sparkles: None,
            sparkle_groups: None,
            river_origin: 0.0,
            water_alpha_limit: 1.0,
            decal_buffer,
            decal_capacity,
            ground_decals: Vec::new(),
            streaks: Vec::new(),
            ribbons: Vec::new(),
            decal_draws: Vec::new(),
            late_decal_draws: Vec::new(),
            water_track_decals: Vec::new(),
            water_track_draws: Vec::new(),
            volume_pipelines,
            fill_pipeline,
            volumes,
            volume_capacity,
            volume_count: 0,
            model_globals,
            model_globals_layout,
            model_globals_group,
            bones,
            bone_capacity,
            part_layout,
            model_sampler,
            model_samplers: std::collections::HashMap::new(),
            white,
            model_pipelines,
            textures: GameTextures::default(),
            models: Vec::new(),
            model_instances,
            model_instance_capacity,
            model_draws: Vec::new(),
            translucent_draws: Vec::new(),
            heat_draws: Vec::new(),
            heat_only_draws: Vec::new(),
            object_lights: ObjectLights::default(),
            overlay: None,
            filter: crate::screen_filter::FilterPass::new(&device, format),
            stats: FrameStats::from_env(),
            surface,
            device,
            queue,
            srgb: format.is_srgb(),
            config,
            depth,
            globals,
            layout,
            sampler,
            cloud_sampler,
            light_map_sampler,
            logic_frame: 0,
            scrolling: Vec::new(),
            terrain_pipeline,
            box_pipeline,
            box_top_pipeline,
            water_pipeline,
            cube,
            instances,
            instance_capacity,
            instance_count: 0,
            top_start: 0,
            map: None,
        })
    }
}
