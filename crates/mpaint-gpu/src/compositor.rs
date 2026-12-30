//! Per-tile layer compositing with blend modes into a cached composite.
//!
//! Each dirty tile is rebuilt bottom to top: one pass per contributing
//! layer, reading the result so far from one scratch texture and writing the
//! other, and the last pass writes the composite tile that the display pass
//! shows. Scratch textures are half-float so many layers don't band.

use std::collections::HashMap;

use mpaint_core::TILE_SIZE;

use crate::context::GpuContext;
use crate::pipelines::{LAYER_FORMAT, STROKE_FORMAT};
use crate::pool::{Slot, TilePool};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CompositeUniform {
    idx: [i32; 4],
    f: [f32; 4],
    bg: [f32; 4],
    origin: [f32; 4],
    /// Inverse layer transform a, b, c, d (canvas to source).
    xf_m: [f32; 4],
    /// tx, ty, 1 if the layer is shown transformed, 1 if that is a lifted
    /// selection over the rest of the layer.
    xf_t: [f32; 4],
    /// Clip base array index (-1: no base paint here), 1 if clipped, 1 if
    /// alpha locked, mask array index (-1: none).
    clip: [i32; 4],
    /// Onion skin tint (rgb) and amount; display only.
    tint: [f32; 4],
}

/// One layer's part in a tile.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LayerPass {
    pub layer: Option<Slot>,
    /// The live stroke on this layer: its tile, opacity and grain
    /// (strength, scale).
    pub stroke: Option<(Slot, f32, (f32, f32))>,
    pub mode: u32,
    pub opacity: f32,
    /// The layer is being transformed: read it from the transform source
    /// through this map from canvas to source pixels (a, b, c, d, tx, ty).
    pub transformed: Option<[f32; 6]>,
    /// The transformed part is a lifted selection, drawn over the layer's
    /// own tiles (what was left behind).
    pub lifted: bool,
    /// A clipping mask: shown only through the alpha of this tile of its
    /// base layer.
    pub clip: Option<Slot>,
    /// A layer mask: hidden by the alpha of this tile of its mask layer.
    pub mask: Option<Slot>,
    /// The live stroke keeps the layer's alpha.
    pub alpha_locked: bool,
    /// Onion skin tint (rgb) and amount (0 = none).
    pub tint: [f32; 4],
}

/// Rebuild one composite tile from its layers.
pub(crate) struct TileJob {
    pub target: Slot,
    /// Top-left of the tile in canvas pixels.
    pub origin: [f32; 2],
    pub passes: Vec<LayerPass>,
}

pub(crate) struct Compositor {
    to_scratch: wgpu::RenderPipeline,
    to_target: wgpu::RenderPipeline,
    below_groups: [wgpu::BindGroup; 2],
    below_bgl: wgpu::BindGroupLayout,
    grain: wgpu::TextureView,
    /// The layer being transformed, and the adjustment tables.
    source: Option<wgpu::TextureView>,
    luts: wgpu::TextureView,
    dummy_source: wgpu::TextureView,
    scratch_views: [wgpu::TextureView; 2],
    array_bgl: wgpu::BindGroupLayout,
    /// A layer page and the page of its clip base.
    pair_bgl: wgpu::BindGroupLayout,
    uniform_bgl: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    uniform_group: wgpu::BindGroup,
    layer_groups: HashMap<(u32, u32, u32), wgpu::BindGroup>,
    stroke_groups: Vec<wgpu::BindGroup>,
    dummy_stroke_group: wgpu::BindGroup,
    align: u64,
}

fn texture_entry(binding: u32, dim: wgpu::TextureViewDimension) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: dim,
            multisampled: false,
        },
        count: None,
    }
}

