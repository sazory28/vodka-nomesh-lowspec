//! PC Setup: checks of the PC that the usual crashes and slowdowns come from
//! (pagefile, NVIDIA shader heap profile, GPU choice, hardware scheduling,
//! driver, game files, remappers and overlays, RAM and disk), each with its
//! fix where one can be applied from here, and the import of saves from a
//! LarpCity install.
//!
//! The graphics preset by VRAM is decided here ([`recommended_preset`]) but
//! applied by the frontend, which owns the launcher config and settings.ini.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::{config::Config, process::command};

include!(concat!(env!("OUT_DIR"), "/shipped_shaders.rs"));

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    Ok,
    Warn,
    Bad,
    Info,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: &'static str,
    pub title: &'static str,
    pub status: Status,
    pub detail: String,
    /// Label of the button that fixes it, when it can be fixed from here.
    pub fix: Option<&'static str>,
    /// The fix asks for administrator rights (one UAC prompt).
    pub admin: bool,
    /// The fix takes effect after a restart of Windows.
    pub reboot: bool,
}

impl Check {
    fn new(id: &'static str, title: &'static str, status: Status, detail: impl Into<String>) -> Self {
        Self { id, title, status, detail: detail.into(), fix: None, admin: false, reboot: false }
    }
    fn fix(mut self, label: &'static str, admin: bool, reboot: bool) -> Self {
        if self.status != Status::Ok {
            self.fix = Some(label);
            self.admin = admin;
            self.reboot = reboot;
        }
        self
    }
}

/// Recommended console profile and texture detail for a card with
/// `vram_gb` GB: Series S up to 10 GB, textures one level down for 6 GB
/// LowSpec cards, and two levels down below 5 GB (suggested, never forced:
/// the Setup tab applies it on request).
pub fn recommended_preset(vram_gb: f64) -> Option<(&'static str, &'static str)> {
    if vram_gb <= 0.0 {
        None
    } else if vram_gb < 5.0 {
        Some(("series-s", "2 levels down"))
    } else if vram_gb < 7.0 {
        Some(("series-s", "1 level down"))
    } else if vram_gb < 11.0 {
        Some(("series-s", "default"))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Small Windows readers, through the tools every Windows has (reg, tasklist).
// ---------------------------------------------------------------------------

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = command(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The data of value `name` under `key` as `reg query` prints it.
fn reg_value(key: &str, name: &str) -> Option<String> {
    let text = run("reg.exe", &["query", key, "/v", name])?;
    parse_reg_value(&text, name)
}

fn parse_reg_value(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(name)?;
        if !rest.starts_with(char::is_whitespace) {
            return None;
        }
        let rest = rest.trim_start();
        // An empty value has nothing after its type.
        let (kind, data) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        kind.starts_with("REG_").then(|| data.trim().to_owned())
    })
}

/// Lower-case image names of the running processes.
fn processes() -> Vec<String> {
    run("tasklist.exe", &["/FO", "CSV", "/NH"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.trim().strip_prefix('"')?.split('"').next().map(str::to_ascii_lowercase))
        .collect()
}

/// Runs `script` in an elevated PowerShell (one UAC prompt) and waits for it.
/// A declined prompt (Start-Process fails, no process) exits 1223
/// (ERROR_CANCELLED), not `exit $null`, which is 0.
fn elevated_powershell(script: &str) -> Result<()> {
    let inner = script.replace('\'', "''");
    let outer = format!(
        "try {{ $p = Start-Process powershell.exe -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ErrorAction Stop -ArgumentList '-NoProfile','-NonInteractive','-Command','{inner}' }} catch {{ exit 1223 }}; if (-not $p) {{ exit 1223 }}; exit $p.ExitCode"
    );
    let status = command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &outer])
        .status()
        .context("Starting PowerShell")?;
    if !status.success() {
        bail!("The change was not made (administrator approval canceled or failed).");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Hardware facts
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Hags {
    #[default]
    Unavailable,
    Unsupported,
    Disabled,
    Enabled,
}

#[derive(Debug, Default)]
struct Facts {
    gpu: String,
    vendor: u32,
    vram_gb: f64,
    /// NVIDIA's driver version (e.g. 572.16), from the user-mode driver version.
    nvidia_driver: Option<(u32, u32)>,
    /// Hardware (non-software) adapters.
    adapters: usize,
    /// Live scheduling state of the card shown by PC Setup.
    hags: Hags,
    ram_gb: f64,
}

#[cfg(windows)]
fn adapter_facts(
    adapters: Vec<crate::hardware::Adapter>,
    query: impl FnOnce(windows::Win32::Foundation::LUID) -> Hags,
) -> Facts {
    let mut facts = Facts {
        adapters: adapters.len(),
        ..Facts::default()
    };
    if let Some(card) = adapters.into_iter().next() {
        facts.gpu = card.gpu;
        facts.vendor = card.vendor;
        facts.vram_gb = card.vram as f64 / (1u64 << 30) as f64;
        if card.vendor == 0x10de {
            facts.nvidia_driver = card.umd.and_then(nvidia_version);
            facts.hags = query(card.luid);
        }
    }
    facts
}

#[cfg(windows)]
fn facts() -> Facts {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut facts = adapter_facts(crate::hardware::adapters(), live_hags);
    // SAFETY: GlobalMemoryStatusEx fills the sized memory structure.
    unsafe {
        let mut memory = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        if GlobalMemoryStatusEx(&mut memory).is_ok() {
            facts.ram_gb = memory.ullTotalPhys as f64 / (1u64 << 30) as f64;
        }
    }
    facts
}

#[cfg(not(windows))]
fn facts() -> Facts {
    Facts::default()
}

/// NVIDIA's version from the user-mode driver version `a.b.c.d` (e.g.
/// 32.0.15.7216 → 572.16): the last digit of `c` and the four of `d`.
fn nvidia_version(umd: u64) -> Option<(u32, u32)> {
    crate::hardware::nvidia_version(umd)
}

/// The oldest NVIDIA driver the Setup tab is happy with.
const MIN_NVIDIA_DRIVER: (u32, u32) = (572, 16);

// ---------------------------------------------------------------------------
// Checks
// ---------------------------------------------------------------------------

const MEMORY_KEY: &str = r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management";
#[cfg(windows)]
const GPU_PREFS_SUBKEY: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";

/// How the pagefile is set, from the `PagingFiles` value.
#[derive(Debug, PartialEq)]
enum Pagefile {
    None,
    /// System managed (on some drive, or on all of them).
    Managed,
    /// Combined configured maximum of distinct fixed pagefiles in MB.
    Custom(u64),
}

// Parse sizes from the right so spaces in the path do not affect its identity.
fn fixed_pagefile(entry: &str) -> Option<(&str, u64)> {
    let entry = entry.trim_start_matches(r"\??\");
    if entry.starts_with('?') {
        return None;
    }
    let (prefix, maximum) = entry.rsplit_once(char::is_whitespace)?;
    let maximum = maximum.parse::<u64>().ok()?;
    let prefix = prefix.trim_end();
    let (path, initial) = prefix
        .rsplit_once(char::is_whitespace)
        .and_then(|(path, size)| size.parse::<u64>().ok().map(|n| (path.trim_end(), n)))
        .unwrap_or((prefix, 0));
    (initial != 0 || maximum != 0).then_some((path, maximum))
}

fn parse_pagefile(data: &str) -> Pagefile {
    let mut limits = std::collections::BTreeMap::new();
    for entry in data.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
        let Some((path, maximum)) = fixed_pagefile(entry) else {
            return Pagefile::Managed;
        };
        let limit = limits.entry(path.to_ascii_lowercase()).or_insert(0);
        *limit = maximum.max(*limit);
    }
    if limits.is_empty() {
        Pagefile::None
    } else {
        Pagefile::Custom(limits.into_values().fold(0, u64::saturating_add))
    }
}

fn extract_drive(entry: &str) -> Option<String> {
    let trimmed = entry.trim().trim_start_matches(r"\??\");
    let bytes = trimmed.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        Some(format!("{}:", (bytes[0] as char).to_ascii_uppercase()))
    } else {
        None
    }
}

/// Drives that have a system-managed pagefile according to `PagingFiles` (and
/// `ExistingPageFiles` when `PagingFiles` uses `?:\pagefile.sys`), falling back
/// to `sys_drive` when no explicit drive letter is present (#236).
fn managed_pagefile_drives(paging_files: &str, existing: Option<&str>, sys_drive: &str) -> Vec<String> {
    let mut drives = Vec::new();
    let mut saw_auto = false;
    for entry in paging_files.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
        if fixed_pagefile(entry).is_some() {
            continue;
        }
        if entry.trim_start_matches(r"\??\").starts_with('?') {
            saw_auto = true;
        } else if let Some(d) = extract_drive(entry)
            && !drives.contains(&d)
        {
            drives.push(d);
        }
    }
    if saw_auto
        && let Some(existing) = existing
    {
        for entry in existing.split("\\0").map(str::trim).filter(|e| !e.is_empty()) {
            if let Some(d) = extract_drive(entry)
                && !drives.contains(&d)
            {
                drives.push(d);
            }
        }
    }
    if drives.is_empty() {
        drives.push(extract_drive(sys_drive).unwrap_or_else(|| "C:".to_owned()));
    }
    drives
}

fn check_pagefile(facts: &Facts) -> Check {
    let title = "Windows pagefile";
    let raw = reg_value(MEMORY_KEY, "PagingFiles");
    let state = raw.as_deref().map(parse_pagefile);
    let ram_mb = (facts.ram_gb.max(0.0) * 1024.0) as u64;
    let min_commit_mb: u64 = 36 * 1024;
    let wanted_mb = min_commit_mb.saturating_sub(ram_mb).max(16 * 1024);
    let sys_drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
    match state {
        Some(Pagefile::Managed) => {
            let existing = reg_value(MEMORY_KEY, "ExistingPageFiles");
            let drives = managed_pagefile_drives(raw.as_deref().unwrap_or(""), existing.as_deref(), &sys_drive);
            let best = drives
                .iter()
                .filter_map(|d| free_gb(Path::new(&format!("{d}\\"))).map(|free| (d.as_str(), free)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((drive, free)) = best
                && free < 20.0
            {
                Check::new(
                    "pagefile",
                    title,
                    Status::Warn,
                    format!(
                        "System managed, but only {free:.1} GB free on {drive} — Windows needs ~20 GB free to grow the pagefile or the game can crash with os error 1455."
                    ),
                )
            } else {
                Check::new("pagefile", title, Status::Ok, "System managed: Windows grows it when the game needs more memory.")
            }
        }
        Some(Pagefile::Custom(mb)) if mb >= wanted_mb => {
            Check::new("pagefile", title, Status::Ok, format!("Custom, up to {} GB.", mb / 1024))
        }
        Some(Pagefile::Custom(mb)) => Check::new(
            "pagefile",
            title,
            Status::Bad,
            format!(
                "Custom and small (up to {} GB; commit limit ~{} GB). The game and shader compiler can crash with os error 1455 / 0xC0000409 when commit runs out.",
                mb / 1024,
                (ram_mb + mb) / 1024
            ),
        )
        .fix("Set to System Managed", true, true),
        Some(Pagefile::None) => Check::new("pagefile", title, Status::Bad, "Turned off. The game needs one: crashes with os error 1455 are likely.")
            .fix("Set to System Managed", true, true),
        None => Check::new("pagefile", title, Status::Info, "Could not be read."),
    }
}

fn check_gpu(facts: &Facts) -> Check {
    let title = "Graphics card";
    if facts.gpu.is_empty() {
        return Check::new("gpu", title, Status::Info, "Could not be read.");
    }
    let vram = format!("{} · {:.0} GB VRAM", facts.gpu, facts.vram_gb);
    match facts.vendor {
        0x10de => Check::new("gpu", title, Status::Ok, vram),
        0x1002 => Check::new("gpu", title, Status::Info, format!("{vram} · AMD Radeon (Experimental)")),
        _ => Check::new("gpu", title, Status::Warn, vram),
    }
}

fn check_driver(facts: &Facts) -> Option<Check> {
    let (major, minor) = facts.nvidia_driver?;
    let title = "NVIDIA driver";
    let detail = format!("Version {major}.{minor:02}.");
    Some(if (major, minor) >= MIN_NVIDIA_DRIVER {
        Check::new("driver", title, Status::Ok, detail)
    } else {
        Check::new(
            "driver",
            title,
            Status::Warn,
            format!("{detail} Older than {}.{:02}: update for DLSS 4 / Frame Generation and fewer driver resets.", MIN_NVIDIA_DRIVER.0, MIN_NVIDIA_DRIVER.1),
        )
        .fix("Get the latest driver", false, false)
    })
}

fn check_preset(facts: &Facts, console: &str, texture: &str, wanted: Option<&str>) -> Option<Check> {
    // The launcher's plan knows shared memory and the card's speed; the table
    // by dedicated memory only stands in where it has none.
    let (want_console, want_texture) = match wanted {
        Some(texture @ ("default" | "1 level down" | "2 levels down")) => ("series-s", texture),
        _ => recommended_preset(facts.vram_gb)?,
    };
    let title = "Settings for your VRAM";
    let ok = console == want_console
        && (want_texture == "default"
            || texture == want_texture
            || (want_texture == "1 level down" && texture == "2 levels down"));
    let wanted = if want_texture == "default" {
        "Series S".to_owned()
    } else if want_texture == "1 level down" {
        if ok && texture == "2 levels down" {
            "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 6 GB cards)".to_owned()
        } else {
            "Series S and Texture Detail −1 level (LowSpec 6 GB VRAM profile)".to_owned()
        }
    } else {
        "Series S and Texture Detail −2 levels (fixes textures staying black or blurry on 6 GB cards)".to_owned()
    };
    Some(if ok {
        Check::new("preset", title, Status::Ok, format!("Matches the recommendation for {:.0} GB: {wanted}.", facts.vram_gb))
    } else {
        Check::new("preset", title, Status::Warn, format!("Recommended for {:.0} GB: {wanted}.", facts.vram_gb))
            .fix("Apply recommended", false, false)
    })
}

#[cfg(windows)]
fn rebar_enabled(vendor: u32) -> Option<bool> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::HSTRING;

    if vendor == 0x1002 {
        for idx in 0..8 {
            let subkey = format!(
                r"SYSTEM\CurrentControlSet\Control\Class\{{4d36e968-e325-11ce-bfc1-08002be10318}}\{idx:04}"
            );
            let mut data = 0u32;
            let mut size = std::mem::size_of_val(&data) as u32;
            // SAFETY: single DWORD read from HKLM display class key.
            let status = unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    &HSTRING::from(subkey),
                    &HSTRING::from("KMD_RebarControlMode"),
                    RRF_RT_REG_DWORD,
                    None,
                    Some((&raw mut data).cast()),
                    Some(&mut size),
                )
            };
            if status.is_ok() && size == 4 {
                return Some(data == 1);
            }
        }
    }
    let out = run(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-CimInstance Win32_DeviceMemoryAddress -ErrorAction SilentlyContinue | Where-Object { $_.StartingAddress -ge 4294967296 -and ($_.EndingAddress - $_.StartingAddress) -ge 536870912 } | Measure-Object).Count",
        ],
    )?;
    out.trim().parse::<u32>().ok().map(|count| count > 0)
}

