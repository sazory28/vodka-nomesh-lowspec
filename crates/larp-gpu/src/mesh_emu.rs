//! Runtime buffers and indirect-dispatch preparation for compute-emulated mesh
//! shaders (`larp_shader::emit::MeshEmu`).
//!
//! Each emulated mesh draw runs two passes on the same command list:
//! 1. The translated mesh compute shader (`cs_6_6`) writes packed primitive
//!    indices, vertex attributes, and primitive attributes into `slot.output`.
//! 2. A generated unpack vertex shader (`vs_6_6`) paired with the title's pixel
//!    shader (`ps_6_6`) reads `slot.output` as a raw SRV and rasterizes the
//!    triangles via `DrawInstanced` (or `ExecuteIndirect` for indirect mesh
//!    dispatches).

pub(crate) mod sync;
mod record;

use record::{PrepBindings, unchanged_extra};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};

/// Lightweight per-interval counters for `LARP_LOG=info` profiling.
pub(crate) static STAT_DIRECT_BATCH: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_DIRECT_IMM: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_INDIRECT_BATCH: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_INDIRECT_IMM: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_SHADOW_SKIP: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_FLUSHES: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_FLUSH_ITEMS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_DIRECT_GROUPS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_DIRECT_VERTS: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_FAST_DIRECT: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_FAST_INDIRECT: AtomicU64 = AtomicU64::new(0);
static STAT_INDEXED_UNPACK: AtomicU64 = AtomicU64::new(0);
static STAT_PREP_SKIPPED: AtomicU64 = AtomicU64::new(0);
static STAT_SCOPED_BARRIERS: AtomicU64 = AtomicU64::new(0);
static STAT_GLOBAL_BARRIERS: AtomicU64 = AtomicU64::new(0);
static STAT_OVERLAPPED: AtomicU64 = AtomicU64::new(0);
static STAT_ARGS_BARRIER_SKIPPED: AtomicU64 = AtomicU64::new(0);
static STAT_PREP_ROOT_ELIDED: AtomicU64 = AtomicU64::new(0);
static STAT_EXTRA_ROOT_ELIDED: AtomicU64 = AtomicU64::new(0);
pub(crate) static STAT_CLIP_CHUNKS: AtomicU64 = AtomicU64::new(0);

/// Emulated mesh pipelines tracked for clipped indirect draws. Later ones share the last entry.
const CLIP_PIPELINES: usize = 16384;

/// Entries after the pipelines' own in the clip table: split draws by the slots they really needed.
const CHUNK_BUCKETS: usize = 64;

/// Set on the first piece's `emu_id` of a split draw to have `PREP_FAST` count it.
pub(crate) const COUNT_CHUNKS: u32 = 1 << 31;

/// `VODKA_RX_MESH_CHUNK_STATS=1`: measurement only.
pub(crate) fn chunk_stats() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("VODKA_RX_MESH_CHUNK_STATS").is_ok_and(|v| v == "1"))
}

/// Logs the pieces recorded for split draws since the last call and how many the card found in use.
fn report_chunks(extra: u64) {
    static LAST: std::sync::Mutex<[u32; CHUNK_BUCKETS]> = std::sync::Mutex::new([0; CHUNK_BUCKETS]);
    let Some(bufs) = buffers() else { return };
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let needed: [u32; CHUNK_BUCKETS] = std::array::from_fn(|i| {
        // SAFETY: `clip_ptr` maps `CLIP_PIPELINES + CHUNK_BUCKETS` u32s for the life of `bufs`.
        let now = unsafe { &*bufs.clip_ptr.add(CLIP_PIPELINES + i) }.load(Ordering::Relaxed);
        now.wrapping_sub(std::mem::replace(&mut last[i], now))
    });
    let draws: u64 = needed.iter().map(|&n| u64::from(n)).sum();
    let used: u64 = needed.iter().enumerate().map(|(i, &n)| i as u64 * u64::from(n)).sum();
    let by_need: Vec<_> = needed.iter().enumerate().filter(|(_, n)| **n != 0).collect();
    tracing::info!("mesh_emu chunks: split_draws={draws} pieces={} used={used} by_need={by_need:?}", draws + extra);
}

/// Most slots one clipped indirect draw is spread over.
const MAX_CLIP_CHUNKS: u32 = 64;

static NEXT_EMU_ID: AtomicU32 = AtomicU32::new(0);
/// Largest group count of each pipeline that did not fit its slot (0: none seen).
static CLIPPED_GROUPS: [AtomicU32; CLIP_PIPELINES] = [const { AtomicU32::new(0) }; CLIP_PIPELINES];

pub(crate) fn alloc_emu_id(shaders: &[std::sync::Arc<crate::pipeline::Shader>]) -> u32 {
    let id = NEXT_EMU_ID.fetch_add(1, Ordering::Relaxed).min(CLIP_PIPELINES as u32 - 1);
    // The last entry is shared by the pipelines past the table.
    if (id as usize) < CLIP_PIPELINES - 1 {
        let key = shaders.iter().map(|s| s.hash.as_str()).collect::<Vec<_>>().join("+");
        let mut learned = learned();
        if let Some(&groups) = learned.groups.get(&key) {
            CLIPPED_GROUPS[id as usize].fetch_max(groups, Ordering::Relaxed);
        }
        learned.keys.push((id, key));
    }
    id
}

/// Group counts of the pipelines that ever had a draw too large for a slot, by their shaders'
/// hashes, kept between runs: without them a pipeline's first large draw is cut short until
/// the card's report of it is read, seen as a flash.
#[derive(Default)]
struct Learned {
    keys: Vec<(u32, String)>,
    groups: std::collections::HashMap<String, u32>,
}

const LEARNED_FILE: &str = "mesh-groups.txt";

/// Large draws already known when the port ships: shader hashes and group counts only.
/// Without them the first run cuts each one short once, until the card reports it.
const LEARNED_SEED: &str = include_str!("mesh_groups_seed.txt");

/// What this PC has seen, never below the seed.
fn learned_with_seed(seed: &str, own: &str) -> std::collections::HashMap<String, u32> {
    let mut groups = learned_from(seed);
    for (key, seen) in learned_from(own) {
        let most = groups.entry(key).or_insert(0);
        *most = (*most).max(seen);
    }
    groups
}

#[cfg(test)]
#[test]
fn shipped_large_draws_are_known_and_only_grow() {
    let known = learned_with_seed("a 700\nb 50", "a 20\nb 90\nc 3");
    assert_eq!((known["a"], known["b"], known["c"]), (700, 90, 3));
    let lines = LEARNED_SEED.lines().filter(|l| !l.trim().is_empty()).count();
    assert!(lines > 0);
    assert_eq!(learned_from(LEARNED_SEED).len(), lines);
}

fn learned() -> std::sync::MutexGuard<'static, Learned> {
    static LEARNED: OnceLock<std::sync::Mutex<Learned>> = OnceLock::new();
    LEARNED
        .get_or_init(|| {
            let text = crate::pipeline::blobs::dir().and_then(|d| std::fs::read_to_string(d.join(LEARNED_FILE)).ok());
            let groups = learned_with_seed(LEARNED_SEED, text.as_deref().unwrap_or(""));
            tracing::info!(pipelines = groups.len(), "mesh emulation: large draws known from earlier runs");
            std::sync::Mutex::new(Learned { keys: Vec::new(), groups })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// One `<shader hashes> <groups>` per line; anything else is ignored.
fn learned_from(text: &str) -> std::collections::HashMap<String, u32> {
    text.lines()
        .filter_map(|l| l.split_once(' '))
        .filter_map(|(key, groups)| Some((key.to_owned(), groups.trim().parse().ok().filter(|g| (1..=65535).contains(g))?)))
        .collect()
}

/// Keeps what the card reported since the last call for the next runs.
pub(crate) fn keep_learned() {
    let mut learned = learned();
    let Learned { keys, groups } = &mut *learned;
    let mut changed = false;
    for (id, key) in keys.iter() {
        let seen = CLIPPED_GROUPS[*id as usize].load(Ordering::Relaxed);
        if seen > groups.get(key).copied().unwrap_or(0) {
            groups.insert(key.clone(), seen);
            changed = true;
        }
    }
    if !changed {
        return;
    }
    let Some(dir) = crate::pipeline::blobs::dir() else { return };
    let mut lines: Vec<_> = groups.iter().map(|(key, groups)| format!("{key} {groups}\n")).collect();
    drop(learned);
    lines.sort();
    let part = dir.join(format!("{LEARNED_FILE}.part"));
    if let Err(error) = std::fs::write(&part, lines.concat()).and_then(|()| std::fs::rename(&part, dir.join(LEARNED_FILE))) {
        tracing::warn!(%error, "mesh emulation: large draws not kept for the next run");
    }
}

/// Slots needed for a pipeline seen with `clipped` groups, with 25% headroom.
fn clip_chunks(clipped: u32, cap: u32) -> u32 {
    if clipped <= cap || cap == 0 {
        return 1;
    }
    clipped.saturating_add(clipped / 4).min(65535).div_ceil(cap).clamp(1, MAX_CLIP_CHUNKS)
}

/// Bytes used once `groups` more are placed after `used`, `None` past `total`.
fn placed_end(used: u64, groups: u32, group_bytes: u32, total: u64) -> Option<u64> {
    let end = used + (u64::from(groups) * u64::from(group_bytes)).next_multiple_of(256);
    (end <= total).then_some(end)
}

/// Least a draw sets aside however few groups its pipeline has been seen with.
const TIGHT_FLOOR: u64 = 1 << 20;
/// Draws of a pipeline the card counts before their size is trusted.
const TIGHT_DRAWS: u32 = 512;
/// Asks `PREP_FAST` for the draw's group count (bit 30 of `emu_id`).
const MEASURE: u32 = 1 << 30;
/// What each pipeline's last unsplit draw set aside, to report one that was too small.
static TIGHT_CAPS: [AtomicU32; CLIP_PIPELINES] = [const { AtomicU32::new(0) }; CLIP_PIPELINES];
static MEASURED: [AtomicU32; CLIP_PIPELINES] = [const { AtomicU32::new(0) }; CLIP_PIPELINES];

/// Groups to set aside for an unsplit draw: twice the most its pipeline was seen with,
/// at least `floor`, and all of `cap` until enough draws were counted.
fn tight_cap(draws: u32, most: u32, cap: u32, floor: u32) -> u32 {
    if draws < TIGHT_DRAWS * 2 { cap } else { most.saturating_mul(2).max(floor).max(1).min(cap) }
}

/// `MEASURE` for the draws to count: all of a pipeline's first ones, then one in 16.
pub(crate) fn measure_bit(emu_id: u32) -> u32 {
    if !tight_asked() {
        return 0;
    }
    let draws = MEASURED[(emu_id as usize).min(CLIP_PIPELINES - 1)].fetch_add(1, Ordering::Relaxed);
    if draws < TIGHT_DRAWS || draws % 16 == 0 { MEASURE } else { 0 }
}

const TOUR_TIGHT: &str = "tour:tight";

fn tour_tight() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_EMU_OVERLAP").is_ok_and(|v| v == TOUR_TIGHT))
}

fn tight_asked() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| shared_output_asked() && (tour_tight() || std::env::var("VODKA_RX_MESH_TIGHT").is_ok_and(|v| v == "1")))
}

/// Whether unsplit draws set aside only what they need now: always, or in turns with `tour:tight`.
fn tight_enabled() -> bool {
    let mode = TOUR_MODE.load(Ordering::Relaxed);
    tight_asked() && (!tour_tight() || mode != 0)
}

/// Mode 0 leaves out draws whose pixel shader stores; 1 and 2 are the same, to show the noise.
const TOUR_STORES: &str = "tour:stores";

fn tour_stores() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_EMU_OVERLAP").is_ok_and(|v| v == TOUR_STORES))
}

/// Whether a draw may wait in a batch: one whose shaders store nothing always, one whose
/// pixel shader stores with `VODKA_RX_MESH_STORES=1`, or in turns with `tour:stores`.
pub(crate) fn may_batch(safe: bool, pixel_stores: bool) -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    safe || pixel_stores && if tour_stores() {
        TOUR_MODE.load(Ordering::Relaxed) != 0
    } else {
        *ON.get_or_init(|| std::env::var("VODKA_RX_MESH_STORES").is_ok_and(|v| v == "1"))
    }
}

/// Draws that went out alone: their pixel shader stores, other shader reasons, many commands.
static STAT_LOOSE: [AtomicU64; 3] = [const { AtomicU64::new(0) }; 3];

pub(crate) fn note_loose(safe: bool, pixel_stores: bool, single: bool) {
    let why = if !single { 2 } else if pixel_stores { 0 } else { usize::from(!safe) };
    STAT_LOOSE[why].fetch_add(1, Ordering::Relaxed);
}

/// Who closed each batch, and how many draws the batches it closed held. Counted only
/// along with the chunk statistics.
static CLOSED: std::sync::Mutex<Vec<(&'static str, u32, u64, u64)>> = std::sync::Mutex::new(Vec::new());

pub(crate) fn note_closed(at: &'static std::panic::Location<'static>, items: usize) {
    if !chunk_stats() {
        return;
    }
    let mut closed = CLOSED.lock().unwrap_or_else(|e| e.into_inner());
    match closed.iter_mut().find(|c| c.1 == at.line() && c.0 == at.file()) {
        Some(c) => {
            c.2 += 1;
            c.3 += items as u64;
        }
        None => closed.push((at.file(), at.line(), 1, items as u64)),
    }
}

fn closed_line(mut closed: Vec<(&'static str, u32, u64, u64)>) -> String {
    closed.sort_by_key(|c| std::cmp::Reverse(c.2));
    let name = |f: &str| f.rsplit(['/', '\\']).next().unwrap_or(f).to_owned();
    closed.iter().take(24).map(|c| format!("{}:{}={}/{:.1}", name(c.0), c.1, c.2, c.3 as f64 / c.2 as f64)).collect::<Vec<_>>().join(" ")
}

#[test]
fn closed_batches_are_listed_by_count() {
    let line = closed_line(vec![("a/src/list.rs", 5, 2, 30), ("a\\src\\draw.rs", 9, 4, 8)]);
    assert_eq!(line, "draw.rs:9=4/2.0 list.rs:5=2/15.0");
}

fn joined_plan(most: u32, cap: u32, limit: u32) -> (u32, u32) {
    let joined = most.saturating_add(most / 4).clamp(cap, limit.max(cap));
    (clip_chunks(most, joined), joined)
}

const TOUR_JOIN: &str = "tour:join";

fn tour_join() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_EMU_OVERLAP").is_ok_and(|v| v == TOUR_JOIN))
}

/// The room a batch may use of the shared buffer takes turns ([`room_for`]).
const TOUR_ROOM: &str = "tour:room";

fn tour_room() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_EMU_OVERLAP").is_ok_and(|v| v == TOUR_ROOM))
}

/// Bytes of a shared buffer of `total` that one batch may use, by the tour's turn:
/// two thirds, all of it, half. With 384 MiB: 256, 384 and 192.
fn room_for(total: u64, mode: u32) -> u64 {
    match mode {
        1 => total,
        2 => total / 2,
        _ => total / 3 * 2,
    }
}

#[cfg(test)]
#[test]
fn room_turns_of_the_shared_buffer() {
    let mb = |n: u64| n << 20;
    assert_eq!([0, 1, 2].map(|m| room_for(mb(384), m)), [mb(256), mb(384), mb(192)]);
    assert_eq!(shared_size(mb(256), Some("384")), mb(384));
    // Never less than the slots would have had, nor past what is worth trying.
    assert_eq!(shared_size(mb(256), Some("128")), mb(256));
    assert_eq!(shared_size(mb(256), Some("4096")), mb(256));
    assert_eq!(shared_size(mb(256), None), mb(256));
}

/// What an indirect fast draw sets aside of the shared buffer until the card asks for more.
const FAST_ROOM: u64 = 1 << 20;

/// `VODKA_RX_MESH_SHARED_EXACT_MB`: the shared buffer's size even below what the slots add up to.
fn shared_exact(asked: Option<&str>, slot: u64) -> Option<u64> {
    asked.and_then(|v| v.parse::<u64>().ok()).map(|mb| mb << 20)
        .filter(|&b| (64 << 20..=1 << 30).contains(&b) && slot != 0 && b % slot == 0)
}

#[cfg(test)]
#[test]
fn exact_shared_size_holds_whole_slots() {
    assert_eq!(shared_exact(Some("128"), 4 << 20), Some(128 << 20));
    assert_eq!(shared_exact(Some("130"), 4 << 20), None);
    assert_eq!(shared_exact(Some("8"), 4 << 20), None);
    assert_eq!(shared_exact(None, 4 << 20), None);
}

/// Size of the shared buffer: what the slots add up to, or `VODKA_RX_MESH_SHARED_MB` if larger.
fn shared_size(slots: u64, asked: Option<&str>) -> u64 {
    asked.and_then(|v| v.parse::<u64>().ok()).filter(|mb| *mb <= 1024).map_or(slots, |mb| (mb << 20).max(slots))
}

/// Batches closed for lack of room: how many, their draws, those larger than a slot and
/// the MiB these had set aside.
static STAT_ROOM: [AtomicU64; 4] = [const { AtomicU64::new(0) }; 4];

pub(crate) fn note_no_room(items: &[PendingMeshDraw], slot_bytes: u64) {
    if !chunk_stats() {
        return;
    }
    let large = |i: &&PendingMeshDraw| i.direct_groups == 0 && u64::from(i.cap) * u64::from(i.group_bytes) > slot_bytes;
    let bytes: u64 = items.iter().filter(large).map(|i| u64::from(i.cap) * u64::from(i.group_bytes)).sum();
    for (stat, n) in STAT_ROOM.iter().zip([1, items.len() as u64, items.iter().filter(large).count() as u64, bytes >> 20]) {
        stat.fetch_add(n, Ordering::Relaxed);
    }
}

/// Whether all slots' `output` lie in one buffer that each batch shares out from its start.
/// Batches never overlap then, so the barrier before each batch covers the whole buffer.
fn shared_output_asked() -> bool {
    let overlap = std::env::var("LARP_MESH_EMU_OVERLAP").ok();
    let alone = overlap.as_deref().is_none_or(|v| v == "0" || v == TOUR_JOIN || v == TOUR_TIGHT || v == TOUR_STORES || v == TOUR_ROOM);
    (tour_join() || tour_tight() || tour_stores() || tour_room() || std::env::var("VODKA_RX_MESH_JOIN").is_ok_and(|v| v == "1"))
        && alone && batch_enabled() && !compact_enabled() && !indexed_unpack_enabled()
}

/// Whether split draws go out in one piece now: always, or in turns with `tour:join`.
fn join_enabled() -> bool {
    !tour_join() || TOUR_MODE.load(Ordering::Relaxed) != 0
}

#[cfg(test)]
#[test]
fn joined_draws_fit_the_shared_buffer() {
    assert_eq!(placed_end(0, 3, 100, 512), Some(512));
    assert_eq!(placed_end(512, 1, 1, 512), None);
    // Nothing is cut down before enough draws were counted, nor below the floor.
    assert_eq!(tight_cap(1023, 5, 400, 100), 400);
    assert_eq!(tight_cap(1024, 5, 400, 100), 100);
    assert_eq!(tight_cap(1024, 90, 400, 100), 180);
    assert_eq!(tight_cap(1024, 300, 400, 100), 400);
    assert_eq!(joined_plan(2000, 400, 4096), (1, 2500));
    assert_eq!(joined_plan(410, 400, 4096), (1, 512));
    // More than one piece may hold: the rest still goes out in further pieces.
    assert_eq!(joined_plan(4000, 400, 4096), (1, 4096));
    assert_eq!(joined_plan(5000, 400, 4096), (2, 4096));
    assert_eq!(joined_plan(2000, 400, 1000), (3, 1000));
}

/// Logs per-frame mesh emulation breakdown alongside `host.rs`'s 5s FPS summary.
pub(crate) fn report(frames: f64) {
    if frames <= 0.0 {
        return;
    }
    if tour_enabled() {
        tour_step(frames);
    }
    let db = STAT_DIRECT_BATCH.swap(0, Ordering::Relaxed);
    let di = STAT_DIRECT_IMM.swap(0, Ordering::Relaxed);
    let ib = STAT_INDIRECT_BATCH.swap(0, Ordering::Relaxed);
    let ii = STAT_INDIRECT_IMM.swap(0, Ordering::Relaxed);
    let sk = STAT_SHADOW_SKIP.swap(0, Ordering::Relaxed);
    let fl = STAT_FLUSHES.swap(0, Ordering::Relaxed);
    let fi = STAT_FLUSH_ITEMS.swap(0, Ordering::Relaxed);
    let dg = STAT_DIRECT_GROUPS.swap(0, Ordering::Relaxed);
    let dv = STAT_DIRECT_VERTS.swap(0, Ordering::Relaxed);
    let fd = STAT_FAST_DIRECT.swap(0, Ordering::Relaxed);
    let fi_fast = STAT_FAST_INDIRECT.swap(0, Ordering::Relaxed);
    let indexed = STAT_INDEXED_UNPACK.swap(0, Ordering::Relaxed);
    let prep_skipped = STAT_PREP_SKIPPED.swap(0, Ordering::Relaxed);
    let scoped = STAT_SCOPED_BARRIERS.swap(0, Ordering::Relaxed);
    let global = STAT_GLOBAL_BARRIERS.swap(0, Ordering::Relaxed);
    let args_skipped = STAT_ARGS_BARRIER_SKIPPED.swap(0, Ordering::Relaxed);
    let overlapped = STAT_OVERLAPPED.swap(0, Ordering::Relaxed);
    let prep_root = STAT_PREP_ROOT_ELIDED.swap(0, Ordering::Relaxed);
    let extra_root = STAT_EXTRA_ROOT_ELIDED.swap(0, Ordering::Relaxed);
    let clip_chunks = STAT_CLIP_CHUNKS.swap(0, Ordering::Relaxed);
    if chunk_stats() {
        let [stores, other, many] = [0, 1, 2].map(|i: usize| STAT_LOOSE[i].swap(0, Ordering::Relaxed));
        tracing::info!("mesh_emu loose: pixel_stores={stores} other={other} many_commands={many}");
        tracing::info!("mesh_emu closed by (batches/draws each): {}", closed_line(std::mem::take(&mut *CLOSED.lock().unwrap_or_else(|e| e.into_inner()))));
        let [batches, draws, large, mb] = [0, 1, 2, 3].map(|i: usize| STAT_ROOM[i].swap(0, Ordering::Relaxed));
        tracing::info!("mesh_emu no room: batches={batches} draws={draws} large_draws={large} large_mb={mb}");
        report_chunks(clip_chunks);
        crate::queues::lab_line();
    }
    if db + di + ib + ii + sk + fl == 0 {
        return;
    }
    let avg_batch = if fl > 0 { fi as f64 / fl as f64 } else { 0.0 };
    let (clip_pipelines, clip_max) = CLIPPED_GROUPS.iter().fold((0u32, 0u32), |(n, max), v| {
        let v = v.load(Ordering::Relaxed);
        (n + u32::from(v != 0), max.max(v))
    });
    tracing::info!(
        "mesh_emu/frame: direct={:.0} (batch {:.0}, imm {:.0}), indirect={:.0} (batch {:.0}, imm {:.0}), flushes={:.0} (avg_batch={:.1}), shadow_skip={:.0}, direct_groups={:.0}, direct_Mverts={:.2}, fast_direct={:.0}, fast_indirect={:.0}, indexed_unpack={:.0}, prep_skipped={:.0}, scoped_barriers={:.0}, global_barriers={:.0}, args_barriers_skipped={:.0}, prep_root_elided={:.0}, extra_root_elided={:.0}, clip_chunks={:.0} (pipelines={}, max_groups={}), overlapped={:.0}",
        (db + di) as f64 / frames,
        db as f64 / frames,
        di as f64 / frames,
        (ib + ii) as f64 / frames,
        ib as f64 / frames,
        ii as f64 / frames,
        fl as f64 / frames,
        avg_batch,
        sk as f64 / frames,
        dg as f64 / frames,
        (dv as f64 / frames) / 1_000_000.0,
        fd as f64 / frames,
        fi_fast as f64 / frames,
        indexed as f64 / frames,
        prep_skipped as f64 / frames,
        scoped as f64 / frames,
        global as f64 / frames,
        args_skipped as f64 / frames,
        prep_root as f64 / frames,
        extra_root as f64 / frames,
        clip_chunks as f64 / frames,
        clip_pipelines,
        clip_max,
        overlapped as f64 / frames,
    );
}