impl Compositor {
    pub fn new(device: &wgpu::Device, align: u64, grain: &wgpu::TextureView) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mpaint composite.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/composite.wgsl").into()),
        });
        let below_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint composite below"),
            entries: &[
                texture_entry(0, wgpu::TextureViewDimension::D2),
                texture_entry(1, wgpu::TextureViewDimension::D2),
                texture_entry(2, wgpu::TextureViewDimension::D2),
                texture_entry(3, wgpu::TextureViewDimension::D2),
            ],
        });
        let array_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint composite tiles"),
            entries: &[texture_entry(0, wgpu::TextureViewDimension::D2Array)],
        });
        let pair_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint composite layer tiles"),
            entries: &[
                texture_entry(0, wgpu::TextureViewDimension::D2Array),
                texture_entry(1, wgpu::TextureViewDimension::D2Array),
                texture_entry(2, wgpu::TextureViewDimension::D2Array),
            ],
        });
        let uniform_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mpaint composite uniform"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mpaint composite"),
            bind_group_layouts: &[
                Some(&below_bgl),
                Some(&pair_bgl),
                Some(&array_bgl),
                Some(&uniform_bgl),
            ],
            immediate_size: 0,
        });
        let pipeline = |format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mpaint composite"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_full"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_composite"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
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
        let scratch = |label| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: TILE_SIZE,
                    height: TILE_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: STROKE_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let s0 = scratch("mpaint composite scratch 0").create_view(&Default::default());
        let s1 = scratch("mpaint composite scratch 1").create_view(&Default::default());
        let dummy_source = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("mpaint transform source dummy"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: LAYER_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let below_groups = Self::below_groups(
            device,
            &below_bgl,
            [&s0, &s1],
            [grain, &dummy_source, &dummy_source],
        );
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint composite uniforms"),
            size: align * 64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let uniform_group = Self::uniform_group(device, &uniform_bgl, &uniforms);
        let dummy = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mpaint composite dummy"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 2,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: STROKE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
        });
        let dummy_view = dummy.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let dummy_stroke_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mpaint composite dummy"),
            layout: &array_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&dummy_view),
            }],
        });
        Self {
            to_scratch: pipeline(STROKE_FORMAT),
            to_target: pipeline(LAYER_FORMAT),
            below_groups,
            below_bgl,
            grain: grain.clone(),
            source: None,
            luts: dummy_source.clone(),
            dummy_source,
            scratch_views: [s0, s1],
            array_bgl,
            pair_bgl,
            uniform_bgl,
            uniforms,
            uniform_group,
            layer_groups: HashMap::new(),
            stroke_groups: Vec::new(),
            dummy_stroke_group,
            align,
        }
    }

    fn below_groups(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        scratch: [&wgpu::TextureView; 2],
        [grain, source, luts]: [&wgpu::TextureView; 3],
    ) -> [wgpu::BindGroup; 2] {
        scratch.map(|v| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint composite below"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(v),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(grain),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(luts),
                    },
                ],
            })
        })
    }

    /// Sets the full-canvas copy of a layer being transformed (None when
    /// no transform is in progress).
    pub fn set_transform_source(
        &mut self,
        device: &wgpu::Device,
        source: Option<&wgpu::TextureView>,
    ) {
        self.source = source.cloned();
        self.rebuild_below(device);
    }

    /// Sets the adjustment layers' look-up tables, one below the other.
    pub fn set_luts(&mut self, device: &wgpu::Device, luts: wgpu::TextureView) {
        self.luts = luts;
        self.rebuild_below(device);
    }

    fn rebuild_below(&mut self, device: &wgpu::Device) {
        let [s0, s1] = &self.scratch_views;
        self.below_groups = Self::below_groups(
            device,
            &self.below_bgl,
            [s0, s1],
            [
                &self.grain,
                self.source.as_ref().unwrap_or(&self.dummy_source),
                &self.luts,
            ],
        );
    }

    fn uniform_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mpaint composite uniform"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(std::mem::size_of::<CompositeUniform>() as u64),
                }),
            }],
        })
    }

    fn refresh_stroke_groups(&mut self, device: &wgpu::Device, strokes: &TilePool) {
        let groups = &mut self.stroke_groups;
        while groups.len() < strokes.pages().len() {
            let Some(page) = strokes.page(groups.len() as u32) else {
                break;
            };
            groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint composite page"),
                layout: &self.array_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&page.array_view),
                }],
            }));
        }
    }

    /// The bind group for a layer page and the page of its clip base (the
    /// same page when there is none), made when first needed.
    fn layer_group(
        &mut self,
        device: &wgpu::Device,
        layers: &TilePool,
        page: u32,
        clip_page: u32,
        mask_page: u32,
    ) -> Option<&wgpu::BindGroup> {
        let key = (page, clip_page, mask_page);
        if !self.layer_groups.contains_key(&key) {
            let a = layers.page(page)?;
            let b = layers.page(clip_page)?;
            let m = layers.page(mask_page)?;
            let g = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint composite layer page"),
                layout: &self.pair_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&a.array_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&b.array_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&m.array_view),
                    },
                ],
            });
            self.layer_groups.insert(key, g);
        }
        self.layer_groups.get(&key)
    }

    /// Records every job into `enc`. `background` is premultiplied.
    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        ctx: &GpuContext,
        enc: &mut wgpu::CommandEncoder,
        jobs: &[TileJob],
        layers: &TilePool,
        strokes: &TilePool,
        composite: &TilePool,
        background: [f32; 4],
    ) {
        let device = &ctx.device;
        self.refresh_stroke_groups(device, strokes);
        // One uniform per pass.
        let mut bytes: Vec<u8> = Vec::new();
        for job in jobs {
            for (i, p) in job.passes.iter().enumerate() {
                let u = CompositeUniform {
                    idx: [
                        p.layer.map_or(-1, |s| s.layer as i32),
                        p.stroke.map_or(-1, |(s, _, _)| s.layer as i32),
                        p.mode as i32,
                        i32::from(i == 0),
                    ],
                    f: [
                        p.opacity,
                        p.stroke.map_or(0.0, |(_, o, _)| o),
                        p.stroke.map_or(0.0, |(_, _, g)| g.0),
                        p.stroke.map_or(1.0, |(_, _, g)| g.1),
                    ],
                    bg: background,
                    origin: [job.origin[0], job.origin[1], 0.0, 0.0],
                    xf_m: p
                        .transformed
                        .map_or([1.0, 0.0, 0.0, 1.0], |m| [m[0], m[1], m[2], m[3]]),
                    xf_t: p.transformed.map_or([0.0; 4], |m| {
                        [m[4], m[5], 1.0, if p.lifted { 1.0 } else { 0.0 }]
                    }),
                    clip: [
                        p.clip.map_or(-1, |s| s.layer as i32),
                        i32::from(p.clip.is_some()),
                        i32::from(p.alpha_locked),
                        p.mask.map_or(-1, |s| s.layer as i32),
                    ],
                    tint: p.tint,
                };
                bytes.extend_from_slice(bytemuck::bytes_of(&u));
                bytes.resize(bytes.len().next_multiple_of(self.align as usize), 0);
            }
        }
        if bytes.is_empty() {
            return;
        }
        if bytes.len() as u64 > self.uniforms.size() {
            self.uniforms = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mpaint composite uniforms"),
                size: (bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.uniform_group = Self::uniform_group(device, &self.uniform_bgl, &self.uniforms);
        }
        ctx.queue.write_buffer(&self.uniforms, 0, &bytes);

        let mut offset = 0u32;
        for job in jobs {
            let Some(target_view) = composite.view(job.target) else {
                offset += (job.passes.len() as u64 * self.align) as u32;
                continue;
            };
            let n = job.passes.len();
            for (i, p) in job.passes.iter().enumerate() {
                let last = i + 1 == n;
                // Pass i reads scratch (i+1)%2 and writes scratch i%2.
                let (write, read) = if i % 2 == 0 { (0, 1) } else { (1, 0) };
                let view = if last {
                    target_view
                } else {
                    let [s0, s1] = &self.scratch_views;
                    if write == 0 { s0 } else { s1 }
                };
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mpaint composite"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(if last {
                    &self.to_target
                } else {
                    &self.to_scratch
                });
                let [b0, b1] = &self.below_groups;
                pass.set_bind_group(0, if read == 0 { b0 } else { b1 }, &[]);
                let page = p.layer.map_or(0, |s| s.page);
                let clip_page = p.clip.map_or(page, |s| s.page);
                let mask_page = p.mask.map_or(page, |s| s.page);
                let Some(layer_group) =
                    self.layer_group(device, layers, page, clip_page, mask_page)
                else {
                    continue;
                };
                pass.set_bind_group(1, layer_group, &[]);
                let stroke_group = p
                    .stroke
                    .and_then(|(s, _, _)| self.stroke_groups.get(s.page as usize))
                    .unwrap_or(&self.dummy_stroke_group);
                pass.set_bind_group(2, stroke_group, &[]);
                pass.set_bind_group(3, &self.uniform_group, &[offset]);
                pass.draw(0..3, 0..1);
                offset += self.align as u32;
            }
        }
    }
}
