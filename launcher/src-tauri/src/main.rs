#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod bindings;
mod config;
mod cpu;
#[cfg(windows)]
mod dll_search;
mod hardware;
mod mods;
mod pcsetup;
mod process;
mod runtimes;
mod save_import;
mod settings;
mod updater;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
};

use anyhow::{Context, Result, ensure};
use config::{Config, LaunchOptions, validate_path};
use serde::Serialize;
use settings::Values;
use tauri::{AppHandle, Manager, State, WindowEvent, async_runtime};

#[derive(Clone)]
struct Launcher {
    base: PathBuf,
    operations: Arc<Mutex<()>>,
    pc_checks: Arc<Mutex<()>>,
    settings_io: Arc<Mutex<bool>>,
    runner: process::Runner,
}

impl Launcher {
    fn new(base: PathBuf) -> Self {
        Self {
            base,
            operations: Arc::default(),
            pc_checks: Arc::default(),
            settings_io: Arc::default(),
            runner: process::Runner::default(),
        }
    }
}

type Reply<T> = std::result::Result<T, String>;

fn reply<T>(result: Result<T>) -> Reply<T> {
    result.map_err(|error| format!("{error:#}"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Bootstrap {
    app_version: String,
    system_language: Option<String>,
    config: Config,
    config_path: PathBuf,
    default_launch: LaunchOptions,
    single_key_actions: &'static [&'static str],
    definitions: Vec<settings::Definition>,
    notice: Option<String>,
}

#[tauri::command]
async fn bootstrap(state: State<'_, Launcher>) -> Reply<Bootstrap> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || load_bootstrap(&state))
        .await
        .map_err(|error| error.to_string())?
}

fn load_bootstrap(state: &Launcher) -> Reply<Bootstrap> {
    load_when_available(state, || {})
}

fn load_when_available(state: &Launcher, waiting: impl FnOnce()) -> Reply<Bootstrap> {
    // A reload during an update must not persist migrations. If the update
    // fails, resume bootstrap after rollback instead of leaving an unwired UI.
    let _settings = match settings_write(&state.settings_io) {
        Ok(guard) => guard,
        Err(_) => {
            waiting();
            let _operation = state.operations.lock().unwrap();
            settings_write(&state.settings_io)?
        }
    };
    let (config, notice) = match Config::load(&state.base) {
        Ok(config) => (config, None),
        Err(error) => (Config::initial(&state.base), Some(format!("{error:#}"))),
    };
    Ok(Bootstrap {
        app_version: updater::CURRENT_VERSION.to_owned(),
        system_language: config::system_language(),
        config,
        config_path: state.base.join("launcher-config.json"),
        default_launch: LaunchOptions::default(),
        single_key_actions: bindings::SINGLE_KEY_ACTIONS,
        definitions: settings::definitions(),
        notice,
    })
}

#[tauri::command]
fn hardware_info() -> hardware::Hardware {
    hardware::detect()
}

#[tauri::command]
fn check_path(key: String, path: PathBuf) -> Reply<()> {
    reply(validate_path(&key, &path))
}

// The mutex serializes saves. A transition to frozen waits for the last
// writer, then releases the mutex so a late IPC cannot block the UI thread
// (including CloseRequested) during a download.
fn settings_write(io: &Mutex<bool>) -> Reply<MutexGuard<'_, bool>> {
    let frozen = io.lock().unwrap();
    if *frozen {
        return Err("An update is in progress".into());
    }
    Ok(frozen)
}

// Adapted from pLexiiCoGrapher's skuza-oss/vodka#1394. Always take operations
// first. While it is held, no update can freeze the launcher, so operations
// that don't touch settings can release the second guard immediately.
fn begin_operation<'a>(
    state: &'a Launcher,
    busy: &str,
) -> Reply<(MutexGuard<'a, ()>, MutexGuard<'a, bool>)> {
    let operation = state.operations.try_lock().map_err(|_| busy.to_owned())?;
    let settings = settings_write(&state.settings_io)?;
    Ok((operation, settings))
}

fn freeze_for_update<T>(state: &Launcher, update: impl FnOnce() -> Result<T>) -> Result<T> {
    let (_operation, mut frozen) =
        begin_operation(state, "Another installation or update is already in progress")
            .map_err(anyhow::Error::msg)?;
    ensure!(!state.runner.busy(), "Stop VODKA before installing an update");
    // A PC probe may be waiting on the NVIDIA driver. Never freeze editing
    // behind it. New probes must pass the settings gate after taking this lock.
    let checks = state.pc_checks.try_lock()
        .map_err(|_| anyhow::anyhow!("Checking your PC…"))?;
    *frozen = true;
    drop(checks);
    drop(frozen);
    let result = update();
    // On success the replacement process owns settings from now on.
    if result.is_err() {
        *state.settings_io.lock().unwrap() = false;
    }
    result
}

