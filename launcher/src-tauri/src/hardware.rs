use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdditionalAdapter {
    pub gpu: String,
    pub vram_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub vendor_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_id: Option<u32>,
    vram_bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vram_budget_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uma: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh_shaders: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ray_tracing: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub driver_version: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_adapters: Vec<AdditionalAdapter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_cores: Option<usize>,
    pub logical_cores: usize,
    ram_bytes: Option<u64>,
    os: String,
}

/// Which cards take the grouped geometry path on their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupedMesh {
    /// Played and measured on this card.
    Tested,
    /// Emulates mesh shaders and has the memory, but was not tried: a GPU failure turns it off.
    Untested,
    /// Has mesh shaders of its own, too little memory, or is not known.
    No,
}

/// Shared mesh-output buffer target (MiB) for RDNA 1 GPUs with at least 5.5 GiB VRAM.
pub fn rdna1_mesh_shared_mb(vram_bytes: Option<usize>) -> Option<&'static str> {
    let bytes = vram_bytes?;
    if bytes < (11 << 30) / 2 {
        None
    } else if bytes < (15 << 30) / 2 {
        Some("128")
    } else {
        Some("256")
    }
}

impl Hardware {
    pub fn vram_bytes(&self) -> Option<usize> {
        self.vram_bytes
    }

    pub fn ram_bytes(&self) -> Option<u64> {
        self.ram_bytes
    }

    /// AMD Radeon RX 5000 (RDNA 1), which lacks hardware mesh shaders.
    pub fn is_rdna1(&self) -> bool {
        if self.vendor_id != Some(0x1002) || self.mesh_shaders == Some(true) {
            return false;
        }
        let name = self.gpu.as_deref().unwrap_or_default();
        ["RX 5300", "RX 5500", "RX 5600", "RX 5700"]
            .iter()
            .any(|model| name.contains(model))
    }

    pub fn grouped_mesh(&self) -> GroupedMesh {
        let name = self.gpu.as_deref().unwrap_or_default();
        // 5.5 GB: what a 6 GB card reports at least. The path takes more memory than the old one.
        if self.mesh_shaders == Some(true) || self.vram_bytes.is_none_or(|bytes| bytes < (11 << 30) / 2) {
            return GroupedMesh::No;
        }
        let any = |models: &[&str]| models.iter().any(|model| name.contains(model));
        match self.vendor_id {
            Some(0x1002) if any(&["RX 5600 XT"]) => GroupedMesh::Tested,
            Some(0x1002) if any(&["RX 5500", "RX 5600", "RX 5700"]) => GroupedMesh::Untested,
            Some(0x10de) if any(&["GTX 1060", "GTX 1070", "GTX 1080"]) => GroupedMesh::Untested,
            _ => GroupedMesh::No,
        }
    }
}