use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D12::*;
use windows::core::s;

use crate::host::{Host, host};

/// Maximum number of output buffer slots in the ring.
pub(crate) const RING: usize = 128;
/// The ring's slots unless `VODKA_RX_MESH_SLOTS=128` asks for all of them.
const RING_USUAL: usize = 64;

/// Fallback per-slot sizes for the intermediate vertex/primitive output buffer.
const OUTPUT_FALLBACK_SIZES: &[u64] = &[8 << 20, 4 << 20, 2 << 20];

/// Maximum number of mesh groups tracked in `slot_map` per indirect batch.
pub(crate) const MAX_GROUP_CAP: u32 = 4096;

/// Byte offset of `D3D12_DISPATCH_ARGUMENTS` inside `Slot::indirect`.
pub(crate) const INDIRECT_DISPATCH_OFFSET: u64 = 0;

/// Byte offset of `D3D12_DRAW_ARGUMENTS` inside `Slot::indirect`.
pub(crate) const INDIRECT_DRAW_OFFSET: u64 = 16;

/// Byte offset of `D3D12_DISPATCH_ARGUMENTS` for `COMPACT` inside `Slot::indirect`.
pub(crate) const INDIRECT_COMPACT_DISPATCH_OFFSET: u64 = 32;

/// Byte offset of compacted `u32` vertex IDs inside `Slot::compact` (bytes `0..20`
/// hold `D3D12_DRAW_INDEXED_ARGUMENTS`, byte `20` holds `total_prims`).
pub(crate) const COMPACT_IB_OFFSET: u64 = 32;

/// Combined read-only state for `Slot::compact` during Phase 3 (`IASetIndexBuffer` + `ExecuteIndirect`).
pub(crate) const COMPACT_READ_STATE: D3D12_RESOURCE_STATES = D3D12_RESOURCE_STATES(
    D3D12_RESOURCE_STATE_INDEX_BUFFER.0 | D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT.0,
);

/// Fallback per-slot sizes for the compacted index buffer (`Slot::compact`).
const COMPACT_FALLBACK_SIZES: &[u64] = &[2 << 20, 1 << 20, 512 << 10];

/// One set of intermediate GPU buffers used by an emulated mesh draw.
pub(crate) struct Slot {
    pub(crate) index: usize,
    pub(crate) output: ID3D12Resource,
    pub(crate) output_va: u64,
    pub(crate) indirect: ID3D12Resource,
    pub(crate) indirect_va: u64,
    pub(crate) slot_map: ID3D12Resource,
    pub(crate) slot_map_va: u64,
    pub(crate) compact: ID3D12Resource,
    pub(crate) compact_va: u64,
}

/// Shared host-side resources for emulated mesh shader execution.
pub(crate) struct Buffers {
    pub(crate) slots: Vec<Slot>,
    pub(crate) next: AtomicUsize,
    pub(crate) output_bytes: u64,
    /// Bytes of the one buffer all slots' `output` lie in, 0 when each has its own.
    pub(crate) shared_bytes: u64,
    pub(crate) compact_bytes: u64,
    pub(crate) prep_root: ID3D12RootSignature,
    pub(crate) prep_pso: ID3D12PipelineState,
    pub(crate) prep_fast_root: ID3D12RootSignature,
    pub(crate) prep_fast_pso: ID3D12PipelineState,
    prep_compact: Option<(ID3D12RootSignature, ID3D12PipelineState)>,
    compact: Option<(ID3D12RootSignature, ID3D12PipelineState)>,
    pub(crate) ordered_index: Option<(ID3D12RootSignature, ID3D12PipelineState)>,
    /// Permanent zeroed upload-heap (`GENERIC_READ`) buffer bound as the unused
    /// `slot_map` SRV during direct dispatches and `single_fast` indirect draws
    /// so `slot.slot_map` is never implicitly promoted on those paths.
    #[allow(dead_code)]
    dummy_srv: ID3D12Resource,
    pub(crate) dummy_srv_va: u64,
    pub(crate) dispatch_sig: ID3D12CommandSignature,
    pub(crate) draw_sig: ID3D12CommandSignature,
    pub(crate) draw_indexed_sig: ID3D12CommandSignature,
    /// System-memory table `PREP_FAST` stores a clipped draw's group count in, by `emu_id`.
    #[allow(dead_code)]
    clip_table: ID3D12Resource,
    pub(crate) clip_table_va: u64,
    clip_ptr: *const AtomicU32,
}

// SAFETY: D3D12 resources, root signatures, PSOs and command signatures are
// free-threaded; `next` is atomic. `clip_ptr` stays mapped and is read as atomics.
unsafe impl Send for Buffers {}
unsafe impl Sync for Buffers {}

impl Buffers {
    /// Selects the next ring slot from the global counter.
    #[allow(dead_code)]
    pub(crate) fn next_slot(&self) -> &Slot {
        self.next_slot_from(&self.next)
    }

    /// Selects the next ring slot sequentially using a per-list cursor so
    /// concurrent command-list workers never collide on each other's open batch.
    pub(crate) fn next_slot_from(&self, cursor: &AtomicUsize) -> &Slot {
        let i = next_slot_index(cursor, self.slots.len());
        &self.slots[i]
    }

    pub(crate) fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// The slot whose bit tracks the state of slot `i`'s `output`: one for all when shared.
    pub(crate) fn out_index(&self, i: usize) -> usize {
        if self.shared_bytes != 0 { 0 } else { i }
    }

    /// The items whose `output` needs a barrier: one is enough for a shared buffer.
    fn out_items<'a>(&self, items: &'a [PendingMeshDraw]) -> &'a [PendingMeshDraw] {
        if self.shared_bytes != 0 { &items[..items.len().min(1)] } else { items }
    }

    /// Bytes of the shared buffer a batch may use now.
    fn room(&self) -> u64 {
        if tour_room() { room_for(self.shared_bytes, TOUR_MODE.load(Ordering::Relaxed)) } else { self.shared_bytes }
    }

    /// The least [`Self::room`] may turn to before a draw planned now is placed.
    fn least_room(&self) -> u64 {
        if tour_room() { (0..3).map(|mode| room_for(self.shared_bytes, mode)).min().unwrap_or(0) } else { self.shared_bytes }
    }

    pub(crate) fn slot_bytes(&self) -> u64 {
        self.output_bytes
    }

    /// Where `item` writes in a batch that already uses `used` bytes of the shared
    /// buffer, and the bytes used after it. `None` when the batch has no room left.
    pub(crate) fn place(&self, item: &PendingMeshDraw, used: u64) -> Option<(u64, u64)> {
        if self.shared_bytes == 0 {
            return Some((self.slot(item.slot_index).output_va, used));
        }
        let groups = if item.direct_groups == 0 { item.cap } else { item.direct_groups };
        let end = placed_end(used, groups, item.group_bytes, self.room())?;
        Some((self.slots[0].output_va + used, end))
    }

    /// Pieces of an indirect draw and the groups each holds. Joined draws take one
    /// piece as large as the pipeline has needed instead of several slot-sized ones.
    pub(crate) fn clip_plan(&self, emu_id: u32, cap: u32, group_bytes: u32) -> (u32, u32) {
        let chunks = self.clip_chunks(emu_id, cap);
        if chunks <= 1 && self.shared_bytes != 0 && tight_enabled() {
            let i = (emu_id as usize).min(CLIP_PIPELINES - 1);
            let draws = MEASURED[i].load(Ordering::Relaxed);
            let most = CLIPPED_GROUPS[i].load(Ordering::Relaxed);
            let tight = tight_cap(draws, most, cap, (TIGHT_FLOOR / u64::from(group_bytes.max(1))) as u32);
            let last = TIGHT_CAPS[i].swap(tight, Ordering::Relaxed);
            if last != 0 && most > last {
                tracing::info!(pipeline = i, groups = most, had = last, now = tight, "mesh_emu tight: a draw was cut short once");
            }
            return (1, tight);
        }
        if chunks <= 1 || self.shared_bytes == 0 || !join_enabled() {
            return (chunks, cap);
        }
        let most = CLIPPED_GROUPS[(emu_id as usize).min(CLIP_PIPELINES - 1)].load(Ordering::Relaxed);
        joined_plan(most, cap, bounded_group_cap(self.least_room(), group_bytes, MAX_GROUP_CAP))
    }

    pub(crate) fn slot(&self, i: usize) -> &Slot {
        &self.slots[i]
    }

    /// Maximum number of mesh threadgroups that fit into `slot.output` for a
    /// shader whose per-group slice is `group_bytes` bytes.
    pub(crate) fn group_cap(&self, group_bytes: u32) -> u32 {
        let limit = *GROUP_CAP.get_or_init(|| {
            std::env::var("LARP_MESH_EMU_GROUP_CAP").ok()
                .and_then(|v| v.parse::<u32>().ok())
                .filter(|&v| v > 0)
                .unwrap_or(MAX_GROUP_CAP)
                .min(MAX_GROUP_CAP)
        });
        let bytes = if tour_halves_slots() { self.output_bytes / 2 } else { self.output_bytes };
        bounded_group_cap(bytes, group_bytes, limit)
    }

    /// [`Self::group_cap`] of a batched draw. A fast group is a tenth of a full one, so
    /// fast draws set aside less than a slot and more of them share a batch.
    /// `full` is what a group takes without the fast path: never fewer groups than then.
    pub(crate) fn batched_cap(&self, group_bytes: u32, full: u32, fast: bool) -> u32 {
        let cap = self.group_cap(group_bytes);
        if !fast || self.shared_bytes == 0 {
            return cap;
        }
        cap.min(self.group_cap(full).max((FAST_ROOM / u64::from(group_bytes.max(1))) as u32))
    }

    /// How many slots a single indirect draw of pipeline `emu_id` is spread
    /// over so none of its groups is clipped. 1 until the card reports a clip.
    pub(crate) fn clip_chunks(&self, emu_id: u32, cap: u32) -> u32 {
        if compact_enabled() || indexed_unpack_enabled() {
            return 1;
        }
        let i = (emu_id as usize).min(CLIP_PIPELINES - 1);
        // SAFETY: `clip_ptr` maps `CLIP_PIPELINES + CHUNK_BUCKETS` u32s for the life of `self`.
        let seen = unsafe { &*self.clip_ptr.add(i) }.load(Ordering::Relaxed);
        let known = CLIPPED_GROUPS[i].load(Ordering::Relaxed);
        let most = if seen > known && seen <= 65535 {
            CLIPPED_GROUPS[i].fetch_max(seen, Ordering::Relaxed).max(seen)
        } else {
            known
        };
        clip_chunks(most, cap)
    }

    pub(crate) fn fast_group_cap(&self, info: &larp_shader::emit::MeshEmu) -> u32 {
        fast_index_capacity(self.compact_bytes, info.max_primitives, self.group_cap(info.fast_group_bytes()))
    }

}

fn bounded_group_cap(output_bytes: u64, group_bytes: u32, limit: u32) -> u32 {
    if group_bytes == 0 {
        return 0;
    }
    (output_bytes / u64::from(group_bytes)).min(u64::from(limit.min(MAX_GROUP_CAP))) as u32
}

static BUFFERS: OnceLock<Option<Buffers>> = OnceLock::new();
static GROUP_CAP: OnceLock<u32> = OnceLock::new();

/// Returns the shared mesh-emulation buffers, creating them on first use.
pub(crate) fn buffers() -> Option<&'static Buffers> {
    BUFFERS.get_or_init(|| create_buffers(host()?)).as_ref()
}

/// Stack-backed inline list with heap spill only when `len > N`.
/// Eliminates ~70,000 per-frame `Vec` heap allocations in `PendingMeshDraw`.
#[derive(Clone)]
pub(crate) enum InlineList<T: Copy + Default, const N: usize> {
    Inline { buf: [T; N], len: u8 },
    Heap(Vec<T>),
}

impl<T: Copy + Default, const N: usize> InlineList<T, N> {
    pub(crate) fn new() -> Self {
        Self::Inline { buf: [T::default(); N], len: 0 }
    }

    pub(crate) fn with_zeros(len: usize) -> Self {
        if len <= N {
            Self::Inline { buf: [T::default(); N], len: len as u8 }
        } else {
            Self::Heap(vec![T::default(); len])
        }
    }

    pub(crate) fn push(&mut self, value: T) {
        match self {
            Self::Inline { buf, len } => {
                let n = usize::from(*len);
                if n < N {
                    buf[n] = value;
                    *len += 1;
                } else {
                    let mut v = Vec::with_capacity(N * 2);
                    v.extend_from_slice(&buf[..n]);
                    v.push(value);
                    *self = Self::Heap(v);
                }
            }
            Self::Heap(v) => v.push(value),
        }
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            Self::Inline { buf, len } => &buf[..usize::from(*len)],
            Self::Heap(v) => v.as_slice(),
        }
    }

    pub(crate) fn as_mut_slice(&mut self) -> &mut [T] {
        match self {
            Self::Inline { buf, len } => &mut buf[..usize::from(*len)],
            Self::Heap(v) => v.as_mut_slice(),
        }
    }
}

/// Pre-resolved root arguments for one shader stage inside a deferred
/// emulated mesh draw batch (`PendingMeshDraw`). All title CPU memory reads
/// (descriptor tables, dynamic constant buffers, view addresses) happen at
/// draw-recording time so deferring GPU command emission is 100% exact.
#[derive(Clone)]
pub(crate) struct ResolvedStage {
    pub(crate) user_data: Option<(u32, InlineList<u32, 16>)>,
    /// `(root_param_index, kind: 0=CBV 1=SRV 2=Table, gpu_va_or_handle)`
    pub(crate) views: InlineList<(u32, u8, u64), 8>,
}

fn bind_prep<const N: usize>(
    list: &ID3D12GraphicsCommandList,
    bindings: &mut PrepBindings<N>,
    constants: [u32; N],
    count: u32,
    source: u64,
) -> u64 {
    let (write_constants, write_source) = bindings.update(constants, source);
    unsafe {
        if write_constants {
            list.SetComputeRoot32BitConstants(0, count, constants.as_ptr().cast(), 0);
        }
        if write_source {
            list.SetComputeRootShaderResourceView(1, source);
        }
    }
    u64::from(!write_constants) + u64::from(!write_source)
}

fn same_user_data(a: &ResolvedStage, b: &ResolvedStage) -> bool {
    match (&a.user_data, &b.user_data) {
        (Some((ap, av)), Some((bp, bv))) => ap == bp && av.as_slice() == bv.as_slice(),
        (None, None) => true,
        _ => false,
    }
}

fn changed_view(previous: Option<&[(u32, u8, u64)]>, index: usize, current: &(u32, u8, u64)) -> bool {
    previous.and_then(|v| v.get(index)) != Some(current)
}

fn same_stage_bindings(a: &ResolvedStage, b: &ResolvedStage) -> bool {
    same_user_data(a, b) && a.views.as_slice() == b.views.as_slice()
}

fn same_gfx_bindings(a: &GfxBindings, b: &GfxBindings) -> bool {
    let a = a.as_slice();
    let b = b.as_slice();
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_stage_bindings(a, b))
}

/// Inline container for the 0..2 graphics stages (usually 1 PS) of a batched mesh draw.
#[derive(Clone)]
pub(crate) enum GfxBindings {
    Zero,
    One(ResolvedStage),
    Many(Vec<ResolvedStage>),
}

impl GfxBindings {
    pub(crate) fn push(&mut self, stage: ResolvedStage) {
        match std::mem::replace(self, Self::Zero) {
            Self::Zero => *self = Self::One(stage),
            Self::One(first) => *self = Self::Many(vec![first, stage]),
            Self::Many(mut v) => {
                v.push(stage);
                *self = Self::Many(v);
            }
        }
    }

    pub(crate) fn as_slice(&self) -> &[ResolvedStage] {
        match self {
            Self::Zero => &[],
            Self::One(s) => std::slice::from_ref(s),
            Self::Many(v) => v.as_slice(),
        }
    }
}

/// One deferred emulated mesh draw (direct `DispatchMesh` or `single_fast`
/// indirect `ExecuteIndirect`) queued on a `HostList` for 3-phase batched
/// execution (`N脳 PREP_FAST` -> 1 barrier -> `N脳 mesh CS` -> 1 barrier ->
/// `N脳 unpack VS + PS`).
/// Deferred rasterizer / output-merger state change recorded while an emulated
/// mesh batch is open so viewport, scissor, stencil, blend, and depth-bounds
/// updates never force a Compute<->Graphics pipeline flush.
pub(crate) enum OmChange {
    Viewports(Vec<D3D12_VIEWPORT>),
    Scissors(Vec<windows::Win32::Foundation::RECT>),
    BlendFactor(Option<[f32; 4]>),
    StencilRef(u32),
    DepthBounds(f32, f32),
}

fn apply_om(list: &crate::host::HostList, changes: &[OmChange]) {
    for change in changes {
        match change {
            OmChange::Viewports(v) => crate::draw::viewports(list, v),
            OmChange::Scissors(r) => crate::draw::scissors(list, r),
            OmChange::BlendFactor(f) => crate::draw::blend_factor(list, f.as_ref()),
            OmChange::StencilRef(r) => crate::draw::stencil_ref(list, *r),
            OmChange::DepthBounds(min, max) => crate::draw::depth_bounds(list, *min, *max),
        }
    }
}

/// Where a fast draw's own root arguments go ([`fast_batch_enabled`]).
#[derive(Clone, Copy)]
pub(crate) struct FastDraw {
    pub(crate) cs_ib_param: u32,
    pub(crate) gfx_base_param: u32,
    pub(crate) gfx_map_param: u32,
}

pub(crate) struct PendingMeshDraw {
    pub(crate) slot_index: usize,
    /// Where the draw's groups are written; `HostList::mesh_emu_push` sets it.
    pub(crate) output_va: u64,
    pub(crate) emu_id: u32,
    /// Non-zero for direct `DispatchMesh` (skips `PREP_FAST` and `slot.indirect`);
    /// 0 for `single_fast` indirect mesh dispatches.
    pub(crate) direct_groups: u32,
    /// First group of this chunk, for direct and `single_fast` indirect draws.
    pub(crate) direct_base: u32,
    pub(crate) args_base: u64,
    pub(crate) args_resource: Option<ID3D12Resource>,
    pub(crate) args_off: u32,
    pub(crate) cap: u32,
    pub(crate) max_primitives: u32,
    pub(crate) group_bytes: u32,
    pub(crate) cs_pso: ID3D12PipelineState,
    pub(crate) pruned_outputs: bool,
    pub(crate) cs_root: ID3D12RootSignature,
    pub(crate) cs_uav_param: u32,
    pub(crate) cs_base_param: Option<u32>,
    pub(crate) cs_map_param: Option<u32>,
    pub(crate) cs_binding: ResolvedStage,
    pub(crate) gfx_pso: ID3D12PipelineState,
    pub(crate) indexed_pso: Option<ID3D12PipelineState>,
    pub(crate) max_vertices: u32,
    pub(crate) indexed_guard: Option<(u32, u32)>,
    pub(crate) fused_index_param: Option<u32>,
    /// Set for a draw of the fast path: `output_va` holds its index buffer and nothing else.
    pub(crate) fast: Option<FastDraw>,
    pub(crate) gfx_root: ID3D12RootSignature,
    pub(crate) gfx_srv_param: u32,
    pub(crate) gfx_bindings: GfxBindings,
    pub(crate) pre_om: Vec<OmChange>,
    /// Pipeline name recorded only when `LARP_D3D12_DRED=1` (`None` during normal play).
    pub(crate) dred_label: Option<String>,
    pub(crate) profile_label: Option<String>,
}

#[inline]
pub(crate) fn note_dred(list: &crate::host::HostList, what: impl FnOnce() -> String) {
    if !crate::host::dred_on() {
        list.trace_close(what);
        return;
    }
    #[cfg(not(feature = "diagnostics"))]
    list.note_program(what);
    #[cfg(feature = "diagnostics")]
    list.note_op(what);
}

pub(crate) fn split_indirect_asked() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_MESH_INDIRECT_SPLIT").is_some_and(|v| v == "1"))
}

pub(crate) fn indirect_chunk_bases(cap: u32, split: bool, chunks: u32) -> impl Iterator<Item = u32> {
    let count = if split { 65535u32.div_ceil(cap.max(1)) } else { chunks };
    (0..count).map(move |chunk| chunk * cap)
}

#[cfg(test)]
#[test]
fn indirect_chunks_preserve_group_ids() {
    for cap in [1u32, 7, 256, 4096, 65535] {
        assert_eq!(indirect_chunk_bases(cap, false, 1).collect::<Vec<_>>(), [0]);
        for total in [0u32, 1, cap, 65534, 65535, 65536, u32::MAX] {
            let emitted: Vec<u32> = indirect_chunk_bases(cap, true, 1)
                .flat_map(|base| {
                    let count = if total <= 65535 { total.saturating_sub(base).min(cap) } else { 0 };
                    base..base + count
                }).collect();
            let expected = if total <= 65535 { total } else { 0 };
            assert_eq!(emitted, (0..expected).collect::<Vec<_>>());
        }
    }
}

/// Returns whether 3-phase emulated mesh batching is enabled (default: on).
pub(crate) fn batch_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| batch_enabled_for(std::env::var("LARP_MESH_EMU_BATCH").ok().as_deref()))
}

/// Returns whether GPU primitive stream compaction (`COMPACT` -> `DrawIndexedInstanced`)
/// is enabled (default: off on Volta because its 2 extra barriers add WFI drain latency;
/// set `LARP_MESH_EMU_COMPACT=1` to enable).
pub(crate) fn compact_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| compact_enabled_for(std::env::var("LARP_MESH_EMU_COMPACT").ok().as_deref()))
}

fn indexed_unpack_enabled_for(value: Option<&str>, batch: bool, compact: bool, wine: bool) -> bool {
    matches!(value, Some("1" | "2")) && (batch || compact) && !wine
}

pub(crate) fn indexed_unpack_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| indexed_unpack_enabled_for(std::env::var("LARP_MESH_EMU_INDEXED").ok().as_deref(),
        batch_enabled(), compact_enabled(), crate::host::on_wine()))
}

fn fused_index_enabled_for(value: Option<&str>, batch: bool, wine: bool, clear: bool) -> bool {
    value == Some("2") && batch && !wine && !clear
}

pub(crate) fn fused_index_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| fused_index_enabled_for(std::env::var("LARP_MESH_EMU_INDEXED").ok().as_deref(),
        batch_enabled(), crate::host::on_wine(), std::env::var_os("LARP_MESH_EMU_CLEAR").is_some_and(|v| v == "1")))
}

pub(crate) fn pipeline_profile_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::cardzones::times()
        && std::env::var_os("LARP_CARD_MESH_PIPELINES").is_some_and(|v| v == "1"))
}

pub(crate) fn scoped_barriers_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var_os("LARP_MESH_SCOPED_BARRIERS").is_some_and(|v| v == "1"))
}

/// Opt-in per-list deduplication of indirect `args_resource` UAV barriers across
/// uninterrupted `mesh_emu_push` auto-flushes (`VODKA_RX_DEDUP_ARGS_BARRIER=1`).
///
/// Safe because every batched mesh draw is statically proven read-only (`batch_safe`),
/// `list.keep(&args.buffer)` pins COM pointer identity for the list's lifetime, and
/// `HostList::flush_mesh_emu()` / `Deferred::clear()` clear the set before any
/// intervening title write can execute.
pub(crate) fn dedup_args_barrier_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        let on = dedup_args_barrier_enabled_for(std::env::var("VODKA_RX_DEDUP_ARGS_BARRIER").ok().as_deref());
        if on {
            tracing::info!("RX lab: deduplicating per-list mesh_emu args UAV barriers (VODKA_RX_DEDUP_ARGS_BARRIER=1)");
        }
        on
    })
}

