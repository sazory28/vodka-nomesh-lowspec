//! Frame pacing: the title sets a frame interval and waits for each frame
//! to begin. Ours is a clock started by the first interval set, ticking
//! once per interval; the token is the frame number. Each event kind
//! (origin, vblank, flip) happens once per tick, so two waits for the same
//! kind never end on the same tick: the title polls the origin
//! with "token on time-out" (starting its next frame at once) and is paced
//! by a blocking wait for the flip before each present.
//!
//! Includes opt-in adaptive blocking-flip pacing (`LARP_FRAME_PACING=1`,
//! adapted from @MiB119 PR #2566 / skuza-oss/vodka `bee17e64` + `a5b88ddb`).
#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use crate::object::{HRESULT, S_FALSE, S_OK, This};

mod framepace;

/// What a wait returns when its time is up first.
const TIMEOUT: HRESULT = S_FALSE;
/// The frame-origin event: the one that starts frames and makes tokens.
const ORIGIN: u32 = 0;
/// Only this event is the blocking flip before Present. Later kinds
/// share its clock slot but must never feed the adaptive controller.
const FLIP: u32 = 2;
const EVENT_KINDS: usize = 3;
/// Make the frame's token even if the wait times out (the title starts the
/// frame early).
const TOKEN_ON_TIMEOUT: u32 = 2;
const SIXTIETH: Duration = Duration::from_micros(16_667);
/// Final spin-wait margin before a frame-wait deadline (`1.5 ms`), absorbing
/// Windows `sleep()` timer overshoot (~0.5–1.5 ms) for smooth 30/40/60 FPS cap
/// frame pacing.
const SPIN_MARGIN: Duration = Duration::from_micros(1500);

/// Splits a wait duration into `(coarse_sleep, spin_tail)`: sleeps up to
/// [`SPIN_MARGIN`] before the deadline and spins the remaining tail.
fn sleep_spin_split(wait: Duration) -> (Duration, Duration) {
    if wait.is_zero() {
        return (Duration::ZERO, Duration::ZERO);
    }
    if wait > SPIN_MARGIN {
        (wait - SPIN_MARGIN, SPIN_MARGIN)
    } else {
        (Duration::ZERO, wait)
    }
}

