//! Background compilation of compute pipelines no earlier run dispatched.
//!
//! `LARP_LAZY_COMPUTE=1` leaves them to their first dispatch, on a thread the
//! frame waits for: 0.3 to 12 s each on RDNA1 when the driver has no compiled
//! copy (a new executable or driver, a place never visited). With
//! `VODKA_RX_WARM_COMPUTE=1` each of them is created and released at once: the
//! driver keeps the compiled code across runs, and nothing stays in memory.
//! Nothing of the pipeline's own state changes, so a dispatch meanwhile
//! behaves as before.
//!
//! One background thread begins at the title's menu. What is left when the
//! title builds its render phases is done there, by several threads and behind
//! the loading screen ([`finish_in_load`]): minutes the first time, seconds
//! after it. Only what memory or [`LOAD_MOST`] kept out of the load is left to
//! the background thread in the world. `=2` also times a second creation of
//! the slow ones the background thread makes.

use super::*;
use std::sync::Weak;

static LATER: Mutex<VecDeque<Weak<Pending>>> = Mutex::new(VecDeque::new());

const POLL: Duration = Duration::from_millis(500);
/// Creations come in batches; begin when none came for this long.
const QUIET: Duration = Duration::from_secs(10);
/// Physical memory and commit left alone for the game.
const FLOOR_RAM: u64 = 1536 << 20;
const FLOOR_COMMIT: u64 = 3 << 30;

fn mode() -> u8 {
    static MODE: OnceLock<u8> = OnceLock::new();
    *MODE.get_or_init(|| parse(std::env::var("VODKA_RX_WARM_COMPUTE").ok().as_deref()))
}

fn parse(value: Option<&str>) -> u8 {
    match value.map(str::trim) {
        Some("1") => 1,
        Some("2") => 2,
        _ => 0,
    }
}

/// Only what nothing has asked for, queued or made.
fn wanted(p: &Pending) -> bool {
    p.computes()
        && p.made.get().is_none()
        && p.asked.load(Ordering::Relaxed) == u64::MAX
        && p.queue_state.load(Ordering::Relaxed) == NOT_QUEUED
        && crate::pipeline::skipped_shader(&p.shaders).is_none()
}

fn room(headroom: Option<(u64, u64)>) -> bool {
    headroom.is_none_or(|(commit, ram)| commit >= FLOOR_COMMIT && ram >= FLOOR_RAM)
}

/// A rest after each one, so the thread takes at most half of one processor.
fn rest(took: Duration) -> Duration {
    took.clamp(Duration::from_millis(2), Duration::from_secs(2))
}

/// Leaves `p` for the background thread, started with the first one.
pub(super) fn later(p: &Arc<Pending>) {
    if mode() == 0 || !wanted(p) {
        return;
    }
    LATER.lock().unwrap_or_else(|e| e.into_inner()).push_back(Arc::downgrade(p));
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        if let Err(e) = crate::pipeline::worker_builder().name("larp-warm-compute".into()).spawn(run) {
            tracing::warn!(error = %e, "warm compute: thread not started");
        }
    });
}

/// Being created now, by the background thread or the load's.
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

/// Takes the next one and counts it as being created before the list can be
/// seen empty.
fn take() -> Option<(Weak<Pending>, Active)> {
    let mut later = LATER.lock().unwrap_or_else(|e| e.into_inner());
    later.pop_front().map(|next| (next, Active::begin()))
}

struct Active;

