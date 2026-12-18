//! The layer's allocator of streamed memory, in place of the title's pager.
//!
//! **What it replaces.** The title's pager hands streamed resources
//! address ranges in two windows (A for the CPU, B for the GPU) and
//! maps pool pages under them with page-mapping calls on its own copy
//! queue. Here the windows are one
//! arena of ordinary title memory, write-watched like any plain reservation
//! (`crate::watch`), and nothing is mapped or unmapped in it: the
//! front end replaces the pager's entry points whole (`apps/larp`
//! `hooks::stream_pager`) and they call this module. `xmem_pager_init`
//! publishes the arena as both windows, so every address the title derives
//! from them (window B to A and back) is the arena address itself; the
//! title's own windows stay reserved and idle.
//!
//! **The arena.** A reservation of the window's size in the title's own
//! window's address range, made by the runtime as the title's plain
//! reservations are (`larp_hle` xmem `XMemVirtualAlloc`, registered in
//! `crate::regions`). Its pages are committed where the title's pager
//! mapped pool pages and decommitted where it unmapped them: a block's
//! first pages, as many as its chunk's size rounded to 64 KiB (the title
//! maps no more of a block), and a small page, at the hand-out; all of them
//! when the block or the emptied small page goes back to the free ones
//! (one a storage read still writes: when it leaves its rest). So what the
//! process has committed of the arena is what is handed out, and a title
//! or layer access to memory given back faults as it would on the console
//! once the unmap ran, where it read whatever the next owner wrote. The
//! layer's own reads of title memory at an address it holds from before a
//! release go through the kernel and fail there (`crate::safecopy`). Two
//! of its accesses come after the recording. The rectangle expansion
//! (`crate::draw`) reads its vertices at the submission: a streamed
//! buffer's only where a pipeline got no rectangle stage and its vertex
//! buffer is a piece (the pieces' line counts those reads). It reads a
//! piece's system copy with a copy that fails instead of faulting
//! (`crate::safecopy` `copy_known`): a page decommitted by then leaves the
//! rectangles zeroed and not drawn (counted in the pieces' line), and one
//! handed out again holds the next owner's bytes, as on the console. A
//! read-back's rows (`crate::host` `read_backs`) are written to the
//! address of the title's buffer object, which for a streamed buffer is
//! its piece's and no memory at all (`crate::pieces`).
//!
//! **The shapes.** As the title's pager hands them out:
//! - A chunk of over 61441 bytes gets a block of its own: 64 KiB pages, a
//!   power of two of them, aligned to the block's size, from a buddy
//!   allocator over the arena's pages ([`Buddy`]); the lowest free address
//!   that fits is taken.
//! - A smaller chunk gets 4 KiB slots in a small page (one 64 KiB page of 16
//!   slots); a chunk of the CPU (a resource map's virtual chunk) and one of
//!   the GPU (a physical chunk) never share a page. The first run of free
//!   slots that fits is taken, in the lowest page that has one.
//! - A map with a page count (`small_pages`, the trim of its last virtual
//!   chunk) gives back all of that chunk but its first slots: its page
//!   becomes a small page whose first `small_pages` slots stay handed out.
//!
//! **The budget.** The title's counter `g_mem_stream_pool_used` is kept as
//! the title's pager keeps it, under the title's own lock
//! (`g_xmem_pager_lock`, through the title's lock functions): a block costs
//! its chunk's size rounded to 64 KiB, a new small page adds 64 KiB, and an
//! emptied small page takes it back. A map reserves its
//! blocks' budget first; small chunks reuse existing pages before charging
//! for a new one. Any budget refusal sets `g_mem_stream_starved`, and a
//! failed map returns its reservation and all its hand-outs. The peak is
//! kept. This module keeps its own count from what it holds, for the frame
//! line beside the title's.
//!
//! **The loan.** A budget [`lower_budget`] lowered holds the title to less
//! than its console gives it, and while the game runs the title copes by
//! its own means (its fit, its pressure levels). It cannot while it holds
//! the game until the streaming around a point is in (its streaming pause,
//! [`STREAMING_PAUSE`] of `g_sys_pause_q`): with the pool full of what it
//! may not give back, nothing it waits for can come in, and
//! `xmem_stream_pressure_frame_update_q` takes that for a deadlock. Once
//! the pool was refused at its highest pressure level with nothing to give
//! back three times, and the requests it watches neither fell in number
//! nor moved since its last look, it breaks into the debugger while the
//! pause is held: `int3`, exception 0x80000003 at title+0x2279daa in build
//! 1.0.2.1, with `al` = 2 (the pause byte) at the break (#1523). So in that
//! pause a hand-out the lowered budget refuses raises the budget instead
//! (a loan, [`Locked::lend`]): by what the hand-out needs and [`LOAN_STEP`]
//! more, up to a ceiling of the pool's use and the card's room under its
//! target, at most the title's own budget ([`loan_ceiling`]), which every
//! new look at the card in the pause may lower ([`Locked::pause_ceiling`]).
//! The ceiling bounds all the pool's growth in the pause: the budget the
//! title sees stands at most at it, never under the use ([`Locked::settle`]),
//! so a hand-out under the lowered budget and the title's own reservations
//! from the pool are held to the card's room too. The budget is settled so as
//! a hand-out starts, again before each of its loans, and as a hand-out or a
//! release ends: a loan is decided against the very ceiling the budget was
//! just held to, and the title gets its lock back with the budget held to the
//! last look read. A look that comes between two hand-outs or releases is
//! taken at the next. A map is one hand-out: its whole estimate is admitted
//! against the ceiling as it starts, and its blocks are not asked about
//! again. A look that takes room while its chunks are handed out holds the
//! budget as the map ends, so the most the use then stands past what that
//! look left is the map's own size: its blocks, and the small pages it made
//! under the budget. A new small page that finds the budget reached asks
//! again, against the ceiling as it is then. Deciding block by block would
//! refuse halfway, and roll back, a map the title waits on in the very pause
//! the loan is for. With no figures of the card nothing is lent and
//! nothing held. A map refused after its loans (a
//! later chunk that finds no room, the arena not open) takes them back
//! ([`Locked::unlend`]): only what is handed out stays lent. Once the pause
//! is over the budget goes back to the lowered one at every hand-out and
//! release: at once where the pause held it under, with the use where it
//! lent past ([`repaid`]), never under the use.
//!
//! **The GPU side.** Nothing of the arena is on the card: a buffer whose
//! memory lies in it has a piece of the layer's buffers (`crate::pieces`),
//! made from its bytes there and released when the memory comes back here
//! (a block, a small page's slots), and the ray-tracing structures named
//! in that memory end with it (`crate::rt::released`). Mip levels hold no
//! range of the arena: they are held under handles (`crate::mips`). A
//! loaded texture's bytes come with its chunk and go to the card under a
//! handle at the place; the pages that hold nothing else stay handed out
//! and committed, their content given up (`crate::streamed::placed`). Where
//! the title's pager would have unmapped pages of window B, the texture
//! events hear it (`crate::texevents::unmapped`).
//!
//! **Reads in flight.** The title's pager counts a block's users: a storage
//! read into a block holds it from its enqueue to its batch's poll, so a
//! block released meanwhile is not handed out again until the read is done.
//! Here a block or an emptied small page that a read the layer serves still
//! writes ([`install`]'s question, answered by the storage queue) rests
//! until it does not, and is looked at again before the next block is taken.
//! The title's count leaves at the release, as the title's does.
//!
//! **Checks.** A wrong hand-out corrupts memory silently. Every hand-out is
//! taken from free space only, so two live ones cannot overlap; every
//! release is checked against what is live there (a block of that shape, or
//! slots all handed out), and one that does not match is refused and said
//! loudly ([`breach`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU8, AtomicU64, AtomicUsize, Ordering::{self, Relaxed}};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

/// The pager's page and a small page's slot.
pub const PAGE: usize = 64 << 10;
const SLOT: usize = 4 << 10;
/// The smallest chunk that gets a block of its own (the title's
/// `xmem_pager_alloc_resource_map`: a chunk of 0 to 61441 bytes gets slots).
const BIG: u64 = 61442;
/// Orders of the buddy allocator: blocks of 1 to 2^MAX_ORDER pages.
const MAX_ORDER: usize = 20;

/// Where the title keeps what the allocator works with: offsets resolved to
/// addresses in its image.
#[derive(Clone, Copy, Debug)]
pub struct Title {
    /// `g_xmem_pager_lock` and the title's functions that take and give
    /// it (`fn(&lock)`).
    pub lock: usize,
    pub lock_fn: usize,
    pub unlock_fn: usize,
    /// `g_mem_stream_pool_used`, `g_mem_stream_pool_budget` (eight bytes
    /// each), `g_mem_stream_starved` (a byte) and the peak of the used
    /// count (eight bytes).
    pub used: usize,
    pub budget: usize,
    pub starved: usize,
    pub peak: usize,
    /// `g_mem_stream_category_budgets`: [`CATEGORIES`] budgets of eight
    /// bytes each.
    pub categories: usize,
    /// `g_sys_pause_q`, the title's pause reasons (a byte), of which
    /// [`STREAMING_PAUSE`] is the one the loan goes by; 0: none known (no
    /// loan).
    pub pause: usize,
}

/// The bit of `g_sys_pause_q` held while the title holds the game until
/// the streaming around a point is in (module comment, **The loan**).
/// `sys_pause_update_q` holds a bit for each kind of pause request held,
/// bit 1 for kind 2, and the title makes a request of kind 2 at one site
/// only: the wait for the streaming around a point, while some of what it
/// counts there is not in.
pub const STREAMING_PAUSE: u8 = 1 << 1;

/// The least a loan raises the budget by past what its hand-out needs: room
/// for the next hand-outs of the same wait, and for the title's own
/// reservations from the pool (its jobs' pages, which it refuses itself at
/// the budget) without a loan each.
const LOAN_STEP: u64 = 64 << 20;

/// The title's streaming categories, each with a budget of its own.
const CATEGORIES: usize = 10;

/// Where the title keeps the allocator's lock and counters ([`install`]).
static TITLE: OnceLock<Title> = OnceLock::new();
/// The category-scaling target in bytes. Zero uses the automatic target.
static ASKED: AtomicU64 = AtomicU64::new(0);
/// The title's own pool budget and the one [`lower_budget`] lowered it to,
/// in bytes; both 0 while the title's stands (nothing is lent).
static OWN: AtomicU64 = AtomicU64::new(0);
static LOWERED: AtomicU64 = AtomicU64::new(0);
/// The most the pool may hold in the title's streaming pause held now
/// ([`Locked::pause_ceiling`]), set at the pause's first hand-out or
/// release with figures of the card; 0 while none is set in one.
static CEILING: AtomicU64 = AtomicU64::new(0);
/// The count of looks at the card ([`crate::cardmem::room`]) that
/// [`CEILING`] was last set at.
static CEILING_LOOK: AtomicU64 = AtomicU64::new(0);
static CEILING_ROOM: AtomicU64 = AtomicU64::new(0);
static CEILING_USED: AtomicU64 = AtomicU64::new(0);
static PAUSE_RESERVE: AtomicU64 = AtomicU64::new(u64::MAX);

fn pause_reserve_ceiling(used: u64, lowered: u64, own: u64, headroom: u64) -> u64 {
    let reserve = headroom.saturating_sub(768 << 20).min(256 << 20);
    lowered.min(own).min(used.saturating_add(reserve)) & !0xFFFF
}

#[test]
fn pause_reserve_is_bounded_by_commit_and_configured_budget() {
    let m = 1 << 20;
    assert_eq!(pause_reserve_ceiling(2100*m, 2400*m, 4000*m, 1100*m), 2356*m);
    assert_eq!(pause_reserve_ceiling(2194*m, 2461*m, 4000*m, 800*m), 2226*m);
    assert_eq!(pause_reserve_ceiling(2100*m, 2200*m, 4000*m, 2000*m), 2200*m);
    assert_eq!(pause_reserve_ceiling(2100*m, 2400*m, 2150*m, 2000*m), 2150*m);
    assert_eq!(pause_reserve_ceiling(2100*m, 2400*m, 4000*m, 0), 2100*m);
}

fn pause_reserve_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_STREAM_PAUSE_RESERVE").map_or(true, |v| v.trim() != "0"))
}

fn pause_recovery_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("LARP_STREAM_PAUSE_RECOVER").is_ok_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no")))
}

fn recover_ceiling(previous: u64, fresh: u64, used: u64, previous_used: u64, room: u64, previous_room: u64, enabled: bool) -> u64 {
    if previous == 0 {
        return fresh;
    }
    if enabled && used == previous_used && room > previous_room {
        return fresh.min(previous.saturating_add(room - previous_room)).max(used);
    }
    previous.min(fresh).max(used)
}

#[test]
fn recovery_only_credits_new_room_without_pool_growth() {
    assert_eq!(recover_ceiling(200, 300, 200, 200, 100, 0, true), 300);
    assert_eq!(recover_ceiling(200, 350, 250, 200, 100, 0, true), 250);
    assert_eq!(recover_ceiling(250, 220, 200, 200, 20, 50, true), 220);
    assert_eq!(recover_ceiling(200, 300, 200, 200, 100, 0, false), 200);
    assert_eq!(recover_ceiling(200, 220, 200, 200, 100, 0, true), 220);
    assert_eq!(recover_ceiling(200, 300, 200, 200, 100, 100, true), 200);
}
/// Loans made since the start ([`Locked::lend`]).
static LOANS: AtomicU64 = AtomicU64::new(0);
/// What was said in the streaming pause held now ([`SAID_LENT`],
/// [`SAID_HELD`], [`SAID_BLIND`]), each once a pause; cleared as it ends.
static PAUSE_SAID: AtomicU8 = AtomicU8::new(0);
const SAID_LENT: u8 = 1;
const SAID_HELD: u8 = 2;
const SAID_BLIND: u8 = 4;
/// Whether a storage read the layer serves, not finished, writes `[at, at +
/// len)` (`larp_hle` dstorage `destination_in_flight`).
static IN_FLIGHT: OnceLock<fn(usize, usize) -> bool> = OnceLock::new();
/// The arena's start and length, from [`open`].
static ARENA: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
/// The length of the reservation [`open`] was given, which the title is told as its windows'
/// size (the arena is its whole 64 KiB pages).
static RESERVED: AtomicUsize = AtomicUsize::new(0);

/// Whether any of `[at, at + len)` lies in the address range of streamed memory: the
/// reservation published as the pager's windows, `[base, base + its size)` as the title tests
/// an address against them (false before [`open`]). No buffer of `crate::rt` that holds
/// ray-tracing structures has a card range that meets it, so a structure's card address is
/// never a prebuilt structure's title address, nor an address the title would rebase as one
/// of its windows'.
pub(crate) fn meets_window(at: u64, len: u64) -> bool {
    let (base, size) = (ARENA[0].load(Relaxed) as u64, RESERVED.load(Relaxed) as u64);
    size != 0 && at < base + size && base < at.saturating_add(len.max(1))
}

/// Whether `[at, at + len)` lies in the arena (none before [`open`]).
pub(crate) fn in_arena(at: usize, len: usize) -> bool {
    let (base, size) = (ARENA[0].load(Relaxed), ARENA[1].load(Relaxed));
    size != 0 && at >= base && at.checked_add(len).is_some_and(|end| end <= base + size)
}

/// The front end replaced the pager's entry points; `title` is where the
/// title keeps its lock and counters, `in_flight` whether a storage read
/// still writes a range, and `budget` the launch's category-scaling target.
/// Call before the title runs.
pub fn install(title: Title, in_flight: fn(usize, usize) -> bool, budget: Option<u64>) {
    let _ = TITLE.set(title);
    let _ = IN_FLIGHT.set(in_flight);
    ASKED.store(budget.unwrap_or(0), Relaxed);
}

/// The target for scaling streaming categories. Use the explicit target when
/// present. For an adapter under 10 GiB, otherwise use a third of the lesser
/// of its dedicated memory and the current process budget, rounded to 64 KiB.
///
/// `nvidia_wine` (a discrete NVIDIA card under Wine/Proton): the same third
/// on a card of any size, but at most [`NVIDIA_WINE_MOST`]. There the title's
/// own budgets stream so much that the NVIDIA kernel driver fails a GPU
/// mapping (`intermapRegisterDmaMapping: Failed to insert new mapping node`,
/// then the run dies, sometimes with the PC): on an RTX 3080 12 GB, driver
/// 620.73, a budget of 5000 MB had three of five runs end so, 3000 MB none.
fn auto_category_target(asked: u64, process_budget: u64, physical: u64, nvidia_wine: bool) -> u64 {
    if asked != 0 {
        return asked;
    }
    if physical == 0 {
        return 0;
    }
    if nvidia_wine {
        return ((process_budget.min(physical) / 3) & !0xFFFF).min(NVIDIA_WINE_MOST);
    }
    if physical >= (10 << 30) {
        return 0;
    }
    let available = if process_budget == 0 { physical } else { process_budget.min(physical) };
    let base = available / 3;
    let budget = if ((5500 << 20)..(8 << 30)).contains(&physical) && process_budget >= (4 << 30) {
        base.max(2400 << 20)
    } else {
        base
    };
    budget & !0xFFFF
}

/// [`auto_category_target`]'s most on a discrete NVIDIA card under Wine.
const NVIDIA_WINE_MOST: u64 = 3000 << 20;

/// The target the launch asked for (`larp run --stream-budget`) lowers
/// the category budgets in its ratio to the console pool. Where the
/// launch asked for none and the adapter's dedicated
/// memory is under 10 GiB, a third of the smaller of that and the
/// process's card budget is used instead ([`auto_category_target`]).
///
/// The title's budgets are constants its graphics init sets by the console
/// it sees (`xmem_set_stream_budgets`). When a category is over budget,
/// the title lowers the level caps of the lowest-priority owners in it.
///
/// Keep the native total pool: it also admits loads that category fitting
/// cannot discard, including the resources needed to finish opening a map
/// or phone. Lowering that pool to the card's streaming target can leave
/// those loads retrying forever even after category caps have been lowered.
/// The total pool is host memory, not a hard limit on host VRAM; the card's
/// allocations still obey the separate card-memory budget.
///
/// Called from [`open`]: the title's init calls the pager's init right
/// after it has set the budgets and has read the pool's for nothing but
/// that call's arguments, and no hand-out comes before it. A budget is a
/// multiple of 64 KiB. A target at or above the native pool changes nothing.
fn lower_categories() {
    let asked = ASKED.load(Relaxed) & !0xFFFF;
    let source = if asked != 0 { "--stream-budget" } else { "auto for this card's memory" };
    let physical = crate::host::host().map_or(0, |h| h.adapter_memory());
    let process = crate::cardmem::figures().map_or(0, |f| f.budget);
    // Apply PR #746 only to a discrete NVIDIA adapter under Wine.
    let nvidia_wine = physical != 0 && crate::host::on_wine() && larp_shader::emit::host_nvidia();
    let asked = auto_category_target(asked, process, physical, nvidia_wine);
    if asked == 0 {
        return;
    }
    let t = title();
    // SAFETY: init is paused and the title's native pool counter is live.
    let own = unsafe { (t.budget as *const u64).read_volatile() };
    if own == 0 || asked >= own {
        tracing::warn!(
            asked_mb = asked >> 20,
            title_mb = own >> 20,
            "streamed memory: the category target ({}) is not below the native pool; category budgets stay unchanged",
            source
        );
        return;
    }
    // SAFETY: init is paused in the pager's open, before any hand-out;
    // the resolved counters and ten categories are live title memory.
    let Some(categories) = (unsafe { scale_categories(t, asked) }) else { return };
    let mb = |i: usize| categories.iter().map(|c| format!("{:.1}", c[i] as f64 / 1048576.0)).collect::<Vec<_>>().join(", ");
    tracing::info!(
        "streamed memory: the native total pool stays {} MB; category target {} MB ({}), category budgets from {} MB to {} MB",
        own >> 20,
        asked >> 20,
        source,
        mb(0),
        mb(1)
    );
}