/// Hybrid sleep + `SPIN_MARGIN` spin tail until `deadline`, returning
/// `(blocked, late)` where `late` is any oversleep past `deadline`.
fn wait_until(
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> (Duration, Duration) {
    let start = now();
    let mut current = start;
    if current < deadline {
        let (coarse, _) = sleep_spin_split(deadline.saturating_duration_since(current));
        if !coarse.is_zero() {
            sleep(coarse);
            current = now();
        }
        while current < deadline {
            std::hint::spin_loop();
            current = now();
        }
    }
    (
        current.saturating_duration_since(start),
        current.saturating_duration_since(deadline),
    )
}

/// Hybrid sleep + `SPIN_MARGIN` spin tail wait; returns immediately when
/// `wait` is zero.
#[cfg(test)]
fn sleep_then_spin(wait: Duration) {
    if wait.is_zero() {
        return;
    }
    let Some(deadline) = Instant::now().checked_add(wait) else {
        return;
    };
    let _ = wait_until(deadline, Instant::now, std::thread::sleep);
}

#[derive(Clone, Copy)]
struct Clock {
    start: Instant,
    /// The tick number at `start` (ticks go on across interval changes).
    first: u64,
}

struct Timer {
    generation: u64,
    interval: Duration,
    clocks: [Clock; EVENT_KINDS],
    // A restart drops the old history. A flip still waiting on that cap
    // can finish without publishing its release into the new controller.
    pacer: Option<Arc<Mutex<framepace::Pacer>>>,
}

impl Timer {
    fn new(start: Instant, interval: Duration, first: u64) -> Self {
        Self {
            generation: 0,
            interval,
            clocks: [Clock { start, first }; EVENT_KINDS],
            pacer: None,
        }
    }

    fn flip_pacer(
        &mut self,
        kind: u32,
        plan: &Plan,
        pacing: Pacing,
        generating: bool,
    ) -> Option<Arc<Mutex<framepace::Pacer>>> {
        // Frame generation owns presentation pacing. Discard the old controller
        // even on a poll, without disturbing any in-flight wait or native tick.
        if kind == FLIP && generating {
            self.pacer = None;
            return None;
        }
        if kind != FLIP || plan.poll || plan.hr != S_OK {
            return None;
        }
        if !pacing.adaptive || pacing.replay {
            self.pacer = None;
            return None;
        }
        Some(Arc::clone(self.pacer.get_or_insert_with(Default::default)))
    }
}

// Change the cap and restart the clock under the same lock. A concurrent
// SetFrameIntervalX must not restore an interval chosen before an F10 edit.
#[derive(Default)]
struct FrameClock {
    timer: Option<Timer>,
    /// The last completed tick per event, serialized with cap changes by CLOCK.
    last: [u64; EVENT_KINDS],
    configured_fps: Option<u32>,
    live: Option<(Duration, u64)>,
}

static CLOCK: Mutex<FrameClock> = Mutex::new(FrameClock {
    timer: None,
    last: [0; EVENT_KINDS],
    configured_fps: None,
    live: None,
});
static FRAME: AtomicU64 = AtomicU64::new(0);
static INTERVAL_US: AtomicU32 = AtomicU32::new(16_667);

/// Remember the effective setting at boot without starting the title's clock.
pub fn configure_fps(fps: Option<u32>) {
    clock().configured_fps = fps;
}

/// Apply a live F10 cap immediately, including the title's commit window.
pub fn apply_live_fps(fps: Option<u32>) {
    clock().apply(fps, None, current());
}

/// Returning to the title's own value still needs the brief commit
/// protection, but must not leave a configured cap behind.
pub fn restore_title_fps(fps: Option<u32>) {
    clock().apply(None, fps, current());
}

impl FrameClock {
    fn timer_at(&mut self, now: Instant) -> &mut Timer {
        let first = self.last.iter().copied().max().unwrap_or(0);
        self.timer.get_or_insert_with(|| Timer::new(now, SIXTIETH, first))
    }

    fn apply(&mut self, configured: Option<u32>, title: Option<u32>, frame: u64) {
        self.configured_fps = configured;
        let Some(fps) = configured.or(title).filter(|&f| f > 0) else {
            self.live = None;
            return;
        };
        let us = (1_000_000u64 + u64::from(fps) / 2) / u64::from(fps);
        let interval = Duration::from_micros(us);
        // The title reads the previous value just before committing the
        // changed settings block. Absorb stale requests for four frames (#219).
        self.live = Some((interval, frame.saturating_add(4)));
        self.restart(interval);
        tracing::info!(fps, ?interval, "frame interval: applied live frame_rate setting");
    }

    fn restart(&mut self, interval: Duration) {
        // A new interval starts from now, after the last tick handed out.
        let first = self.last.iter().copied().max().unwrap_or(0);
        let mut timer = Timer::new(Instant::now(), interval, first);
        timer.generation = self.timer.as_ref().map_or(0, |old| old.generation.wrapping_add(1));
        self.timer = Some(timer);
    }

    fn complete(&mut self, index: usize, generation: u64, plan: &Plan, arrival: Instant) {
        let Some(timer) = &mut self.timer else { return };
        if timer.generation != generation {
            return;
        }
        timer.clocks[index].finish_hold(plan, arrival);
        self.last[index] = self.last[index].max(plan.tick);
    }

    fn apply_title_interval(&mut self, asked_us: u32, frame: u64) -> Duration {
        let interval = self.effective_interval_us(asked_us, frame);
        if self.timer.as_ref().is_none_or(|t| t.interval != interval) {
            self.restart(interval);
        }
        interval
    }

    fn effective_interval_us(&self, asked_us: u32, frame: u64) -> Duration {
        if let Some((interval, until)) = self.live && frame <= until {
            return interval;
        }
        // Adapted from @Anon0ne's #1073. Series S can request 60 Hz for a
        // configured 40 FPS at boot and on later display commits (#1023).
        match asked_us {
            16_667 if self.configured_fps == Some(40) => Duration::from_micros(25_000),
            0 => SIXTIETH,
            us => Duration::from_micros(u64::from(us)),
        }
    }
}

fn clock() -> std::sync::MutexGuard<'static, FrameClock> {
    CLOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Device method: a frame every `length` microseconds. The period is how
/// many intervals a frame may take to reach the display (pipeline depth),
/// not part of the rate.
pub(crate) extern "system" fn set_interval(
    _: This,
    _output: This,
    length: u32,
    _period: u32,
    _flags: u32,
) -> HRESULT {
    let interval = clock().apply_title_interval(length, current());
    tracing::info!(?interval, asked_us = length, "frame interval: asked by the title");
    S_OK
}

#[cfg(feature = "replay")]
fn unpaced() -> bool {
    static ACTIVE: OnceLock<bool> = OnceLock::new();
    *ACTIVE.get_or_init(|| {
        let active = std::env::var("LARP_REPLAY_UNPACED").as_deref() == Ok("1");
        if active {
            tracing::warn!("CPU diagnostic: bypassing blocking frame-event waits, title simulation unchanged");
        }
        active
    })
}

fn parse_flip_rebase(value: Option<&str>) -> bool {
    !value.is_some_and(|v| {
        let v = v.trim();
        v == "0" || v.eq_ignore_ascii_case("off") || v.eq_ignore_ascii_case("false")
    })
}

fn flip_rebase() -> bool {
    static REBASE: OnceLock<bool> = OnceLock::new();
    *REBASE.get_or_init(|| parse_flip_rebase(std::env::var("LARP_FLIP_REBASE").ok().as_deref()))
}

fn catch_up() -> bool {
    static CATCH_UP: OnceLock<bool> = OnceLock::new();
    *CATCH_UP.get_or_init(|| {
        std::env::var("LARP_FRAME_CATCH_UP").ok().is_some_and(|v| {
            let v = v.trim();
            v == "1" || v.eq_ignore_ascii_case("on") || v.eq_ignore_ascii_case("true")
        })
    })
}

/// Device method: events are scheduled at every tick.
pub(crate) extern "system" fn schedule(
    _: This,
    _kind: u32,
    _offset: u32,
    _list: *const u8,
    _flags: u32,
) -> HRESULT {
    S_OK
}

/// Frames begun so far (frame waits that ended).
pub fn current() -> u64 {
    FRAME.load(Ordering::Relaxed)
}

#[derive(Clone, Copy)]
struct Pacing {
    replay: bool,
    rebase: bool,
    catch_up: bool,
    adaptive: bool,
}

#[derive(Debug)]
struct Plan {
    tick: u64,
    poll: bool,
    hr: HRESULT,
    target: Duration,
    planned: Duration,
    /// Portion of the planned wait added by the adaptive pacer.
    extra: Duration,
}

impl Plan {
    /// Only count native blocking before the original deadline toward cap waits;
    /// oversleep and adaptive holds are accounted separately.
    fn cap_wait_us(&self, blocked: Duration, late: Duration) -> u64 {
        let native = if self.extra.is_zero() {
            blocked
        } else {
            blocked.saturating_sub(late).saturating_sub(self.extra)
        };
        native.as_micros() as u64
    }

    fn wait_parts_us(&self, blocked: Duration, late: Duration) -> (u64, u64) {
        let native = self.cap_wait_us(blocked, late);
        (native, (blocked.as_micros() as u64).saturating_sub(native))
    }

    // Keep the arrival/release pair private to this flip. Never wait on
    // another caller or hold CLOCK over a sleep, Reflex call or log.
    fn sample<'a>(
        &mut self,
        pacer: Option<&'a Mutex<framepace::Pacer>>,
        now: Instant,
        interval_us: u32,
        limit: Duration,
    ) -> Option<std::sync::MutexGuard<'a, framepace::Pacer>> {
        let mut pacer = pacer?.try_lock().ok()?;
        if let Some(hold) = pacer.arrived(now, interval_us) {
            self.hold(hold, limit);
        }
        Some(pacer)
    }

    /// The clock has already chosen the tick, HRESULT and any rebase.
    /// Only extend a successful wait, up to the caller's original deadline.
    /// Keep the target relative to the clock start captured *before* rebase.
    fn hold(&mut self, requested: Duration, limit: Duration) {
        let extra = requested.min(limit).saturating_sub(self.planned);
        if let Some(target) = self.target.checked_add(extra) {
            self.target = target;
            self.planned += extra;
            self.extra += extra;
        }
    }
}