impl Active {
    fn begin() -> Self {
        ACTIVE.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The longest the load is held for these.
const LOAD_MOST: Duration = Duration::from_secs(8 * 60);

/// Half of the physical processors, at most four: each may hold a large
/// compilation in memory.
fn load_threads(logical: usize) -> usize {
    (logical / 4).clamp(1, 4)
}

/// Creates what is left while the title stands on its loading screen, called
/// on its thread by [`wait_until_all_made`], which has its watchdog fed.
pub(super) fn finish_in_load() {
    let listed = left();
    if mode() == 0 || listed + ACTIVE.load(Ordering::Acquire) == 0 {
        return;
    }
    let began = Instant::now();
    let threads = load_threads(std::thread::available_parallelism().map_or(1, |n| n.get()));
    let (stop, done, failed) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
    let mut workers = Vec::new();
    for n in 0..threads {
        let (stop, done, failed) = (stop.clone(), done.clone(), failed.clone());
        let work = move || {
            let mut priority = None;
            sync_worker_priority(true, &mut priority);
            while !stop.load(Ordering::Relaxed) && room(avail_memory_headroom()) {
                let Some((next, _active)) = take() else { break };
                if let Some(p) = next.upgrade().filter(|p| wanted(p))
                    && !create(&p).0
                {
                    failed.fetch_add(1, Ordering::Relaxed);
                }
                done.fetch_add(1, Ordering::Relaxed);
            }
        };
        match crate::pipeline::worker_builder().name(format!("larp-warm-load-{n}")).spawn(work) {
            Ok(worker) => workers.push(worker),
            Err(e) => tracing::warn!(error = %e, "warm compute: load thread not started"),
        }
    }
    let shown = !hide_pipeline_banner();
    loop {
        let (left, active) = (left(), ACTIVE.load(Ordering::Acquire));
        let idle = workers.iter().all(|w| w.is_finished());
        if (left == 0 && active == 0) || (idle && active == 0) || began.elapsed() >= LOAD_MOST {
            break;
        }
        // The queue's own progress is over: a load of some seconds shows none.
        if shown && began.elapsed() >= Duration::from_secs(2) {
            let made = done.load(Ordering::Relaxed).min(listed as u64);
            crate::overlay::show_at_top(progress_panel(made, listed as u64, None));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Past the limit, one inside the driver ends by itself in the background.
    stop.store(true, Ordering::Relaxed);
    if shown {
        crate::overlay::hide_top();
    }
    tracing::info!(
        listed, threads,
        made = done.load(Ordering::Relaxed),
        failed = failed.load(Ordering::Relaxed),
        left = left(),
        still_compiling = ACTIVE.load(Ordering::Acquire),
        ms = began.elapsed().as_millis() as u64,
        "warm compute: finished on the loading screen"
    );
}

fn left() -> usize {
    LATER.lock().unwrap_or_else(|e| e.into_inner()).len()
}

fn run() {
    let mut priority = None;
    sync_worker_priority(false, &mut priority);
    loop {
        let (mut seen, mut since) = (left(), Instant::now());
        while seen == 0 || bulk_building() || since.elapsed() < QUIET {
            std::thread::sleep(POLL);
            let now = left();
            if now != seen || bulk_building() {
                (seen, since) = (now, Instant::now());
            }
        }
        pass(seen);
    }
}

fn pass(listed: usize) {
    tracing::info!(listed, "warm compute: compiling undispatched compute pipelines in the background");
    let began = Instant::now();
    let (mut made, mut failed, mut passed, mut slow) = (0u32, 0u32, 0u32, 0u32);
    let (mut busy, mut longest) = (Duration::ZERO, Duration::ZERO);
    let mut told = Instant::now();
    loop {
        // A frame may be waiting for the same compiler, or memory be short.
        if bulk_building() || IN_WAIT.load(Ordering::Relaxed) != 0 || !room(avail_memory_headroom()) {
            std::thread::sleep(POLL);
            continue;
        }
        let Some((next, active)) = take() else { break };
        let Some(p) = next.upgrade().filter(|p| wanted(p)) else {
            passed += 1;
            continue;
        };
        let (ok, took) = create(&p);
        drop(active);
        busy += took;
        longest = longest.max(took);
        if ok { made += 1 } else { failed += 1 }
        if took >= Duration::from_millis(50) {
            slow += 1;
            if mode() == 2 && ok {
                let (_, again) = create(&p);
                tracing::info!(
                    key = %p.key(), first_ms = took.as_millis() as u64, again_ms = again.as_millis() as u64,
                    "warm compute: slow pipeline"
                );
            }
        }
        drop(p);
        if told.elapsed() >= Duration::from_secs(30) {
            told = Instant::now();
            tracing::info!(made, failed, passed, slow, left = left(), busy_ms = busy.as_millis() as u64, "warm compute: progress");
        }
        std::thread::sleep(rest(took));
    }
    crate::pipeline::shed_dxil();
    tracing::info!(
        made, failed, passed, slow,
        busy_ms = busy.as_millis() as u64,
        longest_ms = longest.as_millis() as u64,
        elapsed_s = began.elapsed().as_secs(),
        "warm compute: done"
    );
}

/// Creates the host pipeline and lets it go.
fn create(p: &Pending) -> (bool, Duration) {
    let started = Instant::now();
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        HostPipeline::new(&p.shaders, None, false).is_some()
    }));
    forget_described();
    (made.unwrap_or(false), started.elapsed())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_unless_asked() {
        assert_eq!([None, Some(""), Some("0"), Some("1"), Some(" 2 ")].map(parse), [0, 0, 0, 1, 2]);
    }

    #[test]
    fn leaves_memory_for_the_game() {
        assert!(room(None));
        assert!(room(Some((FLOOR_COMMIT, FLOOR_RAM))));
        assert!(!room(Some((FLOOR_COMMIT - 1, FLOOR_RAM))));
        assert!(!room(Some((FLOOR_COMMIT, FLOOR_RAM - 1))));
    }

    #[test]
    fn rests_as_long_as_it_worked_within_bounds() {
        assert_eq!(rest(Duration::ZERO), Duration::from_millis(2));
        assert_eq!(rest(Duration::from_millis(40)), Duration::from_millis(40));
        assert_eq!(rest(Duration::from_secs(12)), Duration::from_secs(2));
    }

    #[test]
    fn the_load_uses_a_few_threads() {
        assert_eq!([1, 4, 8, 12, 16, 32].map(load_threads), [1, 1, 2, 3, 4, 4]);
    }

    #[test]
    fn one_taken_counts_as_active_until_it_is_dropped() {
        let before = ACTIVE.load(Ordering::Acquire);
        let active = Active::begin();
        assert_eq!(ACTIVE.load(Ordering::Acquire), before + 1);
        drop(active);
        assert_eq!(ACTIVE.load(Ordering::Acquire), before);
    }

    #[test]
    fn only_unasked_compute_is_wanted() {
        assert!(!wanted(&Pending::new(Vec::new(), None)));
    }
}