#[cfg(windows)]
pub(crate) struct Adapter {
    pub(crate) luid: windows::Win32::Foundation::LUID,
    pub gpu: String,
    pub vendor: u32,
    pub device_id: u32,
    pub vram: usize,
    pub vram_budget: Option<u64>,
    pub uma: Option<bool>,
    pub mesh_shaders: Option<bool>,
    pub ray_tracing: Option<bool>,
    pub umd: Option<u64>,
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
pub(crate) fn nvidia_version(umd: u64) -> Option<(u32, u32)> {
    let c = ((umd >> 16) & 0xffff) as u32;
    let d = (umd & 0xffff) as u32;
    // Only decode a complete version whose suffix fits the five-digit scheme.
    if umd >> 48 == 0 || c % 10 == 0 || d > 9999 {
        return None;
    }
    let joined = (c % 10) * 10000 + d;
    Some((joined / 100, joined % 100))
}

#[cfg(windows)]
unsafe fn probe_d3d12_caps(
    adapter: &windows::Win32::Graphics::Dxgi::IDXGIAdapter1,
) -> (Option<bool>, Option<bool>, Option<bool>) {
    use windows::Win32::Graphics::{
        Direct3D::D3D_FEATURE_LEVEL_12_0,
        Direct3D12::{
            D3D12_FEATURE_ARCHITECTURE1, D3D12_FEATURE_D3D12_OPTIONS5,
            D3D12_FEATURE_D3D12_OPTIONS7, D3D12_FEATURE_DATA_ARCHITECTURE1,
            D3D12_FEATURE_DATA_D3D12_OPTIONS5, D3D12_FEATURE_DATA_D3D12_OPTIONS7,
            D3D12_MESH_SHADER_TIER_NOT_SUPPORTED, D3D12_RAYTRACING_TIER_1_1, D3D12CreateDevice,
            ID3D12Device,
        },
    };

    let mut device: Option<ID3D12Device> = None;
    if unsafe { D3D12CreateDevice(adapter, D3D_FEATURE_LEVEL_12_0, &mut device) }.is_err() {
        return (None, None, None);
    }
    let Some(dev) = device else {
        return (None, None, None);
    };

    let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
    let uma = unsafe {
        dev.CheckFeatureSupport(
            D3D12_FEATURE_ARCHITECTURE1,
            (&raw mut arch).cast(),
            size_of::<D3D12_FEATURE_DATA_ARCHITECTURE1>() as u32,
        )
    }
    .is_ok()
    .then(|| arch.UMA.as_bool());

    let mut opts7 = D3D12_FEATURE_DATA_D3D12_OPTIONS7::default();
    let mesh = unsafe {
        dev.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS7,
            (&raw mut opts7).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS7>() as u32,
        )
    }
    .is_ok()
    .then(|| opts7.MeshShaderTier != D3D12_MESH_SHADER_TIER_NOT_SUPPORTED);

    let mut opts5 = D3D12_FEATURE_DATA_D3D12_OPTIONS5::default();
    let rt = unsafe {
        dev.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS5,
            (&raw mut opts5).cast(),
            size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS5>() as u32,
        )
    }
    .is_ok()
    .then(|| opts5.RaytracingTier.0 >= D3D12_RAYTRACING_TIER_1_1.0);

    (uma, mesh, rt)
}

#[cfg(windows)]
fn physical_core_count() -> Option<usize> {
    use windows::Win32::System::SystemInformation::{
        GetLogicalProcessorInformationEx, RelationProcessorCore,
        SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX,
    };

    let mut len = 0u32;
    // SAFETY: first call with null buffer queries the required byte length.
    let _ = unsafe { GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut len) };
    if len == 0 {
        return None;
    }
    let mut buf = vec![0u8; len as usize];
    // SAFETY: buf is sized to `len` bytes and aligned enough for reading header fields via read_unaligned.
    if unsafe {
        GetLogicalProcessorInformationEx(
            RelationProcessorCore,
            Some(buf.as_mut_ptr().cast::<SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX>()),
            &mut len,
        )
    }
    .is_err()
    {
        return None;
    }
    let mut offset = 0usize;
    let mut cores = 0usize;
    while offset + 8 <= len as usize {
        let size = u32::from_ne_bytes(buf[offset + 4..offset + 8].try_into().ok()?) as usize;
        if size == 0 || offset + size > len as usize {
            break;
        }
        cores += 1;
        offset += size;
    }
    (cores > 0).then_some(cores)
}