fn plan(
    elapsed: Duration,
    interval: Duration,
    first: u64,
    last: u64,
    limit: Duration,
    pacing: Pacing,
) -> Option<Plan> {
    let period = interval.as_nanos().max(1);
    let poll = limit < interval;
    let passed = u64::try_from(elapsed.as_nanos() / period).ok()?;
    let next = first.checked_add(passed)?.checked_add(1)?.max(last.checked_add(1)?);
    let at = u128::from(next - first).checked_mul(period)?;
    let remaining = at.saturating_sub(elapsed.as_nanos());
    let (tick, hr, planned) = if !poll && next > last + 1 && (limit.as_nanos() >= remaining || pacing.catch_up) {
        (next - 1, S_OK, Duration::ZERO)
    } else if pacing.replay && !poll {
        (next, S_OK, Duration::ZERO)
    } else if remaining > limit.as_nanos() {
        (last, TIMEOUT, limit)
    } else {
        (next, S_OK, Duration::from_nanos(u64::try_from(remaining).ok()?))
    };
    Some(Plan {
        tick,
        poll,
        hr,
        target: elapsed.checked_add(planned)?,
        planned,
        extra: Duration::ZERO,
    })
}

impl Clock {
    /// Move only this wait's rebase to the held deadline. A concurrent
    /// wait may already have rebased the same event again.
    fn finish_hold(&mut self, plan: &Plan, arrival: Instant) {
        if !plan.extra.is_zero()
            && self.first == plan.tick
            && self.start == arrival
            && let Some(release) = arrival.checked_add(plan.extra)
        {
            self.start = release;
        }
    }

