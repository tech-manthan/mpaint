use crate::GpuError;

/// Choices for creating the GPU context.
#[derive(Clone, Debug)]
pub struct GpuOptions {
    /// Which graphics APIs may be used.
    pub backends: wgpu::Backends,
    /// Prefer the low-power GPU on machines with two.
    pub low_power: bool,
    /// Allow a software adapter (for tests and CI).
    pub allow_software: bool,
}

impl Default for GpuOptions {
    /// Vulkan, Metal or DirectX 12 where there is one, else OpenGL ES (older
    /// Android phones). `WGPU_BACKEND` (for example `gl` or `vulkan`) picks
    /// one, for testing.
    fn default() -> Self {
        Self {
            backends: wgpu::Backends::from_env()
                .unwrap_or(wgpu::Backends::PRIMARY | wgpu::Backends::GL),
            low_power: false,
            allow_software: true,
        }
    }
}

/// The GPU device shared by every canvas of an engine.
pub struct GpuContext {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

impl GpuContext {
    /// Picks an adapter and opens a device. Blocks until the device is ready.
    ///
    /// OpenGL ES is only a fallback: the other APIs are tried first, on
    /// their own, and OpenGL ES alone only when none of them can open a
    /// device (an old or broken Vulkan driver, for example). Setting up
    /// OpenGL ES next to an app that draws with it too (Flutter on Linux)
    /// can fail, so it isn't touched when it isn't needed.
    pub fn new(options: &GpuOptions) -> Result<Self, GpuError> {
        let open = |backends: wgpu::Backends| {
            let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
            desc.backends = backends;
            Self::with_instance(wgpu::Instance::new(desc), options, None)
        };
        let first = if options.backends.contains(wgpu::Backends::GL)
            && options.backends != wgpu::Backends::GL
        {
            options.backends - wgpu::Backends::GL
        } else {
            options.backends
        };
        match open(first) {
            Ok(ctx) => Ok(ctx),
            Err(first)
                if options.backends.contains(wgpu::Backends::GL)
                    && options.backends != wgpu::Backends::GL =>
            {
                log::warn!("mpaint-gpu: {first}; trying OpenGL ES");
                open(wgpu::Backends::GL).map_err(|_| first)
            }
            Err(e) => Err(e),
        }
    }

    /// Which graphics API is in use: Vulkan, Metal, Dx12 or Gl.
    pub fn backend(&self) -> wgpu::Backend {
        self.adapter.get_info().backend
    }

    /// Like [`GpuContext::new`], with an instance the caller already made and
    /// an optional surface the adapter must be able to present to.
    pub fn with_instance(
        instance: wgpu::Instance,
        options: &GpuOptions,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, GpuError> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: if options.low_power {
                wgpu::PowerPreference::LowPower
            } else {
                wgpu::PowerPreference::HighPerformance
            },
            force_fallback_adapter: false,
            compatible_surface: surface,
            ..Default::default()
        }))
        .map_err(|e| GpuError::NoAdapter(e.to_string()))?;
        let info = adapter.get_info();
        if !options.allow_software && info.device_type == wgpu::DeviceType::Cpu {
            return Err(GpuError::NoAdapter(format!(
                "only a software adapter was found ({})",
                info.name
            )));
        }
        log::info!("mpaint-gpu: using {} ({:?})", info.name, info.backend);
        let limits = wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits());
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("mpaint"),
            required_features: wgpu::Features::empty(),
            required_limits: limits,
            ..Default::default()
        }))
        .map_err(|e| GpuError::Device(e.to_string()))?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }

    pub fn adapter_name(&self) -> String {
        let info = self.adapter.get_info();
        format!("{} ({:?})", info.name, info.backend)
    }
}