#[cfg(not(windows))]
fn rebar_enabled(_vendor: u32) -> Option<bool> {
    None
}

fn rebar_check(active: Option<bool>) -> Check {
    let title = "Resizable BAR / SAM";
    match active {
        Some(true) => Check::new(
            "rebar",
            title,
            Status::Ok,
            "Active. Faster direct VRAM uploads are available.",
        ),
        Some(false) => Check::new(
            "rebar",
            title,
            Status::Warn,
            "Off: enable Above 4G Decoding and Resizable BAR in BIOS for faster VRAM uploads and fewer stutters on 6 GB cards.",
        ),
        None => Check::new("rebar", title, Status::Info, "Could not be checked."),
    }
}

fn check_rebar(facts: &Facts) -> Check {
    rebar_check(rebar_enabled(facts.vendor))
}

fn check_nvprofile(facts: &Facts, exe: &Path, root: &Path) -> Option<Check> {
    if facts.vendor != 0x10de {
        return None;
    }
    let title = "NVIDIA shader cache profile";
    let code = command(exe).current_dir(root).arg("nvprofile").status().ok()?.code();
    Some(match code {
        Some(0) => Check::new("nvprofile", title, Status::Ok, "The NVIDIA shader heap profile bit is set for vodka.exe. The actual heap size is not verified."),
        Some(2) => Check::new("nvprofile", title, Status::Warn, "NVIDIA shader heap profile application needs administrator approval. The actual heap size is not verified.")
            .fix("Apply NVIDIA profile", true, false),
        _ => Check::new("nvprofile", title, Status::Info, "Could not be checked."),
    })
}

// Registry value names are full executable paths. Let Windows match them
// case-insensitively without a round trip through the console code page.
#[cfg(windows)]
fn gpu_pref_value(exe: &Path) -> Result<String> {
    use windows::Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
    };
    use windows::core::HSTRING;

    let key = HSTRING::from(GPU_PREFS_SUBKEY);
    let name = HSTRING::from(exe.as_os_str());
    let mut size = 0u32;
    // SAFETY: both names are NUL-terminated. No data buffer on the size query.
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, None, Some(&mut size))
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(String::new());
    }
    status.ok()?;
    // Allow room for Windows to terminate a stored string missing its final NUL.
    let mut data = vec![0u16; (size as usize).div_ceil(2) + 1];
    size = u32::try_from(std::mem::size_of_val(data.as_slice()))?;
    // SAFETY: size is the writable byte capacity of the UTF-16 buffer.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &key,
            &name,
            RRF_RT_REG_SZ,
            None,
            Some(data.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()?;
    }
    data.truncate(size as usize / 2);
    Ok(String::from_utf16(&data)?.trim_end_matches('\0').to_owned())
}

#[cfg(not(windows))]
fn gpu_pref_value(_exe: &Path) -> Result<String> {
    bail!("GPU preferences are a Windows setting.")
}

fn gpu_preference(field: &str) -> Option<&str> {
    let (key, value) = field.split_once('=')?;
    key.trim().eq_ignore_ascii_case("GpuPreference").then(|| value.trim())
}

// The same REG_SZ can contain other graphics settings for this executable.
#[cfg(any(windows, test))]
fn high_performance_value(current: &str) -> String {
    let mut value = String::from("GpuPreference=2;");
    for field in current.split(';') {
        if !field.trim().is_empty() && gpu_preference(field).is_none() {
            value.push_str(field);
            value.push(';');
        }
    }
    value
}

#[cfg(windows)]
fn set_gpu_pref_high(exe: &Path) -> Result<()> {
    use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegSetKeyValueW};
    use windows::core::HSTRING;

    let value = high_performance_value(&gpu_pref_value(exe)?);
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let size = u32::try_from(std::mem::size_of_val(data.as_slice()))?;
    // SAFETY: names and REG_SZ are NUL-terminated, and size includes the terminator.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(GPU_PREFS_SUBKEY),
            &HSTRING::from(exe.as_os_str()),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            size,
        )
        .ok()?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn set_gpu_pref_high(_exe: &Path) -> Result<()> {
    bail!("GPU preferences are a Windows setting.")
}

fn check_gpu_preference(facts: &Facts, exe: &Path) -> Option<Check> {
    if facts.adapters < 2 {
        return None;
    }
    Some(gpu_pref_check(gpu_pref_value(exe).as_deref().ok()))
}

fn gpu_pref_check(value: Option<&str>) -> Check {
    let title = "GPU used by vodka.exe";
    let Some(value) = value else {
        return Check::new("gpupref", title, Status::Info, "Could not be checked.");
    };
    if value.split(';').find_map(gpu_preference) == Some("2") {
        Check::new("gpupref", title, Status::Ok, "Set to High performance.")
    } else {
        Check::new(
            "gpupref",
            title,
            Status::Warn,
            "This PC has more than one GPU. Windows may run the game on the integrated one (very slow, or 0xC0000409 crashes).",
        )
        .fix("Use High performance GPU", false, false)
    }
}

#[cfg(windows)]
fn hw_sch_mode() -> Option<u32> {
    use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RegGetValueW};
    use windows::core::w;

    let mut data = 0u32;
    let mut size = std::mem::size_of_val(&data) as u32;
    // SAFETY: the requested type and the buffer are both one DWORD.
    let status = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers"),
            w!("HwSchMode"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    };
    (status.is_ok() && size == 4).then_some(data)
}

#[cfg(not(windows))]
fn hw_sch_mode() -> Option<u32> {
    None
}

#[cfg(windows)]
fn live_hags(luid: windows::Win32::Foundation::LUID) -> Hags {
    use windows::Wdk::Graphics::Direct3D::{
        D3DKMTCloseAdapter, D3DKMTOpenAdapterFromLuid, D3DKMTQueryAdapterInfo,
    };
    // SAFETY: each synchronous call borrows a correctly sized structure. The caps
    // buffer stays alive until the query returns and the handle belongs to this call.
    query_hags(
        luid,
        |open| unsafe { D3DKMTOpenAdapterFromLuid(open) },
        |query| unsafe { D3DKMTQueryAdapterInfo(query) },
        |close| unsafe { D3DKMTCloseAdapter(close) },
    )
}

