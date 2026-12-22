//! iPhone, iPad and Mac: draw straight into `IOSurface`s that the Flutter
//! plugin hands to Flutter as `CVPixelBuffer`s, so frames reach the screen
//! with no copy.

use std::ffi::c_void;

use mpaint::Target;
use mpaint::wgpu;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_io_surface::IOSurfaceRef;
use objc2_metal::{
    MTLDevice, MTLPixelFormat, MTLStorageMode, MTLTexture, MTLTextureDescriptor, MTLTextureType,
    MTLTextureUsage,
};

use crate::api::{MpCanvas, canvas_ref, guard, set_error};

fn wrap_iosurface(
    device: &wgpu::Device,
    raw: &ProtocolObject<dyn MTLDevice>,
    surface: &IOSurfaceRef,
    width: u32,
    height: u32,
) -> Option<wgpu::Texture> {
    // SAFETY: plain descriptor setup.
    let desc = unsafe {
        MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
            MTLPixelFormat::BGRA8Unorm,
            width as usize,
            height as usize,
            false,
        )
    };
    desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    desc.setStorageMode(MTLStorageMode::Shared);
    let mtl: Retained<ProtocolObject<dyn MTLTexture>> =
        raw.newTextureWithDescriptor_iosurface_plane(&desc, surface, 0)?;
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    // SAFETY: the Metal texture was made on this device with the format,
    // size and usage given here.
    let hal = unsafe {
        wgpu::hal::metal::Device::texture_from_raw(
            mtl,
            wgpu::TextureFormat::Bgra8Unorm,
            MTLTextureType::Type2D,
            1,
            1,
            wgpu::hal::CopyExtent {
                width,
                height,
                depth: 1,
            },
            None,
        )
    };
    let desc = wgpu::TextureDescriptor {
        label: Some("mpaint iosurface"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Bgra8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
        texture_binding_view_dimension: None,
    };
    // SAFETY: as above; the contents are undefined until the first frame,
    // which clears the whole target.
    Some(unsafe {
        device.create_texture_from_hal::<wgpu::hal::api::Metal>(
            hal,
            &desc,
            wgpu::TextureUses::UNINITIALIZED,
            false,
        )
    })
}

/// Attaches `count` IOSurfaces (BGRA, `width` by `height`) as a ring of
/// targets. The engine draws into them in turn and calls the frame callback
/// with the index drawn. The caller keeps the IOSurfaces alive until
/// `mpaint_canvas_detach` returns.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mpaint_canvas_attach_iosurfaces(
    canvas: *const MpCanvas,
    surfaces: *const *mut c_void,
    count: u32,
    width: u32,
    height: u32,
) -> bool {
    guard(false, || {
        let Some(c) = (unsafe { canvas_ref(canvas) }) else {
            return false;
        };
        if surfaces.is_null() || count == 0 || count > 8 || width == 0 || height == 0 {
            set_error("bad IOSurface list");
            return false;
        }
        // SAFETY: the caller gives `count` IOSurfaceRef pointers.
        let list = unsafe { std::slice::from_raw_parts(surfaces, count as usize) };
        let device = &c.engine.gpu().device;
        // SAFETY: only used to read the raw MTLDevice.
        let Some(hal_device) = (unsafe { device.as_hal::<wgpu::hal::api::Metal>() }) else {
            set_error("the GPU is not using Metal");
            return false;
        };
        let raw = hal_device.raw_device();
        let mut textures = Vec::with_capacity(list.len());
        for ptr in list {
            // SAFETY: each pointer is a live IOSurfaceRef.
            let Some(surface) = (unsafe { ptr.cast::<IOSurfaceRef>().as_ref() }) else {
                set_error("null IOSurface");
                return false;
            };
            match wrap_iosurface(device, raw, surface, width, height) {
                Some(t) => textures.push(t),
                None => {
                    set_error("Metal could not wrap the IOSurface");
                    return false;
                }
            }
        }
        drop(hal_device);
        c.canvas.detach();
        c.canvas.attach(Target::Textures(textures));
        true
    })
}
