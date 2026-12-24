//! Canvas rendering. [`GpuCanvas`] composites on the graphics card; [`software::SoftwareCanvas`] produces the same
//! picture on the CPU where no suitable card exists. Both follow the plan made by `yarumi_document::composite`.

pub mod canvas;
pub mod software;
pub mod view;

pub use canvas::GpuCanvas;
pub use view::View;

/// The device everything draws with, shared with the user interface.
#[derive(Clone)]
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
}

fn instance() -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
    // Vulkan, Direct3D 12 or Metal are always there. OpenGL contexts can hang NVIDIA's Windows driver while a
    // message box is open, and lack features the compositor needs.
    desc.backends.remove(wgpu::Backends::GL);
    wgpu::Instance::new(desc)
}

/// Names of the graphics cards that could be used, best first. Software adapters are left out.
pub fn adapters() -> Vec<wgpu::AdapterInfo> {
    let mut list: Vec<_> = pollster::block_on(instance().enumerate_adapters(wgpu::Backends::all()))
        .iter()
        .map(|a| a.get_info())
        .collect();
    list.retain(|i| i.device_type != wgpu::DeviceType::Cpu);
    list.sort_by_key(rank);
    list
}

fn rank(i: &wgpu::AdapterInfo) -> (u8, u8) {
    let kind = match i.device_type {
        wgpu::DeviceType::DiscreteGpu => 0,
        wgpu::DeviceType::IntegratedGpu => 1,
        wgpu::DeviceType::Cpu => 3,
        _ => 2,
    };
    let backend = match i.backend {
        wgpu::Backend::Vulkan | wgpu::Backend::Metal => 0,
        _ => 1,
    };
    (kind, backend)
}

impl Gpu {
    /// Open the preferred card, or the best one. `allow_software` admits CPU implementations such as lavapipe,
    /// which tests use.
    pub fn open(preferred: Option<&str>, allow_software: bool) -> Result<Self, String> {
        let instance = instance();
        let mut list = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
        list.retain(|a| allow_software || a.get_info().device_type != wgpu::DeviceType::Cpu);
        list.sort_by_key(|a| {
            let i = a.get_info();
            (preferred.is_some_and(|p| p != i.name), rank(&i))
        });
        let mut last = "no graphics card with Vulkan, Direct3D 12 or Metal was found".to_string();
        for adapter in list {
            let info = adapter.get_info();
            let limits = adapter.limits();
            let ok = adapter
                .get_texture_format_features(wgpu::TextureFormat::Rgba16Float)
                .allowed_usages
                .contains(wgpu::TextureUsages::STORAGE_BINDING);
            if !ok || limits.max_storage_buffers_per_shader_stage < 1 || limits.max_compute_workgroup_size_x < 8 {
                last = format!("{} lacks compute features this program needs", info.name);
                continue;
            }
            let made = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("yarumi"),
                required_limits: limits,
                memory_hints: wgpu::MemoryHints::Performance,
                ..Default::default()
            }));
            match made {
                Ok((device, queue)) => {
                    return Ok(Self {
                        instance,
                        adapter,
                        device,
                        queue,
                        info,
                    });
                }
                Err(e) => last = format!("{}: {e}", info.name),
            }
        }
        Err(last)
    }
    pub fn label(&self) -> String {
        format!("{} ({:?})", self.info.name, self.info.backend)
    }
}
