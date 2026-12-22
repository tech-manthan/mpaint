//! A canvas on the GPU: tiled layers, the stroke buffer and the display pass.

use std::collections::{BTreeMap, HashMap};

use mpaint_core::{Color, Dab, Rect, TILE_SIZE, TileCoord, ViewTransform};

use crate::GpuError;
use crate::context::GpuContext;
use crate::pipelines::{
    LAYER_FORMAT, MergeUniform, Pipelines, STROKE_FORMAT, TileDraw, TileUniform, ViewUniform,
};
use crate::pool::{Slot, TilePool};

/// Largest canvas side the engine accepts.
pub const MAX_CANVAS_SIDE: u32 = 16_384;

/// A growable GPU buffer that is rewritten every use.
struct GrowBuffer {
    label: &'static str,
    usage: wgpu::BufferUsages,
    buffer: wgpu::Buffer,
    /// Bumped when the buffer is replaced, so bind groups know to rebuild.
    generation: u64,
}

impl GrowBuffer {
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        usage: wgpu::BufferUsages,
        size: u64,
    ) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST;
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage,
            mapped_at_creation: false,
        });
        Self {
            label,
            usage,
            buffer,
            generation: 0,
        }
    }

    fn write(&mut self, ctx: &GpuContext, data: &[u8]) {
        let need = (data.len() as u64).max(16);
        if need > self.buffer.size() {
            let size = need.next_power_of_two();
            self.buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(self.label),
                size,
                usage: self.usage,
                mapped_at_creation: false,
            });
            self.generation += 1;
        }
        if !data.is_empty() {
            ctx.queue.write_buffer(&self.buffer, 0, data);
        }
    }
}

struct GpuLayer {
    tiles: HashMap<TileCoord, Slot>,
    opacity: f32,
    visible: bool,
}

/// Where the display pass draws.
pub enum RenderTarget {
    /// A platform surface (an Android `Surface`, a window). Presented after drawing.
    Surface {
        surface: wgpu::Surface<'static>,
        config: wgpu::SurfaceConfiguration,
    },
    /// A texture the platform already shows (an iOS `IOSurface`), or an offscreen one.
    Texture {
        texture: wgpu::Texture,
        view: wgpu::TextureView,
    },
}

impl RenderTarget {
    /// Configures a surface for drawing, preferring a non-sRGB format because
    /// MPaint's pixels are already gamma-encoded.
    pub fn surface(
        ctx: &GpuContext,
        surface: wgpu::Surface<'static>,
        width: u32,
        height: u32,
    ) -> Result<Self, GpuError> {
        let caps = surface.get_capabilities(&ctx.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.remove_srgb_suffix() == *f)
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| GpuError::Surface("the surface offers no formats".into()))?;
        let view_format = format.remove_srgb_suffix();
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Auto)
        };
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: width.max(1),
            height: height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            color_space: wgpu::SurfaceColorSpace::Auto,
            view_formats: if view_format == format {
                vec![]
            } else {
                vec![view_format]
            },
        };
        surface.configure(&ctx.device, &config);
        Ok(RenderTarget::Surface { surface, config })
    }

    pub fn texture(texture: wgpu::Texture) -> Self {
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(texture.format().remove_srgb_suffix()),
            ..Default::default()
        });
        RenderTarget::Texture { texture, view }
    }

    pub fn size(&self) -> (u32, u32) {
        match self {
            RenderTarget::Surface { config, .. } => (config.width, config.height),
            RenderTarget::Texture { texture, .. } => (texture.width(), texture.height()),
        }
    }

    pub fn resize(&mut self, ctx: &GpuContext, width: u32, height: u32) {
        if let RenderTarget::Surface { surface, config } = self {
            config.width = width.max(1);
            config.height = height.max(1);
            surface.configure(&ctx.device, config);
        }
    }
}