fn dedup_args_barrier_enabled_for(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Fixed-capacity stack set of `ID3D12Resource` raw pointers that already had a
/// UAV barrier emitted in the current uninterrupted `mesh_emu` batch run on a
/// single `HostList`. Conservative on overflow (>8 distinct buffers): unrecorded
/// buffers keep emitting their barrier.
#[derive(Default)]
pub(crate) struct CleanArgsBarriers {
    ptrs: [usize; 8],
    len: u8,
}

impl CleanArgsBarriers {
    pub(crate) fn clear(&mut self) {
        self.len = 0;
    }

    fn contains(&self, raw: usize) -> bool {
        self.ptrs[..usize::from(self.len)].contains(&raw)
    }

    fn insert(&mut self, raw: usize) -> bool {
        if self.contains(raw) {
            return false;
        }
        let idx = usize::from(self.len);
        if idx >= self.ptrs.len() {
            return false;
        }
        self.ptrs[idx] = raw;
        self.len += 1;
        true
    }

    /// Compacts `items[..count]` in place to only the resources not yet clean,
    /// recording each newly needed resource in the clean set (up to capacity).
    pub(crate) fn filter_and_record<T: Copy>(
        &mut self,
        items: &mut [Option<T>; 8],
        count: usize,
        raw_of: impl Fn(T) -> usize,
    ) -> usize {
        let mut needed = 0usize;
        for i in 0..count {
            let Some(item) = items[i] else {
                continue;
            };
            let raw = raw_of(item);
            if self.contains(raw) {
                continue;
            }
            let _ = self.insert(raw);
            items[needed] = Some(item);
            needed += 1;
        }
        for slot in &mut items[needed..count] {
            *slot = None;
        }
        needed
    }
}

fn batch_args_barrier(list: &crate::host::HostList, items: &[PendingMeshDraw]) {
    let l = &list.list;
    if scoped_barriers_enabled() {
        let mut resources: [Option<&ID3D12Resource>; 8] = [None; 8];
        let mut count = 0;
        let mut known = true;
        for item in items.iter().filter(|item| item.direct_groups == 0) {
            let Some(res) = item.args_resource.as_ref() else {
                known = false;
                break;
            };
            if unsafe { res.GetDesc() }.Flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0 == 0 {
                continue;
            }
            let raw = windows::core::Interface::as_raw(res);
            if resources[..count].iter().flatten().any(|r| windows::core::Interface::as_raw(*r) == raw) {
                continue;
            }
            if count == resources.len() {
                known = false;
                break;
            }
            resources[count] = Some(res);
            count += 1;
        }
        if known {
            if dedup_args_barrier_enabled() {
                let needed = list.mesh_emu_filter_clean_args(&mut resources, count);
                if needed == 0 {
                    if count > 0 {
                        STAT_ARGS_BARRIER_SKIPPED.fetch_add(1, Ordering::Relaxed);
                    }
                    return;
                }
                if sync::title_args(list) {
                    STAT_GLOBAL_BARRIERS.fetch_add(1, Ordering::Relaxed);
                } else {
                    scoped_uav_barriers(l, resources[..needed].iter().flatten().copied());
                    STAT_SCOPED_BARRIERS.fetch_add(1, Ordering::Relaxed);
                    crate::benchmark::mesh_scoped_barrier();
                }
                return;
            }
            if sync::title_args(list) {
                STAT_GLOBAL_BARRIERS.fetch_add(1, Ordering::Relaxed);
            } else {
                scoped_uav_barriers(l, resources[..count].iter().flatten().copied());
                STAT_SCOPED_BARRIERS.fetch_add(1, Ordering::Relaxed);
                crate::benchmark::mesh_scoped_barrier();
            }
            return;
        }
    }
    if dedup_args_barrier_enabled() {
        list.mesh_emu_clear_clean_args();
    }
    if !sync::title_args(list) {
        uav_barrier_all(l);
    }
    STAT_GLOBAL_BARRIERS.fetch_add(1, Ordering::Relaxed);
}

fn root_delta_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| root_delta_enabled_for(std::env::var("LARP_MESH_ROOT_DELTA").ok().as_deref()))
}

fn root_delta_enabled_for(value: Option<&str>) -> bool {
    value == Some("1")
}

pub(crate) fn batch_limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| batch_limit_for(std::env::var("LARP_MESH_EMU_BATCH_LIMIT").ok().as_deref()))
}

fn batch_enabled_for(value: Option<&str>) -> bool {
    value != Some("0")
}

fn compact_enabled_for(value: Option<&str>) -> bool {
    value == Some("1")
}

pub(crate) fn queue_enabled_for(batch: bool, compact: bool) -> bool {
    batch || compact
}

fn batch_limit_for(value: Option<&str>) -> usize {
    value.and_then(|v| v.parse::<usize>().ok())
        .filter(|&v| (1..=RING).contains(&v))
        .unwrap_or(RING)
}

fn gcn_fast_default(amd: bool, wave64: bool, dedicated: u64) -> bool {
    amd && wave64 && dedicated >= 7 << 30
}

fn fast_enabled_for(value: Option<&str>, wine: bool, clear: bool, auto: bool) -> bool {
    !wine && !clear && match value {
        Some("1") => true,
        None => auto,
        _ => false,
    }
}

pub(crate) fn fast_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let value = std::env::var("LARP_MESH_FAST").ok();
        let amd = larp_shader::emit::host_is_amd();
        let wave64 = larp_shader::emit::host_wave64_only();
        let dedicated = if amd && wave64 { host().map_or(0, |h| h.adapter_memory()) } else { 0 };
        let auto = gcn_fast_default(amd, wave64, dedicated);
        let enabled = fast_enabled_for(value.as_deref(), crate::host::on_wine(),
            std::env::var_os("LARP_MESH_EMU_CLEAR").is_some_and(|v| v == "1"), auto);
        tracing::info!(enabled, auto = enabled && value.is_none(), dedicated_mb = dedicated >> 20,
            "mesh fast: indexed vertex recomputation profile");
        enabled
    })
}

/// `LARP_MESH_FAST=1` with the slots in one buffer: fast draws wait in the batch with the
/// others, and their index buffers take the room their vertices would have taken. The
/// batching follows Larp-Navi's (GPL-3.0-or-later, faf0c6e5). `VODKA_RX_MESH_FAST_BATCH=0` turns it off.
pub(crate) fn fast_batch_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| fast_enabled() && shared_output_asked() && batch_enabled()
        && !compact_enabled() && !indexed_unpack_enabled()
        && std::env::var_os("VODKA_RX_MESH_FAST_BATCH").is_none_or(|v| v != "0"))
}

/// Whether a draw recorded now takes the fast path.
pub(crate) fn fast_batch_now() -> bool {
    fast_batch_enabled()
}

/// The state `output` is read in: by shaders, and as an index buffer by fast draws.
pub(crate) fn output_read() -> D3D12_RESOURCE_STATES {
    if fast_batch_enabled() {
        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_INDEX_BUFFER
    } else {
        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
    }
}

pub(crate) fn fast_requires_minimal() -> bool {
    fast_batch_enabled() || std::env::var_os("LARP_MESH_FAST").is_none()
}

fn mesh_output_size_for(value: Option<&str>) -> Option<u64> {
    value.and_then(|v| v.parse::<u64>().ok())
        .filter(|&mb| (2..=1024).contains(&mb))
        .map(|mb| mb << 20)
}

pub(crate) fn safe_indirect_count(available: u64, stride: u32, max: u32, offset: u32) -> u32 {
    if stride < 4 || stride % 4 != 0 || available < 4 || offset % 4 != 0 {
        return 0;
    }
    let stride = u64::from(stride);
    let last = u64::from(u32::MAX) - 3;
    let offset = u64::from(offset);
    if offset > last {
        return 0;
    }
    u64::from(max.min(4096))
        .min(1 + (available - 4) / stride)
        .min(1 + (last - offset) / stride) as u32
}

pub(crate) fn indirect_fast_cap(baseline: u32, fast: u32) -> Option<u32> {
    (baseline != 0 && fast >= baseline).then_some(fast)
}

pub(crate) fn fast_index_capacity(bytes: u64, max_primitives: u32, cap: u32) -> u32 {
    let stride = u64::from(max_primitives) * 12;
    if stride == 0 {
        return 0;
    }
    cap.min((bytes / stride).min(u64::from(u32::MAX) / stride) as u32)
}

pub(crate) fn compact_fits(bytes: u64, groups: u32, max_primitives: u32) -> bool {
    let indices = u64::from(groups) * u64::from(max_primitives);
    indices <= bytes.saturating_sub(COMPACT_IB_OFFSET) / 12
        && indices.div_ceil(128) <= 65535
}

pub(crate) fn skip_draw() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("LARP_MESH_EMU_SKIP_DRAW").is_some_and(|v| v == "1"))
}

fn batch_before(mask: u128, slot: usize, used: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_STATES {
    if mask & (1u128 << slot) != 0 { used } else { D3D12_RESOURCE_STATE_COMMON }
}

#[test]
fn mesh_batch_before_tracks_high_slots_and_fresh_resources() {
    let used = D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT;
    assert_eq!(batch_before(1u128 << 63, 63, used), used);
    assert_eq!(batch_before(1u128 << 63, 31, used), D3D12_RESOURCE_STATE_COMMON);
    assert_eq!(batch_before(0, 0, used), D3D12_RESOURCE_STATE_COMMON);
}

/// Flushes a batch of up to `RING` deferred emulated mesh draws in batched GPU phases:
/// 1. All `N` `PREP` dispatches (1 root/PSO bind + 1 batched UAV transition)
/// 2. All `N` mesh compute dispatches (1 batched `UAV -> INDIRECT_ARGUMENT` / `output -> UAV` barrier)
/// 2.5. (When `compact_enabled()`) All `N` `COMPACT` dispatches scanning `output` and writing only
///      non-culled triangles into `slot.compact` (`IndexBuffer` + `D3D12_DRAW_INDEXED_ARGUMENTS`)
/// 3. All `N` unpack-VS + PS graphics draws back-to-back, replaying any deferred OM/RS state
///    changes in exact title order (including `tail_om` after the final draw).
pub(crate) fn flush_batch(
    list: &crate::host::HostList,
    items: &[PendingMeshDraw],
    tail_om: &[OmChange],
) {
    let _cpu = crate::benchmark::cpu_zone(crate::benchmark::CpuPhase::Mesh);
    if items.is_empty() {
        apply_om(list, tail_om);
        return;
    }
    STAT_FLUSHES.fetch_add(1, Ordering::Relaxed);
    STAT_FLUSH_ITEMS.fetch_add(items.len() as u64, Ordering::Relaxed);
    let Some(bufs) = buffers() else {
        return;
    };
    let l = &list.list;
    let delta = root_delta_enabled();
    let mut prep_root_elided = 0u64;
    let mut extra_root_elided = 0u64;
    let has_indirect = items.iter().any(|item| item.direct_groups == 0);
    let fits = |item: &PendingMeshDraw| {
        let groups = if item.direct_groups == 0 { item.cap } else { item.direct_groups };
        compact_fits(bufs.compact_bytes, groups, item.max_primitives)
    };
    let ordered = |item: &PendingMeshDraw| bufs.ordered_index.is_some() && item.indexed_pso.is_some() && fits(item);
    let legacy_compact = bufs.prep_compact.is_some() && bufs.compact.is_some() && items.iter().all(fits);
    let indexed_draw = |item: &PendingMeshDraw| ordered(item) || legacy_compact;
    let use_compact = items.iter().any(indexed_draw);
    let needs_prep = |item: &PendingMeshDraw| item.direct_groups == 0 || (indexed_draw(item) && !ordered(item));
    let needs_compact_prep = |item: &PendingMeshDraw| indexed_draw(item) && needs_prep(item);
    let has_compact_prep = items.iter().any(|item| needs_compact_prep(item));
    let (mut output, mut indirect, mut compact) = (0u128, 0u128, 0u128);
    for item in items {
        let bit = 1u128 << item.slot_index;
        output |= 1u128 << bufs.out_index(item.slot_index);
        if item.direct_groups == 0 || (use_compact && needs_prep(item)) { indirect |= bit; }
        if use_compact && indexed_draw(item) { compact |= bit; }
    }
    let [out_before_mask, ind_before_mask, compact_before_mask] =
        list.mesh_batch_states(output, indirect, compact);
    if use_compact {
        STAT_PREP_SKIPPED.fetch_add(items.iter().filter(|item| !needs_prep(item)).count() as u64, Ordering::Relaxed);
    }

    // Phase 0 + 1: Transition `indirect` (and `compact` when enabled) to UAV so Phase 1
    // overlaps with the previous batch's graphics draws draining from `output`.
    let mut pre_cs_buf: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING * 2] =
        [None; RING * 2];
    let mut n_pre_cs = 0usize;
    crate::cardzones::own(list, "mesh emulation prepare");

    if use_compact {
        let mut to_prep_uav: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING * 2] =
            [None; RING * 2];
        let mut n_prep_uav = 0usize;
        for item in items.iter().filter(|item| needs_prep(item) || indexed_draw(item)) {
            let slot = bufs.slot(item.slot_index);
            if needs_prep(item) {
                let ind_before = batch_before(ind_before_mask, item.slot_index, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
                if ind_before != D3D12_RESOURCE_STATE_UNORDERED_ACCESS && n_prep_uav < RING * 2 {
                    to_prep_uav[n_prep_uav] = Some((
                        &slot.indirect,
                        ind_before,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    ));
                    n_prep_uav += 1;
                }
            }
            if !indexed_draw(item) {
                continue;
            }
            let comp_before = batch_before(compact_before_mask, item.slot_index, D3D12_RESOURCE_STATE_INDEX_BUFFER | D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
            if comp_before != D3D12_RESOURCE_STATE_UNORDERED_ACCESS && n_prep_uav < RING * 2 {
                to_prep_uav[n_prep_uav] = Some((
                    &slot.compact,
                    comp_before,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                ));
                n_prep_uav += 1;
            }
        }
        sync::batch(list, &to_prep_uav[..n_prep_uav]);
        if has_indirect {
            batch_args_barrier(list, items);
        }

        // Phase 1: Initialize `compact` header (and `indirect` for indirect draws) in ONE PSO bind.
        if has_compact_prep {
            unsafe {
                let (root, pso) = bufs.prep_compact.as_ref().unwrap();
                l.SetComputeRootSignature(root);
                l.SetPipelineState(pso);
                let mut bindings = PrepBindings::<4>::new();
                for item in items.iter().filter(|item| needs_compact_prep(item)) {
                    let slot = bufs.slot(item.slot_index);
                    let consts: [u32; 4] = [
                        item.cap,
                        item.max_primitives,
                        item.args_off,
                        item.direct_groups,
                    ];
                    let source = if item.direct_groups == 0 { item.args_base } else { bufs.dummy_srv_va };
                    prep_root_elided += bind_prep(l, &mut bindings, consts, 4, source);
                    l.SetComputeRootUnorderedAccessView(2, slot.indirect_va);
                    l.SetComputeRootUnorderedAccessView(3, slot.compact_va);
                    note_dred(list, || format!(
                        "mesh_emu prep compact slot={} ind={:#x} comp={:#x} {}",
                        slot.index, slot.indirect_va, slot.compact_va,
                        item.dred_label.as_deref().unwrap_or("")
                    ));
                    l.Dispatch(1, 1, 1);
                }
            }
        }

        if items.iter().any(|item| item.direct_groups == 0 && !indexed_draw(item)) {
            unsafe {
                l.SetComputeRootSignature(&bufs.prep_fast_root);
                l.SetPipelineState(&bufs.prep_fast_pso);
                l.SetComputeRootUnorderedAccessView(3, bufs.clip_table_va);
                let mut bindings = PrepBindings::<5>::new();
                for item in items.iter().filter(|item| item.direct_groups == 0 && !indexed_draw(item)) {
                    let slot = bufs.slot(item.slot_index);
                    let consts = [item.cap, item.max_primitives, item.args_off, item.direct_base, item.emu_id];
                    prep_root_elided += bind_prep(l, &mut bindings, consts, 5, item.args_base);
                    l.SetComputeRootUnorderedAccessView(2, slot.indirect_va);
                    l.Dispatch(1, 1, 1);
                }
            }
        }

        for item in items.iter().filter(|item| needs_prep(item)) {
            let slot = bufs.slot(item.slot_index);
            if n_pre_cs < RING * 2 {
                pre_cs_buf[n_pre_cs] = Some((
                    &slot.indirect,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
                ));
                n_pre_cs += 1;
            }
        }
    } else if has_indirect {
        let mut to_ind_uav: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING] =
            [None; RING];
        let mut n_ind_uav = 0usize;
        for item in items {
            if item.direct_groups != 0 {
                continue;
            }
            let slot = bufs.slot(item.slot_index);
            let ind_before = batch_before(ind_before_mask, item.slot_index, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
            if ind_before != D3D12_RESOURCE_STATE_UNORDERED_ACCESS && n_ind_uav < RING {
                to_ind_uav[n_ind_uav] = Some((
                    &slot.indirect,
                    ind_before,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                ));
                n_ind_uav += 1;
            }
        }
        sync::batch(list, &to_ind_uav[..n_ind_uav]);
        // Flush any prior compute UAV writes into the title's indirect args buffer
        // before PREP_FAST reads `item.args_base` via root SRV (critical on AMD RDNA 1).
        batch_args_barrier(list, items);

        prep_root_elided += record_prep_fast(list, bufs, items);

        for item in items {
            if item.direct_groups != 0 {
                continue;
            }
            let slot = bufs.slot(item.slot_index);
            if n_pre_cs < RING * 2 {
                pre_cs_buf[n_pre_cs] = Some((
                    &slot.indirect,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
                ));
                n_pre_cs += 1;
            }
        }
    }

    // Queue all batch slots' `output` (-> UAV) and emit ONE combined barrier before Phase 2.
    for item in bufs.out_items(items) {
        let slot = bufs.slot(item.slot_index);
        let out_before = batch_before(out_before_mask, bufs.out_index(item.slot_index), output_read());
        if out_before != D3D12_RESOURCE_STATE_UNORDERED_ACCESS && n_pre_cs < RING * 2 {
            pre_cs_buf[n_pre_cs] = Some((
                &slot.output,
                out_before,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            ));
            n_pre_cs += 1;
        }
    }
    sync::batch(list, &pre_cs_buf[..n_pre_cs]);

    // Phase 2: All emulated mesh compute dispatches back-to-back.
    crate::cardzones::own(list, "mesh emulation compute");
    extra_root_elided += record_compute(list, bufs, items, delta);

    // Transition all batch slots' `output` from UAV -> NON_PIXEL_SHADER_RESOURCE in ONE call.
    let mut to_srv_buf: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING] =
        [None; RING];
    let mut n_srv = 0usize;
    for item in bufs.out_items(items) {
        let slot = bufs.slot(item.slot_index);
        if n_srv < RING {
            to_srv_buf[n_srv] = Some((
                &slot.output,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                output_read(),
            ));
            n_srv += 1;
        }
    }
    sync::batch(list, &to_srv_buf[..n_srv]);

    // Phase 2.5: Compact non-culled primitive indices into `slot.compact` (`IndexBuffer`
    // + `D3D12_DRAW_INDEXED_ARGUMENTS`) so 60-80% culled triangles never enter IA/VS.
    if use_compact {
        crate::cardzones::own(list, "mesh emulation compact");
        if has_compact_prep && scoped_barriers_enabled() {
            scoped_uav_barriers(l, items.iter().filter(|item| needs_compact_prep(item)).map(|item| &bufs.slot(item.slot_index).compact));
            STAT_SCOPED_BARRIERS.fetch_add(1, Ordering::Relaxed);
            crate::benchmark::mesh_scoped_barrier();
        } else if has_compact_prep {
            uav_barrier_all(l);
            STAT_GLOBAL_BARRIERS.fetch_add(1, Ordering::Relaxed);
        }
        let max_compact_indices = ((bufs.compact_bytes - COMPACT_IB_OFFSET) / 4) as u32;
        unsafe {
            let mut previous_ordered = None;
            let mut bindings = PrepBindings::<7>::new();
            for item in items.iter().filter(|item| indexed_draw(item) && item.fused_index_param.is_none()) {
                let is_ordered = ordered(item);
                if previous_ordered != Some(is_ordered) {
                    let (root, pso) = if is_ordered {
                        let (root, pso) = bufs.ordered_index.as_ref().unwrap();
                        (root, pso)
                    } else {
                        let (root, pso) = bufs.compact.as_ref().unwrap();
                        (root, pso)
                    };
                    l.SetComputeRootSignature(root);
                    l.SetPipelineState(pso);
                    previous_ordered = Some(is_ordered);
                    bindings.reset();
                }
                let slot = bufs.slot(item.slot_index);
                let (vertex_stride, position_offset) = if ordered(item) { item.indexed_guard.unwrap_or((0, 0)) } else { (0, 0) };
                let consts: [u32; 7] = [
                    item.max_primitives,
                    item.group_bytes,
                    max_compact_indices,
                    if ordered(item) { item.max_vertices } else { 0 },
                    vertex_stride,
                    position_offset,
                    if is_ordered { item.direct_groups * item.max_primitives } else { 0 },
                ];
                prep_root_elided += bind_prep(l, &mut bindings, consts, if is_ordered { 7 } else { 4 }, slot.output_va);
                l.SetComputeRootUnorderedAccessView(2, slot.compact_va);
                note_dred(list, || format!(
                    "mesh_emu compact slot={} out={:#x} comp={:#x} {}",
                    slot.index, slot.output_va, slot.compact_va,
                    item.dred_label.as_deref().unwrap_or("")
                ));
                if item.direct_groups != 0 {
                    let total_prims = item.direct_groups.saturating_mul(item.max_primitives);
                    let groups = total_prims.div_ceil(128);
                    if groups > 0 {
                        l.Dispatch(groups, 1, 1);
                    }
                } else {
                    l.ExecuteIndirect(
                        &bufs.dispatch_sig,
                        1,
                        &slot.indirect,
                        INDIRECT_COMPACT_DISPATCH_OFFSET,
                        None,
                        0,
                    );
                }
            }
        }

        let mut to_comp_read: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING] =
            [None; RING];
        let mut n_comp = 0usize;
        for item in items.iter().filter(|item| indexed_draw(item)) {
            let slot = bufs.slot(item.slot_index);
            if n_comp < RING {
                to_comp_read[n_comp] = Some((
                    &slot.compact,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    COMPACT_READ_STATE,
                ));
                n_comp += 1;
            }
        }
        sync::batch(list, &to_comp_read[..n_comp]);
    }

    // Phase 3: All unpack-VS + PS graphics draws back-to-back.
    crate::cardzones::own(list, "mesh emulation raster");
    record_draws(list, bufs, items, delta, &ordered, &indexed_draw);
    if !tail_om.is_empty() {
        apply_om(list, tail_om);
    }
    if prep_root_elided != 0 {
        STAT_PREP_ROOT_ELIDED.fetch_add(prep_root_elided, Ordering::Relaxed);
    }
    if extra_root_elided != 0 {
        STAT_EXTRA_ROOT_ELIDED.fetch_add(extra_root_elided, Ordering::Relaxed);
    }
}

/// Binds `PREP_FAST` once and records one dispatch per indirect draw of the batch.
fn record_prep_fast(list: &crate::host::HostList, bufs: &Buffers, items: &[PendingMeshDraw]) -> u64 {
    let l = &list.list;
    let mut prep_root_elided = 0u64;
    unsafe {
        l.SetComputeRootSignature(&bufs.prep_fast_root);
        l.SetPipelineState(&bufs.prep_fast_pso);
        l.SetComputeRootUnorderedAccessView(3, bufs.clip_table_va);
        let mut bindings = PrepBindings::<5>::new();
        for item in items {
            if item.direct_groups != 0 {
                continue;
            }
            let slot = bufs.slot(item.slot_index);
            note_dred(list, || {
                format!(
                    "mesh_emu prep_fast slot={} args={:#x}+{} {}",
                    item.slot_index,
                    item.args_base,
                    item.args_off,
                    item.dred_label.as_deref().unwrap_or("")
                )
            });
            let fast_consts: [u32; 5] = [item.cap, item.max_primitives, item.args_off, item.direct_base, item.emu_id];
            prep_root_elided += bind_prep(l, &mut bindings, fast_consts, 5, item.args_base);
            l.SetComputeRootUnorderedAccessView(2, slot.indirect_va);
            l.Dispatch(1, 1, 1);
        }
    }
    prep_root_elided
}