#[cfg(windows)]
// Keep setup, launch and diagnostics in the same DXGI preference order.
pub(crate) fn adapters() -> Vec<Adapter> {
    use windows::{
        Win32::Graphics::Dxgi::{
            CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
            DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1,
            IDXGIAdapter3, IDXGIDevice, IDXGIFactory1, IDXGIFactory6,
        },
        core::Interface,
    };

    // SAFETY: DXGI owns the adapter handles and fills the descriptor and UMD version.
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else {
            return Vec::new();
        };
        let preferred = factory.cast::<IDXGIFactory6>().ok();
        let mut list: Vec<Adapter> = (0..)
            .map_while(|index| {
                match &preferred {
                    Some(f) => f.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                        index,
                        DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                    ),
                    None => factory.EnumAdapters1(index),
                }
                .ok()
            })
            .filter_map(|device| {
                let desc = device.GetDesc1().ok()?;
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0
                    || (desc.DedicatedVideoMemory == 0
                        && !matches!(desc.VendorId, 0x10de | 0x1002 | 0x8086))
                {
                    return None;
                }
                // Never borrow another card's version when this query fails.
                let umd = device
                    .CheckInterfaceSupport(&IDXGIDevice::IID)
                    .ok()
                    .filter(|v| *v > 0)
                    .map(|v| v as u64);
                let vram_budget = device.cast::<IDXGIAdapter3>().ok().and_then(|a3| {
                    let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                    a3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                        .ok()
                        .filter(|()| info.Budget > 0)
                        .map(|()| info.Budget)
                });
                Some((
                    device,
                    Adapter {
                        luid: desc.AdapterLuid,
                        gpu: String::from_utf16_lossy(&desc.Description)
                            .trim_end_matches('\0')
                            .to_owned(),
                        vendor: desc.VendorId,
                        device_id: desc.DeviceId,
                        vram: desc.DedicatedVideoMemory,
                        vram_budget,
                        uma: None,
                        mesh_shaders: None,
                        ray_tracing: None,
                        umd,
                    },
                ))
            })
            .enumerate()
            .map(|(idx, (dxgi_dev, mut card))| {
                // Only create a transient D3D12 probe on the primary adapter to keep startup instant.
                if idx == 0 {
                    let (uma, mesh, rt) = probe_d3d12_caps(&dxgi_dev);
                    card.uma = uma;
                    card.mesh_shaders = mesh;
                    card.ray_tracing = rt;
                }
                card
            })
            .collect();
        // Ensure a zero-VRAM secondary virtual/iGPU never outranks a discrete GPU if factory6 wasn't used.
        if preferred.is_none() {
            list.sort_by_key(|a| std::cmp::Reverse(a.vram));
        }
        list
    }
}

/// The processor's name as Windows shows it ("Intel(R) Core(TM) i5-10400F CPU @ 2.90GHz").
#[cfg(windows)]
fn cpu_name() -> Option<String> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    use windows::core::w;

    let mut data = [0u16; 128];
    let mut size = size_of_val(&data) as u32;
    // SAFETY: size is the writable byte capacity of the UTF-16 buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"),
            w!("ProcessorNameString"),
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    if status.is_err() {
        return None;
    }
    let len = data.iter().position(|c| *c == 0).unwrap_or(data.len());
    let name = String::from_utf16_lossy(&data[..len]).trim().to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(windows)]
fn total_ram() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: status is writable and reports the size of the complete structure.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some(status.ullTotalPhys)
}

#[cfg(windows)]
fn describe(adapters: Vec<Adapter>, os: String) -> Hardware {
    let mut cards = adapters.into_iter();
    let primary = cards.next();
    let (driver, driver_version) = primary.as_ref().map(driver_versions).unwrap_or_default();
    let additional_adapters = cards
        .map(|card| AdditionalAdapter {
            driver_version: driver_versions(&card).1,
            gpu: card.gpu,
            vram_bytes: card.vram,
        })
        .collect();
    Hardware {
        gpu: primary.as_ref().map(|card| card.gpu.clone()),
        vendor_id: primary.as_ref().map(|card| card.vendor),
        device_id: primary.as_ref().map(|card| card.device_id),
        vram_bytes: primary.as_ref().map(|card| card.vram),
        vram_budget_bytes: primary.as_ref().and_then(|card| card.vram_budget),
        uma: primary.as_ref().and_then(|card| card.uma),
        mesh_shaders: primary.as_ref().and_then(|card| card.mesh_shaders),
        ray_tracing: primary.as_ref().and_then(|card| card.ray_tracing),
        driver,
        driver_version,
        additional_adapters,
        cpu: cpu_name(),
        physical_cores: physical_core_count(),
        ram_bytes: total_ram(),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
    }
}