#[test]
fn updater_rejects_a_busy_pc_probe_without_freezing_settings() {
    let state = Launcher::new(PathBuf::new());
    guarded_pc_checks(&state, || {
        let update = freeze_for_update(&state, || -> Result<()> { panic!("overlapped probe") });
        assert_eq!(update.unwrap_err().to_string(), "Checking your PC…");
        assert!(settings_write(&state.settings_io).is_ok());
    }).unwrap();
    freeze_for_update(&state, || Ok(())).unwrap();
}

#[test]
fn updater_webview_reload_can_bootstrap_after_a_failed_install() {
    let temp = tempfile::tempdir().unwrap();
    let state = Launcher::new(temp.path().to_owned());
    let replacement = state.clone();
    let mut reloaded = None;
    let failure = freeze_for_update(&state, || -> Result<()> {
        let (notify, pending) = std::sync::mpsc::channel();
        reloaded = Some(std::thread::spawn(move || {
            load_when_available(&replacement, || notify.send(()).unwrap())
        }));
        pending.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        anyhow::bail!("failed to restart")
    });
    assert_eq!(failure.unwrap_err().to_string(), "failed to restart");
    let boot = reloaded.unwrap().join().unwrap().unwrap();
    assert_eq!(boot.config_path, state.base.join("launcher-config.json"));
}

#[test]
fn updater_drains_saves_rejects_late_writes_and_reopens_only_on_failure() {
    let state = Launcher::new(PathBuf::new());
    let writer = settings_write(&state.settings_io).unwrap();
    std::thread::scope(|scope| {
        let child = scope.spawn(|| {
            freeze_for_update(&state, || -> Result<()> {
                assert!(state.operations.try_lock().is_err());
                assert!(*state.settings_io.try_lock().unwrap());
                assert!(settings_write(&state.settings_io).is_err());
                anyhow::bail!("simulated update failure")
            })
        });
        assert!(!child.is_finished());
        drop(writer);
        assert_eq!(
            child.join().unwrap().unwrap_err().to_string(),
            "simulated update failure"
        );
    });
    assert!(settings_write(&state.settings_io).is_ok());
    assert!(change_mod(&state, || Ok(())).is_ok());
    guarded_pc_checks(&state, || {
        assert!(state.operations.try_lock().is_ok());
        assert!(state.settings_io.try_lock().is_ok());
    })
    .unwrap();
    freeze_for_update(&state, || Ok(())).unwrap();
    assert!(settings_write(&state.settings_io).is_err());
}

#[test]
fn updater_success_rejects_late_operations_and_cannot_be_thawed_by_a_retry() {
    let temp = tempfile::tempdir().unwrap();
    let state = Launcher::new(temp.path().to_owned());
    let path = state.base.join("launcher-config.json");
    let original = br#"{"language":"obsolete"}"#;
    fs::write(&path, original).unwrap();

    freeze_for_update(&state, || Ok(())).unwrap();
    let frozen = "An update is in progress";
    let retry = freeze_for_update(&state, || -> Result<()> { panic!("ran a second update") });
    assert_eq!(retry.unwrap_err().to_string(), frozen);
    assert_eq!(load_bootstrap(&state).err().as_deref(), Some(frozen));
    assert_eq!(fs::read(path).unwrap().as_slice(), original);
    let change = change_mod(&state, || -> Result<()> { panic!("changed mods") });
    assert_eq!(change.unwrap_err(), frozen);
    assert_eq!(guarded_pc_checks(&state, || ()).unwrap_err(), frozen);
    let install = runtime_operation(&state, &state.base.join("vodka.exe"), |_| panic!("installed"));
    assert_eq!(install.err().unwrap().to_string(), frozen);
    assert!(*state.settings_io.try_lock().unwrap());
    assert!(state.operations.try_lock().is_ok());
}

#[test]
fn updater_runtime_install_keeps_operations_exclusive_and_settings_available() {
    let temp = tempfile::tempdir().unwrap();
    let state = Launcher::new(temp.path().to_owned());
    let exe = state.base.join("vodka.exe");
    fs::write(&exe, b"fixture").unwrap();
    runtime_operation(&state, &exe, |_| {
        assert!(!*state.settings_io.try_lock().unwrap());
        assert!(state.operations.try_lock().is_err());
        let update = freeze_for_update(&state, || -> Result<()> { panic!("overlapped install") });
        assert_eq!(
            update.unwrap_err().to_string(),
            "Another installation or update is already in progress"
        );
        Ok(Vec::new())
    })
    .unwrap();
    freeze_for_update(&state, || Ok(())).unwrap();
}

#[tauri::command]
fn save_config(state: State<'_, Launcher>, config: Config) -> Reply<()> {
    let _lock = settings_write(&state.settings_io)?;
    reply(config.save(&state.base))
}

#[tauri::command]
fn load_settings(state: State<'_, Launcher>, data_dir: PathBuf) -> Reply<Values> {
    let _lock = state.settings_io.lock().unwrap();
    reply(config::data_dir(&data_dir).and_then(|dir| settings::load(&dir)))
}