/// Lowers category targets without restricting the admission of required loads.
/// Returns each category's old and new budget, or None for no reduction.
///
/// # Safety
/// The title's counters and category array are live and init is paused
/// before any streaming worker can use them.
unsafe fn scale_categories(t: &Title, asked: u64) -> Option<[[u64; 2]; CATEGORIES]> {
    // SAFETY: the caller provides the native total pool counter.
    let own = unsafe { (t.budget as *const u64).read_volatile() };
    if asked == 0 || own == 0 || asked >= own {
        return None;
    }
    let scale = std::env::var("LARP_STREAM_CATEGORIES").is_ok_and(|v| v.trim().eq_ignore_ascii_case("scale"));
    let rx_large_pct = rx_large_category_pct(std::env::var("VODKA_RX_STREAM_LARGE_PCT").ok().as_deref());
    if let Some(pct) = rx_large_pct {
        tracing::info!(
            pct,
            floor_mb = LARGE_CATEGORY_FLOOR >> 20,
            "RX lab: scaling large streaming categories only (VODKA_RX_STREAM_LARGE_PCT; keeping small categories intact)"
        );
    }
    let mut categories = [[0u64; 2]; CATEGORIES];
    for (i, c) in categories.iter_mut().enumerate() {
        let at = (t.categories + i * 8) as *mut u64;
        // SAFETY: the title's ten budgets, eight bytes each, in its mapped
        // image; its init thread is in the pager's init and nothing reads
        // them before a hand-out.
        unsafe {
            c[0] = at.read_volatile();
            c[1] = category_budget_with_rx(c[0], asked, own, scale, rx_large_pct);
            if c[1] != c[0] {
                at.write_volatile(c[1]);
            }
        }
    }
    Some(categories)
}

/// Categories below this threshold (e.g. Series S 16, 8, 16, 1 MiB) must stay
/// untouched so map/phone/UI loads never stall.
const LARGE_CATEGORY_FLOOR: u64 = 64 << 20;

fn rx_large_category_pct(value: Option<&str>) -> Option<u64> {
    value.and_then(|v| v.trim().parse::<u64>().ok()).filter(|&pct| (35..100).contains(&pct))
}

fn category_budget_with_rx(category: u64, asked: u64, own: u64, scale: bool, rx_large_pct: Option<u64>) -> u64 {
    if let Some(pct) = rx_large_pct {
        if category >= LARGE_CATEGORY_FLOOR {
            return (((u128::from(category) * u128::from(pct)) / 100) as u64) & !0xFFFF;
        }
        return category;
    }
    category_budget(category, asked, own, scale)
}

#[test]
fn rx_large_category_scaling_preserves_small_categories_and_aligns_large_ones() {
    let m = 1u64 << 20;
    let series_s = [1029*m, 96*m, 100*m, 80*m, 100*m, 16*m, 8*m, 16*m, 1*m, 0];
    let own = 3977 * m;
    let asked = 2400 * m;
    assert_eq!(rx_large_category_pct(None), None);
    assert_eq!(rx_large_category_pct(Some("100")), None);
    assert_eq!(rx_large_category_pct(Some("20")), None);
    assert_eq!(rx_large_category_pct(Some("60")), Some(60));
    for &cat in &series_s {
        // Stock default when unset.
        assert_eq!(category_budget_with_rx(cat, asked, own, false, None), cat);
        let scaled = category_budget_with_rx(cat, asked, own, false, Some(60));
        assert_eq!(scaled & 0xFFFF, 0);
        if cat < LARGE_CATEGORY_FLOOR {
            assert_eq!(scaled, cat, "small category {cat} must stay intact");
        } else {
            assert!(scaled < cat && scaled >= (cat * 59 / 100));
        }
    }
}

/// One of the title's category budgets (`category`) once the pool's goes
/// from `own` to `asked` ([`lower_budget`]). By default a category keeps
/// the title's budget, capped at the new pool budget: lowering the small
/// categories with the pool (1 to 16 MB at the title's) left the map
/// screen waiting on its loading screen forever at 2000 MB. `scale`
/// (`LARP_STREAM_CATEGORIES=scale`) lowers each by the pool's ratio, as
/// before, a multiple of 64 KiB.
fn category_budget(category: u64, asked: u64, own: u64, scale: bool) -> u64 {
    if scale {
        ((u128::from(category) * u128::from(asked) / u128::from(own)) as u64) & !0xFFFF
    } else {
        category.min(asked)
    }
}

/// The arena `[base, base + len)` was reserved (in place of
/// `xmem_pager_init`): hand-outs come from it from now on.
pub fn open(base: usize, len: usize) {
    let pages = (len / PAGE) as u32;
    RESERVED.store(len, Relaxed);
    ARENA[0].store(base, Relaxed);
    ARENA[1].store(pages as usize * PAGE, Relaxed);
    *state() = Some(State::new(base, pages));
    lower_categories();
    elastic_arm(pages as u64 * PAGE as u64);
    tracing::debug!(
        base = format_args!("{base:#x}"),
        len = format_args!("{:#x}", pages as usize * PAGE),
        "streamed memory: the layer's allocator serves the pager's hand-outs from this arena (both of the pager's \
         windows)"
    );
    // A structure buffer made before the range was known may meet it (counted).
    crate::rt::window_opened(base as u64, len as u64);
}

/// The arena of `len` bytes could not be reserved: the pager's windows
/// stay unset (said).
pub fn not_reserved(len: usize) {
    tracing::error!(
        len = format_args!("{len:#x}"),
        "streamed memory: the arena could not be reserved; the pager's windows stay unset"
    );
}

fn title() -> &'static Title {
    TITLE.get().expect("the allocator is installed before the title runs")
}

/// The title's lock, held while this lives.
struct Locked<'a>(&'a Title);

impl Locked<'static> {
    fn take() -> Self {
        let t = title();
        // SAFETY: the title's lock function on its lock, as its pager calls it.
        let lock: extern "system" fn(usize) = unsafe { std::mem::transmute(t.lock_fn) };
        lock(t.lock);
        Locked(t)
    }
}

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: as above.
        let unlock: extern "system" fn(usize) = unsafe { std::mem::transmute(self.0.unlock_fn) };
        unlock(self.0.lock);
    }
}

impl Locked<'_> {
    fn used(&self) -> u64 {
        // SAFETY: the title's counter, eight bytes in its image; written
        // under the lock this holds.
        unsafe { (self.0.used as *const u64).read_volatile() }
    }
    fn set_used(&self, v: u64) {
        // SAFETY: as above.
        unsafe { (self.0.used as *mut u64).write_volatile(v) }
    }
    fn budget(&self) -> u64 {
        // SAFETY: as above.
        unsafe { (self.0.budget as *const u64).read_volatile() }
    }
    /// Checks additional committed bytes, not space reused in a small page.
    fn allows(&self, bytes: u64) -> bool {
        if self.used().checked_add(bytes).is_some_and(|used| used <= self.budget()) {
            return true;
        }
        self.starve();
        add(REFUSED_BUDGET, 1);
        refused_for_budget();
        false
    }
    fn starve(&self) {
        // SAFETY: the title's flag, a byte in its image.
        unsafe { (self.0.starved as *mut u8).write_volatile(1) }
    }
    fn peak(&self) {
        let used = self.used();
        // SAFETY: the title's peak, eight bytes in its image.
        unsafe {
            let peak = self.0.peak as *mut u64;
            if peak.read_volatile() < used {
                peak.write_volatile(used);
            }
        }
    }
    fn set_budget(&self, v: u64) {
        // SAFETY: the title's pool budget, eight bytes in its image; the
        // title reads it under the lock this holds (its own reservations
        // from the pool, `xmem_pool_reserve_q`, take the same lock).
        unsafe { (self.0.budget as *mut u64).write_volatile(v) }
    }
    /// Whether the title holds its streaming pause ([`STREAMING_PAUSE`]).
    fn streaming_pause(&self) -> bool {
        // SAFETY: the title's pause reasons, a byte in its image, written
        // under the title's own lock of its pause requests: a read without
        // it sees the byte before or after a change, either of which is a
        // state the title was in.
        self.0.pause != 0 && unsafe { (self.0.pause as *const u8).read_volatile() } & STREAMING_PAUSE != 0
    }

    /// A hand-out of `asked` bytes does not fit under the budget as the
    /// hand-out's settle left it. The budget is settled again first
    /// ([`Locked::settle`]): a look at the card or a change of the pause
    /// since then is taken before anything is decided, and a loan is decided
    /// against the very ceiling that settle held the budget to, never with
    /// the budget over it (review on #2203). Then true where the hand-out fits
    /// under the budget so settled; in the title's streaming pause, true
    /// where the budget is raised to fit it ([`loan`]); false (the hand-out
    /// is refused) outside the pause, where no budget was lowered, with no
    /// figures of the card, or where it would not fit under the pause's
    /// ceiling ([`Locked::pause_ceiling`]). The first loan of a pause is
    /// said, and a pause with no figures to lend by.
    fn lend(&self, asked: u64) -> bool {
        #[cfg(test)]
        tests::at_lend();
        let pause = self.settle();
        let Some(need) = self.used().checked_add(asked) else {
            return false;
        };
        if need <= self.budget() {
            return true;
        }
        let mb = |b: u64| b >> 20;
        let (ceiling, room) = match pause {
            Pause::Off => return false,
            Pause::Blind => {
                if PAUSE_SAID.fetch_or(SAID_BLIND, Relaxed) & SAID_BLIND == 0 {
                    tracing::info!(
                        "streamed memory: the title holds the game for the streaming around a point and its pool is \
                         full at {} MB, with no figures of the card's memory: nothing is lent in this pause",
                        mb(self.used())
                    );
                }
                return false;
            }
            Pause::Held { ceiling, room } => (ceiling, room),
        };
        let Some(to) = loan(self.used(), asked, self.budget(), ceiling) else {
            return false;
        };
        if PAUSE_SAID.fetch_or(SAID_LENT, Relaxed) & SAID_LENT == 0 {
            tracing::info!(
                budget_mb = mb(self.budget()),
                own_mb = mb(OWN.load(Relaxed)),
                card_room_mb = mb(room),
                "streamed memory: the title holds the game for the streaming around a point and its pool is full at \
                 {} MB: hand-outs past the budget are lent in this pause up to {} MB, its use and the card's room \
                 (so that it does not take the pool for deadlocked)",
                mb(self.used()),
                mb(ceiling)
            );
        }
        self.set_budget(to);
        LOANS.fetch_add(1, Relaxed);
        true
    }

    /// The most the pool may hold in the title's streaming pause
    /// ([`loan_ceiling`]), by the card's `room` at the `look` a settle took
    /// ([`crate::cardmem::room`]): set at the pause's first hand-out or
    /// release with figures of the card, then at every new look lowered to
    /// what that look gives with the use then, never raised and never under
    /// the use by default. With opt-in pause recovery, newly reported room
    /// may restore the ceiling when the pool use has not changed. A ceiling of one look would not see the room fall as the
    /// card's other memory grows over a long pause. Taking a look's room
    /// again with the use grown since would count that growth twice before
    /// the card shows it, so only a new look moves the ceiling, and only
    /// down by default: the pool's own loads, once on the card, take from the room what
    /// they add to the use, and leave the sum where it was.
    fn pause_ceiling(&self, look: u64, room: u64) -> u64 {
        let ceiling = CEILING.load(Relaxed);
        if ceiling != 0 && CEILING_LOOK.load(Relaxed) == look {
            return ceiling;
        }
        let used = self.used();
        let fresh = loan_ceiling(used, OWN.load(Relaxed), Some(room));
        let ceiling = recover_ceiling(
            ceiling, fresh, used, CEILING_USED.load(Relaxed), room, CEILING_ROOM.load(Relaxed), pause_recovery_enabled(),
        );
        CEILING_ROOM.store(room, Relaxed);
        CEILING_USED.store(used, Relaxed);
        CEILING.store(ceiling, Relaxed);
        CEILING_LOOK.store(look, Relaxed);
        ceiling
    }

    /// The budget and the count of loans now, for [`Locked::unlend`].
    fn loans(&self) -> (u64, u64) {
        (self.budget(), LOANS.load(Relaxed))
    }

    /// A hand-out refused after loans made for it ([`Locked::lend`]) leaves
    /// nothing handed out: the budget goes back to what it was `before`
    /// them ([`Locked::loans`], taken under the same hold of the lock), and
    /// so does the count of loans. Never under the use: the title's count is
    /// back where it was then, and at most the budget then. The hand-out's
    /// last settle ([`alloc_map`]) then keeps it to the pause as it is by
    /// then.
    fn unlend(&self, before: (u64, u64)) {
        LOANS.store(before.1, Relaxed);
        if self.budget() != before.0 {
            self.set_budget(before.0.max(self.used().saturating_add(0xFFFF) & !0xFFFF));
        }
    }

    /// The budget the title sees, kept to its streaming pause; at every
    /// hand-out and release. In the pause, with a lowered budget and figures
    /// of the card, the budget stands at most at the pause's ceiling, never
    /// under the use ([`Locked::pause_ceiling`]): the card's room bounds all
    /// the pool's growth in the pause, not only what a loan lets past the
    /// lowered budget ([`Locked::lend`]), but also the hand-outs that fit
    /// under it and the title's own reservations from the pool, which it
    /// checks against the budget itself. With no figures the budget is left
    /// as it stands, as without the pause. Once the pause is over the budget
    /// goes back to the lowered one: at once where the pause held it under,
    /// with the use where it lent past ([`repaid`]). Said once a pause where
    /// the pause held the budget under the lowered one, and at the end of a
    /// pause where anything was said in it. The pause byte and the card's
    /// room are read once each, and what was found is given back ([`Pause`]):
    /// a loan is decided by it ([`Locked::lend`]), so by the ceiling the
    /// budget was held to.
    fn settle(&self) -> Pause {
        let lowered = LOWERED.load(Relaxed);
        if lowered == 0 {
            return Pause::Off;
        }
        let budget = self.budget();
        let mb = |b: u64| b >> 20;
        if !self.streaming_pause() {
            PAUSE_RESERVE.store(u64::MAX, Relaxed);
            if CEILING.load(Relaxed) == 0 && budget == lowered && PAUSE_SAID.load(Relaxed) == 0 {
                return Pause::Off;
            }
            CEILING.store(0, Relaxed);
            if PAUSE_SAID.swap(0, Relaxed) != 0 {
                tracing::info!(
                    loans = LOANS.load(Relaxed),
                    "streamed memory: the title's streaming pause is over with the budget at {} MB (in use {} MB); \
                     it goes back to {} MB{}",
                    mb(budget),
                    mb(self.used()),
                    mb(lowered),
                    if budget > lowered { " as the use falls" } else { "" }
                );
            }
            let to = if budget < lowered { lowered } else { repaid(budget, lowered, self.used()) };
            if to != budget {
                self.set_budget(to);
                if budget > lowered && to == lowered {
                    tracing::info!("streamed memory: the budget lent is back at {} MB", mb(lowered));
                }
            }
            return Pause::Off;
        }
        let (look, room) = crate::cardmem::room();
        let Some(room) = room else {
            return Pause::Blind;
        };
        let normal_ceiling = self.pause_ceiling(look, room);
        let used = self.used();
        let mut reserve = PAUSE_RESERVE.load(Relaxed);
        if reserve == u64::MAX {
            let headroom = if pause_reserve_enabled() && !cfg!(test) {
                crate::host::system_commit().map_or(0, |(used, limit)| limit.saturating_sub(used))
            } else { 0 };
            reserve = if headroom > (768 << 20) {
                pause_reserve_ceiling(used, lowered, OWN.load(Relaxed), headroom)
            } else { 0 };
            PAUSE_RESERVE.store(reserve, Relaxed);
            if reserve > normal_ceiling {
                tracing::info!(reserve_mb = mb(reserve.saturating_sub(used)), commit_headroom_mb = mb(headroom), "streaming pause: bounded prestream reserve");
            }
        }
        let ceiling = normal_ceiling.max(reserve);
        // In 64 KiB, as every budget: the ceiling down to one, the use up.
        let held = (ceiling & !0xFFFF).max(used.saturating_add(0xFFFF) & !0xFFFF);
        if (pause_recovery_enabled() || reserve > normal_ceiling) && budget < held.min(lowered) {
            self.set_budget(held.min(lowered));
            tracing::debug!(budget_mb = mb(budget), new_budget_mb = mb(held.min(lowered)), card_room_mb = mb(room), "streaming pause: recovered budget");
        }
        if budget > held {
            self.set_budget(held);
            if held < lowered && PAUSE_SAID.fetch_or(SAID_HELD, Relaxed) & SAID_HELD == 0 {
                tracing::info!(
                    card_room_mb = mb(room),
                    "streamed memory: the title holds the game for the streaming around a point with {} MB of its \
                     pool in use: its budget stands at {} MB in this pause, under the {} MB asked for, so that the \
                     pool does not grow past the card's room",
                    mb(used),
                    mb(held),
                    mb(lowered)
                );
            }
        }
        Pause::Held { ceiling, room }
    }
}

/// The title's streaming pause as a settle found it ([`Locked::settle`]):
/// what a loan is decided by.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Pause {
    /// No budget lowered, or no streaming pause held: nothing is lent.
    Off,
    /// The pause held, with no figures of the card: nothing is lent or held.
    Blind,
    /// The pause held, with the pool's `ceiling` ([`Locked::pause_ceiling`])
    /// that the budget was held to, and the card's `room` at its look.
    Held { ceiling: u64, room: u64 },
}

/// The budget a hand-out of `asked` bytes raises the pool's to while the
/// title holds its streaming pause, with `used` in use: enough for it and
/// [`LOAN_STEP`] more, never under `budget`, and never over `ceiling`, not
/// even where `budget` stands over it (review on #2203: it comes down to the
/// ceiling); `None` where the hand-out would not fit under `ceiling` (it is
/// refused). Multiples of 64 KiB, as the title counts its use: the ceiling
/// is taken down to one first, so a loan is never rounded under what it
/// lends for.
fn loan(used: u64, asked: u64, budget: u64, ceiling: u64) -> Option<u64> {
    let ceiling = ceiling & !0xFFFF;
    let need = used.checked_add(asked)?;
    (need <= ceiling).then(|| (need.saturating_add(LOAN_STEP) & !0xFFFF).max(budget).min(ceiling))
}

/// The most the pool may hold in a streaming pause, at a look at the card:
/// what it holds (`used`, the title's count of all its pages, of the CPU's
/// chunks and of the GPU's) and as much more as the card has `room` for
/// under its target, at most the title's `own` budget; never under `used`,
/// so no page held is taken from the pool. The room is the card's free
/// memory past everything on it, the GPU-backed part of the pool included,
/// so it is added to the use. Never to the budget: the part of the budget
/// over the use holds nothing, on the card or anywhere. A hand-out's kind
/// is not known when the budget is raised for the next ones, so all growth
/// is counted against the room, though the CPU's chunks take none of it.
/// With no figures from the system (`room` `None`) nothing past `used`.
fn loan_ceiling(used: u64, own: u64, room: Option<u64>) -> u64 {
    let Some(room) = room else { return used };
    (own.min(used.saturating_add(room)) & !0xFFFF).max(used)
}