/// Records the emulated mesh compute dispatches of the batch back-to-back.
fn record_compute(list: &crate::host::HostList, bufs: &Buffers, items: &[PendingMeshDraw], delta: bool) -> u64 {
    let l = &list.list;
    let mut extra_root_elided = 0u64;
    let mut cur_cs_root = 0usize;
    let mut cur_cs_pso = 0usize;
    let mut prev_cs: Option<&PendingMeshDraw> = None;
    unsafe {
        for item in items {
            if item.pruned_outputs { crate::benchmark::mesh_pruned_draw(); }
            let slot = bufs.slot(item.slot_index);
            let root_raw = windows::core::Interface::as_raw(&item.cs_root) as usize;
            let pso_raw = windows::core::Interface::as_raw(&item.cs_pso) as usize;
            if let Some(label) = item.profile_label.as_ref() {
                crate::cardzones::mark(list, (pso_raw as u64) ^ 0x4db92d8c6400a200, || std::borrow::Cow::Owned(format!("mesh compute: {label}")));
            }
            let same_pipeline = cur_cs_root == root_raw && cur_cs_pso == pso_raw;
            if cur_cs_root != root_raw {
                l.SetComputeRootSignature(&item.cs_root);
                cur_cs_root = root_raw;
            }
            if cur_cs_pso != pso_raw {
                l.SetPipelineState(&item.cs_pso);
                cur_cs_pso = pso_raw;
            }
            let same = same_pipeline && prev_cs.is_some_and(|p| same_stage_bindings(&p.cs_binding, &item.cs_binding));
            let previous = prev_cs.filter(|_| same_pipeline && (delta || same)).map(|p| &p.cs_binding);
            if !same && let Some((param, vals)) = &item.cs_binding.user_data
                && !previous.is_some_and(|p| same_user_data(p, &item.cs_binding))
            {
                let s = vals.as_slice();
                l.SetComputeRoot32BitConstants(*param, s.len() as u32, s.as_ptr().cast(), 0);
            }
            let previous_views = previous.map(|p| p.views.as_slice());
            for (i, view @ &(param, kind, va)) in item.cs_binding.views.as_slice().iter().enumerate().filter(|_| !same) {
                if !changed_view(previous_views, i, view) {
                    continue;
                }
                match kind {
                    0 => l.SetComputeRootConstantBufferView(param, va),
                    2 => l.SetComputeRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: va }),
                    _ => l.SetComputeRootShaderResourceView(param, va),
                }
            }
            l.SetComputeRootUnorderedAccessView(item.cs_uav_param, item.output_va);
            if let Some(fast) = item.fast {
                l.SetComputeRootUnorderedAccessView(fast.cs_ib_param, item.output_va);
            }
            if let Some(param) = item.fused_index_param {
                l.SetComputeRootUnorderedAccessView(param, slot.compact_va + COMPACT_IB_OFFSET);
            }
            if let Some(base_param) = item.cs_base_param {
                let previous = prev_cs.and_then(|p| p.cs_base_param.map(|param| (param, p.direct_base)));
                if unchanged_extra(same_pipeline, previous, (base_param, item.direct_base)) {
                    extra_root_elided += 1;
                } else {
                    l.SetComputeRoot32BitConstant(base_param, item.direct_base, 0);
                }
            }
            if let Some(map_param) = item.cs_map_param {
                let previous = prev_cs.and_then(|p| p.cs_map_param.map(|param| (param, bufs.dummy_srv_va)));
                if unchanged_extra(same_pipeline, previous, (map_param, bufs.dummy_srv_va)) {
                    extra_root_elided += 1;
                } else {
                    l.SetComputeRootShaderResourceView(map_param, bufs.dummy_srv_va);
                }
            }
            prev_cs = Some(item);
            if item.direct_groups != 0 {
                note_dred(list, || {
                    format!(
                        "mesh_emu cs direct slot={} out={:#x} g={} {}",
                        item.slot_index,
                        item.output_va,
                        item.direct_groups,
                        item.dred_label.as_deref().unwrap_or("")
                    )
                });
                l.Dispatch(item.direct_groups, 1, 1);
            } else {
                note_dred(list, || {
                    format!(
                        "mesh_emu cs indirect slot={} out={:#x} ind={:#x} {}",
                        item.slot_index,
                        item.output_va,
                        slot.indirect_va,
                        item.dred_label.as_deref().unwrap_or("")
                    )
                });
                l.ExecuteIndirect(
                    &bufs.dispatch_sig,
                    1,
                    &slot.indirect,
                    INDIRECT_DISPATCH_OFFSET,
                    None,
                    0,
                );
            }
        }
    }
    extra_root_elided
}

/// Records the unpack-VS + PS draws of the batch in title order, replaying each draw's deferred OM/RS changes.
fn record_draws(
    list: &crate::host::HostList,
    bufs: &Buffers,
    items: &[PendingMeshDraw],
    delta: bool,
    ordered: &dyn Fn(&PendingMeshDraw) -> bool,
    indexed_draw: &dyn Fn(&PendingMeshDraw) -> bool,
) {
    let l = &list.list;
    let mut cur_gfx_root = 0usize;
    let mut cur_gfx_pso = 0usize;
    let mut prev_gfx: Option<&PendingMeshDraw> = None;
    let ib_bytes = (bufs.compact_bytes - COMPACT_IB_OFFSET) as u32;
    unsafe {
        l.IASetPrimitiveTopology(
            windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
        );
        for item in items {
            if !item.pre_om.is_empty() {
                apply_om(list, &item.pre_om);
            }
            let slot = bufs.slot(item.slot_index);
            let root_raw = windows::core::Interface::as_raw(&item.gfx_root) as usize;
            let gfx_pso = if ordered(item) { item.indexed_pso.as_ref().unwrap() } else { &item.gfx_pso };
            let pso_raw = windows::core::Interface::as_raw(gfx_pso) as usize;
            if let Some(label) = item.profile_label.as_ref() {
                crate::cardzones::mark(list, (pso_raw as u64) ^ 0xc2389c65d8a8d800, || std::borrow::Cow::Owned(format!("mesh raster: {label}")));
            }
            let same_pipeline = cur_gfx_root == root_raw && cur_gfx_pso == pso_raw;
            if cur_gfx_root != root_raw {
                l.SetGraphicsRootSignature(&item.gfx_root);
                cur_gfx_root = root_raw;
            }
            if cur_gfx_pso != pso_raw {
                l.SetPipelineState(gfx_pso);
                cur_gfx_pso = pso_raw;
            }
            let stages = item.gfx_bindings.as_slice();
            let same = same_pipeline && prev_gfx.is_some_and(|p| same_gfx_bindings(&p.gfx_bindings, &item.gfx_bindings));
            let previous = prev_gfx.filter(|p| same_pipeline && (delta || same) && p.gfx_bindings.as_slice().len() == stages.len())
                .map(|p| p.gfx_bindings.as_slice());
            for (index, stage) in stages.iter().enumerate().filter(|_| !same) {
                let prior = previous.and_then(|p| p.get(index));
                if let Some((param, vals)) = &stage.user_data
                    && !prior.is_some_and(|p| same_user_data(p, stage))
                {
                    let s = vals.as_slice();
                    l.SetGraphicsRoot32BitConstants(*param, s.len() as u32, s.as_ptr().cast(), 0);
                }
                let previous_views = prior.map(|p| p.views.as_slice());
                for (i, view @ &(param, kind, va)) in stage.views.as_slice().iter().enumerate() {
                    if !changed_view(previous_views, i, view) {
                        continue;
                    }
                    match kind {
                        0 => l.SetGraphicsRootConstantBufferView(param, va),
                        2 => l.SetGraphicsRootDescriptorTable(param, D3D12_GPU_DESCRIPTOR_HANDLE { ptr: va }),
                        _ => l.SetGraphicsRootShaderResourceView(param, va),
                    }
                }
            }
            prev_gfx = Some(item);
            l.SetGraphicsRootShaderResourceView(item.gfx_srv_param, item.output_va);
            if let Some(fast) = item.fast {
                l.SetGraphicsRoot32BitConstant(fast.gfx_base_param, item.direct_base, 0);
                l.SetGraphicsRootShaderResourceView(fast.gfx_map_param, bufs.dummy_srv_va);
            }
            if skip_draw() {
                continue;
            }
            if item.fast.is_some() {
                let groups = if item.direct_groups == 0 { item.cap } else { item.direct_groups };
                note_dred(list, || {
                    format!(
                        "mesh_emu draw fast slot={} ib={:#x} groups={} indirect={} {}",
                        item.slot_index,
                        item.output_va,
                        groups,
                        item.direct_groups == 0,
                        item.dred_label.as_deref().unwrap_or("")
                    )
                });
                l.IASetIndexBuffer(Some(&D3D12_INDEX_BUFFER_VIEW {
                    BufferLocation: item.output_va,
                    SizeInBytes: groups * item.group_bytes,
                    Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
                }));
                if item.direct_groups != 0 {
                    l.DrawIndexedInstanced(groups * item.max_primitives * 3, 1, 0, 0, 0);
                } else {
                    l.ExecuteIndirect(&bufs.draw_indexed_sig, 1, &slot.indirect, INDIRECT_DRAW_OFFSET, None, 0);
                }
            } else if indexed_draw(item) {
                if ordered(item) { STAT_INDEXED_UNPACK.fetch_add(1, Ordering::Relaxed); crate::benchmark::mesh_indexed_draw(); }
                note_dred(list, || {
                    format!(
                        "mesh_emu draw compact slot={} out={:#x} comp={:#x} {}",
                        item.slot_index,
                        item.output_va,
                        slot.compact_va,
                        item.dred_label.as_deref().unwrap_or("")
                    )
                });
                let ibv = D3D12_INDEX_BUFFER_VIEW {
                    BufferLocation: slot.compact_va + COMPACT_IB_OFFSET,
                    SizeInBytes: ib_bytes,
                    Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
                };
                l.IASetIndexBuffer(Some(&ibv));
                if item.fused_index_param.is_some() {
                    crate::benchmark::mesh_fused_draw();
                    l.DrawIndexedInstanced(item.direct_groups * item.max_primitives * 3, 1, 0, 0, 0);
                } else {
                l.ExecuteIndirect(
                    &bufs.draw_indexed_sig,
                    1,
                    &slot.compact,
                    0,
                    None,
                    0,
                );
                }
            } else if item.direct_groups != 0 {
                note_dred(list, || {
                    format!(
                        "mesh_emu draw direct slot={} out={:#x} groups={} vertices={} {}",
                        item.slot_index,
                        item.output_va,
                        item.direct_groups,
                        item.direct_groups * item.max_primitives * 3,
                        item.dred_label.as_deref().unwrap_or("")
                    )
                });
                l.DrawInstanced(item.direct_groups * item.max_primitives * 3, 1, 0, 0);
            } else {
                note_dred(list, || {
                    format!(
                        "mesh_emu draw indirect slot={} out={:#x} ind={:#x} cap={} max_prims={} stride={} {}",
                        item.slot_index,
                        item.output_va,
                        slot.indirect_va,
                        item.cap,
                        item.max_primitives,
                        item.group_bytes,
                        item.dred_label.as_deref().unwrap_or("")
                    )
                });
                l.ExecuteIndirect(
                    &bufs.draw_sig,
                    1,
                    &slot.indirect,
                    INDIRECT_DRAW_OFFSET,
                    None,
                    0,
                );
            }
        }
    }
}

/// A batch whose mesh compute is already recorded and whose draws are not
/// (`LARP_MESH_EMU_OVERLAP=1`).
#[derive(Default)]
pub(crate) struct MeshInFlight {
    pub(crate) items: Vec<PendingMeshDraw>,
    pub(crate) tail: Vec<OmChange>,
}

/// Opt-in: record batch N's draws after batch N+1's barrier, so the card rasterizes
/// one batch while it computes the next. Needs two batches of ring slots at once.
pub(crate) fn overlap_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    if tour_enabled() {
        return tour_limits().is_none() && !tour_slots() && !tour_join() && !tour_tight() && !tour_stores() && !tour_room() && TOUR_MODE.load(Ordering::Relaxed) == 2;
    }
    *ON.get_or_init(|| {
        let on = overlap_enabled_for(
            std::env::var("LARP_MESH_EMU_OVERLAP").ok().as_deref(),
            batch_enabled(),
            overlap_possible(),
        );
        if on {
            tracing::info!("RX lab: overlapping mesh_emu compute with the previous batch's draws (LARP_MESH_EMU_OVERLAP=1)");
        }
        on
    })
}

fn overlap_possible() -> bool {
    buffers().is_some_and(|b| b.ordered_index.is_none() && b.prep_compact.is_none() && b.slot_count() >= 4)
}

/// What the tour records batches with now: 0 half the ring, 1 the whole ring, 2 overlapped halves.
static TOUR_MODE: AtomicU32 = AtomicU32::new(0);

/// `LARP_MESH_EMU_OVERLAP=tour`: measurement only. The three ways take turns, one per
/// interval of the host's frame summary, so one run compares them in the same scene.
fn tour_enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_MESH_EMU_OVERLAP").is_ok_and(|v| tour_asked(&v)) && batch_enabled() && overlap_possible();
        if on {
            tracing::info!(limits = ?tour_limits(), slots = tour_slots(), join = tour_join(), tight = tour_tight(), stores = tour_stores(), room = tour_room(), "RX lab: mesh_emu tour, batches of half the ring / whole ring / overlapped halves (or of the limits given) in turns");
        }
        on
    })
}

/// `LARP_MESH_EMU_OVERLAP=tour:slots`: the turns are half of each slot, the whole slot, and
/// the whole slot with batches of half the ring (the first one's memory use).
const TOUR_SLOTS: &str = "tour:slots";

fn tour_slots() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_MESH_EMU_OVERLAP").is_ok_and(|v| v == TOUR_SLOTS))
}

fn tour_halves_slots() -> bool {
    tour_slots() && TOUR_MODE.load(Ordering::Relaxed) == 0
}

/// `LARP_MESH_EMU_OVERLAP=tour:16,32,64`: the three turns are plain batches of these sizes.
fn tour_limits() -> Option<[usize; 3]> {
    static LIMITS: OnceLock<Option<[usize; 3]>> = OnceLock::new();
    *LIMITS.get_or_init(|| std::env::var("LARP_MESH_EMU_OVERLAP").ok().as_deref().and_then(tour_limits_for))
}

fn tour_limits_for(value: &str) -> Option<[usize; 3]> {
    let limits: Vec<usize> = value.strip_prefix("tour:")?.split(',').map(|v| v.parse().ok()).collect::<Option<_>>()?;
    limits.try_into().ok().filter(|l: &[usize; 3]| l.iter().all(|n| (1..=RING).contains(n)))
}

/// Ends the tour's interval, logs what it measured and starts the next way.
fn tour_step(frames: f64) {
    static LAST: std::sync::Mutex<Option<(std::time::Instant, usize)>> = std::sync::Mutex::new(None);
    const ORDER: [u32; 6] = [0, 1, 2, 0, 2, 1];
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    let now = std::time::Instant::now();
    let turn = last.map_or(0, |(_, turn)| turn + 1);
    if let Some((since, _)) = *last {
        tracing::info!(
            "mesh_emu tour: mode={} frames={frames:.0} seconds={:.3}",
            TOUR_MODE.load(Ordering::Relaxed),
            now.duration_since(since).as_secs_f64()
        );
    }
    TOUR_MODE.store(ORDER[turn % ORDER.len()], Ordering::Relaxed);
    *last = Some((now, turn));
}

fn tour_asked(value: &str) -> bool {
    value == "tour" || value == TOUR_SLOTS || value == TOUR_JOIN || value == TOUR_TIGHT || value == TOUR_STORES || value == TOUR_ROOM || tour_limits_for(value).is_some()
}

fn overlap_enabled_for(value: Option<&str>, batch: bool, plain: bool) -> bool {
    value == Some("1") && batch && plain
}

/// Most draws one batch may hold: the whole ring, or half of it when two batches are alive.
pub(crate) fn open_batch_limit() -> usize {
    static LIMITS: OnceLock<[usize; 2]> = OnceLock::new();
    if tour_enabled() && let Some(limits) = tour_limits() {
        return limits[TOUR_MODE.load(Ordering::Relaxed) as usize % 3];
    }
    let limits = LIMITS.get_or_init(|| {
        let slots = buffers().map_or(usize::MAX, Buffers::slot_count);
        [batch_limit(), batch_limit().min(slots / 2)]
    });
    let half = if tour_join() || tour_tight() || tour_stores() || tour_room() { false } else if tour_slots() { TOUR_MODE.load(Ordering::Relaxed) == 2 } else if tour_enabled() { TOUR_MODE.load(Ordering::Relaxed) != 1 } else { overlap_enabled() };
    limits[usize::from(half)]
}

/// One step of the overlapped recording: `[barrier] prep(next) [barrier] compute(next) draws(prev)`.
/// `prev`'s compute was recorded by the previous step; `next`'s draws are left to the
/// following one. With `next` empty it only draws `prev`, leaving nothing pending.
pub(crate) fn flush_overlapped(list: &crate::host::HostList, prev: &MeshInFlight, next: &[PendingMeshDraw]) {
    let _cpu = crate::benchmark::cpu_zone(crate::benchmark::CpuPhase::Mesh);
    let Some(bufs) = buffers() else {
        return;
    };
    let delta = root_delta_enabled();
    let (mut output, mut indirect) = (0u128, 0u128);
    for item in next {
        let bit = 1u128 << item.slot_index;
        debug_assert_eq!(output & bit, 0);
        debug_assert!(prev.items.iter().all(|p| p.slot_index != item.slot_index));
        output |= bit;
        if item.direct_groups == 0 {
            indirect |= bit;
        }
    }
    let [out_before, ind_before, _] = list.mesh_batch_states(output, indirect, 0);

    // The only barrier that waits for shaders of an earlier step: `prev`'s compute, and
    // the draws before `prev` that read the slots `next` is about to write.
    let mut first: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING * 2] = [None; RING * 2];
    let mut n = 0usize;
    for item in &prev.items {
        first[n] = Some((
            &bufs.slot(item.slot_index).output,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            output_read(),
        ));
        n += 1;
    }
    for item in next {
        first[n] = Some((
            &bufs.slot(item.slot_index).output,
            batch_before(out_before, item.slot_index, output_read()),
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        ));
        n += 1;
    }
    crate::cardzones::own(list, "mesh emulation prepare");
    sync::batch(list, &first[..n]);
    let mut prep_root_elided = 0u64;
    let mut second: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING] = [None; RING];
    let mut m = 0usize;
    if indirect != 0 {
        let mut to_uav: [Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>; RING] = [None; RING];
        for item in next.iter().filter(|item| item.direct_groups == 0) {
            let slot = bufs.slot(item.slot_index);
            to_uav[m] = Some((
                &slot.indirect,
                batch_before(ind_before, item.slot_index, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT),
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            ));
            second[m] = Some((
                &slot.indirect,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT,
            ));
            m += 1;
        }
        sync::batch(list, &to_uav[..m]);
        batch_args_barrier(list, next);
        prep_root_elided = record_prep_fast(list, bufs, next);
    }

    let mut extra_root_elided = 0u64;
    if !next.is_empty() {
        STAT_FLUSHES.fetch_add(1, Ordering::Relaxed);
        STAT_FLUSH_ITEMS.fetch_add(next.len() as u64, Ordering::Relaxed);
        if !prev.items.is_empty() {
            STAT_OVERLAPPED.fetch_add(1, Ordering::Relaxed);
        }
        sync::batch(list, &second[..m]);
        crate::cardzones::own(list, "mesh emulation compute");
        extra_root_elided = record_compute(list, bufs, next, delta);
    }

    // No barrier between that compute and these draws: they may run at the same time.
    if !prev.items.is_empty() {
        crate::cardzones::own(list, "mesh emulation raster");
        record_draws(list, bufs, &prev.items, delta, &|_| false, &|_| false);
    }
    if !prev.tail.is_empty() {
        apply_om(list, &prev.tail);
    }
    if prep_root_elided != 0 {
        STAT_PREP_ROOT_ELIDED.fetch_add(prep_root_elided, Ordering::Relaxed);
    }
    if extra_root_elided != 0 {
        STAT_EXTRA_ROOT_ELIDED.fetch_add(extra_root_elided, Ordering::Relaxed);
    }
}

#[cfg(test)]
#[test]
fn overlap_is_opt_in_and_needs_plain_batches() {
    assert!(overlap_enabled_for(Some("1"), true, true));
    assert!(!overlap_enabled_for(None, true, true));
    assert!(!overlap_enabled_for(Some("0"), true, true));
    assert!(!overlap_enabled_for(Some("1"), false, true));
    assert!(!overlap_enabled_for(Some("1"), true, false));
    assert_eq!(tour_limits_for("tour:16,32,64"), Some([16, 32, 64]));
    let text = "aa+bb 170\nbad\ncc 0\ndd x\nee 129536\nff 2673\n";
    let known = learned_from(text);
    assert_eq!((known.len(), known["aa+bb"], known["ff"]), (2, 170, 2673));
    for tour in ["tour", TOUR_SLOTS, TOUR_JOIN, TOUR_TIGHT, TOUR_STORES, TOUR_ROOM, "tour:16,32,64"] {
        assert!(tour_asked(tour));
    }
    assert!(!tour_asked("1") && !tour_asked("tour:x"));
    for bad in ["tour", "tour:slots", "tour:join", "tour:16,32", "tour:0,32,64", "tour:16,32,129", "16,32,64"] {
        assert_eq!(tour_limits_for(bad), None);
    }
}

/// Stack-backed batch transition helper used by `flush_batch` (zero heap allocs).
fn transitions_opt(
    list: &ID3D12GraphicsCommandList,
    items: &[Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)>],
) {
    if items.is_empty() {
        return;
    }
    let mut stack: [std::mem::MaybeUninit<D3D12_RESOURCE_BARRIER>; RING * 2] =
        [const { std::mem::MaybeUninit::uninit() }; RING * 2];
    let mut count = 0usize;
    for entry in items {
        let Some((res, before, after)) = *entry else {
            continue;
        };
        if before == after || count >= RING * 2 {
            continue;
        }
        stack[count].write(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    // SAFETY: `res` is borrowed for the full duration of `ResourceBarrier`
                    // (and lives in `&'static Buffers`); `ManuallyDrop` ensures we neither
                    // AddRef nor Release on the hot path.
                    pResource: std::mem::ManuallyDrop::new(unsafe { std::mem::transmute_copy(res) }),
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        });
        count += 1;
    }
    if count == 0 {
        return;
    }
    // SAFETY: `stack[..count]` are initialized `D3D12_RESOURCE_BARRIER`s borrowing live resources.
    unsafe {
        let slice = std::slice::from_raw_parts(stack.as_ptr().cast::<D3D12_RESOURCE_BARRIER>(), count);
        list.ResourceBarrier(slice);
    }
}

fn scoped_uav_barriers<'a>(list: &ID3D12GraphicsCommandList, resources: impl Iterator<Item = &'a ID3D12Resource>) {
    let mut stack = [const { std::mem::MaybeUninit::<D3D12_RESOURCE_BARRIER>::uninit() }; RING];
    let mut n = 0;
    for resource in resources {
        stack[n].write(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: std::mem::ManuallyDrop::new(unsafe { std::mem::transmute_copy(resource) }),
                }),
            },
        });
        n += 1;
    }
    if n != 0 {
        unsafe { list.ResourceBarrier(std::slice::from_raw_parts(stack.as_ptr().cast::<D3D12_RESOURCE_BARRIER>(), n)); }
    }
}

/// Emits a global UAV barrier (`pResource = null`) to flush all prior UAV
/// writes on the command list. Valid regardless of individual buffer heap types.
pub(crate) fn uav_barrier_all(list: &ID3D12GraphicsCommandList) {
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: std::mem::ManuallyDrop::new(None),
            }),
        },
    };
    // SAFETY: valid global UAV barrier on an open command list.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Emits a UAV barrier on `resource` ONLY if it was created with
/// `D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS`. Calling `ResourceBarrier(UAV)`
/// on an upload-heap buffer makes `ID3D12GraphicsCommandList::Close()` fail
/// with `E_FAIL (0x80004005)`.
#[allow(dead_code)]
pub(crate) fn uav_barrier_if_uav(list: &ID3D12GraphicsCommandList, resource: &ID3D12Resource) {
    // SAFETY: live D3D12 resource.
    let flags = unsafe { resource.GetDesc() }.Flags;
    if (flags.0 & D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0) == 0 {
        return;
    }
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(resource) },
            }),
        },
    };
    // SAFETY: `resource` is alive for the duration of this call; `ManuallyDrop`
    // avoids double-releasing the borrowed reference.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Emits up to 3 resource state transitions in a single `ResourceBarrier` call.
pub(crate) fn transitions(
    list: &ID3D12GraphicsCommandList,
    items: &[(&ID3D12Resource, D3D12_RESOURCE_STATES, D3D12_RESOURCE_STATES)],
) {
    let mut barriers = Vec::with_capacity(items.len());
    for &(resource, before, after) in items {
        if before == after {
            continue;
        }
        barriers.push(D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                    pResource: unsafe { std::mem::transmute_copy(resource) },
                    Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                    StateBefore: before,
                    StateAfter: after,
                }),
            },
        });
    }
    if !barriers.is_empty() {
        // SAFETY: all resources are alive for the duration of this call.
        unsafe { list.ResourceBarrier(&barriers) };
    }
}