#[tauri::command]
fn save_settings(state: State<'_, Launcher>, data_dir: PathBuf, changes: Values) -> Reply<Values> {
    let _lock = settings_write(&state.settings_io)?;
    reply(config::data_dir(&data_dir).and_then(|dir| settings::save(&dir, &changes)))
}

#[tauri::command]
fn load_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    data_dir: PathBuf,
) -> Reply<bindings::BindingsPayload> {
    let _lock = state.settings_io.lock().unwrap();
    let target = bindings::resolve_path(&bindings_path, &game_dir, &data_dir, &state.base);
    reply(bindings::load(&target))
}

#[tauri::command]
fn save_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    data_dir: PathBuf,
    expected: bindings::Source,
    bindings: bindings::Bindings,
) -> Reply<bindings::BindingsPayload> {
    let _lock = settings_write(&state.settings_io)?;
    reply(bindings::write_resolved(
        &bindings_path, &game_dir, &data_dir, &state.base, Some(&expected),
        |path| bindings::edit(path, &expected, Some(bindings.clone())),
    ))
}

#[tauri::command]
fn reset_bindings(
    state: State<'_, Launcher>,
    bindings_path: PathBuf,
    game_dir: PathBuf,
    data_dir: PathBuf,
    expected: bindings::Source,
) -> Reply<bindings::BindingsPayload> {
    let _lock = settings_write(&state.settings_io)?;
    reply(bindings::write_resolved(
        &bindings_path, &game_dir, &data_dir, &state.base, Some(&expected),
        |path| bindings::edit(path, &expected, None),
    ))
}

#[tauri::command]
fn start_process(
    app: AppHandle,
    state: State<'_, Launcher>,
    config: Config,
    kind: process::Kind,
    changes: Values,
) -> Reply<()> {
    let (_operation, _settings) = begin_operation(&state, "Runtime installation is in progress")?;
    reply(state.runner.start(app, &state.base, config, kind, changes))
}

#[tauri::command]
fn stop_process(state: State<'_, Launcher>) -> Reply<()> {
    let _settings = settings_write(&state.settings_io)?;
    reply(state.runner.stop())
}

#[tauri::command]
async fn runtime_status(larp_exe: PathBuf) -> Reply<Vec<runtimes::Status>> {
    async_runtime::spawn_blocking(move || {
        let root = process::runtime_dir(&larp_exe).ok();
        runtimes::list(root.as_deref())
    })
    .await
    .map_err(|error| error.to_string())
}