/// The budget once the streaming pause is over, with `used` in use: down
/// to the use (in 64 KiB) or to the `lowered` one, whichever is more, and
/// never up.
fn repaid(budget: u64, lowered: u64, used: u64) -> u64 {
    budget.min(lowered.max(used.saturating_add(0xFFFF) & !0xFFFF))
}

/// What a block was handed out for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A resource map's virtual chunk: the CPU's.
    Cpu,
    /// A physical chunk: the GPU's.
    Gpu,
}

#[derive(Clone, Copy, Debug)]
struct Block {
    order: u8,
    kind: Kind,
    /// Its first pages that are committed: its chunk's.
    committed: u32,
}

/// A small page: whether it holds GPU chunks, and which of its 16 slots are
/// handed out.
#[derive(Clone, Copy, Debug)]
struct Small {
    gpu: bool,
    used: u16,
}

/// The longest run of free slots in a small page's bitmap: its start and
/// length.
fn longest_free(used: u16) -> (u32, u32) {
    let (mut best, mut at, mut run) = ((0, 0), 0, 0);
    for slot in 0..16 {
        if used >> slot & 1 == 0 {
            if run == 0 {
                at = slot;
            }
            run += 1;
            if run > best.1 {
                best = (at, run);
            }
        } else {
            run = 0;
        }
    }
    best
}

/// The first run of `n` free slots in a small page's bitmap.
fn first_fit(used: u16, n: u32) -> Option<u32> {
    let mask = ((1u32 << n) - 1) as u16;
    (0..=16 - n).find(|&slot| used & (mask << slot) == 0)
}

/// The buddy allocator over the arena's pages: free blocks by order, each
/// at a page aligned to its size.
struct Buddy {
    free: Vec<BTreeSet<u32>>,
}

impl Buddy {
    fn new(pages: u32) -> Buddy {
        let mut free = vec![BTreeSet::new(); MAX_ORDER + 1];
        let mut at = 0u32;
        while at < pages {
            let order = (0..=MAX_ORDER as u32)
                .rev()
                .find(|&k| at % (1 << k) == 0 && at as u64 + (1u64 << k) <= pages as u64)
                .unwrap_or(0);
            free[order as usize].insert(at);
            at += 1 << order;
        }
        Buddy { free }
    }

    /// A block of 2^`order` pages: the lowest free one that fits.
    fn take(&mut self, order: usize) -> Option<u32> {
        let (mut k, at) =
            (order..=MAX_ORDER).filter_map(|k| Some((k, *self.free[k].first()?))).min_by_key(|&(_, at)| at)?;
        self.free[k].remove(&at);
        while k > order {
            k -= 1;
            self.free[k].insert(at + (1 << k));
        }
        Some(at)
    }

    fn give(&mut self, mut at: u32, mut order: usize) {
        while order < MAX_ORDER {
            let buddy = at ^ (1 << order);
            if !self.free[order].remove(&buddy) {
                break;
            }
            at = at.min(buddy);
            order += 1;
        }
        self.free[order].insert(at);
    }
}

/// The order of the block for `bytes`: the power of two of pages that holds
/// them.
fn order_for(bytes: u64) -> usize {
    let pages = bytes.div_ceil(PAGE as u64).max(1);
    pages.next_power_of_two().trailing_zeros() as usize
}

fn round64k(bytes: u64) -> u64 {
    bytes.wrapping_add(0xFFFF) & !0xFFFF
}

struct State {
    base: usize,
    pages: u32,
    buddy: Buddy,
    /// Live blocks by first page.
    blocks: BTreeMap<u32, Block>,
    /// Small pages by page, and per class (CPU 0, GPU 1) and longest free
    /// run (1 to 16) the pages that have it.
    small: BTreeMap<u32, Small>,
    runs: [[BTreeSet<u32>; 17]; 2],
    /// Blocks given back while a storage read still wrote them (first
    /// page, order and committed pages): free again once it does not
    /// ([`State::settle`]).
    resting: Vec<(u32, usize, u32)>,
    /// What is handed out, by the allocator's own count: blocks of chunks
    /// (their chunks' bytes rounded to 64 KiB), small pages (64 KiB each).
    counted: u64,
    /// Pages kept committed after being given back (`LARP_ARENA_KEEP`, default 256 MB):
    /// one bit per arena page, plus the total kept page count.
    kept_bits: Vec<u64>,
    kept: u32,
}

/// Up to this many arena pages given back stay committed instead of being
/// decommitted (`VirtualFree`) and re-committed on the next allocation.
/// Default 256 MB; set `LARP_ARENA_KEEP=0` to disable.
fn keep_pages() -> u32 {
    static PAGES: OnceLock<u32> = OnceLock::new();
    *PAGES.get_or_init(|| {
        let mb: u64 = std::env::var("LARP_ARENA_KEEP")
            .ok()
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(256);
        let pages = (mb.min(1 << 20) << 20) / PAGE as u64;
        if pages > 0 {
            tracing::info!(
                mb,
                "streamed memory: up to {mb} MB of returned arena pages stay committed (set LARP_ARENA_KEEP=0 to disable)"
            );
        }
        pages as u32
    })
}

/// Settles resting blocks in place, keeping the vector's allocation for later waits.
fn settle_resting(
    resting: &mut Vec<(u32, usize, u32)>,
    mut written: impl FnMut(u32, usize) -> bool,
    mut release: impl FnMut(u32, usize, u32),
) {
    let mut i = 0;
    while i < resting.len() {
        let (page, order, committed) = resting[i];
        if written(page, order) {
            i += 1;
        } else {
            resting.swap_remove(i);
            release(page, order, committed);
        }
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

fn state() -> std::sync::MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    fn new(base: usize, pages: u32) -> State {
        State {
            base,
            pages,
            buddy: Buddy::new(pages),
            blocks: BTreeMap::new(),
            small: BTreeMap::new(),
            runs: std::array::from_fn(|_| std::array::from_fn(|_| BTreeSet::new())),
            resting: Vec::new(),
            counted: 0,
            kept_bits: vec![0; (pages as usize).div_ceil(64)],
            kept: 0,
        }
    }

    fn let_go_at(
        base: usize,
        kept_bits: &mut [u64],
        kept: &mut u32,
        page: u32,
        pages: u32,
    ) {
        let limit = keep_pages();
        if limit > 0 && *kept + pages <= limit {
            for p in page..page + pages {
                let (w, b) = ((p / 64) as usize, p % 64);
                if let Some(word) = kept_bits.get_mut(w)
                    && *word & (1 << b) == 0
                {
                    *word |= 1 << b;
                    *kept += 1;
                }
            }
            return;
        }
        Self::decommit_at(base, page, pages);
    }

    fn all_kept(&self, page: u32, pages: u32) -> bool {
        if self.kept < pages {
            return false;
        }
        for p in page..page + pages {
            let (w, b) = ((p / 64) as usize, p % 64);
            if self.kept_bits.get(w).is_none_or(|word| *word & (1 << b) == 0) {
                return false;
            }
        }
        true
    }

    fn unkeep(&mut self, page: u32, pages: u32) -> u32 {
        if self.kept == 0 {
            return 0;
        }
        let mut taken = 0u32;
        for p in page..page + pages {
            let (w, b) = ((p / 64) as usize, p % 64);
            if let Some(word) = self.kept_bits.get_mut(w)
                && *word & (1 << b) != 0
            {
                *word &= !(1 << b);
                self.kept -= 1;
                taken += 1;
            }
        }
        taken
    }

    fn address(&self, page: u32) -> usize {
        self.base + page as usize * PAGE
    }

    /// The arena page of `address`, if it lies in the arena.
    fn page_of(&self, address: usize) -> Option<u32> {
        let off = address.checked_sub(self.base)?;
        let page = (off / PAGE) as u32;
        (page < self.pages).then_some(page)
    }

    /// Whether a storage read still writes the block of 2^`order` pages at
    /// `page`. Each ask walks the storage requests under the scheduler's
    /// lock, with this allocator's held: counted, with its time.
    fn written(&self, page: u32, order: usize) -> bool {
        Self::written_at(self.base, page, order)
    }

    fn written_at(base: usize, page: u32, order: usize) -> bool {
        let Some(f) = IN_FLIGHT.get() else { return false };
        let started = std::time::Instant::now();
        let written = f(base + page as usize * PAGE, PAGE << order);
        add(IN_FLIGHT_ASKS, 1);
        add(IN_FLIGHT_NS, started.elapsed().as_nanos() as u64);
        written
    }

    /// A block nothing holds any more, its first `committed` pages
    /// committed, goes back to the free ones and its pages to the system,
    /// unless a storage read still writes it: then it rests as it is.
    fn give(&mut self, page: u32, order: usize, committed: u32) {
        if self.written(page, order) {
            self.resting.push((page, order, committed));
            add(RESTED, 1);
        } else {
            Self::let_go_at(self.base, &mut self.kept_bits, &mut self.kept, page, committed);
            self.buddy.give(page, order);
        }
    }

    /// The resting blocks whose reads are done go back to the free ones.
    fn settle(&mut self) {
        let base = self.base;
        let (resting, buddy, kept_bits, kept) =
            (&mut self.resting, &mut self.buddy, &mut self.kept_bits, &mut self.kept);
        settle_resting(
            resting,
            |page, order| Self::written_at(base, page, order),
            |page, order, committed| {
                Self::let_go_at(base, kept_bits, kept, page, committed);
                buddy.give(page, order);
            },
        );
    }

    /// Commits `pages` pages from `page`, which a hand-out takes from the
    /// free ones (none of them committed); false if the host refused.
    fn commit(&mut self, page: u32, pages: u32) -> bool {
        if self.all_kept(page, pages) {
            self.unkeep(page, pages);
            return true;
        }
        use windows_sys::Win32::System::Memory::{MEM_COMMIT, PAGE_READWRITE, VirtualAlloc};
        let _zone = larp_tracy::zone_fine!("streamed: arena pages committed");
        let started = std::time::Instant::now();
        let (at, len) = (self.address(page), pages as usize * PAGE);
        // SAFETY: inside the arena's reservation, which is ours.
        let done = unsafe { VirtualAlloc(at as *const _, len, MEM_COMMIT, PAGE_READWRITE) };
        add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if done.is_null() {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to commit pages of the arena; the hand-out is refused"
            );
            return false;
        }
        add(COMMITS, 1);
        let kept_taken = self.unkeep(page, pages);
        COMMITTED.fetch_add(len as u64 - u64::from(kept_taken) * PAGE as u64, Relaxed);
        true
    }

    fn decommit_at(base: usize, page: u32, pages: u32) {
        use windows_sys::Win32::System::Memory::{MEM_DECOMMIT, VirtualFree};
        let _zone = larp_tracy::zone_fine!("streamed: arena pages decommitted");
        let started = std::time::Instant::now();
        let (at, len) = (base + page as usize * PAGE, pages as usize * PAGE);
        // SAFETY: pages of the arena's reservation that nothing is handed
        // out in and no storage read writes (`give`, `settle`).
        let done = unsafe { VirtualFree(at as *mut _, len, MEM_DECOMMIT) } != 0;
        add(SYSTEM_NS, started.elapsed().as_nanos() as u64);
        if !done {
            tracing::error!(
                at = format_args!("{at:#x}"),
                len = format_args!("{len:#x}"),
                error = std::io::Error::last_os_error().to_string(),
                "streamed memory: the host refused to decommit pages of the arena; they stay committed"
            );
            return;
        }
        add(DECOMMITS, 1);
        COMMITTED.fetch_sub(len as u64, Relaxed);
    }

    /// A block that holds `bytes`, handed out as `kind`: it counts `bytes`
    /// (a multiple of 64 KiB).
    fn block(&mut self, bytes: u64, kind: Kind) -> Option<usize> {
        let order = order_for(bytes);
        self.settle();
        let Some(page) = self.buddy.take(order) else {
            add(REFUSED_ROOM, 1);
            refused_any();
            return None;
        };
        let committed = (round64k(bytes) / PAGE as u64) as u32;
        if !self.commit(page, committed) {
            self.buddy.give(page, order);
            add(REFUSED_ROOM, 1);
            refused_any();
            return None;
        }
        self.blocks.insert(page, Block { order: order as u8, kind, committed });
        self.counted += round64k(bytes);
        Some(self.address(page))
    }

    /// Gives back the block at `address` that was handed out as `kind` for
    /// `bytes`: its bytes counted, or None (said) if no such block is live.
    fn unblock(&mut self, address: usize, bytes: u64, kind: Kind, what: &str) -> Option<Block> {
        let page = self.page_of(address).filter(|&p| self.address(p) == address);
        let Some((page, b)) = page.and_then(|p| Some((p, *self.blocks.get(&p)?))) else {
            breach(format_args!("{what}: {address:#x}+{bytes:#x} is no block handed out; nothing is given back"));
            return None;
        };
        if b.kind != kind || (PAGE << b.order) < round64k(bytes) as usize {
            breach(format_args!(
                "{what}: {address:#x}+{bytes:#x} does not match the block handed out there ({:?}, {:#x} bytes); \
                 nothing is given back",
                b.kind,
                PAGE << b.order
            ));
            return None;
        }
        crate::pieces::released(address, PAGE << b.order);
        self.blocks.remove(&page);
        self.give(page, b.order as usize, b.committed);
        self.counted = self.counted.saturating_sub(round64k(bytes));
        // The buffers whose memory lies in it have their pieces released, and the
        // ray-tracing structures named in it end.
        crate::rt::released(address, PAGE << b.order);
        Some(b)
    }

    fn index(&mut self, page: u32, s: Small, on: bool) {
        let run = if s.used == u16::MAX { 0 } else { longest_free(s.used).1 } as usize;
        if run == 0 {
            return;
        }
        let set = &mut self.runs[usize::from(s.gpu)][run];
        if on {
            set.insert(page);
        } else {
            set.remove(&page);
        }
    }

    fn set_small(&mut self, page: u32, s: Small) {
        if let Some(old) = self.small.insert(page, s) {
            self.index(page, old, false);
        }
        self.index(page, s, true);
    }

    /// `n` slots (1 to 16) in a small page of the class, from an existing
    /// page if one has them; a new page adds 64 KiB to the title's count,
    /// if that fits within the budget.
    fn slots(&mut self, t: &Locked, n: u32, gpu: bool) -> Option<usize> {
        if n <= 15 {
            let found = (n as usize..=16)
                .filter_map(|run| self.runs[usize::from(gpu)][run].first().copied())
                .min();
            if let Some(page) = found {
                let mut s = self.small[&page];
                let slot = first_fit(s.used, n).expect("a page indexed by its longest free run has it");
                s.used |= (((1u32 << n) - 1) as u16) << slot;
                self.set_small(page, s);
                return Some(self.address(page) + slot as usize * SLOT);
            }
        }
        if !t.allows(PAGE as u64) {
            return None;
        }
        self.settle();
        let Some(page) = self.buddy.take(0) else {
            add(REFUSED_ROOM, 1);
            refused_any();
            return None;
        };
        if !self.commit(page, 1) {
            self.buddy.give(page, 0);
            add(REFUSED_ROOM, 1);
            refused_any();
            return None;
        }
        t.set_used(t.used() + PAGE as u64);
        self.counted += PAGE as u64;
        self.set_small(page, Small { gpu, used: ((1u32 << n) - 1) as u16 });
        add(SMALL_PAGES, 1);
        Some(self.address(page))
    }

    /// Gives back `n` slots from `address` (the title's
    /// `xmem_pager_free_small`): a page handed out as a one-page block
    /// becomes a small page first, all of its slots handed out; a small page
    /// emptied goes back, and takes 64 KiB from the title's count. Returns the
    /// resulting contiguous free slot run on the touched small-page class.
    fn unslot(&mut self, t: &Locked, address: usize, n: u32, what: &str) -> FreedSlots {
        let Some(page) = self.page_of(address) else {
            breach(format_args!("{what}: {address:#x} is outside the arena; nothing is given back"));
            return FreedSlots::default();
        };
        let slot = ((address - self.address(page)) / SLOT) as u32;
        if n == 0 || slot + n > 16 || address % SLOT != 0 {
            breach(format_args!(
                "{what}: {n} slots from {address:#x} do not lie in one small page; nothing is given back"
            ));
            return FreedSlots::default();
        }
        if !self.small.contains_key(&page) {
            match self.blocks.get(&page) {
                Some(b) if b.order == 0 => {
                    let gpu = b.kind == Kind::Gpu;
                    self.blocks.remove(&page);
                    // Its 64 KiB stay counted, as the small page's.
                    self.set_small(page, Small { gpu, used: u16::MAX });
                    add(MADE_SMALL, 1);
                }
                _ => {
                    breach(format_args!(
                        "{what}: {n} slots from {address:#x}, a page that is no small page; nothing is given back"
                    ));
                    return FreedSlots::default();
                }
            }
        }
        let mut s = self.small[&page];
        let mask = (((1u32 << n) - 1) as u16) << slot;
        if s.used & mask != mask {
            breach(format_args!(
                "{what}: {n} slots from {address:#x}, of which some were not handed out (page {:#06x}); nothing is \
                 given back",
                s.used
            ));
            return FreedSlots::default();
        }
        crate::pieces::released(address, (n as usize) << 12);
        crate::rt::released(address, (n as usize) << 12);
        s.used &= !mask;
        if s.used != 0 {
            self.set_small(page, s);
            return FreedSlots::single(s.gpu, longest_free(s.used).1);
        }
        self.index(page, self.small[&page], false);
        self.small.remove(&page);
        self.give(page, 0, 1);
        t.set_used(t.used().wrapping_sub(PAGE as u64));
        self.counted = self.counted.saturating_sub(PAGE as u64);
        add(SMALL_EMPTIED, 1);
        // The title's pager unmaps it for both processors.
        let at = self.address(page);
        crate::texevents::unmapped(at, PAGE);
        FreedSlots::single(s.gpu, MAX_REUSABLE_SLOTS as u32)
    }
}

/// A chunk of a resource map, 24 bytes from +16: `{source, destination,
/// size}`; the virtual chunks first.
///
/// # Safety
/// `map` is a live resource map with at least `i + 1` chunks.
unsafe fn chunk(map: *mut u8, i: usize) -> *mut u64 {
    // SAFETY: by the contract.
    unsafe { map.add(16 + 24 * i).cast::<u64>() }
}

/// Maximum contiguous slot run that can fit inside an already-charged small
/// page. A 16-slot request (`61441` bytes) always needs a fresh 64 KiB page
/// and therefore waits on [`BUDGET_FREE`] rather than slot releases.
const MAX_REUSABLE_SLOTS: usize = 15;
const REFUSAL_KINDS: usize = 1 + 2 * MAX_REUSABLE_SLOTS;

/// Largest contiguous free slot run left in a small page touched by
/// [`free_map`], split by CPU (`gpu = false`) and GPU (`gpu = true`) class.
#[derive(Clone, Copy, Default)]
struct FreedSlots {
    cpu_run: u32,
    gpu_run: u32,
}

impl FreedSlots {
    fn single(gpu: bool, run: u32) -> Self {
        if gpu {
            Self { cpu_run: 0, gpu_run: run }
        } else {
            Self { cpu_run: run, gpu_run: 0 }
        }
    }

    fn merge(&mut self, other: Self) {
        self.cpu_run = self.cpu_run.max(other.cpu_run);
        self.gpu_run = self.gpu_run.max(other.gpu_run);
    }
}

/// Generation and condvar family woken by [`free_map`] after releasing the
/// title's pager lock (`larpcity/larp#3746`).
struct FreeSignal<const N: usize> {
    generations: [AtomicU64; N],
    waiters: [AtomicUsize; N],
    wait: (Mutex<u64>, Condvar),
}