#[cfg(windows)]
fn query_hags(
    luid: windows::Win32::Foundation::LUID,
    open: impl FnOnce(&mut windows::Wdk::Graphics::Direct3D::D3DKMT_OPENADAPTERFROMLUID) -> windows::Win32::Foundation::NTSTATUS,
    query: impl FnOnce(&mut windows::Wdk::Graphics::Direct3D::D3DKMT_QUERYADAPTERINFO) -> windows::Win32::Foundation::NTSTATUS,
    close: impl FnOnce(&windows::Wdk::Graphics::Direct3D::D3DKMT_CLOSEADAPTER) -> windows::Win32::Foundation::NTSTATUS,
) -> Hags {
    use windows::Wdk::Graphics::Direct3D::{
        D3DKMT_CLOSEADAPTER, D3DKMT_OPENADAPTERFROMLUID, D3DKMT_QUERYADAPTERINFO,
        D3DKMT_WDDM_2_7_CAPS, KMTQAITYPE_WDDM_2_7_CAPS,
    };
    let mut adapter = D3DKMT_OPENADAPTERFROMLUID {
        AdapterLuid: luid,
        hAdapter: 0,
    };
    if open(&mut adapter).is_err() {
        return Hags::Unavailable;
    }
    let mut caps = D3DKMT_WDDM_2_7_CAPS::default();
    let status = query(&mut D3DKMT_QUERYADAPTERINFO {
        hAdapter: adapter.hAdapter,
        Type: KMTQAITYPE_WDDM_2_7_CAPS,
        pPrivateDriverData: (&raw mut caps).cast(),
        PrivateDriverDataSize: std::mem::size_of_val(&caps) as u32,
    });
    let _ = close(&D3DKMT_CLOSEADAPTER {
        hAdapter: adapter.hAdapter,
    });
    if status.is_err() {
        return Hags::Unavailable;
    }
    // SAFETY: Value views the initialized WDDM 2.7 bitfield as a DWORD.
    let value = unsafe { caps.Anonymous.Value };
    match value & 0b11 {
        0b11 => Hags::Enabled,  // HwSchSupported and HwSchEnabled
        0b01 => Hags::Disabled, // HwSchSupported only
        _ => Hags::Unsupported,
    }
}

fn check_hags(facts: &Facts) -> Option<Check> {
    (facts.vendor == 0x10de).then(|| hags_status(facts.hags, hw_sch_mode()))
}

const HAGS_TITLE: &str = "Hardware-accelerated GPU scheduling";

fn hags_status(live: Hags, mode: Option<u32>) -> Check {
    let title = HAGS_TITLE;
    match (live, mode) {
        (Hags::Enabled, _) => Check::new(
            "hags",
            title,
            Status::Ok,
            "On (needed for DLSS Frame Generation).",
        ),
        (Hags::Unsupported, _) => Check::new(
            "hags",
            title,
            Status::Info,
            "The graphics card shown here does not support hardware scheduling.",
        ),
        (Hags::Disabled, Some(2)) => Check::new(
            "hags",
            title,
            Status::Warn,
            "Enabled in Windows settings but still inactive on this card. You may need to restart Windows.",
        ),
        (Hags::Disabled, _) => Check::new(
            "hags",
            title,
            Status::Warn,
            "Off: DLSS Frame Generation cannot run without it.",
        )
        .fix("Turn on", true, true),
        (Hags::Unavailable, mode) => hags_check(mode),
    }
}

fn hags_check(mode: Option<u32>) -> Check {
    let title = HAGS_TITLE;
    match mode {
        Some(2) => Check::new(
            "hags",
            title,
            Status::Ok,
            "Enabled in Windows settings. The current state could not be checked.",
        ),
        Some(1) => Check::new(
            "hags",
            title,
            Status::Warn,
            "Disabled in Windows settings. The current state could not be checked.",
        )
        .fix("Turn on", true, true),
        // A missing override, an unknown mode or a failed read cannot establish Off (#269).
        _ => Check::new("hags", title, Status::Info, "Could not be checked."),
    }
}

/// Files of the game dump whose absence the title asserts on.
const GAME_FILES: &[(&str, &str)] = &[
    ("appdata0.rpf", "appdata0.rpf next to game_scarlett_master.exe"),
    (r"data\ttdb\graphics\ttdb_graphics.ttpf", r"data\ttdb\graphics\ttdb_graphics.ttpf"),
];

fn check_game_files(game_dir: &Path) -> Check {
    use crate::config::GAME_EXE;
    use std::io::Read;

    let title = "Game files";
    if game_dir.as_os_str().is_empty() {
        return Check::new("gamefiles", title, Status::Info, "Choose the game folder in Settings → Game & Paths first.");
    }
    // Basic DOS header sanity check only. It does not identify supported builds.
    let mut header = [0; 64];
    if fs::File::open(game_dir.join(GAME_EXE)).and_then(|mut f| f.read_exact(&mut header)).is_err()
        || !header.starts_with(b"MZ")
    {
        return Check::new(
            "gamefiles",
            title,
            Status::Bad,
            format!("Could not read a valid header from {GAME_EXE}. Check the game folder and verify the executable."),
        );
    }
    let missing: Vec<&str> = GAME_FILES.iter().filter(|(p, _)| !game_dir.join(p).is_file()).map(|(_, l)| *l).collect();
    if missing.is_empty() {
        Check::new("gamefiles", title, Status::Ok, "The files the game checks at start are there.")
    } else {
        Check::new("gamefiles", title, Status::Bad, format!("Missing: {}. Re-copy your game dump.", missing.join(", ")))
    }
}

/// Summary of files inside `shader-replace/` compared against VODKA's own shipped list.
#[derive(Debug, Default)]
pub struct ShaderPackAudit {
    pub vodka_files: usize,
    pub release_files: usize,
    pub missing_variants: usize,
    /// Shader files and pack markers that are not VODKA's (see [`release_shader_name`]).
    pub foreign_files: Vec<PathBuf>,
    pub foreign_dxil: usize,
    pub has_victory_marker: bool,
    pub is_source_tree: bool,
}

/// Resolves the active `shader-replace` directory the same way `process.rs` does.
pub fn resolve_shader_replace_dir(config: &Config, root: &Path) -> Option<PathBuf> {
    if !config.paths.shader_replace.as_os_str().is_empty() {
        return config.paths.shader_replace.is_dir().then(|| config.paths.shader_replace.clone());
    }
    let source_shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders/replace");
    [root.join("shader-replace"), source_shaders]
        .into_iter()
        .find(|p| p.is_dir())
}

/// Match the shader filenames packaged by scripts/build-release.ps1.
pub(crate) fn release_shader_name(name: &str) -> bool {
    let mut parts = name.split('.');
    let hash = parts.next().unwrap_or_default();
    hash.len() == 16
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && matches!(parts.next(), Some("compute" | "pixel" | "vertex" | "mesh"))
        && matches!(parts.next(), Some("dxil" | "views" | "interface"))
        && parts.next().is_none()
}

/// Audits `dir` for foreign shader-pack files (e.g. Victory/ReVictory or LarpCity packs
/// mixed into VODKA's `shader-replace/`).
pub fn audit_shader_replace(dir: &Path) -> ShaderPackAudit {
    let mut audit = ShaderPackAudit::default();
    let Ok(entries) = fs::read_dir(dir) else {
        return audit;
    };
    let files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .collect();
    // Dev checkouts pointing directly at `shaders/replace` contain `.hlsl` sources.
    if files.iter().any(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("hlsl"))) {
        audit.is_source_tree = true;
        audit.vodka_files = files.len();
        return audit;
    }
    for path in files {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if SHIPPED_SHADERS.binary_search(&lower.as_str()).is_ok() {
            audit.vodka_files += 1;
            if RELEASE_SHADERS.binary_search(&name).is_ok() {
                audit.release_files += 1;
            }
        } else if lower == ".shader-pack-version" || release_shader_name(&lower) {
            if lower == ".shader-pack-version" {
                audit.has_victory_marker = true;
            }
            if lower.ends_with(".dxil") {
                audit.foreign_dxil += 1;
            }
            audit.foreign_files.push(path);
        }
    }
    audit.missing_variants = RELEASE_VARIANTS.iter().filter(|name| !dir.join(name).is_file()).count();
    audit.foreign_files.sort();
    audit
}

fn check_shader_replace(config: &Config, root: &Path) -> Check {
    let title = "Shader replacements";
    let Some(dir) = resolve_shader_replace_dir(config, root) else {
        return Check::new(
            "shaders",
            title,
            Status::Bad,
            "Missing shader-replace folder next to vodka.exe. Extract the full vodka-win64.zip archive (including shader-replace) into one folder.",
        );
    };
    let audit = audit_shader_replace(&dir);
    if !audit.foreign_files.is_empty() {
        let n = audit.foreign_files.len();
        let detail = if audit.has_victory_marker {
            format!(
                "Found {n} foreign file(s) in shader-replace (Victory / ReVictory shader pack detected via .shader-pack-version). Foreign shader packs use a different layout and cause missing pipelines / a black 3D world."
            )
        } else if audit.foreign_dxil > 0 {
            format!(
                "Found {n} unrecognized file(s) in shader-replace ({} foreign .dxil). Mixing shader packs from other forks (Victory, LarpCity, etc.) causes missing pipelines and a black 3D world.",
                audit.foreign_dxil
            )
        } else {
            format!(
                "Found {n} unrecognized extra file(s) in shader-replace. Clean them so only VODKA's shipped shaders remain."
            )
        };
        let status = if audit.has_victory_marker || audit.foreign_dxil > 0 {
            Status::Bad
        } else {
            Status::Warn
        };
        return Check::new("shaders", title, status, detail).fix("Remove foreign shaders", false, false);
    }
    if audit.vodka_files == 0 && !audit.is_source_tree {
        return Check::new(
            "shaders",
            title,
            Status::Bad,
            "The shader-replace folder has no VODKA shader files. Re-extract shader-replace from vodka-win64.zip.",
        );
    }
    if config.paths.shader_replace.as_os_str().is_empty() && !audit.is_source_tree
        && (audit.release_files < RELEASE_SHADERS.len() || audit.missing_variants != 0)
    {
        let missing = RELEASE_SHADERS.len().saturating_sub(audit.release_files) + audit.missing_variants;
        return Check::new(
            "shaders",
            title,
            Status::Warn,
            format!("Incomplete bundled shader pack ({missing} missing). Restore shader-replace from the matching VODKA release."),
        );
    }
    Check::new(
        "shaders",
        title,
        Status::Ok,
        format!("Clean ({} VODKA shader files, no foreign shader packs).", audit.vodka_files),
    )
}

