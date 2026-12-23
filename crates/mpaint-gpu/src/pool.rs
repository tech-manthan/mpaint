//! A pool of tile-sized texture slots, kept as pages of 2D texture arrays.

use mpaint_core::TILE_SIZE;

/// Tiles per page (array layers per texture).
pub(crate) const PAGE_LAYERS: u32 = 64;

/// Where one tile lives: which page, which array layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Slot {
    pub page: u32,
    pub layer: u32,
}

pub(crate) struct Page {
    pub texture: wgpu::Texture,
    /// The whole array, for sampling.
    pub array_view: wgpu::TextureView,
    /// One view per layer, for drawing into.
    pub layer_views: Vec<wgpu::TextureView>,
}

pub(crate) struct TilePool {
    label: &'static str,
    format: wgpu::TextureFormat,
    pages: Vec<Page>,
    free: Vec<Slot>,
    max_pages: u32,
    used: u32,
}

impl TilePool {
    pub fn new(label: &'static str, format: wgpu::TextureFormat, max_tiles: u32) -> Self {
        Self {
            label,
            format,
            pages: Vec::new(),
            free: Vec::new(),
            max_pages: max_tiles.div_ceil(PAGE_LAYERS).max(1),
            used: 0,
        }
    }

    pub fn page(&self, index: u32) -> Option<&Page> {
        self.pages.get(index as usize)
    }

    pub fn pages(&self) -> &[Page] {
        &self.pages
    }

    pub fn used(&self) -> u32 {
        self.used
    }

    /// Bytes of GPU memory the pool holds.
    /// Bytes of the tiles in use.
    pub fn used_bytes(&self) -> u64 {
        let px = u64::from(TILE_SIZE) * u64::from(TILE_SIZE);
        let bpp = u64::from(self.format.block_copy_size(None).unwrap_or(4));
        u64::from(self.used) * px * bpp
    }

    pub fn bytes(&self) -> u64 {
        let px = u64::from(TILE_SIZE) * u64::from(TILE_SIZE);
        let bpp = u64::from(self.format.block_copy_size(None).unwrap_or(4));
        self.pages.len() as u64 * u64::from(PAGE_LAYERS) * px * bpp
    }

    fn add_page(&mut self, device: &wgpu::Device) -> bool {
        if self.pages.len() as u32 >= self.max_pages {
            return false;
        }
        let index = self.pages.len() as u32;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(self.label),
            size: wgpu::Extent3d {
                width: TILE_SIZE,
                height: TILE_SIZE,
                depth_or_array_layers: PAGE_LAYERS,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(wgpu::TextureViewDimension::D2Array),
        });
        let array_view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some(self.label),
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            array_layer_count: Some(PAGE_LAYERS),
            ..Default::default()
        });
        let layer_views = (0..PAGE_LAYERS)
            .map(|l| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    label: Some(self.label),
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: l,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        self.pages.push(Page {
            texture,
            array_view,
            layer_views,
        });
        // Hand out low layers first.
        self.free.extend(
            (0..PAGE_LAYERS)
                .rev()
                .map(|layer| Slot { page: index, layer }),
        );
        true
    }

    /// Takes a free slot and records a clear for it in `encoder`, so a new
    /// tile never shows old memory (a known Intel DirectX 12 driver issue).
    pub fn alloc(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
    ) -> Option<Slot> {
        if self.free.is_empty() && !self.add_page(device) {
            return None;
        }
        let slot = self.free.pop()?;
        if let Some(view) = self.view(slot) {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mpaint clear tile"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        self.used += 1;
        Some(slot)
    }

    pub fn release(&mut self, slot: Slot) {
        self.used = self.used.saturating_sub(1);
        self.free.push(slot);
    }

    pub fn view(&self, slot: Slot) -> Option<&wgpu::TextureView> {
        self.pages
            .get(slot.page as usize)
            .and_then(|p| p.layer_views.get(slot.layer as usize))
    }
}
