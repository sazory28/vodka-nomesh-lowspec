//! Lab trial (`LARP_SHADER_SLIM=<folder>`, off without it): shorter code for a
//! translation, found by the translation's own bytes.
//!
//! The folder holds `<first 32 hex digits of the blake3 of the translated
//! DXIL>.dxil`: the same program with repeated work left out, made offline
//! from exactly those bytes. So a translation made any other way (another
//! switch, another translator, the quad mask variant) is not touched, and
//! everything else about it (its bindings, half views, slots) stays its own,
//! which `shader_replace` would not keep. The shader cache never holds one.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

static SWAPPED: AtomicU64 = AtomicU64::new(0);

/// The name of a translation's file.
pub(crate) fn name(dxil: &[u8]) -> String {
    blake3::hash(dxil).to_hex()[..32].to_owned()
}

/// The usable containers of `dir`, by name.
fn read(dir: &Path) -> std::io::Result<HashMap<String, Vec<u8>>> {
    let mut found = HashMap::new();
    for path in std::fs::read_dir(dir)?.flatten().map(|e| e.path()) {
        let Some(stem) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".dxil")) else {
            continue;
        };
        let bytes = std::fs::read(&path)?;
        let whole = larp_shader::Container::parse(&bytes).is_ok_and(|c| c.size == bytes.len())
            && larp_shader::emit::container_digest(&bytes)[..] == bytes[4..20];
        if stem.len() == 32 && whole {
            found.insert(stem.to_owned(), bytes);
        } else {
            tracing::warn!(file = %path.display(), "shader slim: not usable, the translation is kept");
        }
    }
    Ok(found)
}

fn files() -> Option<&'static HashMap<String, Vec<u8>>> {
    static FILES: OnceLock<Option<HashMap<String, Vec<u8>>>> = OnceLock::new();
    FILES
        .get_or_init(|| {
            let dir = std::env::var_os("LARP_SHADER_SLIM").filter(|d| !d.is_empty())?;
            match read(Path::new(&dir)) {
                Ok(files) => {
                    tracing::info!(folder = %Path::new(&dir).display(), usable = files.len(), "shader slim: folder read");
                    Some(files)
                }
                Err(error) => {
                    tracing::warn!(folder = %Path::new(&dir).display(), %error, "shader slim: folder not read");
                    None
                }
            }
        })
        .as_ref()
}

fn swap_from(files: &HashMap<String, Vec<u8>>, dxil: &mut Vec<u8>) -> bool {
    let Some(short) = files.get(&name(dxil)) else { return false };
    dxil.clone_from(short);
    true
}

/// Puts the shorter code in `dxil`'s place when the folder has it.
pub(crate) fn swap(dxil: &mut Vec<u8>) {
    let Some(files) = files() else { return };
    if swap_from(files, dxil) {
        let n = SWAPPED.fetch_add(1, Relaxed) + 1;
        if n.is_power_of_two() {
            tracing::info!(translations = n, "shader slim: in use");
        }
    }
}

/// [`crate::shader_cache::cached_dxil`] as the pipelines are given it.
pub(crate) fn cached_dxil(container: &[u8], quad: bool) -> Option<Vec<u8>> {
    let mut dxil = crate::shader_cache::cached_dxil(container, quad)?;
    swap(&mut dxil);
    Some(dxil)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_very_translation_is_swapped() {
        let long = b"the translation".to_vec();
        let files = HashMap::from([(name(&long), b"short".to_vec())]);
        let mut same = long.clone();
        assert!(swap_from(&files, &mut same));
        assert_eq!(same, b"short");
        let mut other = b"another translation".to_vec();
        assert!(!swap_from(&files, &mut other));
        assert_eq!(other, b"another translation");
    }

    /// Writes the cached translations of the programs `SLIM_WANTED` names (a
    /// hash a line) to `SLIM_OUT`, with the game's own switches set. Reads
    /// the cache only: a program that is not in it is left out.
    #[test]
    #[ignore = "a tool: reads the lab's shader cache"]
    fn export_cached_translations() {
        let var = |k: &str| std::path::PathBuf::from(std::env::var_os(k).unwrap_or_else(|| panic!("{k}")));
        let wanted: std::collections::HashSet<String> =
            std::fs::read_to_string(var("SLIM_WANTED")).unwrap().split_whitespace().map(str::to_owned).collect();
        let (cache, out) = (var("SLIM_CACHE"), var("SLIM_OUT"));
        crate::shader_cache::use_shader_cache(cache.join("shaders"));
        crate::shader_cache::ask_depth_of_field(false);
        crate::shader_cache::ask_heat_haze(false);
        crate::shader_cache::prepare_host_for_cache().unwrap();
        let bytes = std::fs::read(cache.join("pipelines/created-shaders.bin")).unwrap();
        let (mut at, mut seen, mut made) = (8, std::collections::HashSet::new(), [0usize; 2]);
        while at + 4 <= bytes.len() {
            let n = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let container = &bytes[at + 4..at + 4 + n];
            at += 4 + n;
            let hash = blake3::hash(container).to_hex()[..16].to_owned();
            if !wanted.contains(&hash) || !seen.insert(hash.clone()) {
                continue;
            }
            for quad in [false, true] {
                if let Some(dxil) = crate::shader_cache::cached_dxil(container, quad) {
                    let file = format!("{hash}.{}.{}.dxil", if quad { "quad" } else { "main" }, name(&dxil));
                    std::fs::write(out.join(file), dxil).unwrap();
                    made[usize::from(quad)] += 1;
                }
            }
        }
        eprintln!("export: wanted {} met {} main {} quad {}", wanted.len(), seen.len(), made[0], made[1]);
    }
}
