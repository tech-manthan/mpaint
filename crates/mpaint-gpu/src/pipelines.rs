//! Shader pipelines: stamp dabs, merge strokes, display the canvas.

use std::collections::HashMap;

pub(crate) const LAYER_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
pub(crate) const STROKE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Removes alpha where the source covers: `dst * (1 - src.a)`.
const ERASE: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Premultiplied "over".
/// Source atop: paint only where the destination has alpha, keeping it.
const ATOP: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::DstAlpha,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

const OVER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TileUniform {
    pub origin: [f32; 2],
    /// 1 when a selection limits the dabs, then 1 when the picture tip is on.
    pub mask: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ResampleUniform {
    pub origin: [f32; 4],
    pub m: [f32; 4],
    pub t: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SmudgeUniform {
    pub origins: [f32; 4],
    pub delta_size: [f32; 4],
    /// 1 when a selection limits the smudge, then unused.
    pub mask: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct MergeUniform {
    pub layer: [u32; 4],
    pub opacity: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ViewUniform {
    pub m: [f32; 4],
    pub t_size: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TileDraw {
    pub rect: [f32; 4],
    pub params: [f32; 4],
    pub uv: [f32; 4],
    pub color: [f32; 4],
}

pub(crate) struct Pipelines {
    module: wgpu::ShaderModule,
    pub stamp: wgpu::RenderPipeline,
    /// Stamps dabs straight into layer tiles, removing paint.
    pub erase: wgpu::RenderPipeline,
    pub smudge: wgpu::RenderPipeline,
    pub smudge_bgl: wgpu::BindGroupLayout,
    pub resample: wgpu::RenderPipeline,
    /// The same, drawn "over" what the tile holds (a lifted selection put
    /// down on the rest of its layer).
    pub resample_over: wgpu::RenderPipeline,
    pub resample_bgl: wgpu::BindGroupLayout,
    pub stamp_bgl: wgpu::BindGroupLayout,
    pub merge: wgpu::RenderPipeline,
    /// Merges a stroke into an alpha-locked layer.
    pub merge_atop: wgpu::RenderPipeline,
    pub merge_bgl: wgpu::BindGroupLayout,
    pub view_bgl: wgpu::BindGroupLayout,
    pub page_bgl: wgpu::BindGroupLayout,
    display_layout: wgpu::PipelineLayout,
    display: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    pub sampler: wgpu::Sampler,
}

fn uniform_entry(
    binding: u32,
    dynamic: bool,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

pub(crate) fn texture_2d_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn array_texture_entry(binding: u32, filterable: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        },
        count: None,
    }
}

impl Pipelines {
    pub fn new(device: &wgpu::Device) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mpaint paint.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/paint.wgsl").into()),
        });

        let stamp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint stamp"),
            entries: &[
                uniform_entry(0, true, wgpu::ShaderStages::VERTEX_FRAGMENT),
                texture_2d_entry(1),
                texture_2d_entry(2),
            ],
        });
        let stamp_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mpaint stamp"),
            bind_group_layouts: &[Some(&stamp_bgl)],
            immediate_size: 0,
        });
        let dab_attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4];
        let stamp_pipeline = |label: &str, format: wgpu::TextureFormat, blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&stamp_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_stamp"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<mpaint_core::Dab>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &dab_attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_stamp"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let stamp = stamp_pipeline("mpaint stamp", STROKE_FORMAT, OVER);
        let erase = stamp_pipeline("mpaint erase", LAYER_FORMAT, ERASE);

        let smudge_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint smudge"),
            entries: &[
                uniform_entry(0, true, wgpu::ShaderStages::VERTEX_FRAGMENT),
                texture_2d_entry(1),
                texture_2d_entry(2),
            ],
        });
        let smudge_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mpaint smudge"),
            bind_group_layouts: &[Some(&smudge_bgl)],
            immediate_size: 0,
        });
        let smudge = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mpaint smudge"),
            layout: Some(&smudge_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_smudge"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<mpaint_core::Dab>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &dab_attrs,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_smudge"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: LAYER_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });

        let resample_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint resample"),
            entries: &[
                uniform_entry(0, true, wgpu::ShaderStages::FRAGMENT),
                texture_2d_entry(1),
            ],
        });
        let resample_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mpaint resample"),
            bind_group_layouts: &[Some(&resample_bgl)],
            immediate_size: 0,
        });
        let resample_pipeline = |label: &str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&resample_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_resample"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: LAYER_FORMAT,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let resample = resample_pipeline("mpaint resample", None);
        let resample_over = resample_pipeline("mpaint resample over", Some(OVER));

        let merge_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint merge"),
            entries: &[
                array_texture_entry(0, false),
                uniform_entry(1, true, wgpu::ShaderStages::FRAGMENT),
                texture_2d_entry(2),
            ],
        });
        let merge_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mpaint merge"),
            bind_group_layouts: &[Some(&merge_bgl)],
            immediate_size: 0,
        });
        let merge_with = |blend: wgpu::BlendState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mpaint merge"),
                layout: Some(&merge_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_merge"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: LAYER_FORMAT,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let merge = merge_with(OVER);
        let merge_atop = merge_with(ATOP);

        let view_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint view"),
            entries: &[uniform_entry(0, false, wgpu::ShaderStages::VERTEX)],
        });
        let page_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint page"),
            entries: &[
                array_texture_entry(0, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let display_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mpaint display"),
            bind_group_layouts: &[Some(&view_bgl), Some(&page_bgl)],
            immediate_size: 0,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("mpaint display"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        Self {
            module,
            stamp,
            erase,
            smudge,
            smudge_bgl,
            resample,
            resample_over,
            resample_bgl,
            stamp_bgl,
            merge,
            merge_atop,
            merge_bgl,
            view_bgl,
            page_bgl,
            display_layout,
            display: HashMap::new(),
            sampler,
        }
    }

    /// The display pipeline for a target format, made on first use.
    pub fn display(
        &mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> &wgpu::RenderPipeline {
        let module = &self.module;
        let layout = &self.display_layout;
        self.display.entry(format).or_insert_with(|| {
            let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4];
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mpaint display"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_display"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<TileDraw>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attrs,
                    })],
                },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_display"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format, blend: Some(OVER), write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        })
    }
}