fn runtime_operation(
    state: &Launcher,
    exe: &Path,
    action: impl FnOnce(&Path) -> Result<Vec<(&'static str, Vec<String>)>>,
) -> Result<Vec<runtimes::Status>> {
    let (_operation, settings) = begin_operation(state, "An installation is already in progress")
        .map_err(anyhow::Error::msg)?;
    drop(settings);
    ensure!(
        !state.runner.busy(),
        "Stop the current LARP operation before installing runtimes"
    );
    let root = process::runtime_dir(exe)?;
    let warnings = action(&root)?;
    let mut list = runtimes::list(Some(&root));
    runtimes::attach_license_warnings(&mut list, &warnings);
    Ok(list)
}

#[tauri::command]
async fn install_runtimes(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: Option<String>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::install(&app, root, id.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn import_runtime(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    id: String,
    files: Vec<PathBuf>,
) -> Reply<Vec<runtimes::Status>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(runtime_operation(&state, &larp_exe, |root| {
            runtimes::import(&app, root, &id, &files)
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn check_update() -> Reply<updater::UpdateInfo> {
    async_runtime::spawn_blocking(|| reply(updater::check()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn previous_releases() -> Reply<Vec<updater::UpdateInfo>> {
    async_runtime::spawn_blocking(|| reply(updater::previous_releases()))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn install_update(
    app: AppHandle,
    state: State<'_, Launcher>,
    larp_exe: PathBuf,
    version: Option<String>,
) -> Reply<updater::UpdateInfo> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        reply(freeze_for_update(&state, || {
            updater::install_and_restart(&app, &state.base, &larp_exe, version.as_deref())
        }))
    })
    .await
    .map_err(|error| error.to_string())?
}

/// Community links the launcher may open. Only these fixed URLs are accepted.
const COMMUNITY_LINKS: &[(&str, &str)] = &[
    ("lowspec-repo", "https://github.com/sazory28/vodka-nomesh-lowspec"),
    ("nomesh-releases", "https://github.com/sazory28/vodka-nomesh-lowspec/releases"),
    ("larpcity-releases", "https://github.com/larpcity/larp/releases"),
    ("nvidia-driver", "https://www.nvidia.com/en-us/geforce/drivers/"),
];

/// The folder `vodka.exe` runs from (its runtimes, the MFG ini), or the
/// launcher's own folder when vodka.exe is not chosen yet.
fn runtime_root(state: &Launcher, config: &Config) -> PathBuf {
    process::runtime_dir(&config.paths.larp_exe).unwrap_or_else(|_| state.base.clone())
}

// The NVIDIA check runs the nvprofile command, which can save driver settings.
// This automatic startup task must not reserve Play's operation lock.
fn guarded_pc_checks<T>(state: &Launcher, check: impl FnOnce() -> T) -> Reply<T> {
    let _checks = state.pc_checks.lock().unwrap();
    drop(settings_write(&state.settings_io)?);
    Ok(check())
}

#[tauri::command]
async fn pc_checks(
    state: State<'_, Launcher>,
    config: Config,
    console: String,
    texture: String,
    wanted_texture: Option<String>,
) -> Reply<Vec<pcsetup::Check>> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        guarded_pc_checks(&state, || {
            let root = runtime_root(&state, &config);
            pcsetup::run_checks(&config, &root, &console, &texture, wanted_texture.as_deref())
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
async fn pc_fix(state: State<'_, Launcher>, config: Config, id: String) -> Reply<String> {
    let state = state.inner().clone();
    async_runtime::spawn_blocking(move || {
        let (_operation, settings) =
            begin_operation(&state, "Another launcher operation is in progress")?;
        drop(settings);
        let root = runtime_root(&state, &config);
        reply(pcsetup::apply(&id, &config, &root))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command(async)]
fn shaders_state(state: State<'_, Launcher>, config: Config) -> &'static str {
    let root = runtime_root(&state, &config);
    pcsetup::shaders_state(
        &config.paths.cache_dir,
        process::fast_mesh_needed(&config, &root),
    )
}

#[tauri::command(async)]
fn complete_load_state(config: Config) -> &'static str {
    let root = config.paths.larp_exe.parent().unwrap_or(std::path::Path::new(""));
    let shaders = process::shader_replace_dir(&config.paths, root);
    pcsetup::complete_load_state(
        &config.paths.cache_dir,
        &pcsetup::complete_load_key(
            shaders.as_deref(),
            config.launch.lowspec_fast_mesh,
            config.launch.lowspec_amd_fast_fp,
        ),
    )
}

#[tauri::command(async)]
fn count_saves(data_dir: PathBuf) -> usize {
    pcsetup::count_saves(&data_dir)
}

#[tauri::command(async)]
fn find_saves(data_dir: PathBuf, extra: Option<PathBuf>) -> Vec<pcsetup::SaveSource> {
    pcsetup::find_saves(&data_dir, extra.as_deref())
}

#[tauri::command]
fn import_saves(state: State<'_, Launcher>, source: PathBuf, data_dir: PathBuf) -> Reply<String> {
    let (_operation, _settings) =
        begin_operation(&state, "Another launcher operation is in progress")?;
    if state.runner.busy() {
        return Err("Stop the current operation before importing saves.".into());
    }
    reply(save_import::import_saves(&source, &data_dir))
}

#[tauri::command]
fn open_link(name: String) -> Reply<()> {
    reply((|| {
        let url = COMMUNITY_LINKS
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, url)| *url)
            .context("Unknown link")?;
        let explorer = std::env::var_os("WINDIR")
            .map(PathBuf::from)
            .context("The Windows folder could not be located")?
            .join("explorer.exe");
        process::command(explorer)
            .arg(url)
            .spawn()
            .context("Opening the link in your browser")?;
        Ok(())
    })())
}

#[tauri::command]
fn list_mods(config: Config) -> mods::ModList {
    mods::list(&config)
}

// Serialize changes with Play, shader preparation, save imports and updates.
fn change_mod<T>(state: &Launcher, change: impl FnOnce() -> Result<T>) -> Reply<T> {
    let (_operation, _settings) =
        begin_operation(state, "Another launcher operation is in progress")?;
    if state.runner.busy() {
        return Err("Stop the current operation before changing mods.".into());
    }
    reply(change())
}

#[tauri::command]
fn check_mods_dir(config: Config, path: PathBuf) -> Reply<PathBuf> {
    reply(mods::validate_extra_dir(&config, &path))
}

#[tauri::command]
fn toggle_mod(state: State<'_, Launcher>, config: Config, path: PathBuf, enabled: bool) -> Reply<PathBuf> {
    change_mod(&state, || mods::set_enabled(&config, &path, enabled))
}

#[tauri::command]
fn toggle_vise(state: State<'_, Launcher>, config: Config, enabled: bool) -> Reply<()> {
    change_mod(&state, || mods::set_vise_enabled(&config, enabled))
}

#[tauri::command]
fn toggle_vise_item(state: State<'_, Launcher>, config: Config, kind: String, name: String, enabled: bool) -> Reply<()> {
    change_mod(&state, || mods::set_vise_item_enabled(&config, &kind, &name, enabled))
}

#[tauri::command]
fn open_mods_folder(state: State<'_, Launcher>, config: Config, kind: String) -> Reply<()> {
    let dir = {
        let _settings = settings_write(&state.settings_io)?;
        reply(mods::open_target(&config, &kind))? // May create the folder.
    };
    reply(open_directory(&dir))
}

fn open_directory(path: &Path) -> Result<()> {
    let explorer = std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .context("The Windows folder could not be located")?
        .join("explorer.exe");
    process::command(explorer)
        .arg(path)
        .spawn()
        .with_context(|| format!("Opening {}", path.display()))?;
    Ok(())
}

#[tauri::command]
fn open_logs(state: State<'_, Launcher>) -> Reply<()> {
    let logs = state.base.join("logs");
    if !logs.is_dir() {
        let _settings = settings_write(&state.settings_io)?;
        reply(fs::create_dir_all(&logs).context("Creating the logs folder"))?;
    }
    reply(open_directory(&logs))
}

#[tauri::command]
fn open_cache(path: PathBuf) -> Reply<()> {
    reply((|| {
        validate_path("cacheDir", &path)?;
        ensure!(path.is_dir(), "The cache folder does not exist yet. Prepare shaders first.");
        open_directory(&path)
    })())
}

#[test]
fn open_cache_rejects_missing_or_relative_paths_without_creating_them() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("missing");
    assert!(open_cache(missing.clone()).is_err());
    assert!(!missing.exists());
    assert!(open_cache(PathBuf::from(".")).is_err());
}

const DSTORAGE_CACHE_FILES: [&str; 2] = ["data.bin", "index.bin"];

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn normalized_for_compare(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

fn paths_overlap(a: &Path, b: &Path) -> bool {
    if b.as_os_str().is_empty() {
        return false;
    }
    let left = normalized_for_compare(a);
    let right = normalized_for_compare(b);
    #[cfg(windows)]
    {
        let norm = |p: &Path| {
            let s = p.to_string_lossy().to_ascii_lowercase();
            let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
            s.trim_end_matches('\\').to_owned()
        };
        let (l, r) = (norm(&left), norm(&right));
        let lp = Path::new(&l);
        let rp = Path::new(&r);
        lp.starts_with(rp) || rp.starts_with(lp)
    }
    #[cfg(not(windows))]
    {
        left.starts_with(&right) || right.starts_with(&left)
    }
}

fn dstorage_cache_target(cache_dir: &Path, game_dir: &Path, data_dir: &Path) -> Result<Option<(PathBuf, u64)>> {
    validate_path("cacheDir", cache_dir)?;
    let cache_meta = fs::symlink_metadata(cache_dir)
        .with_context(|| "The cache folder does not exist yet. Prepare shaders first.")?;
    ensure!(!is_reparse_point(&cache_meta), "Refusing to clear a linked cache folder.");
    ensure!(cache_meta.is_dir(), "The cache path is not a folder.");
    ensure!(!paths_overlap(cache_dir, game_dir), "Cache folder must be separate from the game folder.");
    ensure!(!paths_overlap(cache_dir, data_dir), "Cache folder must be separate from the saves folder.");

    let dir = cache_dir.join("dstorage");
    let dir_meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).context("Reading the dstorage cache folder"),
    };
    ensure!(!is_reparse_point(&dir_meta), "Refusing to clear a linked dstorage folder.");
    ensure!(dir_meta.is_dir(), "Expected dstorage inside cache to be a folder.");
    ensure!(
        dir.parent() == Some(cache_dir) && dir.file_name() == Some(std::ffi::OsStr::new("dstorage")),
        "Unexpected dstorage cache path."
    );

    let mut total = 0u64;
    for name in DSTORAGE_CACHE_FILES {
        let file = dir.join(name);
        let meta = match fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("Reading {name}")),
        };
        ensure!(!is_reparse_point(&meta), "Refusing to clear a linked cache file.");
        ensure!(meta.is_file(), "Expected {name} to be a regular file.");
        total = total.saturating_add(meta.len());
    }
    Ok(Some((dir, total)))
}

fn free_dstorage_cache_in(busy: bool, cache_dir: &Path, game_dir: &Path, data_dir: &Path) -> Result<u64> {
    ensure!(!busy, "Close the game before clearing the cache.");
    let Some((dir, _)) = dstorage_cache_target(cache_dir, game_dir, data_dir)? else {
        return Ok(0);
    };
    let mut freed = 0u64;
    for name in DSTORAGE_CACHE_FILES {
        let file = dir.join(name);
        let meta = match fs::symlink_metadata(&file) {
            Ok(meta) => meta,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).with_context(|| format!("Reading {name}")),
        };
        ensure!(!is_reparse_point(&meta), "Refusing to clear a linked cache file.");
        ensure!(meta.is_file(), "Expected {name} to be a regular file.");
        let len = meta.len();
        if let Err(error) = fs::remove_file(&file) {
            if matches!(error.raw_os_error(), Some(32 | 33)) || error.kind() == std::io::ErrorKind::PermissionDenied {
                anyhow::bail!("Close the game before clearing the cache.");
            }
            return Err(error).with_context(|| format!("Removing {name}"));
        }
        freed = freed.saturating_add(len);
    }
    Ok(freed)
}

#[tauri::command]
fn dstorage_cache_bytes(cache_dir: PathBuf, game_dir: PathBuf, data_dir: PathBuf) -> Reply<u64> {
    reply(dstorage_cache_target(&cache_dir, &game_dir, &data_dir).map(|entry| entry.map_or(0, |(_, bytes)| bytes)))
}

#[tauri::command]
fn free_dstorage_cache(
    state: State<'_, Launcher>,
    cache_dir: PathBuf,
    game_dir: PathBuf,
    data_dir: PathBuf,
) -> Reply<u64> {
    reply(free_dstorage_cache_in(state.runner.busy(), &cache_dir, &game_dir, &data_dir))
}

#[cfg(test)]
mod dstorage_cleanup_tests {
    use super::*;

    #[test]
    fn frees_only_data_and_index_and_leaves_saves_and_other_files_intact() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let ds = cache.join("dstorage");
        let shaders = cache.join("shaders");
        let data = temp.path().join("data");
        let saves = data.join("saves");
        let game = temp.path().join("game");
        for dir in [&ds, &shaders, &saves, &game] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(ds.join("data.bin"), vec![1u8; 4096]).unwrap();
        fs::write(ds.join("index.bin"), vec![2u8; 512]).unwrap();
        fs::write(ds.join("keep.txt"), b"keep").unwrap();
        fs::write(shaders.join("entry.dxil"), b"shader").unwrap();
        fs::write(saves.join("slot0.sav"), b"save").unwrap();
        fs::write(game.join("game_scarlett_master.exe"), b"exe").unwrap();

        let freed = free_dstorage_cache_in(false, &cache, &game, &data).unwrap();
        assert_eq!(freed, 4096 + 512);
        assert!(!ds.join("data.bin").exists());
        assert!(!ds.join("index.bin").exists());
        assert!(ds.join("keep.txt").is_file());
        assert!(shaders.join("entry.dxil").is_file());
        assert!(saves.join("slot0.sav").is_file());
        assert!(game.join("game_scarlett_master.exe").is_file());
    }

    #[test]
    fn handles_missing_files_busy_state_and_overlapping_folders() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&data).unwrap();
        fs::create_dir_all(&game).unwrap();

        // Missing dstorage folder returns 0 without creating it.
        assert_eq!(free_dstorage_cache_in(false, &cache, &game, &data).unwrap(), 0);
        assert!(!cache.join("dstorage").exists());

        // Only index.bin present.
        let ds = cache.join("dstorage");
        fs::create_dir_all(&ds).unwrap();
        fs::write(ds.join("index.bin"), vec![3u8; 128]).unwrap();
        assert!(free_dstorage_cache_in(true, &cache, &game, &data).is_err());
        assert!(ds.join("index.bin").is_file());
        assert_eq!(free_dstorage_cache_in(false, &cache, &game, &data).unwrap(), 128);
        assert_eq!(free_dstorage_cache_in(false, &cache, &game, &data).unwrap(), 0);

        // Cache overlapping data or game is refused.
        let nested_saves = cache.join("saves");
        fs::create_dir_all(&nested_saves).unwrap();
        fs::write(ds.join("data.bin"), b"keep").unwrap();
        assert!(free_dstorage_cache_in(false, &cache, &game, &nested_saves).is_err());
        assert!(free_dstorage_cache_in(false, &cache, &cache, &data).is_err());
        assert!(ds.join("data.bin").is_file());
    }

    #[cfg(windows)]
    #[test]
    fn rejects_linked_dstorage_directory_junction() {
        let temp = tempfile::tempdir().unwrap();
        let cache = temp.path().join("cache");
        let target = temp.path().join("external");
        let data = temp.path().join("data");
        let game = temp.path().join("game");
        for dir in [&cache, &target, &data, &game] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(target.join("data.bin"), b"keep").unwrap();
        let link = cache.join("dstorage");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J failed");
        assert!(free_dstorage_cache_in(false, &cache, &game, &data).is_err());
        assert!(target.join("data.bin").is_file());
    }
}

/// The build's identity (`build.rs`), kept in the executable as
/// `VODKA-BUILD-ID:<id>;` for scripts/build-release.ps1 to check.
#[used]
static BUILD_ID: &str = concat!("VODKA-BUILD-ID:", env!("VODKA_BUILD_ID"), ";");

#[cfg(windows)]
fn window_error_message(error: &str, runtime_available: bool) -> String {
    let mut message = format!("VODKA could not open the launcher window.\n\n{error}");
    if !runtime_available {
        message.push_str(
            "\n\nThe launcher uses Microsoft Edge WebView2 to display its interface. \
             Windows could not detect the runtime. Install or repair the Evergreen WebView2 Runtime, \
             then reopen the launcher.\n\nhttps://developer.microsoft.com/en-us/microsoft-edge/webview2/",
        );
    }
    message
}

#[cfg(windows)]
fn show_window_error(error: &tauri::Error) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    use windows::core::{HSTRING, w};

    let message = window_error_message(&error.to_string(), tauri::webview_version().is_ok());
    // The webview failed to open, so there is no parent window or web UI to show this error.
    unsafe {
        let _ = MessageBoxW(None, &HSTRING::from(message), w!("VODKA Launcher"), MB_OK | MB_ICONERROR);
    }
}