    /// Adapted from `recompdev/tequila` cbae3eddce (GPL-3.0). A late frame
    /// returns immediately, then the next tick is a full interval away.
    fn plan_with_rebase(
        &mut self,
        now: Instant,
        interval: Duration,
        last: u64,
        limit: Duration,
        pacing: Pacing,
    ) -> Plan {
        let elapsed = now.saturating_duration_since(self.start);
        let Some(p) = plan(elapsed, interval, self.first, last, limit, pacing) else {
            return Plan {
                tick: last,
                poll: limit < interval,
                hr: TIMEOUT,
                target: elapsed,
                planned: Duration::ZERO,
                extra: Duration::ZERO,
            };
        };
        // Outside unpaced replay, only the missed-tick branch succeeds with zero wait.
        if pacing.rebase && !pacing.replay && !p.poll && p.hr == S_OK && p.planned.is_zero() {
            self.start = now;
            self.first = p.tick;
        }
        p
    }
}

/// Device method: blocks until the next tick (or the time-out); an origin
/// wait then hands out the new frame's token. Other events keep the token
/// the title passes.
pub(crate) extern "system" fn wait(
    _: This,
    kind: u32,
    timeout_ms: u32,
    _list: *const u8,
    flags: u32,
    token: *mut u64,
) -> HRESULT {
    larp_tracy::title_thread_name("title: waits for frame events");
    let _zones = crate::submitzones::enter(crate::submitzones::Place::FrameWait);
    let origin = kind == ORIGIN;
    let limit = Duration::from_millis(u64::from(timeout_ms));
    #[cfg(feature = "replay")]
    let replay = unpaced();
    #[cfg(not(feature = "replay"))]
    let replay = false;
    let pacing = Pacing {
        replay,
        rebase: flip_rebase(),
        catch_up: catch_up(),
        adaptive: kind == FLIP && !replay && framepace::enabled(),
    };
    let index = (kind as usize).min(EVENT_KINDS - 1);
    let generating = kind == FLIP && (crate::dlssfg::generated_each() > 0 || crate::xefg::presents());
    let (start, interval, generation, mut plan, now, pacer) = {
        let mut clock = clock();
        let now = Instant::now();
        let previous = clock.last[index];
        let timer = clock.timer_at(now);
        let interval = timer.interval;
        let c = &mut timer.clocks[index];
        let start = c.start;
        let plan = c.plan_with_rebase(now, interval, previous, limit, pacing);
        let pacer = timer.flip_pacer(kind, &plan, pacing, generating);
        (start, interval, timer.generation, plan, now, pacer)
    };
    let interval_us = interval.as_micros().min(u128::from(u32::MAX)) as u32;
    INTERVAL_US.store(interval_us, Ordering::Relaxed);
    let sample = plan.sample(pacer.as_deref(), now, interval_us, limit);
    let Plan { poll, hr, target, planned, .. } = plan;
    let _timed = crate::framewaits::call(if poll {
        crate::framewaits::Call::EventPoll
    } else {
        crate::framewaits::Call::EventWait
    });
    let (blocked, late) = if planned.is_zero() {
        (Duration::ZERO, Duration::ZERO)
    } else if let Some(deadline) = start.checked_add(target) {
        wait_until(deadline, Instant::now, std::thread::sleep)
    } else {
        (Duration::ZERO, Duration::ZERO)
    };
    if hr == S_OK {
        if let Some(mut pacer) = sample {
            pacer.released(Instant::now());
        }
        clock().complete(index, generation, &plan, now);
    }
    let wait_us = blocked.as_micros() as u64;
    crate::framewaits::slept(wait_us);
    let (native_us, adaptive_us) = plan.wait_parts_us(blocked, late);
    crate::host::note_hitch_us(crate::host::HITCH_FRAME_WAIT, native_us);
    crate::host::note_hitch_us(crate::host::HITCH_ADAPTIVE_WAIT, adaptive_us);
    #[cfg(feature = "diagnostics")]
    {
        use crate::copystat::{C, add};
        add(C::PaceWaits, 1);
        add(C::PaceUs, wait_us);
    }
    // A frame begun on a time-out takes no tick: its flip still does.
    if origin && (hr == S_OK || flags & TOKEN_ON_TIMEOUT != 0) {
        // Tokens count frames (consecutive), not ticks.
        let frame = FRAME.fetch_add(1, Ordering::Relaxed) + 1;
        // The title's frame as it begins one: the origin event's new token.
        larp_tracy::frame_mark_named!("title frame (origin event)");
        crate::host::tick();
        crate::cardmem::pressure_tick(frame);
        crate::stall::start();
        crate::reflex::submit_begin();
        if !token.is_null() {
            // SAFETY: checked non-null; the title passes its token.
            unsafe { token.write(frame) };
        }
    }
    #[cfg(feature = "diagnostics")]
    tracing::trace!(
        kind,
        timeout_ms,
        flags,
        hr,
        tick = plan.tick,
        planned_us = planned.as_micros() as u64,
        blocked_us = wait_us,
        late_us = late.as_micros() as u64,
        frame = current(),
        "frame wait: returned"
    );
    hr
}