impl<const N: usize> FreeSignal<N> {
    const fn new() -> Self {
        Self {
            generations: [const { AtomicU64::new(0) }; N],
            waiters: [const { AtomicUsize::new(0) }; N],
            wait: (Mutex::new(0), Condvar::new()),
        }
    }

    fn epoch(&self, idx: usize) -> u64 {
        self.generations[idx].load(Ordering::Acquire)
    }

    fn notify_up_to(&self, count: usize) {
        let limit = count.min(N);
        if limit == 0 {
            return;
        }
        let mut last = 0u64;
        for g in &self.generations[..limit] {
            last = g.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        }
        if self.waiters[..limit].iter().any(|w| w.load(Ordering::SeqCst) != 0) {
            let mut guard = self.wait.0.lock().unwrap_or_else(|e| e.into_inner());
            *guard = last;
            self.wait.1.notify_all();
        }
    }

    fn wait_timeout_with_hook(
        &self,
        idx: usize,
        epoch: u64,
        backoff: Duration,
        on_enter_wait: impl FnOnce(),
    ) {
        let guard = self.wait.0.lock().unwrap_or_else(|e| e.into_inner());
        let waiter = WaiterGuard::enter(&self.waiters[idx]);
        if self.generations[idx].load(Ordering::SeqCst) == epoch {
            on_enter_wait();
            let (guard, _) = self
                .wait
                .1
                .wait_timeout_while(guard, backoff, |_| self.generations[idx].load(Ordering::Acquire) == epoch)
                .unwrap_or_else(|e| e.into_inner());
            drop(waiter);
            drop(guard);
        } else {
            drop(waiter);
            drop(guard);
        }
    }
}

static BUDGET_FREE: FreeSignal<1> = FreeSignal::new();
static CPU_SLOT_FREE: FreeSignal<MAX_REUSABLE_SLOTS> = FreeSignal::new();
static GPU_SLOT_FREE: FreeSignal<MAX_REUSABLE_SLOTS> = FreeSignal::new();

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RefusalKind {
    Budget,
    CpuSlots(u32),
    GpuSlots(u32),
}

impl RefusalKind {
    fn for_failed_chunk(size: u64, gpu: bool) -> Self {
        if size >= BIG {
            return Self::Budget;
        }
        let slots = slots_for(size);
        if slots > MAX_REUSABLE_SLOTS as u32 {
            return Self::Budget;
        }
        if gpu { Self::GpuSlots(slots) } else { Self::CpuSlots(slots) }
    }

    fn slot_index(n: u32) -> usize {
        (n as usize).saturating_sub(1).min(MAX_REUSABLE_SLOTS - 1)
    }

    fn spin_index(self) -> usize {
        match self {
            Self::Budget => 0,
            Self::CpuSlots(n) => 1 + Self::slot_index(n),
            Self::GpuSlots(n) => 1 + MAX_REUSABLE_SLOTS + Self::slot_index(n),
        }
    }

    fn epoch(self) -> u64 {
        match self {
            Self::Budget => BUDGET_FREE.epoch(0),
            Self::CpuSlots(n) => CPU_SLOT_FREE.epoch(Self::slot_index(n)),
            Self::GpuSlots(n) => GPU_SLOT_FREE.epoch(Self::slot_index(n)),
        }
    }

    fn wait_timeout_with_hook(self, epoch: u64, backoff: Duration, on_enter_wait: impl FnOnce()) {
        match self {
            Self::Budget => BUDGET_FREE.wait_timeout_with_hook(0, epoch, backoff, on_enter_wait),
            Self::CpuSlots(n) => {
                CPU_SLOT_FREE.wait_timeout_with_hook(Self::slot_index(n), epoch, backoff, on_enter_wait)
            }
            Self::GpuSlots(n) => {
                GPU_SLOT_FREE.wait_timeout_with_hook(Self::slot_index(n), epoch, backoff, on_enter_wait)
            }
        }
    }
}

const REFUSAL_SPIN_THRESHOLD: u32 = 16;
const REFUSAL_YIELD_THRESHOLD: u32 = 64;

#[derive(Debug, PartialEq, Eq)]
enum RefusalBackoff {
    Spin,
    Yield,
    Sleep(Duration),
}

fn refusal_backoff(streak: u32) -> RefusalBackoff {
    match streak {
        ..=REFUSAL_SPIN_THRESHOLD => RefusalBackoff::Spin,
        ..=REFUSAL_YIELD_THRESHOLD => RefusalBackoff::Yield,
        _ => RefusalBackoff::Sleep(Duration::from_millis(1)),
    }
}

fn notify_freed(freed_budget: bool, freed_slots: FreedSlots) {
    if freed_budget {
        BUDGET_FREE.notify_up_to(1);
        CPU_SLOT_FREE.notify_up_to(MAX_REUSABLE_SLOTS);
        GPU_SLOT_FREE.notify_up_to(MAX_REUSABLE_SLOTS);
    } else {
        CPU_SLOT_FREE.notify_up_to(freed_slots.cpu_run as usize);
        GPU_SLOT_FREE.notify_up_to(freed_slots.gpu_run as usize);
    }
}

#[derive(Clone, Copy, Default)]
struct RefusalSpin {
    epoch: u64,
    streak: u32,
}

thread_local! {
    static REFUSAL_SPIN: std::cell::RefCell<[RefusalSpin; REFUSAL_KINDS]> = const {
        std::cell::RefCell::new([RefusalSpin { epoch: 0, streak: 0 }; REFUSAL_KINDS])
    };
    static REFUSAL_SPIN_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn reset_refusal_spin() {
    if REFUSAL_SPIN_ACTIVE.replace(false) {
        REFUSAL_SPIN.with(|cell| {
            for spin in cell.borrow_mut().iter_mut() {
                spin.streak = 0;
            }
        });
    }
}

struct WaiterGuard<'a>(&'a AtomicUsize);

impl<'a> WaiterGuard<'a> {
    fn enter(waiters: &'a AtomicUsize) -> Self {
        waiters.fetch_add(1, Ordering::SeqCst);
        Self(waiters)
    }
}

impl Drop for WaiterGuard<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// Count consecutive refusals of this kind since the last success or free.
fn note_refusal(kind: RefusalKind, epoch: u64) -> u32 {
    let idx = kind.spin_index();
    let streak = REFUSAL_SPIN.with(|cell| {
        let mut spins = cell.borrow_mut();
        let spin = &mut spins[idx];
        if spin.streak == 0 || spin.epoch != epoch {
            spin.epoch = epoch;
            spin.streak = 1;
        } else {
            spin.streak = spin.streak.saturating_add(1);
        }
        spin.streak
    });
    REFUSAL_SPIN_ACTIVE.set(true);
    streak
}

/// Throttles tight title streaming spin-loops that hammer [`alloc_map`] after
/// the pool budget or arena room is exhausted. Must be called AFTER dropping
/// [`Locked`] and [`state()`].
#[cfg(test)]
fn backoff_refusal_with_hook(kind: RefusalKind, backoff: Duration, on_enter_wait: impl FnOnce()) {
    if backoff.is_zero() {
        return;
    }
    let epoch = kind.epoch();
    if note_refusal(kind, epoch) > REFUSAL_SPIN_THRESHOLD {
        kind.wait_timeout_with_hook(epoch, backoff, on_enter_wait);
    }
}

#[cfg(test)]
fn backoff_refusal_with(kind: RefusalKind, backoff: Duration) {
    backoff_refusal_with_hook(kind, backoff, || {});
}

/// Keep the short burst and yield from RussianSanta12's larpcity/larp#6659.
/// Sleep only on sustained pressure, after releasing both locks.
fn backoff_refusal(kind: RefusalKind) {
    match refusal_backoff(note_refusal(kind, kind.epoch())) {
        RefusalBackoff::Spin => {}
        RefusalBackoff::Yield => std::thread::yield_now(),
        RefusalBackoff::Sleep(delay) => std::thread::sleep(delay),
    }
}

/// In place of `xmem_pager_alloc_resource_map(cmds, map)`: every chunk of
/// the map gets its memory (the destination of each written in the map,
/// the map's base the first chunk's), or none does. True if they did.
///
/// In the title's streaming pause the map is decided as a whole as it
/// starts ([`Locked::lend`]): a look that lowers the card's room while its
/// chunks are handed out holds the budget as it ends, so the map stands past
/// that room by at most its own size (the module's "The loan").
///
/// # Safety
/// `map` is the title's resource map (`virtual_count` at +0,
/// `physical_count` at +1, the base at +8, the chunks from +16), alive and
/// the caller's for the call.
pub unsafe fn alloc_map(map: *mut u8) -> bool {
    let t = Locked::take();
    let mut g = state();
    let Some(st) = g.as_mut() else {
        breach(format_args!("a resource map's hand-out before the arena was opened; it is refused"));
        return false;
    };
    // SAFETY: the caller's map, with the title's lock held.
    let result = unsafe { alloc_map_locked_inner(&t, st, map) };
    drop(g);
    drop(t);
    match result {
        Ok(()) => {
            reset_refusal_spin();
            true
        }
        Err(kind) => {
            backoff_refusal(kind);
            false
        }
    }
}

/// Allocates a resource map while the title's lock and allocator state are held.
///
/// # Safety
/// As [`alloc_map`].
#[cfg(test)]
unsafe fn alloc_map_locked(t: &Locked, st: &mut State, map: *mut u8) -> bool {
    // SAFETY: as [`alloc_map`].
    unsafe { alloc_map_locked_inner(t, st, map) }.is_ok()
}

/// Allocates a resource map while the title's lock and allocator state are held,
/// returning the refusal kind on failure so [`alloc_map`] can back off after
/// releasing all locks.
///
/// # Safety
/// As [`alloc_map`].
unsafe fn alloc_map_locked_inner(t: &Locked, st: &mut State, map: *mut u8) -> Result<(), RefusalKind> {
    // SAFETY: the map's header and chunks, by the contract.
    let (virtuals, physicals) = unsafe { (usize::from(map.read()), usize::from(map.add(1).read())) };
    let count = virtuals + physicals;
    // SAFETY: as above.
    let size = |i: usize| unsafe { chunk(map, i).add(2).read_unaligned() };
    let mut blocks = 0u64;
    for i in 0..count {
        let s = size(i);
        if s >= BIG {
            let Some(total) = s
                .checked_add(0xFFFF)
                .and_then(|rounded| blocks.checked_add(rounded & !0xFFFF))
            else {
                t.starve();
                add(REFUSED_BUDGET, 1);
                refused_for_budget();
                return Err(RefusalKind::Budget);
            };
            blocks = total;
        }
    }
    if !t.allows(blocks) {
        return Err(RefusalKind::Budget);
    }
    t.set_used(t.used() + blocks);
    let mut done = 0;
    for i in 0..count {
        #[cfg(test)]
        tests::at_chunk(i);
        let s = size(i);
        let gpu = i >= virtuals;
        let at = if s < BIG {
            st.slots(t, slots_for(s), gpu)
        } else {
            st.block(round64k(s), if gpu { Kind::Gpu } else { Kind::Cpu })
        };
        let Some(at) = at else { break };
        // SAFETY: the current chunk belongs to the caller's live map.
        unsafe { chunk(map, i).add(1).write_unaligned(at as u64) };
        done += 1;
    }
    if done < count {
        let refusal_kind = RefusalKind::for_failed_chunk(size(done), done >= virtuals);
        for i in (0..done).rev() {
            let s = size(i);
            // SAFETY: as above.
            let at = unsafe { chunk(map, i).add(1).read_unaligned() } as usize;
            if s < BIG {
                let _ = st.unslot(t, at, slots_for(s), "a refused map's hand-out back");
            } else {
                let kind = if i >= virtuals { Kind::Gpu } else { Kind::Cpu };
                let _ = st.unblock(at, round64k(s), kind, "a refused map's hand-out back");
            }
        }
        t.set_used(t.used() - blocks);
        add(REFUSED_MAPS, 1);
        return Err(refusal_kind);
    }
    for i in 0..count {
        let s = size(i);
        let gpu = i >= virtuals;
        if s >= BIG {
            add(if gpu { BLOCKS_GPU } else { BLOCKS_CPU }, 1);
        } else {
            add(if gpu { SLOTS_GPU } else { SLOTS_CPU }, 1);
        }
    }
    t.peak();
    // SAFETY: as above; the title's map takes its first chunk's address as
    // its base (whatever +24 holds when the map is empty).
    unsafe { map.add(8).cast::<u64>().write_unaligned(map.add(24).cast::<u64>().read_unaligned()) };
    Ok(())
}

/// The slots of a small chunk of `size` bytes; a chunk of no bytes takes
/// one, so that its address is its own.
fn slots_for(size: u64) -> u32 {
    (size.wrapping_add(4095) >> 12).clamp(1, 16) as u32
}

/// In place of `xmem_pager_free_resource_map(cmds, map)`: the map's chunks
/// go back, but with a page count at +2 (`small_pages`) the last virtual
/// chunk keeps its first `small_pages` slots (as a small page), and the
/// title's loop then walks one chunk fewer from the first.
///
/// # Safety
/// As [`alloc_map`].
pub unsafe fn free_map(map: *mut u8) {
    let t = Locked::take();
    // SAFETY: the map's header, by the contract.
    let (mut virtuals, physicals, kept) =
        unsafe { (usize::from(map.read()), usize::from(map.add(1).read()), map.add(2).cast::<u16>().read_unaligned()) };
    // SAFETY: the map's chunks.
    let field = |i: usize, f: usize| unsafe { chunk(map, i).add(f).read_unaligned() };
    let mut g = state();
    let Some(st) = g.as_mut() else {
        breach(format_args!("a resource map's release before the arena was opened; nothing is given back"));
        return;
    };
    let used_before = t.used();
    let mut freed_slots = FreedSlots::default();
    // The first physical chunk, as the header says.
    let first_physical = virtuals;
    if kept != 0 && virtuals != 0 {
        let i = virtuals - 1;
        let (at, size) = (field(i, 1) as usize, field(i, 2));
        freed_slots.merge(trim(st, &t, at, size, kept));
        virtuals -= 1;
    } else if kept != 0 {
        breach(format_args!("a map with a page count and no virtual chunk; the count is not read"));
    }
    if kept != 0 && physicals != 0 {
        breach(format_args!(
            "a map with a page count and {physicals} physical chunks: the title's release walks its chunks from the \
             first to one before the last, as here"
        ));
    }
    for i in 0..virtuals + physicals {
        let (at, size) = (field(i, 1) as usize, field(i, 2));
        let gpu = i >= first_physical;
        if size < BIG {
            freed_slots.merge(st.unslot(&t, at, slots_for(size), "a map's small chunk"));
            add(if gpu { FREED_SLOTS_GPU } else { FREED_SLOTS_CPU }, 1);
            continue;
        }
        let bytes = round64k(size);
        if st.unblock(at, bytes, if gpu { Kind::Gpu } else { Kind::Cpu }, "a map's chunk").is_none() {
            continue;
        }
        t.set_used(t.used().wrapping_sub(bytes));
        add(if gpu { FREED_GPU } else { FREED_CPU }, 1);
        if gpu {
            crate::texevents::unmapped(at, bytes as usize);
        }
    }
    let freed_budget = t.used() < used_before;
    drop(g);
    drop(t);
    notify_freed(freed_budget, freed_slots);
}

/// The trim of the chunk at `at`, `size` bytes, to its first `kept` slots
/// (the title's release of a map with a page count): the 64 KiB pages past
/// the kept slots' go back (and leave the title's count), and the kept
/// slots' last page becomes a small page whose slots past them go back.
/// Returns any resulting free slot run on the touched small-page class.
fn trim(st: &mut State, t: &Locked, at: usize, size: u64, kept: u16) -> FreedSlots {
    add(TRIMS, 1);
    let keep = (u64::from(kept) << 12).wrapping_add(0xFFFF) & 0x1FFF_0000;
    let gone = (size.wrapping_add(4095) & !0xFFFF).wrapping_sub(keep);
    if size >= BIG {
        let Some(page) = st.page_of(at).filter(|&p| st.address(p) == at) else {
            breach(format_args!("a trim of {at:#x}+{size:#x}, which is no block; nothing is given back"));
            return FreedSlots::default();
        };
        let Some(b) = st.blocks.get(&page).copied() else {
            breach(format_args!("a trim of {at:#x}+{size:#x}, which is no block; nothing is given back"));
            return FreedSlots::default();
        };
        if b.order != 0 || gone != 0 {
            // The title's trim writer trims chunks of at most 64 KiB, which
            // are one page.
            breach(format_args!(
                "a trim of {at:#x}+{size:#x} to {kept} slots, a block of {} pages: not a shape the title makes; the \
                 chunk is kept whole",
                1u32 << b.order
            ));
            return FreedSlots::default();
        }
        if kept & 0xF != 0 {
            return st.unslot(t, at + (usize::from(kept) << 12), 16 - u32::from(kept & 0xF), "a trim");
        }
        return FreedSlots::default();
    }
    // A chunk of slots: the slots past the kept ones go back. Under 61441
    // bytes the title's own arithmetic would also give back a range of
    // pages that is not there (its 64 KiB rounding of the size is 0 and of
    // the kept slots is not).
    if gone != 0 {
        breach(format_args!(
            "a trim of the small chunk {at:#x}+{size:#x} to {kept} slots, which the title's release would mishandle; \
             its slots past those go back"
        ));
    }
    let n = slots_for(size);
    if u32::from(kept) < n {
        return st.unslot(t, at + (usize::from(kept) << 12), n - u32::from(kept), "a trim of a small chunk");
    }
    FreedSlots::default()
}

/// Something the allocator was asked that does not match what it holds:
/// said loudly (the first [`SAID`] of them), counted for the report.
fn breach(what: std::fmt::Arguments) {
    const SAID: u64 = 64;
    let n = BREACHES.fetch_add(1, Relaxed);
    if n < SAID {
        tracing::error!("streamed memory: {what} (an invariant of the allocator broken; {} so far)", n + 1);
    } else if n == SAID {
        tracing::error!("streamed memory: further broken invariants are counted in the report only");
    }
}

// Per-frame counts.
const BLOCKS_CPU: usize = 0;
const BLOCKS_GPU: usize = 1;
const SLOTS_CPU: usize = 2;
const SLOTS_GPU: usize = 3;
const FREED_CPU: usize = 5;
const FREED_GPU: usize = 6;
const FREED_SLOTS_CPU: usize = 7;
const FREED_SLOTS_GPU: usize = 8;
const SMALL_PAGES: usize = 10;
const SMALL_EMPTIED: usize = 11;
const MADE_SMALL: usize = 12;
const TRIMS: usize = 13;
const REFUSED_BUDGET: usize = 14;
const REFUSED_MAPS: usize = 15;
const REFUSED_ROOM: usize = 16;
const RESTED: usize = 21;
const COMMITS: usize = 22;
const DECOMMITS: usize = 23;
/// Nanoseconds in the system's commits and decommits.
const SYSTEM_NS: usize = 24;
/// Asks whether a storage read writes a block ([`State::written`]), and
/// the nanoseconds in them.
const IN_FLIGHT_ASKS: usize = 25;
const IN_FLIGHT_NS: usize = 26;
const COUNTS: usize = 27;

static FRAME: [AtomicU64; COUNTS] = [const { AtomicU64::new(0) }; COUNTS];
static BREACHES: AtomicU64 = AtomicU64::new(0);
/// Bytes of the arena committed now.
static COMMITTED: AtomicU64 = AtomicU64::new(0);