/// Programs that remap controllers (and can swap or double buttons) and
/// overlays that hook the game's presentation.
const REMAPPERS: &[(&str, &str)] = &[
    ("ds4windows.exe", "DS4Windows"),
    ("dsx.exe", "DSX"),
    ("rewasd.exe", "reWASD"),
    ("rewasdengine.exe", "reWASD"),
    ("x360ce.exe", "x360ce"),
    ("joytokey.exe", "JoyToKey"),
    ("antimicrox.exe", "AntiMicroX"),
];
const OVERLAYS: &[(&str, &str)] = &[("rtss.exe", "RivaTuner Statistics Server"), ("msiafterburner.exe", "MSI Afterburner")];

fn running(list: &[(&str, &'static str)], procs: &[String]) -> Vec<&'static str> {
    let mut found: Vec<&'static str> = list.iter().filter(|(exe, _)| procs.iter().any(|p| p == exe)).map(|(_, n)| *n).collect();
    found.dedup();
    found
}

fn check_controllers(procs: &[String]) -> Check {
    let title = "Controller remappers";
    let found = running(REMAPPERS, procs);
    if found.is_empty() {
        Check::new(
            "remappers",
            title,
            Status::Ok,
            "None running. If buttons still feel swapped, turn off Steam Input for VODKA (when added to Steam) and the controller's own remap app (e.g. SCUF).",
        )
    } else {
        Check::new(
            "remappers",
            title,
            Status::Warn,
            format!(
                "{} running: it can swap triggers and bumpers or send each button twice. Close it while playing (VODKA reads Xbox, PlayStation and most pads directly).",
                found.join(", ")
            ),
        )
    }
}

fn check_overlays(procs: &[String]) -> Option<Check> {
    let found = running(OVERLAYS, procs);
    (!found.is_empty()).then(|| {
        Check::new(
            "overlays",
            "Overlays",
            Status::Warn,
            format!("{} running: its overlay can crash Frame Generation or cost frames. Close it if you have problems.", found.join(", ")),
        )
    })
}

#[cfg(windows)]
fn free_gb(path: &Path) -> Option<f64> {
    let drive = path.components().next()?.as_os_str().to_string_lossy().into_owned();
    let text = run("powershell.exe", &["-NoProfile", "-NonInteractive", "-Command", &format!("(Get-PSDrive '{}').Free", drive.trim_end_matches(':'))])?;
    text.trim().parse::<f64>().ok().map(|b| b / (1u64 << 30) as f64)
}

#[cfg(not(windows))]
fn free_gb(_path: &Path) -> Option<f64> {
    None
}

fn check_memory(facts: &Facts, cache_dir: &Path) -> Check {
    let title = "Memory and disk";
    let mut notes = Vec::new();
    let mut status = Status::Ok;
    if facts.ram_gb > 0.0 {
        if facts.ram_gb < 15.0 {
            status = Status::Warn;
            notes.push(format!("{:.0} GB RAM: 16 GB or more is needed; keep the pagefile System Managed and close other apps.", facts.ram_gb));
        } else {
            notes.push(format!("{:.0} GB RAM.", facts.ram_gb));
        }
    }
    if let Some(free) = (!cache_dir.as_os_str().is_empty()).then(|| free_gb(cache_dir)).flatten() {
        if free < 20.0 {
            status = Status::Warn;
            notes.push(format!("Only {free:.0} GB free on the shader cache drive: keep at least 20 GB free."));
        } else {
            notes.push(format!("{free:.0} GB free on the shader cache drive."));
        }
    }
    Check::new("memory", title, status, notes.join(" "))
}

// Setup can fall back to the launcher directory for unrelated checks. Having
// a root directory therefore says nothing about whether the runner is valid.
fn setup_runner(exe: &Path) -> Result<&Path> {
    crate::config::validate_path("larpExe", exe)?;
    Ok(exe)
}

/// Every check, for the launcher's config and the settings it read.
/// `wanted_texture` is the launcher's own recommendation (`recommend.ts`).
pub fn run_checks(
    config: &Config,
    root: &Path,
    console: &str,
    texture: &str,
    wanted_texture: Option<&str>,
) -> Vec<Check> {
    let facts = facts();
    let procs = processes();
    let mut checks = vec![check_gpu(&facts)];
    checks.push(check_rebar(&facts));
    checks.extend(check_driver(&facts));
    checks.extend(check_preset(&facts, console, texture, wanted_texture));
    checks.push(check_pagefile(&facts));
    if let Ok(exe) = setup_runner(&config.paths.larp_exe) {
        if let Some(reason) = crate::cpu::incompatibility(exe) {
            checks.push(Check::new("cpu", "CPU", Status::Bad, reason));
        } else {
            checks.extend(check_nvprofile(&facts, exe, root));
        }
        checks.extend(check_gpu_preference(&facts, exe));
    }
    checks.extend(check_hags(&facts));
    checks.push(check_game_files(&config.paths.game_dir));
    checks.push(check_shader_replace(config, root));
    checks.push(check_controllers(&procs));
    checks.extend(check_overlays(&procs));
    checks.push(check_memory(&facts, &config.paths.cache_dir));
    checks
}

enum SetupFix<'a> {
    Pagefile,
    Hags,
    NvProfile(&'a Path),
    GpuPref(&'a Path),
    Shaders,
}

// An explicit fix can arrive independently of the last automatic check.
fn setup_fix<'a>(id: &str, exe: &'a Path) -> Result<SetupFix<'a>> {
    match id {
        "pagefile" => Ok(SetupFix::Pagefile),
        "hags" => Ok(SetupFix::Hags),
        "nvprofile" => Ok(SetupFix::NvProfile(setup_runner(exe)?)),
        "gpupref" => Ok(SetupFix::GpuPref(setup_runner(exe)?)),
        "shaders" => Ok(SetupFix::Shaders),
        other => bail!("Nothing to apply for {other}"),
    }
}

/// Applies the system fix of check `id` (the preset is the frontend's).
pub fn apply(id: &str, config: &Config, root: &Path) -> Result<String> {
    match setup_fix(id, &config.paths.larp_exe)? {
        SetupFix::Pagefile => {
            let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
            elevated_powershell(&format!(
                "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Memory Management' -Name PagingFiles -Type MultiString -Value '{drive}\\pagefile.sys 0 0'"
            ))?;
            Ok("Pagefile set to System Managed. Restart Windows to apply it.".into())
        }
        SetupFix::Hags => {
            elevated_powershell(
                "Set-ItemProperty -Path 'HKLM:\\SYSTEM\\CurrentControlSet\\Control\\GraphicsDrivers' -Name HwSchMode -Type DWord -Value 2",
            )?;
            Ok("Hardware-accelerated GPU scheduling turned on. Restart Windows to apply it.".into())
        }
        SetupFix::NvProfile(exe) => {
            if let Some(reason) = crate::cpu::incompatibility(exe) {
                bail!(reason);
            }
            if crate::process::run_nvprofile_elevated(exe, root) {
                Ok("NVIDIA shader cache profile applied.".into())
            } else {
                bail!("The NVIDIA profile was not applied (administrator approval canceled or failed).")
            }
        }
        SetupFix::GpuPref(exe) => {
            set_gpu_pref_high(exe).context("Windows refused the GPU preference.")?;
            Ok("vodka.exe now runs on the High performance GPU.".into())
        }
        SetupFix::Shaders => {
            let dir = resolve_shader_replace_dir(config, root)
                .context("Could not find the shader-replace folder to clean.")?;
            let audit = audit_shader_replace(&dir);
            let mut removed = 0usize;
            for file in &audit.foreign_files {
                fs::remove_file(file)
                    .with_context(|| format!("Removing foreign shader file {}", file.display()))?;
                removed += 1;
            }
            if removed == 0 {
                Ok("shader-replace is already clean.".into())
            } else {
                Ok(format!(
                    "Removed {removed} foreign file(s) from shader-replace. Run Prepare Shaders once if needed."
                ))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Saves from LarpCity
// ---------------------------------------------------------------------------

use crate::save_import::{TITLE, story_slots};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveSource {
    /// The `data` folder holding `7952987A\saves`.
    pub data_dir: PathBuf,
    pub label: String,
    pub chosen: bool,
    /// Story save slots (`SARC*`).
    pub slots: usize,
    /// Newest save, seconds since 1970.
    pub newest: u64,
}

/// LarpCity's data folders: `%LOCALAPPDATA%\larp\data`, the folders its
/// launchers keep beside `larp.exe` under `%LOCALAPPDATA%` (two levels), and
/// `extra` (a folder the user picked). VODKA's own `current` is left out.
pub fn find_saves(current: &Path, extra: Option<&Path>) -> Vec<SaveSource> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        candidates.push((local.join("larp").join("data"), "LarpCity (AppData)".into()));
        for entry in fs::read_dir(&local).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if !(name.contains("larp") || name.contains("americas") || name.contains("gta")) {
                continue;
            }
            for sub in fs::read_dir(entry.path()).into_iter().flatten().flatten() {
                candidates.push((sub.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                for deeper in fs::read_dir(sub.path()).into_iter().flatten().flatten() {
                    candidates.push((deeper.path().join("data"), entry.file_name().to_string_lossy().into_owned()));
                }
            }
        }
    }
    candidates.extend(earlier_vodka(current));
    collect_sources(current, candidates, extra)
}

/// The translator (and fast-mesh mode) that last finished preparing the shaders of a cache folder.
const PREPARED_BY: &str = "shaders-prepared-by.txt";

/// Notes that this version prepared the shaders of `cache_dir`, and whether
/// fast-mesh pipelines (`LARP_MESH_FAST=1`) were built in the same run.
pub fn mark_shaders_prepared(cache_dir: &Path, fast_mesh: bool) -> std::io::Result<()> {
    let note = format!("{};fast={}", env!("VODKA_TRANSLATOR_ID"), u8::from(fast_mesh));
    fs::write(cache_dir.join(PREPARED_BY), note)
}

fn parse_prepared_by(text: &str) -> Option<(&str, Option<bool>)> {
    let mut parts = text.trim().split(';');
    let id = parts.next()?.trim();
    if id.is_empty() {
        return None;
    }
    let mut fast = None;
    for part in parts {
        match part.trim() {
            "fast=1" => fast = Some(true),
            "fast=0" => fast = Some(false),
            _ => {}
        }
    }
    Some((id, fast))
}

fn shaders_state_for(cache_dir: &Path, translator_id: &str, wants_fast: bool) -> &'static str {
    if !shaders_prepared(cache_dir) {
        return "missing";
    }
    let raw = match fs::read_to_string(cache_dir.join(PREPARED_BY)) {
        Ok(raw) => raw,
        Err(_) => return "outdated",
    };
    match parse_prepared_by(&raw) {
        Some((id, _)) if id != translator_id => "outdated",
        Some((_, Some(false))) | Some((_, None)) if wants_fast => "outdated-fast",
        Some(_) => "ready",
        None => "outdated",
    }
}

/// `ready`, `missing`, `outdated` (translator changed, e.g. v1.6.0 -> v1.7.0),
/// or `outdated-fast` (same translator, prepared without fast-mesh while this
/// PC now wants it). Going from fast-mesh ON to OFF stays `ready`.
pub fn shaders_state(cache_dir: &Path, wants_fast: bool) -> &'static str {
    shaders_state_for(cache_dir, env!("VODKA_TRANSLATOR_ID"), wants_fast)
}

/// Raised by hand when the engine's own way of preparing everything changes.
const COMPLETE_LOAD_REVISION: &str = "p1";

/// What a complete loading is good for: this graphics driver, this version's
/// shader translator, the replaced shaders in use, and the fast-mesh / AMD FP
/// switches. The engine repeats what it must when any is another one.
pub fn complete_load_key(
    shader_replace: Option<&Path>,
    lowspec_fast_mesh: bool,
    lowspec_amd_fast_fp: bool,
) -> String {
    // NVIDIA's version carries its release number after it.
    let driver = crate::hardware::detect().driver_version;
    let driver = driver.as_deref().and_then(|v| v.split(' ').next()).unwrap_or("unknown");
    let replaced = shader_replace.map_or(0, folder_id);
    format!(
        "{driver};{};{replaced:016x};{COMPLETE_LOAD_REVISION};fast={};fp={}",
        env!("VODKA_TRANSLATOR_ID"),
        u8::from(lowspec_fast_mesh),
        u8::from(lowspec_amd_fast_fp),
    )
}

/// Identifies the files directly in `dir`, by name and content (FNV-1a).
fn folder_id(dir: &Path) -> u64 {
    let mut files: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .map(|entry| (entry.file_name().to_string_lossy().to_ascii_lowercase(), entry.path()))
        .collect();
    files.sort();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for (name, path) in files {
        for byte in name.into_bytes().into_iter().chain([0]).chain(fs::read(path).unwrap_or_default()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    hash
}

/// How far the engine got with it, by its note in the pipeline cache: `first`,
/// `partial`, `ready`, or, for one finished under another key, what changed:
/// `driver` or `update`.
pub fn complete_load_state(cache_dir: &Path, key: &str) -> &'static str {
    let note = fs::read_to_string(cache_dir.join("pipelines").join("full-preparation.txt")).unwrap_or_default();
    let value = |name: &str| {
        note.lines().find_map(|line| line.split_once('=').filter(|(k, _)| k.trim() == name).map(|(_, v)| v.trim()))
    };
    let (made_for, state) = (value("key").unwrap_or_default(), value("state").unwrap_or_default());
    match state {
        "done" if made_for == key => "ready",
        "partial" if made_for == key => "partial",
        "done" if made_for.split(';').next() != key.split(';').next() => "driver",
        "done" => "update",
        _ => "first",
    }
}

/// Whether the shader cache holds about what Prepare Shaders leaves (some
/// 25,000 programs). Entries are spread evenly over 256 folders by their hash,
/// so a few folders tell the size without listing them all.
fn shaders_prepared(cache_dir: &Path) -> bool {
    const ENOUGH: usize = 15_000;
    let sample = (0..256usize).step_by(32);
    let shards = sample.len();
    let entries: usize = sample
        .map(|n| fs::read_dir(cache_dir.join("shaders").join(format!("{n:02x}"))).map_or(0, |dir| dir.count()))
        .sum();
    entries * 256 / shards >= ENOUGH
}

/// Story save slots in the data folder in use.
pub fn count_saves(current: &Path) -> usize {
    story_slots(&current.join(TITLE).join("saves")).0
}

/// Data folders of other VODKA copies: a new version unpacked in a new folder
/// starts without saves, and the old ones are still beside the old launcher.
/// Looks beside the folder in use, in its drive, and where downloads end up.
fn earlier_vodka(current: &Path) -> Vec<(PathBuf, String)> {
    let mut places: Vec<PathBuf> = Vec::new();
    // <place>\<this VODKA>\data, or one folder deeper.
    places.extend(current.ancestors().skip(2).take(2).map(Path::to_owned));
    places.extend(current.ancestors().last().map(Path::to_owned));
    if let Some(home) = std::env::var_os("USERPROFILE").map(PathBuf::from) {
        places.extend(["Downloads", "Desktop", "Documents", r"OneDrive\Desktop", r"OneDrive\Documents"].map(|dir| home.join(dir)));
    }
    places.extend(std::env::var_os("LOCALAPPDATA").map(PathBuf::from));
    vodka_data_dirs(&places)
}

fn vodka_data_dirs(places: &[PathBuf]) -> Vec<(PathBuf, String)> {
    let folders = |dir: &Path| {
        fs::read_dir(dir).into_iter().flatten().flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .collect::<Vec<_>>()
    };
    let mut found = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for place in places.iter().filter(|place| seen.insert(place.to_path_buf())) {
        for folder in folders(place) {
            let name = folder.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            // Unpacking often makes a folder inside a folder of the same name.
            let inner = if ["vodka", "nomesh", "lowspec", "gta"].iter().any(|word| name.contains(word)) {
                folders(&folder)
            } else {
                Vec::new()
            };
            for dir in std::iter::once(folder).chain(inner) {
                if !dir.join("vodka-launcher.exe").is_file() && !dir.join("vodka.exe").is_file() {
                    continue;
                }
                let label = format!("VODKA ({})", dir.file_name().unwrap_or_default().to_string_lossy());
                // Its settings may name a data folder elsewhere.
                let chosen = fs::read(dir.join("launcher-config.json")).ok()
                    .and_then(|bytes| {
                        let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
                        serde_json::from_slice::<serde_json::Value>(json).ok()
                    })
                    .and_then(|config| config["paths"]["dataDir"].as_str().map(PathBuf::from))
                    .filter(|data| data.is_absolute());
                found.extend(chosen.map(|data| (data, label.clone())));
                found.push((dir.join("data"), label));
            }
        }
    }
    found
}

fn chosen_data_dirs(folder: &Path) -> impl Iterator<Item = PathBuf> {
    // Import expects the data root even when the picker starts inside the title.
    let title = if folder
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("saves"))
    {
        folder.parent()
    } else {
        Some(folder)
    };
    let data = title
        .filter(|dir| {
            dir.file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case(TITLE))
        })
        .and_then(Path::parent);
    data.into_iter()
        .map(Path::to_owned)
        .chain([folder.to_owned(), folder.join("data")])
}

fn collect_sources(
    current: &Path,
    candidates: Vec<(PathBuf, String)>,
    extra: Option<&Path>,
) -> Vec<SaveSource> {
    // Different data roots can share a title directory through a junction.
    let mut seen = std::collections::HashSet::new();
    if let Ok(saves) = fs::canonicalize(current.join(TITLE).join("saves")) {
        seen.insert(saves);
    }
    let mut found: Vec<SaveSource> = Vec::new();
    // Deduplication keeps the first match, so give the explicit selection priority.
    let chosen = extra
        .into_iter()
        .flat_map(chosen_data_dirs)
        .map(|dir| (dir, "Chosen folder".to_owned(), true));
    let automatic = candidates
        .into_iter()
        .map(|(dir, label)| (dir, label, false));
    for (dir, label, chosen) in chosen.chain(automatic) {
        let saves = dir.join(TITLE).join("saves");
        if !saves.is_dir() {
            continue;
        }
        let Ok(canonical) = fs::canonicalize(&saves) else {
            continue;
        };
        let (slots, newest) = story_slots(&saves);
        // Only a usable folder counts as seen: reached through a junction the
        // same saves are refused, and must not hide the real folder.
        if slots > 0 && seen.insert(canonical) {
            found.push(SaveSource {
                data_dir: dir,
                label,
                chosen,
                slots,
                newest,
            });
        }
    }
    found.sort_by(|a, b| b.newest.cmp(&a.newest));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_runner_rejects_invalid_checks_and_fixes() {
        let temp = tempfile::tempdir().unwrap();
        let title = temp.path().join(crate::config::GAME_EXE);
        let launcher = temp.path().join("VODKA-Launcher.exe");
        let missing = temp.path().join("missing.exe");
        fs::write(&title, b"fixture").unwrap();
        fs::write(&launcher, b"fixture").unwrap();

        for exe in [title.as_path(), launcher.as_path(), missing.as_path(), Path::new("relative.exe")] {
            assert!(setup_runner(exe).is_err(), "{}", exe.display());
            for id in ["nvprofile", "gpupref"] {
                assert!(setup_fix(id, exe).is_err(), "{id}: {}", exe.display());
            }
        }
        assert!(matches!(setup_fix("pagefile", &title), Ok(SetupFix::Pagefile)));
        assert!(matches!(setup_fix("hags", &title), Ok(SetupFix::Hags)));
        assert!(matches!(setup_fix("shaders", &title), Ok(SetupFix::Shaders)));
    }

    #[test]
    fn setup_runner_allows_a_renamed_runner_beside_the_title() {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join(crate::config::GAME_EXE), b"fixture").unwrap();
        let runner = temp.path().join("portable.EXE");
        fs::write(&runner, b"fixture").unwrap();
        let exe = runner.as_path();
        assert_eq!(setup_runner(exe).unwrap(), exe);
        assert!(matches!(setup_fix("nvprofile", exe), Ok(SetupFix::NvProfile(p)) if p == exe));
        assert!(matches!(setup_fix("gpupref", exe), Ok(SetupFix::GpuPref(p)) if p == exe));
    }

    #[test]
    fn presets_follow_vram() {
        assert_eq!(recommended_preset(4.0), Some(("series-s", "2 levels down")));
        assert_eq!(recommended_preset(5.9), Some(("series-s", "1 level down")));
        assert_eq!(recommended_preset(8.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(10.0), Some(("series-s", "default")));
        assert_eq!(recommended_preset(12.0), None);
        assert_eq!(recommended_preset(0.0), None);
    }

    #[test]
    fn pagefile_values_are_read() {
        assert_eq!(parse_pagefile(r"?:\pagefile.sys"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 0 0"), Pagefile::Managed);
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 16 4096"), Pagefile::Custom(4096));
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 1024 2048\0D:\pagefile.sys 8192 32768"), Pagefile::Custom(34816));
        assert_eq!(parse_pagefile(""), Pagefile::None);
        // Issue #236: configured non-C: managed pagefile drive is respected instead of assuming C:.
        assert_eq!(managed_pagefile_drives(r"g:\pagefile.sys 0 0", None, "C:"), vec!["G:"]);
        assert_eq!(
            managed_pagefile_drives(r"C:\pagefile.sys 1024 2048\0G:\pagefile.sys 0 0", None, "C:"),
            vec!["G:"]
        );
        assert_eq!(
            managed_pagefile_drives(r"?:\pagefile.sys", Some(r"\??\G:\pagefile.sys"), "C:"),
            vec!["G:"]
        );
        assert_eq!(managed_pagefile_drives(r"?:\pagefile.sys", None, "C:"), vec!["C:"]);
    }

    #[test]
    fn fixed_pagefiles_count_each_path_once_and_saturate() {
        assert_eq!(
            parse_pagefile(r"C:\pagefile.sys 2048 12288\0D:\pagefile.sys 2048 12288"),
            Pagefile::Custom(24576)
        );
        assert_eq!(
            parse_pagefile(r"C:\pagefile.sys 16 4096\0\??\c:\PAGEFILE.SYS 16 2048"),
            Pagefile::Custom(4096)
        );
        assert_eq!(
            parse_pagefile(r"D:\Page Files\one.sys 16 4096\0D:\Page Files\two.sys 16 2048"),
            Pagefile::Custom(6144)
        );
        assert_eq!(
            parse_pagefile(r"C:\pagefile.sys 16 18446744073709551615\0D:\pagefile.sys 16 4096"),
            Pagefile::Custom(u64::MAX)
        );
        assert_eq!(parse_pagefile(r"C:\pagefile.sys 16 4096\0D:\pagefile.sys 0 0"), Pagefile::Managed);
    }

    #[test]
    fn reg_query_output_is_parsed() {
        let data = r"C:\pagefile.sys 16 4096\0D:\pagefile.sys 0 0";
        let text = format!("\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\...\r\n    PagingFiles    REG_MULTI_SZ    {data}\r\n\r\n");
        assert_eq!(parse_reg_value(&text, "PagingFiles").as_deref(), Some(data));
    }

    #[test]
    fn gpu_preference_matches_whole_fields_and_preserves_other_settings() {
        let current = "AutoHDREnable=1;GpuPreference=1;Other=ゲーム;GpuPreference=1;";
        let updated = high_performance_value(current);
        assert_eq!(updated, "GpuPreference=2;AutoHDREnable=1;Other=ゲーム;");
        assert_eq!(high_performance_value(&updated), updated);
        assert_eq!(high_performance_value(""), "GpuPreference=2;");
        for value in [updated.as_str(), "Other=1;gpupreference=2"] {
            let check = gpu_pref_check(Some(value));
            assert_eq!((check.status, check.fix), (Status::Ok, None));
        }
        for value in ["", current, "GpuPreference=20;", "OtherGpuPreference=2;"] {
            let check = gpu_pref_check(Some(value));
            assert_eq!((check.status, check.fix), (Status::Warn, Some("Use High performance GPU")));
        }
        let unreadable = gpu_pref_check(None);
        assert_eq!((unreadable.status, unreadable.fix), (Status::Info, None));
    }

    #[test]
    fn only_explicitly_disabled_hags_offers_an_admin_fix() {
        let on = hags_check(Some(2));
        assert_eq!((on.status, on.fix), (Status::Ok, None));
        let off = hags_check(Some(1));
        assert_eq!((off.status, off.fix), (Status::Warn, Some("Turn on")));
        assert!(off.admin && off.reboot);
        for mode in [None, Some(0), Some(3)] {
            let unknown = hags_check(mode);
            assert_eq!((unknown.status, unknown.fix), (Status::Info, None));
            assert!(!unknown.admin && !unknown.reboot);
        }
    }

    #[test]
    fn game_files_require_a_readable_dos_header_and_the_startup_files() {
        assert_eq!(check_game_files(Path::new("")).status, Status::Info);
        let temp = tempfile::tempdir().unwrap();
        for (relative, _) in GAME_FILES {
            let file = temp.path().join(relative);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"fixture").unwrap();
        }
        let exe = temp.path().join(crate::config::GAME_EXE);
        assert_eq!(check_game_files(temp.path()).status, Status::Bad);
        for invalid in [b"".as_slice(), b"MZ", &[0; 64]] {
            fs::write(&exe, invalid).unwrap();
            assert_eq!(check_game_files(temp.path()).status, Status::Bad);
        }
        let mut header = [0; 64];
        header[..2].copy_from_slice(b"MZ");
        fs::write(exe, header).unwrap();
        assert_eq!(check_game_files(temp.path()).status, Status::Ok);
        fs::remove_file(temp.path().join(GAME_FILES[0].0)).unwrap();
        let missing = check_game_files(temp.path());
        assert_eq!(missing.status, Status::Bad);
        assert!(missing.detail.contains(GAME_FILES[0].1));
    }

    #[test]
    fn live_hags_state_wins_over_registry_intent() {
        for mode in [None, Some(0), Some(1), Some(2), Some(3)] {
            let on = hags_status(Hags::Enabled, mode);
            assert_eq!((on.status, on.fix), (Status::Ok, None));
            assert!(!on.admin && !on.reboot);
            let unsupported = hags_status(Hags::Unsupported, mode);
            assert_eq!((unsupported.status, unsupported.fix), (Status::Info, None));
            assert!(!unsupported.admin && !unsupported.reboot);
            assert!(unsupported.detail.contains("does not support"));

            let off = hags_status(Hags::Disabled, mode);
            assert_eq!(off.status, Status::Warn);
            if mode == Some(2) {
                assert!(off.detail.contains("restart Windows"));
                assert!(off.fix.is_none() && !off.admin && !off.reboot);
            } else {
                assert_eq!(off.fix, Some("Turn on"));
                assert!(off.admin && off.reboot);
            }

            let fallback = hags_status(Hags::Unavailable, mode);
            assert!(
                fallback
                    .detail
                    .to_ascii_lowercase()
                    .ends_with("could not be checked.")
            );
            assert_eq!(fallback.fix, (mode == Some(1)).then_some("Turn on"));
            match mode {
                Some(2) => assert_eq!(fallback.status, Status::Ok),
                Some(1) => assert_eq!(fallback.status, Status::Warn),
                _ => assert_eq!(fallback.status, Status::Info),
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn setup_queries_only_the_displayed_nvidia_card_even_without_a_driver_version() {
        use windows::Win32::Foundation::LUID;
        let card = |id, vendor, umd| crate::hardware::Adapter {
            luid: LUID {
                LowPart: id,
                HighPart: -1,
            },
            gpu: format!("Card {id}"),
            vendor,
            device_id: 0,
            vram: 8 << 30,
            vram_budget: None,
            uma: None,
            mesh_shaders: None,
            ray_tracing: None,
            umd,
        };
        let second = || card(2, 0x10de, Some((32u64 << 48) | (15 << 16) | 7242));
        let facts = adapter_facts(vec![card(1, 0x10de, None), second()], |luid| {
            assert_eq!((luid.LowPart, luid.HighPart), (1, -1));
            Hags::Disabled
        });
        assert_eq!(facts.adapters, 2);
        assert_eq!(facts.gpu, "Card 1");
        assert_eq!(facts.nvidia_driver, None);
        assert_eq!(facts.hags, Hags::Disabled);

        let facts = adapter_facts(vec![second(), card(3, 0x8086, None)], |luid| {
            assert_eq!(luid.LowPart, 2);
            Hags::Unavailable
        });
        assert_eq!(facts.nvidia_driver, Some((572, 42)));
        assert_eq!(facts.hags, Hags::Unavailable);
        for cards in [vec![], vec![card(3, 0x1002, None), second()]] {
            let facts = adapter_facts(cards, |_| panic!("unexpected live query"));
            assert!(check_hags(&facts).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn failed_hags_open_never_queries_or_closes() {
        use windows::Win32::Foundation::{LUID, NTSTATUS};
        let state = query_hags(
            LUID::default(),
            |_| NTSTATUS(-1),
            |_| panic!("query after failed open"),
            |_| panic!("close after failed open"),
        );
        assert_eq!(state, Hags::Unavailable);
    }

    #[cfg(windows)]
    #[test]
    fn wddm_caps_and_query_failures_close_the_opened_adapter() {
        use windows::Wdk::Graphics::Direct3D::{D3DKMT_WDDM_2_7_CAPS, KMTQAITYPE_WDDM_2_7_CAPS};
        use windows::Win32::Foundation::{LUID, NTSTATUS};
        for (bits, expected) in [
            (None, Hags::Unavailable),
            (Some(0b00), Hags::Unsupported),
            (Some(0b10), Hags::Unsupported),
            (Some(0b01), Hags::Disabled),
            (Some(0b11), Hags::Enabled),
            (Some(0b111), Hags::Enabled),
            (Some(0b101), Hags::Disabled),
        ] {
            let mut closed = false;
            let state = query_hags(
                LUID {
                    LowPart: 5,
                    HighPart: -1,
                },
                |open| {
                    assert_eq!(
                        (open.AdapterLuid.LowPart, open.AdapterLuid.HighPart),
                        (5, -1)
                    );
                    open.hAdapter = 7;
                    NTSTATUS(0)
                },
                |query| {
                    assert_eq!(query.hAdapter, 7);
                    assert_eq!(query.Type, KMTQAITYPE_WDDM_2_7_CAPS);
                    assert_eq!(
                        query.PrivateDriverDataSize as usize,
                        std::mem::size_of::<D3DKMT_WDDM_2_7_CAPS>()
                    );
                    let Some(bits) = bits else {
                        return NTSTATUS(-1);
                    };
                    // SAFETY: query_hags supplies a live, aligned caps buffer of the size above.
                    unsafe {
                        (*query.pPrivateDriverData.cast::<D3DKMT_WDDM_2_7_CAPS>())
                            .Anonymous
                            .Value = bits;
                    }
                    NTSTATUS(0)
                },
                |close| {
                    assert_eq!(close.hAdapter, 7);
                    closed = true;
                    NTSTATUS(0)
                },
            );
            assert!(closed);
            assert_eq!(state, expected);
        }
    }

    #[test]
    fn radeon_does_not_offer_nvidia_fixes() {
        let facts = Facts { vendor: 0x1002, gpu: "AMD Radeon".into(), vram_gb: 12., ..Facts::default() };
        let check = check_gpu(&facts);
        assert_eq!(check.status, Status::Info);
        assert!(check.fix.is_none());
        assert!(check_driver(&facts).is_none());
    }

    #[test]
    fn nvidia_versions_come_from_the_umd_version() {
        // 32.0.15.7216
        let umd = (32u64 << 48) | (15 << 16) | 7216;
        assert_eq!(nvidia_version(umd), Some((572, 16)));
        // 32.0.16.2147 → 621.47
        assert_eq!(
            nvidia_version((32u64 << 48) | (16 << 16) | 2147),
            Some((621, 47))
        );
        assert_eq!(nvidia_version(0), None);
        assert_eq!(nvidia_version((15 << 16) | 7242), None);
        assert_eq!(nvidia_version((32u64 << 48) | (15 << 16) | 10000), None);
    }

    #[test]
    fn chosen_save_folders_resolve_to_the_data_root() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let title = data.join(TITLE);
        let saves = title.join("saves");
        let other = data.join("other");
        let slot = saves.join("profile/game/SARC0001");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("save"), b"story").unwrap();
        fs::create_dir(&other).unwrap();
        // Supply all candidates here so tests never inspect real AppData.
        let find = |current: &Path, picked: &Path| collect_sources(current, vec![], Some(picked));
        for picked in [temp.path(), &data, &title, &saves] {
            let found = find(&other, picked);
            assert_eq!(found.len(), 1, "{picked:?}");
            assert_eq!(found[0].data_dir, data);
            assert_eq!(found[0].slots, 1);
            assert!(found[0].chosen);
            assert!(find(&data, picked).is_empty());
        }
        assert!(find(&other, &saves.join("profile")).is_empty());
        fs::remove_file(slot.join("save")).unwrap();
        assert!(find(&other, &saves).is_empty());
    }

    #[test]
    fn picker_prefers_a_duplicate_choice_and_never_marks_unrelated_sources() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("automatic");
        let current = root.path().join("current");
        for dir in [&data, &current] {
            let slot = dir.join(TITLE).join("saves/profile/game/SARC0001");
            fs::create_dir_all(&slot).unwrap();
            fs::write(slot.join("save"), b"story").unwrap();
        }
        let find = |picked: &Path| {
            collect_sources(
                &current,
                vec![(data.clone(), "automatic".into())],
                Some(picked),
            )
        };
        let saves = data.join(TITLE).join("saves");
        let duplicate = find(&saves);
        assert_eq!(duplicate.len(), 1);
        assert!(duplicate[0].chosen);
        assert_eq!(duplicate[0].label, "Chosen folder");
        for picked in [
            saves.join("profile"),
            current.join(TITLE).join("saves"),
            root.path().join("missing"),
        ] {
            let sources = find(&picked);
            assert_eq!(sources.len(), 1, "{picked:?}");
            assert_eq!(sources[0].data_dir, data);
            assert!(!sources[0].chosen, "{picked:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn picker_excludes_and_deduplicates_aliased_title_directories() {
        let temp = tempfile::tempdir().unwrap();
        let data = temp.path().join("data");
        let alias = temp.path().join("alias");
        let slot = data.join(TITLE).join("saves/profile/game/SARC0001");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("save"), b"story").unwrap();
        fs::create_dir(&alias).unwrap();
        std::os::unix::fs::symlink(data.join(TITLE), alias.join(TITLE)).unwrap();

        assert!(collect_sources(&data, vec![], Some(&alias)).is_empty());
        let automatic = vec![(data, "automatic".into())];
        let found = collect_sources(&temp.path().join("current"), automatic, Some(&alias));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].data_dir, alias);
        assert!(found[0].chosen);
    }

    use crate::save_import::save_layout;

    #[test]
    fn picker_dates_the_highest_readable_version_without_cleaning_up() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("A");
        let b = root.path().join("B");
        let saves = a.join(TITLE).join("saves");
        let slot = save_layout::container_dir(&saves.join("profile/title"), "SARC0001");
        let other = save_layout::container_dir(&b.join(TITLE).join("saves/profile/title"), "SARC0002");
        let write = |slot: &Path, version: &str, name: &str, blobs: &[&str], seconds: u64| {
            let path = slot.join(version);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("0"), b"data").unwrap();
            let file = path.join("manifest");
            fs::write(&file, save_layout::manifest(name, "", blobs)).unwrap();
            let time = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            fs::File::options()
                .write(true)
                .open(file)
                .unwrap()
                .set_modified(time)
                .unwrap();
        };

        write(&slot, "v1", "SARC0001", &["story"], 100);
        write(&slot, "v2", "SARC0001", &["story", "second"], 300);
        write(&slot, "v3", "SARC0002", &["story"], 400);
        write(&slot, "v4", "SARC0001", &["story"], 500);
        fs::write(slot.join("v4/manifest"), b"torn").unwrap();
        write(&slot, "v05", "SARC0001", &["story"], 600);
        write(&slot, "v6.new", "SARC0001", &["story"], 700);
        write(&other, "v1", "SARC0002", &["story"], 200);

        let sources = || {
            collect_sources(
                root.path(),
                vec![(a.clone(), "A".into()), (b.clone(), "B".into())],
                None,
            )
            .into_iter()
            .map(|s| (s.label, s.newest))
            .collect::<Vec<_>>()
        };
        assert_eq!(sources(), [("B".into(), 200), ("A".into(), 100)]);
        fs::write(slot.join("v2/1"), b"second").unwrap();
        assert_eq!(sources(), [("A".into(), 300), ("B".into(), 200)]);
        write(&slot, "v10", "SARC0001", &["story"], 200);
        assert_eq!(story_slots(&saves), (1, 200));
        for version in ["v1", "v2", "v3", "v4", "v05", "v6.new", "v10"] {
            assert!(slot.join(version).join("0").is_file());
        }
    }

    #[test]
    fn picker_keeps_legacy_blobs_and_skips_empty_or_deleted_slots() {
        let root = tempfile::tempdir().unwrap();
        let game = root.path().join("profile/title");
        let legacy = game.join("SARC0001");
        fs::create_dir_all(&legacy).unwrap();
        fs::write(legacy.join(".display"), b"label").unwrap();
        fs::write(game.join("SARC0002"), b"not a directory").unwrap();
        fs::create_dir_all(game.join("SARC0003.gone")).unwrap();
        fs::write(game.join("SARC0003.gone/save"), b"deleted").unwrap();
        let torn = save_layout::container_dir(&game, "SARC0004").join("v1");
        fs::create_dir_all(&torn).unwrap();
        fs::write(torn.join("0"), b"no manifest").unwrap();
        assert_eq!(story_slots(root.path()), (0, 0));
        fs::write(legacy.join("old%20save"), b"story").unwrap();
        assert_eq!(story_slots(root.path()).0, 1);
    }


    #[test]
    fn saves_import_keeps_a_backup() {
        let temp = tempfile::tempdir().unwrap();
        let larp = temp.path().join("larp").join("data");
        let game = larp.join(TITLE).join("saves").join("0009000000000001").join("t");
        let slot = save_layout::container_dir(&game, "SARC0001").join("v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), b"save").unwrap();
        fs::write(slot.join("manifest"), save_layout::manifest("SARC0001", "", &["story"])).unwrap();
        let vodka = temp.path().join("vodka");
        let own = vodka.join(TITLE).join("saves").join("old");
        fs::create_dir_all(&own).unwrap();

        // Keep the test independent of any real saves under LOCALAPPDATA.
        let found = collect_sources(&vodka, vec![(larp.clone(), "fixture".into())], None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].slots, 1);

        let message = crate::save_import::import_saves(&larp, &vodka).unwrap();
        assert!(message.contains("Imported 2"), "{message}");
        assert!(vodka.join(TITLE).join("saves").join("0009000000000001").is_dir());
        let backups = fs::read_dir(vodka.join(TITLE)).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("saves-backup-")).count();
        assert_eq!(backups, 1);
    }

    #[test]
    fn saves_of_an_earlier_vodka_folder_are_found_and_brought_over_without_touching_them() {
        let temp = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let dir = temp.path().join(name);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("vodka-launcher.exe"), b"fixture").unwrap();
            dir
        };
        let current = folder("VODKA 1.5").join("data");
        let nested = folder("vodka-1.4.1/vodka-1.4.1").join("data");
        let elsewhere = temp.path().join("my saves");
        let config = serde_json::json!({ "paths": { "dataDir": elsewhere } });
        fs::write(folder("old").join("launcher-config.json"), config.to_string()).unwrap();
        // Not a VODKA folder: left alone.
        fs::create_dir_all(temp.path().join("other/data")).unwrap();

        let dirs = vodka_data_dirs(&[temp.path().to_owned()]);
        for expected in [&current, &nested, &elsewhere] {
            assert!(dirs.iter().any(|(dir, _)| dir == expected), "{}", expected.display());
        }
        assert!(!dirs.iter().any(|(dir, _)| dir.starts_with(temp.path().join("other"))));
        assert_eq!(count_saves(&current), 0);
        assert!(collect_sources(&current, dirs.clone(), None).is_empty());

        let game = nested.join(TITLE).join("saves").join("0009000000000001").join("t");
        let slot = save_layout::container_dir(&game, "SARC0001").join("v1");
        fs::create_dir_all(&slot).unwrap();
        fs::write(slot.join("0"), b"save").unwrap();
        fs::write(slot.join("manifest"), save_layout::manifest("SARC0001", "", &["story"])).unwrap();
        let found = collect_sources(&current, dirs.clone(), None);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].data_dir, nested);
        // Another folder that only links to these saves, looked at first.
        #[cfg(windows)]
        {
            let linked = folder("a-lab").join("data");
            fs::create_dir_all(linked.join(TITLE)).unwrap();
            let made = std::process::Command::new("cmd").args(["/C", "mklink", "/J"])
                .args([&linked, &nested].map(|dir| dir.join(TITLE).join("saves").to_string_lossy().replace('/', "\\")))
                .output().unwrap();
            assert!(made.status.success());
            let mut dirs = dirs;
            dirs.insert(0, (linked, "linked".into()));
            let found = collect_sources(&current, dirs, None);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].data_dir, nested);
        }
        crate::save_import::import_saves(&nested, &current).unwrap();
        assert_eq!(count_saves(&current), 1);
        assert_eq!(count_saves(&nested), 1);
    }

    #[test]
    fn shaders_count_as_prepared_only_with_a_nearly_full_cache() {
        let temp = tempfile::tempdir().unwrap();
        assert!(!shaders_prepared(temp.path()));
        let fill = |upto: usize| {
            for n in (0..256usize).step_by(32) {
                let shard = temp.path().join("shaders").join(format!("{n:02x}"));
                fs::create_dir_all(&shard).unwrap();
                for entry in 0..upto {
                    fs::write(shard.join(entry.to_string()), b"").unwrap();
                }
            }
        };
        fill(20);
        assert!(!shaders_prepared(temp.path()));
        assert_eq!(shaders_state(temp.path(), false), "missing");
        fill(60);
        assert!(shaders_prepared(temp.path()));
        assert_eq!(shaders_state(temp.path(), false), "outdated");
        fs::write(temp.path().join(PREPARED_BY), "0123456789abcdef").unwrap();
        assert_eq!(shaders_state(temp.path(), false), "outdated");
        assert_eq!(shaders_state(temp.path(), true), "outdated");
        mark_shaders_prepared(temp.path(), false).unwrap();
        assert_eq!(shaders_state(temp.path(), false), "ready");
        assert_eq!(shaders_state(temp.path(), true), "outdated-fast");
        mark_shaders_prepared(temp.path(), true).unwrap();
        assert_eq!(shaders_state(temp.path(), true), "ready");
        assert_eq!(shaders_state(temp.path(), false), "ready");
    }

    #[test]
    fn v160_cache_prepares_once_and_current_fast_flag_is_directional() {
        let temp = tempfile::tempdir().unwrap();
        for n in (0..256usize).step_by(32) {
            let shard = temp.path().join("shaders").join(format!("{n:02x}"));
            fs::create_dir_all(&shard).unwrap();
            for entry in 0..60 {
                fs::write(shard.join(entry.to_string()), b"").unwrap();
            }
        }
        // Upgrading from v1.6.0 (old translator ID, no fast= suffix) triggers one prepare.
        fs::write(temp.path().join(PREPARED_BY), "legacy1600000000").unwrap();
        assert_eq!(shaders_state(temp.path(), true), "outdated");
        assert_eq!(shaders_state(temp.path(), false), "outdated");
        // After that single run with fast=1, both ON and OFF are ready.
        mark_shaders_prepared(temp.path(), true).unwrap();
        assert_eq!(shaders_state(temp.path(), true), "ready");
        assert_eq!(shaders_state(temp.path(), false), "ready");
        // Current translator ID without fast= suffix needs fast-mesh prep only when fast is wanted.
        fs::write(temp.path().join(PREPARED_BY), env!("VODKA_TRANSLATOR_ID")).unwrap();
        assert_eq!(shaders_state(temp.path(), false), "ready");
        assert_eq!(shaders_state(temp.path(), true), "outdated-fast");
        // Prepared with fast=0 -> OFF stays ready, ON warns `outdated-fast`.
        mark_shaders_prepared(temp.path(), false).unwrap();
        assert_eq!(shaders_state(temp.path(), false), "ready");
        assert_eq!(shaders_state(temp.path(), true), "outdated-fast");
        // Empty/corrupt marker falls back to `outdated`.
        fs::write(temp.path().join(PREPARED_BY), "   ").unwrap();
        assert_eq!(shaders_state(temp.path(), false), "outdated");
    }

    #[test]
    fn a_complete_load_is_known_by_the_engines_note() {
        let temp = tempfile::tempdir().unwrap();
        let state = || complete_load_state(temp.path(), "32.0.1.2;abc");
        assert_eq!(state(), "first");
        fs::create_dir(temp.path().join("pipelines")).unwrap();
        for (key, saved, expected) in [
            ("32.0.1.2;abc", "done", "ready"),
            ("32.0.1.2;abc", "partial", "partial"),
            ("31.0.9.9;abc", "done", "driver"),
            ("32.0.1.2;old", "done", "update"),
            ("31.0.9.9;abc", "partial", "first"),
            ("32.0.1.2;abc", "", "first"),
        ] {
            let note = format!("key={key}\r\nstate={saved}\r\nmade=1\r\ntotal=2\r\nseconds=3\r\n");
            fs::write(temp.path().join("pipelines").join("full-preparation.txt"), note).unwrap();
            assert_eq!(state(), expected, "{key} {saved}");
        }

        let shaders = temp.path().join("shader-replace");
        fs::create_dir(&shaders).unwrap();
        fs::write(shaders.join("a.dxil"), "1").unwrap();
        let key = complete_load_key(Some(&shaders), true, true);
        assert_eq!(key, complete_load_key(Some(&shaders), true, true));
        assert_eq!(key.split(';').count(), 6, "{key}");
        assert_eq!(key.split(';').nth(1), Some(env!("VODKA_TRANSLATOR_ID")));
        assert_ne!(key, complete_load_key(Some(&shaders), false, true));
        assert_ne!(key, complete_load_key(Some(&shaders), true, false));
        fs::write(shaders.join("a.dxil"), "2").unwrap();
        assert_ne!(key, complete_load_key(Some(&shaders), true, true));
    }

    #[test]
    fn partial_bundled_shaders_are_reported_without_a_cleanup_action() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("shader-replace");
        fs::create_dir(&dir).unwrap();
        let mut config = Config::default();
        config.paths.shader_replace.clear();
        assert!(!RELEASE_SHADERS.is_empty());
        // Retired in v1.4.1, shipped again since v1.5.0.
        assert!(RELEASE_SHADERS.contains(&"64ea0f3428db6a24.pixel.dxil"));
        assert!(!RELEASE_SHADERS.contains(&"6697dff15287e544.compute.dxil"));
        for name in RELEASE_SHADERS {
            fs::write(dir.join(name), b"fixture").unwrap();
        }
        for name in RELEASE_VARIANTS {
            let path = dir.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"fixture").unwrap();
        }
        assert_eq!(check_shader_replace(&config, temp.path()).status, Status::Ok);
        let variant = dir.join(RELEASE_VARIANTS[0]);
        fs::remove_file(&variant).unwrap();
        assert_eq!(check_shader_replace(&config, temp.path()).status, Status::Warn);
        fs::write(variant, b"fixture").unwrap();
        for name in SHIPPED_SHADERS {
            fs::write(dir.join(name), b"fixture").unwrap();
        }
        assert_eq!(check_shader_replace(&config, temp.path()).status, Status::Ok);

        fs::remove_file(dir.join(RELEASE_SHADERS[0])).unwrap();
        let check = check_shader_replace(&config, temp.path());
        assert_eq!(check.status, Status::Warn);
        assert!(check.detail.contains("1 missing"));
        assert!(check.fix.is_none());

        fs::write(dir.join(RELEASE_SHADERS[0].to_ascii_uppercase()), b"fixture").unwrap();
        let check = check_shader_replace(&config, temp.path());
        assert_eq!(check.status, Status::Warn);
        assert!(check.detail.contains("1 missing"));
        assert!(check.fix.is_none());
    }

    #[test]
    fn shader_replace_audit_flags_and_removes_foreign_packs() {
        assert!(!SHIPPED_SHADERS.is_empty(), "build.rs should populate SHIPPED_SHADERS");
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("shader-replace");
        fs::create_dir_all(&dir).unwrap();
        let shipped = SHIPPED_SHADERS[0];
        fs::write(dir.join(shipped), b"vodka").unwrap();
        let unrelated = ["vodka.exe", "launcher-config.json", "readme.txt", "custom.dxil", "user.views", "my.interface", "a53a7977fe762268.compute.dxil.bak"];
        for other in unrelated {
            fs::write(dir.join(other), b"keep").unwrap();
        }

        let mut cfg = Config::default();
        cfg.paths.shader_replace = dir.clone();
        let clean = check_shader_replace(&cfg, temp.path());
        assert_eq!(clean.status, Status::Ok);
        assert!(clean.fix.is_none());

        fs::write(dir.join(".shader-pack-version"), b"1").unwrap();
        fs::write(dir.join("a53a7977fe762268.compute.dxil"), b"foreign").unwrap();
        let dirty = check_shader_replace(&cfg, temp.path());
        assert_eq!(dirty.status, Status::Bad);
        assert_eq!(dirty.fix, Some("Remove foreign shaders"));
        assert!(dirty.detail.contains("Victory"), "{}", dirty.detail);

        let msg = apply("shaders", &cfg, temp.path()).unwrap();
        assert!(msg.contains("Removed 2"), "{msg}");
        assert!(dir.join(shipped).is_file(), "VODKA's shipped file must remain");
        assert!(!dir.join(".shader-pack-version").exists());
        assert!(!dir.join("a53a7977fe762268.compute.dxil").exists());
        for other in unrelated {
            assert!(dir.join(other).is_file(), "{other} must remain");
        }

        let after = check_shader_replace(&cfg, temp.path());
        assert_eq!(after.status, Status::Ok);
    }

    #[test]
    fn a_turned_off_pagefile_is_read_as_off() {
        // With "No paging file" on every drive PagingFiles is an empty
        // REG_MULTI_SZ, and `reg query` prints no data after the type.
        let text = "\r\nHKEY_LOCAL_MACHINE\\SYSTEM\\...\r\n    PagingFiles    REG_MULTI_SZ    \r\n\r\n";
        let data = parse_reg_value(text, "PagingFiles");
        assert_eq!(data.as_deref(), Some(""));
        assert_eq!(parse_pagefile(&data.unwrap()), Pagefile::None);
        // Another value that only starts with the name is not it.
        assert_eq!(parse_reg_value("    PagingFilesOld    REG_SZ    x\r\n", "PagingFiles"), None);
        assert_eq!(parse_reg_value("ERROR: The system was unable to find the specified registry key or value.\r\n", "PagingFiles"), None);
    }

    #[test]
    fn rebar_check_reports_active_off_and_unknown() {
        assert_eq!(rebar_check(Some(true)).status, Status::Ok);
        assert_eq!(rebar_check(Some(false)).status, Status::Warn);
        assert_eq!(rebar_check(None).status, Status::Info);
    }

    #[test]
    fn six_gb_preset_check_accepts_one_level_down_lowspec() {
        let facts = Facts { vram_gb: 6.0, ..Facts::default() };
        let ok1 = check_preset(&facts, "series-s", "1 level down", None).unwrap();
        assert_eq!(ok1.status, Status::Ok);
        assert!(ok1.detail.contains("−1 level"));
        let ok2 = check_preset(&facts, "series-s", "2 levels down", None).unwrap();
        assert_eq!(ok2.status, Status::Ok);
        let warn = check_preset(&facts, "series-s", "default", None).unwrap();
        assert_eq!(warn.status, Status::Warn);
        assert!(warn.detail.contains("−1 level"));

        let four_gb = Facts { vram_gb: 4.0, ..Facts::default() };
        let warn_4g = check_preset(&four_gb, "series-s", "1 level down", None).unwrap();
        assert_eq!(warn_4g.status, Status::Warn);
        assert!(warn_4g.detail.contains("−2 levels"));
        let ok_4g = check_preset(&four_gb, "series-s", "2 levels down", None).unwrap();
        assert_eq!(ok_4g.status, Status::Ok);

        // The launcher's plan wins over the table: shared memory reports 0.5 GB.
        let shared = Facts { vram_gb: 0.5, ..Facts::default() };
        let plan = check_preset(&shared, "series-s", "1 level down", Some("1 level down")).unwrap();
        assert_eq!(plan.status, Status::Ok);
        let bad = check_preset(&facts, "series-s", "default", Some("nonsense")).unwrap();
        assert_eq!(bad.status, Status::Warn);
    }
}