#[cfg(all(test, windows))]
#[test]
fn webview_guidance_only_appears_when_runtime_detection_fails() {
    let missing = window_error_message("window creation failed", false);
    assert!(missing.contains("window creation failed"));
    assert!(missing.contains("Evergreen WebView2 Runtime"));
    let other = window_error_message("access denied", true);
    assert!(other.contains("access denied"));
    assert!(!other.contains("WebView2"));
}

#[cfg(windows)]
mod maximized_frame {
    use windows::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect},
        UI::{
            Shell::{
                ABE_BOTTOM, ABE_LEFT, ABE_RIGHT, ABE_TOP, ABM_GETAUTOHIDEBAR,
                ABM_GETAUTOHIDEBAREX, APPBARDATA, DefSubclassProc, RemoveWindowSubclass,
                SHAppBarMessage, SetWindowSubclass,
            },
            WindowsAndMessaging::*,
        },
    };

    const SUBCLASS_ID: usize = 0x564F_444B;

    // Without WS_CAPTION, Windows maximizes borderless windows over the taskbar (#4972).
    // Fit maximized bounds to the monitor work area, leaving 1 px for any auto-hide edge.
    fn maximized_bounds(work: RECT, monitor: RECT, autohide: [bool; 4]) -> RECT {
        let [left, top, right, bottom] = autohide.map(i32::from);
        RECT {
            left: work.left + if work.left == monitor.left { left } else { 0 },
            top: work.top + if work.top == monitor.top { top } else { 0 },
            right: work.right - if work.right == monitor.right { right } else { 0 },
            bottom: work.bottom - if work.bottom == monitor.bottom { bottom } else { 0 },
        }
    }

    fn autohide_edges(monitor: RECT) -> [bool; 4] {
        [ABE_LEFT, ABE_TOP, ABE_RIGHT, ABE_BOTTOM].map(|edge| {
            [ABM_GETAUTOHIDEBAREX, ABM_GETAUTOHIDEBAR]
                .into_iter()
                .any(|message| {
                    let mut data = APPBARDATA {
                        cbSize: size_of::<APPBARDATA>() as u32,
                        uEdge: edge,
                        rc: monitor,
                        ..Default::default()
                    };
                    // SAFETY: valid sized APPBARDATA for the duration of the call.
                    unsafe { SHAppBarMessage(message, &mut data) != 0 }
                })
        })
    }

    fn maximized_rect(proposed: RECT) -> Option<RECT> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: plain Win32 monitor query with a valid writable MONITORINFO.
        unsafe {
            GetMonitorInfoW(MonitorFromRect(&proposed, MONITOR_DEFAULTTONEAREST), &mut info)
                .as_bool()
        }
        .then(|| maximized_bounds(info.rcWork, info.rcMonitor, autohide_edges(info.rcMonitor)))
    }

    fn fit_maximized(pos: &mut WINDOWPOS) {
        let proposed = RECT {
            left: pos.x,
            top: pos.y,
            right: pos.x + pos.cx,
            bottom: pos.y + pos.cy,
        };
        if let Some(r) = maximized_rect(proposed) {
            (pos.x, pos.y, pos.cx, pos.cy) = (r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }

    fn refit_maximized(hwnd: HWND) {
        let mut current = RECT::default();
        // SAFETY: plain window queries on our own subclassed HWND.
        unsafe {
            if !IsZoomed(hwnd).as_bool() || GetWindowRect(hwnd, &mut current).is_err() {
                return;
            }
            if let Some(r) = maximized_rect(current).filter(|r| *r != current) {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }

    unsafe extern "system" fn proc(
        hwnd: HWND,
        msg: u32,
        w: WPARAM,
        l: LPARAM,
        id: usize,
        _: usize,
    ) -> LRESULT {
        // SAFETY: Windows passes a writable WINDOWPOS for WM_WINDOWPOSCHANGING.
        unsafe {
            if msg == WM_WINDOWPOSCHANGING && l.0 != 0 && IsZoomed(hwnd).as_bool() {
                let pos = &mut *(l.0 as *mut WINDOWPOS);
                if pos.flags.0 & (SWP_NOMOVE.0 | SWP_NOSIZE.0) == 0 {
                    fit_maximized(pos);
                }
            } else if msg == WM_NCDESTROY {
                let _ = RemoveWindowSubclass(hwnd, Some(proc), id);
            } else if (msg == WM_SETTINGCHANGE && w.0 as u32 == SPI_SETWORKAREA.0)
                || msg == WM_DISPLAYCHANGE
            {
                let result = DefSubclassProc(hwnd, msg, w, l);
                refit_maximized(hwnd);
                return result;
            }
            DefSubclassProc(hwnd, msg, w, l)
        }
    }

    pub(super) fn install(hwnd: HWND) {
        // SAFETY: installs subclass on our newly created Tauri window; removed on WM_NCDESTROY.
        unsafe {
            let _ = SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0);
        }
    }

    #[test]
    fn maximized_bounds_respect_taskbar_and_auto_hide_edges() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let monitor = rect(-1920, 0, 0, 1080);
        let docked = rect(-1920, 0, 0, 1032);
        assert_eq!(maximized_bounds(docked, monitor, [false; 4]), docked);
        let left = rect(-1872, 0, 0, 1080);
        assert_eq!(maximized_bounds(left, monitor, [false; 4]), left);
        assert_eq!(
            maximized_bounds(monitor, monitor, [false, false, false, true]),
            rect(-1920, 0, 0, 1079)
        );
        assert_eq!(
            maximized_bounds(monitor, monitor, [true, true, false, false]),
            rect(-1919, 1, 0, 1080)
        );
        assert_eq!(
            maximized_bounds(docked, monitor, [false, false, false, true]),
            docked
        );
    }
}

fn main() {
    // Before any DLL load: never pick up game mod proxies beside the launcher.
    #[cfg(windows)]
    dll_search::restrict();
    std::hint::black_box(BUILD_ID);
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let base = std::env::current_exe()?
                .parent().map(Path::to_owned)
                .ok_or_else(|| anyhow::anyhow!("Launcher executable has no parent directory"))?;
            std::thread::spawn(updater::cleanup_old_launcher);
            let webview_data = base.join("webview");
            fs::create_dir_all(&webview_data)?;
            app.manage(Launcher::new(base));
            let window = &app.config().app.windows[0];
            let result = tauri::WebviewWindowBuilder::from_config(app, window)?
                .data_directory(webview_data)
                .build();
            #[cfg(windows)]
            match &result {
                Ok(win) => {
                    if let Ok(hwnd) = win.hwnd() {
                        maximized_frame::install(windows::Win32::Foundation::HWND(hwnd.0));
                    }
                }
                Err(error) => show_window_error(error),
            }
            result?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if !updater::begin_close() {
                    api.prevent_close();
                    return;
                }
                let _ = window.state::<Launcher>().runner.stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            hardware_info,
            check_path,
            save_config,
            load_settings,
            save_settings,
            load_bindings,
            save_bindings,
            reset_bindings,
            start_process,
            stop_process,
            runtime_status,
            install_runtimes,
            import_runtime,
            check_update,
            previous_releases,
            install_update,
            open_logs,
            open_cache,
            dstorage_cache_bytes,
            free_dstorage_cache,
            list_mods,
            check_mods_dir,
            toggle_mod,
            open_mods_folder,
            toggle_vise,
            toggle_vise_item,
            open_link,
            pc_checks,
            pc_fix,
            shaders_state,
            complete_load_state,
            count_saves,
            find_saves,
            import_saves,
        ])
        .run(tauri::generate_context!())
        .expect("LARP Launcher failed to start");
}