fn add(i: usize, n: u64) {
    FRAME[i].fetch_add(n, Relaxed);
}
// ---------------------------------------------------------------------------
// The streaming pressure's figures and the elastic budget.
// (LarpCity PR #5691.)
//
// Refusals are counted twice: per reason above, and here as totals since
// the start that never reset, so a reader takes differences (`crate::cardmem`
// `pressure_tick`).

/// Count disjoint causes. A failure racing a sample belongs to this
/// frame or the next, never both, even if only one frame grows the pool.
static REFUSED_FOR_BUDGET: AtomicU64 = AtomicU64::new(0);
static REFUSED_FOR_SPACE: AtomicU64 = AtomicU64::new(0);

fn refused_any() {
    REFUSED_FOR_SPACE.fetch_add(1, Relaxed);
}

fn refused_for_budget() {
    REFUSED_FOR_BUDGET.fetch_add(1, Relaxed);
}

/// The title's pool use and budget, in bytes; read without its lock, for
/// the pressure.
fn title_use() -> (u64, u64) {
    let t = title();
    // SAFETY: the title's counters, eight bytes each in its image.
    unsafe { ((t.used as *const u64).read_volatile(), (t.budget as *const u64).read_volatile()) }
}

/// Cumulative budget and space refusals, pool use and budget in bytes. `None`
/// before the arena is open (the title's counters are not known yet).
pub(crate) fn pressure_sample() -> Option<(u64, u64, u64, u64)> {
    if ARENA[1].load(Relaxed) == 0 {
        return None;
    }
    let (used, budget) = title_use();
    Some((REFUSED_FOR_BUDGET.load(Relaxed), REFUSED_FOR_SPACE.load(Relaxed), used, budget))
}

// ---------------------------------------------------------------------------
// The elastic budget.
//
// The pool budget the title runs with is its own; a new scene asks for more
// at once, while the old one's memory is still held. At the budget the
// title's pager refuses, and the title retries until its own fit has let the
// old scene go. So while the title is refused for the budget and the card
// has room under its target, the budget rises by [`ELASTIC_STEP`] a frame,
// up to the arena (within which hand-outs come), and once the refusals have
// stopped for [`ELASTIC_CALM`] frames, or the card is past its target, it
// goes back down by a step a frame toward the title's own, never under what
// the pool holds then: a budget lowered under the pool's use had the title
// retry tens of thousands of times a frame and shed slowly
// (`crate::cardmem` module comment), one at its use refuses only what is
// new, as at any budget.
//
// The card's use counts the free space in the texture heaps
// (`crate::texheap`), which the pool's next textures are placed in before
// any heap is made. That room, less the allocator's one spare heap, counts
// as room under the target.

/// The title's own pool budget, and the most the elastic one rises to (the
/// arena's size where it is larger); 0: the arena is not open, nothing moves.
static ELASTIC_BASE: AtomicU64 = AtomicU64::new(0);
static ELASTIC_MOST: AtomicU64 = AtomicU64::new(0);
/// Frames since a budget refusal.
static ELASTIC_CALM_FRAMES: AtomicU64 = AtomicU64::new(0);
const ELASTIC_STEP: u64 = 32 << 20;
const ELASTIC_CALM: u64 = 300;

/// Arms the elastic budget when the arena of `arena` bytes opens: the
/// title's own pool budget is the floor, the arena's size the ceiling
/// where it is larger (else nothing moves).
fn elastic_arm(arena: u64) {
    // SAFETY: the title's pool budget, eight bytes in its image; read
    // without its lock, for the elastic budget's bounds.
    let own = unsafe { (title().budget as *const u64).read_volatile() };
    ELASTIC_BASE.store(own, Relaxed);
    ELASTIC_MOST.store(own.max(arena), Relaxed);
}

/// The elastic budget's next value: `budget` now, `base` and `most` its
/// bounds, the pool's use `used`, refusals for the budget this frame,
/// `calm` frames without any, and the card's use against its target, of it
/// `room` free in the texture heaps for the pool's next textures.
/// If growth cannot use that room, being over target takes precedence
/// over continued refusals.
#[allow(clippy::too_many_arguments)]
fn elastic_next(
    budget: u64,
    base: u64,
    most: u64,
    used: u64,
    refused: u64,
    calm: u64,
    card: u64,
    room: u64,
    target: u64,
) -> u64 {
    // Hold at the ceiling while a step still fits. Falling through there
    // would shrink and then regrow on identical samples above target.
    if refused > 0 && card.saturating_sub(room) + ELASTIC_STEP <= target && budget <= most {
        return budget.saturating_add(ELASTIC_STEP).min(most);
    }
    if budget > base && ((refused == 0 && calm >= ELASTIC_CALM) || card > target) {
        // Never under the pool's use, rounded up to a step.
        let floor = base.max(used.div_ceil(ELASTIC_STEP) * ELASTIC_STEP);
        return budget.saturating_sub(ELASTIC_STEP).max(floor).min(budget);
    }
    budget
}

/// One frame's step of the elastic budget (comment above), with the card's
/// use, the free space in the texture heaps and the target: the new budget
/// if it moved.
pub(crate) fn elastic_tick(card: u64, room: u64, target: u64, refused: u64) -> Option<u64> {
    let base = ELASTIC_BASE.load(Relaxed);
    if base == 0 || ARENA[1].load(Relaxed) == 0 {
        return None;
    }
    let calm = if refused > 0 {
        ELASTIC_CALM_FRAMES.store(0, Relaxed);
        0
    } else {
        ELASTIC_CALM_FRAMES.fetch_add(1, Relaxed) + 1
    };
    let most = ELASTIC_MOST.load(Relaxed);
    let next = |used, budget| elastic_next(budget, base, most, used, refused, calm, card, room, target);
    let (used, budget) = title_use();
    if next(used, budget) == budget {
        return None;
    }
    apply_elastic_step(&Locked::take(), next)
}

// The unlocked sample only avoids taking the lock on steady frames.
// An allocation can have used the last step while this thread waited.
fn apply_elastic_step(l: &Locked<'_>, step: impl FnOnce(u64, u64) -> u64) -> Option<u64> {
    let budget = l.budget();
    let next = step(l.used(), budget);
    if next == budget {
        return None;
    }
    // SAFETY: the title's pool budget, eight bytes in its image, written
    // under its lock as its pager reads it.
    unsafe { (l.0.budget as *mut u64).write_volatile(next) };
    Some(next)
}