/// Emits a resource state transition on `resource` if `before != after`.
pub(crate) fn transition(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    if before == after {
        return;
    }
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    // SAFETY: `resource` is alive for the duration of this call; `ManuallyDrop`
    // avoids double-releasing the borrowed reference.
    unsafe { list.ResourceBarrier(&[barrier]) };
}

/// Compute shader that turns an indirect `DispatchMesh` argument buffer (and
/// optional count buffer) into a single `Dispatch(emitted, 1, 1)` +
/// `DrawInstanced(emitted * max_primitives * 3, 1, 0, 0)` pair, while filling
/// `slot_map[slot]` with each group's original `SV_GroupID.x`.
const PREP_SOURCE: &str = r#"
cbuffer PrepArgs : register(b0) {
    uint max_cmds;
    uint stride_bytes;
    uint group_cap;
    uint max_primitives;
    uint args_offset;
    uint count_offset;
    uint has_count_buf;
    uint first_group;
};

ByteAddressBuffer args_buf  : register(t0);
ByteAddressBuffer count_buf : register(t1);
RWByteAddressBuffer out_ind : register(u0);
RWByteAddressBuffer slot_map: register(u1);

[numthreads(1, 1, 1)]
void main() {
    // Fast path for single-record indirect mesh dispatches without a count
    // buffer (nearly 100% of GTA VI's indirect mesh draws): no loop and no
    // slot_map writes 鈥?the mesh CS uses local_group directly (base_group = 0).
    if (max_cmds == 1u) {
        uint gx = 0;
        if (has_count_buf == 0u || count_buf.Load(count_offset) != 0u) gx = args_buf.Load(args_offset);
        uint emitted = (gx > first_group && gx <= 65535u) ? min(gx - first_group, group_cap) : 0u;
        out_ind.Store3(0, uint3(emitted, 1, 1));
        out_ind.Store4(16, uint4(emitted * max_primitives * 3, 1, 0, 0));
        out_ind.Store(32, 0u);
        return;
    }
    uint num_cmds = min(max_cmds, 4096u);
    if (has_count_buf != 0) {
        uint c = count_buf.Load(count_offset);
        if (c < num_cmds) num_cmds = c;
    }
    uint emitted = 0;
    uint skip = first_group;
    for (uint i = 0; i < num_cmds && emitted < group_cap; ++i) {
        uint base = args_offset + i * stride_bytes;
        // The console supplies only X for indirect mesh dispatches; unfilled
        // slots can hold X > 65535 (see indirect.rs).
        uint gx = args_buf.Load(base);
        if (gx == 0 || gx > 65535u) continue;
        uint start = min(skip, gx);
        skip -= start;
        for (uint g = start; g < gx && emitted < group_cap; ++g) {
            slot_map.Store(emitted * 4, g);
            emitted++;
        }
    }
    out_ind.Store3(0, uint3(emitted, 1, 1));
    out_ind.Store4(16, uint4(emitted * max_primitives * 3, 1, 0, 0));
    out_ind.Store(32, 0u);
}
"#;

/// Minimal compute shader for single-record indirect mesh dispatches without a
/// count buffer (`safe_max == 1 && counter.is_none()`). Does NOT bind
/// `count_buf` or `slot_map`, avoiding any implicit state promotion of
/// `slot.slot_map` and cutting root-binding overhead.
const PREP_FAST_SOURCE: &str = r#"
cbuffer PrepFastArgs : register(b0) {
    uint group_cap;
    uint max_primitives;
    uint args_offset;
    uint first_group;
    uint emu_id;
};

ByteAddressBuffer args_buf  : register(t0);
RWByteAddressBuffer out_ind : register(u0);
RWByteAddressBuffer clipped : register(u1);

[numthreads(1, 1, 1)]
void main() {
    uint gx = args_buf.Load(args_offset);
    // Bit 30 asks for the count of a draw that fits, to size later ones by. One that
    // comes near what was set aside for it is reported before any is clipped.
    if (first_group == 0u && gx <= 65535u && (gx > group_cap - group_cap / 4u || (gx != 0u && (emu_id & 0x40000000u) != 0u))) {
        uint before;
        clipped.InterlockedMax((emu_id & 0x3fffffffu) * 4u, gx, before);
    }
    // Lab statistics: slots a split draw really needed, counted after the pipelines' entries.
    if ((emu_id >> 31) != 0u && group_cap != 0u && gx <= 65535u) {
        uint ignored;
        clipped.InterlockedAdd((16384u + min((gx + group_cap - 1u) / group_cap, 63u)) * 4u, 1u, ignored);
    }
    uint emitted = (gx > first_group && gx <= 65535u) ? min(gx - first_group, group_cap) : 0u;
    out_ind.Store3(0, uint3(emitted, 1, 1));
    out_ind.Store4(16, uint4(emitted * max_primitives * 3, 1, 0, 0));
    out_ind.Store(32, 0u);
}
"#;

/// Phase-1 setup shader for compacted batched mesh draws (handles both indirect
/// and direct draws in a single PSO bind).
const PREP_COMPACT_SOURCE: &str = r#"
cbuffer PrepCompactArgs : register(b0) {
    uint group_cap;
    uint max_primitives;
    uint args_offset;
    uint direct_groups;
};

ByteAddressBuffer args_buf   : register(t0);
RWByteAddressBuffer out_ind  : register(u0);
RWByteAddressBuffer out_comp : register(u1);

[numthreads(1, 1, 1)]
void main() {
    uint emitted = direct_groups;
    if (emitted == 0u) {
        uint gx = args_buf.Load(args_offset);
        emitted = (gx > 0u && gx <= 65535u) ? min(gx, group_cap) : 0u;
        uint total_prims = emitted * max_primitives;
        uint compact_groups = (total_prims + 127u) >> 7;
        out_ind.Store3(0, uint3(emitted, 1, 1));
        out_ind.Store4(16, uint4(total_prims * 3u, 1, 0, 0));
        out_ind.Store3(32, uint3(compact_groups, 1, 1));
        out_comp.Store4(0, uint4(0, 1, 0, 0));
        out_comp.Store3(16, uint3(0, total_prims, 0));
    } else {
        uint total_prims = emitted * max_primitives;
        out_comp.Store4(0, uint4(0, 1, 0, 0));
        out_comp.Store3(16, uint3(0, total_prims, 0));
    }
}
"#;

/// Phase-2.5 GPU stream compaction shader: scans `mesh_out` packed primitive
/// index words (bit 31 = culled), performs a 128-thread groupshared prefix sum
/// (1 atomic per 128 primitives), and emits only active triangles' `SV_VertexID`
/// triples into `out_comp[32..]` while updating `D3D12_DRAW_INDEXED_ARGUMENTS`
/// at `out_comp[0..20]`.
const COMPACT_SOURCE: &str = r#"
cbuffer CompactArgs : register(b0) {
    uint max_primitives;
    uint group_bytes;
    uint max_compact_indices;
    uint _pad;
};

ByteAddressBuffer mesh_out   : register(t0);
RWByteAddressBuffer out_comp : register(u0);

groupshared uint sh_bits[4];
groupshared uint sh_base;

[numthreads(128, 1, 1)]
void main(uint3 gtid : SV_DispatchThreadID, uint tid : SV_GroupIndex) {
    uint total_prims = out_comp.Load(20);
    uint limit = (max_compact_indices / 3u) * 3u;
    uint tri = gtid.x;
    uint active = 0u;
    if (tri < total_prims) {
        uint g = tri / max_primitives;
        uint p = tri - g * max_primitives;
        int packed = asint(mesh_out.Load(g * group_bytes + p * 4u));
        active = (packed >= 0) ? 1u : 0u;
    }
    if (tid < 4u) sh_bits[tid] = 0u;
    GroupMemoryBarrierWithGroupSync();
    uint word = tid >> 5u;
    uint bit = 1u << (tid & 31u);
    if (active != 0u) {
        uint ignored;
        InterlockedOr(sh_bits[word], bit, ignored);
    }
    GroupMemoryBarrierWithGroupSync();
    if (tid == 0u) {
        uint total = countbits(sh_bits[0]) + countbits(sh_bits[1])
                   + countbits(sh_bits[2]) + countbits(sh_bits[3]);
        sh_base = 0u;
        if (total > 0u) {
            out_comp.InterlockedAdd(0, total * 3u, sh_base);
            if (sh_base + total * 3u > limit) {
                uint ignored;
                out_comp.InterlockedMin(0, limit, ignored);
            }
        }
    }
    GroupMemoryBarrierWithGroupSync();
    if (active != 0u) {
        uint local_off = countbits(sh_bits[word] & (bit - 1u));
        [unroll]
        for (uint i = 0u; i < 3u; ++i) {
            if (i < word) local_off += countbits(sh_bits[i]);
        }
        uint dst = sh_base + local_off * 3u;
        if (dst + 3u <= limit) {
            uint v0 = tri * 3u;
            out_comp.Store3(32u + dst * 4u, uint3(v0, v0 + 1u, v0 + 2u));
        }
    }
}
"#;

const ORDERED_INDEX_SOURCE: &str = r#"
cbuffer OrderedIndexArgs : register(b0) {
    uint max_primitives;
    uint group_bytes;
    uint max_compact_indices;
    uint max_vertices;
    uint vertex_stride;
    uint position_offset;
    uint direct_prims;
};

ByteAddressBuffer mesh_out : register(t0);
RWByteAddressBuffer out_comp : register(u0);

[numthreads(128, 1, 1)]
void main(uint3 gtid : SV_DispatchThreadID) {
    uint total_prims = direct_prims != 0u ? direct_prims : out_comp.Load(20);
    uint limit = (max_compact_indices / 3u) * 3u;
    uint tri = gtid.x;
    if (tri == 0u) {
        uint count = min(total_prims * 3u, limit);
        if (direct_prims != 0u) {
            out_comp.Store4(0, uint4(count, 1u, 0u, 0u));
            out_comp.Store3(16, uint3(0u, total_prims, 0u));
        } else {
            out_comp.Store(0, count);
        }
    }
    if (tri >= total_prims || tri >= limit / 3u) return;
    uint g = tri / max_primitives;
    uint p = tri - g * max_primitives;
    uint packed = mesh_out.Load(g * group_bytes + p * 4u);
    uint3 idx = uint3(packed, packed >> 10u, packed >> 20u) & 511u;
    uint3 result = uint3(0u, 0u, 0u);
    if ((packed & 0x80000000u) == 0u && all(idx < max_vertices)) {
        bool finite = true;
        if (vertex_stride != 0u) {
            [unroll]
            for (uint k = 0u; k < 3u; ++k) {
                uint4 pos = mesh_out.Load4(g * group_bytes + position_offset + idx[k] * vertex_stride);
                finite = finite && all((pos & 0x7f800000u) != 0x7f800000u);
            }
        }
        if (finite) result = g * max_vertices + 1u + idx;
    }
    out_comp.Store3(32u + tri * 12u, result);
}
"#;

fn mesh_memory_limit(dedicated: u64, budget: u64) -> u64 {
    match (dedicated, budget) {
        (0, b) => b,
        (d, 0) => d,
        (d, b) => d.min(b),
    }
}

// UMA dedicated memory can be only a firmware reservation (#254).
fn scratch_budget(dedicated: u64, local: u64, uma: bool) -> u64 {
    if uma && local > 0 {
        local.min(2 << 30)
    } else {
        mesh_memory_limit(dedicated, local)
    }
}

fn next_slot_index(cursor: &AtomicUsize, slot_count: usize) -> usize {
    cursor.fetch_add(1, Ordering::Relaxed) % slot_count
}

fn mesh_ring_size(memory: u64) -> usize {
    if memory != 0 && memory <= 8 << 30 { 32 } else { RING_USUAL }
}

// RX lab: reuse existing smaller rings before reducing per-draw capacity.
// A repeated slot flushes the batch in HostList::mesh_emu_push.
fn rx_ring_cap(preferred: usize, native_amd: bool, request: Option<&str>) -> usize {
    match (native_amd, request) {
        (true, Some("8")) => preferred.min(8),
        (true, Some("16")) => preferred.min(16),
        (_, Some("64")) => RING_USUAL,
        (_, Some("128")) => RING,
        _ => preferred,
    }
}

fn mesh_ring_candidates(preferred: usize) -> impl Iterator<Item = usize> {
    [RING, RING_USUAL, 32, 16, 8].into_iter().filter(move |&count| count <= preferred)
}

fn mesh_pool_bytes(size: u64, compact_size: u64, slots: usize) -> u64 {
    (size.next_multiple_of(64 << 10) + compact_size.next_multiple_of(64 << 10) + (128 << 10))
        .saturating_mul(slots as u64)
}

fn mesh_pool_allowed(size: u64, compact_size: u64, slots: usize, memory: u64) -> bool {
    let allowance = if memory == 0 { 2 << 30 } else { memory / 4 };
    mesh_pool_bytes(size, compact_size, slots) <= allowance
}

fn create_buffers(h: &Host) -> Option<Buffers> {
    let custom_bytes = mesh_output_size_for(std::env::var("LARP_MESH_EMU_MB").ok().as_deref());

    let mut arch = D3D12_FEATURE_DATA_ARCHITECTURE1::default();
    // SAFETY: initialized node-zero descriptor of the requested type and size.
    let uma = unsafe {
        h.device.CheckFeatureSupport(
            D3D12_FEATURE_ARCHITECTURE1,
            (&raw mut arch).cast(),
            std::mem::size_of_val(&arch) as u32,
        )
    }
    .is_ok()
        && arch.UMA.as_bool();
    let budget = h.video_memory_groups().map_or(0, |groups| groups[0][0]);
    let memory = scratch_budget(h.adapter_memory(), budget, uma);
    let preferred_ring = rx_ring_cap(
        mesh_ring_size(memory),
        h.is_amd() && !crate::host::on_wine(),
        std::env::var("VODKA_RX_MESH_SLOTS").ok().as_deref(),
    );
    let mut chosen = None;
    let mut candidates = Vec::new();
    for size in custom_bytes.into_iter().chain(OUTPUT_FALLBACK_SIZES.iter().copied()) {
        if !candidates.contains(&size) {
            candidates.push(size);
        }
    }

    let fast = fast_enabled();
    let mut compact_size = COMPACT_FALLBACK_SIZES[0];
    let mut shared_bytes = 0u64;
    'sizes: for size in candidates {
        compact_size = if !compact_enabled() && (!fast || fast_batch_enabled()) && !indexed_unpack_enabled() {
            64 << 10
        } else if size >= (8 << 20) {
            COMPACT_FALLBACK_SIZES[0]
        } else if size >= (4 << 20) {
            COMPACT_FALLBACK_SIZES[1]
        } else {
            COMPACT_FALLBACK_SIZES[2]
        };
        for count in mesh_ring_candidates(preferred_ring) {
            if !mesh_pool_allowed(size, compact_size, count, memory) {
                tracing::warn!(output_mb = size >> 20, ring = count, "mesh emulation scratch exceeds memory allowance; trying a smaller pool");
                continue;
            }
            let mut made = Vec::with_capacity(count);
            let mut ok = true;
            let shared_total = shared_exact(std::env::var("VODKA_RX_MESH_SHARED_EXACT_MB").ok().as_deref(), size)
                .unwrap_or_else(|| shared_size(size * count as u64, std::env::var("VODKA_RX_MESH_SHARED_MB").ok().as_deref()));
            let shared = if shared_output_asked() { h.uav_buffer_now(shared_total) } else { None };
            shared_bytes = if shared.is_some() { shared_total } else { 0 };
            for idx in 0..count {
                let Some(output) = shared.clone().or_else(|| h.uav_buffer_now(size)) else {
                    ok = false;
                    break;
                };
                let Some(indirect) = h.uav_buffer_now(64) else {
                    ok = false;
                    break;
                };
                let Some(slot_map) = h.uav_buffer_now(u64::from(MAX_GROUP_CAP) * 4) else {
                    ok = false;
                    break;
                };
                let Some(compact) = h.uav_buffer_now(compact_size) else {
                    ok = false;
                    break;
                };
                // SAFETY: valid GPU buffers.
                let (output_va, indirect_va, slot_map_va, compact_va) = unsafe {
                    (
                        output.GetGPUVirtualAddress() + if shared_bytes != 0 { size * idx as u64 % shared_bytes } else { 0 },
                        indirect.GetGPUVirtualAddress(),
                        slot_map.GetGPUVirtualAddress(),
                        compact.GetGPUVirtualAddress(),
                    )
                };
                made.push(Slot {
                    index: idx,
                    output,
                    output_va,
                    indirect,
                    indirect_va,
                    slot_map,
                    slot_map_va,
                    compact,
                    compact_va,
                });
            }
            if ok && made.len() == count {
                chosen = Some((size, made));
                break 'sizes;
            }
        }
    }

    let (output_bytes, slots) = chosen?;
    if output_bytes < custom_bytes.unwrap_or(8 << 20) {
        tracing::warn!(output_mb = output_bytes >> 20, "mesh emulation scratch capacity reduced; large draws may be clipped");
    }

    let (prep_root, prep_pso) = create_prep_pipeline(&h.device)?;
    let (prep_fast_root, prep_fast_pso) = create_prep_fast_pipeline(&h.device)?;
    let (prep_compact, compact) = if compact_enabled() {
        let prep = create_prep_compact_pipeline(&h.device);
        let compact = create_compact_pipeline(&h.device, COMPACT_SOURCE, 4);
        if prep.is_none() || compact.is_none() {
            tracing::warn!("compact mesh pipelines unavailable; using baseline");
            (None, None)
        } else {
            (prep, compact)
        }
    } else if indexed_unpack_enabled() {
        // Ordered indirect draws also initialize their header in phase 1.
        (create_prep_compact_pipeline(&h.device), None)
    } else {
        (None, None)
    };
    let ordered_index = if indexed_unpack_enabled() && prep_compact.is_some() {
        let pipeline = create_compact_pipeline(&h.device, ORDERED_INDEX_SOURCE, 7);
        if pipeline.is_none() {
            tracing::warn!("ordered mesh index compute pipeline unavailable; using baseline");
        }
        pipeline
    } else {
        None
    };
    let (dummy_srv, dummy_srv_va) = create_dummy_srv(&h.device)?;
    let (clip_table, clip_table_va, clip_ptr) = create_clip_table(&h.device)?;
    let dispatch_sig = create_command_signature(&h.device, D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, 12)?;
    let draw_sig = create_command_signature(&h.device, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW, 16)?;
    let draw_indexed_sig = create_command_signature(&h.device, D3D12_INDIRECT_ARGUMENT_TYPE_DRAW_INDEXED, 20)?;

    let out_va_min = slots.iter().map(|s| s.output_va).min().unwrap_or(0);
    let out_va_max = slots
        .iter()
        .map(|s| s.output_va.saturating_add(output_bytes))
        .max()
        .unwrap_or(0);
    tracing::info!(
        output_mb = output_bytes >> 20,
        shared_mb = shared_bytes >> 20,
        compact_kb = compact_size >> 10,
        ring = slots.len(),
        preferred_ring,
        pool_mb = mesh_pool_bytes(output_bytes, compact_size, slots.len()) >> 20,
        max_group_cap = MAX_GROUP_CAP,
        batch = batch_enabled(),
        batch_limit = batch_limit(),
        compact = compact_enabled(),
        root_delta = root_delta_enabled(),
        fast,
        out_va_range = format_args!("{out_va_min:#x}..{out_va_max:#x}"),
        "mesh emulation runtime buffers ready"
    );

    Some(Buffers {
        slots,
        next: AtomicUsize::new(0),
        output_bytes,
        shared_bytes,
        compact_bytes: compact_size,
        prep_root,
        prep_pso,
        prep_fast_root,
        prep_fast_pso,
        prep_compact,
        compact,
        ordered_index,
        dummy_srv,
        dummy_srv_va,
        dispatch_sig,
        draw_sig,
        draw_indexed_sig,
        clip_table,
        clip_table_va,
        clip_ptr,
    })
}

/// The table clipped draws are reported in: cached system memory the card
/// writes (only on a clip) and the CPU reads without a copy or a wait.
fn create_clip_table(device: &ID3D12Device) -> Option<(ID3D12Resource, u64, *const AtomicU32)> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_CUSTOM,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
        MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: ((CLIP_PIPELINES + CHUNK_BUCKETS) * 4) as u64,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        ..Default::default()
    };
    let mut buffer: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: plain creation of a buffer that stays mapped as long as it lives.
    unsafe {
        device
            .CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, D3D12_RESOURCE_STATE_COMMON, None, &mut buffer)
            .ok()?;
        let buffer = buffer?;
        buffer.Map(0, None, Some(&mut data)).ok()?;
        std::ptr::write_bytes(data.cast::<u32>(), 0, CLIP_PIPELINES + CHUNK_BUCKETS);
        let va = buffer.GetGPUVirtualAddress();
        Some((buffer, va, data.cast::<AtomicU32>().cast_const()))
    }
}

fn create_dummy_srv(device: &ID3D12Device) -> Option<(ID3D12Resource, u64)> {
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        ..Default::default()
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: 256,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut res: Option<ID3D12Resource> = None;
    // SAFETY: valid committed upload buffer descriptor.
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_GENERIC_READ,
                None,
                &mut res,
            )
            .ok()?;
    }
    let res = res?;
    unsafe {
        let mut ptr = std::ptr::null_mut();
        if res.Map(0, None, Some(&mut ptr)).is_ok() {
            std::ptr::write_bytes(ptr.cast::<u8>(), 0, 256);
            res.Unmap(0, None);
        }
    }
    let va = unsafe { res.GetGPUVirtualAddress() };
    Some((res, va))
}

fn create_prep_fast_pipeline(
    device: &ID3D12Device,
) -> Option<(ID3D12RootSignature, ID3D12PipelineState)> {
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                    Num32BitValues: 5,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 1,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let root_desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        ..Default::default()
    };
    let mut sig_blob = None;
    let mut err_blob = None;
    unsafe {
        D3D12SerializeRootSignature(
            &root_desc,
            D3D_ROOT_SIGNATURE_VERSION_1_0,
            &mut sig_blob,
            Some(&mut err_blob),
        )
        .ok()?;
    }
    let sig_blob = sig_blob?;
    let sig_slice = unsafe {
        std::slice::from_raw_parts(
            sig_blob.GetBufferPointer().cast::<u8>(),
            sig_blob.GetBufferSize(),
        )
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, sig_slice) }.ok()?;
    let mut code = None;
    let mut compile_err = None;
    unsafe {
        D3DCompile(
            PREP_FAST_SOURCE.as_ptr().cast(),
            PREP_FAST_SOURCE.len(),
            s!("mesh_emu_prep_fast"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut compile_err),
        )
        .ok()?;
    }
    let code = code?;
    let pso_desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: unsafe { code.GetBufferPointer() },
            BytecodeLength: unsafe { code.GetBufferSize() },
        },
        ..Default::default()
    };
    let pso: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&pso_desc) }.ok()?;
    let _ = std::mem::ManuallyDrop::into_inner(pso_desc.pRootSignature);
    Some((root, pso))
}

fn create_prep_compact_pipeline(
    device: &ID3D12Device,
) -> Option<(ID3D12RootSignature, ID3D12PipelineState)> {
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                    Num32BitValues: 4,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 1,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let root_desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        ..Default::default()
    };
    let mut sig_blob = None;
    let mut err_blob = None;
    unsafe {
        D3D12SerializeRootSignature(
            &root_desc,
            D3D_ROOT_SIGNATURE_VERSION_1_0,
            &mut sig_blob,
            Some(&mut err_blob),
        )
        .ok()?;
    }
    let sig_blob = sig_blob?;
    let sig_slice = unsafe {
        std::slice::from_raw_parts(
            sig_blob.GetBufferPointer().cast::<u8>(),
            sig_blob.GetBufferSize(),
        )
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, sig_slice) }.ok()?;
    let mut code = None;
    let mut compile_err = None;
    unsafe {
        D3DCompile(
            PREP_COMPACT_SOURCE.as_ptr().cast(),
            PREP_COMPACT_SOURCE.len(),
            s!("mesh_emu_prep_compact"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut compile_err),
        )
        .ok()?;
    }
    let code = code?;
    let pso_desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: unsafe { code.GetBufferPointer() },
            BytecodeLength: unsafe { code.GetBufferSize() },
        },
        ..Default::default()
    };
    let pso: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&pso_desc) }.ok()?;
    let _ = std::mem::ManuallyDrop::into_inner(pso_desc.pRootSignature);
    Some((root, pso))
}