/// Counters for benchmarks and the debug overlay.
#[derive(Clone, Copy, Debug, Default)]
pub struct GpuStats {
    pub layer_tiles: u32,
    pub stroke_tiles: u32,
    pub gpu_bytes: u64,
    pub dabs_stamped: u64,
    pub frames: u64,
}

/// A canvas whose pixels live on the GPU.
pub struct GpuCanvas {
    width: u32,
    height: u32,
    background: Color,
    desk: Color,
    pipelines: Pipelines,
    layer_pool: TilePool,
    stroke_pool: TilePool,
    layers: Vec<GpuLayer>,
    stroke: HashMap<TileCoord, Slot>,
    stroke_layer: Option<usize>,
    stroke_opacity: f32,
    align: u64,
    dab_buf: GrowBuffer,
    tile_uniforms: GrowBuffer,
    merge_uniforms: GrowBuffer,
    draw_buf: GrowBuffer,
    view_uniform: wgpu::Buffer,
    view_bind_group: wgpu::BindGroup,
    stamp_bind_group: Option<(u64, wgpu::BindGroup)>,
    layer_page_groups: Vec<wgpu::BindGroup>,
    stroke_page_groups: Vec<wgpu::BindGroup>,
    stats: GpuStats,
}

impl GpuCanvas {
    pub fn new(
        ctx: &GpuContext,
        width: u32,
        height: u32,
        background: Color,
    ) -> Result<Self, GpuError> {
        let max =
            MAX_CANVAS_SIDE.min(ctx.device.limits().max_texture_dimension_2d.max(TILE_SIZE) * 8);
        if width == 0 || height == 0 || width > max || height > max {
            return Err(GpuError::CanvasSize(width, height, max));
        }
        let device = &ctx.device;
        let (gw, gh) = TileCoord::grid_size(width, height);
        let grid = gw * gh;
        let pipelines = Pipelines::new(device);
        let align = u64::from(device.limits().min_uniform_buffer_offset_alignment).max(256);
        let view_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint view"),
            size: std::mem::size_of::<ViewUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let view_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mpaint view"),
            layout: &pipelines.view_bgl,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_uniform.as_entire_binding(),
            }],
        });
        let mut canvas = Self {
            width,
            height,
            background: background.sanitized(),
            desk: Color::rgba(0.16, 0.16, 0.17, 1.0),
            layer_pool: TilePool::new("mpaint layer tiles", LAYER_FORMAT, grid * 64),
            stroke_pool: TilePool::new("mpaint stroke tiles", STROKE_FORMAT, grid),
            pipelines,
            layers: Vec::new(),
            stroke: HashMap::new(),
            stroke_layer: None,
            stroke_opacity: 1.0,
            align,
            dab_buf: GrowBuffer::new(device, "mpaint dabs", wgpu::BufferUsages::VERTEX, 64 * 1024),
            tile_uniforms: GrowBuffer::new(
                device,
                "mpaint tile uniforms",
                wgpu::BufferUsages::UNIFORM,
                align * 16,
            ),
            merge_uniforms: GrowBuffer::new(
                device,
                "mpaint merge uniforms",
                wgpu::BufferUsages::UNIFORM,
                align * 16,
            ),
            draw_buf: GrowBuffer::new(
                device,
                "mpaint tile draws",
                wgpu::BufferUsages::VERTEX,
                64 * 1024,
            ),
            view_uniform,
            view_bind_group,
            stamp_bind_group: None,
            layer_page_groups: Vec::new(),
            stroke_page_groups: Vec::new(),
            stats: GpuStats::default(),
        };
        // One page up front, so the display pass always has a texture to bind.
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint init"),
        });
        if let Some(slot) = canvas.layer_pool.alloc(device, &mut enc) {
            canvas.layer_pool.release(slot);
        }
        ctx.queue.submit([enc.finish()]);
        canvas.add_layer();
        Ok(canvas)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn background(&self) -> Color {
        self.background
    }

    pub fn set_desk_color(&mut self, c: Color) {
        self.desk = c.sanitized();
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    /// Adds an empty layer on top and returns its index.
    pub fn add_layer(&mut self) -> usize {
        self.layers.push(GpuLayer {
            tiles: HashMap::new(),
            opacity: 1.0,
            visible: true,
        });
        self.layers.len() - 1
    }

    pub fn set_layer_opacity(&mut self, layer: usize, opacity: f32) {
        if let Some(l) = self.layers.get_mut(layer) {
            l.opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
    }

    pub fn set_layer_visible(&mut self, layer: usize, visible: bool) {
        if let Some(l) = self.layers.get_mut(layer) {
            l.visible = visible;
        }
    }

    /// Frees every tile of a layer.
    pub fn clear_layer(&mut self, layer: usize) {
        if let Some(l) = self.layers.get_mut(layer) {
            for (_, slot) in l.tiles.drain() {
                self.layer_pool.release(slot);
            }
        }
    }

    pub fn stats(&self) -> GpuStats {
        GpuStats {
            layer_tiles: self.layer_pool.used(),
            stroke_tiles: self.stroke_pool.used(),
            gpu_bytes: self.layer_pool.bytes() + self.stroke_pool.bytes(),
            ..self.stats
        }
    }

    fn canvas_rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width as f32, self.height as f32)
    }

    /// Starts a stroke on `layer`. A stroke already in progress is cancelled.
    pub fn begin_stroke(&mut self, layer: usize, opacity: f32) {
        self.cancel_stroke();
        if layer < self.layers.len() {
            self.stroke_layer = Some(layer);
            self.stroke_opacity = if opacity.is_finite() {
                opacity.clamp(0.0, 1.0)
            } else {
                1.0
            };
        }
    }

    pub fn is_stroking(&self) -> bool {
        self.stroke_layer.is_some()
    }

    /// Drops the stroke in progress without merging it.
    pub fn cancel_stroke(&mut self) {
        for (_, slot) in self.stroke.drain() {
            self.stroke_pool.release(slot);
        }
        self.stroke_layer = None;
    }

    /// Stamps dabs into the stroke buffer. Returns how many tiles were touched.
    pub fn stamp(&mut self, ctx: &GpuContext, dabs: &[Dab]) -> usize {
        if self.stroke_layer.is_none() || dabs.is_empty() {
            return 0;
        }
        let canvas = self.canvas_rect();
        let mut per_tile: BTreeMap<TileCoord, Vec<Dab>> = BTreeMap::new();
        for d in dabs {
            let b = d.bounds().intersect(&canvas);
            for tc in TileCoord::covering(&b) {
                per_tile.entry(tc).or_default().push(*d);
            }
        }
        if per_tile.is_empty() {
            return 0;
        }
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint stamp"),
        });
        let mut dab_bytes: Vec<u8> = Vec::new();
        let mut uniforms: Vec<u8> = Vec::new();
        let mut jobs: Vec<(Slot, u32, std::ops::Range<u32>)> = Vec::new();
        for (tc, list) in &per_tile {
            let slot = match self.stroke.get(tc) {
                Some(s) => *s,
                None => match self.stroke_pool.alloc(device, &mut enc) {
                    Some(s) => {
                        self.stroke.insert(*tc, s);
                        s
                    }
                    None => {
                        log::warn!("mpaint-gpu: stroke tile pool full");
                        continue;
                    }
                },
            };
            let start = (dab_bytes.len() / std::mem::size_of::<Dab>()) as u32;
            dab_bytes.extend_from_slice(bytemuck::cast_slice(list));
            let end = start + list.len() as u32;
            let offset = uniforms.len() as u32;
            let (ox, oy) = tc.origin();
            let u = TileUniform {
                origin: [ox as f32, oy as f32],
                _pad: [0.0; 2],
            };
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            jobs.push((slot, offset, start..end));
        }
        self.dab_buf.write(ctx, &dab_bytes);
        self.tile_uniforms.write(ctx, &uniforms);
        let generation = self.tile_uniforms.generation;
        if self
            .stamp_bind_group
            .as_ref()
            .is_none_or(|(g, _)| *g != generation)
        {
            let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mpaint stamp"),
                layout: &self.pipelines.stamp_bgl,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: &self.tile_uniforms.buffer,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<TileUniform>() as u64),
                    }),
                }],
            });
            self.stamp_bind_group = Some((generation, bg));
        }
        let Some((_, stamp_bg)) = &self.stamp_bind_group else {
            return 0;
        };
        for (slot, offset, range) in &jobs {
            let Some(view) = self.stroke_pool.view(*slot) else {
                continue;
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint stamp"),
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
            pass.set_pipeline(&self.pipelines.stamp);
            pass.set_bind_group(0, stamp_bg, &[*offset]);
            pass.set_vertex_buffer(0, self.dab_buf.buffer.slice(..));
            pass.draw(0..4, range.clone());
        }
        ctx.queue.submit([enc.finish()]);
        self.stats.dabs_stamped += dabs.len() as u64;
        jobs.len()
    }

    fn refresh_page_groups(&mut self, device: &wgpu::Device) {
        let make = |pool: &TilePool,
                    groups: &mut Vec<wgpu::BindGroup>,
                    layout: &wgpu::BindGroupLayout,
                    sampler: &wgpu::Sampler| {
            while groups.len() < pool.pages().len() {
                let Some(page) = pool.page(groups.len() as u32) else {
                    break;
                };
                groups.push(device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mpaint page"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&page.array_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                }));
            }
        };
        make(
            &self.layer_pool,
            &mut self.layer_page_groups,
            &self.pipelines.page_bgl,
            &self.pipelines.sampler,
        );
        make(
            &self.stroke_pool,
            &mut self.stroke_page_groups,
            &self.pipelines.page_bgl,
            &self.pipelines.sampler,
        );
    }

    /// Merges the stroke into its layer and returns the tiles it changed.
    pub fn end_stroke(&mut self, ctx: &GpuContext) -> Vec<TileCoord> {
        let Some(layer_index) = self.stroke_layer.take() else {
            return Vec::new();
        };
        let device = &ctx.device;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint merge"),
        });
        let mut stroke: Vec<(TileCoord, Slot)> = self.stroke.drain().collect();
        stroke.sort_by_key(|(tc, _)| *tc);
        let mut uniforms: Vec<u8> = Vec::new();
        let mut jobs: Vec<(Slot, Slot, u32)> = Vec::new();
        let mut touched = Vec::new();
        for (tc, src) in &stroke {
            let Some(layer) = self.layers.get_mut(layer_index) else {
                break;
            };
            let dst = match layer.tiles.get(tc) {
                Some(s) => *s,
                None => match self.layer_pool.alloc(device, &mut enc) {
                    Some(s) => {
                        layer.tiles.insert(*tc, s);
                        s
                    }
                    None => {
                        log::warn!("mpaint-gpu: layer tile pool full");
                        continue;
                    }
                },
            };
            let offset = uniforms.len() as u32;
            let u = MergeUniform {
                layer: [src.layer, 0, 0, 0],
                opacity: [self.stroke_opacity, 0.0, 0.0, 0.0],
            };
            uniforms.extend_from_slice(bytemuck::bytes_of(&u));
            uniforms.resize(uniforms.len().next_multiple_of(self.align as usize), 0);
            jobs.push((*src, dst, offset));
            touched.push(*tc);
        }
        self.merge_uniforms.write(ctx, &uniforms);
        let mut page_groups: HashMap<u32, wgpu::BindGroup> = HashMap::new();
        for (src, dst, offset) in &jobs {
            let Some(page) = self.stroke_pool.page(src.page) else {
                continue;
            };
            let bg = page_groups.entry(src.page).or_insert_with(|| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mpaint merge"),
                    layout: &self.pipelines.merge_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&page.array_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                                buffer: &self.merge_uniforms.buffer,
                                offset: 0,
                                size: wgpu::BufferSize::new(
                                    std::mem::size_of::<MergeUniform>() as u64
                                ),
                            }),
                        },
                    ],
                })
            });
            let Some(view) = self.layer_pool.view(*dst) else {
                continue;
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint merge"),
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
            pass.set_pipeline(&self.pipelines.merge);
            pass.set_bind_group(0, &*bg, &[*offset]);
            pass.draw(0..3, 0..1);
        }
        ctx.queue.submit([enc.finish()]);
        for (_, slot) in stroke {
            self.stroke_pool.release(slot);
        }
        touched
    }

    /// Draws the canvas into `view` (a `width` by `height` target) with the
    /// canvas-to-view transform.
    pub fn draw(
        &mut self,
        ctx: &GpuContext,
        view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
        width: u32,
        height: u32,
        transform: &ViewTransform,
    ) {
        let device = &ctx.device;
        self.refresh_page_groups(device);
        let u = ViewUniform {
            m: [transform.a, transform.b, transform.c, transform.d],
            t_size: [
                transform.tx,
                transform.ty,
                width.max(1) as f32,
                height.max(1) as f32,
            ],
        };
        ctx.queue
            .write_buffer(&self.view_uniform, 0, bytemuck::bytes_of(&u));

        // Build every draw in order: (from stroke pool?, page, instances).
        let mut batches: Vec<(bool, u32, std::ops::Range<u32>)> = Vec::new();
        let mut draws: Vec<TileDraw> = Vec::new();
        let mut push_batch =
            |draws: &mut Vec<TileDraw>, stroke: bool, page: u32, items: Vec<TileDraw>| {
                if items.is_empty() {
                    return;
                }
                let start = draws.len() as u32;
                draws.extend(items);
                batches.push((stroke, page, start..draws.len() as u32));
            };
        let bg = self.background.premultiplied();
        push_batch(
            &mut draws,
            false,
            0,
            vec![TileDraw {
                rect: [0.0, 0.0, self.width as f32, self.height as f32],
                params: [0.0, 1.0, 1.0, 0.0],
                uv: [1.0, 1.0, 0.0, 0.0],
                color: bg,
            }],
        );
        let (w, h) = (self.width as f32, self.height as f32);
        let tile_draw = |tc: &TileCoord, slot: &Slot, opacity: f32| {
            let r = tc.rect();
            TileDraw {
                rect: [r.min.x, r.min.y, r.max.x, r.max.y],
                params: [slot.layer as f32, opacity, 0.0, 0.0],
                uv: [1.0, 1.0, 0.0, 0.0],
                color: [0.0; 4],
            }
            .clipped(w, h)
        };
        for (li, layer) in self.layers.iter().enumerate() {
            if !layer.visible {
                continue;
            }
            let mut by_page: BTreeMap<u32, Vec<TileDraw>> = BTreeMap::new();
            for (tc, slot) in &layer.tiles {
                by_page
                    .entry(slot.page)
                    .or_default()
                    .push(tile_draw(tc, slot, layer.opacity));
            }
            for (page, items) in by_page {
                push_batch(&mut draws, false, page, items);
            }
            if self.stroke_layer == Some(li) {
                let mut by_page: BTreeMap<u32, Vec<TileDraw>> = BTreeMap::new();
                for (tc, slot) in &self.stroke {
                    by_page.entry(slot.page).or_default().push(tile_draw(
                        tc,
                        slot,
                        self.stroke_opacity * layer.opacity,
                    ));
                }
                for (page, items) in by_page {
                    push_batch(&mut draws, true, page, items);
                }
            }
        }
        self.draw_buf.write(ctx, bytemuck::cast_slice(&draws));
        let pipeline = self.pipelines.display(device, format).clone();
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("mpaint display"),
        });
        {
            let d = self.desk;
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint display"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: f64::from(d.r),
                            g: f64::from(d.g),
                            b: f64::from(d.b),
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &self.view_bind_group, &[]);
            pass.set_vertex_buffer(0, self.draw_buf.buffer.slice(..));
            for (stroke, page, range) in &batches {
                let groups = if *stroke {
                    &self.stroke_page_groups
                } else {
                    &self.layer_page_groups
                };
                let Some(group) = groups.get(*page as usize) else {
                    continue;
                };
                pass.set_bind_group(1, group, &[]);
                pass.draw(0..4, range.clone());
            }
        }
        ctx.queue.submit([enc.finish()]);
        self.stats.frames += 1;
    }

    /// Draws into a render target and presents it if it is a surface.
    /// Returns `false` when the frame was skipped (surface not ready).
    pub fn present(
        &mut self,
        ctx: &GpuContext,
        target: &mut RenderTarget,
        transform: &ViewTransform,
    ) -> bool {
        match target {
            RenderTarget::Texture { texture, view } => {
                let (w, h) = (texture.width(), texture.height());
                let format = texture.format().remove_srgb_suffix();
                self.draw(ctx, view, format, w, h, transform);
                true
            }
            RenderTarget::Surface { surface, config } => {
                let frame = match surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(f)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                    wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                        surface.configure(&ctx.device, config);
                        return false;
                    }
                    _ => return false,
                };
                let format = config.format.remove_srgb_suffix();
                let view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
                    format: Some(format),
                    ..Default::default()
                });
                self.draw(ctx, &view, format, config.width, config.height, transform);
                ctx.queue.present(frame);
                true
            }
        }
    }

    /// Reads the whole canvas back as straight RGBA8, row by row. Slow; for
    /// tests, thumbnails and export.
    pub fn read_pixels(&mut self, ctx: &GpuContext) -> Result<Vec<u8>, GpuError> {
        let (w, h) = (self.width, self.height);
        let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mpaint readback"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: LAYER_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let desk = self.desk;
        self.desk = self.background;
        self.draw(ctx, &view, LAYER_FORMAT, w, h, &ViewTransform::IDENTITY);
        self.desk = desk;
        let row = u64::from(w) * 4;
        let padded = row.next_multiple_of(u64::from(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT));
        let buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("mpaint readback"),
            size: padded * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = ctx.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded as u32),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        ctx.queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buffer.map_async(wgpu::MapMode::Read, .., move |r| {
            let _ = tx.send(r);
        });
        ctx.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        rx.recv()
            .map_err(|e| GpuError::Readback(e.to_string()))?
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let data = buffer
            .get_mapped_range(..)
            .map_err(|e| GpuError::Readback(e.to_string()))?;
        let mut out = Vec::with_capacity((row * u64::from(h)) as usize);
        for y in 0..h as usize {
            let start = y * padded as usize;
            if let Some(r) = data.get(start..start + row as usize) {
                out.extend_from_slice(r);
            }
        }
        Ok(out)
    }
}

impl TileDraw {
    /// Cuts a tile rect to the canvas edge and shrinks the UV range to match,
    /// so the last row and column of tiles never draw past the canvas.
    fn clipped(mut self, w: f32, h: f32) -> TileDraw {
        let s = TILE_SIZE as f32;
        let [x0, y0, x1, y1] = self.rect;
        let cx1 = x1.min(w);
        let cy1 = y1.min(h);
        self.rect = [x0, y0, cx1, cy1];
        self.uv = [
            ((cx1 - x0) / s).clamp(0.0, 1.0),
            ((cy1 - y0) / s).clamp(0.0, 1.0),
            0.0,
            0.0,
        ];
        self
    }
}