// Preserve the legacy driver label alongside the full version for triage.
#[cfg(windows)]
fn driver_versions(card: &Adapter) -> (Option<String>, Option<String>) {
    let Some(version) = card.umd.filter(|v| *v != 0) else {
        return (None, None);
    };
    let [a, b, c, d] = [48, 32, 16, 0].map(|shift| (version >> shift) & 0xffffu64);
    let raw = format!("{a}.{b}.{c}.{d}");
    if card.vendor == 0x10de
        && let Some((major, minor)) = nvidia_version(version)
    {
        let label = format!("{major}.{minor:02}");
        return (Some(label.clone()), Some(format!("{raw} (NVIDIA {label})")));
    }
    (Some(format!("UMD {raw}")), Some(raw))
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::System::SystemInformation::OSVERSIONINFOW,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: ntdll fills the sized version structure.
    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };
    describe(adapters(), os)
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vendor_id: None,
        device_id: None,
        vram_bytes: None,
        vram_budget_bytes: None,
        uma: None,
        mesh_shaders: None,
        ray_tracing: None,
        driver: None,
        driver_version: None,
        additional_adapters: Vec::new(),
        cpu: None,
        physical_cores: None,
        ram_bytes: None,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn card(vendor: u32, umd: Option<u64>) -> Adapter {
        Adapter {
            luid: Default::default(),
            gpu: format!("GPU {vendor:x}"),
            vendor,
            device_id: 0x731f,
            vram: 8 << 30,
            vram_budget: Some(7 << 30),
            uma: Some(false),
            mesh_shaders: Some(false),
            ray_tracing: Some(false),
            umd,
        }
    }

    #[test]
    fn nvidia_keeps_the_umd_and_pads_the_release_number() {
        for (c, d, expected) in [
            (15, 7242, "572.42"),
            (15, 7205, "572.05"),
            (16, 7, "600.07"),
            (16, 0, "600.00"),
        ] {
            let umd = (32u64 << 48) | (c << 16) | d;
            let (label, full) = driver_versions(&card(0x10de, Some(umd)));
            assert_eq!(label.as_deref(), Some(expected));
            assert_eq!(full.unwrap(), format!("32.0.{c}.{d} (NVIDIA {expected})"));
        }
    }

    #[test]
    fn grouped_mesh_goes_to_cards_that_emulate_it_and_have_the_memory() {
        let hw = |name: &str, vendor, vram_gb: usize, mesh| {
            let mut adapter = card(vendor, None);
            adapter.gpu = name.into();
            adapter.vram = vram_gb << 30;
            adapter.mesh_shaders = mesh;
            describe(vec![adapter], String::new()).grouped_mesh()
        };
        assert_eq!(hw("AMD Radeon RX 5600 XT", 0x1002, 6, Some(false)), GroupedMesh::Tested);
        for (name, vendor, vram) in [
            ("AMD Radeon RX 5700", 0x1002, 8),
            ("AMD Radeon RX 5700 XT", 0x1002, 8),
            ("NVIDIA GeForce GTX 1060 6GB", 0x10de, 6),
            ("NVIDIA GeForce GTX 1070 Ti", 0x10de, 8),
            ("NVIDIA GeForce GTX 1080 Ti", 0x10de, 11),
        ] {
            assert_eq!(hw(name, vendor, vram, Some(false)), GroupedMesh::Untested, "{name}");
        }
        for (name, vendor, vram, mesh) in [
            ("NVIDIA GeForce GTX 1060 3GB", 0x10de, 3, false),
            ("NVIDIA GeForce GTX 1050 Ti", 0x10de, 4, false),
            ("AMD Radeon RX 5500 XT", 0x1002, 4, false),
            ("AMD Radeon RX 6600", 0x1002, 8, true),
            ("NVIDIA GeForce RTX 2060", 0x10de, 6, true),
            ("AMD Radeon RX 580", 0x1002, 8, false),
        ] {
            assert_eq!(hw(name, vendor, vram, Some(mesh)), GroupedMesh::No, "{name}");
        }
    }

    #[test]
    fn other_vendors_and_nonstandard_nvidia_versions_keep_only_the_raw_version() {
        for (vendor, c, d) in [
            (0x1002, 21001, 9024),
            (0x8086, 101, 6559),
            (0xffff, 15, 7242),
            (0x10de, 15, 10000),
            (0x10de, 0, 42),
            (0x10de, 10, 0),
        ] {
            let umd = (32u64 << 48) | (1 << 32) | (c << 16) | d;
            let (label, full) = driver_versions(&card(vendor, Some(umd)));
            assert_eq!(full.unwrap(), format!("32.1.{c}.{d}"));
            assert_eq!(label.unwrap(), format!("UMD 32.1.{c}.{d}"));
        }
    }

    #[test]
    fn unavailable_versions_stay_with_their_own_adapter() {
        let hw = describe(
            vec![
                card(0x1002, None),
                card(0x10de, Some((32u64 << 48) | (15 << 16) | 7242)),
                card(0x8086, Some(0)),
            ],
            "Windows".into(),
        );
        assert_eq!(hw.vendor_id, Some(0x1002));
        assert_eq!(hw.device_id, Some(0x731f));
        assert_eq!(hw.vram_budget_bytes, Some(7 << 30));
        assert_eq!(hw.mesh_shaders, Some(false));
        assert_eq!(hw.ray_tracing, Some(false));
        assert_eq!(hw.uma, Some(false));
        assert_eq!(hw.gpu.as_deref(), Some("GPU 1002"));
        assert!(hw.driver.is_none() && hw.driver_version.is_none());
        assert_eq!(hw.additional_adapters.len(), 2);
        assert_eq!(hw.additional_adapters[0].gpu, "GPU 10de");
        assert_eq!(
            hw.additional_adapters[0].driver_version.as_deref(),
            Some("32.0.15.7242 (NVIDIA 572.42)")
        );
        assert!(hw.additional_adapters[1].driver_version.is_none());
        let empty = describe(vec![], "Windows".into());
        assert!(empty.gpu.is_none() && empty.driver_version.is_none());
        assert!(empty.cpu.is_some_and(|name| !name.contains('\0')));
    }

    #[test]
    fn rdna1_detection_and_shared_mesh_memory_match_each_card_class() {
        let make = |name: &str, vendor, vram_gb: usize, mesh| {
            let mut adapter = card(vendor, None);
            adapter.gpu = name.into();
            adapter.vram = vram_gb << 30;
            adapter.mesh_shaders = Some(mesh);
            describe(vec![adapter], String::new())
        };
        for (name, vendor, vram_gb, mesh, want_rdna1, want_mb, want_grouped) in [
            ("AMD Radeon RX 5500 XT", 0x1002, 4, false, true, None, GroupedMesh::No),
            ("AMD Radeon RX 5500 XT", 0x1002, 8, false, true, Some("256"), GroupedMesh::Untested),
            ("AMD Radeon RX 5600 XT", 0x1002, 6, false, true, Some("128"), GroupedMesh::Tested),
            ("AMD Radeon RX 5700 XT", 0x1002, 8, false, true, Some("256"), GroupedMesh::Untested),
            ("AMD Radeon RX 580", 0x1002, 8, false, false, Some("256"), GroupedMesh::No),
            ("AMD Radeon RX 6600", 0x1002, 8, true, false, Some("256"), GroupedMesh::No),
            ("NVIDIA GeForce GTX 1070", 0x10de, 8, false, false, Some("256"), GroupedMesh::Untested),
            ("NVIDIA GeForce RTX 3070", 0x10de, 8, true, false, Some("256"), GroupedMesh::No),
            ("Intel(R) Arc(TM) A770 Graphics", 0x8086, 8, true, false, Some("256"), GroupedMesh::No),
        ] {
            let hw = make(name, vendor, vram_gb, mesh);
            assert_eq!(hw.is_rdna1(), want_rdna1, "{name} {vram_gb}GB");
            assert_eq!(rdna1_mesh_shared_mb(hw.vram_bytes()), want_mb, "{name} {vram_gb}GB");
            assert_eq!(hw.grouped_mesh(), want_grouped, "{name} {vram_gb}GB");
        }
        assert_eq!(rdna1_mesh_shared_mb(None), None);
        assert_eq!(rdna1_mesh_shared_mb(Some(6 << 30)), Some("128"));
        assert_eq!(rdna1_mesh_shared_mb(Some(4 << 30)), None);
        assert_eq!(rdna1_mesh_shared_mb(Some(8 << 30)), Some("256"));
    }
}