fn create_compact_pipeline(
    device: &ID3D12Device,
    source: &str,
    constant_count: u32,
) -> Option<(ID3D12RootSignature, ID3D12PipelineState)> {
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                    Num32BitValues: constant_count,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];
    let root_desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        ..Default::default()
    };
    let mut sig_blob = None;
    let mut err_blob = None;
    unsafe {
        D3D12SerializeRootSignature(
            &root_desc,
            D3D_ROOT_SIGNATURE_VERSION_1_0,
            &mut sig_blob,
            Some(&mut err_blob),
        )
        .ok()?;
    }
    let sig_blob = sig_blob?;
    let sig_slice = unsafe {
        std::slice::from_raw_parts(
            sig_blob.GetBufferPointer().cast::<u8>(),
            sig_blob.GetBufferSize(),
        )
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, sig_slice) }.ok()?;
    let mut code = None;
    let mut compile_err = None;
    unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("mesh_emu_compact"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut compile_err),
        )
        .ok()?;
    }
    let code = code?;
    let pso_desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: unsafe { code.GetBufferPointer() },
            BytecodeLength: unsafe { code.GetBufferSize() },
        },
        ..Default::default()
    };
    let pso: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&pso_desc) }.ok()?;
    let _ = std::mem::ManuallyDrop::into_inner(pso_desc.pRootSignature);
    Some((root, pso))
}

fn create_prep_pipeline(
    device: &ID3D12Device,
) -> Option<(ID3D12RootSignature, ID3D12PipelineState)> {
    let params = [
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Constants: D3D12_ROOT_CONSTANTS {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                    Num32BitValues: 8,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 1,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
        D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 1,
                    RegisterSpace: 0,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        },
    ];

    let root_desc = D3D12_ROOT_SIGNATURE_DESC {
        NumParameters: params.len() as u32,
        pParameters: params.as_ptr(),
        ..Default::default()
    };
    let mut sig_blob = None;
    let mut err_blob = None;
    // SAFETY: valid root signature descriptor.
    let ser = unsafe {
        D3D12SerializeRootSignature(
            &root_desc,
            D3D_ROOT_SIGNATURE_VERSION_1_0,
            &mut sig_blob,
            Some(&mut err_blob),
        )
    };
    if let Err(e) = ser {
        tracing::warn!(error = %e, "mesh_emu prep root signature serialization failed");
        return None;
    }
    let sig_blob = sig_blob?;
    // SAFETY: `sig_blob` is a valid serialized root signature.
    let sig_slice = unsafe {
        std::slice::from_raw_parts(
            sig_blob.GetBufferPointer().cast::<u8>(),
            sig_blob.GetBufferSize(),
        )
    };
    let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, sig_slice) }.ok()?;

    let mut code = None;
    let mut compile_err = None;
    // SAFETY: `PREP_SOURCE` is valid UTF-8 HLSL.
    let hr = unsafe {
        D3DCompile(
            PREP_SOURCE.as_ptr().cast(),
            PREP_SOURCE.len(),
            s!("mesh_emu_prep"),
            None,
            None,
            s!("main"),
            s!("cs_5_1"),
            0,
            0,
            &mut code,
            Some(&mut compile_err),
        )
    };
    if let Err(e) = hr {
        let msg = compile_err.map(|b| unsafe {
            std::str::from_utf8(std::slice::from_raw_parts(
                b.GetBufferPointer().cast::<u8>(),
                b.GetBufferSize(),
            ))
            .unwrap_or("")
            .to_string()
        });
        tracing::warn!(error = %e, ?msg, "mesh_emu prep CS compilation failed");
        return None;
    }
    let code = code?;
    let pso_desc = D3D12_COMPUTE_PIPELINE_STATE_DESC {
        pRootSignature: std::mem::ManuallyDrop::new(Some(root.clone())),
        CS: D3D12_SHADER_BYTECODE {
            pShaderBytecode: unsafe { code.GetBufferPointer() },
            BytecodeLength: unsafe { code.GetBufferSize() },
        },
        ..Default::default()
    };
    let pso: ID3D12PipelineState = unsafe { device.CreateComputePipelineState(&pso_desc) }.ok()?;
    let _ = std::mem::ManuallyDrop::into_inner(pso_desc.pRootSignature);
    Some((root, pso))
}