/// Device method: no statistics are kept, so none are returned.
pub(crate) extern "system" fn statistics(
    _: This,
    _token: u64,
    _kinds: u32,
    count: *mut u32,
    _out: *mut u8,
) -> HRESULT {
    if !count.is_null() {
        // SAFETY: checked non-null.
        unsafe { count.write(0) };
    }
    S_OK
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACED: Pacing = Pacing { replay: false, rebase: true, catch_up: false, adaptive: false };
    const ADAPTIVE: Pacing = Pacing { adaptive: true, ..PACED };

    fn flip(timer: &mut Timer, now: Instant, last: u64, limit: Duration, pacing: Pacing) -> Plan {
        flip_with_generation(timer, now, last, limit, pacing, false)
    }

    fn flip_with_generation(
        timer: &mut Timer,
        now: Instant,
        last: u64,
        limit: Duration,
        pacing: Pacing,
        generating: bool,
    ) -> Plan {
        let c = &mut timer.clocks[FLIP as usize];
        let start = c.start;
        let mut p = c.plan_with_rebase(now, timer.interval, last, limit, pacing);
        let pacer = timer.flip_pacer(FLIP, &p, pacing, generating);
        let interval_us = timer.interval.as_micros() as u32;
        if let Some(mut sample) = p.sample(pacer.as_deref(), now, interval_us, limit) {
            let release = start + p.target;
            assert_eq!(release, now + p.planned);
            assert!(release <= now + limit);
            sample.released(release);
        }
        timer.clocks[FLIP as usize].finish_hold(&p, now);
        p
    }

    #[test]
    fn sleep_spin_split_keeps_zero_overhead_and_caps_spin_tail_at_1500us() {
        assert_eq!(sleep_spin_split(Duration::ZERO), (Duration::ZERO, Duration::ZERO));
        assert_eq!(
            sleep_spin_split(Duration::from_micros(500)),
            (Duration::ZERO, Duration::from_micros(500))
        );
        assert_eq!(
            sleep_spin_split(Duration::from_micros(1500)),
            (Duration::ZERO, Duration::from_micros(1500))
        );
        assert_eq!(
            sleep_spin_split(Duration::from_micros(1501)),
            (Duration::from_micros(1), Duration::from_micros(1500))
        );
        assert_eq!(
            sleep_spin_split(SIXTIETH),
            (Duration::from_micros(16_667 - 1500), Duration::from_micros(1500))
        );

        let t0 = Instant::now();
        sleep_then_spin(Duration::ZERO);
        assert!(t0.elapsed() < Duration::from_millis(5));
        sleep_then_spin(Duration::MAX);
    }

    #[test]
    fn disabled_pacing_matches_the_original_event_clock() {
        let ms = Duration::from_millis;
        let start = Instant::now();
        for value in [None, Some("0"), Some("off"), Some("invalid")] {
            for rebase in [true, false] {
                let mut timer = Timer::new(start, SIXTIETH, 0);
                let mut original = timer.clocks[FLIP as usize];
                let mut last = 0;
                for i in 1..=200 {
                    let now = start + ms(i * 27 + (i % 2) * 9);
                    let limit = ms([0, 5, 17, 100][i as usize % 4]);
                    let base = Pacing { rebase, catch_up: i % 3 == 0, ..PACED };
                    let pacing = Pacing { adaptive: framepace::parse(value), ..base };
                    let p = flip(&mut timer, now, last, limit, pacing);
                    let expected = original.plan_with_rebase(now, SIXTIETH, last, limit, base);
                    assert_eq!(
                        (p.tick, p.poll, p.hr, p.target, p.planned),
                        (expected.tick, expected.poll, expected.hr, expected.target, expected.planned)
                    );
                    let c = timer.clocks[FLIP as usize];
                    assert_eq!((c.start, c.first), (original.start, original.first));
                    assert!(timer.pacer.is_none());
                    if p.hr == S_OK {
                        last = p.tick;
                    }
                }
            }
        }
    }

    #[test]
    fn only_successful_blocking_flips_sample_the_pacer() {
        let ms = Duration::from_millis;
        let mut timer = Timer::new(Instant::now(), ms(10), 0);
        for (kind, elapsed, last, limit, pacing) in [
            (ORIGIN, 1, 0, 10, ADAPTIVE),
            (1, 19, 0, 10, ADAPTIVE),
            (3, 19, 0, 10, ADAPTIVE),
            (FLIP, 19, 0, 0, Pacing { catch_up: true, ..ADAPTIVE }),
            (FLIP, 19, 0, 1, ADAPTIVE),
            (FLIP, 1, 2, 10, ADAPTIVE),
            (FLIP, 1, 0, 10, Pacing { replay: true, ..ADAPTIVE }),
            (FLIP, 19, 0, 10, Pacing { replay: true, ..ADAPTIVE }),
        ] {
            let p = plan(ms(elapsed), timer.interval, 0, last, ms(limit), pacing).unwrap();
            assert!(timer.flip_pacer(kind, &p, pacing, false).is_none());
            assert!(timer.pacer.is_none());
        }
        for t in [1, 19] {
            let p = plan(ms(t), timer.interval, 0, 0, ms(10), ADAPTIVE).unwrap();
            assert!(timer.flip_pacer(FLIP, &p, ADAPTIVE, false).is_some());
        }
    }

    #[test]
    fn generation_suspends_only_adaptive_holds_and_restarts_learning() {
        let mut now = Instant::now();
        let mut timer = Timer::new(now, SIXTIETH, 0);
        let mut last = 0;
        let ms = Duration::from_millis;
        let mut step = |timer: &mut Timer, gap, generating| {
            now += ms(gap);
            let p = flip_with_generation(timer, now, last, ms(60), ADAPTIVE, generating);
            last = p.tick;
            now += p.planned;
            p
        };
        for _ in 0..40 {
            step(&mut timer, 31, false);
        }
        assert!(!step(&mut timer, 31, false).extra.is_zero());
        let old = timer.pacer.clone().unwrap();
        assert_eq!(step(&mut timer, 31, true).planned, Duration::ZERO);
        assert!(timer.pacer.is_none());
        let native = step(&mut timer, 2, true);
        assert!(native.planned > Duration::ZERO && native.extra.is_zero());
        for _ in 0..30 {
            assert!(step(&mut timer, 20, false).extra.is_zero());
        }
        assert!(!Arc::ptr_eq(&old, timer.pacer.as_ref().unwrap()));
        for _ in 0..5 {
            step(&mut timer, 20, false);
        }
        assert_eq!(step(&mut timer, 20, false).extra, Duration::from_micros(600));
    }

    #[test]
    fn adaptive_hold_does_not_count_as_a_native_cap_wait() {
        let ms = Duration::from_millis;
        let mut missed = plan(ms(29), ms(10), 0, 0, ms(12), ADAPTIVE).unwrap();
        assert_eq!((missed.hr, missed.planned), (S_OK, Duration::ZERO));
        missed.hold(ms(4), ms(12));
        assert_eq!(missed.planned, ms(4));
        assert_eq!(missed.wait_parts_us(ms(5), ms(1)), (0, 5_000));
        let mut early = plan(ms(7), ms(10), 0, 0, ms(12), ADAPTIVE).unwrap();
        assert_eq!(early.wait_parts_us(ms(4), ms(1)), (4_000, 0));
        early.hold(ms(8), ms(12));
        assert_eq!(early.wait_parts_us(ms(8), ms(1)), (2_000, 6_000));
    }

    #[test]
    fn in_flight_flip_cannot_publish_across_a_cap_restart() {
        let ms = Duration::from_millis;
        let index = FLIP as usize;
        let mut clock = FrameClock::default();
        let start = Instant::now();
        let timer = clock.timer_at(start);
        let generation = timer.generation;
        let now = start + ms(91);
        let mut pending = timer.clocks[index].plan_with_rebase(now, SIXTIETH, 0, ms(20), ADAPTIVE);
        pending.hold(ms(5), ms(20));
        assert_eq!(pending.tick, 5);
        clock.restart(ms(10));
        let timer = clock.timer.as_mut().unwrap();
        let current = timer.generation;
        let arrival = timer.clocks[index].start + ms(1);
        let next = timer.clocks[index].plan_with_rebase(arrival, ms(10), 0, ms(10), PACED);
        clock.complete(index, current, &next, arrival);
        assert_eq!(clock.last[index], 1);
        clock.complete(index, generation, &pending, now);
        assert_eq!(clock.last[index], 1);
    }

    #[test]
    fn live_fps_override_absorbs_stale_title_set_interval_during_commit() {
        let mut clock = FrameClock::default();
        clock.apply(Some(60), None, 100);
        assert_eq!(clock.effective_interval_us(33_333, 100), SIXTIETH);
        clock.apply(Some(30), None, 100);
        assert_eq!(clock.effective_interval_us(16_667, 104), Duration::from_micros(33_333));
        assert_eq!(clock.effective_interval_us(25_000, 105), Duration::from_millis(25));
    }

    #[test]
    fn configured_40_corrects_only_the_reported_interval_at_boot_and_later() {
        let clock = FrameClock { configured_fps: Some(40), ..Default::default() };
        assert!(clock.timer.is_none());
        assert_eq!(clock.effective_interval_us(16_667, 0), Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(0, 1), SIXTIETH);
        for us in [8_333, 16_666, 20_000, 25_000, 33_333, 50_000] {
            assert_eq!(clock.effective_interval_us(us, 100), Duration::from_micros(u64::from(us)));
        }
        assert_eq!(clock.effective_interval_us(16_667, 200), Duration::from_millis(25));
        for configured_fps in [None, Some(0), Some(20), Some(30), Some(45), Some(60)] {
            let clock = FrameClock { configured_fps, ..Default::default() };
            assert_eq!(clock.effective_interval_us(16_667, 0), SIXTIETH);
        }
    }

    #[test]
    fn live_40_survives_display_commits_until_changed_or_cleared() {
        let mut clock = FrameClock::default();
        clock.apply(Some(40), None, 100);
        assert_eq!(clock.timer.as_ref().unwrap().interval, Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(33_333, 104), Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(33_333, 105), Duration::from_micros(33_333));
        assert_eq!(clock.effective_interval_us(16_667, 200), Duration::from_millis(25));
        clock.apply(Some(60), None, 201);
        assert_eq!(clock.effective_interval_us(25_000, 201), SIXTIETH);
        assert_eq!(clock.effective_interval_us(16_667, 300), SIXTIETH);
        clock.apply(Some(40), None, 301);
        clock.apply(None, None, 302);
        assert_eq!(clock.effective_interval_us(16_667, 302), SIXTIETH);
        clock.apply(Some(40), None, 303);
        clock.apply(None, Some(40), 304);
        assert_eq!(clock.effective_interval_us(16_667, 304), Duration::from_millis(25));
        assert_eq!(clock.effective_interval_us(16_667, 309), SIXTIETH);
    }
}
