//! Keeps DLLs beside the launcher out of its process.
//!
//! The launcher often sits in a folder that also holds game mods: language
//! patches, mod hosts and unlockers ship as `winmm.dll`, `dxgi.dll`,
//! `d3d12.dll` or `version.dll` proxies. Windows looks in the executable's
//! folder first, so the launcher would load them and crash. All its imports
//! are Windows DLLs, so it needs System32 alone.
//!
//! build.rs covers the static imports, which load before `main`.
//! [`restrict`] covers later loads by name, including those made by Direct3D,
//! WebView2 and graphics drivers in this process. Loads by full path still
//! work. Both limits are per process, so the game keeps the normal search and
//! its mods.

use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};

/// Call first in `main`, before anything can load a DLL or start a thread.
pub(crate) fn restrict() {
    // SAFETY: documented process-local flag; unlike SetDllDirectoryW, this is
    // not inherited by child processes, so vodka.exe keeps normal mod search.
    // If it fails, the launcher still runs with the import protection.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}