/// The allocator's frame line, in every build, beside the line of changes
/// of title memory's mapping (`crate::host`).
pub(crate) fn line(frames: f64) {
    if ARENA[1].load(Relaxed) == 0 {
        return;
    }
    let c: [f64; COUNTS] = std::array::from_fn(|i| FRAME[i].swap(0, Relaxed) as f64 / frames);
    let (counted, resting) = state().as_ref().map_or((0, 0), |s| (s.counted, s.resting.len()));
    let t = title();
    // SAFETY: the title's counters, eight bytes each in its image; read
    // without its lock, for the log.
    let (used, budget) =
        unsafe { ((t.used as *const u64).read_volatile(), (t.budget as *const u64).read_volatile()) };
    let mb = |b: u64| b as f64 / (1 << 20) as f64;
    let (textures, texture_bytes, texture_pages) =
        crate::texevents::placed_in(ARENA[0].load(Relaxed) as u64, ARENA[1].load(Relaxed) as u64);
    tracing::debug!(
        "streamed memory per frame (the layer's allocator): handed out {:.1} CPU blocks, {:.1} GPU blocks, {:.1} CPU \
         slot runs, {:.1} GPU slot runs ({:.1} new small pages); given back {:.1} CPU blocks, {:.1} GPU blocks, \
         {:.1} CPU slot runs, {:.1} GPU slot runs ({:.1} small pages emptied, {:.2} trims, {:.2} blocks made small \
         pages); refused {:.2} for the budget, {:.2} maps undone, {:.2} for room in the arena; blocks given back \
         under a read {:.2} (resting now {}); now in use {:.1} MB by its count, {:.1} MB by the title's \
         (g_mem_stream_pool_used, budget {:.1} MB), arena committed {:.1} MB ({:.1} commits and {:.1} decommits a \
         frame, {:.3} ms in them); {:.1} asks whether a storage read writes a block, {:.3} ms in them; \
         textures placed in it now {} of \
         {:.1} MB, {:.1} MB of that on pages that hold nothing else; loaded textures' pages given up to the system \
         since the start {:.1} MB; broken invariants since the start {}",
        c[BLOCKS_CPU],
        c[BLOCKS_GPU],
        c[SLOTS_CPU],
        c[SLOTS_GPU],
        c[SMALL_PAGES],
        c[FREED_CPU],
        c[FREED_GPU],
        c[FREED_SLOTS_CPU],
        c[FREED_SLOTS_GPU],
        c[SMALL_EMPTIED],
        c[TRIMS],
        c[MADE_SMALL],
        c[REFUSED_BUDGET],
        c[REFUSED_MAPS],
        c[REFUSED_ROOM],
        c[RESTED],
        resting,
        mb(counted),
        mb(used),
        mb(budget),
        mb(COMMITTED.load(Relaxed)),
        c[COMMITS],
        c[DECOMMITS],
        c[SYSTEM_NS] / 1e6,
        c[IN_FLIGHT_ASKS],
        c[IN_FLIGHT_NS] / 1e6,
        textures,
        mb(texture_bytes),
        mb(texture_pages),
        mb(crate::mips::given_up_bytes()),
        BREACHES.load(Relaxed),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_map_pool(mut budget: u64, pages: u32, test: impl FnOnce(&Locked, &mut State)) {
        use windows_sys::Win32::System::Memory::{
            MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree,
        };

        struct Arena(*mut std::ffi::c_void);
        impl Drop for Arena {
            fn drop(&mut self) {
                // SAFETY: the reservation made below, no longer in use.
                assert_ne!(unsafe { VirtualFree(self.0, 0, MEM_RELEASE) }, 0);
            }
        }
        // SAFETY: reserves a private arena; State commits only its pages.
        let arena = Arena(unsafe {
            VirtualAlloc(std::ptr::null(), pages as usize * PAGE, MEM_RESERVE, PAGE_READWRITE)
        });
        assert!(!arena.0.is_null());
        let (mut used, mut peak, mut starved) = (0u64, 0u64, 0u8);
        extern "system" fn unlock(_: usize) {}
        let title = Title {
            lock: 0,
            lock_fn: 0,
            unlock_fn: unlock as *const () as usize,
            used: (&raw mut used) as usize,
            budget: (&raw mut budget) as usize,
            starved: (&raw mut starved) as usize,
            peak: (&raw mut peak) as usize,
            categories: 0,
            pause: 0,
        };
        // This isolated pool has no concurrent users and needs no title lock.
        let t = Locked(&title);
        let mut st = State::new(arena.0 as usize, pages);
        test(&t, &mut st);
        assert!(t.used() <= t.budget());
        assert_eq!(t.used(), st.counted);
    }

    fn resource_map(virtuals: u8, sizes: &[u64]) -> Vec<u64> {
        let mut map = vec![0; 2 + 3 * sizes.len()];
        map[0] = u64::from(virtuals) | ((sizes.len() as u64 - u64::from(virtuals)) << 8);
        for (i, &size) in sizes.iter().enumerate() {
            map[4 + 3 * i] = size;
        }
        map
    }

    #[test]
    fn elastic_shrink_rechecks_allocations_under_the_title_lock() {
        let base = ELASTIC_STEP;
        let raised = base * 2;
        let step = |used, budget| elastic_next(budget, base, raised, used, 0, ELASTIC_CALM, 0, 0, raised);
        with_map_pool(raised, 1, |t, _| {
            assert_eq!(step(t.used(), t.budget()), base);
            // A hand-out crosses the proposed budget before the updater gets the lock.
            t.set_used(base + PAGE as u64);
            assert_eq!(apply_elastic_step(t, step), None);
            assert_eq!(t.budget(), raised);
            assert!(t.allows(0));
            t.set_used(0);
            assert_eq!(apply_elastic_step(t, step), Some(base));
            assert_eq!(t.budget(), base);
        });
    }

    #[test]
    fn elastic_shrinks_past_target_despite_refusals_and_stops_at_the_floor() {
        let step = ELASTIC_STEP;
        let base = 2 * step;
        let target = 10 * step;
        let next = |budget, used, card, room| elastic_next(budget, base, 6 * step, used, 1, 0, card, room, target);
        let used = base + 1;
        let raised = 5 * step;
        let over = target + 1;
        assert_eq!(next(raised, used, over, 0), 4 * step);
        assert_eq!(next(4 * step, used, over, 0), 3 * step);
        assert_eq!(next(3 * step, used, over, 0), 3 * step);
        assert_eq!(next(base, 0, over, 0), base);
        assert_eq!(next(raised, used, target, 0), raised);
        // Growth still takes precedence when a full step fits in reusable space.
        assert_eq!(next(raised, used, over, step), raised - step);
        let ceiling = next(raised, used, over, step + 1);
        assert_eq!(ceiling, raised + step);
        assert_eq!(next(ceiling, used, over, step + 1), ceiling);
        assert_eq!(next(ceiling, used, over, 0), raised);
    }

    #[test]
    fn sustained_refusal_sleep_is_bounded() {
        assert_eq!(refusal_backoff(16), RefusalBackoff::Spin);
        for count in [17, 64] {
            assert_eq!(refusal_backoff(count), RefusalBackoff::Yield);
        }
        for count in [65, 100_000, u32::MAX] {
            assert_eq!(refusal_backoff(count), RefusalBackoff::Sleep(Duration::from_millis(1)));
        }
    }

    #[test]
    fn the_elastic_budget_rises_for_a_scene_while_the_card_has_room_and_never_drops_under_the_use() {
        // (LarpCity PR #5691: the elastic budget.)
        const MB: u64 = 1 << 20;
        let (base, most) = (2400 * MB, 3968 * MB);
        let target = 4899 * MB;
        // Refused at the budget, the card with room: one step up a frame.
        assert_eq!(elastic_next(base, base, most, base, 500, 0, 2700 * MB, 0, target), base + ELASTIC_STEP);
        // Not past the title's own.
        assert_eq!(elastic_next(most, base, most, most, 500, 0, 2700 * MB, 0, target), most);
        // The card at its target: refused as before, no rise.
        assert_eq!(elastic_next(base, base, most, base, 500, 0, target, 0, target), base);
        // At its target with room in the texture heaps: that room counts.
        assert_eq!(elastic_next(base, base, most, base, 500, 0, target, 200 * MB, target), base + ELASTIC_STEP);
        // Less room than a step: no rise.
        assert_eq!(elastic_next(base, base, most, base, 500, 0, target, ELASTIC_STEP / 2, target), base);
        // Room never lowers it: calm or past the target it goes down as before.
        assert_eq!(elastic_next(3000 * MB, base, most, 1500 * MB, 0, 1, target + MB, 500 * MB, target), 3000 * MB - ELASTIC_STEP);
        // Calm: a step down a frame, toward the lowered budget.
        let raised = 3000 * MB;
        assert_eq!(elastic_next(raised, base, most, 1500 * MB, 0, ELASTIC_CALM, 4000 * MB, 0, target), raised - ELASTIC_STEP);
        // Never under the pool's use (rounded up to a step).
        assert_eq!(elastic_next(raised, base, most, 2990 * MB, 0, ELASTIC_CALM, 4000 * MB, 0, target), raised);
        // The card past its target lowers it without the calm, still not under the use.
        assert_eq!(elastic_next(raised, base, most, 2500 * MB, 0, 1, 5000 * MB, 0, target), raised - ELASTIC_STEP);
        // Not calm yet and the card with room: it stays.
        assert_eq!(elastic_next(raised, base, most, 1500 * MB, 0, 10, 4000 * MB, 0, target), raised);
        // At the lowered budget nothing goes lower.
        assert_eq!(elastic_next(base, base, most, 100 * MB, 0, ELASTIC_CALM, 6000 * MB, 0, target), base);
    }

    #[test]
    fn category_scaling_preserves_the_native_pool_for_required_loads() {
        const MIB: u64 = 1 << 20;
        with_map_pool(3977 * MIB, 2, |t, _| {
            // Captured from the Series S session that stalled at a 2500 MiB
            // total pool and recovered with only that total restored.
            let mut categories = [1029, 96, 100, 80, 100, 16, 8, 16, 1, 0].map(|mb| mb * MIB);
            let title = Title { categories: (&raw mut categories) as usize, ..*t.0 };
            // SAFETY: isolated live counters and category array, no workers.
            let changed = unsafe { scale_categories(&title, 2500 * MIB) }.unwrap();
            assert_eq!(categories, [
                678232064, 63242240, 65863680, 52690944, 65863680,
                10485760, 5242880, 10485760, 655360, 0,
            ]);
            assert_eq!(changed[0], [1029 * MIB, categories[0]]);
            assert_eq!(t.budget(), 3977 * MIB);
            // The recovered session needed about 3799 MiB despite those
            // reduced category targets. Its required loads must still fit.
            assert!(t.allows(3799 * MIB));
        });
    }

    #[test]
    fn category_scaling_leaves_default_and_nonreducing_targets_alone() {
        const MIB: u64 = 1 << 20;
        for (native, target) in [
            (3977 * MIB, 0),
            (3977 * MIB, 3977 * MIB),
            (3977 * MIB, 6000 * MIB),
            (0, 2500 * MIB),
        ] {
            with_map_pool(native, 1, |t, _| {
                let original = [1029, 96, 100, 80, 100, 16, 8, 16, 1, 0].map(|mb| mb * MIB);
                let mut categories = original;
                let title = Title { categories: (&raw mut categories) as usize, ..*t.0 };
                // SAFETY: isolated live counters and category array.
                assert_eq!(unsafe { scale_categories(&title, target) }, None);
                assert_eq!(categories, original);
                assert_eq!(t.budget(), native);
            });
        }
    }

    #[test]
    fn map_reuses_both_small_page_classes_at_the_budget() {
        with_map_pool(2 * PAGE as u64, 4, |t, st| {
            let cpu = st.slots(t, 1, false).unwrap();
            let gpu = st.slots(t, 1, true).unwrap();
            assert_eq!(t.used(), t.budget());
            let mut map = resource_map(1, &[SLOT as u64, SLOT as u64]);
            // SAFETY: a live map with two chunks and an isolated pool.
            assert!(unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(map[3] as usize, cpu + SLOT);
            assert_eq!(map[6] as usize, gpu + SLOT);
            assert_eq!(t.used(), 2 * PAGE as u64);
        });
    }

    #[test]
    fn map_reserves_blocks_before_charging_small_pages() {
        with_map_pool(2 * PAGE as u64, 4, |t, st| {
            // One block and separate CPU/GPU small pages need three pages.
            let mut map = resource_map(2, &[PAGE as u64, SLOT as u64, SLOT as u64]);
            // SAFETY: a live map with three chunks and an isolated pool.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), 0);
            assert!(st.blocks.is_empty());
            assert!(st.small.is_empty());
        });
        with_map_pool(3 * PAGE as u64, 4, |t, st| {
            let mut map = resource_map(2, &[PAGE as u64, SLOT as u64, SLOT as u64]);
            // SAFETY: the same map fits when all three pages can be charged.
            assert!(unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), 3 * PAGE as u64);
            assert_eq!(st.blocks.len(), 1);
            assert_eq!(st.small.len(), 2);
        });
    }

    #[test]
    fn map_signals_pressure_when_separate_small_pages_exhaust_the_budget() {
        with_map_pool(PAGE as u64, 4, |t, st| {
            let mut map = resource_map(1, &[SLOT as u64, SLOT as u64]);
            // SAFETY: a live map with two chunks and an isolated pool.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), 0);
            assert!(st.small.is_empty());
            // SAFETY: the fixture's live pressure byte.
            assert_eq!(unsafe { (t.0.starved as *const u8).read() }, 1);
        });
    }

    #[test]
    fn map_does_not_treat_fragmented_slots_as_a_free_page() {
        with_map_pool(PAGE as u64, 4, |t, st| {
            let live = st.slots(t, 15, false).unwrap();
            let mut map = resource_map(1, &[2 * SLOT as u64]);
            // SAFETY: a live map with one chunk and an isolated pool.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), PAGE as u64);
            assert_eq!(st.small[&st.page_of(live).unwrap()].used, 0x7fff);
        });
    }

    #[test]
    fn map_rollback_preserves_slots_owned_by_an_earlier_map() {
        with_map_pool(PAGE as u64, 4, |t, st| {
            let live = st.slots(t, 1, false).unwrap();
            let mut map = resource_map(1, &[SLOT as u64, SLOT as u64]);
            // SAFETY: CPU slots fit, but the GPU chunk needs another page.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), PAGE as u64);
            assert_eq!(st.small.len(), 1);
            assert_eq!(st.small[&st.page_of(live).unwrap()].used, 1);
        });
    }

    #[test]
    fn map_returns_reserved_block_budget_after_arena_exhaustion() {
        with_map_pool(4 * PAGE as u64, 2, |t, st| {
            let mut map = resource_map(1, &[PAGE as u64; 3]);
            // SAFETY: a live map with three chunks and an isolated pool.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), 0);
            assert!(st.blocks.is_empty());
        });
    }

    fn assert_overflowing_map_refused_before_allocation(sizes: &[u64]) {
        with_map_pool(u64::MAX, 4, |t, st| {
            let mut map = resource_map(1, sizes);
            let before = map.clone();
            // SAFETY: a live map and isolated pool; rejected sizes must not
            // reach the arena allocator, even with an unrestricted budget.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), 0);
            assert!(st.blocks.is_empty());
            assert!(st.small.is_empty());
            // SAFETY: the fixture's live pressure byte.
            assert_eq!(unsafe { (t.0.starved as *const u8).read() }, 1);
            assert_eq!(map, before, "even an earlier valid chunk must stay untouched");
        });
    }

    #[test]
    fn map_refuses_chunk_rounding_overflow_before_allocating() {
        for size in [u64::MAX, u64::MAX - 4095, u64::MAX - 0xFFFE] {
            assert_overflowing_map_refused_before_allocation(&[PAGE as u64, size]);
        }
    }

    #[test]
    fn map_refuses_block_reservation_sum_overflow_before_allocating() {
        // Each chunk can be rounded individually, but their sum cannot.
        assert_overflowing_map_refused_before_allocation(&[1 << 63, 1 << 63]);
        assert_overflowing_map_refused_before_allocation(&[
            PAGE as u64,
            u64::MAX - 0xFFFF,
        ]);
    }

    #[test]
    fn map_accepts_largest_roundable_size_before_checking_arena_capacity() {
        with_map_pool(u64::MAX, 2, |t, st| {
            let mut map = resource_map(1, &[u64::MAX - 0xFFFF]);
            let before = map.clone();
            // SAFETY: the size can be rounded and reserved without overflow;
            // the isolated two-page arena must refuse it for lack of room.
            assert!(!unsafe { alloc_map_locked(t, st, map.as_mut_ptr().cast()) });
            assert_eq!(t.used(), 0);
            assert!(st.blocks.is_empty());
            // SAFETY: the fixture's live pressure byte. This is an arena
            // capacity refusal, not an invalid budget estimate.
            assert_eq!(unsafe { (t.0.starved as *const u8).read() }, 0);
            assert_eq!(map, before);
        });
    }

    #[test]
    fn auto_category_target_only_lowers_small_cards_without_an_asked_budget() {
        const MIB: u64 = 1 << 20;
        assert_eq!(auto_category_target(2000 * MIB, 8 << 30, 8 << 30, false), 2000 * MIB);
        assert_eq!(auto_category_target(2000 * MIB, 16 << 30, 16 << 30, false), 2000 * MIB);
        assert_eq!(auto_category_target(0, 8 << 30, 8 << 30, false), ((8 << 30) / 3) & !0xFFFF);
        assert_eq!(auto_category_target(0, 6 << 30, 8 << 30, false), 2 << 30);
        assert_eq!(auto_category_target(0, 5335 * MIB, 6103 * MIB, false), 2400 * MIB);
        assert_eq!(auto_category_target(0, 4500 * MIB, 5980 * MIB, false), 2400 * MIB);
        assert_eq!(auto_category_target(0, 4500 * MIB, 5120 * MIB, false), 1500 * MIB);
        assert_eq!(auto_category_target(0, 3 << 30, 6103 * MIB, false), 1 << 30);
        assert_eq!(auto_category_target(1778 * MIB, 5335 * MIB, 6103 * MIB, false), 1778 * MIB);
        assert_eq!(auto_category_target(0, 8 << 30, 16 << 30, false), 0);
        assert_eq!(auto_category_target(0, 4 << 30, 16 << 30, false), 0);
        assert_eq!(auto_category_target(0, 10 << 30, 10 << 30, false), 0);
        assert_eq!(auto_category_target(0, 16 << 30, 16 << 30, false), 0);
        assert_eq!(auto_category_target(0, 0, 0, false), 0);
        assert_eq!(auto_category_target(0, 8 << 30, 0, false), 0);
    }

    #[test]
    fn auto_category_target_on_nvidia_under_wine_is_a_third_at_most_3000_mb() {
        const MIB: u64 = 1 << 20;
        // An asked-for target still stands.
        assert_eq!(auto_category_target(5000 * MIB, 10 << 30, 12 << 30, true), 5000 * MIB);
        // Any card size: a third, at most 3000 MB.
        assert_eq!(auto_category_target(0, 10302 * MIB, 12 << 30, true), 3000 * MIB);
        assert_eq!(auto_category_target(0, 22 << 30, 24 << 30, true), 3000 * MIB);
        assert_eq!(auto_category_target(0, 7 << 30, 8 << 30, true), ((7 << 30) / 3) & !0xFFFF);
        assert_eq!(auto_category_target(0, 0, 0, true), 0);
    }

    static TEST_SERIAL: Mutex<()> = Mutex::new(());
    static TEST_TITLE_LOCK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    static TEST_USED: AtomicU64 = AtomicU64::new(0);
    static TEST_BUDGET: AtomicU64 = AtomicU64::new(0);
    static TEST_STARVED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);
    static TEST_PEAK: AtomicU64 = AtomicU64::new(0);
    static TEST_CATEGORIES: [AtomicU64; CATEGORIES] = [const { AtomicU64::new(0) }; CATEGORIES];

    extern "system" fn test_lock(addr: usize) {
        let flag = unsafe { &*(addr as *const std::sync::atomic::AtomicBool) };
        while flag.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            std::hint::spin_loop();
        }
    }

    extern "system" fn test_unlock(addr: usize) {
        let flag = unsafe { &*(addr as *const std::sync::atomic::AtomicBool) };
        flag.store(false, Ordering::Release);
    }

    struct TestArena {
        base: usize,
    }

    impl TestArena {
        fn open(pages: usize, budget: u64) -> Self {
            use windows_sys::Win32::System::Memory::{MEM_RESERVE, PAGE_NOACCESS, VirtualAlloc};
            TEST_TITLE_LOCK.store(false, Ordering::Release);
            TEST_USED.store(0, Relaxed);
            TEST_BUDGET.store(budget, Relaxed);
            TEST_STARVED.store(0, Relaxed);
            TEST_PEAK.store(0, Relaxed);
            install(
                Title {
                    lock: std::ptr::addr_of!(TEST_TITLE_LOCK) as usize,
                    lock_fn: (test_lock as extern "system" fn(usize)) as usize,
                    unlock_fn: (test_unlock as extern "system" fn(usize)) as usize,
                    used: TEST_USED.as_ptr() as usize,
                    budget: TEST_BUDGET.as_ptr() as usize,
                    starved: TEST_STARVED.as_ptr() as usize,
                    peak: TEST_PEAK.as_ptr() as usize,
                    categories: TEST_CATEGORIES[0].as_ptr() as usize,
                    pause: 0,
                },
                |_, _| false,
                None,
            );
            let len = pages * PAGE;
            let ptr = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE, PAGE_NOACCESS) };
            assert!(!ptr.is_null(), "VirtualAlloc reserve failed");
            let base = ptr as usize;
            open(base, len);
            Self { base }
        }
    }

    impl Drop for TestArena {
        fn drop(&mut self) {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            *state() = None;
            ARENA[0].store(0, Relaxed);
            ARENA[1].store(0, Relaxed);
            RESERVED.store(0, Relaxed);
            let ok = unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
            assert_ne!(ok, 0, "VirtualFree release failed");
        }
    }

    const WAIT_READY_TIMEOUT: Duration = Duration::from_secs(5);

    impl RefusalKind {
        fn waiters(self) -> &'static AtomicUsize {
            match self {
                Self::Budget => &BUDGET_FREE.waiters[0],
                Self::CpuSlots(n) => &CPU_SLOT_FREE.waiters[Self::slot_index(n)],
                Self::GpuSlots(n) => &GPU_SLOT_FREE.waiters[Self::slot_index(n)],
            }
        }

        fn wait_lock(self) -> &'static Mutex<u64> {
            match self {
                Self::Budget => &BUDGET_FREE.wait.0,
                Self::CpuSlots(_) => &CPU_SLOT_FREE.wait.0,
                Self::GpuSlots(_) => &GPU_SLOT_FREE.wait.0,
            }
        }
    }

    struct ParkedWaiter {
        kind: RefusalKind,
        handle: Option<std::thread::JoinHandle<Duration>>,
    }

    impl ParkedWaiter {
        fn join(mut self) -> Duration {
            self.handle.take().expect("waiter already joined").join().expect("waiter thread should join")
        }
    }

    impl Drop for ParkedWaiter {
        fn drop(&mut self) {
            if let Some(handle) = self.handle.take() {
                match self.kind {
                    RefusalKind::Budget => BUDGET_FREE.notify_up_to(1),
                    RefusalKind::CpuSlots(_) => CPU_SLOT_FREE.notify_up_to(MAX_REUSABLE_SLOTS),
                    RefusalKind::GpuSlots(_) => GPU_SLOT_FREE.notify_up_to(MAX_REUSABLE_SLOTS),
                }
                let _ = handle.join();
            }
        }
    }

    fn spawn_parked_waiter(kind: RefusalKind, backoff: Duration) -> ParkedWaiter {
        let waiters_before = kind.waiters().load(Ordering::SeqCst);
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let handle = std::thread::spawn(move || {
            reset_refusal_spin();
            for _ in 0..REFUSAL_SPIN_THRESHOLD {
                backoff_refusal_with(kind, backoff);
            }
            let wait_start = std::time::Instant::now();
            backoff_refusal_with_hook(kind, backoff, move || {
                let _ = ready_tx.send(());
            });
            wait_start.elapsed()
        });
        let waiter = ParkedWaiter { kind, handle: Some(handle) };
        ready_rx
            .recv_timeout(WAIT_READY_TIMEOUT)
            .expect("waiter should reach condvar wait boundary before timeout");
        let _guard = kind.wait_lock().lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(
            kind.waiters().load(Ordering::SeqCst),
            waiters_before + 1,
            "waiter exited condvar wait before the test thread acquired the wait-boundary lock"
        );
        waiter
    }

    fn assert_all_waiters_zero() {
        assert_eq!(BUDGET_FREE.waiters[0].load(Ordering::SeqCst), 0);
        assert!(CPU_SLOT_FREE.waiters.iter().all(|w| w.load(Ordering::SeqCst) == 0));
        assert!(GPU_SLOT_FREE.waiters.iter().all(|w| w.load(Ordering::SeqCst) == 0));
    }

    fn single_virtual_map(size: u64) -> [u8; 40] {
        let mut map = [0u8; 40];
        map[0] = 1;
        map[1] = 0;
        map[32..40].copy_from_slice(&size.to_le_bytes());
        map
    }

    fn single_physical_map(size: u64) -> [u8; 40] {
        let mut map = [0u8; 40];
        map[0] = 0;
        map[1] = 1;
        map[32..40].copy_from_slice(&size.to_le_bytes());
        map
    }

    fn mixed_small_map(virtual_size: u64, physical_size: u64) -> [u8; 64] {
        let mut map = [0u8; 64];
        map[0] = 1;
        map[1] = 1;
        map[32..40].copy_from_slice(&virtual_size.to_le_bytes());
        map[56..64].copy_from_slice(&physical_size.to_le_bytes());
        map
    }

    fn map_dest(map: &[u8; 40]) -> usize {
        u64::from_le_bytes(map[24..32].try_into().expect("destination slice is 8 bytes")) as usize
    }

    #[test]
    fn refusal_backoff_skips_short_bursts_and_times_out() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        reset_refusal_spin();

        let t0 = std::time::Instant::now();
        for _ in 0..REFUSAL_SPIN_THRESHOLD {
            backoff_refusal_with(RefusalKind::Budget, Duration::from_millis(200));
        }
        assert!(t0.elapsed() < Duration::from_millis(50), "short bursts must not sleep");

        reset_refusal_spin();
        let t1 = std::time::Instant::now();
        for _ in 0..REFUSAL_SPIN_THRESHOLD {
            backoff_refusal_with(RefusalKind::Budget, Duration::from_millis(200));
        }
        assert!(t1.elapsed() < Duration::from_millis(50), "reset_refusal_spin must restore burst budget");

        notify_freed(true, FreedSlots::default());
        let t2 = std::time::Instant::now();
        for _ in 0..REFUSAL_SPIN_THRESHOLD {
            backoff_refusal_with(RefusalKind::Budget, Duration::from_millis(200));
        }
        assert!(t2.elapsed() < Duration::from_millis(50), "notify_freed(true, _) must restore budget burst");

        let wait_start = std::time::Instant::now();
        backoff_refusal_with(RefusalKind::Budget, Duration::from_millis(60));
        let waited = wait_start.elapsed();
        assert!(waited >= Duration::from_millis(35), "timeout path must park until backoff expires (waited {waited:?})");
        assert_all_waiters_zero();
    }

    #[test]
    fn refusal_backoff_wakes_promptly_at_wait_boundary() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        assert_all_waiters_zero();

        let waiter = spawn_parked_waiter(RefusalKind::Budget, Duration::from_secs(5));
        notify_freed(true, FreedSlots::default());

        let waited = waiter.join();
        assert!(waited < Duration::from_secs(1), "notify_freed should wake parked waiter promptly (waited {waited:?})");
        assert_all_waiters_zero();
    }

    #[test]
    fn slot_only_free_keeps_budget_backoff_throttled_until_last_slot_empties_page() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let breaches_before = BREACHES.load(Relaxed);
        let _arena = TestArena::open(4, (2 * PAGE) as u64);

        let mut map_a = single_virtual_map(SLOT as u64);
        let mut map_b = single_virtual_map(SLOT as u64);
        assert!(unsafe { alloc_map(map_a.as_mut_ptr()) });
        assert!(unsafe { alloc_map(map_b.as_mut_ptr()) });
        assert_eq!(map_dest(&map_a) / PAGE, map_dest(&map_b) / PAGE, "both small chunks must share one 64 KiB page");
        assert_eq!(TEST_USED.load(Relaxed), PAGE as u64);

        let mut map_big = single_virtual_map((2 * PAGE) as u64);
        reset_refusal_spin();
        for _ in 0..REFUSAL_SPIN_THRESHOLD {
            assert!(!unsafe { alloc_map(map_big.as_mut_ptr()) });
        }
        assert_eq!(TEST_STARVED.load(Relaxed), 1);

        let budget_epoch_before = BUDGET_FREE.epoch(0);
        let cpu_epoch_before = CPU_SLOT_FREE.epoch(0);
        let gpu_epoch_before = GPU_SLOT_FREE.epoch(0);

        let cpu_slot_waiter = spawn_parked_waiter(RefusalKind::CpuSlots(1), Duration::from_secs(5));
        let budget_waiter = spawn_parked_waiter(RefusalKind::Budget, Duration::from_millis(250));

        unsafe { free_map(map_a.as_mut_ptr()) };

        assert_eq!(TEST_USED.load(Relaxed), PAGE as u64, "partially occupied small page stays charged");
        assert_eq!(BUDGET_FREE.epoch(0), budget_epoch_before, "slot-only free must not advance BUDGET_FREE");
        assert_eq!(GPU_SLOT_FREE.epoch(0), gpu_epoch_before, "CPU slot-only free must not advance GPU_SLOT_FREE");
        assert_eq!(CPU_SLOT_FREE.epoch(0), cpu_epoch_before + 1, "CPU slot-only free must advance CPU_SLOT_FREE");

        let cpu_waited = cpu_slot_waiter.join();
        assert!(cpu_waited < Duration::from_secs(1));
        let budget_waited = budget_waiter.join();
        assert!(budget_waited >= Duration::from_millis(120));

        let empty_waiter = spawn_parked_waiter(RefusalKind::Budget, Duration::from_secs(5));
        unsafe { free_map(map_b.as_mut_ptr()) };
        assert_eq!(TEST_USED.load(Relaxed), 0);
        assert_eq!(BUDGET_FREE.epoch(0), budget_epoch_before + 1);
        let empty_waited = empty_waiter.join();
        assert!(empty_waited < Duration::from_secs(1));

        assert!(unsafe { alloc_map(map_big.as_mut_ptr()) });
        unsafe { free_map(map_big.as_mut_ptr()) };
        assert_eq!(TEST_USED.load(Relaxed), 0);
        assert_all_waiters_zero();
        assert_eq!(BREACHES.load(Relaxed), breaches_before);
    }

    #[test]
    fn partial_handout_budget_refusal_stays_throttled_across_unrelated_slot_churn() {
        let _serial = TEST_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let breaches_before = BREACHES.load(Relaxed);
        let _arena = TestArena::open(6, (3 * PAGE) as u64);

        let mut cpu_pinned = single_virtual_map((15 * SLOT) as u64);
        let mut gpu_pinned_a = single_physical_map((15 * SLOT) as u64);
        let mut gpu_pinned_b = single_physical_map(SLOT as u64);
        assert!(unsafe { alloc_map(cpu_pinned.as_mut_ptr()) });
        assert!(unsafe { alloc_map(gpu_pinned_a.as_mut_ptr()) });
        assert!(unsafe { alloc_map(gpu_pinned_b.as_mut_ptr()) });
        assert_eq!(TEST_USED.load(Relaxed), (2 * PAGE) as u64);

        let mut mixed = mixed_small_map((2 * SLOT) as u64, SLOT as u64);
        reset_refusal_spin();
        for _ in 0..REFUSAL_SPIN_THRESHOLD {
            assert!(!unsafe { alloc_map(mixed.as_mut_ptr()) });
        }
        assert_eq!(TEST_USED.load(Relaxed), (2 * PAGE) as u64);

        let budget_epoch_before = BUDGET_FREE.epoch(0);
        let gpu1_epoch_before = GPU_SLOT_FREE.epoch(0);

        let gpu_slot_wake = spawn_parked_waiter(RefusalKind::GpuSlots(1), Duration::from_secs(5));
        unsafe { free_map(gpu_pinned_b.as_mut_ptr()) };
        assert_eq!(BUDGET_FREE.epoch(0), budget_epoch_before);
        assert_eq!(GPU_SLOT_FREE.epoch(0), gpu1_epoch_before + 1);
        assert!(gpu_slot_wake.join() < Duration::from_secs(1));
        assert!(unsafe { alloc_map(mixed.as_mut_ptr()) });
        unsafe {
            free_map(mixed.as_mut_ptr());
            free_map(gpu_pinned_a.as_mut_ptr());
            free_map(cpu_pinned.as_mut_ptr());
        }
        assert_eq!(TEST_USED.load(Relaxed), 0);
        assert_all_waiters_zero();
        assert_eq!(BREACHES.load(Relaxed), breaches_before);
    }

    const MIB: u64 = 1 << 20;

    #[test]
    fn a_loan_fits_the_hand_out_and_a_step_up_to_the_ceiling() {
        // The pool full at a budget of 2000 MB (#1523): a hand-out of 4 MB
        // raises it by what it needs and the step.
        assert_eq!(loan(2000 * MIB, 4 * MIB, 2000 * MIB, 3977 * MIB), Some(2068 * MIB));
        // Near the ceiling: up to it and no further.
        assert_eq!(loan(3950 * MIB, 4 * MIB, 3950 * MIB, 3977 * MIB), Some(3977 * MIB));
        // Past it: refused, as with no loan.
        assert_eq!(loan(3975 * MIB, 4 * MIB, 3975 * MIB, 3977 * MIB), None);
        // Never under the budget.
        assert_eq!(loan(2000 * MIB, 4 * MIB, 3000 * MIB, 3977 * MIB), Some(3000 * MIB));
        // A garbage estimate that overflows is refused.
        assert_eq!(loan(u64::MAX, 1, 0, u64::MAX), None);
        // Review on 487fafd (#2203): a budget over the ceiling (a new look
        // lowered it), with a hand-out that fits under the ceiling: the
        // ceiling, never the budget over it.
        assert_eq!(loan(2000 * MIB, 64 * MIB, 2164 * MIB, 2100 * MIB), Some(2100 * MIB));
        // And past the ceiling, refused.
        assert_eq!(loan(2000 * MIB, 200 * MIB, 2164 * MIB, 2100 * MIB), None);
        // A use and a ceiling off the title's 64 KiB: the ceiling is taken
        // down to 64 KiB first, so a hand-out between the two is refused,
        // never lent a budget rounded under it.
        let k64 = 64 << 10;
        assert_eq!(loan(2000 * MIB + k64 / 2, k64, 2000 * MIB, 2000 * MIB + 7 * k64 / 4), None);
        assert_eq!(loan(2000 * MIB, k64, 2000 * MIB, 2000 * MIB + k64 + 1), Some(2000 * MIB + k64));
    }

    #[test]
    fn the_ceiling_is_the_use_and_the_cards_room_never_the_budget() {
        // #2216: a budget of 2000 MB with 1500 MB in use and 500 MB of room
        // on the card may hold 2000 MB, not the budget and the room (2500).
        assert_eq!(loan_ceiling(1500 * MIB, 3977 * MIB, Some(500 * MIB)), 2000 * MIB);
        // The review's second case: with 100 MB of room, 1600 MB, not 2100.
        assert_eq!(loan_ceiling(1500 * MIB, 3977 * MIB, Some(100 * MIB)), 1600 * MIB);
        assert_eq!(loan_ceiling(2000 * MIB, 3977 * MIB, Some(700 * MIB)), 2700 * MIB);
        // At most the title's own budget.
        assert_eq!(loan_ceiling(3000 * MIB, 3977 * MIB, Some(2000 * MIB)), 3977 * MIB);
        // No room: what is held, all of it (the CPU's chunks with the GPU's).
        assert_eq!(loan_ceiling(1500 * MIB, 3977 * MIB, Some(0)), 1500 * MIB);
        // A use past the title's budget is kept, never cut under.
        assert_eq!(loan_ceiling(4000 * MIB, 3977 * MIB, Some(0)), 4000 * MIB);
        // No figures from the system: nothing past what is held.
        assert_eq!(loan_ceiling(1500 * MIB, 3977 * MIB, None), 1500 * MIB);
    }

    #[test]
    fn a_budget_lent_steps_back_with_the_use_and_never_under_it() {
        assert_eq!(repaid(3000 * MIB, 2000 * MIB, 2500 * MIB), 2500 * MIB);
        // The use in 64 KiB, as the title counts it.
        assert_eq!(repaid(3000 * MIB, 2000 * MIB, 2500 * MIB + 1), 2500 * MIB + 0x10000);
        assert_eq!(repaid(3000 * MIB, 2000 * MIB, 1800 * MIB), 2000 * MIB);
        // Never up.
        assert_eq!(repaid(2500 * MIB, 2000 * MIB, 2600 * MIB), 2500 * MIB);
        assert_eq!(repaid(2000 * MIB, 2000 * MIB, 2600 * MIB), 2000 * MIB);
    }

    // A title of statics for the tests that take its lock: its counters,
    // budgets and pause byte, and lock functions that do nothing. Those
    // tests run one at a time ([`title_of_statics`]) and set what they read.
    static T_USED: AtomicU64 = AtomicU64::new(0);
    static T_BUDGET: AtomicU64 = AtomicU64::new(0);
    static T_STARVED: AtomicU8 = AtomicU8::new(0);
    static T_PEAK: AtomicU64 = AtomicU64::new(0);
    static T_CATEGORIES: [AtomicU64; CATEGORIES] = [const { AtomicU64::new(0) }; CATEGORIES];
    static T_PAUSE: AtomicU8 = AtomicU8::new(0);
    static SERIAL: Mutex<()> = Mutex::new(());

    thread_local! {
        /// What a test does as the next loan starts ([`Locked::lend`]), once:
        /// a look at the card or a change of the pause that comes between a
        /// hand-out's settle and its loan.
        static AT_LEND: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    }

    /// As a loan starts: what a test set for it ([`AT_LEND`]).
    pub(super) fn at_lend() {
        if let Some(f) = AT_LEND.with(|a| a.borrow_mut().take()) {
            f();
        }
    }

    /// `f` runs as the next loan starts, and only then.
    fn at_next_lend(f: impl FnOnce() + 'static) {
        AT_LEND.with(|a| *a.borrow_mut() = Some(Box::new(f)));
    }

    /// Takes back what no loan ran ([`at_next_lend`]); whether there was any.
    fn unarm_lend() -> bool {
        AT_LEND.with(|a| a.borrow_mut().take()).is_some()
    }

    thread_local! {
        /// What a test does as a map's chunk of this index is handed out,
        /// once: a look at the card in the middle of a map.
        static AT_CHUNK: std::cell::RefCell<Option<(usize, Box<dyn FnOnce()>)>> =
            const { std::cell::RefCell::new(None) };
    }

    /// As a map's chunk `i` is handed out: what a test set for it
    /// ([`AT_CHUNK`]).
    pub(super) fn at_chunk(i: usize) {
        let f = AT_CHUNK.with(|a| {
            let mut a = a.borrow_mut();
            if a.as_ref().is_some_and(|(n, _)| *n == i) { a.take().map(|(_, f)| f) } else { None }
        });
        if let Some(f) = f {
            f();
        }
    }

    /// `f` runs as chunk `i` of the next map that has one is handed out, and
    /// only then.
    fn at_next_chunk(i: usize, f: impl FnOnce() + 'static) {
        AT_CHUNK.with(|a| *a.borrow_mut() = Some((i, Box::new(f))));
    }

    /// Takes back what no chunk ran ([`at_next_chunk`]); whether there was
    /// any.
    fn unarm_chunk() -> bool {
        AT_CHUNK.with(|a| a.borrow_mut().take()).is_some()
    }

    /// Installs the title of statics (once), holds the tests that use it
    /// one at a time, and sets its pool at `used` of a budget lowered to
    /// `lowered` from 3977 MB, out of any pause, with nothing lent, and a
    /// look at the card that gives 4 GiB of room.
    fn title_of_statics(used: u64, lowered: u64) -> std::sync::MutexGuard<'static, ()> {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        extern "system" fn nothing(_: usize) {}
        let _ = TITLE.set(Title {
            lock: 0,
            lock_fn: nothing as *const () as usize,
            unlock_fn: nothing as *const () as usize,
            used: T_USED.as_ptr() as usize,
            budget: T_BUDGET.as_ptr() as usize,
            starved: T_STARVED.as_ptr() as usize,
            peak: T_PEAK.as_ptr() as usize,
            categories: T_CATEGORIES.as_ptr() as usize,
            pause: T_PAUSE.as_ptr() as usize,
        });
        T_USED.store(used, Relaxed);
        T_BUDGET.store(lowered, Relaxed);
        T_STARVED.store(0, Relaxed);
        T_PAUSE.store(0, Relaxed);
        OWN.store(3977 * MIB, Relaxed);
        LOWERED.store(lowered, Relaxed);
        CEILING.store(0, Relaxed);
        PAUSE_RESERVE.store(u64::MAX, Relaxed);
        LOANS.store(0, Relaxed);
        PAUSE_SAID.store(0, Relaxed);
        unarm_lend();
        unarm_chunk();
        crate::cardmem::set_room(Some(4096 * MIB));
        serial
    }

    #[test]
    fn only_the_streaming_pause_lends_and_the_loan_is_repaid_after_it() {
        let _serial = title_of_statics(2000 * MIB, 2000 * MIB);
        let t = Locked::take();

        // While the game runs, the lowered budget refuses as before.
        assert!(!t.lend(4 * MIB));
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
        // Another kind of pause alone lends nothing.
        T_PAUSE.store(1, Relaxed);
        assert!(!t.lend(4 * MIB));
        // The streaming pause (alone or with the other) lends.
        T_PAUSE.store(STREAMING_PAUSE | 1, Relaxed);
        assert!(t.lend(4 * MIB));
        assert_eq!(T_BUDGET.load(Relaxed), 2068 * MIB);
        assert_eq!(CEILING.load(Relaxed), 3977 * MIB);
        T_USED.store(2004 * MIB, Relaxed);
        // In the pause nothing is repaid.
        t.settle();
        assert_eq!(T_BUDGET.load(Relaxed), 2068 * MIB);
        // Over: back to the use, then to the lowered budget as it falls.
        T_PAUSE.store(0, Relaxed);
        t.settle();
        assert_eq!(CEILING.load(Relaxed), 0);
        assert_eq!(T_BUDGET.load(Relaxed), 2004 * MIB);
        T_USED.store(1900 * MIB, Relaxed);
        t.settle();
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
        // With no budget lowered nothing is lent.
        LOWERED.store(0, Relaxed);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        T_USED.store(2000 * MIB, Relaxed);
        assert!(!t.lend(4 * MIB));
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
    }

    /// A resource map of `sizes`, all virtual chunks, as the title lays one
    /// out: the counts at +0 and +1, the chunks' `{source, destination,
    /// size}` from +16.
    fn map_of(sizes: &[u64]) -> Vec<u8> {
        map_of_kinds(sizes, &[])
    }

    /// A resource map of `virtuals` (the CPU's chunks) then `physicals`
    /// (the GPU's).
    fn map_of_kinds(virtuals: &[u64], physicals: &[u64]) -> Vec<u8> {
        let sizes: Vec<u64> = virtuals.iter().chain(physicals).copied().collect();
        let mut map = vec![0u8; 16 + 24 * sizes.len()];
        map[0] = virtuals.len() as u8;
        map[1] = physicals.len() as u8;
        for (i, size) in sizes.iter().enumerate() {
            map[16 + 24 * i + 16..16 + 24 * i + 24].copy_from_slice(&size.to_le_bytes());
        }
        map
    }

    /// In the streaming pause, a map whose estimate is lent for, of which a
    /// small chunk makes a new small page (the title's count up 64 KiB) and
    /// a later chunk finds no room in the arena, is refused with nothing
    /// handed out, and nothing lent either: the budget, the count and the
    /// loans are where they were before the map. Then the arena has room
    /// again for that later chunk alone, which is lent for and stays lent.
    #[test]
    fn a_map_refused_after_its_loan_gives_the_loan_back() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let _serial = title_of_statics(2000 * MIB, 2000 * MIB);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        // An arena of two pages: the small page takes the first, and a block
        // of two pages then finds no room.
        // SAFETY: a new reservation, the test's own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 2 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0, "the test's arena was reserved");
        *state() = Some(State::new(base, 2));

        let mut map = map_of(&[4096, 2 * PAGE as u64]);
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(!unsafe { alloc_map(map.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 2000 * MIB, "the small page went back with the map");
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB, "the map's loan went back with it");
        assert_eq!(LOANS.load(Relaxed), 0);
        assert!(state().as_ref().is_some_and(|s| s.small.is_empty() && s.blocks.is_empty()));

        // The block alone fits the arena now: lent for, handed out, kept.
        let mut map = map_of(&[2 * PAGE as u64]);
        // SAFETY: as above.
        assert!(unsafe { alloc_map(map.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 2000 * MIB + 2 * PAGE as u64);
        assert_eq!(T_BUDGET.load(Relaxed), 2064 * MIB + 2 * PAGE as u64);
        assert_eq!(LOANS.load(Relaxed), 1);
        // SAFETY: as above.
        unsafe { free_map(map.as_mut_ptr()) };
        assert_eq!(T_USED.load(Relaxed), 2000 * MIB);

        *state() = None;
        // SAFETY: the test's reservation; nothing in it is handed out now.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// The review's case (#2216) end to end, with pages of the CPU in the
    /// use: a budget of three pages with two of them held by a CPU chunk,
    /// and a card with room for one more page. A GPU chunk of two pages
    /// fits the budget and the room (four pages) but not the use and the
    /// room (three): refused, with nothing lent and the CPU's pages kept.
    /// In a pause with room for two pages it is lent for.
    #[test]
    fn a_loan_grows_the_pool_by_the_cards_room_past_its_use_not_its_budget() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = PAGE as u64;
        let _serial = title_of_statics(0, 3 * page);
        // SAFETY: a new reservation, the test's own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0, "the test's arena was reserved");
        *state() = Some(State::new(base, 4));

        // Out of the pause, two pages of the CPU under the budget of three.
        let mut cpu = map_of_kinds(&[2 * page], &[]);
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(unsafe { alloc_map(cpu.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 2 * page);

        // In the pause, room for one page: two of the GPU's are refused.
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(page));
        let mut gpu = map_of_kinds(&[], &[2 * page]);
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(gpu.as_mut_ptr()) });
        assert_eq!(T_BUDGET.load(Relaxed), 3 * page, "nothing was lent past the use and the room");
        assert_eq!(T_USED.load(Relaxed), 2 * page, "the CPU's pages are kept");
        assert_eq!(LOANS.load(Relaxed), 0);

        // A ceiling never rises within a pause: the next pause, with room
        // for two pages, lends for it, up to the use and the room.
        T_PAUSE.store(0, Relaxed);
        Locked::take().settle();
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(2 * page));
        // SAFETY: as above.
        assert!(unsafe { alloc_map(gpu.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 4 * page);
        assert_eq!(T_BUDGET.load(Relaxed), 4 * page);
        assert_eq!(LOANS.load(Relaxed), 1);

        // SAFETY: as above, each map handed out once.
        unsafe {
            free_map(gpu.as_mut_ptr());
            free_map(cpu.as_mut_ptr());
        }
        assert_eq!(T_USED.load(Relaxed), 0);
        *state() = None;
        // SAFETY: the test's reservation; nothing in it is handed out now.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// Over a long pause the card's room can fall as its other memory
    /// grows: a new look lowers the ceiling and a budget lent past it comes
    /// back to it, never under the use; a look with more room does not raise
    /// it again within the pause.
    #[test]
    fn the_pause_ceiling_follows_a_falling_card_room_and_never_rises() {
        let _serial = title_of_statics(2000 * MIB, 2000 * MIB);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(400 * MIB));
        let t = Locked::take();
        assert!(t.lend(100 * MIB));
        assert_eq!(CEILING.load(Relaxed), 2400 * MIB);
        assert_eq!(T_BUDGET.load(Relaxed), 2164 * MIB);
        T_USED.store(2100 * MIB, Relaxed);

        // The card's other memory took the room: back to the use.
        crate::cardmem::set_room(Some(0));
        t.settle();
        assert_eq!(CEILING.load(Relaxed), 2100 * MIB);
        assert_eq!(T_BUDGET.load(Relaxed), 2100 * MIB);
        // Room again: the ceiling stays where it fell in this pause.
        crate::cardmem::set_room(Some(1000 * MIB));
        assert!(!t.lend(64 * MIB));
        assert_eq!(CEILING.load(Relaxed), 2100 * MIB);
        assert_eq!(T_BUDGET.load(Relaxed), 2100 * MIB);

        // Over: back down with the use, to the lowered budget.
        T_PAUSE.store(0, Relaxed);
        T_USED.store(1900 * MIB, Relaxed);
        t.settle();
        assert_eq!(CEILING.load(Relaxed), 0);
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
    }

    /// With no figures of the card's memory, nothing is lent in the pause
    /// and nothing held: the lowered budget stands as before.
    #[test]
    fn with_no_figures_of_the_card_nothing_is_lent() {
        let _serial = title_of_statics(2000 * MIB, 2000 * MIB);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(None);
        let t = Locked::take();
        assert!(!t.lend(4 * MIB));
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
        assert_eq!(LOANS.load(Relaxed), 0);
        // Nor is the budget held under the lowered one.
        T_USED.store(1500 * MIB, Relaxed);
        t.settle();
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
    }

    /// The review's case on 62316b7 (#2203): a budget of three pages with
    /// one held by a CPU chunk, and room on the card for one more page. A
    /// GPU chunk of two pages fits the lowered budget (three pages), but in
    /// the pause the budget stands at the use and the room (two pages), and
    /// it is refused with nothing lent and the CPU's page kept. Once the
    /// pause is over the budget is the lowered one again, and in a pause with
    /// room for two pages the chunk goes in under the budget, with no loan.
    #[test]
    fn in_the_pause_a_hand_out_under_the_budget_is_held_to_the_cards_room() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = PAGE as u64;
        let _serial = title_of_statics(0, 3 * page);
        // SAFETY: a new reservation, the test's own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 4 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0, "the test's arena was reserved");
        *state() = Some(State::new(base, 4));

        let mut cpu = map_of_kinds(&[page], &[]);
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(unsafe { alloc_map(cpu.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), page);

        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(page));
        let mut gpu = map_of_kinds(&[], &[2 * page]);
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(gpu.as_mut_ptr()) });
        assert_eq!(T_BUDGET.load(Relaxed), 2 * page, "the budget the title sees is the use and the room");
        assert_eq!(T_USED.load(Relaxed), page, "the CPU's page is kept");
        assert_eq!(LOANS.load(Relaxed), 0);

        T_PAUSE.store(0, Relaxed);
        Locked::take().settle();
        assert_eq!(T_BUDGET.load(Relaxed), 3 * page, "back to the lowered budget");
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(2 * page));
        // SAFETY: as above.
        assert!(unsafe { alloc_map(gpu.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 3 * page);
        assert_eq!(T_BUDGET.load(Relaxed), 3 * page);
        assert_eq!(LOANS.load(Relaxed), 0, "under the budget: no loan");

        // SAFETY: as above, each map handed out once.
        unsafe {
            free_map(gpu.as_mut_ptr());
            free_map(cpu.as_mut_ptr());
        }
        assert_eq!(T_USED.load(Relaxed), 0);
        *state() = None;
        // SAFETY: the test's reservation; nothing in it is handed out now.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// The small pages' side of the same: in the pause with room for two
    /// more pages than the use (one, a CPU chunk's), a map of three chunks
    /// of 36 KiB passes its estimate (two pages, as if they shared them), but
    /// nine slots each do not share a page: the third needs a third new
    /// page, past the budget held at the use and the room. It is refused,
    /// nothing is lent, and the two pages already made go back with the map.
    #[test]
    fn in_the_pause_a_new_small_page_past_the_cards_room_is_refused_and_rolled_back() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = PAGE as u64;
        let _serial = title_of_statics(0, 10 * page);
        // SAFETY: a new reservation, the test's own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 8 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0, "the test's arena was reserved");
        *state() = Some(State::new(base, 8));

        let mut cpu = map_of_kinds(&[page], &[]);
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(unsafe { alloc_map(cpu.as_mut_ptr()) });
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(2 * page));

        let mut small = map_of(&[36 << 10, 36 << 10, 36 << 10]);
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(small.as_mut_ptr()) });
        assert_eq!(T_BUDGET.load(Relaxed), 3 * page, "held at the use and the room");
        assert_eq!(T_USED.load(Relaxed), page, "the small pages went back with the map");
        assert_eq!(LOANS.load(Relaxed), 0);
        assert!(state().as_ref().is_some_and(|s| s.small.is_empty()));

        // SAFETY: as above.
        unsafe { free_map(cpu.as_mut_ptr()) };
        *state() = None;
        // SAFETY: the test's reservation; nothing in it is handed out now.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// Review on 487fafd (#2203): a new look lowers the pause's ceiling
    /// under a budget a loan raised, and before any settle a hand-out that
    /// fits under the new ceiling asks for a loan. The budget is held to the
    /// ceiling first: the hand-out fits there with no loan, and the budget
    /// the title sees is the ceiling, not the budget lent before. A hand-out
    /// past a ceiling lowered again is refused, the budget held to it all
    /// the same.
    #[test]
    fn a_loan_is_decided_with_the_budget_held_to_a_ceiling_a_new_look_lowered() {
        let _serial = title_of_statics(2000 * MIB, 2000 * MIB);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(400 * MIB));
        assert!(Locked::take().lend(100 * MIB));
        assert_eq!(T_BUDGET.load(Relaxed), 2164 * MIB);
        assert_eq!(LOANS.load(Relaxed), 1);

        // The card's room falls to 100 MB: a ceiling of 2100 MB, under the
        // budget of 2164 MB, and a hand-out of 64 MB fits under both.
        crate::cardmem::set_room(Some(100 * MIB));
        assert!(Locked::take().lend(64 * MIB));
        assert_eq!(CEILING.load(Relaxed), 2100 * MIB);
        assert_eq!(T_BUDGET.load(Relaxed), 2100 * MIB, "held to the ceiling, not left at the budget lent");
        assert_eq!(LOANS.load(Relaxed), 1, "it fits under the ceiling: no loan");

        // Lower again, and a hand-out past it: refused, the budget held.
        crate::cardmem::set_room(Some(50 * MIB));
        assert!(!Locked::take().lend(64 * MIB));
        assert_eq!(CEILING.load(Relaxed), 2050 * MIB);
        assert_eq!(T_BUDGET.load(Relaxed), 2050 * MIB);
        assert_eq!(LOANS.load(Relaxed), 1);
    }

    /// The same end to end: a look that takes the card's room comes between
    /// a map's settle and its loan. The loan is decided by it, and the map,
    /// which does not fit, is refused with the budget held to its ceiling,
    /// not left over it for the title's own reservations until the next
    /// hand-out or release. The same where the pause itself begins between
    /// them.
    #[test]
    fn a_look_between_a_maps_settle_and_its_loan_holds_the_budget_it_leaves() {
        let _serial = title_of_statics(1500 * MIB, 2000 * MIB);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        // A map of 600 MB: past the budget, and refused before the arena is
        // asked, so there is none.
        let mut map = map_of(&[600 * MIB]);
        at_next_lend(|| crate::cardmem::set_room(Some(0)));
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(!unsafe { alloc_map(map.as_mut_ptr()) });
        assert!(!unarm_lend(), "the look came as the loan started");
        assert_eq!(CEILING.load(Relaxed), 1500 * MIB, "no room on the card: the use");
        assert_eq!(T_BUDGET.load(Relaxed), 1500 * MIB, "the budget the title sees is held to it");
        assert_eq!(T_USED.load(Relaxed), 1500 * MIB);
        assert_eq!(LOANS.load(Relaxed), 0);

        // The pause is over, and begins again between the settle and the
        // loan, with room on the card for 300 MB: the map is refused, and the
        // budget held to 1800 MB.
        T_PAUSE.store(0, Relaxed);
        crate::cardmem::set_room(Some(4096 * MIB));
        Locked::take().settle();
        assert_eq!(T_BUDGET.load(Relaxed), 2000 * MIB);
        at_next_lend(|| {
            T_PAUSE.store(STREAMING_PAUSE, Relaxed);
            crate::cardmem::set_room(Some(300 * MIB));
        });
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(map.as_mut_ptr()) });
        assert!(!unarm_lend(), "the pause began as the loan started");
        assert_eq!(CEILING.load(Relaxed), 1800 * MIB);
        assert_eq!(T_BUDGET.load(Relaxed), 1800 * MIB);
        assert_eq!(LOANS.load(Relaxed), 0);
    }

    /// Second pass on 8b8fe71 (#2203): a look that takes the card's room
    /// while a map's chunks are handed out. A map is one hand-out, admitted
    /// whole as it starts, so its blocks are not asked about again: it goes
    /// in, and the use stands past what the look left by the map's own size
    /// at most (here all of it: three blocks of two pages, lent for). The
    /// map's last settle takes the look: the budget is held at the use, and
    /// the next hand-out is refused.
    #[test]
    fn a_look_during_a_map_leaves_it_its_blocks_and_holds_the_next_hand_out() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = PAGE as u64;
        let _serial = title_of_statics(0, 4 * page);
        // SAFETY: a new reservation, the test's own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 16 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0, "the test's arena was reserved");
        *state() = Some(State::new(base, 16));
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(8 * page));

        // Six pages, past the budget of four: lent for, up to the ceiling of
        // eight; the look comes as the second block is handed out.
        let mut map = map_of(&[2 * page, 2 * page, 2 * page]);
        at_next_chunk(1, || crate::cardmem::set_room(Some(0)));
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(unsafe { alloc_map(map.as_mut_ptr()) });
        assert!(!unarm_chunk(), "the look came as the second block was handed out");
        assert_eq!(LOANS.load(Relaxed), 1);
        assert_eq!(T_USED.load(Relaxed), 6 * page, "the map went in whole");
        assert_eq!(CEILING.load(Relaxed), 6 * page, "no room left by the look: the ceiling stands at the use");
        assert_eq!(T_BUDGET.load(Relaxed), 6 * page, "held at the use as the map ended");

        let mut next = map_of(&[page]);
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(next.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 6 * page);
        assert_eq!(LOANS.load(Relaxed), 1);

        // SAFETY: as above.
        unsafe { free_map(map.as_mut_ptr()) };
        *state() = None;
        // SAFETY: the test's reservation; nothing in it is handed out now.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// The small pages' side of the same: a new small page that finds the
    /// budget reached asks again, against the ceiling as it is then. With
    /// room for a third page, a map of three chunks of 36 KiB (an estimate of
    /// two pages, three new pages in fact) goes in with a loan for its third
    /// page. In a new pause with the same room, a look that takes it all as
    /// the last chunk is handed out lowers the ceiling to the use: the third
    /// page is refused, and the map with it.
    #[test]
    fn a_new_small_page_after_a_look_during_a_map_asks_again_and_is_refused_past_it() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = PAGE as u64;
        let _serial = title_of_statics(0, 2 * page);
        // SAFETY: a new reservation, the test's own.
        let base = unsafe { VirtualAlloc(std::ptr::null(), 8 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
        assert_ne!(base, 0, "the test's arena was reserved");
        *state() = Some(State::new(base, 8));
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(3 * page));

        let mut map = map_of(&[36 << 10, 36 << 10, 36 << 10]);
        // SAFETY: a map of the title's shape, the test's own for the call.
        assert!(unsafe { alloc_map(map.as_mut_ptr()) });
        assert_eq!(T_USED.load(Relaxed), 3 * page);
        assert_eq!(LOANS.load(Relaxed), 1, "lent for the third page");
        // SAFETY: as above.
        unsafe { free_map(map.as_mut_ptr()) };
        assert_eq!(T_USED.load(Relaxed), 0);

        T_PAUSE.store(0, Relaxed);
        Locked::take().settle();
        assert_eq!(T_BUDGET.load(Relaxed), 2 * page);
        T_PAUSE.store(STREAMING_PAUSE, Relaxed);
        crate::cardmem::set_room(Some(3 * page));
        at_next_chunk(2, || crate::cardmem::set_room(Some(0)));
        // SAFETY: as above.
        assert!(!unsafe { alloc_map(map.as_mut_ptr()) });
        assert!(!unarm_chunk(), "the look came as the last chunk was handed out");
        assert_eq!(T_USED.load(Relaxed), 0, "the two pages made went back with the map");
        assert_eq!(LOANS.load(Relaxed), 1, "nothing lent for it");
        assert_eq!(CEILING.load(Relaxed), 2 * page, "the use as the third page asked, with no room");
        assert_eq!(T_BUDGET.load(Relaxed), 2 * page);
        assert!(state().as_ref().is_some_and(|s| s.small.is_empty()));

        *state() = None;
        // SAFETY: the test's reservation; nothing in it is handed out now.
        unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
    }

    /// A small generator for the walk below: xorshift64*, from a seed other
    /// than 0.
    struct Walk(u64);

    impl Walk {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        /// A chunk's size: one for slots, or one for a block of up to four
        /// pages.
        fn chunk(&mut self) -> u64 {
            let page = PAGE as u64;
            if self.below(2) == 0 { 1 + self.below(BIG - 1) } else { (1 + self.below(4)) * page - self.below(page / 2) }
        }
    }

    /// The pause and the card's room against whatever comes between (review
    /// on #2203): a walk of maps handed out and released, the title's own
    /// reservations from the pool and their release, looks at the card (with
    /// figures or none), and the pause held and let go, some of them as a
    /// loan starts, between a map's settle and its loan. After every
    /// hand-out and release:
    /// - in the pause, with figures, the budget the title sees stands at
    ///   most at the ceiling or the use, and the ceiling at most at the use
    ///   and the room of the last look (the most the pool held since that
    ///   look, any settle that read it saw no more), at most the title's own
    ///   budget; it never rises within a pause;
    /// - out of it, the budget is the lowered one, or steps back to it with
    ///   the use;
    /// - nothing is lent while the pause is not held, nor with no figures;
    /// - a budget a hand-out or a release lowers is never under the use;
    /// - the title's count is what the maps and its own reservations hold,
    ///   and a refused map leaves it, and the loans, as they were.
    #[test]
    fn the_budget_keeps_to_the_pause_and_the_cards_room_whatever_comes_between() {
        use windows_sys::Win32::System::Memory::{MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc, VirtualFree};
        let page = PAGE as u64;
        let up = |b: u64| b.saturating_add(0xFFFF) & !0xFFFF;
        let (start, lowered, own) = (1900 * MIB, 2000 * MIB, 3977 * MIB);
        // What the walks went through: loans, refused maps, budgets held
        // under the lowered one, budgets stepping back after a pause, and
        // looks and pauses that came as a loan started.
        let (mut lent, mut refused, mut held, mut stepping, mut between_looks, mut between_pauses) = (0, 0, 0, 0, 0, 0);
        for seed in [1u64, 2, 3, 1523, 2203, 2216, 0x5EED, 0xC0FFEE] {
            let _serial = title_of_statics(start, lowered);
            // SAFETY: a new reservation, the test's own.
            let base = unsafe { VirtualAlloc(std::ptr::null(), 64 * PAGE, MEM_RESERVE, PAGE_READWRITE) } as usize;
            assert_ne!(base, 0, "the test's arena was reserved");
            *state() = Some(State::new(base, 64));
            let mut walk = Walk(seed);
            let mut maps: Vec<Vec<u8>> = Vec::new();
            // The title's own reservations: the use at the start is theirs.
            let mut reserved = start;
            // The room of the last look (`title_of_statics`' at first), the
            // most the pool held since it, the pause's runs (a new one at
            // each change), and the ceiling last seen in a run.
            let mut room = Some(4096 * MIB);
            let mut held_since_look = start;
            let mut run = 0u64;
            let mut last = (u64::MAX, 0u64);
            for step in 0..3000 {
                let (used0, budget0, loans0) = (T_USED.load(Relaxed), T_BUDGET.load(Relaxed), LOANS.load(Relaxed));
                let paused0 = T_PAUSE.load(Relaxed) & STREAMING_PAUSE != 0;
                let room0 = room;
                // A hand-out or a release ran: the title's count is checked
                // against what is handed out, and the budget against the
                // pause. `between`: something came as one of its loans began.
                let (mut hooked, mut between) = (false, false);
                let mut ok = true;
                match walk.below(16) {
                    0..=5 => {
                        let virtuals: Vec<u64> = (0..walk.below(4)).map(|_| walk.chunk()).collect();
                        let mut physicals: Vec<u64> = (0..walk.below(4)).map(|_| walk.chunk()).collect();
                        if virtuals.is_empty() && physicals.is_empty() {
                            physicals.push(walk.chunk());
                        }
                        // A settle while it runs sees the use with at most
                        // a new small page for each of its small chunks.
                        let small = virtuals.iter().chain(&physicals).filter(|&&s| s < BIG).count() as u64;
                        let mut map = map_of_kinds(&virtuals, &physicals);
                        let (mut look, mut toggle) = (None, false);
                        if walk.below(3) == 0 {
                            if walk.below(2) == 0 {
                                look = Some(if walk.below(8) == 0 { None } else { Some(walk.below(700) * MIB) });
                            }
                            toggle = look.is_none() || walk.below(3) == 0;
                            at_next_lend(move || {
                                if let Some(r) = look {
                                    crate::cardmem::set_room(r);
                                }
                                if toggle {
                                    T_PAUSE.fetch_xor(STREAMING_PAUSE, Relaxed);
                                }
                            });
                            between = !unarm_lend_after(|| {
                                // SAFETY: a map of the title's shape, the test's own for the call.
                                ok = unsafe { alloc_map(map.as_mut_ptr()) };
                            });
                        } else {
                            // SAFETY: as above.
                            ok = unsafe { alloc_map(map.as_mut_ptr()) };
                        }
                        if between {
                            if let Some(r) = look {
                                room = r;
                                held_since_look = used0 + small * page;
                                between_looks += 1;
                            }
                            if toggle {
                                run += 1;
                                between_pauses += 1;
                            }
                        }
                        held_since_look = held_since_look.max(used0 + small * page);
                        if ok {
                            maps.push(map);
                        } else {
                            refused += 1;
                            let at = format!("seed {seed} step {step}: a refused map");
                            assert_eq!(T_USED.load(Relaxed), used0, "{at} gave back all it was handed");
                            assert_eq!(LOANS.load(Relaxed), loans0, "{at} gave back its loans");
                        }
                        hooked = true;
                    }
                    6..=8 => {
                        if !maps.is_empty() {
                            let mut map = maps.swap_remove(walk.below(maps.len() as u64) as usize);
                            // SAFETY: a map handed out above, once.
                            unsafe { free_map(map.as_mut_ptr()) };
                            hooked = true;
                        }
                    }
                    9 | 10 => {
                        // The title's own reservation, as `xmem_pool_reserve_q`
                        // makes it: refused past the budget.
                        let ask = (1 + walk.below(640)) * page;
                        let (u, b) = (T_USED.load(Relaxed), T_BUDGET.load(Relaxed));
                        if u + ask > b {
                            T_STARVED.store(1, Relaxed);
                        } else {
                            T_USED.store(u + ask, Relaxed);
                            reserved += ask;
                        }
                    }
                    11 => {
                        let back = walk.below(reserved.min(640 * page) / page + 1) * page;
                        T_USED.fetch_sub(back, Relaxed);
                        reserved -= back;
                    }
                    12 | 13 => {
                        room = if walk.below(8) == 0 { None } else { Some(walk.below(700) * MIB) };
                        crate::cardmem::set_room(room);
                        held_since_look = T_USED.load(Relaxed);
                    }
                    _ => {
                        T_PAUSE.fetch_xor(STREAMING_PAUSE, Relaxed);
                        if walk.below(4) == 0 {
                            // The other kind of pause, which lends nothing.
                            T_PAUSE.fetch_xor(1, Relaxed);
                        }
                        run += 1;
                    }
                }
                held_since_look = held_since_look.max(T_USED.load(Relaxed));
                if !hooked {
                    continue;
                }
                let (used, budget, ceiling, loans) =
                    (T_USED.load(Relaxed), T_BUDGET.load(Relaxed), CEILING.load(Relaxed), LOANS.load(Relaxed));
                let paused = T_PAUSE.load(Relaxed) & STREAMING_PAUSE != 0;
                let at = format!("seed {seed} step {step}: used {used:#x} budget {budget:#x} ceiling {ceiling:#x}");
                let counted = state().as_ref().map_or(0, |s| s.counted);
                assert_eq!(used, reserved + counted, "{at}: the title's count is what is held");
                assert!(budget <= own.max(up(used)), "{at}: past the title's own budget");
                if budget < budget0 {
                    assert!(budget >= up(used.min(used0)), "{at}: lowered under the use");
                }
                if loans > loans0 {
                    lent += 1;
                }
                if !between && !(paused0 && paused) {
                    assert_eq!(loans, loans0, "{at}: lent out of the pause");
                }
                if !between && room0.is_none() {
                    assert_eq!(loans, loans0, "{at}: lent with no figures");
                }
                if paused {
                    let Some(r) = room else { continue };
                    assert!(budget <= (ceiling & !0xFFFF).max(up(used)), "{at}: the budget over the ceiling");
                    let most = (own.min(held_since_look + r) & !0xFFFF).max(held_since_look);
                    assert!(ceiling != 0 && ceiling <= most, "{at}: the ceiling past the use and the room ({most:#x})");
                    if last.0 == run {
                        assert!(ceiling <= last.1, "{at}: the ceiling rose within a pause");
                    }
                    last = (run, ceiling);
                    held += u64::from(budget < lowered);
                } else {
                    assert_eq!(ceiling, 0, "{at}: a ceiling out of the pause");
                    assert!(budget == lowered || (budget > lowered && budget <= up(used)), "{at}: out of the pause");
                    stepping += u64::from(budget > lowered);
                }
            }
            for mut map in maps {
                // SAFETY: the maps handed out above, each once.
                unsafe { free_map(map.as_mut_ptr()) };
            }
            assert_eq!(T_USED.load(Relaxed), reserved, "seed {seed}: all the maps gave back what they held");
            assert!(state().as_ref().is_some_and(|s| s.counted == 0 && s.blocks.is_empty() && s.small.is_empty()));
            *state() = None;
            // SAFETY: the test's reservation; nothing in it is handed out now.
            unsafe { VirtualFree(base as *mut _, 0, MEM_RELEASE) };
        }
        // The walks went through what they are for.
        for (n, what) in [
            (lent, "loans"),
            (refused, "refused maps"),
            (held, "budgets held under the lowered one"),
            (stepping, "budgets stepping back"),
            (between_looks, "looks between a settle and a loan"),
            (between_pauses, "pauses changed between a settle and a loan"),
        ] {
            assert!(n > 0, "no {what} in the walks");
        }
    }

    /// Runs `f`, then takes back what no loan in it ran ([`at_next_lend`]);
    /// whether there was any.
    fn unarm_lend_after(f: impl FnOnce()) -> bool {
        f();
        unarm_lend()
    }
}