// Preserve existing installations without selecting a developer-specific drive
// on a new player's PC just because a folder happens to exist there.
fn use_legacy_directory(dir: &Path, debug: bool) -> bool {
    dir.join("launcher-config.json").is_file() || (debug && dir.parent().is_some_and(Path::is_dir))
}

#[test]
fn release_only_reuses_an_existing_legacy_configuration() {
    let tmp = tempfile::tempdir().unwrap();
    let old = tmp.path().join("larp-launcher");
    assert!(use_legacy_directory(&old, true));
    assert!(!use_legacy_directory(&old, false));
    fs::create_dir(&old).unwrap();
    assert!(!use_legacy_directory(&old, false));
    fs::write(old.join("launcher-config.json"), b"{}").unwrap();
    assert!(use_legacy_directory(&old, false));
}

fn portable_directory(dir: &Path) -> bool {
    dir.join("launcher-config.json").is_file() || dir.join("vodka-portable.txt").is_file()
}

#[test]
fn portable_mode_accepts_a_marker_or_an_existing_configuration() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    assert!(!portable_directory(dir));
    let marker = dir.join("vodka-portable.txt");
    fs::write(&marker, b"").unwrap();
    assert!(portable_directory(dir));
    assert!(!dir.join("launcher-config.json").exists());
    fs::remove_file(&marker).unwrap();
    fs::create_dir(&marker).unwrap();
    assert!(!portable_directory(dir));
    fs::write(dir.join("launcher-config.json"), b"{}").unwrap();
    assert!(portable_directory(dir));
}