fn create_command_signature(
    device: &ID3D12Device,
    arg_type: D3D12_INDIRECT_ARGUMENT_TYPE,
    stride: u32,
) -> Option<ID3D12CommandSignature> {
    let arg = D3D12_INDIRECT_ARGUMENT_DESC {
        Type: arg_type,
        ..Default::default()
    };
    let desc = D3D12_COMMAND_SIGNATURE_DESC {
        ByteStride: stride,
        NumArgumentDescs: 1,
        pArgumentDescs: &arg,
        NodeMask: 0,
    };
    let mut sig: Option<ID3D12CommandSignature> = None;
    // SAFETY: `desc` has 1 non-root-constant indirect argument, so root signature is null.
    unsafe { device.CreateCommandSignature(&desc, None::<&ID3D12RootSignature>, &mut sig) }.ok()?;
    sig
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::host;

    /// Cost of empty and used `ExecuteIndirect` dispatches, with a fixed output address and
    /// with one the card writes into the arguments. Lab measurement, no title.
    #[test]
    #[ignore = "measurement on the real card"]
    fn indirect_output_address_cost() {
        let h = host().unwrap();
        const N: u32 = 2000;
        let (root, pso) = create_compact_pipeline(&h.device, r#"
cbuffer C : register(b0) { uint n; };
RWByteAddressBuffer o : register(u0);
[numthreads(64,1,1)] void main(uint3 g : SV_GroupID, uint l : SV_GroupIndex) { o.Store((g.x * 64u + l) * 4u, n + l); }
"#, 1).unwrap();
        let address = D3D12_INDIRECT_ARGUMENT_DESC {
            Type: D3D12_INDIRECT_ARGUMENT_TYPE_UNORDERED_ACCESS_VIEW,
            Anonymous: D3D12_INDIRECT_ARGUMENT_DESC_0 { UnorderedAccessView: D3D12_INDIRECT_ARGUMENT_DESC_0_4 { RootParameterIndex: 2 } },
        };
        let dispatch = D3D12_INDIRECT_ARGUMENT_DESC { Type: D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH, ..Default::default() };
        let sig = |args: &[D3D12_INDIRECT_ARGUMENT_DESC], stride, root: Option<&ID3D12RootSignature>| unsafe {
            let mut s: Option<ID3D12CommandSignature> = None;
            h.device.CreateCommandSignature(&D3D12_COMMAND_SIGNATURE_DESC {
                ByteStride: stride, NumArgumentDescs: args.len() as u32, pArgumentDescs: args.as_ptr(), NodeMask: 0,
            }, root, &mut s).unwrap();
            s.unwrap()
        };
        let plain = sig(&[dispatch], 12, None);
        let routed = sig(&[address, dispatch], 20, Some(&root));
        let out = h.uav_buffer_now(8 << 20).unwrap();
        let args = h.uav_buffer_now(1 << 20).unwrap();
        let bufs = buffers().unwrap();
        let _ = bufs;
        for groups in [0u32, 1, 16] {
            for way in ["fixed", "routed", "fixed", "routed"] {
                let list = h.new_list().unwrap();
                let l = &list.list;
                unsafe {
                    let desc = |t, heap, bytes| {
                        let mut r: Option<ID3D12Resource> = None;
                        h.device.CreateCommittedResource(&D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() }, D3D12_HEAP_FLAG_NONE,
                            &D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: bytes, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
                                SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default() }, t, None, &mut r).unwrap();
                        r.unwrap()
                    };
                    let up = desc(D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_HEAP_TYPE_UPLOAD, 1 << 20);
                    let back = desc(D3D12_RESOURCE_STATE_COPY_DEST, D3D12_HEAP_TYPE_READBACK, 16);
                    let mut p = std::ptr::null_mut();
                    up.Map(0, None, Some(&mut p)).unwrap();
                    for i in 0..N as usize {
                        let va = out.GetGPUVirtualAddress() + ((i % 1024) * 4096) as u64;
                        p.cast::<u32>().add(i * 8).cast::<[u32; 5]>().write([va as u32, (va >> 32) as u32, groups, 1, 1]);
                    }
                    up.Unmap(0, None);
                    transition(l, &args, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
                    l.CopyBufferRegion(&args, 0, &up, 0, u64::from(N) * 32);
                    transition(l, &args, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
                    transition(l, &out, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                    let mut q: Option<ID3D12QueryHeap> = None;
                    h.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut q).unwrap();
                    let q = q.unwrap();
                    l.SetComputeRootSignature(&root);
                    l.SetPipelineState(&pso);
                    l.EndQuery(&q, D3D12_QUERY_TYPE_TIMESTAMP, 0);
                    for i in 0..N {
                        l.SetComputeRoot32BitConstant(0, i, 0);
                        l.SetComputeRootUnorderedAccessView(2, out.GetGPUVirtualAddress() + u64::from(i % 1024) * 4096);
                        if way == "fixed" {
                            l.ExecuteIndirect(&plain, 1, &args, u64::from(i) * 32 + 8, None, 0);
                        } else {
                            l.ExecuteIndirect(&routed, 1, &args, u64::from(i) * 32, None, 0);
                        }
                    }
                    uav_barrier_all(l);
                    l.EndQuery(&q, D3D12_QUERY_TYPE_TIMESTAMP, 1);
                    l.ResolveQueryData(&q, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &back, 0);
                    transition(l, &args, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COMMON);
                    transition(l, &out, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON);
                    list.close();
                    let queue: ID3D12CommandQueue = h.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
                    let fence: ID3D12Fence = h.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
                    queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(l).unwrap())]);
                    queue.Signal(&fence, 1).unwrap();
                    let start = std::time::Instant::now();
                    while fence.GetCompletedValue() < 1 { assert!(start.elapsed().as_secs() < 20); std::thread::yield_now(); }
                    h.device.GetDeviceRemovedReason().unwrap();
                    let mut p = std::ptr::null_mut();
                    back.Map(0, None, Some(&mut p)).unwrap();
                    let t = p.cast::<[u64; 2]>().read();
                    eprintln!("groups={groups} {way}: {:.3} us each", (t[1] - t[0]) as f64 * 1e6 / queue.GetTimestampFrequency().unwrap() as f64 / f64::from(N));
                    list.release();
                }
            }
        }
    }

    /// Draws overlapping rectangles in title order through `HostList::mesh_emu_push` and
    /// compares every pixel with a painter's-algorithm image. Run it with and without
    /// `LARP_MESH_EMU_OVERLAP=1`: both must give the same picture.
    #[test]
    fn queued_mesh_draws_keep_title_order_and_state() {
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_R32_UINT, DXGI_SAMPLE_DESC};
        const SIDE: u32 = 128;
        let Some(h) = host() else {
            eprintln!("no host GPU; skipping");
            return;
        };
        let bufs = buffers().expect("mesh_emu buffers");
        let (cs_root, cs_pso) = create_compact_pipeline(&h.device, r#"
cbuffer C : register(b0) { uint4 rect; uint id; uint spin; };
RWByteAddressBuffer o : register(u0);
[numthreads(64, 1, 1)]
void main(uint3 g : SV_GroupID, uint l : SV_GroupIndex) {
    uint h = id + l;
    [loop] for (uint i = 0; i < spin; ++i) h = h * 1664525u + 1013904223u;
    if (l >= 3u) return;
    uint2 a = rect.xy, b = rect.zw;
    uint2 v[6] = { a, uint2(b.x, a.y), uint2(a.x, b.y), uint2(b.x, a.y), b, uint2(a.x, b.y) };
    uint2 p = v[(g.x & 1u) * 3u + l];
    o.Store3((g.x * 3u + l) * 12u, uint3(p, h == 1u ? id + 1u : id));
}
"#, 6).expect("fixture compute pipeline");
        // `LARP_TEST_MESH_SPIN=<compute>,<vertex>,<draws between flushes>`, to time the recording.
        let spin: Vec<u32> = std::env::var("LARP_TEST_MESH_SPIN").unwrap_or_default()
            .split(',').filter_map(|v| v.parse().ok()).collect();
        let (cs_spin, vs_spin) = (spin.first().copied().unwrap_or(2000), spin.get(1).copied().unwrap_or(0));
        let run = spin.get(2).copied().unwrap_or(41).max(1);
        let source = format!("#define SPIN {vs_spin}u\n{}", r#"
ByteAddressBuffer b : register(t0);
struct V { float4 p : SV_Position; nointerpolation uint id : ID; };
V vs(uint i : SV_VertexID) {
    uint3 d = b.Load3(i * 12u);
    uint h = d.x + i;
    [loop] for (uint k = 0; k < SPIN + (d.z >> 31); ++k) h = h * 1664525u + 1013904223u;
    d.x += (SPIN != 0u && h == 0xdeadbeefu) ? 1u : 0u;
    V v; v.p = float4(d.x / 64.0 - 1.0, 1.0 - d.y / 64.0, 0, 1); v.id = d.z; return v;
}
RWByteAddressBuffer w : register(u0);
uint ps(V v) : SV_Target { uint n; w.InterlockedAdd(0, 1u, n); w.InterlockedAdd(4, v.id, n); return v.id; }
"#);
        let compile = |entry, target| unsafe {
            let mut code = None;
            D3DCompile(source.as_ptr().cast(), source.len(), s!("overlap"), None, None, entry, target, 0, 0, &mut code, None).unwrap();
            code.unwrap()
        };
        let (vs, ps) = (compile(s!("vs"), s!("vs_5_1")), compile(s!("ps"), s!("ps_5_1")));
        let stored = [D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV, NumDescriptors: 1, ..Default::default()
        }];
        let param = [D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 { Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: 0, RegisterSpace: 0 } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_VERTEX,
        }, D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
            Anonymous: D3D12_ROOT_PARAMETER_0 { DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE { NumDescriptorRanges: 1, pDescriptorRanges: stored.as_ptr() } },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
        }];
        let mut blob = None;
        let gfx_root: ID3D12RootSignature = unsafe {
            D3D12SerializeRootSignature(
                &D3D12_ROOT_SIGNATURE_DESC { NumParameters: 2, pParameters: param.as_ptr(), ..Default::default() },
                D3D_ROOT_SIGNATURE_VERSION_1_0, &mut blob, None,
            ).unwrap();
            let blob = blob.unwrap();
            h.device.CreateRootSignature(0, std::slice::from_raw_parts(blob.GetBufferPointer().cast(), blob.GetBufferSize())).unwrap()
        };
        let bytecode = |b: &windows::Win32::Graphics::Direct3D::ID3DBlob| unsafe {
            D3D12_SHADER_BYTECODE { pShaderBytecode: b.GetBufferPointer(), BytecodeLength: b.GetBufferSize() }
        };
        let mut desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(gfx_root.clone())),
            VS: bytecode(&vs),
            PS: bytecode(&ps),
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC { FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE, ..Default::default() },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        desc.RTVFormats[0] = DXGI_FORMAT_R32_UINT;
        desc.BlendState.RenderTarget[0].RenderTargetWriteMask = D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8;
        let gfx_pso: ID3D12PipelineState = unsafe { h.device.CreateGraphicsPipelineState(&desc) }.unwrap();
        let _ = std::mem::ManuallyDrop::into_inner(desc.pRootSignature);

        let make = |heap, desc: &D3D12_RESOURCE_DESC, state| unsafe {
            let mut r: Option<ID3D12Resource> = None;
            h.device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: heap, ..Default::default() }, D3D12_HEAP_FLAG_NONE, desc, state, None, &mut r,
            ).unwrap();
            r.unwrap()
        };
        let buffer = |bytes: u64| D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: bytes, Height: 1, DepthOrArraySize: 1, MipLevels: 1,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, ..Default::default()
        };
        let target = make(D3D12_HEAP_TYPE_DEFAULT, &D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: u64::from(SIDE), Height: SIDE, DepthOrArraySize: 1, MipLevels: 1,
            Format: DXGI_FORMAT_R32_UINT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default()
        }, D3D12_RESOURCE_STATE_RENDER_TARGET);
        let args = make(D3D12_HEAP_TYPE_UPLOAD, &buffer(256), D3D12_RESOURCE_STATE_GENERIC_READ);
        let back = make(D3D12_HEAP_TYPE_READBACK, &buffer(u64::from(SIDE * SIDE * 4)), D3D12_RESOURCE_STATE_COPY_DEST);
        let rtv_heap: ID3D12DescriptorHeap = unsafe {
            let mut p = std::ptr::null_mut();
            args.Map(0, None, Some(&mut p)).unwrap();
            p.cast::<[u32; 3]>().write([2, 1, 1]);
            args.Unmap(0, None);
            h.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default()
            }).unwrap()
        };
        let rtv = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() };
        unsafe { h.device.CreateRenderTargetView(&target, None, rtv) };

        let full = windows::Win32::Foundation::RECT { left: 0, top: 0, right: SIDE as i32, bottom: SIDE as i32 };
        let mut want = vec![0u32; (SIDE * SIDE) as usize];
        // What the pixel shaders of all draws store, whatever batch each went out in.
        let mut want_stored = [0u32; 2];
        let sums = make(D3D12_HEAP_TYPE_DEFAULT, &D3D12_RESOURCE_DESC { Flags: D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, ..buffer(256) }, D3D12_RESOURCE_STATE_COMMON);
        let sums_back = make(D3D12_HEAP_TYPE_READBACK, &buffer(256), D3D12_RESOURCE_STATE_COPY_DEST);
        let views: ID3D12DescriptorHeap = unsafe {
            h.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, NumDescriptors: 1, Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, NodeMask: 0,
            }).unwrap()
        };
        let list = h.new_list().unwrap();
        let l = &list.list;
        unsafe {
            h.device.CreateUnorderedAccessView(&sums, None, Some(&D3D12_UNORDERED_ACCESS_VIEW_DESC {
                Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_TYPELESS,
                ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
                Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                    Buffer: D3D12_BUFFER_UAV { NumElements: 64, Flags: D3D12_BUFFER_UAV_FLAG_RAW, ..Default::default() },
                },
            }), views.GetCPUDescriptorHandleForHeapStart());
            l.SetDescriptorHeaps(&[Some(views.clone())]);
        }
        unsafe {
            l.OMSetRenderTargets(1, Some(&rtv), false, None);
            l.ClearRenderTargetView(rtv, &[0.0; 4], None);
            l.RSSetViewports(&[D3D12_VIEWPORT { Width: SIDE as f32, Height: SIDE as f32, MaxDepth: 1.0, ..Default::default() }]);
            l.RSSetScissorRects(&[full]);
        }
        let (stamps, times) = unsafe {
            let mut q: Option<ID3D12QueryHeap> = None;
            h.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 }, &mut q).unwrap();
            (q.unwrap(), make(D3D12_HEAP_TYPE_READBACK, &buffer(16), D3D12_RESOURCE_STATE_COPY_DEST))
        };
        unsafe { l.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0) };
        let mut clip = full;
        let mut seed = 12345u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 8) % n
        };
        for id in 1..=400u32 {
            // Runs of every length around the ring size, each ended by a flush of the title's.
            if next(run) == 0 {
                list.flush_mesh_emu();
            }
            if next(5) == 0 {
                clip = if next(3) == 0 { full } else {
                    let (x, y) = (next(96) as i32, next(96) as i32);
                    windows::Win32::Foundation::RECT { left: x, top: y, right: x + 32, bottom: y + 32 }
                };
                if !list.mesh_emu_defer_om(OmChange::Scissors(vec![clip])) {
                    unsafe { l.RSSetScissorRects(&[clip]) };
                }
            }
            let (x, y) = (next(SIDE - 8), next(SIDE - 8));
            let (x1, y1) = ((x + 8 + next(60)).min(SIDE), (y + 8 + next(60)).min(SIDE));
            for py in y.max(clip.top as u32)..y1.min(clip.bottom as u32) {
                for px in x.max(clip.left as u32)..x1.min(clip.right as u32) {
                    want[(py * SIDE + px) as usize] = id;
                    want_stored = [want_stored[0] + 1, want_stored[1] + id];
                }
            }
            if tour_enabled() && next(23) == 0 {
                TOUR_MODE.store(next(3), Ordering::Relaxed);
            }
            let indirect = next(3) != 0;
            let mut constants = InlineList::new();
            for v in [x, y, x1, y1, id, cs_spin / 2 + next(cs_spin)] {
                constants.push(v);
            }
            let mut views_bound = InlineList::new();
            views_bound.push((1, 2, unsafe { views.GetGPUDescriptorHandleForHeapStart() }.ptr));
            let slot = list.mesh_emu_next_slot(bufs);
            // With a shared buffer, some draws take so much of it that batches end by size.
            let cap = if bufs.shared_bytes != 0 && next(6) == 0 { (bufs.least_room() / 36 / u64::from(1 + next(5))) as u32 } else { 64 };
            list.mesh_emu_push(PendingMeshDraw {
                slot_index: slot.index,
                output_va: 0,
                emu_id: 0,
                direct_groups: if indirect { 0 } else { 2 },
                direct_base: 0,
                args_base: if indirect { unsafe { args.GetGPUVirtualAddress() } } else { 0 },
                args_resource: indirect.then(|| args.clone()),
                args_off: 0,
                cap,
                max_primitives: 1,
                group_bytes: 36,
                cs_pso: cs_pso.clone(),
                pruned_outputs: false,
                cs_root: cs_root.clone(),
                cs_uav_param: 2,
                cs_base_param: None,
                cs_map_param: None,
                cs_binding: ResolvedStage { user_data: Some((0, constants)), views: InlineList::new() },
                gfx_pso: gfx_pso.clone(),
                indexed_pso: None,
                max_vertices: 3,
                indexed_guard: None,
                fused_index_param: None,
                fast: None,
                gfx_root: gfx_root.clone(),
                gfx_srv_param: 0,
                gfx_bindings: GfxBindings::One(ResolvedStage { user_data: None, views: views_bound }),
                pre_om: Vec::new(),
                dred_label: None,
                profile_label: None,
            });
        }
        list.flush_mesh_emu();
        unsafe {
            l.EndQuery(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            l.ResolveQueryData(&stamps, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &times, 0);
        }
        transitions_opt(l, &[Some((&sums, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE))]);
        unsafe { l.CopyBufferRegion(&sums_back, 0, &sums, 0, 256) };
        transitions_opt(l, &[Some((&target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE))]);
        let layout = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R32_UINT, Width: SIDE, Height: SIDE, Depth: 1, RowPitch: SIDE * 4 },
        };
        let mut from = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(target.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        let mut to = D3D12_TEXTURE_COPY_LOCATION {
            pResource: std::mem::ManuallyDrop::new(Some(back.clone())),
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: layout },
        };
        unsafe {
            l.CopyTextureRegion(&to, 0, 0, 0, &from, None);
            std::mem::ManuallyDrop::drop(&mut from.pResource);
            std::mem::ManuallyDrop::drop(&mut to.pResource);
        }
        list.close();
        unsafe {
            let queue: ID3D12CommandQueue = h.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default()
            }).unwrap();
            let fence: ID3D12Fence = h.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(l).unwrap())]);
            queue.Signal(&fence, 1).unwrap();
            let start = std::time::Instant::now();
            while fence.GetCompletedValue() < 1 {
                assert!(start.elapsed().as_secs() < 20, "GPU did not finish");
                std::thread::yield_now();
            }
            h.device.GetDeviceRemovedReason().unwrap();
            assert!(h.log_messages().is_none(), "D3D12 debug error");
            let mut p = std::ptr::null_mut();
            times.Map(0, None, Some(&mut p)).unwrap();
            let ticks = std::slice::from_raw_parts(p.cast::<u64>(), 2).to_vec();
            times.Unmap(0, None);
            let ms = (ticks[1] - ticks[0]) as f64 * 1000.0 / queue.GetTimestampFrequency().unwrap() as f64;
            let mut p = std::ptr::null_mut();
            back.Map(0, None, Some(&mut p)).unwrap();
            let got = std::slice::from_raw_parts(p.cast::<u32>(), (SIDE * SIDE) as usize).to_vec();
            back.Unmap(0, None);
            sums_back.Map(0, None, Some(&mut p)).unwrap();
            let stored = p.cast::<[u32; 2]>().read();
            sums_back.Unmap(0, None);
            assert_eq!(stored, want_stored, "what the pixel shaders stored");
            let wrong = got.iter().zip(&want).filter(|(a, b)| a != b).count();
            eprintln!("overlap={} batch={} steps={} overlapped={} wrong pixels={wrong} gpu_ms={ms:.3}",
                overlap_enabled(), open_batch_limit(), STAT_FLUSHES.load(Ordering::Relaxed), STAT_OVERLAPPED.load(Ordering::Relaxed));
            assert!(want.iter().filter(|v| **v != 0).count() > 8000);
            assert_eq!(wrong, 0);
            assert_eq!(overlap_enabled() || (tour_enabled() && tour_limits().is_none() && !tour_slots() && !tour_join() && !tour_tight() && !tour_stores() && !tour_room()), STAT_OVERLAPPED.load(Ordering::Relaxed) != 0);
        }
        list.release();
    }

    #[test]
    fn warp_prep_binding_replay() {
        use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory4};
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        use windows::core::Interface;
        unsafe {
            let mut debug: Option<ID3D12Debug> = None;
            if D3D12GetDebugInterface(&mut debug).is_ok() {
                if let Some(debug) = debug { debug.EnableDebugLayer(); }
            }
            let adapter: IDXGIAdapter = CreateDXGIFactory1::<IDXGIFactory4>().unwrap().EnumWarpAdapter().unwrap();
            let mut device: Option<ID3D12Device> = None;
            D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut device).unwrap();
            let device = device.unwrap();
            let (root, pso) = create_prep_fast_pipeline(&device).expect("prep fast");
            let alloc: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default()
            }).unwrap();
            let make = |heap_type, state, flags| {
                let heap = D3D12_HEAP_PROPERTIES { Type: heap_type, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default() };
                let desc = D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: 4096, Height: 1,
                    DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: flags, ..Default::default()
                };
                let mut resource: Option<ID3D12Resource> = None;
                device.CreateCommittedResource(&heap, D3D12_HEAP_FLAG_NONE, &desc, state, None, &mut resource).unwrap();
                resource.unwrap()
            };
            let sources = [3u32, 11].map(|groups| {
                let upload = make(D3D12_HEAP_TYPE_UPLOAD, D3D12_RESOURCE_STATE_GENERIC_READ, D3D12_RESOURCE_FLAG_NONE);
                let mut ptr = std::ptr::null_mut();
                upload.Map(0, None, Some(&mut ptr)).unwrap();
                std::ptr::copy_nonoverlapping([groups, groups + 5].as_ptr(), ptr.cast::<u32>(), 2);
                upload.Unmap(0, None);
                upload
            });
            let card = make(D3D12_HEAP_TYPE_DEFAULT, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS);
            let back = make(D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_FLAG_NONE);
            let (clip_table, clip_va, clip_ptr) = create_clip_table(&device).expect("clip table");
            let mut cache = PrepBindings::<5>::new();
            let mut skipped = 0;
            let mut expected = Vec::new();
            for i in 0..32usize {
                if i % 8 == 0 {
                    list.SetComputeRootSignature(&root);
                    list.SetPipelineState(&pso);
                    list.SetComputeRootUnorderedAccessView(3, clip_va);
                    cache.reset();
                }
                let source = (i / 4) % 2;
                let offset = (i / 2) % 2;
                let cap = if i < 16 { 8 } else { 4 };
                let constants = [cap, 16, offset as u32 * 4, 0, cap];
                skipped += bind_prep(&list, &mut cache, constants, 5, sources[source].GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(2, card.GetGPUVirtualAddress() + (i * 64) as u64);
                list.Dispatch(1, 1, 1);
                let groups = ([3u32, 11][source] + offset as u32 * 5).min(cap);
                expected.push(groups);
            }
            assert_eq!(skipped, 40);
            // A draw spread over chunks: every group once, empty chunks draw nothing.
            for (chunk, groups) in [4u32, 4, 3, 0].into_iter().enumerate() {
                let count = if chunk == 0 { COUNT_CHUNKS } else { 0 };
                let constants = [4, 16, 0, chunk as u32 * 4, 20 | count];
                bind_prep(&list, &mut cache, constants, 5, sources[1].GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(2, card.GetGPUVirtualAddress() + ((32 + chunk) * 64) as u64);
                list.Dispatch(1, 1, 1);
                expected.push(groups);
            }
            // A draw that fits is reported only when it was asked for or nearly fills its share.
            for (at, constants) in [(36, [64, 16, 0, 0, 21]), (37, [64, 16, 0, 0, 22 | MEASURE]), (38, [12, 16, 0, 0, 23])] {
                bind_prep(&list, &mut cache, constants, 5, sources[1].GetGPUVirtualAddress());
                list.SetComputeRootUnorderedAccessView(2, card.GetGPUVirtualAddress() + (at * 64) as u64);
                list.Dispatch(1, 1, 1);
                expected.push(11);
            }
            transition(&list, &card, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
            list.CopyBufferRegion(&back, 0, &card, 0, 39 * 64);
            list.Close().unwrap();
            let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            let cmd: ID3D12CommandList = list.cast().unwrap();
            queue.ExecuteCommandLists(&[Some(cmd)]);
            queue.Signal(&fence, 1).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while fence.GetCompletedValue() < 1 {
                device.GetDeviceRemovedReason().unwrap();
                assert!(std::time::Instant::now() < deadline);
                std::thread::yield_now();
            }
            device.GetDeviceRemovedReason().unwrap();
            let mut ptr = std::ptr::null_mut();
            back.Map(0, None, Some(&mut ptr)).unwrap();
            let words = std::slice::from_raw_parts(ptr.cast::<u32>(), 39 * 16);
            for (i, &groups) in expected.iter().enumerate() {
                let row = &words[i * 16..(i + 1) * 16];
                assert_eq!(&row[..3], &[groups, 1, 1]);
                assert_eq!(&row[4..8], &[groups * 48, 1, 0, 0]);
                assert_eq!(row[8], 0);
            }
            back.Unmap(0, None);
            let clipped = |i: usize| (*clip_ptr.add(i)).load(Ordering::Relaxed);
            assert!(matches!(clipped(8), 11 | 16) && matches!(clipped(4), 8 | 11 | 16));
            assert_eq!((clipped(20), clipped(21), clipped(0)), (11, 0, 0));
            assert_eq!((clipped(22), clipped(23)), (11, 11));
            let needed: Vec<u32> = (0..CHUNK_BUCKETS).map(|i| clipped(CLIP_PIPELINES + i)).collect();
            assert!(needed.iter().enumerate().all(|(i, &n)| n == u32::from(i == 3)), "11 groups need 3 slots of 4: {needed:?}");
            drop(clip_table);
            if let Ok(info) = device.cast::<ID3D12InfoQueue>() {
                for i in 0..info.GetNumStoredMessages() {
                    let mut size = 0;
                    if info.GetMessage(i, None, &mut size).is_err() || size == 0 { continue; }
                    let mut storage = vec![0u64; size.div_ceil(8)];
                    let message = storage.as_mut_ptr().cast::<D3D12_MESSAGE>();
                    info.GetMessage(i, Some(message), &mut size).unwrap();
                    let message = &*message;
                    let body = std::slice::from_raw_parts(message.pDescription, message.DescriptionByteLength);
                    assert!(message.Severity.0 > D3D12_MESSAGE_SEVERITY_ERROR.0, "{}", String::from_utf8_lossy(body));
                }
            }
        }
    }

    #[test]
    fn dedup_args_barrier_is_opt_in() {
        assert!(!dedup_args_barrier_enabled_for(None));
        assert!(!dedup_args_barrier_enabled_for(Some("")));
        assert!(!dedup_args_barrier_enabled_for(Some("0")));
        assert!(!dedup_args_barrier_enabled_for(Some("true")));
        assert!(dedup_args_barrier_enabled_for(Some("1")));
    }

    #[test]
    fn clean_args_barriers_dedup_invalidates_and_bounds() {
        let mut clean = CleanArgsBarriers::default();

        // Batch 1: buffer A needs a barrier and is recorded clean.
        let mut batch = [Some(0x1000usize), None, None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut batch, 1, |p| p), 1);
        assert_eq!(batch[0], Some(0x1000));

        // Batch 2 (same uninterrupted pass): buffer A is already clean -> skipped.
        let mut batch = [Some(0x1000usize), None, None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut batch, 1, |p| p), 0);
        assert_eq!(batch[0], None);

        // Batch 3: A + B -> only B needs a barrier.
        let mut batch = [Some(0x1000usize), Some(0x2000), None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut batch, 2, |p| p), 1);
        assert_eq!(batch[0], Some(0x2000));
        assert_eq!(batch[1], None);

        // Batch 4: B + A -> both clean -> skipped.
        let mut batch = [Some(0x2000usize), Some(0x1000), None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut batch, 2, |p| p), 0);

        // External flush / list reset invalidates the clean set.
        clean.clear();
        let mut batch = [Some(0x1000usize), None, None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut batch, 1, |p| p), 1);
        assert_eq!(batch[0], Some(0x1000));

        // Fill all 8 slots, then verify a 9th distinct buffer stays conservative (never skipped).
        clean.clear();
        let mut full = [
            Some(1usize), Some(2), Some(3), Some(4),
            Some(5), Some(6), Some(7), Some(8),
        ];
        assert_eq!(clean.filter_and_record(&mut full, 8, |p| p), 8);
        let mut ninth = [Some(9usize), None, None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut ninth, 1, |p| p), 1);
        let mut ninth_again = [Some(9usize), None, None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut ninth_again, 1, |p| p), 1);
        // Existing tracked buffers 1..8 remain clean.
        let mut first_again = [Some(1usize), Some(8), None, None, None, None, None, None];
        assert_eq!(clean.filter_and_record(&mut first_again, 2, |p| p), 0);
    }

    #[test]
    fn per_list_slot_cursor_fills_ring_without_self_collision() {
        for ring in [8usize, 16, 32, 64, 128] {
            let list_a = AtomicUsize::new(4);
            let list_b = AtomicUsize::new(8);
            let mut mask_a = 0u128;
            for step in 0..ring {
                // Concurrent worker B advancing its own cursor must never affect A.
                let _ = next_slot_index(&list_b, ring);
                let _ = next_slot_index(&list_b, ring);
                let slot = next_slot_index(&list_a, ring);
                let bit = 1u128 << slot;
                assert_eq!(mask_a & bit, 0, "unexpected collision at step {step} for ring={ring}");
                mask_a |= bit;
            }
            let expected_mask = if ring == 128 { u128::MAX } else { (1u128 << ring) - 1 };
            assert_eq!(mask_a, expected_mask);
            // Next draw wraps cleanly to the list's starting slot.
            assert_eq!(next_slot_index(&list_a, ring), 4 % ring);
        }
    }

    #[test]
    fn mesh_root_binding_comparison_requires_exact_match() {
        let mut a = ResolvedStage { user_data: Some((0, InlineList::with_zeros(2))), views: InlineList::new() };
        a.views.push((1, 0, 256));
        let mut b = a.clone();
        assert!(same_stage_bindings(&a, &b));
        b.views.as_mut_slice()[0].1 = 1;
        assert!(!same_stage_bindings(&a, &b));
        b = a.clone();
        b.user_data.as_mut().unwrap().1.as_mut_slice()[0] = 1;
        assert!(!same_stage_bindings(&a, &b));
        b = a.clone();
        b.user_data.as_mut().unwrap().0 = 2;
        assert!(!same_stage_bindings(&a, &b));
        assert!(same_gfx_bindings(&GfxBindings::One(a.clone()), &GfxBindings::One(a)));
        assert!(!same_gfx_bindings(&GfxBindings::Zero, &GfxBindings::One(b)));
    }

    #[test]
    fn delta_view_bindings_match_exact_replay() {
        let mut state = [(0u8, 0u64); 8];
        let mut full = state;
        let mut previous: Option<Vec<(u32, u8, u64)>> = None;
        let mut calls = [0usize; 2];
        for draw in 0..128 {
            let views: Vec<_> = (0..8).map(|i| (i, (i % 3) as u8, if i == 1 { draw * 256 } else { i as u64 * 256 })).collect();
            if draw % 32 == 0 {
                previous = None;
                state.fill((0, 0));
                full.fill((0, 0));
            }
            if previous.as_deref() != Some(views.as_slice()) {
                for &(p, kind, va) in &views {
                    full[p as usize] = (kind, va);
                    calls[0] += 1;
                }
            }
            for (i, v @ &(p, kind, va)) in views.iter().enumerate() {
                if changed_view(previous.as_deref(), i, v) {
                    state[p as usize] = (kind, va);
                    calls[1] += 1;
                }
            }
            assert_eq!(state, full);
            previous = Some(views);
        }
        assert_eq!(calls, [1024, 156]);
        assert!(changed_view(Some(&[(1, 0, 256)]), 0, &(1, 1, 256)));
        assert!(changed_view(Some(&[(1, 0, 256)]), 0, &(2, 0, 256)));
        assert!(changed_view(Some(&[]), 0, &(1, 0, 256)));
    }

    #[test]
    fn mesh_indirect_count_and_compact_capacity_are_bounded() {
        assert_eq!(safe_indirect_count(3, 4, 1, 0), 0);
        assert_eq!(safe_indirect_count(4, 16, 1, 12), 1);
        assert_eq!(safe_indirect_count(19, 16, 2, 0), 1);
        assert_eq!(safe_indirect_count(20, 16, 2, 0), 2);
        assert_eq!(safe_indirect_count(u64::MAX, 4, u32::MAX, 0), 4096);
        assert_eq!(safe_indirect_count(u64::MAX, 0xffff_fffc, 9, 12), 1);
        assert_eq!(safe_indirect_count(u64::MAX, 0xffff_fffc, 9, 0), 2);
        assert_eq!(safe_indirect_count(64, 0, 1, 0), 0);
        assert_eq!(safe_indirect_count(64, 6, 1, 0), 0);
        assert!(!compact_fits(43, 1, 1));
        assert!(compact_fits(44, 1, 1));
        assert!(!compact_fits(2 << 20, 4096, 256));
        assert!(compact_fits(2 << 20, 256, 256));
    }

    #[test]
    fn uma_scratch_respects_local_budget() {
        let reserved = 128 << 20;
        assert_eq!(scratch_budget(reserved, 16 << 30, false), reserved);
        assert_eq!(scratch_budget(reserved, 0, true), reserved);
        assert_eq!(scratch_budget(reserved, 512 << 20, true), 512 << 20);
        let budget = scratch_budget(reserved, 16 << 30, true);
        assert!(mesh_pool_allowed(32 << 20, 8 << 20, 8, budget));
        assert!(!mesh_pool_allowed(32 << 20, 8 << 20, 16, budget));
    }

    #[test]
    fn rx_ring_is_optional_and_preserves_output_size() {
        for request in [None, Some(""), Some("0"), Some("4"), Some("24")] {
            assert_eq!(rx_ring_cap(32, true, request), 32);
        }
        // The larger ring is for any card and keeps the pool's size with 2 MiB slots.
        assert_eq!(rx_ring_cap(32, true, Some("64")), RING_USUAL);
        assert_eq!(rx_ring_cap(32, false, Some("64")), RING_USUAL);
        assert!(mesh_pool_bytes(2 << 20, 64 << 10, RING_USUAL) <= 140 << 20);
        for (request, count, mib) in [("8", 8, 65), ("16", 16, 131)] {
            assert_eq!(rx_ring_cap(32, false, Some(request)), 32);
            assert_eq!(rx_ring_cap(8, true, Some(request)), 8);
            let preferred = rx_ring_cap(32, true, Some(request));
            assert_eq!(mesh_ring_candidates(preferred).next(), Some(count));
            assert_eq!(mesh_pool_bytes(8 << 20, 64 << 10, count) >> 20, mib);
        }
    }

    #[test]
    fn mesh_pool_scales_slots_not_geometry_capacity() {
        assert_eq!(mesh_ring_size(mesh_memory_limit(8 << 30, 6810 << 20)), 32);
        assert_eq!(mesh_ring_size(mesh_memory_limit(16 << 30, 14 << 30)), 64);
        assert_eq!(mesh_ring_size(0), 64);
        assert_eq!(mesh_ring_candidates(64).collect::<Vec<_>>(), [64, 32, 16, 8]);
        assert_eq!(mesh_ring_candidates(32).collect::<Vec<_>>(), [32, 16, 8]);
        assert!(mesh_pool_allowed(8 << 20, 64 << 10, 8, 512 << 20));
        assert!(!mesh_pool_allowed(8 << 20, 64 << 10, 32, 512 << 20));
        assert_eq!(mesh_memory_limit(0, 6 << 30), 6 << 30);
        assert_eq!(mesh_memory_limit(8 << 30, 0), 8 << 30);
        assert!(mesh_pool_allowed(8 << 20, 64 << 10, 32, 6 << 30));
        assert!(!mesh_pool_allowed(128 << 20, 2 << 20, 32, 8 << 30));
        assert_eq!(mesh_pool_bytes(8 << 20, 64 << 10, 32), 262 << 20);
        assert_eq!(mesh_pool_bytes(8 << 20, 64 << 10, 64), 524 << 20);
        assert!(!mesh_pool_allowed(128 << 20, 64 << 10, 32, 0));
    }

    #[test]
    fn gcn_fast_profile_preserves_low_memory_and_non_gcn_defaults() {
        assert!(gcn_fast_default(true, true, 8 << 30));
        assert!(gcn_fast_default(true, true, 16 << 30));
        assert!(!gcn_fast_default(true, true, 4 << 30));
        assert!(!gcn_fast_default(true, true, 0));
        assert!(!gcn_fast_default(true, false, 16 << 30));
        assert!(!gcn_fast_default(false, true, 16 << 30));
        assert!(!fast_enabled_for(Some("0"), false, false, true));
        assert!(!fast_enabled_for(None, true, false, true));
        assert!(!fast_enabled_for(None, false, true, true));
        assert!(fast_enabled_for(Some("1"), false, false, false));
    }

    #[test]
    fn mesh_switch_matrix() {
        for batch in [false, true] {
            for compact in [false, true] {
                assert_eq!(queue_enabled_for(batch, compact), batch || compact);
            }
        }
        for value in [None, Some("0"), Some("1"), Some("2"), Some("invalid")] {
            assert_eq!(batch_enabled_for(value), value != Some("0"));
            assert_eq!(compact_enabled_for(value), value == Some("1"));
            assert_eq!(root_delta_enabled_for(value), value == Some("1"));
            for wine in [false, true] {
                for clear in [false, true] {
                    for auto in [false, true] {
                        assert_eq!(fast_enabled_for(value, wine, clear, auto),
                            !wine && !clear && (value == Some("1") || (value.is_none() && auto)));
                    }
                }
                for batch in [false, true] {
                    for compact in [false, true] {
                        for clear in [false, true] {
                            assert_eq!(fused_index_enabled_for(value, batch, wine, clear), value == Some("2") && batch && !wine && !clear);
                        }
                        assert_eq!(indexed_unpack_enabled_for(value, batch, compact, wine),
                            matches!(value, Some("1" | "2")) && (batch || compact) && !wine);
                    }
                }
            }
        }
        for (value, expected) in [(None, RING), (Some("0"), RING), (Some("1"), 1), (Some("16"), 16), (Some("64"), 64), (Some("128"), 128), (Some("129"), RING)] {
            assert_eq!(batch_limit_for(value), expected);
        }
        for (value, expected) in [(None, None), (Some("1"), None), (Some("2"), Some(2 << 20)), (Some("4"), Some(4 << 20)), (Some("8"), Some(8 << 20)), (Some("1024"), Some(1024 << 20)), (Some("1025"), None)] {
            assert_eq!(mesh_output_size_for(value), expected);
        }
    }

    #[test]
    fn fast_indirect_never_reduces_original_group_capacity() {
        assert_eq!(fast_index_capacity(65536, 0, 4096), 0);
        assert_eq!(fast_index_capacity(65536, 64, 128), 85);
        assert_eq!(fast_index_capacity(2 << 20, 64, 128), 128);
        assert_eq!(fast_index_capacity(128 * 12, 1, 128), 128);
        assert_eq!(fast_index_capacity(128 * 12 - 1, 1, 128), 127);
    }

    #[test]
    fn indirect_fast_cap_preserves_coverage() {
        assert_eq!(indirect_fast_cap(128, 127), None);
        assert_eq!(indirect_fast_cap(128, 128), Some(128));
        assert_eq!(indirect_fast_cap(128, 512), Some(512));
        assert_eq!(indirect_fast_cap(0, 512), None);
        assert_eq!(indirect_fast_cap(128, 0), None);
    }

    #[test]
    fn clipped_pipelines_get_enough_chunks() {
        assert_eq!(clip_chunks(0, 897), 1);
        assert_eq!(clip_chunks(897, 897), 1);
        assert_eq!(clip_chunks(898, 897), 2);
        assert_eq!(clip_chunks(10, 0), 1);
        for cap in [200u32, 512, 897, 2048, 4096] {
            for groups in [cap + 1, 2736, cap * 3, cap * 8] {
                let chunks = clip_chunks(groups, cap);
                assert!(chunks <= MAX_CLIP_CHUNKS && chunks * cap >= groups, "{groups} {cap}");
            }
        }
        assert_eq!(clip_chunks(65535, 100), MAX_CLIP_CHUNKS);
    }

    #[test]
    fn mesh_group_cap_never_exceeds_allocation() {
        assert_eq!(bounded_group_cap(4096, 0, 4096), 0);
        assert_eq!(bounded_group_cap(4096, 4097, 4096), 0);
        assert_eq!(bounded_group_cap(4096, 1024, 4096), 4);
        assert_eq!(bounded_group_cap(4096, 1, 2), 2);
        assert_eq!(bounded_group_cap(u64::MAX, 1, u32::MAX), MAX_GROUP_CAP);
    }

    /// End-to-end V100 GPU test with `LARP_D3D12_DEBUG=1`:
    /// 1. Allocates 32-slot mesh_emu ring + PREP_FAST / PREP / dummy_srv / command signatures.
    /// 2. Compiles `unpack_vertex_shader` + creates D3D12 Graphics PSO with `t0, space 3`.
    /// 3. Runs 128 mixed `single_fast` + `!single_fast` + 3-phase batched draws on ONE
    ///    command list (wrapping `RING = 32` 4x over), closes cleanly, executes on V100,
    ///    and verifies 0 D3D12 debug errors.
    /// A corner whose position is not finite leaves nothing of its triangle on the card
    /// (`store_vs_outputs`), as when the whole triangle was dropped.
    #[test]
    fn a_bad_corner_takes_its_whole_triangle_along() {
        use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST;
        use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_D32_FLOAT, DXGI_SAMPLE_DESC};
        let Some(h) = host() else { return };
        let vs = crate::host::compile(r#"
cbuffer C : register(b0) { uint bad; uint old; };
float4 main(uint v : SV_VertexID, out float clip : SV_ClipDistance) : SV_Position {
    static const float4 good[6] = {
        float4(-0.9, -0.9, 0.5, 1), float4(0.9, -0.9, 0.5, 1), float4(0, 0.9, 0.5, 1),
        float4(-900, -40, 0.1, 30), float4(700, -10, 0.1, 900), float4(3, 5, 0.1, -2) };
    bool lost = bad >> v % 3 & 1;
    clip = lost && !old ? -1e30 : 1;
    if (lost) return float4(-2, -2, -2, 1);
    return good[v];
}"#, windows::core::s!("main"), windows::core::s!("vs_5_1")).expect("shader");
        let params = [D3D12_ROOT_PARAMETER1 {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
            Anonymous: D3D12_ROOT_PARAMETER1_0 {
                Constants: D3D12_ROOT_CONSTANTS { ShaderRegister: 0, RegisterSpace: 0, Num32BitValues: 2 },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        }];
        let (root, _) = crate::pipeline::host::root_signature(&h.device, &params, &[], D3D12_ROOT_SIGNATURE_FLAG_NONE).unwrap();
        let pso = |clip: bool| -> ID3D12PipelineState {
            let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
                pRootSignature: unsafe { std::mem::transmute_copy(&root) },
                VS: D3D12_SHADER_BYTECODE { pShaderBytecode: vs.as_ptr().cast(), BytecodeLength: vs.len() },
                SampleMask: u32::MAX,
                RasterizerState: D3D12_RASTERIZER_DESC {
                    FillMode: D3D12_FILL_MODE_SOLID, CullMode: D3D12_CULL_MODE_NONE,
                    DepthClipEnable: clip.into(), ..Default::default()
                },
                DepthStencilState: D3D12_DEPTH_STENCIL_DESC {
                    DepthEnable: true.into(), DepthWriteMask: D3D12_DEPTH_WRITE_MASK_ALL,
                    DepthFunc: D3D12_COMPARISON_FUNC_ALWAYS, ..Default::default()
                },
                PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
                DSVFormat: DXGI_FORMAT_D32_FLOAT,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                ..Default::default()
            };
            unsafe { h.device.CreateGraphicsPipelineState(&desc) }.unwrap()
        };
        let psos = [pso(true), pso(false)];
        let mut depth: Option<ID3D12Resource> = None;
        unsafe {
            h.device.CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                &D3D12_RESOURCE_DESC {
                    Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: 1920, Height: 1080, DepthOrArraySize: 1,
                    MipLevels: 1, Format: DXGI_FORMAT_D32_FLOAT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, ..Default::default()
                },
                D3D12_RESOURCE_STATE_DEPTH_WRITE, None, &mut depth,
            ).unwrap();
        }
        let depth = depth.unwrap();
        // way, base vertex, bad corners, old form
        let cases: Vec<[u32; 4]> = (0..2u32).flat_map(|w| [0u32, 3].into_iter().flat_map(move |b| (0..8u32).flat_map(move |m| [[w, b, m, 0], [w, b, m, 1]]))).collect();
        let bytes = cases.len() as u64 * 8;
        let readback = h.read_back_buffer(crate::hostmem::Pool::ReadBack, bytes).expect("readback");
        let counts: Vec<u64> = unsafe {
            let heap: ID3D12DescriptorHeap = h.device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV, NumDescriptors: 1, ..Default::default() }).unwrap();
            let dsv = heap.GetCPUDescriptorHandleForHeapStart();
            h.device.CreateDepthStencilView(&depth, None, dsv);
            let mut queries: Option<ID3D12QueryHeap> = None;
            h.device.CreateQueryHeap(&D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_OCCLUSION, Count: cases.len() as u32, NodeMask: 0 }, &mut queries).unwrap();
            let queries = queries.unwrap();
            let alloc: ID3D12CommandAllocator = h.device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT).unwrap();
            let list: ID3D12GraphicsCommandList = h.device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None).unwrap();
            list.SetGraphicsRootSignature(&root);
            list.OMSetRenderTargets(0, None, false, Some(&dsv));
            list.RSSetViewports(&[D3D12_VIEWPORT { Width: 1920.0, Height: 1080.0, MaxDepth: 1.0, ..Default::default() }]);
            list.RSSetScissorRects(&[windows::Win32::Foundation::RECT { right: 1920, bottom: 1080, ..Default::default() }]);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            for (i, &[way, base, bad, old]) in cases.iter().enumerate() {
                list.SetPipelineState(&psos[way as usize]);
                list.SetGraphicsRoot32BitConstants(0, 2, [bad, old].as_ptr().cast(), 0);
                list.BeginQuery(&queries, D3D12_QUERY_TYPE_OCCLUSION, i as u32);
                // The vertex id does not hold the start vertex: the second triangle is drawn after the first.
                if base == 0 { list.DrawInstanced(3, 1, 0, 0) } else { list.DrawInstanced(6, 1, 0, 0) }
                list.EndQuery(&queries, D3D12_QUERY_TYPE_OCCLUSION, i as u32);
            }
            list.ResolveQueryData(&queries, D3D12_QUERY_TYPE_OCCLUSION, 0, cases.len() as u32, &readback, 0);
            list.Close().unwrap();
            let queue: ID3D12CommandQueue = h.device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                Type: D3D12_COMMAND_LIST_TYPE_DIRECT, ..Default::default() }).unwrap();
            let fence: ID3D12Fence = h.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap();
            queue.ExecuteCommandLists(&[Some(windows::core::Interface::cast(&list).unwrap())]);
            queue.Signal(&fence, 1).unwrap();
            let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while fence.GetCompletedValue() < 1 && std::time::Instant::now() < end { std::thread::yield_now(); }
            assert!(fence.GetCompletedValue() == 1, "device lost or stuck");
            let mut p = std::ptr::null_mut();
            readback.Map(0, None, Some(&mut p)).unwrap();
            std::slice::from_raw_parts(p.cast::<u64>(), cases.len()).to_vec()
        };
        for (c, n) in cases.iter().zip(&counts) {
            eprintln!("depth_clip={} triangles={} bad={:03b} old={} pixels={n}", c[0] == 0, 1 + c[1] / 3, c[2], c[3]);
        }
        for (c, n) in cases.iter().zip(&counts) {
            if c[2] == 0 { assert!(*n > 1000, "{c:?}: {n}"); }
            else if c[3] == 0 { assert_eq!(*n, 0, "{c:?}"); }
        }
    }

    #[test]
    fn v100_mesh_emu_full_e2e_test() {
        let Some(h) = host() else {
            eprintln!("no host GPU; skipping");
            return;
        };
        let bufs = buffers().expect("mesh_emu buffers");
        assert!((8..=RING).contains(&bufs.slot_count()));

        let emu = larp_shader::emit::MeshEmu {
            threads: 128,
            max_vertices: 64,
            max_primitives: 64,
            vertex_dwords: 4,
            prim_dwords: 0,
            reads_group_id: false,
            vertex_outputs: vec![larp_shader::emit::MeshOutput {
                name: "SV_Position".into(),
                index: 0,
                kind: 3,
                comp: 9,
                interp: 4,
                row: Some(0),
                col: 0,
                cols: 4,
                dword_offset: 0,
            }],
            prim_outputs: vec![],
        };
        let indexed = indexed_unpack_enabled();
        let guard = indexed && larp_shader::emit::mesh_position_guard_enabled();
        let inline_indices = fused_index_enabled() && !guard;
        let inline_pipeline = inline_indices.then(|| create_compact_pipeline(&h.device, r#"
RWByteAddressBuffer target : register(u0);
[numthreads(64, 1, 1)]
void main(uint3 group : SV_GroupID, uint3 lane : SV_GroupThreadID) {
    uint p = lane.x;
    uint v = group.x * 64u + 1u;
    uint3 indices = (p == 0u || p == 2u || p == 63u) ? uint3(v, v+1u, v+2u) : uint3(0u,0u,0u);
    target.Store3((group.x * 64u + p) * 12u, indices);
}
"#, 1).expect("inline index fixture PSO"));
        let unpack_vs = if indexed {
            larp_shader::emit::unpack_vertex_shader_indexed(&emu, None).expect("indexed unpack_vs")
        } else {
            larp_shader::emit::unpack_vertex_shader(&emu, None).expect("unpack_vs")
        };
        let gfx_param = [D3D12_ROOT_PARAMETER {
            ParameterType: D3D12_ROOT_PARAMETER_TYPE_SRV,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR {
                    ShaderRegister: 0,
                    RegisterSpace: larp_shader::emit::MESH_EMU_SPACE,
                },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_VERTEX,
        }];
        let mut sig_blob = None;
        unsafe {
            D3D12SerializeRootSignature(
                &D3D12_ROOT_SIGNATURE_DESC {
                    NumParameters: 1,
                    pParameters: gfx_param.as_ptr(),
                    Flags: D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT,
                    ..Default::default()
                },
                D3D_ROOT_SIGNATURE_VERSION_1_0,
                &mut sig_blob,
                None,
            )
            .unwrap();
        }
        let sig_blob = sig_blob.unwrap();
        let gfx_root: ID3D12RootSignature = unsafe {
            h.device
                .CreateRootSignature(
                    0,
                    std::slice::from_raw_parts(
                        sig_blob.GetBufferPointer().cast::<u8>(),
                        sig_blob.GetBufferSize(),
                    ),
                )
                .unwrap()
        };
        let pso_desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: std::mem::ManuallyDrop::new(Some(gfx_root.clone())),
            VS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: unpack_vs.as_ptr().cast(),
                BytecodeLength: unpack_vs.len(),
            },
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            DSVFormat: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_D32_FLOAT,
            SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..Default::default()
        };
        let gfx_pso: ID3D12PipelineState =
            unsafe { h.device.CreateGraphicsPipelineState(&pso_desc) }.unwrap();
        let _ = std::mem::ManuallyDrop::into_inner(pso_desc.pRootSignature);

        let mut dsv_tex: Option<ID3D12Resource> = None;
        unsafe {
            h.device
                .CreateCommittedResource(
                    &D3D12_HEAP_PROPERTIES {
                        Type: D3D12_HEAP_TYPE_DEFAULT,
                        ..Default::default()
                    },
                    D3D12_HEAP_FLAG_NONE,
                    &D3D12_RESOURCE_DESC {
                        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
                        Width: 640,
                        Height: 360,
                        DepthOrArraySize: 1,
                        MipLevels: 1,
                        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_D32_FLOAT,
                        SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Flags: D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
                        ..Default::default()
                    },
                    D3D12_RESOURCE_STATE_DEPTH_WRITE,
                    None,
                    &mut dsv_tex,
                )
                .unwrap();
        }
        let dsv_tex = dsv_tex.unwrap();
        let dsv_heap: ID3D12DescriptorHeap = unsafe {
            h.device
                .CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_DSV,
                    NumDescriptors: 1,
                    ..Default::default()
                })
                .unwrap()
        };
        let dsv_cpu = unsafe { dsv_heap.GetCPUDescriptorHandleForHeapStart() };
        unsafe { h.device.CreateDepthStencilView(&dsv_tex, None, dsv_cpu) };

        use crate::hostmem::Pool;
        let (args, args_data) = h.upload_buffer(Pool::Upload, 12).expect("args");
        let args_va = unsafe { args.GetGPUVirtualAddress() };
        unsafe {
            std::ptr::copy_nonoverlapping([2u32, 3, 0].as_ptr().cast::<u8>(), args_data, 12);
        }
        let group_bytes = emu.group_bytes();
        let mut words = vec![0u32; (5 * group_bytes / 4) as usize];
        for group in words.chunks_exact_mut((group_bytes / 4) as usize) {
            group[..64].fill(0x8000_0000);
            group[0] = 1 << 10 | 2 << 20;
            group[63] = group[0];
            if indexed {
                group[1] = 64 | (1 << 10) | (2 << 20);
                group[2] = group[0] | (1 << 9) | (1 << 19) | (1 << 29);
                if guard {
                    group[3] = 3 | (1 << 10) | (2 << 20);
                    group[4] = 4 | (1 << 10) | (2 << 20);
                    group[64 + 3 * 4] = f32::NAN.to_bits();
                    group[64 + 4 * 4 + 3] = f32::INFINITY.to_bits();
                }
            }
            for (i, pos) in [[-0.5f32, -0.5, 0.5, 1.0], [0.5, -0.5, 0.5, 1.0], [0.0, 0.5, 0.5, 1.0]].iter().enumerate() {
                for (j, value) in pos.iter().enumerate() {
                    group[64 + i * 4 + j] = value.to_bits();
                }
            }
        }
        let output_bytes = words.len() as u64 * 4;
        let (output, output_data) = h.upload_buffer(Pool::Upload, output_bytes).expect("output");
        unsafe {
            std::ptr::copy_nonoverlapping(words.as_ptr().cast::<u8>(), output_data, output_bytes as usize);
        }
        let compact = compact_enabled() || indexed;
        let test_prep = if indexed && bufs.prep_compact.is_none() {
            create_prep_compact_pipeline(&h.device)
        } else {
            None
        };
        let read_stride = if indexed { COMPACT_IB_OFFSET + 5 * 64 * 3 * 4 }
            else if compact { COMPACT_IB_OFFSET + 5 * 2 * 3 * 4 } else { 56 };
        let readback = h.read_back_buffer(Pool::ReadBack, 128 * read_stride).expect("readback");

        let alloc: ID3D12CommandAllocator = unsafe {
            h.device
                .CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_DIRECT)
                .unwrap()
        };
        let list: ID3D12GraphicsCommandList = unsafe {
            h.device
                .CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_DIRECT, &alloc, None)
                .unwrap()
        };
        let vp = D3D12_VIEWPORT {
            Width: 640.0,
            Height: 360.0,
            MaxDepth: 1.0,
            ..Default::default()
        };
        let sc = windows::Win32::Foundation::RECT {
            right: 640,
            bottom: 360,
            ..Default::default()
        };
        unsafe {
            list.RSSetViewports(&[vp]);
            list.RSSetScissorRects(&[sc]);
            list.OMSetRenderTargets(0, None, false, Some(&dsv_cpu));
        }

        let mut timestamp_heap: Option<ID3D12QueryHeap> = None;
        unsafe {
            h.device.CreateQueryHeap(
                &D3D12_QUERY_HEAP_DESC { Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP, Count: 2, NodeMask: 0 },
                &mut timestamp_heap,
            ).expect("mesh E2E timestamp heap");
        }
        let timestamp_heap = timestamp_heap.unwrap();
        let timestamps = h.read_back_buffer(Pool::ReadBack, 16).expect("mesh E2E timestamp readback");
        unsafe { list.EndQuery(&timestamp_heap, D3D12_QUERY_TYPE_TIMESTAMP, 0); }
        for i in 0..128u32 {
            let slot = bufs.slot(i as usize % bufs.slot_count());
            let direct = i % 4 == 0;
            let counted_window = !compact && i % 16 == 0;
            let counted_zero = !compact && i % 16 == 8;
            let groups = if counted_window { 1 } else if counted_zero { 0 } else if direct { 5 } else { 2 };
            transition(&list, &slot.output, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
            unsafe { list.CopyBufferRegion(&slot.output, 0, &output, 0, output_bytes) };
            transition(&list, &slot.output, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
            let fused_direct = indexed && direct;
            if compact {
                assert!(compact_fits(bufs.compact_bytes, groups, emu.max_primitives));
                transition(&list, &slot.compact, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                if !fused_direct {
                    transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                    let prep = [5u32, emu.max_primitives, 0, if direct { groups } else { 0 }];
                    unsafe {
                        let (root, pso) = bufs.prep_compact.as_ref().or(test_prep.as_ref()).expect("compact prep pipeline");
                        list.SetComputeRootSignature(root);
                        list.SetPipelineState(pso);
                        list.SetComputeRoot32BitConstants(0, 4, prep.as_ptr().cast(), 0);
                        list.SetComputeRootShaderResourceView(1, args_va);
                        list.SetComputeRootUnorderedAccessView(2, slot.indirect_va);
                        list.SetComputeRootUnorderedAccessView(3, slot.compact_va);
                        list.Dispatch(1, 1, 1);
                    }
                    transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
                    if scoped_barriers_enabled() {
                        scoped_uav_barriers(&list, std::iter::once(&slot.compact));
                    } else {
                        uav_barrier_all(&list);
                    }
                }
                if direct && inline_indices {
                    let (root, pso) = inline_pipeline.as_ref().unwrap();
                    unsafe {
                        list.SetComputeRootSignature(root);
                        list.SetPipelineState(pso);
                        list.SetComputeRoot32BitConstant(0, 0, 0);
                        list.SetComputeRootShaderResourceView(1, slot.output_va);
                        list.SetComputeRootUnorderedAccessView(2, slot.compact_va + COMPACT_IB_OFFSET);
                        list.Dispatch(groups, 1, 1);
                    }
                } else {
                let (stride, offset) = if guard { emu.position_guard_layout().unwrap() } else { (0, 0) };
                let c = [emu.max_primitives, group_bytes, ((bufs.compact_bytes - COMPACT_IB_OFFSET) / 4) as u32, if indexed { emu.max_vertices } else { 0 }, stride, offset, if fused_direct { groups * emu.max_primitives } else { 0 }];
                unsafe {
                    let (root, pso) = if indexed {
                        let (root, pso) = bufs.ordered_index.as_ref().expect("ordered index pipeline");
                        (root, pso)
                    } else {
                        let (root, pso) = bufs.compact.as_ref().expect("compact pipeline");
                        (root, pso)
                    };
                    list.SetComputeRootSignature(root);
                    list.SetPipelineState(pso);
                    list.SetComputeRoot32BitConstants(0, if indexed { 7 } else { 4 }, c.as_ptr().cast(), 0);
                    list.SetComputeRootShaderResourceView(1, slot.output_va);
                    list.SetComputeRootUnorderedAccessView(2, slot.compact_va);
                    if direct {
                        list.Dispatch((groups * emu.max_primitives).div_ceil(128), 1, 1);
                    } else {
                        list.ExecuteIndirect(&bufs.dispatch_sig, 1, &slot.indirect, INDIRECT_COMPACT_DISPATCH_OFFSET, None, 0);
                    }
                }
                }
                transition(&list, &slot.compact, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, COMPACT_READ_STATE);
            } else {
                transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                unsafe {
                    if direct {
                        transition(&list, &slot.slot_map, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
                        let c = if counted_window || counted_zero { [1u32, 4, 5, emu.max_primitives, 0, if counted_zero { 8 } else { 0 }, 1, 1] } else { [2u32, 4, 5, emu.max_primitives, 0, 0, u32::from(i % 8 == 0), 0] };
                        list.SetComputeRootSignature(&bufs.prep_root);
                        list.SetPipelineState(&bufs.prep_pso);
                        list.SetComputeRoot32BitConstants(0, 8, c.as_ptr().cast(), 0);
                        list.SetComputeRootShaderResourceView(1, args_va);
                        list.SetComputeRootShaderResourceView(2, args_va);
                        list.SetComputeRootUnorderedAccessView(3, slot.indirect_va);
                        list.SetComputeRootUnorderedAccessView(4, slot.slot_map_va);
                        list.Dispatch(1, 1, 1);
                        transition(&list, &slot.slot_map, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON);
                    } else {
                        let c = [5u32, emu.max_primitives, 0, 0, 0];
                        list.SetComputeRootSignature(&bufs.prep_fast_root);
                        list.SetPipelineState(&bufs.prep_fast_pso);
                        list.SetComputeRootUnorderedAccessView(3, bufs.clip_table_va);
                        list.SetComputeRoot32BitConstants(0, 5, c.as_ptr().cast(), 0);
                        list.SetComputeRootShaderResourceView(1, args_va);
                        list.SetComputeRootUnorderedAccessView(2, slot.indirect_va);
                        list.Dispatch(1, 1, 1);
                    }
                }
                transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
            }
            unsafe {
                list.SetGraphicsRootSignature(&gfx_root);
                list.SetPipelineState(&gfx_pso);
                list.SetGraphicsRootShaderResourceView(0, slot.output_va);
                list.IASetPrimitiveTopology(windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                if compact {
                    let ibv = D3D12_INDEX_BUFFER_VIEW {
                        BufferLocation: slot.compact_va + COMPACT_IB_OFFSET,
                        SizeInBytes: (bufs.compact_bytes - COMPACT_IB_OFFSET) as u32,
                        Format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R32_UINT,
                    };
                    list.IASetIndexBuffer(Some(&ibv));
                    if direct && inline_indices {
                        list.DrawIndexedInstanced(groups * emu.max_primitives * 3, 1, 0, 0, 0);
                    } else {
                        list.ExecuteIndirect(&bufs.draw_indexed_sig, 1, &slot.compact, 0, None, 0);
                    }
                } else {
                    list.ExecuteIndirect(&bufs.draw_sig, 1, &slot.indirect, INDIRECT_DRAW_OFFSET, None, 0);
                }
            }
            if compact {
                transition(&list, &slot.compact, COMPACT_READ_STATE, D3D12_RESOURCE_STATE_COPY_SOURCE);
                unsafe { list.CopyBufferRegion(&readback, i as u64 * read_stride, &slot.compact, 0, read_stride) };
                transition(&list, &slot.compact, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
                if !fused_direct {
                    transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COMMON);
                }
            } else {
                transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT, D3D12_RESOURCE_STATE_COPY_SOURCE);
                unsafe { list.CopyBufferRegion(&readback, i as u64 * read_stride, &slot.indirect, 0, 36) };
                if direct {
                    transition(&list, &slot.slot_map, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE);
                    unsafe { list.CopyBufferRegion(&readback, i as u64 * read_stride + 36, &slot.slot_map, 0, 20) };
                    transition(&list, &slot.slot_map, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
                }
                transition(&list, &slot.indirect, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
            }
            transition(&list, &slot.output, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
        }
        unsafe {
            list.EndQuery(&timestamp_heap, D3D12_QUERY_TYPE_TIMESTAMP, 1);
            list.ResolveQueryData(&timestamp_heap, D3D12_QUERY_TYPE_TIMESTAMP, 0, 2, &timestamps, 0);
            list.Close().expect("v100 list.Close failed");
        }

        let queue: ID3D12CommandQueue = unsafe {
            h.device
                .CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
                    ..Default::default()
                })
                .unwrap()
        };
        let fence: ID3D12Fence =
            unsafe { h.device.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap() };
        let cmd: ID3D12CommandList = windows::core::Interface::cast(&list).unwrap();
        unsafe {
            queue.ExecuteCommandLists(&[Some(cmd)]);
            queue.Signal(&fence, 1).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while fence.GetCompletedValue() < 1 {
                h.device.GetDeviceRemovedReason().expect("mesh E2E device removed");
                assert!(std::time::Instant::now() < deadline, "mesh E2E GPU timeout");
                std::thread::yield_now();
            }
            h.device.GetDeviceRemovedReason().expect("mesh E2E device removed");
        }
        assert!(h.log_messages().is_none(), "mesh E2E D3D12 debug error");
        let mut stamp_ptr = std::ptr::null_mut();
        unsafe { timestamps.Map(0, None, Some(&mut stamp_ptr)).expect("mesh E2E timestamp map"); }
        let ticks = unsafe { std::slice::from_raw_parts(stamp_ptr.cast::<u64>(), 2) };
        let frequency = unsafe { queue.GetTimestampFrequency() }.expect("mesh E2E timestamp frequency");
        let elapsed_ms = ticks[1].saturating_sub(ticks[0]) as f64 * 1000.0 / frequency as f64;
        unsafe { timestamps.Unmap(0, None); }
        eprintln!("mesh E2E synthetic 128 draws: gpu_ms={elapsed_ms:.3}, indexed={indexed}, inline_indices={inline_indices}, compact={compact}, scoped={}", scoped_barriers_enabled());
        let mut data = std::ptr::null_mut();
        unsafe { readback.Map(0, None, Some(&mut data)).expect("readback map") };
        let results = unsafe { std::slice::from_raw_parts(data.cast::<u32>(), (128 * read_stride / 4) as usize) };
        for (i, result) in results.chunks_exact((read_stride / 4) as usize).enumerate() {
            let counted_window = !compact && i % 16 == 0;
            let counted_zero = !compact && i % 16 == 8;
            let groups = if counted_window { 1u32 } else if counted_zero { 0 } else if i % 4 == 0 { 5 } else { 2 };
            if indexed {
                if i % 4 != 0 || !inline_indices {
                    assert_eq!(&result[..6], &[groups * 64 * 3, 1, 0, 0, 0, groups * 64]);
                }
                for g in 0..groups {
                    for p in 0..64 {
                        let offset = (8 + (g * 64 + p) * 3) as usize;
                        let expected = if matches!(p, 0 | 2 | 63) {
                            [g * 64 + 1, g * 64 + 2, g * 64 + 3]
                        } else { [0; 3] };
                        assert_eq!(&result[offset..offset + 3], &expected, "indexed draw {i}, group {g}, primitive {p}");
                    }
                }
            } else if compact {
                assert_eq!(&result[..6], &[groups * 6, 1, 0, 0, 0, groups * emu.max_primitives]);
                let mut actual = result[8..8 + (groups * 6) as usize].to_vec();
                actual.sort_unstable();
                let expected: Vec<u32> = (0..groups).flat_map(|g| {
                    [g * 64, g * 64 + 63].into_iter().flat_map(|p| [p * 3, p * 3 + 1, p * 3 + 2])
                }).collect();
                assert_eq!(actual, expected, "compact indices for draw {i}");
            } else {
                assert_eq!(&result[..3], &[groups, 1, 1]);
                assert_eq!(&result[4..8], &[groups * emu.max_primitives * 3, 1, 0, 0]);
                assert_eq!(result[8], 0, "indexed StartInstanceLocation for draw {i}");
                if i % 4 == 0 && !counted_window && !counted_zero {
                    assert_eq!(&result[9..14], &[0, 1, 0, 1, 2], "group map for draw {i}");
                }
            }
        }
        unsafe { readback.Unmap(0, None) };
        eprintln!("mesh E2E: 128 draws (including counted/split/zero), indirect argument/readback assertions, compact={compact}: PASSED!");

    }
}
