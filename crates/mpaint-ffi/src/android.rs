//! Android: draw straight into the `Surface` that Flutter's `SurfaceProducer`
//! gives the plugin, so frames reach the screen with no copy.

use std::ptr::NonNull;

use jni::JNIEnv;
use jni::objects::{JClass, JObject};
use jni::sys::{jboolean, jint, jlong};
use mpaint::Target;
use mpaint::wgpu;
use raw_window_handle::{
    AndroidDisplayHandle, AndroidNdkWindowHandle, RawDisplayHandle, RawWindowHandle,
};

use crate::api::{MpCanvas, canvas_ref, guard, set_error};

pub(crate) fn init_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag("mpaint")
            .with_max_level(log::LevelFilter::Info),
    );
}

/// An `ANativeWindow` reference, released when dropped.
pub(crate) struct NativeWindow(NonNull<ndk_sys::ANativeWindow>);

// SAFETY: ANativeWindow is reference counted and thread safe.
unsafe impl Send for NativeWindow {}

impl Drop for NativeWindow {
    fn drop(&mut self) {
        // SAFETY: we hold one reference, from ANativeWindow_fromSurface.
        unsafe { ndk_sys::ANativeWindow_release(self.0.as_ptr()) };
    }
}

/// Called from `MpaintPlugin.nativeAttachSurface(long, Surface, int, int)`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_mpaint_mpaint_MpaintPlugin_nativeAttachSurface(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    canvas: jlong,
    surface: JObject<'_>,
    width: jint,
    height: jint,
) -> jboolean {
    guard(0, || {
        // SAFETY: the plugin passes the pointer it got from mpaint_canvas_new.
        let Some(c) = (unsafe { canvas_ref(canvas as *const MpCanvas) }) else {
            return 0;
        };
        // SAFETY: a live JNI env and a android.view.Surface object.
        let window = unsafe {
            ndk_sys::ANativeWindow_fromSurface(env.get_raw().cast(), surface.as_raw().cast())
        };
        let Some(window) = NonNull::new(window) else {
            set_error("ANativeWindow_fromSurface returned null");
            return 0;
        };
        let window = NativeWindow(window);
        // Stop using any old surface before making the new one.
        c.canvas.detach();
        let handle = AndroidNdkWindowHandle::new(window.0.cast());
        // SAFETY: the window outlives the surface: it is kept in `c.window`
        // and only dropped after `detach` has released the surface.
        let created = unsafe {
            c.engine
                .gpu()
                .instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle: Some(
                        RawDisplayHandle::Android(AndroidDisplayHandle::new()),
                    ),
                    raw_window_handle: RawWindowHandle::AndroidNdk(handle),
                })
        };
        match created {
            Ok(surface) => {
                c.canvas.attach(Target::Surface {
                    surface,
                    width: width.max(1) as u32,
                    height: height.max(1) as u32,
                });
                if let Ok(mut w) = c.window.lock() {
                    *w = Some(window);
                }
                1
            }
            Err(e) => {
                set_error(format!("cannot create surface: {e}"));
                0
            }
        }
    })
}

/// Called from `MpaintPlugin.nativeDetachSurface(long)`; returns once the
/// engine no longer touches the surface.
#[unsafe(no_mangle)]
pub extern "system" fn Java_dev_mpaint_mpaint_MpaintPlugin_nativeDetachSurface(
    _env: JNIEnv<'_>,
    _class: JClass<'_>,
    canvas: jlong,
) {
    guard((), || {
        // SAFETY: pointer from mpaint_canvas_new.
        let Some(c) = (unsafe { canvas_ref(canvas as *const MpCanvas) }) else {
            return;
        };
        c.canvas.detach();
        if let Ok(mut w) = c.window.lock() {
            *w = None;
        }
    })
}
